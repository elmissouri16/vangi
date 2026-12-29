//! Getting apksim itself, which this app is of little use without. The app names one release, by its hash. It is loaded
//! from apksim's own page into a folder of this app, one for each release, and used from there. An installed
//! apksim is neither used nor touched: it may be another release than this app was tried with.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};

use super::super::disk::{self, folders};
use super::super::virt::value;
use super::{Ended, Offer, Step, by_turn, made_up_tool, numbers, unpacked};
use crate::ctl::runnable;

/// As `Offer::path`.
pub const APKSIM: &str = "apksim";

static PINNED: LazyLock<Offer> = LazyLock::new(|| read(include_str!("../../../packaging/apksim.txt")).expect("packaging/apksim.txt names a release"));

/// The release this app was made for.
pub fn offer() -> &'static Offer { &PINNED }

fn read(pin: &str) -> Option<Offer> {
    let hash = value(pin, "SHA256").filter(|h| h.len() == 64)?;
    Some(Offer { revision: value(pin, "RELEASE")?, bytes: value(pin, "BYTES")?.parse().ok()?, url: value(pin, "URL")?, hash, licence: String::new(), ..made_up_tool(APKSIM, 0) })
}

/// Where the releases are kept that this app has got.
pub fn dir() -> Option<PathBuf> { Some(crate::manage::recent::folder()?.join("apksim")) }

/// How new the apksim in this folder is. A build of one's own does not say.
pub fn release(root: &Path) -> Option<String> { fs::read_to_string(root.join("work/release")).ok().map(|r| r.trim().to_owned()).filter(|r| !r.is_empty()) }

pub fn whole(root: &Path, revision: &str) -> bool { runnable(&root.join("apksim")) && release(root).as_deref() == Some(revision) }

/// The program of this release, if it is here.
pub fn have(dir: &Path, revision: &str) -> Option<PathBuf> { Some(dir.join(revision)).filter(|root| whole(root, revision)).map(|root| root.join("apksim")) }

/// Gets it. It is never run, nor unpacked, unless it is the very file that this app names.
pub fn get(dir: &Path, o: &Offer, stop: &AtomicBool, step: &dyn Fn(Step)) -> Result<(), Ended> {
    by_turn(dir, o, stop, step, |file, new, lock| {
        // Another copy of this app may have got it meanwhile.
        if !whole(&dir.join(&o.revision), &o.revision) {
            unpacked(dir, file, new, o, o.bytes * 2, lock, stop, step)?;
            let made = match &folders(new)[..] { [one] => new.join(one), _ => new.to_owned() };
            if !whole(&made, &o.revision) { return Err(Some(format!("What arrived holds no apksim {}.", o.revision))); }
            if stop.load(Ordering::Relaxed) { return Err(None); }
            disk::place(dir, &made, &o.revision).map_err(Some)?;
        }
        fs::remove_file(file).ok();
        Ok(())
    })
}

/// Deletes the releases here that are older than the one in use, once nothing runs from them.
pub fn tidy(dir: &Path, used: &Path) {
    let Some(now) = used.canonicalize().ok().and_then(|p| release(p.parent()?)) else { return };
    let old: Vec<String> = folders(dir).into_iter().filter(|v| numbers(v) < numbers(&now)).collect();
    if old.is_empty() { return; }
    // Without the list nobody knows, so all stay.
    let Some(runs) = Command::new("/bin/ps").args(["-axww", "-o", "args="]).output().ok().filter(|o| o.status.success()) else { return };
    let runs = String::from_utf8_lossy(&runs.stdout);
    for v in old {
        let at = dir.join(&v);
        let named = [Some(at.clone()), at.canonicalize().ok()].into_iter().flatten().any(|p| runs.contains(&format!("{}/", p.display())));
        if !named { disk::remove(dir, &at, &v).ok(); }
    }
}

/// The apksim in use, for the list of what is on this Mac.
#[derive(Clone, Debug, PartialEq)]
pub struct Here { pub release: String, pub from: &'static str, /** Only of one that this app has got. */ pub bytes: u64 }

pub fn here(dir: Option<&Path>, program: &Path) -> Option<Here> {
    let program = program.canonicalize().ok()?;
    let root = program.parent()?;
    let ours = dir.and_then(|d| d.canonicalize().ok()).is_some_and(|d| root.starts_with(d));
    let inside = std::env::current_exe().ok().and_then(|e| e.parent()?.parent()?.canonicalize().ok()).is_some_and(|a| root.starts_with(a.join("Resources")));
    let from = if ours { "Loaded by this app" } else if inside { "Came with this app" } else { "Set by APKSIM_BIN_PATH" };
    Some(Here { release: release(root).unwrap_or_default(), from, bytes: if ours { size(root) } else { 0 } })
}

/// It never changes, and has close to a thousand files.
fn size(root: &Path) -> u64 {
    static KNOWN: std::sync::Mutex<Option<(PathBuf, u64)>> = std::sync::Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    if known.as_ref().is_none_or(|k| k.0 != root) { *known = Some((root.to_owned(), disk::size(root))); }
    known.as_ref().map_or(0, |k| k.1)
}

#[cfg(test)]
mod tests;
