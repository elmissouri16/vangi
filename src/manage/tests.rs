use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rune::{Env, Runtime, TextEdit};

use super::launch::{Options, locale, start, why};
use super::recent::{Change, KEEP};
use super::*;
use crate::ctl::{Backend, Live};
use crate::mock::Mock;
use crate::model::Shot;
use crate::tests::{Real, app, pick, scratch, tap, tap_low, until};

const PKG: &str = "dev.apksim.composeapp";

/// Moves the first click on Quit back in time.
fn ago(rt: &mut Runtime<State>, pid: u32, by: Duration) {
    rt.state.manage.leaving.insert(pid, Leaving::Asked(Instant::now() - by));
}
fn quits(mock: &Mock) -> usize { mock.sent().iter().filter(|c| *c == "quit").count() }

// ── quitting ───────────────────────────────────────────────────────────────

#[test]
fn quitting_takes_a_second_click_that_is_neither_a_double_click_nor_late() {
    let (mut rt, mock) = app();
    tap(&mut rt, "quit-7401");
    assert_eq!(rt.state.selected, Some(7400), "the row under it is not clicked");
    assert!(matches!(rt.state.manage.leaving[&48377], Leaving::Asked(_)));
    ago(&mut rt, 48377, Duration::ZERO); // on a busy machine the first click alone can take that long
    tap(&mut rt, "quit-7401");
    assert_eq!(quits(&mock), 0, "a double click quits nothing");

    ago(&mut rt, 48377, ARMED + Duration::from_secs(1));
    tap(&mut rt, "quit-7401");
    assert_eq!(quits(&mock), 0, "too late: that was a first click again");

    ago(&mut rt, 48377, Duration::from_secs(1));
    tap(&mut rt, "quit-7400");
    assert_eq!((quits(&mock), rt.state.manage.leaving.len()), (0, 1), "a click on another row starts over there");

    tap(&mut rt, "quit-7401");
    ago(&mut rt, 48377, Duration::from_secs(1));
    tap(&mut rt, "quit-7401");
    assert_eq!(quits(&mock), 1);
    assert!(rt.find("inst-7401").is_none() && rt.find("inst-7400").is_some(), "only that one is gone");
    assert!(rt.state.manage.leaving.is_empty());
}

#[test]
fn a_question_nobody_answers_and_a_simulator_that_stays_are_both_seen_by_the_timer() {
    let (mut rt, mock) = app();
    ago(&mut rt, 48211, ARMED + Duration::from_secs(1));
    rt.state.manage.leaving.insert(48377, Leaving::Going(Instant::now() - PATIENCE - Duration::from_secs(1)));
    rt.state.manage.leaving.insert(48590, Leaving::Going(Instant::now()));
    tick(&mut rt.state);
    assert!(rt.state.drain(), "and the view is drawn again");
    assert!(!rt.state.manage.leaving.contains_key(&48211));
    assert!(matches!(&rt.state.manage.leaving[&48377], Leaving::Stayed(why) if why.contains("not quit")));
    tap(&mut rt, "tab-device");
    assert!(rt.find("stayed-7401").is_some() && rt.find("quit-7401").is_some(), "it says so and can be tried again");
    assert!(rt.find("quitting-7402").is_some() && rt.find("quit-7402").is_none(), "one that is going has no button");
    assert_eq!(quits(&mock), 0, "nothing is killed or asked twice");
}

#[test]
fn quitting_one_that_another_program_controls_says_why_it_stays() {
    let (mut rt, mock) = app();
    mock.others(7401, true);
    ago(&mut rt, 48377, Duration::from_secs(1));
    tap(&mut rt, "quit-7401");
    assert!(matches!(&rt.state.manage.leaving[&48377], Leaving::Stayed(why) if why.contains("Take over")));
    assert_eq!(rt.state.instances.len(), 3);
}

// ── launching ──────────────────────────────────────────────────────────────

fn launches(mock: &Mock) -> Vec<String> { mock.sent().into_iter().filter(|c| c.starts_with("apksim ")).collect() }

