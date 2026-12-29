//! An emulator's log. There are many programs in it, so it is asked for one app's lines, by the app's user id: that
//! stays the same when the app starts again.

use std::net::TcpStream;
use std::time::Duration;

use crate::debug::Line;
use crate::manage::adb;

/// The most lines of everyone's log from before it was opened.
const BEFORE: usize = 5000;

#[derive(Clone, Debug, PartialEq)]
pub struct App { pub package: String, pub uid: u32 }

/// The app in front. Android's own, such as the home screen, count as none: an app that crashes leaves that in front.
pub fn front(server: u16, console: u16) -> Result<Option<App>, String> {
    const ASK: &str = r#"a=$(dumpsys activity activities 2>/dev/null | sed -n 's/.*ResumedActivity.* u[0-9]* \([^/ ]*\)\/.*/\1/p' | head -1); echo $a; [ -n "$a" ] && pm list packages -3 -U $a"#;
    Ok(named(&adb::shell(server, console, ASK)?))
}

/// `pm` lists every package with the name in its own.
fn named(said: &str) -> Option<App> {
    let package = said.lines().next()?.trim();
    let uid = said.lines().find_map(|l| l.strip_prefix("package:")?.strip_prefix(package)?.strip_prefix(" uid:")?.split(',').next()?.trim().parse().ok())?;
    let plain = package.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'));
    plain.then(|| App { package: package.to_owned(), uid })
}

/// The log as it is written, and what there was before: what came after the line with this time, if there is one.
pub fn open(server: u16, console: u16, of: Option<&App>, after: u64) -> Result<TcpStream, String> {
    adb::transport(server, console, &format!("shell:{}", line(of, after)), Duration::from_secs(20))
}

fn line(of: Option<&App>, after: u64) -> String {
    // `logcat` counts back over every program's lines before it picks out the app's: of a busy phone's last thousands
    // only a few are the app's. So one app's log is asked for from a time, long before any line.
    let after = if after == 0 && of.is_some() { 1_000_000_000 } else { after };
    let from = if after > 0 { format!("{}.{:09}", after / 1_000_000_000, after % 1_000_000_000) } else { BEFORE.to_string() };
    let all = format!("exec logcat -v epoch -v nsec -T {from}");
    match of {
        None => all,
        // Before Android 13 only one run of an app can be asked for.
        Some(App { package, uid }) => format!("if logcat --help 2>&1 | grep -q -e --uid; then {all} --uid={uid}; else {all} --pid=$(pidof -s {package}); fi"),
    }
}

/// `  1798483838.250339149  1738  1739 I Tag     : message`
pub fn parse(raw: &str) -> Option<Line> {
    let mut rest = raw;
    let mut word = || { let (w, r) = rest.trim_start().split_once(' ')?; rest = r; Some(w) };
    let (secs, nanos) = word()?.split_once('.')?;
    let nanos = secs.parse::<u64>().ok()?.checked_mul(1_000_000_000)? + format!("{nanos:0<9}").get(..9)?.parse::<u64>().ok()?;
    let _pid: u32 = word()?.parse().ok()?;
    let tid = word()?.parse().ok()?;
    let level = word().filter(|l| matches!(*l, "V" | "D" | "I" | "W" | "E" | "F"))?.as_bytes()[0];
    let (tag, msg) = rest.split_once(": ").or_else(|| Some((rest.strip_suffix(':')?, "")))?;
    Some(Line { level, nanos, tid, tag: tag.trim_end().to_owned(), msg: crate::debug::cut(msg) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_of_logcat_is_read() {
        let l = parse("         1798483838.250339149  1738  1739 I ksim.composeapp: Late-enabling: -Xcheck:jni").unwrap();
        assert_eq!((l.level, l.nanos, l.tid, l.tag.as_str(), l.msg.as_str()), (b'I', 1798483838250339149, 1739, "ksim.composeapp", "Late-enabling: -Xcheck:jni"));
        let l = parse("1798483838.250  1 2 E AndroidRuntime  : \tat a.B.c(B.kt:1)").unwrap();
        assert_eq!((l.nanos, l.tag.as_str(), l.msg.as_str()), (1798483838250000000, "AndroidRuntime", "\tat a.B.c(B.kt:1)"));
        assert_eq!(parse("1.000000001 1 2 D Tag:").unwrap().msg, "");
        for not in ["--------- beginning of main", "", "logcat: unknown option", "1798483838.1 a b I x: y"] { assert_eq!(parse(not), None, "{not}"); }
    }

    #[test]
    fn the_app_in_front_is_named_exactly() {
        let one = |said| named(said).map(|a| (a.package, a.uid));
        assert_eq!(one("a.b\npackage:a.b.debug uid:10111\npackage:a.b uid:10112\n"), Some(("a.b".into(), 10112)));
        assert_eq!((one("com.android.launcher3\n"), one("\n"), one("")), (None, None, None));
        assert_eq!(one("$(reboot)\npackage:$(reboot) uid:1\n"), None);
    }

    #[test]
    fn it_goes_on_after_the_last_line() {
        assert_eq!(line(None, 0), "exec logcat -v epoch -v nsec -T 5000");
        assert_eq!(line(None, 1798483838000000009), "exec logcat -v epoch -v nsec -T 1798483838.000000009");
        let app = App { package: "a.b".into(), uid: 10112 };
        assert!(line(Some(&app), 1798483838000000009).contains("logcat -v epoch -v nsec -T 1798483838.000000009 --uid=10112; else "));
        // All of the app's lines, not those among the last of everyone's.
        assert!(line(Some(&app), 0).contains("logcat -v epoch -v nsec -T 1.000000000 --uid=10112; else ") && !line(Some(&app), 0).contains("5000"));
    }
}
