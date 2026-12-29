use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use super::*;
use crate::tests::scratch;

/// How the made-up Google behaves.
#[derive(Clone, Default)]
pub(super) struct Moods {
    /// The connection breaks after so many bytes, as often as this.
    pub breaks: Option<(usize, u32)>,
    /// It always sends the whole file.
    pub no_ranges: bool,
    /// It sends a little at a time.
    pub slow: bool,
}

pub(super) struct Google { pub base: String, files: Arc<Mutex<Vec<(String, Vec<u8>)>>>, moods: Arc<Mutex<Moods>>, asked: Arc<Mutex<Vec<String>>> }

impl Google {
    pub fn new() -> Google {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let g = Google { base: format!("http://{}/", l.local_addr().unwrap()), files: Arc::default(), moods: Arc::default(), asked: Arc::default() };
        let (files, moods, asked) = (g.files.clone(), g.moods.clone(), g.asked.clone());
        std::thread::spawn(move || for c in l.incoming().flatten() {
            let (files, moods, asked) = (files.clone(), moods.clone(), asked.clone());
            std::thread::spawn(move || answer(c, &files, &moods, &asked));
        });
        g
    }
    pub fn has(&self, path: &str, body: Vec<u8>) { let mut f = self.files.lock().unwrap(); f.retain(|f| f.0 != path); f.push((path.into(), body)); }
    pub fn is(&self, m: Moods) { *self.moods.lock().unwrap() = m; }
    pub fn asked(&self) -> Vec<String> { std::mem::take(&mut *self.asked.lock().unwrap()) }
    fn tools(&self, packages: &str) { self.has(&url(TOOLS), list(packages).replace("sys-img:sdk-sys-img", "sdk:sdk-repository").replace("xmlns:sys-img=", "xmlns:sdk=").into_bytes()); }
    /// All the lists, with these packages in the one of plain versions.
    fn lists(&self, packages: &str) {
        for l in LISTS { self.has(&url(l), list(if l == "android" { packages } else { "" }).into_bytes()); }
        self.tools("");
    }
}

