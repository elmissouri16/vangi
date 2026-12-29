//! The inspector: the UI tree as an outline that can be searched, how often its composables ran, and
//! everything apksim knows of the element picked in it.
//!
//! The outline and the search work on the tree already on hand, which has every node; `ui find` would
//! ask again and knows only what accessibility sees. Only the details of the picked element are asked
//! for, once for each revision of the tree.

mod detail;
mod mocked;
mod read;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use rune::tok::{radius, space, type_};
use rune::{Color, El, Key, KeyEvent, PopupItem, PopupMenu, ScrollSpec, TextEdit, Tx, col, el, row, text, text_input};

use crate::model::{Node, State, Tab, Tree};
use crate::ui::{NOTE, Ui};
use detail::Detail;
use read::Switch;

pub use mocked::{Mocked, answer as mock, tree as mock_tree};
pub use read::{Calls, Extra, extra};

#[derive(Default)]
pub struct Inspect {
    /// What to look for in the tree.
    pub query: TextEdit,
    /// The nodes that match, by their place in the tree, in its order.
    hits: Vec<u32>,
    /// The picked element's id, the tree's revision when it was read, and what was read.
    detail: Option<(String, u64, Result<Detail, String>)>,
    asking: bool,
    /// The value copied last, to say so.
    copied: Option<String>,
    /// The process the folds in `State::collapsed` belong to, and the others' folds. Not by port: the next one there gives
    /// out the same ids anew.
    pid: Option<u32>,
    folds: HashMap<u32, HashSet<String>>,
}

const ROW: f32 = 24.0;
/// The most a row is moved in, however deep it is, so that its name stays in the panel.
const INDENT: f32 = 170.0;
/// Fewer runs than this never stand out.
const FEW: u64 = 5;

/// About once a second while the window can be seen.
pub fn tick(s: &mut State) {
    // The tree is read when frames come. What recomposes without drawing, or is still being named, sends
    // none. An unchanged tree costs the app nothing.
    let due = s.tree.as_ref().is_some_and(|t| t.extra.pending || t.extra.counting == Switch::On);
    if s.on_show(Tab::Inspect) && s.stream.is_some() && due { s.refresh_view(); }
}

/// Another simulator is selected, or none.
pub fn switched(s: &mut State) {
    let folds = std::mem::take(&mut s.collapsed);
    if let Some(p) = s.inspect.pid { s.inspect.folds.insert(p, folds); }
    s.inspect.pid = s.current().map(|i| i.pid);
    if let Some(f) = s.inspect.pid.and_then(|p| s.inspect.folds.remove(&p)) { s.collapsed = f; }
    let live = &s.instances;
    s.inspect.folds.retain(|p, f| !f.is_empty() && live.iter().any(|i| i.pid == *p));
    // The last one's answer is not waited for: it may be stuck.
    (s.inspect.detail, s.inspect.asking) = (None, false);
    search(s);
}

/// A new tree is on hand.
pub fn tree_changed(s: &mut State) {
    if let Some(t) = s.tree.as_mut().filter(|t| t.extra.lost) {
        // Revision 0 is asked for whole.
        t.rev = 0;
        s.refresh_view();
        return;
    }
    // Ids are never used again, so folds of elements that are gone only take room.
    if s.collapsed.len() > 1000 {
        if let Some(t) = &s.tree {
            let live: HashSet<&str> = t.nodes.iter().map(|n| n.id.as_str()).collect();
            s.collapsed.retain(|c| live.contains(c.as_str()));
        }
    }
    search(s);
    sync(s);
}