#[test]
fn options_are_folded_away_become_flags_before_the_apk_and_fresh_data_is_for_one_launch() {
    let (mut rt, mock) = app();
    rt.state.apk = Some("/apks/app.apk".into());
    tap(&mut rt, "launch");
    assert_eq!(launches(&mock), ["apksim --control auto --adb auto /apks/app.apk"], "nothing asked for: only what makes it reachable");
    assert!(rt.find("opt-dev").is_none());

    tap(&mut rt, "options");
    pick(&mut rt, "opt-dev", "other");
    assert!(rt.find("opt-other").is_some(), "a place to type any other");
    pick(&mut rt, "opt-dev", "tablet");
    assert!(rt.find("opt-other").is_none());
    pick(&mut rt, "opt-theme", "dark");
    let o = &mut rt.state.manage.options;
    (o.locale, o.permissions, o.fresh) = (TextEdit::new("fr_fr"), Some("deny"), true);
    tap(&mut rt, "launch");
    tap(&mut rt, "launch");
    assert_eq!(launches(&mock)[1..], [
        "apksim --control auto --device tablet --appearance dark --locale fr-FR --permissions deny --fresh --adb auto /apks/app.apk",
        "apksim --control auto --device tablet --appearance dark --locale fr-FR --permissions deny --adb auto /apks/app.apk",
    ]);

    rt.state.manage.options.locale = TextEdit::new("french");
    tap(&mut rt, "launch");
    assert_eq!(launches(&mock).len(), 3, "a mistyped locale is not sent: apksim would start in en-US and say nothing");
    assert!(matches!(&rt.state.note, Some(Err(e)) if e.contains("fr-FR")));
}

#[test]
fn typed_locales_and_devices_are_checked() {
    for (typed, want) in [("fr-FR", "fr-FR"), ("FR_fr", "fr-FR"), (" ja ", "ja"), ("zh-hant-tw", "zh-Hant-TW"), ("es-419", "es-419")] { assert_eq!(locale(typed).as_deref(), Ok(want)); }
    for bad in ["", "f", "french", "fr-", "fr-FRA", "fr FR", "fr-FR-x", "--fresh", "é-FR"] { assert!(locale(bad).is_err(), "{bad:?}"); }
    let device = |s: &str| Options { other: TextEdit::new(s), device: Some("tv"), adb: adb::Mode::Off, ..Options::default() }.flags();
    assert_eq!(device("Galaxy-S25").unwrap(), ["--device", "galaxy-s25"], "what is typed comes before a chip");
    assert_eq!(device("412 x 915").unwrap(), ["--device", "412x915"]);
    assert_eq!(device("").unwrap(), ["--device", "tv"]);
    for bad in ["--fresh", "a b", "99999x99999"] { assert!(device(bad).is_err(), "{bad:?}"); }
}

/// What apksim 0.109.0 printed, shortened in the middle.
#[test]
fn a_failed_launch_is_explained_in_apksims_own_words() {
    let missing = "[apksim] jvm-main                275 ms\n[apksim] control port 58767\nException in thread \"main\" java.io.FileNotFoundException: /a.apk (No such file or directory)\n\tat dev.apksim.ApkCache.key(ApkCache.java:253)\n[apksim] exit 1: the launch failed: java.io.FileNotFoundException: /a.apk (No such file or directory)\nstatus 1\n";
    assert_eq!(why(missing).as_deref(), Some("/a.apk (No such file or directory)"));
    let device = "[apksim] jvm-main                388 ms\n[apksim] --device: unknown device: nosuch (phone, foldable)\nstatus 2\n";
    assert_eq!(why(device).as_deref(), Some("--device: unknown device: nosuch (phone, foldable)"));
    let network = "Exception in thread \"main\" java.lang.IllegalStateException: [apksim] network setup: unknown network profile nope\n\tat dev.apksim.net.Net.configureOptions(Net.java:254)\nstatus 1\n";
    assert_eq!(why(network).as_deref(), Some("network setup: unknown network profile nope"));
    assert_eq!(why("unknown option --nosuchflag\nstatus 2\n").as_deref(), Some("unknown option --nosuchflag"));
    // Native code that ends it all, as V8 does; the reason is in the middle, and the last line says nothing.
    let v8 = "\n<--- Last few GCs --->\n\n\n<--- JS stacktrace --->\n\n\n#\n# Fatal javascript OOM in MemoryChunk allocation failed during deserialization.\n#\n\nstatus 133\n";
    assert_eq!(why(v8).as_deref(), Some("Fatal javascript OOM in MemoryChunk allocation failed during deserialization."));
    let refused = "[apksim] mprotect(PROT_WRITE|PROT_EXEC) refused in lib/arm64-v8a/libnode.so+0x224e81c (Permission denied): macOS Apple Silicon enforces W^X\n";
    assert_eq!(why(&format!("{refused}{v8}")).as_deref(), Some("the app runs Node.js inside (libnode.so), in a way macOS does not allow. It cannot run in apksim for now."));
    assert_eq!(why(&format!("{refused}[apksim] exit 10: the app crashed\nstatus 10\n")).as_deref(), Some("the app crashed"), "it had got by without");
    let abort = "node[1]: ../src/node_file.cc:1024: Assertion `close' failed.\n[apksim] exit 134: native abort\nstatus 134\n";
    assert_eq!(why(abort).as_deref(), Some("node[1]: ../src/node_file.cc:1024: Assertion `close' failed."));
    let old = "[apksim] exit 10: the app crashed (FATAL EXCEPTION above); earlier, lib/arm64-v8a/libcore.so is not in the APK, which has it for armeabi-v7a only: this computer runs arm64-v8a native code\n[apksim] gaps: 3 unshadowed\n[apksim] known gaps in this run: more\nstatus 10\n";
    assert_eq!(why(old).as_deref(), Some("this build is for armeabi-v7a processors. A Mac needs the arm64-v8a build."));
    assert_eq!(why("status 9\n").as_deref(), Some("apksim ended with status 9"));
    for fine in ["[apksim] control 15:02:38 quit\n[apksim] exit 0: quit command\nstatus 0\n", "status 143\n", ""] { assert_eq!(why(fine), None); }
}

