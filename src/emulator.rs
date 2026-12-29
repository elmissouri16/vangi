//! Google's Android Emulator beside apksim's simulators. Each running one is an `Instance` like the others, known
//! by its console port, and does what an apksim does for the screen, fingers and keys, and what `device` has for the
//! rest of a phone; what else the app can do is apksim's alone.
//!
//! An emulator announces itself in a file that only this user can read, with the port of its gRPC service and the
//! token for it, whoever started it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

pub mod apps;
pub mod archive;
pub mod camera;
pub mod device;
pub mod disk;
pub mod editor;
pub mod fleet;
pub mod getting;
pub mod grpc;
pub mod input;
pub mod left;
pub mod logcat;
pub mod make;
pub mod manager;
pub mod map;
pub mod parts;
pub mod screen;
pub mod store;
pub mod view;
pub mod virt;
pub mod wire;

use grpc::{Conn, Fail};
use input::Act;
use wire::{In, Out};

use crate::ctl::Trouble;
use crate::feed::Feed;
use crate::model::{Dev, Instance, Shot};

/// Everything here is answered in milliseconds, so this long without an answer means a stuck emulator.
const LIMIT: Duration = Duration::from_secs(4);
/// What stands for which Android it is until that is up.
const STARTING: &str = "Starting…";
/// The wheel's finger lifts when the wheel has been still for this long: long enough that nothing is flung.
const STILL: Duration = Duration::from_millis(140);
/// Android takes a move of 8 dp for a scroll, and swallows it.
const SLOP_DP: f32 = 9.0;
/// As in `State::wheel_command`: the pixels in one unit of `wheel`.
const WHEEL_PX: f32 = 128.0;

/// What does not change while an emulator runs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts { pub px: (u32, u32), pub dpi: u32, pub android: String }

/// The finger that stands in for the wheel, while it is down.
struct Scroll { at: (i32, i32), last: Instant }

struct Known { pid: u32, port: u16, grpc: u16, token: String, dir: PathBuf }

/// A running emulator.
struct Emulator {
    of: Known,
    conn: Mutex<Option<Conn>>,
    facts: Mutex<Option<Facts>>,
    scroll: Mutex<Option<Scroll>>,
    trouble: Mutex<Option<Trouble>>,
    /// Android has started. It stays so.
    up: AtomicBool,
    /// It did not answer, and is being asked again.
    asking: AtomicBool,
    /// How far the last picture was turned: `screen` says so, for the fingers.
    turned: AtomicU8,
    /// How many streams tell how far it is turned.
    streams: AtomicU8,
    /// When something was last pasted.
    pasted: Mutex<Option<Instant>>,
    /// When a key was last pressed.
    typed: Mutex<Option<Instant>>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> { m.lock().unwrap_or_else(|e| e.into_inner()) }

impl Emulator {
    fn open(&self) -> Result<Conn, Fail> {
        if self.of.token.is_empty() || self.of.grpc == 0 {
            return Err(Fail::Status(16, "Another program started it and keeps control of it. Quit it there, then start it from this app’s sidebar.".into()));
        }
        Conn::open(self.of.grpc, &self.of.token, LIMIT)
    }

    /// One call on the kept connection, or on a new one when that had been closed.
    fn call(&self, method: &str, request: &[u8]) -> Result<Vec<u8>, Fail> { self.with(|c| c.call(method, request)) }

    fn with<T>(&self, f: impl Fn(&mut Conn) -> Result<T, Fail>) -> Result<T, Fail> {
        let mut kept = held(&self.conn);
        let mut r = Err(Fail::Gone(String::new()));
        let had = kept.is_some();
        if let Some(c) = kept.as_mut() { r = f(c); }
        if !had || matches!(r, Err(Fail::Gone(_))) {
            *kept = None;
            r = self.open().and_then(|mut c| { let r = f(&mut c); *kept = Some(c); r });
        }
        // Out of step, it cannot be used again.
        if kept.as_ref().is_some_and(|c| !c.idle()) || matches!(r, Err(Fail::Gone(_) | Fail::TimedOut)) { *kept = None; }
        drop(kept);
        *held(&self.trouble) = match &r {
            Err(Fail::TimedOut) => Some(Trouble::Silent),
            Err(Fail::Gone(_)) => Some(Trouble::Gone),
            Err(Fail::Status(16, why)) => Some(Trouble::Locked(why.clone())),
            _ => None,
        };
        r
    }

