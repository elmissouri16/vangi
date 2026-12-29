//! A stand-in for apksim: two canned instances that accept the same commands, keep the device
//! settings they are given, and draw a small "Trips" screen from them. It lets the UI be driven
//! and snapshotted headlessly on a machine with no simulator. It is not used unless a scene or
//! `VANGI_MOCK=1` asks for it.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use crate::ctl::Backend;
use crate::emulator::apps::{Refusal, Step};
use crate::emulator::camera::Access;
use crate::emulator::map::Found;
use crate::emulator::device::{self, Battery};
use crate::emulator::disk::{Device, Held, Version, What};
use crate::emulator::left::{Left, Rest};
use crate::emulator::logcat::App;
use crate::emulator::make::Setup;
use crate::emulator::store::{self, Ended, Licence, Offer, Shop, Step as Getting};
use crate::emulator::virt::Virtual;
use crate::model::{Instance, Shot};
use crate::skin::SkinInfo;

const W: u32 = 540;
const H: u32 = 1170;
/// The console port of the emulator, when there is one.
pub const EMULATOR: u16 = 5554;

#[derive(Clone)]
struct Dev { dark: bool, device: String, font: String, locale: String, behind: &'static str, scroll: i32, finger: Option<i32>,
    net: String, wifi: bool, cell: bool, granted: Vec<String>, waiting: Vec<String>, zone: String, skin: Option<String>, ui: crate::inspect::Mocked }

const SKINS: [(&str, &str, &str); 3] = [("galaxy-a56", "Galaxy A56", "phone"), ("galaxy-s25", "Galaxy S25", "phone"), ("galaxy-z-flip7", "Galaxy Z Flip7", "foldable")];
/// The mock skins' bezel, and the radius of their screen's corners.
const BEZEL: u32 = 24;
const CORNER: u32 = 57;

/// Each instance has its own settings.
pub struct Mock { dev: Mutex<HashMap<u16, Dev>>, sent: Mutex<Vec<String>>, gone: Mutex<Vec<u16>>, copies: Mutex<Vec<u16>>, leases: Mutex<HashMap<u16, Option<bool>>>, emulators: Mutex<(bool, bool)>, phone: Mutex<Phone>, deleted: Mutex<Vec<String>>, got: Mutex<Vec<Offer>>, agreed: Mutex<Vec<String>>, bare: Mutex<bool>, without: Mutex<bool>, cut: Mutex<bool>, breaks: Mutex<Option<Offer>>, made: Mutex<Vec<(String, Setup)>>, fresh: Mutex<Vec<String>>, camera: Mutex<Access>, comes: Mutex<Option<Vec<Instance>>>, moves: Mutex<bool> }

/// What the emulator is set to, its clipboard, and the app in front of it.
struct Phone { turn: u8, battery: Battery, place: (f64, f64), clipboard: String, front: Option<App> }

impl Default for Phone {
    fn default() -> Self { Phone { turn: 0, battery: Battery { level: 80, charging: true }, place: (37.421998, -122.084), clipboard: String::new(), front: Some(App { package: "dev.apksim.composeapp".into(), uid: 10112 }) } }
}

impl Mock {
    /// A Mac with nothing of Google's on it.
    pub fn bare() -> Self {
        let m = Mock::new();
        *m.bare.lock().unwrap() = true;
        *m.deleted.lock().unwrap() = ["pixel_9", "tests", "android-36/google_apis_playstore/arm64-v8a", "android-34/aosp_atd/arm64-v8a", "android-30/google_apis/arm64-v8a"].map(String::from).into();
        m
    }

    /// The same without apksim, and with nothing running.
    pub fn without() -> Self { let m = Mock::bare(); *m.without.lock().unwrap() = true; *m.gone.lock().unwrap() = vec![7400, 7401, 7402]; m }

    pub fn new() -> Self {
        Mock {
            dev: Mutex::default(),
            sent: Mutex::new(vec![]),
            gone: Mutex::default(),
            copies: Mutex::default(),
            leases: Mutex::default(),
            emulators: Mutex::default(),
            phone: Mutex::default(),
            deleted: Mutex::default(),
            got: Mutex::default(),
            agreed: Mutex::default(),
            bare: Mutex::default(),
            without: Mutex::default(),
            cut: Mutex::default(),
            breaks: Mutex::default(),
            made: Mutex::default(),
            fresh: Mutex::default(),
            camera: Mutex::new(Access::NotAsked),
            comes: Mutex::default(), moves: Mutex::default(),
        }
    }

    /// The first go at apksim breaks off.
    pub fn cut(&self) { *self.cut.lock().unwrap() = true; }

    /// What macOS says to the camera, or once it has asked would.
    pub fn eye(&self, a: Access) { *self.camera.lock().unwrap() = a; }

    /// The picture of the app never stands still from now on.
    #[cfg(test)]
    pub fn moves(&self) { *self.moves.lock().unwrap() = true; }

    /// From now on what is launched comes up, or fails, as its name says.
    #[cfg(test)]
    pub fn comes(&self) { *self.comes.lock().unwrap() = Some(vec![]); }

