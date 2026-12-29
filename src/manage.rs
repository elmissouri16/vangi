//! Managing simulators: launching and quitting them, recent APKs, what an app has stored, and who may control
//! a simulator.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rune::tok::{radius, space, type_};
use rune::{Color, El, ScrollSpec, TextEdit, Tx, col, el, row, text, text_input};

use crate::fold;
use crate::model::{Instance, LogLine, Msg, State, Tab};
use crate::ui::{CLOSE, NOTE, POWER, Ui, choices};

pub mod adb;
pub mod data;
pub mod launch;
pub mod recent;
pub mod rescue;

use data::{Facts, Slot};
use launch::Options;
use recent::{Change, Recent};

/// A second click this soon is one hand's double click, not an answer.
const DOUBLE: Duration = Duration::from_millis(400);
/// How long `Quit?` waits for the second click.
const ARMED: Duration = Duration::from_secs(4);
/// How long quitting may take before the row says that it has not.
const PATIENCE: Duration = Duration::from_secs(10);
/// The timer has not run for this long: the window was out of sight, and files may have come and gone.
const AWAY: Duration = Duration::from_secs(3);

/// Where a simulator is on its way out.
#[derive(Clone, Debug, PartialEq)]
pub enum Leaving {
    /// One click on Quit: the next one means it.
    Asked(Instant),
    Going(Instant),
    /// It is still there, and why.
    Stayed(String),
}

/// What the App tab shows of one simulator's app.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stored { pub port: u16, pub pid: u32, pub package: String, pub activity: String, pub facts: Facts, pub slots: Vec<Slot> }

/// A launch whose simulator has not shown up yet.
#[derive(Default)]
struct Starting { apk: String, before: Vec<u32>, path: PathBuf, fixes: Vec<rescue::Fix>, second: bool }

#[derive(Default)]
pub struct Manage {
    /// By process, since a port may be taken by another.
    pub leaving: HashMap<u32, Leaving>,
    pub recent: Vec<Recent>,
    /// Where the recent APKs are kept. `None`, as in tests: nowhere.
    pub folder: Option<PathBuf>,
    pub options: Options,
    pub options_open: bool,
    /// The field for another device or size is open.
    other_open: bool,
    pub stored: Option<Result<Stored, String>>,
    reading: bool,
    read_again: bool,
    /// The slot whose Erase was clicked, until it is confirmed.
    pub erase: Option<String>,
    pub erased: Option<Result<String, String>>,
    erasing: bool,
    /// The simulator whose Take over was clicked, until it is confirmed.
    pub takeover: Option<u16>,
    /// Why the last claim or release failed.
    pub claim_error: Option<String>,
    /// The simulators this window holds the lease of.
    pub(crate) held: Vec<u16>,
    starting: Vec<Starting>,
    /// What can be done about the last failure.
    offer: Option<rescue::Offer>,
    trials: Vec<rescue::Trial>,
    /// To be started as soon as apksim is on this Mac.
    waits: Vec<rescue::Try>,
    pub adb: adb::Adb,
    seen: Option<Instant>,
    /// Read the stored data once more with the next tick.
    settle: bool,
}

/// Has the view drawn again after a change made in `tick`, which cannot say so itself.
fn redraw(s: &State) { s.inbox.lock().unwrap().push(Msg::Then(Box::new(|_| true))); }

/// About once a second while the window can be seen.
pub fn tick(s: &mut State) {
    let now = Instant::now();
    match s.manage.seen.replace(now) {
        None => restore(s),
        Some(last) if now - last > AWAY => look_again(s),
        Some(_) => {}
    }
    if overdue(s) { redraw(s); }
    if std::mem::take(&mut s.manage.settle) { shown(s); }
    rescue::tick(s);
    adb::tick(s);
}

/// Gives up on what takes too long to quit, and forgets a `Quit?` that nobody answered. True when there was any.
pub fn overdue(s: &mut State) -> bool {
    let now = Instant::now();
    let mut changed = false;
    s.manage.leaving.retain(|_, l| match l {
        Leaving::Asked(at) if now - *at > ARMED => { changed = true; false }
        Leaving::Going(at) if now - *at > PATIENCE => {
            changed = true;
            *l = Leaving::Stayed("It has not quit. It may be busy: wait, or try again.".into());
            true
        }
        _ => true,
    });
    changed
}

/// Whether something was launched that has not shown up yet.
pub fn coming(s: &State) -> bool { !s.manage.starting.is_empty() || s.virtuals.starting.values().any(Option::is_none) }

