//! What is left over on this Mac of Google's emulator and its devices, and nothing uses: found by rules that name exactly
//! what they mean, listed with its size, and deleted one by one when the user says so. Versions that no device uses, and
//! devices without their version, are in the lists of those.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::disk::{self, folders, is_real_dir, size};
use super::store;
use super::virt::{self, value};
use crate::manage::recent::write;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Left {
    /// A copy of the emulator beside the one that is used, by the name of its folder: `emulator-2`.
    Emulator(String),
    /// What this app was unpacking or deleting when it was ended.
    Broken,
    /// Where Google's tools load to.
    Downloads,
    /// `NAME.avd` and `NAME.ini`, which make no device, or the one that is there of them.
    Device(String),
    /// Folders in `system-images` for versions that are not there.
    Folders(Vec<String>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rest {
    pub what: Left,
    pub name: String,
    /// Within a sentence.
    pub it: String,
    pub is: String,
    /// What deleting it means.
    pub sure: String,
    pub bytes: u64,
}

/// Something younger may be just being made or loaded by another program.
const SETTLED: Duration = Duration::from_secs(600);

pub fn read(sdk: Option<&Path>, home: Option<&Path>) -> Vec<Rest> {
    let mut all = vec![];
    if let Some(sdk) = sdk { all.extend(emulators(sdk)); }
    all.extend(broken(sdk, home));
    if let Some(sdk) = sdk { all.extend(downloads(sdk)); }
    if let Some(home) = home { all.extend(lost(home)); }
    if let Some(sdk) = sdk { all.extend(empty(&sdk.join("system-images"))); }
    all
}

/// Deletes one, if it is still what it was. The bytes that are free again.
pub fn delete(sdk: Option<&Path>, home: Option<&Path>, what: &Left) -> Result<u64, String> {
    if !read(sdk, home).iter().any(|r| r.what == *what) { return Err("It is not there any more, or is in use by now. Nothing was deleted.".into()); }
    let sdk = || sdk.ok_or("there is no Android SDK");
    match what {
        Left::Emulator(name) => {
            let (sdk, dir) = (sdk()?, sdk()?.join(name));
            if used(&dir) { return Err("A program from it is running. Nothing was deleted.".into()); }
            hand_over(sdk, &dir)?;
            disk::remove(sdk, &dir, name)
        }
        Left::Broken => {
            let (all, _locks) = remains(sdk().ok(), home);
            let mut freed = 0;
            for dir in all { let n = size(&dir); fs::remove_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?; freed += n; }
            Ok(freed)
        }
        Left::Downloads => { let sdk = sdk()?; loads(sdk).iter().try_fold(0, |n, dir| Ok(n + disk::remove(sdk, dir, "downloads")?)) }
        Left::Device(name) => {
            let home = home.ok_or("there is no folder with virtual devices")?;
            let dir = home.join(format!("{name}.avd"));
            let freed = if is_real_dir(&dir) { disk::remove(home, &dir, &format!("{name}.avd"))? } else { 0 };
            match fs::remove_file(home.join(format!("{name}.ini"))) { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("{name}.ini: {e}")), _ => Ok(freed) }
        }
        Left::Folders(all) => {
            let images = sdk()?.join("system-images");
            for path in all {
                let dir = images.join(path);
                // Each only while there is nothing in it: this cannot delete a file.
                for inner in folders(&dir) { fs::remove_dir(dir.join(inner)).map_err(|e| format!("{path}: {e}"))?; }
                fs::remove_dir(&dir).map_err(|e| format!("{path}: {e}"))?;
                if let Some(up) = dir.parent().filter(|p| *p != images) { fs::remove_dir(up).ok(); }
            }
            Ok(0)
        }
    }
}

// ── a second emulator ──────────────────────────────────────────────────────

/// Google's tools put a new one beside the old one when they cannot tell what that is, or cannot replace it.
fn emulators(sdk: &Path) -> Vec<Rest> {
    let of = |dir: &Path| fs::read_to_string(dir.join("source.properties")).ok().filter(|raw| value(raw, "Pkg.Path").as_deref() == Some("emulator")).and_then(|raw| value(&raw, "Pkg.Revision"));
    let main = sdk.join("emulator");
    // The one that this app and Android Studio start.
    if !main.join("emulator").is_file() || !is_real_dir(&main) { return vec![]; }
    let Some(mine) = of(&main) else { return vec![] };
    folders(sdk).into_iter().filter(|n| n.strip_prefix("emulator-").is_some_and(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))).filter_map(|name| {
        let dir = sdk.join(&name);
        let its = of(&dir)?;
        let lone = dir.join(PACKAGE).is_file() && !main.join(PACKAGE).is_file();
        let more = match (lone, twins(&main, &dir)) {
            (true, true) => " Android Studio knows the emulator only by this copy, so the other one gets the file that says so first.",
            (true, false) => " Android Studio knows only this copy, so it may offer to install the emulator again.",
            _ => "",
        };
        Some(Rest { name: "Second Copy of the Emulator".into(), it: "the second copy of the emulator".into(), bytes: size(&dir),
            is: if its == mine { format!("In {name} · the same version as the one in use, {mine}") } else { format!("In {name} · version {its}; the one in use is {mine}") },
            sure: format!("This deletes the folder {name} in the Android SDK. The emulator in use stays, and so do the devices.{more}"), what: Left::Emulator(name) })
    }).collect()
}

