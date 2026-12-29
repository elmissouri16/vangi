use std::time::{Duration, Instant};

use rune::{Env, Key, KeyEvent, Mods, Runtime, TextEdit};

use super::detail;
use super::read::{Count, Switch};
use crate::ctl::Backend;
use crate::model::{State, Tab, parse_tree, parse_tree_since};
use crate::tests::{Real, app, over, pick as choose, tap, until};
use crate::view::view;

const COUNTED: &str = include_str!("../../tests/fixtures/real-ui-tree-counted.json");
const COMPOSE: &str = include_str!("../../tests/fixtures/real-ui-node-compose.json");
const VIEW: &str = include_str!("../../tests/fixtures/real-ui-node-view.json");

fn settle(rt: &mut Runtime<State>) { for _ in 0..60 { rt.frame(1.0 / 60.0); } }

fn write(rt: &mut Runtime<State>, t: &str) { press(rt, Key::Text(t.into()), false); }
fn press(rt: &mut Runtime<State>, key: Key, shift: bool) {
    rt.key(KeyEvent { key, mods: Mods { shift, ..Mods::default() } });
    settle(rt);
}

/// Whether the outline shows this row in full.
fn in_sight(rt: &Runtime<State>, id: &str) -> bool {
    let (Some((row, _)), Some((list, _))) = (rt.presented(&format!("node-{id}")), rt.presented("outline")) else { return false };
    row[1] >= list[1] - 0.5 && row[1] + row[3] <= list[1] + list[3] + 0.5
}

/// Every text in the window.
fn texts(rt: &Runtime<State>) -> Vec<String> { rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect() }
fn says(rt: &Runtime<State>, what: &str) -> bool { texts(rt).iter().any(|t| t.contains(what)) }

fn asked(mock: &crate::mock::Mock) -> Vec<String> { mock.sent().into_iter().filter(|c| c.starts_with("ui node")).collect() }

/// The mock with `cells` more cells of four nodes each.
fn large(cells: usize) -> (Runtime<State>, std::sync::Arc<crate::mock::Mock>) {
    let (mut rt, mock) = app();
    tap(&mut rt, "tab-inspect");
    rt.state.send(format!("open apksim://inspect?cells={cells}"));
    tap(&mut rt, "tab-inspect");
    (rt, mock)
}

#[test]
fn all_of_a_large_tree_is_there_and_only_the_rows_in_sight_are_built() {
    let (mut rt, _) = large(1500);
    let n = rt.state.tree.as_ref().unwrap().nodes.len();
    assert!(n > 6000, "{n}");
    assert_eq!(rt.state.visible().len(), n);
    let built = |rt: &Runtime<State>| rt.elements().iter().filter(|e| e.key.as_deref().is_some_and(|k| k.starts_with("node-"))).count();
    assert!((10..200).contains(&built(&rt)), "{} rows built", built(&rt));
    let (x, y) = rt.find("outline").unwrap();
    rt.wheel(x, y, -1e7);
    settle(&mut rt);
    assert!(in_sight(&rt, "c90") || in_sight(&rt, "c6999"), "the end can be reached");
    assert!(built(&rt) < 200);
}

#[test]
fn a_node_picked_on_the_screen_is_unfolded_and_scrolled_to() {
    let (mut rt, _) = large(500);
    rt.state.tab = Tab::Device;
    rt.state.collapsed.insert("c14".into());
    tap(&mut rt, "nav-pick");
    assert!(rt.find("outline").is_none(), "another tab is open");
    let (x, y) = over(&rt, 450.0, 1090.0); // the button after the list's two thousand nodes
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.picked.as_deref(), Some("c90"));
    assert!(in_sight(&rt, "c90"));
    // One inside the folded list, from the open tab.
    let (x, y) = over(&rt, 100.0, 240.0);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert_eq!(rt.state.picked.as_deref(), Some("c21"));
    assert!(rt.state.collapsed.is_empty() && in_sight(&rt, "c21"));
    // A click on a row moves nothing.
    let before = rt.presented("node-c20").unwrap().0;
    tap(&mut rt, "node-c20");
    settle(&mut rt);
    assert_eq!(rt.presented("node-c20").unwrap().0, before);
}