/// Another simulator is selected, or none.
pub fn switched(s: &mut State) {
    let m = &mut s.manage;
    (m.stored, m.erase, m.erased, m.takeover, m.claim_error) = (None, None, None, None, None);
    shown(s);
    adb::switched(s);
}

/// A tab was opened.
pub fn shown(s: &mut State) {
    if s.on_show(Tab::App) { read_stored(s); adb::read(s); }
}

/// What runs has changed.
pub fn listed(s: &mut State) {
    let State { instances, manage: m, .. } = s;
    m.leaving.retain(|pid, _| instances.iter().any(|i| i.pid == *pid));
    m.held.retain(|port| instances.iter().any(|i| i.port == *port));
    let mut came: Vec<(u16, u32, Starting)> = vec![];
    m.starting.retain_mut(|l| match instances.iter().find(|i| i.apk == l.apk && !l.before.contains(&i.pid) && !came.iter().any(|c| c.1 == i.pid)) {
        Some(i) => { came.push((i.port, i.pid, std::mem::take(l))); false }
        None => true,
    });
    // One file launched twice comes up twice: none of these is what the rest still wait for.
    for l in &mut m.starting { l.before.extend(came.iter().map(|c| c.1)); }
    // It is the one they asked for, unless a finger is on another's screen.
    if let Some(port) = came.last().map(|c| c.0) {
        if s.manage.starting.is_empty() { s.note = None; }
        for (_, pid, l) in came { rescue::came(s, l, pid); }
        if s.touch.is_none() { s.arrive(port); }
    }
    shown(s); // a slot may be free now, or taken
    s.manage.settle = true; // a simulator leaves the list a moment before it lets go of its data
}

/// The app is quitting: whoever wants control next should not have to wait ten minutes for it.
pub fn closing(s: &mut State) {
    adb::closing(s);
    for port in std::mem::take(&mut s.manage.held) {
        // One that does not answer would keep the window from closing.
        if s.backend.trouble(port).is_none() { s.backend.ask(port, &["claim release"]); }
    }
}

// ── quitting ───────────────────────────────────────────────────────────────

/// A click on a row's Quit. The first asks; one after it, not at once and not much later, quits.
pub fn press_quit(s: &mut State, pid: u32, port: u16) {
    let now = Instant::now();
    match s.manage.leaving.get(&pid) {
        Some(Leaving::Going(_)) => return,
        Some(Leaving::Asked(at)) if now - *at < DOUBLE => return,
        Some(Leaving::Asked(at)) if now - *at <= ARMED => {}
        _ => {
            s.manage.leaving.retain(|_, l| !matches!(l, Leaving::Asked(_)));
            s.manage.leaving.insert(pid, Leaving::Asked(now));
            return;
        }
    }
    quit(s, pid, port);
}

/// Quits a simulator, without asking.
pub fn quit(s: &mut State, pid: u32, port: u16) {
    if let Some(Leaving::Going(_)) = s.manage.leaving.get(&pid) { return; }
    s.manage.leaving.insert(pid, Leaving::Going(Instant::now()));
    s.background(move |b| {
        // The port may have passed to another simulator since the row was drawn.
        if !b.instances().iter().any(|i| i.pid == pid && i.port == port) { return None; }
        b.command(port, "quit").err()
    }, move |s, failed| {
        // It ends without an answer, so only a refusal says anything. The list tells whether it went.
        if let Some(e) = failed.filter(|e| refused(e)) {
            s.log.push(LogLine { cmd: "quit".into(), reply: Err(e) });
            s.manage.leaving.insert(pid, Leaving::Stayed("Another program controls it. Take over first, in the App tab.".into()));
        }
        s.refresh_instances();
        true
    });
}

/// What stands at the end of a simulator's row in the sidebar.
pub fn row_end(s: &State, i: &Instance, ui: Ui) -> El {
    let (pid, port) = (i.pid, i.port);
    match s.manage.leaving.get(&pid) {
        Some(Leaving::Going(_)) => text("Quitting…").key(format!("quitting-{port}")).font(NOTE).color(ui.t.text_secondary).pr(4.0),
        Some(Leaving::Asked(_)) => ui.go(format!("quit-{port}"), "Quit?", move |s| press_quit(s, pid, port)).px(8.0).label(format!("Confirm quitting {}", s.name_of(i))),
        _ => ui.glyph(format!("quit-{port}"), &POWER, &format!("Quit {}", s.name_of(i)), ui.t.text_secondary, move |s| press_quit(s, pid, port)),
    }
}

