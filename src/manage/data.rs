//! What apksim keeps for an app: its data slots under `<state>/cache/data/PACKAGE/`, and the facts in the
//! manifest it unpacked. The rules for erasing are those of apksim's `scripts/ctl.py`.

use std::fs::{self, File, OpenOptions};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::ffi;

/// Closing any handle on a file gives up all of this process's locks on it, so looking at the locks waits
/// while an erase holds one.
static LOCKS: Mutex<()> = Mutex::new(());

/// One place an app's data is kept. `default` first; a second simulator of the same app takes `instance-1`.
#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub name: String,
    /// With what the slot keeps of the device beside it.
    pub bytes: u64,
    /// The process that has it open now.
    pub user: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts { pub version: String, pub sdk: String, pub apk: String, pub apk_bytes: Option<u64> }

pub fn folder(state: &Path) -> PathBuf { state.join("cache/data") }

fn is_link(p: &Path) -> bool { fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink()) }
fn is_real_dir(p: &Path) -> bool { fs::symlink_metadata(p).is_ok_and(|m| m.is_dir()) }

/// `[A-Za-z][A-Za-z0-9_]*` twice or more, with dots between: never a path.
pub fn is_package(p: &str) -> bool {
    p.contains('.') && p.split('.').all(|w| w.starts_with(|c: char| c.is_ascii_alphabetic()) && w.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'))
}

/// An entry of `dir` spelled exactly so, and a folder of its own rather than a link. Reading the names matters: most
/// Mac volumes would also open one that differs in case.
fn has_dir(dir: &Path, name: &str) -> bool {
    fs::read_dir(dir).is_ok_and(|l| l.flatten().any(|e| e.file_name() == *name && e.file_type().is_ok_and(|t| t.is_dir())))
}

/// The package's folder, if it is one apksim made and may be touched.
fn package_dir(state: &Path, pkg: &str) -> Result<PathBuf, String> {
    let data = folder(state);
    if !is_package(pkg) { return Err(format!("not a package name: {pkg}")); }
    if is_link(&state.join("cache")) || is_link(&data) { return Err("apksim's data folder is a link; leaving it alone".into()); }
    if !has_dir(&data, pkg) { return Err(format!("nothing is stored for {pkg}")); }
    Ok(data.join(pkg))
}

/// Links are counted as themselves, never followed.
fn size(p: &Path) -> u64 {
    let Ok(m) = fs::symlink_metadata(p) else { return 0 };
    if !m.is_dir() { return m.len(); }
    fs::read_dir(p).map_or(0, |l| l.flatten().map(|e| size(&e.path())).sum())
}

fn beside(slot: &Path) -> PathBuf {
    let mut name = slot.file_name().unwrap_or_default().to_owned();
    name.push(".device");
    slot.with_file_name(name)
}

/// The app's slots; none when it has stored nothing.
pub fn slots(state: &Path, pkg: &str) -> Vec<Slot> {
    let Ok(dir) = package_dir(state, pkg) else { return vec![] };
    let _one = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    let mut found: Vec<Slot> = fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| {
        let (name, path) = (e.file_name().into_string().ok()?, e.path());
        if name.ends_with(".device") || !is_real_dir(&path) { return None; }
        let user = File::open(path.join(".lock")).ok().and_then(|f| ffi::lock_holder(&f));
        Some(Slot { bytes: size(&path) + size(&beside(&path)), user, name })
    }).collect();
    // `default` is before `instance-1`; ten comes after two.
    found.sort_by_key(|s| (s.name.len(), s.name.clone()));
    found.sort_by_key(|s| s.name != "default");
    found
}

