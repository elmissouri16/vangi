//! The tools an assistant has: their names, what they take, and what they do on a phone.

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};

use super::phones::{self, Loads, Phone, TAKEN};
use super::screen::{self, Point, Seen};
use super::{Call, base64, held};
use crate::ctl::Backend;
use crate::manage::{launch, refused};
use crate::model::{Instance, custom_size, read_info};

/// What a call gives back.
pub struct Answer { pub text: String, /** A PNG. */ pub picture: Option<Vec<u8>> }
impl From<String> for Answer { fn from(text: String) -> Self { Answer { text, picture: None } } }

/// What is kept from one call to the next.
pub struct Desk {
    pub b: Arc<dyn Backend>,
    seen: Mutex<HashMap<String, Arc<Mutex<Seen>>>>,
    pub loads: Loads,
    /// Held while a simulator is started, by the name of its file.
    turns: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// Why simulators that were opened here have ended, the newest last.
    pub falls: Arc<Mutex<Vec<(String, String)>>>,
}

impl Desk {
    pub fn new(b: Arc<dyn Backend>) -> Desk { Desk { b, seen: Mutex::default(), loads: Loads::default(), turns: Mutex::default(), falls: Arc::default() } }
    /// Works with what was last seen of a phone. One at a time.
    pub fn seen<T>(&self, id: &str, f: impl FnOnce(&mut Seen) -> T) -> T {
        let s = held(&self.seen).entry(id.to_owned()).or_default().clone();
        let r = f(&mut held(&s));
        r
    }
    pub fn turn(&self, file: &str) -> Arc<Mutex<()>> { held(&self.turns).entry(file.to_owned()).or_default().clone() }
    pub fn forget(&self, id: &str) { held(&self.seen).remove(id); }
    pub fn fell(&self, id: &str) -> Option<String> { held(&self.falls).iter().rev().find(|f| f.0.eq_ignore_ascii_case(id)).map(|f| f.1.clone()) }
    pub fn last_fall(&self) -> Option<String> { held(&self.falls).last().map(|f| format!("{}: {}", f.0, f.1)) }
}

/// What a call was given. Its names have been checked.
pub struct Args(Map<String, Value>);

impl Args {
    pub fn has(&self, k: &str) -> bool { self.0.get(k).is_some_and(|v| !v.is_null()) }
    pub fn text(&self, k: &str) -> Result<Option<&str>, String> {
        match self.0.get(k) { None | Some(Value::Null) => Ok(None), Some(Value::String(s)) if s.trim().is_empty() => Ok(None), Some(Value::String(s)) => Ok(Some(s)), _ => Err(format!("{k} has to be a text")) }
    }
    pub fn need(&self, k: &str) -> Result<&str, String> { self.text(k)?.ok_or_else(|| format!("{k} is missing")) }
    pub fn flag(&self, k: &str) -> Result<bool, String> { match self.0.get(k) { None | Some(Value::Null) => Ok(false), Some(Value::Bool(b)) => Ok(*b), _ => Err(format!("{k} has to be true or false")) } }
    pub fn number(&self, k: &str) -> Result<Option<f64>, String> { match self.0.get(k) { None | Some(Value::Null) => Ok(None), Some(v) => v.as_f64().map(Some).ok_or_else(|| format!("{k} has to be a number")) } }
    fn count(&self, k: &str, usual: u32, most: u32) -> Result<u32, String> {
        match self.number(k)? { None => Ok(usual), Some(n) if n >= 1.0 && n <= f64::from(most) => Ok(n as u32), Some(_) => Err(format!("{k} can be 1 to {most}")) }
    }
    /// A value as it would be typed: assistants write `15` for `"15"`.
    fn value(&self, k: &str) -> Result<String, String> {
        match self.0.get(k) { Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.trim().to_owned()), Some(v @ (Value::Number(_) | Value::Bool(_))) => Ok(v.to_string()), _ => Err(format!("{k} is missing")) }
    }
}

/// What a tool does to things: assistants ask their user before some.
#[derive(Clone, Copy, PartialEq)]
enum Does { Looks, Acts, /** Something may be lost. */ Ends }

type Run = fn(&Desk, &Args, &Call) -> Result<Answer, String>;
pub struct Tool { pub name: &'static str, title: &'static str, about: String, does: Does, takes: Value, needs: &'static [&'static str], run: Run }

impl Tool {
    pub fn run(&self, desk: &Desk, args: Map<String, Value>, call: &Call) -> Result<Answer, String> {
        let known = self.takes.as_object().expect("an object");
        if let Some(k) = args.keys().find(|k| !known.contains_key(*k)) {
            return Err(format!("{} takes no {k:?}. It takes: {}", self.name, known.keys().cloned().collect::<Vec<_>>().join(", ")));
        }
        (self.run)(desk, &Args(args), call)
    }

