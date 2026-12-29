//! Starting a simulator: its options as `apksim` takes them, and what apksim says when it fails.

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::Instant;

use rune::TextEdit;

use super::rescue::{Fix, SOON};
use crate::model::custom_size;

/// What the next launch is given. `None` or empty: apksim's own default.
#[derive(Default)]
pub struct Options {
    pub device: Option<&'static str>,
    /// Another device or a size, typed.
    pub other: TextEdit,
    pub dark: Option<bool>,
    pub locale: TextEdit,
    /// `grant` or `deny`; the default is to ask.
    pub permissions: Option<&'static str>,
    pub adb: super::adb::Mode,
    /// Erase what the app stored before starting it. For one launch only.
    pub fresh: bool,
}

/// `fr-FR` from `fr_fr`. apksim takes anything and quietly starts in en-US when it makes no sense of it.
pub fn locale(typed: &str) -> Result<String, String> {
    const HOW: &str = "Type a locale like fr-FR";
    let parts: Vec<&str> = typed.trim().split(['-', '_']).collect();
    let letters = |s: &str, n: std::ops::RangeInclusive<usize>| n.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphabetic());
    let (language, rest) = parts.split_first().filter(|(l, _)| letters(l, 2..=3)).ok_or(HOW)?;
    let mut out = language.to_lowercase();
    let (script, region) = match rest {
        [] => (None, None),
        [s] if letters(s, 4..=4) => (Some(s), None),
        [r] => (None, Some(r)),
        [s, r] if letters(s, 4..=4) => (Some(s), Some(r)),
        _ => return Err(HOW.into()),
    };
    if let Some(s) = script { out += &format!("-{}{}", s[..1].to_uppercase(), s[1..].to_lowercase()); }
    if let Some(r) = region {
        if !letters(r, 2..=2) && !(r.len() == 3 && r.bytes().all(|b| b.is_ascii_digit())) { return Err(HOW.into()); }
        out += &format!("-{}", r.to_uppercase());
    }
    Ok(out)
}

impl Options {
    /// The flags, or what is wrong with what was typed.
    pub fn flags(&self) -> Result<Vec<String>, String> {
        let mut out = vec![];
        let mut add = |flag: &str, value: String| out.extend([flag.to_owned(), value]);
        let other = self.other.text.trim();
        if other.starts_with(|c: char| c.is_ascii_digit()) { add("--device", custom_size(other)?); }
        else if !other.is_empty() {
            if !other.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') || other.starts_with('-') { return Err(format!("Not a device: {other}")); }
            add("--device", other.to_lowercase());
        }
        else if let Some(d) = self.device { add("--device", d.into()); }
        if let Some(dark) = self.dark { add("--appearance", if dark { "dark" } else { "light" }.into()); }
        if !self.locale.text.trim().is_empty() { add("--locale", locale(&self.locale.text)?); }
        if let Some(p) = self.permissions { add("--permissions", p.into()); }
        if self.fresh { out.push("--fresh".into()); }
        if let Some(a) = self.adb.flag() { out.extend(["--adb".into(), a.into()]); }
        Ok(out)
    }

    /// What is set, for when the options are folded away.
    pub fn summary(&self) -> String {
        let mut set: Vec<String> = vec![];
        let other = self.other.text.trim();
        if !other.is_empty() { set.push(other.into()); } else if let Some(d) = self.device { set.push(d.into()); }
        if let Some(dark) = self.dark { set.push(if dark { "dark" } else { "light" }.into()); }
        if !self.locale.text.trim().is_empty() { set.push(self.locale.text.trim().into()); }
        if let Some(p) = self.permissions { set.push(format!("{p} permissions")); }
        match self.adb { super::adb::Mode::Ready => {} super::adb::Mode::Emulator => set.push("adb emulator".into()), super::adb::Mode::Off => set.push("no adb".into()) }
        if self.fresh { set.push("fresh data".into()); }
        set.join(", ")
    }
}

/// How a launch failed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Failure {
    /// In apksim's own words, mostly.
    pub why: String,
    pub fix: Option<Fix>,
    /// The app crashed. Else it was apksim that would not start it.
    pub crashed: bool,
    /// It may be apksim that cannot run it, so that another simulator could.
    pub elsewhere: bool,
    /// It lacks the library that it draws with, which can be had.
    pub graphics: bool,
    pub soon: bool,
}

/// Without it, no app made with Flutter starts.
pub const NO_GRAPHICS: &str = "it draws with a library from Google that is not on this Mac yet. It is small: 4 MB.";
/// What apksim says to do about it, whether it looks at the file or runs it.
pub const GET_GRAPHICS: &str = "apksim gles install";

/// Reads the last lines apksim printed and its `status N`. `None`: it did not fail.
pub fn failure(output: &str, soon: bool) -> Option<Failure> {
    let mut why = why(output)?;
    let graphics = output.lines().any(|l| l.starts_with("[apksim] exit ") && l.contains(GET_GRAPHICS));
    if graphics { why = NO_GRAPHICS.into(); }
    let native = output.trim_end().rsplit_once("status ").is_some_and(|x| matches!(x.1.trim(), "132" | "133" | "134" | "138" | "139"));
    let elsewhere = native || output.contains("another engine may run this app");
    Some(Failure { why, fix: Fix::of(output), crashed: !graphics && (native || output.contains("\n[apksim] exit 10: ")), elsewhere: elsewhere && !graphics, graphics, soon })
}

