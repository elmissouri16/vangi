//! Starting an app, and what is done when it does not start: a look at the file first, one more try with the fix
//! that apksim's own output points to, and, only when asked, erasing what the app stored or Google's simulator.
//! A fix that kept an app running is kept for that file, and tried first the next time.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use std::{fs, io};

use rune::{El, Tx, col, row};
use rune::tok::space;
use serde_json::{Value, json};

use super::launch::Failure;
use super::recent::Change;
use crate::emulator::view as emulator;
use super::{Leaving, Starting, adb, change_recent, not_started};
use crate::ctl::Backend;
use crate::emulator::getting;
use crate::emulator::store::{APKSIM, GRAPHICS};
use crate::model::{Instance, Msg, State};
use crate::ui::Ui;

/// An app that ends within this time of its launch did not start, and one that lasts longer did.
pub const SOON: Duration = Duration::from_secs(30);
/// How many files something is remembered of.
const KEEP: usize = 50;
const ABOUT_GOOGLE: &str = "https://github.com/aglose/apksim/blob/main/docs/droidsim-engine.md";

/// Another way to start an app that apksim offers for one kind of failure.
#[derive(Clone, Debug, PartialEq)]
pub enum Fix {
    /// Without a native library that crashes: `foo` for `libfoo.so`. Apps often do without one.
    Skip(String),
    /// With libraries rearranged that a Mac cannot map as they are.
    Move,
}

impl Fix {
    pub fn flags(&self) -> Vec<String> {
        match self { Fix::Skip(l) => vec!["--skip-library".into(), l.clone()], Fix::Move => vec!["--move-shared-data".into()] }
    }
    pub fn how(&self) -> String { match self { Fix::Skip(l) => format!("without lib{l}.so"), Fix::Move => "with its libraries rearranged for the Mac".into() } }
    fn name(&self) -> String { match self { Fix::Skip(l) => format!("skip {l}"), Fix::Move => "move".into() } }
    fn named(s: &str) -> Option<Fix> { if s == "move" { Some(Fix::Move) } else { s.strip_prefix("skip ").filter(|l| plain(l)).map(|l| Fix::Skip(l.into())) } }

    /// The one that apksim's last lines point to.
    pub fn of(said: &str) -> Option<Fix> {
        // `… or launch with --move-shared-data to have apksim move the data`. Libraries it cannot help have no such line.
        if said.contains("launch with --move-shared-data") { return Some(Fix::Move); }
        // `[apksim] exit 134: native crash: SIGSEGV in lib/arm64-v8a/libfoo.so+0x46f8`
        let l = said.lines().rev().find_map(|l| l.strip_prefix("[apksim] exit ")?.split_once(": native crash: ")?.1.split_once(" in lib/").map(|x| x.1))?;
        let l = l.split_once('/')?.1.strip_prefix("lib")?.split_once(".so")?.0;
        // Those that are the app: without them there is nothing to start.
        const APP: [&str; 9] = ["app", "flutter", "main", "unity", "il2cpp", "c++_shared", "jsi", "monodroid", "monosgen-2.0"];
        (plain(l) && !APP.contains(&l) && !l.starts_with("react") && !l.starts_with("hermes")).then(|| Fix::Skip(l.into()))
    }
}