    /// Asks how it is. Its settings, as far as they are known.
    fn look(&self) -> Result<Dev, Fail> {
        let status = self.call("getStatus", &[])?;
        let entries = |field: u32, b: &[u8]| -> Vec<(String, String)> {
            let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
            In(b).filter_map(|(f, v)| match v { wire::Value::Bytes(e) if f == field => Some((text(In::bytes(e, 1)), text(In::bytes(e, 2)))), _ => None }).collect()
        };
        let facts = {
            let mut known = held(&self.facts);
            if known.is_none() {
                let hw = entries(1, In::bytes(&status, 5));
                let n = |k: &str| hw.iter().find(|(n, _)| n == k).and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
                let px = (n("hw.lcd.width"), n("hw.lcd.height"));
                if px.0 == 0 || px.1 == 0 { return Err(Fail::Status(2, "the emulator does not say how large its display is".into())); }
                *known = Some(Facts { px, dpi: n("hw.lcd.density"), android: String::new() });
            }
            let f = known.as_mut().expect("just set");
            if f.android.is_empty() { f.android = entries(7, &status).into_iter().find(|(k, _)| k == "androidVersion").map(|(_, v)| version(&v)).unwrap_or_default(); }
            f.clone()
        };
        let booted = In::int(&status, 3) != 0;
        self.up.store(booted, Ordering::Relaxed);
        let dp = |px: u32| (px * 160).checked_div(facts.dpi).unwrap_or(px);
        let turn = self.turned.load(Ordering::Relaxed);
        let (w, h) = (dp(facts.px.0), dp(facts.px.1));
        let set = if booted { self.device()? } else { Dev::default() };
        Ok(Dev {
            device: Some(if booted { called(&facts.android) } else { STARTING.into() }),
            size: Some(if turn % 2 == 1 { (h, w) } else { (w, h) }),
            turn: Some(turn),
            booting: !booted,
            ..set
        })
    }

    fn facts(&self) -> Result<Facts, Fail> {
        if let Some(f) = held(&self.facts).clone() { return Ok(f); }
        self.look()?;
        held(&self.facts).clone().ok_or(Fail::TimedOut)
    }

    fn fingers(&self, f: &[(i64, (i32, i32))], down: bool) -> Result<(), Fail> {
        let turn = self.turned.load(Ordering::Relaxed);
        if turn == 0 { return self.call("sendTouch", &input::touches(f, down)).map(drop); }
        let (w, h) = self.facts()?.px;
        let f: Vec<_> = f.iter().map(|(id, p)| (*id, input::upright(*p, turn, (w as i32, h as i32)))).collect();
        self.call("sendTouch", &input::touches(&f, down)).map(drop)
    }

    fn act(self: &Arc<Self>, act: Act) -> Result<(), Fail> {
        // Its finger must not be on the screen with a real one.
        if !matches!(act, Act::Wheel(..)) { self.still(true)?; }
        if matches!(act, Act::Key(_) | Act::Type(_)) { self.settled(); *held(&self.typed) = Some(Instant::now()); }
        match act {
            Act::Fingers(f, down) => self.fingers(&f, down),
            Act::Key(k) => self.call("sendKey", &input::key(k)).map(drop),
            Act::Other(_) => Ok(()), // not by this way: `command` has it
            Act::Type(parts) if parts.iter().any(|p| matches!(p, input::Typed::Keys(..))) && !input::has_alt(&self.facts()?.android) => self.paste(&input::whole(&parts)),
            Act::Type(parts) => parts.iter().try_for_each(|p| match p {
                input::Typed::Text(t) => self.call("sendKey", &input::text(t)).map(drop),
                input::Typed::Keys(_, keys) => keys.iter().try_for_each(|k| {
                    let held: Vec<&str> = [("Alt", k.alt), ("Shift", k.shift)].into_iter().filter(|h| h.1).map(|h| h.0).collect();
                    self.with_held(&held, &k.key.to_string())
                }),
            }),
            Act::Paste(t) => self.paste(&t),
            Act::Wheel(at, amount) => self.wheel(at, amount * WHEEL_PX),
        }
    }

