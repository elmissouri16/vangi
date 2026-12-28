use std::sync::atomic::{AtomicUsize, Ordering};

use rune::{Env, Runtime};

use super::*;
use crate::tests::{app, tap};

/// The window itself, as it is after a click on Detach in the console.
fn own(size: (f32, f32)) -> (Runtime<State>, Arc<crate::mock::Mock>) {
    let (mut rt, mock) = app();
    tap(&mut rt, "nav-detach");
    let mut s = State { backend: mock.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    s.detached.open = rt.state.detached.open;
    let mut rt = Runtime::new(s, view, size, Env { system_dark: true, scale: 1.0 });
    rt.set_window_key(Some(KEY));
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    (rt, mock)
}

#[test]
fn the_screen_leaves_the_console_and_comes_back() {
    let (mut rt, mock) = app();
    assert!(rt.find("screen").is_some() && rt.find("away").is_none());
    tap(&mut rt, "nav-detach");
    assert!(rt.state.detached.open);
    assert!(rt.find("screen").is_none() && rt.find("away").is_some() && rt.find("nav-detach").is_none(), "it is in one place at a time");
    tap(&mut rt, "nav-home");
    assert!(mock.sent().contains(&"home".to_owned()), "the console still drives it");
    tap(&mut rt, "app-dark");
    assert_eq!(rt.state.dev.dark, Some(true));
    tap(&mut rt, "away-back");
    assert!(!rt.state.detached.open && rt.find("screen").is_some());
    // From the menu, and closed by its own button.
    rt.update(toggle);
    assert!(rt.state.detached.open);
    rt.update(|s, _| closed(s));
    rt.frame(1.0 / 60.0);
    assert!(!rt.state.detached.open && rt.find("screen").is_some());
}

#[test]
fn nothing_to_detach_without_a_simulator() {
    let mut rt = Runtime::new(State { sync: true, auto: false, ..State::default() }, crate::view::view, (1160.0, 720.0), Env::default());
    rt.update(toggle);
    assert!(!rt.state.detached.open);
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
    let (mut rt, mock) = own((380.0, 780.0));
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
    let (rt, _) = own((260.0, 320.0));
    for key in ["screen", "whose", "nav-back", "console"] {
        let ([x, y, w, h], ..) = rt.presented(key).unwrap();
        assert!(x >= 0.0 && y >= 0.0 && x + w <= 260.0 && y + h <= 320.0, "{key} at {x},{y} {w}x{h}");
    }
}

#[test]
fn the_instance_is_watched_while_either_window_is_in_sight() {
    let mut s = State { sync: true, auto: false, ..State::default() };
    seen(&mut s, false, false);
    assert!(!s.visible, "the console is covered, and there is no other");
    seen(&mut s, false, true);
    s.detached.open = true;
    seen(&mut s, false, false);
    assert!(s.visible, "covered, but the screen has its own window");
    seen(&mut s, true, false);
    assert!(!s.visible);
    seen(&mut s, false, true);
    assert!(s.visible && !s.watched, "the settings are in sight, but not the screen: no frames then");
    s.refresh_view();
    assert!(s.shot.is_none());
    seen(&mut s, false, false);
    seen(&mut s, true, true);
    assert!(s.visible && s.watched);
    closed(&mut s);
    assert!(!s.visible, "the console is still covered");
}

#[test]
fn both_windows_go_by_one_clock() {
    let mut s = State::default();
    assert_eq!(ahead(&mut s, 500.0, false), 0.0);
    // The second window's clock starts at nought.
    let by = ahead(&mut s, 0.0, true);
    assert!((500.0..501.0).contains(&by), "{by}");
    assert_eq!(ahead(&mut s, 7.0, true), by, "and it stays that far behind");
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
