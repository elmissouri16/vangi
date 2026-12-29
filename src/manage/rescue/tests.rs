use std::collections::VecDeque;
use std::sync::Arc;

use rune::{Env, Runtime};

use super::*;
use crate::ctl::Live;
use crate::manage::launch::failure;
use crate::mock::Mock;
use crate::model::Shot;
use crate::tests::{scratch, tap, until};

/// Starts nothing and fails as told, one entry for each start.
#[derive(Default)]
struct Falls { ends: Mutex<VecDeque<Option<Failure>>>, compat: String, ran: Mutex<Vec<String>> }

impl Backend for Falls {
    fn instances(&self) -> Vec<Instance> { vec![] }
    fn command(&self, _: u16, _: &str) -> Result<String, String> { Err("none".into()) }
    fn screenshot(&self, _: &Instance) -> Result<Shot, String> { Err("none".into()) }
    fn launch(&self, _: &str) -> Result<String, String> { Err("not this way".into()) }
    fn apksim(&self, a: &[&str]) -> Result<String, String> { self.ran.lock().unwrap().push(a[0].into()); Ok(self.compat.clone()) }
    fn start(&self, args: &[String], failed: Box<dyn FnOnce(Failure) + Send>) -> Result<String, String> {
        self.ran.lock().unwrap().push(args[2..].join(" "));
        if let Some(Some(f)) = self.ends.lock().unwrap().pop_front() { failed(f); }
        Ok("Launching…".into())
    }
}

/// The real last lines of an app whose library crashes, and of one that a Mac cannot map.
const CRASH: &str = "[apksim] framework-ready          60 ms\n[apksim] exit 134: native crash: SIGSEGV in lib/arm64-v8a/libcrash.so+0x45e4\n[apksim]   siginfo: si_signo: 11 (SIGSEGV)\n[apksim]   j  android.app.Activity.performCreate(Landroid/os/Bundle;)V+3\nstatus 134\n";
const MAP: &str = "E/AndroidRuntime: FATAL EXCEPTION: main\nProcess: t.fix.moves, PID: 70815\njava.lang.UnsatisfiedLinkError: lib/arm64-v8a/libmove.so is 4 KB aligned and its writable data at 0x3000 shares a 16 KB page with its code, which macOS cannot map. Rebuild it for 16 KB pages, or launch with --move-shared-data to have apksim move the data (experimental)\n\tat t.fix.Main.onCreate(Main.java:5)\n[apksim] exit 10: the app crashed (FATAL EXCEPTION above)\n[apksim] another engine may run this app: apksim --engine droidsim APP.apk\nstatus 10\n";
const PLAIN: &str = "E/AndroidRuntime: FATAL EXCEPTION: main\nProcess: a.b, PID: 1\njava.lang.IllegalStateException: bad file\n\tat a.b(c)\n[apksim] exit 10: the app crashed (FATAL EXCEPTION above)\nstatus 10\n";