fn answer(mut c: std::net::TcpStream, files: &Mutex<Vec<(String, Vec<u8>)>>, moods: &Mutex<Moods>, asked: &Mutex<Vec<String>>) {
    let mut from = BufReader::new(c.try_clone().unwrap());
    let mut head = vec![];
    loop { let mut l = String::new(); if from.read_line(&mut l).unwrap_or(0) < 3 { break; } head.push(l.trim().to_owned()); }
    let Some(path) = head.first().and_then(|l| l.split(' ').nth(1)).map(|p| p[1..].to_owned()) else { return };
    let start: usize = head.iter().find_map(|l| l.strip_prefix("Range: bytes=")?.strip_suffix('-')?.parse().ok()).unwrap_or(0);
    asked.lock().unwrap().push(format!("{path} {start}"));
    let body = files.lock().unwrap().iter().find(|f| f.0 == path).map(|f| f.1.clone());
    let Some(body) = body else { c.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").ok(); return };
    let m = moods.lock().unwrap().clone();
    let start = if m.no_ranges { 0 } else { start };
    let rest = &body[start.min(body.len())..];
    let head = if start > 0 { format!("206 Partial Content\r\nContent-Range: bytes {start}-{}/{}", body.len() - 1, body.len()) } else { "200 OK".into() };
    c.write_all(format!("HTTP/1.1 {head}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", rest.len()).as_bytes()).ok();
    if let Some((after, left)) = m.breaks.filter(|b| b.1 > 0 && b.0 < rest.len()) {
        moods.lock().unwrap().breaks = Some((after, left - 1));
        c.write_all(&rest[..after]).ok();
        return;
    }
    for part in rest.chunks(if m.slow { 2_000 } else { rest.len().max(1) }) {
        if c.write_all(part).is_err() { return; }
        if m.slow { std::thread::sleep(Duration::from_millis(20)); }
    }
}

fn list(packages: &str) -> String {
    format!(r#"<?xml version="1.0"?><!-- as Google writes it --><sys-img:sdk-sys-img xmlns:sys-img="http://schemas.android.com/sdk/android/repo/sys-img2/03" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
<license id="terms" type="text">{TERMS}</license><license id="unused" type="text">x</license><channel id="channel-0">stable</channel>{packages}</sys-img:sdk-sys-img>"#)
}

const TERMS: &str = "Terms and Conditions\n\nThis is the first\n   line,  and\tthe &quot;second&quot;.\n\n\n1. Introduction \n";

/// A package as in Google's lists. `more` stands in its details.
fn package(platform: &str, tag: &str, revision: u32, zip: &[u8], more: &str) -> String {
    let api = platform.trim_start_matches("android-");
    format!(r#"<remotePackage path="system-images;{platform};{tag};{ABI}"><type-details xsi:type="sys-img:sysImgDetailsType"><api-level>{api}</api-level>{more}<tag><id>{tag}</id><display>It &amp; more</display></tag><abi>{ABI}</abi></type-details>
<revision><major>{revision}</major></revision><display-name>An &lt;image&gt;</display-name><uses-license ref="terms"/><dependencies><dependency path="emulator"><min-revision><major>30</major><minor>9</minor><micro>2</micro></min-revision></dependency></dependencies><channelRef ref="channel-0"/>
<archives><archive><host-os>windows</host-os><complete><size>1</size><checksum type="sha1">00</checksum><url>wrong.zip</url></complete></archive>
<archive><complete><size>{}</size><checksum type="sha1">{}</checksum><url>{platform}-{tag}_r{revision}.zip</url></complete></archive></archives></remotePackage>"#, zip.len(), sha1(zip).unwrap())
}

/// A ZIP file of these, by the tool that will unpack it. The same every time it is asked for.
pub(super) fn zipped(name: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
    static MADE: Mutex<Vec<(String, Vec<u8>)>> = Mutex::new(vec![]);
    let mut made = MADE.lock().unwrap();
    if let Some(z) = made.iter().find(|z| z.0 == name) { return z.1.clone(); }
    let dir = scratch(&format!("store-zip-{name}"));
    for (f, body) in files { let f = dir.join("in").join(f); fs::create_dir_all(f.parent().unwrap()).unwrap(); fs::write(f, body).unwrap(); }
    let top = files[0].0.split('/').next().unwrap();
    assert!(Command::new("/usr/bin/tar").args(["--format", "zip", "-cf"]).arg(dir.join("z")).arg("-C").arg(dir.join("in")).arg(top).status().unwrap().success());
    let z = fs::read(dir.join("z")).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    made.push((name.into(), z.clone()));
    z
}

/// An Android: noise, and zeros, of which the disk leaves out only long stretches.
fn image(fill: u8) -> Vec<u8> {
    let mut noise: Vec<u8> = (0..60_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8 ^ fill).collect();
    let mut x = 1u32;
    for b in &mut noise { x ^= x << 13; x ^= x >> 17; x ^= x << 5; *b ^= x as u8; }
    noise.resize(64_000_000, 0);
    noise.push(1);
    let of = |f: &str| format!("{ABI}/{f}");
    zipped(&format!("image-{fill}"), &[(&of("system.img"), &noise), (&of("data/misc/x"), b"x"), (&of("source.properties"), b"Pkg.Revision=1\n")])
}

/// An SDK of its own, a Google of its own, and an Android 5 in it.
struct Mac { sdk: PathBuf, cache: PathBuf, google: Google }

const A5: &str = if cfg!(target_arch = "aarch64") { "android-21/default/arm64-v8a" } else { "android-21/default/x86_64" };

impl Mac {
    fn new(name: &str) -> Mac {
        let root = scratch(name);
        let m = Mac { sdk: root.join("sdk"), cache: root.join("cache"), google: Google::new() };
        fs::create_dir_all(m.sdk.join("emulator")).unwrap();
        fs::write(m.sdk.join("emulator/source.properties"), "Pkg.Revision=36.5.11\n").unwrap();
        m.offers(1, &image(0));
        m
    }
    fn offers(&self, revision: u32, zip: &[u8]) {
        self.google.lists(&package("android-21", "default", revision, zip, ""));
        self.google.has(&format!("sys-img/android/android-21-default_r{revision}.zip"), zip.to_vec());
    }
    fn shop(&self) -> Shop { shop(&self.sdk, &self.cache, &self.google.base).unwrap() }
    fn offer(&self) -> Offer { fs::remove_dir_all(&self.cache).ok(); let o = self.shop().offers.remove(0); self.google.asked(); o }
    fn get(&self, o: &Offer) -> Result<(), Ended> { get(&self.sdk, o, &|| None, &AtomicBool::new(false), &|_| {}) }
    fn images(&self) -> PathBuf { self.sdk.join("system-images") }
    fn held(&self) -> disk::Held { disk::read(Some(&self.sdk), None) }
    /// Nothing of the way there is left behind.
    fn tidy(&self) -> bool { !self.images().join(WAY).exists() }
}

fn why(r: Result<(), Ended>) -> String { r.unwrap_err().expect("not stopped") }

#[test]
fn a_version_arrives_and_is_known() {
    let m = Mac::new("store-get");
    let o = m.offer();
    assert_eq!((o.path.as_str(), o.name.as_str(), o.kind.as_str(), o.revision.as_str(), o.special, &o.lacks), (A5, "Android 5", "Plain", "1", false, &None));
    let steps = Mutex::new(vec![]);
    get(&m.sdk, &o, &|| None, &AtomicBool::new(false), &|s| steps.lock().unwrap().push(std::mem::discriminant(&s))).unwrap();
    let mut steps = steps.into_inner().unwrap();
    steps.dedup();
    assert_eq!(steps, [Step::Waiting, Step::Loading { have: 0, rate: 0 }, Step::Checking, Step::Unpacking].map(|s| std::mem::discriminant(&s)));
    let h = m.held();
    assert_eq!(h.versions.iter().map(|v| (v.path.as_str(), v.whole, v.revision.as_deref())).collect::<Vec<_>>(), [(A5, true, Some("1"))]);
    assert!(h.versions[0].bytes < 1_000_000, "zeros take no room: {}", h.versions[0].bytes);
    assert!(h.parts.is_empty() && m.tidy());
    let xml = fs::read_to_string(m.images().join(A5).join("package.xml")).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let p = doc.root_element().children().find(|n| n.has_tag_name("localPackage")).unwrap();
    assert_eq!(p.attribute("path"), Some(format!("system-images;{}", A5.replace('/', ";")).as_str()));
    assert_eq!(p.children().filter(|c| c.is_element()).map(|c| c.tag_name().name()).collect::<Vec<_>>(), ["type-details", "revision", "display-name", "uses-license", "dependencies"]);
}

#[test]
fn a_broken_download_goes_on_where_it_was() {
    let m = Mac::new("store-breaks");
    let o = m.offer();
    // By itself, as long as something arrives.
    m.google.is(Moods { breaks: Some((25_000, 2)), ..Moods::default() });
    m.get(&o).unwrap();
    let zip = "sys-img/android/android-21-default_r1.zip";
    assert_eq!(m.google.asked(), [format!("{zip} 0"), format!("{zip} 25000"), format!("{zip} 50000")]);
    assert!(m.held().versions[0].whole);
}

#[test]
fn what_arrived_is_kept_until_the_next_try() {
    let m = Mac::new("store-keeps");
    let o = m.offer();
    fs::create_dir_all(m.images().join(WAY)).unwrap();
    let file = m.images().join(WAY).join(part_name(&o));
    fs::write(&file, &image(0)[..40_000]).unwrap();
    // One of an older revision is of no use.
    let old = m.images().join(WAY).join(part_name(&Offer { hash: "1".repeat(40), ..o.clone() }));
    fs::write(&old, "old").unwrap();
    let h = m.held();
    assert!(h.versions.is_empty() && h.parts.contains(&Part { path: A5.into(), name: "Android 5".into(), kind: "Plain".into(), api: "21".into(), have: 40_000, all: o.bytes }));
    m.get(&o).unwrap();
    assert_eq!(m.google.asked(), ["sys-img/android/android-21-default_r1.zip 40000"]);
    assert!(m.tidy() && m.held().parts.is_empty());
    // A server that cannot go on in the middle: from the start.
    fs::remove_dir_all(m.images().join(A5)).unwrap();
    fs::create_dir_all(m.images().join(WAY)).unwrap();
    fs::write(&file, &image(0)[..40_000]).unwrap();
    m.google.is(Moods { no_ranges: true, ..Moods::default() });
    m.get(&o).unwrap();
    assert!(m.held().versions[0].whole);
}

#[test]
fn a_wrong_file_never_becomes_a_version() {
    let m = Mac::new("store-wrong");
    let o = m.offer();
    let zip = "sys-img/android/android-21-default_r1.zip";
    // As long as the right one, but another; then shorter, longer, and none.
    let good = image(0);
    let mut bad = good.clone();
    bad[500] ^= 1;
    m.google.has(zip, bad);
    assert!(why(m.get(&o)).contains("thrown away"));
    m.google.has(zip, [&good[..], b"more"].concat());
    assert!(why(m.get(&o)).contains("thrown away"));
    m.google.has("sys-img/android/gone", vec![]);
    m.google.files.lock().unwrap().retain(|f| f.0 != zip);
    assert!(why(m.get(&o)).contains("404"));
    // The right file with something else in it.
    let other = zipped("other", &[("x86/system.img", b"x")]);
    m.offers(2, &other);
    assert!(why(m.get(&m.offer())).contains("no Android version"));
    let h = m.held();
    assert!(h.versions.is_empty(), "{h:?}");
}

#[test]
fn it_can_be_stopped_and_thrown_away() {
    let m = Mac::new("store-stop");
    let o = m.offer();
    m.google.is(Moods { slow: true, ..Moods::default() });
    let stop = AtomicBool::new(false);
    let ended = get(&m.sdk, &o, &|| None, &stop, &|s| if matches!(s, Step::Loading { have, .. } if have > 10_000) { stop.store(true, Ordering::Relaxed) });
    assert_eq!(ended, Err(None));
    let h = m.held();
    assert!(h.versions.is_empty() && h.parts.len() == 1 && (10_000..o.bytes).contains(&h.parts[0].have), "{h:?}");
    discard(&m.images(), A5).unwrap();
    assert!(m.held().parts.is_empty());
}

#[test]
fn one_at_a_time() {
    let m = Mac::new("store-turns");
    let o = m.offer();
    let way = m.images().join(WAY);
    let mine = turn(&way, &AtomicBool::new(false), &|_| {}).unwrap();
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        let waits = s.spawn(|| get(&m.sdk, &o, &|| None, &stop, &|_| {}));
        std::thread::sleep(Duration::from_millis(500));
        assert!(!waits.is_finished() && m.google.asked().is_empty());
        stop.store(true, Ordering::Relaxed);
        assert_eq!(waits.join().unwrap(), Err(None));
        let waits = s.spawn(|| m.get(&o));
        std::thread::sleep(Duration::from_millis(300));
        // The one before takes its file along.
        fs::remove_file(way.join("lock")).unwrap();
        drop(mine);
        waits.join().unwrap().unwrap();
    });
    assert!(m.held().versions[0].whole && m.tidy());
}

#[test]
fn an_update_takes_the_place_of_the_old_one() {
    let m = Mac::new("store-update");
    m.get(&m.offer()).unwrap();
    fs::write(m.images().join(A5).join("old"), "x").unwrap();
    m.offers(2, &image(7));
    let new = m.offer();
    // Not under a running device.
    let busy = get(&m.sdk, &new, &|| Some("Pixel 9".into()), &AtomicBool::new(false), &|_| {});
    assert_eq!(why(busy), "Pixel 9 is running with it. Quit it first.");
    assert_eq!(m.held().versions[0].revision.as_deref(), Some("1"));
    m.get(&new).unwrap();
    let h = m.held();
    assert_eq!((h.versions.len(), h.versions[0].revision.as_deref()), (1, Some("2")));
    assert!(!m.images().join(A5).join("old").exists() && m.tidy());
    // Only the folder with the version, no old one beside it.
    assert_eq!(fs::read_dir(m.images()).unwrap().count(), 1);
}

#[test]
fn without_room_nothing_is_loaded() {
    let m = Mac::new("store-room");
    assert!(free(&m.sdk).is_some_and(|f| f > 1_000_000));
    let o = Offer { bytes: 1 << 50, ..m.offer() };
    assert!(why(m.get(&o)).starts_with("There is not enough room"));
    assert!(m.google.asked().is_empty() && m.tidy());
}

#[test]
fn the_list_is_read_as_google_means_it() {
    let m = Mac::new("store-list");
    let zip = image(0);
    let of = |p: &str, tag: &str, r: u32, more: &str| package(p, tag, r, &zip, more);
    m.google.lists(&[of("android-36", "default", 3, ""), of("android-36", "default", 12, ""), of("android-36", "default", 9, ""), of("android-37.2", "default", 1, ""), of("android-9", "default", 1, ""),
        of("android-38.0-beta2", "google_apis_ps16k", 1, "<codename>DEV</codename>"), of("android-36", "google_apis_ps16k", 1, ""), of("android-34-ext8", "google_apis", 1, "<base-extension>false</base-extension>"),
        of("android-37.2", "default", 1, "").replace(ABI, "mips")].concat());
    fs::write(m.sdk.join("emulator/source.properties"), "Pkg.Revision=30.9.1\n").unwrap();
    let s = m.shop();
    let mut seen: Vec<_> = s.offers.iter().map(|o| (o.name.as_str(), o.revision.as_str(), o.special)).collect();
    seen.dedup();
    assert_eq!(seen, [("Android 18 beta 2", "1", true), ("Android 17", "1", false), ("Android 16", "1", true), ("Android 16", "12", false), ("Android 14", "1", true), ("Android 9", "1", false)]);
    assert!(s.offers.iter().all(|o| o.lacks.as_deref() == Some("30.9.2") && !o.url.contains("wrong")));
}

#[test]
fn the_lists_are_asked_for_once_a_day() {
    let m = Mac::new("store-day");
    m.shop();
    assert_eq!(m.google.asked().len(), lists().count());
    m.shop();
    assert!(m.google.asked().is_empty());
    let age = |days: u64| for l in lists() { File::options().write(true).open(m.cache.join(format!("{l}.xml"))).unwrap().set_modified(SystemTime::now() - Duration::from_secs(days * 86_400)).unwrap(); };
    age(2);
    // A page that asks for a login instead: the old lists still serve, and are not lost.
    for l in lists() { m.google.has(&url(l), b"<html><body>Welcome to the hotel</body></html>".to_vec()); }
    assert_eq!(m.shop().offers.len(), 1);
    assert_eq!(m.google.asked().len(), lists().count());
    fs::remove_dir_all(&m.cache).unwrap();
    assert!(shop(&m.sdk, &m.cache, &m.google.base).unwrap_err().contains("not Google’s list"));
    m.google.files.lock().unwrap().clear();
    assert!(shop(&m.sdk, &m.cache, &m.google.base).unwrap_err().contains("404"));
}

#[test]
fn a_licence_is_agreed_to_once() {
    let m = Mac::new("store-licence");
    let s = m.shop();
    // One paragraph a line, as Google's tools take the hash.
    assert_eq!(s.licences, [Licence { id: "terms".into(), text: "Terms and Conditions\n\nThis is the first line, and\tthe \"second\".\n\n\n1. Introduction".into() }]);
    let l = &s.licences[0];
    fs::create_dir_all(m.sdk.join("licenses")).unwrap();
    // An older text of it was agreed to: this one is new, and the old one stays.
    fs::write(m.sdk.join("licenses/terms"), format!("\n{}", "a".repeat(40))).unwrap();
    assert_eq!(m.shop().licences.len(), 1);
    agree(&m.sdk, l).unwrap();
    agree(&m.sdk, l).unwrap();
    assert!(m.shop().licences.is_empty());
    assert_eq!(fs::read_to_string(m.sdk.join("licenses/terms")).unwrap(), format!("\n{}\n{}", "a".repeat(40), sha1(l.text.as_bytes()).unwrap()));
    assert!(agree(&m.sdk, &Licence { id: "../x".into(), text: String::new() }).is_err());
}

/// A program as in Google's list: for every kind of computer, and with betas beside it.
fn program(path: &str, revision: &str, channel: u32, zip: &[u8]) -> String {
    let file = |os: &str, arch: &str, url: &str| format!(r#"<archive><complete><size>{}</size><checksum type="sha1">{}</checksum><url>{url}</url></complete><host-os>{os}</host-os>{arch}</archive>"#, zip.len(), sha1(zip).unwrap());
    let numbers: String = revision.split('.').zip(["major", "minor", "micro"]).map(|(n, t)| format!("<{t}>{n}</{t}>")).collect();
    let (here, other) = if cfg!(target_arch = "aarch64") { ("aarch64", "x64") } else { ("x64", "aarch64") };
    let arch = |a: &str| if path == EMULATOR { format!("<host-arch>{a}</host-arch>") } else { String::new() };
    let os = if cfg!(target_os = "macos") { "macosx" } else { "linux" };
    format!(r#"<remotePackage path="{path}"><type-details xsi:type="generic:genericDetailsType"/><revision>{numbers}</revision><display-name>It</display-name><uses-license ref="terms"/><channelRef ref="channel-{channel}"/><archives>{}{}{}</archives></remotePackage>"#,
        file("windows", &arch(here), "wrong.zip"), if path == EMULATOR { file(os, &arch(other), "wrong.zip") } else { String::new() }, file(os, &arch(here), &format!("{path}-{revision}.zip")))
}

#[test]
fn googles_programs_arrive_where_its_tools_expect_them() {
    use std::os::unix::fs::PermissionsExt;
    let m = Mac::new("store-tools");
    let zip = |v: &str| zipped(&format!("emulator-{v}"), &[("emulator/emulator", b"program" as &[u8]), ("emulator/lib/x", v.as_bytes()), ("emulator/source.properties", format!("Pkg.Revision={v}\nPkg.Path=emulator\n").as_bytes())]);
    let adb = zipped("adb", &[("platform-tools/adb", b"adb"), ("platform-tools/source.properties", b"Pkg.Revision=37.0.3\n")]);
    m.google.tools(&[program(EMULATOR, "38.0.1", 2, &zip("38.0.1")), program(EMULATOR, "37.3.10", 0, &zip("37.3.10")), program(EMULATOR, "37.3.9", 0, &zip("37.3.10")), program(ADB, "37.0.3", 0, &adb), program("cmdline-tools;latest", "1.0", 0, b"")].concat());
    m.google.has("emulator-37.3.10.zip", zip("37.3.10"));
    m.google.has("platform-tools-37.0.3.zip", adb);
    let s = m.shop();
    assert_eq!(s.tools.iter().map(|o| (o.path.as_str(), o.revision.as_str())).collect::<Vec<_>>(), [(EMULATOR, "37.3.10"), (ADB, "37.0.3"), (GRAPHICS, "")]);
    let l = s.licences.iter().find(|l| l.id == GRAPHICS).unwrap();
    assert!(l.text.contains("The ANGLE Project") && l.text.contains("first line"), "both");
    // On a Mac with no SDK at all.
    fs::remove_dir_all(&m.sdk).unwrap();
    assert!(missing(Some(&m.sdk)).contains(&EMULATOR.to_owned()));
    let stop = AtomicBool::new(false);
    for o in &s.tools[..2] { get(&m.sdk, o, &|| None, &stop, &|_| {}).unwrap(); }
    let main = m.sdk.join("emulator/emulator");
    assert!(main.metadata().unwrap().permissions().mode() & 0o400 != 0 && m.sdk.join("platform-tools/adb").is_file() && m.tidy());
    assert_eq!(revision(&m.sdk.join("emulator")).as_deref(), Some("37.3.10"));
    let raw = fs::read_to_string(m.sdk.join("emulator/package.xml")).unwrap();
    assert!(raw.contains(r#"localPackage path="emulator""#) && raw.contains("generic:genericDetailsType"));
    // A newer one takes its place, but not under a running device.
    let new = zip("37.4.0");
    m.google.tools(&program(EMULATOR, "37.4.0", 0, &new));
    m.google.has("emulator-37.4.0.zip", new);
    fs::remove_dir_all(&m.cache).unwrap();
    let o = m.shop().tools.remove(0);
    assert!(why(get(&m.sdk, &o, &|| Some("Pixel".into()), &stop, &|_| {})).contains("Pixel is running"));
    get(&m.sdk, &o, &|| None, &stop, &|_| {}).unwrap();
    assert_eq!((fs::read_to_string(m.sdk.join("emulator/lib/x")).unwrap().as_str(), folders(&m.sdk)), ("37.4.0", vec!["emulator".into(), "platform-tools".into(), "system-images".into()]));
    // What broke off is told by its name.
    fs::create_dir_all(m.images().join(WAY)).unwrap();
    fs::write(m.images().join(WAY).join(part_name(&o)), "half").unwrap();
    assert_eq!(m.held().parts.iter().map(|p| (p.path.as_str(), p.have)).collect::<Vec<_>>(), [(EMULATOR, 4)]);
    discard(&m.images(), EMULATOR).unwrap();
    assert!(m.held().parts.is_empty());
}

/// `tar` says a line for each file that it could not write, and a pipe holds 64 KB.
#[test]
fn a_program_with_much_to_say_is_heard_to_the_end() {
    let (to, from) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let lock = File::create(scratch("store-says").join("lock")).unwrap();
        let mut c = Command::new("/bin/sh");
        c.args(["-c", "head -c 300000 /dev/zero | tr '\\0' '\\n' >&2; echo 'x: No space left on device' >&2; exit 1"]);
        to.send(run(&mut c, &lock, &AtomicBool::new(false))).ok();
    });
    let said = from.recv_timeout(Duration::from_secs(10)).expect("it ends");
    assert_eq!(why(said.map(drop)), "The disk is full. What has arrived is kept.");
}

/// This app can be ended while `tar` unpacks, which goes on by itself.
#[test]
fn a_program_that_outlives_this_app_keeps_the_others_waiting() {
    let way = scratch("store-outlives");
    let go = AtomicBool::new(false);
    let lock = turn(&way, &go, &|_| {}).unwrap();
    // What it was given to read, kept by one that goes on.
    run(Command::new("/bin/sh").args(["-c", "exec 3<&0; sleep 2 >/dev/null 2>&1 &"]), &lock, &go).unwrap();
    drop(lock);
    let begun = Instant::now();
    turn(&way, &go, &|_| {}).unwrap();
    assert!(begun.elapsed() > Duration::from_secs(1), "{:?}", begun.elapsed());
}

#[test]
fn a_download_that_always_begins_again_gives_up() {
    let m = Mac::new("store-again");
    let o = m.offer();
    // It can neither send it whole nor go on in the middle.
    m.google.is(Moods { breaks: Some((25_000, u32::MAX)), no_ranges: true, ..Moods::default() });
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        let t = s.spawn(|| get(&m.sdk, &o, &|| None, &stop, &|_| {}));
        let until = Instant::now() + Duration::from_secs(20);
        while !t.is_finished() && Instant::now() < until { std::thread::sleep(Duration::from_millis(50)); }
        stop.store(true, Ordering::Relaxed);
        assert!(why(t.join().unwrap()).starts_with("The download broke off: "));
    });
}

