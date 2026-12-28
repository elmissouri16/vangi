use rune::{Env, Runtime};

use super::*;
use crate::mock::Mock;
use crate::tests::tap;

fn own() -> (Runtime<State>, Arc<Mock>) {
    let mock = Arc::new(Mock::new());
    let mut s = State { backend: mock.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    manager::look(&mut s);
    look(&mut s);
    s.drain();
    let mut rt = Runtime::new(s, manager::view, (560.0, 1400.0), Env { system_dark: true, scale: 1.0 });
    rt.set_window_key(Some(manager::KEY));
    settle(&mut rt);
    (rt, mock)
}

fn settle(rt: &mut Runtime<State>) { rt.update(|s, _| { s.drain(); }); for _ in 0..3 { rt.frame(1.0 / 60.0); } }
fn click(rt: &mut Runtime<State>, key: &str) { tap(rt, key); settle(rt); }
fn sent(mock: &Mock) -> Vec<String> { mock.sent().into_iter().filter(|c| ["get ", "agree ", "discard "].iter().any(|v| c.starts_with(v))).collect() }
fn has(rt: &Runtime<State>, key: &str) -> bool { rt.find(key).is_some() }

#[test]
fn a_version_is_chosen_by_kind_and_got() {
    let (mut rt, mock) = own();
    click(&mut rt, "get-open");
    assert!(has(&rt, "get-android-36-google_apis_playstore-arm64-v8a-here") && !has(&rt, "get-android-30-google_apis-arm64-v8a"));
    // The special ones only when asked for.
    let beta = "get-android-38.0-beta2-google_apis_playstore_ps16k-arm64-v8a";
    assert!(!has(&rt, beta));
    click(&mut rt, "special");
    assert!(has(&rt, beta));
    click(&mut rt, "get-android-33-google_apis_playstore-arm64-v8a-go");
    assert_eq!(sent(&mock), ["get android-33/google_apis_playstore/arm64-v8a"]);
    assert_eq!(rt.state.android.done.as_deref(), Some("Android 13 (Google Play) is ready."));
    assert!(has(&rt, "get-android-33-google_apis_playstore-arm64-v8a-here"));
    click(&mut rt, "get-back");
    assert!(has(&rt, "version-android-33-google_apis_playstore-arm64-v8a"));
}

#[test]
fn a_new_licence_is_shown_first() {
    let (mut rt, mock) = own();
    click(&mut rt, "get-open");
    click(&mut rt, "kind-default");
    assert!(has(&rt, "get-android-37.2-default-arm64-v8a-lacks") && !has(&rt, "get-android-37.2-default-arm64-v8a-go"), "the emulator is too old for it");
    click(&mut rt, "get-android-35-default-arm64-v8a-go");
    assert!(has(&rt, "licence-text") && sent(&mock).is_empty());
    click(&mut rt, "licence-cancel");
    assert!(!has(&rt, "licence-text") && sent(&mock).is_empty());
    click(&mut rt, "get-android-35-default-arm64-v8a-go");
    click(&mut rt, "licence-agree");
    assert_eq!(sent(&mock), ["agree plain", "get android-35/default/arm64-v8a"]);
    // Once is enough.
    click(&mut rt, "get-android-21-default-arm64-v8a-go");
    assert_eq!(sent(&mock).last().unwrap(), "get android-21/default/arm64-v8a");
}

#[test]
fn one_that_broke_off_says_so_and_goes_on() {
    let (mut rt, mock) = own();
    rt.update(|s, _| { s.backend.agree(&Licence { id: "plain".into(), text: String::new() }).unwrap(); look(s); });
    settle(&mut rt);
    for last in ["discard android-21/default/arm64-v8a", "get android-21/default/arm64-v8a"] {
        click(&mut rt, "get-open");
        click(&mut rt, "kind-default");
        click(&mut rt, "get-android-21-default-arm64-v8a-go");
        assert!(has(&rt, "get-android-21-default-arm64-v8a-failed"));
        click(&mut rt, "get-back");
        // Among the installed ones as well, without being one.
        assert!(has(&rt, "coming-android-21-default-arm64-v8a-failed") && !has(&rt, "version-android-21-default-arm64-v8a"));
        click(&mut rt, &format!("coming-android-21-default-arm64-v8a-{}", if last.starts_with("get") { "on" } else { "discard" }));
        assert_eq!(sent(&mock).last().unwrap(), last);
        assert!(!has(&rt, "coming-android-21-default-arm64-v8a"));
    }
    assert!(has(&rt, "version-android-21-default-arm64-v8a"));
}

#[test]
fn installed_versions_are_updated_in_their_row() {
    let (mut rt, mock) = own();
    assert!(!has(&rt, "version-android-36-google_apis_playstore-arm64-v8a-update"), "as new as they come");
    rt.update(|s, _| { let o = offer(s, "android-34/aosp_atd/arm64-v8a").cloned().unwrap(); s.android.get.runs.push(Run { offer: o, way: Arc::new(Way { stop: false.into(), step: Mutex::new(Step::Unpacking) }), seen: Step::Waiting }); assert_eq!(tick(s), (true, true)); assert_eq!(tick(s), (false, true)); });
    settle(&mut rt);
    let a14 = "version-android-34-aosp_atd-arm64-v8a";
    assert!(has(&rt, &format!("{a14}-bar")) && has(&rt, a14) && !has(&rt, "coming-android-34-aosp_atd-arm64-v8a"));
    click(&mut rt, &format!("{a14}-pause"));
    assert!(rt.state.android.get.runs[0].way.stop.load(Ordering::Relaxed) && !has(&rt, &format!("{a14}-pause")));
    rt.update(|s, _| s.android.get.runs.clear());
    settle(&mut rt);
    click(&mut rt, &format!("{a14}-update"));
    assert_eq!(sent(&mock), ["get android-34/aosp_atd/arm64-v8a"]);
    assert!(!has(&rt, &format!("{a14}-update")));
}

#[test]
fn the_time_left_is_said_roughly() {
    assert_eq!([left(10, 0), left(100, 100), left(4_200, 100), left(9_000, 100), left(900_000, 100)], [None, Some("5 s left".into()), Some("45 s left".into()), Some("2 min left".into()), Some("3 h left".into())]);
}
