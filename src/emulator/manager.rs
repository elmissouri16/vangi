//! The window with what Google's emulator keeps on this Mac: the virtual devices and the Android versions, what they
//! take of the disk, and deleting them; `getting` has the versions to get, `editor` the devices to make and change. It stands by itself, with or without the console.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use rune::tok::{self, space, type_};
use rune::{Cx, El, ScrollSpec, SharedWindowSpec, Tx, WindowHandle, col, row, text};

use super::camera::Access;
use super::disk::{Device, Held, Version, What};
use super::editor::{self, Editor};
use super::getting::{self, Gets};
use super::left::Left;
use super::store::EMULATOR;
use crate::manage::data::human;
use crate::model::State;
use crate::ui::{NOTE, SET, TRASH, Ui};
use crate::view::BAND;

pub const KEY: &str = "android";
/// Around the cards.
const EDGE: f32 = 16.0;
/// Reading it takes a look at each file's size: a few milliseconds, on a thread.
const LOOK: Duration = Duration::from_secs(3);

#[derive(Default)]
pub struct Manager {
    window: Option<WindowHandle>,
    /// `None` until it has been read.
    pub held: Option<Held>,
    next: Option<Instant>,
    /// Whose Delete was clicked, until it is confirmed.
    pub asked: Option<What>,
    pub going: Option<What>,
    pub failed: Option<(What, String)>,
    /// What was deleted or has arrived last.
    pub done: Option<String>,
    pub get: Gets,
    pub edit: Option<Editor>,
    /// Whether devices may use the Mac's camera, as far as it has been looked at.
    pub camera: Option<Access>,
}

impl Manager {
    /// What was asked, and what was said of the last thing done.
    pub fn clear(&mut self) { (self.asked, self.failed, self.done) = (None, None, None); }
}

/// Opens the window, or brings it forward.
pub fn open(s: &mut State, tx: &mut Tx) {
    s.android.get.seen();
    if s.android.window.is_some() { return tx.focus_window(KEY); }
    s.android.window = Some(tx.open_shared_window(window()));
    look(s);
    // For the updates of what is installed.
    getting::look(s);
}

pub fn window() -> SharedWindowSpec<State> {
    SharedWindowSpec::new(KEY, "Android Versions and Devices", (560.0, 560.0), view).min_size((440.0, 320.0)).titlebar(rune::Titlebar::new(BAND)).poll(poll)
        .on_close(|s: &mut State, _| { let m = &mut s.android; m.get.closed(); m.clear(); (m.window, m.next, m.edit) = (None, None, None); })
}

fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    if tx.window_visible() {
        tx.wake_at(now + 1.0);
        if s.android.next.is_none_or(|n| Instant::now() >= n) {
            // With another window in sight that has been done already.
            if !s.visible { s.refresh_instances(); }
            look(s);
        }
    }
    let (step, busy) = getting::tick(s);
    if busy && tx.window_visible() { tx.wake_at(now + 0.25); }
    let changed = s.drain() || step;
    if changed { crate::tray::sync(s); }
    changed
}

/// For a picture: the last version, about to be deleted, with the device that needs it.
pub fn scene(s: &mut State) {
    let Some(path) = s.android.held.as_ref().and_then(|h| h.versions.get(1)).map(|v| v.path.clone()) else { return };
    let with = users(s, &path).map(|d| d.id.clone()).collect();
    ask(s, What::Version { path, with });
}

pub fn look(s: &mut State) {
    s.android.next = Some(Instant::now() + LOOK);
    super::view::look(s);
    s.background(|b| b.held(), |s, held| {
        let news = s.android.held.as_ref() != Some(&held);
        s.android.held = Some(held);
        news
    });
    // It can be allowed in System Settings meanwhile.
    if s.android.edit.as_ref().is_some_and(|e| e.now.sees()) { may(s, false); }
}

/// Looks whether devices may use the Mac's camera. `ask`: the user is asked, if need be.
pub fn may(s: &mut State, ask: bool) { s.background(move |b| b.camera(ask), |s, a| s.android.camera.replace(a) != Some(a)); }

/// Whether it runs, or is about to.
pub fn runs(s: &State, d: &Device) -> bool { d.running || s.instances.iter().any(|i| i.emulated && i.dir == d.dir) || starts(s, d) }
fn starts(s: &State, d: &Device) -> bool { s.virtuals.starting.get(&d.id).is_some_and(Option::is_none) }

fn users<'a>(s: &'a State, path: &'a str) -> impl Iterator<Item = &'a Device> { s.android.held.iter().flat_map(|h| &h.devices).filter(move |d| d.needs.iter().any(|n| n == path)) }