    /// Another program takes control of a simulator, or gives it up.
    pub fn others(&self, port: u16, control: bool) { self.leases.lock().unwrap().insert(port, control.then_some(false)); }

    /// One of the two virtual devices runs in Google's emulator, and whether its Android is up yet.
    pub fn emulator(&self, up: bool) { *self.emulators.lock().unwrap() = (true, up); }

    /// Another app comes to the front in the emulator, or none.
    #[cfg(test)]
    pub fn front_app(&self, package: Option<&str>) { self.phone.lock().unwrap().front = package.map(|p| App { package: p.into(), uid: 10113 }); }

    /// This simulator runs the same app as the first one.
    pub fn copy(&self, port: u16) { self.copies.lock().unwrap().push(port); }

    /// The app asks for these permissions, one request each, as after a tap on its button.
    pub fn ask(&self, port: u16, names: &[&str]) {
        let mut devs = self.dev.lock().unwrap();
        devs.entry(port).or_insert_with(|| Dev::of(port)).waiting.extend(names.iter().map(|n| n.to_string()));
    }

    /// Every command the UI has sent, in order, for tests.
    #[cfg(test)]
    pub fn sent(&self) -> Vec<String> { self.sent.lock().unwrap().clone() }
}

impl Mock {
    fn phone(&self, cmd: &str) -> Result<String, String> {
        let mut p = self.phone.lock().unwrap();
        let (verb, rest) = cmd.split_once(' ').unwrap_or((cmd, ""));
        match verb {
            "rotate" => p.turn = device::TURNS.iter().find(|t| t.0 == rest).ok_or("not understood")?.1,
            "battery" => match rest.strip_prefix("charging ") { Some(on) => p.battery.charging = on == "on", None => p.battery.level = rest.parse().map_err(|_| "not understood")? },
            "location" => p.place = device::place(rest).ok_or("not understood")?,
            "paste" => p.clipboard = rest.to_owned(),
            "copy" | "cut" | "clipboard" => return Ok(p.clipboard.clone()),
            _ => {}
        }
        Ok("ok".into())
    }
}

impl Dev {
    fn of(port: u16) -> Dev {
        let device = if port == 7402 { "tablet" } else { "phone" };
        Dev { dark: false, device: device.into(), font: "1.0".into(), locale: "en-US".into(), behind: "none", scroll: 0, finger: None,
            net: "off (no --network option)".into(), wifi: true, cell: false, granted: vec![], waiting: vec![], zone: "UTC".into(), skin: None,
            ui: crate::inspect::Mocked::of(port) }
    }
}

impl Default for Mock { fn default() -> Self { Self::new() } }

fn inst(pid: u32, port: u16, apk: &str, device: &str, owner: &str) -> Instance {
    Instance { pid, port, apk: apk.into(), device: device.into(), owner: owner.into(), dir: PathBuf::from("/nonexistent"), emulated: false }
}

impl Backend for Mock {
    fn instances(&self) -> Vec<Instance> {
        vec![
            inst(48211, 7400, "ComposeApp-debug.apk", "phone", "checkout tests"),
            inst(48377, 7401, "rn-demo-release.apk", "phone", ""),
            inst(48590, 7402, "flutter-gallery.apk", "tablet", "claude · session 3f9a"),
        ].into_iter().chain(self.comes.lock().unwrap().iter().flatten().cloned()).filter(|i| !self.gone.lock().unwrap().contains(&i.port))
            .map(|i| if self.copies.lock().unwrap().contains(&i.port) { Instance { apk: "ComposeApp-debug.apk".into(), ..i } } else { i })
            .chain(self.emulators.lock().unwrap().0.then(|| Instance { dir: "/avd/pixel_9.avd".into(), emulated: true, ..inst(48900, EMULATOR, "Pixel 9", "Starting…", "") })).collect()
    }

    fn running(&self, i: &Instance) -> bool { self.instances().iter().any(|n| n.pid == i.pid) }

    fn look(&self, port: u16) -> Option<Option<crate::model::Dev>> {
        let (_, up) = *self.emulators.lock().unwrap();
        let p = self.phone.lock().unwrap();
        (port == EMULATOR).then(|| Some(crate::model::Dev { device: Some(if up { "Android 16" } else { "Starting…" }.into()), size: Some(if p.turn % 2 == 1 { (585, 270) } else { (270, 585) }), booting: !up,
            turn: Some(p.turn), battery: up.then_some(p.battery), place: up.then_some(p.place), ..Default::default() }))
    }

    fn front(&self, _: u16) -> Result<Option<App>, String> { Ok(self.phone.lock().unwrap().front.clone()) }

    fn logcat(&self, _: u16, of: Option<&App>, after: u64) -> Result<std::net::TcpStream, String> {
        self.sent.lock().unwrap().push(format!("logcat {} {after}", of.map_or("-", |a| &a.package)));
        crate::debug::mock_logcat(of.is_none())
    }

    fn shell(&self, _: u16, line: &str) -> Result<String, String> {
        self.sent.lock().unwrap().push(format!("shell {line}"));
        if line.contains("uiautomator") { return Ok(SCREEN.into()); }
        Ok(if line.contains("nobody://") { "Error: Activity not started, unable to resolve Intent".into() } else { String::new() })
    }