#[test]
fn a_program_that_fails_is_heard_and_one_that_ends_well_is_not() {
    let (tx, rx) = std::sync::mpsc::channel();
    let run = |script: &str, tx: std::sync::mpsc::Sender<String>|
        start(Path::new("/bin/sh"), &["-c".into(), script.into(), "a $(b) 'c'.apk".into()], Box::new(move |w| { tx.send(w.why).ok(); })).unwrap();
    run("echo \"no good: $0\" >&2; exit 2", tx.clone());
    assert_eq!(rx.recv_timeout(Duration::from_secs(10)).as_deref(), Ok("no good: a $(b) 'c'.apk"), "and a file name is never read as shell");
    run("exit 0", tx);
    assert!(rx.recv_timeout(Duration::from_secs(10)).is_err(), "the callback is dropped unused");
}

#[test]
fn a_failure_long_after_the_launch_reaches_the_launcher_and_the_new_simulator_is_selected() {
    let (mut rt, _) = app();
    rt.state.manage.starting.push(Starting { apk: "flutter-gallery.apk".into(), before: vec![48211, 48377], ..Starting::default() });
    rt.state.note = Some(Ok("Launching…".into()));
    listed(&mut rt.state);
    assert_eq!((rt.state.selected, &rt.state.note), (Some(7402), &None), "it has come up: that is the one they wanted");
    not_started(&mut rt.state, "flutter-gallery.apk", "it fell over".into());
    assert_eq!(rt.state.note, Some(Err("flutter-gallery.apk: it fell over".into())));
}

#[test]
fn launches_that_come_up_together_or_are_of_one_file_are_told_apart() {
    let (mut rt, _) = app();
    let of = |apk: &str| Starting { apk: apk.into(), before: vec![48377, 48590], path: apk.into(), fixes: vec![rescue::Fix::Move], second: true };
    // One file twice, of which one is up.
    rt.state.manage.starting = vec![of("ComposeApp-debug.apk"), of("ComposeApp-debug.apk")];
    listed(&mut rt.state);
    assert_eq!((rt.state.manage.starting.len(), rt.state.manage.trials.len()), (1, 1), "the other one is still to come");
    listed(&mut rt.state);
    assert_eq!(rt.state.manage.starting.len(), 1, "and is not the first one seen again");
    let second = Instance { pid: 48999, port: 7409, ..rt.state.instances[0].clone() };
    rt.state.instances.push(second);
    listed(&mut rt.state);
    assert_eq!((rt.state.manage.starting.len(), rt.state.selected), (0, Some(7409)));
    // Two files at one look: the way each was started is kept for both.
    rt.state.manage.trials.clear();
    rt.state.manage.starting = ["rn-demo-release.apk", "flutter-gallery.apk"].map(|a| Starting { before: vec![], ..of(a) }).into();
    listed(&mut rt.state);
    assert_eq!((rt.state.manage.starting.len(), rt.state.manage.trials.len(), rt.state.selected), (0, 2, Some(7402)));
}

// ── recent APKs ────────────────────────────────────────────────────────────

#[test]
fn recent_apks_are_newest_first_launch_with_one_click_can_be_removed_and_outlive_the_app() {
    let (mut rt, mock) = app();
    let folder = scratch("recent").join("not made yet");
    rt.state.manage.folder = Some(folder.clone());
    for n in ["/apks/a.apk", "/apks/b.apk", "/apks/a.apk"] { rt.state.apk = Some(n.into()); tap(&mut rt, "launch"); }
    let names = |s: &State| s.manage.recent.iter().map(|r| r.path.to_string_lossy().into_owned()).collect::<Vec<_>>();
    assert_eq!(names(&rt.state), ["/apks/a.apk", "/apks/b.apk"]);
    tap_low(&mut rt, "recent-1");
    assert_eq!(launches(&mock).last().unwrap(), "apksim --control auto --adb auto /apks/b.apk");
    assert_eq!(names(&rt.state), ["/apks/b.apk", "/apks/a.apk"]);
    let before = launches(&mock).len();
    tap_low(&mut rt, "recent-remove-0");
    assert_eq!((names(&rt.state), launches(&mock).len()), (vec!["/apks/a.apk".to_owned()], before), "removed, and not launched");

    // Another window, later: what it reads is there, and marked as missing since there is no such file.
    let (mut other, _) = app();
    other.state.manage.folder = Some(folder.clone());
    tick(&mut other.state);
    assert_eq!(other.state.manage.recent, [Recent { path: "/apks/a.apk".into(), missing: true }]);
    assert_eq!(fs::read_dir(&folder).unwrap().count(), 1, "no temporary file is left");
}

