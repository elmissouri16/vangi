use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::grpc::{Conn, Fail};
use super::input::{self, Act, Stroke, Typed};
use super::wire::{In, Out};
use super::*;
use crate::feed::Link;
use crate::model::Msg;

// ── a stand-in for the emulator's service ──────────────────────────────────

fn frame(kind: u8, flags: u8, stream: u32, body: &[u8]) -> Vec<u8> {
    let mut out = (body.len() as u32).to_be_bytes()[1..].to_vec();
    out.extend([kind, flags]);
    out.extend(stream.to_be_bytes());
    out.extend(body);
    out
}

fn message(m: &[u8]) -> Vec<u8> { let mut b = vec![0]; b.extend((m.len() as u32).to_be_bytes()); b.extend(m); b }

fn trailers(stream: u32, status: &str) -> Vec<u8> {
    let mut b = vec![0x40, 11];
    b.extend(b"grpc-status");
    b.push(status.len() as u8);
    b.extend(status.as_bytes());
    frame(1, 5, stream, &b)
}

/// Takes one connection and answers each call with what `answer` makes of its number, path and request.
fn serve(answer: impl Fn(u32, &str, &[u8]) -> Vec<u8> + Send + 'static) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || for s in l.incoming() {
        let mut s = s.unwrap();
        let mut hello = [0; 24];
        if s.read_exact(&mut hello).is_err() { continue; }
        assert_eq!(&hello, b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n");
        s.write_all(&frame(4, 0, 0, &[])).unwrap();
        let mut path = String::new();
        loop {
            let mut h = [0; 9];
            if s.read_exact(&mut h).is_err() { break; }
            let mut body = vec![0; u32::from_be_bytes([0, h[0], h[1], h[2]]) as usize];
            s.read_exact(&mut body).unwrap();
            let stream = u32::from_be_bytes([h[5], h[6], h[7], h[8]]);
            match h[3] {
                1 => { let t = String::from_utf8_lossy(&body).into_owned(); assert!(t.contains("Bearer secret")); path = t.split("EmulatorController/").nth(1).unwrap().split(['\u{0}', '\u{10}']).next().unwrap().to_owned(); }
                0 => { let out = answer(stream, &path, &body[5..]); if out.is_empty() || s.write_all(&out).is_err() { break; } }
                _ => {}
            }
        }
    });
    port
}

fn conn(port: u16) -> Conn { Conn::open(port, "secret", Duration::from_secs(2)).unwrap() }

#[test]
fn calls_follow_each_other_on_one_connection() {
    let port = serve(|n, path, req| {
        assert_eq!(path, "echo");
        // In pieces, with a ping and an answer to nothing between them.
        let m = message(req);
        [frame(1, 4, n, &[0x88]), frame(0, 0, n, &m[..3]), frame(6, 0, 0, &[7; 8]), frame(0, 0, 98, b"stray"), frame(0, 0, n, &m[3..]), trailers(n, "0")].concat()
    });
    let mut c = conn(port);
    for i in 0..300u32 { assert_eq!(c.call("echo", &i.to_be_bytes()), Ok(i.to_be_bytes().to_vec())); }
}

/// As strict as the real one: no frame over 16 KB, and none that there is no room for. More room comes only when all is used up.
#[test]
fn a_long_request_goes_in_frames_as_there_is_room() {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let server = std::thread::spawn(move || {
        let mut s = l.accept().unwrap().0;
        s.read_exact(&mut [0; 24]).unwrap();
        s.write_all(&frame(4, 0, 0, &[0, 3, 0, 0, 0, 100, 0, 4, 0, 1, 0x86, 0xa0])).unwrap(); // 100 calls at once, 100,000 bytes for each
        let (mut all, mut mine, mut got) = (65_535i64, 100_000i64, vec![]);
        loop {
            let mut h = [0; 9];
            if s.read_exact(&mut h).is_err() { return; }
            let mut body = vec![0; u32::from_be_bytes([0, h[0], h[1], h[2]]) as usize];
            s.read_exact(&mut body).unwrap();
            let stream = u32::from_be_bytes([h[5], h[6], h[7], h[8]]);
            if h[3] == 1 { (mine, got) = (100_000, vec![]); }
            if h[3] != 0 { continue; }
            (all, mine) = (all - body.len() as i64, mine - body.len() as i64);
            // As it does: the connection is of no use any more.
            if body.len() > 16_384 || all < 0 || mine < 0 { return; }
            got.extend(body);
            if h[4] & 1 != 0 { s.write_all(&[frame(0, 0, stream, &message(&(got.len() as u32).to_be_bytes())), trailers(stream, "0")].concat()).unwrap(); continue; }
            if all == 0 { all = 70_000; s.write_all(&frame(8, 0, 0, &70_000u32.to_be_bytes())).unwrap(); }
            if mine == 0 { mine = 30_000; s.write_all(&frame(8, 0, stream, &30_000u32.to_be_bytes())).unwrap(); }
        }
    });
    let mut c = conn(port);
    for len in [200_000usize, 10, 16_384, 70_000, 250_000] { assert_eq!(c.call("setClipboard", &vec![7; len]), Ok((len as u32 + 5).to_be_bytes().to_vec()), "{len}"); }
    drop(c);
    server.join().unwrap();
}

#[test]
fn a_stream_says_when_a_newer_message_is_there() {
    let port = serve(|n, _, _| [message(b"one"), message(b"two"), message(b"three")].iter().map(|m| frame(0, 0, n, m)).chain([trailers(n, "0")]).flatten().collect());
    let mut c = conn(port);
    c.start("s", &[]).unwrap();
    assert_eq!(c.next().unwrap().unwrap(), b"one");
    let end = Instant::now() + Duration::from_secs(2);
    let mut last = vec![];
    while last != b"three" && Instant::now() < end { if c.ready().unwrap() { last = c.next().unwrap().unwrap(); } else { last = c.next().unwrap().unwrap(); } }
    assert_eq!((last.as_slice(), c.next()), (&b"three"[..], Ok(None)));
    assert!(c.idle());
}

#[test]
fn failures_are_told_apart() {
    let mut c = conn(serve(|n, _, _| trailers(n, "3")));
    assert_eq!(c.call("x", &[]), Err(Fail::Status(3, String::new())));
    assert!(c.idle(), "it can go on after a refusal");
    assert!(matches!(conn(serve(|_, _, _| vec![])).call("x", &[]), Err(Fail::Gone(_))));
    let mut c = Conn::open(serve(|_, _, _| { std::thread::sleep(Duration::from_secs(1)); vec![] }), "secret", Duration::from_millis(80)).unwrap();
    assert_eq!(c.call("x", &[]), Err(Fail::TimedOut));
    let nobody = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert!(matches!(Conn::open(nobody, "", Duration::from_secs(1)).map(drop), Err(Fail::Gone(_))));
}

// ── input ──────────────────────────────────────────────────────────────────

#[test]
fn commands_become_fingers_and_keys() {
    let of = |c: &str| input::parse(c).unwrap().unwrap();
    assert_eq!(of("touch down 5 6"), Act::Fingers(vec![(0, (5, 6))], true));
    assert_eq!(of("touch move 5 6 1 7 8"), Act::Fingers(vec![(0, (5, 6)), (1, (7, 8))], true));
    assert_eq!(of("touch second-up 7 8"), Act::Fingers(vec![(1, (7, 8))], false));
    assert_eq!(of("touch cancel 5 6"), Act::Fingers(vec![(1, (5, 6)), (0, (5, 6))], false));
    assert_eq!(of("wheel 5 6 -1.25"), Act::Wheel((5, 6), -1.25));
    assert_eq!(of("type a b "), Act::Type(vec![Typed::Text("a b ".into())]));
    assert_eq!((of("key DEL"), of("back"), of("recents")), (Act::Key("Backspace"), Act::Key("GoBack"), Act::Key("AppSwitch")));
    let text = |t: &str| Typed::Text(t.into());
    assert_eq!((of("type 日本"), of("paste a\nb")), (Act::Paste("日本".into()), Act::Paste("a\nb".into())));
    let k = |alt, shift, key| Stroke { alt, shift, key };
    assert_eq!(of("type Müñe È…"), Act::Type(vec![text("M"), Typed::Keys('ü', vec![k(true, false, 'y')]), Typed::Keys('ñ', vec![k(true, false, 'n')]), text("e "),
        Typed::Keys('È', vec![k(true, false, '`'), k(false, true, 'e')]), Typed::Keys('…', vec![k(true, true, '.')])]));
    assert!(input::parse("touch down x").unwrap().is_err() && input::parse("key F13").unwrap().is_err());
    assert_eq!(input::parse("appearance dark"), None);
    // Every key the UI sends has a name there.
    use rune::Key::*;
    for k in [Text("a b".into()), Text(" ".into()), Enter, Backspace, Delete, Left, Right, Up, Down, Home, End, PageUp, PageDown, Tab, Escape] {
        for c in crate::model::key_commands(&k.clone().into()) { assert!(matches!(input::parse(&c), Some(Ok(_))), "{k:?}: {c}"); }
    }
    assert_eq!((of("key MOVE_END"), of("key PAGE_UP")), (Act::Other("MOVE_END"), Act::Other("PAGE_UP")));
    let lifted = input::touches(&[(0, (5, 0))], false);
    let t = In::bytes(&lifted, 1);
    assert_eq!((In::int(t, 1), In::int(t, 4), In::int(t, 7)), (5, 0, 1));
}