    fn virtuals(&self) -> Vec<Virtual> {
        let (deleted, made) = (self.deleted.lock().unwrap(), self.made.lock().unwrap());
        [("pixel_9", "Pixel 9", false), ("tests", "Android 14 Emulator", true)].into_iter().filter(|v| !deleted.iter().any(|d| d == v.0)).map(|(id, name, bare)| Virtual { id: id.into(), name: name.into(), named: !bare, dir: format!("/avd/{id}.avd").into(), bare })
            .map(|v| made.iter().find(|m| m.0 == v.id).map_or(v.clone(), |m| Virtual { name: m.1.name.clone(), named: true, ..v }))
            .chain(made.iter().filter(|m| !["pixel_9", "tests"].contains(&m.0.as_str()) && !deleted.contains(&m.0)).map(|(id, s)| Virtual { id: id.clone(), name: s.name.clone(), named: true, dir: format!("/avd/{id}.avd").into(), bare: false })).collect()
    }

    fn sdk(&self) -> Option<PathBuf> { Some("/sdk".into()) }

    fn program(&self) -> Result<PathBuf, String> { if self.wants() { Err(crate::ctl::MISSING.into()) } else { Ok("apksim".into()) } }
    fn wants(&self) -> bool { *self.without.lock().unwrap() && !self.got.lock().unwrap().iter().any(|o| o.path == store::APKSIM) }

    fn held(&self) -> Held {
        let got: Vec<String> = self.got.lock().unwrap().iter().map(|o| o.path.clone()).collect();
        let lacks: Vec<String> = if *self.bare.lock().unwrap() { [store::EMULATOR, store::ADB].iter().filter(|t| !got.iter().any(|g| g == *t)).map(|t| (*t).to_owned()).collect() } else { vec![] };
        let version = |path: &str, name: &str, api: &str, kind: &str, mb: u64| Version { path: path.into(), name: name.into(), kind: kind.into(), api: api.into(), foreign: None, whole: true, revision: Some("1".into()), bytes: mb * 1_000_000 };
        let devices = self.virtuals();
        let deleted = self.deleted.lock().unwrap();
        let needs = |id: &str| if id == "tests" { ("android-34/aosp_atd/arm64-v8a", "Android 14", 2_140) } else { ("android-36/google_apis_playstore/arm64-v8a", "Android 16", 6_480) };
        Held {
            sdk: self.sdk(), lacks, apksim: (!self.wants()).then(|| store::own::Here { release: store::own::offer().revision.clone(), from: "Loaded by this app", bytes: 488_000_000 }),
            versions: [version("android-36/google_apis_playstore/arm64-v8a", "Android 16", "36", "Google Play", 9_300), version("android-34/aosp_atd/arm64-v8a", "Android 14", "34", "For tests", 8_100),
                version("android-30/google_apis/arm64-v8a", "Android 11", "30", "Google APIs", 3_020)].into_iter().filter(|v| !deleted.contains(&v.path))
                .chain(self.got.lock().unwrap().iter().filter(|o| !o.tool()).map(|o| Version { revision: Some(o.revision.clone()), ..version(&o.path, &o.name, &o.api, &o.kind, o.bytes / 500_000) })).collect(),
            parts: self.breaks.lock().unwrap().iter().map(|o| store::Part { path: o.path.clone(), name: o.name.clone(), kind: o.kind.clone(), api: o.api.clone(), have: o.bytes / 3, all: o.bytes }).collect(),
            left: if *self.bare.lock().unwrap() { vec![] } else { vec![
                Rest { what: Left::Emulator("emulator-2".into()), name: "Second Copy of the Emulator".into(), it: "the second copy of the emulator".into(), is: "In emulator-2 · the same version as the one in use, 37.3.10".into(), sure: "This deletes the folder emulator-2 in the Android SDK. The emulator in use stays, and so do the devices. Android Studio knows the emulator only by this copy, so the other one gets the file that says so first.".into(), bytes: 1_250_000_000 },
                Rest { what: Left::Folders(vec!["android-26".into()]), name: "Empty Folders".into(), it: "the empty folders".into(), is: "For Android 8, with nothing in them".into(), sure: "This deletes only folders that have nothing in them. The versions can be downloaded at any time.".into(), bytes: 0 },
            ] }.into_iter().filter(|r| !deleted.contains(&format!("{:?}", r.what))).collect(),
            devices: devices.into_iter().map(|v| { let (n, android, mb) = needs(&v.id); let n = self.made.lock().unwrap().iter().find(|m| m.0 == v.id).map_or(n.to_owned(), |m| m.1.version.clone()); Device { needs: vec![n], android: android.into(), running: false, bytes: mb * 1_000_000, id: v.id, name: v.name, dir: v.dir } }).collect(),
        }
    }

