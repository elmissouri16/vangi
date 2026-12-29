use std::sync::atomic::Ordering::SeqCst;
use std::sync::{Arc, Mutex};

use rune::{Env, Runtime};

use crate::ctl::Backend;
use crate::mock::Mock;
use crate::model::{Instance, Shot, State, Tab};
use crate::tests::{Streams, app, streaming, tap, until};
use crate::view::view;

/// A mock that notes which simulator each command went to.
struct Ports { inner: Mock, got: Mutex<Vec<(u16, String)>> }

impl Backend for Ports {
    fn instances(&self) -> Vec<Instance> { self.inner.instances() }
    fn command(&self, p: u16, c: &str) -> Result<String, String> { self.got.lock().unwrap().push((p, c.to_owned())); self.inner.command(p, c) }
    fn screenshot(&self, i: &Instance) -> Result<Shot, String> { self.inner.screenshot(i) }
    fn launch(&self, a: &str) -> Result<String, String> { self.inner.launch(a) }
}

impl Ports {
    fn of(&self, verb: &str) -> Vec<u16> { self.got.lock().unwrap().iter().filter(|(_, c)| c.split(' ').next() == Some(verb)).map(|(p, _)| *p).collect() }
}

fn ports() -> (Runtime<State>, Arc<Ports>) {
    let b = Arc::new(Ports { inner: Mock::new(), got: Mutex::default() });
    let mut s = State { backend: b.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    s.show_all();
    let mut rt = Runtime::new(s, view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    (rt, b)
}

/// Until what moves has arrived.
pub(crate) fn settle(rt: &mut Runtime<State>) { for _ in 0..60 { rt.frame(1.0 / 60.0); } }

/// The middle of a simulator's screen on the stage.
fn middle(rt: &Runtime<State>, port: u16) -> (f32, f32) { rt.find(&format!("phone-{port}")).unwrap_or_else(|| panic!("{port} is not on the stage")) }

pub(crate) fn live(s: &State, port: u16) -> bool {
    if s.selected == Some(port) { s.stream.as_ref().is_some_and(|x| x.live) } else { s.stash.get(&port).and_then(|k| k.stream.as_ref()).is_some_and(|x| x.live) }
}

fn all_three() -> (State, Arc<Streams>) {
    let (mut s, b) = streaming();
    s.show_all();
    until(&mut s, "three streams", |s| [7400, 7401, 7402].iter().all(|p| live(s, *p) && s.phone(*p).is_some_and(|x| x.shot.is_some())));
    assert_eq!((b.opened.load(SeqCst), b.closed.load(SeqCst), b.shots.load(SeqCst)), (3, 0, 0), "one each, and no screenshots");
    (s, b)
}

#[test]
fn choosing_among_those_on_the_stage_opens_and_closes_no_stream() {
    let (mut s, b) = all_three();
    for p in [7401, 7402, 7400, 7402] {
        s.select(p);
        assert!(s.shot.is_some() && live(&s, p), "its picture is there at once");
        assert_eq!(s.stage, [7400, 7401, 7402], "and none moves");
    }
    s.drain();
    assert_eq!((b.opened.load(SeqCst), b.closed.load(SeqCst)), (3, 0));
}

#[test]
fn a_stream_ends_with_its_place_on_the_stage() {
    let (mut s, b) = all_three();
    s.take_away(7401);
    until(&mut s, "only its own is closed", |_| b.closed.load(SeqCst) == 1);
    assert!(live(&s, 7400) && live(&s, 7402));
    s.take_away(7400); // the selected one
    until(&mut s, "and the selected one's", |_| b.closed.load(SeqCst) == 2);
    assert_eq!((s.selected, s.stage.clone(), live(&s, 7402)), (Some(7402), vec![7402], true));
    s.take_away(7402);
    assert_eq!(s.stage, [7402], "the last one stays");
    assert_eq!(b.opened.load(SeqCst), 3);
}

#[test]
fn nothing_streams_to_a_console_that_nobody_sees() {
    let (mut s, b) = all_three();
    crate::detach::seen(&mut s, None, false);
    until(&mut s, "all are closed", |_| b.closed.load(SeqCst) == 3);
    assert!(s.phone(7401).unwrap().shot.is_some(), "the pictures stay");
    crate::detach::seen(&mut s, None, true);
    until(&mut s, "all are back", |s| [7400, 7401, 7402].iter().all(|p| live(s, *p)));
    assert_eq!(b.opened.load(SeqCst), 6);
}

#[test]
fn a_locked_one_beside_is_covered_and_has_no_stream_until_it_is_unlocked() {
    let (mut s, b) = all_three();
    until(&mut s, "the first look", |s| s.stash.get(&7401).is_some_and(|k| !k.looking)); // or the next one would be left out
    b.command(7401, "lock").unwrap();
    s.look_beside();
    until(&mut s, "the lock", |s| s.phone(7401).unwrap().dev.behind.is_some());
    b.command(7401, "unlock").unwrap();
    s.look_beside();
    until(&mut s, "in front again, and live", |s| s.phone(7401).unwrap().dev.behind.is_none() && live(s, 7401));
}

#[test]
fn a_press_on_another_selects_it_and_is_its_first_touch() {
    let (mut rt, b) = ports();
    let (x, y) = middle(&rt, 7401);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.selected, Some(7401));
    rt.pointer_move(x, y - 40.0); // the same finger goes on
    rt.frame(1.0 / 60.0);
    rt.pointer_up(x, y - 40.0);
    rt.frame(1.0 / 60.0);
    let touched = b.of("touch");
    assert!(touched.len() >= 2 && touched.iter().all(|p| *p == 7401), "{:?}", b.got.lock().unwrap());
    assert!(rt.state.touch.is_none(), "and is lifted");
}

#[test]
fn the_wheel_scrolls_the_one_under_the_pointer_and_leaves_the_selection() {
    let (mut rt, b) = ports();
    let (x, y) = middle(&rt, 7402);
    rt.wheel_event(rune::WheelEvent::new(0.0, -40.0).at(x, y).precise(true));
    rt.frame(1.0 / 60.0);
    assert_eq!((rt.state.selected, b.of("wheel")), (Some(7400), vec![7402]));
}

#[test]
fn the_wheel_over_a_streamed_screen_does_not_build_the_view_again() {
    thread_local! { static BUILT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
    let (s, b) = all_three();
    let mut rt = Runtime::new(s, |s, cx| { BUILT.set(BUILT.get() + 1); crate::view::view(s, cx) }, (1160.0, 720.0), rune::Env { system_dark: true, scale: 1.0 });
    rt.check_live_only(false); // it builds the view to compare
    settle(&mut rt);
    for port in [7400, 7402] {
        let ((x, y), built) = (middle(&rt, port), BUILT.get());
        for _ in 0..20 { rt.wheel_event(rune::WheelEvent::new(0.0, -40.0).at(x, y).precise(true)); rt.frame(1.0 / 60.0); }
        assert_eq!(BUILT.get() - built, 0, "for {port}: its frames show it");
    }
    until(&mut rt.state, "all of it has been sent", |_| b.inner.sent().iter().filter(|c| c.starts_with("wheel")).count() >= 2);
}

#[test]
fn a_locked_one_beside_is_unlocked_by_one_click() {
    let (mut rt, b) = ports();
    b.command(7401, "lock").unwrap();
    rt.state.look_beside();
    tap(&mut rt, "beside-7402"); // anything that draws again
    settle(&mut rt);
    let (x, y) = middle(&rt, 7401);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!((rt.state.selected, b.of("unlock")), (Some(7401), vec![7401]));
}

#[test]
fn the_sidebar_puts_simulators_beside_each_other_and_takes_them_off() {
    let (mut rt, _) = app();
    assert!(rt.find("phone-7400").is_some() && rt.find("beside-7400").is_none(), "the only one there has nowhere to go");
    tap(&mut rt, "beside-7402");
    assert_eq!((rt.state.stage.clone(), rt.state.selected), (vec![7400, 7402], Some(7400)));
    assert!(rt.find("phone-7402").is_some() && rt.find("phone-7401").is_none());
    tap(&mut rt, "inst-7401"); // takes the selected one's place
    assert_eq!((rt.state.stage.clone(), rt.state.selected), (vec![7401, 7402], Some(7401)));
    tap(&mut rt, "stage-all"); // with several there: only the selected one
    assert_eq!(rt.state.stage, [7401]);
    tap(&mut rt, "stage-all"); // with one: all
    assert_eq!((rt.state.stage.len(), rt.state.selected), (3, Some(7401)));
}

#[test]
fn each_can_be_put_away_from_the_stage_and_one_that_ends_leaves_it() {
    let (mut rt, b) = ports();
    tap(&mut rt, "away-7400");
    assert_eq!((rt.state.stage.clone(), rt.state.selected), (vec![7401, 7402], Some(7401)));
    let _ = b.inner.command(7401, "quit");
    rt.state.refresh_instances();
    assert_eq!((rt.state.stage.clone(), rt.state.selected), (vec![7402], Some(7402)), "its neighbour is selected");
    assert!(!rt.state.stash.contains_key(&7401));
}

#[test]
fn one_launched_here_arrives_beside_the_others() {
    let (mut rt, _) = app();
    rt.state.arrive(7402);
    assert_eq!((rt.state.stage.clone(), rt.state.selected), (vec![7400, 7402], Some(7402)));
}

#[test]
fn every_screen_and_name_fits_the_stage_at_any_size() {
    for size in [(960.0, 660.0), (1160.0, 720.0), (1160.0, 1100.0), (2000.0, 1200.0)] {
        for (sidebar, panel) in [(true, true), (false, true), (true, false), (false, false)] {
            let mut s = State { backend: Arc::new(Mock::new()), sync: true, auto: false, sidebar, panel, ..State::default() };
            s.refresh_instances();
            s.show_all();
            let mut rt = Runtime::new(s, view, size, Env { system_dark: true, scale: 1.0 });
            settle(&mut rt);
            let [sx, sy, sw, sh] = rt.presented("stage").unwrap().0;
            let mut seen: Vec<[f32; 4]> = vec![];
            for key in ["phone-7400", "phone-7401", "phone-7402", "nav-back", "nav-pick", "hint"] {
                let [x, y, w, h] = rt.presented(key).unwrap().0;
                assert!(x >= sx && y >= sy && x + w <= sx + sw && y + h <= sy + sh, "{key} at {size:?}: {:?} in {:?}", [x, y, w, h], [sx, sy, sw, sh]);
                assert!(seen.iter().all(|o| x >= o[0] + o[2] || o[0] >= x + w || y >= o[1] + o[3] || o[1] >= y + h), "{key} at {size:?} lies over another");
                seen.push([x, y, w, h]);
            }
        }
    }
}

// ── the sides ──────────────────────────────────────────────────────────────

#[test]
fn both_sides_close_and_open_and_the_screen_takes_their_room() {
    let (mut rt, _) = app();
    let room = |rt: &Runtime<State>| rt.presented("stage").unwrap().0[2];
    let first = room(&rt);
    tap(&mut rt, "toggle-sidebar");
    settle(&mut rt);
    assert!(rt.find("inst-7400").is_none() && rt.find("launch").is_none() && room(&rt) > first + 200.0);
    let second = room(&rt);
    tap(&mut rt, "toggle-panel");
    settle(&mut rt);
    assert!(rt.find("tab-device").is_none() && room(&rt) > second + 300.0);
    tap(&mut rt, "toggle-sidebar");
    tap(&mut rt, "toggle-panel");
    settle(&mut rt);
    assert!(rt.find("inst-7400").is_some() && rt.find("tab-device").is_some());
    assert_eq!(room(&rt), first);
}

#[test]
fn a_closed_panel_reads_nothing_for_its_tab_and_a_menu_item_for_a_tab_opens_it() {
    let (mut rt, _) = app();
    tap(&mut rt, "tab-inspect");
    assert!(rt.state.on_show(Tab::Inspect));
    tap(&mut rt, "toggle-panel");
    assert!(!rt.state.on_show(Tab::Inspect));
    rt.update(|s, _| crate::menu::show(s, Tab::App));
    assert!(rt.state.panel && rt.state.on_show(Tab::App));
}

#[test]
fn a_launch_that_fails_is_seen_with_the_sidebar_closed() {
    let (mut rt, _) = app();
    rt.state.note = Some(Err("no such file".into()));
    tap(&mut rt, "toggle-sidebar");
    assert!(rt.find("note").is_some());
}

// ── with apksim ────────────────────────────────────────────────────────────

/// Two simulators streaming at once: both keep their rate, a choice between them costs no stream, and one that
/// is put away is let go of while the other goes on.
#[test]
#[ignore = "needs apksim installed and an APK in VANGI_REAL_APK"]
fn real_beside_two_at_once() {
    use crate::model::Picture;
    use std::time::{Duration, Instant};

    let (one, two) = (crate::tests::Real::launch(), crate::tests::Real::launch());
    let (a, b) = (one.inst.port, two.inst.port);
    let mut s = State { backend: one.live.clone(), auto: false, ..State::default() };
    s.instances = vec![one.inst.clone(), two.inst.clone()];
    s.select(a);
    s.show_beside(b);
    until(&mut s, "both stream", |s| live(s, a) && live(s, b) && s.phone(a).unwrap().shot.is_some() && s.phone(b).unwrap().shot.is_some());
    let surface = |s: &State, p| match s.phone(p).and_then(|x| x.shot) { Some((Picture::Live(x), w, h)) => (x.clone(), *w, *h), _ => panic!("{p} is not streamed") };
    let (sa, w, h) = surface(&s, a);
    let (sb, ..) = surface(&s, b);
    let scroll = |s: &mut State, wher: &str| {
        let (mut ra, mut rb, mut fa, mut fb, t) = (sa.revision(), sb.revision(), 0, 0, Instant::now());
        for i in 0..20 {
            for p in [a, b] { s.wheel_over(p, (100.0, 200.0), if i % 2 == 0 { -64.0 } else { 64.0 }, (w as f32 / 2.0, h as f32 / 2.0)); }
            let next = Instant::now() + Duration::from_millis(100);
            while Instant::now() < next {
                if sa.revision() != ra { ra = sa.revision(); fa += 1; }
                if sb.revision() != rb { rb = sb.revision(); fb += 1; }
                std::thread::sleep(Duration::from_micros(500));
            }
        }
        let secs = t.elapsed().as_secs_f64();
        println!("{wher}: {:.0} and {:.0} frames a second at {w}x{h}", f64::from(fa) / secs, f64::from(fb) / secs);
        assert!(f64::from(fa) / secs > 30.0 && f64::from(fb) / secs > 30.0);
    };
    scroll(&mut s, "on the stage");

    // Each in its own window, with the console covered: the same streams go on.
    for p in [a, b] { crate::detach::leave(&mut s, p, None); }
    crate::detach::seen(&mut s, None, false);
    scroll(&mut s, "in their own windows");
    crate::detach::seen(&mut s, None, true);
    for p in [a, b] { crate::detach::attach(&mut s, p); }

    s.select(b);
    assert!(live(&s, a) && live(&s, b), "both go on");
    assert!(s.log.iter().all(|l| l.reply.is_ok()), "no stream was refused");
    s.take_away(a);
    // Only one can watch a simulator: that another may now shows that this one has let go.
    std::thread::sleep(Duration::from_millis(200));
    let mut other = one.state();
    until(&mut other, "it can be watched again", |s| s.stream.as_ref().is_some_and(|x| x.live));
    assert!(live(&s, b));
}
