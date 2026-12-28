//! The virtual devices in the sidebar, and what the panel says of a running emulator.

use std::collections::HashMap;

use rune::tok::{radius, space};
use rune::{El, col, row, text};

use super::virt::Virtual;
use crate::model::{Msg, State, Tab};
use crate::ui::{NOTE, Ui};
use crate::view::part;

/// How often to look for new devices: a glance at one small folder.
const LOOK_SECS: f64 = 5.0;

#[derive(Default)]
pub struct Virtuals {
    pub list: Vec<Virtual>,
    /// Those started here that are not running yet; with why, those that failed to.
    pub starting: HashMap<String, Option<String>>,
    next: f64,
}

/// With the timer, while a window can be seen.
pub fn tick(s: &mut State) {
    if s.now < s.virtuals.next { return; }
    s.virtuals.next = s.now + LOOK_SECS;
    look(s);
}

pub fn look(s: &mut State) {
    s.background(|b| b.virtuals(), |s, list| { let news = list != s.virtuals.list; s.virtuals.list = list; news });
}

/// What runs has changed: one that was started here goes on the stage.
pub fn listed(s: &mut State) {
    let came: Vec<(String, u16)> = s.virtuals.list.iter().filter(|v| s.virtuals.starting.contains_key(&v.id))
        .filter_map(|v| Some((v.id.clone(), s.instances.iter().find(|i| i.emulated && i.dir == v.dir)?.port))).collect();
    for (id, port) in came {
        s.virtuals.starting.remove(&id);
        if s.touch.is_none() { s.arrive(port); }
    }
}

pub fn start(s: &mut State, id: String) {
    if s.virtuals.starting.get(&id).is_some_and(Option::is_none) { return; }
    s.virtuals.starting.insert(id.clone(), None);
    let (inbox, waker, name) = (s.inbox.clone(), s.waker.clone(), id.clone());
    let failed = Box::new(move |why: String| {
        inbox.lock().unwrap().push(Msg::Then(Box::new(move |s| not_started(s, name, why))));
        if let Some(w) = waker { w() }
    });
    s.background(move |b| (b.start_virtual(&id, failed).err(), id), |s, (why, id)| why.is_some_and(|w| not_started(s, id, w)));
}

/// One that had been running and has crashed says nothing here: it leaves the list.
fn not_started(s: &mut State, id: String, why: String) -> bool {
    let Some(w) = s.virtuals.starting.get_mut(&id) else { return false };
    *w = Some(why);
    true
}

/// The devices that could be started, under the running simulators.
pub fn sidebar(s: &State, ui: Ui) -> Option<El> {
    let idle: Vec<&Virtual> = s.virtuals.list.iter().filter(|v| !s.instances.iter().any(|i| i.emulated && i.dir == v.dir)).collect();
    if idle.is_empty() { return None; }
    let t = ui.t;
    Some(col().key("virtuals").w_full().pt(space::S2).child(part(ui, "Android Emulator", None)).children(idle.into_iter().map(|v| {
        let id = v.id.clone();
        let state = s.virtuals.starting.get(&v.id);
        let going = state.is_some_and(Option::is_none);
        let line = row().key(format!("virtual-{id}")).role("button").label(format!("Start {}", v.name)).focusable(true)
            .w_full().h(28.0).px(space::S2).gap(6.0).center_y().radius(radius::MD).hover(t.hover).press(t.press)
            .child(text(v.name.clone()).font(NOTE).color(t.text).grow(1.0).shrink().min_w(0.0).truncate_middle().help_when_truncated(v.name.clone()))
            .child(text(if going { "Starting…" } else { "Start" }).font(NOTE).color(t.text_secondary))
            .on_press(move |s: &mut State| start(s, id.clone()));
        col().w_full().child(line).children(state.and_then(Option::as_ref).map(|why| ui.error(&format!("virtual-error-{}", v.id), why.clone()).px(space::S2).pb(6.0)))
    })))
}

/// The panel's tabs for an emulator.
pub const TABS: [(&str, &str, Tab); 2] = [("tab-emulator", "Emulator", Tab::Device), ("tab-log", "Log", Tab::Log)];

/// What there is to know of the selected emulator.
pub fn panel(s: &State, ui: Ui) -> El {
    let Some(i) = s.current() else { return col() };
    let mut rows = vec![ui.fact("Device", None, &i.apk), ui.fact("System", None, s.device_of(i))];
    if let (Some((_, w, h)), Some((dw, dh))) = (&s.shot, s.dev.size) { rows.push(ui.fact("Screen", None, &format!("{w} × {h} px, {dw} × {dh} dp"))); }
    rows.push(ui.fact("In adb", None, &format!("emulator-{}", i.port)));
    let bare = s.virtuals.list.iter().any(|v| v.bare && v.dir == i.dir);
    let bare = bare.then(|| ui.notice("bare", "Made for automated tests").child(text("Its Android has no home screen, so it stays blank until an app is opened, with adb for now.").w_full().wrap().font(NOTE).color(ui.t.text)));
    col().w_full().gap(space::S3).children(bare).child(ui.section("Google’s Android Emulator", rows,
        Some(ui.note("emulator-note", "It runs all of Android, so it starts slower than apksim and takes much more memory. Its screen, touch and keys work here; settings, the inspector and debugging are for apksim’s simulators."))))
}
