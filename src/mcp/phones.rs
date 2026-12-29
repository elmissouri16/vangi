//! Which phones there are, opening apps in them, starting and closing them, and the Android versions they can have.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use rune::TextEdit;

use super::tools::{Answer, Args, Desk};
use super::{Call, held};
use crate::ctl::{Backend, Trouble};
use crate::emulator::make::{MODELS, Setup};
use crate::emulator::store::{self, Offer, Step, own};
use crate::emulator::{apps, parts};
use crate::manage::launch::{Failure, Options};
use crate::manage::{recent, refused, rescue};
use crate::model::Instance;

/// The very first start of apksim makes its cache, and a large app takes its time.
const COMES: Duration = Duration::from_secs(120);
/// The first start of a new device takes about a minute.
const BOOTS: Duration = Duration::from_secs(240);
/// An emulator writes down where it was.
const LEAVES: Duration = Duration::from_secs(40);
const LOOK: Duration = Duration::from_millis(100);

pub const TAKEN: &str = "The user, or another program, has taken control of this phone, so it can be looked at but not changed. They can give it up in Vangi, under App.";

/// A simulator that runs, or a virtual device whether it runs or not.
#[derive(Clone, Debug)]
pub struct Phone { pub id: String, pub name: String, pub runs: Option<Instance>, /** Of a virtual device. */ dir: Option<PathBuf> }

pub fn all(b: &dyn Backend) -> Vec<Phone> {
    let virtuals = b.virtuals();
    let running = b.instances();
    let off = virtuals.iter().filter(|v| !running.iter().any(|i| i.emulated && i.dir == v.dir)).map(|v| Phone { id: v.id.clone(), name: v.name.clone(), runs: None, dir: Some(v.dir.clone()) }).collect::<Vec<_>>();
    running.into_iter().map(|i| {
        let v = virtuals.iter().find(|v| i.emulated && v.dir == i.dir);
        let id = v.map_or_else(|| format!("{}-{}", if i.emulated { "emulator" } else { "sim" }, i.port), |v| v.id.clone());
        Phone { id, name: i.apk.clone(), dir: i.emulated.then(|| i.dir.clone()), runs: Some(i) }
    }).chain(off).collect()
}

fn named(all: Vec<Phone>, what: &str) -> Result<Phone, String> {
    let is = |p: &&Phone| p.id.eq_ignore_ascii_case(what);
    if let Some(p) = all.iter().find(is) { return Ok(p.clone()); }
    let same: Vec<&Phone> = all.iter().filter(|p| p.name.eq_ignore_ascii_case(what)).collect();
    match same[..] {
        [p] => Ok(p.clone()),
        [] => Err(format!("There is no phone {what:?}. {}", listed(&all))),
        _ => Err(format!("Several phones are called {what:?}. {}", listed(&all))),
    }
}

fn listed(all: &[Phone]) -> String {
    let of = |on: bool| all.iter().filter(|p| p.runs.is_some() == on).map(|p| format!("{} ({})", p.id, p.name)).collect::<Vec<_>>().join(", ");
    let (on, off) = (of(true), of(false));
    format!("Running: {}.{}", if on.is_empty() { "none" } else { &on }, if off.is_empty() { String::new() } else { format!(" Off: {off}.") })
}

/// The running phone that is meant: the one named, or the only one.
pub fn meant(desk: &Desk, which: Option<&str>) -> Result<(Phone, Instance), String> {
    let all = all(&*desk.b);
    let p = match which {
        Some(w) => match named(all, w) { Err(e) => return Err(desk.fell(w).map_or(e, |why| format!("{w} is not running any more: {why}"))), p => p? },
        None => {
            let mut on = all.iter().filter(|p| p.runs.is_some());
            match (on.next(), on.next()) {
                (Some(p), None) => p.clone(),
                (None, _) => return Err(desk.last_fall().map_or_else(|| "No phone is running. open_app opens an app in one.".into(), |why| format!("No phone is running. The last one ended: {why}"))),
                _ => return Err(format!("Several phones are running: say which with `phone`. {}", listed(&all))),
            }
        }
    };
    match p.runs.clone() { Some(i) => Ok((p, i)), None => Err(format!("{} is off. start_phone starts it.", p.name)) }
}