/// Reads the picked element's details if they are on show and not those of the tree's revision. One
/// read at a time; when it is answered this looks again.
pub fn sync(s: &mut State) {
    if !s.on_show(Tab::Inspect) || s.inspect.asking { return; }
    let (Some((port, pid)), Some(id), Some(t)) = (s.current().map(|i| (i.port, i.pid)), s.picked.clone(), &s.tree) else { return };
    if s.inspect.detail.as_ref().is_some_and(|d| d.0 == id && d.1 == t.rev) || s.picked_node().is_none() { return; }
    let (rev, density) = (t.rev, t.extra.density);
    s.inspect.asking = true;
    let ask = format!("ui node {id}");
    s.background(move |b| b.command(port, &ask).and_then(|r| detail::parse(&r, density)), move |s, read| {
        if s.current().is_none_or(|i| i.pid != pid) { return false; }
        s.inspect.asking = false;
        let mut news = false;
        if s.picked.as_ref() == Some(&id) {
            news = s.inspect.detail.as_ref().is_none_or(|d| d.0 != id || d.2 != read);
            s.inspect.detail = Some((id, rev, read));
        }
        sync(s);
        news
    });
}

/// Picks an element of the tree, unfolding what it is in.
fn pick(s: &mut State, index: u32) {
    let Some(t) = &s.tree else { return };
    let Some(n) = t.nodes.get(index as usize) else { return };
    let mut depth = n.depth;
    for above in t.nodes[..index as usize].iter().rev() {
        if depth == 0 { break; }
        if above.depth < depth { s.collapsed.remove(&above.id); depth = above.depth; }
    }
    let id = n.id.clone();
    pick_id(s, id);
}

fn pick_id(s: &mut State, id: String) {
    if s.picked.as_ref() != Some(&id) { s.inspect.copied = None; }
    s.picked = Some(id);
    sync(s);
}

// ── search ─────────────────────────────────────────────────────────────────

/// The attributes a search looks at, beside the name on the row and the id.
const SEARCHED: [&str; 14] = ["text", "desc", "hint", "resId", "testTag", "class", "name", "title", "semantics.text", "semantics.desc",
    "semantics.testTag", "semantics.role", "semantics.stateDesc", "src"];

/// `needle` is in lower case.
fn holds(hay: &str, needle: &str) -> bool {
    if !hay.is_ascii() || !needle.is_ascii() { return hay.to_lowercase().contains(needle); }
    let (h, n) = (hay.as_bytes(), needle.as_bytes());
    let Some(&first) = n.first() else { return true };
    h.len() >= n.len() && h[..=h.len() - n.len()].iter().enumerate().any(|(i, c)| c.to_ascii_lowercase() == first && h[i..i + n.len()].eq_ignore_ascii_case(n))
}

fn matches(n: &Node, needle: &str) -> bool {
    n.id.eq_ignore_ascii_case(needle) || holds(&n.title, needle)
        || n.fields.iter().any(|(k, v)| SEARCHED.contains(&k.as_str()) && holds(v, needle))
}

fn search(s: &mut State) {
    s.inspect.hits.clear();
    // `#save` is how the outline writes an id or a test tag.
    let q = s.inspect.query.text.trim().trim_start_matches('#').to_lowercase();
    if q.is_empty() { return; }
    let Some(t) = &s.tree else { return };
    s.inspect.hits.extend((0u32..).zip(&t.nodes).filter(|(_, n)| matches(n, &q)).map(|(i, _)| i));
}

/// Picks the next match after the picked element, or the one before it, going round at the ends.
fn step(s: &mut State, back: bool) {
    let hits = &s.inspect.hits;
    let (Some(&first), Some(&last)) = (hits.first(), hits.last()) else { return };
    let next = match (picked_index(s), back) {
        (Some(p), false) => hits.iter().copied().find(|h| *h > p).unwrap_or(first),
        (Some(p), true) => hits.iter().rev().copied().find(|h| *h < p).unwrap_or(last),
        (None, false) => first,
        (None, true) => last,
    };
    pick(s, next);
}

fn picked_index(s: &State) -> Option<u32> {
    let id = s.picked.as_deref()?;
    s.tree.as_ref()?.nodes.iter().position(|n| n.id == id).map(|i| i as u32)
}