    /// A phone's screen has no wheel, so a finger does it: down where the pointer is, along with the wheel, and up
    /// when that rests.
    fn wheel(self: &Arc<Self>, at: (i32, i32), dy: f32) -> Result<(), Fail> {
        let facts = self.facts()?;
        let turned = self.turned.load(Ordering::Relaxed) % 2 == 1;
        let (h, slop) = (if turned { facts.px.0 } else { facts.px.1 } as i32, SLOP_DP * facts.dpi as f32 / 160.0);
        let mut scroll = held(&self.scroll);
        // At the edge it starts again from the pointer, and so it does if it could not be lifted when it had rested.
        if let Some(s) = scroll.as_ref().filter(|s| s.last.elapsed() >= STILL || !(1..h - 1).contains(&(s.at.1 + dy as i32))) {
            self.fingers(&[(input::WHEEL, s.at)], false)?;
            *scroll = None;
        }
        let fresh = scroll.is_none();
        let from = scroll.as_ref().map_or(at, |s| s.at);
        if fresh {
            // Noted before it is known to be down: without an answer it may be, and has to be lifted then.
            *scroll = Some(Scroll { at: from, last: Instant::now() });
            let me = self.clone();
            // One that does not answer now may do so later, with the finger still on its screen.
            std::thread::spawn(move || while let Ok(false) | Err(Fail::TimedOut) = me.still(false) { std::thread::sleep(STILL / 3); });
            self.fingers(&[(input::WHEEL, from)], true)?;
        }
        let dy = if fresh { dy + slop.copysign(dy) } else { dy };
        let to = (from.0, (from.1 as f32 + dy).round().clamp(1.0, h as f32 - 2.0) as i32);
        // The first step out of the slop, then the way: one jump would be lost in it.
        if fresh { self.fingers(&[(input::WHEEL, (from.0, (from.1 as f32 + slop.copysign(dy)).round() as i32))], true)?; }
        self.fingers(&[(input::WHEEL, to)], true)?;
        *scroll = Some(Scroll { at: to, last: Instant::now() });
        Ok(())
    }

    /// Lifts the wheel's finger if it has rested, or `now`. True when it is off the screen.
    fn still(&self, now: bool) -> Result<bool, Fail> {
        let mut scroll = held(&self.scroll);
        match scroll.as_ref() {
            None => Ok(true),
            Some(s) if !now && s.last.elapsed() < STILL => Ok(false),
            Some(s) => {
                let lifted = self.fingers(&[(input::WHEEL, s.at)], false);
                // Not heard, it is there still.
                if !matches!(lifted, Err(Fail::TimedOut | Fail::Gone(_))) { *scroll = None; }
                lifted.map(|()| true)
            }
        }
    }
}

fn called(android: &str) -> String { if android.is_empty() { "Android Emulator".into() } else { format!("Android {android}") } }

/// `14.0 (U) - API 34` as people say it.
fn version(raw: &str) -> String { let v = raw.split(' ').next().unwrap_or(""); v.strip_suffix(".0").unwrap_or(v).to_owned() }

/// Every running emulator of this user.
pub struct Emulators {
    folder: Option<PathBuf>,
    known: Mutex<HashMap<u16, Arc<Emulator>>>,
    /// Those that are to be told to draw once they are up.
    asleep: Mutex<Vec<PathBuf>>,
}

impl Default for Emulators { fn default() -> Self { Self::at(folder()) } }

/// Where they announce themselves.
fn folder() -> Option<PathBuf> {
    let base = if cfg!(target_os = "macos") { PathBuf::from(std::env::var_os("HOME")?).join("Library/Caches/TemporaryItems") } else { std::env::var_os("XDG_RUNTIME_DIR")?.into() };
    Some(base.join("avd/running"))
}

/// One announcement: the instance it is of, and how to reach it.
fn read(path: &Path) -> Option<(Instance, Known)> {
    let pid: u32 = path.file_name()?.to_str()?.strip_prefix("pid_")?.strip_suffix(".ini")?.parse().ok()?;
    let raw = std::fs::read_to_string(path).ok()?;
    let get = |k: &str| raw.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").trim().to_owned();
    let port = get("port.serial").parse().ok()?;
    // The announcement has the name too, but not which Android it is, for one without.
    let config = std::fs::read_to_string(Path::new(&get("avd.dir")).join("config.ini")).ok();
    let name = config.map(|c| virt::title(&get("avd.id"), &c).0).or_else(|| Some(get("avd.name")).filter(|n| !n.is_empty())).unwrap_or_else(|| "Android Emulator".into());
    Some((Instance { pid, port, apk: name, device: STARTING.into(), owner: String::new(), dir: get("avd.dir").into(), emulated: true },
        Known { pid, port, grpc: get("grpc.port").parse().unwrap_or(0), token: get("grpc.token"), dir: get("avd.dir").into() }))
}

impl Emulators {
    pub fn at(folder: Option<PathBuf>) -> Self { Emulators { folder, known: Mutex::default(), asleep: Mutex::default() } }

