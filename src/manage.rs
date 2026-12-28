//! Managing simulators: launching and quitting them, recent APKs, what an app has stored, and who may control
//! a simulator.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use rune::tok::{self, Theme, radius, type_};
use rune::{Color, El, ScrollSpec, TextEdit, Tx, col, el, row, text, text_input};

use crate::model::{Instance, LogLine, Msg, State, Tab};
use crate::view::{chip, group, heading, kv};

pub mod adb;
pub mod data;
pub mod launch;
pub mod recent;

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
struct Starting { apk: String, before: Vec<u32> }

#[derive(Default)]
pub struct Manage {
    /// By process, since a port may be taken by another.
    pub leaving: HashMap<u32, Leaving>,
    pub recent: Vec<Recent>,
    /// Where the recent APKs are kept. `None`, as in tests: nowhere.
    pub folder: Option<PathBuf>,
    pub options: Options,
    pub options_open: bool,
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
    held: Vec<u16>,
    starting: Vec<Starting>,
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
    if changed { redraw(s); }
    if std::mem::take(&mut s.manage.settle) { shown(s); }
    adb::tick(s);
}

/// Another simulator is selected, or none.
pub fn switched(s: &mut State) {
    let m = &mut s.manage;
    (m.stored, m.erase, m.erased, m.takeover, m.claim_error) = (None, None, None, None, None);
    shown(s);
    adb::switched(s);
}

/// A tab was opened.
pub fn shown(s: &mut State) {
    if s.tab == Tab::App { read_stored(s); adb::read(s); }
}