fn window(ends: &[Option<&str>], compat: &str) -> (Runtime<State>, Arc<Falls>, PathBuf) {
    let b = Arc::new(Falls { ends: Mutex::new(ends.iter().map(|e| e.and_then(|e| failure(e, true))).collect()), compat: compat.into(), ..Falls::default() });
    let mut s = State { backend: b.clone(), sync: true, auto: false, ..State::default() };
    // Tests run side by side, each with a folder of its own.
    let folder = scratch(&format!("rescue-{}", std::thread::current().name().unwrap_or("").rsplit("::").next().unwrap()));
    s.manage.folder = Some(folder.clone());
    s.manage.options.adb = adb::Mode::Off;
    let apk = folder.join("a.apk");
    fs::write(&apk, "one build").unwrap();
    s.apk = Some(apk);
    let mut rt = Runtime::new(s, crate::view::view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    (rt, b, folder)
}

fn launch(rt: &mut Runtime<State>) { tap(rt, "launch"); rt.update(|s, _| for _ in 0..3 { s.drain(); }); for _ in 0..40 { rt.frame(1.0 / 60.0); } }
/// The starts so far, without the file's folder.
fn ran(b: &Falls, folder: &Path) -> Vec<String> { b.ran.lock().unwrap().iter().map(|r| r.replace(&format!("{}/", folder.display()), "")).collect() }
fn error(s: &State) -> String { match &s.note { Some(Err(e)) => e.clone(), n => panic!("no error: {n:?}") } }

#[test]
fn the_fix_is_read_from_what_apksim_says_and_from_nothing_less() {
    let f = failure(CRASH, true).unwrap();
    assert_eq!((f.fix, f.crashed, f.elsewhere), (Some(Fix::Skip("crash".into())), true, true));
    assert_eq!(f.why, "native crash: SIGSEGV in lib/arm64-v8a/libcrash.so+0x45e4");
    let f = failure(MAP, true).unwrap();
    assert_eq!((f.fix, f.crashed, f.elsewhere), (Some(Fix::Move), true, true));
    let f = failure(PLAIN, true).unwrap();
    assert_eq!((f.fix, f.crashed, f.elsewhere, f.why.as_str()), (None, true, false, "it crashed: java.lang.IllegalStateException: bad file"));
    for l in ["libflutter", "libreactnative", "libhermes", "libapp", "libc++_shared"] { assert_eq!(Fix::of(&CRASH.replace("libcrash", l)), None, "{l} is the app"); }
    for other in ["[apksim] exit 134: native crash: SIGSEGV in libsystem_platform.dylib (_platform_memmove+0xbc)\n", "[apksim] exit 134: native abort\n", "[apksim] exit 134: native crash: SIGSEGV in lib/arm64-v8a/lib--fresh.so+0x1\n"] { assert_eq!(Fix::of(other), None); }
    assert_eq!(failure("[apksim] exit 0: quit command\nstatus 0\n", true), None);
    for f in [Fix::Skip("a-b".into()), Fix::Move] { assert_eq!(Fix::named(&f.name()), Some(f)); }
    assert_eq!(Fix::named("skip --fresh"), None, "whatever is in the file, it is no other flag");
}

#[test]
fn a_library_that_crashes_is_left_out_once_and_that_is_kept_when_the_app_lasts() {
    let (mut rt, b, folder) = window(&[Some(CRASH)], "");
    launch(&mut rt);
    assert_eq!(ran(&b, &folder), ["compat", "a.apk", "--skip-library crash a.apk"]);
    assert!(matches!(&rt.state.note, Some(Ok(m)) if m.contains("libcrash.so crashed") && m.contains("without it")), "{:?}", rt.state.note);
    // It comes up.
    let mut up = Mock::new().instances().remove(0);
    up.apk = "a.apk".into();
    rt.state.instances = vec![up.clone()];
    crate::manage::listed(&mut rt.state);
    assert_eq!(rt.state.note, Some(Ok("Started without libcrash.so. What needs that will not work.".into())));
    tick(&mut rt.state);
    let apk = folder.join("a.apk");
    assert!(recall(&folder, &apk).unwrap().fixes.is_empty(), "not before it has lasted");
    rt.state.manage.trials[0].at -= SOON;
    tick(&mut rt.state);
    assert_eq!(recall(&folder, &apk).unwrap().fixes, [Fix::Skip("crash".into())]);
    launch(&mut rt);
    assert_eq!(ran(&b, &folder)[3..], ["--skip-library crash a.apk"], "at once the next time, and with no second look at the file");
    fs::write(&apk, "another build").unwrap();
    launch(&mut rt);
    assert_eq!(ran(&b, &folder)[4..], ["compat", "a.apk"], "a new build may be mended");
}

#[test]
fn one_that_did_not_last_is_not_kept() {
    let (mut rt, _, folder) = window(&[Some(CRASH)], "");
    launch(&mut rt);
    rt.state.manage.trials.push(Trial { apk: folder.join("a.apk"), fixes: vec![Fix::Move], pid: 1, at: Instant::now() - SOON });
    tick(&mut rt.state);
    assert!(recall(&folder, &folder.join("a.apk")).unwrap().fixes.is_empty() && rt.state.manage.trials.is_empty());
}

#[test]
fn there_is_one_more_try_and_then_both_facts_and_the_choices() {
    let (mut rt, b, folder) = window(&[Some(CRASH), Some(PLAIN), Some(CRASH)], "");
    launch(&mut rt);
    assert_eq!(ran(&b, &folder).len(), 3, "a look and two starts");
    assert_eq!(error(&rt.state), "a.apk: native crash: SIGSEGV in lib/arm64-v8a/libcrash.so+0x45e4. Starting it without libcrash.so did not help.");
    assert!(rt.find("rescue").is_none(), "nothing stored before, and an ordinary crash");
}

#[test]
fn a_kept_fix_that_fails_is_forgotten() {
    let (mut rt, b, folder) = window(&[Some(PLAIN)], "");
    let apk = folder.join("a.apk");
    remember(&folder, &apk, |k| *k = Known { checked: true, fixes: vec![Fix::Move] }).unwrap();
    launch(&mut rt);
    assert_eq!(ran(&b, &folder), ["--move-shared-data a.apk"]);
    assert_eq!(recall(&folder, &apk), Some(Known { checked: true, fixes: vec![] }));
}

#[test]
fn a_crash_long_after_the_start_is_told_and_not_tried_again() {
    let (mut rt, b, folder) = window(&[], "");
    b.ends.lock().unwrap().push_back(failure(CRASH, false));
    launch(&mut rt);
    assert_eq!(ran(&b, &folder), ["compat", "a.apk"]);
    assert!(error(&rt.state).contains("libcrash.so") && rt.find("rescue").is_none());
}

#[test]
fn a_file_that_cannot_run_is_not_started_unless_they_insist() {
    let abi = r#"{"verdict":"likely blocker","abis":["armeabi-v7a"],"findings":[{"check":"abi","status":"likely blocker","message":"No arm64-v8a libraries"}]}"#;
    let (mut rt, b, folder) = window(&[], abi);
    launch(&mut rt);
    assert_eq!(ran(&b, &folder), ["compat"]);
    assert_eq!(error(&rt.state), "a.apk: this build is for armeabi-v7a processors. A Mac needs the arm64-v8a build.");
    tap(&mut rt, "rescue-anyway");
    assert_eq!(ran(&b, &folder), ["compat", "a.apk"]);
    assert!(rt.find("rescue").is_none());
    // A finding there is a fix for, a mere remark, or no answer at all holds nothing up.
    for fine in [r#"{"abis":["arm64-v8a"],"findings":[{"check":"pages","status":"likely blocker","message":"x"},{"check":"webview","status":"partial","message":"y"}]}"#, "{}", "Traceback"] {
        let b = Falls { compat: fine.into(), ..Falls::default() };
        assert_eq!(blocked(&b, "/a.apk"), None, "{fine}");
    }
}

#[test]
fn a_virtual_device_is_offered_for_what_apksim_cannot_run() {
    let device = |s: &mut State| s.virtuals.list = vec![crate::emulator::virt::Virtual { id: "p".into(), name: "Pixel 9".into(), named: true, dir: "/avd/p.avd".into(), bare: false }];
    // It fails twice in native code.
    let (mut rt, b, folder) = window(&[Some(MAP), Some(MAP)], "");
    device(&mut rt.state);
    launch(&mut rt);
    let n = ran(&b, &folder).len();
    tap(&mut rt, "rescue-emulator");
    assert_eq!(ran(&b, &folder).len(), n, "apksim has no part in it");
    assert_eq!(error(&rt.state), "Pixel 9 did not start: no Android Emulator", "this stand-in has none");
    assert!(rt.find("rescue").is_none(), "that offer has been taken");
    // Not for a build that no Mac runs, but for one that only apksim cannot.
    for (check, offered) in [("abi", false), ("webview", true)] {
        let said = format!(r#"{{"abis":["armeabi-v7a"],"findings":[{{"check":"{check}","status":"likely blocker","message":"m"}}]}}"#);
        let (mut rt, _, _) = window(&[], &said);
        device(&mut rt.state);
        launch(&mut rt);
        assert_eq!((rt.find("rescue-anyway").is_some(), rt.find("rescue-emulator").is_some()), (true, offered), "{check}");
    }
}

#[test]
fn erasing_and_the_other_simulator_are_never_done_without_a_second_click() {
    let (mut rt, b, folder) = window(&[None, Some(MAP), Some(MAP)], "");
    launch(&mut rt);
    launch(&mut rt); // crashes, now that it may have stored something
    assert_eq!(ran(&b, &folder), ["compat", "a.apk", "a.apk", "--move-shared-data a.apk"]);
    tap(&mut rt, "rescue-erase");
    assert_eq!(ran(&b, &folder).len(), 4, "it asks first");
    tap(&mut rt, "rescue-cancel");
    tap(&mut rt, "rescue-google");
    assert!(rt.find("rescue-sure").is_some() && ran(&b, &folder).len() == 4);
    tap(&mut rt, "rescue-cancel");
    tap(&mut rt, "rescue-erase");
    tap(&mut rt, "rescue-erase-sure");
    assert_eq!(ran(&b, &folder)[4..], ["--fresh a.apk"]);
    assert!(rt.find("rescue").is_none());

    offer(&mut rt.state, Offer { of: Try { apk: folder.join("a.apk"), args: vec!["--adb".into(), "auto".into()], ..Try::default() }, blocked: false, erase: false, google: true, emulator: false, graphics: false, sure: Some(Sure::Google { installed: true }) });
    rt.update(|s, _| s.note = Some(Err("x".into())));
    for _ in 0..40 { rt.frame(1.0 / 60.0); }
    tap(&mut rt, "rescue-google-sure");
    assert_eq!(ran(&b, &folder)[5..], ["--engine droidsim a.apk"], "with none of the options it does not know");
}

#[test]
fn a_choice_is_seen_with_the_sidebar_closed_and_is_gone_with_the_next_launch() {
    let (mut rt, _, _) = window(&[None, Some(MAP), Some(MAP), None], "");
    launch(&mut rt);
    launch(&mut rt);
    rt.state.sidebar = false;
    offer(&mut rt.state, Offer { of: Try::default(), blocked: true, erase: false, google: false, emulator: false, graphics: false, sure: None });
    tap(&mut rt, "tab-device");
    assert!(rt.find("rescue-anyway").is_some());
    launch(&mut rt);
    assert!(rt.find("rescue").is_none() && rt.state.manage.offer.is_none());
}

/// Two apps made to fail: one has a library that crashes as it loads, the other one that a Mac cannot map. A third
/// cannot do without its library.
#[test]
#[ignore = "needs apksim installed, APKSIM_HOME set to a scratch folder, and APKSIM_UI_REAL_FIX with skips.apk, moves.apk and needs.apk"]
fn real_rescue_starts_apps_that_fail_the_first_time() {
    let from = PathBuf::from(std::env::var_os("APKSIM_UI_REAL_FIX").expect("set APKSIM_UI_REAL_FIX"));
    let home = PathBuf::from(std::env::var_os("APKSIM_HOME").expect("set APKSIM_HOME to a scratch folder"));
    let folder = scratch("rescue-real");
    let mut s = State { backend: Arc::new(Live::new()), auto: false, ..State::default() };
    s.manage.folder = Some(folder.clone());
    for (file, says) in [("skips.apk", "Started without libcrash.so"), ("moves.apk", "Started with its libraries rearranged")] {
        let apk = from.join(file);
        for again in [false, true] {
            let t = Instant::now();
            s.apk = Some(apk.clone());
            crate::manage::launch(&mut s);
            until_up(&mut s, says);
            let pid = s.instances.iter().find(|i| i.apk == file).unwrap().pid;
            println!("{file}, {}: up after {:?}: {:?}", if again { "the next time" } else { "first" }, t.elapsed(), s.note);
            // Without the fix it is gone within the second. What it shows comes after the library.
            std::thread::sleep(Duration::from_secs(2));
            s.refresh_instances();
            until(&mut s, "it still runs", |s| s.instances.iter().any(|i| i.pid == pid));
            let port = s.instances.iter().find(|i| i.pid == pid).unwrap().port;
            let tree = s.backend.command(port, "ui tree").unwrap();
            assert!(tree.contains("It runs"), "{tree}");
            if !again {
                assert_eq!(s.manage.trials.len(), 1);
                s.manage.trials[0].at -= SOON;
                tick(&mut s);
                until(&mut s, "it is kept", |_| recall(&folder, &apk).is_some_and(|k| !k.fixes.is_empty()));
            } else { assert!(s.manage.trials.is_empty(), "the kept fix worked at once"); }
            let i = s.instances.iter().find(|i| i.pid == pid).unwrap().clone();
            adb::end(&*s.backend.clone(), &i).unwrap();
            // Its folder goes a moment after its process, so one look may be too early: the window looks every second.
            let end = Instant::now() + Duration::from_secs(5);
            while !s.instances.is_empty() {
                assert!(Instant::now() < end, "it is still listed");
                s.refresh_instances();
                std::thread::sleep(Duration::from_millis(50));
                s.drain();
            }
        }
        // The one that crashed had let go of its data: the second did not open another slot.
        let slots: Vec<_> = fs::read_dir(home.join(format!("cache/data/t.fix.{}", file.trim_end_matches(".apk")))).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).filter(|n| n.starts_with("instance")).collect();
        assert!(slots.is_empty(), "{slots:?}");
    }
    s.apk = Some(from.join("needs.apk"));
    crate::manage::launch(&mut s);
    let t = Instant::now(); // two launches, so longer than `until` waits
    while !matches!(&s.note, Some(Err(e)) if e.contains("did not help")) {
        assert!(t.elapsed() < Duration::from_secs(30), "never given up: {:?}", s.note);
        std::thread::sleep(Duration::from_millis(50));
        s.drain();
    }
    println!("needs.apk: given up after {:?}: {:?}", t.elapsed(), s.note);
}

fn until_up(s: &mut State, says: &str) {
    let end = Instant::now() + Duration::from_secs(30);
    while !matches!(&s.note, Some(Ok(m)) if m.starts_with(says)) {
        assert!(Instant::now() < end, "never came up: {:?}", s.note);
        std::thread::sleep(Duration::from_millis(50));
        s.drain();
        s.refresh_instances();
    }
}

/// `APKSIM_UI_REAL_ELSEWHERE` is an app that apksim cannot run and Android can, `APKSIM_UI_REAL_AVD` the device to run it in, which is
/// started if it is off.
#[test]
#[ignore = "needs apksim, the Android Emulator, and APKSIM_HOME set to a scratch folder"]
fn real_emulator_takes_over_what_apksim_cannot_run() {
    let apk = PathBuf::from(std::env::var("APKSIM_UI_REAL_ELSEWHERE").expect("set APKSIM_UI_REAL_ELSEWHERE"));
    let device = std::env::var("APKSIM_UI_REAL_AVD").expect("set APKSIM_UI_REAL_AVD");
    std::env::var("APKSIM_HOME").expect("set APKSIM_HOME to a scratch folder");
    let mut s = State { backend: Arc::new(crate::emulator::fleet::Fleet::new()), auto: false, ..State::default() };
    let began = Instant::now();
    let wait = |s: &mut State, what: &str, done: &dyn Fn(&State) -> bool| {
        let (mut said, mut look) = (s.note.clone(), Instant::now());
        while !done(s) {
            assert!(began.elapsed() < Duration::from_secs(170), "{what}: {:?}", s.note);
            if look.elapsed() > Duration::from_secs(1) { look = Instant::now(); s.refresh_instances(); }
            std::thread::sleep(Duration::from_millis(20));
            s.drain();
            if said != s.note { said = s.note.clone(); println!("{:5.1} s  {said:?}", began.elapsed().as_secs_f32()); }
        }
        println!("{:5.1} s  {what}", began.elapsed().as_secs_f32());
    };
    emulator::look(&mut s);
    s.refresh_instances();
    wait(&mut s, "the device is known", &|s| emulator::places(s).iter().any(|p| p.1 == device));
    s.apk = Some(apk);
    s.launch();
    wait(&mut s, "apksim failed", &|s| s.manage.offer.is_some());
    assert!(s.manage.offer.as_ref().unwrap().emulator);
    let dir = emulator::places(&s).into_iter().find(|p| p.1 == device).unwrap().0;
    elsewhere(&mut s, dir.clone());
    wait(&mut s, "it is open", &|s| s.note.is_none() || matches!(s.note, Some(Err(_))));
    assert_eq!(s.note, None);
    assert_eq!(s.current().map(|i| &i.dir), Some(&dir), "on the stage");
    // It lasts longer than the look for a crash.
    let end = Instant::now() + Duration::from_secs(6);
    while Instant::now() < end { s.drain(); std::thread::sleep(Duration::from_millis(50)); }
    assert_eq!(s.note, None);
    let port = s.selected.unwrap();
    println!("{}", adb::shell(adb::server(), port, "dumpsys activity activities | grep -m1 ResumedActivity; getprop ro.boot.qemu.avd_name").unwrap());
}

/// What apksim 0.109.0 prints for an app made with Flutter on a Mac without the library.
const NO_ANGLE: &str = "E/AndroidRuntime: FATAL EXCEPTION: main\nProcess: a, PID: 1\njava.lang.RuntimeException: java.lang.UnsatisfiedLinkError: lib/arm64-v8a/libflutter.so draws with OpenGL ES, and this Mac has no library for it (ANGLE). To get it, run: apksim gles install\n[apksim] exit 10: the app crashed (FATAL EXCEPTION above); earlier, lib/arm64-v8a/libflutter.so draws with OpenGL ES, and this Mac has no library for it (ANGLE). To get it, run: apksim gles install\nstatus 10\n";

#[test]
fn an_app_without_the_library_it_draws_with_waits_for_it() {
    let f = failure(NO_ANGLE, true).unwrap();
    assert!(f.graphics && !f.crashed && !f.elsewhere && f.fix.is_none() && !f.why.contains("gles"));
    // Whether it fell or was not even started.
    let says = r#"{"findings":[{"check":"gles","status":"likely blocker","message":"no library. To get it, run: apksim gles install"}]}"#;
    for (compat, falls) in [("", true), (says, false)] {
        let (mut rt, b, folder) = window(&[], compat);
        if falls { b.ends.lock().unwrap().push_back(Some(f.clone())); }
        launch(&mut rt);
        assert!(error(&rt.state).contains("4 MB") && rt.find("rescue-graphics").is_some() && rt.find("rescue-anyway").is_none() && rt.find("rescue-erase").is_none());
        let before = ran(&b, &folder).len();
        rt.update(|s, _| { drawn(s); for _ in 0..3 { s.drain(); } });
        for _ in 0..40 { rt.frame(1.0 / 60.0); }
        assert_eq!(ran(&b, &folder)[before..], ["a.apk"], "started again by itself");
        assert!(rt.find("rescue").is_none());
    }
}