#[test]
fn no_more_is_kept_than_was_listed() {
    let m = Mac::new("store-longer");
    let o = Offer { bytes: 10_000, ..m.offer() };
    let file = m.cache.join("part");
    stretch(&file, 0, &o, &AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!(fs::metadata(&file).unwrap().len(), 10_001, "enough to tell that it is another file");
}

#[test]
fn what_another_copy_of_this_app_has_got_is_not_loaded_again() {
    let m = Mac::new("store-twice");
    let o = m.offer();
    m.get(&o).unwrap();
    m.google.asked();
    m.get(&o).unwrap();
    assert!(m.google.asked().is_empty() && m.tidy() && m.held().versions[0].whole);
    // Without its image it is none.
    fs::remove_file(m.images().join(A5).join("system.img")).unwrap();
    m.get(&o).unwrap();
    assert!(m.held().versions[0].whole);
}

/// Gets Google's emulator and `adb` into `VANGI_REAL_GET`.
#[test]
#[ignore = "loads 440 MB from Google"]
fn real_tools() {
    let sdk = PathBuf::from(std::env::var_os("VANGI_REAL_GET").expect("a folder"));
    let s = shop(&sdk, &sdk.join("cache"), GOOGLE).unwrap();
    for o in s.tools.iter().filter(|o| o.path != GRAPHICS) {
        let begun = Instant::now();
        get(&sdk, o, &|| None, &AtomicBool::new(false), &|_| {}).unwrap();
        println!("{} {} after {:?}", o.path, o.revision, begun.elapsed());
    }
}

/// Gets a version from Google into `VANGI_REAL_GET`, a folder for an SDK. `VANGI_REAL_WHICH` names another
/// than the smallest. Reads the licences of the SDK of this Mac, and nothing else of it.
#[test]
#[ignore = "loads 200 MB from Google"]
fn real_get() {
    let sdk = PathBuf::from(std::env::var_os("VANGI_REAL_GET").expect("a folder"));
    let which = std::env::var("VANGI_REAL_WHICH").unwrap_or(A5.into());
    fs::create_dir_all(sdk.join("system-images")).unwrap();
    let s = shop(&sdk, &sdk.join("cache"), GOOGLE).unwrap();
    println!("{} offers, {} without the special ones, licences {:?}", s.offers.len(), s.offers.iter().filter(|o| !o.special).count(), s.licences.iter().map(|l| (&l.id, l.text.len())).collect::<Vec<_>>());
    if let Some(mine) = virt::sdk() { for l in &s.licences { println!("{}: agreed to on this Mac: {}", l.id, agreed(&mine, l)); } }
    let o = s.offers.iter().find(|o| o.path == which).expect("Google has it");
    let begun = Instant::now();
    let last = Mutex::new(None);
    get(&sdk, o, &|| None, &AtomicBool::new(false), &|s| { let mut l = last.lock().unwrap(); if *l != Some(std::mem::discriminant(&s)) { println!("{:.1} s {s:?}", begun.elapsed().as_secs_f32()); } *l = Some(std::mem::discriminant(&s)); }).unwrap();
    let h = disk::read(Some(&sdk), None);
    println!("{:.1} s there: {:?}", begun.elapsed().as_secs_f32(), h.versions);
    assert!(h.versions.iter().any(|v| v.path == which && v.whole && v.revision.as_ref() == Some(&o.revision)) && h.parts.is_empty());
}
