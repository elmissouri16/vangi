use std::path::PathBuf;

use super::*;
use crate::emulator::disk::{self, What};
use crate::tests::scratch;

const A14: &str = "android-34/google_apis_playstore/arm64-v8a";

fn home(name: &str) -> PathBuf { let d = scratch(name).join("avd"); fs::create_dir_all(&d).unwrap(); d }
fn config(home: &Path, id: &str) -> String { fs::read_to_string(home.join(format!("{id}.avd/config.ini"))).unwrap() }

#[test]
fn a_device_is_made_and_read_back() {
    let h = home("make-new");
    let want = Setup { name: " My phone, für Tests! ".into(), keyboard: false, sound: false, ram: 2048, quick: false, ..Setup::new(A14.into()) };
    let id = make(&h, &want).unwrap();
    assert_eq!(id, "My_phone_f_r_Tests");
    let (got, fresh) = read(&h, None, &id).unwrap();
    assert_eq!((got, fresh), (Setup { name: want.name.trim().into(), ..want.clone() }, true));
    let c = config(&h, &id);
    for l in ["avd.ini.displayname=My phone, für Tests!", "image.sysdir.1=system-images/android-34/google_apis_playstore/arm64-v8a/", "hw.lcd.width=1080", "hw.ramSize=2048", "disk.dataPartition.size=6144M", "PlayStore.enabled=yes",
        "hw.cpu.arch=arm64", "hw.device.name=pixel_9", "hw.device.manufacturer=Google", "fastboot.forceColdBoot=yes", "tag.id=google_apis_playstore"] { assert!(c.lines().any(|x| x == l), "{l}: {c}"); }
    assert_eq!(fs::read_to_string(h.join(format!("{id}.ini"))).unwrap(), format!("avd.ini.encoding=UTF-8\npath={}\npath.rel=avd/{id}.avd\ntarget=android-34\n", h.join(format!("{id}.avd")).display()));
    // As the rest of the app sees it.
    let d = disk::read(None, Some(&h)).devices.remove(0);
    assert_eq!((d.name.as_str(), d.android.as_str(), d.needs), ("My phone, für Tests!", "Android 14", vec![A14.to_owned()]));
}

#[test]
fn names_and_ids_do_not_clash() {
    let h = home("make-names");
    // The same as its id: it still has a name.
    let one = Setup { name: "tests".into(), ..Setup::new("android-34/aosp_atd/arm64-v8a".into()) };
    assert_eq!(make(&h, &one).unwrap(), "tests");
    assert!(virt::read(&h)[0].named && virt::read(&h)[0].name == "tests" && virt::read(&h)[0].bare);
    assert!(make(&h, &Setup { name: "Tests".into(), ..one.clone() }).unwrap_err().contains("already"));
    assert_eq!(make(&h, &Setup { name: "tests!".into(), ..one.clone() }).unwrap(), "tests_2");
    // A folder without its file is not written into.
    fs::create_dir(h.join("Other.avd")).unwrap();
    assert_eq!(make(&h, &Setup { name: "other".into(), ..one.clone() }).unwrap(), "other_2");
    assert_eq!(make(&h, &Setup { name: "هاتف".into(), ..one }).unwrap(), "Device");
    assert_eq!([free_name("A", &[]), free_name("A", &["a", "A (2)"])], ["A", "A (3)"]);
}

#[test]
fn what_cannot_be_is_said() {
    let h = home("make-wrong");
    let ok = Setup::new(A14.into());
    for (bad, why) in [(Setup { name: " ".into(), ..ok.clone() }, "name"), (Setup { name: "a\nhw.ramSize=1".into(), ..ok.clone() }, "name"), (Setup { version: String::new(), ..ok.clone() }, "Android version"), (Setup { version: "../a/b".into(), ..ok.clone() }, "Android version"),
        (Setup { size: (100, 2000), ..ok.clone() }, "screen"), (Setup { dpi: 9, ..ok.clone() }, "density")] {
        assert!(make(&h, &bad).unwrap_err().contains(why), "{bad:?}");
    }
    assert_eq!(fs::read_dir(&h).unwrap().count(), 0);
}

