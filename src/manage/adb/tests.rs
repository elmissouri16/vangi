use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use rune::Runtime;

use super::*;
use crate::mock::Mock;
use crate::model::Shot;
use crate::tests::{Real, app, scratch, tap};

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
    fn start(&self, args: &[String], _: Box<dyn FnOnce(String) + Send>) -> Result<String, String> {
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
    let (x, y) = rt.find("opt-dev-tablet").unwrap();
    rt.wheel(x, y, -2000.0);
    for _ in 0..30 { rt.frame(1.0 / 60.0); }
    for (key, want) in [("opt-adb-emulator", "--adb emulator "), ("opt-adb-off", ""), ("opt-adb-auto", "--adb auto ")] {
        tap(&mut rt, key);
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
