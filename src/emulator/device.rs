//! What a phone has besides its screen: which way up it is held, its battery, where it is, and its clipboard.
//! The commands are this app's own words for them: apksim has none of its own for these.

use std::time::{Duration, Instant};

use super::grpc::Fail;
use super::wire::{In, Out};
use super::{Emulator, held, input};
use crate::manage::adb;
use crate::model::Dev;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Battery { pub level: u8, pub charging: bool }

/// The ways to hold it, by the quarters its picture is then turned.
pub const TURNS: [(&str, u8); 3] = [("upright", 0), ("left", 1), ("right", 3)];

/// An app has copied within this time, or there was nothing to copy. It takes about 25 ms, and more in a busy app.
const COPIED: Duration = Duration::from_millis(1000);
/// An app reads the clipboard only when it gets to the shortcut: changed again before then, the next text is pasted
/// twice. Android notes when apps read it. This is how long to wait for that, and how long where it does not say.
const PASTED: (Duration, Duration) = (Duration::from_millis(1500), Duration::from_millis(250));
/// Some apps put a paste into the text as it was a moment ago. So it keeps this far from the keys before it, and those
/// after it that far from when it was read.
const APART: (Duration, Duration) = (Duration::from_millis(120), Duration::from_millis(50));
/// Android hands texts on in one piece of memory, which is no larger than this by far.
pub const MOST: usize = 200_000;

const ROTATION: i64 = 1;

impl Emulator {
    /// `None`: a command of another kind.
    pub(super) fn set(&self, cmd: &str) -> Option<Result<String, Fail>> {
        let (verb, rest) = cmd.split_once(' ').unwrap_or((cmd, ""));
        let odd = || Fail::Status(3, format!("not understood: {cmd}"));
        let ok = |r: Result<(), Fail>| r.map(|()| "ok".to_owned());
        Some(match verb {
            "rotate" => ok(TURNS.iter().find(|t| t.0 == rest).ok_or_else(odd).and_then(|t| self.turn(t.1))),
            "battery" => ok(match rest.strip_prefix("charging ") {
                Some(on) => self.battery(|b| b.charging = on == "on"),
                None => rest.parse().ok().filter(|n| *n <= 100).ok_or_else(odd).and_then(|n| self.battery(|b| b.level = n)),
            }),
            "location" => ok(place(rest).ok_or_else(odd).and_then(|(lat, lon)| self.call("setGps", &Out::default().double(2, lat).double(3, lon).int(7, 8).0).map(drop))),
            "clipboard" => self.clipboard(),
            "copy" => self.copy("c"),
            "cut" => self.copy("x"),
            "select-all" => ok(self.chord("a")),
            "undo" => ok(self.chord("z")),
            _ => return None,
        })
    }

    /// As its sensors would feel it. Android turns the app if that can be turned.
    fn turn(&self, quarters: u8) -> Result<(), Fail> {
        let angle = match quarters { 1 => 90.0, 3 => -90.0, _ => 0.0 };
        self.call("setPhysicalModel", &Out::default().int(1, ROTATION).message(3, Out::default().floats(1, &[0.0, 0.0, angle])).0).map(drop)
    }

    fn battery(&self, change: impl Fn(&mut Battery)) -> Result<(), Fail> {
        let was = self.call("getBattery", &[])?;
        let mut b = battery(&was);
        change(&mut b);
        let (charger, status) = match b { Battery { charging: false, .. } => (0, 2), Battery { level: 100, .. } => (1, 4), _ => (1, 1) };
        self.call("setBattery", &Out::default().int(1, 1).int(2, 1).int(3, charger).int(4, b.level.into()).int(5, In::int(&was, 5) as i64).int(6, status).0).map(drop)
    }

    /// What of it is set, as the emulator says.
    pub(super) fn device(&self) -> Result<Dev, Fail> {
        let (b, g) = (self.call("getBattery", &[])?, self.call("getGps", &[])?);
        // A television has none.
        let battery = (In::int(&b, 1) != 0).then(|| battery(&b));
        Ok(Dev { battery, place: Some((In::double(&g, 2), In::double(&g, 3))), ..Dev::default() })
    }

    /// A letter with Control held.
    fn chord(&self, key: &str) -> Result<(), Fail> {
        self.settled();
        self.with_held(&["Control"], key)
    }

    pub(super) fn with_held(&self, held: &[&str], key: &str) -> Result<(), Fail> {
        let mut r = held.iter().try_for_each(|h| self.call("sendKey", &input::hold(h, true)).map(drop));
        if r.is_ok() { r = self.call("sendKey", &input::key(key)).map(drop); }
        // Never left held: every key after it would be a shortcut.
        held.iter().rev().fold(r, |r, h| self.call("sendKey", &input::hold(h, false)).map(drop).and(r))
    }

