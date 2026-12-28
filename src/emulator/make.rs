//! Virtual devices as files: what a device is set to, making one, and changing one. Written so that Google's emulator
//! and Android Studio read them; what is not known here is left as it was.

use std::fs;
use std::path::Path;

use super::camera;
use super::virt::{self, value};
use crate::manage::recent::write;

/// A phone or tablet to be like.
pub struct Model {
    /// As Google's tools call it, so that Android Studio knows it.
    pub id: &'static str,
    pub name: &'static str,
    pub inches: f32,
    pub size: (u32, u32),
    pub dpi: u32,
    /// The most memory one app gets, in MB.
    heap: u32,
}

const fn model(id: &'static str, name: &'static str, inches: f32, size: (u32, u32), dpi: u32, heap: u32) -> Model { Model { id, name, inches, size, dpi, heap } }

/// Google's own figures. The newest first, then tablets.
pub const MODELS: [Model; 19] = [
    model("pixel_9", "Pixel 9", 6.24, (1080, 2424), 420, 228), model("pixel_9_pro", "Pixel 9 Pro", 6.3, (1280, 2856), 480, 256), model("pixel_9_pro_xl", "Pixel 9 Pro XL", 6.8, (1344, 2992), 480, 256),
    model("pixel_8", "Pixel 8", 6.17, (1080, 2400), 420, 228), model("pixel_8_pro", "Pixel 8 Pro", 6.7, (1344, 2992), 480, 256), model("pixel_8a", "Pixel 8a", 6.1, (1080, 2400), 420, 228),
    model("pixel_7", "Pixel 7", 6.31, (1080, 2400), 420, 228), model("pixel_7_pro", "Pixel 7 Pro", 6.71, (1440, 3120), 560, 384), model("pixel_7a", "Pixel 7a", 6.1, (1080, 2400), 420, 228),
    model("pixel_6", "Pixel 6", 6.4, (1080, 2400), 420, 228), model("pixel_5", "Pixel 5", 6.0, (1080, 2340), 440, 256), model("pixel_4a", "Pixel 4a", 5.8, (1080, 2340), 440, 256),
    model("pixel_3a", "Pixel 3a", 5.6, (1080, 2220), 440, 256), model("Nexus 5", "Nexus 5", 4.95, (1080, 1920), 480, 128),
    model("medium_phone", "Medium Phone", 6.4, (1080, 2400), 420, 228), model("small_phone", "Small Phone", 4.65, (720, 1280), 320, 80),
    model("pixel_tablet", "Pixel Tablet", 10.95, (2560, 1600), 320, 192), model("medium_tablet", "Medium Tablet", 10.05, (2560, 1600), 320, 192), model("Nexus 7 2013", "Nexus 7", 7.02, (1200, 1920), 320, 128),
];
/// Where the tablets begin.
pub const TABLETS: usize = 16;

/// What a device is set to.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    pub name: String,
    /// As `Version::path`.
    pub version: String,
    /// `None`: a screen of its own.
    pub model: Option<String>,
    pub size: (u32, u32),
    pub dpi: u32,
    /// In MB. 0: the emulator decides.
    pub ram: u32,
    pub cores: u32,
    /// The most it can store, in MB. 0: the emulator decides.
    pub storage: u32,
    /// The Mac's keys are a keyboard plugged into it.
    pub keyboard: bool,
    pub front: Eye,
    pub back: Eye,
    pub sound: bool,
    /// It goes on where it was. Else Android starts anew each time.
    pub quick: bool,
}

/// What one of its cameras is. `None`: it has none on that side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Eye { None, #[default] Drawn, /** The Mac's camera. */ Mac }

impl Setup {
    pub fn new(version: String) -> Setup {
        let m = &MODELS[0];
        Setup { name: m.name.into(), version, model: Some(m.id.into()), size: m.size, dpi: m.dpi, ram: 3072, cores: 4, storage: 6144, keyboard: true, front: Eye::Drawn, back: Eye::Drawn, sound: true, quick: true }
    }

    /// Whether it uses the Mac's camera.
    pub fn sees(&self) -> bool { [self.front, self.back].contains(&Eye::Mac) }

    pub fn like(&mut self, m: &Model) { (self.model, self.size, self.dpi) = (Some(m.id.into()), m.size, m.dpi); }

