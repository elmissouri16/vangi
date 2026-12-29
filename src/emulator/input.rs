//! Fingers and keys for an emulator, from the same control commands an apksim gets.

use super::wire::Out;

/// Of the ten fingers it knows: the first, the second, and the one that stands in for the wheel.
pub const FIRST: i64 = 0;
pub const SECOND: i64 = 1;
pub const WHEEL: i64 = 2;
/// Android takes this as a plain press.
const PRESSED: i64 = 1024;

type Point = (i32, i32);

/// Where a point of the picture is on the display, which knows only its own upright pixels. `turn`: how far the picture
/// is turned, in quarters; `size`: of the display.
pub fn upright((x, y): Point, turn: u8, (w, h): Point) -> Point {
    match turn { 1 => (w - 1 - y, x), 2 => (w - 1 - x, h - 1 - y), 3 => (y, h - 1 - x), _ => (x, y) }
}

/// Fingers at these places, or lifted from them.
pub fn touches(fingers: &[(i64, Point)], down: bool) -> Vec<u8> {
    fingers.iter().fold(Out::default(), |m, (id, (x, y))| {
        // Without the 1 at the end a finger held for two minutes is taken away.
        m.message(1, Out::default().int(1, (*x).into()).int(2, (*y).into()).int(3, *id).int(4, if down { PRESSED } else { 0 }).int(7, 1))
    }).0
}

/// A key pressed and let go, by its name on the web, or text typed.
pub fn key(name: &str) -> Vec<u8> { Out::default().int(2, 2).text(4, name).0 }
/// The same key held or let go: Control, for a shortcut.
pub fn hold(name: &str, down: bool) -> Vec<u8> { Out::default().int(2, if down { 0 } else { 1 }).text(4, name).0 }
pub fn text(t: &str) -> Vec<u8> { Out::default().text(5, t).0 }

/// What stands on the emulator's keyboard with Alt, and with Shift as well: a US keyboard with the letters of western
/// Europe (`qwerty2.kcm` in Android).
const ALT: [(char, &str); 30] = [('a', "áÁ"), ('e', "éÉ"), ('i', "íÍ"), ('o', "óÓ"), ('u', "úÚ"), ('q', "äÄ"), ('p', "öÖ"), ('y', "üÜ"), ('w', "åÅ"), ('l', "øØ"), ('z', "æÆ"), ('n', "ñÑ"),
    (',', "çÇ"), ('d', "ðÐ"), ('t', "þÞ"), ('s', "ß§"), ('c', "©¢"), ('r', "®"), ('m', "µ"), ('4', "¤£"), ('5', "€"), ('1', "¡¹"), ('2', "²"), ('3', "³"), ('/', "¿"), ('[', "«"), (';', "¶°"), ('=', "×÷"), ('-', "¥"), ('.', ".…")];
/// The accents that wait for their letter: the key, whether with Shift, and the letters without and with it.
const DEAD: [(char, bool, &str, &str); 5] = [('`', false, "aeiouAEIOU", "àèìòùÀÈÌÒÙ"), ('6', true, "aeiouAEIOU", "âêîôûÂÊÎÔÛ"), ('\'', true, "eiyEI", "ëïÿËÏ"), ('`', true, "aoAO", "ãõÃÕ"), ('\'', false, "yY", "ýÝ")];

/// A key with what is held.
#[derive(Clone, Debug, PartialEq)]
pub struct Stroke { pub alt: bool, pub shift: bool, pub key: char }

/// The keys that type a letter with an accent, or a sign that is not on every keyboard. `None`: there are none.
fn strokes(c: char) -> Option<Vec<Stroke>> {
    if let Some((key, shift)) = ALT.iter().find_map(|(key, has)| Some((*key, has.chars().position(|h| h == c)? == 1))) { return Some(vec![Stroke { alt: true, shift, key }]); }
    DEAD.iter().find_map(|(key, shift, plain, has)| {
        let letter = plain.chars().nth(has.chars().position(|h| h == c)?)?;
        Some(vec![Stroke { alt: true, shift: *shift, key: *key }, Stroke { alt: false, shift: letter.is_ascii_uppercase(), key: letter.to_ascii_lowercase() }])
    })
}

/// From Android 16 on, keys with Alt type nothing there, and what follows them can be lost. 15 has not been tried.
pub fn has_alt(android: &str) -> bool { android.split('.').next().and_then(|n| n.parse().ok()).is_some_and(|n: u32| n <= 14) }

/// What was to be typed, in one.
pub fn whole(parts: &[Typed]) -> String { parts.iter().fold(String::new(), |mut all, p| { match p { Typed::Text(t) => all.push_str(t), Typed::Keys(c, _) => all.push(*c) } all }) }

#[derive(Clone, Debug, PartialEq)]
pub enum Typed { Text(String), /** A letter and the keys for it, with Alt. */ Keys(char, Vec<Stroke>) }

/// How to type this. `None`: it has a letter that this keyboard has not.
pub fn typed(text: &str) -> Option<Vec<Typed>> {
    let mut out = vec![];
    for c in text.chars() {
        match (c, out.last_mut()) {
            (' '..='~', Some(Typed::Text(t))) => t.push(c),
            (' '..='~', _) => out.push(Typed::Text(c.into())),
            _ => out.push(Typed::Keys(c, strokes(c)?)),
        }
    }
    Some(out)
}

/// Android's name for a key, as the UI has it, in the emulator's words.
pub fn named(android: &str) -> Option<&'static str> {
    Some(match android {
        "ENTER" => "Enter",
        "DEL" => "Backspace",
        "DPAD_LEFT" => "ArrowLeft",
        "DPAD_RIGHT" => "ArrowRight",
        "DPAD_UP" => "ArrowUp",
        "DPAD_DOWN" => "ArrowDown",
        "TAB" => "Tab",
        "SPACE" => " ",
        "BACK" => "GoBack",
        "HOME" => "GoHome",
        "APP_SWITCH" => "AppSwitch",
        "POWER" => "Power",
        _ => return None,
    })
}

/// Keys that Android does not know on the emulator's keyboard: it has no name for them there, or another one, for the
/// key at the end of a line hangs up and turns the screen off. Android's own `input` presses these.
const OTHERS: [&str; 5] = ["FORWARD_DEL", "MOVE_HOME", "MOVE_END", "PAGE_UP", "PAGE_DOWN"];

/// What a command asks of the screen.
#[derive(Debug, PartialEq)]
pub enum Act { Fingers(Vec<(i64, Point)>, bool), Wheel(Point, f32), Key(&'static str), Other(&'static str), Type(Vec<Typed>), Paste(String) }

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
        "key" => OTHERS.iter().find(|k| **k == w[0]).map(|k| Act::Other(k)).or_else(|| named(w[0]).map(Act::Key)).ok_or_else(|| format!("the emulator does not know the key {}", w[0])),
        "back" => Ok(Act::Key("GoBack")),
        "home" => Ok(Act::Key("GoHome")),
        "recents" => Ok(Act::Key("AppSwitch")),
        "type" => Ok(typed(rest).map_or_else(|| Act::Paste(rest.to_owned()), Act::Type)),
        "paste" => Ok(Act::Paste(rest.to_owned())),
        _ => return None,
    })
}