    fn clipboard(&self) -> Result<String, Fail> { self.call("getClipboard", &[]).map(|b| String::from_utf8_lossy(In::bytes(&b, 1)).into_owned()) }
    fn put(&self, text: &str) -> Result<(), Fail> {
        self.settled();
        self.call("setClipboard", &Out::default().text(1, text).0).map(drop)
    }

    /// Waits until the app in front has read what was last pasted. A key that comes before that may be lost: some
    /// apps put the text in where the field was when the shortcut came.
    pub(super) fn settled(&self) {
        let Some(since) = held(&self.pasted).take() else { return };
        while since.elapsed() < PASTED.0 {
            let said = adb::shell(adb::server(), self.of.port, "dumpsys appops --op READ_CLIPBOARD").unwrap_or_default();
            match last_read(&said) {
                Some(ago) if ago <= since.elapsed() => return std::thread::sleep(APART.1),
                None if since.elapsed() >= PASTED.1 => return,
                _ => std::thread::sleep(Duration::from_millis(10)),
            }
        }
    }

    pub(super) fn paste(&self, text: &str) -> Result<(), Fail> {
        if text.is_empty() { return Ok(()); }
        self.put(text)?;
        if let Some(at) = *held(&self.typed) { std::thread::sleep(APART.0.saturating_sub(at.elapsed())); }
        self.chord("v")?;
        *held(&self.pasted) = Some(Instant::now());
        Ok(())
    }

    /// What the app in front copies when asked to: nothing, if nothing is selected.
    fn copy(&self, key: &str) -> Result<String, Fail> {
        // Emptied first, for the same text copied again looks like none copied.
        let had = self.clipboard()?;
        self.put("")?;
        self.chord(key)?;
        let end = Instant::now() + COPIED;
        while Instant::now() < end {
            let now = self.clipboard()?;
            if !now.is_empty() { return Ok(now); }
            std::thread::sleep(Duration::from_millis(15));
        }
        self.put(&had).map(|()| String::new())
    }
}

fn battery(b: &[u8]) -> Battery { Battery { level: In::int(b, 4).min(100) as u8, charging: matches!(In::int(b, 6), 1 | 4) } }

/// How long ago an app in front last read the clipboard: `Access: [top-s] 2026-12-28 20:14:12.114 (-1s366ms)`.
fn last_read(said: &str) -> Option<Duration> {
    said.lines().filter_map(|l| ago(l.trim().strip_prefix("Access: [top")?.rsplit_once("(-")?.1.strip_suffix(')')?)).min()
}

/// `1m2s366ms`
fn ago(said: &str) -> Option<Duration> {
    let (mut all, mut rest) = (0u64, said);
    while !rest.is_empty() {
        let digits = rest.find(|c: char| !c.is_ascii_digit())?;
        let unit = rest[digits..].find(|c: char| c.is_ascii_digit()).map_or(rest.len(), |n| digits + n);
        let ms = match &rest[digits..unit] { "ms" => 1, "s" => 1000, "m" => 60_000, "h" => 3_600_000, "d" => 86_400_000, _ => return None };
        all += rest[..digits].parse::<u64>().ok()? * ms;
        rest = &rest[unit..];
    }
    Some(Duration::from_millis(all))
}

/// `48.8584, 2.2945`, as maps give it.
pub fn place(typed: &str) -> Option<(f64, f64)> {
    let mut n = typed.split([',', ' ', ';']).filter(|w| !w.is_empty()).map(|w| w.trim_end_matches('°').parse::<f64>().ok());
    let (lat, lon) = (n.next()??, n.next()??);
    (n.next().is_none() && lat.abs() <= 90.0 && lon.abs() <= 180.0).then_some((lat, lon))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_look_at_the_clipboard_is_that_of_the_app_in_front() {
        let said = "    Package com.android.inputmethod:\n      READ_CLIPBOARD (allow): \n        null=[\n          Access: [bg-s] 2026-12-28 20:14:12.114 (-3ms)\n        ]\n    Package a.b:\n\
                      Access: [top-s] 2026-12-28 20:14:12.114 (-41s648ms)\n          Access: [top-tpd] 2026-12-28 20:14:12.114 (-1h0m2s5ms)\n";
        assert_eq!(last_read(said), Some(Duration::from_millis(41_648)));
        assert_eq!((last_read("Unknown option"), ago("1h0m2s5ms"), ago("soon")), (None, Some(Duration::from_millis(3_602_005)), None));
    }
}