    fn delete(&self, what: &What) -> Result<u64, String> {
        self.sent.lock().unwrap().push(match what { What::Data(id) => format!("erase {id}"), What::Device(id) => format!("delete {id}"), What::Version { path, with } => format!("delete {path} with {}", with.join(",")), What::Left(l) => format!("delete {l:?}") });
        let mut deleted = self.deleted.lock().unwrap();
        if let What::Version { path, .. } = what { self.got.lock().unwrap().retain(|o| o.path != *path); }
        match what { What::Left(l) => { deleted.push(format!("{l:?}")); return Ok(if matches!(l, Left::Folders(_)) { 0 } else { 1_250_000_000 }); } What::Data(id) => self.fresh.lock().unwrap().push(id.clone()), What::Device(id) => deleted.push(id.clone()), What::Version { path, with } => { deleted.push(path.clone()); deleted.extend(with.iter().cloned()); } }
        Ok(3_020_000_000)
    }

    fn setup(&self, id: &str) -> Option<(Setup, bool)> {
        if let Some(m) = self.made.lock().unwrap().iter().find(|m| m.0 == id) { return Some((m.1.clone(), true)); }
        let mut s = Setup::new(if id == "tests" { "android-34/aosp_atd/arm64-v8a" } else { "android-36/google_apis_playstore/arm64-v8a" }.into());
        if id == "tests" { s = Setup { name: "Android 14 Emulator".into(), model: None, size: (1080, 2340), dpi: 440, quick: false, sound: false, ..s }; }
        Some((s, self.fresh.lock().unwrap().iter().any(|f| f == id)))
    }
    fn make(&self, s: &Setup) -> Result<String, String> {
        let id = s.name.replace(' ', "_");
        self.sent.lock().unwrap().push(format!("make {id} {}", s.version));
        self.made.lock().unwrap().push((id.clone(), s.clone()));
        Ok(id)
    }
    fn change(&self, id: &str, old: &Setup, new: &Setup) -> Result<(), String> {
        self.sent.lock().unwrap().push(format!("change {id} {} MB to {} MB", old.ram, new.ram));
        if new.name == "Taken" { return Err("There is a device called Taken already.".into()); }
        let mut made = self.made.lock().unwrap();
        made.retain(|m| m.0 != id);
        made.push((id.to_owned(), new.clone()));
        Ok(())
    }
    fn shop(&self) -> Result<Shop, String> {
        let of = |tag: &str, all: &[(&str, u64)]| all.iter().map(|(p, mb)| store::made_up(&format!("android-{p}/{tag}/arm64-v8a"), *mb, p.contains('-') || tag.ends_with("ps16k"))).collect::<Vec<_>>();
        let mut offers = [of("google_apis_playstore_ps16k", &[("38.0-beta2", 2524)]), of("google_apis_playstore", &[("37.2", 2326), ("36.1", 1958), ("36", 1886), ("35", 1789), ("34", 1548), ("33", 1713)]),
            of("google_apis", &[("37.2", 2365), ("30", 1244)]), of("default", &[("37.2", 1079), ("35", 769), ("21", 211)]), of("aosp_atd", &[("34", 599)])].concat();
        for o in &mut offers {
            // The installed Android 16 is as new as they come.
            if o.path.starts_with("android-36/") { o.revision = "1".into(); }
            if o.path == "android-37.2/default/arm64-v8a" { o.lacks = Some("39.0.1".into()); }
            if o.path.contains("/default/") { o.licence = "plain".into(); }
        }
        let text = "Terms and Conditions\n\nThis is a made-up licence. It stands where Google’s own stands in the real app.\n\n1. Introduction\n\n1.1 There is nothing to agree to here.".to_owned();
        let tools = vec![store::made_up_tool(store::EMULATOR, 421), store::made_up_tool(store::ADB, 17), store::made_up_tool(store::GRAPHICS, 4)];
        Ok(Shop { tools, offers, licences: [("plain", true), ("google", *self.bare.lock().unwrap()), (store::GRAPHICS, true)].into_iter().filter(|l| l.1 && !self.agreed.lock().unwrap().iter().any(|a| a == l.0)).map(|l| Licence { id: l.0.into(), text: if l.0 == "plain" { format!("{text}\n\n9.9 And this.") } else { text.clone() } }).collect() })
    }
    fn agree(&self, l: &Licence) -> Result<(), String> { self.sent.lock().unwrap().push(format!("agree {}", l.id)); self.agreed.lock().unwrap().push(l.id.clone()); Ok(()) }
    /// The first go at Android 5 breaks off, and that at apksim when it is to.
    fn get(&self, o: &Offer, _: &AtomicBool, step: &dyn Fn(Getting)) -> Result<(), Ended> {
        self.sent.lock().unwrap().push(format!("get {}", o.path));
        step(Getting::Loading { have: o.bytes / 3, rate: 40_000_000 });
        if (o.api == "21" || o.path == store::APKSIM && *self.cut.lock().unwrap()) && self.breaks.lock().unwrap().take().is_none() { *self.breaks.lock().unwrap() = Some(o.clone()); return Err(Some("The download broke off: no network. What has arrived is kept.".into())); }
        self.deleted.lock().unwrap().push(o.path.clone());
        self.got.lock().unwrap().push(o.clone());
        Ok(())
    }
    fn discard(&self, path: &str) -> Result<(), String> { self.sent.lock().unwrap().push(format!("discard {path}")); *self.breaks.lock().unwrap() = None; Ok(()) }
    fn guess(&self, words: &str) -> Result<Vec<(String, String)>, String> {
        let all = [("Eiffel Tower", "5 Avenue Anatole France, 75007 Paris, France"), ("Paris", "France"), ("Paris, TX", "United States"), ("Paraguay", "")];
        Ok(all.iter().filter(|p| p.0.to_lowercase().starts_with(&words.to_lowercase())).map(|p| (p.0.to_owned(), p.1.to_owned())).collect())
    }
    fn locate(&self, words: &str) -> Result<Option<Found>, String> {
        Ok(words.starts_with("Paris, TX").then(|| Found { name: "Paris".into(), at: (33.660067, -95.555396), span: 0.1 }))
    }
    fn camera(&self, ask: bool) -> Access {
        let mut a = self.camera.lock().unwrap();
        if ask && *a == Access::NotAsked { self.sent.lock().unwrap().push("ask for the camera".into()); *a = Access::Yes; }
        *a
    }
    fn start_virtual(&self, id: &str, _: Box<dyn FnOnce(String) + Send>) -> Result<Option<&'static str>, String> {
        if id != "pixel_9" { return Err("Running multiple emulators with the same AVD is an experimental feature".into()); }
        self.emulator(false);
        let mac = self.setup(id).is_some_and(|s| s.0.sees());
        Ok((mac && self.camera(true) != Access::Yes).then_some("macOS does not let Vangi use the camera."))
    }

    fn open_app(&self, dir: &Path, apk: &Path, replace: Option<&str>, _: &AtomicBool, step: &dyn Fn(Step)) -> Result<(), Refusal> {
        self.sent.lock().unwrap().push(format!("open {} {} {}", dir.display(), apk.display(), replace.unwrap_or("-")));
        step(Step::Installing);
        let name = apk.file_name().unwrap_or_default().to_string_lossy();
        if name.starts_with("other-key") && replace.is_none() { return Err(Refusal { why: "another build of this app is installed there, signed with another key.".into(), replace: Some("com.example.player".into()) }); }
        step(Step::Open(EMULATOR));
        if name.starts_with("crash") { return Err("it crashed: java.lang.IllegalStateException: no key".to_owned().into()); }
        Ok(())
    }

    fn command(&self, port: u16, cmd: &str) -> Result<String, String> {
        self.sent.lock().unwrap().push(cmd.to_owned());
        if port == EMULATOR { if cmd == "quit" { self.emulators.lock().unwrap().0 = false; } return self.phone(cmd); }
        if let Some(r) = crate::manage::mock_lease(self.leases.lock().unwrap().entry(port).or_default(), cmd) { return r; }
        let mut w = cmd.split_whitespace();
        let (verb, arg) = (w.next().unwrap_or(""), w.next().unwrap_or(""));
        let mut devs = self.dev.lock().unwrap();
        let d = devs.entry(port).or_insert_with(|| Dev::of(port));
        match (verb, arg) {
            ("info", _) => return Ok(format!("width={W} height={H} density=2.0 rotation=0 round={} night={} fontScale={} locales={} api=37 package=dev.apksim.composeapp activity=dev.apksim.composeapp.MainActivity behind={} kind=phone name={}",
                d.device.starts_with("watch"), d.dark, d.font, d.locale, d.behind, d.device)),
            ("device", "") => return Ok(format!("{} 270x585 dp ({W}x{H} px); presets: phone, foldable, tablet, desktop, tv, watch, wear, watch-small, watch-large, auto, galaxy-s25, galaxy-s25-plus, galaxy-s25-ultra, galaxy-a56, pixel-10-pro-fold, galaxy-z-fold7, galaxy-z-flip7, galaxy-z-trifold", d.device)),
            ("network", "") => {
                let now = if !d.wifi && !d.cell { "live, offline (Wi-Fi and mobile data are off)" } else { &d.net };
                return Ok(format!("network: {now}; wifi {}; mobile data {}", if d.wifi { "on, connected, -50 dBm (level 4 of 4)" } else { "off" },
                    if d.cell { "on, connected (LTE)" } else { "off" }));
            }
            ("network", "wifi") => d.wifi = cmd.ends_with(" on"),
            ("network", "cellular") => d.cell = cmd.ends_with(" on"),
            ("network", "online" | "offline" | "3g" | "lossy" | "latency") => {
                d.net = format!("live, {}", &cmd["network ".len()..]);
                if arg == "3g" { d.net += " (rtt 300 ms, 750/250 kbps)"; }
            }
            ("permission", "") => {
                let list = |l: &[String]| if l.is_empty() { "none".to_owned() } else { l.join(", ") };
                return Ok(format!("waiting: {}; granted: {}", list(&d.waiting[..d.waiting.len().min(1)]), list(&d.granted)));
            }
            ("permission", "allow" | "deny") => {
                if d.waiting.is_empty() { return Err("no permission request is waiting".into()); }
                let p = d.waiting.remove(0);
                if arg == "allow" { d.granted.push(p); }
            }
            ("permission", "grant" | "revoke") => for p in w {
                d.granted.retain(|g| g != p);
                if arg == "grant" { d.granted.push(p.to_owned()); }
            },
            ("permission", "reset") => d.granted.clear(),
            ("process-death", _) => return Ok("ok, 1 activity rebuilt from saved state".into()),
            ("timezone", "") => return Ok(d.zone.clone()),
            ("timezone", z) if z == "UTC" || z.contains('/') => { d.zone = z.to_owned(); return Ok(z.to_owned()); }
            ("timezone", z) => return Err(format!("java.time.zone.ZoneRulesException: Unknown time-zone ID: {z}")),
            ("memory", "" | "moderate" | "low" | "critical") => {}
            ("skin", "") => {
                let now = d.skin.as_ref().map_or("off".to_owned(), |s| format!("{s}: frame {}x{} px (x0.500, 0 deg), screen at {BEZEL},{BEZEL} {W}x{H}, corners {CORNER}, cutout 253,40-287,74", W + 2 * BEZEL, H + 2 * BEZEL));
                return Ok(format!("{now}; stored: {}", SKINS.map(|s| s.0).join(", ")));
            }
            ("skin", "off") => { d.skin = None; return Ok("off".into()); }
            ("skin", name) => {
                if !SKINS.iter().any(|s| s.0 == name) { return Err(format!("no skin named {name} (apksim skin list)")); }
                (d.skin, d.device) = (Some(name.to_owned()), name.to_owned());
                return Ok(format!("skin {name}: ok, 1 activity updated"));
            }
            ("lock" | "home", _) => d.behind = if verb == "lock" { "lock" } else { "home" },
            ("unlock" | "resume", _) => d.behind = "none",
            ("locale", a) if !a.is_empty() => d.locale = a.to_owned(),
            ("settle", _) if *self.moves.lock().unwrap() => return Err("not settled after 300 ms: a frame is wanted".into()),
            ("settle", _) => return Ok("settled in 1 ms".into()),
            ("ui", "find") => return Ok(found(d.scroll)),
            ("type64" | "rotate", _) => {}
            ("ui", "tree") => return Ok(crate::inspect::mock_tree(&d.ui, &tree_json(d.scroll))),
            ("ui", "at") => {
                let n: Vec<i64> = cmd.split_whitespace().skip(2).filter_map(|x| x.parse().ok()).collect();
                let [x, y] = n[..] else { return Err("usage: ui at X Y".into()) };
                return match hit(d.scroll, x, y) {
                    Some((id, path)) => Ok(format!(r#"{{"rev":1,"point":[{x},{y}],"id":"{id}","path":{},"node":{{}}}}"#, serde_json::json!(path))),
                    None => Err("no node there".into()),
                };
            }
            ("swipe" | "drag", _) => {
                let n: Vec<i32> = cmd.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
                if n.len() < 4 { return Err(format!("usage: {verb} X1 Y1 X2 Y2 [MS]")); }
                d.scroll = (d.scroll - (n[3] - n[1])).clamp(0, 200);
            }
            ("touch", _) => {
                let n: Vec<i32> = cmd.split_whitespace().skip(2).filter_map(|x| x.parse().ok()).collect();
                let [_, y] = n[..] else { return Err("usage: touch down|move|up|cancel X Y".into()) };
                // The list stays under the finger.
                if arg == "move" { if let Some(from) = d.finger { d.scroll = (d.scroll + from - y).clamp(0, 200); } }
                d.finger = matches!(arg, "down" | "move").then_some(y);
            }
            ("wheel", _) => {
                let n: Vec<f32> = cmd.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
                if n.len() < 3 { return Err("usage: wheel X Y AMOUNT".into()); }
                d.scroll = (d.scroll as f32 - n[2] * 128.0).round().clamp(0.0, 200.0) as i32;
            }
            ("appearance", "dark" | "light") => d.dark = arg == "dark",
            ("device", a) if !a.is_empty() => { d.device = a.to_owned(); d.skin = None; }
            ("fontscale", a) if !a.is_empty() => d.font = a.to_owned(),
            ("animscale" | "back" | "restart" | "tap" | "type" | "key", _) => {}
            ("quit", _) => self.gone.lock().unwrap().push(port),
            _ => return crate::inspect::mock(&mut d.ui, cmd).or_else(|| crate::manage::mock(port, cmd)).or_else(|| crate::debug::mock(port, cmd))
                .unwrap_or_else(|| Err(format!("unknown command: {cmd}"))),
        }
        Ok("ok".into())
    }

    fn screenshot(&self, i: &Instance) -> Result<Shot, String> {
        let shot = draw(self.dev.lock().unwrap().entry(i.port).or_insert_with(|| Dev::of(i.port)));
        if i.port != EMULATOR || self.phone.lock().unwrap().turn == 0 { return Ok(shot); }
        // On its left side, with an app that does not turn: what was at the top is at the left.
        let px = (0..shot.w).flat_map(|y| (0..shot.h).map(move |x| (shot.w - 1 - y, x))).flat_map(|(x, y)| { let at = ((y * shot.w + x) * 4) as usize; shot.rgba[at..at + 4].iter().copied() }).collect();
        Ok(Shot::new(shot.h, shot.w, px))
    }

    fn apksim(&self, args: &[&str]) -> Result<String, String> {
        crate::manage::mock_apksim(args).unwrap_or_else(|| Err(format!("apksim {}: not mocked", args.join(" "))))
    }

    fn open(&self, _: u16) -> Result<std::net::TcpStream, String> { crate::debug::mock_open() }

    fn spawn(&self, args: &[&str]) -> Result<std::process::Child, String> { crate::debug::mock_spawn(args) }

    fn cool(&self) { self.sent.lock().unwrap().push("cool".into()); }

    fn skins(&self) -> Result<Vec<SkinInfo>, String> {
        Ok(SKINS.iter().map(|&(name, title, kind)| SkinInfo { name: name.into(), title: title.into(), kind: kind.into(), file: "frame.png".into() }).collect())
    }

    /// A dark slab with a hole for the screen and a camera in it, twice the size it is drawn at.
    fn skin_picture(&self, _: &SkinInfo) -> Result<Shot, String> {
        let (w, h) = ((W + 2 * BEZEL) * 2, (H + 2 * BEZEL) * 2);
        // How far a point is outside a rounded box inset by `inset`.
        let out = |x: u32, y: u32, inset: f32, r: f32| {
            let d = |v: u32, len: u32| ((v as f32 + 0.5 - len as f32 / 2.0).abs() - (len as f32 / 2.0 - inset - r)).max(0.0);
            d(x, w).hypot(d(y, h)) - r
        };
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let (body, hole) = (out(x, y, 0.0, (CORNER + BEZEL) as f32 * 2.0), out(x, y, BEZEL as f32 * 2.0, CORNER as f32 * 2.0));
                let camera = (x as f32 - w as f32 / 2.0).hypot(y as f32 - 114.0) < 34.0;
                if body < 0.0 && (hole > 0.0 || camera) {
                    let c = if body > -8.0 { 150 } else { 12 };
                    px[((y * w + x) * 4) as usize..][..4].copy_from_slice(&[c, c, c, 255]);
                }
            }
        }
        Ok(Shot::new(w, h, px))
    }

    fn start(&self, args: &[String], failed: Box<dyn FnOnce(crate::manage::launch::Failure) + Send>) -> Result<String, String> {
        use crate::manage::{launch::Failure, rescue::Fix};
        self.sent.lock().unwrap().push(format!("apksim {}", args.join(" ")));
        if let Some(up) = &mut *self.comes.lock().unwrap() {
            let name = args.last().and_then(|a| a.rsplit('/').next()).unwrap_or_default();
            let fix = name.starts_with("fix").then(|| Fix::Skip("foo".into()));
            if name.starts_with("crash") || fix.as_ref().is_some_and(|f| !args.contains(&f.flags()[0])) {
                failed(Failure { why: "it crashed: java.lang.IllegalStateException: no key".into(), fix, crashed: true, soon: true, ..Failure::default() });
            } else { let n = up.len() as u16; up.push(inst(50000 + u32::from(n), 7403 + n, name, "phone", "")); }
            return Ok("Launching…".into());
        }
        self.launch(args.last().map_or("", String::as_str))
    }

    fn launch(&self, apk: &str) -> Result<String, String> {
        if apk.ends_with(".apk") { Ok(format!("launching {apk}")) } else { Err(format!("no such file: {apk}")) }
    }
}