pub fn ask(s: &mut State, what: What) { let m = &mut s.android; (m.asked, m.failed, m.done) = (Some(what), None, None); }

pub fn delete(s: &mut State) {
    if s.android.going.is_some() { return; }
    let Some(what) = s.android.asked.take() else { return };
    let name = name_of(s, &what);
    s.android.going = Some(what.clone());
    s.background(move |b| { let res = b.delete(&what); (what, res) }, move |s, (what, res)| {
        s.android.going = None;
        match res {
            Ok(freed) => {
                let gone = match &what { What::Data(_) | What::Left(_) => vec![], What::Device(id) => vec![id.clone()], What::Version { with, .. } => with.clone() };
                s.virtuals.starting.retain(|id, _| !gone.contains(id));
                let does = if matches!(what, What::Data(_)) { "Erased the data of" } else { "Deleted" };
                s.android.done = Some(if freed == 0 { format!("{does} {name}.") } else { format!("{does} {name}. {} are free again.", human(freed)) });
                // Now all of it can be changed.
                if let What::Data(id) = &what { if s.android.edit.is_some() { let done = s.android.done.take(); editor::open(s, id); s.android.done = done; } }
            }
            Err(why) => s.android.failed = Some((what, why)),
        }
        look(s);
        true
    });
}

fn name_of(s: &State, what: &What) -> String {
    let held = s.android.held.as_ref();
    match what {
        What::Device(id) | What::Data(id) => held.and_then(|h| h.devices.iter().find(|d| d.id == *id)).map(|d| d.name.clone()),
        What::Version { path, .. } => held.and_then(|h| h.versions.iter().find(|v| v.path == *path)).map(|v| format!("{} ({})", v.name, v.kind)),
        What::Left(what) => held.and_then(|h| h.left.iter().find(|r| r.what == *what)).map(|r| r.it.clone()),
    }.unwrap_or_else(|| "it".into())
}

/// `A`, `A and B`, `A, B and C`.
pub(super) fn list(names: &[&str]) -> String {
    match names { [] => String::new(), [one] => (*one).into(), [most @ .., last] => format!("{} and {last}", most.join(", ")) }
}

// ── what it looks like ─────────────────────────────────────────────────────

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let ui = Ui { t: tok::theme(dark), dark };
    let m = &s.android;
    let mut page = col().key("android").w_full().px(EDGE).pt(space::S1).pb(EDGE).gap(20.0);
    page = match &m.held {
        Some(_) if m.edit.is_some() && !m.get.open => page.children(m.edit.as_ref().map(|e| editor::view(s, e, ui))),
        Some(_) if m.get.open => page.child(getting::view(s, ui)),
        None => page.child(ui.note("android-looking", "Looking…").px(space::S3)),
        Some(h) => { let (own, busy) = getting::own(s, h, ui); let (above, below) = if busy { (Some(own), None) } else { (None, Some(own)) }; page.children(above).children(getting::no_emulator(s, ui)).child(devices(s, h, ui).key("devices")).child(versions(s, h, ui).key("versions")).children((!h.left.is_empty()).then(|| left(s, h, ui).key("left"))).children(below) }
    };
    let (title, back) = if let Some(e) = m.edit.as_ref().filter(|_| !m.get.open) { (e.of.as_ref().map_or("New Device", |o| o.1.name.as_str()), Some(ui.step("editor-back", "Back", true, editor::close))) } else if m.get.open { ("Get an Android Version", Some(ui.step("get-back", "Back", true, |s| getting::page(s, false)))) } else { ("Android Versions and Devices", None) };
    let band = row().key("band").w_full().h(BAND).pl(cx.chrome_insets().leading.max(2.0) + 12.0).pr(12.0).gap(space::S2).center_y().window_drag().children(back)
        .child(text(title.to_owned()).font(type_::LABEL).color(ui.t.text_secondary).grow(1.0).shrink().min_w(0.0).truncate());
    let done = m.done.as_ref().map(|d| ui.note("android-done", d.clone()).px(EDGE + space::S3).pb(space::S3));
    col().w_full().h_full().fill(ui.t.bg).child(band)
        .child(page.scroll(ScrollSpec { stick_bottom: false }).grow(1.0).shrink().min_h(0.0)).children(done).children(m.edit.as_ref().filter(|_| !m.get.open).map(|e| editor::buttons(e, ui))).children(m.get.shows_licence().then(|| getting::licence_buttons(s, ui)))
}

fn sum(ui: Ui, key: &str, bytes: impl Iterator<Item = u64>) -> Option<El> {
    let all: u64 = bytes.sum();
    (all > 0).then(|| text(human(all)).key(key.to_owned()).font(NOTE).color(ui.t.text_secondary).pr(space::S3))
}