/// Shows an element and a search, for a scene.
pub fn show(s: &mut State, id: &str, query: &str) {
    s.inspect.query = TextEdit::new(query);
    search(s);
    let at = s.tree.iter().flat_map(|t| &t.nodes).position(|n| n.id == id);
    if let Some(i) = at { pick(s, i as u32); }
}

/// Goes to what ran most, for a scene.
pub fn show_busiest(s: &mut State) {
    if let Some(i) = s.tree.as_ref().and_then(|t| t.extra.busiest) { pick(s, i); }
}

// ── the outline ────────────────────────────────────────────────────────────

/// The nodes the outline shows, by their place in the tree: everything below a folded node is skipped.
pub fn rows(tree: &Tree, collapsed: &HashSet<String>) -> Vec<u32> {
    if collapsed.is_empty() { return (0..tree.nodes.len() as u32).collect(); }
    let mut out = Vec::with_capacity(tree.nodes.len());
    let mut skip: Option<usize> = None;
    for (i, n) in (0u32..).zip(&tree.nodes) {
        if skip.is_some_and(|d| n.depth > d) { continue; }
        skip = (n.has_kids && collapsed.contains(&n.id)).then_some(n.depth);
        out.push(i);
    }
    out
}

/// Changes whenever the outline may have other rows, so that their keys are not made and compared each frame.
fn rows_version(s: &State, tree: &Tree) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let of = |x: &dyn Fn(&mut DefaultHasher)| { let mut h = DefaultHasher::new(); x(&mut h); h.finish() };
    // A set has no order, so its members are added up.
    let folds = s.collapsed.iter().fold(0u64, |a, c| a.wrapping_add(of(&|h| c.hash(h))));
    of(&|h| (s.selected, tree.rev, tree.nodes.len(), folds).hash(h))
}

/// The Inspector tab, for the selected simulator. It fills the panel and scrolls itself.
pub fn view(s: &State, ui: Ui) -> El {
    let Some(tree) = &s.tree else { return ui.note("tree-reading", "Reading the UI tree…") };
    let shown = Rc::new(rows(tree, &s.collapsed));
    let picked = picked_index(s);
    let step_in = INDENT / shown.iter().map(|i| tree.nodes[*i as usize].depth).max().unwrap_or(0).max(1) as f32;
    let step_in = step_in.clamp(4.0, 12.0);
    let (keys, built) = (shown.clone(), shown.clone());
    // Only a row that is there can be scrolled to; one that comes later is a change, and is.
    let selected = picked.filter(|p| shown.binary_search(p).is_ok()).map(|p| format!("node-{}", tree.nodes[p as usize].id));
    let list = col().key("tree").w_full()
        .virtual_rows_key_with(shown.len(), ROW, move |s: &State, i, emit| match at(s, &keys, i) {
            Some((_, n)) => emit(&format!("node-{}", n.id)),
            None => emit(&format!("gone-{i}")),
        }, move |s: &State, i| match at(s, &built, i) {
            Some((at, n)) => node_row(at, n, s, ui, step_in),
            None => el().h(ROW),
        })
        .virtual_rows_version(rows_version(s, tree)).virtual_row_heights(|_: &State, _| ROW).virtual_row_heights_version(0)
        .reveal_selected(true).virtual_selected_row(selected.as_deref());

    let count = text(format!("{} elements", tree.nodes.len())).key("tree-count").font(NOTE).color(ui.t.text_secondary);
    let side = row().gap(space::S3).center_y().child(count);
    let side = match compose_menu(tree, ui) { Some(m) => side.child(m), None => side.pr(space::S3) };
    let mut c = col().w_full().h_full().gap(space::S3)
        .child(search_bar(s, ui, picked))
        .child(col().w_full().gap(space::S2).grow(1.0).shrink().min_h(0.0)
            .child(ui.title("UI tree", Some(side)))
            .children(compose_says(tree, ui))
            .child(ui.pane(col().key("outline").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(list))));
    if let Some(id) = &s.picked { c = c.child(card(s, id, picked.map(|p| (p, &tree.nodes[p as usize])), tree, ui)); }
    c
}

