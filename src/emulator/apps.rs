//! Opening an APK in a running emulator: installed and started by its own Android, over the adb server that every
//! emulator registers with. No `adb` program is run while there is a server.

use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

use crate::manage::adb::{shell, transport};
use crate::manage::data::is_package;

/// How far it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    Installing,
    /// It is on the screen of the emulator with this console port.
    Open(u16),
}

/// Why the app is not open.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Refusal {
    pub why: String,
    /// This package is installed from a build that Android will not replace. Without it, and its data, it would do.
    pub replace: Option<String>,
}

impl From<String> for Refusal { fn from(why: String) -> Self { Refusal { why, replace: None } } }

/// Unpacking and checking a large app takes a while.
const INSTALL: Duration = Duration::from_secs(300);
/// An app that ends within this time of its start did not start.
const SOON: Duration = Duration::from_secs(4);

/// Installs the file on the emulator with this console port and starts it. What the app has stored stays, unless
/// it is to `replace` an installed package.
pub fn open(server: u16, console: u16, apk: &Path, replace: Option<&str>, bare: bool, step: &dyn Fn(Step)) -> Result<(), Refusal> {
    let sh = |line: &str| shell(server, console, line);
    step(Step::Installing);
    if let Some(p) = replace.filter(|p| is_package(p)) { sh(&format!("pm uninstall {p}"))?; }
    let bytes = install(server, console, apk)?;
    let package = newest(&sh("pm list packages -f")?, bytes, &sh)?;
    // Google's images for tests leave out what apps draw.
    if bare { sh("setprop debug.hwui.drawing_enabled 1")?; }
    let screen = ["LAUNCHER", "LEANBACK_LAUNCHER"].iter().find_map(|c| {
        let said = sh(&format!("cmd package resolve-activity --brief -a android.intent.action.MAIN -c android.intent.category.{c} {package}")).ok()?;
        said.lines().map(str::trim).rfind(|l| l.starts_with(&format!("{package}/")) && !l.contains('\'')).map(str::to_owned)
    }).ok_or_else(|| "it is installed, but has no screen of its own to open".to_owned())?;
    let since = sh("date +%s")?.trim().parse::<u64>().unwrap_or(0);
    let said = sh(&format!("am start -W -n '{screen}'"))?;
    if let Some(e) = said.lines().find_map(|l| l.trim().strip_prefix("Error: ")) { return Err(e.to_owned().into()); }
    step(Step::Open(console));
    let end = Instant::now() + SOON;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(500));
        if sh(&format!("pidof {package}"))?.trim().is_empty() {
            return Err(crash(&sh(&format!("logcat -b crash -d -v raw -T {since}.000"))?, &package).into());
        }
    }
    Ok(())
}

/// Hands the file to the package manager. Its size, by which the package is known afterwards.
fn install(server: u16, console: u16, apk: &Path) -> Result<u64, Refusal> {
    let mut file = std::fs::File::open(apk).map_err(|e| format!("could not read it: {e}"))?;
    let size = file.metadata().map_err(|e| e.to_string())?.len();
    let mut s = transport(server, console, &format!("exec:cmd package install -r -t -S {size}"), INSTALL)?;
    s.set_write_timeout(Some(Duration::from_secs(60))).ok();
    // One that is refused early is no longer read. Then the answer says why.
    let sent = std::io::copy(&mut file, &mut s).and_then(|_| s.flush());
    let mut said = String::new();
    let heard = s.read_to_string(&mut said);
    if said.lines().any(|l| l.trim() == "Success") { return Ok(size); }
    if let Some(l) = said.lines().find(|l| l.contains("Failure [")) { return Err(refused(l)); }
    let why = said.trim();
    Err(if !why.is_empty() { format!("Android would not install it: {}", why.lines().next_back().unwrap_or(why)) }
        else if let Err(e) = sent.map(drop).and(heard.map(drop)) { format!("it was not installed: {e}") }
        else { "it was not installed: the emulator went away meanwhile".into() }.into())
}

/// `Failure [CODE: text]` in words that say what to do.
fn refused(line: &str) -> Refusal {
    let said = line.split_once('[').map_or(line, |x| x.1).trim().trim_end_matches(']');
    let (code, text) = said.split_once(": ").unwrap_or((said, ""));
    let package = || text.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_ascii_alphanumeric())).find(|w| is_package(w)).map(str::to_owned);
    let (why, replace) = match code {
        "INSTALL_FAILED_UPDATE_INCOMPATIBLE" => ("another build of this app is installed there, signed with another key", package()),
        "INSTALL_FAILED_VERSION_DOWNGRADE" => ("a newer version of this app is installed there", package()),
        "INSTALL_FAILED_NO_MATCHING_ABIS" => ("this build is not for the emulator’s processor. It needs the arm64-v8a build", None),
        "INSTALL_FAILED_OLDER_SDK" => ("it needs a newer Android than this device has", None),
        "INSTALL_FAILED_INSUFFICIENT_STORAGE" => ("there is no room left on this device", None),
        "INSTALL_PARSE_FAILED_NO_CERTIFICATES" => ("it is not signed, and Android installs only signed apps", None),
        "INSTALL_FAILED_MISSING_SPLIT" => ("it is one part of an app that comes in several files, and Android wants all of them", None),
        "INSTALL_PARSE_FAILED_NOT_APK" => ("this file is not an Android app, or it is damaged", None),
        _ => return Refusal { why: format!("Android would not install it: {}", if text.is_empty() { code } else { text }), replace: None },
    };
    Refusal { why: format!("{why}."), replace }
}

