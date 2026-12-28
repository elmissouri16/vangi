//! Two fingers, as commands and against a real app.

use rune::{Mods, Runtime};

use super::*;
use crate::ctl::Backend;
use crate::mock::Mock;
use crate::tests::{Real, app, over, until};

fn touches(mock: &Mock) -> Vec<String> { mock.sent().into_iter().filter(|c| c.starts_with("touch")).collect() }

fn pinch(rt: &mut Runtime<State>, at: (f32, f32), deltas: &[f32], cancelled: bool) {
    rt.magnify_event(MagnifyEvent::new(0.0).at(at.0, at.1).phase(GesturePhase::Began));
    for d in deltas { rt.magnify_event(MagnifyEvent::new(*d).at(at.0, at.1).phase(GesturePhase::Moved)); rt.frame(0.016); }
    rt.magnify_event(MagnifyEvent::new(0.0).at(at.0, at.1).phase(GesturePhase::Ended).cancelled(cancelled));
    rt.frame(0.016);
}

#[test]
fn a_trackpad_pinch_puts_two_fingers_down_and_spreads_them() {
    let (mut rt, mock) = app();
    let at = over(&rt, 270.0, 585.0);
    rt.pointer_move(at.0, at.1);
    pinch(&mut rt, at, &[0.1, 0.1], false);
    // 540x1170 px at density 2: 190 dp apart is 380 px. Side by side, as what is under them is wider than high.
    assert_eq!(touches(&mock), [
        "touch down 80 585", "touch second-down 460 585", "touch move 61 585 1 479 585", "touch move 40 585 1 500 585",
        "touch second-up 500 585", "touch up 40 585"]);
    assert!(rt.state.touch.is_none() && rt.state.second.is_none() && rt.state.pinch.is_none());
}

#[test]
fn pinching_together_starts_wide_and_a_cancelled_one_is_cancelled() {
    let (mut rt, mock) = app();
    let at = over(&rt, 270.0, 585.0);
    rt.pointer_move(at.0, at.1);
    pinch(&mut rt, at, &[-0.5], true);
    let t = touches(&mock);
    assert_eq!(t[..2], ["touch down 37 585", "touch second-down 503 585"]);
    assert!(t[2].starts_with("touch move 154 585 1 386 ") && t[3].starts_with("touch cancel "), "{t:?}");
    assert_eq!(t.len(), 4);
}

#[test]
fn with_another_program_in_control_no_fingers_go_down() {
    let (mut rt, mock) = app();
    mock.others(7400, true);
    rt.state.refresh_view();
    assert!(crate::manage::busy(&rt.state));
    let at = over(&rt, 270.0, 585.0);
    pinch(&mut rt, at, &[0.1, 0.1], false);
    rt.state.press_two((100.0, 200.0), (270.0, 585.0));
    assert!(touches(&mock).is_empty() && rt.state.touch.is_none() && rt.state.second.is_none(), "{:?}", touches(&mock));
}

#[test]
fn ctrl_and_the_wheel_is_no_pinch_since_nothing_says_when_it_ends() {
    let (mut rt, mock) = app();
    let at = over(&rt, 270.0, 585.0);
    rt.pointer_move(at.0, at.1);
    rt.magnify_event(MagnifyEvent::new(0.2).at(at.0, at.1).wheel(true));
    rt.frame(0.016);
    assert!(touches(&mock).is_empty());
}

#[test]
fn a_drag_with_option_held_moves_two_fingers_mirrored_through_the_middle() {
    let (mut rt, mock) = app();
    let (a, b) = (over(&rt, 270.0, 485.0), over(&rt, 270.0, 285.0));
    rt.physical_input(rune::PhysicalInput::Modifiers(Mods { alt: true, ..Mods::default() }));
    rt.pointer_down(a.0, a.1);
    rt.frame(0.016);
    assert!(rt.find("finger-1").is_some() && rt.find("finger-2").is_some(), "both are shown");
    rt.pointer_move(b.0, b.1);
    rt.pointer_up(b.0, b.1);
    rt.frame(0.016);
    let t: Vec<Vec<String>> = touches(&mock).iter().map(|c| c.split(' ').map(str::to_owned).collect()).collect();
    assert_eq!(t.iter().map(|c| c[1].as_str()).collect::<Vec<_>>(), ["down", "second-down", "move", "second-up", "up"]);
    let y = |c: usize, i: usize| t[c][i].parse::<i32>().unwrap();
    assert_eq!(y(0, 3) + y(1, 3), 1169);
    assert_eq!(y(2, 3) + y(2, 6), 1169);
    assert!((y(2, 3) - 285).abs() < 3);
    assert!(rt.find("finger-1").is_none());
}