#[test]
fn a_search_counts_its_matches_steps_through_them_and_unfolds_the_way() {
    let (mut rt, _) = large(300);
    rt.state.collapsed.insert("c14".into());
    tap(&mut rt, "search");
    write(&mut rt, "CELL 29");
    let at = |rt: &Runtime<State>| rt.state.picked.clone().unwrap_or_default();
    assert!(says(&rt, "11 found"), "Cell 29 and 290 to 299: {:?}", rt.state.inspect.hits.len());
    assert!(rt.state.collapsed.contains("c14"), "typing alone moves nothing");
    press(&mut rt, Key::Enter, false);
    assert_eq!(at(&rt), "c1118");
    assert!(rt.state.collapsed.is_empty() && in_sight(&rt, "c1118") && says(&rt, "1 of 11"));
    press(&mut rt, Key::Enter, false);
    assert!(at(&rt) == "c2162" && in_sight(&rt, "c2162") && says(&rt, "2 of 11"));
    press(&mut rt, Key::Enter, true);
    assert_eq!(at(&rt), "c1118", "Shift goes back");
    tap(&mut rt, "find-back");
    settle(&mut rt);
    assert!(at(&rt) == "c2198" && in_sight(&rt, "c2198"), "round the end: {}", at(&rt));
    tap(&mut rt, "find-next");
    assert_eq!(at(&rt), "c1118");

    let found = |rt: &mut Runtime<State>, q: &str| {
        rt.state.inspect.query = TextEdit::new(q);
        super::search(&mut rt.state);
        let t = rt.state.tree.as_ref().unwrap();
        rt.state.inspect.hits.iter().map(|i| t.nodes[*i as usize].id.clone()).collect::<Vec<_>>()
    };
    assert_eq!(found(&mut rt, "c13"), ["c13"], "an id is met whole");
    assert_eq!(found(&mut rt, "#add-trip"), ["c90"], "a test tag, as the row writes it");
    assert_eq!(found(&mut rt, "androidcomposeview"), ["v7"], "a class");
    assert_eq!(found(&mut rt, "rename").len(), 3, "a description or a tag");
    assert_eq!(found(&mut rt, "sizeelement").len(), 0, "modifiers are on nearly every node, so they are left out");
    assert!(found(&mut rt, "  ").is_empty());

    rt.state.inspect.query = TextEdit::default();
    tap(&mut rt, "search");
    write(&mut rt, "nothing like it");
    assert!(says(&rt, "None") && rt.find("find-next").is_none());
    press(&mut rt, Key::Escape, false);
    assert!(rt.state.inspect.query.text.is_empty() && rt.find("found").is_none());
}

#[test]
fn details_are_asked_for_the_picked_node_only_and_again_only_with_a_new_revision() {
    let (mut rt, mock) = app();
    tap(&mut rt, "tab-inspect");
    assert!(asked(&mock).is_empty(), "nothing is picked");
    tap(&mut rt, "node-c13");
    assert_eq!(asked(&mock), ["ui node c13"]);
    assert!(says(&rt, "Modifiers") && says(&rt, "horizontal 12.0.dp"), "{:?}", texts(&rt));
    rt.state.refresh_view();
    tap(&mut rt, "node-c13");
    assert_eq!(asked(&mock).len(), 1, "the tree has not moved");
    rt.state.send("ui names on");
    assert_eq!(asked(&mock).len(), 2, "now it has");
    tap(&mut rt, "tab-device");
    rt.state.send("ui names off");
    assert_eq!(asked(&mock).len(), 2, "nobody is looking");
    tap(&mut rt, "tab-inspect");
    assert_eq!(asked(&mock).len(), 3);
}

#[test]
fn a_value_and_the_id_can_be_copied() {
    let (mut rt, _) = app();
    let board = rune::clipboard::memory();
    rt.use_clipboard(&board);
    tap(&mut rt, "tab-inspect");
    tap(&mut rt, "node-c13");
    tap(&mut rt, "copy-id");
    settle(&mut rt);
    assert_eq!(board.text().as_deref().map(String::as_str), Some("c13"));
    assert!(says(&rt, "Copied"));
    tap(&mut rt, "copy-0-0");
    settle(&mut rt);
    assert_eq!(board.text().as_deref().map(String::as_str), Some("0, 240 – 144, 305"));
}