pub fn list(desk: &Desk) -> Result<Answer, String> {
    let all = all(&*desk.b);
    let mut out = String::new();
    for p in &all {
        let (id, name) = (&p.id, &p.name);
        match &p.runs {
            Some(i) if i.emulated => {
                let up = desk.b.look(i.port).flatten().is_some_and(|d| !d.booting);
                writeln!(out, "{id}: {name}, Google’s emulator, {}", if up { "running" } else { "starting" }).ok();
            }
            Some(i) => { writeln!(out, "{id}: {name} in the simulator, as {}, running", i.device).ok(); }
            None => { writeln!(out, "{id}: {name}, Google’s emulator, off").ok(); }
        }
    }
    if !all.iter().any(|p| p.runs.is_some()) { out += "No phone is running. open_app opens an app in a new simulator.\n"; }
    out += &desk.loading();
    Ok(out.into())
}

// ── opening an app ─────────────────────────────────────────────────────────

/// `~/a.apk`, or a path from the top. An assistant's own folder is not known here.
fn file(given: &str) -> Result<PathBuf, String> {
    let given = given.trim();
    let path = match given.strip_prefix("~/").zip(std::env::var_os("HOME")) { Some((rest, home)) => PathBuf::from(home).join(rest), None => PathBuf::from(given) };
    if !path.is_absolute() { return Err(format!("Give the whole path of the file, from / on: {given}")); }
    if !path.is_file() { return Err(format!("There is no file {}", path.display())); }
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("aab")) { return Err("An .aab is for the Play Store and runs nowhere. Build an APK, or make an .apks from it with bundletool.".into()); }
    if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case("apk")) && !parts::is_kind(&path) { return Err(format!("Not an app: {}. It takes .apk, .apks, .xapk and .apkm.", path.display())); }
    // apksim fails on a path that goes up again: `/a/../b.apk`.
    if path.components().any(|c| c == std::path::Component::ParentDir) { return path.canonicalize().map_err(|e| format!("{}: {e}", path.display())); }
    Ok(path)
}

pub fn open(desk: &Desk, a: &Args, call: &Call) -> Result<Answer, String> {
    let apk = file(a.need("path")?)?;
    let at = match a.text("phone")? { None | Some("simulator" | "new") => None, Some(w) => Some(named(all(&*desk.b), w)?) };
    match at {
        Some(p) if p.dir.is_some() => in_emulator(desk, &p, &apk, a, call),
        p => in_simulator(desk, &apk, p.and_then(|p| p.runs), a, call),
    }
}

fn in_simulator(desk: &Desk, apk: &Path, instead: Option<Instance>, a: &Args, call: &Call) -> Result<Answer, String> {
    let b = &*desk.b;
    if b.wants() {
        desk.load(vec![own::offer().clone()]);
        return Err(format!("Vangi’s simulator is not on this Mac yet. It is being downloaded now (320 MB, once). Try again in a minute or two; phones says how far it is.\n{}", desk.loading()));
    }
    b.program()?;
    let dark = a.text("appearance")?.map(|v| match v { "dark" => Ok(true), "light" => Ok(false), _ => Err("appearance: dark or light") }).transpose()?;
    let permissions = a.text("permissions")?.map(|v| match v { "grant" => Ok("grant"), "deny" => Ok("deny"), _ => Err("permissions: grant or deny") }).transpose()?;
    let options = Options { other: TextEdit::new(a.text("device")?.unwrap_or_default()), locale: TextEdit::new(a.text("language")?.unwrap_or_default()), dark, permissions, fresh: a.flag("fresh")?, ..Options::default() };
    let flags = options.flags()?;
    if let Some(i) = &instead { leave(b, i)?; }
    let mut fixes = recent::folder().map(|f| rescue::kept(&f, apk)).unwrap_or_default();
    let mut note = String::new();
    call.say("Opening the app");
    let i = match start(desk, apk, &flags, &fixes, call)? {
        Ok(i) => i,
        // Once more with the way out that apksim points to.
        Err(Failure { fix: Some(fix), why, soon: true, .. }) if !fixes.iter().any(|f| fix.flags().contains(f)) => {
            fixes.extend(fix.flags());
            note = format!(" It did not start at first ({}), so it runs {}.", why.trim_end_matches('.'), fix.how());
            call.say("It did not start. Trying again another way");
            start(desk, apk, &flags, &fixes, call)?.map_err(|f| fallen(b, &f))?
        }
        Err(f) => return Err(fallen(b, &f)),
    };
    let id = format!("sim-{}", i.port);
    let screen = desk.seen(&id, |s| super::tools::whole(b, &i, s));
    Ok(match screen {
        Ok(s) => format!("{id} is open.{note} {s}"),
        Err(e) => format!("{id} is open.{note} Its screen could not be read: {e}"),
    }.into())
}