/// Deletes one slot of one app, with the /sdcard and Settings kept beside it. Refused while a simulator has it open,
/// and through any link. Holds the slot's lock meanwhile, so a simulator starting now takes another slot.
pub fn erase(state: &Path, pkg: &str, slot: &str) -> Result<(), String> {
    let dir = package_dir(state, pkg)?;
    if slot.ends_with(".device") || slot.contains(['/', '\\']) || !has_dir(&dir, slot) { return Err(format!("no data in {slot}")); }
    let path = dir.join(slot);
    let (lock, device) = (path.join(".lock"), beside(&path));
    if is_link(&lock) || is_link(&device) { return Err("refusing to erase through a link".into()); }
    let _one = LOCKS.lock().unwrap_or_else(|e| e.into_inner());
    let held = OpenOptions::new().create(true).append(true).open(&lock).map_err(|e| format!("could not check that {slot} is free: {e}"))?;
    if !ffi::lock(&held) { return Err(format!("{slot} is in use by a running simulator; quit it first")); }
    let gone = |p: &Path| match fs::remove_dir_all(p) { Err(e) if e.kind() != io::ErrorKind::NotFound => Err(format!("could not erase all of it: {e}")), _ => Ok(()) };
    gone(&device)?;
    gone(&path)?;
    fs::remove_dir(&dir).ok(); // only when that was the last slot: a folder with anything in it stays
    Ok(())
}

/// What the APK's manifest says. apksim unpacks each APK it runs to `<cache>/NAME-<16 hex digits>/`, and holds a
/// lock there while it runs it. Of several builds of one name, the running one counts; if that is unclear, none.
pub fn facts(state: &Path, apk: &Path, pkg: &str, pid: u32) -> Facts {
    let mut facts = Facts { apk: apk.to_string_lossy().into_owned(), apk_bytes: fs::metadata(apk).ok().map(|m| m.len()), ..Facts::default() };
    let Some(prefix) = apk.file_name().and_then(|n| n.to_str()).map(|n| format!("{n}-")) else { return facts };
    let builds: Vec<(PathBuf, Option<u32>)> = fs::read_dir(state.join("cache")).into_iter().flatten().flatten().filter_map(|e| {
        let name = e.file_name().into_string().ok()?;
        let key = name.strip_prefix(&prefix)?;
        if key.len() != 16 || !key.bytes().all(|b| b.is_ascii_hexdigit()) { return None; }
        let user = File::open(e.path().join("in-use.lock")).ok().and_then(|f| ffi::lock_holder(&f));
        Some((e.path(), user))
    }).collect();
    let mut used = builds.iter().filter(|b| b.1.is_some());
    let build = builds.iter().find(|b| b.1 == Some(pid)).or_else(|| used.next().filter(|_| used.next().is_none()));
    let Some(raw) = build.and_then(|b| fs::read_to_string(b.0.join("AndroidManifest.xml")).ok()) else { return facts };
    if attr(&raw, "package") == Some(pkg) { (facts.version, facts.sdk) = manifest(&raw); }
    facts
}

/// The first value of an attribute in apksim's own plain XML.
fn attr<'a>(xml: &'a str, name: &str) -> Option<&'a str> { xml.split_once(&format!(" {name}=\""))?.1.split('"').next() }

fn manifest(xml: &str) -> (String, String) {
    let both = |a: Option<&str>, b: Option<&str>, with: fn(&str, &str) -> String| match (a, b) {
        (Some(a), Some(b)) => with(a, b),
        (a, b) => a.or(b).unwrap_or_default().to_owned(),
    };
    (both(attr(xml, "android:versionName"), attr(xml, "android:versionCode"), |n, c| format!("{n} ({c})")),
        both(attr(xml, "android:minSdkVersion").map(|m| format!("from API {m}")).as_deref(),
            attr(xml, "android:targetSdkVersion").map(|t| format!("made for API {t}")).as_deref(), |m, t| format!("{t}, {m}")))
}

/// `31.3 MB`, as Finder counts.
pub fn human(bytes: u64) -> String {
    match bytes {
        0..1_000 => format!("{bytes} bytes"),
        1_000..1_000_000 => format!("{} KB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}