/// Which package has just been installed: Android does not say, but keeps the file as it is.
fn newest(listed: &str, bytes: u64, sh: &dyn Fn(&str) -> Result<String, String>) -> Result<String, String> {
    // `package:/data/app/~~x==/com.a-y==/base.apk=com.a`
    let own: Vec<(&str, &str)> = listed.lines().filter_map(|l| l.trim().strip_prefix("package:")?.rsplit_once('='))
        .filter(|(path, p)| path.starts_with("/data/") && !path.contains('\'') && is_package(p)).collect();
    let paths: Vec<String> = own.iter().map(|(path, _)| format!("'{path}'")).collect();
    let said = if own.is_empty() { String::new() } else { sh(&format!("stat -c '%Y %s %n' {}", paths.join(" ")))? };
    said.lines().filter_map(|l| {
        let mut w = l.trim().splitn(3, ' ');
        let (at, size, path) = (w.next()?.parse::<u64>().ok()?, w.next()?.parse::<u64>().ok()?, w.next()?);
        Some((at, own.iter().find(|o| o.0 == path && size == bytes)?.1))
    }).max_by_key(|x| x.0).map(|x| x.1.to_owned()).ok_or_else(|| "it is installed, but was not found there again".into())
}

/// What the crash log says of a package that has ended.
fn crash(log: &str, package: &str) -> String {
    let lines: Vec<&str> = log.lines().map(str::trim_end).collect();
    // `Process: com.a, PID: 12`, with the exception below it.
    let java = lines.iter().rposition(|l| l.strip_prefix("Process: ").is_some_and(|r| r.split(',').next() == Some(package))).and_then(|n| lines.get(n + 1));
    // `Cmdline: com.a` or `>>> com.a <<<`, with the signal below it.
    let native = || {
        let n = lines.iter().rposition(|l| l.contains(&format!(">>> {package} <<<")))?;
        lines[n..].iter().find(|l| l.starts_with("signal ")).map(|l| l.split(", code").next().unwrap_or(l).to_owned())
    };
    match java.map(|l| (*l).to_owned()).or_else(native) { Some(why) => format!("it crashed: {why}"), None => "it opened and closed by itself".into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refusals_say_what_to_do() {
        let r = refused("Failure [INSTALL_FAILED_UPDATE_INCOMPATIBLE: Existing package com.example.app signatures do not match newer version; ignoring!]");
        assert_eq!((r.replace.as_deref(), r.why.contains("another key")), (Some("com.example.app"), true));
        let r = refused("Failure [INSTALL_FAILED_VERSION_DOWNGRADE: Downgrade detected: Update version code 1 is older than current 2]");
        assert_eq!((r.replace, r.why.contains("newer version")), (None, true));
        assert_eq!(refused("Failure [INSTALL_FAILED_NO_MATCHING_ABIS: Failed to extract native libraries, res=-113]").why, "this build is not for the emulator’s processor. It needs the arm64-v8a build.");
        assert_eq!(refused("Failure [INSTALL_ODD: because]").why, "Android would not install it: because");
        assert_eq!(refused("Failure [INSTALL_ODD]").why, "Android would not install it: INSTALL_ODD");
    }

    #[test]
    fn the_new_package_is_the_newest_file_of_that_size() {
        let list = "package:/system/app/A/A.apk=com.a.system\npackage:/data/app/~~x==/com.b-y==/base.apk=com.b\npackage:/data/app/~~z==/com.c-q==/base.apk=com.c\npackage:/data/app/~~w==/com.d-w==/base.apk=com.d\n";
        let sh = |line: &str| {
            assert_eq!(line, "stat -c '%Y %s %n' '/data/app/~~x==/com.b-y==/base.apk' '/data/app/~~z==/com.c-q==/base.apk' '/data/app/~~w==/com.d-w==/base.apk'");
            Ok("100 7 /data/app/~~x==/com.b-y==/base.apk\n200 7 /data/app/~~z==/com.c-q==/base.apk\n300 8 /data/app/~~w==/com.d-w==/base.apk\n".into())
        };
        assert_eq!(newest(list, 7, &sh).unwrap(), "com.c");
        assert!(newest(list, 9, &sh).is_err() && newest("package:/system/a.apk=com.a", 9, &sh).is_err());
    }

    #[test]
    fn a_crash_is_told_in_the_apps_own_words() {
        let java = "FATAL EXCEPTION: main\nProcess: com.other, PID: 1\njava.lang.Error: old\nFATAL EXCEPTION: main\nProcess: com.a, PID: 2\njava.lang.IllegalStateException: no key\n\tat com.a.X\n";
        assert_eq!(crash(java, "com.a"), "it crashed: java.lang.IllegalStateException: no key");
        let native = "Cmdline: com.a\npid: 5, tid: 5, name: a  >>> com.a <<<\nuid: 1\nsignal 11 (SIGSEGV), code 1 (SEGV_MAPERR), fault addr 0x0\n";
        assert_eq!(crash(native, "com.a"), "it crashed: signal 11 (SIGSEGV)");
        assert_eq!(crash(java, "com.b"), "it opened and closed by itself");
    }
}