    /// With as much as its Android gets anyway.
    pub fn raised(mut self) -> Setup {
        let (ram, storage) = least(&self.version);
        if self.ram > 0 { self.ram = self.ram.max(ram); }
        if self.storage > 0 { self.storage = self.storage.max(storage); }
        self
    }

    /// Why it cannot be like this.
    pub fn wrong(&self) -> Option<String> {
        let (w, h) = self.size;
        if self.name.trim().is_empty() { return Some("It needs a name.".into()); }
        if self.name.chars().any(char::is_control) || self.name.chars().count() > 60 { return Some("The name is too long, or has characters that cannot be in one.".into()); }
        if self.version.split('/').filter(|p| !p.is_empty() && !p.starts_with('.')).count() != 3 { return Some("Choose an Android version first.".into()); }
        if !(200..=5000).contains(&w) || !(200..=5000).contains(&h) { return Some("Each side of the screen can have 200 to 5000 pixels.".into()); }
        if !(100..=800).contains(&self.dpi) { return Some("The density can be 100 to 800 dpi.".into()); }
        None
    }

    /// The lines of `config.ini` that say this.
    fn lines(&self) -> Vec<(&'static str, String)> {
        let yes = |on: bool| if on { "yes" } else { "no" }.to_owned();
        let eye = |e: Eye| match e { Eye::None => "none", Eye::Drawn => "emulated", Eye::Mac => "webcam0" };
        // The emulator gives a webcam to one side only. The other gets at it by way of the scene, which can be one too.
        let back = if (self.front, self.back) == (Eye::Mac, Eye::Mac) { camera::SCENE } else { eye(self.back) };
        let mut parts = self.version.split('/');
        let (platform, tag, abi) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
        let tag = tag.strip_suffix("_ps16k").unwrap_or(tag);
        let shown = match tag { "default" => "Default", "google_apis" => "Google APIs", "google_apis_playstore" => "Google Play", "aosp_atd" => "AOSP ATD", "google_atd" => "Google APIs ATD", t => t };
        let known = MODELS.iter().find(|m| self.model.as_deref() == Some(m.id));
        vec![("avd.ini.displayname", self.name.trim().to_owned()), (virt::NAMED, "yes".into()),
            ("image.sysdir.1", format!("system-images/{}/", self.version)), ("target", platform.into()), ("tag.id", tag.into()), ("tag.display", shown.into()),
            ("abi.type", abi.into()), ("hw.cpu.arch", if abi.starts_with("arm64") { "arm64" } else { abi }.into()), ("PlayStore.enabled", yes(tag == "google_apis_playstore")),
            ("hw.device.name", self.model.clone().unwrap_or_default()), ("hw.device.manufacturer", if known.is_none() { "" } else if known.is_some_and(|m| m.id.starts_with("medium") || m.id.starts_with("small")) { "Generic" } else { "Google" }.into()),
            ("hw.lcd.width", self.size.0.to_string()), ("hw.lcd.height", self.size.1.to_string()), ("hw.lcd.density", self.dpi.to_string()), ("vm.heapSize", format!("{}M", known.map_or(256, |m| m.heap))),
            ("hw.ramSize", self.ram.to_string()), ("hw.cpu.ncore", self.cores.to_string()), ("disk.dataPartition.size", format!("{}M", self.storage)),
            ("hw.keyboard", yes(self.keyboard)), ("hw.camera.back", back.into()), ("hw.camera.front", eye(self.front).into()), ("hw.audioOutput", yes(self.sound)),
            ("fastboot.forceColdBoot", yes(!self.quick)), ("fastboot.forceFastBoot", yes(self.quick))]
    }
}

/// The least memory and storage, in MB, that the emulator gives this version, whatever is asked for. Measured with 37.3.10.
pub fn least(version: &str) -> (u32, u32) {
    // One without a number is newer than any.
    let api = version.strip_prefix("android-").and_then(|v| v.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).unwrap_or(u32::MAX);
    (match api { 0..=25 => 1024, 26..=28 => 1536, 29..=33 => 2048, 34..=36 => 2560, _ => 4096 }, if api < 24 { 1024 } else { 6144 })
}

