//! Headless checks. The UI tests drive the real view through `Runtime` (pointer events, frames,
//! the element tree) against the mock. The wire tests run `Live` against a fake control server
//! on a real socket and a throwaway state folder.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::{Env, Runtime};

use crate::ctl::{Backend, Live, decode_png};
use crate::mock::Mock;
use crate::model::{Dev, State, Tab, custom_size, parse_info, parse_presets, parse_tree};
use crate::skin;
use crate::view::view;

pub(crate) fn app() -> (Runtime<State>, Arc<Mock>) {
    let mock = Arc::new(Mock::new());
    let mut s = State { backend: mock.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    let mut rt = Runtime::new(s, view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    (rt, mock)
}

pub(crate) fn tap(rt: &mut Runtime<State>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("nothing keyed {key:?} on screen"));
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
}

/// Opens the menu keyed `key` and picks an item. It has to be on offer.
pub(crate) fn pick(rt: &mut Runtime<State>, key: &str, id: &str) {
    tap(rt, key);
    rt.resolve_popup(Some(id)).unwrap_or_else(|e| panic!("{key}: {e}"));
    rt.frame(1.0 / 60.0);
}

/// The ids in the menu keyed `key`, and the one with the tick.
fn offered(rt: &mut Runtime<State>, key: &str) -> (Vec<String>, Option<String>) {
    tap(rt, key);
    let items: Vec<_> = rt.popup_menu().expect("a menu opens").entries().iter().filter_map(|e| match e { rune::PopupEntry::Item(i) => Some((i.id().to_owned(), i.is_checked())), _ => None }).collect();
    rt.resolve_popup(None).unwrap();
    rt.frame(1.0 / 60.0);
    assert!(items.iter().filter(|i| i.1).count() < 2);
    (items.iter().map(|i| i.0.clone()).collect(), items.into_iter().find(|i| i.1).map(|i| i.0))
}

#[test]
fn the_first_simulator_is_selected_and_its_screen_and_tree_load() {
    let (rt, _) = app();
    assert_eq!(rt.state.instances.len(), 3);
    assert_eq!(rt.state.selected, Some(7400));
    assert!(rt.state.shot.is_some(), "a frame arrived");
    assert!(rt.state.tree.as_ref().is_some_and(|t| t.display == (540, 1170) && t.nodes.len() > 10));
    assert!(rt.find("screen").is_some(), "and the view shows it");
}

#[test]
fn a_chip_sends_its_command_and_reads_as_selected() {
    let (mut rt, mock) = app();
    assert_eq!(rt.state.dev.dark, Some(false), "as the instance reports");
    tap(&mut rt, "app-dark");
    let sent = mock.sent();
    assert_eq!(sent[sent.len() - 7..], ["ui tree since=13", "info", "network", "permission", "timezone", "skin", "claim status"],"the screen is re-read after a command");
    assert!(mock.sent().contains(&"appearance dark".to_owned()));
    assert_eq!(rt.state.dev.dark, Some(true));
    assert_eq!(rt.state.log.last().map(|l| (l.cmd.as_str(), l.reply.is_ok())), Some(("appearance dark", true)));

    tap(&mut rt, "app-light");
    assert_eq!(rt.state.dev.dark, Some(false));
}

#[test]
fn the_device_menu_switches_between_the_ordinary_device_profiles() {
    let (mut rt, mock) = app();
    for d in ["tablet", "tv", "desktop", "phone"] {
        pick(&mut rt, "pick-device", d);
        assert!(mock.sent().contains(&format!("device {d}")));
        assert_eq!(rt.state.dev.device.as_deref(), Some(d));
    }
    assert!(!offered(&mut rt, "pick-device").0.contains(&"pixel-10-pro-fold".to_owned()), "no foldables for now");
}

#[test]
fn choosing_another_simulator_switches_target_and_forgets_settings() {
    let (mut rt, mock) = app();
    tap(&mut rt, "app-dark");
    tap(&mut rt, "inst-7401");
    assert_eq!(rt.state.selected, Some(7401));
    assert_eq!(rt.state.dev.dark, Some(false), "settings belong to the instance");
    assert!(rt.state.tree.is_some());
    tap(&mut rt, "nav-home");
    assert!(mock.sent().contains(&"home".to_owned()));
}

#[test]
fn picking_a_node_outlines_it_on_the_screen_where_its_bounds_are() {
    let (mut rt, _) = app();
    tap(&mut rt, "tab-inspect");
    assert_eq!(rt.state.tab, Tab::Inspect);
    assert!(rt.find("pick").is_none());
    tap(&mut rt, "node-c13"); // the "Trips" title
    assert_eq!(rt.state.picked.as_deref(), Some("c13"));
    let (sx, sy) = rt.find("screen").unwrap();
    let (px, py) = rt.find("pick").expect("an outline");
    // The title sits in the upper-left of a 540×1170 screen: left of centre, near the top.
    assert!(px < sx && py < sy, "outline at ({px},{py}) vs screen centre ({sx},{sy})");
    assert!(rt.find("detail").is_some(), "with its details below the tree");
}

#[test]
fn collapsing_a_node_hides_its_subtree() {
    let (mut rt, _) = app();
    tap(&mut rt, "tab-inspect");
    let before = rt.state.visible().len();
    assert!(rt.find("node-c20").is_some(), "a card shows");
    tap(&mut rt, "fold-c14"); // the LazyColumn
    assert!(rt.state.visible().len() < before);
    assert!(rt.find("node-c20").is_none(), "its cards are gone");
    tap(&mut rt, "fold-c14");
    assert_eq!(rt.state.visible().len(), before);
}

#[test]
fn the_native_file_dialog_chooses_the_apk() {
    let (mut rt, _) = app();
    tap(&mut rt, "apk");
    let (_, options) = rt.file_dialog().expect("the dialog opens");
    assert_eq!(options.filters, [("Android app".to_owned(), vec!["apk".to_owned(), "apks".to_owned(), "xapk".to_owned(), "apkm".to_owned()])]);
    rt.resolve_file_dialog(None).unwrap();
    rt.frame(1.0 / 60.0);
    assert_eq!((&rt.state.apk, &rt.state.note), (&None, &None), "cancelling changes nothing");

    tap(&mut rt, "apk");
    rt.resolve_file_dialog(Some("/apks/app.apk".into())).unwrap();
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.apk.as_deref(), Some(std::path::Path::new("/apks/app.apk")));
    assert_eq!(rt.state.note, None, "choosing alone launches nothing");
    tap(&mut rt, "launch");
    assert_eq!(rt.state.note, Some(Ok("launching /apks/app.apk".into())));

    tap(&mut rt, "apk");
    assert_eq!(rt.file_dialog().unwrap().1.directory.as_deref(), Some(std::path::Path::new("/apks")), "it reopens where the last one was");
    rt.resolve_file_dialog(Some("/apks/notes.txt".into())).unwrap();
    rt.frame(1.0 / 60.0);
    tap(&mut rt, "launch");
    assert_eq!(rt.state.note, Some(Err("no such file: /apks/notes.txt".into())), "a failure is shown");
}

#[test]
fn launch_with_nothing_chosen_asks_for_an_apk_then_launches_it() {
    let (mut rt, _) = app();
    tap(&mut rt, "launch");
    assert!(rt.file_dialog().is_some());
    rt.resolve_file_dialog(Some("/apks/app.apk".into())).unwrap();
    rt.frame(1.0 / 60.0);
    assert_eq!(rt.state.note, Some(Ok("launching /apks/app.apk".into())));
}

#[test]
fn a_command_the_instance_refuses_lands_in_the_log_as_an_error() {
    let (mut rt, _) = app();
    rt.state.send("nope");
    let last = rt.state.log.last().unwrap();
    assert_eq!((last.cmd.as_str(), last.reply.is_err()), ("nope", true));
    tap(&mut rt, "tab-log");
    rt.frame(1.0 / 60.0);
    assert!(rt.find("log-0").is_some());
    assert_eq!(rt.state.dev.dark, Some(false), "and changes nothing else");
}

#[test]
fn work_off_the_ui_thread_comes_back_through_the_inbox_and_wakes_the_window() {
    let woken = Arc::new(AtomicBool::new(false));
    let w = woken.clone();
    let mut s = State { backend: Arc::new(Mock::new()), auto: false, ..State::default() };
    s.waker = Some(Arc::new(move || w.store(true, Ordering::SeqCst)));
    s.refresh_instances();
    let end = Instant::now() + Duration::from_secs(5);
    while s.instances.is_empty() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
        s.drain();
    }
    assert_eq!(s.instances.len(), 3);
    assert!(woken.load(Ordering::SeqCst), "the worker woke the window");
    assert_eq!(s.selected, Some(7400));
}

#[test]
fn the_timer_polls_once_a_second() {
    let mut s = State { backend: Arc::new(Mock::new()), sync: true, ..State::default() };
    assert!(s.tick(0.0));
    assert_eq!(s.instances.len(), 3);
    assert!(!s.tick(0.5), "not yet");
    assert!(s.tick(1.0));
}

// ── parsing and the wire ───────────────────────────────────────────────────

#[test]
fn ui_tree_is_flattened_with_names_ids_and_bounds() {
    let raw = r##"{"rev":13,"display":{"width":822,"height":1782,"density":2},"activity":"dev.apksim.composeapp.InspectActivity",
      "future":"keys are added, never renamed: ignore what is unknown",
      "windows":[{"id":"w2","type":"window","class":"com.android.internal.policy.DecorView","bounds":[0,0,822,1782],
        "title":"dev.apksim.composeapp/dev.apksim.composeapp.InspectActivity","activity":".InspectActivity","state":"resumed","children":[
        {"id":"v5","type":"view","class":"android.widget.FrameLayout","resId":"android:id/content","bounds":[0,0,822,1782],"children":[
          {"id":"c217","type":"compose","name":"Column","src":"InspectActivity.kt:65","bounds":[0,0,822,300],"modifiers":["BackgroundElement"],"semantics":{},"children":[
            {"id":"c218","type":"compose","name":"Text","text":"Count: 2","testTag":"count","bounds":[0,48,822,164]}]}]}]}]}"##;
    let t = parse_tree(raw).unwrap().unwrap();
    assert_eq!(t.display, (822, 1782));
    let rows: Vec<_> = t.nodes.iter().map(|n| (n.depth, n.title.as_str(), n.detail.as_str())).collect();
    assert_eq!(rows, [
        (0, "Window", "InspectActivity  resumed"),
        (1, "FrameLayout", "#content"),
        (2, "Column", ""),
        (3, "Text", "#count  \u{201c}Count: 2\u{201d}"),
    ]);
    assert_eq!(t.nodes[3].bounds, [0, 48, 822, 164]);
    assert!(t.nodes[2].has_kids && !t.nodes[3].has_kids);
    assert!(t.nodes[2].fields.iter().any(|(k, v)| k == "src" && v == "InspectActivity.kt:65"));
    assert_eq!(t.rev, 13);
    assert!(parse_tree(r#"{"rev":13,"unchanged":true}"#).unwrap().is_none(), "nothing new since that revision");
    assert!(parse_tree("not json").is_err());
}

#[test]
fn png_screenshots_decode_to_rgba() {
    let mut out = vec![];
    let mut enc = png::Encoder::new(&mut out, 2, 1);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&[255, 0, 0, 0, 0, 255]).unwrap();
    let shot = decode_png(&out).unwrap();
    assert_eq!((shot.w, shot.h), (2, 1));
    assert_eq!(shot.rgba, [255, 0, 0, 255, 0, 0, 255, 255]);
}

pub(crate) fn scratch(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("apksim-ui-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn live_speaks_the_control_protocol_line_for_line() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let mut seen = vec![];
        for _ in 0..2 {
            let (mut s, _) = server.accept().unwrap();
            let mut line = String::new();
            BufReader::new(s.try_clone().unwrap()).read_line(&mut line).unwrap();
            let reply = if line.trim() == "appearance dark" { "ok\n" } else { "error: unknown command\n" };
            s.write_all(reply.as_bytes()).unwrap();
            seen.push(line);
        }
        seen
    });
    let live = Live::at(scratch("wire"));
    assert_eq!(live.command(port, "appearance dark"), Ok("ok".into()));
    assert_eq!(live.command(port, "bogus"), Err("unknown command".into()), "an `error:` reply is an Err without its prefix");
    assert_eq!(handle.join().unwrap(), ["appearance dark\n", "bogus\n"]);
    assert!(live.command(1, "ping").is_err(), "a port nobody listens on is an error, not a hang");
}