/// Starts it once, and waits until it is on the screen or has ended.
fn start(desk: &Desk, apk: &Path, flags: &[String], fixes: &[String], call: &Call) -> Result<Result<Instance, Failure>, String> {
    let b = &*desk.b;
    let path = apk.to_str().ok_or("The simulator cannot take this file’s name.")?;
    let name = apk.file_name().unwrap_or_default().to_string_lossy();
    // Which of two that come up is whose, their name does not say. So of one name, the next is started once this one is there.
    let turn = desk.turn(&name);
    let first = held(&turn);
    if call.stopped() { return Err("stopped".into()); }
    let before: Vec<u32> = b.instances().iter().map(|i| i.pid).collect();
    let (tell, ended) = mpsc::channel();
    let falls = desk.falls.clone();
    // Told whenever it ends: later on someone may ask why it is gone.
    let port: Arc<Mutex<Option<u16>>> = Arc::default();
    let its = port.clone();
    let failed = Box::new(move |f: Failure| {
        if let Some(p) = *held(&its) { held(&falls).push((format!("sim-{p}"), f.why.clone())); }
        tell.send(f).ok();
    });
    let args: Vec<String> = ["--control", "auto"].map(String::from).into_iter().chain(flags.iter().cloned()).chain(fixes.iter().cloned()).chain([path.to_owned()]).collect();
    b.start(&args, failed)?;
    let begun = Instant::now();
    let i = loop {
        if let Ok(f) = ended.try_recv() { return Ok(Err(f)); }
        if call.stopped() { return Err("stopped".into()); }
        if begun.elapsed() > COMES { return Err("It has not come up in two minutes. phones shows it once it does.".into()); }
        if let Some(i) = b.instances().into_iter().find(|i| !i.emulated && !before.contains(&i.pid) && i.apk == name) { break i; }
        std::thread::sleep(LOOK);
    };
    drop(first);
    *held(&port) = Some(i.port);
    // Its first picture. One that crashes over it hangs up here, and says why a moment later.
    if super::tools::rest(b, i.port, Duration::from_secs(15), Duration::from_millis(1500)).is_err() { if let Ok(f) = ended.recv_timeout(Duration::from_secs(5)) { return Ok(Err(f)); } }
    Ok(match ended.recv_timeout(Duration::from_millis(200)) { Ok(f) => Err(f), Err(_) => Ok(i) })
}

fn fallen(b: &dyn Backend, f: &Failure) -> String {
    let mut why = format!("The app did not start: {}", f.why);
    if f.graphics { why += " Vangi’s window offers to get it: the user has to agree to Google’s licence there."; }
    if f.elsewhere || f.crashed {
        let devices: Vec<String> = b.virtuals().into_iter().map(|v| v.id).collect();
        if !devices.is_empty() { write!(why, " Google’s emulator may run it: open_app with `phone` as one of {}.", devices.join(", ")).ok(); }
    }
    why
}

