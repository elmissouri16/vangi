//! The virtual devices in the sidebar, and what the panel says of a running emulator.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use rune::tok::{radius, space, type_};
use rune::{ClipboardContent, El, Key, KeyEvent, PopupMenu, TextEdit, Tx, col, row, text, text_input};

use super::apps::{Refusal, Step};
use super::device::{MOST, TURNS, place};
use super::virt::Virtual;
use crate::fold;
use crate::manage::recent::Change;
use crate::manage::{change_recent, rescue};
use crate::model::{Instance, Msg, State, Tab};
use crate::queue::Kind;
use crate::ui::{NOTE, Ui, choices as items};

/// How often to look for new devices: a glance at one small folder.
const LOOK_SECS: f64 = 5.0;

#[derive(Default)]
pub struct Virtuals {
    pub list: Vec<Virtual>,
    /// There is an SDK to have Android versions and devices in.
    sdk: bool,
    /// Those started here that are not running yet; with why, those that failed to.
    pub starting: HashMap<String, Option<String>>,
    /// The device that Launch opens apps in. `None`: apksim starts a simulator of its own for each.
    pub target: Option<PathBuf>,
    opening: Vec<Opening>,
    replace: Option<Replace>,
    next: f64,
    /// A text from a phone, on its way to the Mac's clipboard: only a window can put it there.
    pub copied: Option<String>,
    /// How the last use of a clipboard's button went, and whether it was to the phone.
    clip: Option<(bool, Result<String, String>)>,
    pub place_open: bool,
    pub place: TextEdit,
    place_error: Option<String>,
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
    s.background(|b| (b.virtuals(), b.sdk().is_some()), |s, (list, sdk)| {
        let news = list != s.virtuals.list;
        s.virtuals.list = list;
        if news { settle(s); }
        std::mem::replace(&mut s.virtuals.sdk, sdk) != sdk || news
    });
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
    s.background(move |b| (b.start_virtual(&id, failed), id), |s, (done, id)| match done {
        Ok(None) => false,
        Ok(Some(lacks)) => {
            let name = s.virtuals.list.iter().find(|v| v.id == id).map_or(id, |v| v.name.clone());
            s.note = Some(Err(format!("{name} has a made-up picture for a camera: {lacks}")));
            true
        }
        Err(why) => not_started(s, id, why),
    });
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

/// What stands under a running one's name in the sidebar: which Android it is, unless its name says so. Its panel has the
/// name that adb knows it by.
pub fn under(s: &State, i: &Instance) -> String {
    let device = s.device_of(i);
    if s.name_of(i).starts_with(device) { "Running".into() } else { device.into() }
}

/// The device that Launch opens apps in, if it is not apksim that does.
pub fn target(s: &State) -> Option<String> { s.virtuals.target.as_deref().and_then(|d| name_of(s, d)).map(|n| label(&n)) }

fn name_of(s: &State, dir: &Path) -> Option<String> { places(s).into_iter().find(|p| p.0 == dir).map(|p| p.1) }

/// A device that is no longer there cannot be launched in.
fn settle(s: &mut State) { if s.virtuals.target.as_ref().is_some_and(|d| name_of(s, d).is_none()) { s.virtuals.target = None; } }

/// The devices as a menu. An entry's id is the device's folder.
pub fn choices(s: &State) -> PopupMenu { menu(s, None, None) }

fn menu(s: &State, first: Option<&str>, now: Option<&str>) -> PopupMenu {
    let places = places(s);
    items(first.map(|f| (f, f.to_owned())).into_iter().chain(places.iter().filter_map(|(d, n)| Some((d.to_str()?, label(n))))), now)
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
    let now = target(s).unwrap_or_else(|| HERE.into());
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

/// The devices that could be started, under the running simulators, and the way to the window with all of them.
pub fn sidebar(s: &State, ui: Ui) -> Option<El> {
    let idle: Vec<&Virtual> = s.virtuals.list.iter().filter(|v| !s.instances.iter().any(|i| i.emulated && i.dir == v.dir)).collect();
    if s.virtuals.list.is_empty() && !s.virtuals.sdk { return None; }
    let t = ui.t;
    let open = !s.folded.contains(fold::EMULATOR);
    let all = ui.button("android-open", "Manage…", |_| {}).on_press(super::manager::open);
    Some(col().key("virtuals").w_full().pt(space::S2).child(fold::part(s, ui, fold::EMULATOR, "Android Emulator", Some(all))).children(idle.into_iter().filter(|_| open).map(|v| {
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

// ── its clipboard ──────────────────────────────────────────────────────────

/// Whether these keys are for the app in the phone: the Mac's Command is Android's Control.
pub fn shortcut(k: &KeyEvent) -> bool { shortcut_of(k).is_some() }

fn shortcut_of(k: &KeyEvent) -> Option<&'static str> {
    if k.mods.shift || k.mods.alt || k.mods.ctrl { return None; }
    Some(match k.key { Key::Command('v') => "paste", Key::Command('c') => "copy", Key::Command('x') => "cut", Key::Command('a') => "select-all", Key::Command('z') => "undo", _ => return None })
}

/// Keys pressed while the phone's screen has the focus. True when they went there.
pub fn key(s: &mut State, k: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(what) = shortcut_of(k).filter(|_| s.emulated()) else { return false };
    if what == "paste" { paste(s, tx, true); } else { s.input(what.into()); }
    true
}

/// Puts what the Mac's clipboard has now into the phone's, and pastes it. The clipboards are not kept the same behind
/// anyone's back: a password copied on the Mac stays there until it is pasted.
fn paste(s: &mut State, tx: &mut Tx, typed: bool) {
    let Some(port) = s.current().filter(|i| i.emulated).map(|i| i.port) else { return };
    tx.read_clipboard(move |s: &mut State, held: &ClipboardContent, _: &mut Tx| pasted(s, port, held.text(), typed));
}

pub(super) fn pasted(s: &mut State, port: u16, text: &str, typed: bool) {
    let why = if text.is_empty() { "The Mac’s clipboard has no text." } else if text.len() > MOST { "That is too long to paste into Android." } else {
        return s.enqueue(port, format!("paste {text}"), if typed { Kind::Input } else { Kind::Command });
    };
    s.virtuals.clip = Some((true, Err(why.into())));
}

/// A command has been answered. Texts from a clipboard go where they are for, and not into the log.
pub fn done(s: &mut State, port: u16, cmd: String, res: &mut Result<String, String>, typed: bool) -> String {
    if !s.instances.iter().any(|i| i.emulated && i.port == port) { return cmd; }
    let count = |n: usize| if n == 1 { "1 character".to_owned() } else { format!("{n} characters") };
    match cmd.split(' ').next() {
        Some("paste") => {
            let n = cmd.chars().count() - "paste ".len();
            if !typed { s.virtuals.clip = Some((true, res.clone().map(|_| format!("Pasted {}", count(n))))); }
            "paste".into()
        }
        Some("copy" | "cut" | "clipboard") => {
            if let Ok(text) = res {
                let n = text.chars().count();
                let text = std::mem::replace(text, count(n));
                // With nothing selected in the phone the Mac's clipboard stays as it is.
                if n > 0 { s.virtuals.copied = Some(text); }
            }
            if !typed { s.virtuals.clip = Some((false, res.as_ref().map_err(Clone::clone).and_then(|n| if n == "0 characters" { Err("The phone’s clipboard has no text.".into()) } else { Ok(format!("Copied {n}")) }))); }
            cmd
        }
        _ => cmd,
    }
}

// ── the panel ──────────────────────────────────────────────────────────────

/// The panel's tabs for an emulator.
pub const TABS: [(&str, &str, Tab); 3] = [("tab-emulator", "Device", Tab::Device), ("tab-debug", "App Log", Tab::Debug), ("tab-log", "Commands", Tab::Log)];

const LEVELS: [u8; 6] = [100, 75, 50, 25, 15, 5];
/// Where every emulator starts, then some on both sides of Greenwich and of the equator.
const PLACES: [(&str, &str); 8] = [("37.4220, -122.0840", "Mountain View"), ("37.7749, -122.4194", "San Francisco"), ("40.7128, -74.0060", "New York"), ("51.5074, -0.1278", "London"), ("48.8566, 2.3522", "Paris"),
    ("35.6762, 139.6503", "Tokyo"), ("-33.8688, 151.2093", "Sydney"), ("-23.5505, -46.6333", "São Paulo")];
const CUSTOM: &str = "custom";

fn same(a: (f64, f64), b: (f64, f64)) -> bool { (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4 }

/// Which of the places on offer it is at.
fn place_now(s: &State) -> Option<&'static (&'static str, &'static str)> { let now = s.dev.place?; PLACES.iter().find(|p| place(p.0).is_some_and(|p| same(p, now))) }

/// Notes what was accepted, so that its control shows it at once.
pub fn remember(s: &mut State, verb: &str, rest: &str) {
    let d = &mut s.dev;
    match (verb, &mut d.battery) {
        ("rotate", _) => d.turn = TURNS.iter().find(|t| t.0 == rest).map(|t| t.1),
        ("location", _) => d.place = place(rest),
        ("battery", Some(b)) => match rest.strip_prefix("charging ") { Some(on) => b.charging = on == "on", None => b.level = rest.parse().unwrap_or(b.level) },
        _ => {}
    }
}

pub(super) fn go_there(s: &mut State) {
    s.virtuals.place_error = match place(&s.virtuals.place.text) {
        Some((lat, lon)) => { s.send(format!("location {lat}, {lon}")); None }
        None => Some("Type latitude and longitude, like 48.8584, 2.2945".into()),
    };
}

/// What it can be set to. Nothing until its Android is up.
fn controls(s: &State, ui: Ui) -> Option<El> {
    let d = &s.dev;
    let at = d.place?;
    let turns: Vec<_> = ["Upright", "Left", "Right"].iter().zip(TURNS).map(|(label, (name, _))| (format!("turn-{name}"), *label)).collect();
    let mut rows = vec![ui.row("Rotation", None, ui.segmented(186.0, "segment", &turns, TURNS.iter().position(|t| Some(t.1) == d.turn), |s, i| s.send(format!("rotate {}", TURNS[i].0))))];
    if let Some(b) = d.battery {
        rows.push(ui.row("Battery", None, ui.menu("pick-battery", "Battery", &format!("{}%", b.level), |s| {
            let now = s.dev.battery.map(|b| b.level.to_string());
            choices_of(LEVELS.map(|l| (l.to_string(), format!("{l}%"))), now.as_deref())
        }, |s, id| s.send(format!("battery {id}")))));
        rows.push(ui.switch_row("charging", "Charging", b.charging, move |s| s.send(if b.charging { "battery charging off" } else { "battery charging on" })));
    }
    let name = place_now(s).map(|p| p.1);
    rows.push(ui.row("Location", Some(ui.note("place", format!("{:.4}, {:.4}", at.0, at.1))), ui.menu("pick-place", "Location", name.unwrap_or("Custom"), |s| {
        let now = place_now(s).map_or(CUSTOM, |p| p.0);
        items(PLACES.iter().map(|(at, name)| (*at, (*name).to_owned())).chain([(CUSTOM, "Custom…".to_owned())]), Some(now))
    }, |s, id| {
        s.virtuals.place_open = id == CUSTOM;
        s.virtuals.place_error = None;
        if id != CUSTOM { s.send(format!("location {id}")); }
    })));
    if s.virtuals.place_open {
        rows.push(col().key("place-row").w_full().px(space::S2).py(space::S2).gap(6.0)
            .child(row().w_full().gap(space::S2)
                .child(ui.field(false, text_input(&s.virtuals.place, type_::LABEL).key("place-typed").label("Latitude and longitude").single_line().grow(1.0).color(ui.t.text)
                    .placeholder("Latitude, longitude", ui.t.text_secondary)
                    .on_edit(|s: &mut State| &mut s.virtuals.place)
                    .on_input_change(|s: &mut State, _| s.virtuals.place_error = None)
                    .on_submit(|s: &mut State, _| go_there(s)), None))
                .child(ui.button("place-set", "Set", go_there)))
            .children(s.virtuals.place_error.as_ref().map(|e| ui.error("place-error", e.clone()))));
    }
    Some(ui.section("Device", rows, None).key("emulator-set"))
}

fn choices_of<const N: usize>(all: [(String, String); N], now: Option<&str>) -> PopupMenu { items(all.iter().map(|(id, name)| (id.as_str(), name.clone())), now) }

fn clipboards(s: &State, ui: Ui) -> El {
    let said = |to_phone: bool, hint: &str| match s.virtuals.clip.as_ref().filter(|c| c.0 == to_phone) {
        Some((_, Ok(r))) => ui.note("clip-said", r.clone()),
        Some((_, Err(e))) => ui.error("clip-said", e.clone()),
        None => ui.note(if to_phone { "clip-paste-hint" } else { "clip-copy-hint" }, hint),
    };
    ui.section("Clipboard", vec![
        ui.row("From the Mac", Some(said(true, "Or press ⌘V in the phone")), ui.button("clip-paste", "Paste", |_| {}).on_press(|s: &mut State, tx: &mut Tx| paste(s, tx, false))),
        ui.row("From the phone", Some(said(false, "⌘C there copies what is selected")), ui.button("clip-copy", "Copy", |s| s.send("clipboard"))),
    ], None).key("emulator-clipboard")
}

/// What there is to know of the selected emulator.
pub fn panel(s: &State, ui: Ui) -> El {
    let Some(i) = s.current() else { return col() };
    let dir = i.dir.clone();
    let open = ui.row("Open an app", None, ui.button("emulator-open", "Choose an APK…", |_| {}).on_press(move |s: &mut State, tx: &mut Tx| {
        s.virtuals.target = Some(dir.clone());
        s.choose_apk(true, tx);
    }));
    let mut rows = vec![open, ui.fact("Name", None, s.virtuals.list.iter().find(|v| v.dir == i.dir && !v.named).map_or(&i.apk, |v| &v.id)), ui.fact("System", None, s.device_of(i))];
    if let (Some((_, w, h)), Some((dw, dh))) = (&s.shot, s.dev.size) { rows.push(ui.fact("Screen", None, &format!("{w} × {h} px, {dw} × {dh} dp"))); }
    rows.push(ui.fact("In adb", None, &format!("emulator-{}", i.port)));
    let bare = s.virtuals.list.iter().any(|v| v.bare && v.dir == i.dir);
    let bare = bare.then(|| ui.notice("bare", "Made for automated tests").child(text("Its Android has no home screen, so it stays blank until you open an app in it.").w_full().wrap().font(NOTE).color(ui.t.text)));
    let controls = controls(s, ui);
    let clipboards = controls.is_some().then(|| clipboards(s, ui));
    col().w_full().gap(22.0).pb(space::S2).children(bare).children(controls).children(clipboards).child(ui.section("Google’s Android Emulator", rows,
        Some(ui.note("emulator-note", "It runs all of Android, so it starts slower than apksim and takes much more memory. The inspector, network conditions and recordings are for apksim’s simulators."))).key("emulator-is"))
}
