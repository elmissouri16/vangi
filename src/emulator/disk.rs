//! What Google's emulator keeps on this Mac: the Android versions it can run (system images, in the SDK) and the
//! virtual devices, with their sizes; and deleting them. Nothing is ever deleted through a link, or outside the two
//! folders these are kept in.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::left::{self, Left, Rest};
use super::store::{self, Part};
use super::virt::{self, value};
use crate::ffi;

/// An Android version that is installed.
#[derive(Clone, Debug, PartialEq)]
pub struct Version {
    /// Where it is in `system-images`: `android-34/google_apis/arm64-v8a`.
    pub path: String,
    /// `Android 14`, and what is in it: `Google Play`.
    pub name: String,
    pub kind: String,
    /// `34`, or `35 ext 14`.
    pub api: String,
    /// The processor it is for, unless that is this Mac's.
    pub foreign: Option<String>,
    /// All that a device needs is there. Else a download or a deletion broke off.
    pub whole: bool,
    /// Google counts the images of a version. `None` when nothing says.
    pub revision: Option<String>,
    pub bytes: u64,
}

/// A virtual device, as far as its place on the disk goes.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
    /// The versions it starts from, as `Version::path`. Nearly always one.
    pub needs: Vec<String>,
    pub android: String,
    pub running: bool,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Held { pub sdk: Option<PathBuf>, /** Google's programs that are not on this Mac, as `Offer::path`. */ pub lacks: Vec<String>, /** The one in use. */ pub apksim: Option<store::own::Here>, pub versions: Vec<Version>, pub devices: Vec<Device>, pub parts: Vec<Part>, pub left: Vec<Rest> }

/// What to delete. A version that devices need goes only with them: those the user was told of.
#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Device(String),
    /// All that a device has stored. It stays, as new.
    Data(String),
    Version { path: String, with: Vec<String> },
    /// Something that nothing uses.
    Left(Left),
}

/// Without the slash that a path may end in: with one the system says what a link leads to, and would rename that.
pub(super) fn is_real_dir(p: &Path) -> bool { fs::symlink_metadata(p.components().as_path()).is_ok_and(|m| m.is_dir()) }

/// The folders of a folder by name, no links and nothing hidden.
pub(super) fn folders(dir: &Path) -> Vec<String> {
    let mut all: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().into_string().ok()).filter(|n| !n.starts_with('.')).collect();
    all.sort();
    all
}

/// What it takes of the disk, which can be far less than its length: an image is mostly holes. Links count as themselves.
pub(super) fn size(p: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt;
    let Ok(m) = fs::symlink_metadata(p) else { return 0 };
    let own = m.blocks() * 512;
    if !m.is_dir() { return own; }
    own + fs::read_dir(p).map_or(0, |l| l.flatten().map(|e| size(&e.path())).sum::<u64>())
}

/// What Google's word for it means.
pub(super) fn kind(tag: &str) -> String {
    let (tag, pages) = tag.strip_suffix("_ps16k").map_or((tag, ""), |t| (t, ", 16 KB pages"));
    let says = match tag {
        "default" => "Plain",
        "google_apis" => "Google APIs",
        "google_apis_playstore" => "Google Play",
        "aosp_atd" => "For tests",
        "google_atd" => "For tests, Google APIs",
        t if t.starts_with("android-wear") => "Watch",
        t if t.starts_with("android-tv") || t.starts_with("google-tv") => "TV",
        t if t.starts_with("android-automotive") => "Car",
        t if t.starts_with("android-desktop") => "Desktop",
        t => t,
    };
    format!("{says}{pages}")
}

pub fn read(sdk: Option<&Path>, home: Option<&Path>) -> Held {
    let versions = sdk.map(|s| versions(&s.join("system-images"))).unwrap_or_default();
    let devices = home.map(|h| devices(h, sdk)).unwrap_or_default();
    let parts = sdk.map(|s| store::parts(&s.join("system-images"))).unwrap_or_default();
    Held { sdk: sdk.map(Path::to_owned), lacks: vec![], apksim: None, versions, devices, parts, left: left::read(sdk, home) }
}