#[test]
fn the_switches_show_the_simulators_state_and_the_busiest_stands_out() {
    let (mut rt, mock) = app();
    tap(&mut rt, "tab-inspect");
    let on = |rt: &Runtime<State>| { let x = &rt.state.tree.as_ref().unwrap().extra; (x.names.clone(), x.counting.clone()) };
    assert_eq!(on(&rt), (Switch::Off, Switch::Off), "nothing is switched on by looking");
    assert!(!mock.sent().iter().any(|c| c.starts_with("ui names") || c.starts_with("ui recomp")));
    // Switched on elsewhere: the menu follows.
    let _ = mock.command(7400, "ui names on");
    rt.state.refresh_view();
    assert_eq!(on(&rt), (Switch::On, Switch::Off));
    choose(&mut rt, "compose", "counts");
    assert_eq!(on(&rt), (Switch::On, Switch::On));
    assert!(rt.find("stale").is_some(), "the screen was built before");
    tap(&mut rt, "rebuild");
    assert!(mock.sent().contains(&"recreate".to_owned()) && rt.find("stale").is_none());
    settle(&mut rt);
    assert!(rt.find("ran-c21").is_some() && rt.find("ran-c13").is_none() && says(&rt, "×128"));
    // Folded, its card answers for it.
    tap(&mut rt, "fold-c20");
    settle(&mut rt);
    assert!(rt.find("node-c21").is_none() && rt.find("ran-c20").is_some());
    assert_eq!(texts(&rt).iter().filter(|t| *t == "×128").count(), 2, "beside Busiest and on the card");
}

#[test]
fn the_busiest_can_be_gone_to_and_the_counts_reset() {
    let (mut rt, _) = app();
    tap(&mut rt, "tab-inspect");
    rt.state.send("ui recompositions on");
    rt.state.send("recreate");
    rt.state.collapsed.insert("c14".into());
    tap(&mut rt, "tab-inspect");
    tap(&mut rt, "busiest");
    settle(&mut rt);
    assert_eq!(rt.state.picked.as_deref(), Some("c21"));
    assert!(in_sight(&rt, "c21") && says(&rt, "Text ran 128 times"));
    choose(&mut rt, "compose", "counts-reset");
    settle(&mut rt);
    assert!(rt.find("busiest-none").is_some() && rt.find("ran-c21").is_none());
}

#[test]
fn a_release_build_says_so_instead_of_offering_switches() {
    let (mut rt, _) = app();
    tap(&mut rt, "tab-inspect");
    tap(&mut rt, "inst-7401");
    assert!(rt.find("no-names").is_some() && rt.find("compose").is_none());
    assert!(says(&rt, "A release build"));
}

#[test]
fn folds_belong_to_their_simulator() {
    let (mut rt, _) = app();
    tap(&mut rt, "tab-inspect");
    tap(&mut rt, "fold-c14");
    tap(&mut rt, "inst-7401");
    assert!(rt.state.collapsed.is_empty(), "its c14 is another element");
    tap(&mut rt, "inst-7400");
    assert!(rt.state.collapsed.contains("c14"));
}

/// The selected simulators' ports are taken by new processes, running the same app.
fn started_anew(s: &mut State, port: u16) {
    let list = s.instances.iter().cloned().map(|mut i| { if i.port == port { i.pid += 1000; } i }).collect();
    s.apply(crate::model::Msg::Instances(list, None));
}

#[test]
fn folds_do_not_pass_to_the_next_process_on_a_port() {
    let (mut rt, _) = app();
    tap(&mut rt, "tab-inspect");
    tap(&mut rt, "fold-c14");
    started_anew(&mut rt.state, 7400);
    assert_eq!(rt.state.selected, Some(7400));
    assert!(rt.state.collapsed.is_empty(), "its ids are given out anew: c14 is another element");
    // The same while another one is selected.
    rt.frame(1.0 / 60.0);
    tap(&mut rt, "fold-c14");
    tap(&mut rt, "inst-7401");
    started_anew(&mut rt.state, 7400);
    rt.state.select(7400);
    assert!(rt.state.collapsed.is_empty());
}

