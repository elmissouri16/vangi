//! Getting Android versions from Google, without its `sdkmanager`: that needs Java, tells nothing of how far it is, and
//! writes out the gigabytes of zeros that images are full of. Here `curl` loads and `tar` unpacks with holes. What it
//! leaves in the SDK is what Google's tools leave there, so Android Studio sees the same versions.
//!
//! Everything on the way is in one hidden folder beside the versions. A version is moved to its place when all of it is
//! there, so half of one never looks installed; what has arrived of a broken download stays, and the next try goes on.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use super::disk::{self, folders, is_real_dir};
use super::virt::{self, value};
pub use own::APKSIM;

pub mod own;

/// Where Google's tools look too.
pub const GOOGLE: &str = "https://dl.google.com/android/repository/";
/// Each kind has a list of its own.
const LISTS: [&str; 5] = ["google_apis_playstore", "google_apis", "android", "google_atd", "aosp_atd"];
/// The list with Google's programs, kept under this name.
const TOOLS: &str = "tools";

/// Google's programs, by their folder in the SDK. As `Offer::path` they are told from versions by having no `/`.
pub const EMULATOR: &str = "emulator";
pub const ADB: &str = "platform-tools";
/// The library that apps draw with which use OpenGL ES themselves, as Flutter's do. apksim gets it, and keeps it for itself.
pub const GRAPHICS: &str = "graphics";
const ANGLE: &str = include_str!("angle.txt");
/// The lists change every few weeks.
const FRESH: Duration = Duration::from_secs(24 * 3600);
/// In `system-images`. Hidden, so it is not taken for a version.
const WAY: &str = ".vangi-get";
const ABI: &str = if cfg!(target_arch = "aarch64") { "arm64-v8a" } else { "x86_64" };

/// A version that Google has, or a program.
#[derive(Clone, Debug, PartialEq)]
pub struct Offer {
    /// As `Version::path`: where it goes.
    pub path: String,
    pub name: String,
    pub kind: String,
    pub api: String,
    /// Not what most are after: a beta, 16 KB pages, or the same Android with newer extensions.
    pub special: bool,
    pub revision: String,
    /// What is loaded.
    pub bytes: u64,
    /// The emulator it needs, when the one on this Mac is older.
    pub lacks: Option<String>,
    /// The id of its licence.
    pub licence: String,
    /// SHA-1 where Google names it, and SHA-256 for apksim.
    hash: String,
    url: String,
    /// What `package.xml` says of it, in the words of the list.
    about: String,
}

impl Offer {
    pub fn tool(&self) -> bool { is_tool(&self.path) }
    /// `Android 14 (Plain)`.
    pub fn title(&self) -> String { if self.kind.is_empty() { self.name.clone() } else { format!("{} ({})", self.name, self.kind) } }
}

pub fn is_tool(path: &str) -> bool { !path.contains('/') }

fn tool_name(path: &str) -> &'static str { match path { EMULATOR => "Google’s Android Emulator", ADB => "Google’s adb", APKSIM => "apksim", _ => "Google’s graphics library" } }

/// Which of the programs that virtual devices need are not on this Mac.
pub fn missing(sdk: Option<&Path>) -> Vec<String> {
    let emulator = sdk.is_some_and(|s| s.join("emulator/emulator").is_file());
    [(EMULATOR, emulator), (ADB, crate::manage::adb::here())].into_iter().filter(|t| !t.1).map(|t| t.0.to_owned()).collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Licence { pub id: String, pub text: String }

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shop {
    /// The newest first.
    pub offers: Vec<Offer>,
    /// The programs.
    pub tools: Vec<Offer>,
    /// Those not agreed to on this Mac yet.
    pub licences: Vec<Licence>,
}

/// How far it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step { Waiting, Loading { have: u64, rate: u64 }, Checking, Unpacking }

/// A download that broke off.
#[derive(Clone, Debug, PartialEq)]
pub struct Part { pub path: String, pub name: String, pub kind: String, pub api: String, pub have: u64, pub all: u64 }

/// Why there is no version now. `None`: it was stopped.
pub type Ended = Option<String>;

fn says(what: &str) -> impl Fn(std::io::Error) -> Ended + '_ {
    move |e| Some(if e.kind() == std::io::ErrorKind::StorageFull { "The disk is full. What has arrived is kept.".into() } else { format!("{what}: {e}") })
}

