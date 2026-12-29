use std::os::unix::fs::symlink;
use std::time::SystemTime;

use super::*;
use crate::emulator::disk::What;
use crate::tests::scratch;

struct Mac { sdk: PathBuf, home: PathBuf }

impl Mac {
    fn new(name: &str) -> Mac {
        let root = fs::canonicalize(scratch(name)).unwrap();
        let m = Mac { sdk: root.join("sdk"), home: root.join("avd") };
        for d in [m.images(), m.home.clone()] { fs::create_dir_all(d).unwrap(); }
        m
    }
    fn images(&self) -> PathBuf { self.sdk.join("system-images") }
    fn emulator(&self, name: &str, revision: &str, package: bool) -> PathBuf {
        let dir = self.sdk.join(name);
        fs::create_dir_all(dir.join("lib")).unwrap();
        fs::write(dir.join("emulator"), vec![1; 20_000]).unwrap();
        fs::write(dir.join("source.properties"), format!("Pkg.UserSrc=false\nPkg.Revision={revision}\nPkg.Path=emulator\n")).unwrap();
        if package { fs::write(dir.join(PACKAGE), format!("<x>{revision}</x>")).unwrap(); }
        dir
    }
    fn device(&self, id: &str) -> PathBuf {
        let dir = self.home.join(format!("{id}.avd"));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("config.ini"), format!("avd.ini.displayname=My {id}\n")).unwrap();
        fs::write(dir.join("userdata-qemu.img"), vec![1; 9_000]).unwrap();
        fs::write(self.home.join(format!("{id}.ini")), format!("path={}\n", dir.display())).unwrap();
        dir
    }
    fn left(&self) -> Vec<Rest> { read(Some(&self.sdk), Some(&self.home)) }
    fn what(&self) -> Vec<Left> { self.left().into_iter().map(|r| r.what).collect() }
    /// As the window does it.
    fn delete(&self, what: &Left) -> Result<u64, String> { disk::delete(Some(&self.sdk), Some(&self.home), &What::Left(what.clone()), &[]) }
}

/// As if it had been there for an hour.
fn old(p: &Path) {
    if p.is_dir() { for e in fs::read_dir(p).unwrap() { old(&e.unwrap().path()); } }
    fs::File::open(p).unwrap().set_modified(SystemTime::now() - Duration::from_secs(3600)).unwrap();
}

#[test]
fn a_tidy_mac_has_none() {
    let m = Mac::new("left-none");
    m.emulator("emulator", "37.3.10", true);
    m.device("one");
    fs::create_dir_all(m.images().join("android-34/default/arm64-v8a")).unwrap();
    for d in ["platform-tools", ".temp", "platforms/android-34"] { fs::create_dir_all(m.sdk.join(d)).unwrap(); }
    old(&m.sdk);
    old(&m.home);
    assert_eq!(m.left(), []);
    assert_eq!(read(None, None), []);
}

#[test]
fn a_second_emulator_hands_over_what_only_it_has() {
    let m = Mac::new("left-emulator");
    let main = m.emulator("emulator", "37.3.10", false);
    let copy = m.emulator("emulator-2", "37.3.10", true);
    // None of these is one.
    m.emulator("emulator-old", "36.1.1", true);
    fs::create_dir_all(m.sdk.join("emulator-3")).unwrap();
    symlink(&main, m.sdk.join("emulator-4")).unwrap();
    let all = m.left();
    assert_eq!((all.len(), &all[0].what), (1, &Left::Emulator("emulator-2".into())));
    assert!((20_000..60_000).contains(&all[0].bytes) && all[0].is.contains("the same version") && all[0].sure.contains("gets the file"), "{all:?}");
    m.delete(&all[0].what).unwrap();
    assert!(!copy.exists() && fs::read_to_string(main.join(PACKAGE)).unwrap() == "<x>37.3.10</x>");
    assert!(main.join("emulator").is_file() && m.sdk.join("emulator-old/emulator").is_file() && m.left().is_empty());
    for name in ["emulator", "emulator-old", "emulator-4", "../avd", "system-images"] { assert!(m.delete(&Left::Emulator(name.into())).is_err(), "{name}"); }
    assert!(main.join("emulator").is_file() && m.images().is_dir());
}

#[test]
fn another_version_of_it_hands_over_nothing() {
    let m = Mac::new("left-emulator-other");
    let main = m.emulator("emulator", "36.1.1", false);
    m.emulator("emulator-2", "37.3.10", true);
    let r = &m.left()[0];
    assert!(r.is.contains("version 37.3.10; the one in use is 36.1.1") && r.sure.contains("may offer"), "{r:?}");
    m.delete(&r.what).unwrap();
    assert!(!main.join(PACKAGE).exists());
    // With none in use it is no second one.
    let m = Mac::new("left-emulator-only");
    m.emulator("emulator-2", "37.3.10", true);
    assert_eq!(m.left(), []);
}

