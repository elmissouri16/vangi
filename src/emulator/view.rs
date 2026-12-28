//! The virtual devices in the sidebar, and what the panel says of a running emulator.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::tok::{radius, space};
use rune::{El, PopupMenu, Tx, col, row, text};

use super::apps::{Refusal, Step};
use super::virt::Virtual;
use crate::manage::recent::Change;
use crate::manage::{change_recent, rescue};
use crate::model::{Instance, Msg, State, Tab};
use crate::ui::{NOTE, Ui};
use crate::view::part;

/// How often to look for new devices: a glance at one small folder.
const LOOK_SECS: f64 = 5.0;

#[derive(Default)]
pub struct Virtuals {
    pub list: Vec<Virtual>,
    /// Those started here that are not running yet; with why, those that failed to.
    pub starting: HashMap<String, Option<String>>,
    /// The device that Launch opens apps in. `None`: apksim starts a simulator of its own for each.
    pub target: Option<PathBuf>,
    opening: Vec<Opening>,
    replace: Option<Replace>,
    next: f64,
}

/// An app on its way into a device.
struct Opening { dir: PathBuf, stop: Arc<AtomicBool> }

/// An app that cannot be installed over the build that is there, until it is decided.
struct Replace { dir: PathBuf, apk: PathBuf, package: String }

/// With the timer, while a window can be seen.
pub fn tick(s: &mut State) {
    if s.now < s.virtuals.next { return; }
    s.virtuals.next = s.now + LOOK_SECS;
    look(s);
}

pub fn look(s: &mut State) {
    s.background(|b| b.virtuals(), |s, list| { let news = list != s.virtuals.list; s.virtuals.list = list; if news { settle(s); } news });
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
    *w = Some(why.clone());
    // The app that was to be opened in it has nowhere to go.
    if let Some(v) = s.virtuals.list.iter().find(|v| v.id == id).cloned() {
        let n = s.virtuals.opening.len();
        s.virtuals.opening.retain(|o| { let its = o.dir == v.dir; if its { o.stop.store(true, Ordering::Relaxed); } !its });
        if s.virtuals.opening.len() != n { s.note = Some(Err(format!("{} did not start: {why}", v.name))); }
    }
    true
}

// ── opening an app ─────────────────────────────────────────────────────────

/// Where apps can be opened besides apksim: the devices that could run, and those that do and are listed nowhere.
pub fn places(s: &State) -> Vec<(PathBuf, String)> {
    let mut all: Vec<_> = s.virtuals.list.iter().map(|v| (v.dir.clone(), v.name.clone())).collect();
    for i in s.instances.iter().filter(|i| i.emulated) { if !all.iter().any(|(d, _)| *d == i.dir) { all.push((i.dir.clone(), i.apk.clone())); } }
    all
}

/// The name with what it is, where that is not plain from the place.
pub fn label(name: &str) -> String { if name.contains("Emulator") { name.to_owned() } else { format!("{name} (Emulator)") } }

/// What stands under a running one's name in the sidebar.
pub fn under(s: &State, i: &Instance) -> String {
    let device = s.device_of(i);
    // Its name says already which Android it is. The id is what other tools call it.
    let what = s.virtuals.list.iter().find(|v| v.dir == i.dir && !v.named).filter(|v| v.name.starts_with(device)).map_or(device, |v| v.id.as_str());
    format!("{what} · emulator-{}", i.port)
}

fn name_of(s: &State, dir: &Path) -> Option<String> { places(s).into_iter().find(|p| p.0 == dir).map(|p| p.1) }

/// A device that is no longer there cannot be launched in.
fn settle(s: &mut State) { if s.virtuals.target.as_ref().is_some_and(|d| name_of(s, d).is_none()) { s.virtuals.target = None; } }

/// The devices as a menu. An entry's id is the device's folder.
pub fn choices(s: &State) -> PopupMenu { menu(s, None, None) }

fn menu(s: &State, first: Option<&str>, now: Option<&str>) -> PopupMenu {
    let places = places(s);
    crate::ui::choices(first.map(|f| (f, f.to_owned())).into_iter().chain(places.iter().filter_map(|(d, n)| Some((d.to_str()?, label(n))))), now)
}

