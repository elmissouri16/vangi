//! Fingers and keys for an emulator, from the same control commands an apksim gets.

use super::wire::Out;

/// Of the ten fingers it knows: the first, the second, and the one that stands in for the wheel.
pub const FIRST: i64 = 0;
pub const SECOND: i64 = 1;
pub const WHEEL: i64 = 2;
/// Android takes this as a plain press.
const PRESSED: i64 = 1024;

type Point = (i32, i32);

/// Fingers at these places, or lifted from them.
pub fn touches(fingers: &[(i64, Point)], down: bool) -> Vec<u8> {
    fingers.iter().fold(Out::default(), |m, (id, (x, y))| {
        // Without the 1 at the end a finger held for two minutes is taken away.
        m.message(1, Out::default().int(1, (*x).into()).int(2, (*y).into()).int(3, *id).int(4, if down { PRESSED } else { 0 }).int(7, 1))
    }).0
}

/// A key pressed and let go, by its name on the web, or text typed.
pub fn key(name: &str) -> Vec<u8> { Out::default().int(2, 2).text(4, name).0 }
pub fn text(t: &str) -> Vec<u8> { Out::default().text(5, t).0 }

/// Android's name for a key, as the UI has it, in the emulator's words.
pub fn named(android: &str) -> Option<&'static str> {
    Some(match android {
        "ENTER" => "Enter",
        "DEL" => "Backspace",
        "FORWARD_DEL" => "Delete",
        "DPAD_LEFT" => "ArrowLeft",
        "DPAD_RIGHT" => "ArrowRight",
        "DPAD_UP" => "ArrowUp",
        "DPAD_DOWN" => "ArrowDown",
        "MOVE_HOME" => "Home",
        "MOVE_END" => "End",
        "PAGE_UP" => "PageUp",
        "PAGE_DOWN" => "PageDown",
        "TAB" => "Tab",
        "SPACE" => " ",
        "BACK" => "GoBack",
        "HOME" => "GoHome",
        "APP_SWITCH" => "AppSwitch",
        "POWER" => "Power",
        _ => return None,
    })
}

/// What a command asks of the screen.
#[derive(Debug, PartialEq)]
pub enum Act { Fingers(Vec<(i64, Point)>, bool), Wheel(Point, f32), Key(&'static str), Text(String) }

/// `None`: a command that is not input. `Err`: one the emulator cannot do.
pub fn parse(cmd: &str) -> Option<Result<Act, String>> {
    let (verb, rest) = cmd.split_once(' ').unwrap_or((cmd, ""));
    let w: Vec<&str> = rest.split(' ').collect();
    let at = |i: usize| Some((w.get(i)?.parse().ok()?, w.get(i + 1)?.parse().ok()?));
    let odd = || Err(format!("not understood: {cmd}"));
    Some(match verb {
        "touch" => match (w[0], at(1), at(4)) {
            ("move", Some(a), Some(b)) => Ok(Act::Fingers(vec![(FIRST, a), (SECOND, b)], true)),
            ("down" | "move", Some(a), None) => Ok(Act::Fingers(vec![(FIRST, a)], true)),
            ("second-down", Some(b), None) => Ok(Act::Fingers(vec![(SECOND, b)], true)),
            ("second-up", Some(b), None) => Ok(Act::Fingers(vec![(SECOND, b)], false)),
            // It has no way to take a finger back, so that is a lift too.
            ("up", Some(a), None) => Ok(Act::Fingers(vec![(FIRST, a)], false)),
            ("cancel", Some(a), None) => Ok(Act::Fingers(vec![(SECOND, a), (FIRST, a)], false)),
            _ => odd(),
        },
        "wheel" => match (at(0), w.get(2).and_then(|n| n.parse().ok())) { (Some(p), Some(n)) => Ok(Act::Wheel(p, n)), _ => odd() },
        "key" => named(w[0]).map(Act::Key).ok_or_else(|| format!("the emulator does not know the key {}", w[0])),
        "back" => Ok(Act::Key("GoBack")),
        "home" => Ok(Act::Key("GoHome")),
        "recents" => Ok(Act::Key("AppSwitch")),
        "type" if rest.chars().all(|c| matches!(c, ' '..='~')) => Ok(Act::Text(rest.to_owned())),
        "type" => Err("The emulator’s keyboard types only plain English letters, digits and signs".into()),
        _ => return None,
    })
}