fn devices(s: &State, h: &Held, ui: Ui) -> El {
    let mut rows: Vec<El> = h.devices.iter().map(|d| device(s, h, d, ui)).collect();
    if rows.is_empty() { rows.push(ui.note("no-devices", "No virtual devices yet.").px(space::S2).py(10.0)); }
    let side = row().gap(space::S1).center_y().children(sum(ui, "devices-size", h.devices.iter().map(|d| d.bytes)))
        .children(h.sdk.is_some().then(|| ui.button("device-new", "New Device…", editor::new)));
    ui.section_with("Devices", Some(side), rows, None)
}

fn device(s: &State, h: &Held, d: &Device, ui: Ui) -> El {
    let what = What::Device(d.id.clone());
    let port = s.instances.iter().find(|i| i.emulated && i.dir == d.dir).map(|i| i.port);
    let lost = d.needs.iter().any(|n| !h.versions.iter().any(|v| v.path == *n));
    // Not its id: that is for programs. Two that would have the same name have it in the name.
    let state = if starts(s, d) { "Starting…" } else if runs(s, d) { "Running" } else { "Not running" };
    let sub = [Some(d.android.clone()).filter(|a| !d.name.starts_with(a.as_str())), Some(state.to_owned())];
    let sub = ui.note(&format!("device-sub-{}", d.id), sub.into_iter().flatten().collect::<Vec<_>>().join(" · "));
    let id = d.id.clone();
    let does = match port {
        Some(p) => Some(ui.button(format!("device-show-{id}"), "Show", |_| {}).on_press(move |s: &mut State, tx: &mut Tx| { s.select(p); crate::tray::console(s, tx); })),
        None if runs(s, d) || lost || h.lacks.iter().any(|l| l == EMULATOR) => None,
        None => { let id = id.clone(); Some(ui.button(format!("device-start-{id}"), "Start", move |s| super::view::start(s, id.clone()))) }
    };
    let error = if lost { Some(d.needs.iter().find_map(|n| getting::state(s, n)).unwrap_or_else(|| "Its Android version is not on this Mac, so it cannot start.".to_owned())) } else { s.virtuals.starting.get(&d.id).cloned().flatten() };
    let says = if runs(s, d) { Err(format!("{} is running. Quit it first.", d.name)) } else { Ok((format!("This deletes {}, with its apps and all they have stored. It cannot be undone.", d.name), "Delete")) };
    let edit = { let id = id.clone(); ui.glyph(format!("device-edit-{id}"), &SET, &format!("Change {}", d.name), ui.t.text_secondary, move |s| editor::open(s, &id)) };
    let does = Some(row().gap(space::S1).center_y().children(does).child(edit));
    entry(s, ui, Entry { key: format!("device-{id}"), name: &d.name, sub, bytes: d.bytes, does, error, what, says })
}

fn versions(s: &State, h: &Held, ui: Ui) -> El {
    let mut rows = getting::coming(s, ui);
    rows.extend(h.versions.iter().map(|v| version(s, v, ui)));
    let foot = match &h.sdk {
        None => { rows.push(ui.note("no-sdk", "There is no home folder for them.").px(space::S2).py(10.0)); None }
        Some(sdk) => {
            if rows.is_empty() { rows.push(ui.note("no-versions", "No Android versions yet.").px(space::S2).py(10.0)); }
            ui.foot(getting::goes_on(s, ui, false).into_iter().chain([ui.note("android-where", format!("Shared with Android Studio, in {}", home_short(sdk)))]).collect())
        }
    };
    let side = row().gap(space::S1).center_y().children(sum(ui, "versions-size", h.versions.iter().map(|v| v.bytes)))
        .children(h.sdk.is_some().then(|| ui.button("get-open", "Get a Version…", |s| getting::page(s, true))));
    ui.section_with("Android Versions", Some(side), rows, foot)
}

/// What nothing uses. Not there when there is none.
fn left(s: &State, h: &Held, ui: Ui) -> El {
    let rows = h.left.iter().map(|r| {
        let key = match &r.what { Left::Emulator(n) => format!("left-{n}"), Left::Device(n) => format!("left-device-{n}"), Left::Broken => "left-broken".into(), Left::Downloads => "left-downloads".into(), Left::Folders(_) => "left-folders".into() };
        entry(s, ui, Entry { sub: ui.note(&format!("{key}-sub"), r.is.clone()), key, name: &r.name, bytes: r.bytes, does: None, error: None, what: What::Left(r.what.clone()), says: Ok((r.sure.clone(), "Delete")) })
    }).collect();
    ui.section_with("Leftovers", sum(ui, "left-size", h.left.iter().map(|r| r.bytes)), rows, Some(ui.note("left-note", "Nothing uses these. They are deleted only when you say so.")))
}