/// Opens an APK in a device, which is started first if it has to be. What the app has stored there stays, unless the
/// package that is there is to be replaced.
pub fn open(s: &mut State, dir: PathBuf, apk: PathBuf, replace: Option<String>) {
    rescue::forget(s);
    s.virtuals.replace = None;
    let Some(device) = name_of(s, &dir) else { s.note = Some(Err("That virtual device is no longer there.".into())); return settle(s) };
    if s.virtuals.opening.iter().any(|o| o.dir == dir) { s.note = Some(Err(format!("{device} is still getting the last app. Try again when it is open."))); return; }
    let file = apk.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let stop = Arc::new(AtomicBool::new(false));
    s.virtuals.opening.push(Opening { dir: dir.clone(), stop: stop.clone() });
    if s.instances.iter().any(|i| i.emulated && i.dir == dir) { s.note = Some(Ok(format!("Installing {file} in {device}…"))); }
    else {
        s.note = Some(Ok(format!("Starting {device}. {file} opens when Android is up.")));
        if let Some(id) = s.virtuals.list.iter().find(|v| v.dir == dir).map(|v| v.id.clone()) { start(s, id); }
        if stop.load(Ordering::Relaxed) { return; }
    }
    let (inbox, waker) = (s.inbox.clone(), s.waker.clone());
    let (to, from, mine) = (dir.clone(), apk.clone(), stop.clone());
    let ended = move |s: &mut State, res: Result<(), Refusal>| {
        let n = s.virtuals.opening.len();
        s.virtuals.opening.retain(|o| !Arc::ptr_eq(&o.stop, &mine));
        if s.virtuals.opening.len() == n { return false; } // it was told already that the device did not start
        if let Err(r) = res {
            s.note = Some(Err(format!("{file}: {}", r.why)));
            s.virtuals.replace = r.replace.map(|package| Replace { dir, apk, package });
            s.sidebar = true; // it stands there
        }
        true
    };
    s.background(move |b| {
        // All by the same way, so that the end comes last.
        let tell = |f: Box<dyn FnOnce(&mut State) -> bool + Send>| { inbox.lock().unwrap().push(Msg::Then(f)); if let Some(w) = &waker { w() } };
        let step = |step: Step| {
            let (apk, words) = (from.clone(), format!("Installing {} in {device}…", from.file_name().unwrap_or_default().to_string_lossy()));
            tell(Box::new(move |s| { stepped(s, step, apk, words); true }));
        };
        let res = b.open_app(&to, &from, replace.as_deref(), &stop, &step);
        tell(Box::new(move |s| ended(s, res)));
    }, |_, ()| false);
}

fn stepped(s: &mut State, step: Step, apk: PathBuf, words: String) {
    match step {
        Step::Installing => s.note = Some(Ok(words)),
        Step::Open(port) => {
            s.note = None;
            change_recent(s, Change::Add(apk));
            // It is the one they asked for, unless a finger is on another's screen.
            if s.touch.is_none() && s.instances.iter().any(|i| i.port == port) { s.arrive(port); }
        }
    }
}

/// Where Launch opens apps. Nothing to choose without a virtual device.
pub fn run_in(s: &State, ui: Ui) -> Option<El> {
    const HERE: &str = "apksim";
    if places(s).is_empty() { return None; }
    let now = s.virtuals.target.as_deref().and_then(|d| name_of(s, d)).map(|n| label(&n)).unwrap_or_else(|| HERE.into());
    let menu = ui.menu("run-in", "Run in", &now, |s| menu(s, Some(HERE), s.virtuals.target.as_ref().map_or(Some(HERE), |d| d.to_str())), |s, id| s.virtuals.target = (id != HERE).then(|| id.into()));
    Some(row().key("row-run-in").w_full().h(34.0).pl(space::S2).gap(space::S2).center_y().child(text("Run in").font(NOTE).color(ui.t.text).grow(1.0)).child(menu))
}

/// Under the word that another build is in the way.
pub fn replace(s: &State, ui: Ui) -> Option<El> {
    let r = s.virtuals.replace.as_ref().filter(|_| matches!(s.note, Some(Err(_))))?;
    let says = format!("To install this one, {} has to be removed from the device, with everything it has stored there.", r.package);
    Some(ui.confirm(ui.note("replace-sure", says).color(ui.t.text), ui.button("replace-cancel", "Cancel", |s| s.virtuals.replace = None),
        ui.go("replace-go", "Erase and Install", |s| if let Some(r) = s.virtuals.replace.take() { open(s, r.dir, r.apk, Some(r.package)); })).key("replace"))
}

// ── the sidebar ────────────────────────────────────────────────────────────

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
            .child(text(v.name.clone()).font(NOTE).color(t.text).grow(1.0).shrink().min_w(0.0).truncate_middle().help(if v.named { v.name.clone() } else { v.id.clone() }))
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
    let mut rows = vec![ui.fact("Device", None, s.virtuals.list.iter().find(|v| v.dir == i.dir && !v.named).map_or(&i.apk, |v| &v.id)), ui.fact("System", None, s.device_of(i))];
    if let (Some((_, w, h)), Some((dw, dh))) = (&s.shot, s.dev.size) { rows.push(ui.fact("Screen", None, &format!("{w} × {h} px, {dw} × {dh} dp"))); }
    rows.push(ui.fact("In adb", None, &format!("emulator-{}", i.port)));
    let dir = i.dir.clone();
    rows.push(ui.row("Open an app", None, ui.button("emulator-open", "Choose an APK…", |_| {}).on_press(move |s: &mut State, tx: &mut Tx| {
        s.virtuals.target = Some(dir.clone());
        s.choose_apk(true, tx);
    })));
    let bare = s.virtuals.list.iter().any(|v| v.bare && v.dir == i.dir);
    let bare = bare.then(|| ui.notice("bare", "Made for automated tests").child(text("Its Android has no home screen, so it stays blank until you open an app in it.").w_full().wrap().font(NOTE).color(ui.t.text)));
    col().w_full().gap(space::S3).children(bare).child(ui.section("Google’s Android Emulator", rows,
        Some(ui.note("emulator-note", "It runs all of Android, so it starts slower than apksim and takes much more memory. Its screen, touch and keys work here; settings, the inspector and debugging are for apksim’s simulators."))))
}
