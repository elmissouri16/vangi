use std::sync::Arc;

use rune::{Env, Runtime};

use super::*;
use crate::mock::{EMULATOR, Mock};
use crate::tests::tap;

/// The window itself, with one device running or none.
fn own(running: bool) -> (Runtime<State>, Arc<Mock>) {
    let mock = Arc::new(Mock::new());
    if running { mock.emulator(true); }
    let mut s = State { backend: mock.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    look(&mut s);
    s.drain();
    let mut rt = Runtime::new(s, view, (560.0, 900.0), Env { system_dark: true, scale: 1.0 });
    rt.set_window_key(Some(KEY));
    settle(&mut rt);
    (rt, mock)
}

fn settle(rt: &mut Runtime<State>) { rt.update(|s, _| { s.drain(); }); for _ in 0..3 { rt.frame(1.0 / 60.0); } }
fn click(rt: &mut Runtime<State>, key: &str) { tap(rt, key); settle(rt); }
fn deleted(mock: &Mock) -> Vec<String> { mock.sent().into_iter().filter(|c| c.starts_with("delete ")).collect() }

const A14: &str = "version-android-34-aosp_atd-arm64-v8a";
const A11: &str = "version-android-30-google_apis-arm64-v8a";

#[test]
fn a_version_that_no_device_needs_goes_after_one_question() {
    let (mut rt, mock) = own(false);
    click(&mut rt, &format!("{A11}-delete"));
    assert!(deleted(&mock).is_empty() && rt.find(&format!("{A11}-sure")).is_some());
    click(&mut rt, &format!("{A11}-cancel"));
    assert!(rt.find(&format!("{A11}-go")).is_none() && deleted(&mock).is_empty());
    click(&mut rt, &format!("{A11}-delete"));
    // Asked about another: the first question is gone.
    click(&mut rt, "device-tests-delete");
    assert!(rt.find(&format!("{A11}-go")).is_none() && rt.find("device-tests-go").is_some());
    click(&mut rt, &format!("{A11}-delete"));
    click(&mut rt, &format!("{A11}-go"));
    assert_eq!(deleted(&mock), ["delete android-30/google_apis/arm64-v8a with "]);
    assert!(rt.find(A11).is_none() && rt.find(A14).is_some());
    assert_eq!(rt.state.android.done.as_deref(), Some("Deleted Android 11 (Google APIs). 3.0 GB are free again."));
}

#[test]
fn a_version_in_use_takes_its_devices_along() {
    let (mut rt, mock) = own(false);
    rt.state.virtuals.target = Some("/avd/tests.avd".into());
    click(&mut rt, &format!("{A14}-delete"));
    click(&mut rt, &format!("{A14}-go"));
    assert_eq!(deleted(&mock), ["delete android-34/aosp_atd/arm64-v8a with tests"]);
    assert!(rt.find(A14).is_none() && rt.find("device-tests").is_none() && rt.find("device-pixel_9").is_some());
    assert_eq!(rt.state.virtuals.target, None, "Launch no longer goes there");
}

#[test]
fn what_runs_cannot_be_deleted() {
    let (mut rt, mock) = own(true);
    assert!(rt.find("device-show-pixel_9").is_some() && rt.find("device-start-pixel_9").is_none() && rt.find("device-start-tests").is_some());
    for key in ["device-pixel_9", "version-android-36-google_apis_playstore-arm64-v8a"] {
        click(&mut rt, &format!("{key}-delete"));
        assert!(rt.find(&format!("{key}-busy")).is_some() && rt.find(&format!("{key}-go")).is_none(), "{key}");
    }
    // One that starts while the question stands takes the answer away.
    click(&mut rt, "device-tests-delete");
    rt.update(|s, _| { s.virtuals.starting.insert("tests".into(), None); });
    settle(&mut rt);
    assert!(rt.find("device-tests-go").is_none() && rt.find("device-tests-busy").is_some());
    assert!(deleted(&mock).is_empty());
}

#[test]
fn a_device_starts_from_here_too() {
    let (mut rt, _) = own(false);
    click(&mut rt, "device-start-tests");
    assert!(rt.find("device-tests-error").is_some(), "this one cannot, and says so here");
    click(&mut rt, "device-start-pixel_9");
    rt.update(|s, _| s.refresh_instances());
    settle(&mut rt);
    assert!(rt.find("device-show-pixel_9").is_some());
    assert_eq!(rt.state.selected, Some(EMULATOR));
}

#[test]
fn a_device_without_its_version_says_so_and_can_go() {
    let (mut rt, mock) = own(false);
    rt.update(|s, _| s.android.held.as_mut().unwrap().versions.clear());
    settle(&mut rt);
    assert!(rt.find("device-tests-error").is_some() && rt.find("device-start-tests").is_none() && rt.find("no-versions").is_some());
    click(&mut rt, "device-tests-delete");
    click(&mut rt, "device-tests-go");
    assert_eq!(deleted(&mock), ["delete tests"]);
}

#[test]
fn names_are_listed_as_people_do() { assert_eq!([list(&[]), list(&["A"]), list(&["A", "B"]), list(&["A", "B", "C"])], ["", "A", "A and B", "A, B and C"]); }

#[test]
fn leftovers_go_one_by_one() {
    let (mut rt, mock) = own(false);
    assert!(rt.find("left-size").is_some() && rt.find("left-folders").is_some());
    click(&mut rt, "left-emulator-2-delete");
    assert!(rt.find("left-emulator-2-sure").is_some() && deleted(&mock).is_empty());
    click(&mut rt, "left-emulator-2-go");
    assert_eq!(rt.state.android.done.as_deref(), Some("Deleted the second copy of the emulator. 1.2 GB are free again."));
    assert!(rt.find("left-emulator-2").is_none());
    click(&mut rt, "left-folders-delete");
    click(&mut rt, "left-folders-go");
    assert_eq!(rt.state.android.done.as_deref(), Some("Deleted the empty folders."));
    assert_eq!(deleted(&mock).len(), 2);
    // With none left there is nothing to say.
    assert!(rt.find("left").is_none() && rt.find("left-note").is_none());
}
