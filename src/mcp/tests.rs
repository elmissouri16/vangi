use std::io::BufReader;
use std::time::Duration;

use super::*;
use crate::manage::launch::Failure;
use crate::mock::{EMULATOR, Mock};
use crate::model::{Instance, Shot};

/// What an assistant hears.
#[derive(Clone, Default)]
struct Ear(Arc<Mutex<Vec<u8>>>);
impl Write for Ear {
    fn write(&mut self, b: &[u8]) -> std::io::Result<usize> { held(&self.0).extend_from_slice(b); Ok(b.len()) }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

/// All that comes back for these lines, once every one is done.
fn talk(b: Arc<dyn Backend>, lines: &[String]) -> Vec<Value> {
    let ear = Ear::default();
    run(b, &mut BufReader::new(lines.join("\n").as_bytes()), Box::new(ear.clone()));
    let said = String::from_utf8(held(&ear.0).clone()).unwrap();
    said.lines().map(|l| serde_json::from_str(l).expect("one message a line")).collect()
}

fn ask(id: u32, method: &str, params: Value) -> String { json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string() }
fn of(all: &[Value], id: u32) -> &Value { all.iter().find(|v| v["id"] == id).unwrap_or_else(|| panic!("no answer to {id} in {all:?}")) }

/// Calls of tools one after the other, and what each said; `Err` when it was marked as failed.
fn calls(b: &Arc<Mock>, calls: &[(&str, Value)]) -> Vec<Result<String, String>> {
    let desk = Desk::new(b.clone());
    calls.iter().map(|(name, args)| {
        let call = Call { stop: Arc::default(), say: &|_| {} };
        tools::named(name).unwrap_or_else(|| panic!("no tool {name}")).run(&desk, args.as_object().unwrap().clone(), &call).map(|a| a.text)
    }).collect()
}
fn one(b: &Arc<Mock>, name: &str, args: Value) -> Result<String, String> { calls(b, &[(name, args)]).remove(0) }

/// Only the first simulator runs.
fn single() -> Arc<Mock> { let m = Arc::new(Mock::new()); for p in [7401, 7402] { m.command(p, "quit").unwrap(); } m }

fn apk(name: &str) -> String {
    let dir = std::env::temp_dir().join(format!("vangi-mcp-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), "x").unwrap();
    dir.join(name).to_str().unwrap().to_owned()
}

#[test]
fn the_handshake_and_the_way_without_one() {
    let meta = json!({ VERSION: MODERN });
    let all = talk(Arc::new(Mock::new()), &[
        ask(1, "initialize", json!({ "protocolVersion": "2025-06-18", "capabilities": {} })),
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }).to_string(),
        ask(2, "initialize", json!({ "protocolVersion": "1999-01-01" })),
        ask(3, "ping", json!({})),
        ask(4, "server/discover", json!({ "_meta": meta })),
        ask(5, "tools/list", json!({ "_meta": meta })),
        ask(6, "tools/list", json!({ "_meta": { VERSION: "2030-01-01" } })),
        ask(7, "resources/list", json!({})),
        ask(8, "tools/call", json!({ "name": "delete_everything" })),
        ask(9, "tools/call", json!({ "name": "phones", "arguments": [] })),
        "not json".into(), "[]".into(), "{\"id\":1,\"result\":{}}".into(), String::new(),
    ]);
    assert_eq!(of(&all, 1)["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(of(&all, 1)["result"]["serverInfo"]["name"], "vangi");
    assert_eq!(of(&all, 2)["result"]["protocolVersion"], HANDSHAKE[0]);
    assert_eq!(of(&all, 3)["result"], json!({}));
    assert_eq!((&of(&all, 4)["result"]["supportedVersions"][0], &of(&all, 4)["result"]["resultType"]), (&json!(MODERN), &json!("complete")));
    let tools = of(&all, 5)["result"]["tools"].as_array().unwrap();
    assert!(tools.iter().all(|t| t["inputSchema"]["type"] == "object" && t["annotations"]["readOnlyHint"].is_boolean()));
    assert_eq!(tools.iter().find(|t| t["name"] == "quit_phone").unwrap()["annotations"]["destructiveHint"], true);
    assert_eq!([6, 7, 8, 9].map(|n| of(&all, n)["error"]["code"].as_i64().unwrap()), [-32022, -32601, -32602, -32602]);
    assert_eq!(all.iter().filter(|v| v["id"].is_null()).map(|v| v["error"]["code"].as_i64().unwrap()).collect::<Vec<_>>(), [-32700, -32600]);
    assert_eq!(all.len(), 11, "nothing is said to a notification, an answer or an empty line");
}

#[test]
fn a_call_is_answered_and_what_fails_says_so() {
    let all = talk(single(), &[
        ask(1, "tools/call", json!({ "name": "tap", "arguments": { "text": "Kyoto" } })),
        ask(2, "tools/call", json!({ "name": "tap", "arguments": { "text": "Atlantis" } })),
        ask(3, "tools/call", json!({ "name": "screenshot", "arguments": { "size": 200 } })),
        ask(4, "tools/call", json!({ "name": "tap", "arguments": { "txt": "Kyoto" } })),
    ]);
    assert_eq!(of(&all, 1)["result"]["isError"], false);
    assert!(of(&all, 2)["result"]["isError"] == true && of(&all, 2)["result"]["content"][0]["text"].as_str().unwrap().contains("Lisbon"));
    let c = &of(&all, 3)["result"]["content"];
    assert_eq!((&c[0]["type"], &c[0]["mimeType"], &c[1]["text"]), (&json!("image"), &json!("image/png"), &json!("92 x 200")));
    assert!(c[0]["data"].as_str().unwrap().starts_with("iVBORw0KGgo"));
    assert!(of(&all, 4)["result"]["content"][0]["text"].as_str().unwrap().contains("takes no \"txt\""));
}

#[test]
fn what_was_cancelled_is_not_answered() {
    let mock = single();
    let all = talk(mock, &[
        ask(1, "tools/call", json!({ "name": "screen", "arguments": { "wait_for": "Atlantis", "seconds": 60 } })),
        json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": 1 } }).to_string(),
        ask(2, "ping", json!({})),
    ]);
    assert_eq!(all.len(), 1);
}

#[test]
fn the_only_phone_needs_no_name_and_several_do() {
    let m = Arc::new(Mock::new());
    m.emulator(true);
    let r = calls(&m, &[("phones", json!({})), ("screen", json!({})), ("screen", json!({ "phone": "sim-7401" })), ("screen", json!({ "phone": "Pixel 9" })), ("screen", json!({ "phone": "tests" })), ("screen", json!({ "phone": "nope" }))]);
    let list = r[0].as_ref().unwrap();
    for l in ["sim-7400: ComposeApp-debug.apk in the simulator, as phone, running", "pixel_9: Pixel 9, Google’s emulator, running", "tests: Android 14 Emulator, Google’s emulator, off"] { assert!(list.contains(l), "{list}"); }
    assert!(r[1].as_ref().unwrap_err().contains("say which"));
    assert!(r[2].as_ref().unwrap().contains("\"Kyoto\""));
    assert_eq!(r[3].as_ref().unwrap(), "In front: dev.apksim.composeapp\ne1 \"Trips\"\ne2 \"Add\" tap");
    assert!(r[4].as_ref().unwrap_err().contains("start_phone") && r[5].as_ref().unwrap_err().contains("There is no phone"));
}

#[test]
fn fingers_go_where_the_thing_or_the_picture_says() {
    let m = single();
    let r = calls(&m, &[("tap", json!({ "x": 5, "y": 5 })), ("tap", json!({ "ref": "c90" })), ("screenshot", json!({ "size": 585 })), ("tap", json!({ "x": 100, "y": 50, "times": 2 })), ("tap", json!({ "text": "Lisbon", "hold": true })),
        ("swipe", json!({ "direction": "up" })), ("swipe", json!({ "x": 10, "y": 20, "to_x": 30, "to_y": 40 })), ("swipe", json!({ "direction": "up", "to_x": 1, "to_y": 1 }))]);
    assert!(r[0].as_ref().unwrap_err().contains("take one first"));
    assert!(r[1..7].iter().all(Result::is_ok) && r[7].is_err(), "{r:?}");
    assert!(r[5].as_ref().unwrap().contains("The screen is now") || r[5].as_ref().unwrap().contains('~') || r[5].as_ref().unwrap().contains("Nothing changed"));
    let sent: Vec<String> = m.sent().into_iter().filter(|c| ["tap", "touch", "drag"].iter().any(|v| c.starts_with(v))).collect();
    assert_eq!(sent, ["tap 450 1090", "tap 200 100", "tap 200 100", "touch down 270 475", "touch up 270 475", "drag 270 780 270 390 300", "drag 20 40 60 80 300"]);
}

#[test]
fn an_app_that_never_stands_still_is_not_waited_for_long() {
    let m = single();
    m.moves();
    let begun = std::time::Instant::now();
    assert!(one(&m, "tap", json!({ "text": "Kyoto" })).unwrap().starts_with("Tapped. In front: MainActivity"));
    assert!((500..2000).contains(&begun.elapsed().as_millis()), "{:?}", begun.elapsed());
    // While its words change they are waited for, but not for ever.
    let (b, begun) = (m.clone(), std::time::Instant::now());
    let scrolls = std::thread::spawn(move || for _ in 0..30 { b.command(7400, "drag 270 780 270 770 10").ok(); std::thread::sleep(Duration::from_millis(40)); });
    tools::rest(&*m, 7400, Duration::from_millis(800), Duration::from_millis(500)).unwrap();
    assert!(begun.elapsed() >= Duration::from_millis(800));
    scrolls.join().unwrap();
}

#[test]
fn a_swipe_on_a_small_thing_starts_on_it() {
    let m = single();
    // The button is 100 high, and a swipe goes over a third of the screen.
    let r = calls(&m, &[("swipe", json!({ "ref": "c90", "direction": "up" })), ("swipe", json!({ "ref": "c14", "direction": "up" })), ("swipe", json!({ "ref": "c99", "direction": "up" }))]);
    assert!(r[0].is_ok() && r[1].is_ok() && r[2].is_err(), "{r:?}");
    let sent: Vec<String> = m.sent().into_iter().filter(|c| c.starts_with("drag")).collect();
    let at = |n: usize| -> Vec<i32> { sent[n].split(' ').skip(1).take(4).map(|v| v.parse().unwrap()).collect() };
    let (small, list) = (at(0), at(1));
    assert!((410..=490).contains(&small[0]) && (1050..=1130).contains(&small[1]) && small[1] - small[3] == 390, "{sent:?}");
    assert_eq!(list[1] - list[3], 390, "{sent:?}");
}

#[test]
fn in_an_emulator_too() {
    let m = Arc::new(Mock::new());
    for p in [7400, 7401, 7402] { m.command(p, "quit").unwrap(); }
    m.emulator(true);
    let r = calls(&m, &[("tap", json!({ "text": "add" })), ("type_text", json!({ "text": "héllo\nyou", "replace": true, "enter": true })), ("press", json!({ "key": "recents" })), ("press", json!({ "key": "lock" })),
        ("change_setting", json!({ "setting": "battery", "value": 15 })), ("change_setting", json!({ "setting": "appearance", "value": "dark" })), ("open_link", json!({ "url": "app://x" })), ("open_link", json!({ "url": "nobody://x" })),
        ("phone_info", json!({})), ("open_app", json!({ "path": apk("a.apk"), "phone": "pixel_9", "device": "tablet" }))]);
    assert_eq!(r.iter().map(Result::is_ok).collect::<Vec<_>>(), [true, true, true, false, true, true, true, false, true, false], "{r:?}");
    let sent: Vec<String> = m.sent().into_iter().filter(|c| !c.contains("uiautomator") && c != "quit").collect();
    assert_eq!(sent, ["touch down 450 1090", "touch up 450 1090", "select-all", "key DEL", "type héllo", "key ENTER", "type you", "key ENTER", "recents", "battery 15", "shell cmd uimode night yes",
        "shell am start -W -a android.intent.action.VIEW -d 'app://x'", "shell am start -W -a android.intent.action.VIEW -d 'nobody://x'"]);
    assert!(r[8].as_ref().unwrap().contains("battery: 15 %") && r[8].as_ref().unwrap().contains("app in front: dev.apksim.composeapp"));
}

#[test]
fn a_question_for_a_permission_is_told_until_it_is_answered() {
    let m = single();
    m.ask(7400, &["CAMERA"]);
    let r = calls(&m, &[("tap", json!({ "text": "Kyoto" })), ("screen", json!({})), ("change_setting", json!({ "setting": "permission", "value": "deny" })), ("screen", json!({}))]);
    let told: Vec<bool> = r.iter().map(|a| a.as_ref().unwrap().contains("waits: CAMERA. Answer with change_setting")).collect();
    assert_eq!(told, [true, true, false, false], "{r:?}");
}

#[test]
fn typing_and_settings_in_a_simulator() {
    let m = single();
    let r = calls(&m, &[("type_text", json!({ "text": "héllo", "into": "Trips", "replace": true })), ("press", json!({ "key": "back", "times": 2 })), ("change_setting", json!({ "setting": "language", "value": "fr" })),
        ("change_setting", json!({ "setting": "time_zone", "value": "Nowhere" })), ("change_setting", json!({ "setting": "charging", "value": true })), ("phone_info", json!({}))]);
    assert_eq!(r.iter().map(Result::is_ok).collect::<Vec<_>>(), [true, true, true, false, false, true], "{r:?}");
    assert!(!r[0].as_ref().unwrap().contains("héllo"), "what was typed is not repeated");
    let sent: Vec<String> = m.sent().into_iter().filter(|c| ["tap", "key", "type", "back", "locale"].iter().any(|v| c.starts_with(v)) && c != "timezone").collect();
    assert_eq!(sent, ["tap 102 108", "key A 1 ctrl", "key DEL", "type64 aMOpbGxv", "back", "back", "locale fr"]);
    assert!(r[5].as_ref().unwrap().contains("language: fr"));
}

#[test]
fn whoever_has_control_keeps_it() {
    let m = single();
    m.others(7400, true);
    let r = calls(&m, &[("tap", json!({ "text": "Kyoto" })), ("quit_phone", json!({ "phone": "sim-7400" })), ("phone_info", json!({}))]);
    assert_eq!(r[0].as_ref().unwrap_err(), phones::TAKEN);
    assert_eq!(r[1].as_ref().unwrap_err(), phones::TAKEN);
    assert!(r[2].as_ref().unwrap().contains(phones::TAKEN));
    assert!(!m.sent().iter().any(|c| c.starts_with("claim") && c != "claim status"), "it is never taken away");
}

#[test]
fn an_app_opens_in_a_simulator() {
    let m = Arc::new(Mock::new());
    m.comes();
    let a = apk("shop.apk");
    let r = calls(&m, &[("open_app", json!({ "path": a, "device": "tablet", "appearance": "dark", "language": "fr_FR", "permissions": "grant", "fresh": true })), ("open_app", json!({ "path": a, "phone": "sim-7403" })),
        ("open_app", json!({ "path": "shop.apk" })), ("open_app", json!({ "path": a, "device": "x y" }))]);
    assert!(r[0].as_ref().unwrap().starts_with("sim-7403 is open. In front: MainActivity\n"), "{r:?}");
    assert!(r[1].as_ref().unwrap().starts_with("sim-7404 is open."));
    assert!(r[2].is_err() && r[3].is_err());
    let starts: Vec<String> = m.sent().into_iter().filter(|c| c.starts_with("apksim ")).collect();
    assert_eq!(starts, [format!("apksim --control auto --device tablet --appearance dark --locale fr-FR --permissions grant --fresh --adb auto {a}"), format!("apksim --control auto --adb auto {a}")]);
    let left = m.instances();
    assert!(left.iter().any(|i| i.port == 7404) && !left.iter().any(|i| i.port == 7403), "the new one is in the place of the old one");
}

#[test]
fn an_app_that_falls_is_tried_once_more_or_says_why() {
    let m = Arc::new(Mock::new());
    m.comes();
    let r = calls(&m, &[("open_app", json!({ "path": apk("fix-me.apk") })), ("open_app", json!({ "path": apk("crash.apk") }))]);
    assert!(r[0].as_ref().unwrap().contains("runs without libfoo.so"), "{r:?}");
    let why = r[1].as_ref().unwrap_err();
    assert!(why.contains("no key") && why.contains("pixel_9"), "{why}");
    assert_eq!(m.sent().iter().filter(|c| c.starts_with("apksim ")).count(), 3);
}

#[test]
fn an_app_opens_in_an_emulator_that_is_running() {
    let m = Arc::new(Mock::new());
    m.emulator(true);
    let r = calls(&m, &[("open_app", json!({ "path": apk("b.apk"), "phone": "pixel_9" })), ("open_app", json!({ "path": apk("other-key.apk"), "phone": "pixel_9" })), ("open_app", json!({ "path": apk("other-key.apk"), "phone": "pixel_9", "replace_installed": true })),
        ("start_phone", json!({ "phone": "tests" })), ("start_phone", json!({ "phone": "pixel_9" })), ("quit_phone", json!({ "phone": "pixel_9" }))]);
    assert!(r[0].as_ref().unwrap().starts_with("It is open on pixel_9. In front: dev.apksim.composeapp"), "{r:?}");
    assert!(r[1].as_ref().unwrap_err().contains("Ask the user"));
    assert!(r[2].is_ok() && m.sent().iter().any(|c| c.starts_with("open ") && c.ends_with("com.example.player")));
    assert!(r[3].as_ref().unwrap_err().contains("did not start") || r[3].as_ref().unwrap_err().contains("experimental"));
    assert!(r[4].as_ref().unwrap().contains("running already") && r[5].is_ok());
    assert!(!m.instances().iter().any(|i| i.port == EMULATOR));
}

#[test]
fn without_apksim_it_is_loaded_first() {
    let m = Arc::new(Mock::without());
    let desk = Desk::new(m.clone());
    let run = |name: &str, args: Value| tools::named(name).unwrap().run(&desk, args.as_object().unwrap().clone(), &Call { stop: Arc::default(), say: &|_| {} }).map(|a| a.text);
    assert!(run("open_app", json!({ "path": apk("c.apk") })).unwrap_err().contains("being downloaded"));
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !run("phones", json!({})).unwrap().contains("done") { assert!(std::time::Instant::now() < end); std::thread::sleep(Duration::from_millis(10)); }
    assert!(m.sent().contains(&"get apksim".to_owned()) && !m.wants());
}

#[test]
fn nobody_agrees_to_a_licence_for_the_user() {
    let m = Arc::new(Mock::new());
    let r = calls(&m, &[("android_versions", json!({ "available": true })), ("get_android", json!({ "version": "android-35/default/arm64-v8a" })), ("get_android", json!({ "version": "android-34/google_apis_playstore/arm64-v8a" })), ("get_android", json!({ "version": "android-99" }))]);
    let list = r[0].as_ref().unwrap();
    assert!(list.contains("used by pixel_9") && list.contains("android-34/google_apis_playstore/arm64-v8a: Android 14 (Google Play), 1.5 GB"), "{list}");
    assert!(r[1].as_ref().unwrap_err().contains("only the user can do that"));
    assert!(r[2].as_ref().unwrap().contains("being downloaded") && r[3].is_err());
    std::thread::sleep(Duration::from_millis(100));
    let sent = m.sent();
    assert!(!sent.iter().any(|c| c.starts_with("agree")) && !sent.iter().any(|c| c == "get android-35/default/arm64-v8a"));
}

#[test]
fn a_device_is_made() {
    let m = Arc::new(Mock::new());
    let r = calls(&m, &[("make_phone", json!({ "name": "Small one", "model": "small phone", "version": "Android 14" })), ("make_phone", json!({ "name": "X", "model": "iPhone" })), ("make_phone", json!({ "name": "X", "version": "Android 5" }))]);
    assert!(r[0].as_ref().unwrap().starts_with("Small_one is made"), "{r:?}");
    assert!(r[1].is_err() && r[2].as_ref().unwrap_err().contains("get_android"));
    assert!(m.sent().contains(&"make Small_one android-34/aosp_atd/arm64-v8a".to_owned()));
}

#[test]
fn the_log_is_read_to_its_end() {
    let m = single();
    m.emulator(true);
    let r = calls(&m, &[("logs", json!({ "phone": "sim-7400", "level": "error", "lines": 3 })), ("logs", json!({ "phone": "pixel_9", "find": "skipped" })), ("logs", json!({ "phone": "sim-7400", "find": "zebra" })), ("logs", json!({ "lines": 0 }))]);
    let l = r[0].as_ref().unwrap();
    assert!(l.lines().count() == 3 && l.lines().all(|l| l.starts_with("E AndroidRuntime: ")) && l.ends_with("(Handler.java:1095)"), "{l}");
    assert_eq!(r[1].as_ref().unwrap(), "Log of dev.apksim.composeapp:\nI Choreographer: Skipped 41 frames!  The application may be doing too much work on its main thread.");
    assert_eq!(r[2].as_deref(), Ok("Nothing."));
    assert!(r[3].is_err());
}

#[test]
fn waiting_for_a_text_ends_with_it() {
    let m = single();
    let r = calls(&m, &[("screen", json!({ "wait_for": "kyoto" })), ("screen", json!({ "wait_for": "kyoto", "gone": true, "seconds": 1 })), ("screen", json!({ "find": "add-trip" }))]);
    assert!(r[0].is_ok() && r[1].as_ref().unwrap_err().contains("still there"));
    assert_eq!(r[2].as_ref().unwrap(), "In front: MainActivity\nc90 #add-trip tap");
}

#[test]
fn setting_it_up_is_one_line() {
    assert_eq!([&b""[..], b"f", b"fo", b"foo", b"foob", "héllo".as_bytes()].map(base64), ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg==", "aMOpbGxv"]);
    let c = for_claude().unwrap();
    assert!(c.starts_with("claude mcp add --scope user vangi -- '/") && c.ends_with("' mcp"));
    assert!(settled(std::path::Path::new("/Volumes/Vangi/Vangi.app/Contents/MacOS/vangi")).is_none() && settled(std::path::Path::new("/Applications/Vangi.app/Contents/MacOS/vangi")).is_some());
    let v: Value = serde_json::from_str(&for_others().unwrap()).unwrap();
    assert_eq!(v["mcpServers"]["vangi"]["args"], json!(["mcp"]));
}

#[test]
fn what_is_cancelled_before_its_turn_is_not_done() {
    let mock = single();
    let cancel = |id: u32| json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } }).to_string();
    let all = talk(mock.clone(), &[
        ask(1, "tools/call", json!({ "name": "screen", "arguments": { "wait_for": "Atlantis", "seconds": 1 } })),
        ask(2, "tools/call", json!({ "name": "press", "arguments": { "key": "back" } })),
        cancel(2),
    ]);
    assert_eq!(all.iter().map(|v| v["id"].as_i64().unwrap()).collect::<Vec<_>>(), [1]);
    assert!(!mock.sent().contains(&"back".to_owned()), "it waited for the first one, and was called off meanwhile");
}

/// Simulators that take a moment to come up, and one to let go of their data after they have left the list.
struct Slowly { inner: Arc<Mock>, up: Mutex<Vec<(std::time::Instant, Instance)>>, lets_go: Mutex<Option<std::time::Instant>>, early: AtomicBool }
impl Slowly { fn new() -> Arc<Slowly> { Arc::new(Slowly { inner: single(), up: Mutex::default(), lets_go: Mutex::default(), early: AtomicBool::new(false) }) } }
impl Backend for Slowly {
    fn instances(&self) -> Vec<Instance> { let mut all = self.inner.instances(); all.extend(held(&self.up).iter().filter(|u| u.0 <= std::time::Instant::now()).map(|u| u.1.clone())); all }
    fn command(&self, port: u16, cmd: &str) -> Result<String, String> {
        if cmd == "quit" { *held(&self.lets_go) = Some(std::time::Instant::now() + Duration::from_millis(400)); }
        self.inner.command(port, cmd)
    }
    fn screenshot(&self, i: &Instance) -> Result<Shot, String> { self.inner.screenshot(i) }
    fn launch(&self, apk: &str) -> Result<String, String> { self.inner.launch(apk) }
    fn running(&self, _: &Instance) -> bool { held(&self.lets_go).is_none_or(|t| std::time::Instant::now() < t) }
    fn start(&self, args: &[String], _: Box<dyn FnOnce(Failure) + Send>) -> Result<String, String> {
        if held(&self.lets_go).is_some_and(|t| std::time::Instant::now() < t) { self.early.store(true, Ordering::Relaxed); }
        let mut up = held(&self.up);
        let n = up.len() as u16;
        let device = args.iter().position(|a| a == "--device").map_or("phone", |i| &args[i + 1]).to_owned();
        let apk = args.last().unwrap().rsplit('/').next().unwrap().to_owned();
        up.push((std::time::Instant::now() + Duration::from_millis(300), Instance { pid: 60_000 + u32::from(n), port: 7500 + n, apk, device, owner: String::new(), dir: "/nonexistent".into(), emulated: false }));
        Ok(String::new())
    }
}

#[test]
fn one_app_opened_twice_at_once_is_two_phones() {
    let b = Slowly::new();
    let a = apk("twice.apk");
    let all = talk(b.clone(), &["phone", "tablet", "tv"].iter().zip(1..).map(|(d, id)| ask(id, "tools/call", json!({ "name": "open_app", "arguments": { "path": a, "device": d } }))).collect::<Vec<_>>());
    for (id, device) in [(1, "phone"), (2, "tablet"), (3, "tv")] {
        let said = of(&all, id)["result"]["content"][0]["text"].as_str().unwrap();
        let port: u16 = said.strip_prefix("sim-").and_then(|s| s.split(' ').next()).unwrap_or_else(|| panic!("{said}")).parse().unwrap();
        assert_eq!(held(&b.up).iter().find(|u| u.1.port == port).unwrap().1.device, device, "each hears of its own");
    }
}

#[test]
fn the_next_build_waits_until_the_last_one_lets_go_of_its_data() {
    let b = Slowly::new();
    let all = talk(b.clone(), &[ask(1, "tools/call", json!({ "name": "open_app", "arguments": { "path": apk("next.apk"), "phone": "sim-7400" } }))]);
    assert_eq!(of(&all, 1)["result"]["isError"], false, "{all:?}");
    assert!(!b.early.load(Ordering::Relaxed), "it would be given another place for its data, and find nothing there");
}

/// An emulator on its side. Which way up its picture is it says only with one, and fingers go by the last. One move of a finger fails.
struct Turned { inner: Mock, known: AtomicBool, slips: AtomicBool, fingers: Mutex<Vec<(String, bool)>> }
impl Backend for Turned {
    fn instances(&self) -> Vec<Instance> { self.inner.instances().into_iter().filter(|i| i.emulated).collect() }
    fn command(&self, port: u16, cmd: &str) -> Result<String, String> {
        if cmd.starts_with("touch") { held(&self.fingers).push((cmd.split(' ').nth(1).unwrap().into(), self.known.load(Ordering::Relaxed))); }
        if cmd.starts_with("touch move") && self.slips.swap(false, Ordering::Relaxed) { return Err("the emulator did not answer".into()); }
        self.inner.command(port, cmd)
    }
    fn screenshot(&self, i: &Instance) -> Result<Shot, String> { self.known.store(true, Ordering::Relaxed); self.inner.screenshot(i) }
    fn launch(&self, _: &str) -> Result<String, String> { Err("not here".into()) }
    fn shell(&self, port: u16, line: &str) -> Result<String, String> { self.inner.shell(port, line) }
    fn virtuals(&self) -> Vec<crate::emulator::virt::Virtual> { self.inner.virtuals() }
}
fn turned(slips: bool) -> Arc<Turned> {
    let inner = Mock::new();
    inner.emulator(true);
    inner.command(EMULATOR, "rotate left").unwrap();
    Arc::new(Turned { inner, known: AtomicBool::new(false), slips: AtomicBool::new(slips), fingers: Mutex::default() })
}

#[test]
fn a_finger_on_a_turned_emulator_knows_which_way_up_it_is() {
    let b = turned(false);
    let all = talk(b.clone(), &[ask(1, "tools/call", json!({ "name": "tap", "arguments": { "text": "Add" } }))]);
    assert_eq!(of(&all, 1)["result"]["isError"], false, "{all:?}");
    assert_eq!(*held(&b.fingers), [("down".to_owned(), true), ("up".to_owned(), true)]);
}

#[test]
fn a_swipe_that_breaks_off_leaves_no_finger_on_the_screen() {
    let b = turned(true);
    let all = talk(b.clone(), &[ask(1, "tools/call", json!({ "name": "swipe", "arguments": { "direction": "up" } }))]);
    assert_eq!(of(&all, 1)["result"]["isError"], true);
    assert_eq!(held(&b.fingers).iter().map(|f| f.0.as_str()).collect::<Vec<_>>(), ["down", "move", "up"]);
}

/// With a real apksim: `VANGI_REAL_APK=... APKSIM_BIN_PATH=... APKSIM_HOME=... cargo test -- --ignored real_mcp`
#[test]
#[ignore = "starts a real simulator"]
fn real_mcp_opens_taps_and_closes() {
    let desk = Desk::new(Arc::new(Fleet::quiet()));
    let run = |name: &str, args: Value| {
        let at = std::time::Instant::now();
        let r = tools::named(name).unwrap().run(&desk, args.as_object().unwrap().clone(), &Call { stop: Arc::default(), say: &|s| println!("… {s}") });
        println!("── {name} {args}, {} ms\n{}", at.elapsed().as_millis(), r.as_ref().map_or_else(|e| format!("FAILED {e}"), |a| a.text.clone()));
        r.map(|a| a.text)
    };
    let before = desk.b.instances().len();
    let open = run("open_app", json!({ "path": std::env::var("VANGI_REAL_APK").unwrap(), "fresh": true })).unwrap();
    let id = open.split(' ').next().unwrap().to_owned();
    let on = |more: Value| { let mut a = json!({ "phone": id }); a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); a };
    assert!(open.contains("FAB clicks: 0"), "{open}");
    assert!(run("tap", on(json!({ "text": "Add" }))).or_else(|_| run("screen", on(json!({})))).is_ok());
    assert!(run("type_text", on(json!({ "text": "Kyōto", "into": "Search places" }))).unwrap().contains("Kyōto"));
    assert!(run("type_text", on(json!({ "text": "Lisbon", "into": "Kyōto", "replace": true }))).unwrap().contains("\"Lisbon"));
    run("press", on(json!({ "key": "back" }))).unwrap();
    run("swipe", on(json!({ "direction": "up" }))).unwrap();
    assert!(run("change_setting", on(json!({ "setting": "rotation", "value": "landscape" }))).is_ok());
    assert!(run("change_setting", on(json!({ "setting": "appearance", "value": "dark" }))).is_ok());
    assert!(run("phone_info", on(json!({}))).unwrap().contains("dark"));
    assert!(run("open_link", on(json!({ "url": "nobody://here" }))).is_err());
    assert!(run("press", on(json!({ "key": "home" }))).unwrap().contains("home screen"));
    run("press", on(json!({ "key": "app" }))).unwrap();
    run("screenshot", on(json!({}))).unwrap();
    assert!(run("logs", on(json!({ "lines": 5 }))).is_ok());
    let again = run("open_app", json!({ "path": std::env::var("VANGI_REAL_APK").unwrap(), "phone": id })).unwrap();
    let id = again.split(' ').next().unwrap();
    run("quit_phone", json!({ "phone": id })).unwrap();
    assert_eq!(desk.b.instances().len(), before);
}