/// What stands under a simulator's row: why it has not quit.
pub fn row_note(s: &State, i: &Instance, ui: Ui) -> Option<El> {
    let Some(Leaving::Stayed(why)) = s.manage.leaving.get(&i.pid) else { return None };
    Some(ui.error(&format!("stayed-{}", i.port), why.clone()).px(10.0).pb(6.0))
}

// ── launching ──────────────────────────────────────────────────────────────

fn restore(s: &mut State) {
    let Some(folder) = s.manage.folder.clone() else { return };
    if s.auto { crate::emulator::getting::first(s); }
    s.background(move |_| (recent::look(recent::read(&folder)), fold::read(&folder), crate::quit::read(&folder)), |s, (list, folded, choice)| { (s.manage.recent, s.folded, s.quit.choice) = (list, folded, choice); true });
}

/// Looks whether the recent files are still there.
fn look_again(s: &mut State) {
    if s.manage.recent.is_empty() { return; }
    let paths = s.manage.recent.iter().map(|r| r.path.clone()).collect();
    s.background(move |_| recent::look(paths), |s, list| {
        let mut changed = false;
        for new in list {
            if let Some(r) = s.manage.recent.iter_mut().find(|r| r.path == new.path) { changed |= r.missing != new.missing; r.missing = new.missing; }
        }
        changed
    });
}

pub(crate) fn change_recent(s: &mut State, change: Change) {
    let mut paths: Vec<PathBuf> = s.manage.recent.iter().map(|r| r.path.clone()).collect();
    recent::apply(&mut paths, &change);
    let old = std::mem::take(&mut s.manage.recent);
    s.manage.recent = paths.into_iter().map(|path| Recent { missing: old.iter().any(|r| r.missing && r.path == path && !matches!(change, Change::Add(_))), path }).collect();
    let Some(folder) = s.manage.folder.clone() else { return };
    s.background(move |_| recent::save(&folder, &change).err(), |s, failed| {
        let Some(e) = failed else { return false };
        s.log.push(LogLine { cmd: "save the recent APKs".into(), reply: Err(e.to_string()) });
        true
    });
}

/// Starts the chosen APK with the chosen options.
pub fn launch(s: &mut State) {
    let Some(apk) = s.apk.clone() else { return };
    if let Some(dir) = s.virtuals.target.clone() { return crate::emulator::view::open(s, dir, apk, None); }
    s.manage.offer = None;
    let args = match s.manage.options.flags() {
        Ok(flags) => flags,
        Err(e) => { s.manage.options_open = true; fold::unfold(s, fold::LAUNCH); s.note = Some(Err(e)); return; }
    };
    // It erases what the app has stored: never by a setting left on.
    s.manage.options.fresh = false;
    rescue::run(s, apk, args, None);
}

fn not_started(s: &mut State, apk: &str, why: String) {
    if let Some(i) = s.manage.starting.iter().position(|l| l.apk == apk) { s.manage.starting.remove(i); }
    s.note = Some(Err(if why.contains(apk) { why } else { format!("{apk}: {why}") }));
}