#[test]
fn the_recent_file_keeps_few_merges_two_windows_and_survives_nonsense() {
    let folder = scratch("recent-file");
    for n in 0..KEEP + 3 { recent::save(&folder, &Change::Add(format!("/{n}.apk").into())).unwrap(); }
    assert_eq!(recent::read(&folder).len(), KEEP);
    assert_eq!(recent::save(&folder, &Change::Remove("/8.apk".into())).unwrap()[0], PathBuf::from("/7.apk"), "the change is made to what is there now");
    for junk in ["", "{", "{\"a\":1}", "[1,2]"] { fs::write(folder.join("recent.json"), junk).unwrap(); assert!(recent::read(&folder).is_empty()); }
}

#[test]
fn a_state_made_for_tests_keeps_nothing_on_disk() { assert_eq!(app().0.state.manage.folder, None); }

// ── stored data ────────────────────────────────────────────────────────────

/// The mock with a real state folder under it, holding the data of its app.
struct Kept { inner: Mock, state: PathBuf, reads: AtomicUsize }
impl Backend for Kept {
    fn instances(&self) -> Vec<Instance> { self.inner.instances() }
    fn command(&self, p: u16, c: &str) -> Result<String, String> { self.inner.command(p, c) }
    fn screenshot(&self, i: &Instance) -> Result<Shot, String> { self.inner.screenshot(i) }
    fn launch(&self, a: &str) -> Result<String, String> { self.inner.launch(a) }
    fn state(&self) -> Option<PathBuf> { self.reads.fetch_add(1, Ordering::SeqCst); Some(self.state.clone()) }
}

fn filled(name: &str) -> PathBuf {
    let state = scratch(name);
    for f in ["default/.lock", "default/files/a", "default.device/sdcard/b", "instance-1/.lock", "instance-1/databases/c", "instance-1.device/settings.properties"] {
        let p = data::folder(&state).join(PKG).join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, if f.ends_with(".lock") { "" } else { "12345" }).unwrap();
    }
    state
}

/// A process of its own that holds a slot the way a simulator does, until dropped.
struct Holder(std::process::Child);
impl Holder {
    fn of(lock: &Path) -> Holder {
        use std::io::BufRead;
        let script = "use Fcntl; open(F,'+<',$ARGV[0]) or die; my $l=pack('q q l s s',0,0,0,F_WRLCK,0); fcntl(F,F_SETLK,$l) or die; $|=1; print \"held\\n\"; sleep 60";
        let mut c = std::process::Command::new("/usr/bin/perl").args(["-e", script]).arg(lock).stdout(std::process::Stdio::piped()).spawn().unwrap();
        let mut line = String::new();
        std::io::BufReader::new(c.stdout.take().unwrap()).read_line(&mut line).unwrap();
        assert_eq!(line, "held\n");
        Holder(c)
    }
}
impl Drop for Holder { fn drop(&mut self) { self.0.kill().ok(); self.0.wait().ok(); } }

#[test]
#[cfg(target_os = "macos")] // the lock is spelled out as a Mac lays it out
fn a_slot_in_use_is_seen_and_never_erased_while_a_free_one_goes_with_its_device() {
    let state = filled("erase");
    let dir = data::folder(&state).join(PKG);
    let holder = Holder::of(&dir.join("default/.lock"));
    let slots = data::slots(&state, PKG);
    assert_eq!(slots.iter().map(|s| (s.name.as_str(), s.bytes, s.user)).collect::<Vec<_>>(), [("default", 10, Some(holder.0.id())), ("instance-1", 10, None)]);
    assert!(data::erase(&state, PKG, "default").unwrap_err().contains("in use"));
    assert!(dir.join("default/files/a").exists() && dir.join("default.device/sdcard/b").exists());

    data::erase(&state, PKG, "instance-1").unwrap();
    assert!(!dir.join("instance-1").exists() && !dir.join("instance-1.device").exists() && dir.join("default/files/a").exists());
    drop(holder);
    data::erase(&state, PKG, "default").unwrap();
    assert!(!dir.exists(), "the last slot takes the empty folder with it");
    assert!(data::folder(&state).exists());
}