fn in_emulator(desk: &Desk, p: &Phone, apk: &Path, a: &Args, call: &Call) -> Result<Answer, String> {
    for k in ["device", "appearance", "language", "permissions", "fresh"] { if a.has(k) { return Err(format!("`{k}` is for the simulator only.")); } }
    let dir = p.dir.as_deref().unwrap_or(Path::new(""));
    let note = boot(desk, p, call)?.1;
    let step = |s: apps::Step| call.say(match s { apps::Step::Installing => "Installing the app", apps::Step::Open(_) => "The app is open" });
    let mut done = desk.b.open_app(dir, apk, None, &call.stop, &step);
    if let Err(apps::Refusal { replace: Some(package), .. }) = &done {
        if a.flag("replace_installed")? { let package = package.clone(); done = desk.b.open_app(dir, apk, Some(&package), &call.stop, &step); }
    }
    done.map_err(|r| format!("The app is not open: {}{}", r.why, r.replace.map_or(String::new(), |p| format!(" To open this one, {p} and everything it has stored there must be removed first. Ask the user, then pass replace_installed."))))?;
    let (p, i) = meant(desk, Some(&p.id))?;
    let screen = desk.seen(&p.id, |s| super::tools::whole(&*desk.b, &i, s));
    Ok(format!("It is open on {}.{note} {}", p.id, screen.unwrap_or_else(|e| e)).into())
}

// ── starting and closing ───────────────────────────────────────────────────

/// Starts a virtual device, if it is off, and waits until its Android is up. A word on its camera, if there is one to say.
fn boot(desk: &Desk, p: &Phone, call: &Call) -> Result<(Instance, String), String> {
    let b = &*desk.b;
    let (tell, ended) = mpsc::channel();
    let mut note = String::new();
    if p.runs.is_none() {
        call.say("Starting the phone");
        if let Some(n) = b.start_virtual(&p.id, Box::new(move |why| { tell.send(why).ok(); }))? { note = format!(" Its camera shows a made-up picture: {n}"); }
    }
    let begun = Instant::now();
    let mut told = 0;
    loop {
        if let Ok(why) = ended.try_recv() { return Err(format!("{} did not start: {why}", p.name)); }
        if call.stopped() { return Err("stopped".into()); }
        if let Some(i) = b.instances().into_iter().find(|i| i.emulated && Some(&i.dir) == p.dir.as_ref()) {
            match b.look(i.port).flatten() {
                Some(d) if !d.booting => return Ok((i, note)),
                None => if let Some(Trouble::Locked(why)) = b.trouble(i.port) { return Err(why) },
                Some(_) => {}
            }
        }
        if begun.elapsed() > BOOTS { return Err(format!("Android has not come up on {} in four minutes.", p.name)); }
        let secs = begun.elapsed().as_secs() / 5;
        if secs > told { told = secs; call.say("Android is starting"); }
        std::thread::sleep(LOOK * 3);
    }
}

pub fn start_phone(desk: &Desk, a: &Args, call: &Call) -> Result<Answer, String> {
    let p = named(all(&*desk.b), a.need("phone")?)?;
    if p.dir.is_none() { return Err(format!("{} is a simulator, and runs already.", p.id)); }
    let was = p.runs.is_some();
    let note = boot(desk, &p, call)?.1;
    Ok(format!("{} is {}.{note}", p.id, if was { "running already" } else { "up" }).into())
}

/// Closes one, and waits until it has gone.
fn leave(b: &dyn Backend, i: &Instance) -> Result<(), String> {
    // It ends without an answer, so only a refusal says anything.
    if let Err(e) = b.command(i.port, "quit") { if refused(&e) { return Err(TAKEN.into()); } }
    let begun = Instant::now();
    // A simulator leaves the list a moment before it lets go of its data: one started then would get another place for its own.
    while !i.emulated && b.running(i) || b.instances().iter().any(|n| n.pid == i.pid) {
        if begun.elapsed() > LEAVES { return Err(format!("{} was told to close, but is still there.", i.apk)); }
        std::thread::sleep(LOOK);
    }
    Ok(())
}