    fn told(&self) -> Value {
        json!({ "name": self.name, "title": self.title, "description": self.about,
            "inputSchema": { "type": "object", "properties": self.takes, "required": self.needs, "additionalProperties": false },
            "annotations": { "title": self.title, "readOnlyHint": self.does == Does::Looks, "destructiveHint": self.does == Does::Ends, "openWorldHint": self.name == "get_android" } })
    }
}

static TOOLS: LazyLock<Vec<Tool>> = LazyLock::new(tools);
pub fn list() -> Vec<Value> { TOOLS.iter().map(Tool::told).collect() }
pub fn named(name: &str) -> Option<&'static Tool> { TOOLS.iter().find(|t| t.name == name) }

const KEYS: [&str; 14] = ["back", "home", "recents", "app", "enter", "delete", "tab", "space", "up", "down", "left", "right", "lock", "unlock"];
const SETTINGS: &str = "Both kinds of phone: \
appearance dark|light; text_size 0.85 to 2; rotation portrait|landscape; network online|offline. \
Simulator only: network 3g|lossy; language fr-FR; time_zone Asia/Tokyo; device phone|tablet|tv|watch|galaxy-s25|… or a size such as 412x915; \
animations on|off; memory low|critical (warns the app); permission allow|deny (answers what the app is asking), or grant CAMERA, revoke CAMERA, reset; \
process_death now (ends the app in the background and brings it back). \
Emulator only: battery 0 to 100; charging on|off; location 48.8584, 2.2945.";