#[test]
fn both_fingers_go_down_in_the_smallest_box_that_holds_them_and_stay_on_the_screen() {
    let px = (540, 1170);
    let boxes = [[0, 0, 540, 1170], [20, 300, 520, 700], [200, 480, 300, 520]];
    let find = |at| area(boxes.into_iter(), at, 380.0, px);
    assert_eq!(find((250, 500)), boxes[1], "a label in the box is too small for two");
    assert_eq!(find((250, 900)), boxes[0]);
    assert_eq!(area([].into_iter(), (1, 1), 380.0, px), boxes[0], "no tree");
    // Wider than high: side by side, as far apart as the box allows for zooming out.
    let p = begin((270, 500), boxes[1], 380.0, false);
    assert_eq!((p.across, p.at, p.from), (true, (270, 500), 473.1));
    assert_eq!(fingers(p.at, p.from, p.across, px), ((33, 500), (507, 500)));
    // At an edge the pinch is about a point further in.
    let p = begin((250, 1160), boxes[0], 380.0, false);
    assert_eq!((p.across, p.at, p.from), (false, (250, 979), 380.0));
    assert_eq!(fingers((10, 20), 400.0, false, px), ((10, 0), (10, 220)));
}

/// The test app's Settings tab has a box that says how far it was zoomed.
#[test]
#[ignore = "needs apksim installed and an APK in APKSIM_UI_REAL_APK"]
fn real_shipping_pinches_zoom() {
    let real = Real::launch();
    let port = real.inst.port;
    let mut s = real.state();
    until(&mut s, "a picture", |s| s.shot.is_some() && s.inflight == 0);
    let ask = |c: &str| real.live.command(port, c).unwrap();
    ask("open apksim://composeapp/settings");
    ask("settle 5000");
    // Scroll until the box is well on the screen.
    let label = || -> Option<(f32, i32, i32)> {
        let v: serde_json::Value = serde_json::from_str(&ask("ui tree")).unwrap();
        fn find(v: &serde_json::Value) -> Option<(f32, i32, i32)> {
            let text = v["text"].as_str().or(v["semantics"]["text"].as_str()).unwrap_or("");
            if let Some(z) = text.strip_prefix("Pinch: zoom ") {
                let b: Vec<i32> = v["bounds"].as_array()?.iter().filter_map(|n| n.as_i64()).map(|n| n as i32).collect();
                return Some((z.split('x').next()?.parse().ok()?, (b[0] + b[2]) / 2, (b[1] + b[3]) / 2));
            }
            [&v["windows"], &v["children"]].into_iter().flat_map(|a| a.as_array().into_iter().flatten()).find_map(find)
        }
        find(&v)
    };
    let (w, h) = s.screen_px().unwrap();
    // Into the middle, where mirrored fingers are on it too.
    let mid = h as i32 / 2;
    for _ in 0..30 {
        let y = label().map_or(mid + 260, |l| l.2);
        if (y - mid).abs() < 30 { break; }
        ask(&format!("drag {} {mid} {} {} 600", w / 2, w / 2, mid - (y - mid).clamp(-300, 300)));
        ask("settle 3000");
    }
    let (zoom, x, y) = label().expect("the box is on the screen");
    assert_eq!(zoom, 1.0);
    let (at, size) = ((x as f32, y as f32), (w as f32, h as f32));
    let go = |s: &mut State, delta: f32| {
        for i in 0..10 {
            let e = MagnifyEvent::new(delta).at(at.0, at.1).phase(if i == 0 { GesturePhase::Began } else { GesturePhase::Moved });
            assert!(s.magnify(&e, size));
            std::thread::sleep(std::time::Duration::from_millis(16));
        }
        s.magnify(&MagnifyEvent::new(0.0).at(at.0, at.1).phase(GesturePhase::Ended), size);
        until(s, "the fingers are up", |s| s.inflight == 0 && s.touch.is_none());
        std::thread::sleep(std::time::Duration::from_millis(100));
        ask("settle 3000");
    };
    go(&mut s, 0.03);
    let near = label().unwrap().0;
    println!("a pinch of 1.34 zoomed to {near}");
    assert!((1.1..=1.4).contains(&near), "{near}");
    go(&mut s, -0.05);
    let far = label().unwrap().0;
    println!("one of 0.60 then to {far}");
    assert!(far < near * 0.85, "{far}");
    // Option held: from close to the middle outwards.
    let middle = (size.0 / 2.0, size.1 / 2.0);
    s.press_two((middle.0 - 100.0, middle.1), size);
    for i in 1..=10 { s.drag((middle.0 - 100.0 - 15.0 * i as f32, middle.1), size); std::thread::sleep(std::time::Duration::from_millis(16)); }
    s.release(middle, (middle.0 - 250.0, middle.1), size);
    until(&mut s, "the fingers are up", |s| s.touch.is_none() && s.inflight == 0);
    std::thread::sleep(std::time::Duration::from_millis(100));
    ask("settle 3000");
    println!("Option-drag from 200 to 500 px apart: {far} to {}", label().unwrap().0);
    assert!(label().unwrap().0 > far * 1.3);
    assert!(s.log.iter().all(|l| l.reply.is_ok()), "{:?}", s.log.iter().map(|l| (&l.cmd, &l.reply)).collect::<Vec<_>>());
}
