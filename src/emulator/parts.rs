//! Apps in several files: `.apks` of Google's bundletool and of backup apps, `.xapk`, `.apkm`. Which of the parts belong
//! on a device, as an app store would choose them.

use std::io::Read;
use std::path::Path;

use super::archive::{Archive, Entry};
use super::wire::{In, Value};

/// What the choice depends on.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// The best first.
    pub abis: Vec<String>,
    pub sdk: u64,
    pub dpi: u64,
}

impl Device {
    /// The line for the device's shell whose answer `read` takes.
    pub const ASK: &str = "getprop ro.product.cpu.abilist; getprop ro.build.version.sdk; wm density";

    pub fn read(said: &str) -> Option<Device> {
        let mut l = said.lines().map(str::trim);
        let abis = l.next()?.split(',').filter(|a| !a.is_empty()).map(str::to_owned).collect();
        // `Physical density: 440`, and below it `Override density: 420` if someone has set one.
        Some(Device { abis, sdk: l.next()?.parse().ok()?, dpi: l.next_back()?.rsplit(' ').next()?.parse().ok()? })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parts<'a> {
    /// The app, for one installation.
    pub apks: Vec<&'a Entry>,
    /// Large files that come with some games: `main.VERSION.PACKAGE.obb`.
    pub data: Vec<&'a Entry>,
}

/// The endings such files have.
pub const KINDS: [&str; 3] = ["apks", "xapk", "apkm"];
pub fn is_kind(p: &Path) -> bool { p.extension().is_some_and(|e| KINDS.iter().any(|k| e.eq_ignore_ascii_case(k))) }

/// The file, if it holds an app in several files. An ordinary APK is not one, whatever its ending, and anything else is
/// Android's to judge.
pub fn open(p: &Path) -> Result<Option<Archive>, String> {
    match Archive::open(p) {
        Ok(Some(a)) => Ok(Some(a).filter(|a| a.find("AndroidManifest.xml").is_none())),
        Ok(None) if is_kind(p) => Err("it cannot be read. It is damaged, or an older .apkm, which only APKMirror’s own app opens".into()),
        Err(e) if is_kind(p) => Err(format!("could not read it: {e}")),
        _ => Ok(None),
    }
}

pub fn choose<'a>(a: &'a Archive, d: &Device) -> Result<Parts<'a>, String> {
    let all: Vec<&Entry> = a.entries.iter().filter(|e| e.name.ends_with(".apk")).collect();
    if all.is_empty() { return Err("there is no Android app in this file".into()); }
    let apks = match a.find("toc.pb") {
        Some(toc) => {
            let mut b = vec![];
            a.read(toc).and_then(|r| r.take(LIST).read_to_end(&mut b)).map_err(|e| format!("could not read it: {e}"))?;
            listed(&b, d)?.iter().map(|p| all.iter().find(|e| e.name == *p).copied().ok_or_else(|| format!("{p} is missing in it"))).collect::<Result<_, _>>()?
        }
        None => named(&all, d)?,
    };
    Ok(Parts { apks, data: a.entries.iter().filter(|e| data_name(e).is_some()).collect() })
}

const LIST: u64 = 16 << 20;

/// The package a data file is for, and its own name, both safe in a path.
pub fn data_name(e: &Entry) -> Option<(&str, &str)> {
    let name = e.name.rsplit('/').next()?;
    let (kind, rest) = name.strip_suffix(".obb")?.split_once('.')?;
    let (version, package) = rest.split_once('.')?;
    (matches!(kind, "main" | "patch") && version.bytes().all(|b| b.is_ascii_digit()) && crate::manage::data::is_package(package)).then_some((package, name))
}

fn processor() -> String { "this build is not for the emulator’s processor. It needs one with arm64-v8a".into() }