#[test]
fn live_finds_instances_the_way_ctl_py_does() {
    let state = scratch("find");
    let mine = state.join("tmp").join(std::process::id().to_string());
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join("control.port"), "7400\n").unwrap();
    std::fs::write(mine.join("launch.info"), "apk=/home/me/builds/ComposeApp-debug.apk\ndevice=tablet\nowner=checkout tests\n").unwrap();
    let dead = state.join("tmp").join("999999");
    std::fs::create_dir_all(&dead).unwrap();
    std::fs::write(dead.join("control.port"), "7401").unwrap();
    std::fs::create_dir_all(state.join("tmp").join("not-a-pid")).unwrap();

    let found = Live::at(state).instances();
    assert_eq!(found.len(), 1, "a dead pid and a stray folder are skipped: {found:?}");
    let i = &found[0];
    assert_eq!((i.port, i.apk.as_str(), i.device.as_str(), i.owner.as_str()), (7400, "ComposeApp-debug.apk", "tablet", "checkout tests"));
    assert_eq!(i.dir, mine);
}

/// A whole fake simulator: a state folder with its control files, and a server that answers
/// `ui tree` and writes a real PNG for `shot FILE`, as apksim does.
#[test]
fn the_live_backend_drives_a_fake_simulator_end_to_end_off_the_ui_thread() {
    let state = scratch("e2e");
    let dir = state.join("tmp").join(std::process::id().to_string());
    std::fs::create_dir_all(&dir).unwrap();
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::fs::write(dir.join("control.port"), port.to_string()).unwrap();
    std::fs::write(dir.join("launch.info"), "apk=/x/Trips.apk\ndevice=phone\n").unwrap();

    std::thread::spawn(move || {
        let screen = Mock::new().screenshot(&crate::model::Instance {
            pid: 0, port, apk: String::new(), device: String::new(), owner: String::new(), dir: Default::default(), emulated: false }).unwrap();
        for conn in server.incoming() {
            let Ok(mut s) = conn else { return };
            let mut line = String::new();
            BufReader::new(s.try_clone().unwrap()).read_line(&mut line).unwrap();
            let line = line.trim();
            let reply = if line.starts_with("ui tree") {
                crate::mock::tree_json(0)
            } else if let Some(file) = line.strip_prefix("shot ") {
                let mut f = std::fs::File::create(file).unwrap();
                let mut enc = png::Encoder::new(&mut f, screen.w, screen.h);
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                enc.write_header().unwrap().write_image_data(&screen.rgba).unwrap();
                "ok".into()
            } else { "ok".into() };
            writeln!(s, "{reply}").unwrap();
        }
    });

    let mut s = State { backend: Arc::new(Live::at(state)), auto: false, ..State::default() };
    s.refresh_instances();
    let end = Instant::now() + Duration::from_secs(10);
    while (s.shot.is_none() || s.tree.is_none()) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(10));
        s.drain();
    }
    assert_eq!(s.selected, Some(port), "found through the state folder");
    assert_eq!(s.shot.as_ref().map(|(_, w, h)| (*w, *h)), Some((540, 1170)), "screenshot written, read back and decoded");
    assert_eq!(s.tree.as_ref().map(|t| t.nodes.len()), Some(parse_tree(&crate::mock::tree_json(0)).unwrap().unwrap().nodes.len()));
    // This one has no `surfacewatch`, so the UI said so once and went on with screenshots.
    assert_eq!(s.log.iter().map(|l| l.cmd.as_str()).collect::<Vec<_>>(), ["frames"]);
}

#[test]
fn switching_simulators_never_blanks_the_screen_and_an_unchanged_frame_is_not_re_uploaded() {
    let (mut rt, _) = app();
    assert!(rt.state.shot.is_some());
    tap(&mut rt, "inst-7401");
    // The other instance's frame is on screen from the first frame after the switch, never "waiting".
    assert!(rt.find("screen").is_some());
    tap(&mut rt, "inst-7400");
    assert!(rt.find("screen").is_some(), "and switching back restores that instance's own frame");

    let hash = rt.state.shot_hash;
    rt.state.refresh_view(); // the timer re-reads an identical screen
    assert_eq!(rt.state.shot_hash, hash);
    rt.state.send("appearance dark"); // a changed screen replaces it
    assert_ne!(rt.state.shot_hash, hash);
}

/// `tests/fixtures/real-ui-tree.json` is an unedited `ui tree` answer from apksim 0.109.0 running its
/// test app (names off, the default), captured in phase 0. The docs' own sample is hand-wrapped and
/// elided, so this is the first check against what the instance actually sends.
#[test]
fn a_real_ui_tree_parses_and_every_row_has_a_useful_label() {
    let raw = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/real-ui-tree.json")).unwrap();
    let t = parse_tree(raw.trim()).unwrap().unwrap();
    assert_eq!(t.display, (822, 1782));
    assert_eq!(t.nodes.len(), 182);
    assert_eq!(t.activity, "dev.apksim.composeapp.MainActivity");
    assert!(t.nodes.iter().all(|n| n.title != "node"), "no row is left unnamed");
    let titles = |name: &str| t.nodes.iter().filter(|n| n.title == name).count();
    assert!(titles("Text") >= 8 && titles("Button") >= 7 && titles("Checkbox") >= 7, "roles and text show through");
    let trips = t.nodes.iter().find(|n| n.detail.contains("Trips")).expect("the Trips heading");
    assert_eq!(trips.title, "Text");
    assert!(trips.fields.iter().any(|(k, v)| k == "semantics.text" && v == "Trips"));
    assert!(trips.fields.iter().any(|(k, v)| k == "modifiers" && v.contains("TextStringSimple")));
    let cb = t.nodes.iter().find(|n| n.title == "Checkbox").unwrap();
    assert!(cb.detail == "on" || cb.detail == "off", "toggle state is shown: {:?}", cb.detail);
}

/// Phase 0 against a real apksim: `APKSIM_UI_REAL_APK=/path/app.apk cargo test -- --ignored --test-threads=1 real_apksim`
/// (one at a time: each test finds "the new instance" by what appeared after its own launch).
/// Launches its own instance through `Live::launch`, drives it, and quits it.
#[test]
#[ignore = "needs apksim installed and an APK in APKSIM_UI_REAL_APK"]
fn real_apksim_launch_discover_screenshot_tree_command_quit() {
    let apk = std::env::var("APKSIM_UI_REAL_APK").expect("set APKSIM_UI_REAL_APK");
    let live = Live::new();
    let before: Vec<u16> = live.instances().iter().map(|i| i.port).collect();
    live.launch(&apk).expect("apksim starts");
    let end = Instant::now() + Duration::from_secs(120);
    let inst = loop {
        if let Some(i) = live.instances().into_iter().find(|i| !before.contains(&i.port) && i.apk == apk.rsplit('/').next().unwrap()) { break i; }
        assert!(Instant::now() < end, "the launched instance never appeared");
        std::thread::sleep(Duration::from_millis(250));
    };
    let result = std::panic::catch_unwind(|| {
        assert!(inst.apk.ends_with(".apk"), "{inst:?}");
        assert_eq!(live.command(inst.port, "ping"), Ok("pong".into()));
        live.command(inst.port, "settle 10000").ok();
        let shot = live.screenshot(&inst).expect("screenshot");
        assert!(shot.w > 100 && shot.h > 100 && shot.rgba.len() == (shot.w * shot.h * 4) as usize);
        let tree = parse_tree(&live.command(inst.port, "ui tree").unwrap()).unwrap().unwrap();
        assert!(tree.nodes.len() > 20 && tree.display.0 == shot.w, "tree {:?} vs shot {}x{}", tree.display, shot.w, shot.h);
        assert!(live.command(inst.port, "appearance dark").unwrap().starts_with("ok"));
    });
    live.command(inst.port, "quit").ok();
    if let Err(e) = result { std::panic::resume_unwind(e); }
}

// ── phase 1: the screen as an input surface ────────────────────────────────

use rune::{GesturePhase, Key, KeyEvent, Mods, WheelEvent};
use crate::model::{FOLLOW_SECS, key_commands};

/// Where the on-screen device is, as `[x, y, w, h]` in window points.
pub(crate) fn screen(rt: &Runtime<State>) -> [f32; 4] { rt.presented("screen").expect("the screen is shown").0 }

#[test]
fn in_the_smallest_window_the_screen_and_its_buttons_are_all_in_sight() {
    for size in [(960.0, 660.0), (1160.0, 720.0), (2000.0, 1200.0)] {
        let mut s = State { backend: Arc::new(Mock::new()), sync: true, auto: false, ..State::default() };
        s.refresh_instances();
        let mut rt = Runtime::new(s, view, size, Env { system_dark: true, scale: 1.0 });
        rt.frame(0.0);
        rt.frame(0.016);
        let [sx, sy, sw, sh] = rt.presented("stage").unwrap().0;
        for key in ["screen", "nav-back", "nav-pick", "hint"] {
            let [x, y, w, h] = rt.presented(key).unwrap().0;
            assert!(x >= sx && y >= sy && x + w <= sx + sw && y + h <= sy + sh, "{key} at {size:?}: {:?} in {:?}", [x, y, w, h], [sx, sy, sw, sh]);
        }
        let high = rt.presented("screen").unwrap().0[3];
        assert!(high > sh - 170.0 && high <= 1000.0, "it takes the room there is: {high} of {sh}");
    }
}

/// The window point over device pixel `(px, py)` of the 540×1170 mock screen.
pub(crate) fn over(rt: &Runtime<State>, px: f32, py: f32) -> (f32, f32) {
    let [x, y, w, h] = screen(rt);
    (x + px / 540.0 * w, y + py / 1170.0 * h)
}

fn sent_with(mock: &Mock, verb: &str) -> Vec<Vec<i32>> {
    mock.sent().iter().filter(|c| c.split(' ').next() == Some(verb))
        .map(|c| c.split(' ').skip(1).filter_map(|n| n.parse::<f32>().ok().map(|f| f.round() as i32)).collect()).collect()
}

fn card_y(rt: &Runtime<State>) -> i32 {
    rt.state.tree.as_ref().unwrap().nodes.iter().find(|n| n.id == "c20").unwrap().bounds[1]
}

#[test]
fn a_click_on_the_screen_is_a_finger_down_and_up_where_it_landed() {
    let (mut rt, mock) = app();
    let (x, y) = over(&rt, 100.0, 300.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(1.0 / 60.0);
    assert_eq!(touches(&mock).len(), 1, "down at once, so the app can time a long press: {:?}", touches(&mock));
    for _ in 0..60 { rt.frame(1.0 / 60.0); }
    assert_eq!(touches(&mock).len(), 1, "holding still sends nothing");
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    let t = touches(&mock);
    assert_eq!(t.iter().map(|t| t.0.as_str()).collect::<Vec<_>>(), ["down", "up"]);
    assert!(t.iter().all(|t| (t.1 - 100).abs() <= 2 && (t.2 - 300).abs() <= 2), "{t:?}");
    assert!(rt.state.log.is_empty(), "touches are not log noise");
}

pub(crate) fn touches(mock: &Mock) -> Vec<(String, i32, i32)> {
    mock.sent().iter().filter_map(|c| {
        let w: Vec<&str> = c.strip_prefix("touch ")?.split(' ').collect();
        Some((w[0].to_owned(), w[1].parse().unwrap(), w[2].parse().unwrap()))
    }).collect()
}

#[test]
fn the_list_follows_the_pointer_during_a_drag_not_after_it() {
    let (mut rt, mock) = app();
    let scroll = |m: &Mock| { let t = parse_tree(&m.command(7400, "ui tree").unwrap()).unwrap().unwrap(); t.nodes.iter().find(|n| n.id == "c20").unwrap().bounds[1] };
    let before = scroll(&mock);
    let (x, y0) = over(&rt, 270.0, 800.0);
    rt.pointer_move(x, y0);
    rt.pointer_down(x, y0);
    for i in 1..=6 {
        rt.frame(0.02);
        rt.pointer_move(x, over(&rt, 270.0, 800.0 - 25.0 * i as f32).1);
        rt.frame(0.0);
        assert!((scroll(&mock) - (before - 25 * i)).abs() <= 2, "step {i}: moved {} so far", before - scroll(&mock));
    }
    // Off the bottom of the screen the finger stays on its edge.
    let [_, top, _, h] = screen(&rt);
    rt.pointer_move(x, top + h + 60.0);
    rt.frame(0.02);
    rt.pointer_up(x, top + h + 60.0);
    rt.frame(1.0 / 60.0);
    let t = touches(&mock);
    assert_eq!((t[0].0.as_str(), t.last().unwrap().0.as_str(), t.last().unwrap().2), ("down", "up", 1169), "{t:?}");
    assert_eq!(rt.state.touch, None);
}

#[test]
fn switching_simulators_mid_drag_cancels_the_finger_on_the_first() {
    let (mut rt, mock) = app();
    let (x, y) = over(&rt, 270.0, 800.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.02);
    rt.state.select(7401);
    assert_eq!(touches(&mock).last().unwrap().0, "cancel");
    rt.frame(0.02);
    rt.pointer_move(x, y - 40.0);
    rt.frame(0.02);
    rt.pointer_up(x, y - 40.0);
    rt.frame(0.02);
    assert_eq!(touches(&mock).last().unwrap().0, "cancel", "the rest of the drag goes nowhere: {:?}", touches(&mock));
}

#[test]
fn moves_waiting_behind_a_slow_app_merge_but_never_cross_a_press_or_lift() {
    use crate::queue::{Job, Kind, Queue};
    let q = Queue::default();
    let put = |port, cmd: &str, kind| q.push(Job { port, cmd: cmd.into(), kind });
    put(1, "down a", Kind::Down);
    for i in 0..100 { put(1, &format!("move {i}"), Kind::Move); }
    put(1, "up a", Kind::Input);
    put(1, "down b", Kind::Down);
    put(1, "move b", Kind::Move);
    put(2, "move other", Kind::Move);
    let jobs = q.jobs();
    drop(q); // ends the worker, after what is queued
    assert_eq!(jobs.map(|j| j.cmd).collect::<Vec<_>>(), ["down a", "move 99", "up a", "down b", "move b", "move other"]);
}

#[test]
fn commands_share_one_connection_and_survive_it_closing() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    let accepted = Arc::new(AtomicUsize::new(0));
    let n = accepted.clone();
    std::thread::spawn(move || for conn in server.incoming() {
        let mut s = conn.unwrap();
        n.fetch_add(1, Ordering::SeqCst);
        let mut lines = BufReader::new(s.try_clone().unwrap()).lines();
        while let Some(Ok(l)) = lines.next() {
            if l == "bye" { s.write_all(b"ok\n").unwrap(); break; }
            writeln!(s, "got {l}").unwrap();
        }
    });
    let live = Live::at(scratch("keep"));
    for i in 0..20 { assert_eq!(live.command(port, &format!("c{i}")), Ok(format!("got c{i}"))); }
    assert_eq!(accepted.load(Ordering::SeqCst), 1);
    live.command(port, "bye").unwrap();
    std::thread::sleep(Duration::from_millis(20));
    assert_eq!(live.command(port, "again"), Ok("got again".into()));
    assert_eq!(accepted.load(Ordering::SeqCst), 2);
}