/// The first simulator does not answer `ui node` until it is let go of.
struct Stuck { inner: crate::mock::Mock, hangs: std::sync::Mutex<()> }
impl Backend for Stuck {
    fn instances(&self) -> Vec<crate::model::Instance> { self.inner.instances() }
    fn command(&self, p: u16, c: &str) -> Result<String, String> {
        let _wait = (p == 7400 && c.starts_with("ui node")).then(|| self.hangs.lock().unwrap());
        self.inner.command(p, c)
    }
    fn screenshot(&self, i: &crate::model::Instance) -> Result<crate::model::Shot, String> { self.inner.screenshot(i) }
    fn launch(&self, a: &str) -> Result<String, String> { self.inner.launch(a) }
}

#[test]
fn details_do_not_wait_for_another_simulator_that_is_stuck() {
    let b = std::sync::Arc::new(Stuck { inner: crate::mock::Mock::new(), hangs: Default::default() });
    let mut s = State { backend: b.clone(), auto: false, tab: Tab::Inspect, ..State::default() };
    let hangs = b.hangs.lock().unwrap();
    s.refresh_instances();
    until(&mut s, "the first tree", |s| s.tree.is_some());
    super::show(&mut s, "c13", "");
    s.select(7401);
    until(&mut s, "the second tree", |s| s.tree.is_some());
    super::show(&mut s, "v5", "");
    until(&mut s, "the second one's details", |s| s.inspect.detail.as_ref().is_some_and(|d| d.0 == "v5" && d.2.is_ok()));
    drop(hangs);
    until(&mut s, "the late answer", |_| asked(&b.inner).iter().any(|c| c == "ui node c13"));
    std::thread::sleep(Duration::from_millis(20));
    s.drain();
    assert!(s.inspect.detail.as_ref().is_some_and(|d| d.0 == "v5") && !s.inspect.asking);
}

// ── what apksim sends ──────────────────────────────────────────────────────

/// A real tree with names and counts, after two taps on its counter.
#[test]
fn counts_go_to_the_first_node_of_the_composable_that_ran() {
    let t = parse_tree(COUNTED).unwrap().unwrap();
    assert_eq!((&t.extra.names, &t.extra.counting, t.extra.density), (&Switch::On, &Switch::On, 2.0));
    assert!(!t.extra.stale && !t.extra.pending && !t.extra.lost && !t.extra.minified && t.extra.hosts == 1);
    let counts: Vec<_> = t.extra.counts.iter().map(|(i, c)| (t.nodes[*i as usize].id.as_str(), c.clone())).collect();
    assert_eq!(counts, [("c220", Count { ran: 2, skipped: 0, name: "BasicText".into() })], "Counter and the text in it ran together: one badge");
    assert_eq!(t.extra.busiest.map(|i| t.nodes[i as usize].id.as_str()), Some("c220"));
}

#[test]
fn a_table_of_calls_is_kept_while_apksim_leaves_it_out() {
    let first = parse_tree(COUNTED).unwrap().unwrap();
    // The same tree as it comes when the table has not changed.
    let mut v: serde_json::Value = serde_json::from_str(COUNTED).unwrap();
    fn strip(v: &mut serde_json::Value) {
        match v {
            serde_json::Value::Object(o) => { if o.contains_key("callsRev") { o.remove("calls"); } o.values_mut().for_each(strip) }
            serde_json::Value::Array(a) => a.iter_mut().for_each(strip),
            _ => {}
        }
    }
    strip(&mut v);
    let raw = v.to_string();
    let next = parse_tree_since(&raw, Some(&first.extra.calls)).unwrap().unwrap();
    assert_eq!(next.extra.counts, first.extra.counts);
    let without = parse_tree_since(&raw, Some(&Default::default())).unwrap().unwrap();
    assert!(without.extra.lost && without.extra.counts.is_empty());
    assert!(!parse_tree(&raw).unwrap().unwrap().extra.lost, "asked for whole, there is no more to ask for");
}

