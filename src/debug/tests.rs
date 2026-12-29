use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rune::{Env, Runtime, TextEdit};

use super::log::{KEEP, Line, Log, parse};
use super::runs::{How, Parser, Phase, Report, reason};
use super::*;
use crate::ctl::Backend;
use crate::mock::Mock;
use crate::model::{Instance, Shot};
use crate::tests::{Real, app, pick, tap, until};

/// The mock with a log the test writes itself: `next` is the simulator's end of the window's connection.
struct Wired { inner: Mock, port: u16, opened: AtomicUsize }
impl Backend for Wired {
    fn instances(&self) -> Vec<Instance> { self.inner.instances() }
    fn command(&self, p: u16, c: &str) -> Result<String, String> { self.inner.command(p, c) }
    fn screenshot(&self, i: &Instance) -> Result<Shot, String> { self.inner.screenshot(i) }
    fn launch(&self, a: &str) -> Result<String, String> { self.inner.launch(a) }
    fn open(&self, _: u16) -> Result<TcpStream, String> {
        self.opened.fetch_add(1, Ordering::SeqCst);
        TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).map_err(|e| e.to_string())
    }
}

fn wired() -> (State, Arc<Wired>, TcpListener) {
    let l = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let b = Arc::new(Wired { inner: Mock::new(), port: l.local_addr().unwrap().port(), opened: 0.into() });
    let mut s = State { backend: b.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    (s, b, l)
}

fn next(l: &TcpListener) -> TcpStream {
    let (mut c, _) = l.accept().unwrap();
    let mut asked = String::new();
    BufReader::new(&c).read_line(&mut asked).unwrap();
    assert_eq!(asked, "logwatch\n");
    c.write_all(b"ok logwatch\n").unwrap();
    c
}

fn say(n: u64) -> String { format!("I {n} 7 Tag\tline {n}\n") }

/// The window has let go: a read here ends, and soon.
fn closed(c: &mut TcpStream) {
    c.set_read_timeout(Some(Duration::from_secs(2))).ok(); // refused by macOS when it is closed already
    let t = Instant::now();
    let gone = match c.read(&mut [0; 8]) { Ok(n) => n == 0, Err(e) => e.kind() == std::io::ErrorKind::ConnectionReset };
    assert!(gone, "the connection is closed");
    assert!(t.elapsed() < Duration::from_millis(200), "at once, not after {:?}", t.elapsed());
}

#[test]
fn a_line_is_read_with_its_escapes() {
    let l = parse("E 1798466617937742000 90238 Android Runtime\\t2\t\\tat a.B\\nnext\\\\n").unwrap();
    assert_eq!((l.level, l.nanos, l.tid, l.tag.as_str(), l.msg.as_str()), (b'E', 1798466617937742000, 90238, "Android Runtime\t2", "\tat a.B\nnext\\n"));
    for bad in ["", "ok logwatch", "X 1 2 T\tm", "I x 2 T\tm", "I 1 2\tm"] { assert_eq!(parse(bad), None, "{bad}"); }
    assert!(parse(&format!("I 1 2 T\t{}", "é".repeat(9000))).unwrap().msg.len() < 4200, "a huge message is cut");
}

#[test]
fn the_log_is_open_only_while_its_part_of_the_tab_is_on_a_window_that_can_be_seen() {
    let (mut s, b, l) = wired();
    sync(&mut s);
    assert_eq!(b.opened.load(Ordering::SeqCst), 0, "another tab is on show");
    s.tab = Tab::Debug;
    sync(&mut s);
    let mut c = next(&l);
    c.write_all(say(1).as_bytes()).unwrap();
    until(&mut s, "the line", |s| s.debug.log.log.len() == 1);

    s.set_visible(false, false);
    closed(&mut c);
    s.set_visible(true, true);
    // apksim tells the whole of what it keeps again.
    let mut c = next(&l);
    c.write_all(format!("{}{}", say(1), say(2)).as_bytes()).unwrap();
    until(&mut s, "the new line", |s| s.debug.log.log.len() == 2);
    assert_eq!(s.debug.log.log.at(1).unwrap().msg, "line 2", "and nothing twice");

    s.debug.part = Part::Events;
    sync(&mut s);
    closed(&mut c);
    s.debug.part = Part::Log;
    sync(&mut s);
    let mut c = next(&l);
    s.tab = Tab::Device;
    tick(&mut s);
    closed(&mut c);
    s.tab = Tab::Debug;
    sync(&mut s);
    let mut c = next(&l);
    s.select(7401);
    closed(&mut c);
    let mut c = next(&l);
    c.write_all(say(1).as_bytes()).unwrap();
    until(&mut s, "the other's line", |s| s.debug.log.log.len() == 1);
    assert_eq!(s.debug.log.log.port, 7401);
    drop(s);
    closed(&mut c);
}

#[test]
fn a_chatty_app_wakes_the_window_a_few_times_a_second_and_the_lines_kept_are_bounded() {
    let (mut s, _, l) = wired();
    let wakes = Arc::new(AtomicUsize::new(0));
    let w = wakes.clone();
    s.waker = Some(Arc::new(move || { w.fetch_add(1, Ordering::SeqCst); }));
    s.tab = Tab::Debug;
    sync(&mut s);
    let mut c = next(&l);
    let begun = Instant::now();
    let writer = std::thread::spawn(move || {
        for n in 1..=20_000u64 {
            c.write_all(say(n).as_bytes()).unwrap();
            if n % 200 == 0 { std::thread::sleep(Duration::from_millis(10)); }
        }
        c
    });
    until(&mut s, "the last line", |s| s.debug.log.log.lines_last() == Some(20_000));
    let (took, woken) = (begun.elapsed().as_secs_f32(), wakes.load(Ordering::SeqCst));
    assert!(woken as f32 <= took * 4.0 + 2.0, "{woken} wakes in {took} s");
    assert!(s.debug.log.log.len() <= KEEP + 500, "{} lines", s.debug.log.log.len());
    drop(writer.join().unwrap());
}

fn lines(from: u64, n: u64) -> Vec<Line> { (from..from + n).map(|i| parse(say(i).trim_end()).unwrap()).collect() }

#[test]
fn a_pause_holds_what_comes_and_a_clear_is_not_undone_by_opening_the_log_again() {
    let mut log = Log::default();
    log.add(lines(1, 3));
    log.pause();
    assert!(!log.add(lines(4, 2)), "nothing to redraw");
    assert_eq!((log.len(), log.waiting()), (3, 2));
    log.pause();
    assert_eq!((log.len(), log.paused()), (5, false));

    let (mut s, _, l) = wired();
    s.tab = Tab::Debug;
    sync(&mut s);
    let mut c = next(&l);
    c.write_all(say(1).as_bytes()).unwrap();
    until(&mut s, "a line", |s| s.debug.log.log.len() == 1);
    let mut rt = Runtime::new(s, crate::view::view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    tap(&mut rt, "log-clear");
    assert_eq!(rt.state.debug.log.log.len(), 0);
    rt.state.select(7401);
    let _other = next(&l);
    rt.state.select(7400);
    let mut c = next(&l);
    c.write_all(format!("{}{}", say(1), say(2)).as_bytes()).unwrap();
    until(&mut rt.state, "a line", |s| s.debug.log.log.len() == 1);
    assert_eq!(rt.state.debug.log.log.at(0).unwrap().msg, "line 2");
}

#[test]
fn the_filter_goes_by_level_text_and_tag_and_keeps_up_as_old_lines_go() {
    let mut log = Log::default();
    let l = |level: u8, tag: &str, msg: &str| Line { level, nanos: 1, tid: 1, tag: tag.into(), msg: msg.into() };
    log.add(vec![l(b'D', "Net", "GET /a"), l(b'W', "Net", "slow"), l(b'E', "Db", "locked by NET"), l(b'I', "Ui", "Été")]);
    let shown = |log: &Log| (0..log.shown()).map(|i| log.at(i).unwrap().msg.clone()).collect::<Vec<_>>();
    log.level = b'W';
    log.refilter();
    assert_eq!(shown(&log), ["slow", "locked by NET"]);
    log.filter = TextEdit::new("net");
    log.level = b'V';
    log.refilter();
    assert_eq!(shown(&log), ["GET /a", "slow", "locked by NET"]);
    log.filter = TextEdit::new("été");
    log.refilter();
    assert_eq!(shown(&log), ["Été"]);
    log.filter = TextEdit::new("line 1");
    log.refilter();
    for at in 0..12 { log.add(lines(1 + at * 1000, 1000)); }
    let want: Vec<_> = (12_001 - log.len() as u64..=12_000).filter(|n| n.to_string().starts_with('1')).map(|n| format!("line {n}")).collect();
    assert_eq!(shown(&log), want);
}

/// Taps once what moved to make room has come to rest: until then something else may be passing under the pointer.
fn tap_at_rest(rt: &mut Runtime<State>, key: &str) {
    for _ in 0..60 { rt.frame(1.0 / 60.0); }
    tap(rt, key);
}

#[test]
fn a_crash_is_named_and_the_log_of_an_app_that_ended_stays_until_it_is_closed() {
    let (mut rt, _) = app();
    tap(&mut rt, "tab-debug");
    until(&mut rt.state, "the crash", |s| s.debug.log.log.crash.is_some());
    assert_eq!(rt.state.debug.log.log.crash.as_ref().unwrap().1, "java.lang.IllegalStateException: thrown from a posted Runnable");
    // Hidden by the filter, "Show" brings it back.
    rt.state.debug.log.log.filter = TextEdit::new("nothing has this");
    rt.state.debug.log.log.refilter();
    pick(&mut rt, "log-level", "E");
    assert!(rt.find("log-empty").is_some());
    tap_at_rest(&mut rt, "log-crash");
    assert_eq!(rt.state.debug.log.log.shown(), 10);
    assert!(rt.find("log-rows").is_some());

    // Its process goes, and another simulator is selected in its place.
    rt.state.backend.command(7400, "quit").unwrap();
    rt.state.refresh_instances();
    assert_eq!(rt.state.selected, Some(7401));
    assert_eq!(rt.state.debug.log.past.as_ref().unwrap().apk, "ComposeApp-debug.apk");
    assert!(!rt.state.debug.log.reading(), "the other one's log is not read behind it");
    // With none left it still shows.
    for p in [7401, 7402] { rt.state.backend.command(p, "quit").unwrap(); }
    rt.state.refresh_instances();
    assert_eq!(rt.state.selected, None);
    tap(&mut rt, "tab-debug");
    assert!(rt.find("log-crash").is_some());
    tap_at_rest(&mut rt, "log-close");
    assert!(rt.state.debug.log.past.is_none());
    assert!(rt.find("pane-none").is_some());
}

#[test]
fn only_rows_in_sight_are_built_and_the_newest_is_followed_until_one_scrolls_up() {
    let (mut s, _, l) = wired();
    s.tab = Tab::Debug;
    sync(&mut s);
    let _c = next(&l);
    s.debug.log.log.add(lines(1, 4000));
    let mut rt = Runtime::new(s, crate::view::view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    for _ in 0..4 { rt.frame(1.0 / 60.0); }
    let built = |rt: &Runtime<State>| (0..4600).filter(|n| rt.find(&format!("log-rows/{n}")).or(rt.find(&n.to_string())).is_some()).count();
    assert!((10..200).contains(&built(&rt)), "{} rows built", built(&rt));
    assert!(rt.find("3999").is_some(), "the newest is in sight");
    let more = |rt: &mut Runtime<State>, from| { rt.state.debug.log.log.add(lines(from, 10)); pick(rt, "log-level", "V"); for _ in 0..30 { rt.frame(1.0 / 60.0); } };
    more(&mut rt, 4001);
    assert!(rt.find("4009").is_some(), "and followed");
    let (x, y) = rt.find("log-lines").unwrap();
    rt.wheel_xy(x, y, 0.0, 900.0);
    for _ in 0..60 { rt.frame(1.0 / 60.0); }
    if rt.state.debug.log.log.at_end { rt.wheel_xy(x, y, 0.0, -900.0); for _ in 0..60 { rt.frame(1.0 / 60.0); } }
    assert!(!rt.state.debug.log.log.at_end, "scrolled up");
    let seen = rt.scroll_at_bottom("log-lines");
    more(&mut rt, 4011);
    assert_eq!((seen, rt.scroll_at_bottom("log-lines")), (Some(false), Some(false)), "new lines do not pull the reader down");
    tap(&mut rt, "log-newest");
    for _ in 0..120 { rt.frame(1.0 / 60.0); }
    assert!(rt.state.debug.log.log.at_end);
}

#[test]
fn events_are_turned_on_once_read_by_number_and_never_turned_off() {
    let real = r#"{"next":3,"missed":0,"events":[{"seq":2,"timeMs":1798466574866,"kind":"screen","detail":"home"},{"seq":3,"timeMs":1798466575837,"kind":"screen","detail":"resume"}]}"#;
    let (next, missed, list) = events::parse(real).unwrap();
    assert_eq!((next, missed, list.len(), list[0].kind.as_str(), list[1].seq), (3, 0, 2, "screen", 3));
    assert_eq!(events::parse_failures("0 failed"), Some((0, vec![])));
    assert_eq!(events::parse_failures("3 failed: a: x | b"), Some((3, vec!["a: x".into(), "b".into()])));

    /// A feed that is off, and then as told.
    struct Feed { inner: Mock, on: std::sync::Mutex<bool> }
    impl Backend for Feed {
        fn instances(&self) -> Vec<Instance> { self.inner.instances() }
        fn command(&self, p: u16, c: &str) -> Result<String, String> {
            let r = self.inner.command(p, c);
            let mut on = self.on.lock().unwrap();
            if c == "events on" { *on = true; return Ok("ok".into()); }
            if c.starts_with("events") && !*on { return Err("event feed off (events on to start)".into()); }
            r
        }
        fn screenshot(&self, i: &Instance) -> Result<Shot, String> { self.inner.screenshot(i) }
        fn launch(&self, a: &str) -> Result<String, String> { self.inner.launch(a) }
    }
    let feed = Arc::new(Feed { inner: Mock::new(), on: false.into() });
    let mut s = State { backend: feed.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    s.tab = Tab::Debug;
    s.debug.part = Part::Events;
    sync(&mut s);
    assert_eq!((s.debug.events.on, s.debug.events.list.len(), s.debug.events.failed), (Some(true), 6, 1));
    assert_eq!(s.debug.events.list[5].detail, s.debug.events.failures[0], "the failed request is named in the list");
    tick(&mut s);
    assert_eq!(s.debug.events.list.len(), 6, "asked for what is new only");
    *feed.on.lock().unwrap() = false; // by someone else
    tick(&mut s);
    tick(&mut s);
    assert_eq!(s.debug.events.on, Some(false));
    let sent = feed.inner.sent();
    assert_eq!(sent.iter().filter(|c| *c == "events on").count(), 1, "not turned on again behind their back");
    assert!(!sent.contains(&"events off".to_owned()));
    s.debug.part = Part::Log;
    let before = feed.inner.sent().len();
    sync(&mut s);
    assert_eq!(feed.inner.sent().len(), before, "closed, it is not read");
}

#[test]
fn an_event_told_twice_is_listed_once() {
    // Another simulator and back, before the first question was answered: both that and the new one bring all there is.
    let mut s = State { backend: Arc::new(Mock::new()), sync: false, auto: false, ..State::default() };
    s.instances = s.backend.instances();
    (s.selected, s.tab, s.debug.part) = (Some(7400), Tab::Debug, Part::Events);
    sync(&mut s);
    s.selected = Some(7401);
    switched(&mut s);
    s.selected = Some(7400);
    switched(&mut s);
    std::thread::sleep(Duration::from_millis(300));
    s.drain();
    assert_eq!(s.debug.events.list.iter().map(|e| e.seq).collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6]);
}

#[test]
fn the_recorders_state_is_read_as_apksim_sends_it() {
    let off = record::parse("rec: off; window 120 s; checkpoints every 30 s | input 0 events, screen 0 frames (0 KB) | checkpoints: none").unwrap();
    assert_eq!((off.channels.as_str(), off.window, off.last), ("", 120, None));
    let on = record::parse("rec: input logcat; window 60 s; checkpoints every 30 s | input 4 events, logcat kept, screen 3 frames (91 KB) | checkpoints: #1 22s ago (first) | last save: /Users/a b/x: y/z.apkrec: failed: java.io.IOException: full").unwrap();
    assert_eq!((on.channels.as_str(), on.window, on.kept.as_str()), ("input logcat", 60, "input 4 events, logcat kept, screen 3 frames (91 KB)"));
    assert_eq!(on.last, Some(("/Users/a b/x: y/z.apkrec".into(), "failed: java.io.IOException: full".into())));
}

#[test]
fn recording_starts_saves_and_shows_the_file_in_finder() {
    let (mut rt, mock) = app();
    tap(&mut rt, "tab-debug");
    tap(&mut rt, "part-record");
    assert!(rt.state.debug.record.rec.as_ref().unwrap().channels.is_empty());
    tap(&mut rt, "rec-switch");
    assert!(!rt.state.debug.record.rec.as_ref().unwrap().channels.is_empty());
    tap(&mut rt, "rec-save");
    let file = rt.state.debug.record.saved[0].1.clone();
    assert!(file.to_string_lossy().ends_with("150255.apkrec"));
    tap(&mut rt, "reveal-0");
    assert_eq!(rt.take_path_requests().into_iter().map(|r| r.path).collect::<Vec<_>>(), [file]);
    tap(&mut rt, "rec-switch");
    assert!(mock.sent().contains(&"rec off".to_owned()));
    tap(&mut rt, "movie");
    tap(&mut rt, "movie");
    assert_eq!(rt.state.debug.record.saved.len(), 2);
    assert!(!mock.sent().contains(&"record".to_owned()), "which is a toggle");
}

#[test]
fn a_saved_file_never_replaces_another() {
    let dir = crate::tests::scratch("a3-put");
    let a = record::put(&dir, "x", "png", b"1").unwrap();
    let b = record::put(&dir, "x", "png", b"2").unwrap();
    assert_eq!((std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap()), (b"1".to_vec(), b"2".to_vec()));
    assert_eq!(b.file_name().unwrap(), "x-2.png");
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_real_test_report_is_read_with_its_failure_and_what_it_said() {
    let mut p = Parser::default();
    let reports: Vec<_> = include_str!("../../tests/fixtures/real-instrument.txt").lines().filter_map(|l| p.line(l)).collect();
    let done: Vec<_> = reports.iter().filter_map(|r| if let Report::Done(o) = r { Some(o) } else { None }).collect();
    assert_eq!((done.len(), done.iter().filter(|o| o.how == How::Passed).count()), (5, 4));
    let bad = done.iter().find(|o| o.how == How::Failed).unwrap();
    assert!(bad.stack.starts_with("java.lang.IllegalStateException: No instrumentation arguments registered!") && bad.stack.lines().count() > 5, "{}", bad.stack);
    assert_eq!(reports.last(), Some(&Report::End));
    assert!(matches!(&reports[0], Report::Started { current: 1, total: 5, .. }));

    let why = |lines: &[&str]| reason(&lines.iter().map(|l| l.to_string()).collect()).unwrap();
    assert_eq!(why(&["[apksim] known gaps: x", "[apksim] apk-indexed             206 ms", "[apksim] a-test.apk targets dev.a, not dev.b"]), "a-test.apk targets dev.a, not dev.b");
    assert_eq!(why(&["\tat x", "[apksim] exit 1: the launch failed: java.lang.IllegalArgumentException: /p/a.apk has no <instrumentation>: not a test APK", "[apksim] known gaps in this run: y"]),
        "/p/a.apk has no <instrumentation>: not a test APK");
}

#[test]
fn choosing_a_test_apk_and_a_run_that_cannot_start_say_so() {
    let (mut rt, _) = app();
    tap(&mut rt, "tab-debug");
    tap(&mut rt, "part-tests");
    assert!(rt.find("tests-run").is_none(), "nothing chosen");
    rt.state.debug.runs.apk = Some("/x/a-androidTest.apk".into());
    tap(&mut rt, "part-tests");
    tap(&mut rt, "tests-run"); // the mock's simulators have no folder
    until(&mut rt.state, "the end", |s| s.debug.runs.finished());
    assert!(matches!(&rt.state.debug.runs.run.as_ref().unwrap().phase, Phase::Broken(e) if e.contains("where its APK is")));
}

/// Waits as `until`, but with the window's own timer going, for what is read once a second.
fn ticking(s: &mut State, what: &str, secs: u64, done: impl Fn(&State) -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !done(s) {
        assert!(Instant::now() < end, "never: {what}");
        s.drain();
        tick(s);
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
#[ignore = "needs a real apksim"]
fn real_debug_events_failures_recordings_log_and_crash() {
    let real = Real::launch();
    let port = real.inst.port;
    let cmd = |c: &str| real.live.command(port, c).unwrap_or_else(|e| panic!("{c}: {e}"));
    let mut s = real.state();
    s.tab = Tab::Debug;

    // Events, with a failed request.
    s.debug.part = Part::Events;
    sync(&mut s);
    until(&mut s, "the feed", |s| s.debug.events.on == Some(true));
    cmd("open apksim://dialogs?toast=1&open=modal");
    ticking(&mut s, "the toast", 10, |s| s.debug.events.list.iter().any(|e| e.kind == "toast"));
    cmd("open apksim://unstable?mode=fail");
    ticking(&mut s, "the failed request", 15, |s| s.debug.events.list.iter().any(|e| e.kind == "network" && e.detail.contains("127.0.0.1")));
    println!("failures: {:?}\nevents: {:?}", s.debug.events.failures, s.debug.events.list);
    assert!(real.live.command(port, "events").is_ok(), "another reader still has them all");

    // Recordings, a movie and pictures.
    s.debug.part = Part::Record;
    let press = |s: State, key: &str| -> State {
        let mut rt = Runtime::new(s, crate::view::view, (1160.0, 1400.0), Env { system_dark: true, scale: 1.0 });
        rt.frame(0.0);
        tap(&mut rt, key);
        std::mem::take(&mut rt.state)
    };
    let idle = |s: &State| s.debug.record.busy.is_none();
    sync(&mut s);
    until(&mut s, "the recorder's state", |s| s.debug.record.rec.is_some());
    s = press(s, "rec-switch");
    until(&mut s, "recording", |s| s.debug.record.rec.as_ref().is_some_and(|r| r.channels.contains("net")));
    until(&mut s, "idle", idle);
    for (key, times) in [("rec-save", 1), ("movie", 2), ("picture", 2)] {
        for _ in 0..times {
            s = press(s, key);
            ticking(&mut s, key, 20, idle);
            if key == "movie" { std::thread::sleep(Duration::from_millis(300)); }
        }
    }
    cmd("skin galaxy-s25");
    s.refresh_view();
    until(&mut s, "the skin", |s| s.dev.skin.is_some());
    s = press(s, "picture");
    ticking(&mut s, "a picture in the skin", 20, idle);
    println!("saved: {:?}, error {:?}", s.debug.record.saved, s.debug.record.error);
    assert_eq!((s.debug.record.saved.len(), &s.debug.record.error), (5, &None));
    for (_, f) in &s.debug.record.saved { assert!(f.metadata().unwrap().len() > 1000, "{f:?}"); }
    let size = |i: usize| crate::ctl::decode_png(&std::fs::read(&s.debug.record.saved[i].1).unwrap()).map(|p| (p.w, p.h)).unwrap();
    assert!(size(0).0 > 1080 && size(0) != size(1), "in its frame: {:?}", size(0));
    let mine: Vec<_> = s.debug.record.saved.iter().map(|f| f.1.clone()).collect();

    // The log, closed and opened again, then a crash.
    cmd("rec off");
    let folder = real.live.state().unwrap().join("screenshots");
    let files = || std::fs::read_dir(&folder).unwrap().flatten().map(|f| f.path()).collect::<std::collections::HashSet<_>>();
    let had = files();
    s.debug.part = Part::Log;
    sync(&mut s);
    until(&mut s, "the log", |s| s.debug.log.log.len() > 0);
    let before = s.debug.log.log.len();
    s.set_visible(false, false);
    s.set_visible(true, true);
    cmd("home");
    cmd("resume");
    until(&mut s, "more", |s| s.debug.log.log.len() > before);
    let kept: std::collections::HashSet<_> = (0..s.debug.log.log.shown()).map(|i| { let l = s.debug.log.log.at(i).unwrap(); (l.nanos, l.msg.clone()) }).collect();
    assert_eq!(kept.len(), s.debug.log.log.len(), "no line twice");
    cmd("open apksim://crash?kind=post");
    until(&mut s, "the crash", |s| s.debug.log.log.crash.as_ref().is_some_and(|c| c.1.contains("IllegalStateException")));
    println!("crash: {:?}", s.debug.log.log.crash);
    let end = Instant::now() + Duration::from_secs(15);
    while real.live.instances().iter().any(|i| i.port == port) { assert!(Instant::now() < end, "it never ended"); std::thread::sleep(Duration::from_millis(100)); }
    // As the look for instances finds it.
    s.instances.clear();
    s.selected = None;
    switched(&mut s);
    assert!(s.debug.log.past.as_ref().is_some_and(|l| l.crash.is_some() && l.len() > 20), "its log is kept");
    for f in mine { std::fs::remove_file(f).unwrap(); } // this test's own
    // The crash saved a replay by itself, though the recorder was off by then. Others may have crashed meanwhile: ask it whose it is.
    for f in files().difference(&had).filter(|f| f.to_string_lossy().ends_with("-crash.apkrec")) {
        let told = std::process::Command::new("/usr/bin/unzip").arg("-p").arg(f).arg("manifest.json").output().unwrap();
        if String::from_utf8_lossy(&told.stdout).contains(&format!("\"apk\":\"{}\"", real.inst.apk)) { std::fs::remove_file(f).unwrap(); }
    }
}

/// With `VANGI_REAL_TESTS=TEST.apk` and that one's app in `VANGI_REAL_APP`: no simulator is needed.
#[test]
#[ignore = "needs a real apksim"]
fn real_debug_instrumented_tests_run_stop_and_explain() {
    let (Ok(tests), Ok(app)) = (std::env::var("VANGI_REAL_TESTS"), std::env::var("VANGI_REAL_APP")) else { return println!("skipped: no test APK given") };
    let dir = crate::tests::scratch("a3-tests");
    std::fs::write(dir.join("launch.info"), format!("apk={app}\ndevice=phone\n")).unwrap();
    let mut s = State { backend: Arc::new(crate::ctl::Live::new()), auto: false, ..State::default() };
    s.instances = vec![Instance { pid: 0, port: 1, apk: "app.apk".into(), device: "phone".into(), owner: String::new(), dir: dir.clone(), emulated: false }];
    s.selected = Some(1);
    let mut run = |tests: &str, stop: bool| {
        s.debug.runs.apk = Some(tests.into());
        runs::start(&mut s);
        if stop { std::thread::sleep(Duration::from_millis(400)); runs::stop(&mut s); }
        until(&mut s, "the end", |s| s.debug.runs.finished());
        if stop {
            std::thread::sleep(Duration::from_millis(700));
            let left = std::process::Command::new("/bin/ps").args(["-axo", "command"]).output().unwrap();
            assert!(!String::from_utf8_lossy(&left.stdout).lines().any(|l| l.contains("--instrument") && l.contains(tests)), "the process is gone");
        }
        s.drain();
        let r = s.debug.runs.run.as_ref().unwrap();
        println!("{:?}: {} passed, {} failed of {}", r.phase, r.passed, r.failed, r.total);
        (r.phase.clone(), r.passed, r.failed)
    };
    assert_eq!(run(&tests, false), (Phase::Finished, 4, 1));
    assert!(matches!(run(&tests, true).0, Phase::Stopped));
    assert!(matches!(run(&app, false).0, Phase::Broken(e) if e.ends_with("not a test APK")));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_read_that_failed_is_forgotten_with_the_next_that_works() {
    let mut r = super::record::Record::default();
    r.error = Some("disk full".into());
    assert!(r.set(Err("timed out".into())));
    assert_eq!(r.unread.as_deref(), Some("timed out"));
    assert!(r.set(Ok(Default::default())) && r.unread.is_none(), "and is drawn again");
    assert_eq!(r.error.as_deref(), Some("disk full"), "what a button did stays until the next one");
}

/// A connection that is reset, not closed: macOS then refuses to set a timeout on it.
#[test]
fn the_last_lines_of_a_simulator_that_is_killed_are_not_lost() {
    for _ in 0..20 {
        let (mut s, _, l) = wired();
        s.tab = Tab::Debug;
        sync(&mut s);
        let (mut c, _) = l.accept().unwrap();
        c.peek(&mut [0; 9]).unwrap();
        c.write_all(format!("ok logwatch\n{}{}", say(1), say(2)).as_bytes()).unwrap();
        drop(c); // with the command unread, so this resets it
        until(&mut s, "the last lines", |s| s.debug.log.log.len() == 2);
        assert_eq!(s.debug.log.log.error, None);
    }
}