#[test]
fn erasing_refuses_whatever_is_not_plainly_a_slot() {
    let state = filled("refuse");
    let data = data::folder(&state);
    let outside = scratch("refuse-outside");
    fs::write(outside.join("precious"), "x").unwrap();
    for pkg in ["", "..", "../..", "dev", "dev/apksim", ".dev.a", "dev..a", "DEV.apksim.composeapp", "dev.apksim.other"] { assert!(data::erase(&state, pkg, "default").is_err(), "{pkg:?}"); }
    for slot in ["", ".", "..", "../x", "Default", "default.device", "nope", "default/files"] { assert!(data::erase(&state, PKG, slot).is_err(), "{slot:?}"); }

    let link = |to: &Path, at: PathBuf| std::os::unix::fs::symlink(to, at);
    link(&outside, data.join(PKG).join("linked")).unwrap();
    link(&outside, data.join("dev.apksim.linked")).unwrap();
    assert!(data::erase(&state, PKG, "linked").is_err() && data::erase(&state, "dev.apksim.linked", "default").is_err());
    fs::remove_file(data.join(PKG).join("instance-1/.lock")).unwrap();
    link(&outside.join("precious"), data.join(PKG).join("instance-1/.lock")).unwrap();
    assert!(data::erase(&state, PKG, "instance-1").is_err(), "a linked lock");
    // A link inside the data goes, and what it points to stays.
    link(&outside, data.join(PKG).join("default/files/out")).unwrap();
    data::erase(&state, PKG, "default").unwrap();
    assert!(outside.join("precious").exists());
    assert!(data.join(PKG).join("instance-1/databases/c").exists());

    let elsewhere = scratch("refuse-cache");
    link(&state.join("cache"), elsewhere.join("cache")).unwrap();
    assert!(data::erase(&elsewhere, PKG, "instance-1").unwrap_err().contains("link"));
}

#[test]
fn facts_come_from_the_manifest_of_the_build_that_runs() {
    let state = scratch("facts");
    let apk = state.join("my-app.apk");
    fs::write(&apk, "1234").unwrap();
    let build = |key: &str, version: &str| {
        let d = state.join("cache").join(format!("my-app.apk-{key}"));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("in-use.lock"), "").unwrap();
        fs::write(d.join("AndroidManifest.xml"), format!("<manifest android:versionCode=\"7\" android:versionName=\"{version}\" package=\"{PKG}\">\n<uses-sdk android:minSdkVersion=\"26\" android:targetSdkVersion=\"36\">")).unwrap();
        d
    };
    let old = build("0123456789abcdef", "1.0");
    build("fedcba9876543210", "2.0");
    assert_eq!(data::facts(&state, &apk, PKG, 1).version, "", "two builds and no telling which: say nothing");
    if cfg!(target_os = "macos") {
        let holder = Holder::of(&old.join("in-use.lock"));
        let f = data::facts(&state, &apk, PKG, holder.0.id());
        assert_eq!((f.version.as_str(), f.sdk.as_str(), f.apk_bytes), ("1.0 (7)", "made for API 36, from API 26", Some(4)));
        assert_eq!(data::facts(&state, &apk, "dev.other.app", holder.0.id()).version, "");
    }
}