// ── what there is ──────────────────────────────────────────────────────────

/// What Google has for this Mac. The lists are kept in `cache`, and asked for again when they are a day old.
pub fn shop(sdk: &Path, cache: &Path, base: &str) -> Result<Shop, String> {
    let emulator = fs::read_to_string(sdk.join("emulator/source.properties")).ok().and_then(|p| value(&p, "Pkg.Revision")).unwrap_or_default();
    let known = |dir: &Path| -> Result<Shop, String> {
        let raw = lists().map(|l| fs::read_to_string(dir.join(format!("{l}.xml"))).map_err(|e| format!("{l}: {e}"))).collect::<Result<Vec<_>, _>>()?;
        read(raw.iter().zip(lists()).map(|(r, l)| (l, r.as_str())), base, &emulator)
    };
    let mut shop = match known(cache) {
        Ok(s) if lists().all(|l| fresh(&cache.join(format!("{l}.xml")))) => s,
        // Better the lists of last week than none.
        old => fetch(cache, base, &known).or_else(|why| old.map_err(|_| why))?,
    };
    shop.licences.retain(|l| !agreed(sdk, l));
    Ok(shop)
}

fn lists() -> impl Iterator<Item = &'static str> { LISTS.into_iter().chain([TOOLS]) }

fn url(list: &str) -> String { if list == TOOLS { "repository2-3.xml".into() } else { format!("sys-img/{list}/sys-img2-3.xml") } }

fn fresh(list: &Path) -> bool { fs::metadata(list).and_then(|m| m.modified()).is_ok_and(|t| SystemTime::now().duration_since(t).is_ok_and(|age| age < FRESH)) }

/// Loads all lists at once. They replace the old ones only when they can be read: a hotel's login page is no list.
fn fetch(cache: &Path, base: &str, known: &dyn Fn(&Path) -> Result<Shop, String>) -> Result<Shop, String> {
    let new = cache.join(format!("new-{}", std::process::id()));
    fs::create_dir_all(&new).map_err(|e| format!("{}: {e}", new.display()))?;
    let mut c = curl(base);
    c.args(["--compressed", "--max-time", "60", "--parallel"]);
    for l in lists() { c.arg("-o").arg(new.join(format!("{l}.xml"))).arg(format!("{base}{}", url(l))); }
    let got = c.output().map_err(|e| format!("curl: {e}")).and_then(|o| if o.status.success() { known(&new) } else { Err(format!("Google’s list did not come: {}", said(&o.stderr))) });
    if got.is_ok() { for l in lists() { fs::rename(new.join(format!("{l}.xml")), cache.join(format!("{l}.xml"))).ok(); } }
    fs::remove_dir_all(&new).ok();
    got
}

/// Without the user's own settings for it, which could send the file elsewhere.
fn curl(base: &str) -> Command {
    let mut c = Command::new("/usr/bin/curl");
    c.args(["-q", "-sS", "--fail", "--connect-timeout", "15", "--proto", if base.starts_with("http:") { "=http" } else { "=https" }]).stdin(Stdio::null());
    c
}

/// The last thing curl said, without its own name and number.
fn said(err: &[u8]) -> String {
    let err = String::from_utf8_lossy(err);
    let last = err.lines().rfind(|l| !l.trim().is_empty()).unwrap_or("it did not say why").trim();
    last.strip_prefix("curl: (").and_then(|l| l.split_once(") ")).map_or(last, |l| l.1).to_owned()
}

/// The numbers in it, which count as numbers.
pub fn numbers(s: &str) -> Vec<u64> { s.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect() }

