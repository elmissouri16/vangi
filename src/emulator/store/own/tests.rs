use std::sync::Mutex;

use super::super::tests::{Google, Moods};
use super::super::{WAY, parts};
use super::*;
use crate::tests::scratch;

/// An apksim that only says its version, packed as a release is.
fn packed(home: &Path, revision: &str, says: &str) -> Vec<u8> {
    let name = format!("apksim-{revision}-macos-arm64");
    let root = home.join("in").join(&name);
    fs::create_dir_all(root.join("work/jre")).unwrap();
    fs::write(root.join("work/release"), format!("{says}\n")).unwrap();
    // So that there is something to load.
    fs::write(root.join("work/noise"), (0..60_000u32).flat_map(|i| i.wrapping_mul(2_654_435_761).to_le_bytes()).collect::<Vec<u8>>()).unwrap();
    std::os::unix::fs::symlink("noise", root.join("work/jre/link")).unwrap();
    put(&root);
    let to = home.join(format!("{revision}.tar.gz"));
    assert!(Command::new("/usr/bin/tar").arg("-czf").arg(&to).arg("-C").arg(home.join("in")).arg(&name).status().unwrap().success());
    fs::read(to).unwrap()
}

fn put(root: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::create_dir_all(root.join("work")).unwrap();
    // It has to be a shell of its own, or the list of processes would name `sleep` alone.
    fs::write(root.join("apksim"), "#!/bin/sh\n[ \"$1\" = wait ] && { sleep 30; exit; }\ncat \"$(dirname \"$0\")/work/release\"\n").unwrap();
    fs::set_permissions(root.join("apksim"), fs::Permissions::from_mode(0o755)).unwrap();
}

struct Mac { home: PathBuf, dir: PathBuf, hub: Google }

impl Mac {
    fn new(name: &str) -> Mac { let home = scratch(&format!("own-{name}")); Mac { dir: home.join("Application Support/apksim"), hub: Google::new(), home } }
    /// Puts a release on the made-up GitHub.
    fn offers(&self, revision: &str, says: &str) -> Offer {
        let body = packed(&self.home, revision, says);
        let file = self.home.join(format!("{revision}.tar.gz"));
        let sum = Command::new("/usr/bin/shasum").args(["-a", "256"]).arg(&file).output().unwrap();
        let name = format!("{revision}/apksim.tar.gz");
        let pin = format!("# a note\nRELEASE={revision}\nURL={}{name}\nBYTES={}\nSHA256={}\n", self.hub.base, body.len(), String::from_utf8_lossy(&sum.stdout).split(' ').next().unwrap());
        self.hub.has(&name, body);
        read(&pin).unwrap()
    }
    fn get(&self, o: &Offer) -> Result<(), Ended> { get(&self.dir, o, &AtomicBool::new(false), &|_| {}) }
    fn tidy(&self) -> bool { !self.dir.join(WAY).exists() }
}

impl Drop for Mac { fn drop(&mut self) { fs::remove_dir_all(&self.home).ok(); } }

#[test]
fn the_release_is_named_in_full() {
    let o = offer();
    assert!(o.url.starts_with("https://github.com/aglose/apksim/") && o.url.contains(&format!("/v{0}/apksim-{0}-", o.revision)), "{o:?}");
    assert!(o.bytes > 300_000_000 && o.hash.bytes().all(|b| b.is_ascii_hexdigit()) && o.tool() && o.title() == "apksim" && o.licence.is_empty());
    assert!(read("RELEASE=1.0\nURL=https://x/\nBYTES=1\nSHA256=abc").is_none(), "half a hash is none");
}

#[test]
fn it_arrives_and_is_used() {
    let m = Mac::new("arrives");
    assert_eq!(newest(&m.dir), None);
    let o = m.offers("0.109.0", "0.109.0");
    let steps = Mutex::new(vec![]);
    get(&m.dir, &o, &AtomicBool::new(false), &|s| steps.lock().unwrap().push(s)).unwrap();
    assert_eq!(steps.lock().unwrap().iter().filter(|s| !matches!(s, Step::Loading { .. })).collect::<Vec<_>>(), [&Step::Waiting, &Step::Checking, &Step::Unpacking]);
    let program = newest(&m.dir).unwrap();
    assert_eq!(program, m.dir.join("0.109.0/apksim"));
    assert_eq!(Command::new(&program).output().unwrap().stdout, b"0.109.0\n");
    assert!(m.tidy() && fs::read_link(m.dir.join("0.109.0/work/jre/link")).is_ok());
    let h = here(Some(&m.dir), &program).unwrap();
    assert_eq!((h.release.as_str(), h.from), ("0.109.0", "Loaded by this app"));
    assert!(h.bytes >= 240_000);
    // Once is enough.
    m.hub.asked();
    m.get(&o).unwrap();
    assert!(m.hub.asked().is_empty() && m.tidy());
}

#[test]
fn a_broken_line_is_gone_on_with() {
    let m = Mac::new("breaks");
    let o = m.offers("0.109.0", "0.109.0");
    m.hub.is(Moods { breaks: Some((50_000, 100)), ..Moods::default() });
    m.get(&o).unwrap();
    let asked = m.hub.asked();
    assert!(asked.len() > 2 && asked[1].ends_with(" 50000"), "{asked:?}");
    assert!(newest(&m.dir).is_some());
}