fn at<'a>(s: &'a State, rows: &[u32], i: usize) -> Option<(u32, &'a Node)> {
    let at = *rows.get(i)?;
    Some((at, s.tree.as_ref()?.nodes.get(at as usize)?))
}

fn search_bar(s: &State, ui: Ui, picked: Option<u32>) -> El {
    let (n, typed) = (s.inspect.hits.len(), !s.inspect.query.text.trim().is_empty());
    let input = text_input(&s.inspect.query, type_::LABEL).key("search").label("Find in the UI tree").single_line().grow(1.0).color(ui.t.text)
        .placeholder("Find text, id, tag, class or name", ui.t.text_secondary)
        .on_edit(|s: &mut State| &mut s.inspect.query)
        .on_input_change(|s: &mut State, _| search(s))
        .on_submit(|s: &mut State, _| step(s, false));
    let found = typed.then(|| {
        let says = match picked.and_then(|p| s.inspect.hits.binary_search(&p).ok()) {
            _ if n == 0 => "None".to_owned(),
            Some(i) => format!("{} of {n}", i + 1),
            None => format!("{n} found"),
        };
        text(says).key("found").font(NOTE).color(if n == 0 { ui.warn() } else { ui.t.text_secondary })
    });
    let mut r = row().w_full().gap(6.0).center_y().child(ui.field(true, input, found)
        .on_key_preview(|s: &mut State, k: &KeyEvent, _: &mut Tx| match k.key {
            Key::Enter if k.mods.shift => { step(s, true); true }
            Key::Escape if !s.inspect.query.text.is_empty() => { s.inspect.query = TextEdit::default(); search(s); true }
            _ => false,
        }));
    if n > 0 {
        r = r.child(ui.step("find-back", "The one before", true, |s| step(s, true))).child(ui.step("find-next", "The next one", false, |s| step(s, false)));
    }
    r
}

/// Names and counts, each with a tick as the simulator says it is. Nothing when the app can offer neither.
fn compose_menu(tree: &Tree, ui: Ui) -> Option<El> {
    let offered = |x: &Switch| matches!(x, Switch::On | Switch::Off);
    let x = &tree.extra;
    if x.minified || !offered(&x.names) && !offered(&x.counting) { return None; }
    Some(ui.menu("compose", "Show", "Compose", move |s| {
        let mut m = PopupMenu::new();
        let Some(x) = s.tree.as_ref().map(|t| &t.extra) else { return m };
        if offered(&x.names) { m = m.item(PopupItem::new("names", "Composable Names").checked(x.names == Switch::On)); }
        if offered(&x.counting) { m = m.item(PopupItem::new("counts", "Count Recompositions").checked(x.counting == Switch::On)); }
        if x.counting == Switch::On { m = m.separator().item(PopupItem::new("counts-reset", "Reset Counts")); }
        m
    }, |s, id| {
        let Some(x) = s.tree.as_ref().map(|t| &t.extra) else { return };
        let turn = |now: &Switch| if *now == Switch::On { "off" } else { "on" };
        let cmd = match id { "names" => format!("ui names {}", turn(&x.names)), "counts" => format!("ui recompositions {}", turn(&x.counting)), _ => "ui recompositions reset".into() };
        s.send(cmd);
    }))
}