/// The bottom of the sidebar.
pub fn launcher(s: &State, ui: Ui) -> El {
    let t = ui.t;
    let o = &s.manage.options;
    let chosen = s.apk.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
    let folded = s.folded.contains(fold::LAUNCH);
    let picker = row().key("apk").role("button").label(chosen.clone().unwrap_or_else(|| "Choose an APK".into())).focusable(true)
        .h(32.0).px(10.0).gap(8.0).center_y().radius(radius::MD).fill(t.control_track).hover(t.hover).press(t.press)
        .child(text(chosen.clone().unwrap_or_else(|| "Choose an APK…".into())).font(type_::BODY)
            .color(if chosen.is_some() { t.text } else { t.text_secondary }).grow(1.0).shrink().min_w(0.0).truncate_middle())
        .children((chosen.is_some() && !folded).then(|| text("Change").font(NOTE).color(t.text_secondary)))
        .on_press(|s: &mut State, tx: &mut Tx| s.choose_apk(false, tx));
    // The options are apksim's: a device of Google's emulator has its own settings.
    let emulator = s.virtuals.target.is_some();
    let go = el().key("launch").role("button").label("Launch").focusable(true).h(32.0).center().radius(radius::MD)
        .fill(ui.accent()).press_scale(0.98)
        .child(text(if o.fresh && !emulator && !folded { "Launch with Fresh Data" } else { "Launch" }).font(type_::TITLE).color(Color::WHITE))
        // Nothing chosen yet: choose first, then launch it.
        .on_press(|s: &mut State, tx: &mut Tx| if s.apk.is_some() { s.launch() } else { s.choose_apk(true, tx) });

    let summary = o.summary();
    let open = s.manage.options_open && !emulator && !folded;
    let fold = row().key("options").role("button").label("Launch options").expanded(open).focusable(true).w_full().h(26.0).pl(space::S2).pr(4.0).gap(6.0).center_y().radius(radius::MD).hover(t.hover).press(t.press)
        .child(text(if summary.is_empty() || open { "Options".into() } else { summary.clone() }).font(NOTE)
            .color(if open || summary.is_empty() { t.text_secondary } else { t.text }).grow(1.0).shrink().min_w(0.0).truncate())
        .child(ui.arrow(open))
        .on_press(|s: &mut State| s.manage.options_open = !s.manage.options_open);

    let name = fold::part(s, ui, fold::LAUNCH, "Launch", None);
    let launch = col().w_full().px(space::S2).pb(space::S3).gap(space::S2).child(el().w_full().h(1.0).fill(t.separator).a11y_hidden());
    let mut launch = if folded {
        // What it will do is still said, in a line.
        let says = crate::emulator::view::target(s).map(|d| format!("In {d}")).or((!summary.is_empty()).then_some(summary));
        let says = says.map(|w| if o.fresh && !emulator { ui.error("launch-says", w) } else { ui.note("launch-says", w) }.px(space::S2));
        launch.child(col().w_full().gap(space::S1).child(name).child(row().w_full().gap(space::S2).center_y().child(picker.grow(1.0).shrink().min_w(0.0)).child(go.px(space::S3))).children(says))
    } else {
        launch.child(col().w_full().gap(space::S1).child(name).child(picker.w_full()).children(crate::emulator::view::run_in(s, ui)).children((!emulator).then_some(fold))
            // It scrolls past a certain height, and so does the note, so that the running simulators stay in sight.
            .children(open.then(|| col().w_full().max_h(252.0).scroll(ScrollSpec { stick_bottom: false }).child(options(s, ui)))))
        .child(go.w_full())
    };
    if let Some(note) = &s.note {
        let note = match note { Ok(m) => ui.note("note", m.clone()), Err(e) => ui.error("note", e.clone()) };
        launch = launch.child(col().key("said").w_full().max_h(if open { 92.0 } else { 140.0 }).px(space::S2).scroll(ScrollSpec { stick_bottom: false }).child(note)).children(rescue::view(s, ui)).children(crate::emulator::view::replace(s, ui));
    }
    // With the options open there is room for the running simulators or for these.
    if s.manage.recent.is_empty() || open { return launch; }
    launch.child(col().key("recent").w_full().child(fold::part(s, ui, fold::RECENT, "Recent", None)).children(s.manage.recent.iter().enumerate().filter(|_| !s.folded.contains(fold::RECENT)).map(|(n, r)| recent_row(n, r, ui))))
}

fn recent_row(n: usize, r: &Recent, ui: Ui) -> El {
    let t = ui.t;
    let name = r.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (again, gone) = (r.path.clone(), r.path.clone());
    let missing = r.missing;
    row().key(format!("recent-{n}")).role("button").label(format!("Launch {name}{}", if missing { ", missing" } else { "" })).focusable(true)
        .w_full().h(28.0).pl(space::S2).pr(2.0).gap(6.0).center_y().radius(radius::MD).hover(t.hover).press(t.press)
        .child(text(name.clone()).font(NOTE).color(if missing { t.text_secondary } else { t.text }).grow(1.0).shrink().min_w(0.0).truncate_middle().help_when_truncated(name.clone()))
        .children(missing.then(|| text("Missing").key(format!("recent-missing-{n}")).font(NOTE).color(t.text_secondary)))
        .child(ui.glyph(format!("recent-remove-{n}"), &CLOSE, &format!("Remove {name} from this list"), t.text_secondary, move |s| change_recent(s, Change::Remove(gone.clone()))).size(24.0, 24.0))
        .on_press(move |s: &mut State| { s.apk = Some(again.clone()); s.launch(); })
}

/// The choices for a launch: what stands for each in its menu, and what is chosen.
const DEVICES: [(&str, &str); 5] = [("phone", "Phone"), ("tablet", "Tablet"), ("desktop", "Desktop"), ("tv", "TV"), ("watch", "Watch")];
const THEMES: [(&str, &str); 3] = [("default", "Default"), ("light", "Light"), ("dark", "Dark")];
const POLICIES: [(&str, &str); 3] = [("ask", "Ask"), ("grant", "Allow All"), ("deny", "Deny All")];
const OTHER: &str = "other";