#[test]
fn a_stop_keeps_what_has_arrived() {
    let m = Mac::new("stop");
    let o = m.offers("0.109.0", "0.109.0");
    m.hub.is(Moods { slow: true, ..Moods::default() });
    let stop = AtomicBool::new(false);
    assert_eq!(get(&m.dir, &o, &stop, &|s| if matches!(s, Step::Loading { have, .. } if have > 10_000) { stop.store(true, Ordering::Relaxed); }), Err(None));
    let all = parts(&m.dir);
    assert!(newest(&m.dir).is_none() && all.len() == 1 && all[0].path == APKSIM && all[0].have > 10_000 && all[0].all == o.bytes, "{all:?}");
    super::super::discard(&m.dir, APKSIM).unwrap();
    assert!(parts(&m.dir).is_empty());
}

#[test]
fn a_wrong_file_is_never_unpacked() {
    let m = Mac::new("wrong");
    let o = m.offers("0.109.0", "0.109.0");
    // Of the right length, with one byte changed.
    let mut body = fs::read(m.home.join("0.109.0.tar.gz")).unwrap();
    body[100] ^= 1;
    m.hub.has("0.109.0/apksim.tar.gz", body);
    let steps = Mutex::new(vec![]);
    let why = get(&m.dir, &o, &AtomicBool::new(false), &|s| steps.lock().unwrap().push(s)).unwrap_err().unwrap();
    assert!(why.contains("not the apksim that this app expects"), "{why}");
    assert!(!steps.lock().unwrap().contains(&Step::Unpacking) && newest(&m.dir).is_none() && m.tidy() && parts(&m.dir).is_empty());
    // Not there at all.
    let gone = Offer { url: format!("{}nothing", m.hub.base), ..o };
    let why = m.get(&gone).unwrap_err().unwrap();
    assert!(why.starts_with("GitHub does not have it there"), "{why}");
    // No network: nothing has arrived, so there is nothing to go on with.
    let off = Offer { url: "http://127.0.0.1:9/x".into(), ..gone };
    let why = m.get(&off).unwrap_err().unwrap();
    assert!(why.starts_with("The download did not begin: ") && parts(&m.dir).is_empty(), "{why}");
    // The right file, which is not what it is said to be.
    let why = m.get(&m.offers("0.110.0", "0.99.0")).unwrap_err().unwrap();
    assert!(why.contains("holds no apksim 0.110.0") && newest(&m.dir).is_none(), "{why}");
}

#[test]
fn half_of_one_is_replaced() {
    let m = Mac::new("half");
    fs::create_dir_all(m.dir.join("0.109.0/work")).unwrap();
    assert_eq!(newest(&m.dir), None);
    m.get(&m.offers("0.109.0", "0.109.0")).unwrap();
    assert!(newest(&m.dir).is_some());
}

#[test]
fn old_ones_go_once_nothing_runs_from_them() {
    let m = Mac::new("old");
    for v in ["0.9.0", "0.108.0", "0.109.0", "0.111.0"] { put(&m.dir.join(v)); fs::write(m.dir.join(v).join("work/release"), v).unwrap(); }
    // As numbers: 9 is before 108.
    assert_eq!(newest(&m.dir).unwrap(), m.dir.join("0.111.0/apksim"));
    let mut runs = Command::new(m.dir.join("0.108.0/apksim")).arg("wait").spawn().unwrap();
    std::thread::sleep(std::time::Duration::from_millis(300));
    let used = m.dir.join("0.109.0/apksim");
    tidy(&m.dir, &used);
    assert_eq!(folders(&m.dir), ["0.108.0", "0.109.0", "0.111.0"], "one runs, and newer ones are none of its business");
    runs.kill().unwrap();
    runs.wait().unwrap();
    tidy(&m.dir, &used);
    assert_eq!(folders(&m.dir), ["0.109.0", "0.111.0"]);
    // A build of one's own does not say how new it is.
    fs::remove_file(m.dir.join("0.111.0/work/release")).unwrap();
    tidy(&m.dir, &m.dir.join("0.111.0/apksim"));
    assert_eq!(folders(&m.dir).len(), 2);
}

/// Loads the real one, 320 MB, into a folder of its own: `OWN=folder cargo test real_apksim_arrives -- --ignored`.
#[test]
#[ignore]
fn real_apksim_arrives() {
    let dir = PathBuf::from(std::env::var_os("OWN").expect("OWN"));
    let last = Mutex::new(None);
    let begun = std::time::Instant::now();
    get(&dir, offer(), &AtomicBool::new(false), &|s| { let mut l = last.lock().unwrap(); if l.is_none_or(|l| std::mem::discriminant(&l) != std::mem::discriminant(&s)) { println!("{:?} {s:?}", begun.elapsed()); } *l = Some(s); }).unwrap();
    println!("{:?} done", begun.elapsed());
    let program = newest(&dir).unwrap();
    let said = Command::new(&program).arg("--version").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&said.stdout).trim(), format!("apksim {}", offer().revision));
}
