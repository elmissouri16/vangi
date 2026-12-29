use std::sync::atomic::{AtomicUsize, Ordering};

use rune::{Env, Runtime};

use super::*;
use crate::beside::tests::{live, settle};
use crate::mock::Mock;
use crate::tests::{app, streaming, tap, until};

/// A simulator's window itself, as it is after a click on Detach in the console, with all three running.
fn own(port: u16, size: (f32, f32)) -> (Runtime<State>, Arc<Mock>) {
    let mock = Arc::new(Mock::new());
    let mut s = State { backend: mock.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    s.show_all();
    s.look_beside();
    leave(&mut s, port, None);
    let mut rt = Runtime::new(s, view, size, Env { system_dark: true, scale: 1.0 });
    rt.set_window_key(Some(&key(port)));
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    (rt, mock)
}

#[test]
fn the_only_screen_leaves_the_console_and_comes_back() {
    let (mut rt, mock) = app();
    assert!(rt.find("screen").is_some() && rt.find("away").is_none());
    tap(&mut rt, "nav-detach");
    settle(&mut rt);
    assert!(rt.state.detached.has(7400) && rt.state.stage.is_empty());
    assert!(rt.find("screen").is_none() && rt.find("away").is_some() && rt.find("nav-detach").is_none(), "it is in one place at a time");
    tap(&mut rt, "nav-home");
    assert!(mock.sent().contains(&"home".to_owned()), "the console still drives it");
    tap(&mut rt, "app-dark");
    assert_eq!(rt.state.dev.dark, Some(true));
    tap(&mut rt, "away-back");
    settle(&mut rt);
    assert!(!rt.state.detached.has(7400) && rt.find("screen").is_some());
    // From the menu, and closed by its own button.
    rt.update(toggle);
    assert!(rt.state.detached.has(7400));
    rt.update(|s, _| closed(s, 7400));
    settle(&mut rt);
    assert!(rt.find("screen").is_some());
    assert_eq!(rt.state.stage, [7400]);
}

#[test]
fn each_goes_to_its_own_window_and_back_to_its_place() {
    let (mut rt, _) = app();
    tap(&mut rt, "stage-all");
    settle(&mut rt);
    assert!(rt.find("nav-detach").is_none(), "each has its own button");
    tap(&mut rt, "detach-7401");
    settle(&mut rt);
    tap(&mut rt, "detach-7400"); // the selected one
    settle(&mut rt);
    let s = &rt.state;
    assert_eq!((s.stage.clone(), s.detached.ports().collect::<Vec<_>>(), s.selected), (vec![7402], vec![7401, 7400], Some(7400)));
    assert!(rt.find("phone-7402").is_some() && rt.find("phone-7400").is_none() && rt.find("away").is_none());
    // Choosing one that has a window changes nothing on the stage, nor does Show All.
    tap(&mut rt, "inst-7401");
    assert_eq!((rt.state.selected, rt.state.stage.clone()), (Some(7401), vec![7402]));
    rt.state.show_all();
    rt.state.show_one();
    assert_eq!(rt.state.stage, [7402]);
    tap(&mut rt, "detach-7402"); // the last one there, which is not selected
    settle(&mut rt);
    assert!(rt.state.stage.is_empty() && rt.find("away").is_some());
    for p in [7402, 7400, 7401] { tap(&mut rt, &format!("back-{p}")); settle(&mut rt); }
    let mut back = rt.state.stage.clone();
    back.sort();
    assert_eq!((back, rt.state.detached.len(), rt.state.selected), (vec![7400, 7401, 7402], 0, Some(7401)));
}

#[test]
fn one_beside_goes_back_to_where_it_stood() {
    let (mut rt, _) = app();
    rt.state.show_all();
    rt.update(|s, tx| detach(s, 7401, tx));
    assert_eq!(rt.state.stage, [7400, 7402]);
    rt.update(|s, _| attach(s, 7401));
    assert_eq!(rt.state.stage, [7400, 7401, 7402]);
}

#[test]
fn a_choice_in_the_sidebar_leaves_the_windows_alone() {
    let (mut rt, _) = app();
    rt.update(toggle);
    rt.update(|s, _| s.select(7401));
    assert_eq!((rt.state.stage.clone(), rt.state.detached.has(7400)), (vec![7401], true));
    rt.update(|s, _| s.select(7400));
    rt.update(|s, _| s.select(7402));
    assert_eq!(rt.state.stage, [7402], "it takes the place of the one that was there");
}

#[test]
fn a_window_goes_with_its_simulator() {
    let (mut rt, mock) = app();
    rt.state.show_all();
    rt.update(|s, tx| { detach(s, 7400, tx); detach(s, 7401, tx); });
    let _ = crate::ctl::Backend::command(&*mock, 7400, "quit");
    rt.update(|s, _| s.refresh_instances());
    let s = &rt.state;
    assert_eq!((s.detached.ports().collect::<Vec<_>>(), s.stage.clone(), s.selected), (vec![7401], vec![7402], Some(7402)));
    rt.update(|s, _| closed(s, 7400)); // word of its closing comes later
    assert_eq!(rt.state.stage, [7402]);
}

#[test]
fn nothing_to_detach_without_a_simulator() {
    let mut rt = Runtime::new(State { sync: true, auto: false, ..State::default() }, crate::view::view, (1160.0, 720.0), Env::default());
    rt.update(toggle);
    rt.update(|s, tx| detach(s, 7400, tx));
    assert_eq!(rt.state.detached.len(), 0);
}

#[test]
fn a_finger_does_not_stay_down_on_a_screen_that_leaves() {
    let (mut rt, mock) = app();
    rt.state.press((100.0, 200.0), (270.0, 585.0));
    assert!(rt.state.touch.is_some());
    rt.update(toggle);
    assert!(rt.state.touch.is_none() && mock.sent().iter().any(|c| c.starts_with("touch cancel")), "{:?}", mock.sent());
}

#[test]
fn its_own_window_takes_taps_and_keys_and_fits_the_screen_to_its_size() {
    let (mut rt, mock) = own(7400, (380.0, 780.0));
    let ([x, y, w, h], ..) = rt.presented("screen").unwrap();
    assert!(x >= 0.0 && y >= 0.0 && x + w <= 380.0 && y + h <= 780.0);
    assert!((w / h - 540.0 / 1170.0).abs() < 0.01, "{w}x{h}");
    assert!(h > 640.0, "most of the window: {h}");
    let nav = rt.presented("nav-back").unwrap().0;
    assert!(nav[1] >= 0.0 && nav[1] + nav[3] <= BAND && y >= BAND, "the buttons are in the band, and the screen is all under it: none lies under the window's own");
    tap(&mut rt, "screen");
    assert!(mock.sent().iter().any(|c| c.starts_with("tap ") || c.starts_with("touch ")), "{:?}", mock.sent());
    tap(&mut rt, "nav-back");
    assert!(mock.sent().contains(&"back".to_owned()));
    let (rt, _) = own(7400, (260.0, 320.0));
    for key in ["screen", "whose", "nav-back", "console"] {
        let ([x, y, w, h], ..) = rt.presented(key).unwrap();
        assert!(x >= 0.0 && y >= 0.0 && x + w <= 260.0 && y + h <= 320.0, "{key} at {x},{y} {w}x{h}");
    }
}

#[test]
fn a_window_stays_on_its_simulator_whichever_is_selected() {
    let (mut rt, _) = own(7401, (380.0, 780.0));
    assert_eq!(rt.state.selected, Some(7400));
    assert!(rt.find("screen").is_some());
    tap(&mut rt, "nav-home");
    assert_eq!((rt.state.selected, rt.state.dev.behind.as_deref()), (Some(7401), Some("home")), "its buttons are for its own");
    assert!(rt.state.stash[&7400].dev.behind.is_none());
    rt.update(|s, _| s.send("resume"));
    settle(&mut rt);
    // A finger, and keys after another has been selected.
    tap(&mut rt, "screen");
    rt.update(|s, _| s.select(7400));
    rt.key(rune::Key::Text("a".into()).into());
    settle(&mut rt);
    assert_eq!(rt.state.selected, Some(7401));
}

#[test]
fn a_simulator_is_streamed_while_the_window_that_shows_it_is_in_sight() {
    let (mut s, b) = streaming();
    s.show_all();
    until(&mut s, "three streams", |s| [7400, 7401, 7402].iter().all(|p| live(s, *p)));
    leave(&mut s, 7400, None); // the selected one
    leave(&mut s, 7401, None);
    assert_eq!(b.opened.load(Ordering::SeqCst), 3, "moving costs no stream");
    seen(&mut s, None, false);
    until(&mut s, "only the console's is closed", |_| b.closed.load(Ordering::SeqCst) == 1);
    assert!(s.visible && live(&s, 7400) && live(&s, 7401));
    seen(&mut s, Some(7401), false);
    until(&mut s, "and that of a covered window", |_| b.closed.load(Ordering::SeqCst) == 2);
    assert!(live(&s, 7400) && !live(&s, 7401));
    s.select(7401);
    assert!(!s.watched && s.stream.is_none() && live(&s, 7400), "to select it does not make it seen");
    seen(&mut s, Some(7400), false);
    until(&mut s, "none is left", |_| b.closed.load(Ordering::SeqCst) == 3);
    assert!(!s.visible);
    seen(&mut s, Some(7401), true);
    until(&mut s, "the one that is back", |s| live(s, 7401));
    assert_eq!(b.opened.load(Ordering::SeqCst), 4);
}

#[test]
fn the_same_app_twice_is_told_apart_by_a_number_that_stays() {
    let mock = Arc::new(Mock::new());
    mock.copy(7401);
    let mut s = State { backend: mock.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    assert_eq!([7400, 7401, 7402].map(|p| s.name(p)), ["ComposeApp-debug.apk (1)", "ComposeApp-debug.apk (2)", "flutter-gallery.apk"]);
    let _ = crate::ctl::Backend::command(&*mock, 7400, "quit");
    s.refresh_instances();
    assert_eq!(s.name(7401), "ComposeApp-debug.apk (2)", "it is not renamed under one's hands");
}

#[test]
fn a_new_window_is_as_large_as_the_one_that_was_sized_last() {
    let (phone, emulator) = ((822.0, 1782.0), (1080.0, 2340.0));
    let same = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0;
    assert!(same(first(phone, None, None), first(emulator, None, None)));
    let (mut rt, _) = app();
    // The first one is made larger, on a display of two pixels a point.
    let at = |w: f32, h: f32, full| WindowPlacement { position: (0, 0), content_position: (0, 0), content_size: ((w * 2.0) as u32, (h * 2.0) as u32), scale: 2.0, maximized: false, minimized: false,
        full_screen: full, restore: None, display: None, work_area: Some(((0, 0), (3024, 1890))) };
    placed(&mut rt.state, 7400, at(466.0, 930.0, false));
    let area = rt.state.detached.area;
    let next = first(shape(&rt.state, 7401), area, None);
    assert!(same(next, (466.0, 930.0)) || next.1 > 900.0 && next.1 <= 931.0, "{next:?}");
    // It stays on the display, and a window over all of it is no measure.
    assert!(first(phone, Some(4_000_000.0), Some((1512.0, 945.0))).1 <= 945.5);
    placed(&mut rt.state, 7400, at(1512.0, 945.0, true));
    assert_eq!(rt.state.detached.area, area);
}

#[test]
fn a_new_window_opens_beside_the_last_one_or_over_it_where_the_screen_ends() {
    let at = |x: i32| WindowPlacement { position: (x, 200), content_position: (x, 200), content_size: (800, 1400), scale: 2.0, maximized: false, minimized: false,
        full_screen: false, restore: None, display: Some(((0, 0), (3000, 2000))), work_area: None };
    assert_eq!(next_to(&at(100), 400.0), (50.0 + 400.0 + APART, 100.0));
    assert_eq!(next_to(&at(2000), 400.0), (1000.0 + STEP, 100.0 + STEP));
}

#[test]
fn all_windows_go_by_one_clock() {
    let mut s = State::default();
    leave(&mut s, 7400, None);
    assert_eq!(ahead(&mut s, 500.0, None), 0.0);
    // The second window's clock starts at nought.
    let by = ahead(&mut s, 0.0, Some(7400));
    assert!((500.0..501.0).contains(&by), "{by}");
    assert_eq!(ahead(&mut s, 7.0, Some(7400)), by, "and it stays that far behind");
}

#[test]
fn a_frame_wakes_the_console_and_the_window_that_shows_it() {
    let (woken, frames) = (Arc::new(AtomicUsize::new(0)), LiveRev::new());
    let w = woken.clone();
    let wake = waker(Some(Arc::new(move || { w.fetch_add(1, Ordering::SeqCst); })), frames.clone());
    wake();
    wake();
    assert_eq!((woken.load(Ordering::SeqCst), frames.get()), (2, 2));
    waker(None, frames.clone())();
    assert_eq!(frames.get(), 3);
}

#[test]
fn closing_the_console_leaves_the_windows_and_gives_up_control_with_the_last_of_them() {
    let (mut rt, mock) = app();
    rt.state.show_all();
    rt.update(|s, tx| detach(s, 7401, tx));
    rt.state.manage.held.push(7400);
    let released = |m: &Mock| m.sent().contains(&"claim release".to_owned());
    rt.update(|s, _| console_closed(s));
    let s = &rt.state;
    assert!(s.visible && s.in_sight(7401) && !s.in_sight(7400) && !released(&mock));
    rt.update(|s, _| closed(s, 7401));
    assert!(!rt.state.visible && released(&mock));
    assert!(rt.state.stage.contains(&7401), "there when the console is opened again");
    rt.update(|s, _| seen(s, None, true));
    assert!(rt.state.visible && rt.state.in_sight(7401));
}

#[test]
fn control_is_given_up_too_when_the_last_window_goes_with_its_simulator() {
    let (mut rt, mock) = app();
    rt.state.show_all();
    rt.update(|s, tx| detach(s, 7401, tx));
    rt.state.manage.held.push(7400);
    rt.update(|s, _| console_closed(s));
    let _ = crate::ctl::Backend::command(&*mock, 7401, "quit");
    rt.update(|s, _| s.refresh_instances());
    rt.update(|s, _| closed(s, 7401)); // word of its closing comes later
    assert!(!rt.state.visible && rt.state.detached.len() == 0);
    assert!(mock.sent().contains(&"claim release".to_owned()), "nobody is left who could use it");
}

#[test]
fn a_menu_item_is_for_the_phone_whose_window_is_in_front() {
    let (mut rt, mock) = app();
    rt.update(|s, tx| detach(s, 7401, tx));
    focused(&mut rt.state, 7401, true);
    let choose = |rt: &mut Runtime<State>, id: &str| {
        let item = crate::menu::items().into_iter().find(|i| i.item_id() == id).unwrap();
        rt.update(move |s, tx| { item.invoke(s, tx); });
        rt.state.selected
    };
    // One that has just been launched is selected behind it.
    rt.state.select(7402);
    mock.sent();
    assert_eq!(choose(&mut rt, "restart"), Some(7401));
    settle(&mut rt);
    assert!(mock.sent().contains(&"restart".to_owned()));
    rt.state.select(7402);
    assert_eq!(choose(&mut rt, "next"), Some(7400), "going through them starts at the selected one");
    // The console has the keys.
    focused(&mut rt.state, 7401, false);
    assert_eq!(choose(&mut rt, "home"), Some(7400));
    // Its window is brought back to the console, and is in front of nothing any more.
    focused(&mut rt.state, 7401, true);
    rt.state.select(7402);
    assert_eq!(choose(&mut rt, "detach"), Some(7401));
    assert!(!rt.state.detached.has(7401));
    rt.state.select(7402);
    assert_eq!(choose(&mut rt, "home"), Some(7402));
}