fn tools() -> Vec<Tool> {
    let phone = || json!({ "type": "string", "description": "id from `phones`; may be left out while only one is running" });
    let of = |more: Value| { let mut all = json!({ "phone": phone() }); all.as_object_mut().expect("an object").extend(more.as_object().expect("an object").clone()); all };
    let words = |about: &str| json!({ "type": "string", "description": about });
    let yes = |about: &str| json!({ "type": "boolean", "description": about });
    let whole = |about: &str| json!({ "type": "integer", "description": about });
    let choice = |all: &[&str]| json!({ "type": "string", "enum": all });
    let tool = |name, title, does, about: &str, takes, needs, run| Tool { name, title, about: about.to_owned(), does, takes, needs, run };
    vec![
        tool("phones", "List phones", Does::Looks, "Lists the phones that are running, simulators and Google's emulators, and the virtual devices that are off.", json!({}), &[], |d, _, _| phones::list(d)),
        tool("open_app", "Open an app", Does::Ends, "Opens an APK, APKS, XAPK or APKM file from this Mac and answers with what is on its screen. Without `phone` it opens in a new simulator. \
            With a running simulator's id, that one is closed and the app takes its place: use this to try a new build. With a virtual device's id it is installed there, and the device is started if it is off.",
            json!({ "path": words("whole path of the file"), "phone": words("a simulator to take the place of, or a virtual device; left out: a new simulator"),
                "device": words("simulator only: phone (usual), tablet, tv, watch, galaxy-s25, … or a size in dp such as 412x915"), "appearance": choice(&["dark", "light"]), "language": words("simulator only: such as fr-FR"),
                "permissions": json!({ "type": "string", "enum": ["grant", "deny"], "description": "simulator only: answer every permission request so; left out, the app asks" }),
                "fresh": yes("simulator only: erase what the app stored before, as if newly installed"),
                "replace_installed": yes("emulator only: if another build is in the way, remove it and all it has stored. Only after the user agreed") }), &["path"], phones::open),
        tool("start_phone", "Start a phone", Does::Acts, "Starts a virtual device in Google's emulator and waits until its Android is up: seconds, or a minute the first time.", json!({ "phone": words("id from `phones`") }), &["phone"], phones::start_phone),
        tool("quit_phone", "Close a phone", Does::Ends, "Closes a running phone. Only for those that you opened, unless the user asks for it.", json!({ "phone": words("id from `phones`") }), &["phone"], |d, a, _| phones::quit(d, a)),
        tool("screen", "Read the screen", Does::Looks, "What is on the screen, a line for each thing: ref, \"text\", then what it is (tap, field, slider and where it stands, scrolls, on, off, selected, disabled), and the row it is in. Can wait for a text first. Cheaper than a screenshot.",
            of(json!({ "find": words("only lines with this in them"), "wait_for": words("wait until this text is on the screen"), "gone": yes("wait until it is gone instead"), "seconds": whole("the longest to wait, usually 10") })), &[], look),
        tool("screenshot", "Take a screenshot", Does::Looks, "A picture of the screen. Positions in it are what x and y mean in tap and swipe.", of(json!({ "size": whole("the longer side in pixels, usually 1000") })), &[], picture),
        tool("tap", "Tap", Does::Acts, "Taps something by its ref or its text, or a place by x and y in the last screenshot. Answers with what changed: + new, ~ different, - gone.",
            of(json!({ "ref": words("such as c12, from the last answer"), "text": words("what stands on it"), "x": whole("in the last screenshot"), "y": whole("in the last screenshot"), "hold": yes("a long press"), "times": whole("2 is a double tap") })), &[], tap),
        tool("type_text", "Type", Does::Acts, "Types into the field that has the focus, or into one named by `ref` or `into`. Never for passwords.",
            of(json!({ "text": words("what to type; a line break presses Enter"), "ref": words("the field, by its ref"), "into": words("the field, by the text on it"), "replace": yes("empty the field first"), "enter": yes("press Enter at the end") })), &["text"], write),
        tool("swipe", "Swipe or scroll", Does::Acts, "Moves a finger over the screen. up shows what is further down. Starts in the middle, or on something, such as a list or a wheel, or goes from x, y to to_x, to_y of the last screenshot.",
            of(json!({ "direction": choice(&["up", "down", "left", "right"]), "ref": words("start on this"), "text": words("start on what says this, or on the slider of this name"), "x": whole(""), "y": whole(""), "to_x": whole(""), "to_y": whole("") })), &[], swipe),
        tool("press", "Press a key", Does::Acts, "Presses a key. app brings the app back from the home screen; delete is Backspace.", of(json!({ "key": choice(&KEYS), "times": whole("1 to 50") })), &["key"], press),
        tool("change_setting", "Change a setting", Does::Acts, &format!("Changes how the phone is set. {SETTINGS}"),
            of(json!({ "setting": choice(&["appearance", "text_size", "rotation", "network", "language", "time_zone", "device", "animations", "memory", "permission", "process_death", "battery", "charging", "location"]), "value": words("see above") })), &["setting", "value"], change),
        tool("phone_info", "Look at the settings", Does::Looks, "How a phone is set: screen, appearance, text size, language, time zone, network, permissions, battery, location.", of(json!({})), &[], info),
        tool("open_link", "Open a link", Does::Acts, "Opens a link in the phone, such as myapp://item/5 or an https address that the app takes.", of(json!({ "url": words("") })), &["url"], link),
        tool("logs", "Read the log", Does::Looks, "The last lines of the app's log, crashes included.", of(json!({ "lines": whole("1 to 500, usually 60"), "find": words("only lines with this in them"), "level": json!({ "type": "string", "enum": ["info", "warning", "error"], "description": "this and worse" }) })), &[], logs),
        tool("android_versions", "Android versions", Does::Looks, "The Android versions on this Mac for Google's emulator, downloads under way, and what else Google has.",
            json!({ "available": yes("also list what can be downloaded"), "find": words("of these only what has this in it, such as Android 14") }), &[], |d, a, _| phones::versions(d, a)),
        tool("get_android", "Download an Android version", Does::Acts, "Downloads an Android version from Google, 1 to 2.5 GB, which takes 5 to 10 GB on the disk. Ask the user first. It answers at once and goes on in the background.",
            json!({ "version": words("as android_versions lists it, such as android-36/google_apis/arm64-v8a") }), &["version"], |d, a, _| phones::get(d, a)),
        tool("make_phone", "Make a virtual device", Does::Acts, &format!("Makes a new virtual device from an Android version that is on this Mac. Models: {}.", phones::models()),
            json!({ "name": words("what to call it"), "version": words("as android_versions lists it; left out, the newest that is here"), "model": words("usually Pixel 9") }), &["name"], |d, a, _| phones::make(d, a)),
    ]
}

// ── on a phone ─────────────────────────────────────────────────────────────

/// Something is done to a phone and said how it went.
fn tell(b: &dyn Backend, i: &Instance, cmd: &str) -> Result<String, String> {
    b.command(i.port, cmd).map_err(|e| if refused(&e) { TAKEN.into() } else { e })
}

/// Waits until it stands still. Android's own way of reading an emulator's screen waits by itself.
fn settle(b: &dyn Backend, i: &Instance) { if i.emulated { std::thread::sleep(Duration::from_millis(200)) } else { rest(b, i.port, Duration::from_secs(3), Duration::from_millis(500)).ok(); } }

/// Waits until a simulator's picture stands still or, for some apps never do, until what can be read on it has been the same for `calm`.
/// At most for `most`, which is no error.
pub fn rest(b: &dyn Backend, port: u16, most: Duration, calm: Duration) -> Result<(), String> {
    let begun = Instant::now();
    let (mut last, mut since) = (String::new(), begun);
    loop {
        match b.command(port, "settle 300 250") { Err(e) if e.contains("not settled") => {} other => return other.map(drop) }
        let now = b.command(port, "ui find visible=true limit=2000")?;
        // Nothing to read may be a picture before the first page.
        let says = ["\"text\":\"", "\"desc\":\""].iter().any(|k| now.split(k).skip(1).any(|t| !t.starts_with('"')));
        if now != last { (last, since) = (now, Instant::now()); } else if says && since.elapsed() >= calm { return Ok(()); }
        if begun.elapsed() >= most { return Ok(()); }
    }
}

