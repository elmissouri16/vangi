//! apksim's simulators and Google's emulators as one: what is asked of a port goes to whichever is there.

use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use super::Emulators;
use super::apps::{self, Refusal, Step};
use super::camera::{self, Access};
use super::map::{self, Found};
use super::disk::{self, Held, What};
use super::logcat::App;
use super::make::{self, Setup};
use super::store::{self, own, Ended, Licence, Offer, Shop};
use super::virt::{self, Virtual};
use crate::ctl::{Backend, Live, Trouble};
use crate::feed::Feed;
use crate::manage::adb;
use crate::manage::launch::Failure;
use crate::model::{Dev, Instance, Shot};
use crate::skin::SkinInfo;

const NO_HOME: &str = "There is no home folder.";
const NO_SDK: &str = "There is no Android SDK on this Mac.";
/// Longer than any start: the first one of a new device takes about a minute.
const UP: Duration = Duration::from_secs(240);

pub struct Fleet { sims: Live, emulators: Emulators, /** Nobody is there to be asked for the Mac's camera. */ quiet: bool }

impl Fleet {
    pub fn new() -> Self { Fleet { sims: Live::new(), emulators: Emulators::default(), quiet: false } }
    /// One that never shows a question of macOS's, and so starts no device with the Mac's camera: the program that runs this
    /// would be the one that is asked about, and not this app.
    pub fn quiet() -> Self { Fleet { quiet: true, ..Fleet::new() } }