fn read<'a>(lists: impl Iterator<Item = (&'a str, &'a str)>, base: &str, emulator: &str) -> Result<Shop, String> {
    let mut shop = Shop::default();
    for (list, raw) in lists {
        let doc = roxmltree::Document::parse(raw).map_err(|e| format!("Google’s list cannot be read: {e}"))?;
        let root = doc.root_element();
        if root.tag_name().name() != if list == TOOLS { "sdk-repository" } else { "sdk-sys-img" } { return Err("What came is not Google’s list.".into()); }
        for l in root.children().filter(|n| n.has_tag_name("license")) {
            let id = l.attribute("id").unwrap_or_default();
            if !shop.licences.iter().any(|o| o.id == id) { shop.licences.push(Licence { id: id.into(), text: plain(l.text().unwrap_or_default()) }); }
        }
        for p in root.children().filter(|n| n.has_tag_name("remotePackage")) {
            let o = if list == TOOLS { tool(p, raw, base) } else { offer(p, raw, &format!("{base}sys-img/{list}/"), emulator) };
            let Some(o) = o else { continue };
            // Some are listed once for each revision.
            let all = if o.tool() { &mut shop.tools } else { &mut shop.offers };
            match all.iter_mut().find(|k| k.path == o.path) {
                Some(k) => if numbers(&k.revision) < numbers(&o.revision) { *k = o },
                None => all.push(o),
            }
        }
    }
    // apksim wants both licences agreed to before it loads the library.
    if let Some(l) = shop.tools.iter().find(|o| o.path == EMULATOR).and_then(|e| shop.licences.iter().find(|l| l.id == e.licence)) {
        let text = format!("ANGLE\n\n{}\n\n\nAndroid SDK\n\n{}", ANGLE.trim(), l.text);
        shop.licences.push(Licence { id: GRAPHICS.into(), text });
        shop.tools.push(Offer { path: GRAPHICS.into(), name: tool_name(GRAPHICS).into(), kind: String::new(), api: String::new(), special: false, revision: String::new(), bytes: 4_200_000, lacks: None,
            licence: GRAPHICS.into(), hash: String::new(), url: String::new(), about: String::new() });
    }
    shop.licences.retain(|l| shop.offers.iter().chain(&shop.tools).any(|o| o.licence == l.id));
    shop.offers.sort_by(|a, b| numbers(&b.api).cmp(&numbers(&a.api)).then_with(|| b.path.cmp(&a.path)));
    Ok(shop)
}

type Node<'a> = roxmltree::Node<'a, 'a>;

fn at<'a>(n: Node<'a>, name: &str) -> Option<Node<'a>> { n.children().find(|c| c.has_tag_name(name)) }

fn dots(n: Node) -> String { n.children().filter(|c| c.is_element()).filter_map(|c| c.text()).map(str::trim).collect::<Vec<_>>().join(".") }

/// The file for this Mac: its address, length and hash.
fn file(p: Node, base: &str) -> Option<(String, u64, String)> {
    let is = |a: Node, what: &str, this: &str| at(a, what).is_none_or(|h| h.text() == Some(this));
    let archive = at(p, "archives")?.children().filter(|a| a.has_tag_name("archive"))
        .find(|a| is(*a, "host-os", if cfg!(target_os = "macos") { "macosx" } else { "linux" }) && is(*a, "host-arch", if cfg!(target_arch = "aarch64") { "aarch64" } else { "x64" }))?;
    let whole = at(archive, "complete")?;
    let url = at(whole, "url")?.text()?.trim();
    let sha1 = at(whole, "checksum")?.text().map(|s| s.trim().to_ascii_lowercase()).filter(|s| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))?;
    Some((if url.contains("://") { url.into() } else { format!("{base}{url}") }, at(whole, "size")?.text()?.trim().parse().ok()?, sha1))
}

/// The words of the list that `package.xml` repeats.
fn about(p: Node, raw: &str) -> String { ["type-details", "revision", "display-name", "uses-license", "dependencies"].iter().filter_map(|n| at(p, n)).map(|n| &raw[n.range()]).collect() }