/// Reads the screen and tells all of it.
pub fn whole(b: &dyn Backend, i: &Instance, s: &mut Seen) -> Result<String, String> {
    let front = s.read(b, i)?;
    Ok(format!("In front: {front}\n{}", s.list(None)))
}

/// A running phone, with what was last seen of it.
fn on<T>(desk: &Desk, a: &Args, f: impl FnOnce(&Phone, &Instance, &mut Seen) -> Result<T, String>) -> Result<T, String> {
    let (p, i) = phones::meant(desk, a.text("phone")?)?;
    let done = desk.seen(&p.id, |s| f(&p, &i, s));
    // One that has gone meanwhile did not just fail to answer.
    if done.is_err() && !i.emulated && !desk.b.instances().iter().any(|n| n.pid == i.pid) {
        // Why comes a moment later than the end.
        for _ in 0..20 { if desk.fell(&p.id).is_some() { break; } std::thread::sleep(Duration::from_millis(100)); }
        return Err(format!("The app has ended, and {} with it: {}", p.id, desk.fell(&p.id).unwrap_or_else(|| "it was closed, or it crashed".into())));
    }
    done
}

/// Does something and tells what it changed on the screen.
fn act(desk: &Desk, a: &Args, f: impl FnOnce(&dyn Backend, &Instance, &mut Seen) -> Result<String, String>) -> Result<Answer, String> {
    let b = &*desk.b;
    on(desk, a, |_, i, s| {
        let did = f(b, i, s)?;
        settle(b, i);
        let old = std::mem::take(&mut s.nodes);
        // It is done, so what comes now is no failure: it would be done again.
        let front = match s.read_after(b, i, &old) {
            Ok(front) => front,
            Err(e) if i.emulated || b.instances().iter().any(|n| n.pid == i.pid) => return Ok(format!("{did} {e}").into()),
            Err(e) => return Err(e),
        };
        Ok(format!("{did} In front: {front}\n{}", s.since(&old)).into())
    })
}

impl Seen {
    /// As `read`, with what there was before for the names.
    fn read_after(&mut self, b: &dyn Backend, i: &Instance, old: &[screen::Node]) -> Result<String, String> {
        self.nodes = old.to_vec();
        self.read(b, i)
    }
}

/// Where a place in the last screenshot is on the screen.
fn place(s: &Seen, x: f64, y: f64) -> Result<Point, String> {
    let (kx, ky) = s.scale.ok_or("x and y are places in the last screenshot: take one first, or tap by ref or text.")?;
    if x < 0.0 || y < 0.0 { return Err("x and y start at 0".into()); }
    Ok(((x as f32 * kx) as i32, (y as f32 * ky) as i32))
}

/// Where the finger goes, if anything says so. What is named is looked for on the screen as it is now.
fn target(b: &dyn Backend, i: &Instance, s: &mut Seen, id: Option<&str>, text: Option<&str>, at: (Option<f64>, Option<f64>)) -> Result<Option<Point>, String> {
    match (id.or(text), at) {
        (Some(_), _) => {
            s.read(b, i)?;
            // Its places are those of the screen as it is turned now. An emulator learns which way that is only from a picture.
            if i.emulated { b.screenshot(i).ok(); }
            s.find(id, text).map(Some)
        }
        (None, (Some(x), Some(y))) => place(s, x, y).map(Some),
        (None, (None, None)) => Ok(None),
        _ => Err("x and y go together".into()),
    }
}

fn finger(b: &dyn Backend, i: &Instance, (x, y): Point, hold: bool) -> Result<(), String> {
    if !i.emulated && !hold { return tell(b, i, &format!("tap {x} {y}")).map(drop); }
    tell(b, i, &format!("touch down {x} {y}"))?;
    std::thread::sleep(Duration::from_millis(if hold { 800 } else { 60 }));
    tell(b, i, &format!("touch up {x} {y}")).map(drop)
}

fn tap(desk: &Desk, a: &Args, _: &Call) -> Result<Answer, String> {
    let (id, text, at, hold, times) = (a.text("ref")?, a.text("text")?, (a.number("x")?, a.number("y")?), a.flag("hold")?, a.count("times", 1, 10)?);
    act(desk, a, |b, i, s| {
        let p = target(b, i, s, id, text, at)?.ok_or("Say what to tap: ref, text, or x and y.")?;
        for n in 0..times { if n > 0 { std::thread::sleep(Duration::from_millis(100)); } finger(b, i, p, hold)?; }
        Ok(if hold { "Held." } else { "Tapped." }.into())
    })
}