/// Of these densities the one whose pictures Android would use: it rather makes them smaller than larger.
fn sharpest(all: impl Iterator<Item = u64>, dpi: u64) -> Option<u64> {
    all.reduce(|a, b| {
        let (l, h) = (a.min(b), a.max(b));
        if dpi >= h { h } else if l >= dpi { l } else if (2 * l).saturating_sub(dpi) * h > dpi * dpi { l } else { h }
    })
}

const ABIS: [&str; 8] = ["armeabi", "armeabi-v7a", "arm64-v8a", "x86", "x86_64", "mips", "mips64", "riscv64"];
const DENSITIES: [(&str, u64); 7] = [("ldpi", 120), ("mdpi", 160), ("tvdpi", 213), ("hdpi", 240), ("xhdpi", 320), ("xxhdpi", 480), ("xxxhdpi", 640)];

// ── by their names ─────────────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
enum For { All, Abi(&'static str), Dpi(u64) }

/// `split_config.arm64_v8a.apk`, `config.xxhdpi.apk`, `split_camera.config.fr.apk`: the module and what the part is for.
fn told(name: &str) -> (&str, For) {
    let name = name.rsplit('/').next().unwrap_or(name).trim_end_matches(".apk");
    let name = name.strip_prefix("split_").unwrap_or(name);
    let Some((module, word)) = name.strip_prefix("config.").map(|w| ("", w)).or_else(|| name.rsplit_once(".config.")) else { return (name, For::All) };
    let abi = ABIS.iter().find(|a| a.replace('-', "_") == word).map(|a| For::Abi(a));
    // All languages are taken: they are small, and the device's may change.
    (module, abi.or_else(|| Some(For::Dpi(DENSITIES.iter().find(|x| x.0 == word)?.1))).unwrap_or(For::All))
}

fn named<'a>(all: &[&'a Entry], d: &Device) -> Result<Vec<&'a Entry>, String> {
    let told: Vec<_> = all.iter().map(|e| (*e, told(&e.name))).collect();
    let mut out = vec![];
    for (e, (module, what)) in &told {
        let beside = || told.iter().filter(|x| x.1.0 == *module).map(|x| x.1.1);
        let take = match what {
            For::All => true,
            For::Abi(a) => {
                let best = d.abis.iter().find(|a| beside().any(|w| matches!(w, For::Abi(b) if b == *a))).ok_or_else(processor)?;
                a == best
            }
            For::Dpi(n) => sharpest(beside().filter_map(|w| if let For::Dpi(n) = w { Some(n) } else { None }), d.dpi) == Some(*n),
        };
        if take { out.push(*e); }
    }
    Ok(out)
}

// ── by bundletool's list ───────────────────────────────────────────────────
// `toc.pb`, a `BuildApksResult`: https://github.com/google/bundletool/blob/master/src/main/proto/commands.proto

fn each(b: &[u8], field: u32) -> impl Iterator<Item = &[u8]> { In(b).filter_map(move |(f, v)| match v { Value::Bytes(b) if f == field => Some(b), _ => None }) }

/// Whether a part for `values` is the one to take, when there are others for the `alternatives`: `best` says which of
/// both. No values: it is for whatever the others are not for.
fn fits<T: PartialEq>(targeting: &[u8], read: impl Fn(&[u8]) -> T, best: impl Fn(&[T]) -> Option<T>) -> bool {
    let (values, others): (Vec<T>, Vec<T>) = (each(targeting, 1).map(&read).collect(), each(targeting, 2).map(&read).collect());
    if values.is_empty() { return best(&others).is_none(); }
    let all: Vec<T> = each(targeting, 1).chain(each(targeting, 2)).map(&read).collect();
    best(&all).is_some_and(|b| values.contains(&b))
}