fn offer(p: Node, raw: &str, base: &str, emulator: &str) -> Option<Offer> {
    let path = p.attribute("path")?.strip_prefix("system-images;")?.replace(';', "/");
    let parts: Vec<&str> = path.split('/').collect();
    let &[platform, tag, ABI] = parts.as_slice() else { return None };
    if p.attribute("obsolete") == Some("true") || parts.iter().any(|p| p.starts_with('.') || p.is_empty()) { return None; }
    let details = at(p, "type-details")?;
    let (url, bytes, hash) = file(p, base)?;
    let needs = at(p, "dependencies").into_iter().flat_map(|d| d.children()).find(|d| d.attribute("path") == Some("emulator")).and_then(|d| at(d, "min-revision")).map(dots);
    let (name, api) = virt::version(platform);
    Some(Offer {
        special: at(details, "codename").is_some() || at(details, "base-extension").is_some_and(|b| b.text() == Some("false")) || tag.ends_with("_ps16k"),
        revision: dots(at(p, "revision")?),
        lacks: needs.filter(|n| numbers(n) > numbers(emulator)),
        licence: at(p, "uses-license")?.attribute("ref")?.into(),
        about: about(p, raw), kind: disk::kind(tag), name, api, path, url, bytes, hash,
    })
}

/// One of Google's programs. Only finished ones: betas are listed beside them, in channels of their own.
fn tool(p: Node, raw: &str, base: &str) -> Option<Offer> {
    let path = p.attribute("path").filter(|p| [EMULATOR, ADB].contains(p))?;
    if p.attribute("obsolete") == Some("true") || at(p, "channelRef").is_some_and(|c| c.attribute("ref") != Some("channel-0")) { return None; }
    let (url, bytes, hash) = file(p, base)?;
    Some(Offer { path: path.into(), name: tool_name(path).into(), kind: String::new(), api: String::new(), special: false, lacks: None, revision: dots(at(p, "revision")?),
        licence: at(p, "uses-license")?.attribute("ref")?.into(), about: about(p, raw), url, bytes, hash })
}

// ── licences ───────────────────────────────────────────────────────────────

/// The text as Google's tools have it when they take its hash: no blanks at the edges of lines, one line for each
/// paragraph.
fn plain(text: &str) -> String {
    let mut lean = String::with_capacity(text.len());
    let mut before = 'x';
    for c in text.chars() { if !(matches!(c, ' ' | '\t') && before.is_whitespace()) { lean.push(c); } before = c; }
    let all: Vec<char> = lean.chars().collect();
    let mut out = String::with_capacity(lean.len());
    for (i, &c) in all.iter().enumerate() {
        let alone = c == '\n' && (i == 0 || all[i - 1] != '\n') && all.get(i + 1) != Some(&'\n');
        let c = if alone { ' ' } else { c };
        if !(c == ' ' && out.ends_with(' ')) { out.push(c); }
    }
    out.trim().to_owned()
}

/// The SDK keeps the hash of each text that was agreed to, a line for each version of it.
fn agreed(sdk: &Path, l: &Licence) -> bool {
    let Ok(have) = fs::read_to_string(sdk.join("licenses").join(&l.id)) else { return false };
    sha1(l.text.as_bytes()).is_ok_and(|h| have.lines().any(|x| x.trim() == h))
}

/// Notes that the user agreed, where Google's tools look for it.
pub fn agree(sdk: &Path, l: &Licence) -> Result<(), String> {
    if l.id.is_empty() || l.id.contains('/') || l.id.starts_with('.') { return Err(format!("not a licence: {}", l.id)); }
    if agreed(sdk, l) { return Ok(()); }
    let dir = sdk.join("licenses");
    let write = || { fs::create_dir_all(&dir)?; write!(File::options().create(true).append(true).open(dir.join(&l.id))?, "\n{}", sha1(l.text.as_bytes())?) };
    write().map_err(|e| format!("{}: {e}", dir.display()))
}

fn sha1(of: &[u8]) -> std::io::Result<String> {
    let mut c = Command::new("/usr/bin/shasum").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    c.stdin.take().expect("piped").write_all(of)?;
    let out = c.wait_with_output()?;
    Ok(String::from_utf8_lossy(&out.stdout).split_whitespace().next().unwrap_or_default().to_owned())
}

// ── getting one ────────────────────────────────────────────────────────────

/// The name of what has arrived: which version, how long it will be, and the file's hash, so that a newer one never
/// goes on where an older one broke off.
fn part_name(o: &Offer) -> String { format!("{}+{}+{}.part", o.path.replace('/', "+"), o.bytes, o.hash) }