fn rect(px: &mut [u8], (x0, y0, x1, y1): (u32, u32, u32, u32), c: [u8; 3]) {
    for y in y0..y1.min(H) {
        for x in x0..x1.min(W) {
            let i = ((y * W + x) * 4) as usize;
            px[i..i + 4].copy_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
}

fn draw(d: &Dev) -> Shot {
    let (bg, card, ink, bar, fab) = if d.dark {
        ([18, 18, 24], [38, 38, 50], [236, 234, 244], [56, 48, 92], [208, 188, 255])
    } else {
        ([254, 247, 255], [243, 237, 247], [29, 27, 32], [232, 222, 248], [103, 80, 164])
    };
    let mut px = vec![0u8; (W * H * 4) as usize];
    rect(&mut px, (0, 0, W, H), bg);
    rect(&mut px, (0, 0, W, 48), bar);
    rect(&mut px, (0, 48, W, 168), bar);
    rect(&mut px, (24, 92, 180, 124), ink);
    for (i, w) in [(0u32, 210u32), (1, 150), (2, 250)] {
        let y = (200 + i as i32 * 190 - d.scroll) as u32;
        rect(&mut px, (24, y, 516, y + 170), card);
        rect(&mut px, (48, y + 36, 48 + w, y + 64), ink);
        rect(&mut px, (48, y + 92, 48 + w / 2 + 60, y + 108), [140, 136, 150]);
        rect(&mut px, (440, y + 28, 492, y + 80), bar);
    }
    rect(&mut px, (400, 1040, 500, 1140), fab);
    Shot::new(W, H, px)
}

/// What Android says is on the emulator's screen.
const SCREEN: &str = "UI hierchary dumped to: /data/local/tmp/vangi-ui.xml\n<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation=\"0\"><node text=\"Trips\" class=\"android.widget.TextView\" package=\"dev.apksim.composeapp\" clickable=\"false\" enabled=\"true\" bounds=\"[24,92][180,124]\" /><node text=\"\" content-desc=\"Add\" class=\"android.widget.Button\" package=\"dev.apksim.composeapp\" clickable=\"true\" enabled=\"true\" bounds=\"[400,1040][500,1140]\" /></hierarchy>";

/// The same screen as `ui find visible=true` tells it.
fn found(scroll: i32) -> String {
    fn walk(n: &serde_json::Value, out: &mut Vec<serde_json::Value>) {
        let click = matches!(n["name"].as_str(), Some("Card" | "IconButton" | "FloatingActionButton"));
        let list = n["name"] == "LazyColumn";
        let mut m = serde_json::json!({ "id": n["id"], "bounds": n["bounds"], "role": "View", "clickable": click, "enabled": true, "field": false, "actions": if click { vec!["click"] } else if list { vec!["scroll"] } else { vec![] } });
        for k in ["text", "desc", "testTag"] { if n[k].is_string() { m[k] = n[k].clone(); } }
        out.push(m);
        for k in n["children"].as_array().into_iter().flatten() { walk(k, out); }
    }
    let tree: serde_json::Value = serde_json::from_str(&tree_json(scroll)).unwrap_or_default();
    let mut all = vec![];
    for w in tree["windows"].as_array().into_iter().flatten() { for k in w["children"].as_array().into_iter().flatten() { walk(k, &mut all); } }
    serde_json::json!({ "count": all.len(), "nodes": all }).to_string()
}

pub fn tree_json(scroll: i32) -> String {
    let node = |id: &str, class: &str, name: Option<&str>, b: [u32; 4], extra: &str, kids: &str| {
        let name = name.map(|n| format!(r#","name":"{n}""#)).unwrap_or_default();
        format!(r#"{{"id":"{id}","type":"{}","class":"{class}"{name},"bounds":[{},{},{},{}]{extra},"children":[{kids}]}}"#,
            if id.starts_with('c') { "compose" } else { "view" }, b[0], b[1], b[2], b[3])
    };
    let card = |i: u32, title: &str| {
        let y = (200 + i as i32 * 190 - scroll) as u32;
        let n = 20 + i * 10;
        let text = node(&format!("c{}", n + 1), "", Some("Text"), [48, y + 36, 300, y + 64], &format!(r#","text":"{title}","src":"TripsScreen.kt:{}""#, 58 + i), "");
        let rename = node(&format!("c{}", n + 2), "", Some("IconButton"), [440, y + 28, 492, y + 80], &format!(r#","testTag":"rename-{i}","desc":"Rename""#), "");
        node(&format!("c{n}"), "", Some("Card"), [24, y, 516, y + 170], r#","src":"TripsScreen.kt:52""#, &format!("{text},{rename}"))
    };
    let bar = node("c12", "", Some("TopAppBar"), [0, 48, 540, 168], r#","src":"TripsScreen.kt:31""#,
        &node("c13", "", Some("Text"), [24, 92, 180, 124], r#","text":"Trips""#, ""));
    let list = node("c14", "", Some("LazyColumn"), [0, 168, 540, 1170], r#","src":"TripsScreen.kt:48""#,
        &format!("{},{},{}", card(0, "Kyoto"), card(1, "Lisbon"), card(2, "Oaxaca")));
    let fab = node("c90", "", Some("FloatingActionButton"), [400, 1040, 500, 1140], r#","testTag":"add-trip","src":"TripsScreen.kt:77""#, "");
    let column = node("c11", "", Some("Scaffold"), [0, 0, 540, 1170], r#","src":"TripsScreen.kt:27""#, &format!("{bar},{list},{fab}"));
    let host = node("v7", "androidx.compose.ui.platform.AndroidComposeView", None, [0, 0, 540, 1170], r#","compose":{"source":"layout"}"#, &column);
    let content = node("v5", "android.widget.FrameLayout", None, [0, 0, 540, 1170], r#","resId":"android:id/content""#, &node("v6", "androidx.compose.ui.platform.ComposeView", None, [0, 0, 540, 1170], "", &host));
    let window = format!(
        r#"{{"id":"w2","type":"window","class":"com.android.internal.policy.DecorView","bounds":[0,0,540,1170],"title":"dev.apksim.composeapp/.MainActivity","state":"resumed","children":[{}]}}"#,
        node("v2", "com.android.internal.policy.DecorView", None, [0, 0, 540, 1170], "", &content));
    format!(r#"{{"rev":13,"frame":8,"display":{{"width":{W},"height":{H},"density":2}},"activity":"dev.apksim.composeapp.MainActivity","nodes":24,"windows":[{window}]}}"#)
}

/// The deepest node containing `(x, y)` and its ancestors, outermost first: what `ui at X Y` answers.
fn hit(scroll: i32, x: i64, y: i64) -> Option<(String, Vec<String>)> {
    let tree = crate::model::parse_tree_since(&tree_json(scroll), None).ok()??;
    let mut stack: Vec<&crate::model::Node> = vec![];
    let mut best = None;
    for n in &tree.nodes {
        stack.truncate(n.depth);
        stack.push(n);
        let [l, t, r, b] = n.bounds.map(i64::from);
        if (l..r).contains(&x) && (t..b).contains(&y) {
            best = Some((n.id.clone(), stack.iter().map(|a| a.id.clone()).collect()));
        }
    }
    best
}