    pub fn instances(&self) -> Vec<Instance> {
        let dir = self.folder.as_ref().and_then(|f| std::fs::read_dir(f).ok());
        let mut found: Vec<(Instance, Known)> = dir.into_iter().flatten().flatten().filter_map(|e| read(&e.path())).filter(|(i, _)| crate::ffi::alive(i.pid)).collect();
        // One that crashed leaves its file, and its number may be another program's by now. A port is only one emulator's: that
        // of the newest file.
        let written = |i: &Instance| self.folder.as_ref().and_then(|f| f.join(format!("pid_{}.ini", i.pid)).metadata().ok()?.modified().ok());
        found.sort_by_key(|(i, _)| (i.port, std::cmp::Reverse(written(i))));
        found.dedup_by_key(|(i, _)| i.port);
        found.sort_by_key(|(i, _)| i.pid);
        let mut known = held(&self.known);
        known.retain(|port, e| found.iter().any(|(i, _)| i.port == *port && i.pid == e.of.pid));
        let all: Vec<(Instance, Arc<Emulator>)> = found.into_iter().map(|(i, of)| {
            // The service comes a moment after the announcement.
            if known.get(&i.port).is_none_or(|e| e.of.grpc != of.grpc || e.of.token != of.token) {
                known.insert(i.port, Arc::new(Emulator { of, conn: Mutex::default(), facts: Mutex::default(), scroll: Mutex::default(), trouble: Mutex::default(), up: AtomicBool::new(false), asking: AtomicBool::new(false), turned: AtomicU8::new(0), streams: AtomicU8::new(0), pasted: Mutex::default(), typed: Mutex::default() }));
            }
            let e = known[&i.port].clone();
            (i, e)
        }).collect();
        drop(known);
        // Each is asked until it is up, selected or not. One that does not answer holds up the list only once: from then on it
        // is asked beside it.
        all.into_iter().map(|(mut i, e)| {
            if !e.up.load(Ordering::Relaxed) && !e.of.token.is_empty() {
                let silent = *held(&e.trouble) == Some(Trouble::Silent);
                if !silent { e.look().ok(); }
                else if !e.asking.swap(true, Ordering::Relaxed) {
                    let e = e.clone();
                    std::thread::spawn(move || { e.look().ok(); e.asking.store(false, Ordering::Relaxed); });
                }
            }
            let android = held(&e.facts).as_ref().map(|f| f.android.clone()).unwrap_or_default();
            if e.up.load(Ordering::Relaxed) || e.of.token.is_empty() { i.device = called(&android); }
            i
        }).collect()
    }

