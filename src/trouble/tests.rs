//! The window's state against instances that hang, hang up, or are replaced.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use rune::{Env, Key, KeyEvent, Runtime};

use crate::ctl::tests::{CLOSE, FINE, Fake, HANG};
use crate::ctl::{Live, Trouble};
use crate::model::State;
use crate::tests::{Real, over, scratch};
use crate::view::view;

/// Runs the window's timer in real time until `done`. No turn of it may take long: that would be a frozen window.
fn run(s: &mut State, what: &str, done: impl Fn(&State) -> bool) {
    let start = Instant::now();
    while !done(s) {
        assert!(start.elapsed() < Duration::from_secs(12), "never happened: {what}; {:?}", s.trouble);
        let turn = Instant::now();
        s.tick(clock());
        s.follow(clock());
        s.drain();
        assert!(turn.elapsed() < Duration::from_millis(250), "the window froze for {:?}: {what}", turn.elapsed());
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn clock() -> f64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64() }

fn window(state: &Path) -> State { State { backend: Arc::new(Live::at(state.to_owned())), ..State::default() } }

fn ready(s: &State) -> bool { s.shot.is_some() && s.tree.is_some() && s.inflight == 0 && s.trouble.is_none() }

fn sleeper() -> std::process::Child { std::process::Command::new("/bin/sleep").arg("60").spawn().unwrap() }

#[test]
fn a_hung_simulator_is_covered_takes_no_input_and_comes_back_by_itself() {
    let state = scratch("stuck");
    let fake = Fake::start(&state, std::process::id(), None);
    let mut s = window(&state);
    run(&mut s, "a first picture", ready);
    let lines = s.log.len();
    fake.is(HANG);
    s.press((10.0, 10.0), (100.0, 200.0)); // its answer never comes, and holds up the worker
    run(&mut s, "it is noticed", |s| s.trouble == Some(Trouble::Silent));
    assert!(s.touch.is_none(), "the finger is let go");

    let connections = fake.connections.load(Ordering::SeqCst);
    for _ in 0..20 { s.key(&KeyEvent { key: Key::Text("x".into()), mods: Default::default() }); }
    let until = Instant::now() + Duration::from_millis(2500);
    run(&mut s, "more looks", |_| Instant::now() > until);
    assert!(fake.connections.load(Ordering::SeqCst) <= connections + 1, "one question waits; it is not asked again every second");
    assert_eq!(s.log.len(), lines, "and the log is not filled: {:?}", s.log.iter().map(|l| &l.cmd).collect::<Vec<_>>());

    let mut rt = Runtime::new(s, view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    assert!(rt.find("trouble").is_some(), "the old picture is covered");
    fake.is(FINE);
    let from = Instant::now();
    run(&mut rt.state, "it is back", ready);
    assert!(from.elapsed() < Duration::from_secs(2), "the waiting question tells at once: {:?}", from.elapsed());
    let heard = fake.heard.lock().unwrap().clone();
    assert!(heard.iter().all(|c| !c.starts_with("type")), "what was typed meanwhile is not sent late");
    run(&mut rt.state, "the finger is taken away", |_| fake.heard.lock().unwrap().iter().any(|c| c == "touch cancel 0 0"));
}

/// A finger that goes down as the app hangs is not left there, whatever else was to come of it.
#[test]
fn a_tap_on_a_hung_simulator_does_not_stay_down() {
    let all = [false, true].map(|leave| std::thread::spawn(move || {
        let state = scratch(&format!("tap{leave}"));
        let fake = Fake::start(&state, std::process::id(), None);
        let mut child = sleeper();
        let other = leave.then(|| Fake::start(&state, child.id(), None));
        let mut s = window(&state);
        run(&mut s, "a first picture", ready);
        s.select(fake.port);
        run(&mut s, "its picture", ready);
        fake.is(HANG);
        s.press((10.0, 10.0), (100.0, 200.0));
        // With another to go to the finger is still down when that happens. Else it was lifted, which waits behind the press.
        if !leave { s.release((10.0, 10.0), (10.0, 10.0), (100.0, 200.0)); }
        run(&mut s, "it is noticed", |s| s.trouble == Some(Trouble::Silent));
        if let Some(o) = &other { s.select(o.port); }
        fake.is(FINE);
        let heard = || fake.heard.lock().unwrap().iter().filter(|c| c.starts_with("touch")).map(|c| c[..10].to_owned()).collect::<Vec<_>>();
        run(&mut s, "the finger is taken away", |_| heard().len() > 1);
        assert_eq!(heard(), ["touch down", "touch canc"]);
        child.kill().ok();
        child.wait().ok();
    }));
    for t in all { t.join().unwrap(); }
}

#[test]
fn a_hung_simulator_holds_up_no_other_and_a_new_one_is_still_found() {
    let state = scratch("beside");
    let stuck = Fake::start(&state, std::process::id(), None);
    let mut child = sleeper();
    let mut s = window(&state);
    run(&mut s, "a first picture", ready);
    stuck.is(HANG);
    s.send("restart");
    run(&mut s, "it is noticed", |s| s.trouble.is_some());
    let other = Fake::start(&state, child.id(), None);
    run(&mut s, "the new one is listed", |s| s.instances.len() == 2);
    let from = Instant::now();
    s.select(other.port);
    s.send("appearance dark");
    run(&mut s, "the other works", |s| ready(s) && s.dev.dark == Some(true));
    assert!(from.elapsed() < Duration::from_secs(2), "{:?}", from.elapsed());
    child.kill().ok();
    child.wait().ok();
}

#[test]
fn a_simulator_that_hangs_up_is_tried_again_without_a_line_in_the_log_each_time() {
    let state = scratch("hangup");
    let fake = Fake::start(&state, std::process::id(), None);
    let mut s = window(&state);
    run(&mut s, "a first picture", ready);
    let lines = s.log.len();
    fake.is(CLOSE);
    run(&mut s, "it is noticed", |s| s.trouble == Some(Trouble::Gone));
    let until = Instant::now() + Duration::from_millis(2500);
    run(&mut s, "more looks", |_| Instant::now() > until);
    assert_eq!(s.log.len(), lines);
    fake.is(FINE);
    run(&mut s, "it is back", ready);
}

#[test]
fn another_instance_on_the_same_port_starts_from_nothing() {
    let state = scratch("again");
    let (mut first, mut second) = (sleeper(), sleeper());
    let fake = Fake::start(&state, first.id(), None);
    let mut s = window(&state);
    run(&mut s, "a first picture", ready);
    s.send("timezone Asia/Tokyo");
    run(&mut s, "a setting", |s| s.dev.zone.as_deref() == Some("Asia/Tokyo") && s.inflight == 0);
    first.kill().ok();
    first.wait().ok();
    fake.list(&state, second.id());
    fake.heard.lock().unwrap().clear();
    let pid = second.id();
    run(&mut s, "the new one is shown", |s| s.instances.first().is_some_and(|i| i.pid == pid) && ready(s));
    assert_eq!(s.selected, Some(fake.port));
    let heard = fake.heard.lock().unwrap().clone();
    assert!(heard.iter().any(|c| c == "ui tree") && heard.iter().any(|c| c == "device"), "its tree is read whole and its devices anew: {heard:?}");
    second.kill().ok();
    second.wait().ok();
}

/// As `adb install` and `flutter run` do it.
#[test]
fn one_between_two_processes_is_no_trouble_and_leaves_nothing_in_the_log() {
    let state = scratch("between");
    let (mut first, mut second) = (sleeper(), sleeper());
    let fake = Fake::start(&state, first.id(), None);
    let mut s = window(&state);
    run(&mut s, "a first picture", ready);
    // The fake one has no frames to stream, which is said once for each process, and there may be no apksim to ask for skins.
    let faults = |s: &State| s.log.iter().filter(|l| l.reply.is_err() && !["frames", "apksim skin list"].contains(&&*l.cmd)).map(|l| l.cmd.clone()).collect::<Vec<_>>();
    first.kill().ok();
    first.wait().ok();
    fake.is(CLOSE);
    let until = Instant::now() + Duration::from_millis(2500);
    run(&mut s, "looks meanwhile", |s| { assert!(s.trouble.is_none() && s.shot.is_some() && s.selected == Some(fake.port)); Instant::now() > until });
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
    fake.is(FINE);
    let pid = second.id();
    std::fs::rename(state.join("tmp").join(first.id().to_string()), state.join("tmp").join(pid.to_string())).unwrap();
    run(&mut s, "the new one is shown", |s| { assert!(s.shot.is_some()); s.instances.first().is_some_and(|i| i.pid == pid) && ready(s) });
    assert!(faults(&s).is_empty(), "{:?}", faults(&s));
    second.kill().ok();
    second.wait().ok();
}

/// A real instance, stopped and let go on, then killed: its cover, its recovery and its end.
#[test]
#[ignore = "needs apksim installed and an APK in VANGI_REAL_APK"]
fn real_shipping_a_stopped_instance_is_covered_and_comes_back() {
    let real = Real::launch();
    let pid = real.inst.pid;
    let signal = |sig: &str| {
        let info = std::fs::read_to_string(real.inst.dir.join("launch.info")).unwrap();
        assert!(info.contains(&std::env::var("VANGI_REAL_APK").unwrap()), "not ours: {info}");
        assert!(std::process::Command::new("/bin/kill").args([sig, &pid.to_string()]).status().unwrap().success());
    };
    // A state folder with only our instance in it: once it is gone the window must not go to anyone else's.
    let only = scratch("only");
    std::fs::create_dir_all(only.join("tmp")).unwrap();
    std::os::unix::fs::symlink(&real.inst.dir, only.join("tmp").join(pid.to_string())).unwrap();
    let mut s = window(&only);
    run(&mut s, "a stream", |s| s.stream.as_ref().is_some_and(|x| x.live) && s.tree.is_some());
    let lines = s.log.len();
    let mut rt = Runtime::new(s, view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    let at = over(&rt, 400.0, 900.0);
    signal("-STOP");
    let from = Instant::now();
    rt.pointer_down(at.0, at.1);
    run(&mut rt.state, "it is noticed", |s| s.trouble == Some(Trouble::Silent));
    println!("stopped: covered after {:?}", from.elapsed());
    signal("-CONT");
    let from = Instant::now();
    run(&mut rt.state, "it is back", |s| s.trouble.is_none() && s.stream.as_ref().is_some_and(|x| x.live));
    println!("going on: back after {:?}", from.elapsed());
    assert_eq!(rt.state.log.len(), lines, "nothing in the log");
    let port = real.inst.port;
    signal("-KILL");
    std::mem::forget(real); // its port may be another's from here on: no `quit` to it
    run(&mut rt.state, "it is gone", |s| s.instances.iter().all(|i| i.port != port) && s.selected != Some(port));
    assert_eq!(rt.state.log.len(), lines, "{:?}", rt.state.log.iter().map(|l| (&l.cmd, &l.reply)).collect::<Vec<_>>());
}
