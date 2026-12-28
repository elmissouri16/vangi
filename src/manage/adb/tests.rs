use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use rune::Runtime;

use super::*;
use crate::mock::Mock;
use crate::model::Shot;
use crate::tests::{Real, app, pick, scratch, tap};

/// An adb server with somebody's phone on it. What it was asked, and what else is listed.
#[derive(Clone, Default)]
struct Server { asked: Arc<Mutex<Vec<String>>>, on: Arc<Mutex<Vec<(String, &'static str)>>>, refuse: Arc<Mutex<bool>> }

impl Server {
    fn start() -> (Server, u16) {
        let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let (me, port) = (Server::default(), l.local_addr().unwrap().port());
        me.on.lock().unwrap().push(("PHONE1".into(), "device"));
        let it = me.clone();
        std::thread::spawn(move || for s in l.incoming() {
            let mut s = s.unwrap();
            let mut len = [0; 4];
            if s.read_exact(&mut len).is_err() { continue; }
            let mut what = vec![0; usize::from_str_radix(std::str::from_utf8(&len).unwrap(), 16).unwrap()];
            s.read_exact(&mut what).unwrap();
            let what = String::from_utf8(what).unwrap();
            let mut on = it.on.lock().unwrap();
            let said = match what.strip_prefix("host:").unwrap().split_once(':') {
                None => on.iter().map(|(s, how)| format!("{s}\t{how}\n")).collect(),
                Some(("connect", s)) if *it.refuse.lock().unwrap() => format!("failed to connect to '{s}': Connection refused"),
                Some(("connect", s)) => { on.push((s.into(), "device")); format!("connected to {s}") }
                Some((_, s)) => { on.retain(|x| x.0 != s); format!("disconnected {s}") }
            };
            it.asked.lock().unwrap().push(what);
            s.write_all(format!("OKAY{:04x}{said}", said.len()).as_bytes()).unwrap();
        });
        (me, port)
    }
    fn count(&self, what: &str) -> usize { self.asked.lock().unwrap().iter().filter(|a| a.starts_with(what)).count() }
}

/// The window over the stand-in, with the selected simulator's folder and an adb server of the test's own.
fn window(name: &str, adb: Option<u16>) -> (Runtime<State>, Arc<Mock>, Server, PathBuf) {
    let (mut rt, mock) = app();
    let (server, port) = Server::start();
    let dir = scratch(name);
    if let Some(p) = adb { std::fs::write(dir.join("adb.port"), format!("{p}\n")).unwrap(); }
    rt.state.manage.adb.server = port;
    rt.state.instances[0].dir = dir.clone();
    (rt, mock, server, dir)
}

fn state(rt: &Runtime<State>) -> Listed { rt.state.manage.adb.look.as_ref().unwrap().listed.clone() }

#[test]
fn a_simulator_goes_by_the_name_the_adb_server_gives_it() {
    for (port, want) in [(61234, "localhost:61234"), (5555, "emulator-5554"), (5585, "emulator-5584"), (5556, "localhost:5556"), (5587, "localhost:5587"), (5553, "localhost:5553")] { assert_eq!(serial(port), want); }
}

#[test]
fn nothing_is_asked_until_the_tab_is_open_and_connecting_touches_no_other_device() {
    let (mut rt, _, server, _) = window("adb-on", Some(61234));
    for _ in 0..3 { tick(&mut rt.state); }
    assert!(server.asked.lock().unwrap().is_empty(), "another tab is open");
    tap(&mut rt, "tab-manage");
    assert_eq!((server.count("host:devices"), state(&rt)), (1, Listed::No));
    tap(&mut rt, "adb-connect");
    assert_eq!(state(&rt), Listed::As("device".into()));
    tap(&mut rt, "adb-connect");
    assert_eq!(state(&rt), Listed::No);
    let asked: Vec<String> = server.asked.lock().unwrap().iter().filter(|a| *a != "host:devices").cloned().collect();
    assert_eq!(asked, ["host:connect:localhost:61234", "host:disconnect:localhost:61234"]);
    assert_eq!(server.on.lock().unwrap()[..], [("PHONE1".to_owned(), "device")]);

    // Connected in a terminal: the tab follows, and this window does not undo it later.
    server.on.lock().unwrap().push(("localhost:61234".into(), "offline"));
    tick(&mut rt.state);
    assert_eq!(state(&rt), Listed::As("offline".into()));
    assert!(rt.state.manage.adb.ours.is_empty());
}

#[test]
fn a_connection_that_fails_says_why_and_an_emulator_needs_none() {
    let (mut rt, _, server, dir) = window("adb-fails", Some(61234));
    *server.refuse.lock().unwrap() = true;
    tap(&mut rt, "tab-manage");
    tap(&mut rt, "adb-connect");
    assert!(rt.state.manage.adb.error.as_ref().unwrap().contains("Connection refused") && rt.find("adb-error").is_some());
    assert!(rt.state.manage.adb.ours.is_empty());

    std::fs::write(dir.join("adb.port"), "5555").unwrap();
    server.on.lock().unwrap().push(("emulator-5554".into(), "device"));
    tap(&mut rt, "tab-manage");
    assert_eq!(state(&rt), Listed::As("device".into()));
    assert!(rt.find("adb-connect").is_none() && rt.find("adb-copy").is_some());
}

#[test]
fn one_this_window_connected_is_taken_off_the_list_once_it_is_really_gone() {
    let (mut rt, _, server, _) = window("adb-gone", Some(61234));
    tap(&mut rt, "tab-manage");
    tap(&mut rt, "adb-connect");
    let all = rt.state.instances.clone();
    rt.state.instances.remove(0);
    tick(&mut rt.state);
    assert_eq!(server.count("host:disconnect"), 0, "it may be restarting its app");
    rt.state.instances = all;
    tick(&mut rt.state);
    assert!(rt.state.manage.adb.ours[&7400].missing.is_none(), "as it was");
    rt.state.instances.remove(0);
    rt.state.manage.adb.ours.get_mut(&7400).unwrap().missing = Some(Instant::now() - GONE);
    tick(&mut rt.state);
    assert_eq!((server.count("host:disconnect:localhost:61234"), rt.state.manage.adb.ours.len()), (1, 0));
}

#[test]
fn closing_the_window_leaves_a_running_simulator_connected() {
    let (mut rt, _, server, _) = window("adb-close", Some(61234));
    tap(&mut rt, "tab-manage");
    tap(&mut rt, "adb-connect");
    super::super::closing(&mut rt.state);
    assert_eq!(server.count("host:disconnect"), 0);
}

#[test]
fn without_a_server_it_says_so_and_a_stuck_one_is_given_up_on() {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = l.local_addr().unwrap().port();
    let t = Instant::now();
    assert!(ask(port, "host:devices", Duration::from_millis(100)).unwrap_err().contains("did not answer"));
    assert!(t.elapsed() < Duration::from_secs(1));
    drop(l);
    assert_eq!(listed(port, "localhost:1"), Listed::NoServer);
}

#[test]
fn the_program_is_looked_for_where_it_usually_is() {
    let sdk = scratch("adb-sdk");
    std::fs::create_dir_all(sdk.join("platform-tools")).unwrap();
    std::fs::write(sdk.join("platform-tools/adb"), "").unwrap();
    assert_eq!(program(|k| (k == "PATH").then(|| sdk.join("platform-tools").into())), Some(sdk.join("platform-tools/adb")));
}

/// The stand-in, whose simulator takes a moment to end.
struct Slow { inner: Arc<Mock>, ends: Mutex<Option<Instant>>, dir: PathBuf, order: Mutex<Vec<String>> }
impl Backend for Slow {
    fn instances(&self) -> Vec<Instance> { let mut l = self.inner.instances(); if let Some(i) = l.iter_mut().find(|i| i.port == 7400) { i.dir = self.dir.clone(); } l }
    fn command(&self, p: u16, c: &str) -> Result<String, String> {
        if c == "quit" { *self.ends.lock().unwrap() = Some(Instant::now() + Duration::from_millis(200)); self.order.lock().unwrap().push("quit".into()); }
        self.inner.command(p, c)
    }
    fn screenshot(&self, i: &Instance) -> Result<Shot, String> { self.inner.screenshot(i) }
    fn launch(&self, a: &str) -> Result<String, String> { self.inner.launch(a) }
    fn running(&self, _: &Instance) -> bool { self.ends.lock().unwrap().is_none_or(|e| Instant::now() < e) }
    fn start(&self, args: &[String], _: Box<dyn FnOnce(super::super::launch::Failure) + Send>) -> Result<String, String> {
        assert!(!self.running(&self.inner.instances()[0]), "it still holds its data");
        self.order.lock().unwrap().push(args.join(" "));
        Ok("Launching…".into())
    }
}

#[test]
fn one_without_adb_can_be_started_again_with_it_after_a_second_click() {
    let (mut rt, mock, server, dir) = window("adb-again", None);
    let apk = dir.join("app.apk");
    std::fs::write(dir.join("launch.info"), format!("apk={}\ndevice=phone\n", apk.display())).unwrap();
    let slow = Arc::new(Slow { inner: mock, ends: Mutex::default(), dir: dir.clone(), order: Mutex::default() });
    rt.state.backend = slow.clone();
    rt.state.send("appearance dark");
    tap(&mut rt, "tab-manage");
    assert!(rt.find("adb-off").is_some() && server.asked.lock().unwrap().is_empty());
    tap(&mut rt, "adb-relaunch");
    tap(&mut rt, "adb-cancel");
    assert!(slow.order.lock().unwrap().is_empty() && rt.find("adb-relaunch-sure").is_none());

    tap(&mut rt, "adb-relaunch");
    tap(&mut rt, "adb-relaunch-sure");
    assert!(slow.order.lock().unwrap().is_empty(), "its APK is gone: nothing is quit that cannot be started again");
    assert!(rt.state.manage.adb.error.as_ref().unwrap().contains("no longer there"));
    std::fs::write(&apk, "").unwrap();
    tap(&mut rt, "adb-relaunch");
    tap(&mut rt, "adb-relaunch-sure");
    assert_eq!(slow.order.lock().unwrap()[..], ["quit".to_owned(), format!("--control auto --adb auto --device phone --appearance dark --locale en-US {}", apk.display())]);
}

#[test]
fn starting_again_warns_when_other_data_would_be_opened() {
    use super::super::{Slot, Stored};
    let mut s = State::default();
    let mut with = |slots: &[(&str, Option<u32>)]| {
        s.manage.stored = Some(Ok(Stored { pid: 7, slots: slots.iter().map(|(n, u)| Slot { name: (*n).into(), bytes: 0, user: *u }).collect(), ..Stored::default() }));
        other_slot(&s).map(str::to_owned)
    };
    assert_eq!(with(&[("default", Some(7)), ("instance-1", None)]), None);
    assert_eq!(with(&[("default", Some(8)), ("instance-1", Some(7))]), None);
    assert_eq!(with(&[("default", None), ("instance-1", Some(7))]).as_deref(), Some("default"));
}

/// Launched from the window with adb on, connected, used through the Mac's own adb server and let go.
#[test]
#[ignore = "needs apksim installed, an APK in APKSIM_UI_REAL_APK, and a running adb server"]
fn real_manage_adb_connects_and_lets_go() {
    let real = Real::launch_with(&["--adb", "auto"]);
    let mut s = real.state();
    s.tab = Tab::App;
    let server = s.manage.adb.server;
    let before = ask(server, "host:devices", Duration::from_secs(2)).unwrap().expect("an adb server runs");
    let wait = |s: &mut State, what: &str, done: &dyn Fn(&State) -> bool| {
        let end = Instant::now() + Duration::from_secs(15);
        while !done(s) { assert!(Instant::now() < end, "never happened: {what}: {:?} {:?}", s.manage.adb.look, s.manage.adb.error); read(s); std::thread::sleep(Duration::from_millis(50)); s.drain(); }
    };
    let is = |s: &State, l: Listed| s.manage.adb.look.as_ref().is_some_and(|x| x.serial.is_some() && x.listed == l);
    wait(&mut s, "an address", &|s| is(s, Listed::No));
    set(&mut s, true);
    wait(&mut s, "connected", &|s| is(s, Listed::As("device".into())));
    let name = s.manage.adb.look.as_ref().unwrap().serial.clone().unwrap();

    // A shell through the server, as `adb -s NAME shell` does it.
    let mut c = TcpStream::connect((Ipv4Addr::LOCALHOST, server)).unwrap();
    c.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    for q in [format!("host:transport:{name}"), "shell:getprop ro.product.model".into()] {
        c.write_all(format!("{:04x}{q}", q.len()).as_bytes()).unwrap();
        let mut ok = [0; 4];
        c.read_exact(&mut ok).unwrap();
        assert_eq!(&ok, b"OKAY", "{q}");
    }
    let mut model = String::new();
    BufReader::new(c).read_line(&mut model).unwrap();
    println!("{name}: {}", model.trim());
    assert!(!model.trim().is_empty());

    set(&mut s, false);
    wait(&mut s, "let go", &|s| is(s, Listed::No));
    assert_eq!(ask(server, "host:devices", Duration::from_secs(2)).unwrap().unwrap(), before, "the list is as it was");
}

#[test]
fn how_the_next_one_is_launched_is_among_the_options() {
    let (mut rt, mock) = app();
    rt.state.apk = Some("/apks/app.apk".into());
    tap(&mut rt, "options");
    for (id, want) in [("emulator", "--adb emulator "), ("off", ""), ("auto", "--adb auto ")] {
        for _ in 0..30 { rt.frame(1.0 / 60.0); } // the note under Launch moves it
        pick(&mut rt, "opt-adb", id);
        tap(&mut rt, "launch");
        assert_eq!(mock.sent().iter().rfind(|c| c.starts_with("apksim ")).unwrap(), &format!("apksim --control auto {want}/apks/app.apk"));
    }
}

/// One started without adb, started again with it by the window: the same app, device and look, a new process.
#[test]
#[ignore = "needs apksim installed and an APK in APKSIM_UI_REAL_APK"]
fn real_manage_adb_relaunch() {
    let real = Real::launch_with(&["--device", "tablet", "--appearance", "dark"]);
    let old = real.inst.clone();
    let mut s = real.state();
    s.tab = Tab::App;
    let wait = |s: &mut State, what: &str, done: &dyn Fn(&State) -> bool| {
        let end = Instant::now() + Duration::from_secs(30);
        while !done(s) { assert!(Instant::now() < end, "never happened: {what}: {:?} {:?}", s.note, s.manage.adb.look); read(s); std::thread::sleep(Duration::from_millis(50)); s.drain(); }
    };
    wait(&mut s, "that it is off", &|s| s.manage.adb.look.as_ref().is_some_and(|l| l.serial.is_none()) && s.dev.dark == Some(true) && s.dev.device.is_some());
    s.manage.adb.sure = Some(old.pid);
    let t = Instant::now();
    relaunch(&mut s);
    let apk = old.apk.clone();
    let new = loop {
        assert!(t.elapsed() < Duration::from_secs(40), "it did not come back: {:?}", s.note);
        std::thread::sleep(Duration::from_millis(50));
        s.drain();
        if let Some(i) = s.backend.instances().into_iter().find(|i| i.apk == apk && i.pid != old.pid) { break i; }
    };
    println!("back after {:?}", t.elapsed());
    // Quits when dropped, whatever fails below. The old one's guard asks a port that is closed, or is this one's.
    let _new = Real { live: real.live.clone(), inst: new.clone() };
    assert!(!crate::ffi::alive(old.pid));
    s.instances = vec![new.clone()];
    s.select(new.port);
    wait(&mut s, "its address and look", &|s| s.manage.adb.look.as_ref().is_some_and(|l| l.serial.is_some()) && s.dev.dark == Some(true));
    assert_eq!(new.device, "tablet");
}

/// `flutter run` on a simulator that this app shows and has connected: installed, tapped, hot reloaded, restarted and
/// quit. `APKSIM_UI_REAL_FLUTTER` is a project fresh from `flutter create`, `APKSIM_UI_REAL_APK` a debug build of it.
#[test]
#[ignore = "needs apksim and Flutter installed, a project in APKSIM_UI_REAL_FLUTTER and its debug build in APKSIM_UI_REAL_APK"]
fn real_flutter_run() {
    let Some(project) = std::env::var_os("APKSIM_UI_REAL_FLUTTER").map(PathBuf::from) else { return println!("skipped: no project given") };
    let real = Real::launch_with(&["--adb", "auto"]);
    let mut s = real.state();
    s.tab = Tab::App;
    s.auto = true;
    let (t0, port, apk) = (Instant::now(), real.inst.port, real.inst.apk.clone());
    let mut last = String::new();
    let mut wait = |s: &mut State, what: &str, limit: u64, done: &mut dyn FnMut(&State) -> bool| {
        let from = Instant::now();
        while !done(s) {
            assert!(from.elapsed() < Duration::from_secs(limit), "never happened: {what}: {last}");
            // The window's own timer: it finds the new process and opens the stream again.
            s.tick(t0.elapsed().as_secs_f64());
            std::thread::sleep(Duration::from_millis(20));
            s.drain();
            assert!(s.selected == Some(port) && s.name(port) == apk, "it left its place while: {what}");
            let now = format!("live={} shot={:?} dev={:?}/{:?} trouble={:?} note={:?} closed={} adb={:?} err={:?}", s.stream.as_ref().is_some_and(|x| x.live), s.shot.as_ref().map(|x| (x.1, x.2)), s.dev.device, s.dev.behind,
                s.trouble.as_ref().map(|t| t.title()), s.note, s.dev.closed, s.manage.adb.look.as_ref().map(|l| &l.listed), s.manage.adb.error);
            if now != last { println!("[{:5.1}] {now}", t0.elapsed().as_secs_f32()); last = now; }
        }
        println!("[{:5.1}] {what}", t0.elapsed().as_secs_f32());
    };
    wait(&mut s, "an address", 15, &mut |s| s.manage.adb.look.as_ref().is_some_and(|x| x.serial.is_some()));
    set(&mut s, true);
    wait(&mut s, "connected and drawn", 15, &mut |s| s.manage.adb.look.as_ref().is_some_and(|x| x.listed == Listed::As("device".into())) && s.shot.is_some());
    let name = s.manage.adb.look.as_ref().unwrap().serial.clone().unwrap();
    let dir = crate::tests::scratch("flutter");
    let (pid, log) = (dir.join("pid"), dir.join("log"));
    let out = std::fs::File::create(&log).unwrap();
    let mut flutter = Command::new("flutter").args(["--suppress-analytics", "run", "--no-pub", "-d", &name, "--pid-file"]).arg(&pid).current_dir(&project)
        .stdin(Stdio::null()).stdout(out.try_clone().unwrap()).stderr(out).spawn().unwrap();
    let said = || std::fs::read_to_string(&log).unwrap_or_default();
    let (live, main) = (real.live.clone(), project.join("lib/main.dart"));
    let source = std::fs::read_to_string(&main).unwrap();
    let count = || live.command(port, "nodes").ok().and_then(|n| n.split("desc=\"").filter_map(|w| w.split('"').next()?.parse::<u32>().ok()).next());
    let signal = |sig: &str| assert!(Command::new("kill").args([sig, std::fs::read_to_string(&pid).unwrap().trim()]).status().unwrap().success());
    let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wait(&mut s, "flutter is attached", 100, &mut |_| { let l = said(); assert!(!l.contains("rror:"), "{l}"); l.contains("Dart VM Service on") });
        wait(&mut s, "the new build is drawn", 10, &mut |_| count() == Some(0));
        for n in 1..=3 { s.input("touch down 734 1646".into()); s.input("touch up 734 1646".into()); wait(&mut s, "a tap", 5, &mut |_| count() == Some(n)); }
        std::fs::write(&main, source.replace("You have pushed", "RELOADED")).unwrap();
        signal("-USR1");
        wait(&mut s, "reloaded", 15, &mut |_| live.command(port, "nodes").is_ok_and(|n| n.contains("RELOADED")));
        assert_eq!(count(), Some(3), "a reload keeps the state");
        signal("-USR2");
        wait(&mut s, "restarted", 15, &mut |_| count() == Some(0));
        signal("-TERM");
        wait(&mut s, "flutter has gone", 15, &mut |_| flutter.try_wait().unwrap().is_some());
        // As `q` does it.
        let from = Instant::now();
        assert!(Command::new("adb").args(["-s", &name, "shell", "am force-stop dev.probe.demo"]).status().unwrap().success());
        println!("force-stop took {:?}", from.elapsed());
        wait(&mut s, "closed", 10, &mut |s| s.dev.closed);
        s.send("restart");
        wait(&mut s, "open again", 10, &mut |s| s.dev.empty.is_none() && count() == Some(0) && s.stream.as_ref().is_some_and(|x| x.live));
    }));
    std::fs::write(&main, &source).unwrap();
    flutter.kill().ok();
    flutter.wait().ok();
    disconnect(s.manage.adb.server, &name).unwrap();
    println!("{}", said());
    if let Err(e) = res { std::panic::resume_unwind(e); }
}