/// With `~` for the home folder.
fn home_short(p: &std::path::Path) -> String {
    std::env::var_os("HOME").map(PathBuf::from).and_then(|h| Some(format!("~/{}", p.strip_prefix(h).ok()?.display()))).unwrap_or_else(|| p.display().to_string())
}

fn version(s: &State, v: &Version, ui: Ui) -> El {
    let users: Vec<&Device> = users(s, &v.path).collect();
    let names: Vec<&str> = users.iter().map(|d| d.name.as_str()).collect();
    let with: Vec<String> = users.iter().map(|d| d.id.clone()).collect();
    let used = if names.is_empty() { "Not used".into() } else { format!("Used by {}", list(&names)) };
    let sub = [Some(v.kind.clone()), Some(format!("API {}", v.api)), v.foreign.as_ref().map(|a| format!("for {a}")), Some(used)];
    let key = v.path.replace('/', "-");
    let one = names.len() == 1;
    let says = match users.iter().find(|d| runs(s, d)) {
        Some(d) => Err(format!("{} needs it and is running. Quit it first.", d.name)),
        None if names.is_empty() => Ok((format!("This deletes {} ({}). No device uses it, and it can be downloaded again.", v.name, v.kind), "Delete")),
        None => Ok((format!("{} {} it and {} deleted too, with all that is stored there. It cannot be undone.", list(&names), if one { "needs" } else { "need" }, if one { "is" } else { "are" }), if one { "Delete Both" } else { "Delete All" })),
    };
    let (does, below) = getting::update(s, ui, &format!("version-{key}"), v);
    entry(s, ui, Entry { sub: ui.note(&format!("version-sub-{key}"), sub.into_iter().flatten().collect::<Vec<_>>().join(" · ")), key: format!("version-{key}"), name: &v.name, bytes: v.bytes, does,
        error: (!v.whole).then(|| "Incomplete: a download or a deletion broke off.".into()), what: What::Version { path: v.path.clone(), with }, says }).children(below)
}

struct Entry<'a> {
    key: String, name: &'a str, sub: El, bytes: u64, does: Option<El>, error: Option<String>,
    what: What,
    /// What deleting it means and the word for it, or why it cannot be.
    says: Result<(String, &'static str), String>,
}

/// Whether both are about the same thing, whichever devices go with it.
fn same(a: &What, b: &What) -> bool {
    match (a, b) { (What::Device(a), What::Device(b)) | (What::Data(a), What::Data(b)) => a == b, (What::Version { path: a, .. }, What::Version { path: b, .. }) => a == b, (What::Left(a), What::Left(b)) => a == b, _ => false }
}

fn entry(s: &State, ui: Ui, e: Entry) -> El {
    let (m, key, what) = (&s.android, &e.key, e.what.clone());
    let on = |w: &Option<What>| w.as_ref().is_some_and(|w| same(w, &e.what));
    let end = if on(&m.going) { text("Deleting…").key(format!("{key}-going")).font(NOTE).color(ui.t.text_secondary).pr(6.0) }
        else { ui.glyph(format!("{key}-delete"), &TRASH, &format!("Delete {}", e.name), ui.t.text_secondary, move |s| ask(s, what.clone())) };
    let side = row().gap(space::S2).center_y().children((e.bytes > 0).then(|| text(human(e.bytes)).font(NOTE).color(ui.t.text_secondary))).children(e.does).child(end);
    let mut c = col().key(key.clone()).w_full().child(ui.row(e.name, Some(e.sub), side));
    if let Some(why) = e.error { c = c.child(ui.error(&format!("{key}-error"), why).px(space::S2).pb(space::S2)); }
    if let Some((_, why)) = m.failed.as_ref().filter(|f| same(&f.0, &e.what)) { c = c.child(ui.error(&format!("{key}-failed"), why.clone()).px(space::S2).pb(space::S2)); }
    // What was asked holds only as long as the same devices would go with it.
    if m.asked.as_ref() != Some(&e.what) { return c; }
    let cancel = ui.button(format!("{key}-cancel"), "Cancel", |s| s.android.asked = None);
    c.child(match e.says {
        Ok((says, word)) => ui.confirm(ui.note(&format!("{key}-sure"), says).color(ui.t.text), cancel, ui.go(format!("{key}-go"), word, delete)),
        Err(why) => col().w_full().px(space::S2).py(space::S2).gap(10.0).child(ui.error(&format!("{key}-busy"), why)).child(row().w_full().child(rune::el().grow(1.0)).child(cancel)),
    })
}

#[cfg(test)]
mod tests;