fn options(s: &State, ui: Ui) -> El {
    let o = &s.manage.options;
    let named = |label: &str, control: El| row().key(format!("row-{label}")).w_full().h(34.0).pl(space::S2).gap(space::S2).center_y()
        .child(text(label.to_owned()).font(NOTE).color(ui.t.text).grow(1.0)).child(control);
    let field = |key: &'static str, label: &'static str, hint: &'static str, e: &TextEdit, edit: fn(&mut State) -> &mut TextEdit|
        ui.field(false, text_input(e, type_::LABEL).key(key).label(label).single_line().grow(1.0).color(ui.t.text).placeholder(hint, ui.t.text_secondary)
            .on_edit(edit).on_input_change(|s: &mut State, _| if matches!(s.note, Some(Err(_))) { s.note = None; })
            .on_submit(|s: &mut State, _| s.launch()), None);
    let of = |all: &'static [(&str, &str)], now: &'static str| (all.iter().find(|x| x.0 == now).map_or("", |x| x.1), move |_: &State| choices(all.iter().map(|(v, l)| (*v, (*l).to_owned())), Some(now)));
    let typed = s.manage.other_open || !o.other.text.trim().is_empty();
    let device = if typed { OTHER } else { o.device.unwrap_or("phone") };
    let name = if typed { "Other" } else { DEVICES.iter().find(|x| x.0 == device).map_or(device, |x| x.1) };
    let (theme, themes) = of(&THEMES, match o.dark { None => "default", Some(false) => "light", Some(true) => "dark" });
    let (policy, policies) = of(&POLICIES, o.permissions.unwrap_or("ask"));
    let (bridge, bridges) = of(&adb::MODES, o.adb.flag().unwrap_or("off"));
    let mut c = col().key("options-body").w_full()
        .child(named("Device", ui.menu("opt-dev", "Device", name, move |_| choices(DEVICES.iter().map(|(v, l)| (*v, (*l).to_owned())).chain([(OTHER, "Other…".to_owned())]), Some(device)), |s, id| {
            s.manage.other_open = id == OTHER;
            if id != OTHER { s.manage.options.other = TextEdit::default(); }
            s.manage.options.device = DEVICES.iter().map(|x| x.0).find(|v| *v == id && id != "phone");
        })));
    if typed { c = c.child(row().key("row-other").w_full().pl(space::S2).pb(space::S1).child(field("opt-other", "Another device or size", "galaxy-s25, or 412x915", &o.other, |s| &mut s.manage.options.other))); }
    c = c.child(named("Appearance", ui.menu("opt-theme", "Appearance", theme, themes, |s, id| s.manage.options.dark = match id { "light" => Some(false), "dark" => Some(true), _ => None })))
        .child(row().key("row-Language").w_full().h(34.0).pl(space::S2).gap(space::S2).center_y().child(text("Language").font(NOTE).color(ui.t.text).w(84.0))
            .child(field("opt-locale", "Locale", "Default, or fr-FR", &o.locale, |s| &mut s.manage.options.locale)))
        .child(named("Permissions", ui.menu("opt-perm", "Permissions", policy, policies, |s, id| s.manage.options.permissions = ["grant", "deny"].into_iter().find(|v| *v == id))))
        .child(named("adb", ui.menu("opt-adb", "adb", bridge, bridges, |s, id| s.manage.options.adb = adb::Mode::named(id))))
        .child(named("Fresh data", ui.switch(o.fresh)).key("opt-fresh").role("switch").label("Fresh data").checked(o.fresh).focusable(true)
            .radius(radius::MD).hover(ui.t.hover).press(ui.t.press).on_press(|s: &mut State| s.manage.options.fresh = !s.manage.options.fresh));
    if o.fresh { c = c.child(ui.error("fresh-hint", "The next launch erases the app’s data.").px(space::S2)); }
    c
}

// ── who controls it ────────────────────────────────────────────────────────

/// apksim's answer to a write from anyone but the holder of the lease.
pub fn refused(reply: &str) -> bool { reply.starts_with("write lease held by another client") }

/// Whether another program holds the selected simulator, so that it takes no writes from here.
pub fn busy(s: &State) -> bool { s.dev.lease.as_deref() == Some("busy") }