#[test]
fn the_wheel_scrolls_by_the_amount_it_moved_and_small_nudges_add_up() {
    let (mut rt, mock) = app();
    let (x, y) = over(&rt, 270.0, 600.0);
    rt.pointer_move(x, y);
    rt.wheel_event(WheelEvent::new(0.0, -2.0).at(x, y).precise(true));
    rt.frame(0.016);
    assert!(sent_with(&mock, "wheel").is_empty(), "a nudge too small to matter waits");
    for _ in 0..30 {
        rt.wheel_event(WheelEvent::new(0.0, -2.0).at(x, y).precise(true).phase(GesturePhase::Moved));
        rt.frame(0.016);
    }
    let raw: Vec<String> = mock.sent().into_iter().filter(|c| c.starts_with("wheel")).collect();
    assert!(!raw.is_empty(), "the nudges added up to a scroll: {:?}", mock.sent());
    let amount: f32 = raw[0].split(' ').last().unwrap().parse().unwrap();
    assert!(amount < 0.0, "negative moves content up, as dragging up does: {raw:?}");
    assert!(card_y(&rt) < 200, "and the list moved");
}

#[test]
fn typing_goes_to_the_device_only_after_the_screen_has_focus() {
    let (mut rt, mock) = app();
    rt.key(KeyEvent { key: Key::Text("x".into()), mods: Mods::default() });
    assert!(sent_with(&mock, "type").is_empty(), "nothing is focused yet");
    let (x, y) = over(&rt, 270.0, 600.0);
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.02);
    rt.key(KeyEvent { key: Key::Text("hi\nthere".into()), mods: Mods::default() });
    rt.frame(0.02);
    rt.key(KeyEvent { key: Key::Backspace, mods: Mods::default() });
    rt.frame(0.02);
    let keys: Vec<String> = mock.sent().into_iter().filter(|c| c.starts_with("type") || c.starts_with("key")).collect();
    assert_eq!(keys, ["type hi", "key ENTER", "type there", "key DEL"]);
}

#[test]
fn key_commands_use_androids_names_and_never_put_a_newline_in_a_command() {
    let k = |key, m: Mods| key_commands(&KeyEvent { key, mods: m });
    let plain = Mods::default();
    assert_eq!(k(Key::Text("a b".into()), plain), ["type a b"]);
    assert_eq!(k(Key::Text(" ".into()), plain), ["key SPACE"]);
    assert_eq!(k(Key::Text("one\ntwo\n".into()), plain), ["type one", "key ENTER", "type two", "key ENTER"]);
    assert_eq!(k(Key::Text("a\u{7}b\r".into()), plain), ["type ab"], "control characters are dropped");
    assert!(key_commands(&KeyEvent { key: Key::Text("a\nb".into()), mods: plain }).iter().all(|c| !c.contains('\n')));
    for (key, want) in [(Key::Enter, "key ENTER"), (Key::Backspace, "key DEL"), (Key::Delete, "key FORWARD_DEL"),
        (Key::Left, "key DPAD_LEFT"), (Key::Down, "key DPAD_DOWN"), (Key::Home, "key MOVE_HOME"),
        (Key::PageUp, "key PAGE_UP"), (Key::Tab, "key TAB"), (Key::Escape, "back")] {
        assert_eq!(k(key, plain), [want]);
    }
    assert_eq!(k(Key::Tab, Mods { shift: true, ..plain }), ["key TAB 1 shift"]);
    assert!(k(Key::Text("c".into()), Mods { cmd: true, ..plain }).is_empty(), "shortcuts stay with the app");
    assert!(k(Key::CapsLock, plain).is_empty());
}

#[test]
fn pick_mode_turns_a_click_into_selecting_the_node_under_it() {
    let (mut rt, mock) = app();
    tap(&mut rt, "nav-pick");
    assert!(rt.state.pick_mode);
    rt.state.collapsed.insert("c12".into()); // the app bar's row is folded away
    let (x, y) = over(&rt, 100.0, 108.0); // on the "Trips" title
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(touches(&mock).is_empty(), "picking does not touch the app");
    assert_eq!(rt.state.picked.as_deref(), Some("c13"));
    assert_eq!(rt.state.tab, Tab::Inspect, "and shows the inspector");
    assert!(!rt.state.collapsed.contains("c12"), "unfolding the way to it");
    assert!(rt.find("node-c13").is_some() && rt.find("pick").is_some(), "selected in the list and outlined on screen");
}

#[test]
fn input_runs_in_the_order_it_was_given_even_off_the_ui_thread() {
    let mock = Arc::new(Mock::new());
    let mut s = State { backend: mock.clone(), auto: false, ..State::default() };
    s.refresh_instances();
    let end = Instant::now() + Duration::from_secs(5);
    while s.selected.is_none() && Instant::now() < end { std::thread::sleep(Duration::from_millis(5)); s.drain(); }
    let sent = ["tap 1 1", "swipe 1 2 3 4 100", "type a", "key ENTER", "back", "home", "tap 9 9"];
    for c in sent { s.send(c); }
    while mock.sent().iter().filter(|c| sent.contains(&c.as_str())).count() < sent.len() && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    let got: Vec<String> = mock.sent().into_iter().filter(|c| sent.contains(&c.as_str())).collect();
    assert_eq!(got, sent);
}

/// A backend whose screen takes a while to read, counting how many reads were started.
struct Slow { inner: Mock, reads: std::sync::atomic::AtomicUsize }
impl Backend for Slow {
    fn instances(&self) -> Vec<crate::model::Instance> { self.inner.instances() }
    fn command(&self, p: u16, c: &str) -> Result<String, String> { self.inner.command(p, c) }
    fn screenshot(&self, i: &crate::model::Instance) -> Result<crate::model::Shot, String> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(80));
        self.inner.screenshot(i)
    }
    fn launch(&self, a: &str) -> Result<String, String> { self.inner.launch(a) }
}

#[test]
fn a_burst_of_refresh_requests_reads_the_screen_twice_not_twenty_times() {
    let slow = Arc::new(Slow { inner: Mock::new(), reads: 0.into() });
    let mut s = State { backend: slow.clone(), auto: false, ..State::default() };
    s.refresh_instances();
    let end = Instant::now() + Duration::from_secs(5);
    while s.selected.is_none() && Instant::now() < end { std::thread::sleep(Duration::from_millis(5)); s.drain(); }
    // Its stream is refused, which starts the first read.
    while slow.reads.load(Ordering::SeqCst) == 0 && Instant::now() < end { std::thread::sleep(Duration::from_millis(2)); s.drain(); }
    let first = slow.reads.load(Ordering::SeqCst);
    for _ in 0..20 { s.refresh_view(); }
    std::thread::sleep(Duration::from_millis(400));
    s.drain();
    std::thread::sleep(Duration::from_millis(200));
    s.drain();
    let extra = slow.reads.load(Ordering::SeqCst) - first;
    assert_eq!(extra, 1, "twenty requests while one read ran coalesce into one more read");
}

#[test]
fn after_input_the_screen_is_followed_for_a_while_then_left_alone() {
    let (mut s_rt, _) = app();
    let s = &mut s_rt.state;
    s.tick(10.0);
    s.send("tap 5 5"); // sync backend: answered at once, which starts the burst
    let first = s.follow(10.0).expect("following");
    assert!(first > 10.0 && first <= 10.2, "ten looks a second: {first}");
    assert!(s.follow(10.0 + FOLLOW_SECS / 2.0).is_some());
    assert_eq!(s.follow(10.0 + FOLLOW_SECS + 0.1), None, "and it stops");
}