#[test]
fn an_emulator_with_a_program_running_stays() {
    // The program below: this one, as macOS ends copies of its own.
    if std::env::var_os("VANGI_TEST_RUNS").is_some() { return std::thread::sleep(std::time::Duration::from_secs(30)); }
    let m = Mac::new("left-emulator-used");
    m.emulator("emulator", "37.3.10", true);
    let copy = m.emulator("emulator-2", "37.3.10", true);
    fs::copy(std::env::current_exe().unwrap(), copy.join("qemu-img")).unwrap();
    let mut child = std::process::Command::new(copy.join("qemu-img")).args(["--exact", "emulator::left::tests::an_emulator_with_a_program_running_stays"])
        .env("VANGI_TEST_RUNS", "1").stdout(std::process::Stdio::null()).spawn().unwrap();
    // It takes a moment to be listed by its own name.
    let begun = std::time::Instant::now();
    while !used(&copy) && begun.elapsed().as_secs() < 5 { std::thread::sleep(std::time::Duration::from_millis(5)); }
    let what = Left::Emulator("emulator-2".into());
    let why = m.delete(&what);
    child.kill().unwrap();
    child.wait().unwrap();
    assert!(why.unwrap_err().contains("running") && copy.join("emulator").is_file());
    m.delete(&what).unwrap();
}

#[test]
fn empty_folders_go_and_nothing_else_does() {
    let m = Mac::new("left-empty");
    for d in ["android-26/default", "android-26/google_apis", "android-37.2/google_apis_ps16k", "android-34/default", "android-34/aosp_atd/arm64-v8a", "android-30/google_apis"] { fs::create_dir_all(m.images().join(d)).unwrap(); }
    fs::write(m.images().join("android-30/google_apis/x"), "x").unwrap();
    let all = m.left();
    assert_eq!(all.iter().map(|r| r.what.clone()).collect::<Vec<_>>(), [Left::Folders(vec!["android-26".into(), "android-34/default".into(), "android-37.2".into()])]);
    assert_eq!(all[0].is, "For Android 8, Android 14 and Android 17, with nothing in them");
    // Something has come since: it is not what was asked about.
    fs::write(m.images().join("android-26/default/x"), "x").unwrap();
    assert!(m.delete(&all[0].what).is_err() && m.images().join("android-37.2/google_apis_ps16k").exists());
    fs::remove_file(m.images().join("android-26/default/x")).unwrap();
    assert_eq!(m.delete(&all[0].what), Ok(0));
    assert_eq!(folders(&m.images()), ["android-30", "android-34"]);
    assert!(m.images().join("android-34/aosp_atd/arm64-v8a").exists() && m.left().is_empty());
}

#[test]
fn devices_that_are_none() {
    let m = Mac::new("left-devices");
    m.device("fine");
    // Its folder is called something else, and is known by its file.
    let moved = m.device("moved");
    fs::rename(&moved, m.home.join("elsewhere.avd")).unwrap();
    fs::write(m.home.join("moved.ini"), format!("path={}\n", m.home.join("elsewhere.avd").display())).unwrap();
    m.device("no_file");
    fs::remove_file(m.home.join("no_file.ini")).unwrap();
    fs::remove_dir_all(m.device("no_folder")).unwrap();
    fs::remove_file(m.device("no_config").join("config.ini")).unwrap();
    // On a disk that is not plugged in, a file for something else, and a link.
    fs::write(m.home.join("unplugged.ini"), "path=/Volumes/Work/unplugged.avd\n").unwrap();
    fs::write(m.home.join("other.ini"), "x=1\n").unwrap();
    symlink(m.home.join("fine.avd"), m.home.join("link.avd")).unwrap();
    assert_eq!(m.left(), [], "somebody may be making them just now");
    old(&m.home);
    let all = m.left();
    assert_eq!(all.iter().map(|r| (r.what.clone(), r.name.as_str(), r.bytes > 0)).collect::<Vec<_>>(), [
        (Left::Device("no_config".into()), "no config", true), (Left::Device("no_file".into()), "My no_file", true), (Left::Device("no_folder".into()), "no folder", false)]);
    for r in &all { m.delete(&r.what).unwrap(); }
    let mut now: Vec<_> = fs::read_dir(&m.home).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    now.sort();
    assert_eq!(now, ["elsewhere.avd", "fine.avd", "fine.ini", "link.avd", "moved.ini", "other.ini", "unplugged.ini"]);
    for name in ["fine", "elsewhere", "link", "../sdk/x", ""] { assert!(m.delete(&Left::Device(name.into())).is_err(), "{name}"); }
    assert!(m.home.join("fine.avd/config.ini").is_file());
}

/// The emulator reads it all the same, so it is a device that works.
#[test]
fn a_device_whose_settings_cannot_be_read_here_is_none_of_them() {
    let m = Mac::new("left-odd");
    let dir = m.device("odd");
    fs::write(dir.join("config.ini"), b"avd.ini.displayname=T\xe9l\xe9phone\ntarget=android-34\n").unwrap();
    old(&m.home);
    assert_eq!(m.left(), []);
    assert!(m.delete(&Left::Device("odd".into())).is_err() && dir.join("userdata-qemu.img").is_file());
}