fn part(name: &str, have: u64) -> Option<Part> {
    let parts: Vec<&str> = name.strip_suffix(".part")?.split('+').collect();
    match parts[..] {
        [platform, tag, abi, all, _] => { let (name, api) = virt::version(platform); Some(Part { path: format!("{platform}/{tag}/{abi}"), name, kind: disk::kind(tag), api, have, all: all.parse().ok()? }) }
        [tool @ (EMULATOR | ADB | APKSIM), all, _] => Some(Part { path: tool.into(), name: tool_name(tool).into(), kind: String::new(), api: String::new(), have, all: all.parse().ok()? }),
        _ => None,
    }
}

fn arrived(images: &Path) -> impl Iterator<Item = (PathBuf, Part)> {
    fs::read_dir(images.join(WAY)).into_iter().flatten().flatten().filter_map(|e| {
        let m = e.metadata().ok().filter(|m| m.is_file())?;
        Some((e.path(), part(e.file_name().to_str()?, m.len())?))
    })
}

/// The downloads that broke off, and those under way.
pub fn parts(images: &Path) -> Vec<Part> {
    let mut all: Vec<Part> = arrived(images).map(|p| p.1).collect();
    all.sort_by(|a, b| a.path.cmp(&b.path));
    all
}

/// What was being unpacked when an earlier run ended, with the lock that keeps everyone else from it. `None` while someone is at it.
pub(super) fn unfinished(images: &Path) -> Option<(PathBuf, Option<File>)> {
    let way = images.join(WAY);
    let new = way.join("new");
    if !is_real_dir(&way) || !is_real_dir(&new) { return None; }
    match File::open(way.join("lock")) {
        Ok(lock) => lock.try_lock().is_ok().then_some((new, Some(lock))),
        Err(e) => (e.kind() == std::io::ErrorKind::NotFound).then_some((new, None)),
    }
}

/// Throws away what has arrived of one, in the folder it is on its way to.
pub fn discard(dir: &Path, path: &str) -> Result<(), String> {
    for (file, _) in arrived(dir).filter(|p| p.1.path == path) { fs::remove_file(&file).map_err(|e| format!("{}: {e}", file.display()))?; }
    Ok(())
}

/// Gets a version, or its newer revision. Blocks for as long as that takes; one at a time, whoever asks. `busy` names
/// the running device that needs the installed one, when there is one.
pub fn get(sdk: &Path, o: &Offer, busy: &dyn Fn() -> Option<String>, stop: &AtomicBool, step: &dyn Fn(Step)) -> Result<(), Ended> {
    by_turn(&sdk.join("system-images"), o, stop, step, |file, new, lock| one(sdk, file, new, o, busy, lock, stop, step))
}

/// Has `one` load into a file and unpack into a folder, both in a hidden one in `dir`, when it is its turn.
fn by_turn(dir: &Path, o: &Offer, stop: &AtomicBool, step: &dyn Fn(Step), one: impl Fn(&Path, &Path, &File) -> Result<(), Ended>) -> Result<(), Ended> {
    let way = dir.join(WAY);
    let result = turn(&way, stop, step).and_then(|lock| {
        // Only the one whose turn it is unpacks: what is there is left from a crash.
        let new = way.join("new");
        if is_real_dir(&new) { fs::remove_dir_all(&new).map_err(says("could not tidy up"))?; }
        let file = way.join(part_name(o));
        for (old, _) in arrived(dir).filter(|p| p.1.path == o.path && p.0 != file) { fs::remove_file(old).ok(); }
        let done = one(&file, &new, &lock);
        fs::remove_dir_all(&new).ok();
        // Before it is unlocked. Whoever waits for it notices.
        if fs::read_dir(&way).is_ok_and(|l| l.count() == 1) { fs::remove_file(way.join("lock")).ok(); }
        drop(lock);
        done
    });
    // Goes only when it is empty.
    fs::remove_dir(&way).ok();
    result
}

