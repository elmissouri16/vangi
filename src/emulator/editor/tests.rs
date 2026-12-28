use std::sync::Arc;

use rune::{Env, Runtime};

use super::*;
use crate::mock::Mock;
use crate::tests::{pick, tap};

fn own(running: bool) -> (Runtime<State>, Arc<Mock>) {
    let mock = Arc::new(Mock::new());
    if running { mock.emulator(true); }
    let mut s = State { backend: mock.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    manager::look(&mut s);
    getting::look(&mut s);
    s.drain();
    let mut rt = Runtime::new(s, manager::view, (560.0, 1400.0), Env { system_dark: true, scale: 1.0 });
    rt.set_window_key(Some(manager::KEY));
    settle(&mut rt);
    (rt, mock)
}

fn settle(rt: &mut Runtime<State>) { rt.update(|s, _| { s.drain(); }); for _ in 0..3 { rt.frame(1.0 / 60.0); } }
fn click(rt: &mut Runtime<State>, key: &str) { tap(rt, key); settle(rt); }
fn choose(rt: &mut Runtime<State>, key: &str, id: &str) { pick(rt, key, id); settle(rt); }
fn sent(mock: &Mock) -> Vec<String> { mock.sent().into_iter().filter(|c| ["make ", "change ", "erase ", "get "].iter().any(|v| c.starts_with(v))).collect() }
fn has(rt: &Runtime<State>, key: &str) -> bool { rt.find(key).is_some() }
fn edit(rt: &mut Runtime<State>, f: fn(&mut Editor)) { rt.update(|s, _| f(s.android.edit.as_mut().unwrap())); settle(rt); }

#[test]
fn a_device_is_made_with_a_name_that_follows_its_model() {
    let (mut rt, mock) = own(false);
    click(&mut rt, "device-new");
    assert_eq!(rt.state.android.edit.as_ref().unwrap().name.text, "Pixel 9 (2)", "one is there");
    choose(&mut rt, "pick-model", "pixel_tablet");
    assert_eq!(rt.state.android.edit.as_ref().unwrap().name.text, "Pixel Tablet");
    edit(&mut rt, |e| e.name = TextEdit::new("Mine"));
    choose(&mut rt, "pick-model", "pixel_8");
    choose(&mut rt, "pick-ram", "4096");
    choose(&mut rt, "pick-android", "android-30/google_apis/arm64-v8a");
    click(&mut rt, "set-sound");
    click(&mut rt, "editor-save");
    assert_eq!(sent(&mock), ["make Mine android-30/google_apis/arm64-v8a"]);
    assert!(rt.state.android.edit.is_none() && has(&rt, "device-start-Mine"));
    let (made, _) = rt.state.backend.setup("Mine").unwrap();
    assert_eq!((made.model.as_deref(), made.size, made.ram, made.sound), (Some("pixel_8"), (1080, 2400), 4096, false));
}

#[test]
fn a_screen_of_its_own_is_typed() {
    let (mut rt, mock) = own(false);
    click(&mut rt, "device-new");
    choose(&mut rt, "pick-model", CUSTOM);
    for (size, dpi) in [("wide", "420"), ("1080 x 24", "420"), ("1080 x 2400", "")] {
        rt.update(|s, _| { let e = s.android.edit.as_mut().unwrap(); (e.size, e.dpi) = (TextEdit::new(size), TextEdit::new(dpi)); });
        settle(&mut rt);
        click(&mut rt, "editor-save");
        assert!(has(&rt, "editor-error") && sent(&mock).is_empty(), "{size} {dpi}");
    }
    edit(&mut rt, |e| (e.size, e.dpi) = (TextEdit::new("800×600"), TextEdit::new(" 160 ")));
    click(&mut rt, "editor-save");
    let id = sent(&mock)[0].split(' ').nth(1).unwrap().to_owned();
    let (made, _) = rt.state.backend.setup(&id).unwrap();
    assert_eq!((made.model, made.size, made.dpi), (None, (800, 600), 160));
}

#[test]
fn a_version_can_be_got_on_the_way() {
    let (mut rt, mock) = own(false);
    click(&mut rt, "device-new");
    choose(&mut rt, "pick-android", GET);
    assert!(has(&rt, "kind-default") && !has(&rt, "editor-save"));
    // And back without one.
    click(&mut rt, "get-back");
    assert!(has(&rt, "editor-save"));
    choose(&mut rt, "pick-android", GET);
    click(&mut rt, "get-android-33-google_apis_playstore-arm64-v8a-go");
    assert!(has(&rt, "editor-save"), "the device goes on by itself");
    assert_eq!(rt.state.android.edit.as_ref().unwrap().now.version, "android-33/google_apis_playstore/arm64-v8a");
    click(&mut rt, "editor-save");
    assert_eq!(sent(&mock), ["get android-33/google_apis_playstore/arm64-v8a", "make Pixel_9_(2) android-33/google_apis_playstore/arm64-v8a"]);
}

#[test]
fn a_device_is_changed_and_its_android_stays_until_it_is_empty() {
    let (mut rt, mock) = own(false);
    click(&mut rt, "device-edit-tests");
    assert!(has(&rt, "device-size") && !has(&rt, "pick-android") && !has(&rt, "pick-storage"));
    // Nothing has changed: there is nothing to save.
    click(&mut rt, "editor-save");
    assert!(rt.state.android.edit.is_none() && sent(&mock).is_empty());
    click(&mut rt, "device-edit-tests");
    choose(&mut rt, "pick-ram", "2560");
    edit(&mut rt, |e| e.name = TextEdit::new("Taken"));
    click(&mut rt, "editor-save");
    assert!(has(&rt, "editor-error"));
    edit(&mut rt, |e| e.name = TextEdit::new("Robot"));
    click(&mut rt, "editor-save");
    assert_eq!(sent(&mock).last().unwrap(), "change tests 3072 MB to 2560 MB");
    assert_eq!(rt.state.android.done.as_deref(), Some("Saved Robot."));
}

#[test]
fn erasing_asks_and_opens_what_was_fixed() {
    let (mut rt, mock) = own(false);
    click(&mut rt, "device-edit-tests");
    click(&mut rt, "erase");
    click(&mut rt, "erase-cancel");
    assert!(!has(&rt, "erase-go") && sent(&mock).is_empty());
    click(&mut rt, "erase");
    click(&mut rt, "erase-go");
    assert_eq!(sent(&mock), ["erase tests"]);
    assert!(has(&rt, "pick-android") && has(&rt, "pick-storage") && !has(&rt, "erase"));
    assert!(rt.state.android.done.as_deref().unwrap().starts_with("Erased the data of Android 14 Emulator."));
}

#[test]
fn a_running_one_can_be_changed_but_not_erased() {
    let (mut rt, mock) = own(true);
    click(&mut rt, "device-edit-pixel_9");
    assert!(has(&rt, "editor-runs"));
    click(&mut rt, "erase");
    assert!(has(&rt, "erase-busy") && !has(&rt, "erase-go"));
    choose(&mut rt, "pick-cores", "2");
    click(&mut rt, "editor-save");
    assert_eq!(sent(&mock).len(), 1);
    assert_eq!(rt.state.android.done.as_deref(), Some("Saved. Pixel 9 takes it over at its next start."));
}

#[test]
fn another_one_like_it() {
    let (mut rt, mock) = own(false);
    click(&mut rt, "device-edit-tests");
    click(&mut rt, "duplicate");
    let e = rt.state.android.edit.as_ref().unwrap();
    assert!(e.of.is_none() && e.fresh && e.name.text == "Android 14 Emulator copy" && !e.now.quick);
    click(&mut rt, "editor-cancel");
    assert_eq!(sent(&mock), Vec::<String>::new());
    assert!(has(&rt, "device-new"), "{}", rt.state.android.edit.is_some());
}

#[test]
fn the_macs_camera_is_asked_for_when_it_is_chosen() {
    let (mut rt, mock) = own(false);
    let asked = |m: &Mock| m.sent().iter().filter(|c| *c == "ask for the camera").count();
    click(&mut rt, "device-new");
    choose(&mut rt, "pick-front", "none");
    assert_eq!(asked(&mock), 0);
    choose(&mut rt, "pick-front", "mac");
    choose(&mut rt, "pick-back", "mac");
    assert!(!has(&rt, "camera-settings") && asked(&mock) == 1);
    click(&mut rt, "editor-save");
    let id = sent(&mock)[0].split(' ').nth(1).unwrap().to_owned();
    let made = rt.state.backend.setup(&id).unwrap().0;
    assert_eq!((made.front, made.back), (Eye::Mac, Eye::Mac));
    // Looked at later it is not asked about again.
    mock.eye(Access::NotAsked);
    click(&mut rt, &format!("device-edit-{id}"));
    assert_eq!(asked(&mock), 1);
}

#[test]
fn a_refused_camera_says_so_until_it_is_allowed() {
    let (mut rt, mock) = own(false);
    mock.eye(Access::No);
    click(&mut rt, "device-new");
    choose(&mut rt, "pick-back", "mac");
    assert!(has(&rt, "cameras-refused") && has(&rt, "camera-settings"));
    mock.eye(Access::Yes);
    rt.update(|s, _| manager::look(s));
    settle(&mut rt);
    assert!(!has(&rt, "cameras-refused") && !has(&rt, "camera-settings"));
    mock.eye(Access::CannotAsk);
    rt.update(|s, _| manager::look(s));
    settle(&mut rt);
    assert!(has(&rt, "cameras-finder"));
}

#[test]
fn a_start_without_the_camera_says_why() {
    let (mut rt, mock) = own(false);
    mock.eye(Access::No);
    click(&mut rt, "device-edit-pixel_9");
    choose(&mut rt, "pick-front", "mac");
    click(&mut rt, "editor-save");
    click(&mut rt, "device-start-pixel_9");
    let note = rt.state.note.clone().unwrap().unwrap_err();
    assert!(note.starts_with("Pixel 9 has a made-up picture for a camera: macOS"), "{note}");
}