/// By this Google's tools know what is in a folder.
const PACKAGE: &str = "package.xml";

/// Whether both are the same build.
fn twins(a: &Path, b: &Path) -> bool { let of = |d: &Path| fs::read(d.join("source.properties")).ok(); of(a).is_some() && of(a) == of(b) }

/// Gives the emulator in use the file that only its copy has, if that says the truth of it too.
fn hand_over(sdk: &Path, copy: &Path) -> Result<(), String> {
    let main = sdk.join("emulator");
    if main.join(PACKAGE).exists() || !twins(&main, copy) { return Ok(()); }
    let Ok(says) = fs::read(copy.join(PACKAGE)) else { return Ok(()) };
    write(&main, PACKAGE, &says).map_err(|e| format!("could not write {PACKAGE} for the emulator in use: {e}. Nothing was deleted."))
}

/// Whether a program in this folder runs. When that cannot be told, it does.
fn used(dir: &Path) -> bool {
    let real = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_owned());
    std::process::Command::new("/bin/ps").args(["-axo", "comm="]).output()
        .map_or(true, |o| !o.status.success() || String::from_utf8_lossy(&o.stdout).lines().any(|l| [dir, &real].iter().any(|d| Path::new(l.trim()).starts_with(d))))
}

// ── what broke off ─────────────────────────────────────────────────────────

/// The folders that this app did not finish with, and what keeps another copy of it from them.
fn remains(sdk: Option<&Path>, home: Option<&Path>) -> (Vec<PathBuf>, Vec<fs::File>) {
    let images = sdk.map(|s| s.join("system-images")).filter(|i| is_real_dir(i));
    let mut all: Vec<PathBuf> = sdk.into_iter().chain(images.as_deref()).chain(home).flat_map(disk::unfinished).collect();
    let unpacked = images.and_then(|i| store::unfinished(&i));
    let lock = unpacked.and_then(|(dir, lock)| { all.push(dir); lock });
    (all, lock.into_iter().collect())
}

fn broken(sdk: Option<&Path>, home: Option<&Path>) -> Option<Rest> {
    let (all, _locks) = remains(sdk, home);
    (!all.is_empty()).then(|| Rest { what: Left::Broken, name: "What Broke Off".into(), it: "what broke off".into(), bytes: all.iter().map(|d| size(d)).sum(),
        is: "Vangi was ended while it was unpacking or deleting this".into(),
        sure: "This deletes what is left of it. None of it can be used any more. A download that has stopped is kept.".into() })
}

fn loads(sdk: &Path) -> Vec<PathBuf> { [".temp", ".downloadIntermediates"].iter().map(|n| sdk.join(n)).filter(|d| is_real_dir(d) && fs::read_dir(d).is_ok_and(|mut l| l.next().is_some())).collect() }

fn downloads(sdk: &Path) -> Option<Rest> {
    let all = loads(sdk);
    // While anything in it changes, Android Studio is at it.
    if all.is_empty() || !all.iter().all(|d| settled(d)) { return None; }
    Some(Rest { what: Left::Downloads, name: "Unfinished Downloads".into(), it: "the unfinished downloads".into(), bytes: all.iter().map(|d| size(d)).sum(),
        is: "Of Android Studio or its tools".into(), sure: "This deletes what Android Studio had begun to load for its SDK. It loads that again when it needs it.".into() })
}

