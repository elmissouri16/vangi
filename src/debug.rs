//! Testing and debugging: the app's log, what happened in it, failed requests, recordings and test runs.
//!
//! Each part works only while it is on show: the log's stream is open, and the others are read once a second.

use rune::{El, col};
use rune::tok::space;

use crate::model::{State, Tab};
use crate::ui::Ui;

mod events;
mod log;
mod mocked;
mod record;
mod runs;

pub use log::{Line, cut, parse as line};
pub use mocked::{command as mock, logcat as mock_logcat, open as mock_open, spawn as mock_spawn};

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub enum Part { #[default] Log, Events, Record, Tests }

#[derive(Default)]
pub struct Debug {
    pub part: Part,
    pub log: log::Live,
    pub events: events::Events,
    pub record: record::Record,
    pub runs: runs::Runs,
    /// The Mac's time zone, in seconds east of UTC.
    pub zone: i32,
    zone_asked: bool,
}

impl Debug {
    /// Whether there is something to show with no simulator selected: the log of one that has ended, or a test run.
    pub fn keeps(&self) -> bool { self.log.past.is_some() || self.runs.run.is_some() }
}

/// The part on show. For an emulator there is only the log.
fn part(s: &State) -> Part { if s.emulated() { Part::Log } else { s.debug.part } }

/// Opens what the part on show needs and closes the rest. To be called when any of what it looks at changes.
pub fn sync(s: &mut State) {
    let on = s.visible && s.detached.console() && s.on_show(Tab::Debug) && s.current().is_some();
    let part = part(s);
    log::sync(s, on && part == Part::Log && s.debug.log.past.is_none());
    if s.on_show(Tab::Debug) && !std::mem::replace(&mut s.debug.zone_asked, true) {
        s.background(|_| std::process::Command::new("/bin/date").arg("+%z").output().ok().and_then(|o| zone(&String::from_utf8_lossy(&o.stdout))),
            |s, z| { s.debug.zone = z.unwrap_or(0); true });
    }
    if on && part == Part::Events { events::read(s, false); }
    if on && part == Part::Record { record::read(s); }
}

/// `+0530` in seconds.
fn zone(z: &str) -> Option<i32> {
    let n: i32 = z.trim().parse().ok()?;
    Some((n / 100) * 3600 + (n % 100) * 60)
}

/// A time of day, from milliseconds since 1970 and the zone's seconds east of UTC.
fn clock(ms: u64, zone: i32, millis: bool) -> String {
    let day = (ms / 1000) as i64 + zone as i64;
    let s = day.rem_euclid(86400);
    let hms = format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60);
    if millis { format!("{hms}.{:03}", ms % 1000) } else { hms }
}

/// About once a second while the window can be seen.
pub fn tick(s: &mut State) { sync(s); }

/// Another simulator is selected, or none.
pub fn switched(s: &mut State) {
    log::switched(s);
    s.debug.events = Default::default();
    record::switched(s);
    sync(s);
}

/// The Debug tab. It fills the panel and scrolls itself.
pub fn view(s: &State, ui: Ui) -> El {
    const PARTS: [Part; 4] = [Part::Log, Part::Events, Part::Record, Part::Tests];
    if s.emulated() { return col().key("debug-log").w_full().h_full().min_h(0.0).child(log::view(s, ui)); }
    let parts = ui.parts(&[("part-log", "App log"), ("part-events", "Events"), ("part-record", "Record"), ("part-tests", "Tests")],
        PARTS.iter().position(|p| *p == s.debug.part).unwrap_or(0), |s, i| { s.debug.part = PARTS[i]; sync(s); });
    let name = match s.debug.part { Part::Log => "debug-log", Part::Events => "debug-events", Part::Record => "debug-record", Part::Tests => "debug-tests" };
    let alone = s.current().is_none();
    let body = match s.debug.part {
        Part::Log if !alone || s.debug.log.past.is_some() => log::view(s, ui),
        Part::Tests => runs::view(s, ui),
        Part::Events if !alone => events::view(s, ui),
        Part::Record if !alone => record::view(s, ui),
        _ => ui.note("debug-none", "Select a simulator first.").pl(space::S3),
    };
    col().w_full().h_full().min_h(0.0).gap(14.0).child(parts).child(col().key(name).w_full().grow(1.0).shrink().min_h(0.0).child(body))
}


/// A picture of one part of the tab, waited for until its answers are in.
pub fn scene(s: &mut State, part: &str) {
    s.tab = Tab::Debug;
    let done: fn(&State) -> bool = match part {
        "events" => { s.debug.part = Part::Events; |s| !s.debug.events.list.is_empty() }
        "record" => { s.debug.part = Part::Record; |s| s.debug.record.saved.len() == 2 }
        "tests" => {
            s.debug.part = Part::Tests;
            let dir = std::env::temp_dir().join(format!("vangi-scene-{}", std::process::id()));
            let apk = dir.join("ComposeApp-debug.apk");
            std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&apk, "")).and_then(|_| std::fs::write(dir.join("launch.info"), format!("apk={}\n", apk.display()))).ok();
            s.instances[0].dir = dir;
            s.debug.runs.apk = Some("/tests/ComposeApp-debug-androidTest.apk".into());
            runs::start(s);
            |s| s.debug.runs.finished()
        }
        "emulator" => |s| s.debug.log.log.len() > 0,
        _ => |s| s.debug.log.log.crash.is_some(),
    };
    sync(s);
    if part == "record" { record::scene(s); }
    let end = std::time::Instant::now() + std::time::Duration::from_secs(5);
    while !done(s) && std::time::Instant::now() < end { std::thread::sleep(std::time::Duration::from_millis(5)); s.drain(); }
    if part == "tests" { std::fs::remove_dir_all(&s.instances[0].dir).ok(); }
}

#[cfg(test)]
mod tests;