/// Takes control, with `force` from whoever has it.
fn claim(s: &mut State, force: bool) {
    let Some(port) = s.selected else { return };
    s.manage.takeover = None;
    s.background(move |b| {
        let id = b.command(port, if force { "claim --force" } else { "claim" })?;
        // Each connection has to name the lease to write under it. It is never shown or logged.
        b.hold(port, Some(id.strip_prefix("ok ").ok_or("apksim did not give a lease")?.to_owned()));
        Ok(())
    }, move |s, res: Result<(), String>| claimed(s, port, if force { "claim --force" } else { "claim" }, res, "owned"));
}

fn release(s: &mut State) {
    let Some(port) = s.selected else { return };
    s.background(move |b| { let r = b.command(port, "claim release").map(|_| ()); b.hold(port, None); r },
        move |s, res| claimed(s, port, "claim release", res, "free"));
}

fn claimed(s: &mut State, port: u16, cmd: &str, res: Result<(), String>, now: &str) -> bool {
    s.manage.held.retain(|p| *p != port);
    if res.is_ok() && now == "owned" { s.manage.held.push(port); }
    if s.selected == Some(port) {
        s.manage.claim_error = res.as_ref().err().filter(|e| !refused(e)).cloned();
        if res.is_ok() { s.dev.lease = Some(now.into()); }
        s.refresh_view();
    }
    s.log.push(LogLine { cmd: cmd.into(), reply: res.map(|()| "ok".into()) });
    true
}

/// Over every tab while another program holds the simulator: nothing clicked here will work.
pub fn banner(s: &State, ui: Ui) -> Option<El> {
    if !busy(s) || s.current().is_none() { return None; }
    let sure = s.manage.takeover == s.selected;
    let says = if sure { "It will be refused from then on, whatever it is in the middle of." } else { "You can look, but clicks, keys and settings from here are refused." };
    let port = s.selected;
    let does = if sure {
        row().gap(space::S2).child(ui.button("takeover-cancel", "Cancel", |s| s.manage.takeover = None)).child(ui.go("takeover-sure", "Take Control", |s| claim(s, true)))
    } else { row().child(ui.button("takeover", "Take Over…", move |s| s.manage.takeover = port)) };
    Some(ui.notice("busy", "Another program is in control").child(text(says).w_full().wrap().font(NOTE).color(ui.t.text)).child(does.pt(6.0)))
}

fn control(s: &State, ui: Ui) -> El {
    let (label, says, does) = match s.dev.lease.as_deref() {
        Some("owned") => ("You are in control", "Other programs can look, but not act", ui.button("release", "Release", release)),
        Some("free") => ("Open to everyone", "You, scripts and agents can all act", ui.button("claim", "Take Control", |s| claim(s, false))),
        Some("busy") => ("Another program", "apksim does not say which", el()), // the banner has the button
        _ => ("Not reported", "This apksim does not say who is in control", el()),
    };
    ui.section("Control", vec![ui.row(label, Some(ui.note("control", says)), does)], s.manage.claim_error.as_ref().map(|e| ui.error("claim-error", e.clone())))
}

// ── what the app has stored ────────────────────────────────────────────────

/// Reads the selected simulator's app and its data, off the thread: a big app has many files to add up.
fn read_stored(s: &mut State) {
    let Some(i) = s.current().cloned() else { return };
    // One at a time; asked again meanwhile, once more after it.
    if s.manage.reading { s.manage.read_again = true; return; }
    s.manage.reading = true;
    let (port, pid) = (i.port, i.pid);
    s.background(move |b| {
        let info = b.command(port, "info")?;
        let word = |k: &str| info.split(' ').find_map(|w| w.strip_prefix(k)).unwrap_or("").to_owned();
        let package = word("package=");
        if package.is_empty() { return Err("The simulator does not say which app it runs".into()); }
        let Some(state) = b.state() else { return Ok(mock_stored(port, pid, package)) }; // only the stand-in has none
        let launched = std::fs::read_to_string(i.dir.join("launch.info")).unwrap_or_default();
        let apk = PathBuf::from(launched.lines().find_map(|l| l.strip_prefix("apk=")).unwrap_or(&i.apk));
        Ok(Stored { port, pid, facts: data::facts(&state, &apk, &package, pid), slots: data::slots(&state, &package), activity: word("activity="), package })
    }, move |s, res: Result<Stored, String>| {
        s.manage.reading = false;
        let again = std::mem::take(&mut s.manage.read_again);
        let mine = s.current().is_some_and(|i| (i.port, i.pid) == (port, pid));
        if mine { s.manage.stored = Some(res); }
        if again || !mine { shown(s); }
        mine
    });
}