fn versions(images: &Path) -> Vec<Version> {
    let mut all = vec![];
    for platform in folders(images) {
        for tag in folders(&images.join(&platform)) {
            for abi in folders(&images.join(&platform).join(&tag)) {
                let dir = images.join(&platform).join(&tag).join(&abi);
                let (name, api) = virt::version(&platform);
                all.push(Version { whole: dir.join("system.img").is_file(), bytes: size(&dir), revision: store::revision(&dir), name, api, kind: kind(&tag),
                    foreign: (abi != if cfg!(target_arch = "aarch64") { "arm64-v8a" } else { "x86_64" }).then(|| abi.clone()), path: format!("{platform}/{tag}/{abi}") });
            }
        }
    }
    // The newest first. The numbers in it count as numbers.
    let number = |v: &Version| v.api.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect::<Vec<u32>>();
    all.sort_by(|a, b| number(b).cmp(&number(a)).then_with(|| a.path.cmp(&b.path)));
    all
}

/// The versions that a device's `config.ini` names, as `Version::path`.
pub(super) fn needs(config: &str, sdk: Option<&Path>) -> Vec<String> {
    config.lines().filter_map(|l| l.split_once('=')).filter(|(k, _)| k.trim().starts_with("image.sysdir.")).filter_map(|(_, dir)| {
        // From the SDK on; some tools write all of it, and may get there by a link.
        let dir = Path::new(dir.trim());
        let real = |p: &Path| fs::canonicalize(p).ok();
        let other = || real(Some(dir).filter(|d| d.is_absolute())?)?.strip_prefix(real(sdk?)?).ok().map(Path::to_owned);
        let dir = sdk.and_then(|s| dir.strip_prefix(s).ok()).map(Path::to_owned).or_else(other).unwrap_or_else(|| dir.to_owned());
        let dir = dir.strip_prefix("system-images").ok()?;
        let parts: Vec<&str> = dir.iter().filter_map(|p| p.to_str()).collect();
        (parts.len() == 3).then(|| parts.join("/"))
    }).collect()
}

fn devices(home: &Path, sdk: Option<&Path>) -> Vec<Device> {
    virt::read(home).into_iter().map(|v| {
        let config = fs::read_to_string(v.dir.join("config.ini")).unwrap_or_default();
        let needs = needs(&config, sdk);
        let platform = needs.first().and_then(|n| n.split('/').next()).map(str::to_owned).or_else(|| value(&config, "target"));
        Device { android: platform.map(|p| virt::version(&p).0).unwrap_or_else(|| "Android".into()), running: running(&v.dir), bytes: size(&v.dir), needs, id: v.id, name: v.name, dir: v.dir }
    }).collect()
}

/// Whether an emulator has it open, also one that does not announce itself. The file with its process stays after a
/// crash, and the number may be another program's by then.
pub(super) fn running(dir: &Path) -> bool {
    let pid = fs::read_to_string(dir.join("hardware-qemu.ini.lock")).ok().and_then(|p| p.trim_matches(|c: char| !c.is_ascii_digit()).parse::<u32>().ok());
    pid.is_some_and(|p| ffi::alive(p) && std::process::Command::new("/bin/ps").args(["-o", "comm=", "-p", &p.to_string()]).output()
        .map_or(true, |o| { let o = String::from_utf8_lossy(&o.stdout); let name = o.trim().rsplit('/').next().unwrap_or(""); name.starts_with("qemu-system") || name.starts_with("emulator") }))
}

// ── deleting ───────────────────────────────────────────────────────────────

/// What is being deleted is first renamed to this, with the process that does it: half of it never looks like a whole.
const GOING: &str = ".vangi-deleting-";