/// What stands in the way of names and counts, and once they are counted, the busiest.
fn compose_says(tree: &Tree, ui: Ui) -> Option<El> {
    let x = &tree.extra;
    let note = |key, says: String| Some(ui.note(key, says).pl(space::S3).pr(space::S3));
    if x.names == Switch::Unknown { return None; }
    if x.minified { return note("no-names", "A release build: its composables have no names and cannot be counted.".into()); }
    let mut c = col().w_full().gap(space::S1);
    match (&x.names, &x.counting) {
        (Switch::Unavailable(_), _) if x.hosts == 0 => return note("no-names", "No Compose here: there are no composables to name or count.".into()),
        (Switch::Unavailable(why), _) => return note("no-names", format!("This app has no composable names or counts: {why}")),
        (_, Switch::Unavailable(_)) => c = c.children(note("no-counts", "Recompositions cannot be counted: that takes Compose 1.9 or later, in a debug build.".into())),
        _ => {}
    }
    if x.stale {
        return Some(c.child(row().w_full().pl(space::S3).gap(space::S3).center_y()
            .child(ui.note("stale", "This screen was built before that was switched on.").grow(1.0).shrink().min_w(0.0))
            .child(ui.button("rebuild", "Rebuild", |s| s.send("recreate")))));
    }
    if !x.pending && matches!(x.counting, Switch::Off | Switch::Unknown) { return None; }
    if x.pending { c = c.children(note("pending", "Still reading names…".into())); }
    if x.counting == Switch::On {
        c = match x.busiest.and_then(|i| Some((i, x.counts.get(&i)?))) {
            Some((i, n)) => c.child(row().key("busiest").role("button").label("Go to the busiest").focusable(true).w_full().h(ROW).pl(space::S3).pr(space::S3).gap(6.0).center_y().radius(radius::MD).hover(ui.t.hover)
                .child(text("Busiest").font(NOTE).color(ui.t.text_secondary))
                .child(text(n.name.clone()).font(type_::LABEL).color(ui.t.text).grow(1.0).shrink().min_w(0.0).truncate())
                .child(badge(n.ran, true, ui))
                .on_press(move |s: &mut State| pick(s, i))),
            None => c.children(note("busiest-none", "Nothing has recomposed since counting began.".into())),
        };
    }
    Some(c)
}

fn badge(ran: u64, hot: bool, ui: Ui) -> El {
    let ink = if hot { ui.warn() } else { ui.t.text_secondary };
    el().px(6.0).h(18.0).center().radius(radius::SM).fill(if hot { ink.alpha(0.2) } else { ui.t.control_off })
        .child(text(format!("×{ran}")).font(type_::LABEL).color(ink))
}

fn node_row(at: u32, n: &Node, s: &State, ui: Ui, step_in: f32) -> El {
    let (t, accent) = (ui.t, ui.accent());
    let on = s.picked.as_deref() == Some(n.id.as_str());
    let folded = n.has_kids && s.collapsed.contains(&n.id);
    let hit = s.inspect.hits.binary_search(&at).is_ok();
    let (id, id2) = (n.id.clone(), n.id.clone());
    let chevron = if n.has_kids {
        el().key(format!("fold-{}", n.id)).size(16.0, ROW).center().child(ui.arrow(!folded))
            .on_press(move |s: &mut State| { if !s.collapsed.remove(&id2) { s.collapsed.insert(id2.clone()); } })
    } else { el().w(16.0) };
    let mut r = row().key(format!("node-{}", n.id)).role("button").label(n.title.clone()).checked(on).focusable(true)
        .w_full().h(ROW).pl(2.0 + (n.depth as f32 * step_in).min(INDENT)).pr(6.0).gap(space::S1).center_y().radius(radius::MD)
        .fill(if on { accent.alpha(0.24) } else if hit { accent.alpha(0.1) } else { Color::TRANSPARENT }).hover(t.hover)
        .child(chevron)
        .child(text(n.title.clone()).font(type_::LABEL).color(t.text));
    r = r.child(text(n.detail.clone()).font(NOTE).color(t.text_secondary).pl(2.0).grow(1.0).shrink().min_w(0.0).truncate());
    if let Some(x) = s.tree.as_ref().map(|t| &t.extra).filter(|x| !x.counts.is_empty()) {
        let most = x.busiest.and_then(|i| x.counts.get(&i)).map_or(0, |c| c.ran);
        // A folded row answers for everything in it.
        let inside = if folded { s.tree.iter().flat_map(|t| &t.nodes[at as usize + 1..]).take_while(|k| k.depth > n.depth).count() as u32 } else { 0 };
        let ran = if inside as usize > x.counts.len() { x.counts.iter().filter(|(i, _)| (at..=at + inside).contains(i)).map(|c| c.1.ran).max() }
            else { (at..=at + inside).filter_map(|i| x.counts.get(&i)).map(|c| c.ran).max() };
        if let Some(ran) = ran { r = r.child(badge(ran, ran >= FEW && ran * 2 >= most, ui).key(format!("ran-{}", n.id))); }
    }
    r.on_press(move |s: &mut State| pick_id(s, id.clone()))
}