/// Runs `apksim ARGS` and calls `failed` with apksim's own words if it ends in failure, whenever that is: apksim lives
/// as long as the simulator does.
///
/// It prints a line for every command it gets, so its output goes through `tail`, which keeps the last lines and hands
/// them over at the end. A pipe straight to this process would break when the window closes, with the simulator still
/// running; a file would grow without limit.
pub fn start(program: &std::path::Path, args: &[String], failed: Box<dyn FnOnce(Failure) + Send>) -> Result<(), String> {
    let begun = Instant::now();
    let child = crate::ctl::apart(&mut Command::new("/bin/sh")).args(["-c", r#"{ "$@" 2>&1; echo "status $?"; } | tail -n 200"#, "sh"]).arg(program).args(args)
        .stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).process_group(0) // it outlives whoever ends this app
        .spawn().map_err(|e| format!("could not run {}: {e}", program.display()))?;
    std::thread::spawn(move || {
        let Ok(out) = child.wait_with_output() else { return };
        if let Some(f) = failure(&String::from_utf8_lossy(&out.stdout), begun.elapsed() < SOON) { failed(f); }
    });
    Ok(())
}

pub fn other_processor(has: &str) -> String { format!("this build is for {has} processors. A Mac needs the arm64-v8a build.") }

/// The failures that are about the build or the Mac, in words that say what to do. apksim explains them well, but
/// in the middle of its output and at length.
fn cannot_run(said: &str, status: &str) -> Option<String> {
    let line = |has: &str| said.lines().rev().find(|l| l.contains(has));
    // `lib/arm64-v8a/libx.so is not in the APK, which has it for armeabi-v7a only: this computer runs arm64-v8a native code`
    if let Some((_, l)) = line("[apksim] exit ").and_then(|l| l.split_once(" is not in the APK, which has it for ")) {
        return Some(other_processor(l.split(" only").next().unwrap_or("other")));
    }
    // `mprotect(PROT_WRITE|PROT_EXEC) refused in lib/arm64-v8a/libnode.so+0x224e81c (Permission denied): macOS …`. Some
    // apps get by without that memory, so it counts only when native code ended it all: by a signal, 128 and up.
    let native = status.parse::<u32>().is_ok_and(|n| n > 128) && line("[apksim] exit ").is_none();
    let lib = line("(PROT_WRITE|PROT_EXEC) refused in ").filter(|_| native)?.split_once(" refused in ")?.1.split(['+', ' ']).next()?.rsplit('/').next()?;
    let what = if lib == "libnode.so" { "the app runs Node.js inside" } else { "the app makes code as it runs" };
    Some(format!("{what} ({lib}), in a way macOS does not allow. It cannot run in apksim for now."))
}

/// Why apksim ended, from the last lines it printed and its `status N`. `None`: it did not fail.
pub fn why(output: &str) -> Option<String> {
    let (said, status) = output.trim_end().rsplit_once("status ").map(|(a, b)| (a, b.trim()))?;
    // 143: someone ended it with a plain `kill`.
    if matches!(status, "0" | "143") { return None; }
    if status == "127" { return Some("apksim was not found. Is it installed?".into()); }
    let lines: Vec<&str> = said.lines().map(str::trim_end).collect();
    let own = |l: &&str| l.strip_prefix("[apksim] ").map(str::to_owned);
    if let Some(why) = cannot_run(said, status) { return Some(why); }
    // `[apksim] exit 1: the launch failed: REASON` is the last word when there is one.
    let ended = lines.iter().rev().find_map(|l| Some(l.strip_prefix("[apksim] exit ")?.split_once(": ")?.1.to_owned()))
        .filter(|l| l != "native abort"); // what was said before it tells why
    // `the app crashed (FATAL EXCEPTION above)`: that is, two lines below `E/AndroidRuntime: FATAL EXCEPTION: main`.
    let crash = || lines.iter().rposition(|l| l.starts_with("Process: ")).and_then(|n| lines.get(n + 1)).filter(|l| !l.is_empty()).map(|l| format!("it crashed: {l}"));
    let ended = if ended.as_ref().is_some_and(|e| e.contains("FATAL EXCEPTION above)")) { crash().or(ended) } else { ended };
    let thrown = || lines.iter().rev().find_map(|l| Some(l.strip_prefix("Exception in thread ")?.split_once("\" ")?.1.to_owned()));
    let noise = |l: &str| !l.contains(char::is_alphanumeric) || l.starts_with([' ', '\t']) || l.ends_with(" ms") || l.starts_with("WARNING: ")
        || ["[apksim] control ", "[apksim] known gaps", "[apksim] gaps", "[apksim] saved ", "[apksim] translated ", "[apksim] exit ", "[apksim] loaded ", "<---"].iter().any(|p| l.starts_with(p));
    let last = || lines.iter().rev().find(|l| !noise(l)).map(|l| own(l).unwrap_or_else(|| (*l).to_owned()));
    let mut why = ended.or_else(thrown).or_else(last).unwrap_or_else(|| format!("apksim ended with status {status}"));
    // `java.io.FileNotFoundException: /a.apk (No such file or directory)`: the class says nothing to most people.
    for p in ["the launch failed: ", "java.io.IOException: ", "java.io.FileNotFoundException: ", "java.lang.IllegalStateException: ", "[apksim] ", "# "] {
        if let Some(rest) = why.strip_prefix(p) { why = rest.to_owned(); }
    }
    if why.chars().count() > 400 { why = why.chars().take(400).chain(['…']).collect(); }
    Some(why)
}