/// As Android Studio and scripts write them.
#[test]
fn a_change_touches_only_what_it_is_about() {
    let h = home("make-change");
    let id = make(&h, &Setup::new(A14.into())).unwrap();
    let file = h.join("Pixel_9.avd/config.ini");
    let raw = "avd.ini.displayname = Work\nhw.ramSize = 2G\nhw.lcd.width=1080\nhw.lcd.height = 2424\nhw.lcd.density=420\nhw.device.name=pixel_9\nhw.device.hash2=MD5:1\nskin.name=pixel_9\nskin.path=/x/skins/pixel_9\n\n# mine\nhw.camera.back=virtualscene\ndisk.dataPartition.size=6442450944\nhw.keyboard=true\nimage.sysdir.1=system-images/android-34/google_apis_playstore/arm64-v8a/\ntarget=android-34\nmy.own=1\n";
    fs::write(&file, raw).unwrap();
    let (old, _) = read(&h, None, &id).unwrap();
    assert_eq!((old.ram, old.storage, old.keyboard, (old.front, old.back) == (Eye::None, Eye::Drawn), old.sound, old.quick, old.cores), (2048, 6144, true, true, true, true, 2));
    change(&h, None, &id, &old, &old).unwrap();
    assert_eq!(config(&h, &id), raw);
    change(&h, None, &id, &old, &Setup { ram: 4096, cores: 6, ..old.clone() }).unwrap();
    assert_eq!(config(&h, &id), raw.replace("hw.ramSize = 2G", "hw.ramSize=4096") + "hw.cpu.ncore=6\n");
    // Another screen: the frame of the old one goes.
    let (old, _) = read(&h, None, &id).unwrap();
    let mut new = old.clone();
    new.like(&MODELS[1]);
    change(&h, None, &id, &old, &new).unwrap();
    let c = config(&h, &id);
    assert!(!c.contains("skin.") && !c.contains("hash2") && c.contains("hw.device.name=pixel_9_pro\n") && c.contains("hw.lcd.width=1280\n") && c.contains("virtualscene") && c.contains("# mine\n") && c.contains("my.own=1\n"), "{c}");
    assert_eq!(read(&h, None, &id).unwrap().0, new);
    let own = Setup { model: None, size: (800, 600), ..new.clone() };
    change(&h, None, &id, &new, &own).unwrap();
    assert!(!config(&h, &id).contains("hw.device.name") && read(&h, None, &id).unwrap().0 == own);
}

#[test]
fn each_camera_is_set_for_itself() {
    let h = home("make-cameras");
    let id = make(&h, &Setup::new(A14.into())).unwrap();
    let dir = h.join("Pixel_9.avd");
    let scene = || fs::read_to_string(dir.join(camera::FILE)).ok();
    let set = |back: &str, front: &str, to: fn(&mut Setup)| {
        fs::write(dir.join("config.ini"), format!("hw.camera.back={back}\nhw.camera.front={front}\nhw.ramSize=2048\nimage.sysdir.1=system-images/{A14}/\n")).unwrap();
        let (old, _) = read(&h, None, &id).unwrap();
        let mut new = Setup { ram: 4096, ..old.clone() };
        to(&mut new);
        change(&h, None, &id, &old, &new).unwrap();
        let c = config(&h, &id);
        let now = read(&h, None, &id).unwrap().0;
        assert_eq!((now.front, now.back), (new.front, new.back), "{c}");
        [value(&c, "hw.camera.back").unwrap(), value(&c, "hw.camera.front").unwrap()].join(" ")
    };
    // As Android Studio can set it: left alone until another is chosen.
    assert_eq!(set("webcam1", "none", |_| ()), "webcam1 none");
    assert_eq!(set("webcam1", "webcam0", |_| ()), "webcam1 webcam0");
    assert_eq!(set("webcam1", "emulated", |n| n.back = Eye::Drawn), "emulated emulated");
    assert_eq!(set("virtualscene", "none", |n| n.front = Eye::Mac), "virtualscene webcam0");
    // A scene that is something else is no camera of the Mac.
    fs::write(dir.join(camera::FILE), "version = 1\nscene.mode = image\nbackground.enabled=true\n").unwrap();
    assert_eq!(set("environment", "none", |n| { assert_eq!(n.back, Eye::Drawn); n.back = Eye::Mac }), "webcam0 none");
    assert!(scene().unwrap().contains("image"));
    // Both at once: the back one gets it by way of the scene, and the rest of that stays.
    assert_eq!(set("emulated", "webcam0", |n| n.back = Eye::Mac), "environment webcam0");
    assert_eq!(scene().unwrap(), "version = 1\nbackground.enabled=true\nscene.mode=webcam\n");
    assert_eq!(set("environment", "webcam0", |n| n.front = Eye::None), "webcam0 none");
    let both = make(&h, &Setup { name: "Both".into(), front: Eye::Mac, back: Eye::Mac, ..Setup::new(A14.into()) }).unwrap();
    assert_eq!(fs::read_to_string(h.join(format!("{both}.avd/environment.ini"))).unwrap(), "version=1\nscene.mode=webcam\n");
    assert!(read(&h, None, &both).unwrap().0.sees());
}