/// Whether nothing in it has changed for a while.
fn settled(p: &Path) -> bool {
    let Ok(m) = fs::symlink_metadata(p) else { return false };
    m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|e| e > SETTLED)) && (!m.is_dir() || fs::read_dir(p).is_ok_and(|l| l.flatten().all(|e| settled(&e.path()))))
}

// ── devices that are none ──────────────────────────────────────────────────

/// A device is a file and a folder, with what it is set to in that. The emulator does not see one that lacks any of this.
fn lost(home: &Path) -> Vec<Rest> {
    let known = virt::read(home);
    let ids: HashSet<&str> = known.iter().map(|v| v.id.as_str()).collect();
    let dirs: HashSet<PathBuf> = known.iter().filter_map(|v| fs::canonicalize(&v.dir).ok()).collect();
    let mut names: Vec<String> = folders(home).iter().filter_map(|n| n.strip_suffix(".avd")).map(str::to_owned).collect();
    names.extend(fs::read_dir(home).into_iter().flatten().flatten().filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".ini")?.to_owned())));
    names.sort();
    names.dedup();
    names.into_iter().filter(|n| !n.is_empty() && !n.starts_with('.') && !ids.contains(n.as_str())).filter_map(|n| {
        let (dir, ini) = (home.join(format!("{n}.avd")), home.join(format!("{n}.ini")));
        let says = fs::read_to_string(&ini).ok();
        // Not a device's file, or its folder is on a disk that may only be unplugged.
        if says.is_none() && ini.symlink_metadata().is_ok() { return None; }
        if let Some(says) = &says { let to = PathBuf::from(value(says, "path")?); if to != dir && to.parent() != Some(home) { return None; } }
        let has = is_real_dir(&dir);
        if !has && dir.symlink_metadata().is_ok() || has && (fs::canonicalize(&dir).is_ok_and(|d| dirs.contains(&d)) || disk::running(&dir)) { return None; }
        if !(has || says.is_some()) || !settled(if has { &dir } else { &ini }) { return None; }
        // Settings that are there and cannot be read here may still be a device's.
        let config = match fs::read_to_string(dir.join("config.ini")) { Ok(c) => Some(c), Err(e) if e.kind() == io::ErrorKind::NotFound => None, Err(_) => return None };
        let name = config.as_deref().and_then(|c| value(c, "avd.ini.displayname")).filter(|d| !d.is_empty()).unwrap_or_else(|| n.replace('_', " "));
        let is = if !has { "A device whose folder is gone" } else if config.is_none() { "The folder of a device, without what it is set to" } else { "The folder of a device that was removed" };
        let sure = if has { format!("This deletes what is left of {name}, with any apps and files still in there. It cannot be undone. No program can start it as it is.") } else { format!("This deletes the entry of {name}. There is nothing else of it.") };
        Some(Rest { what: Left::Device(n), it: format!("what was left of {name}"), name, is: is.into(), sure, bytes: if has { size(&dir) } else { 0 } })
    }).collect()
}

// ── empty folders ──────────────────────────────────────────────────────────

/// Google's tools leave them when a version is removed. One with a folder for a processor in it is in the list of versions.
fn empty(images: &Path) -> Option<Rest> {
    if !is_real_dir(images) { return None; }
    let bare = |d: &Path| fs::read_dir(d).is_ok_and(|mut l| l.next().is_none());
    let (mut all, mut names) = (vec![], vec![]);
    for platform in folders(images) {
        let dir = images.join(&platform);
        let (tags, entries) = (folders(&dir), fs::read_dir(&dir).map_or(1, |l| l.count()));
        let hollow: Vec<&String> = tags.iter().filter(|t| bare(&dir.join(t))).collect();
        if hollow.len() == entries { all.push(platform.clone()); } else if hollow.is_empty() { continue } else { all.extend(hollow.iter().map(|t| format!("{platform}/{t}"))); }
        let name = virt::version(&platform).0;
        if !names.contains(&name) { names.push(name); }
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    (!all.is_empty()).then(|| Rest { what: Left::Folders(all), name: "Empty Folders".into(), it: "the empty folders".into(), is: format!("For {}, with nothing in them", super::manager::list(&names)),
        sure: "This deletes only folders that have nothing in them. The versions can be downloaded at any time.".into(), bytes: 0 })
}

#[cfg(test)]
mod tests;