fn write(desk: &Desk, a: &Args, _: &Call) -> Result<Answer, String> {
    let (id, into, replace, enter) = (a.text("ref")?, a.text("into")?, a.flag("replace")?, a.flag("enter")?);
    let text = a.0.get("text").and_then(Value::as_str).ok_or("text is missing")?;
    if text.chars().any(|c| c.is_control() && !matches!(c, '\n' | '\t')) { return Err("text has characters in it that no keyboard types".into()); }
    act(desk, a, |b, i, s| {
        if let Some(p) = target(b, i, s, id, into, (None, None))? { finger(b, i, p, false)?; settle(b, i); }
        if replace {
            tell(b, i, if i.emulated { "select-all" } else { "key A 1 ctrl" })?;
            // An app takes the keys in its own time: too soon, only the last letter goes.
            if i.emulated { std::thread::sleep(Duration::from_millis(400)); }
            tell(b, i, "key DEL")?;
        }
        for (n, line) in text.split('\n').enumerate() {
            if n > 0 { tell(b, i, "key ENTER")?; }
            if line.is_empty() { continue; }
            tell(b, i, &if i.emulated { format!("type {line}") } else { format!("type64 {}", base64(line.as_bytes())) })?;
        }
        if enter { tell(b, i, "key ENTER")?; }
        Ok("Typed.".into())
    })
}

fn swipe(desk: &Desk, a: &Args, _: &Call) -> Result<Answer, String> {
    let (way, id, text) = (a.text("direction")?, a.text("ref")?, a.text("text")?);
    let (from, to) = ((a.number("x")?, a.number("y")?), (a.number("to_x")?, a.number("to_y")?));
    act(desk, a, |b, i, s| {
        let mut start = target(b, i, s, id, text, from)?;
        let slider = text.filter(|_| id.is_none()).and_then(|t| s.slider(t));
        if slider.is_some() { start = Some(s.find(slider, None)?); }
        let on = if id.or(text).is_some() { Some(s.thing(slider.or(id), text)?) } else { None };
        let (p, q) = match (way, to) {
            (Some(way), (None, None)) => {
                let (w, h) = size(b, i)?;
                let (x, y) = start.unwrap_or((w / 2, h / 2));
                let (dx, dy) = match way { "up" => (0, -h / 3), "down" => (0, h / 3), "left" => (-w / 2, 0), "right" => (w / 2, 0), _ => return Err("direction: up, down, left or right".into()) };
                // Clear of the edges, where a swipe is Android's own.
                let within = |v: i32, most: i32| v.clamp(most / 16, most - most / 16);
                let p = (within(x - dx / 2, w), within(y - dy / 2, h));
                // On a small thing, such as a wheel of years, it starts at the edge and goes as far.
                let p = on.map_or(p, |n| n.inside(p));
                (p, (within(p.0 + dx, w), within(p.1 + dy, h)))
            }
            (None, (Some(x), Some(y))) => (start.ok_or("Say where it starts: x and y, ref or text.")?, place(s, x, y)?),
            _ => return Err("Give a direction, or to_x and to_y.".into()),
        };
        if !i.emulated { tell(b, i, &format!("drag {} {} {} {} 300", p.0, p.1, q.0, q.1))?; return Ok("Swiped.".into()); }
        const STEPS: i32 = 20;
        tell(b, i, &format!("touch down {} {}", p.0, p.1))?;
        let moved = (1..=STEPS).try_for_each(|n| { std::thread::sleep(Duration::from_millis(15)); tell(b, i, &format!("touch move {} {}", p.0 + (q.0 - p.0) * n / STEPS, p.1 + (q.1 - p.1) * n / STEPS)).map(drop) });
        // Still at the end, so that it goes as far as asked and no further.
        std::thread::sleep(Duration::from_millis(120));
        // Lifted even if it did not get there: a finger that is left down stays down.
        let lifted = tell(b, i, &format!("touch up {} {}", q.0, q.1)).map(drop);
        moved.and(lifted)?;
        Ok("Swiped.".into())
    })
}

/// Its screen as it is turned now, in pixels.
fn size(b: &dyn Backend, i: &Instance) -> Result<(i32, i32), String> {
    if i.emulated { return b.screenshot(i).map(|s| (s.w as i32, s.h as i32)); }
    let said = b.command(i.port, "info")?;
    let of = |k: &str| said.split(' ').find_map(|w| w.strip_prefix(k)?.strip_prefix('=')?.parse().ok());
    of("width").zip(of("height")).ok_or_else(|| "the phone does not say how large its screen is".into())
}

