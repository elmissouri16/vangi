//! Testing and debugging: the app's log, what happened in it, failed requests, recordings and test runs.
//!
//! Each part works only while it is on show: the log's stream is open, and the others are read once a second.

use rune::tok::{Theme, radius, type_};
use rune::{Color, El, col, el, row, text};

use crate::model::{State, Tab};

mod events;
mod log;
mod mocked;
mod record;
mod runs;

pub use mocked::{command as mock, open as mock_open, spawn as mock_spawn};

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

/// Opens what the part on show needs and closes the rest. To be called when any of what it looks at changes.
pub fn sync(s: &mut State) {
    let on = s.visible && s.tab == Tab::Debug && s.current().is_some();
    let part = s.debug.part;
    log::sync(s, on && part == Part::Log && s.debug.log.past.is_none());
    if s.tab == Tab::Debug && !std::mem::replace(&mut s.debug.zone_asked, true) {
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

/// The window came on screen or left it.
pub fn shown(s: &mut State, _visible: bool) { sync(s); }

/// The Debug tab. It fills the panel and scrolls itself.
pub fn view(s: &State, t: Theme, dark: bool) -> El {
    let part = |key: &'static str, label: &'static str, which: Part| {
        let on = s.debug.part == which;
        el().key(key).role("tab").label(label).checked(on).focusable(true).grow(1.0).h(26.0).center().radius(radius::SM)
            .fill(if on { t.card } else { Color::TRANSPARENT }).hover(t.hover)
            .child(text(label).font(type_::LABEL).color(if on { t.text } else { t.text_secondary }))
            .on_press(move |s: &mut State| { s.debug.part = which; sync(s); })
    };
    let parts = row().w_full().padding(2.0).gap(2.0).radius(radius::MD).fill(t.control_track)
        .child(part("part-log", "App log", Part::Log)).child(part("part-events", "Events", Part::Events))
        .child(part("part-record", "Record", Part::Record)).child(part("part-tests", "Tests", Part::Tests));
    let name = match s.debug.part { Part::Log => "debug-log", Part::Events => "debug-events", Part::Record => "debug-record", Part::Tests => "debug-tests" };
    let alone = s.current().is_none();
    let body = match s.debug.part {
        Part::Log if !alone || s.debug.log.past.is_some() => log::view(s, t, dark),
        Part::Tests => runs::view(s, t, dark),
        Part::Events if !alone => events::view(s, t, dark),
        Part::Record if !alone => record::view(s, t, dark),
        _ => text("Select a simulator first.").font(type_::BODY).color(t.text_secondary),
    };
    col().w_full().h_full().min_h(0.0).gap(12.0).child(parts).child(col().key(name).w_full().grow(1.0).shrink().min_h(0.0).child(body))
}


/// A picture of one part of the tab, waited for until its answers are in.
pub fn scene(s: &mut State, part: &str) {
    s.tab = Tab::Debug;
    let done: fn(&State) -> bool = match part {
        "events" => { s.debug.part = Part::Events; |s| !s.debug.events.list.is_empty() }
        "record" => { s.debug.part = Part::Record; |s| s.debug.record.saved.len() == 2 }
        "tests" => {
            s.debug.part = Part::Tests;
            let dir = std::env::temp_dir().join(format!("apksim-ui-scene-{}", std::process::id()));
            let apk = dir.join("ComposeApp-debug.apk");
            std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&apk, "")).and_then(|_| std::fs::write(dir.join("launch.info"), format!("apk={}\n", apk.display()))).ok();
            s.instances[0].dir = dir;
            s.debug.runs.apk = Some("/tests/ComposeApp-debug-androidTest.apk".into());
            runs::start(s);
            |s| s.debug.runs.finished()
        }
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