fn erase(s: &mut State) {
    let (Some(slot), Some(Ok(st)), false) = (s.manage.erase.take(), &s.manage.stored, s.manage.erasing) else { return };
    let (package, port, name) = (st.package.clone(), st.port, slot.clone());
    s.manage.erasing = true;
    s.manage.erased = Some(Ok(format!("Erasing {slot}…")));
    s.background(move |b| data::erase(&b.state().ok_or("apksim\u{2019}s folder was not found")?, &package, &slot), move |s, res| {
        s.manage.erasing = false;
        if s.selected == Some(port) { s.manage.erased = Some(res.map(|()| format!("Erased {name}."))); }
        shown(s);
        true
    });
}

/// The App tab, for the selected simulator.
pub fn view(s: &State, ui: Ui) -> El {
    let c = col().w_full().gap(22.0).pb(space::S2);
    let st = match &s.manage.stored {
        Some(Ok(st)) => st,
        other => {
            let says = match other { Some(Err(e)) => ui.error("stored-error", e.clone()), _ => ui.note("stored-reading", "Reading…") };
            return c.child(ui.section("App", vec![says.px(space::S2).py(space::S2)], None)).child(control(s, ui)).child(adb::view(s, ui));
        }
    };
    c.child(about(st, ui)).child(control(s, ui)).child(adb::view(s, ui)).child(stored(s, st, ui))
}

fn about(st: &Stored, ui: Ui) -> El {
    let f = &st.facts;
    let activity = st.activity.strip_prefix(&st.package).unwrap_or(&st.activity);
    let mut rows: Vec<El> = [("Package", st.package.as_str()), ("Screen", activity), ("Version", &f.version), ("Android", &f.sdk)].into_iter()
        .filter(|(_, v)| !v.is_empty()).map(|(k, v)| ui.fact(k, None, v)).collect();
    let size = f.apk_bytes.map_or_else(|| "No longer there".to_owned(), data::human);
    rows.push(ui.fact("APK", Some(ui.note("apk-path", f.apk.clone()).wrap_anywhere()), &size));
    ui.section("App", rows, None).key("facts")
}

fn stored(s: &State, st: &Stored, ui: Ui) -> El {
    let mut rows = vec![];
    if st.slots.is_empty() { rows.push(ui.note("stored-none", "Nothing yet").px(space::S2).py(space::S2)); }
    for slot in &st.slots {
        let name = slot.name.clone();
        let who = match slot.user {
            Some(pid) if pid == st.pid => "in use by this simulator",
            Some(_) => "in use by another simulator",
            None => "not in use",
        };
        let asked = s.manage.erase.as_ref() == Some(&slot.name) && slot.user.is_none();
        let erase_it = if slot.user.is_none() && !asked {
            ui.button(format!("erase-{name}"), "Erase…", move |s| {
                s.manage.erase = Some(name.clone());
                s.manage.erased = None;
            })
        } else { el() };
        let mut one = col().key(format!("slot-{}", slot.name)).w_full()
            .child(ui.row(&slot.name, Some(ui.note(&format!("size-{}", slot.name), format!("{} · {who}", data::human(slot.bytes)))), erase_it));
        if asked {
            let says = format!("This deletes everything {} keeps in {}: its files, databases, preferences and cache, and the shared storage (/sdcard) and system settings that go with them. The APK stays. It cannot be undone.", st.package, slot.name);
            one = one.child(ui.confirm(ui.note("erase-what", says).color(ui.t.text), ui.button("erase-cancel", "Cancel", |s| s.manage.erase = None), ui.go("erase-sure", "Erase for Good", erase)));
        }
        rows.push(one);
    }
    let mut foot = vec![];
    if let Some(r) = &s.manage.erased { foot.push(match r { Ok(m) => ui.note("erased", m.clone()), Err(e) => ui.error("erased", e.clone()) }); }
    if st.slots.iter().any(|x| x.user == Some(st.pid)) { foot.push(ui.note("in-use-hint", "Data in use cannot be erased here. To start this app clean, launch it with Fresh data.")); }
    ui.section_with("Stored data", Some(ui.button("stored-again", "Refresh", shown)), rows, ui.foot(foot))
}

// ── the stand-in ───────────────────────────────────────────────────────────

/// Stands in for apksim's answers to this module's control commands. `None`: not one of them.
pub fn mock(_port: u16, _cmd: &str) -> Option<Result<String, String>> { None }

/// The same for the `apksim` program run with these arguments.
pub fn mock_apksim(_args: &[&str]) -> Option<Result<String, String>> { None }

