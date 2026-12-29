use rune::{Env, Runtime};

use super::*;
use crate::mock::Mock;
use crate::tests::tap;

fn own() -> (Runtime<State>, Arc<Mock>) { on(Mock::new()) }

fn on(mock: Mock) -> (Runtime<State>, Arc<Mock>) {
    let mock = Arc::new(mock);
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

#[test]
fn the_first_device_brings_all_it_needs() {
    let (mut rt, mock) = on(Mock::bare());
    assert!(has(&rt, "no-emulator") && has(&rt, "device-new"));
    click(&mut rt, "device-new");
    // The newest with the Play Store, and what it all comes to.
    assert_eq!(rt.state.android.edit.as_ref().unwrap().now.version, "android-37.2/google_apis_playstore/arm64-v8a");
    assert!(has(&rt, "android-comes"));
    assert_eq!(size(&rt.state, "android-37.2/google_apis_playstore/arm64-v8a").as_deref(), Some("2.8 GB"));
    click(&mut rt, "editor-save");
    assert!(has(&rt, "licence-text") && sent(&mock).is_empty(), "nothing before the licence");
    click(&mut rt, "licence-agree");
    assert_eq!(sent(&mock), ["agree google", "get emulator", "get platform-tools", "get android-37.2/google_apis_playstore/arm64-v8a"]);
    click(&mut rt, "get-back");
    assert!(!has(&rt, "no-emulator") && rt.state.android.held.as_ref().unwrap().devices.len() == 1);
}

#[test]
fn the_emulator_alone() {
    let (mut rt, mock) = on(Mock::bare());
    click(&mut rt, "emulator-get");
    click(&mut rt, "licence-cancel");
    assert!(has(&rt, "no-emulator") && sent(&mock).is_empty());
    click(&mut rt, "emulator-get");
    click(&mut rt, "licence-agree");
    assert_eq!(sent(&mock), ["agree google", "get platform-tools", "get emulator"]);
    assert!(!has(&rt, "no-emulator") && !has(&rt, "licence-text") && has(&rt, "device-new"));
}

#[test]
fn two_licences_are_agreed_to_at_once() {
    let (mut rt, mock) = on(Mock::bare());
    want(&mut rt.state, "android-35/default/arm64-v8a");
    settle(&mut rt);
    assert!(has(&rt, "licence-text") && has(&rt, "licence-text-1") && sent(&mock).is_empty());
    click(&mut rt, "licence-agree");
    assert!(!has(&rt, "licence-text"));
    assert_eq!(sent(&mock), ["agree google", "agree plain", "get emulator", "get platform-tools", "get android-35/default/arm64-v8a"]);
    let one = "1. A\n\n4.6 B\n\n5. C";
    assert_eq!(added(one, "1. A\n\n4.6 B\n\n4.7 D\n\n5. C").as_deref(), Some(". It adds clause 4.7 to the one above."));
    assert!(added(one, one).is_none() && added(one, "1. A\n\n4.7 D").is_none());
}

#[test]
fn an_emulator_that_is_too_old_is_updated_with_the_version() {
    let (mut rt, mock) = own();
    if let Some(Ok(p)) = &mut rt.state.android.get.shop { p.offers.iter_mut().find(|o| o.path.starts_with("android-33/")).unwrap().lacks = Some("38.0.0".into()); }
    click(&mut rt, "get-open");
    click(&mut rt, "get-android-33-google_apis_playstore-arm64-v8a-go");
    assert_eq!(sent(&mock), ["get emulator", "get android-33/google_apis_playstore/arm64-v8a"]);
}

#[test]
fn the_library_comes_only_after_both_licences() {
    let (mut rt, mock) = own();
    want(&mut rt.state, GRAPHICS);
    settle(&mut rt);
    assert!(has(&rt, "licence-text") && sent(&mock).is_empty());
    click(&mut rt, "licence-agree");
    assert_eq!(sent(&mock), ["get graphics"]);
    assert_eq!(rt.state.android.done.as_deref(), Some("Google’s graphics library is ready."));
}

#[test]
fn the_console_and_the_menu_bar_show_what_loads() {
    let (mut rt, _) = own();
    let s = &mut rt.state;
    assert!(sum(s).is_none() && told(s).is_none());
    let some = s.android.get.shop.as_ref().unwrap().as_ref().unwrap().offers[0].clone();
    let mut run = |path: &str, name: &str, bytes: u64, seen: Step| {
        let mut offer = some.clone();
        (offer.path, offer.name, offer.bytes) = (path.into(), name.into(), bytes);
        s.android.get.runs.push(Run { offer, way: Arc::new(Way { stop: false.into(), step: Mutex::new(seen) }), seen });
    };
    run(EMULATOR, "Google’s Android Emulator", 400_000_000, Step::Unpacking);
    run("android-37.0/google_apis_playstore/arm64-v8a", "Android 17", 1_600_000_000, Step::Loading { have: 600_000_000, rate: 50_000_000 });
    let at = sum(s).unwrap();
    assert_eq!((at.name.as_str(), at.says.as_str()), ("Android 17 and 1 more", "1.0 GB of 2.0 GB · 25 s left"));
    assert_eq!(told(s).unwrap(), "Getting Android 17 and 1 more · 50%");
    // One that has arrived still counts, so the bar does not go back.
    s.android.get.runs.remove(0);
    s.android.get.arrived = 400_000_000;
    assert_eq!(told(s).unwrap(), "Getting Android 17 · 50%");
    assert!(crate::tray::menu(s).iter().any(|i| format!("{i:?}").contains("Getting Android 17")));
}

#[test]
fn one_that_broke_off_does_not_count_as_arrived() {
    let (mut rt, _) = own();
    rt.update(|s, _| { s.backend.agree(&Licence { id: "plain".into(), text: String::new() }).unwrap(); look(s); });
    let s = &mut rt.state;
    let (offer, seen) = (offer(s, "android-33/google_apis_playstore/arm64-v8a").cloned().unwrap(), Step::Loading { have: 0, rate: 0 });
    let all = human(offer.bytes);
    s.android.get.runs.push(Run { offer, way: Arc::new(Way { stop: false.into(), step: Mutex::new(seen) }), seen });
    want(s, "android-21/default/arm64-v8a");
    s.drain();
    assert!(s.android.get.failed.contains_key("android-21/default/arm64-v8a"));
    assert_eq!(sum(s).unwrap().says, format!("0 bytes of {all}"));
}

#[test]
fn how_it_ended_is_said_until_it_is_seen() {
    let (mut rt, _) = own();
    rt.update(|s, _| { want(s, "android-36.1/google_apis_playstore/arm64-v8a"); s.drain(); });
    rt.update(|s, _| assert!(told(s).is_some_and(|t| t.ends_with("is ready")), "{:?}", told(s)));
    rt.update(|s, _| s.android.get.closed());
    rt.update(|s, _| assert!(told(s).is_none()));
}

/// The console of a Mac without apksim.
fn console(cut: bool) -> (Runtime<State>, Arc<Mock>) {
    let mock = Mock::without();
    if cut { mock.cut(); }
    let mock = Arc::new(mock);
    let mut s = State { backend: mock.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    let mut rt = Runtime::new(s, crate::view::view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    (rt, mock)
}

fn started(mock: &Mock) -> Vec<String> { mock.sent().into_iter().filter(|c| c.starts_with("apksim ")).collect() }

#[test]
fn apksim_comes_by_itself_with_no_licence_and_nothing_of_googles() {
    let (mut rt, mock) = console(false);
    assert!(has(&rt, "own-stage") && has(&rt, "empty-choose"));
    rt.update(|s, _| first(s));
    settle(&mut rt);
    assert_eq!(sent(&mock), ["get apksim"]);
    assert!(!has(&rt, "own-stage") && has(&rt, "empty-choose") && rt.state.no_program.is_none());
    assert!(!has(&rt, "loading"), "the stage has told it");
    // Not again with the next start.
    rt.update(|s, _| first(s));
    assert_eq!(sent(&mock).len(), 1);
}

#[test]
fn an_app_waits_for_apksim_and_starts() {
    let (mut rt, mock) = console(true);
    // Opened from the Finder before anything else has happened.
    rt.update(|s, _| s.open_apks(&["/apks/one.apk".into()]));
    settle(&mut rt);
    assert!(started(&mock).is_empty() && has(&rt, "own-failed") && has(&rt, "own-again"));
    assert_eq!(crate::manage::rescue::waiting(&rt.state), ["one.apk"]);
    assert!(matches!(&rt.state.note, Some(Ok(n)) if n == "It starts as soon as apksim is here."), "{:?}", rt.state.note);
    // Closing the other window forgets what went wrong there, but not this.
    rt.update(|s, _| s.android.get.closed());
    settle(&mut rt);
    assert!(has(&rt, "own-failed"));
    click(&mut rt, "own-again");
    assert_eq!(sent(&mock), ["get apksim", "get apksim"]);
    assert_eq!(started(&mock), ["apksim --control auto --adb auto /apks/one.apk"]);
    assert!(crate::manage::rescue::waiting(&rt.state).is_empty() && !has(&rt, "own-stage"));
}

#[test]
fn several_wait_each_once() {
    let (mut rt, mock) = console(true);
    for a in ["/apks/one.apk", "/apks/two.apk"] { rt.update(|s, _| { s.apk = Some(a.into()); s.android.get.failed.clear(); s.manage.options.dark = Some(true); }); }
    rt.update(|s, _| first(s));
    settle(&mut rt);
    assert!(has(&rt, "own-failed"));
    // It is on its way for the whole time that these are opened.
    rt.update(|s, _| own_scene(s, Own::Loads));
    for a in ["/apks/one.apk", "/apks/two.apk", "/apks/one.apk"] { rt.update(|s, _| { s.apk = Some(a.into()); s.launch(); }); }
    settle(&mut rt);
    assert_eq!(crate::manage::rescue::waiting(&rt.state), ["two.apk", "one.apk"]);
    assert_eq!(sent(&mock), ["get apksim"]);
    assert!(has(&rt, "own-pause") && !has(&rt, "own-failed") && !has(&rt, "loading"), "it is said in one place");
    // As if another copy of this app got it: the next look finds it.
    rt.update(|s, _| { s.android.get.runs.clear(); s.backend.get(store::own::offer(), &AtomicBool::new(false), &|_| {}).unwrap(); s.refresh_instances(); });
    settle(&mut rt);
    // With what was chosen for each.
    assert_eq!(started(&mock), ["apksim --control auto --appearance dark --adb auto /apks/two.apk", "apksim --control auto --appearance dark --adb auto /apks/one.apk"]);
}

#[test]
fn the_window_has_apksim_too() {
    let (mut rt, mock) = on(Mock::without());
    assert!(has(&rt, "own-get") && !has(&rt, "own-from"));
    rt.update(|s, _| own_scene(s, Own::Paused));
    settle(&mut rt);
    assert!(has(&rt, "own-on") && !has(&rt, "coming-apksim"), "it is no Android version");
    click(&mut rt, "own-discard");
    assert_eq!(sent(&mock), ["discard apksim"]);
    click(&mut rt, "own-get");
    assert_eq!(sent(&mock), ["discard apksim", "get apksim"]);
    assert!(has(&rt, "own-from") && has(&rt, "own-size") && !has(&rt, "own-get"));
    // An old one is used while the new one comes; and that is told in the sidebar.
    rt.update(|s, _| { s.no_program = None; own_scene(s, Own::Loads); });
    settle(&mut rt);
    assert!(has(&rt, "own-from") && has(&rt, "own-pause"));
    assert_eq!(told(&rt.state).as_deref(), Some("Getting apksim · 36%"));
    assert!(!alone(&rt.state));
}