/// Phase 1 against a real apksim, through the same `State` methods the screen's handlers call:
/// a swipe and the wheel move the real list, a key is accepted, and picking selects the real node.
#[test]
#[ignore = "needs apksim installed and an APK in APKSIM_UI_REAL_APK"]
fn real_apksim_swipe_wheel_key_and_pick() {
    let apk = std::env::var("APKSIM_UI_REAL_APK").expect("set APKSIM_UI_REAL_APK");
    let live = Live::new();
    let before: Vec<u16> = live.instances().iter().map(|i| i.port).collect();
    live.launch(&apk).expect("apksim starts");
    let end = Instant::now() + Duration::from_secs(120);
    let inst = loop {
        if let Some(i) = live.instances().into_iter().find(|i| !before.contains(&i.port) && i.apk == apk.rsplit('/').next().unwrap()) { break i; }
        assert!(Instant::now() < end, "the launched instance never appeared");
        std::thread::sleep(Duration::from_millis(250));
    };
    let port = inst.port;
    let result = std::panic::catch_unwind(|| {
        let mut s = State { backend: Arc::new(Live::new()), sync: true, auto: false, ..State::default() };
        s.refresh_instances();
        s.select(port);
        let (_, sw, sh) = s.shot.as_ref().map(|(_, w, h)| ((), *w, *h)).expect("a real frame");
        let size = (sw as f32 / 2.0, sh as f32 / 2.0); // pretend the screen is drawn at half size
        let calls = std::cell::Cell::new(0);
        let item1 = |live: &Live| -> i32 {
            calls.set(calls.get() + 1);
            let r = live.command(port, "ui find textContains=Item limit=30").unwrap();
            let v: serde_json::Value = serde_json::from_str(&r).unwrap();
            let n = v["nodes"].as_array().unwrap().iter().find(|n| n["text"] == "Item 4").unwrap_or_else(|| panic!("call #{}: no Item 4 in {r} (activity: {:?}, tree rev: {:?})", calls.get(), live.command(port, "activity"), live.command(port, "ui rev")));
            n["bounds"][1].as_i64().unwrap() as i32
        };
        let settle = |live: &Live| { live.command(port, "settle 8000").ok(); };
        live.command(port, "restart").unwrap();
        settle(&live);
        let start = item1(&live);

        // Swipe up from (200,400) to (200,100) in half-size points: the list moves up.
        // The list must have moved while the finger is still down.
        s.press((200.0, 400.0), size);
        let mut turns = vec![];
        for i in 1..=50 {
            let t = Instant::now();
            s.drag((200.0, 400.0 - 2.0 * i as f32), size);
            turns.push(t.elapsed());
            std::thread::sleep(Duration::from_millis(8));
        }
        turns.sort();
        println!("a move is answered in {:?} (median), {:?} (worst)", turns[25], turns[49]);
        std::thread::sleep(Duration::from_millis(100));
        let held = item1(&live);
        println!("dragged 200 px, the list moved {}", start - held);
        assert!((120..=205).contains(&(start - held)), "under the finger: {start} -> {held}");
        s.release((200.0, 400.0), (200.0, 300.0), size); // held still first: no fling
        settle(&live);
        let swiped = item1(&live);
        assert!((swiped - held).abs() <= 4, "and stays where it was let go: {held} -> {swiped}");
        assert!(swiped < start - 60, "swipe moved the real list: {start} -> {swiped}");

        // Wheel: negative dy (content up) scrolls further; positive brings it back.
        s.wheel((200.0, 300.0), -32.0, size);
        settle(&live);
        let wheeled = item1(&live);
        assert!(wheeled < swiped, "wheel scrolled the real list: {swiped} -> {wheeled}");
        s.wheel((200.0, 300.0), 64.0, size);
        settle(&live);
        assert!(item1(&live) > wheeled, "and back");

        // Typing reaches the app. Tap the search field through the screen (as a click would) to
        // focus it, type text nothing matches, and the list empties; backspacing restores it.
        let n = s.log.len();
        let found = |q: &str| serde_json::from_str::<serde_json::Value>(&live.command(port, q).unwrap()).unwrap()["count"].as_i64().unwrap();
        live.command(port, "restart").unwrap();
        settle(&live);
        let field: serde_json::Value = serde_json::from_str(&live.command(port, "ui find field=true limit=1").unwrap()).unwrap();
        let b = &field["nodes"][0]["bounds"];
        let (cx, cy) = ((b[0].as_f64().unwrap() + b[2].as_f64().unwrap()) as f32 / 4.0, (b[1].as_f64().unwrap() + b[3].as_f64().unwrap()) as f32 / 4.0);
        s.pick_mode = false;
        s.press((cx, cy), size);
        s.release((cx, cy), (cx, cy), size); // a tap on the field, in half-size points
        settle(&live);
        assert!(found("ui find textContains=Item limit=30") > 0, "tapping the field leaves the list alone");
        assert!(s.key(&KeyEvent { key: Key::Text("zzz".into()), mods: Mods::default() }));
        settle(&live);
        assert_eq!(found("ui find textContains=Item limit=30"), 0, "the typed text filtered the list");
        for _ in 0..3 { assert!(s.key(&KeyEvent { key: Key::Backspace, mods: Mods::default() })); }
        settle(&live);
        assert!(found("ui find textContains=Item limit=30") > 0, "backspace restored the list");
        assert!(s.log[n..].iter().all(|l| l.reply.is_ok()), "{:?}", s.log[n..].iter().map(|l| (&l.cmd, &l.reply)).collect::<Vec<_>>());

        // Pick: click Item 1 and the inspector selects a node whose bounds contain the click.
        settle(&live);
        s.refresh_view();
        let y = item1(&live) as f32 + 20.0;
        s.pick_mode = true;
        s.press((200.0, y / 2.0), size);
        s.release((200.0, y / 2.0), (200.0, y / 2.0), size);
        let n = s.picked_node().expect("a node was picked and is in the tree");
        assert!(n.bounds[0] <= 400 && n.bounds[2] >= 400 && n.bounds[1] <= y as i32 && n.bounds[3] >= y as i32, "{n:?} at y={y}");
        assert_eq!(s.tab, Tab::Inspect);
    });
    live.command(port, "quit").ok();
    if let Err(e) = result { std::panic::resume_unwind(e); }
}

// ── the instance's real settings ───────────────────────────────────────────

#[test]
fn info_is_read_as_apksim_sends_it() {
    // Unedited answers from apksim 0.109.0.
    let d = parse_info("width=822 height=1782 density=2.0 rotation=0 round=false night=false fontScale=1.0 locales=en-US api=37 package=dev.apksim.composeapp activity=dev.apksim.composeapp.MainActivity behind=none kind=phone name=phone").unwrap();
    let phone = Dev { size: Some((411, 891)), dark: Some(false), device: Some("phone".into()), font: Some("1.0".into()), locale: Some("en-US".into()), ..Dev::default() };
    assert_eq!(d, phone);
    let d = parse_info("width=1080 height=2340 density=2.8125 rotation=0 round=false night=true fontScale=0.85 locales=pt-BR,en-US api=37 package=a activity=none behind=lock kind=phone name=My Phone 2").unwrap();
    assert_eq!((d.dark, d.device.as_deref(), d.font.as_deref(), d.locale.as_deref(), d.behind.as_deref()), (Some(true), Some("My Phone 2"), Some("0.85"), Some("pt-BR"), Some("lock")));
    assert_eq!(parse_info("unknown command: info"), None);
}

#[test]
fn the_controls_show_what_the_instance_is_set_to_from_the_start_and_after_a_change_elsewhere() {
    let (mut rt, mock) = app();
    assert_eq!(rt.state.dev.device.as_deref(), Some("phone"), "before anything is clicked");
    // Someone else, a terminal say, changes it behind this window's back.
    for c in ["appearance dark", "locale ja-JP", "fontscale 1.15", "lock", "device 400x800"] { mock.command(7400, c).unwrap(); }
    rt.state.refresh_view();
    for _ in 0..3 { rt.frame(1.0 / 60.0); }
    let want = Dev { dark: Some(true), device: Some("400x800".into()), font: Some("1.15".into()), locale: Some("ja-JP".into()), behind: Some("lock".into()), net: Some("online".into()), wifi: Some(true), cell: Some(false),
        size: Some((270, 585)), zone: Some("UTC".into()), stored: rt.state.dev.stored.clone(), lease: Some("free".into()), ..Dev::default() };
    assert_eq!(rt.state.dev, want);
    tap(&mut rt, "tab-device"); // the state was changed from outside the runtime: any event rebuilds the view
    assert!(rt.find("font-other").is_some(), "a size no segment stands for is named");
    let (devices, now) = offered(&mut rt, "pick-device");
    assert_eq!((devices[0].as_str(), now.as_deref()), ("400x800", Some("400x800")), "so is a device that is none of the presets");
    let (locales, now) = offered(&mut rt, "pick-locale");
    assert_eq!((locales.len(), now.as_deref()), (4, Some("ja-JP")));
}

#[test]
fn each_simulator_keeps_its_own_settings_and_a_late_answer_does_not_mark_the_wrong_one() {
    let (mut rt, _) = app();
    tap(&mut rt, "app-dark");
    tap_low(&mut rt, "anim-10");
    top(&mut rt);
    pick(&mut rt, "pick-device", "tv");
    tap(&mut rt, "inst-7402");
    assert_eq!((rt.state.dev.dark, rt.state.dev.device.as_deref(), rt.state.dev.anim.as_deref()), (Some(false), Some("tablet"), None));
    let first = rt.state.instances[0].clone();
    assert_eq!(rt.state.device_of(&first), "tv", "the list shows its present profile, not the launch one");
    // A command sent to the first is answered only now.
    rt.state.apply(crate::model::Msg::Done { port: 7400, cmd: "animscale 0".into(), res: Ok("ok".into()), quiet: false });
    assert_eq!(rt.state.dev.anim, None);
    tap(&mut rt, "inst-7400");
    assert_eq!((rt.state.dev.dark, rt.state.dev.anim.as_deref()), (Some(true), Some("10")), "apksim cannot report the animation speed, so it is remembered");
}

#[test]
fn a_locked_app_is_covered_and_a_click_unlocks_it_without_touching_the_app() {
    let (mut rt, mock) = app();
    assert!(rt.find("behind").is_none());
    tap_low(&mut rt, "lock");
    assert_eq!(rt.state.dev.behind.as_deref(), Some("lock"));
    tap(&mut rt, "behind");
    assert!(mock.sent().contains(&"unlock".to_owned()) && touches(&mock).is_empty(), "{:?}", mock.sent());
    assert!(rt.find("behind").is_none());
    tap(&mut rt, "nav-home");
    tap(&mut rt, "behind");
    assert!(mock.sent().contains(&"resume".to_owned()));
}

#[test]
fn a_closed_app_is_covered_and_a_click_opens_it() {
    let info = "width=822 height=1782 density=2.0 rotation=0 round=false night=false fontScale=1.0 locales=en-US api=37 package=dev.probe.demo activity=none behind=none kind=phone name=phone";
    let first = parse_info(info).unwrap().over(&Dev::default());
    assert!(first.empty.is_some() && !first.closed && !first.still(), "it may only be starting");
    let long = Dev { empty: Instant::now().checked_sub(Duration::from_secs(4)), ..first.clone() };
    let closed = parse_info(info).unwrap().over(&long);
    assert!(closed.closed && closed.still() && closed.empty == long.empty);
    let open = parse_info(&info.replace("activity=none", "activity=dev.probe.demo.MainActivity")).unwrap().over(&closed);
    assert!(open.empty.is_none() && !open.closed);

    let (mut rt, mock) = app();
    assert!(rt.find("closed").is_none());
    rt.update(|s, _| (s.dev.empty, s.dev.closed) = (long.empty, true));
    rt.frame(1.0 / 60.0);
    tap(&mut rt, "closed");
    assert!(mock.sent().contains(&"restart".to_owned()) && touches(&mock).is_empty(), "{:?}", mock.sent());
}

#[test]
fn the_picture_stays_while_the_same_app_starts_in_a_new_process() {
    let (mut rt, _) = app();
    let port = rt.state.selected.unwrap();
    rt.state.sync = false; // nothing answers from here on
    let next = |s: &State, apk: Option<&str>| s.instances.iter().cloned().map(|mut i| { if i.port == port { i.pid += 1000; if let Some(a) = apk { i.apk = a.into(); } } i }).collect::<Vec<_>>();
    assert!(rt.state.shot.is_some());
    let list = next(&rt.state, None);
    rt.state.apply(crate::model::Msg::Instances(list, None));
    assert!(rt.state.shot.is_some() && rt.state.selected == Some(port) && rt.state.dev == Dev::default());
    let list = next(&rt.state, Some("other.apk"));
    rt.state.apply(crate::model::Msg::Instances(list, None));
    assert!(rt.state.shot.is_none() && rt.state.selected == Some(port), "another app has another screen");
}

// ── network, permissions, process death ────────────────────────────────────

#[test]
fn network_and_permissions_are_read_as_apksim_sends_them() {
    // Unedited answers from apksim 0.109.0.
    let net = |raw: &str| { let mut d = Dev::default(); d.read_network(raw); (d.net.unwrap_or_default(), d.wifi, d.cell) };
    let radios = "wifi on, connected, -50 dBm (level 4 of 4); mobile data off";
    assert_eq!(net(&format!("network: off (no --network option); network offline|3g|lossy|latency MS|bandwidth KBPS turns it on; {radios}")), ("online".into(), Some(true), Some(false)));
    assert_eq!(net("network: live, offline; wifi on, not connected (offline), -50 dBm (level 4 of 4); mobile data off"), ("offline".into(), Some(true), Some(false)));
    assert_eq!(net(&format!("network: live, 3g (rtt 300 ms, 750/250 kbps); 0 connections relayed; {radios}")).0, "3g");
    assert_eq!(net(&format!("network: live, lossy (rtt 150±100 ms, 1000/1000 kbps, 2.0% refused, 3.0% reset); 0 connections relayed; {radios}")).0, "lossy");
    assert_eq!(net(&format!("network: live, latency 500 (rtt 500 ms); 0 connections relayed; {radios}")).0, "latency 500");
    assert_eq!(net("network: live, online; 0 connections relayed; wifi off; mobile data on, connected (LTE), the default network"), ("online".into(), Some(false), Some(true)));
    assert_eq!(net("network: live, offline (Wi-Fi and mobile data are off); 0 connections relayed; wifi off; mobile data off"), (crate::model::NO_RADIO.into(), Some(false), Some(false)));

    let perm = |raw: &str| { let mut d = Dev::default(); d.read_permissions(raw); (d.waiting, d.granted) };
    assert_eq!(perm("waiting: none; granted: none"), (vec![], vec![]));
    assert_eq!(perm("waiting: RECORD_AUDIO; granted: CAMERA, ACCESS_FINE_LOCATION"), (vec!["RECORD_AUDIO".into()], vec!["CAMERA".into(), "ACCESS_FINE_LOCATION".into()]));
}

/// Scrolls the panel to `key` if need be, and taps it.
pub(crate) fn tap_low(rt: &mut Runtime<State>, key: &str) {
    let (x, _) = rt.find("tab-log").unwrap();
    rt.wheel(x, 400.0, -2000.0);
    for _ in 0..30 { rt.frame(1.0 / 60.0); }
    tap(rt, key);
}

/// Scrolls the panel back to its top.
fn top(rt: &mut Runtime<State>) {
    let (x, _) = rt.find("tab-log").unwrap();
    rt.wheel(x, 400.0, 2000.0);
    for _ in 0..30 { rt.frame(1.0 / 60.0); }
}