fn press(desk: &Desk, a: &Args, _: &Call) -> Result<Answer, String> {
    let (key, times) = (a.need("key")?, a.count("times", 1, 50)?);
    act(desk, a, |b, i, _| {
        let cmd = match key {
            "back" | "home" => key,
            "recents" if i.emulated => key,
            "app" | "lock" | "unlock" if i.emulated => return Err(format!("{key} is for the simulator only.")),
            "app" => "resume",
            "lock" | "unlock" => key,
            "enter" => "key ENTER", "delete" => "key DEL", "tab" => "key TAB", "space" => "key SPACE",
            "up" => "key DPAD_UP", "down" => "key DPAD_DOWN", "left" => "key DPAD_LEFT", "right" => "key DPAD_RIGHT",
            "recents" => return Err("The simulator runs one app, so it has no list of recent ones.".into()),
            _ => return Err(format!("key: one of {}", KEYS.join(", "))),
        };
        for _ in 0..times { tell(b, i, cmd)?; }
        Ok(format!("Pressed {key}."))
    })
}

// ── its settings ───────────────────────────────────────────────────────────

/// The command that sets this, for a simulator.
fn on_simulator(setting: &str, v: &str) -> Result<String, String> {
    let one_of = |all: &[&str], cmd: &str| if all.contains(&v) { Ok(format!("{cmd} {v}")) } else { Err(format!("{setting}: {}", all.join(" or "))) };
    let plain = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-+/.".contains(&b));
    match setting {
        "appearance" => one_of(&["dark", "light"], "appearance"),
        "text_size" => scale(v).map(|n| format!("fontscale {n}")),
        "rotation" => one_of(&["portrait", "landscape"], "rotate"),
        "network" => one_of(&["online", "offline", "3g", "lossy"], "network"),
        "language" => launch::locale(v).map(|l| format!("locale {l}")),
        "time_zone" if plain(v) => Ok(format!("timezone {v}")),
        "device" if v.starts_with(|c: char| c.is_ascii_digit()) => custom_size(v).map(|s| format!("device {s}")),
        "device" if plain(v) => Ok(format!("device {}", v.to_lowercase())),
        "animations" => match v { "on" | "true" => Ok("animscale 1".into()), "off" | "false" => Ok("animscale 0".into()), _ => Err("animations: on or off".into()) },
        "memory" => one_of(&["moderate", "low", "critical"], "memory"),
        "permission" => {
            let mut w = v.split_whitespace();
            match (w.next().unwrap_or_default(), w.collect::<Vec<_>>()) {
                (what @ ("allow" | "deny" | "reset"), rest) if rest.is_empty() => Ok(format!("permission {what}")),
                (what @ ("grant" | "revoke"), names) if !names.is_empty() && names.iter().all(|n| plain(n)) => Ok(format!("permission {what} {}", names.join(" "))),
                _ => Err("permission: allow, deny, reset, grant NAME or revoke NAME, such as grant CAMERA".into()),
            }
        }
        "process_death" => Ok("process-death".into()),
        "battery" | "charging" | "location" => Err(format!("{setting} is for Google’s emulator only.")),
        _ => Err(format!("{setting} cannot be {v:?}")),
    }
}

fn scale(v: &str) -> Result<f32, String> { v.parse::<f32>().ok().filter(|n| (0.5..=3.0).contains(n)).ok_or_else(|| "text_size: a number such as 1.3; 1 is the usual one".into()) }

/// The same for an emulator: a command, or a line for its shell.
#[derive(Debug, PartialEq)]
enum Way { Tell(String), Shell(String) }

fn on_emulator(setting: &str, v: &str) -> Result<Way, String> {
    let on = || match v { "on" | "true" => Ok("on"), "off" | "false" => Ok("off"), _ => Err(format!("{setting}: on or off")) };
    Ok(match setting {
        "appearance" => Way::Shell(format!("cmd uimode night {}", match v { "dark" => "yes", "light" => "no", _ => return Err("appearance: dark or light".into()) })),
        "text_size" => Way::Shell(format!("settings put system font_scale {}", scale(v)?)),
        "network" => Way::Shell(format!("cmd connectivity airplane-mode {}", match v { "offline" => "enable", "online" => "disable", _ => return Err("network: online or offline in the emulator".into()) })),
        "rotation" => Way::Tell(match v { "portrait" => "rotate upright", "landscape" => "rotate left", _ => return Err("rotation: portrait or landscape".into()) }.into()),
        "battery" => Way::Tell(format!("battery {}", v.trim_end_matches('%').trim().parse::<u8>().ok().filter(|n| *n <= 100).ok_or("battery: 0 to 100")?)),
        "charging" => Way::Tell(format!("battery charging {}", on()?)),
        "location" => Way::Tell(format!("location {}", crate::emulator::device::place(v).map(|_| v).ok_or("location: latitude, longitude, such as 48.8584, 2.2945")?)),
        _ => return Err(format!("{setting} is for the simulator only.")),
    })
}