/// What runs has changed.
pub fn listed(s: &mut State) {
    let State { instances, manage: m, .. } = s;
    m.leaving.retain(|pid, _| instances.iter().any(|i| i.pid == *pid));
    m.held.retain(|port| instances.iter().any(|i| i.port == *port));
    let mut came = None;
    m.starting.retain(|l| match instances.iter().find(|i| i.apk == l.apk && !l.before.contains(&i.pid)) {
        Some(i) => { came = Some(i.port); false }
        None => true,
    });
    // It is the one they asked for, unless a finger is on another's screen.
    if let Some(port) = came {
        if s.manage.starting.is_empty() { s.note = None; }
        if s.touch.is_none() { s.select(port); }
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
    s.manage.leaving.insert(pid, Leaving::Going(now));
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
pub fn row_end(s: &State, i: &Instance, t: Theme, dark: bool) -> Option<El> {
    let (pid, port) = (i.pid, i.port);
    let state = s.manage.leaving.get(&pid);
    if let Some(Leaving::Going(_)) = state {
        return Some(text("Quitting…").key(format!("quitting-{port}")).font(type_::LABEL).color(t.text_secondary));
    }
    let asked = matches!(state, Some(Leaving::Asked(_)));
    let red = tok::accent(3, dark);
    Some(el().key(format!("quit-{port}")).role("button").label(format!("{} {}", if asked { "Confirm quitting" } else { "Quit" }, i.apk)).focusable(true)
        .w(46.0).h(24.0).center().radius(radius::SM).fill(if asked { red } else { Color::TRANSPARENT }).hover(t.hover).press(t.press)
        .child(text(if asked { "Quit?" } else { "Quit" }).font(type_::LABEL).color(if asked { Color::WHITE } else { t.text_secondary }))
        .on_press(move |s: &mut State| press_quit(s, pid, port)))
}

/// What stands under a simulator's row: why it has not quit.
pub fn row_note(s: &State, i: &Instance, dark: bool) -> Option<El> {
    let Some(Leaving::Stayed(why)) = s.manage.leaving.get(&i.pid) else { return None };
    Some(text(why.clone()).key(format!("stayed-{}", i.port)).w_full().px(10.0).font(type_::LABEL).color(tok::accent(3, dark)).wrap())
}

// ── launching ──────────────────────────────────────────────────────────────

fn restore(s: &mut State) {
    let Some(folder) = s.manage.folder.clone() else { return };
    s.background(move |_| recent::look(recent::read(&folder)), |s, list| { s.manage.recent = list; true });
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

fn change_recent(s: &mut State, change: Change) {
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
    let args = match s.manage.options.flags() {
        Ok(flags) => flags,
        Err(e) => { s.manage.options_open = true; s.note = Some(Err(e)); return; }
    };
    // It erases what the app has stored: never by a setting left on.
    s.manage.options.fresh = false;
    run(s, apk, args, None);
}

/// Starts an APK, once `after`, if any, has quit.
fn run(s: &mut State, apk: PathBuf, mut args: Vec<String>, after: Option<Instance>) {
    let Some(path) = apk.to_str().map(str::to_owned) else { s.note = Some(Err("apksim cannot take this file's name".into())); return };
    // Flags go before the APK; after it they are the app's.
    args.splice(0..0, ["--control".to_owned(), "auto".to_owned()]);
    args.push(path);
    s.note = Some(Ok("Launching…".into()));
    if let Some(i) = &after { s.manage.leaving.insert(i.pid, Leaving::Going(Instant::now())); }
    let name = apk.file_name().unwrap_or_default().to_string_lossy().into_owned();
    s.manage.starting.push(Starting { apk: name.clone(), before: s.instances.iter().map(|i| i.pid).collect() });
    let (inbox, waker, failing) = (s.inbox.clone(), s.waker.clone(), name.clone());
    let failed = Box::new(move |why: String| {
        inbox.lock().unwrap().push(Msg::Then(Box::new(move |s| { not_started(s, &failing, why); s.refresh_instances(); true })));
        if let Some(w) = waker { w() }
    });
    s.background(move |b| { if let Some(i) = &after { adb::end(b, i)?; } b.start(&args, failed) }, move |s, res| {
        match res {
            Ok(m) => { s.note = Some(Ok(m)); change_recent(s, Change::Add(apk)); }
            Err(e) => {
                if let Some(r) = s.manage.recent.iter_mut().find(|r| r.path == apk) { r.missing = !apk.is_file(); }
                not_started(s, &name, e);
            }
        }
        s.refresh_instances();
        true
    });
}

fn not_started(s: &mut State, apk: &str, why: String) {
    if let Some(i) = s.manage.starting.iter().position(|l| l.apk == apk) { s.manage.starting.remove(i); }
    s.note = Some(Err(if why.contains(apk) { why } else { format!("{apk}: {why}") }));
}

/// The bottom of the sidebar.
pub fn launcher(s: &State, t: Theme, dark: bool) -> El {
    let accent = tok::accent(0, dark);
    let o = &s.manage.options;
    let chosen = s.apk.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
    let picker = row().key("apk").role("button").label(chosen.clone().unwrap_or_else(|| "Choose an APK".into())).focusable(true)
        .w_full().h(34.0).px(10.0).gap(8.0).center_y().radius(radius::SM).fill(t.control_track).hover(t.hover).press(t.press)
        .child(text(chosen.clone().unwrap_or_else(|| "Choose an APK…".into())).font(type_::BODY)
            .color(if chosen.is_some() { t.text } else { t.text_secondary }).grow(1.0).shrink().truncate_middle())
        .child(text("Browse").font(type_::LABEL).color(accent))
        .on_press(|s: &mut State, tx: &mut Tx| s.choose_apk(false, tx));
    let go = el().key("launch").role("button").label("Launch").focusable(true).w_full().h(32.0).center().radius(radius::SM)
        .fill(accent).press_scale(0.98)
        .child(text(if o.fresh { "Launch with fresh data" } else { "Launch" }).font(type_::TITLE).color(Color::WHITE))
        // Nothing chosen yet: choose first, then launch it.
        .on_press(|s: &mut State, tx: &mut Tx| if s.apk.is_some() { s.launch() } else { s.choose_apk(true, tx) });

    let summary = o.summary();
    let open = s.manage.options_open;
    let fold = row().key("options").role("button").label("Launch options").expanded(open).focusable(true).w_full().h(22.0).gap(6.0).center_y().radius(radius::SM).hover(t.hover)
        .child(text(if open { "▾" } else { "▸" }).font(type_::LABEL).color(t.text_secondary))
        .child(text(if summary.is_empty() || open { "Options".into() } else { summary }).font(type_::LABEL)
            .color(if open || o.summary().is_empty() { t.text_secondary } else { accent }).grow(1.0).shrink().truncate())
        .on_press(|s: &mut State| s.manage.options_open = !s.manage.options_open);

    let mut launch = col().w_full().gap(8.0).child(heading(t, "Launch an APK")).child(picker).child(fold);
    // Both of these scroll past a certain height, so that the running simulators stay in sight.
    if open { launch = launch.child(col().w_full().max_h(228.0).scroll(ScrollSpec { stick_bottom: false }).child(options(o, t, dark))); }
    launch = launch.child(go);
    if let Some(note) = &s.note {
        let (msg, color) = match note { Ok(m) => (m.as_str(), t.text_secondary), Err(e) => (e.as_str(), tok::accent(3, dark)) };
        launch = launch.child(col().w_full().max_h(92.0).scroll(ScrollSpec { stick_bottom: false })
            .child(text(msg.to_owned()).key("note").w_full().font(type_::LABEL).color(color).wrap()));
    }
    // With the options open there is room for the running simulators or for these.
    if s.manage.recent.is_empty() || open { return launch; }
    launch.child(col().key("recent").w_full().child(heading(t, "Recent").pb(4.0)).children(s.manage.recent.iter().enumerate().map(|(n, r)| recent_row(n, r, t))))
}

fn recent_row(n: usize, r: &Recent, t: Theme) -> El {
    let name = r.path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (again, gone) = (r.path.clone(), r.path.clone());
    let missing = r.missing;
    row().key(format!("recent-{n}")).role("button").label(format!("Launch {name}{}", if missing { ", missing" } else { "" })).focusable(true)
        .w_full().h(26.0).px(6.0).gap(6.0).center_y().radius(radius::SM).hover(t.hover).press(t.press)
        .child(text(name.clone()).font(type_::LABEL).color(if missing { t.text_secondary } else { t.text }).grow(1.0).shrink().truncate_middle())
        .children(missing.then(|| text("Missing").key(format!("recent-missing-{n}")).font(type_::LABEL).color(t.text_secondary)))
        .child(el().key(format!("recent-remove-{n}")).role("button").label(format!("Remove {name} from this list")).focusable(true).size(20.0, 20.0).center().radius(radius::SM)
            .hover(t.hover).press(t.press)
            .child(text("×").font(type_::BODY).color(t.text_secondary))
            .on_press(move |s: &mut State| change_recent(s, Change::Remove(gone.clone()))))
        .on_press(move |s: &mut State| { s.apk = Some(again.clone()); s.launch(); })
}

fn options(o: &Options, t: Theme, dark: bool) -> El {
    let named = |label: &str, body: El| col().w_full().gap(5.0).child(text(label.to_owned()).font(type_::LABEL).color(t.text_secondary)).child(body);
    let chips = |list: Vec<El>| list.into_iter().fold(row().w_full().flex_wrap().gap(5.0), El::child);
    let field = |key: &'static str, label: &'static str, hint: &'static str, e: &TextEdit, edit: fn(&mut State) -> &mut TextEdit|
        row().h(28.0).w_full().px(10.0).center_y().radius(radius::SM).fill(t.control_off)
            .child(text_input(e, type_::LABEL).key(key).label(label).single_line().grow(1.0).color(t.text).placeholder(hint, t.text_secondary)
                .on_edit(edit).on_input_change(|s: &mut State, _| if matches!(s.note, Some(Err(_))) { s.note = None; })
                .on_submit(|s: &mut State, _| s.launch()));
    let typed = !o.other.text.trim().is_empty();
    let devices = [("Phone", None), ("Tablet", Some("tablet")), ("Desktop", Some("desktop")), ("TV", Some("tv")), ("Watch", Some("watch"))];
    let themes = [("Default", None), ("Light", Some(false)), ("Dark", Some(true))];
    let policies = [("Ask", None), ("Allow all", Some("grant")), ("Deny all", Some("deny"))];
    let mut c = col().key("options-body").w_full().gap(10.0)
        .child(named("Device", col().w_full().gap(5.0)
            .child(chips(devices.into_iter().map(|(label, v)| chip(t, dark, format!("opt-dev-{}", v.unwrap_or("phone")), label, !typed && o.device == v,
                move |s| { s.manage.options.device = v; s.manage.options.other = TextEdit::default(); })).collect()))
            .child(field("opt-other", "Another device or size", "Or galaxy-s25, 412x915", &o.other, |s| &mut s.manage.options.other))))
        .child(named("Appearance", chips(themes.into_iter().map(|(label, v)| chip(t, dark, format!("opt-theme-{}", label.to_lowercase()), label, o.dark == v,
            move |s| s.manage.options.dark = v)).collect())))
        .child(named("Locale", field("opt-locale", "Locale", "Default, or fr-FR", &o.locale, |s| &mut s.manage.options.locale)))
        .child(named("Permissions", chips(policies.into_iter().map(|(label, v)| chip(t, dark, format!("opt-perm-{}", v.unwrap_or("ask")), label, o.permissions == v,
            move |s| s.manage.options.permissions = v)).collect())))
        .child(named("adb", chips([("On", adb::Mode::Ready), ("As emulator", adb::Mode::Emulator), ("Off", adb::Mode::Off)].into_iter().map(|(label, v)|
            chip(t, dark, format!("opt-adb-{}", v.flag().unwrap_or("off")), label, o.adb == v, move |s| s.manage.options.adb = v)).collect())))
        .child(chips(vec![chip(t, dark, "opt-fresh".into(), "Fresh data", o.fresh, |s| s.manage.options.fresh = !s.manage.options.fresh)]));
    if o.fresh {
        c = c.child(text("The next launch first erases what the app has stored, as if newly installed.").key("fresh-hint").w_full().wrap().font(type_::LABEL).color(tok::accent(3, dark)));
    }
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
pub fn banner(s: &State, t: Theme, dark: bool) -> Option<El> {
    if !busy(s) || s.current().is_none() { return None; }
    let amber = tok::accent(3, dark);
    let sure = s.manage.takeover == s.selected;
    let mut c = col().key("busy").w_full().padding(12.0).gap(8.0).radius(radius::MD).fill(amber.alpha(0.14))
        .child(text("Another program controls this simulator").font(type_::TITLE).color(t.text))
        .child(text(if sure { "It will be refused from then on, whatever it is in the middle of." } else { "You can look, but clicks, keys and settings from here are refused." })
            .w_full().wrap().font(type_::LABEL).color(t.text_secondary));
    let port = s.selected;
    c = c.child(if sure {
        row().gap(6.0).child(chip(t, dark, "takeover-cancel".into(), "Cancel", false, |s| s.manage.takeover = None))
            .child(solid("takeover-sure", "Take control from it", amber, |s| claim(s, true)))
    } else { row().child(chip(t, dark, "takeover".into(), "Take over…", false, move |s| s.manage.takeover = port)) });
    Some(c)
}

fn solid(key: &'static str, label: &'static str, fill: Color, press: impl Fn(&mut State) + 'static) -> El {
    el().key(key).role("button").label(label).focusable(true).h(28.0).px(12.0).center().radius(radius::SM).fill(fill).press_scale(0.98)
        .child(text(label).font(type_::LABEL).color(Color::WHITE)).on_press(press)
}

fn control(s: &State, t: Theme, dark: bool) -> El {
    let (says, does) = match s.dev.lease.as_deref() {
        Some("owned") => ("You are in control. Other programs can look, but not act.", Some(chip(t, dark, "release".into(), "Release", false, release))),
        Some("free") => ("Anyone can control it: you, scripts and agents.", Some(chip(t, dark, "claim".into(), "Take control", false, |s| claim(s, false)))),
        Some("busy") => ("Another program is in control. apksim does not say which.", None), // the banner has the button
        _ => ("This apksim does not say who is in control.", None),
    };
    let mut c = col().w_full().gap(8.0).child(text(says).key("control").w_full().wrap().font(type_::BODY).color(t.text)).children(does.map(|b| row().child(b)));
    if let Some(e) = &s.manage.claim_error { c = c.child(text(e.clone()).key("claim-error").w_full().wrap().font(type_::LABEL).color(tok::accent(3, dark))); }
    group(t, "Control", c)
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
pub fn view(s: &State, t: Theme, dark: bool) -> El {
    let c = col().w_full().gap(18.0);
    let st = match &s.manage.stored {
        None => return c.child(text("Reading…").font(type_::BODY).color(t.text_secondary)).child(control(s, t, dark)).child(adb::view(s, t, dark)),
        Some(Err(e)) => return c.child(text(e.clone()).key("stored-error").w_full().wrap().font(type_::BODY).color(tok::accent(3, dark))).child(control(s, t, dark)).child(adb::view(s, t, dark)),
        Some(Ok(st)) => st,
    };
    let f = &st.facts;
    let mut about = col().key("facts").w_full().gap(4.0).child(kv(t, "Package", &st.package));
    let activity = st.activity.strip_prefix(&st.package).unwrap_or(&st.activity);
    for (k, v) in [("Screen", activity), ("Version", &f.version), ("Android", &f.sdk)] { if !v.is_empty() { about = about.child(kv(t, k, v)); } }
    about = about.child(kv(t, "APK", &match f.apk_bytes { Some(n) => format!("{} · {}", f.apk, data::human(n)), None => format!("{} · no longer there", f.apk) }));

    let mut stored = col().w_full().gap(8.0);
    if st.slots.is_empty() { stored = stored.child(text("Nothing.").font(type_::BODY).color(t.text_secondary)); }
    for slot in &st.slots {
        let name = slot.name.clone();
        let who = match slot.user {
            Some(pid) if pid == st.pid => "in use by this simulator",
            Some(_) => "in use by another simulator",
            None => "not in use",
        };
        let asked = s.manage.erase.as_ref() == Some(&slot.name);
        let mut card = col().key(format!("slot-{name}")).w_full().padding(10.0).gap(8.0).radius(radius::MD).fill(t.card)
            .child(row().w_full().gap(8.0).center_y()
                .child(col().grow(1.0).shrink().gap(2.0)
                    .child(text(name.clone()).font(type_::TITLE).color(t.text).truncate())
                    .child(text(format!("{} · {who}", data::human(slot.bytes))).font(type_::LABEL).color(t.text_secondary)))
                .children((slot.user.is_none() && !asked).then(|| chip(t, dark, format!("erase-{name}"), "Erase…", false, move |s| {
                    s.manage.erase = Some(name.clone());
                    s.manage.erased = None;
                }))));
        if asked && slot.user.is_none() {
            card = card
                .child(text(format!("This deletes everything {} keeps in {}: its files, databases, preferences and cache, and the shared storage (/sdcard) and system settings that go with them. The APK stays. It cannot be undone.", st.package, slot.name))
                    .key("erase-what").w_full().wrap().font(type_::LABEL).color(t.text))
                .child(row().gap(6.0).child(chip(t, dark, "erase-cancel".into(), "Cancel", false, |s| s.manage.erase = None))
                    .child(solid("erase-sure", "Erase for good", tok::accent(3, dark), erase)));
        }
        stored = stored.child(card);
    }
    if let Some(r) = &s.manage.erased {
        let (m, ink) = match r { Ok(m) => (m, t.text_secondary), Err(e) => (e, tok::accent(3, dark)) };
        stored = stored.child(text(m.clone()).key("erased").w_full().wrap().font(type_::LABEL).color(ink));
    }
    if st.slots.iter().any(|x| x.user == Some(st.pid)) {
        stored = stored.child(text("Data in use cannot be erased here. To start this app clean, launch it with Fresh data.").key("in-use-hint").w_full().wrap().font(type_::LABEL).color(t.text_secondary));
    }
    c.child(group(t, "App", about)).child(control(s, t, dark)).child(adb::view(s, t, dark))
        .child(col().w_full().gap(8.0)
            .child(row().w_full().center_y().child(heading(t, "Stored data").grow(1.0)).child(chip(t, dark, "stored-again".into(), "Refresh", false, shown)))
            .child(stored))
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