#[test]
fn a_deep_tree_is_read_whole() {
    let mut raw = String::from(r#"{"rev":1,"windows":["#);
    for i in 0..300 { raw += &format!(r#"{{"id":"c{i}","type":"compose","children":["#); }
    raw += &"]}".repeat(300);
    raw += "]}";
    assert_eq!(parse_tree(&raw).unwrap().unwrap().nodes.len(), 300);
}

#[test]
fn what_an_app_cannot_offer_is_said() {
    let x = |c: &str| parse_tree(&format!(r#"{{"rev":1,{c}"windows":[]}}"#)).unwrap().unwrap().extra;
    assert_eq!(x("").names, Switch::Unknown, "an apksim without them");
    let none = x(r#""compose":{"names":"unavailable","namesNote":"no Compose","recompositions":"unavailable"},"#);
    assert_eq!((none.names, none.counting), (Switch::Unavailable("no Compose".into()), Switch::Unavailable("no Compose".into())));
    let old = x(r#""compose":{"names":"on","recompositions":"unavailable","recompositionsNote":"Compose 1.9"},"#);
    assert_eq!((old.names, old.counting), (Switch::On, Switch::Unavailable("Compose 1.9".into())));
}

fn value<'a>(d: &'a detail::Detail, section: &str, key: &str) -> Option<&'a str> {
    d.sections.iter().find(|s| s.title == section)?.rows.iter().find(|r| r.0 == key).map(|r| r.1.as_str())
}

#[test]
fn a_compose_nodes_details_are_sorted_and_cleaned_up() {
    let d = detail::parse(COMPOSE, 2.0).unwrap();
    println!("{d:#?}");
    assert_eq!(value(&d, "Place", "Size"), Some("144 × 65 px · 72 × 32.5 dp"));
    assert_eq!(value(&d, "Modifiers", "padding"), Some("horizontal 12.0.dp\nvertical 8.0.dp"));
    assert!(value(&d, "Modifiers", "background").unwrap().starts_with("color #FF2E7D32"));
    assert!(!value(&d, "Modifiers", "clickable").unwrap().contains("null"));
    assert_eq!(value(&d, "Semantics", "TestTag"), Some("inspect_count"));
    assert!(value(&d, "Semantics", "Actions").unwrap().contains("OnClick"));
    assert_eq!(value(&d, "Parameters of BasicText", "softWrap"), Some("true"));
    assert!(value(&d, "Called from", "Counter").unwrap().ends_with("· ran 2, skipped 0"));
    assert!(!d.sections.iter().any(|s| s.title == "Other"), "every key has its place");
}

#[test]
fn a_views_details_leave_out_what_says_nothing() {
    let d = detail::parse(VIEW, 2.0).unwrap();
    println!("{d:#?}");
    assert_eq!(value(&d, "Layout parameters", "class"), Some("LinearLayout$LayoutParams"));
    assert_eq!(value(&d, "Layout parameters", "margins"), Some("0, 0, 0, 4"));
    assert_eq!(value(&d, "Text", "sizeSp"), Some("14"));
    assert_eq!(value(&d, "XML attributes", "layout_width"), Some("wrap_content"));
    assert_eq!(value(&d, "Place", "Padding"), None);
    assert!(!d.no_attributes && !d.sections.iter().any(|s| s.title == "Other" || s.title == "Background"));
    // Keys apksim adds later show as they come.
    let d = detail::parse(r#"{"rev":1,"id":"v1","attributesNote":"not recorded","brandNew":{"a":[1,2]}}"#, 2.0).unwrap();
    assert!(d.no_attributes);
    assert_eq!(value(&d, "Other", "brandNew.a"), Some("1, 2"));
}

/// Times for the largest tree one is likely to meet. Run it with `--release`.
#[test]
#[ignore = "prints times"]
fn speed_of_a_large_tree() { for cells in [200, 1500] { speed(cells); } }

fn speed(cells: usize) {
    let (mut rt, mock) = large(cells);
    let time = |what: &str, n: u32, f: &mut dyn FnMut()| { let t = Instant::now(); for _ in 0..n { f(); } println!("{what}: {:?}", t.elapsed() / n); };
    let raw = mock.command(7400, "ui tree").unwrap();
    println!("{} nodes, {} KB", rt.state.tree.as_ref().unwrap().nodes.len(), raw.len() / 1024);
    time("read (off the UI thread)", 20, &mut || { std::hint::black_box(parse_tree(&raw).unwrap()); });
    let mut kept: Vec<_> = (0..20).map(|_| parse_tree(&raw).unwrap()).collect();
    time("drop a tree", 20, &mut || { kept.pop(); });
    rt.state.inspect.query = TextEdit::new("cell 12");
    time("search", 100, &mut || super::search(&mut rt.state));
    let s = &rt.state;
    time("rows, unfolded", 100, &mut || { std::hint::black_box(super::rows(s.tree.as_ref().unwrap(), &s.collapsed)); });
    let folded = ["c20".to_owned()].into();
    time("rows, with a fold", 100, &mut || { std::hint::black_box(super::rows(s.tree.as_ref().unwrap(), &folded)); });
    let mut i = 0;
    time("a frame that picks another node", 60, &mut || { i += 1; rt.update(|s, _| super::step(s, false)); rt.frame(1.0 / 120.0); });
    let (x, y) = rt.find("outline").unwrap();
    time("a frame of scrolling", 120, &mut || { rt.wheel(x, y, -200.0); rt.frame(1.0 / 120.0); });
}

// ── a real apksim ──────────────────────────────────────────────────────────

/// Names, counts, details and picking on apksim's own inspection screen, driven through the window's view.
#[test]
#[ignore = "needs apksim installed and an APK in VANGI_REAL_APK"]
fn real_inspect_names_counts_and_details() {
    let real = Real::launch();
    let port = real.inst.port;
    let mut s = real.state();
    s.tab = Tab::Inspect;
    until(&mut s, "a tree", |s| s.tree.is_some() && s.inflight == 0);
    let status = |k: &str| { let v: serde_json::Value = serde_json::from_str(&real.live.command(port, "ui").unwrap()).unwrap(); v[k].as_str().unwrap().to_owned() };
    assert_eq!((status("names"), status("recompositions")), ("off".into(), "off".into()), "looking switches nothing on");
    let refresh = |s: &mut State, what: &str, done: &dyn Fn(&State) -> bool| {
        let end = Instant::now() + Duration::from_secs(20);
        while !done(s) {
            assert!(Instant::now() < end, "never happened: {what}");
            s.refresh_view();
            std::thread::sleep(Duration::from_millis(50));
            s.drain();
        }
    };

    s.send("ui recompositions on");
    refresh(&mut s, "a screen from before the switch", &|s| s.tree.as_ref().unwrap().extra.stale);
    assert_eq!(s.tree.as_ref().unwrap().extra.counting, Switch::On);
    s.send("recreate");
    refresh(&mut s, "names after a rebuild", &|s| { let t = s.tree.as_ref().unwrap(); !t.extra.stale && !t.extra.pending && t.nodes.iter().any(|n| n.title == "Column") });

    // A thousand nodes.
    real.live.command(port, "open apksim://inspect").unwrap();
    let tag = |s: &State, tag: &str| s.tree.as_ref().unwrap().nodes.iter().find(|n| n.detail.contains(tag)).cloned();
    refresh(&mut s, "the inspection screen", &|s| tag(s, "#inspect_count").is_some() && !s.tree.as_ref().unwrap().extra.pending);
    let n = tag(&s, "#inspect_count").unwrap();
    println!("{} nodes", s.tree.as_ref().unwrap().nodes.len());
    let (x, y) = ((n.bounds[0] + n.bounds[2]) / 2, (n.bounds[1] + n.bounds[3]) / 2);
    s.send("ui recompositions reset");
    for _ in 0..3 { s.send(format!("tap {x} {y}")); }
    let ran = |s: &State, id: &str| { let t = s.tree.as_ref().unwrap(); t.nodes.iter().position(|n| n.id == id).and_then(|i| t.extra.counts.get(&(i as u32)).cloned()) };
    refresh(&mut s, "three runs", &|s| ran(s, &n.id).is_some_and(|c| c.ran == 3));
    println!("{:?}", ran(&s, &n.id));
    // A new revision that changes nothing in the composition: apksim leaves the table out and the counts stay.
    let rev = s.tree.as_ref().unwrap().rev;
    real.live.command(port, "ui attributes on").unwrap();
    refresh(&mut s, "a later tree", &|s| s.tree.as_ref().unwrap().rev > rev);
    assert!(ran(&s, &n.id).is_some_and(|c| c.ran == 3));

    // While counting, the tree is looked at once a second even if no frame comes; not from another tab.
    until(&mut s, "a stream, and quiet", |s| s.stream.is_some() && s.inflight == 0);
    super::tick(&mut s);
    assert_eq!(s.inflight, 1);
    until(&mut s, "its answer", |s| s.inflight == 0);
    s.tab = Tab::Log;
    super::tick(&mut s);
    assert_eq!(s.inflight, 0);
    s.tab = Tab::Inspect;

    // Picked where it is on the screen, with its details.
    let n = tag(&s, "#inspect_count").unwrap();
    s.pick_at(((n.bounds[0] + n.bounds[2]) / 2, (n.bounds[1] + n.bounds[3]) / 2));
    until(&mut s, "its details", |s| s.picked.as_deref() == Some(&n.id) && s.inspect.detail.as_ref().is_some_and(|d| d.0 == n.id));
    let d = s.inspect.detail.as_ref().unwrap().2.as_ref().unwrap();
    assert_eq!(value(d, "Semantics", "TestTag"), Some("inspect_count"));
    assert!(value(d, "Called from", "Counter").unwrap().contains("ran 3"));
    let t = Instant::now();
    for _ in 0..50 { real.live.command(port, &format!("ui node {}", n.id)).unwrap(); }
    println!("ui node: {:?}", t.elapsed() / 50);

    // Every node of the screen has details that parse, with no key left without a place.
    let (nodes, density) = { let t = s.tree.as_ref().unwrap(); (t.nodes.iter().map(|n| n.id.clone()).collect::<Vec<_>>(), t.extra.density) };
    let mut other = std::collections::BTreeSet::new();
    for id in &nodes {
        match real.live.command(port, &format!("ui node {id}")).and_then(|r| detail::parse(&r, density)) {
            Ok(d) => other.extend(d.sections.into_iter().filter(|s| s.title == "Other").flat_map(|s| s.rows).map(|r| r.0)),
            Err(e) => println!("{id}: {e}"),
        }
    }
    println!("keys without a place: {other:?}");

    // A view's XML attributes: offered while they are not recorded, and there once the button has done its two commands.
    let titled = |s: &State| tag(s, "#inspect_title").map(|n| n.id);
    let about = |s: &State| titled(s).and_then(|id| real.live.command(port, &format!("ui node {id}")).ok()).map(|r| detail::parse(&r, density).unwrap());
    let old = titled(&s);
    s.send("ui attributes off");
    s.send("recreate");
    refresh(&mut s, "a rebuilt view", &|s| titled(s).is_some() && titled(s) != old && about(s).is_some_and(|d| d.no_attributes));
    s.picked = titled(&s);
    super::sync(&mut s);
    until(&mut s, "its details", |s| s.inspect.detail.as_ref().is_some_and(|d| Some(&d.0) == s.picked.as_ref()));
    let mut rt = Runtime::new(s, view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    // It is at the end of the card, below what shows.
    let (x, y) = rt.find("detail").unwrap();
    rt.wheel(x, y + 60.0, -4000.0);
    settle(&mut rt);
    tap(&mut rt, "attributes");
    let mut s = rt.state;
    refresh(&mut s, "XML attributes", &|s| about(s).is_some_and(|d| !d.no_attributes && d.sections.iter().any(|s| s.title == "XML attributes")));

    // Deeper than JSON parsers like.
    real.live.command(port, "open apksim://inspect?cells=2&depth=150").unwrap();
    refresh(&mut s, "a deep tree", &|s| s.tree.as_ref().unwrap().nodes.iter().any(|n| n.depth > 150));
    s.send("ui recompositions off");
    s.send("ui names off");
    refresh(&mut s, "both off", &|s| { let x = &s.tree.as_ref().unwrap().extra; x.names == Switch::Off && x.counting == Switch::Off });
    assert!(s.log.iter().all(|l| l.reply.is_ok()), "{:?}", s.log.iter().filter_map(|l| l.reply.as_ref().err()).collect::<Vec<_>>());

    // And the view draws it.
    let mut rt = Runtime::new(s, view, (1160.0, 720.0), Env { system_dark: true, scale: 1.0 });
    settle(&mut rt);
    assert!(rt.find("outline").is_some());
}