#[test]
fn network_controls_set_the_conditions_and_the_radios_apart() {
    let (mut rt, mock) = app();
    assert_eq!(rt.state.dev.net.as_deref(), Some("online"), "as a simulator starts");
    tap_low(&mut rt, "net-3g");
    assert_eq!(rt.state.dev.net.as_deref(), Some("3g"), "read back from the instance");
    tap_low(&mut rt, "cell");
    tap_low(&mut rt, "wifi");
    assert_eq!((rt.state.dev.net.as_deref(), rt.state.dev.wifi, rt.state.dev.cell), (Some("3g"), Some(false), Some(true)));
    assert!(rt.find("net-other").is_none());
    tap_low(&mut rt, "cell");
    assert!(rt.find("net-other").is_some(), "with both radios off it says why it is offline");
    let sent: Vec<_> = mock.sent().into_iter().filter(|c| c.starts_with("network ")).collect();
    assert_eq!(sent, ["network 3g", "network cellular on", "network wifi off", "network cellular off"]);
}

#[test]
fn a_permission_switch_grants_and_revokes_and_any_other_grant_gets_its_own() {
    let (mut rt, mock) = app();
    assert!(rt.find("perm-location").is_none(), "folded until asked for");
    tap_low(&mut rt, "permissions");
    tap_low(&mut rt, "perm-location");
    assert_eq!(rt.state.dev.granted, ["ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION"]);
    assert!(rt.find("perm-ACCESS_COARSE_LOCATION").is_none(), "the Location switch stands for both");
    mock.command(7400, "permission revoke ACCESS_FINE_LOCATION").unwrap();
    mock.command(7400, "permission grant BODY_SENSORS").unwrap();
    rt.state.refresh_view();
    tap(&mut rt, "tab-device");
    assert!(rt.find("perm-ACCESS_COARSE_LOCATION").is_some(), "granted by halves: said so, not hidden");
    tap_low(&mut rt, "perm-BODY_SENSORS");
    assert_eq!(rt.state.dev.granted, ["ACCESS_COARSE_LOCATION"]);
    tap_low(&mut rt, "perm-reset");
    assert!(rt.state.dev.granted.is_empty() && rt.find("perm-reset").is_none());
}