/// The stand-in has no folder, so this is what is in it.
fn mock_stored(port: u16, pid: u32, package: String) -> Stored {
    let slot = |name: &str, bytes, user| Slot { name: name.into(), bytes, user };
    Stored {
        port, pid, activity: format!("{package}.MainActivity"), package,
        facts: Facts { version: "1.0 (1)".into(), sdk: "made for API 36, from API 26".into(), apk: "/Users/me/builds/ComposeApp-debug.apk".into(), apk_bytes: Some(31_318_647) },
        slots: vec![slot("default", 18_402_113, Some(pid)), slot("instance-1", 4_120_554, Some(pid + 1)), slot("instance-2", 912_404, None)],
    }
}

/// The states of this module for snapshots, on a stand-in already in place.
pub fn scene(s: &mut State, name: &str) {
    let recent = |file: &str, missing| Recent { path: PathBuf::from("/apks").join(file), missing };
    s.manage.recent = vec![recent("ComposeApp-debug.apk", false), recent("a-rather-long-name-for-an-app-release-unsigned.apk", false), recent("rn-demo-release.apk", true)];
    match name {
        "quit" => {
            s.manage.leaving.insert(48211, Leaving::Asked(Instant::now()));
            s.manage.leaving.insert(48377, Leaving::Going(Instant::now()));
            s.manage.leaving.insert(48590, Leaving::Stayed("It has not quit. It may be busy: wait, or try again.".into()));
        }
        "launch" => {
            s.manage.options_open = true;
            s.manage.options = Options { dark: Some(true), other: TextEdit::new("galaxy-s26"), locale: TextEdit::new("fr-FR"), permissions: Some("grant"), fresh: true, ..Options::default() };
            s.apk = Some("/apks/ComposeApp-debug.apk".into());
            s.note = Some(Err("ComposeApp-debug.apk: --device: unknown device: galaxy-s26 (phone, foldable, tablet, desktop, tv, watch, wear, watch-small, watch-large, auto, galaxy-s25, galaxy-s25-plus, galaxy-s25-ultra, galaxy-a56, pixel-10-pro-fold, galaxy-z-fold7, galaxy-z-flip7, galaxy-z-trifold, or WxH[@density] in dp, or WxHpx@Ndpi)".into()));
        }
        "recent" => {}
        "blocked" | "fallen" => {
            s.apk = Some("/apks/com.example.player-armeabi-v7a.apk".into());
            s.note = Some(Err(if name == "blocked" { launch::other_processor("armeabi-v7a") } else { "native crash: SIGSEGV in lib/arm64-v8a/libplayer.so+0x46f8. Starting it without libplayer.so did not help.".into() }));
            rescue::scene(s, name == "blocked");
        }
        _ => {
            s.tab = Tab::App;
            shown(s);
            if name == "adb" {
                s.manage.adb.look = s.current().map(|i| adb::Look { port: i.port, pid: i.pid, serial: Some("localhost:61234".into()), listed: adb::Listed::As("device".into()) });
            }
            if name == "relaunch" { s.manage.adb.sure = s.current().map(|i| i.pid); }
            if name == "erase" { s.manage.erase = Some("instance-2".into()); }
            if name == "takeover" { s.manage.takeover = s.selected; }
        }
    }
}

/// The write lease of a simulator, as this app sees it: `None` free, `Some(true)` its own, `Some(false)` another's.
/// `None` when the command is none of the lease's business. Answers from apksim 0.109.0.
pub fn mock_lease(lease: &mut Option<bool>, cmd: &str) -> Option<Result<String, String>> {
    const BUSY: &str = "write lease held by another client (claim --force to take over)";
    match cmd {
        "claim status" => return Some(Ok(match lease { None => "free", Some(true) => "owned", Some(false) => "busy" }.into())),
        "claim release" if *lease == Some(true) => { *lease = None; return Some(Ok("ok".into())); }
        "claim release" => return Some(Err("no write lease on this connection".into())),
        "claim --force" => *lease = Some(true),
        "claim" if *lease != Some(false) => *lease = Some(true),
        _ => {
            // The bare `timezone` counts as a write.
            let reads = ["info", "network", "permission", "skin", "device"].contains(&cmd) || ["ui tree", "ui at", "ui find", "ui node", "shot"].iter().any(|r| cmd.starts_with(r));
            return (*lease == Some(false) && !reads).then(|| Err(BUSY.into()));
        }
    }
    Some(Ok("ok 7d0c7f0e-0f43-4a52-9a43-6a3f0a4b8c11".into()))
}

#[cfg(test)]
mod tests;