#[test]
fn the_app_tab_reads_only_when_open_and_erasing_takes_two_clicks_in_two_places() {
    let state = filled("tab");
    let kept = Arc::new(Kept { inner: Mock::new(), state: state.clone(), reads: 0.into() });
    let mut s = State { backend: kept.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    let mut rt = Runtime::new(s, crate::view::view, (1160.0, 900.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    for _ in 0..3 { rt.state.refresh_instances(); }
    assert_eq!(kept.reads.load(Ordering::SeqCst), 0, "no folder is walked for a closed tab");
    tap(&mut rt, "tab-manage");
    assert_eq!(kept.reads.load(Ordering::SeqCst), 1);
    for _ in 0..3 { rt.state.refresh_instances(); }
    assert_eq!(kept.reads.load(Ordering::SeqCst), 1, "nor again while nothing changes");

    let slot = data::folder(&state).join(PKG).join("instance-1");
    let at = rt.find("erase-instance-1").unwrap();
    tap(&mut rt, "erase-instance-1");
    assert!(slot.exists() && rt.find("erase-what").is_some());
    assert_ne!(rt.find("erase-sure").unwrap(), at);
    tap(&mut rt, "erase-cancel");
    assert!(slot.exists() && rt.find("erase-sure").is_none());
    tap(&mut rt, "erase-instance-1");
    tap(&mut rt, "erase-sure");
    assert!(!slot.exists());
    assert_eq!(rt.state.manage.erased, Some(Ok("Erased instance-1.".into())));
    assert!(rt.find("slot-instance-1").is_none() && rt.find("slot-default").is_some());

    // Taken by a simulator between the two clicks.
    if cfg!(target_os = "macos") {
        tap(&mut rt, "erase-default");
        let _holder = Holder::of(&data::folder(&state).join(PKG).join("default/.lock"));
        tap(&mut rt, "erase-sure");
        assert!(matches!(&rt.state.manage.erased, Some(Err(e)) if e.contains("in use")));
        assert!(rt.find("slot-default").is_some() && rt.find("erase-default").is_none());
    }
}

// ── who controls it ────────────────────────────────────────────────────────

#[test]
fn control_is_taken_shown_and_released() {
    let (mut rt, mock) = app();
    tap(&mut rt, "tab-manage");
    assert_eq!(rt.state.dev.lease.as_deref(), Some("free"));
    tap(&mut rt, "claim");
    assert_eq!(rt.state.dev.lease.as_deref(), Some("owned"));
    assert!(rt.find("busy").is_none());
    assert!(rt.state.log.iter().all(|l| !l.reply.as_ref().is_ok_and(|r| r.contains('-'))), "the lease itself is not in the log");
    tap(&mut rt, "release");
    assert_eq!(rt.state.dev.lease.as_deref(), Some("free"));
    tap(&mut rt, "claim");
    closing(&mut rt.state);
    closing(&mut rt.state);
    assert_eq!(mock.sent().iter().filter(|c| *c == "claim release").count(), 2, "closing the window gives it back, once");
}

#[test]
fn with_another_program_in_control_nothing_is_typed_at_it_and_taking_over_is_two_steps() {
    let (mut rt, mock) = app();
    mock.others(7400, true);
    let before = rt.state.dev.zone.clone();
    tap(&mut rt, "screen"); // before this window knows
    assert!(rt.state.log.is_empty(), "a refused tap is no error of its own: {:?}", rt.state.log.iter().map(|l| &l.cmd).collect::<Vec<_>>());
    assert!(rt.find("busy").is_some(), "the panel says so, on whatever tab");
    assert_eq!(rt.state.dev.zone, before, "apksim refuses to read the time zone now; it has not changed");
    let sent = mock.sent().len();
    tap(&mut rt, "screen");
    assert_eq!(mock.sent().len(), sent, "and no more is sent only to be refused");

    tap(&mut rt, "takeover");
    assert!(!mock.sent().contains(&"claim --force".to_owned()));
    tap(&mut rt, "takeover-cancel");
    assert!(rt.find("takeover-sure").is_none());
    tap(&mut rt, "takeover");
    tap(&mut rt, "takeover-sure");
    assert_eq!(rt.state.dev.lease.as_deref(), Some("owned"));
    assert!(rt.find("busy").is_none());
    tap(&mut rt, "screen");
    assert!(mock.sent().iter().filter(|c| c.starts_with("touch down")).count() == 2, "the first, and now this one");

    mock.others(7400, false);
    rt.state.refresh_instances();
    assert_eq!(rt.state.dev.lease.as_deref(), Some("free"), "it ran out, or someone else let go");
}

// ── a real simulator ───────────────────────────────────────────────────────

/// Checks that an instance is this test's own, before anything is done to it.
fn mine(i: &Instance) {
    let info = fs::read_to_string(i.dir.join("launch.info")).unwrap();
    let apk = std::env::var("VANGI_REAL_APK").unwrap();
    assert!(info.lines().any(|l| l == format!("apk={apk}")), "not this test's simulator: {info}");
}

/// Waits as the app does: its timer looks again and again, so one read that is lost does not matter.
fn looking(s: &mut State, what: &str, done: impl Fn(&State) -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !done(s) {
        assert!(Instant::now() < end, "never happened: {what}; {:?}", s.selected.and_then(|p| s.backend.trouble(p)));
        s.refresh_view();
        std::thread::sleep(Duration::from_millis(100));
        s.drain();
    }
}

#[test]
#[ignore = "needs apksim installed and an APK in VANGI_REAL_APK"]
fn real_manage_lease_across_connections() {
    let real = Real::launch();
    mine(&real.inst);
    let (port, live) = (real.inst.port, real.live.clone());
    let other = Live::new(); // another program: connections of its own
    let mut s = real.state();
    looking(&mut s, "free", |s| s.dev.lease.as_deref() == Some("free"));
    claim(&mut s, false);
    until(&mut s, "owned", |s| s.dev.lease.as_deref() == Some("owned") && s.inflight == 0);
    // Several at once need several connections, each under the lease.
    std::thread::scope(|sc| for _ in 0..6 {
        sc.spawn(|| for _ in 0..20 { live.command(port, "appearance dark").expect("a write under the lease"); assert_eq!(live.command(port, "claim status").as_deref(), Ok("owned")); });
    });
    assert_eq!(other.command(port, "claim status").as_deref(), Ok("busy"));
    assert!(refused(&other.command(port, "appearance light").unwrap_err()));

    // Taken over by the other: this window notices by itself, and is not flooded with errors.
    let id = other.command(port, "claim --force").unwrap();
    other.hold(port, id.strip_prefix("ok ").map(str::to_owned));
    until(&mut s, "a screen", |s| s.shot.is_some());
    looking(&mut s, "busy", busy);
    let logged = s.log.len();
    s.press((50.0, 50.0), (400.0, 800.0));
    s.release((50.0, 50.0), (50.0, 50.0), (400.0, 800.0));
    s.send("appearance light");
    until(&mut s, "the refusal", |s| s.log.len() > logged);
    assert_eq!(s.log.len(), logged + 1, "one line, for the one command");
    assert!(s.dev.zone.is_some() && s.dev.dark == Some(true));

    // Quitting is refused as well, and the row says why.
    s.manage.leaving.insert(real.inst.pid, Leaving::Asked(Instant::now() - Duration::from_secs(1)));
    press_quit(&mut s, real.inst.pid, port);
    let pid = real.inst.pid;
    until(&mut s, "why it stays", |s| matches!(s.manage.leaving.get(&pid), Some(Leaving::Stayed(_))));
    assert!(crate::ffi::alive(pid));

    claim(&mut s, true);
    until(&mut s, "owned again", |s| s.dev.lease.as_deref() == Some("owned") && s.inflight == 0);
    assert!(live.command(port, "appearance light").is_ok());
    closing(&mut s);
    assert_eq!(other.command(port, "claim status").as_deref(), Ok("free"), "given back when the window closes");
    assert!(live.command(port, "appearance dark").is_ok(), "and the old connections still work");
}

/// With the folder of the emulator's check (`real_emulator_opens_apps_in_parts`) in `VANGI_REAL_PARTS`.
#[test]
#[ignore = "needs apksim installed, VANGI_REAL_PARTS, and APKSIM_HOME set to a scratch folder"]
fn real_manage_opens_apps_in_parts() {
    let Ok(dir) = std::env::var("VANGI_REAL_PARTS").map(PathBuf::from) else { return println!("skipped: no parts given") };
    std::env::var_os("APKSIM_HOME").expect("set APKSIM_HOME to a scratch folder");
    let mut s = State { backend: Arc::new(Live::new()), auto: false, ..State::default() };
    s.tab = Tab::App;
    assert!(s.backend.instances().is_empty(), "a scratch folder with nothing running");
    let wait = |s: &mut State, what: &str, done: &dyn Fn(&State) -> bool| {
        let end = Instant::now() + Duration::from_secs(30);
        while !done(s) {
            assert!(Instant::now() < end, "never: {what}: {:?}", s.note);
            std::thread::sleep(Duration::from_millis(100));
            s.drain();
            s.refresh_instances();
            if matches!(s.manage.stored, Some(Err(_))) { shown(s); }
        }
    };
    for file in ["parts.apks", "parts.xapk", "parts.apkm"] {
        let t = Instant::now();
        s.open_apks(&[dir.join(file)]);
        wait(&mut s, file, &|s| matches!(&s.manage.stored, Some(Ok(st)) if st.facts.apk.ends_with(file)) && s.current().is_some_and(|i| i.apk == file));
        let i = s.current().unwrap().clone();
        let st = s.manage.stored.clone().unwrap().unwrap();
        println!("{file}: up after {:?}: {st:?}", t.elapsed());
        assert_eq!((st.package.as_str(), st.facts.version.as_str()), ("dev.probe.parts", "1.0 (1)"));
        assert_eq!(st.facts.apk_bytes, Some(fs::metadata(dir.join(file)).unwrap().len()));
        let (mut tree, end) = (String::new(), Instant::now() + Duration::from_secs(10));
        while !tree.contains("native: arm64-v8a") { assert!(Instant::now() < end, "{tree}"); tree = s.backend.command(i.port, "ui tree").unwrap_or_default(); }
        adb::end(&*s.backend.clone(), &i).unwrap();
        s.manage.stored = None;
        wait(&mut s, "it is gone", &|s| s.instances.is_empty());
    }
    s.open_apks(&[dir.join("arm7.apkm")]);
    wait(&mut s, "the reason", &|s| matches!(&s.note, Some(Err(_))));
    println!("arm7.apkm: {:?}", s.note);
    assert!(matches!(&s.note, Some(Err(e)) if e.contains("armeabi-v7a processors")));
}

/// Launches with options, reads the App tab, quits from the row, and erases, all in a state folder of its own.
#[test]
#[ignore = "needs apksim installed and an APK in VANGI_REAL_APK, and APKSIM_HOME set to a scratch folder"]
fn real_manage_launch_store_quit_erase() {
    let apk = PathBuf::from(std::env::var("VANGI_REAL_APK").expect("set VANGI_REAL_APK"));
    let home = PathBuf::from(std::env::var_os("APKSIM_HOME").expect("this test erases data: set APKSIM_HOME to a scratch folder"));
    assert!(!home.starts_with(PathBuf::from(std::env::var_os("HOME").unwrap()).join("Library")), "not in the real state folder");
    let mut s = State { backend: Arc::new(Live::new()), auto: false, ..State::default() };
    s.tab = Tab::App;
    assert!(s.backend.instances().is_empty(), "a scratch folder with nothing running");

    // It fails, and says why.
    s.apk = Some(apk.clone());
    s.manage.options.other = TextEdit::new("galaxy-s99");
    launch(&mut s);
    until(&mut s, "apksim's message", |s| matches!(&s.note, Some(Err(e)) if e.contains("unknown device: galaxy-s99")));
    println!("shown: {:?}", s.note);

    let run = |s: &mut State, fresh: bool| {
        s.manage.options = Options { device: Some("tablet"), dark: Some(true), locale: TextEdit::new("fr-FR"), permissions: Some("grant"), fresh, ..Options::default() };
        launch(s);
        let end = Instant::now() + Duration::from_secs(60);
        while s.selected.is_none() || s.dev.dark.is_none() || !matches!(s.manage.stored, Some(Ok(_))) {
            assert!(Instant::now() < end, "never came up: {:?}", s.note);
            std::thread::sleep(Duration::from_millis(200));
            s.drain();
            s.refresh_instances();
            if matches!(s.manage.stored, Some(Err(_))) { shown(s); } // asked before it was ready
        }
        let i = s.current().unwrap().clone();
        mine(&i);
        i
    };
    let first = run(&mut s, true);
    assert_eq!((s.dev.device.as_deref(), s.dev.dark, s.dev.locale.as_deref()), (Some("tablet"), Some(true), Some("fr-FR")));
    assert!(s.dev.granted.iter().any(|p| p == "CAMERA"));
    assert_eq!(s.note, None);
    s.manage.stored = None;
    shown(&mut s);
    until(&mut s, "the App tab", |s| s.manage.stored.is_some());
    let st = s.manage.stored.clone().unwrap().unwrap();
    println!("stored: {st:?}");
    assert_eq!((st.package.as_str(), st.facts.version.as_str(), st.facts.apk_bytes), (PKG, "1.0 (1)", Some(31_318_647)));
    assert!(st.slots.len() == 1 && st.slots[0].user == Some(first.pid) && st.slots[0].bytes > 0);
    let slot = data::folder(&home).join(PKG).join("default");
    assert!(data::erase(&home, PKG, "default").unwrap_err().contains("in use"), "the simulator's own lock is seen");
    fs::write(slot.join("files/from-the-test"), "x").unwrap();

    let quit = |s: &mut State, i: &Instance| {
        press_quit(s, i.pid, i.port);
        s.manage.leaving.insert(i.pid, Leaving::Asked(Instant::now() - Duration::from_secs(1)));
        press_quit(s, i.pid, i.port);
        let end = Instant::now() + Duration::from_secs(15);
        while !s.instances.is_empty() { assert!(Instant::now() < end, "it did not quit"); std::thread::sleep(Duration::from_millis(100)); s.drain(); s.refresh_instances(); }
        assert!(s.manage.leaving.is_empty() && s.note.is_none(), "{:?}", s.note);
    };
    let t = Instant::now();
    quit(&mut s, &first);
    println!("gone after {:?}", t.elapsed());

    // Without Fresh data the file is still there, with it gone.
    let second = run(&mut s, false);
    assert!(slot.join("files/from-the-test").exists());
    quit(&mut s, &second);
    let third = run(&mut s, true);
    assert!(!slot.join("files/from-the-test").exists(), "--fresh");
    quit(&mut s, &third);
    let end = Instant::now() + Duration::from_secs(10);
    while data::slots(&home, PKG)[0].user.is_some() { assert!(Instant::now() < end, "the lock outlived its simulator"); std::thread::sleep(Duration::from_millis(20)); }
    data::erase(&home, PKG, "default").unwrap();
    assert!(!data::folder(&home).join(PKG).exists());
}