/// A length in MB: `2G`, `1536M`, `512 MB`, or a number of `unit` bytes.
fn mb(v: &str, unit: u64) -> u32 {
    let v = v.trim();
    let digits = v.find(|c: char| !c.is_ascii_digit()).unwrap_or(v.len());
    let unit = match v[digits..].trim_start().bytes().next().map(|b| b.to_ascii_lowercase()) { Some(b'k') => 1 << 10, Some(b'm') => 1 << 20, Some(b'g') => 1 << 30, Some(b't') => 1 << 40, _ => unit };
    v[..digits].parse::<u64>().ok().and_then(|n| u32::try_from(n.checked_mul(unit)? >> 20).ok()).unwrap_or(0)
}

/// What a device is set to, and whether it has never been started: then all of it can still change.
pub fn read(home: &Path, sdk: Option<&Path>, id: &str) -> Option<(Setup, bool)> {
    let v = virt::read(home).into_iter().find(|v| v.id == id)?;
    let raw = fs::read_to_string(v.dir.join("config.ini")).ok()?;
    let of = |k: &str| value(&raw, k);
    let number = |k: &str, or: u32| of(k).and_then(|v| v.parse().ok()).unwrap_or(or);
    let on = |k: &str, or: bool| of(k).map_or(or, |v| matches!(v.to_ascii_lowercase().as_str(), "yes" | "true" | "on" | "1"));
    let scene = camera::scene(&v.dir);
    let eye = |k: &str, or: &str| match of(k).unwrap_or(or.into()).as_str() { "none" => Eye::None, e if camera::real(e, scene) => Eye::Mac, _ => Eye::Drawn };
    let version = super::disk::needs(&raw, sdk).into_iter().next().unwrap_or_default();
    let fresh = !["userdata-qemu.img", "userdata-qemu.img.qcow2"].iter().any(|f| v.dir.join(f).exists());
    Some((Setup {
        name: v.name, version, model: of("hw.device.name"), size: (number("hw.lcd.width", 320), number("hw.lcd.height", 640)), dpi: number("hw.lcd.density", 160),
        ram: of("hw.ramSize").map_or(0, |v| mb(&v, 1 << 20)), cores: number("hw.cpu.ncore", 2), storage: of("disk.dataPartition.size").map_or(0, |v| mb(&v, 1)),
        keyboard: on("hw.keyboard", false), front: eye("hw.camera.front", "none"), back: eye("hw.camera.back", "emulated"), sound: on("hw.audioOutput", true),
        quick: !on("fastboot.forceColdBoot", false),
    }, fresh))
}

/// A name that no other device has: `Pixel 9`, `Pixel 9 (2)`.
pub fn free_name(want: &str, taken: &[&str]) -> String {
    let has = |n: &str| taken.iter().any(|t| t.eq_ignore_ascii_case(n));
    std::iter::once(want.to_owned()).chain((2..).map(|i| format!("{want} ({i})"))).find(|n| !has(n)).expect("numbers do not end")
}

/// What programs call it: letters, digits and lines, and no other device's.
fn free_id(home: &Path, name: &str) -> String {
    let mut id = String::new();
    for c in name.trim().chars() { if c.is_ascii_alphanumeric() || c == '.' && !id.is_empty() { id.push(c); } else if !id.is_empty() && !id.ends_with('_') { id.push('_'); } }
    let id = match id.trim_end_matches(['_', '.']) { "" => "Device", id => id };
    // The folder can be there without the file, and a Mac does not tell large letters from small ones.
    let has = |n: &str| ["ini", "avd"].iter().any(|e| fs::symlink_metadata(home.join(format!("{n}.{e}"))).is_ok());
    std::iter::once(id.to_owned()).chain((2..).map(|i| format!("{id}_{i}"))).find(|n| !has(n)).expect("numbers do not end")
}

fn check(home: &Path, s: &Setup, but: Option<&str>) -> Result<(), String> {
    if let Some(why) = s.wrong() { return Err(why); }
    if virt::read(home).iter().any(|v| Some(v.id.as_str()) != but && v.name.eq_ignore_ascii_case(s.name.trim())) { return Err(format!("There is a device called {} already.", s.name.trim())); }
    Ok(())
}

/// The file beside the folder, by which the device is found.
fn pointer(home: &Path, id: &str, platform: &str) -> String {
    let rel = if home.file_name().is_some_and(|n| n == "avd") { format!("path.rel=avd/{id}.avd\n") } else { String::new() };
    format!("avd.ini.encoding=UTF-8\npath={}\n{rel}target={platform}\n", home.join(format!("{id}.avd")).display())
}

