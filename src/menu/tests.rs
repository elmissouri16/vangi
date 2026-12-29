//! What the menus, opened files and dropped files do. The menu bar itself is AppKit's: `--script` fires its items.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::*;
use crate::tests::{Real, app, over, scratch};

#[test]
fn every_menu_item_has_its_own_id_and_every_shortcut_needs_command() {
    let mut ids: Vec<String> = items().iter().filter(|i| !i.item_id().is_empty()).map(|i| i.item_id().to_owned()).collect();
    let n = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!((n, ids.len()), (21, 21));
    // `item` leaves out a chord it cannot read: all are read.
    for keys in ["mod+o", "mod+s", "mod+backspace", "mod+shift+h", "mod+shift+u", "mod+r", "mod+shift+]", "mod+shift+[", "mod+1", "mod+5", "mod+alt+s", "mod+alt+i", "mod+alt+l", "mod+alt+a", "mod+shift+a", "mod+,"] {
        let k: Shortcut = keys.parse().unwrap();
        assert!(k.modifiers().cmd || !cfg!(target_os = "macos"), "{keys}");
    }
}

#[test]
fn a_dropped_apk_is_launched_and_another_file_is_refused() {
    let (mut rt, _) = app();
    rt.drop_files(vec![PathBuf::from("/a/notes.txt")], Some((500.0, 300.0)));
    rt.frame(0.016);
    assert_eq!(rt.state.note, Some(Err("Not an APK: notes.txt".into())));
    let at = over(&rt, 100.0, 100.0);
    rt.drop_files(vec![PathBuf::from("/a/notes.txt"), PathBuf::from("/a/One.APK")], Some(at));
    rt.frame(0.016);
    assert_eq!(rt.state.apk.as_deref(), Some(Path::new("/a/One.APK")));
    assert!(!matches!(&rt.state.note, Some(Err(e)) if e.starts_with("Not an APK")), "{:?}", rt.state.note);
    assert!(!rt.state.dropping);
}

#[test]
fn a_tab_chosen_from_the_menu_starts_what_a_click_on_it_starts() {
    let (mut rt, _) = app();
    show(&mut rt.state, Tab::Debug);
    crate::tests::until(&mut rt.state, "the app's log", |s| s.debug.log.log.len() > 0);
}

#[test]
fn stepping_through_the_simulators_goes_round() {
    let (mut rt, _) = app();
    let s = &mut rt.state;
    let mut seen = vec![];
    for by in [1, 1, 1, -1] { s.step(by); seen.push(s.selected.unwrap()); }
    assert_eq!(seen, [7401, 7402, 7400, 7402]);
}

#[test]
fn screenshots_are_dated_and_never_overwrite() {
    assert_eq!(name(UNIX_EPOCH), "apksim-1970-01-01-000000.png");
    assert_eq!(name(UNIX_EPOCH + Duration::from_secs(1_709_210_096)), "apksim-2024-02-29-123456.png");
    let dir = scratch("shots").join("new");
    let shot = Shot::new(2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255]);
    let (a, b) = (write_png(&shot, &dir).unwrap(), write_png(&shot, &dir).unwrap());
    assert_ne!(a, b);
    assert_eq!(crate::ctl::decode_png(&std::fs::read(b).unwrap()).unwrap().rgba, shot.rgba);
}

/// A disk with room for so many bytes.
struct Full(usize);
impl std::io::Write for Full {
    fn write(&mut self, of: &[u8]) -> std::io::Result<usize> {
        let n = of.len().min(self.0);
        self.0 -= n;
        if n == 0 { Err(std::io::ErrorKind::StorageFull.into()) } else { Ok(n) }
    }
    fn flush(&mut self) -> std::io::Result<()> { Ok(()) }
}

#[test]
fn a_screenshot_that_was_cut_off_is_not_called_saved() {
    let shot = Shot::new(4, 4, (0..64).collect());
    let mut whole = vec![];
    encode(&shot, &mut whole).unwrap();
    assert_eq!(crate::ctl::decode_png(&whole).unwrap().rgba, shot.rgba);
    for room in 0..whole.len() { assert!(encode(&shot, Full(room)).is_err(), "with room for {room} of {} bytes", whole.len()); }
}

/// Behind a control token: found, given, streamed with, and the screen saved.
#[test]
#[ignore = "needs apksim installed and an APK in VANGI_REAL_APK"]
fn real_shipping_token_stream_and_screenshot() {
    use crate::ctl::{Backend, Live};
    use std::io::{BufRead, BufReader, Write};
    let apk = std::env::var("VANGI_REAL_APK").expect("set VANGI_REAL_APK");
    let dir = scratch("real-token");
    let file = dir.join("token");
    std::fs::write(&file, format!("test-{}-0123456789abcdef\n", std::process::id())).unwrap();
    let live = Arc::new(Live::new());
    let before: Vec<u32> = live.instances().iter().map(|i| i.pid).collect();
    let out = || std::process::Stdio::null();
    let mut child = std::process::Command::new(live.program().unwrap()).args(["--headless", "--control", "auto", "--control-token-file"]).arg(&file).arg(&apk)
        .stdin(out()).stdout(out()).stderr(out()).spawn().unwrap();
    let end = std::time::Instant::now() + Duration::from_secs(40);
    let inst = loop {
        if let Some(i) = live.instances().into_iter().find(|i| !before.contains(&i.pid) && apk.ends_with(&format!("/{}", i.apk))) { break i; }
        assert!(std::time::Instant::now() < end, "it never appeared");
        std::thread::sleep(Duration::from_millis(100));
    };
    let real = Real { live: live.clone(), inst };
    let mut s = real.state();
    crate::tests::until(&mut s, "frames", |s| s.stream.as_ref().is_some_and(|x| x.live) && s.tree.is_some() && s.dev.device.is_some());
    let mut c = live.open(real.inst.port).unwrap();
    c.write_all(b"timezone\n").unwrap();
    let mut line = String::new();
    BufReader::new(c).read_line(&mut line).unwrap();
    assert!(!line.contains("error"), "{line}");
    let path = write_png(&live.screenshot(&real.inst).unwrap(), &dir).unwrap();
    println!("saved {} ({} bytes)", path.display(), std::fs::metadata(&path).unwrap().len());
    assert!(s.log.iter().all(|l| l.reply.is_ok()));
    drop((s, real)); // quits it
    child.wait().unwrap();
}

#[test]
fn apps_in_several_files_open_like_an_apk() {
    let (mut rt, _) = crate::tests::app();
    for name in ["a.apks", "b.XAPK", "c.apkm"] {
        rt.state.apk = None;
        rt.state.open_apks(&[format!("/x/{name}").into()]);
        assert!(rt.state.apk.as_ref().is_some_and(|p| p.ends_with(name)), "{name}");
    }
    rt.state.apk = None;
    rt.state.open_apks(&["/x/app.aab".into()]);
    assert!(rt.state.apk.is_none() && matches!(&rt.state.note, Some(Err(e)) if e.contains("bundletool makes an .apks")), "{:?}", rt.state.note);
}