fn sdk_fits(b: &[u8], d: &Device) -> bool {
    fits(b, |v| In::int(In::bytes(v, 1), 1), |all| all.iter().copied().filter(|m| *m <= d.sdk).max())
}
fn abi_fits(b: &[u8], d: &Device) -> bool {
    let abi = |v: &[u8]| (In::int(v, 1) as usize).checked_sub(1).and_then(|n| ABIS.get(n)).copied();
    fits(b, abi, |all| d.abis.iter().map(|a| Some(a.as_str())).find(|a| all.contains(a)))
}
fn dpi_fits(b: &[u8], d: &Device) -> bool {
    // The alias counts LDPI from 2, or the number itself is given.
    let dpi = |v: &[u8]| (In::int(v, 1) as usize).checked_sub(2).and_then(|n| DENSITIES.get(n)).map_or(In::int(v, 2), |x| x.1);
    b.is_empty() || fits(b, dpi, |all| sharpest(all.iter().copied(), d.dpi))
}
/// What pictures for games are packed with. The emulator takes these; `10` is ETC2, `9` ASTC, `1` ETC1.
fn texture_fits(b: &[u8]) -> bool { fits(b, |v| In::int(v, 1), |all| [9, 10, 1].into_iter().find(|n| all.contains(n))) }
/// Phones are grouped by model there. An emulator is none of them.
fn group_fits(b: &[u8]) -> bool { let mut v = each(b, 1).peekable(); v.peek().is_none() || v.any(|g| g == b"other") }

fn listed(toc: &[u8], d: &Device) -> Result<Vec<String>, String> {
    let (mut newer, mut processors) = (false, false);
    let mut found = vec![];
    // Of those that fit, a later one is the better one.
    for v in each(toc, 1) {
        let t = In::bytes(v, 1);
        if In::int(In::bytes(t, 6), 1) != 0 { continue; } // for phones with a part of Android that emulators lack
        if !sdk_fits(In::bytes(t, 1), d) { newer = true; continue; }
        if !abi_fits(In::bytes(t, 2), d) { processors = true; continue; }
        if !dpi_fits(In::bytes(t, 3), d) || !texture_fits(In::bytes(t, 5)) { continue; }
        let mut paths = vec![];
        for set in each(v, 2) {
            let module = In::bytes(set, 1);
            let when = In::bytes(module, 5);
            // Later ones are fetched from the Play Store. Those for some phones only are left out: the app does without.
            let now = match In::int(module, 6) { 0 => In::int(module, 2) == 0, n => n == 1 };
            if !now || !sdk_fits(In::bytes(when, 1), d) || [2, 3, 5].iter().any(|f| !In::bytes(when, *f).is_empty()) { continue; }
            let Some(some) = pick(set, d) else { processors = true; paths.clear(); break };
            paths.extend(some);
        }
        if !paths.is_empty() { found = paths; }
    }
    if found.is_empty() {
        return Err(if processors { processor() } else if newer { "it needs a newer Android than this device has".into() } else { "nothing in it is for this device".into() });
    }
    // Packs of pictures and sounds beside the modules.
    for set in each(toc, 3).filter(|s| In::int(In::bytes(s, 1), 4) == 1) { found.extend(pick(set, d).unwrap_or_default()); }
    Ok(found)
}

/// The parts of one module. `None`: it has some for other processors only.
fn pick(set: &[u8], d: &Device) -> Option<Vec<String>> {
    // As one app or as splits; not those for instant apps, system images and archives.
    let all = || each(set, 2).filter(|a| In(a).any(|(f, _)| matches!(f, 3 | 4 | 7))).map(|a| (In::bytes(a, 1), In::bytes(a, 2)));
    let mut native = all().map(|(t, _)| In::bytes(t, 1)).filter(|b| !b.is_empty()).peekable();
    if native.peek().is_some() && !native.any(|b| abi_fits(b, d)) { return None; }
    Some(all().filter(|(t, _)| abi_fits(In::bytes(t, 1), d) && dpi_fits(In::bytes(t, 4), d) && sdk_fits(In::bytes(t, 5), d)
        && texture_fits(In::bytes(t, 6)) && group_fits(In::bytes(t, 11))).map(|(_, p)| String::from_utf8_lossy(p).into_owned()).collect())
}

#[cfg(test)]
mod tests;