#[test]
fn a_new_android_only_while_there_is_nothing_in_it() {
    let h = home("make-android");
    let id = make(&h, &Setup::new(A14.into())).unwrap();
    let (old, _) = read(&h, None, &id).unwrap();
    let new = Setup { version: "android-37.2/default/arm64-v8a".into(), storage: 8192, ..old.clone() };
    change(&h, None, &id, &old, &new).unwrap();
    assert!(fs::read_to_string(h.join("Pixel_9.ini")).unwrap().contains("target=android-37.2\n") && config(&h, &id).contains("PlayStore.enabled=no\n"));
    // It is started, and has something to lose.
    let dir = h.join("Pixel_9.avd");
    for f in ["userdata-qemu.img", "userdata-qemu.img.qcow2", "cache.img", "hardware-qemu.ini", "sdcard.img", "userdata.img", "emulator-user.ini"] { fs::write(dir.join(f), "x").unwrap(); }
    fs::create_dir_all(dir.join("snapshots/default_boot")).unwrap();
    assert!(!read(&h, None, &id).unwrap().1);
    assert!(change(&h, None, &id, &new, &old).unwrap_err().contains("Erase its data"));
    change(&h, None, &id, &new, &Setup { name: "Mine".into(), ..new.clone() }).unwrap();
    // Not while it runs.
    let erase = |open: &[PathBuf]| disk::delete(None, Some(&h), &What::Data(id.clone()), open);
    assert!(erase(std::slice::from_ref(&dir)).unwrap_err().contains("running"));
    erase(&[]).unwrap();
    let mut left: Vec<String> = fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    left.sort();
    assert_eq!(left, ["config.ini", "emulator-user.ini", "sdcard.img", "userdata.img"]);
    assert_eq!(fs::read_dir(&h).unwrap().count(), 2, "nothing is left beside it");
    let (now, fresh) = read(&h, None, &id).unwrap();
    assert!(fresh && now.name == "Mine");
    change(&h, None, &id, &now, &Setup { name: "Mine".into(), ..old }).unwrap();
}

#[test]
fn each_android_gets_what_it_needs() {
    assert_eq!(["android-21/a/b", "android-26/a/b", "android-33-ext4/a/b", "android-36.1/a/b", "android-37.2/a/b", "android-canary-20261209/a/b"].map(least), [(1024, 1024), (1536, 6144), (2048, 6144), (2560, 6144), (4096, 6144), (4096, 6144)]);
    let s = Setup { ram: 2048, storage: 0, ..Setup::new("android-37.2/a/b".into()) }.raised();
    assert_eq!((s.ram, s.storage), (4096, 0));
}

#[test]
fn lengths_are_read_as_they_are_written() {
    assert_eq!([mb("2G", 1), mb("1536M", 1), mb("512 MB", 1), mb("1907", 1 << 20), mb("6442450944", 1), mb("819200K", 1), mb("", 1), mb("much", 1)], [2048, 1536, 512, 1907, 6144, 800, 0, 0]);
}