/// Waits until nobody else is getting one, also no other copy of this app.
fn turn(way: &Path, stop: &AtomicBool, step: &dyn Fn(Step)) -> Result<File, Ended> {
    use std::os::unix::fs::MetadataExt;
    step(Step::Waiting);
    let path = way.join("lock");
    loop {
        if stop.load(Ordering::Relaxed) { return Err(None); }
        let open = || { fs::create_dir_all(way)?; File::options().create(true).append(true).open(&path) };
        let lock = match open() { Ok(f) => f, Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue, Err(e) => return Err(says("Nothing can be kept in its folder")(e)) };
        // It is deleted at the end: this has to be the one that is there.
        if lock.try_lock().is_ok() && fs::metadata(&path).is_ok_and(|p| lock.metadata().is_ok_and(|l| l.ino() == p.ino())) { return Ok(lock); }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn one(sdk: &Path, file: &Path, new: &Path, o: &Offer, busy: &dyn Fn() -> Option<String>, lock: &File, stop: &AtomicBool, step: &dyn Fn(Step)) -> Result<(), Ended> {
    let images = sdk.join("system-images");
    let (name, main, place) = match o.path.as_str() { EMULATOR => (EMULATOR, "emulator", sdk), ADB => (ADB, "adb", sdk), _ => (ABI, "system.img", images.as_path()) };
    // Another copy of this app may have got it meanwhile.
    let here = place.join(&o.path);
    if here.join(main).is_file() && revision(&here).as_ref() == Some(&o.revision) { fs::remove_file(file).ok(); return Ok(()); }
    let in_use = || busy().map_or(Ok(()), |d| Err(Some(format!("{d} is running with it. Quit it first."))));
    in_use()?;
    // Unpacked it is about twice as long, the emulator three times.
    unpacked(&images, file, new, o, if o.tool() { o.bytes * 7 / 2 } else { o.bytes * 5 / 2 }, lock, stop, step)?;
    let made = new.join(name);
    if folders(new) != [name] || !made.join(main).is_file() { return Err(Some(format!("What arrived holds no {}.", if o.tool() { &o.name } else { "Android version" }))); }
    // The last thing to be written: with it, it is a version.
    fs::write(made.join("package.xml"), package(o)).map_err(says("could not unpack it"))?;
    in_use()?;
    if stop.load(Ordering::Relaxed) { return Err(None); }
    disk::place(place, &made, &o.path).map_err(Some)?;
    fs::remove_file(file).ok();
    Ok(())
}

/// Loads the file, makes sure that it is the right one, and unpacks it into `new`. `takes`: what that may take on the disk.
fn unpacked(dir: &Path, file: &Path, new: &Path, o: &Offer, takes: u64, lock: &File, stop: &AtomicBool, step: &dyn Fn(Step)) -> Result<(), Ended> {
    let have = fs::metadata(file).map_or(0, |m| m.len());
    // For a while it is beside the file; and a Mac wants some room for itself.
    let needs = o.bytes.saturating_sub(have) + takes + 500_000_000;
    if let Some(free) = free(dir).filter(|f| *f < needs) {
        let human = crate::manage::data::human;
        return Err(Some(format!("There is not enough room: it needs {} for a moment, and {} are free.", human(needs), human(free))));
    }
    load(file, o, stop, step)?;
    step(Step::Checking);
    let out = run(Command::new("/usr/bin/shasum").args(["-a", if o.hash.len() == 64 { "256" } else { "1" }]).arg(file), lock, stop)?;
    if out.split_whitespace().next() != Some(&o.hash) {
        fs::remove_file(file).ok();
        return Err(Some(wrong(o)));
    }
    step(Step::Unpacking);
    fs::create_dir(new).map_err(says("could not unpack it"))?;
    // -S: zeros become holes. The image of a test device is 8 GB long, and nearly all zeros.
    run(Command::new("/usr/bin/tar").arg("-xSf").arg(file).arg("-C").arg(new), lock, stop).map(drop)
}

/// What Google's tools know an installed version by.
fn package(o: &Offer) -> String {
    format!(concat!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><common:repository xmlns:common="http://schemas.android.com/repository/android/common/02""#,
        r#" xmlns:sys-img="http://schemas.android.com/sdk/android/repo/sys-img2/03" xmlns:generic="http://schemas.android.com/repository/android/generic/02" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">"#,
        r#"<license id="{}" type="text"/><localPackage path="{}{}" obsolete="false">{}</localPackage></common:repository>"#), o.licence, if o.tool() { "" } else { "system-images;" }, o.path.replace('/', ";"), o.about)
}

/// The revision of an installed version, by its `package.xml`.
pub fn revision(dir: &Path) -> Option<String> {
    let raw = fs::read_to_string(dir.join("package.xml")).ok()?;
    let (doc, dots) = (roxmltree::Document::parse(&raw).ok()?, |n: roxmltree::Node| n.children().filter_map(|c| c.text()).map(str::trim).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("."));
    doc.root_element().children().find(|n| n.has_tag_name("localPackage"))?.children().find(|n| n.has_tag_name("revision")).map(dots)
}

/// The bytes that are free where `dir` is.
fn free(dir: &Path) -> Option<u64> {
    let out = Command::new("/bin/df").arg("-kP").arg(dir).output().ok()?;
    let out = String::from_utf8_lossy(&out.stdout).into_owned();
    // Names of disks can have blanks: it stands before the per cent.
    let words: Vec<&str> = out.lines().last()?.split_whitespace().collect();
    let at = words.iter().position(|w| w.strip_suffix('%').is_some_and(|n| n.parse::<u32>().is_ok()))?;
    Some(words.get(at.checked_sub(1)?)?.parse::<u64>().ok()? * 1024)
}

/// Runs a program until it ends or is stopped. What it said. It is given the lock to hold as well: when this app ends
/// before it, the next one waits until nothing writes there any more.
fn run(c: &mut Command, lock: &File, stop: &AtomicBool) -> Result<String, Ended> {
    let name = c.get_program().to_string_lossy().into_owned();
    let mut child = c.stdin(lock.try_clone().map_err(says(&name))?).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(says(&name))?;
    let (mut o, mut e) = (child.stdout.take().expect("piped"), child.stderr.take().expect("piped"));
    let (mut out, mut err) = (vec![], vec![]);
    // Heard while it runs: with a full pipe it would wait for ever.
    let ok = std::thread::scope(|s| {
        s.spawn(|| o.read_to_end(&mut out));
        s.spawn(|| e.read_to_end(&mut err));
        loop {
            if stop.load(Ordering::Relaxed) { end(&mut child); return Err(None); }
            match child.try_wait() { Ok(Some(s)) => return Ok(s.success()), Ok(None) => std::thread::sleep(Duration::from_millis(50)), Err(why) => { end(&mut child); return Err(says(&name)(why)); } }
        }
    })?;
    if ok { return Ok(String::from_utf8_lossy(&out).into_owned()); }
    let why = said(&err);
    Err(Some(if why.contains("No space left") { "The disk is full. What has arrived is kept.".into() } else { format!("{name}: {why}") }))
}

fn end(c: &mut Child) { c.kill().ok(); c.wait().ok(); }

fn wrong(o: &Offer) -> String { format!("What arrived is not {}, so it was thrown away. Try again.", if o.path == APKSIM { "the apksim that this app expects" } else { "what Google lists" }) }

/// How often it is tried again when nothing at all arrives.
const TRIES: u32 = 3;

/// Loads what is missing of the file.
fn load(file: &Path, o: &Offer, stop: &AtomicBool, step: &dyn Fn(Step)) -> Result<(), Ended> {
    let (mut idle, mut again) = (0, 0);
    loop {
        let have = fs::metadata(file).map_or(0, |m| m.len());
        if have == o.bytes { return Ok(()); }
        if have > o.bytes { fs::remove_file(file).map_err(says("could not begin again"))?; continue; }
        let (code, why) = stretch(file, have, o, stop, step)?;
        let now = fs::metadata(file).map_or(0, |m| m.len());
        if code == Some(0) && now == o.bytes { return Ok(()); }
        // It cannot go on in the middle: from the start, then.
        if have > 0 && (matches!(code, Some(33 | 36)) || why.contains("416")) && again < TRIES { again += 1; fs::remove_file(file).map_err(says("could not begin again"))?; continue; }
        // The file is gone, or is not for everyone. Asking again does not help.
        if code == Some(22) && !why.contains("error: 5") { return Err(Some(format!("{} does not have it there: {why}.", if o.path == APKSIM { "GitHub" } else { "Google" }))); }
        if code == Some(0) && now < o.bytes && now == have || now > o.bytes { fs::remove_file(file).ok(); return Err(Some(wrong(o))); }
        idle = if now > have { 1 } else { idle + 1 };
        if idle >= TRIES && now == 0 { fs::remove_file(file).ok(); return Err(Some(format!("The download did not begin: {why}."))); }
        if idle >= TRIES { return Err(Some(format!("The download broke off: {why}. What has arrived is kept."))); }
        let until = Instant::now() + Duration::from_secs(u64::from(idle));
        while Instant::now() < until { if stop.load(Ordering::Relaxed) { return Err(None); } std::thread::sleep(Duration::from_millis(50)); }
    }
}

/// One go of curl, from `have` on. How it ended and what it said. It writes to this app and not into the file: so it
/// ends with it.
fn stretch(file: &Path, have: u64, o: &Offer, stop: &AtomicBool, step: &dyn Fn(Step)) -> Result<(Option<i32>, String), Ended> {
    let mut to = File::options().create(true).append(true).open(file).map_err(says("could not keep it"))?;
    let mut c = curl(&o.url);
    // Half a minute with next to nothing is a connection that is dead.
    c.args(["--speed-limit", "1000", "--speed-time", "30"]);
    // GitHub keeps its files elsewhere, and says where.
    if o.path == APKSIM { c.args(["-L", "--proto-redir", "=https"]); }
    if have > 0 { c.args(["-C", &have.to_string()]); }
    let mut child = c.arg(&o.url).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(says("curl"))?;
    // One byte too many is enough to know that it is another file, which may have no end.
    let mut from = child.stdout.take().expect("piped").take(o.bytes.saturating_sub(have).saturating_add(1));
    let at = AtomicU64::new(have);
    let written = std::thread::scope(|s| {
        let writer = s.spawn(|| -> std::io::Result<()> {
            let mut b = vec![0; 256 << 10];
            loop {
                let n = from.read(&mut b)?;
                if n == 0 { return Ok(()); }
                to.write_all(&b[..n])?;
                at.fetch_add(n as u64, Ordering::Relaxed);
            }
        });
        // How fast it is, of late.
        let (mut last, mut rate, mut said) = ((Instant::now(), have), 0.0, None);
        while !writer.is_finished() {
            if stop.load(Ordering::Relaxed) { child.kill().ok(); }
            let (now, arrived) = (Instant::now(), at.load(Ordering::Relaxed));
            let past = (now - last.0).as_secs_f64();
            if past >= 1.0 {
                let r = (arrived - last.1) as f64 / past;
                rate = if rate == 0.0 { r } else { rate * 0.7 + r * 0.3 };
                last = (now, arrived);
            }
            if said.is_none_or(|t: Instant| now - t >= Duration::from_millis(250)) { step(Step::Loading { have: arrived, rate: rate as u64 }); said = Some(now); }
            std::thread::sleep(Duration::from_millis(40));
        }
        writer.join().expect("only copies")
    });
    // It could not be written: nobody reads any more what curl has to say.
    if written.is_err() { child.kill().ok(); }
    drop(from);
    let mut err = vec![];
    if let Some(mut e) = child.stderr.take() { e.read_to_end(&mut err).ok(); }
    let status = child.wait().map_err(says("curl"))?;
    if stop.load(Ordering::Relaxed) { return Err(None); }
    written.map_err(says("could not keep it"))?;
    Ok((status.code(), said(&err)))
}

/// For the mock and for tests.
pub fn made_up(path: &str, mb: u64, special: bool) -> Offer {
    let (platform, tag) = (path.split('/').next().unwrap_or_default(), path.split('/').nth(1).unwrap_or_default());
    let (name, api) = virt::version(platform);
    Offer { path: path.into(), name, kind: disk::kind(tag), api, special, revision: "2".into(), bytes: mb * 1_000_000, lacks: None, licence: "google".into(), hash: "0".repeat(40), url: String::new(), about: String::new() }
}

pub fn made_up_tool(path: &str, mb: u64) -> Offer {
    Offer { path: path.into(), name: tool_name(path).into(), kind: String::new(), api: String::new(), licence: if path == GRAPHICS { GRAPHICS } else { "google" }.into(), revision: "38.1.2".into(), ..made_up("android-1/x/y", mb, false) }
}

#[cfg(test)]
mod tests;