/// Deletes it and gives the bytes that are free again. `open`: the folders of the devices known to run.
pub fn delete(sdk: Option<&Path>, home: Option<&Path>, what: &What, open: &[PathBuf]) -> Result<u64, String> {
    if let What::Left(what) = what { return left::delete(sdk, home, what); }
    let home = home.ok_or("there is no folder with virtual devices")?;
    let all = devices(home, sdk);
    match what {
        What::Left(_) => unreachable!("done above"),
        What::Device(id) => {
            let d = all.iter().find(|d| d.id == *id).ok_or("It is no longer there.")?;
            may_go(home, &all, d, open)?;
            device(home, d)
        }
        What::Data(id) => {
            let d = all.iter().find(|d| d.id == *id).ok_or("It is no longer there.")?;
            may_go(home, &all, d, open)?;
            data(home, d)
        }
        What::Version { path, with } => {
            let images = sdk.ok_or("there is no Android SDK")?.join("system-images");
            let dir = version_dir(&images, path)?;
            let users: Vec<&Device> = all.iter().filter(|d| d.needs.contains(path)).collect();
            if let Some(d) = users.iter().find(|d| !with.contains(&d.id)) { return Err(format!("{} needs it too by now. Nothing was deleted.", d.name)); }
            // All of them can go, or none does.
            for d in &users { may_go(home, &all, d, open)?; }
            let mut freed = 0;
            for d in users { freed += device(home, d)?; }
            freed += remove(&images, &dir, &path.replace('/', "-"))?;
            // Only when that was the last one in them: a folder with anything in it stays.
            for up in dir.ancestors().skip(1).take(2) { if fs::remove_dir(up).is_err() { break; } }
            Ok(freed)
        }
    }
}

/// The folder of a version, if each part of the way is a folder spelled exactly so and no link.
fn version_dir(images: &Path, path: &str) -> Result<PathBuf, String> {
    let parts: Vec<&str> = path.split('/').collect();
    if parts.len() != 3 { return Err(format!("not an Android version: {path}")); }
    if !is_real_dir(images) { return Err("The SDK’s folder for Android versions is a link. It is left alone.".into()); }
    let mut dir = images.to_owned();
    for p in parts {
        // Hidden ones and `..` are never among them.
        if !folders(&dir).iter().any(|n| n == p) { return Err("It is no longer there.".into()); }
        dir.push(p);
    }
    Ok(dir)
}

/// Whether a device can be deleted.
fn may_go(home: &Path, all: &[Device], d: &Device, open: &[PathBuf]) -> Result<(), String> {
    if d.running || open.contains(&d.dir) { return Err(format!("{} is running. Quit it first.", d.name)); }
    let real = |p: Option<&Path>| p.and_then(|p| fs::canonicalize(p).ok());
    let inside = real(d.dir.parent()).is_some_and(|p| Some(p) == real(Some(home)));
    if !inside || !is_real_dir(&d.dir) || d.dir.extension().is_none_or(|e| e != "avd") { return Err(format!("{} is not kept with the other devices: {}. It is left alone.", d.name, d.dir.display())); }
    if all.iter().any(|o| o.id != d.id && (o.dir == d.dir || real(Some(&o.dir)) == real(Some(&d.dir)))) { return Err(format!("{} shares its folder with another device. It is left alone.", d.name)); }
    Ok(())
}

fn device(home: &Path, d: &Device) -> Result<u64, String> {
    let ini = home.join(format!("{}.ini", d.id));
    let name = d.dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let freed = remove(home, &d.dir, &name)?;
    match fs::remove_file(&ini) { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("{}: {e}", ini.display())), _ => Ok(freed) }
}

/// What the emulator keeps in a device's folder: the disks (and what was written since, in `.qcow2`), the state it goes
/// on from, and notes of its own. What it is set to is none of this.
const DISKS: [&str; 4] = ["userdata-qemu.img", "cache.img", "encryptionkey.img", "sdcard.img.qcow2"];
const NOTES: [&str; 8] = ["snapshots", "data", "modem_simulator", "bootcompleted.ini", "hardware-qemu.ini", "initrd", "read-snapshot.txt", "version_num.cache"];