/// Makes a device, starts it, changes it, erases it and deletes it. `ANDROID_HOME` is an SDK with the version
/// `APKSIM_UI_REAL_WHICH`, `ANDROID_AVD_HOME` a folder for this alone.
#[test]
#[ignore = "starts Google's emulator four times"]
fn real_make() {
    use crate::emulator::{Emulators, fleet::Fleet};
    use crate::ctl::Backend;
    use std::time::{Duration, Instant};
    let h = PathBuf::from(std::env::var_os("ANDROID_AVD_HOME").expect("set ANDROID_AVD_HOME: the user's own devices are not for this"));
    let which = std::env::var("APKSIM_UI_REAL_WHICH").expect("set APKSIM_UI_REAL_WHICH");
    let (f, adb, e) = (Fleet::new(), crate::manage::adb::server(), Emulators::default());
    let name = format!("Real {}", which.split('/').next().unwrap());
    let set = Setup { name: name.clone(), sound: false, ram: 5120, ..Setup::new(which.clone()) };
    let id = f.make(&set).unwrap();
    let dir = h.join(format!("{id}.avd"));
    let up = |what: &str| {
        let t = Instant::now();
        let died = std::sync::Arc::new(std::sync::Mutex::new(None));
        let d = died.clone();
        f.start_virtual(&id, Box::new(move |why| *d.lock().unwrap() = Some(why))).unwrap();
        let port = loop {
            if let Some(why) = died.lock().unwrap().take() { panic!("{what}: {why}"); }
            assert!(t.elapsed() < Duration::from_secs(150), "{what}: it does not start");
            if let Some(i) = e.instances().iter().find(|i| i.dir == dir) { if e.look(i.port).is_some_and(|d| !d.booting) { break i.port; } }
            std::thread::sleep(Duration::from_millis(100));
        };
        println!("{what}: up after {:.1} s", t.elapsed().as_secs_f32());
        crate::manage::adb::reach(adb, port).unwrap();
        let sh = |l: &str| crate::manage::adb::shell(adb, port, l).unwrap_or_else(|e| e).trim().replace('\n', " | ");
        let facts = [("sdk", "getprop ro.build.version.sdk"), ("size", "wm size"), ("dpi", "wm density"), ("ram", "grep MemTotal /proc/meminfo"), ("cores", "ls -d /sys/devices/system/cpu/cpu[0-9]*"), ("data", "df /data"),
            ("uptime", "cat /proc/uptime"), ("cameras", "dumpsys media.camera | grep -i 'Number of camera devices'")].map(|(k, l)| (k, sh(l)));
        for (k, v) in &facts { println!("  {k}: {v}"); }
        (port, facts.map(|f| f.1))
    };
    let down = |port: u16| {
        let t = Instant::now();
        e.command(port, "quit").ok();
        while disk::read(None, Some(&h)).devices.iter().any(|d| d.id == id && d.running) { assert!(t.elapsed() < Duration::from_secs(60), "it does not quit"); std::thread::sleep(Duration::from_millis(100)); }
        println!("  quit after {:.1} s, {} MB on the disk", t.elapsed().as_secs_f32(), disk::read(None, Some(&h)).devices.iter().find(|d| d.id == id).unwrap().bytes / 1_000_000);
    };
    let (port, a) = up("new");
    assert!(a[1].contains("1080x2424") && a[2].contains("420") && a[4].matches("/cpu/cpu").count() == 4, "{a:?}");
    let before = config(&h, &id);
    down(port);
    assert_eq!(config(&h, &id), before, "the emulator leaves it as it is");
    let (port, _) = up("again");
    down(port);
    let (old, fresh) = f.setup(&id).unwrap();
    assert!(!fresh && old == set);
    let mut new = Setup { ram: 4096, cores: 2, keyboard: false, front: Eye::None, back: Eye::None, model: None, size: (1200, 1920), dpi: 320, ..old.clone() };
    f.change(&id, &old, &new).unwrap();
    let (port, b) = up("changed");
    assert!(b[1].contains("1200x1920") && b[2].contains("320") && b[4].matches("/cpu/cpu").count() == 2 && b[3] != a[3], "{b:?}");
    down(port);
    f.delete(&What::Data(id.clone())).unwrap();
    let (old, fresh) = f.setup(&id).unwrap();
    assert!(fresh && old == new);
    new.storage = 8192;
    f.change(&id, &old, &new).unwrap();
    let (port, _) = up("erased, 8 GB");
    down(port);
    f.delete(&What::Device(id.clone())).unwrap();
    assert!(!dir.exists() && !h.join(format!("{id}.ini")).exists());
}

/// A device set to the Mac's camera, started from a terminal: that may not ask for it, so its picture is made up. Makes it in
/// `ANDROID_AVD_HOME`, a folder for this alone, and leaves it running.
#[test]
#[ignore = "starts Google's emulator"]
fn real_start_without_the_camera() {
    use crate::ctl::Backend;
    use std::time::{Duration, Instant};
    let h = PathBuf::from(std::env::var_os("ANDROID_AVD_HOME").expect("a folder"));
    assert!(super::super::camera::access(false) != super::super::camera::Access::Yes, "this one may use it");
    let f = crate::emulator::fleet::Fleet::new();
    let set = Setup { name: "Camera Test".into(), sound: false, front: Eye::Mac, back: Eye::Mac, ..Setup::new(std::env::var("APKSIM_UI_REAL_WHICH").expect("set APKSIM_UI_REAL_WHICH")) };
    let id = f.make(&set).unwrap();
    let why = f.start_virtual(&id, Box::new(|why| println!("ended: {why}"))).unwrap();
    println!("{why:?}");
    assert!(why.is_some());
    let begun = Instant::now();
    while !fs::read_to_string(h.join(format!("{id}.avd/hardware-qemu.ini"))).is_ok_and(|c| { println!("{:?} {:?}", value(&c, "hw.camera.front"), value(&c, "hw.camera.back")); value(&c, "hw.camera.front").as_deref() == Some("emulated") }) {
        assert!(begun.elapsed() < Duration::from_secs(40));
        std::thread::sleep(Duration::from_millis(500));
    }
}