    /// Waits until Android is up on the device of this folder. The port of its console.
    fn up(&self, dir: &Path, stop: &AtomicBool) -> Result<u16, String> {
        let (end, mut seen) = (Instant::now() + UP, false);
        while Instant::now() < end && !stop.load(Ordering::Relaxed) {
            let i = self.emulators.instances().into_iter().find(|i| i.dir == dir);
            if seen && i.is_none() { return Err("the emulator has quit".into()); }
            if let Some(i) = i {
                seen = true;
                match self.emulators.look(i.port) {
                    Some(d) if !d.booting => return Ok(i.port),
                    Some(_) => {}
                    None => if let Some(Trouble::Locked(why)) = self.emulators.trouble(i.port) { return Err(why) },
                }
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        Err("Android has not come up on this device".into())
    }
}

impl Backend for Fleet {
    fn instances(&self) -> Vec<Instance> { let mut all = self.sims.instances(); all.extend(self.emulators.instances()); all }
    fn command(&self, port: u16, cmd: &str) -> Result<String, String> { if self.emulators.has(port) { self.emulators.command(port, cmd) } else { self.sims.command(port, cmd) } }
    fn ask(&self, port: u16, cmds: &[&str]) -> Vec<Result<String, String>> {
        if self.emulators.has(port) { cmds.iter().map(|c| self.emulators.command(port, c)).collect() } else { self.sims.ask(port, cmds) }
    }
    fn look(&self, port: u16) -> Option<Option<Dev>> { self.emulators.has(port).then(|| self.emulators.look(port)) }
    fn screenshot(&self, i: &Instance) -> Result<Shot, String> { if i.emulated { self.emulators.screenshot(i.port) } else { self.sims.screenshot(i) } }
    fn watch(&self, i: &Instance, feed: &Feed) -> Result<(), String> { if i.emulated { self.emulators.watch(i.port, feed) } else { self.sims.watch(i, feed) } }
    fn trouble(&self, port: u16) -> Option<Trouble> { if self.emulators.has(port) { self.emulators.trouble(port) } else { self.sims.trouble(port) } }
    fn foreign(&self, port: u16) -> bool { self.emulators.foreign(port) }
    fn front(&self, port: u16) -> Result<Option<App>, String> { self.emulators.front(port) }
    fn logcat(&self, port: u16, of: Option<&App>, after: u64) -> Result<TcpStream, String> { self.emulators.logcat(port, of, after) }
    fn shell(&self, port: u16, line: &str) -> Result<String, String> {
        if !self.emulators.has(port) { return Err("the emulator has quit".into()); }
        adb::reach(adb::server(), port)?;
        adb::shell(adb::server(), port, line)
    }
    fn virtuals(&self) -> Vec<Virtual> { virt::list() }
    fn sdk(&self) -> Option<PathBuf> { virt::sdk() }
    fn held(&self) -> Held {
        let (sdk, own) = (virt::sdk(), own::dir());
        let mut h = Held { lacks: store::missing(sdk.as_deref()), apksim: self.program().ok().and_then(|p| own::here(own.as_deref(), &p)), ..disk::read(sdk.as_deref(), virt::home().as_deref()) };
        h.parts.extend(own.iter().flat_map(|d| store::parts(d)));
        h
    }
    fn delete(&self, what: &What) -> Result<u64, String> {
        let open: Vec<PathBuf> = self.emulators.instances().into_iter().map(|i| i.dir).collect();
        disk::delete(virt::sdk().as_deref(), virt::home().as_deref(), what, &open)
    }
    fn shop(&self) -> Result<Shop, String> {
        let cache = virt::cache().ok_or("There is no home folder.")?;
        store::shop(&virt::sdk().ok_or(NO_SDK)?, &cache, store::GOOGLE)
    }
    fn agree(&self, l: &Licence) -> Result<(), String> { store::agree(&virt::sdk().ok_or(NO_SDK)?, l) }
    fn get(&self, o: &Offer, stop: &AtomicBool, step: &dyn Fn(store::Step)) -> Result<(), Ended> {
        if o.path == store::GRAPHICS {
            step(store::Step::Loading { have: 0, rate: 0 });
            return self.apksim(&["gles", "install", "--accept-licence"]).map(drop).map_err(Some);
        }
        if o.path == store::APKSIM {
            let got = own::get(&own::dir().ok_or_else(|| Some(NO_HOME.to_owned()))?, o, stop, step);
            if got.is_ok() { self.tidy(); }
            return got;
        }
        let sdk = virt::sdk().ok_or_else(|| Some(NO_SDK.to_owned()))?;
        let busy = || { let open: Vec<PathBuf> = self.emulators.instances().into_iter().map(|i| i.dir).collect(); disk::busy(&sdk, virt::home().as_deref(), &o.path, &open) };
        store::get(&sdk, o, &busy, stop, step)
    }
    fn discard(&self, path: &str) -> Result<(), String> { store::discard(&if path == store::APKSIM { own::dir().ok_or(NO_HOME)? } else { virt::sdk().ok_or(NO_SDK)?.join("system-images") }, path) }
    fn setup(&self, id: &str) -> Option<(Setup, bool)> { make::read(&virt::home()?, virt::sdk().as_deref(), id) }
    fn make(&self, s: &Setup) -> Result<String, String> { make::make(&virt::home().ok_or(NO_HOME)?, s) }
    fn change(&self, id: &str, old: &Setup, new: &Setup) -> Result<(), String> { make::change(&virt::home().ok_or(NO_HOME)?, virt::sdk().as_deref(), id, old, new) }
    fn camera(&self, ask: bool) -> Access { camera::access(ask) }
    fn guess(&self, words: &str) -> Result<Vec<(String, String)>, String> { map::guess(words) }
    fn locate(&self, words: &str) -> Result<Option<Found>, String> { map::locate(words) }
    fn start_virtual(&self, id: &str, failed: Box<dyn FnOnce(String) + Send>) -> Result<Option<&'static str>, String> {
        let device = virt::list().into_iter().find(|v| v.id == id);
        let config = device.as_ref().and_then(|v| std::fs::read_to_string(v.dir.join("config.ini")).ok()).unwrap_or_default();
        let of = |k| virt::value(&config, k).unwrap_or_default();
        let (cameras, lacks) = camera::at_start(&of("hw.camera.back"), &of("hw.camera.front"), device.as_ref().is_some_and(|v| camera::scene(&v.dir)), || if self.quiet { Access::CannotAsk } else { camera::access(true) }, crate::ffi::camera_own, virt::webcams);
        // Those of others are left as they are: a test may count on it.
        if let Some(v) = device.filter(|v| v.bare) { self.emulators.wake(v.dir); }
        virt::start(id, &cameras, failed).map(|()| lacks)
    }
    fn open_app(&self, dir: &Path, apk: &Path, replace: Option<&str>, stop: &AtomicBool, step: &dyn Fn(Step)) -> Result<(), Refusal> {
        let port = self.up(dir, stop)?;
        adb::reach(adb::server(), port)?;
        let bare = virt::list().iter().any(|v| v.bare && v.dir == dir);
        apps::open(adb::server(), port, apk, replace, bare, step)
    }

    // apksim's alone.
    fn launch(&self, apk: &str) -> Result<String, String> { self.sims.launch(apk) }
    fn open(&self, port: u16) -> Result<TcpStream, String> { self.sims.open(port) }
    fn apksim(&self, args: &[&str]) -> Result<String, String> { self.sims.apksim(args) }
    fn spawn(&self, args: &[&str]) -> Result<Child, String> { self.sims.spawn(args) }
    fn cool(&self) { self.sims.cool(); }
    fn compat(&self, apk: &str) -> Result<String, String> { self.sims.compat(apk) }
    fn wants(&self) -> bool { self.sims.wants() }
    fn tidy(&self) { self.sims.tidy(); }
    fn state(&self) -> Option<PathBuf> { self.sims.state() }
    fn skins(&self) -> Result<Vec<SkinInfo>, String> { self.sims.skins() }
    fn skin_picture(&self, s: &SkinInfo) -> Result<Shot, String> { self.sims.skin_picture(s) }
    fn program(&self) -> Result<PathBuf, String> { self.sims.program() }
    fn running(&self, i: &Instance) -> bool { self.sims.running(i) }
    fn start(&self, args: &[String], failed: Box<dyn FnOnce(Failure) + Send>) -> Result<String, String> { self.sims.start(args, failed) }
    fn hold(&self, port: u16, lease: Option<String>) { self.sims.hold(port, lease); }
}