#[test]
fn a_waiting_request_is_asked_over_the_screen_and_the_app_gets_no_clicks_meanwhile() {
    let (mut rt, mock) = app();
    assert!(rt.find("ask").is_none());
    mock.ask(7400, &["CAMERA", "RECORD_AUDIO"]);
    rt.state.refresh_view();
    tap(&mut rt, "tab-log"); // in any tab
    assert_eq!(rt.state.dev.waiting, ["CAMERA"]);
    let (x, y) = over(&rt, 20.0, 20.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    assert!(touches(&mock).is_empty());
    tap(&mut rt, "ask-allow");
    assert_eq!((rt.state.dev.waiting.as_slice(), rt.state.dev.granted.as_slice()), (&["RECORD_AUDIO".to_owned()][..], &["CAMERA".to_owned()][..]), "the next one follows");
    tap(&mut rt, "ask-deny");
    assert!(rt.find("ask").is_none() && rt.state.dev.granted == ["CAMERA"]);
}

#[test]
fn an_answered_request_is_gone_before_the_next_read() {
    let (mut rt, _) = app();
    rt.state.dev.waiting = vec!["CAMERA".into()];
    rt.state.inflight = 1; // the read after it has to wait
    rt.state.apply(crate::model::Msg::Done { port: 7400, cmd: "permission allow".into(), res: Ok("ok".into()), quiet: false });
    assert!(rt.state.dev.waiting.is_empty());
}

#[test]
fn input_brings_the_next_look_at_the_settings_forward() {
    let (mut rt, _) = app();
    let done = |cmd: &str, quiet| crate::model::Msg::Done { port: 7400, cmd: cmd.into(), res: Ok("ok".into()), quiet };
    (rt.state.now, rt.state.next_poll) = (10.0, 10.9);
    rt.state.apply(done("touch up 1 1", true));
    assert_eq!(rt.state.next_poll, 10.25);
    rt.state.now = 10.2;
    rt.state.apply(done("touch up 1 1", true));
    assert_eq!(rt.state.next_poll, 10.25, "and steady input does not put it off");
}

#[test]
fn process_death_says_what_it_rebuilt_on_the_simulator_it_was_done_to() {
    let (mut rt, mock) = app();
    tap_low(&mut rt, "death");
    assert!(mock.sent().contains(&"process-death".to_owned()));
    assert_eq!(rt.state.dev.rebuilt, Some(Ok("ok, 1 activity rebuilt from saved state".into())));
    assert!(rt.find("death-ok").is_some());
    tap(&mut rt, "inst-7401");
    assert_eq!(rt.state.dev.rebuilt, None);
}

/// The new controls against a real instance of apksim's test app, whose PermissionsActivity asks for
/// the camera and then the microphone.
#[test]
#[ignore = "needs apksim installed and an APK in APKSIM_UI_REAL_APK"]
fn real_apksim_network_permissions_and_process_death() {
    let apk = std::env::var("APKSIM_UI_REAL_APK").expect("set APKSIM_UI_REAL_APK");
    let live = Live::new();
    let before: Vec<u16> = live.instances().iter().map(|i| i.port).collect();
    live.launch(&apk).expect("apksim starts");
    let end = Instant::now() + Duration::from_secs(60);
    let inst = loop {
        if let Some(i) = live.instances().into_iter().find(|i| !before.contains(&i.port) && i.apk == apk.rsplit('/').next().unwrap()) { break i; }
        assert!(Instant::now() < end, "the launched instance never appeared");
        std::thread::sleep(Duration::from_millis(100));
    };
    let port = inst.port;
    let result = std::panic::catch_unwind(|| {
        live.command(port, "settle 8000").ok();
        let mut s = State { backend: Arc::new(Live::new()), auto: false, ..State::default() };
        s.instances = vec![inst.clone()];
        s.select(port);
        let clock = Instant::now();
        let follow = |s: &mut State, what: &str, done: &dyn Fn(&State) -> bool| {
            let t = Instant::now();
            s.auto = true;
            while !done(s) {
                assert!(t.elapsed() < Duration::from_secs(6), "never seen: {what}, {:?}", s.dev);
                s.tick(clock.elapsed().as_secs_f64());
                s.follow(clock.elapsed().as_secs_f64());
                s.drain();
                std::thread::sleep(Duration::from_millis(2));
            }
            println!("{what}: {:?}", t.elapsed());
        };
        let net = |n: &'static str| move |s: &State| s.dev.net.as_deref() == Some(n);
        follow(&mut s, "first settings and frame", &|s| s.dev.net.as_deref() == Some("online") && s.stream.as_ref().is_some_and(|x| x.live));
        let t = Instant::now();
        for _ in 0..100 { for c in ["info", "network", "permission"] { live.command(port, c).unwrap(); } }
        println!("reading all settings takes {:?}", t.elapsed() / 100);

        for (cmd, now) in [("network 3g", "3g"), ("network lossy", "lossy"), ("network offline", "offline"), ("network online", "online")] {
            s.send(cmd);
            follow(&mut s, cmd, &net(now));
        }
        s.send("network wifi off");
        follow(&mut s, "both radios off", &|s| net(crate::model::NO_RADIO)(s) && s.dev.wifi == Some(false));
        s.send("network wifi on");
        follow(&mut s, "wifi back", &|s| net("online")(s) && s.dev.wifi == Some(true));

        s.send("permission grant ACCESS_FINE_LOCATION ACCESS_COARSE_LOCATION");
        follow(&mut s, "grant", &|s| s.dev.granted.len() == 2);
        s.send("permission reset");
        follow(&mut s, "reset", &|s| s.dev.granted.is_empty());

        // A finger on the app's own button, as a click on the screen sends it.
        s.send("open apksim://permissions");
        follow(&mut s, "the test app's screen", &|s| s.tree.as_ref().is_some_and(|t| t.nodes.iter().any(|n| n.fields.iter().any(|f| f.1 == "Ask from both"))));
        live.command(port, "settle 8000").ok();
        s.refresh_view();
        std::thread::sleep(Duration::from_millis(100));
        s.drain();
        let press = |s: &mut State| {
            let tree = s.tree.as_ref().unwrap();
            let b = tree.nodes.iter().find(|n| n.fields.iter().any(|f| f.1 == "Ask from both")).unwrap().bounds;
            let (_, w, h) = *s.shot.as_ref().unwrap();
            let (at, size) = ((((b[0] + b[2]) / 2) as f32, ((b[1] + b[3]) / 2) as f32), (w as f32, h as f32));
            s.press(at, size);
            s.release(at, at, size);
        };
        press(&mut s);
        follow(&mut s, "asked for the camera", &|s| s.dev.waiting == ["CAMERA"]);
        s.send("process-death");
        follow(&mut s, "process death", &|s| matches!(&s.dev.rebuilt, Some(Ok(r)) if r.contains("rebuilt from saved state")));
        assert_eq!(s.dev.waiting, ["CAMERA"], "a request outlives it");
        s.send("permission allow");
        follow(&mut s, "then for the microphone", &|s| s.dev.waiting == ["RECORD_AUDIO"] && s.dev.granted == ["CAMERA"]);
        s.send("permission deny");
        follow(&mut s, "both answered", &|s| s.dev.waiting.is_empty());
        assert_eq!(s.dev.granted, ["CAMERA"]);
        assert!(live.command(port, "permission allow").is_err(), "with nothing waiting it is a failure");

        // The same stream still brings frames.
        let link = s.stream.as_ref().map(|x| x.link.clone()).expect("still streaming");
        link.clear_dirty();
        live.command(port, "appearance dark").unwrap();
        let t = Instant::now();
        while !link.dirty() { assert!(t.elapsed() < Duration::from_secs(3), "no frame after process death"); std::thread::sleep(Duration::from_millis(2)); }
        assert!(s.stream.as_ref().is_some_and(|x| x.live && Arc::ptr_eq(&x.link, &link)), "the stream was never reopened");
        for l in s.log.iter().filter(|l| l.reply.is_err()) { panic!("{} failed: {:?}", l.cmd, l.reply); }
    });
    live.command(port, "quit").ok();
    if let Err(e) = result { std::panic::resume_unwind(e); }
}

// ── skins, time zone, memory pressure ──────────────────────────────────────

#[test]
fn the_skin_is_read_as_apksim_sends_it() {
    // Unedited answers from apksim 0.109.0.
    let names = "galaxy-a56, galaxy-s25, galaxy-s25-plus, galaxy-s25-ultra, galaxy-z-flip7, galaxy-z-fold7, galaxy-z-trifold, pixel-10-pro-fold";
    assert_eq!(skin::parse(&format!("off; stored: {names}")), Some((None, names.into())));
    let read = |s: &str| skin::parse(&format!("{s}; stored: {names}")).unwrap().0.unwrap();
    let up = read("galaxy-s25: frame 1174x2424 px (x1.000, 0 deg), screen at 47,42 1080x2340, corners 115, cutout 506,33-574,101");
    assert_eq!(up, skin::Skin { name: "galaxy-s25".into(), frame: (1174, 2424), turn: 0, screen: [47, 42, 1080, 2340], corners: 115 });
    let side = read("galaxy-s25: frame 2424x1174 px (x1.000, 90 deg), screen at 42,47 2340x1080, corners 115, cutout 33,506-101,574");
    assert_eq!((side.frame, side.turn, side.screen), ((2424, 1174), 90, [42, 47, 2340, 1080]));
    assert_eq!(skin::parse("unknown command: skin"), None);

    let list = skin::parse_list(r#"[{"name":"galaxy-a56","title":"Galaxy A56","origin":"built-in","device":"galaxy-a56","kind":"phone","frame":"frame.png","screen":{"x":57}},{"name":"galaxy-z-flip7","title":"Galaxy Z Flip7","kind":"foldable","frame":"frame.png"}]"#).unwrap();
    assert_eq!(list.iter().map(|s| (s.title.as_str(), s.kind.as_str())).collect::<Vec<_>>(), [("Galaxy A56", "phone"), ("Galaxy Z Flip7", "foldable")]);
    assert!(skin::parse_list("apksim: no such command").is_err());
}

#[test]
fn a_skins_picture_is_turned_and_shrunk_without_dark_edges() {
    // 4x2: a red square top left, the rest clear.
    let mut px = vec![0u8; 4 * 2 * 4];
    for i in [0, 1, 4, 5] { px[i * 4..i * 4 + 4].copy_from_slice(&[255, 0, 0, 255]); }
    let p = Shot::new(4, 2, px);
    let at = |s: &Shot, x: u32, y: u32| { let i = ((y * s.w + x) * 4) as usize; <[u8; 4]>::try_from(&s.rgba[i..i + 4]).unwrap() };
    const RED: [u8; 4] = [255, 0, 0, 255];
    let small = skin::ready(&p, 0, 2);
    assert_eq!((small.w, small.h, at(&small, 0, 0), at(&small, 1, 0)), (2, 1, RED, [0; 4]));
    // Turned 90, what was on top is on the left, and what was left is at the bottom.
    let side = skin::ready(&p, 90, 4);
    assert_eq!((side.w, side.h, at(&side, 0, 3), at(&side, 0, 0)), (2, 4, RED, [0; 4]));
    let over = skin::ready(&p, 180, 4);
    assert_eq!((over.w, over.h, at(&over, 3, 1), at(&over, 0, 0)), (4, 2, RED, [0; 4]));
    let right = skin::ready(&p, 270, 4);
    assert_eq!((right.w, right.h, at(&right, 1, 0), at(&right, 1, 3)), (2, 4, RED, [0; 4]));
    // A half-covered square keeps its colour and is half as strong.
    let mut edge = vec![0u8; 2 * 2 * 4];
    for i in [0, 1] { edge[i * 4..i * 4 + 4].copy_from_slice(&[200, 100, 50, 255]); }
    assert_eq!(skin::ready(&Shot::new(2, 2, edge), 0, 1).rgba, [200, 100, 50, 127]);
}

#[test]
fn a_skin_goes_around_the_screen_and_clicks_still_land_where_they_look() {
    let (mut rt, mock) = app();
    assert!(rt.find("skin").is_none());
    assert_eq!(offered(&mut rt, "pick-skin"), (["off", "galaxy-a56", "galaxy-s25"].map(str::to_owned).into(), Some("off".into())), "folding ones are not offered");
    let bare = screen(&rt);
    pick(&mut rt, "pick-skin", "galaxy-s25");
    assert_eq!((rt.state.dev.skin.as_ref().map(|s| s.name.as_str()), rt.state.dev.device.as_deref()), (Some("galaxy-s25"), Some("galaxy-s25")));
    let picture = rt.presented("skin").expect("the picture is drawn").0;
    let on = screen(&rt);
    assert!(on[0] > picture[0] && on[1] > picture[1] && on[0] + on[2] < picture[0] + picture[2], "the screen is inside it");
    assert!(on[3] <= bare[3] + 1.0 && on[3] > bare[3] * 0.9, "and about as big as before: {} then {}", bare[3], on[3]);
    let (x, y) = over(&rt, 270.0, 57.0); // on the camera, which is in the picture above the screen
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(1.0 / 60.0);
    let t = touches(&mock);
    assert!(t.len() == 2 && (t[0].1 - 270).abs() <= 1 && (t[0].2 - 57).abs() <= 1, "{t:?}");
    // Another device takes it off, as apksim does.
    pick(&mut rt, "pick-device", "tablet");
    assert!(rt.state.dev.skin.is_none() && rt.find("skin").is_none());
    pick(&mut rt, "pick-skin", "galaxy-s25");
    pick(&mut rt, "pick-skin", "off");
    assert!(rt.find("skin").is_none());
}

#[test]
fn a_skin_that_does_not_match_the_screen_on_show_is_not_drawn() {
    let (mut rt, _) = app();
    pick(&mut rt, "pick-skin", "galaxy-s25");
    assert!(rt.state.skin().is_some());
    // The display turned, and the new frame is not here yet.
    let s = rt.state.dev.skin.as_mut().unwrap();
    (s.turn, s.frame, s.screen) = (90, (1218, 588), [24, 24, 1170, 540]);
    assert!(rt.state.skin().is_none());
}

/// Counts what a skin costs: a process for the list, two for a picture.
struct Skins { inner: Mock, lists: AtomicUsize, pictures: AtomicUsize }
impl Backend for Skins {
    fn instances(&self) -> Vec<Instance> { self.inner.instances() }
    fn command(&self, p: u16, c: &str) -> Result<String, String> { self.inner.command(p, c) }
    fn screenshot(&self, i: &Instance) -> Result<Shot, String> { self.inner.screenshot(i) }
    fn launch(&self, a: &str) -> Result<String, String> { self.inner.launch(a) }
    fn skins(&self) -> Result<Vec<skin::SkinInfo>, String> { self.lists.fetch_add(1, Ordering::SeqCst); self.inner.skins() }
    fn skin_picture(&self, i: &skin::SkinInfo) -> Result<Shot, String> { self.pictures.fetch_add(1, Ordering::SeqCst); Err(format!("no picture of {}", i.name)) }
}

#[test]
fn the_skin_list_and_each_picture_are_read_once_even_when_they_fail() {
    let b = Arc::new(Skins { inner: Mock::new(), lists: 0.into(), pictures: 0.into() });
    let mut s = State { backend: b.clone(), sync: true, auto: false, ..State::default() };
    s.refresh_instances();
    s.send("skin galaxy-s25");
    for _ in 0..5 { s.refresh_view(); s.refresh_instances(); }
    s.select(7401);
    s.send("skin galaxy-s25");
    s.select(7400);
    assert_eq!((b.lists.load(Ordering::SeqCst), b.pictures.load(Ordering::SeqCst)), (1, 1));
    assert_eq!(s.log.iter().filter(|l| l.reply.is_err()).count(), 1, "said once");
    assert!(s.skin().is_none() && s.shot.is_some(), "the screen is shown without it");
}

#[test]
fn the_time_zone_is_the_apps_own_and_the_macs_is_one_click_away() {
    let mock = Arc::new(Mock::new());
    let mut s = State { backend: mock.clone(), sync: true, auto: false, zone: Some("Africa/Casablanca".into()), ..State::default() };
    s.refresh_instances();
    let mut rt = Runtime::new(s, view, (1160.0, 1500.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    assert_eq!(rt.state.dev.zone.as_deref(), Some("UTC"));
    pick(&mut rt, "pick-zone", "Asia/Kolkata");
    assert_eq!(rt.state.dev.zone.as_deref(), Some("Asia/Kolkata"));
    pick(&mut rt, "pick-zone", "Africa/Casablanca");
    assert_eq!(rt.state.dev.zone.as_deref(), Some("Africa/Casablanca"));
    mock.command(7400, "timezone Pacific/Auckland").unwrap();
    rt.state.refresh_view();
    tap(&mut rt, "tab-device");
    let (zones, now) = offered(&mut rt, "pick-zone");
    assert_eq!((zones[0].as_str(), now.as_deref()), ("Pacific/Auckland", Some("Pacific/Auckland")), "one that is not on offer is named");
    assert_eq!(zones[1], "Africa/Casablanca", "then the Mac's own");
    // On a Mac in one of the listed zones it is there once.
    rt.state.zone = Some("Asia/Tokyo".into());
    tap(&mut rt, "tab-device");
    let (zones, _) = offered(&mut rt, "pick-zone");
    assert!(!zones.contains(&"Africa/Casablanca".to_owned()) && zones.iter().filter(|z| *z == "Asia/Tokyo").count() == 1);
}

#[test]
fn a_memory_warning_says_which_was_sent_and_reading_never_sends_one() {
    let (mut rt, mock) = app();
    for _ in 0..3 { rt.state.refresh_view(); rt.state.refresh_instances(); }
    assert!(!mock.sent().iter().any(|c| c.starts_with("memory") || c == "appearance" || c == "animscale"));
    tap_low(&mut rt, "pick-memory");
    rt.resolve_popup(Some("critical")).unwrap();
    rt.frame(1.0 / 60.0);
    assert!(mock.sent().contains(&"memory critical".to_owned()));
    assert_eq!(rt.state.dev.memory, Some(Ok("critical".into())));
    assert!(rt.find("mem-ok").is_some());
    tap(&mut rt, "inst-7401");
    assert_eq!(rt.state.dev.memory, None);
}

#[test]
fn questions_go_out_together_and_a_refusal_among_them_spoils_only_itself() {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = server.local_addr().unwrap().port();
    std::thread::spawn(move || {
        let (mut s, _) = server.accept().unwrap();
        let mut r = BufReader::new(s.try_clone().unwrap());
        // Nothing is answered until all three are in: asked one by one, this would never end.
        let got: Vec<String> = (0..3).map(|_| { let mut l = String::new(); r.read_line(&mut l).unwrap(); l.trim().to_owned() }).collect();
        for l in got { writeln!(s, "{}", if l == "b" { "error: no b".to_owned() } else { format!("got {l}") }).unwrap(); }
        std::thread::sleep(Duration::from_secs(1));
    });
    assert_eq!(Live::at(scratch("ask")).ask(port, &["a", "b", "c"]), [Ok("got a".into()), Err("no b".into()), Ok("got c".into())]);
    let dead = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let none = Live::at(scratch("ask2")).ask(dead, &["a", "b"]);
    assert!(none.len() == 2 && none.iter().all(Result::is_err));
}

/// Skins, zones and memory warnings on a real instance: the skin's picture must fit the frames.
#[test]
#[ignore = "needs apksim installed and an APK in APKSIM_UI_REAL_APK"]
fn real_apksim_skins_time_zone_and_memory() {
    let apk = std::env::var("APKSIM_UI_REAL_APK").expect("set APKSIM_UI_REAL_APK");
    let live = Live::new();
    let before: Vec<u16> = live.instances().iter().map(|i| i.port).collect();
    live.launch(&apk).expect("apksim starts");
    let end = Instant::now() + Duration::from_secs(60);
    let inst = loop {
        if let Some(i) = live.instances().into_iter().find(|i| !before.contains(&i.port) && i.apk == apk.rsplit('/').next().unwrap()) { break i; }
        assert!(Instant::now() < end, "the launched instance never appeared");
        std::thread::sleep(Duration::from_millis(100));
    };
    let port = inst.port;
    let result = std::panic::catch_unwind(|| {
        live.command(port, "settle 8000").ok();
        let mut s = State { backend: Arc::new(Live::new()), auto: false, ..State::default() };
        s.instances = vec![inst.clone()];
        s.select(port);
        let clock = Instant::now();
        let follow = |s: &mut State, what: &str, done: &dyn Fn(&State) -> bool| {
            let t = Instant::now();
            s.auto = true;
            while !done(s) {
                assert!(t.elapsed() < Duration::from_secs(6), "never seen: {what}, {:?}, {:?}", s.dev, s.shot.as_ref().map(|s| (s.1, s.2)));
                s.tick(clock.elapsed().as_secs_f64());
                s.follow(clock.elapsed().as_secs_f64());
                s.drain();
                std::thread::sleep(Duration::from_millis(2));
            }
            println!("{what}: {:?}", t.elapsed());
        };
        follow(&mut s, "first settings, frame and skin list", &|s| s.stream.as_ref().is_some_and(|x| x.live) && !s.skins.is_empty());
        assert_eq!(s.dev.zone, s.zone, "a simulator starts in the Mac's zone");
        assert!(s.skins.iter().any(|k| k.kind == "phone") && s.skins.iter().any(|k| k.kind == "foldable"), "{:?}", s.skins);
        let t = Instant::now();
        for _ in 0..100 { assert!(live.ask(port, &["info", "network", "permission", "timezone", "skin"]).iter().all(Result::is_ok)); }
        println!("reading all settings takes {:?}", t.elapsed() / 100);

        // Every phone's picture has a hole just where apksim says the screen is.
        for info in s.skins.clone().iter().filter(|k| k.kind != "foldable") {
            s.send(format!("skin {}", info.name));
            follow(&mut s, &info.name, &|s| s.skin().is_some_and(|(k, _)| k.name == info.name));
            let k = s.dev.skin.clone().unwrap();
            let p = live.skin_picture(info).unwrap();
            // A display is whole dp, so the picture may be scaled a little to fit it (0.999 for the A56).
            let scale = f64::from(p.w) / f64::from(k.frame.0);
            assert!((scale - 1.0).abs() < 0.01 && (f64::from(p.h) / f64::from(k.frame.1) - scale).abs() < 0.002, "{:?} drawn as {:?}", (p.w, p.h), k.frame);
            let to = |v: u32| (f64::from(v) * scale).round() as u32;
            let alpha = |x: u32, y: u32| p.rgba[((to(y) * p.w + to(x)) * 4 + 3) as usize];
            let [x, y, w, h] = k.screen;
            assert_eq!([alpha(x + w / 2, y + h / 2), alpha(x + 2, y + h / 2), alpha(x + w - 3, y + h / 2), alpha(x + w / 2, y + h - 3)], [0; 4], "{}: clear over the screen", info.name);
            assert_eq!([alpha(x - 3, y + h / 2), alpha(x + w + 2, y + h / 2), alpha(x + w / 2, y - 3), alpha(x + w / 2, y + h + 2)], [255; 4], "{}: solid around it", info.name);
        }
        s.send("rotate");
        follow(&mut s, "turned", &|s| s.skin().is_some_and(|(k, _)| k.turn == 90));
        s.send("skin off");
        follow(&mut s, "skin off", &|s| s.dev.skin.is_none());

        s.send("timezone Asia/Kolkata");
        follow(&mut s, "zone", &|s| s.dev.zone.as_deref() == Some("Asia/Kolkata"));
        for level in ["moderate", "low", "critical"] {
            s.send(format!("memory {level}"));
            follow(&mut s, level, &|s| s.dev.memory == Some(Ok(level.into())));
        }
        assert!(live.command(port, "skin nonsense").is_err() && live.command(port, "timezone nonsense").is_err());
        for l in s.log.iter().filter(|l| l.reply.is_err()) { panic!("{} failed: {:?}", l.cmd, l.reply); }
    });
    live.command(port, "quit").ok();
    if let Err(e) = result { std::panic::resume_unwind(e); }
}

// ── the device list ────────────────────────────────────────────────────────

#[test]
fn the_presets_come_from_the_instance_without_the_folding_ones() {
    // Unedited answer from apksim 0.109.0.
    let raw = "phone 411x891 dp (822x1782 px); presets: phone, foldable, tablet, desktop, tv, watch, wear, watch-small, watch-large, auto, galaxy-s25, galaxy-s25-plus, galaxy-s25-ultra, galaxy-a56, pixel-10-pro-fold, galaxy-z-fold7, galaxy-z-flip7, galaxy-z-trifold";
    assert_eq!(parse_presets(raw), ["phone", "tablet", "desktop", "tv", "watch", "watch-small", "watch-large", "auto", "galaxy-s25", "galaxy-s25-plus", "galaxy-s25-ultra", "galaxy-a56"]);
    assert!(parse_presets("unknown command: device").is_empty());
    let d = parse_info("width=1080 height=2340 density=2.8125 rotation=0 round=true night=false fontScale=1.0 locales=en-US api=37 package=a activity=none behind=none kind=phone name=galaxy-s25").unwrap();
    assert_eq!((d.size, d.round), (Some((384, 832)), true));
}

#[test]
fn every_preset_is_on_offer_and_the_list_is_asked_for_once_per_simulator() {
    let (mut rt, mock) = app();
    for d in ["watch", "watch-small", "watch-large", "auto", "galaxy-s25-ultra", "galaxy-a56", "phone"] {
        pick(&mut rt, "pick-device", d);
        assert_eq!(rt.state.dev.device.as_deref(), Some(d));
    }
    let (all, _) = offered(&mut rt, "pick-device");
    assert!(["wear", "foldable", "galaxy-z-flip7"].iter().all(|d| !all.iter().any(|a| a == d)), "{all:?}");
    let asked = |m: &Mock| m.sent().iter().filter(|c| *c == "device").count();
    assert_eq!(asked(&mock), 1);
    tap(&mut rt, "inst-7401");
    tap(&mut rt, "inst-7400");
    assert_eq!(asked(&mock), 2, "one for each");
    // Set elsewhere by its other name, the watch is still the watch.
    mock.command(7400, "device wear").unwrap();
    rt.state.refresh_view();
    tap(&mut rt, "tab-device");
    assert_eq!(offered(&mut rt, "pick-device").1.as_deref(), Some("watch"));
}

#[test]
fn a_typed_size_is_checked_before_apksim_sees_it() {
    let ok = |typed: &str, sent: &str| assert_eq!(custom_size(typed), Ok(sent.to_owned()), "{typed}");
    ok("412x915", "412x915");
    ok(" 412 × 915 dp ", "412x915");
    ok("412X915@2.625", "412x915@2.625");
    ok("1080x2400px@420dpi", "1080x2400px@420dpi");
    ok("1080 x 2400 px @ 420", "1080x2400px@420dpi");
    ok("2048x1024", "2048x1024");
    let bad = |typed: &str, says: &str| { let e = custom_size(typed).unwrap_err(); assert!(e.contains(says), "{typed}: {e}"); };
    for t in ["", "phone", "412", "412x", "x915", "-1x5", "412x915@", "412x915@x", "412x915;quit", "412x915@NaN"] { bad(t, "like 412x915"); }
    bad("99999x99999", "4096 is the most"); // apksim takes it, and dies
    bad("4000x4000@3", "12000 px");
    bad("99999999999x5", "like 412x915");
    bad("100x900", "160 dp");
    bad("400x900px@420dpi", "160 dp"); // 152 dp
    bad("412x915@420", "0.75 to 4");
    bad("1080x2400px", "needs its dpi");
    bad("1080x2400px@50dpi", "120 to 640");
}

#[test]
fn typing_a_custom_size_and_enter_sets_it_and_a_bad_one_is_explained_and_not_sent() {
    let (mut rt, mock) = app();
    assert!(rt.find("size").is_none());
    pick(&mut rt, "pick-device", "custom");
    assert!(!mock.sent().contains(&"device custom".to_owned()), "that only opens the field");
    tap(&mut rt, "size");
    let type_in = |rt: &mut Runtime<State>, t: &str| {
        rt.key(KeyEvent { key: Key::Text(t.into()), mods: Mods::default() });
        rt.frame(0.02);
    };
    let enter = |rt: &mut Runtime<State>| { rt.key(KeyEvent { key: Key::Enter, mods: Mods::default() }); for _ in 0..3 { rt.frame(0.02); } };
    type_in(&mut rt, "99999x99999");
    enter(&mut rt);
    assert!(rt.find("size-error").is_some());
    assert!(!mock.sent().iter().any(|c| c.starts_with("device ") || c.starts_with("type")), "neither set nor typed into the app");
    type_in(&mut rt, "@1");
    assert!(rt.find("size-error").is_none(), "gone while it is being put right");
    rt.state.size = rune::TextEdit::new("400x800@3");
    tap(&mut rt, "size-set");
    assert_eq!(rt.state.dev.device.as_deref(), Some("400x800@3"));
    assert_eq!(offered(&mut rt, "pick-device").1.as_deref(), Some("400x800@3"));
    pick(&mut rt, "pick-device", "phone");
    assert!(rt.find("size").is_none(), "folded again with a preset");
}

/// Every device in the list on a real instance: it becomes what the menu says, frames of its size
/// arrive, and the largest custom display let through does not hurt it.
#[test]
#[ignore = "needs apksim installed and an APK in APKSIM_UI_REAL_APK"]
fn real_apksim_every_device() {
    let apk = std::env::var("APKSIM_UI_REAL_APK").expect("set APKSIM_UI_REAL_APK");
    let live = Live::new();
    let before: Vec<u16> = live.instances().iter().map(|i| i.port).collect();
    live.launch(&apk).expect("apksim starts");
    let end = Instant::now() + Duration::from_secs(60);
    let inst = loop {
        if let Some(i) = live.instances().into_iter().find(|i| !before.contains(&i.port) && i.apk == apk.rsplit('/').next().unwrap()) { break i; }
        assert!(Instant::now() < end, "the launched instance never appeared");
        std::thread::sleep(Duration::from_millis(100));
    };
    let port = inst.port;
    let result = std::panic::catch_unwind(|| {
        live.command(port, "settle 8000").ok();
        let mut s = State { backend: Arc::new(Live::new()), auto: false, ..State::default() };
        s.instances = vec![inst.clone()];
        s.select(port);
        let clock = Instant::now();
        let follow = |s: &mut State, what: &str, done: &dyn Fn(&State) -> bool| {
            let t = Instant::now();
            while !done(s) {
                assert!(t.elapsed() < Duration::from_secs(8), "never seen: {what}, {:?}, {:?}", s.dev, s.shot.as_ref().map(|s| (s.1, s.2)));
                s.tick(clock.elapsed().as_secs_f64());
                s.follow(clock.elapsed().as_secs_f64());
                s.drain();
                std::thread::sleep(Duration::from_millis(2));
            }
            println!("{what}: {:?}", t.elapsed());
        };
        s.auto = true;
        follow(&mut s, "the list", &|s| s.devices().len() > 4 && s.stream.as_ref().is_some_and(|x| x.live));
        let names: Vec<String> = s.devices().into_iter().map(str::to_owned).collect();
        println!("{names:?}");
        // Phone last: it is what the instance starts as.
        for n in names.iter().skip(1).chain(names.first()) {
            s.send(format!("device {n}"));
            follow(&mut s, n, &|s| {
                let (Some((_, w, h)), Some(size)) = (&s.shot, s.dev.size) else { return false };
                // The name is noted when the command is answered; the rest is read just after.
                s.dev.device.as_deref() == Some(n) && s.dev.round == n.starts_with("watch") && (*w > *h) == (size.0 > size.1) && s.stream.as_ref().is_some_and(|x| x.live)
            });
        }
        for (typed, px) in [("400x800@3", (1200, 2400)), ("2048 x 2048", (4096, 4096)), ("1080x2400px@420dpi", (1078, 2399))] {
            s.size = rune::TextEdit::new(typed);
            s.set_size();
            assert_eq!(s.size_error, None);
            follow(&mut s, typed, &|s| s.shot.as_ref().is_some_and(|x| (x.1, x.2) == px));
        }
        s.send("device phone");
        follow(&mut s, "phone again", &|s| s.shot.as_ref().is_some_and(|x| (x.1, x.2) == (822, 1782)));
        for l in s.log.iter().filter(|l| l.reply.is_err()) { panic!("{} failed: {:?}", l.cmd, l.reply); }
    });
    live.command(port, "quit").ok();
    if let Err(e) = result { std::panic::resume_unwind(e); }
}

// ── the frame stream ───────────────────────────────────────────────────────

use std::sync::Mutex;
use std::sync::atomic::AtomicUsize;
use crate::feed::Feed;
use crate::model::{Instance, Picture, Shot};
use rune::native_surface::{ByteFrame, ColorInfo, Format};

/// A mock whose instances stream: `frame` pushes one into whichever feed is open, as the reader
/// thread does, and `watch` blocks until it is stopped, as the socket read does.
pub(crate) struct Streams { pub inner: Mock, pub shots: AtomicUsize, pub opened: AtomicUsize, pub closed: AtomicUsize, open: Mutex<Option<(rune::NativeSurface, Arc<crate::feed::Link>)>> }

impl Streams {
    fn new() -> Arc<Self> { Arc::new(Streams { inner: Mock::new(), shots: 0.into(), opened: 0.into(), closed: 0.into(), open: Mutex::new(None) }) }
    fn frame(&self) {
        let open = self.open.lock().unwrap();
        let (s, _) = open.as_ref().expect("a feed is open");
        s.push_bytes(frame(54, 117), 2).unwrap();
    }
    fn trees(&self) -> Vec<String> { self.inner.sent().into_iter().filter(|c| c.starts_with("ui tree")).collect() }
}

fn frame(w: u32, h: u32) -> ByteFrame {
    ByteFrame { width: w, height: h, format: Format::Bgra, color: ColorInfo::default(), planes: [vec![0xff; (w * h * 4) as usize], vec![]] }
}

impl Backend for Streams {
    fn instances(&self) -> Vec<Instance> { self.inner.instances() }
    fn command(&self, p: u16, c: &str) -> Result<String, String> { self.inner.command(p, c) }
    fn screenshot(&self, i: &Instance) -> Result<Shot, String> { self.shots.fetch_add(1, Ordering::SeqCst); self.inner.screenshot(i) }
    fn launch(&self, a: &str) -> Result<String, String> { self.inner.launch(a) }
    fn watch(&self, _: &Instance, feed: &Feed) -> Result<(), String> {
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        if !feed.on_stop(move || drop(tx)) { return Ok(()); }
        self.opened.fetch_add(1, Ordering::SeqCst);
        let s = feed.surface();
        s.push_bytes(frame(54, 117), 1).unwrap();
        *self.open.lock().unwrap() = Some((s.clone(), feed.link.clone()));
        feed.screen(s, 54, 117);
        let _ = rx.recv();
        self.closed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// Drains until `done`, failing after five seconds.
pub(crate) fn until(s: &mut State, what: &str, done: impl Fn(&State) -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !done(s) {
        assert!(Instant::now() < end, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(2));
        s.drain();
    }
}

pub(crate) fn streaming() -> (State, Arc<Streams>) {
    let b = Streams::new();
    let mut s = State { backend: b.clone(), auto: false, ..State::default() };
    s.refresh_instances();
    until(&mut s, "a streamed screen and its tree", |s| s.shot.is_some() && s.tree.is_some() && s.inflight == 0);
    (s, b)
}

#[test]
fn a_streamed_screen_never_takes_a_screenshot() {
    let (mut s, b) = streaming();
    assert!(matches!(s.shot, Some((Picture::Live(_), 54, 117))));
    s.auto = true;
    for t in 1..=5 { s.tick(f64::from(t)); s.follow(f64::from(t)); }
    s.send("appearance dark");
    until(&mut s, "the command is answered", |s| s.dev.dark == Some(true) && s.inflight == 0);
    assert_eq!(b.shots.load(Ordering::SeqCst), 0);
    let mut rt = Runtime::new(s, view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    rt.frame(0.0);
    assert!(rt.find("screen").is_some(), "and the view shows the surface");
}

#[test]
fn the_tree_is_read_only_after_frames_come_and_only_what_changed() {
    let (mut s, b) = streaming();
    let before = b.trees().len();
    for t in 0..50 { assert_eq!(s.follow(10.0 + f64::from(t)), None, "a still screen has nothing due"); }
    assert_eq!(b.trees().len(), before);

    let link = b.open.lock().unwrap().as_ref().unwrap().1.clone();
    let feed = Feed { link, inbox: Default::default(), waker: None, frames: Default::default() };
    let reads = |s: &mut State, tab| {
        s.tab = tab;
        s.next_poll = f64::MAX;
        let from = b.trees().len();
        let t0 = 100.0 * (1 + from) as f64;
        for i in 0..120 { // two seconds of frames at 60 a second
            feed.mark();
            b.frame();
            s.follow(t0 + f64::from(i) / 60.0);
            until(s, "reads finish", |s| s.inflight == 0);
        }
        b.trees().len() - from
    };
    assert_eq!(reads(&mut s, Tab::Device), 2, "once a second with no tree on show");
    assert_eq!(reads(&mut s, Tab::Inspect), 8, "four times a second in the inspector");
    assert!(b.trees()[1..].iter().all(|c| c == "ui tree since=13"), "{:?}", b.trees());
}

#[test]
fn switching_or_hiding_closes_the_stream_and_showing_reopens_it() {
    let (mut s, b) = streaming();
    s.select(7401);
    until(&mut s, "the first is closed, the second open", |s| b.closed.load(Ordering::SeqCst) == 1 && s.stream.as_ref().is_some_and(|x| x.live));
    s.set_visible(false, false);
    until(&mut s, "hidden, none is open", |_| b.closed.load(Ordering::SeqCst) == 2);
    assert!(s.shot.is_some(), "the last frame stays up");
    s.auto = true;
    assert!(!s.tick(50.0), "and nothing is polled");
    assert_eq!(s.follow(50.0), None);
    s.set_visible(true, true);
    until(&mut s, "a third stream", |s| b.opened.load(Ordering::SeqCst) == 3 && s.stream.as_ref().is_some_and(|x| x.live));
    drop(s);
    let end = Instant::now() + Duration::from_secs(5);
    while b.closed.load(Ordering::SeqCst) < 3 && Instant::now() < end { std::thread::sleep(Duration::from_millis(2)); }
    assert_eq!(b.closed.load(Ordering::SeqCst), 3, "quitting ends the reader");
}

#[test]
fn a_lock_from_elsewhere_is_seen_without_a_frame_and_nothing_is_streamed_or_polled_behind_it() {
    let (mut s, b) = streaming();
    let port = s.selected.unwrap();
    b.command(port, "lock").unwrap();
    s.auto = true;
    s.tick(1.0);
    until(&mut s, "the lock", |s| s.dev.behind.is_some());
    // Hidden and shown again meanwhile: a locked instance has nothing to stream.
    s.set_visible(false, false);
    s.set_visible(true, true);
    for t in 2..12 { s.tick(f64::from(t)); s.follow(f64::from(t)); std::thread::sleep(Duration::from_millis(3)); s.drain(); }
    assert_eq!((b.opened.load(Ordering::SeqCst), b.shots.load(Ordering::SeqCst)), (1, 0));
    b.command(port, "unlock").unwrap();
    s.tick(20.0);
    until(&mut s, "frames again", |s| s.dev.behind.is_none() && s.stream.as_ref().is_some_and(|x| x.live));
}

#[test]
fn a_refused_stream_falls_back_to_screenshots_says_so_once_and_is_tried_again() {
    let slow = Arc::new(Slow { inner: Mock::new(), reads: 0.into() }); // no `watch` of its own: refused
    let mut s = State { backend: slow.clone(), ..State::default() };
    s.tick(0.0);
    until(&mut s, "a screenshot", |s| matches!(s.shot, Some((Picture::Still(_), ..))) && s.inflight == 0);
    let told = |s: &State| s.log.iter().filter(|l| l.cmd == "frames").count();
    assert_eq!(told(&s), 1);
    s.tick(1.0);
    assert!(s.stream.is_none(), "not hammered every second");
    until(&mut s, "that poll", |s| s.inflight == 0);
    s.tick(6.0);
    assert!(s.stream.is_some(), "but tried again after a while");
    until(&mut s, "refused again", |s| s.stream.is_none());
    assert_eq!(told(&s), 1, "without repeating itself");
}

/// The settings a real instance reports, after changes this window did not make.
#[test]
#[ignore = "needs apksim installed and an APK in APKSIM_UI_REAL_APK"]
fn real_apksim_settings_follow_changes_made_elsewhere() {
    let apk = std::env::var("APKSIM_UI_REAL_APK").expect("set APKSIM_UI_REAL_APK");
    let live = Live::new();
    let before: Vec<u16> = live.instances().iter().map(|i| i.port).collect();
    live.launch(&apk).expect("apksim starts");
    let end = Instant::now() + Duration::from_secs(60);
    let inst = loop {
        if let Some(i) = live.instances().into_iter().find(|i| !before.contains(&i.port) && i.apk == apk.rsplit('/').next().unwrap()) { break i; }
        assert!(Instant::now() < end, "the launched instance never appeared");
        std::thread::sleep(Duration::from_millis(100));
    };
    let port = inst.port;
    let result = std::panic::catch_unwind(|| {
        live.command(port, "settle 8000").ok();
        let mut s = State { backend: Arc::new(Live::new()), auto: false, ..State::default() };
        s.instances = vec![inst.clone()];
        s.select(port);
        until(&mut s, "settings and frames", |s| s.dev.dark.is_some() && s.stream.as_ref().is_some_and(|x| x.live));
        assert_eq!((s.dev.device.as_deref(), s.dev.font.as_deref()), (Some("phone"), Some("1.0")));
        // Only what the window's own poll does: no command of this State's.
        let clock = Instant::now();
        let follow = |s: &mut State, what: &str, done: &dyn Fn(&Dev) -> bool| {
            let t = Instant::now();
            s.auto = true;
            while !done(&s.dev) {
                assert!(t.elapsed() < Duration::from_secs(6), "never seen: {what}, {:?}", s.dev);
                s.tick(clock.elapsed().as_secs_f64());
                s.follow(clock.elapsed().as_secs_f64());
                s.drain();
                std::thread::sleep(Duration::from_millis(4));
            }
            println!("{what} seen after {:?}", t.elapsed());
        };
        let dark = s.dev.dark.unwrap();
        live.command(port, if dark { "appearance light" } else { "appearance dark" }).unwrap();
        follow(&mut s, "appearance", &|d| d.dark == Some(!dark));
        live.command(port, "locale ja-JP").unwrap();
        live.command(port, "fontscale 1.3").unwrap();
        follow(&mut s, "locale and font", &|d| d.locale.as_deref() == Some("ja-JP") && d.font.as_deref() == Some("1.3"));
        live.command(port, "device galaxy-s25").unwrap();
        follow(&mut s, "device", &|d| d.device.as_deref() == Some("galaxy-s25"));
        live.command(port, "lock").unwrap();
        follow(&mut s, "lock", &|d| d.behind.as_deref() == Some("lock"));
        live.command(port, "unlock").unwrap();
        follow(&mut s, "unlock", &|d| d.behind.is_none());
        assert!(live.command(port, "nonsense").is_err(), "an unknown command is a failure");
    });
    live.command(port, "quit").ok();
    if let Err(e) = result { std::panic::resume_unwind(e); }
}

/// Frames from a real instance through shared surfaces: they arrive at the instance's own rate with
/// no screenshot taken, every buffer goes back (or the feed would stall after four), and stopping is prompt.
#[test]
#[ignore = "needs apksim installed and an APK in APKSIM_UI_REAL_APK"]
fn real_apksim_streams_frames() {
    let apk = std::env::var("APKSIM_UI_REAL_APK").expect("set APKSIM_UI_REAL_APK");
    let live = Live::new();
    let before: Vec<u16> = live.instances().iter().map(|i| i.port).collect();
    live.launch(&apk).expect("apksim starts");
    let end = Instant::now() + Duration::from_secs(60);
    let inst = loop {
        if let Some(i) = live.instances().into_iter().find(|i| !before.contains(&i.port) && i.apk == apk.rsplit('/').next().unwrap()) { break i; }
        assert!(Instant::now() < end, "the launched instance never appeared");
        std::thread::sleep(Duration::from_millis(100));
    };
    let port = inst.port;
    let result = std::panic::catch_unwind(|| {
        live.command(port, "settle 8000").ok();
        let mut s = State { backend: Arc::new(Live::new()), auto: false, ..State::default() };
        s.instances = vec![inst.clone()];
        let t = Instant::now();
        s.select(port);
        until(&mut s, "a first frame", |s| s.stream.as_ref().is_some_and(|x| x.live));
        println!("first frame after {:?}", t.elapsed());
        let Some((Picture::Live(surface), w, h)) = s.shot.clone() else { panic!("not streamed") };
        assert!(w > 100 && h > 100);
        // Each push moves the surface's revision; scroll to make the app draw.
        let (mut rev, mut frames, t) = (surface.revision(), 0, Instant::now());
        for i in 0..20 {
            live.command(port, &format!("wheel {} {} {}", w / 2, h / 2, if i % 2 == 0 { -2 } else { 2 })).unwrap();
            let next = Instant::now() + Duration::from_millis(100);
            while Instant::now() < next {
                if surface.revision() != rev { rev = surface.revision(); frames += 1; }
                std::thread::sleep(Duration::from_micros(500));
            }
        }
        let rate = frames as f64 / t.elapsed().as_secs_f64();
        println!("{frames} frames, {rate:.0}/s at {w}x{h}");
        assert!(rate > 30.0, "only {rate:.0} frames a second");
        live.command(port, "device tablet").unwrap();
        until(&mut s, "a surface of the new size", |s| s.shot.as_ref().is_some_and(|x| (x.1, x.2) != (w, h)));
        assert!(s.log.iter().all(|l| l.reply.is_ok()), "no fallback");
        drop(s);
        // One watcher at a time: a second can attach only once the first has let go.
        let mut again = State { backend: Arc::new(Live::new()), auto: false, ..State::default() };
        again.instances = vec![inst.clone()];
        std::thread::sleep(Duration::from_millis(100));
        again.select(port);
        until(&mut again, "a second stream", |s| s.stream.as_ref().is_some_and(|x| x.live));
    });
    live.command(port, "quit").ok();
    if let Err(e) = result { std::panic::resume_unwind(e); }
}

/// A real instance of the APK in `APKSIM_UI_REAL_APK`, for the ignored tests; it quits when dropped. Runs
/// at the same time are told apart by their APK's file name, so give each its own copy.
pub(crate) struct Real { pub live: Arc<Live>, pub inst: Instance }

impl Real {
    pub fn launch() -> Real { Self::launch_with(&[]) }

    pub fn launch_with(more: &[&str]) -> Real {
        let apk = std::env::var("APKSIM_UI_REAL_APK").expect("set APKSIM_UI_REAL_APK");
        let live = Arc::new(Live::new());
        let before: Vec<u32> = live.instances().iter().map(|i| i.pid).collect();
        let args: Vec<String> = ["--control", "auto"].iter().chain(more).map(|a| a.to_string()).chain([apk.clone()]).collect();
        live.start(&args, Box::new(|f| eprintln!("apksim: {}", f.why))).expect("apksim starts");
        let end = Instant::now() + Duration::from_secs(60);
        loop {
            if let Some(inst) = live.instances().into_iter().find(|i| !before.contains(&i.pid) && i.apk == apk.rsplit('/').next().unwrap()) {
                live.command(inst.port, "settle 8000").ok();
                return Real { live, inst };
            }
            assert!(Instant::now() < end, "the launched instance never appeared");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// A window's state with only this instance in it, answered off the thread as in the app.
    pub fn state(&self) -> State {
        let mut s = State { backend: self.live.clone(), auto: false, ..State::default() };
        s.instances = vec![self.inst.clone()];
        s.select(self.inst.port);
        s
    }
}

impl Drop for Real { fn drop(&mut self) { self.live.command(self.inst.port, "quit").ok(); } }
