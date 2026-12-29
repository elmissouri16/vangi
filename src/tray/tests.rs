use rune::Runtime;

use super::*;
use crate::manage::recent::Recent;
use crate::tests::app;

/// The ids and labels of a menu, those of submenus after their own.
fn said(items: &[TrayItem]) -> Vec<String> {
    items.iter().flat_map(|i| match i {
        TrayItem::Action { id, label, .. } => vec![format!("{id}|{label}")],
        TrayItem::Check { id, label, checked, .. } => vec![format!("{id}|{label}|{checked}")],
        TrayItem::Submenu { label, items, .. } => [vec![format!("> {label}")], said(items)].concat(),
        _ => vec![],
    }).collect()
}

fn has(rt: &Runtime<State>, line: &str) -> bool { said(&menu(&rt.state)).iter().any(|l| l == line) }

#[test]
fn it_lists_what_runs_what_was_launched_and_the_way_out() {
    let (mut rt, mock) = app();
    rt.state.manage.recent = vec![Recent { path: "/a/One.apk".into(), missing: false }, Recent { path: "/a/Gone.apk".into(), missing: true }];
    for line in ["> ComposeApp-debug.apk", "show:7400|Show", "own:7400|In Its Own Window|false", "> flutter-gallery.apk", "launch:/a/One.apk|One.apk", "choose|Choose an APK…",
        "console|Show the Console", "settings|Settings…", "quit|Quit Vangi"] { assert!(has(&rt, line), "{line} in {:#?}", said(&menu(&rt.state))); }
    assert!(!said(&menu(&rt.state)).iter().any(|l| l.contains("Gone.apk")), "a file that is gone cannot be launched");
    for p in [7400, 7401, 7402] { let _ = crate::ctl::Backend::command(&*mock, p, "quit"); }
    rt.state.refresh_instances();
    assert!(has(&rt, "|Nothing Is Running"));
}

#[test]
fn its_items_do_what_they_say() {
    let (mut rt, mock) = app();
    rt.update(|s, tx| act(s, "show:7401", tx));
    assert_eq!(rt.state.selected, Some(7401));
    rt.update(|s, tx| act(s, "own:7402", tx));
    assert!(rt.state.detached.has(7402) && has(&rt, "own:7402|In Its Own Window|true"));
    rt.update(|s, tx| act(s, "own:7402", tx));
    assert!(!rt.state.detached.has(7402) && rt.state.stage.contains(&7402));
    rt.update(|s, tx| act(s, "launch:/a/One.apk", tx));
    assert_eq!(rt.state.apk.as_deref(), Some(std::path::Path::new("/a/One.apk")));
    // One click quits: it is two menus deep already.
    rt.update(|s, tx| act(s, "quit:7401", tx));
    assert!(mock.sent().contains(&"quit".to_owned()) && !rt.state.instances.iter().any(|i| i.port == 7401));
    rt.update(|s, tx| act(s, "quit:7401", tx)); // from a menu older than the list
    assert_eq!(rt.state.instances.len(), 2, "and not the app, nor another simulator");
}

#[test]
fn its_picture_is_a_phone_at_both_sizes() {
    for k in [1, 2] {
        let (px, n) = (drawn(k), 18 * k);
        assert_eq!(px.len() as u32, n * n * 4);
        let ink = |x: u32, y: u32| px[((y * n + x) * 4 + 3) as usize];
        assert!(ink(0, 0) == 0 && ink(n - 1, n - 1) == 0, "nothing at the corners");
        assert!(ink(n / 2, k + k / 2) > 100, "its top edge");
        assert_eq!(ink(n / 2, n - 4 * k), 0, "and hollow");
    }
}