    fn get(&self, port: u16) -> Option<Arc<Emulator>> { held(&self.known).get(&port).cloned() }
    pub fn has(&self, port: u16) -> bool { held(&self.known).contains_key(&port) }
    pub fn trouble(&self, port: u16) -> Option<Trouble> { held(&self.get(port)?.trouble).clone() }
    pub fn foreign(&self, port: u16) -> bool { self.get(port).is_some_and(|e| e.of.token.is_empty()) }

    fn reach(&self, port: u16) -> Result<Arc<Emulator>, String> { self.get(port).ok_or_else(|| "the emulator has quit".into()) }

    pub fn look(&self, port: u16) -> Option<Dev> {
        let e = self.get(port)?;
        let dev = e.look().ok()?;
        if !dev.booting { self.draw(&e.of.dir, || crate::manage::adb::shell(crate::manage::adb::server(), port, "setprop debug.hwui.drawing_enabled 1").is_ok()); }
        Some(dev)
    }

    /// The device in this folder is to be told to draw once it is up.
    pub fn wake(&self, dir: PathBuf) { held(&self.asleep).push(dir); }

    /// Google's images for tests leave out what apps draw, to save time. Apps started from here on are seen.
    fn draw(&self, dir: &Path, tell: impl FnOnce() -> bool) {
        // Not told with the list held: adb may take long, and every look at any emulator goes by here.
        let Some(due) = ({ let mut asleep = held(&self.asleep); asleep.iter().position(|d| d == dir).map(|i| asleep.remove(i)) }) else { return };
        // The adb server may not know it yet: again with the next look.
        if !tell() { self.wake(due); }
    }

    pub fn command(&self, port: u16, cmd: &str) -> Result<String, String> {
        let e = self.reach(port)?;
        if let Some(done) = e.set(cmd) { return done.map_err(|e| e.to_string()); }
        // Nobody watches it, as when an assistant uses it: then how it is turned has to be asked before a finger comes down.
        if cmd.starts_with("touch down ") && e.streams.load(Ordering::Relaxed) == 0 {
            if let Err(e @ (Fail::TimedOut | Fail::Gone(_))) = e.with(|c| screen::turned(c, &e.turned)) { return Err(e.to_string()); }
        }
        let done = match (cmd, input::parse(cmd)) {
            (_, Some(Ok(Act::Other(key)))) => {
                e.still(true).map_err(|e| e.to_string())?;
                e.settled();
                return crate::manage::adb::shell(crate::manage::adb::server(), port, &format!("input keyevent {key}")).map(|_| "ok".into());
            }
            (_, Some(act)) => e.act(act?),
            ("info", _) => e.look().map(drop),
            // As its own window's close button does. It may be gone before it answers.
            ("quit", _) => match e.call("setVmState", &Out::default().int(1, 5).0) { Err(Fail::Gone(_)) => Ok(()), r => r.map(drop) },
            _ => return Err("only apksim’s simulators can do that".into()),
        };
        done.map(|()| "ok".into()).map_err(|e| e.to_string())
    }

    pub fn screenshot(&self, port: u16) -> Result<Shot, String> { let e = self.reach(port)?; e.with(|c| screen::shot(c, &e.turned)).map_err(|e| e.to_string()) }

    /// The app in front, unless that is Android's own.
    pub fn front(&self, port: u16) -> Result<Option<logcat::App>, String> { self.reach(port)?; logcat::front(crate::manage::adb::server(), port) }
    pub fn logcat(&self, port: u16, of: Option<&logcat::App>, after: u64) -> Result<std::net::TcpStream, String> { self.reach(port)?; logcat::open(crate::manage::adb::server(), port, of, after) }

    pub fn watch(&self, port: u16, feed: &Feed) -> Result<(), String> {
        let e = self.reach(port)?;
        let facts = e.facts().map_err(|e| e.to_string())?;
        let conn = e.open().map_err(|e| e.to_string())?;
        e.streams.fetch_add(1, Ordering::Relaxed);
        let ended = screen::watch(conn, &facts, &e.turned, feed);
        e.streams.fetch_sub(1, Ordering::Relaxed);
        ended
    }
}

#[cfg(test)]
pub mod tests;