fn change(desk: &Desk, a: &Args, _: &Call) -> Result<Answer, String> {
    let (setting, v) = (a.need("setting")?, a.value("value")?);
    act(desk, a, |b, i, _| {
        if !i.emulated { tell(b, i, &on_simulator(setting, &v)?)?; }
        else { match on_emulator(setting, &v)? {
            Way::Tell(c) => { tell(b, i, &c)?; if setting == "rotation" { std::thread::sleep(Duration::from_millis(800)); } }
            Way::Shell(l) => { let said = b.shell(i.port, &l)?; if ["Exception", "Error", "rror:"].iter().any(|e| said.contains(e)) { return Err(format!("Android would not: {}", said.lines().next().unwrap_or_default())); } }
        } }
        Ok(format!("{setting} is {v} now."))
    })
}

fn info(desk: &Desk, a: &Args, _: &Call) -> Result<Answer, String> {
    on(desk, a, |p, i, _| {
        let b = &*desk.b;
        let d = read_info(b, i.port).ok_or("the phone did not say how it is set")?;
        let mut out = vec![format!("{}: {}, {}", p.id, p.name, if i.emulated { "Google’s emulator" } else { "simulator" })];
        let mut add = |k: &str, v: Option<String>| if let Some(v) = v.filter(|v| !v.is_empty()) { out.push(format!("{k}: {v}")) };
        add(if i.emulated { "Android" } else { "device" }, d.device);
        add("screen", d.size.map(|(w, h)| format!("{w} x {h} dp")));
        add("appearance", d.dark.map(|x| if x { "dark" } else { "light" }.into()));
        add("text_size", d.font); add("language", d.locale); add("time_zone", d.zone); add("network", d.net);
        if !i.emulated { add("permissions granted", Some(d.granted.join(", "))); add("the app is asking for", Some(d.waiting.join(", "))); }
        add("battery", d.battery.map(|b| format!("{} %{}", b.level, if b.charging { ", charging" } else { "" })));
        add("location", d.place.map(|(x, y)| format!("{x:.5}, {y:.5}")));
        if i.emulated { add("app in front", b.front(i.port).ok().flatten().map(|a| a.package)); }
        if d.lease.as_deref() == Some("busy") { out.push(TAKEN.into()); }
        Ok(out.join("\n").into())
    })
}

// ── looking ────────────────────────────────────────────────────────────────

fn look(desk: &Desk, a: &Args, call: &Call) -> Result<Answer, String> {
    let (find, wait, gone, secs) = (a.text("find")?, a.text("wait_for")?, a.flag("gone")?, a.count("seconds", 10, 120)?);
    let b = &*desk.b;
    on(desk, a, |_, i, s| {
        let (end, mut late) = (Instant::now() + Duration::from_secs(secs.into()), false);
        if wait.is_none() { settle(b, i); }
        let front = loop {
            let front = s.read(b, i)?;
            let Some(w) = wait else { break front };
            if s.says(w) != gone { break front; }
            if Instant::now() > end { late = true; break front; }
            if call.stopped() { return Err("stopped".into()); }
            std::thread::sleep(Duration::from_millis(250));
        };
        let what = s.list(find);
        if late { return Err(format!("{:?} is {} after {secs} seconds. In front: {front}\n{what}", wait.unwrap_or_default(), if gone { "still there" } else { "not there" })); }
        Ok(format!("In front: {front}\n{what}").into())
    })
}

fn picture(desk: &Desk, a: &Args, _: &Call) -> Result<Answer, String> {
    let most = a.count("size", 1000, 4000)?.max(100);
    let b = &*desk.b;
    on(desk, a, |_, i, s| {
        if !i.emulated { settle(b, i); }
        let shot = b.screenshot(i)?;
        let (png, w, h) = screen::png(&shot, most)?;
        s.scale = Some((shot.w as f32 / w as f32, shot.h as f32 / h as f32));
        Ok(Answer { text: format!("{w} x {h}"), picture: Some(png) })
    })
}

/// A link that names a file of the Mac, or another app's insides, is not for an assistant to open.
fn safe(url: &str) -> Result<&str, String> {
    let url = url.trim();
    let scheme = url.split_once(':').map_or("", |x| x.0).to_ascii_lowercase();
    if scheme.is_empty() || !scheme.starts_with(|c: char| c.is_ascii_alphabetic()) || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || b"+.-".contains(&b)) { return Err("url: a link such as myapp://item/5".into()); }
    if url.len() > 2000 || url.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '\'' | '"' | '\\' | '`')) { return Err("The link has characters in it that belong in no link: write them as %20 and so on.".into()); }
    if ["file", "content", "intent", "android-app", "javascript"].contains(&scheme.as_str()) { return Err(format!("{scheme}: links are not opened.")); }
    Ok(url)
}

fn link(desk: &Desk, a: &Args, _: &Call) -> Result<Answer, String> {
    let url = safe(a.need("url")?)?;
    act(desk, a, |b, i, _| {
        let said = if i.emulated { b.shell(i.port, &format!("am start -W -a android.intent.action.VIEW -d '{url}'"))? } else { tell(b, i, &format!("open {url}"))? };
        if let Some(why) = said.lines().map(str::trim).find(|l| l.starts_with("Error") || l.starts_with("no activity")) { return Err(why.to_owned()); }
        Ok("Opened.".into())
    })
}