// ── the picked element ─────────────────────────────────────────────────────

/// Text that copies `value` when it is clicked.
fn copies(e: El, value: String) -> El {
    e.focusable(true).role("button").label(format!("Copy {value}")).on_press(move |s: &mut State, tx: &mut Tx| {
        tx.copy(value.clone());
        s.inspect.copied = Some(value.clone());
    })
}

fn card(s: &State, id: &str, node: Option<(u32, &Node)>, tree: &Tree, ui: Ui) -> El {
    let t = ui.t;
    let card = col().key("detail").w_full().radius(radius::LG).fill(t.card).border(1.0, t.card_border);
    let Some((at, n)) = node else {
        return card.padding(space::S3).child(ui.note("gone", format!("{id} is no longer on the screen.")));
    };
    let copied = |v: &str| s.inspect.copied.as_deref() == Some(v);
    let head = row().w_full().h(40.0).px(space::S3).gap(space::S2).center_y()
        .child(text(n.title.clone()).font(type_::TITLE).color(t.text).grow(1.0).shrink().min_w(0.0).truncate())
        .child(copies(el().key("copy-id").px(space::S2).h(20.0).center().radius(radius::SM).fill(t.control_track).hover(t.hover)
            .child(text(if copied(id) { "Copied".to_owned() } else { id.to_owned() }).font(NOTE.mono()).color(t.text_secondary)), id.to_owned()));
    let mut body = col().w_full().padding(space::S3).gap(space::S3);
    if let Some(c) = tree.extra.counts.get(&at) {
        body = body.child(ui.note("ran", format!("{} ran {} times and was skipped {} since counting began.", c.name, c.ran, c.skipped)));
    }
    match s.inspect.detail.as_ref().filter(|d| d.0 == n.id).map(|d| &d.2) {
        None => body = body.child(ui.note("reading", "Reading…")),
        Some(Err(e)) => body = body.child(ui.error("detail-failed", e.clone())),
        Some(Ok(d)) => {
            for (i, sec) in d.sections.iter().enumerate() {
                if i > 0 { body = body.child(el().key(format!("rule-{i}")).w_full().h(1.0).fill(t.separator).a11y_hidden()); }
                let mut list = col().key(format!("section-{}", sec.title)).w_full().gap(6.0).child(text(sec.title.clone()).font(type_::LABEL).color(t.text));
                for (j, (k, v)) in sec.rows.iter().enumerate() {
                    let value = text(if copied(v) { "Copied".to_owned() } else { v.clone() }).font(NOTE.mono()).color(t.text).w_full().wrap_anywhere().max_lines(6);
                    list = list.child(row().key(format!("line-{i}-{j}")).w_full().gap(space::S3)
                        .child(text(k.clone()).font(NOTE).color(t.text_secondary).w(92.0).wrap())
                        .child(copies(el().key(format!("copy-{i}-{j}")).grow(1.0).shrink().min_w(0.0).radius(radius::SM).hover(t.hover).child(value), v.clone())));
                }
                body = body.child(list);
            }
            if d.no_attributes {
                body = body.child(row().child(ui.button("attributes", "Record XML Attributes and Rebuild", |s| {
                    s.send("ui attributes on");
                    s.send("recreate");
                })));
            }
        }
    }
    // A new element starts at its top.
    card.h_frac(0.46).min_h(0.0).child(head).child(el().w_full().h(1.0).fill(t.separator).a11y_hidden())
        .child(col().key(format!("about-{id}")).w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(body))
}

#[cfg(test)]
mod tests;