/// Makes a device. Its id.
pub fn make(home: &Path, s: &Setup) -> Result<String, String> {
    let failed = |e: std::io::Error| format!("could not make it: {e}");
    fs::create_dir_all(home).map_err(failed)?;
    check(home, s, None)?;
    let id = free_id(home, &s.name);
    let mut config = format!("avd.ini.encoding=UTF-8\nAvdId={id}\n");
    for (k, v) in s.lines().into_iter().filter(|l| !l.1.is_empty()) { config += &format!("{k}={v}\n"); }
    // A phone has none of these buttons, and the emulator thinks otherwise. The Mac's microphone would need a permission
    // that this app does not ask for.
    for l in ["hw.gpu.enabled=yes", "hw.gpu.mode=auto", "hw.audioInput=no", "hw.sdCard=no", "hw.mainKeys=no", "hw.dPad=no", "hw.trackBall=no"] { config += l; config.push('\n'); }
    let dir = home.join(format!("{id}.avd"));
    fs::create_dir(&dir).map_err(failed)?;
    // The pointer comes last: until then there is no device.
    let done = camera::show(&dir, s).and_then(|()| write(&dir, "config.ini", config.as_bytes())).and_then(|()| write(home, &format!("{id}.ini"), pointer(home, &id, s.version.split('/').next().unwrap_or_default()).as_bytes()));
    if done.is_err() { for f in ["config.ini", camera::FILE] { fs::remove_file(dir.join(f)).ok(); } fs::remove_dir(&dir).ok(); }
    done.map(|()| id).map_err(failed)
}

/// Changes a device from `old`, which the user saw, to `new`. Only the lines that differ are touched.
pub fn change(home: &Path, sdk: Option<&Path>, id: &str, old: &Setup, new: &Setup) -> Result<(), String> {
    let v = virt::read(home).into_iter().find(|v| v.id == id).ok_or("It is no longer there.")?;
    check(home, new, Some(id))?;
    let (_, fresh) = read(home, sdk, id).ok_or("It is no longer there.")?;
    if !fresh && (old.version != new.version || old.storage != new.storage) { return Err("It has been started since. Erase its data to change its Android version or storage.".into()); }
    let was = old.lines();
    // With a new name it has one, also when that is its id. Another camera is set in any case: what was there can be more than
    // `Eye` tells apart.
    let news: Vec<(&str, String)> = new.lines().into_iter().filter(|l| !was.contains(l) || l.0 == virt::NAMED && old.name != new.name || l.0 == "hw.camera.front" && old.front != new.front || l.0 == "hw.camera.back" && old.back != new.back).collect();
    if news.is_empty() { return Ok(()); }
    // A frame drawn for the old screen, and the mark of the old model, go with them.
    let screen = old.size != new.size || old.dpi != new.dpi || old.model != new.model;
    let gone = |k: &str| screen && (k.starts_with("skin.") || k.starts_with("hw.device.hash"));
    let path = v.dir.join("config.ini");
    let failed = |e: std::io::Error| format!("could not change it: {e}");
    let raw = fs::read_to_string(&path).map_err(failed)?;
    let mut out = String::with_capacity(raw.len());
    let mut left = news.clone();
    for l in raw.lines() {
        let k = l.split_once('=').map_or("", |l| l.0.trim());
        if gone(k) { continue; }
        match news.iter().find(|n| n.0 == k && !k.is_empty()) {
            None => { out += l; out.push('\n'); }
            Some((k, v)) => if let Some(i) = left.iter().position(|n| n.0 == *k) { left.remove(i); if !v.is_empty() { out += &format!("{k}={v}\n"); } },
        }
    }
    for (k, v) in left.iter().filter(|l| !l.1.is_empty()) { out += &format!("{k}={v}\n"); }
    if (old.front, old.back) != (new.front, new.back) { camera::show(&v.dir, new).map_err(failed)?; }
    write(&v.dir, "config.ini", out.as_bytes()).map_err(failed)?;
    if old.version == new.version { return Ok(()); }
    let file = format!("{id}.ini");
    let raw = fs::read_to_string(home.join(&file)).map_err(failed)?;
    let raw: String = raw.lines().map(|l| if l.split_once('=').is_some_and(|l| l.0.trim() == "target") { format!("target={}\n", new.version.split('/').next().unwrap_or_default()) } else { format!("{l}\n") }).collect();
    write(home, &file, raw.as_bytes()).map_err(failed)
}

#[cfg(test)]
mod tests;