fn plain(l: &str) -> bool { !l.is_empty() && !l.starts_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-+.".contains(&b)) }

fn how(fixes: &[Fix]) -> String { fixes.iter().map(Fix::how).collect::<Vec<_>>().join(" and ") }

/// One start of an app.
#[derive(Clone, Default)]
pub struct Try {
    pub apk: PathBuf,
    /// As chosen, without the fixes.
    pub args: Vec<String>,
    fixes: Vec<Fix>,
    /// Why it failed the first time, when this is the second.
    first: Option<String>,
    /// Without the look at the file.
    anyway: bool,
    /// It had been launched before, so it may have stored something that is broken now.
    stored: bool,
    /// In Google's simulator, which takes no fixes.
    google: bool,
}

/// What can be done about the last failure, by a click.
pub struct Offer {
    of: Try,
    blocked: bool,
    erase: bool,
    google: bool,
    /// Another Android may run it: one of the virtual devices.
    emulator: bool,
    /// It can start once a library is here.
    graphics: bool,
    sure: Option<Sure>,
}
#[derive(Clone, Copy, PartialEq)]
enum Sure { Erase, Google { installed: bool } }

/// An app that came up with a fix, watched until it has lasted.
pub struct Trial { apk: PathBuf, fixes: Vec<Fix>, pid: u32, at: Instant }

enum Stop { Blocked(Blocked), Failed(String) }

/// Why a file is not started, and whether that is for apksim alone and not for every Mac.
#[derive(Debug, PartialEq)]
struct Blocked { why: String, here: bool, graphics: bool }

/// Starts an APK, once `after`, if any, has quit.
pub fn run(s: &mut State, apk: PathBuf, args: Vec<String>, after: Option<Instance>) {
    let stored = s.manage.recent.iter().any(|r| r.path == apk);
    // One that has run already needs no look.
    go(s, Try { apk, args, anyway: after.is_some(), stored, ..Try::default() }, after);
}

fn go(s: &mut State, mut t: Try, after: Option<Instance>) {
    s.manage.offer = None;
    let Some(path) = t.apk.to_str().map(str::to_owned) else { s.note = Some(Err("apksim cannot take this file's name".into())); return };
    if after.is_none() && s.backend.program().is_err() && s.backend.wants() {
        s.manage.waits.retain(|w| w.apk != t.apk);
        s.manage.waits.push(t);
        s.note = Some(Ok("It starts as soon as apksim is here.".into()));
        return getting::want(s, APKSIM);
    }
    s.note = Some(Ok(match (&t.first, t.fixes.last()) {
        (Some(_), Some(Fix::Skip(l))) => format!("lib{l}.so crashed. Starting the app again without it…"),
        (Some(_), Some(f)) => format!("It did not start. Trying again {}…", f.how()),
        _ => "Launching…".into(),
    }));
    if let Some(i) = &after { s.manage.leaving.insert(i.pid, Leaving::Going(Instant::now())); }
    let name = name(&t.apk);
    s.manage.starting.push(Starting { apk: name.clone(), before: s.instances.iter().map(|i| i.pid).collect(), path: t.apk.clone(), fixes: t.fixes.clone(), second: t.first.is_some() });
    let (inbox, waker, folder) = (s.inbox.clone(), s.waker.clone(), s.manage.folder.clone());
    let apk = t.apk.clone();
    s.background(move |b| {
        let known = folder.as_deref().and_then(|f| recall(f, &t.apk)).unwrap_or_default();
        if !t.anyway && !known.checked {
            if let Some(why) = blocked(b, &path) { return Err((Stop::Blocked(why), t)); }
            if let Some(f) = &folder { remember(f, &t.apk, |k| k.checked = true).ok(); }
        }
        if let Some(i) = &after { if let Err(e) = adb::end(b, i) { return Err((Stop::Failed(e), t)); } }
        if t.first.is_none() && !t.google { t.fixes = known.fixes; }
        // Flags go before the APK; after it they are the app's.
        let flags: Vec<String> = ["--control".to_owned(), "auto".to_owned()].into_iter().chain(t.args.iter().cloned()).chain(t.fixes.iter().flat_map(Fix::flags)).chain([path]).collect();
        let fallen = t.clone();
        let failed = Box::new(move |f: Failure| {
            inbox.lock().unwrap().push(Msg::Then(Box::new(move |s| { fell(s, fallen, f); s.refresh_instances(); true })));
            if let Some(w) = waker { w() }
        });
        match b.start(&flags, failed) { Ok(m) => Ok((m, t.fixes)), Err(e) => Err((Stop::Failed(e), t)) }
    }, move |s, res| {
        match res {
            Ok((m, fixes)) => {
                // Unless it has failed or come up meanwhile.
                if let Some(l) = s.manage.starting.iter_mut().rfind(|l| l.path == apk) { l.fixes = fixes; if !l.second { s.note = Some(Ok(m)); } }
                change_recent(s, Change::Add(apk));
            }
            Err((Stop::Blocked(b), t)) => {
                not_started(s, &name, b.why);
                offer(s, Offer { of: t, blocked: !b.graphics, erase: false, google: false, emulator: b.here && !b.graphics, graphics: b.graphics, sure: None });
            }
            Err((Stop::Failed(e), _)) => {
                if let Some(r) = s.manage.recent.iter_mut().find(|r| r.path == apk) { r.missing = !apk.is_file(); }
                not_started(s, &name, e);
            }
        }
        s.refresh_instances();
        true
    });
}

fn name(apk: &Path) -> String { apk.file_name().unwrap_or_default().to_string_lossy().into_owned() }

/// Why this file cannot run here, if apksim is sure enough. It takes well under a second.
fn blocked(b: &dyn Backend, apk: &str) -> Option<Blocked> {
    let said: Value = serde_json::from_str(&b.compat(apk).ok()?).ok()?;
    let f = said["findings"].as_array()?.iter().find(|f| f["status"] == "likely blocker" && f["check"] != "pages")?; // for that there is a fix
    if f["check"] == "abi" {
        let has: Vec<&str> = said["abis"].as_array()?.iter().filter_map(Value::as_str).collect();
        if !has.is_empty() { return Some(Blocked { why: super::launch::other_processor(&has.join(" and ")), here: false, graphics: false }); }
    }
    let why = f["message"].as_str()?;
    if why.contains(super::launch::GET_GRAPHICS) { return Some(Blocked { why: super::launch::NO_GRAPHICS.into(), here: true, graphics: true }); }
    Some(Blocked { why: why.to_owned(), here: true, graphics: false })
}

/// It has ended in failure, now or long after it came up.
fn fell(s: &mut State, t: Try, f: Failure) {
    let name = name(&t.apk);
    if f.soon && !t.google {
        if let (None, Some(fix)) = (&t.first, f.fix.clone().filter(|x| !t.fixes.contains(x))) {
            if let Some(i) = s.manage.starting.iter().position(|l| l.path == t.apk) { s.manage.starting.remove(i); }
            let mut fixes = t.fixes.clone();
            fixes.push(fix);
            return go(s, Try { fixes, first: Some(f.why), anyway: true, ..t }, None);
        }
        // What was kept for it is of no use any more.
        if t.first.is_none() && !t.fixes.is_empty() { keep(s, t.apk.clone(), vec![]); }
    }
    let why = match (&t.first, t.fixes.last()) {
        (Some(first), Some(fix)) if f.soon => format!("{}. Starting it {} did not help.", first.trim_end_matches('.'), fix.how()),
        _ => f.why,
    };
    not_started(s, &name, why);
    let fresh = t.args.iter().any(|a| a == "--fresh");
    let devices = emulator::places(s);
    let o = Offer { blocked: false, erase: f.crashed && f.soon && t.stored && !fresh && !t.google, google: f.elsewhere && f.soon && !t.google && (google() || devices.is_empty()),
        emulator: f.soon && (f.elsewhere || f.crashed) && !devices.is_empty(), graphics: f.graphics, sure: None, of: t };
    if o.erase || o.google || o.emulator || o.graphics { offer(s, o); }
}

fn offer(s: &mut State, o: Offer) {
    s.manage.offer = Some(o);
    s.sidebar = true; // it stands there
}

/// A launch has come up. What to say about it, if it took a fix.
pub(super) fn came(s: &mut State, l: Starting, pid: u32) {
    if l.fixes.is_empty() { return; }
    let more = if l.fixes.iter().any(|f| matches!(f, Fix::Skip(_))) { " What needs that will not work." } else { "" };
    s.note = Some(Ok(format!("Started {}.{more}", how(&l.fixes))));
    if l.second { s.manage.trials.push(Trial { apk: l.path, fixes: l.fixes, pid, at: Instant::now() }); }
}

/// Keeps the fixes of those that have lasted.
pub fn tick(s: &mut State) {
    let (done, rest) = std::mem::take(&mut s.manage.trials).into_iter().partition(|t: &Trial| t.at.elapsed() >= SOON);
    s.manage.trials = rest;
    for t in done { if s.instances.iter().any(|i| i.pid == t.pid) { keep(s, t.apk, t.fixes); } }
}

// ── what is remembered ─────────────────────────────────────────────────────

#[derive(Clone, Debug, Default, PartialEq)]
struct Known { checked: bool, fixes: Vec<Fix> }

/// What tells one build from the next at the same place.
fn stamp(apk: &Path) -> Option<String> {
    let m = fs::metadata(apk).ok()?;
    Some(format!("{} {}", m.len(), m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_nanos()))
}

fn read(folder: &Path) -> Vec<Value> { fs::read(folder.join("apps.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

fn recall(folder: &Path, apk: &Path) -> Option<Known> {
    let stamp = stamp(apk)?;
    let v = read(folder).into_iter().find(|v| v["path"].as_str().is_some_and(|p| Path::new(p) == apk) && v["stamp"] == stamp.as_str())?;
    Some(Known { checked: v["checked"] == true, fixes: v["fixes"].as_array().into_iter().flatten().filter_map(|f| Fix::named(f.as_str()?)).collect() })
}

/// The arguments of the fixes that a file is known to need.
pub fn kept(folder: &Path, apk: &Path) -> Vec<String> { recall(folder, apk).map(|k| k.fixes.iter().flat_map(Fix::flags).collect()).unwrap_or_default() }

/// Changes what is known of a file, in the list on disk as it is now. Newest first.
fn remember(folder: &Path, apk: &Path, change: impl FnOnce(&mut Known)) -> io::Result<()> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let (Some(stamp), Some(path)) = (stamp(apk), apk.to_str()) else { return Ok(()) };
    let mut k = recall(folder, apk).unwrap_or_default();
    change(&mut k);
    let mut list = read(folder);
    list.retain(|v| v["path"] != path);
    list.insert(0, json!({ "path": path, "stamp": stamp, "checked": k.checked, "fixes": k.fixes.iter().map(Fix::name).collect::<Vec<_>>() }));
    list.truncate(KEEP);
    super::recent::write(folder, "apps.json", &serde_json::to_vec(&list)?)
}

fn keep(s: &mut State, apk: PathBuf, fixes: Vec<Fix>) {
    let Some(folder) = s.manage.folder.clone() else { return };
    s.background(move |_| { remember(&folder, &apk, |k| k.fixes = fixes).ok(); }, |_, ()| false);
}

// ── what is offered ────────────────────────────────────────────────────────

/// Whether Google's Android CLI is where apksim looks for it.
fn google() -> bool {
    let local = std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/bin"));
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).chain(local).any(|d| d.join("android").is_file())
}

fn ask(s: &mut State, sure: Option<Sure>) { if let Some(o) = &mut s.manage.offer { o.sure = sure; } }

fn take(s: &mut State, change: impl FnOnce(&mut Try)) {
    let Some(mut o) = s.manage.offer.take() else { return };
    (o.of.anyway, o.of.first) = (true, None);
    o.of.fixes.clear();
    change(&mut o.of);
    go(s, o.of, None);
}

/// Another launch, elsewhere: what could be done about the last one is in the past.
pub fn forget(s: &mut State) { s.manage.offer = None; }

fn elsewhere(s: &mut State, dir: PathBuf) {
    let Some(apk) = s.manage.offer.as_ref().map(|o| o.of.apk.clone()) else { return };
    emulator::open(s, dir, apk, None);
}

/// What stands under a failure.
pub fn view(s: &State, ui: Ui) -> Option<El> {
    let o = s.manage.offer.as_ref().filter(|_| matches!(s.note, Some(Err(_))))?;
    let cancel = || ui.button("rescue-cancel", "Cancel", |s| ask(s, None));
    let ask_first = |says: &str, go: El| ui.confirm(ui.note("rescue-sure", says.to_owned()).color(ui.t.text), cancel(), go);
    Some(match o.sure {
        Some(Sure::Erase) => ask_first("This erases everything the app has stored, sign-ins too, and starts it as if newly installed.",
            ui.go("rescue-erase-sure", "Erase and Retry", |s| take(s, |t| t.args.push("--fresh".into())))),
        Some(Sure::Google { installed: true }) => ask_first("Google’s own simulator runs the app, without apksim’s sandbox and with data of its own. Many controls here will not work with it.",
            ui.go("rescue-google-sure", "Start It There", |s| take(s, |t| { t.google = true; t.args = vec!["--engine".into(), "droidsim".into()]; }))),
        Some(Sure::Google { installed: false }) => ask_first("Google’s own simulator may run this app. apksim can use it once you have installed Google’s Android CLI.",
            ui.button("rescue-google-how", "How to Install", |_| {}).on_press(|s: &mut State, tx: &mut Tx| { ask(s, None); tx.open_url(ABOUT_GOOGLE).ok(); })),
        None => col().w_full().px(space::S2).child(row().w_full().flex_wrap().gap(6.0)
            .children(o.emulator.then(|| match &emulator::places(s)[..] {
                [] => None,
                [(dir, name)] => { let dir = dir.clone(); Some(ui.button("rescue-emulator", &format!("Open in {}", emulator::label(name)), move |s| elsewhere(s, dir.clone()))) }
                _ => Some(ui.menu("rescue-emulator", "Open in", "Open in Emulator…", emulator::choices, |s, id| elsewhere(s, id.into()))),
            }).flatten())
            .children(o.graphics.then(|| ui.button("rescue-graphics", "Get It…", |_| {}).on_press(|s: &mut State, tx: &mut Tx| getting::ask_for(s, tx, GRAPHICS))))
            .children(o.blocked.then(|| ui.button("rescue-anyway", "Launch Anyway", |s| take(s, |_| {}))))
            .children(o.erase.then(|| ui.button("rescue-erase", "Erase Data and Retry…", |s| ask(s, Some(Sure::Erase)))))
            .children(o.google.then(|| ui.button("rescue-google", "Try Google’s Simulator…", |s| ask(s, Some(Sure::Google { installed: google() })))))),
    }.key("rescue"))
}

/// For the scenes.
pub fn scene(s: &mut State, blocked: bool) {
    s.manage.offer = Some(Offer { of: Try::default(), blocked, erase: !blocked, google: !blocked, emulator: true, graphics: false, sure: None });
}

/// Those that wait for apksim, by name.
pub fn waiting(s: &State) -> Vec<String> { s.manage.waits.iter().map(|t| name(&t.apk)).collect() }

/// apksim is here: they start.
pub fn begin(s: &mut State) { for t in std::mem::take(&mut s.manage.waits) { go(s, t, None); } }

/// The library is here: the app that waited for it starts.
pub fn drawn(s: &mut State) { if s.manage.offer.as_ref().is_some_and(|o| o.graphics) { take(s, |_| {}); } }

#[cfg(test)]
mod tests;