/// The end of what a phone has logged: read until it says no more for a moment.
fn logs(desk: &Desk, a: &Args, _: &Call) -> Result<Answer, String> {
    let (lines, find) = (a.count("lines", 60, 500)? as usize, a.text("find")?.map(str::to_lowercase));
    let least: &[u8] = match a.text("level")? { None => b"VDIWEF", Some("info") => b"IWEF", Some("warning") => b"WEF", Some("error") => b"EF", _ => return Err("level: info, warning or error".into()) };
    let b = &*desk.b;
    on(desk, a, |_, i, _| {
        let app = if i.emulated { b.front(i.port)? } else { None };
        let mut from = if i.emulated { b.logcat(i.port, app.as_ref(), 0)? } else { let mut s = b.open(i.port)?; s.write_all(b"logwatch\n").map_err(|e| e.to_string())?; s };
        let (begun, mut raw, mut chunk) = (Instant::now(), vec![], vec![0; 64 << 10]);
        while begun.elapsed() < Duration::from_secs(5) {
            // The first line takes a moment, for on an emulator a program is started for it.
            from.set_read_timeout(Some(Duration::from_millis(if raw.is_empty() { 3000 } else { 250 }))).ok();
            match from.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => raw.extend_from_slice(&chunk[..n]),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => break,
            }
        }
        let raw = String::from_utf8_lossy(&raw);
        if let Some(e) = raw.strip_prefix("error:") { return Err(e.trim().to_owned()); }
        let read = |l: &str| if i.emulated { crate::emulator::logcat::parse(l) } else { crate::debug::line(l) };
        let mut last: Vec<String> = raw.lines().rev().filter_map(read).filter(|l| least.contains(&l.level)).map(|l| format!("{} {}: {}", l.level as char, l.tag, l.msg))
            .filter(|l| find.as_ref().is_none_or(|f| l.to_lowercase().contains(f))).take(lines).collect();
        last.reverse();
        let of = match (i.emulated, &app) { (true, Some(a)) => format!("Log of {}:\n", a.package), (true, None) => "No app is in front, so this is everyone’s log:\n".into(), _ => String::new() };
        Ok(format!("{of}{}", if last.is_empty() { "Nothing.".into() } else { last.join("\n") }).into())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_become_commands() {
        let sim = |s, v| on_simulator(s, v);
        for (s, v, c) in [("appearance", "dark", "appearance dark"), ("text_size", "1.3", "fontscale 1.3"), ("language", "fr_fr", "locale fr-FR"), ("device", "412x915", "device 412x915"), ("device", "Tablet", "device tablet"),
            ("time_zone", "Asia/Tokyo", "timezone Asia/Tokyo"), ("permission", "grant CAMERA RECORD_AUDIO", "permission grant CAMERA RECORD_AUDIO"), ("permission", "allow", "permission allow"), ("animations", "off", "animscale 0")] {
            assert_eq!(sim(s, v).as_deref(), Ok(c));
        }
        // One line is one command: nothing gets another in.
        for (s, v) in [("time_zone", "UTC\nquit"), ("device", "x y"), ("device", "phone;quit"), ("permission", "grant"), ("permission", "grant A;B"), ("appearance", "blue"), ("text_size", "9"), ("battery", "5")] { assert!(sim(s, v).is_err(), "{s} {v}"); }
        assert_eq!(on_emulator("battery", "15%"), Ok(Way::Tell("battery 15".into())));
        assert_eq!(on_emulator("network", "offline"), Ok(Way::Shell("cmd connectivity airplane-mode enable".into())));
        assert_eq!(on_emulator("rotation", "landscape"), Ok(Way::Tell("rotate left".into())));
        for (s, v) in [("battery", "120"), ("location", "x"), ("language", "fr"), ("text_size", "1; reboot"), ("network", "3g")] { assert!(on_emulator(s, v).is_err(), "{s} {v}"); }
    }

    #[test]
    fn only_links_that_are_links_are_opened() {
        assert!(safe("myapp://item/5?a=b&c=d").is_ok() && safe("https://example.com/a%20b").is_ok() && safe("mailto:a@b.c").is_ok());
        for bad in ["item/5", "file:///etc/hosts", "content://x", "intent://x#Intent;end", "a://b' ; reboot '", "a://b c", "a://b\nquit", "://x"] { assert!(safe(bad).is_err(), "{bad}"); }
    }

    #[test]
    fn every_tool_says_what_it_takes() {
        for t in TOOLS.iter() {
            assert!(t.needs.iter().all(|n| t.takes.get(n).is_some()), "{}", t.name);
            assert!(t.about.len() > 20 && !t.about.contains("  "), "{}: {}", t.name, t.about);
        }
    }
}