#[test]
fn a_running_one_is_none_of_them() {
    let m = Mac::new("left-running");
    let dir = m.device("runs");
    fs::remove_file(m.home.join("runs.ini")).unwrap();
    let program = m.sdk.join("qemu-system-aarch64-headless");
    symlink("/bin/sleep", &program).unwrap();
    let mut child = std::process::Command::new(&program).arg("30").spawn().unwrap();
    fs::write(dir.join("hardware-qemu.ini.lock"), child.id().to_string()).unwrap();
    old(&m.home);
    let seen = m.what();
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!((seen, m.what()), (vec![], vec![Left::Device("runs".into())]));
}

#[test]
fn googles_downloads_only_when_they_have_stopped() {
    let m = Mac::new("left-downloads");
    let file = m.sdk.join(".temp/PackageOperation01/x.zip");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, vec![1; 9_000]).unwrap();
    assert_eq!(m.what(), []);
    old(&m.sdk);
    assert_eq!(m.what(), [Left::Downloads]);
    // It goes on after all.
    fs::write(&file, vec![1; 12_000]).unwrap();
    assert!(m.delete(&Left::Downloads).is_err() && file.is_file());
    old(&m.sdk);
    assert!(m.delete(&Left::Downloads).unwrap() >= 12_000 && !m.sdk.join(".temp").exists() && m.images().is_dir());
}

#[test]
fn what_this_app_did_not_finish() {
    let m = Mac::new("left-broken");
    let way = m.images().join(".vangi-get");
    fs::create_dir_all(way.join("new/data")).unwrap();
    fs::write(way.join("new/system.img"), vec![1; 9_000]).unwrap();
    fs::write(way.join("android-30+default+arm64-v8a+900+x.part"), "part").unwrap();
    let mut gone = std::process::Command::new("/usr/bin/true").spawn().unwrap();
    gone.wait().unwrap();
    let going = |pid: u32| { let d = m.home.join(format!(".vangi-deleting-{pid}-x.avd")); fs::create_dir_all(&d).unwrap(); fs::write(d.join("x"), "x").unwrap(); d };
    let (dead, alive) = (going(gone.id()), going(std::process::id()));
    // Someone is unpacking: only the deletion is left over.
    let lock = fs::File::create(way.join("lock")).unwrap();
    lock.try_lock().unwrap();
    assert!(m.left()[0].bytes < 9_000);
    drop(lock);
    // A program that another test is just starting may hold a lock for a moment longer.
    let soon = |done: &dyn Fn() -> bool| (0..500).any(|_| done() || { std::thread::sleep(std::time::Duration::from_millis(5)); false });
    assert!(soon(&|| m.left()[0].bytes > 9_000));
    assert!(soon(&|| { m.delete(&Left::Broken).unwrap(); !way.join("new").exists() }));
    assert!(!way.join("new").exists() && !dead.exists() && alive.exists());
    assert!(way.join("android-30+default+arm64-v8a+900+x.part").is_file(), "that can go on");
    assert_eq!(m.what(), []);
}

/// Only reads.
#[test]
#[ignore = "reads this Mac's SDK and devices"]
fn real_leftovers() {
    let begun = std::time::Instant::now();
    let all = read(virt::sdk().as_deref(), virt::home().as_deref());
    println!("{:?}", begun.elapsed());
    for r in all { println!("{} · {} · {}\n   {}", r.name, r.is, crate::manage::data::human(r.bytes), r.sure); }
}

/// On clones of this Mac's emulators, in a folder of its own. Google's sdkmanager has the last word.
#[test]
#[ignore = "clones this Mac's emulators and asks sdkmanager"]
fn real_second_emulator() {
    let real = virt::sdk().unwrap();
    let m = Mac::new("left-real");
    for name in ["emulator", "emulator-2"] {
        assert!(std::process::Command::new("/bin/cp").args(["-c", "-R"]).arg(real.join(name)).arg(&m.sdk).status().unwrap().success());
    }
    let listed = || {
        let out = std::process::Command::new(real.join("cmdline-tools/latest/bin/sdkmanager")).arg(format!("--sdk_root={}", m.sdk.display())).arg("--list_installed").output().unwrap();
        format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))
    };
    let before = listed();
    println!("BEFORE\n{before}\n{:?}", m.left());
    println!("{:?}", m.delete(&Left::Emulator("emulator-2".into())));
    let after = listed();
    println!("AFTER\n{after}");
    let version = std::process::Command::new(m.sdk.join("emulator/emulator")).arg("-version").output().unwrap();
    println!("{}", String::from_utf8_lossy(&version.stdout).lines().next().unwrap_or("?"));
    assert!(before.contains("emulator-2") && !after.contains("emulator-2") && after.contains("| Android Emulator"));
    assert!(real.join("emulator-2/package.xml").is_file());
    fs::remove_dir_all(&m.sdk).unwrap();
}