pub fn quit(desk: &Desk, a: &Args) -> Result<Answer, String> {
    let (p, i) = meant(desk, Some(a.need("phone")?))?;
    leave(&*desk.b, &i)?;
    desk.forget(&p.id);
    Ok(format!("{} is closed.{}", p.id, if i.emulated { " The device and its apps stay on this Mac." } else { " What the app has stored stays for the next time." }).into())
}

// ── Android versions ───────────────────────────────────────────────────────

/// A download under way, or how it ended.
#[derive(Clone, Debug)]
pub struct Load { title: String, state: String, pub over: bool }

pub type Loads = Arc<Mutex<BTreeMap<String, Load>>>;

fn size(bytes: u64) -> String { if bytes < 1_000_000_000 { format!("{} MB", bytes / 1_000_000) } else { format!("{:.1} GB", bytes as f64 / 1e9) } }

impl Desk {
    /// Loads these one after the other, while this goes on answering.
    fn load(&self, offers: Vec<Offer>) {
        let mut now = held(&self.loads);
        let offers: Vec<Offer> = offers.into_iter().filter(|o| now.get(&o.path).is_none_or(|l| l.over)).collect();
        for o in &offers { now.insert(o.path.clone(), Load { title: o.title(), state: "waiting".into(), over: false }); }
        drop(now);
        let (b, loads) = (self.b.clone(), self.loads.clone());
        std::thread::spawn(move || {
            let set = |o: &Offer, state: String, over: bool| if let Some(l) = held(&loads).get_mut(&o.path) { (l.state, l.over) = (state, over) };
            let mut broke = None;
            for o in &offers {
                if let Some(why) = &broke { set(o, format!("not loaded: {why}"), true); continue; }
                let got = b.get(o, &AtomicBool::new(false), &|s| set(o, match s {
                    Step::Waiting => "waiting for another download".into(),
                    Step::Loading { have, .. } => format!("{} % of {}", (have * 100).checked_div(o.bytes).unwrap_or(0).min(100), size(o.bytes)),
                    Step::Checking => "checking".into(),
                    Step::Unpacking => "unpacking".into(),
                }, false));
                match got { Ok(()) => set(o, "done".into(), true), Err(why) => { let why = why.unwrap_or_else(|| "stopped".into()); set(o, format!("failed: {why}"), true); broke = Some(why); } }
            }
        });
    }

    pub fn loading(&self) -> String { held(&self.loads).values().map(|l| format!("Download: {}, {}\n", l.title, l.state)).collect() }
}

pub fn versions(desk: &Desk, a: &Args) -> Result<Answer, String> {
    let b = &*desk.b;
    let held = b.held();
    let mut out = "On this Mac:\n".to_owned();
    for v in &held.versions {
        let of: Vec<&str> = held.devices.iter().filter(|d| d.needs.contains(&v.path)).map(|d| d.id.as_str()).collect();
        writeln!(out, "{}: {} ({}), {}{}", v.path, v.name, v.kind, size(v.bytes), if !v.whole { ", not complete".into() } else if of.is_empty() { String::new() } else { format!(", used by {}", of.join(", ")) }).ok();
    }
    if held.versions.is_empty() { out += "none\n"; }
    out += &desk.loading();
    for p in held.parts.iter().filter(|p| !super::held(&desk.loads).get(&p.path).is_some_and(|l| !l.over)) { writeln!(out, "{}: {}, {} of {} have arrived", p.path, p.name, size(p.have), size(p.all)).ok(); }
    if !a.flag("available")? { return Ok((out + "With available: true, also what Google has to download.").into()); }
    out += "\nTo download from Google, the newest first:\n";
    for o in b.shop()?.offers.iter().filter(|o| (!o.special || a.has("find")) && o.lacks.is_none() && !held.versions.iter().any(|v| v.path == o.path)).filter(|o| a.text("find").ok().flatten().is_none_or(|f| format!("{} {}", o.path, o.title()).to_lowercase().contains(&f.to_lowercase()))).take(25) {
        writeln!(out, "{}: {}, {}", o.path, o.title(), size(o.bytes)).ok();
    }
    Ok(out.into())
}

