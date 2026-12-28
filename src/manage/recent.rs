//! The APKs launched lately, in a small file of this app's own.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::{fs, io};

/// How many are kept.
pub const KEEP: usize = 6;

#[derive(Clone, Debug, PartialEq)]
pub struct Recent { pub path: PathBuf, pub missing: bool }

pub enum Change { Add(PathBuf), Remove(PathBuf) }

/// `~/Library/Application Support/apksim-ui`. Only the real window asks: tests give a folder of their own, or none.
pub fn folder() -> Option<PathBuf> { Some(PathBuf::from(std::env::var_os("HOME")?).join("Library/Application Support/apksim-ui")) }

pub fn apply(list: &mut Vec<PathBuf>, change: &Change) {
    let (Change::Add(p) | Change::Remove(p)) = change;
    list.retain(|q| q != p);
    if let Change::Add(p) = change { list.insert(0, p.clone()); }
    list.truncate(KEEP);
}

/// Newest first. A file that is not there, or not ours to understand, is an empty list.
pub fn read(folder: &Path) -> Vec<PathBuf> {
    let list: Vec<String> = fs::read(folder.join("recent.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    list.into_iter().map(PathBuf::from).take(KEEP).collect()
}

/// Makes one change to the list on disk as it is now, so that two windows do not undo each other, and gives the result.
pub fn save(folder: &Path, change: &Change) -> io::Result<Vec<PathBuf>> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let mut list = read(folder);
    apply(&mut list, change);
    let names: Vec<&str> = list.iter().filter_map(|p| p.to_str()).collect();
    write(folder, "recent.json", &serde_json::to_vec(&names)?).map(|()| list)
}

/// Writes a file beside where it goes and renames it: whole, or not at all.
pub fn write(folder: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    fs::create_dir_all(folder)?;
    let new = folder.join(format!("{name}.{}", std::process::id()));
    let written = fs::write(&new, bytes).and_then(|()| fs::rename(&new, folder.join(name)));
    if written.is_err() { fs::remove_file(&new).ok(); }
    written
}

pub fn look(list: Vec<PathBuf>) -> Vec<Recent> { list.into_iter().map(|path| Recent { missing: !path.is_file(), path }).collect() }