/// Empties a device: all of that goes at once, by way of a folder beside it.
fn data(home: &Path, d: &Device) -> Result<u64, String> {
    sweep(home);
    let going = home.join(format!("{GOING}{}-{}-data", std::process::id(), d.id));
    let failed = |e: io::Error| format!("could not erase it: {e}");
    fs::create_dir(&going).map_err(failed)?;
    let of = |n: &str| NOTES.contains(&n) || DISKS.iter().any(|f| n.strip_prefix(f).is_some_and(|r| r.is_empty() || r == ".qcow2"));
    for e in fs::read_dir(&d.dir).map_err(failed)?.flatten() {
        if e.file_name().to_str().is_some_and(of) { fs::rename(e.path(), going.join(e.file_name())).map_err(failed)?; }
    }
    let bytes = size(&going);
    fs::remove_dir_all(&going).map_err(|e| format!("could not erase all of it: {e}. What is left is in {}.", going.display()))?;
    Ok(bytes)
}

/// Deletes a folder by way of another name in `under`, which is on the same disk.
pub(super) fn remove(under: &Path, dir: &Path, name: &str) -> Result<u64, String> {
    sweep(under);
    let (bytes, going) = (size(dir), under.join(format!("{GOING}{}-{name}", std::process::id())));
    fs::rename(dir, &going).map_err(|e| format!("could not delete it: {e}"))?;
    fs::remove_dir_all(&going).map_err(|e| format!("could not delete all of it: {e}. What is left is in {}.", going.display()))?;
    Ok(bytes)
}

/// Moves a version that was got to its place, over the one that is there. A device sees the old one or the new one.
pub(super) fn place(images: &Path, new: &Path, path: &str) -> Result<(), String> {
    let to = images.join(path);
    let failed = |e: io::Error| format!("could not put it in place: {e}");
    if let Some(up) = to.parent() { fs::create_dir_all(up).map_err(failed)?; }
    if fs::symlink_metadata(&to).is_err() { return fs::rename(new, &to).map_err(failed); }
    if !is_real_dir(&to) { return Err(format!("{} is a link. It is left alone.", to.display())); }
    sweep(images);
    let old = images.join(format!("{GOING}{}-{}", std::process::id(), path.replace('/', "-")));
    fs::rename(&to, &old).map_err(failed)?;
    if let Err(e) = fs::rename(new, &to) { fs::rename(&old, &to).ok(); return Err(failed(e)); }
    fs::remove_dir_all(&old).map_err(|e| format!("The new one is in place, but the old one could not be deleted: {e}. What is left is in {}.", old.display()))
}

/// Whether a running device starts from this version, or at all from this emulator: its name.
pub(super) fn busy(sdk: &Path, home: Option<&Path>, path: &str, open: &[PathBuf]) -> Option<String> {
    devices(home?, Some(sdk)).into_iter().find(|d| (path == store::EMULATOR || d.needs.iter().any(|n| n == path)) && (d.running || open.contains(&d.dir))).map(|d| d.name)
}

/// What an earlier run of this app was deleting when it ended.
pub(super) fn unfinished(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir).into_iter().flatten().flatten().filter(|e| {
        let name = e.file_name().into_string().unwrap_or_default();
        let pid = name.strip_prefix(GOING).and_then(|n| n.split('-').next()?.parse::<u32>().ok());
        pid.is_some_and(|p| p != std::process::id() && !ffi::alive(p)) && is_real_dir(&e.path())
    }).map(|e| e.path()).collect()
}

fn sweep(dir: &Path) { for d in unfinished(dir) { fs::remove_dir_all(d).ok(); } }

#[cfg(test)]
mod tests;