pub fn get(desk: &Desk, a: &Args) -> Result<Answer, String> {
    let want = a.need("version")?;
    let b = &*desk.b;
    let held = b.held();
    if held.versions.iter().any(|v| v.whole && v.path == want) { return Ok(format!("{want} is on this Mac already.").into()); }
    let shop = b.shop()?;
    let Some(o) = shop.offers.iter().find(|o| o.path == want) else { return Err(format!("Google has no version {want:?}. android_versions with available: true lists them.")) };
    if let Some(n) = &o.lacks { return Err(format!("{} needs a newer emulator, {n}. Vangi’s Android window updates it.", o.title())); }
    let offers: Vec<Offer> = shop.tools.iter().filter(|t| held.lacks.contains(&t.path)).chain([o]).cloned().collect();
    // Agreeing is for the user, not for a program.
    if shop.licences.iter().any(|l| offers.iter().any(|o| o.licence == l.id)) {
        return Err(format!("Google’s licence for {} has not been agreed to on this Mac, and only the user can do that: in Vangi, under View > Android Versions and Devices…, they choose this version once. After that it can be downloaded from here too.", o.title()));
    }
    let all = size(offers.iter().map(|o| o.bytes).sum());
    let title = o.title();
    desk.load(offers);
    Ok(format!("{title} is being downloaded: {all}. android_versions says how far it is. It goes on while this session is open; after that, what has arrived is kept for the next time.").into())
}

pub fn make(desk: &Desk, a: &Args) -> Result<Answer, String> {
    let b = &*desk.b;
    let held = b.held();
    let mut fit = held.versions.iter().filter(|v| v.whole && v.foreign.is_none()).collect::<Vec<_>>();
    if let Some(want) = a.text("version")? { fit.retain(|v| v.path == want || v.name.eq_ignore_ascii_case(want)); }
    // Those for tests have no home screen, nor much else that people look for.
    fit.sort_by_key(|v| (v.path.contains("atd"), std::cmp::Reverse(store::numbers(&v.api))));
    let Some(v) = fit.first() else { return Err("That Android version is not on this Mac. android_versions lists those that are, and get_android downloads one.".into()) };
    let mut s = Setup::new(v.path.clone());
    if let Some(m) = a.text("model")? {
        let m = MODELS.iter().find(|x| x.name.eq_ignore_ascii_case(m) || x.id.eq_ignore_ascii_case(m)).ok_or_else(|| format!("model: one of {}", models()))?;
        s.like(m);
    }
    s.name = a.need("name")?.trim().to_owned();
    let s = s.raised();
    if let Some(why) = s.wrong() { return Err(why); }
    let id = b.make(&s)?;
    Ok(format!("{id} is made: {} with {} ({}). start_phone starts it, or open_app with `phone` {id}.", s.name, v.name, v.kind).into())
}

pub fn models() -> String { MODELS.iter().map(|m| m.name).collect::<Vec<_>>().join(", ") }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_checked_before_anything_starts() {
        assert!(file("app.apk").unwrap_err().contains("whole path"));
        assert!(file("/nowhere/app.apk").unwrap_err().contains("no file"));
        let dir = std::env::temp_dir().join(format!("vangi-mcp-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["a.apk", "b.XAPK", "c.aab", "d.txt"] { std::fs::write(dir.join(n), "x").unwrap(); }
        let of = |n: &str| file(dir.join(n).to_str().unwrap());
        assert!(of("a.apk").is_ok() && of("b.XAPK").is_ok());
        let up = dir.join("../").join(dir.file_name().unwrap()).join("a.apk");
        assert_eq!(file(up.to_str().unwrap()).unwrap(), dir.join("a.apk").canonicalize().unwrap());
        assert!(of("c.aab").unwrap_err().contains("bundletool") && of("d.txt").unwrap_err().contains("Not an app"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sizes_are_read_at_a_glance() { assert_eq!([size(599_000_000), size(1_886_000_000)], ["599 MB", "1.9 GB"]); }
}