/// A service with a phone's display that notes the fingers it is sent.
fn phone(seen: Arc<Mutex<Vec<(u64, u64, bool)>>>) -> u16 {
    serve(move |n, path, req| {
        let entry = |k: &str, v: &str| Out::default().text(1, k).text(2, v);
        let body = match path {
            "getStatus" => Out::default().int(3, 1).message(5, Out::default().message(1, entry("hw.lcd.width", "1080")).message(1, entry("hw.lcd.height", "2340")).message(1, entry("hw.lcd.density", "440")))
                .message(7, entry("androidVersion", "14.0 (U) - API 34")).0,
            "sendTouch" => { let t = In::bytes(req, 1); seen.lock().unwrap().push((In::int(t, 3), In::int(t, 2), In::int(t, 4) > 0)); vec![] }
            _ => vec![],
        };
        [frame(0, 0, n, &message(&body)), trailers(n, "0")].concat()
    })
}

/// Not at a port that a real one could have: what goes through adb must reach nobody.
fn announced(name: &str, more: &str) -> (Emulators, PathBuf) {
    let dir = std::env::temp_dir().join(format!("vangi-emus-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(format!("pid_{}.ini", std::process::id())), format!("port.serial=6554\nport.adb=6555\navd.name=Pixel 9\navd.dir=/avd/p.avd\n{more}")).unwrap();
    // One that has gone without taking its file along.
    std::fs::write(dir.join("pid_99999999.ini"), "port.serial=5556\n").unwrap();
    (Emulators::at(Some(dir.clone())), dir)
}

#[test]
fn a_running_emulator_is_found_and_looked_at() {
    let (e, dir) = announced("found", &format!("grpc.port={}\ngrpc.token=secret\n", phone(Default::default())));
    let all = e.instances();
    assert_eq!(all.iter().map(|i| (i.port, i.apk.as_str(), i.emulated, i.dir.to_str().unwrap())).collect::<Vec<_>>(), [(6554, "Pixel 9", true, "/avd/p.avd")]);
    assert_eq!(all[0].device, "Android 14", "without having been selected");
    let dev = e.look(6554).unwrap();
    assert_eq!((dev.device.as_deref(), dev.size, dev.booting), (Some("Android 14"), Some((392, 850)), false));
    assert_eq!((e.trouble(6554), e.has(5556)), (None, false));
    assert!(e.command(6554, "appearance dark").is_err());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(e.instances().is_empty() && !e.has(6554));
}

#[test]
fn accents_are_keys_only_where_android_takes_them() {
    for (android, want) in [("14.0 (U) - API 34", vec!["sendKey"; 5]), ("16.0 (Baklava) - API 36.1", vec!["setClipboard Zürich", "sendKey", "sendKey", "sendKey"])] {
        let calls = Arc::new(Mutex::new(vec![]));
        let seen = calls.clone();
        let port = serve(move |n, path, req| {
            let entry = |k: &str, v: &str| Out::default().text(1, k).text(2, v);
            match path { "setClipboard" => seen.lock().unwrap().push(format!("{path} {}", String::from_utf8_lossy(In::bytes(req, 1)))), "sendKey" => seen.lock().unwrap().push(path.into()), _ => {} }
            let body = if path == "getStatus" { Out::default().int(3, 1).message(5, Out::default().message(1, entry("hw.lcd.width", "1080")).message(1, entry("hw.lcd.height", "2340"))).message(7, entry("androidVersion", android)).0 } else { vec![] };
            [frame(0, 0, n, &message(&body)), trailers(n, "0")].concat()
        });
        let (e, dir) = announced(&format!("accents-{}", &android[..2]), &format!("grpc.port={port}\ngrpc.token=secret\n"));
        e.instances();
        e.command(6554, "type Zürich").unwrap();
        assert_eq!(*calls.lock().unwrap(), want, "{android}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

#[test]
fn a_port_is_the_newest_emulators() {
    let (e, dir) = announced("port", &format!("grpc.port={}\ngrpc.token=secret\n", phone(Default::default())));
    // Crashed long ago, and its number is another program's by now: here, of the one that runs the tests.
    let old = dir.join(format!("pid_{}.ini", std::os::unix::process::parent_id()));
    std::fs::write(&old, "port.serial=6554\navd.name=Old\navd.dir=/avd/old.avd\ngrpc.port=1\ngrpc.token=old\n").unwrap();
    std::fs::File::options().write(true).open(&old).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(3600)).unwrap();
    for _ in 0..2 { assert_eq!(e.instances().iter().map(|i| (i.apk.as_str(), i.device.as_str())).collect::<Vec<_>>(), [("Pixel 9", "Android 14")]); }
    let first = e.get(6554).unwrap();
    e.instances();
    assert!(Arc::ptr_eq(&first, &e.get(6554).unwrap()), "its connection is kept");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn one_that_did_not_answer_while_it_started_is_asked_again() {
    // Its Android is not up at the first question.
    let asked = std::sync::atomic::AtomicU32::new(0);
    let port = serve(move |n, path, _| {
        let entry = |k: &str, v: &str| Out::default().text(1, k).text(2, v);
        let up = path != "getStatus" || asked.fetch_add(1, Ordering::Relaxed) > 0;
        let body = Out::default().int(3, up.into()).message(5, Out::default().message(1, entry("hw.lcd.width", "1080")).message(1, entry("hw.lcd.height", "2340"))).message(7, entry("androidVersion", "14.0 (U) - API 34")).0;
        [frame(0, 0, n, &message(&body)), trailers(n, "0")].concat()
    });
    let (e, dir) = announced("silent", &format!("grpc.port={port}\ngrpc.token=secret\n"));
    assert_eq!(e.instances()[0].device, STARTING);
    *held(&e.get(6554).unwrap().trouble) = Some(Trouble::Silent);
    let end = Instant::now() + Duration::from_secs(3);
    while e.instances()[0].device == STARTING && Instant::now() < end { std::thread::sleep(Duration::from_millis(10)); }
    assert_eq!((e.instances()[0].device.as_str(), e.trouble(6554)), ("Android 14", None));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn while_one_is_told_to_draw_the_others_do_not_wait() {
    let (e, a) = (Emulators::at(None), Path::new("/avd/a.avd"));
    e.wake(a.into());
    e.draw(a, || { assert!(e.asleep.try_lock().is_ok()); false });
    let mut told = 0;
    for _ in 0..2 { e.draw(a, || { told += 1; true }); }
    assert_eq!(told, 1, "again after it failed, and then no more");
}

/// What an emulator says is not taken on trust.
#[test]
fn a_picture_larger_than_any_display_is_none() {
    let port = serve(|n, _, _| {
        let m = Out::default().message(1, Out::default().int(3, 1 << 31).int(4, 1 << 31)).0;
        [frame(0, 0, n, &message(&m)), trailers(n, "0")].concat()
    });
    assert!(matches!(screen::shot(&mut conn(port), &AtomicU8::new(0)), Err(Fail::Status(9, _))));
}

#[test]
fn one_whose_owner_keeps_it_says_so() {
    let (e, dir) = announced("kept", "grpc.port=8554\n");
    assert_eq!(e.instances()[0].device, "Android Emulator");
    assert!(e.command(6554, "back").is_err());
    assert!(matches!(e.trouble(6554), Some(Trouble::Locked(why)) if why.contains("Another program")));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_wheel_is_a_finger_that_lifts_when_it_rests() {
    let seen = Arc::new(Mutex::new(vec![]));
    let (e, dir) = announced("wheel", &format!("grpc.port={}\ngrpc.token=secret\n", phone(seen.clone())));
    e.instances();
    for _ in 0..3 { e.command(6554, "wheel 500 1000 -0.5").unwrap(); }
    // Down, out of the slop of 24.75 px, and three times 64 px.
    assert_eq!(*seen.lock().unwrap(), [(2, 1000, true), (2, 975, true), (2, 911, true), (2, 847, true), (2, 783, true)]);
    let end = Instant::now() + Duration::from_secs(3);
    while seen.lock().unwrap().last().unwrap().2 && Instant::now() < end { std::thread::sleep(Duration::from_millis(10)); }
    assert_eq!(seen.lock().unwrap().last(), Some(&(2, 783, false)));
    // A real finger does not come down beside it.
    seen.lock().unwrap().clear();
    e.command(6554, "wheel 500 1000 0.5").unwrap();
    e.command(6554, "touch down 1 2").unwrap();
    assert_eq!(seen.lock().unwrap()[3..], [(2, 1089, false), (0, 2, true)]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_wheels_finger_is_lifted_later_if_that_was_not_heard() {
    let (seen, deaf) = (Arc::new(Mutex::new(vec![])), Arc::new(AtomicBool::new(false)));
    let (notes, off) = (seen.clone(), deaf.clone());
    let port = serve(move |n, path, req| {
        let entry = |k: &str, v: &str| Out::default().text(1, k).text(2, v);
        let body = if path == "getStatus" { Out::default().message(5, Out::default().message(1, entry("hw.lcd.width", "1080")).message(1, entry("hw.lcd.height", "2340")).message(1, entry("hw.lcd.density", "440"))).0 } else {
            if off.load(Ordering::Relaxed) { return vec![]; } // it hangs up
            let t = In::bytes(req, 1);
            if path == "sendTouch" { notes.lock().unwrap().push((In::int(t, 3), In::int(t, 2), In::int(t, 4) > 0)); }
            vec![]
        };
        [frame(0, 0, n, &message(&body)), trailers(n, "0")].concat()
    });
    let (e, dir) = announced("deaf", &format!("grpc.port={port}\ngrpc.token=secret\n"));
    e.instances();
    e.command(6554, "wheel 500 1000 -0.5").unwrap();
    deaf.store(true, Ordering::Relaxed);
    std::thread::sleep(STILL * 3);
    deaf.store(false, Ordering::Relaxed);
    assert_eq!(seen.lock().unwrap().last(), Some(&(2, 911, true)), "it is down still");
    // Before a real finger comes down, and before the wheel goes on somewhere else.
    e.command(6554, "touch down 1 2").unwrap();
    assert_eq!(seen.lock().unwrap()[3..], [(2, 911, false), (0, 2, true)]);
    e.command(6554, "wheel 500 1000 -0.5").unwrap();
    deaf.store(true, Ordering::Relaxed);
    std::thread::sleep(STILL * 3);
    deaf.store(false, Ordering::Relaxed);
    seen.lock().unwrap().clear();
    e.command(6554, "wheel 500 500 -0.5").unwrap();
    assert_eq!(seen.lock().unwrap()[..2], [(2, 911, false), (2, 500, true)]);
    // One whose coming down was not heard may be down as well.
    e.command(6554, "touch down 1 2").unwrap();
    deaf.store(true, Ordering::Relaxed);
    assert!(e.command(6554, "wheel 500 700 -0.5").is_err());
    std::thread::sleep(STILL * 3);
    deaf.store(false, Ordering::Relaxed);
    seen.lock().unwrap().clear();
    e.command(6554, "touch down 1 2").unwrap();
    assert_eq!(*seen.lock().unwrap(), [(2, 700, false), (0, 2, true)]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A service that keeps what it is set to, and notes keys and fingers. An app in it copies `selected` on Control and C.
#[derive(Default)]
struct Kept { set: std::collections::HashMap<String, Vec<u8>>, turn: i64, selected: String, seen: Vec<String>, control: bool }

fn whole(k: Arc<Mutex<Kept>>) -> u16 {
    serve(move |n, path, req| {
        let mut k = k.lock().unwrap();
        let entry = |k: &str, v: &str| Out::default().text(1, k).text(2, v);
        let body = match path {
            "getStatus" => Out::default().int(3, 1).message(5, Out::default().message(1, entry("hw.lcd.width", "1080")).message(1, entry("hw.lcd.height", "2340")).message(1, entry("hw.lcd.density", "440")))
                .message(7, entry("androidVersion", "14.0 (U) - API 34")).0,
            "getScreenshot" => {
                let (w, h) = if k.turn % 2 == 1 { (2, 1) } else { (1, 2) };
                Out::default().message(1, Out::default().message(2, Out::default().int(1, k.turn)).int(3, w).int(4, h)).bytes(4, &[0; 8]).0
            }
            "sendTouch" => { let t = In::bytes(req, 1); k.seen.push(format!("{} {}", In::int(t, 1), In::int(t, 2))); vec![] }
            "sendKey" => {
                let (kind, key) = (In::int(req, 2), String::from_utf8_lossy(In::bytes(req, 4)).into_owned());
                if key == "Control" { k.control = kind == 0; }
                else if k.control && key == "c" && !k.selected.is_empty() { let m = Out::default().text(1, &k.selected).0; k.set.insert("Clipboard".into(), m); }
                k.seen.push(format!("{key} {kind}"));
                vec![]
            }
            _ => match (path.strip_prefix("set"), path.strip_prefix("get")) {
                (Some(what), _) => { k.set.insert(what.into(), req.to_vec()); vec![] }
                (_, Some(what)) => k.set.get(what).cloned().unwrap_or_default(),
                _ => vec![],
            },
        };
        [frame(0, 0, n, &message(&body)), trailers(n, "0")].concat()
    })
}

#[test]
fn a_finger_finds_its_place_on_a_turned_screen() {
    // The corner at the top left of the picture, and the one across from it.
    for (turn, first, last) in [(0, (0, 0), (9, 19)), (1, (9, 0), (0, 19)), (2, (9, 19), (0, 0)), (3, (0, 19), (9, 0))] {
        let far = if turn % 2 == 1 { (19, 9) } else { (9, 19) };
        assert_eq!((input::upright((0, 0), turn, (10, 20)), input::upright(far, turn, (10, 20))), (first, last), "{turn}");
    }
    let k = Arc::new(Mutex::new(Kept { turn: 1, ..Default::default() }));
    let (e, dir) = announced("turned", &format!("grpc.port={}\ngrpc.token=secret\n", whole(k.clone())));
    e.instances();
    e.screenshot(6554).unwrap();
    let dev = e.look(6554).unwrap();
    assert_eq!((dev.turn, dev.size), (Some(1), Some((850, 392))));
    e.command(6554, "touch down 300 100").unwrap();
    // The wheel goes along what is up and down in the picture: across the display.
    e.command(6554, "wheel 300 500 -1").unwrap();
    assert_eq!(k.lock().unwrap().seen, ["979 300", "579 300", "604 300", "732 300"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// As an assistant uses it: it reads where things are, and never needs a picture.
#[test]
fn a_finger_finds_its_place_without_a_picture_too() {
    let k = Arc::new(Mutex::new(Kept { turn: 1, ..Default::default() }));
    let (e, dir) = announced("unseen", &format!("grpc.port={}\ngrpc.token=secret\n", whole(k.clone())));
    e.instances();
    for c in ["touch down 300 100", "touch up 300 100"] { e.command(6554, c).unwrap(); }
    k.lock().unwrap().turn = 0;
    e.command(6554, "touch down 300 100").unwrap();
    assert_eq!(k.lock().unwrap().seen, ["979 300", "979 300", "300 100"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn it_is_set_and_says_what_it_is_set_to() {
    let k = Arc::new(Mutex::new(Kept::default()));
    k.lock().unwrap().set.insert("Battery".into(), Out::default().int(1, 1).int(4, 80).int(6, 1).0);
    let (e, dir) = announced("set", &format!("grpc.port={}\ngrpc.token=secret\n", whole(k.clone())));
    e.instances();
    assert_eq!(e.look(6554).unwrap().battery, Some(device::Battery { level: 80, charging: true }));
    for c in ["battery 15", "battery charging off", "location 48.8584, -2.2945", "rotate right"] { assert_eq!(e.command(6554, c).as_deref(), Ok("ok"), "{c}"); }
    let dev = e.look(6554).unwrap();
    assert_eq!((dev.battery, dev.place), (Some(device::Battery { level: 15, charging: false }), Some((48.8584, -2.2945))));
    let model = k.lock().unwrap().set["PhysicalModel"].clone();
    assert_eq!((In::int(&model, 1), &In::bytes(In::bytes(&model, 3), 1)[8..]), (1, &(-90f32).to_le_bytes()[..]));
    for bad in ["battery 101", "battery x", "location 91, 0", "location 1", "rotate over"] { assert!(e.command(6554, bad).is_err(), "{bad}"); }
    assert_eq!((device::place(" 48.8584°, 2.2945° "), device::place("1 2 3"), device::place("a, b")), (Some((48.8584, 2.2945)), None, None));
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn clipboards_go_both_ways_and_only_when_asked() {
    let k = Arc::new(Mutex::new(Kept::default()));
    let (e, dir) = announced("clip", &format!("grpc.port={}\ngrpc.token=secret\n", whole(k.clone())));
    e.instances();
    e.command(6554, "paste zwei\nZeilen für 日本").unwrap();
    assert_eq!(e.command(6554, "clipboard").as_deref(), Ok("zwei\nZeilen für 日本"));
    assert_eq!(k.lock().unwrap().seen, ["Control 0", "v 2", "Control 1"]);
    // Nothing is selected: nothing is copied, and what was there is still there.
    assert_eq!(e.command(6554, "copy").as_deref(), Ok(""));
    assert_eq!(e.command(6554, "clipboard").as_deref(), Ok("zwei\nZeilen für 日本"));
    k.lock().unwrap().selected = "a".into();
    for _ in 0..2 { assert_eq!(e.command(6554, "copy").as_deref(), Ok("a"), "the same again as well"); }
    std::fs::remove_dir_all(&dir).unwrap();
}

// ── in the window ──────────────────────────────────────────────────────────

fn window() -> (rune::Runtime<crate::model::State>, Arc<crate::mock::Mock>) {
    let mock = Arc::new(crate::mock::Mock::new());
    let mut s = crate::model::State { backend: mock.clone(), sync: true, auto: false, ..Default::default() };
    s.refresh_instances();
    view::look(&mut s);
    let mut rt = rune::Runtime::new(s, crate::view::view, (1160.0, 720.0), rune::Env { system_dark: true, scale: 1.0 });
    crate::beside::tests::settle(&mut rt);
    (rt, mock)
}

fn click(rt: &mut rune::Runtime<crate::model::State>, key: &str) {
    crate::tests::tap(rt, key);
    rt.update(|s, _| { s.drain(); });
    crate::beside::tests::settle(rt);
}

#[test]
fn a_device_is_started_from_the_sidebar() {
    let (mut rt, mock) = window();
    click(&mut rt, "virtual-pixel_9");
    rt.update(|s, _| s.refresh_instances());
    crate::beside::tests::settle(&mut rt);
    let port = crate::mock::EMULATOR;
    assert_eq!((rt.state.selected, rt.state.stage.as_slice()), (Some(port), &[7400, port][..]), "it came on the stage by itself");
    assert!(rt.find("booting").is_some() && rt.find("virtual-pixel_9").is_none() && rt.find("virtual-tests").is_some());
    mock.emulator(true);
    rt.update(|s, _| s.refresh_instances());
    crate::beside::tests::settle(&mut rt);
    assert!(rt.find("booting").is_none());
    // One that cannot start says why in its place, and can be tried again.
    click(&mut rt, "virtual-tests");
    assert!(rt.find("virtual-error-tests").is_some() && rt.find("virtual-tests").is_some());
}

#[test]
fn an_emulator_has_a_screen_and_keys_and_none_of_apksims_controls() {
    let (mut rt, mock) = window();
    mock.emulator(true);
    rt.update(|s, _| { s.pick_mode = true; s.tab = crate::model::Tab::Inspect; s.refresh_instances(); s.select(crate::mock::EMULATOR); });
    crate::beside::tests::settle(&mut rt);
    let n = mock.sent().len();
    assert!(!rt.state.pick_mode);
    for gone in ["nav-restart", "nav-resume", "nav-pick", "tab-inspect", "tab-device", "pane-inspect"] { assert!(rt.find(gone).is_none(), "{gone}"); }
    for there in ["nav-back", "nav-recents", "nav-rotate", "tab-debug", "pane-emulator"] { assert!(rt.find(there).is_some(), "{there}"); }
    click(&mut rt, "nav-recents");
    rt.update(|s, _| { s.refresh_view(); s.press((10.0, 10.0), (270.0, 585.0)); s.release((10.0, 10.0), (10.0, 10.0), (270.0, 585.0)); });
    // Nothing is asked of it that only an apksim can answer.
    assert_eq!(mock.sent()[n..], ["recents", "touch down 20 20", "touch up 20 20"]);
    click(&mut rt, "tab-log");
    assert!(rt.find("pane-log").is_some());
    // Back on an apksim, everything is there again.
    rt.update(|s, _| { s.tab = crate::model::Tab::Inspect; s.select(7400); });
    crate::beside::tests::settle(&mut rt);
    assert!(rt.find("pane-inspect").is_some() && rt.find("nav-pick").is_some());
}

/// The window with the emulator in it and selected.
fn selected() -> (rune::Runtime<crate::model::State>, Arc<crate::mock::Mock>) {
    let (mut rt, mock) = window();
    mock.emulator(true);
    rt.update(|s, _| { s.refresh_instances(); s.select(crate::mock::EMULATOR); });
    crate::beside::tests::settle(&mut rt);
    (rt, mock)
}

#[test]
fn a_place_is_found_by_its_name_or_on_the_map() {
    let (mut rt, mock) = selected();
    let n = mock.sent().len();
    let texts = |rt: &rune::Runtime<crate::model::State>| -> Vec<String> { rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect() };
    let write = |rt: &mut rune::Runtime<crate::model::State>, words: &str| { rt.update(|s, _| { s.virtuals.map.typed = rune::TextEdit::new(words); super::map::typed(s); }); crate::beside::tests::settle(rt); };
    click(&mut rt, "map-toggle");
    write(&mut rt, "par");
    assert!(texts(&rt).contains(&"Paraguay".to_owned()) && rt.find("guess-2").is_some() && rt.find("guess-3").is_none());
    write(&mut rt, "zz");
    assert!(rt.find("guess-0").is_none() && rt.find("place-error").is_some());
    // Coordinates are not looked up.
    write(&mut rt, "1.5, 2.5");
    assert!(rt.find("guess-0").is_none() && rt.find("place-error").is_none());
    write(&mut rt, "paris, t");
    click(&mut rt, "guess-0");
    assert_eq!(rt.state.dev.place, Some((33.660067, -95.555396)));
    assert!(texts(&rt).contains(&"Paris, TX".to_owned()) && rt.find("guess-0").is_none() && rt.state.virtuals.map.typed.text.is_empty(), "the menu says what it is called");
    // A click on the map has no name.
    rt.update(|s, _| super::map::clicked(s, (10.123_456_789, 20.0)));
    crate::beside::tests::settle(&mut rt);
    assert!(texts(&rt).contains(&"Custom".to_owned()) && texts(&rt).contains(&"10.1235, 20.0000".to_owned()));
    assert_eq!(mock.sent()[n..], ["location 33.660067, -95.555396", "location 10.123457, 20"]);
    click(&mut rt, "map-toggle");
    assert!(rt.find("map").is_none() && rt.find("place-typed").is_none());
    // Not for a simulator of apksim's.
    rt.update(|s, _| s.select(7400));
    crate::beside::tests::settle(&mut rt);
    rt.update(|s, _| super::map::clicked(s, (1.0, 1.0)));
    assert_eq!(mock.sent().iter().filter(|c| c.starts_with("location")).count(), 2);
}

#[test]
fn its_settings_are_shown_and_changed_in_the_panel() {
    let (mut rt, mock) = selected();
    let n = mock.sent().len();
    click(&mut rt, "turn-right");
    assert_eq!((rt.state.dev.turn, rt.state.dev.size), (Some(3), Some((585, 270))));
    click(&mut rt, "nav-rotate");
    assert_eq!(rt.state.dev.turn, Some(0), "turned already, it is set upright");
    std::thread::sleep(Duration::from_millis(450)); // not a double click
    click(&mut rt, "nav-rotate");
    click(&mut rt, "charging");
    assert_eq!(rt.state.dev.battery, Some(device::Battery { level: 80, charging: false }));
    click(&mut rt, "map-toggle");
    assert!(rt.find("map").is_some());
    let enter = |rt: &mut rune::Runtime<crate::model::State>, words: &str| { rt.update(|s, _| { s.virtuals.map.typed = rune::TextEdit::new(words); super::map::enter(s); }); crate::beside::tests::settle(rt); };
    enter(&mut rt, "nowhere at all");
    assert!(rt.find("place-error").is_some());
    enter(&mut rt, "-23.5505 -46.6333");
    assert!(rt.find("place-error").is_none() && rt.state.dev.place == Some((-23.5505, -46.6333)));
    assert_eq!(mock.sent()[n..], ["rotate right", "rotate upright", "rotate left", "battery charging off", "location -23.5505, -46.6333"]);
    // Until Android is up there is nothing to set.
    mock.emulator(false);
    rt.update(|s, _| s.refresh_view());
    crate::beside::tests::settle(&mut rt);
    assert!(rt.find("turn-left").is_none() && rt.find("clip-paste").is_none() && rt.find("emulator-open").is_some());
}

#[test]
fn a_clipboards_text_stays_out_of_the_log() {
    let (mut rt, mock) = selected();
    let port = crate::mock::EMULATOR;
    rt.update(|s, _| { view::pasted(s, port, "geheim", false); view::pasted(s, port, "auch", true); view::pasted(s, port, "", true); });
    assert_eq!(mock.sent().iter().filter(|c| c.starts_with("paste ")).collect::<Vec<_>>(), ["paste geheim", "paste auch"]);
    click(&mut rt, "clip-copy");
    assert_eq!(rt.state.virtuals.copied.take().as_deref(), Some("auch"));
    let log: Vec<_> = rt.state.log.iter().map(|l| (l.cmd.as_str(), l.reply.clone())).collect();
    assert_eq!(log, [("paste", Ok("ok".into())), ("clipboard", Ok("4 characters".into()))]);
}

#[test]
fn what_a_clipboard_did_is_said_of_its_own_phone() {
    let (mut rt, _mock) = selected();
    let port = crate::mock::EMULATOR;
    rt.update(|s, _| view::pasted(s, port, "geheim", false));
    crate::beside::tests::settle(&mut rt);
    assert!(rt.find("clip-said").is_some());
    // Another one, with the same settings.
    rt.update(|s, _| { let mut i = s.current().unwrap().clone(); i.port = 6558; s.instances.push(i); s.selected = Some(6558); });
    crate::beside::tests::settle(&mut rt);
    assert!(rt.find("clip-paste-hint").is_some() && rt.find("clip-said").is_none());
}

#[test]
fn command_is_control_for_the_app_in_the_phone() {
    use rune::{Key, KeyEvent, Mods};
    let press = |rt: &mut rune::Runtime<crate::model::State>, c, shift| { rt.key(KeyEvent { key: Key::Command(c), mods: Mods { cmd: true, shift, ..Mods::default() } }); rt.frame(0.02); };
    let (mut rt, mock) = selected();
    let n = mock.sent().len();
    press(&mut rt, 'c', false);
    assert_eq!(mock.sent().len(), n, "its screen has not got the focus");
    crate::tests::tap(&mut rt, "screen");
    let n = mock.sent().len();
    for (c, shift) in [('a', false), ('c', false), ('x', false), ('z', false), ('c', true), ('k', false)] { press(&mut rt, c, shift); }
    let sent = mock.sent()[n..].iter().filter(|c| *c != "info").cloned().collect::<Vec<_>>();
    assert_eq!(sent, ["select-all", "copy", "cut", "undo"]);
    // apksim has no such thing.
    rt.update(|s, _| s.select(7400));
    crate::beside::tests::settle(&mut rt);
    crate::tests::tap(&mut rt, "screen");
    press(&mut rt, 'x', false);
    assert_eq!(mock.sent().iter().filter(|c| *c == "cut").count(), 1);
}

#[test]
fn its_log_is_that_of_the_app_in_front() {
    let (mut rt, mock) = selected();
    let until = |rt: &mut rune::Runtime<crate::model::State>, what: &str, ok: &dyn Fn(&crate::model::State) -> bool| {
        let end = Instant::now() + Duration::from_secs(5);
        while !ok(&rt.state) { assert!(Instant::now() < end, "{what}"); std::thread::sleep(Duration::from_millis(5)); rt.update(|s, _| { s.drain(); }); }
        crate::beside::tests::settle(rt);
    };
    let logs = |mock: &crate::mock::Mock| mock.sent().into_iter().filter(|c| c.starts_with("logcat ")).collect::<Vec<_>>();
    mock.front_app(None);
    click(&mut rt, "tab-debug");
    assert!(rt.find("log-empty").is_some() && rt.find("part-events").is_none() && logs(&mock).is_empty());
    mock.front_app(Some("com.example.one"));
    rt.update(|s, _| { s.now += 5.0; crate::debug::tick(s); });
    until(&mut rt, "the app's log", &|s| s.debug.log.log.len() == 4);
    assert_eq!((rt.state.debug.log.log.apk.as_str(), logs(&mock)), ("com.example.one", vec!["logcat com.example.one 0".to_owned()]));
    // It has crashed to the home screen: its last lines are what one wants to see.
    mock.front_app(None);
    rt.update(|s, _| { s.now += 5.0; crate::debug::tick(s); });
    assert_eq!((rt.state.debug.log.log.len(), logs(&mock).len()), (4, 1));
    mock.front_app(Some("com.example.two"));
    rt.update(|s, _| { s.now += 5.0; crate::debug::tick(s); });
    until(&mut rt, "the other's", &|s| s.debug.log.log.apk == "com.example.two" && s.debug.log.log.len() == 4);
    click(&mut rt, "log-all");
    until(&mut rt, "all", &|s| s.debug.log.log.len() == 6);
    assert_eq!(logs(&mock)[1..], ["logcat com.example.two 0", "logcat - 0"]);
    // Out of sight, nothing is read; back again, only what is new.
    click(&mut rt, "tab-emulator");
    assert!(!rt.state.debug.log.reading());
    click(&mut rt, "tab-debug");
    assert_eq!(logs(&mock)[3], "logcat - 1798483839480000000");
}

/// Launches a file in the device `Pixel 9`, which runs or not.
fn launched(file: &str, running: bool) -> (rune::Runtime<crate::model::State>, Arc<crate::mock::Mock>) {
    let (mut rt, mock) = window();
    if running { mock.emulator(true); rt.update(|s, _| s.refresh_instances()); }
    assert!(rt.find("run-in").is_some() && rt.find("options").is_some());
    rt.update(|s, _| { s.virtuals.target = Some("/avd/pixel_9.avd".into()); s.apk = Some(format!("/apks/{file}").into()); });
    crate::beside::tests::settle(&mut rt);
    assert!(rt.find("options").is_none(), "those are apksim's");
    click(&mut rt, "launch");
    (rt, mock)
}

fn opened(mock: &crate::mock::Mock) -> Vec<String> { mock.sent().into_iter().filter(|c| c.starts_with("open ")).collect() }

#[test]
fn an_app_opens_in_a_running_device_and_is_kept_among_the_recent() {
    let (rt, mock) = launched("a.apk", true);
    assert_eq!(opened(&mock), ["open /avd/pixel_9.avd /apks/a.apk -"]);
    assert_eq!((rt.state.selected, rt.state.note.clone()), (Some(crate::mock::EMULATOR), None));
    assert_eq!(rt.state.manage.recent[0].path, std::path::Path::new("/apks/a.apk"));
}

#[test]
fn a_device_that_is_off_is_started_for_the_app() {
    let (mut rt, mock) = launched("a.apk", false);
    rt.update(|s, _| s.refresh_instances());
    assert_eq!((opened(&mock).len(), rt.state.selected), (1, Some(crate::mock::EMULATOR)));
    // One that does not start gets no app, and says so where the launch was asked for.
    let (mut rt, mock) = window();
    rt.update(|s, _| view::open(s, "/avd/tests.avd".into(), "/apks/a.apk".into(), None));
    assert!(opened(&mock).is_empty());
    assert!(matches!(&rt.state.note, Some(Err(e)) if e.starts_with("Android 14 Emulator did not start: ")), "{:?}", rt.state.note);
    // A device that has been deleted.
    rt.update(|s, _| view::open(s, "/avd/gone.avd".into(), "/apks/a.apk".into(), None));
    assert!(matches!(&rt.state.note, Some(Err(e)) if e.contains("no longer there")));
}

#[test]
fn another_build_is_replaced_only_when_they_say_so() {
    let (mut rt, mock) = launched("other-key.apk", true);
    assert_eq!(opened(&mock).len(), 1);
    assert!(matches!(&rt.state.note, Some(Err(e)) if e.contains("another key")) && rt.find("replace").is_some());
    click(&mut rt, "replace-cancel");
    assert!(rt.find("replace").is_none() && opened(&mock).len() == 1);
    click(&mut rt, "launch");
    click(&mut rt, "replace-go");
    assert_eq!(opened(&mock)[2], "open /avd/pixel_9.avd /apks/other-key.apk com.example.player");
    assert!(rt.find("replace").is_none() && rt.state.note.is_none());
}

#[test]
fn an_app_that_crashes_there_says_so() {
    let (rt, _) = launched("crash.apk", true);
    assert_eq!(rt.state.note, Some(Err("crash.apk: it crashed: java.lang.IllegalStateException: no key".into())));
}

/// An emulator and a simulator stand in one list, so each says which it is.
#[test]
fn a_running_one_says_what_it_runs_in() {
    let (mut rt, mock) = window();
    mock.emulator(true);
    rt.update(|s, _| { s.refresh_instances(); s.select(crate::mock::EMULATOR); });
    crate::beside::tests::settle(&mut rt);
    let seen: Vec<String> = rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect();
    let both = |kind: &str, more: &str| seen.windows(2).any(|w| w[0] == kind && w[1].starts_with(more));
    assert!(both("apksim", " · phone") && both("Emulator", " · Android 16"), "{seen:?}");
    assert!(seen.iter().any(|t| t == "Running") && !seen.iter().any(|t| t.contains(":7400")));
}

#[test]
fn a_device_without_a_name_says_what_it_is() {
    let (mut rt, mock) = window();
    mock.emulator(true);
    rt.update(|s, _| { s.refresh_instances(); });
    crate::beside::tests::settle(&mut rt);
    let s = &mut rt.state;
    let i = s.instances.iter().find(|i| i.emulated).unwrap().clone();
    s.virtuals.list[0] = virt::Virtual { id: "pm_test".into(), name: "Android 16 Emulator".into(), named: false, ..s.virtuals.list[0].clone() };
    assert_eq!((s.name_of(&i), view::under(s, &Instance { device: "Android 16".into(), ..i.clone() })), ("Android 16 Emulator".into(), "Running".into()));
    assert_eq!(view::under(s, &Instance { device: STARTING.into(), ..i }), "Starting…");
    assert_eq!((view::label("Pixel 9"), view::label("Android 16 Emulator")), ("Pixel 9 (Emulator)".into(), "Android 16 Emulator".into()));
}

#[test]
fn quitting_one_closes_its_window_and_offers_the_device_again() {
    let (mut rt, mock) = window();
    mock.emulator(true);
    let port = crate::mock::EMULATOR;
    rt.update(|s, tx| { s.refresh_instances(); s.show_beside(port); crate::detach::detach(s, port, tx); });
    crate::beside::tests::settle(&mut rt);
    assert_eq!(rt.state.detached.ports().collect::<Vec<_>>(), [port]);
    assert!(rt.find("virtual-pixel_9").is_none());
    let quit = format!("quit-{port}");
    click(&mut rt, &quit);
    std::thread::sleep(Duration::from_millis(450)); // not a double click
    click(&mut rt, &quit);
    assert_eq!(mock.sent().iter().filter(|c| *c == "quit").count(), 1);
    assert_eq!(rt.state.detached.ports().count(), 0);
    assert!(rt.find(&format!("inst-{port}")).is_none() && rt.find("virtual-pixel_9").is_some());
}

// ── against a running emulator ─────────────────────────────────────────────

/// The one named in `VANGI_REAL_AVD`, and never another: someone may be using that.
fn real() -> (Emulators, u16) {
    let name = std::env::var("VANGI_REAL_AVD").expect("set VANGI_REAL_AVD to the name of a virtual device to test with");
    let e = Emulators::default();
    let port = e.instances().iter().find(|i| i.apk == name).expect("start it with -grpc-use-token first").port;
    let end = Instant::now() + Duration::from_secs(60);
    while e.look(port).is_none_or(|d| d.booting) { assert!(Instant::now() < end, "it does not start: {:?}", e.trouble(port)); std::thread::sleep(Duration::from_millis(500)); }
    (e, port)
}

#[test]
#[ignore = "needs a running Android Emulator"]
fn real_emulator_screen_touch_keys_and_wheel() {
    let (e, port) = real();
    let e = Arc::new(e);
    let rest = |ms| std::thread::sleep(Duration::from_millis(ms));
    let save = |name: &str, s: &Shot| if let Some(dir) = std::env::var_os("EMU_SHOTS") {
        let f = std::fs::File::create(PathBuf::from(dir).join(name)).unwrap();
        let mut p = png::Encoder::new(f, s.w, s.h);
        p.set_color(png::ColorType::Rgba);
        p.write_header().unwrap().write_image_data(&s.rgba).unwrap();
    };
    eprintln!("{:?}", e.look(port));
    let (link, inbox) = (Arc::new(Link::default()), Arc::new(Mutex::new(vec![])));
    let feed = Feed { link: link.clone(), inbox: inbox.clone(), waker: None, frames: Default::default() };
    let (e2, watching) = (e.clone(), Instant::now());
    let reader = std::thread::spawn(move || e2.watch(port, &feed));
    let end = Instant::now() + Duration::from_secs(5);
    while inbox.lock().unwrap().is_empty() && Instant::now() < end { rest(2); }
    let Some(Msg::Screen(_, surface, w, h)) = inbox.lock().unwrap().pop() else { panic!("no frame came") };
    eprintln!("first frame after {:?}, {w}x{h}", watching.elapsed());
    let sent = Instant::now();
    for _ in 0..200 { e.look(port).unwrap(); }
    eprintln!("a question: {:.2} ms", sent.elapsed().as_secs_f64() * 5.0);

    // The sample app is in front, as `adb shell am start` leaves it: a list, a search field over it, tabs below.
    let shot = |name: &str| { let s = e.screenshot(port).unwrap(); save(name, &s); s };
    let first = shot("1-first.png");
    for c in ["touch down 540 770", "touch up 540 770"] { e.command(port, c).unwrap(); }
    rest(900);
    for c in ["type Item 42", "key DEL", "type 3"] { e.command(port, c).unwrap(); }
    rest(900);
    let typed = shot("2-typed.png");
    assert_ne!(typed.hash, first.hash, "nothing was typed");
    for _ in 0..7 { e.command(port, "key DEL").unwrap(); }
    rest(900);
    let first = shot("3-cleared.png");
    let (start, began) = (surface.revision(), Instant::now());
    let mut lag = None;
    e.command(port, "touch down 540 1900").unwrap();
    for i in 1..=120 {
        let y = 1900 - 600 * (i % 60) / 60;
        e.command(port, &format!("touch move 540 {y}")).unwrap();
        if lag.is_none() && surface.revision() != start { lag = Some(began.elapsed()); }
        rest(15);
    }
    e.command(port, "touch up 540 1900").unwrap();
    eprintln!("first frame {lag:?} after the finger, {:.0} frames/s in the drag", (surface.revision() - start) as f64 / began.elapsed().as_secs_f64());
    rest(1200);
    for _ in 0..12 { e.command(port, "wheel 540 1500 -0.6").unwrap(); rest(16); }
    rest(900);
    let wheeled = shot("4-wheeled.png");
    assert_ne!(first.hash, wheeled.hash, "the wheel did nothing");
    link.stop();
    assert_eq!(reader.join().unwrap(), Ok(()));
}

/// The wheel in small steps with a rest after each must scroll and never tap.
#[test]
#[ignore = "needs a running Android Emulator"]
fn real_emulator_slow_wheel_is_no_tap() {
    let (e, port) = real();
    let count = || {
        let xml = crate::manage::adb::shell(crate::manage::adb::server(), port, "uiautomator dump /sdcard/u.xml >/dev/null; cat /sdcard/u.xml").unwrap();
        (xml.split("text=\"Saved ").nth(1).and_then(|r| r.split('"').next()).unwrap_or("?").to_owned(), xml.split("text=\"Item ").nth(1).and_then(|r| r.split('"').next()).unwrap_or("?").to_owned())
    };
    let wheel = |by: f32, n: u32, rest: u64| for _ in 0..n { e.command(port, &format!("wheel 540 1500 {by}")).unwrap(); std::thread::sleep(Duration::from_millis(rest)); };
    let top = || { for _ in 0..12 { if count().0 != "?" { return count(); } wheel(6.0, 12, 20); std::thread::sleep(Duration::from_millis(500)); } panic!("the top never came") };
    let before = top();
    wheel(-0.4, 30, 210);
    let after = count();
    wheel(0.2, 20, 210);
    let back = top();
    eprintln!("saved and first item: {before:?}, after slow steps {after:?}, back {back:?}");
    assert_eq!(before.0, back.0, "a step was taken for a tap");
    assert_ne!(before.1, after.1, "it did not scroll");
}

/// `VANGI_REAL_APK` is an app that runs; `VANGI_REAL_OTHER_KEY` the same one signed with another key.
#[test]
#[ignore = "needs a running Android Emulator"]
fn real_emulator_opens_apps() {
    use apps::Step;
    let var = |k: &str| PathBuf::from(std::env::var(k).unwrap_or_else(|_| panic!("set {k}")));
    let (apk, other) = (var("VANGI_REAL_APK"), var("VANGI_REAL_OTHER_KEY"));
    let (e, port) = real();
    let adb = crate::manage::adb::server();
    crate::manage::adb::reach(adb, port).unwrap();
    let steps = Mutex::new(vec![]);
    let open = |apk: &Path, replace: Option<&str>| {
        steps.lock().unwrap().clear();
        let t = Instant::now();
        let r = apps::open(adb, port, apk, replace, true, &|s| steps.lock().unwrap().push(s));
        println!("{} in {:.1?}: {r:?}", apk.display(), t.elapsed());
        r
    };
    let up = || crate::manage::adb::shell(adb, port, "dumpsys activity activities | grep -m1 ResumedActivity").unwrap();
    // Whichever build was there, this one is afterwards.
    if let Err(r) = open(&apk, None) { open(&apk, Some(&r.replace.expect("only another key is in the way"))).unwrap(); }
    assert_eq!(*steps.lock().unwrap(), [Step::Installing, Step::Open(port)]);
    let first = up();
    open(&apk, None).unwrap(); // over itself
    let r = open(&other, None).unwrap_err();
    assert!(r.why.contains("another key"), "{r:?}");
    let package = r.replace.expect("which package is in the way");
    assert!(first.contains(&package), "{first}");
    open(&other, Some(&package)).unwrap();
    // Not an app at all.
    let text = std::env::temp_dir().join(format!("vangi-not-{}.apk", std::process::id()));
    std::fs::write(&text, "hello").unwrap();
    let r = open(&text, None).unwrap_err();
    assert!(r.why.starts_with("this file is not an Android app") && r.replace.is_none(), "{r:?}");
    std::fs::remove_file(&text).unwrap();
    open(&apk, Some(&package)).unwrap();
    assert!(e.look(port).is_some());
}

/// `VANGI_REAL_PARTS` is a folder with one app as `parts.apks`, `parts.xapk` with a data file of 3 MB, `parts.apkm` and
/// `universal.apks`, without its main part as `half.apkm`, signed with another key as `other-key.apks`, and for another processor as `arm7.apkm`. The app shows what it was installed from.
#[test]
#[ignore = "needs a running Android Emulator"]
fn real_emulator_opens_apps_in_parts() {
    let dir = PathBuf::from(std::env::var("VANGI_REAL_PARTS").expect("set VANGI_REAL_PARTS"));
    let (_, port) = real();
    let adb = crate::manage::adb::server();
    crate::manage::adb::reach(adb, port).unwrap();
    let sh = |line: &str| crate::manage::adb::shell(adb, port, line).unwrap();
    let put = |file: &str, replace: Option<&str>| {
        let t = Instant::now();
        let r = apps::open(adb, port, &dir.join(file), replace, true, &|_| {});
        println!("{file} in {:.1?}: {r:?}", t.elapsed());
        r
    };
    let open = |file: &str| put(file, None);
    let shown = || sh("uiautomator dump /sdcard/u.xml >/dev/null; cat /sdcard/u.xml");
    let has = |all: &[&str]| { let x = shown(); for w in all { assert!(x.contains(w), "{w}: {x}"); } };
    sh("pm uninstall dev.probe.parts");
    let r = open("arm7.apkm").unwrap_err();
    assert!(r.why.contains("processor"), "{r:?}");
    assert!(!sh("pm list packages").contains("dev.probe.parts"));
    let same = ["native: arm64-v8a", "hello: Hello", "picture: 144", "config.fr", "extra"];
    open("parts.apks").unwrap();
    has(&same);
    assert!(!shown().contains("later") && !shown().contains("config.xhdpi"));
    open("parts.apkm").unwrap();
    has(&same);
    open("parts.xapk").unwrap();
    has(&[&same[..], &["main.1.dev.probe.parts.obb=3000000"]].concat());
    // Again: the data file is there already.
    let at = || sh("stat -c '%y' /sdcard/Android/obb/dev.probe.parts/main.1.dev.probe.parts.obb");
    let first = at();
    open("parts.xapk").unwrap();
    assert_eq!(at(), first);
    open("universal.apks").unwrap();
    has(&["native: arm64-v8a", "splits: none"]);
    let r = open("other-key.apks").unwrap_err();
    assert!(r.why.contains("another key") && r.replace.as_deref() == Some("dev.probe.parts"), "{r:?}");
    put("other-key.apks", r.replace.as_deref()).unwrap();
    has(&same);
    // Without its main part it is refused, and what was sent of it does not stay on the device.
    let half = dir.join("half.apkm");
    let r = open("half.apkm").unwrap_err();
    assert!(half.is_file() && r.why.contains("main part"), "{r:?}");
    let sessions = sh("dumpsys package | sed -n '/^Active install sessions/,/^Historical/p'");
    assert!(sessions.contains("Active install sessions") && !sessions.contains("Session "), "{sessions}");
    sh("pm uninstall dev.probe.parts");
}

/// An app with a plain text field (`EditText`) is in front. Not the sample app: the Compose field in it loses letters
/// near a paste when they come fast, though Android gets all of them.
#[test]
#[ignore = "needs a running Android Emulator"]
fn real_emulator_turns_copies_and_is_set() {
    let (e, port) = real();
    let adb = crate::manage::adb::server();
    let sh = |line: &str| crate::manage::adb::shell(adb, port, line).unwrap();
    let rest = |ms| std::thread::sleep(Duration::from_millis(ms));
    // Six times as fast as anyone types.
    let go = |c: &str| { rest(10); e.command(port, c).unwrap_or_else(|why| panic!("{c}: {why}")) };
    let tap = |x: i32, y: i32| { go(&format!("touch down {x} {y}")); go(&format!("touch up {x} {y}")); rest(500); };
    let app = e.front(port).unwrap().expect("open an app with a text field first");
    sh(&format!("am force-stop {0}; am start -W -n $(cmd package resolve-activity --brief {0} | tail -1)", app.package));
    // Where the search field is in the picture, whichever way it is turned.
    let field = || {
        let xml = sh("uiautomator dump /sdcard/u.xml >/dev/null; cat /sdcard/u.xml");
        let at = xml.split("<node ").find(|n| n.contains("android.widget.EditText")).unwrap_or_else(|| panic!("no field: {xml}")).to_owned();
        let of = |k: &str| at.split(&format!(" {k}=\"")).nth(1).unwrap().split('"').next().unwrap().to_owned();
        let n: Vec<i32> = of("bounds").split(|c: char| !c.is_ascii_digit()).filter_map(|w| w.parse().ok()).collect();
        ((n[0] + n[2]) / 2, (n[1] + n[3]) / 2, of("text"))
    };
    // Pasted, one is like the other, and each takes a fifth of a second.
    let by_keys = input::has_alt(sh("getprop ro.build.version.release").trim());
    // From here on it is known which way up the picture is.
    go("rotate upright");
    rest(2500);
    let s = e.screenshot(port).unwrap();
    for (way, (w, h)) in [("left", (s.h, s.w)), ("right", (s.h, s.w)), ("upright", (s.w, s.h))] {
        go(&format!("rotate {way}"));
        let end = Instant::now() + Duration::from_secs(5);
        while { let s = e.screenshot(port).unwrap(); (s.w, s.h) != (w, h) } { assert!(Instant::now() < end, "it does not turn {way}"); rest(50); }
        rest(1500); // the app turns after its device
        let (x, y, _) = field();
        tap(x, y);
        if way == "upright" { for word in ["áÁéÉíÍóÓúÚ", "äÄöÖüÜåÅøØ", "æÆñÑçÇðÐþÞ", "ß§©¢®µ¤£€¡", "¹²³¿«¶°×÷¥…", "àèìòùÀÈÌÒÙ", "âêîôûÂÊÎÔÛ", "ëïÿËÏãõÃÕýÝ"].into_iter().take(if by_keys { 8 } else { 2 }) {
            go("select-all");
            go("key DEL");
            for c in word.chars() { go(&format!("type {c}")); }
            rest(300);
            assert_eq!(field().2, word);
        } }
        go("select-all");
        go("key DEL");
        for c in ["Z", "ü", "r", "i", "c", "h", " ", "日本", ",", " ", "ç", "a", " ", "v", "a", "?"] { go(&if c == " " { "key SPACE".to_owned() } else { format!("type {c}") }); }
        rest(300);
        assert_eq!(field().2, "Zürich 日本, ça va?", "turned {way}, field at {x}, {y}");
        go("select-all");
        rest(300);
        for _ in 0..2 {
            let t = Instant::now();
            let got = go("copy");
            println!("turned {way}, copied in {:?}", t.elapsed());
            assert_eq!(got, "Zürich 日本, ça va?");
        }
        // Google's keyboard loses what lies between a letter and the End after it, whichever way that key comes.
        if sh("settings get secure default_input_method").contains("com.google") { go("key DPAD_RIGHT"); } else {
            go("key MOVE_HOME"); go("type ("); go("key MOVE_END"); go("type )");
            rest(300);
            assert_eq!(field().2, "(Zürich 日本, ça va?)");
            go("key DEL"); go("key MOVE_HOME"); go("key FORWARD_DEL");
        }
        rest(300);
        assert_eq!(go("copy"), "", "nothing is selected");
        assert_eq!(go("clipboard"), "Zürich 日本, ça va?");
        go("select-all");
        assert_eq!(go("cut"), "Zürich 日本, ça va?");
        go("paste zwei"); go("paste mal");
        rest(300);
        assert_eq!(field().2, "zweimal");
    }

    let was = e.look(port).unwrap();
    for c in ["battery 15", "battery charging off", "location 48.8584, 2.2945"] { go(c); }
    rest(1500);
    let said = sh("dumpsys battery");
    assert!(said.contains("level: 15") && said.contains("AC powered: false") && said.contains("status: 3"), "{said}");
    let dev = e.look(port).unwrap();
    assert_eq!((dev.battery, dev.place), (Some(device::Battery { level: 15, charging: false }), Some((48.8584, 2.2945))));
    let b = was.battery.unwrap();
    go(&format!("battery {}", b.level)); go(&format!("battery charging {}", if b.charging { "on" } else { "off" }));

    // Its log, from two programs of which one is the app.
    for (of, others) in [(Some(&app), false), (None, true)] {
        sh("log -t VangiCheck here");
        let mut log = e.logcat(port, of, 0).unwrap();
        log.set_read_timeout(Some(Duration::from_millis(700))).unwrap();
        let (mut raw, mut chunk) = (vec![], [0; 65536]);
        let end = Instant::now() + Duration::from_secs(4);
        while raw.len() < 4_000_000 && Instant::now() < end { match log.read(&mut chunk) { Ok(n) if n > 0 => raw.extend_from_slice(&chunk[..n]), _ => break } }
        let lines: Vec<_> = String::from_utf8_lossy(&raw).lines().filter_map(logcat::parse).collect();
        println!("{} lines{}", lines.len(), if others { " in all" } else { " of the app" });
        assert!(!lines.is_empty() && lines.iter().any(|l| l.tag == "VangiCheck") == others);
    }
}

/// Types into the search field of Android's settings, as the window does. A device
/// without a keyboard (`VANGI_REAL_KEYS=no`) must not get any of it: that is what the editor says of the switch.
#[test]
#[ignore = "needs a running Android Emulator"]
fn real_emulator_types() {
    let (e, port) = real();
    let adb = crate::manage::adb::server();
    crate::manage::adb::reach(adb, port).unwrap();
    let sh = |l: &str| crate::manage::adb::shell(adb, port, l).unwrap();
    sh("am start -W --activity-clear-task -a android.settings.APP_SEARCH_SETTINGS");
    std::thread::sleep(Duration::from_millis(2500));
    println!("keyboard on the screen: {}", sh("dumpsys input_method | grep -o 'mInputShown=[a-z]*' | head -1").trim());
    e.command(port, "type Hello").unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    let x = sh("uiautomator dump /sdcard/u.xml >/dev/null; cat /sdcard/u.xml");
    assert_eq!(x.contains("Hello"), std::env::var("VANGI_REAL_KEYS").as_deref() != Ok("no"), "{x}");
}

/// Stops a process where it is, or lets it go on: it answers nothing meanwhile, as when it hangs.
fn freeze(pid: u32, on: bool) { assert!(std::process::Command::new("/bin/kill").args([if on { "-STOP" } else { "-CONT" }, &pid.to_string()]).status().unwrap().success()); }

/// Makes a device in `ANDROID_AVD_HOME`, a folder for this alone, with the version `VANGI_REAL_WHICH`, and freezes it while it starts.
/// Leaves it running, for the checks that need one.
#[test]
#[ignore = "starts Google's emulator"]
fn real_start_that_hangs() {
    use crate::ctl::Backend;
    let home = PathBuf::from(std::env::var_os("ANDROID_AVD_HOME").expect("set ANDROID_AVD_HOME: the user's own devices are not for this"));
    let f = fleet::Fleet::quiet();
    let set = make::Setup { name: "Hang Test".into(), sound: false, front: make::Eye::None, back: make::Eye::None, ..make::Setup::new(std::env::var("VANGI_REAL_WHICH").expect("set VANGI_REAL_WHICH")) };
    let id = f.make(&set).unwrap();
    let dir = home.join(format!("{id}.avd"));
    f.start_virtual(&id, Box::new(|why| println!("ended: {why}"))).unwrap();
    let begun = Instant::now();
    let mine = || f.instances().into_iter().find(|i| i.dir == dir);
    let i = loop { if let Some(i) = mine() { break i; } assert!(begun.elapsed() < Duration::from_secs(40), "it does not come"); std::thread::sleep(Duration::from_millis(50)); };
    assert_eq!(i.device, STARTING, "it was up too soon for this");
    freeze(i.pid, true);
    let mut took = vec![];
    for _ in 0..4 { let t = Instant::now(); mine(); took.push(t.elapsed()); }
    freeze(i.pid, false);
    println!("{id} on {}: the list took {took:?} while it hung", i.port);
    assert!(took[1..].iter().all(|t| *t < Duration::from_millis(300)));
    // Only the list is read, as for one that is not selected.
    while mine().unwrap().device == STARTING { assert!(begun.elapsed() < Duration::from_secs(100), "it is up, or never will be, and nobody noticed"); std::thread::sleep(Duration::from_millis(200)); }
    println!("{} after {:.1?}", mine().unwrap().device, begun.elapsed());
    // An image for tests is told to draw.
    if !set.version.contains("_atd") { return; }
    let drawn = || crate::manage::adb::shell(crate::manage::adb::server(), i.port, "getprop debug.hwui.drawing_enabled").unwrap_or_default();
    while drawn().trim() != "1" { f.look(i.port); assert!(begun.elapsed() < Duration::from_secs(110), "it draws nothing: {:?}", drawn()); std::thread::sleep(Duration::from_millis(300)); }
}

/// The sample app of apksim is in front.
#[test]
#[ignore = "needs a running Android Emulator"]
fn real_emulator_hangs_turns_and_gets_long_texts() {
    let (e, port) = real();
    let adb = crate::manage::adb::server();
    let sh = |line: &str| crate::manage::adb::shell(adb, port, line).unwrap();
    let rest = |ms| std::thread::sleep(Duration::from_millis(ms));
    let shown = || sh("uiautomator dump /sdcard/u.xml >/dev/null; cat /sdcard/u.xml");
    let comes = |what: &str| { let end = Instant::now() + Duration::from_secs(6); loop { if shown().contains(what) { return true; } if Instant::now() > end { return false; } } };
    let middle = |xml: &str, text: &str| {
        let at = xml.split("<node ").find(|n| n.contains(&format!("text=\"{text}\""))).unwrap_or_else(|| panic!("no {text}: {xml}"));
        let n: Vec<i32> = at.split("bounds=\"").nth(1).unwrap().split('"').next().unwrap().split(|c: char| !c.is_ascii_digit()).filter_map(|w| w.parse().ok()).collect();
        ((n[0] + n[2]) / 2, (n[1] + n[3]) / 2)
    };
    let me = e.instances().into_iter().find(|i| i.port == port).unwrap();

    // By what is on the screen alone, as an assistant taps: no picture was asked for, and nobody watches.
    for way in ["left", "right", "upright"] {
        e.command(port, &format!("rotate {way}")).unwrap();
        rest(1500);
        for (tab, what) in [("Trips", "Trip note"), ("Home", "Search places")] {
            let fresh = Emulators::default();
            fresh.instances();
            let (x, y) = middle(&shown(), tab);
            for c in ["down", "up"] { fresh.command(port, &format!("touch {c} {x} {y}")).unwrap(); }
            assert!(comes(what), "turned {way}, {tab} at {x}, {y} was not hit");
        }
    }

    // Frozen while the wheel's finger is on the screen. Android would say so in a dialog over the app.
    sh("settings put global hide_error_dialogs 1");
    // Further down it says how things were when an app last hung.
    let down = || sh("dumpsys input").split("at time of last ANR").next().unwrap().contains("touchingPointers=[Pointer");
    for _ in 0..3 {
        e.command(port, "wheel 540 1500 -0.4").unwrap();
        assert!(down());
        e.command(port, "wheel 540 1500 -0.4").unwrap();
        freeze(me.pid, true);
        rest(500);
        assert!(e.command(port, "wheel 540 1500 -0.4").is_err());
        freeze(me.pid, false);
        rest(1500);
        let end = Instant::now() + Duration::from_secs(5);
        while down() { assert!(Instant::now() < end, "the finger stays down"); }
    }
    // Android may have closed it for not answering.
    sh("am start -W -n dev.apksim.composeapp/.MainActivity");
    assert!(comes("Trips"));
    let (x, y) = middle(&shown(), "Trips");
    for c in ["down", "up"] { e.command(port, &format!("touch {c} {x} {y}")).unwrap(); }
    assert!(comes("Trip note"), "a finger is still down");

    // As long as the app lets anyone paste.
    let long: String = "Zürich 日本, ça va? ".chars().cycle().take(150_000).collect();
    let t = Instant::now();
    e.command(port, &format!("paste {long}")).unwrap();
    println!("{} bytes pasted in {:.1?}", long.len(), t.elapsed());
    assert!(e.command(port, "clipboard").unwrap() == long, "not all of it came");

    // Another program has the number of one that crashed on this port: this one, whose file is older.
    let dir = std::env::temp_dir().join(format!("vangi-announced-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let said = std::fs::read(folder().unwrap().join(format!("pid_{}.ini", me.pid))).unwrap();
    std::fs::write(dir.join(format!("pid_{}.ini", std::process::id())), "port.serial=PORT\ngrpc.port=1\ngrpc.token=x\navd.id=Old\n".replace("PORT", &port.to_string())).unwrap();
    rest(20);
    std::fs::write(dir.join(format!("pid_{}.ini", me.pid)), said).unwrap();
    let e = Emulators::at(Some(dir.clone()));
    for _ in 0..5 { assert_eq!(e.instances().iter().map(|i| i.pid).collect::<Vec<_>>(), [me.pid]); assert!(e.look(port).is_some()); }
    std::fs::remove_dir_all(&dir).unwrap();
}
