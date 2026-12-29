//! What is on a phone's screen, as an assistant reads it: a line for each thing, in the words that stand on it, with a
//! name to tap it by. A row of a list with three texts in it is one thing, not four.

use std::collections::HashMap;

use serde_json::Value;

use crate::ctl::Backend;
use crate::model::{Instance, Shot};

pub type Point = (i32, i32);
/// Left, top, right, bottom.
type Box4 = [i32; 4];

/// The most a list says. A page on the web can have thousands.
const MOST: usize = 150;
/// So many things that are gone are told with their texts. Of more, only that they are.
const FEW: usize = 5;
/// The texts that one thing to tap may have in it. One with more is a part of the screen, not a button.
const TEXTS: usize = 6;

/// How an element is set.
#[derive(Clone, Debug, Default, PartialEq)]
struct Set {
    on: Option<bool>,
    /// It can be on or off, but the phone does not say which.
    unsure: bool,
    selected: bool,
    slider: bool,
    /// What it says of itself: where a slider stands, or a state of the app's own making.
    value: String,
}

impl Set { fn any(&self) -> bool { *self != Set::default() } }

/// One element, as the phone tells it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Raw { id: String, at: Box4, label: String, hint: String, tag: String, tap: bool, field: bool, password: bool, off: bool, scrolls: bool, set: Set }

/// One thing on the screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Node { pub id: String, at: Box4, labels: Vec<String>, /** Where these stand. */ spots: Vec<Box4>, hint: String, tag: String, pub tap: bool, field: bool, password: bool, off: bool, scrolls: bool, set: Set,
    /** The row that this button is in, when it does not say itself what it is for. */ row: String }

fn area(b: Box4) -> i64 { i64::from((b[2] - b[0]).max(0)) * i64::from((b[3] - b[1]).max(0)) }
fn holds(b: Box4, i: Box4) -> bool { i[0] >= b[0] && i[1] >= b[1] && i[2] <= b[2] && i[3] <= b[3] }
fn middle(b: Box4) -> Point { ((b[0] + b[2]) / 2, (b[1] + b[3]) / 2) }

impl Node {
    pub fn label(&self) -> String { self.labels.join(" | ") }
    fn acts(&self) -> bool { self.tap || self.field }

    /// What it is and how it is set: `tap on`.
    fn kind(&self) -> String {
        let Set { on, unsure, selected, slider, value } = &self.set;
        let mut out = vec![];
        for (is, word) in [(self.password, "password"), (self.field, "field"), (self.tap && !self.field, "tap"), (*slider, "slider"), (*on == Some(true), "on"), (*on == Some(false), "off"), (on.is_none() && *unsure, "(on or off: see a screenshot)"),
            (*selected, "selected"), (self.off, "disabled"), (self.scrolls, "scrolls")] { if is { out.push(word.to_owned()); } }
        if *slider && value.is_empty() { out.push("(where it stands: see a screenshot)".into()); }
        if !value.is_empty() { out.push(if *slider { short(value) } else { format!("state {:?}", short(value)) }); }
        out.join(" ")
    }

    /// `c12 "Item 1 | Lisbon" tap`
    fn line(&self) -> String {
        let mut out = self.id.clone();
        if !self.labels.is_empty() { out += &format!(" {:?}", short(&self.label())); }
        if !self.hint.is_empty() && !self.labels.contains(&self.hint) { out += &format!(" hint {:?}", short(&self.hint)); }
        if !self.tag.is_empty() { out += &format!(" #{}", self.tag); }
        let kind = self.kind();
        if !kind.is_empty() { out += &format!(" {kind}"); }
        if !self.row.is_empty() { out += &format!(" in {}", self.row); }
        out
    }

    /// The nearest place on it, a little in from its edges.
    pub fn inside(&self, (x, y): Point) -> Point {
        let [l, t, r, b] = self.at;
        let near = |v: i32, from: i32, to: i32| v.max(from + (to - from) / 10).min(to - (to - from) / 10);
        (near(x, l, r), near(y, t, b))
    }

    /// Where a finger hits this and not something that lies on it, such as the star at the end of a row.
    fn point(&self, all: &[Node]) -> Point {
        let on_it: Vec<Box4> = all.iter().filter(|n| n.acts() && n.id != self.id && holds(self.at, n.at) && area(n.at) < area(self.at)).map(|n| n.at).collect();
        let free = |p: &Point| !on_it.iter().any(|b| (b[0]..b[2]).contains(&p.0) && (b[1]..b[3]).contains(&p.1));
        let mid = middle(self.at);
        std::iter::once(mid).chain(self.spots.iter().map(|b| middle(*b))).find(free).unwrap_or(mid)
    }
}

fn short(s: &str) -> String { let mut out: String = s.chars().take(160).collect(); if out.len() < s.len() { out.push('…'); } out }

/// `android:id/content` is `content`.
fn tag(id: &str) -> String { id.rsplit('/').next().unwrap_or(id).to_owned() }

// ── asking the phone ───────────────────────────────────────────────────────

/// Its elements, and what is in front, as far as it says.
fn ask(b: &dyn Backend, i: &Instance) -> Result<(Vec<Raw>, String), String> {
    if i.emulated {
        const DUMP: &str = "f=/data/local/tmp/vangi-ui.xml; uiautomator dump $f 2>&1; cat $f; rm -f $f";
        return android(&b.shell(i.port, DUMP)?);
    }
    // `ui find` knows what can be seen, `ui tree` how it is set.
    let mut said = b.ask(i.port, &["ui find visible=true limit=2000", "ui tree", "info", "permission"]).into_iter();
    let raw = simulator(&said.next().ok_or("no answer")??, &said.next().and_then(Result::ok).unwrap_or_default())?;
    let mut next = || said.next().and_then(Result::ok).unwrap_or_default();
    Ok((raw, front(&next()) + &asks(&next())))
}

/// From what `info` says: `MainActivity`, and whether something covers it.
fn front(info: &str) -> String {
    let of = |k: &str| info.split(' ').find_map(|w| w.strip_prefix(k)?.strip_prefix('=')).unwrap_or_default();
    let screen = of("activity").rsplit('.').next().unwrap_or_default().to_owned();
    match of("behind") {
        "home" => "the home screen; press app to go back to the app".into(),
        "lock" => "the lock screen; press unlock".into(),
        _ if screen == "none" => "nothing, for the app has closed its last screen; press app to open it again".into(),
        _ => screen,
    }
}

/// The app's question for a permission, from what `permission` says. apksim asks it beside the screen, not on it.
fn asks(said: &str) -> String {
    match said.strip_prefix("waiting: ").and_then(|w| w.split(';').next()).map(str::trim) {
        None | Some("" | "none") => String::new(),
        Some(what) => format!("{ASKS}{what}. Answer with change_setting, permission: allow or deny."),
    }
}
/// Stands on a line of its own below what is in front.
const ASKS: &str = "\nThe app asks for a permission and waits: ";

fn simulator(said: &str, tree: &str) -> Result<Vec<Raw>, String> {
    let v: Value = serde_json::from_str(said).map_err(|e| format!("what is on the screen cannot be read: {e}"))?;
    let set = states(tree);
    let of = |n: &Value, k: &str| n[k].as_str().unwrap_or_default().to_owned();
    Ok(v["nodes"].as_array().into_iter().flatten().filter_map(|n| {
        let at: Vec<i32> = n["bounds"].as_array()?.iter().filter_map(|x| x.as_i64()?.try_into().ok()).collect();
        let label = Some(of(n, "text")).filter(|t| !t.trim().is_empty()).unwrap_or_else(|| of(n, "desc"));
        let id = of(n, "id");
        // One that is selected takes taps too, though it no longer says so.
        let (mut set, taps) = set.get(&id).cloned().unwrap_or_default();
        let role = n["role"].as_str().unwrap_or_default();
        set.slider = role == "SeekBar";
        // apksim tells this for Compose (c12), not for Android's older controls (v12). A ToggleButton has it in its text.
        set.unsure = id.starts_with('v') && matches!(role, "Switch" | "SwitchCompat" | "MaterialSwitch" | "CheckBox" | "RadioButton" | "CheckedTextView");
        let scrolls = !set.slider && n["actions"].as_array().is_some_and(|a| a.iter().any(|x| x == "scroll"));
        Some(Raw { id, at: at.try_into().ok()?, label, hint: of(n, "hint"), tag: Some(of(n, "testTag")).filter(|t| !t.is_empty()).unwrap_or_else(|| tag(&of(n, "resId"))),
            tap: n["clickable"] == true || taps && set.selected, field: n["field"] == true, password: false, off: n["enabled"] == false, scrolls, set })
    }).collect())
}

/// How each element is set, by its id, and whether it takes taps, from `ui tree`.
fn states(tree: &str) -> HashMap<String, (Set, bool)> {
    fn walk(v: &Value, out: &mut HashMap<String, (Set, bool)>) {
        let s = &v["semantics"];
        let on = match s["toggle"].as_str() { Some("On") => Some(true), Some("Off") => Some(false), _ => None };
        let value = if s["toggle"] == "Indeterminate" { "partly on" } else { s["stateDesc"].as_str().unwrap_or_default() };
        let set = Set { on, selected: s["selected"] == true || v["selected"] == true, value: value.into(), ..Set::default() };
        if let Some(id) = v["id"].as_str().filter(|_| set.any()) { out.insert(id.into(), (set, s["clickable"] == true)); }
        for k in ["windows", "children"] { for c in v[k].as_array().into_iter().flatten() { walk(c, out); } }
    }
    // Two levels of JSON a node: a deep screen goes past the usual limit.
    let mut de = serde_json::Deserializer::from_str(tree);
    de.disable_recursion_limit();
    let mut out = HashMap::new();
    if let Some(Ok(v)) = de.into_iter::<Value>().next() { walk(&v, &mut out); }
    out
}

/// What Android's own `uiautomator dump` writes. Its elements have no names of their own.
fn android(said: &str) -> Result<(Vec<Raw>, String), String> {
    let Some((from, to)) = said.find("<?xml").zip(said.rfind("</hierarchy>")) else {
        if said.contains("could not get idle state") { return Err("The screen never stands still, so what is on it cannot be listed. Take a screenshot, and tap by its x and y.".into()); }
        return Err(format!("Android did not say what is on the screen: {}", short(said.trim())));
    };
    // Some apps put characters into their texts that XML has no place for.
    let clean: String = said[from..to + "</hierarchy>".len()].chars().filter(|c| !c.is_control() || matches!(c, '\n' | '\t' | '\r')).collect();
    let doc = roxmltree::Document::parse(&clean).map_err(|e| format!("what is on the screen cannot be read: {e}"))?;
    let mut apps: Vec<(&str, usize)> = vec![];
    let all = doc.descendants().filter(|n| n.has_tag_name("node")).filter_map(|n| {
        let of = |k: &str| n.attribute(k).unwrap_or_default();
        let is = |k: &str| of(k) == "true";
        let at: Vec<i32> = of("bounds").split(['[', ']', ',']).filter_map(|x| x.parse().ok()).collect();
        match apps.iter_mut().find(|a| a.0 == of("package")) { Some(a) => a.1 += 1, None => apps.push((of("package"), 1)) }
        let label = if of("text").trim().is_empty() { of("content-desc") } else { of("text") };
        // Compose takes the tap from the tab that is selected, and leaves it without a text of its own.
        let tab = is("selected") && is("focusable") && label.trim().is_empty();
        let slider = of("class").ends_with("SeekBar");
        Some(Raw { id: String::new(), at: at.try_into().ok()?, label: label.into(), hint: of("hint").into(), tag: tag(of("resource-id")), tap: is("clickable") || tab, field: of("class").ends_with("EditText"), password: is("password"),
            off: !is("enabled"), scrolls: is("scrollable") && !slider, set: Set { on: is("checkable").then(|| is("checked")), selected: is("selected"), slider, ..Set::default() } })
    }).collect();
    Ok((all, apps.into_iter().max_by_key(|a| a.1).map(|a| a.0.to_owned()).unwrap_or_default()))
}

// ── making sense of it ─────────────────────────────────────────────────────

/// Puts texts into the button, field or row they stand in, and leaves out what has nothing to say and nothing to do.
fn fold(raw: &[Raw]) -> Vec<Node> {
    let whole = raw.iter().map(|r| area(r.at)).max().unwrap_or(0);
    let acts = |r: &Raw| r.tap || r.field;
    // One about as large as the screen catches the taps beside everything else.
    let ground = |b: Box4| area(b) * 10 >= whole * 7;
    // The smallest thing to tap that each text, and each switch that only shows a state, is in; of two alike, the inner one.
    let within: Vec<Option<usize>> = raw.iter().enumerate().map(|(i, r)| {
        if acts(r) || r.scrolls || r.set.slider || r.label.trim().is_empty() && r.set.on.is_none() && !r.set.unsure { return None; }
        raw.iter().enumerate().filter(|(n, b)| *n != i && acts(b) && !ground(b.at) && holds(b.at, r.at)).min_by_key(|(n, b)| (area(b.at), usize::MAX - n)).map(|x| x.0)
    }).collect();
    let mut count: HashMap<usize, usize> = HashMap::new();
    for (r, w) in raw.iter().zip(&within) { if let Some(w) = w.filter(|_| !r.label.trim().is_empty()) { *count.entry(w).or_default() += 1; } }
    let taken = |i: usize| within[i].filter(|w| count.get(w).is_none_or(|n| *n <= TEXTS));
    let mut all: Vec<Node> = raw.iter().enumerate().filter_map(|(i, r)| {
        if area(r.at) == 0 || taken(i).is_some() { return None; }
        let mut n = Node { id: r.id.clone(), at: r.at, labels: vec![], spots: vec![], hint: r.hint.clone(), tag: r.tag.clone(), tap: r.tap, field: r.field, password: r.password, off: r.off && acts(r), scrolls: r.scrolls, set: r.set.clone(), row: String::new() };
        for t in std::iter::once(r).chain(raw.iter().enumerate().filter(|(k, _)| taken(*k) == Some(i)).map(|x| x.1)) {
            if n.set.on.is_none() { n.set.on = t.set.on; }
            n.set.unsure |= t.set.unsure;
            let said = t.label.trim();
            if said.is_empty() { continue; }
            n.spots.push(t.at);
            if !n.labels.iter().any(|l| l == said) { n.labels.push(said.into()); }
            // A label of its own says what the whole is.
            if n.tag.is_empty() { n.tag = t.tag.clone(); }
        }
        let bare = n.labels.is_empty() && n.hint.is_empty();
        (!bare || n.scrolls || n.set.slider || n.set.on.is_some() || !n.set.value.is_empty() || n.acts() && !ground(n.at)).then_some(n)
    }).collect();
    let names: Vec<Option<String>> = all.iter().map(|n| beside(n, &all)).collect();
    for (n, name) in all.iter_mut().zip(names) { n.labels.extend(name); }
    all
}

/// The text that a switch or slider without one belongs to: on the same line, else, for a slider, just above.
fn beside(n: &Node, all: &[Node]) -> Option<String> {
    if !n.labels.is_empty() || !n.hint.is_empty() || !(n.set.slider || n.set.on.is_some() || n.set.unsure) { return None; }
    let texts = || all.iter().filter(|t| !t.acts() && !t.scrolls && !t.set.slider && !t.labels.is_empty());
    let [left, top, right, bottom] = n.at;
    let line = texts().filter(|t| (top..bottom).contains(&middle(t.at).1)).min_by_key(|t| ((left - t.at[2]).max(t.at[0] - right).max(0), t.at[1]));
    let above = || texts().filter(|t| n.set.slider && t.at[1] < top && top - t.at[3] < 2 * (bottom - top) && t.at[0] < right && t.at[2] > left).max_by_key(|t| t.at[3]);
    line.or_else(above).map(Node::label)
}

/// Says of a button which row it is in, unless its own words do: every row may have one that says "Saved".
fn rows(all: &mut [Node]) {
    let row: Vec<String> = all.iter().map(|n| {
        if !n.tap { return String::new(); }
        let of = all.iter().filter(|r| r.tap && r.id != n.id && !r.labels.is_empty() && holds(r.at, n.at) && area(r.at) > area(n.at)).min_by_key(|r| area(r.at));
        let told = |r: &&Node| r.labels.iter().any(|l| l.chars().count() > 2 && n.labels.iter().any(|m| m.contains(l.as_str())));
        of.filter(|r| !told(r)).map(|r| r.id.clone()).unwrap_or_default()
    }).collect();
    for (n, r) in all.iter_mut().zip(row) { n.row = r; }
}

/// What an assistant last saw of a phone.
#[derive(Default)]
pub struct Seen {
    pub nodes: Vec<Node>,
    /// The screen before the one that is there now, such as the one below a menu.
    past: Vec<Node>,
    /// The next name to give, where the phone has none.
    next: u32,
    /// How many of the screen's pixels one of the last screenshot's is.
    pub scale: Option<(f32, f32)>,
}

impl Seen {
    /// Reads the screen. What is in front.
    pub fn read(&mut self, b: &dyn Backend, i: &Instance) -> Result<String, String> {
        let (raw, front) = ask(b, i)?;
        let mut new = fold(&raw);
        if i.emulated { self.name(&mut new); }
        rows(&mut new);
        self.nodes = new;
        Ok(front)
    }

    /// Gives names to things that have none: the one it had, where it is sure to be the same.
    fn name(&mut self, new: &mut [Node]) {
        let kind = |n: &Node| (n.tag.clone(), n.tap, n.field, n.scrolls);
        // Of the screen before too, for closing a menu brings it back.
        let mut free: Vec<&Node> = self.nodes.iter().chain(self.past.iter().filter(|p| !self.nodes.iter().any(|n| n.id == p.id))).collect();
        let mut give = |same: &dyn Fn(&Node, &Node) -> bool, new: &mut [Node]| {
            for k in 0..new.len() {
                if !new[k].id.is_empty() { continue; }
                // Of two that look alike, either could be it.
                if new.iter().filter(|n| n.id.is_empty() && same(n, &new[k])).count() > 1 { continue; }
                let mut old = free.iter().enumerate().filter(|(_, o)| same(o, &new[k]));
                let (Some((at, _)), None) = (old.next(), old.next()) else { continue };
                new[k].id = free.remove(at).id.clone();
            }
        };
        // Where it was; then anywhere, for lists move; then with another text in the same place, for counters count.
        give(&|a, b| kind(a) == kind(b) && a.labels == b.labels && a.at == b.at, new);
        give(&|a, b| kind(a) == kind(b) && a.labels == b.labels && !a.labels.is_empty(), new);
        let past: std::collections::HashSet<&str> = self.past.iter().map(|p| p.id.as_str()).collect();
        give(&|a, b| !past.contains(a.id.as_str()) && kind(a) == kind(b) && a.at[..2] == b.at[..2], new);
        for n in new.iter_mut().filter(|n| n.id.is_empty()) { self.next += 1; n.id = format!("e{}", self.next); }
    }

    /// Where to put the finger for something named by its ref or by its text.
    pub fn find(&self, id: Option<&str>, text: Option<&str>) -> Result<Point, String> { self.thing(id, text).map(|n| n.point(&self.nodes)) }

    pub fn thing(&self, id: Option<&str>, text: Option<&str>) -> Result<&Node, String> {
        if let Some(id) = id {
            return self.nodes.iter().find(|n| n.id == id).ok_or_else(|| format!("{id} is not on the screen any more. There is now:\n{}", self.list(None)));
        }
        let want = text.unwrap_or_default().trim().to_lowercase();
        if want.is_empty() { return Err("Say what: ref, text, or x and y.".into()); }
        let is = |f: &dyn Fn(&str) -> bool| self.nodes.iter().filter(|n| n.labels.iter().chain([&n.hint]).any(|l| f(&l.to_lowercase()))).collect::<Vec<_>>();
        let mut found = is(&|l| l == want);
        if found.is_empty() { found = is(&|l| l.contains(&want)); }
        // A heading with the same words as a button is not what is meant.
        if found.len() > 1 && found.iter().any(|n| n.acts()) { found.retain(|n| n.acts()); }
        // Nor is the slider below it: a tap would move that to its middle.
        if found.len() > 1 && found.iter().any(|n| !n.set.slider) { found.retain(|n| !n.set.slider); }
        match found[..] {
            [n] => Ok(n),
            [] => Err(format!("Nothing on the screen says {want:?}. There is:\n{}", self.list(None))),
            _ => Err(format!("{} things say {want:?}. Take one by its ref:\n{}", found.len(), found.iter().take(20).map(|n| n.line()).collect::<Vec<_>>().join("\n"))),
        }
    }

    /// The slider that these words name, for a swipe that starts on them.
    pub fn slider(&self, text: &str) -> Option<&str> {
        let want = text.trim().to_lowercase();
        let mut found = self.nodes.iter().filter(|n| n.set.slider && n.label().to_lowercase().contains(&want));
        found.next().filter(|_| found.next().is_none()).map(|n| n.id.as_str())
    }

    pub fn says(&self, text: &str) -> bool { let t = text.trim().to_lowercase(); self.nodes.iter().any(|n| n.label().to_lowercase().contains(&t)) }

    /// The screen, or what of it has this in it.
    pub fn list(&self, only: Option<&str>) -> String {
        let only = only.map(str::to_lowercase);
        let lines: Vec<String> = self.nodes.iter().map(Node::line).filter(|l| only.as_ref().is_none_or(|o| l.to_lowercase().contains(o))).collect();
        if lines.is_empty() { return if only.is_some() { "Nothing on the screen has that in it." } else { "Nothing that can be read. A screenshot shows more." }.into(); }
        capped(lines)
    }

    /// What is different from `old`, or from the screen before that when it is back, or the whole screen when it is a new one.
    pub fn since(&mut self, old: &[Node]) -> String {
        let told = |lines: Vec<String>, none: &str| if lines.is_empty() { none.to_owned() } else { capped(lines) };
        if let Some(lines) = self.changes(old) { return told(lines, "Nothing changed that can be read. If something should have, take a screenshot."); }
        let past = std::mem::replace(&mut self.past, old.to_vec());
        if let Some(lines) = self.changes(&past) { return format!("Back on the screen before. Since then:\n{}", told(lines, "nothing changed.")); }
        format!("The screen is now:\n{}", self.list(None))
    }

    /// A line for each difference, unless less than half is as it was.
    fn changes(&self, old: &[Node]) -> Option<Vec<String>> {
        if old.is_empty() || self.nodes.is_empty() { return None; }
        let before: HashMap<&str, &Node> = old.iter().map(|n| (n.id.as_str(), n)).collect();
        let now: HashMap<&str, &Node> = self.nodes.iter().map(|n| (n.id.as_str(), n)).collect();
        let (mut lines, mut same) = (vec![], 0);
        for n in &self.nodes {
            match before.get(n.id.as_str()) {
                None => lines.push(format!("+ {}", n.line())),
                Some(o) if o.labels != n.labels => lines.push(format!("~ {}, was {:?}", n.line(), short(&o.label()))),
                Some(o) if o.line() != n.line() => lines.push(format!("~ {}, was {}", n.line(), Some(o.kind()).filter(|k| !k.is_empty() && *k != n.kind()).unwrap_or_else(|| "different".into()))),
                Some(_) => same += 1,
            }
        }
        if same * 2 < self.nodes.len() { return None; }
        let gone: Vec<&Node> = old.iter().filter(|o| !now.contains_key(o.id.as_str())).collect();
        if gone.len() <= FEW { lines.extend(gone.iter().map(|o| format!("- {}", o.line()))); }
        else { lines.push(format!("- {} things are gone: {}", gone.len(), gone.iter().map(|o| o.id.as_str()).collect::<Vec<_>>().join(" "))); }
        Some(lines)
    }
}

fn capped(mut lines: Vec<String>) -> String {
    let more = lines.len().saturating_sub(MOST);
    lines.truncate(MOST);
    if more > 0 { lines.push(format!("… and {more} more: `find` narrows it down.")); }
    lines.join("\n")
}

// ── pictures ───────────────────────────────────────────────────────────────

/// The screen as a PNG no longer than `most` on either side, and its size.
pub fn png(shot: &Shot, most: u32) -> Result<(Vec<u8>, u32, u32), String> {
    let (w, h) = (shot.w as usize, shot.h as usize);
    if w == 0 || h == 0 || shot.rgba.len() < w * h * 4 { return Err("the screen has no picture yet".into()); }
    let long = w.max(h);
    let to = |n: usize| if long <= most as usize { n } else { (n * most as usize / long).max(1) };
    let (tw, th) = (to(w), to(h));
    let mut px = Vec::with_capacity(tw * th * 3);
    for y in 0..th {
        let rows = y * h / th..((y + 1) * h).div_ceil(th);
        for x in 0..tw {
            let columns = x * w / tw..((x + 1) * w).div_ceil(tw);
            let (mut sum, mut n) = ([0u32; 3], 0);
            for r in rows.clone() { for p in shot.rgba[(r * w + columns.start) * 4..(r * w + columns.end) * 4].chunks_exact(4) { for k in 0..3 { sum[k] += u32::from(p[k]); } n += 1; } }
            px.extend(sum.map(|s| (s / n) as u8));
        }
    }
    let mut out = vec![];
    let mut enc = png::Encoder::new(&mut out, tw as u32, th as u32);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut w| w.write_image_data(&px)).map_err(|e| e.to_string())?;
    Ok((out, tw as u32, th as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(id: &str, at: Box4, label: &str, tap: bool) -> Raw { Raw { id: id.into(), at, label: label.into(), tap, ..Raw::default() } }

    /// A list with a star at the end of each row, as apksim tells it.
    fn list() -> Vec<Raw> {
        vec![raw("c1", [0, 0, 800, 1700], "", true), raw("c2", [80, 20, 300, 60], "Places", false),
            raw("c10", [30, 100, 790, 240], "", true), raw("c11", [90, 150, 110, 190], "1", false), raw("c12", [160, 130, 260, 180], "Item 1", false), raw("c13", [160, 180, 360, 220], "Lisbon", false),
            raw("c14", [370, 120, 450, 220], "", true), raw("c15", [380, 140, 440, 200], "Save Item 1", false)]
    }

    #[test]
    fn a_row_is_one_thing_and_its_button_another() {
        let s = Seen { nodes: fold(&list()), ..Seen::default() };
        assert_eq!(s.list(None), "c2 \"Places\"\nc10 \"1 | Item 1 | Lisbon\" tap\nc14 \"Save Item 1\" tap");
        // The middle of the row is on its button, so its text is tapped instead.
        assert_eq!(s.find(Some("c10"), None).unwrap(), (100, 170));
        assert_eq!(s.find(None, Some("lisbon")).unwrap(), (100, 170));
        assert_eq!(s.find(None, Some("save")).unwrap(), (410, 170));
        assert!(s.find(None, Some("item 1")).is_ok(), "the whole words before a part of others");
        assert!(s.find(Some("c99"), None).unwrap_err().contains("c10 \"1 | Item 1"));
        assert!(s.find(None, Some("Rome")).unwrap_err().starts_with("Nothing on the screen says"));
        assert_eq!(s.list(Some("lisbon")).lines().count(), 1);
    }

    #[test]
    fn a_panel_with_many_texts_is_not_a_button() {
        let mut all = vec![raw("p", [0, 0, 400, 400], "", true)];
        all.push(raw("big", [0, 0, 1000, 1000], "", false));
        all.extend((0..8).map(|n| raw(&format!("t{n}"), [0, n * 40, 200, n * 40 + 30], &format!("Line {n}"), false)));
        let nodes = fold(&all);
        assert_eq!((nodes.len(), nodes.iter().filter(|n| n.tap).count()), (9, 1));
    }

    #[test]
    fn only_what_changed_is_told() {
        let old = fold(&list());
        let mut raw = list();
        raw[4].label = "Item 1 (saved)".into();
        let mut now = Seen { nodes: fold(&raw), ..Seen::default() };
        assert_eq!(now.since(&old), "~ c10 \"1 | Item 1 (saved) | Lisbon\" tap, was \"1 | Item 1 | Lisbon\"");
        assert_eq!(Seen { nodes: old.clone(), ..Seen::default() }.since(&old), "Nothing changed that can be read. If something should have, take a screenshot.");
        let mut other = Seen { nodes: fold(&[raw_field()]), ..Seen::default() };
        assert_eq!(other.since(&old), "The screen is now:\nc50 \"Search\" field");
    }

    fn raw_field() -> Raw { Raw { field: true, ..raw("c50", [0, 0, 500, 90], "Search", true) } }

    /// Parts of what apksim 0.109.0 said of its sample app and of one with Android's older controls.
    const FOUND: &str = r#"{"nodes":[
        {"id":"v3","bounds":[0,0,822,1782],"role":"FrameLayout","actions":[],"clickable":false,"enabled":true},
        {"id":"c530","bounds":[72,312,646,360],"text":"Notifications","role":"TextView","actions":[],"clickable":false,"enabled":true},
        {"id":"c531","bounds":[646,288,750,384],"role":"View","actions":["click"],"clickable":true,"enabled":true},
        {"id":"c276","bounds":[72,460,268,524],"text":"Budget: $500","role":"TextView","actions":[],"clickable":false,"enabled":true},
        {"id":"c277","bounds":[52,528,770,616],"role":"SeekBar","actions":["scroll"],"clickable":false,"enabled":true},
        {"id":"c117","bounds":[32,948,790,1092],"role":"View","actions":["click"],"clickable":true,"enabled":true},
        {"id":"c135","bounds":[168,976,264,1024],"text":"Item 2","role":"TextView","actions":[],"clickable":false,"enabled":true},
        {"id":"c1000000125","bounds":[598,980,678,1060],"role":"CheckBox","actions":[],"clickable":false,"enabled":true},
        {"id":"c125","bounds":[598,980,678,1060],"role":"View","actions":["click"],"clickable":true,"enabled":true},
        {"id":"c126","bounds":[614,996,662,1044],"desc":"Saved","role":"ImageView","actions":[],"clickable":false,"enabled":true},
        {"id":"c127","bounds":[678,980,758,1060],"role":"View","actions":["click"],"clickable":true,"enabled":true},
        {"id":"c128","bounds":[694,996,742,1044],"desc":"Open Item 2","role":"ImageView","actions":[],"clickable":false,"enabled":true},
        {"id":"c350","bounds":[410,1606,615,1734],"role":"View","actions":[],"clickable":false,"enabled":true},
        {"id":"c357","bounds":[464,1690,561,1722],"text":"Settings","role":"TextView","actions":[],"clickable":false,"enabled":true},
        {"id":"v6","bounds":[0,1800,700,1860],"text":"Wi-Fi","role":"TextView","actions":[],"clickable":false,"enabled":true},
        {"id":"v7","bounds":[728,1780,822,1880],"role":"Switch","actions":["click"],"clickable":true,"enabled":true},
        {"id":"v17","bounds":[0,1900,135,1974],"text":"Map","role":"TextView","actions":["click"],"clickable":true,"enabled":true}]}"#;
    const TREE: &str = r#"{"windows":[{"id":"w1","children":[{"id":"v3","children":[
        {"id":"c531","semantics":{"role":"Switch","toggle":"On","clickable":true}},{"id":"c277","semantics":{"stateDesc":"500.0"}},
        {"id":"c117","semantics":{"clickable":true},"children":[{"id":"c125","semantics":{"role":"Checkbox","toggle":"On","clickable":true}}]},
        {"id":"c350","semantics":{"role":"Tab","selected":true,"clickable":true}},{"id":"v7","class":"android.widget.Switch"},{"id":"v17","selected":true}]}]}]}"#;

    fn told(tree: &str) -> Seen { let mut nodes = fold(&simulator(FOUND, tree).unwrap()); rows(&mut nodes); Seen { nodes, ..Seen::default() } }
    /// With the first switch turned off.
    fn off() -> String { TREE.replacen(r#""On""#, r#""Off""#, 1) }

    #[test]
    fn how_things_are_set_is_said() {
        let s = told(TREE);
        assert_eq!(s.list(None).lines().collect::<Vec<_>>(), [r#"c530 "Notifications""#, r#"c531 "Notifications" tap on"#, r#"c276 "Budget: $500""#, r#"c277 "Budget: $500" slider 500.0"#,
            r#"c117 "Item 2" tap"#, r#"c125 "Saved" tap on in c117"#, r#"c127 "Open Item 2" tap"#, r#"c350 "Settings" tap selected"#,
            r#"v6 "Wi-Fi""#, r#"v7 "Wi-Fi" tap (on or off: see a screenshot)"#, r#"v17 "Map" tap selected"#]);
        assert_eq!(s.find(None, Some("notifications")).unwrap(), (698, 336), "the switch, not its name");
        assert_eq!(s.find(None, Some("budget")).unwrap(), (170, 492), "a tap on the slider would move it");
        assert_eq!(s.slider("budget"), Some("c277"));
        assert_eq!(s.slider("item"), None);
        // Without the tree all is as before, only less is known.
        assert!(told("error: busy").list(None).contains("\nc531 tap\n"));
        // Only the state is another: this is no "nothing changed".
        let mut now = told(&off().replace("500.0", "900.0"));
        assert_eq!(now.since(&s.nodes), "~ c531 \"Notifications\" tap off, was tap on\n~ c277 \"Budget: $500\" slider 900.0, was slider 500.0");
    }

    #[test]
    fn the_screen_below_a_menu_is_not_told_twice() {
        let mut s = told(TREE);
        let below = std::mem::replace(&mut s.nodes, fold(&[raw("m1", [0, 0, 90, 90], "About", true), raw("m2", [0, 90, 90, 180], "Reset", true)]));
        assert_eq!(s.since(&below), "The screen is now:\nm1 \"About\" tap\nm2 \"Reset\" tap");
        let menu = std::mem::replace(&mut s.nodes, told(&off()).nodes);
        assert_eq!(s.since(&menu), "Back on the screen before. Since then:\n~ c531 \"Notifications\" tap off, was tap on");
        let page = std::mem::replace(&mut s.nodes, menu);
        assert_eq!(s.since(&page), "Back on the screen before. Since then:\nnothing changed.");
    }

    #[test]
    fn a_row_has_the_state_of_the_switch_in_it() {
        let list = |on| Seen { nodes: fold(&[raw("r", [0, 0, 1000, 100], "", true), raw("t", [10, 20, 300, 80], "Dark theme", false),
            Raw { set: Set { on: Some(on), ..Set::default() }, ..raw("s", [800, 20, 900, 80], "", false) }, raw("all", [0, 0, 1000, 2000], "", false)]), ..Seen::default() }.list(None);
        assert_eq!((list(true).as_str(), list(false).as_str()), ("r \"Dark theme\" tap on", "r \"Dark theme\" tap off"));
    }

    const DUMP: &str = r#"UI hierchary dumped to: /data/local/tmp/vangi-ui.xml
<?xml version='1.0' encoding='UTF-8' standalone='yes' ?><hierarchy rotation="0"><node text="" resource-id="" class="android.widget.FrameLayout" package="com.a" content-desc="" checkable="false" checked="false" clickable="false" enabled="true" scrollable="false" password="false" bounds="[0,0][1080,2340]"><node text="Count: 1" resource-id="com.a:id/count" class="android.widget.TextView" package="com.a" clickable="false" enabled="true" bounds="[100,200][500,260]" /><node text="Add" resource-id="" class="android.widget.Button" package="com.a" clickable="true" enabled="true" bounds="[800,2000][1000,2200]" /><node text="" content-desc="Dark" class="android.widget.Switch" package="com.a" checkable="true" checked="true" clickable="true" enabled="true" bounds="[800,300][1000,400]" /><node text="••" class="android.widget.EditText" package="com.a" password="true" clickable="true" enabled="false" bounds="[100,500][900,600]" /></node></hierarchy>"#;

    #[test]
    fn an_emulators_things_keep_their_names() {
        let (all, front) = android(DUMP).unwrap();
        let mut s = Seen::default();
        let mut nodes = fold(&all);
        s.name(&mut nodes);
        s.nodes = nodes;
        assert_eq!((front.as_str(), s.list(None).as_str()), ("com.a", "e1 \"Count: 1\" #count\ne2 \"Add\" tap\ne3 \"Dark\" tap on\ne4 \"••\" password field disabled"));
        // Another number in the same place, and the button further up with one more beside it.
        let mut nodes = fold(&android(&DUMP.replace("Count: 1", "Count: 2").replace("[800,2000][1000,2200]", "[800,1000][1000,1200]").replace("text=\"••\"", "text=\"\" hint=\"Password\"")).unwrap().0);
        s.name(&mut nodes);
        assert_eq!(nodes.iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["e1", "e2", "e3", "e4"]);
        // Two that look alike are both new: either could be the old one.
        s.nodes = nodes;
        let twice = DUMP.replace("<node text=\"Add\"", "<node text=\"Add\" class=\"android.widget.Button\" package=\"com.a\" clickable=\"true\" enabled=\"true\" bounds=\"[1,1][90,90]\" /><node text=\"Add\"");
        let mut nodes = fold(&android(&twice).unwrap().0);
        s.name(&mut nodes);
        assert_eq!(nodes.iter().filter(|n| n.label() == "Add").map(|n| n.id.as_str()).collect::<Vec<_>>(), ["e5", "e6"]);
        assert!(android("ERROR: could not get idle state.").unwrap_err().contains("never stands still"));
        assert!(android("sh: not found").is_err());
    }

    #[test]
    fn an_emulators_screen_below_a_menu_has_its_names_again() {
        let mut s = Seen::default();
        let menu = [raw("", [600, 90, 990, 190], "About", true), raw("", [600, 190, 990, 290], "Reset", true)];
        for (all, is) in [(android(DUMP).unwrap().0, "The screen is now:\ne1 \"Count: 1\" #count\ne2"), (menu.to_vec(), "The screen is now:\ne5 \"About\" tap\ne6 \"Reset\" tap"),
            (android(&DUMP.replace("checked=\"true\"", "checked=\"false\"")).unwrap().0, "Back on the screen before. Since then:\n~ e3 \"Dark\" tap off, was tap on")] {
            let mut nodes = fold(&all);
            s.name(&mut nodes);
            let old = std::mem::replace(&mut s.nodes, nodes);
            assert!(s.since(&old).starts_with(is), "{:?}", s.nodes);
        }
    }

    #[test]
    fn what_covers_the_app_is_said() {
        assert_eq!(front("width=8 activity=com.a.MainActivity behind=none"), "MainActivity");
        assert_eq!(asks("waiting: none; granted: CAMERA"), "");
        assert!(asks("waiting: CAMERA; granted: none").contains("waits: CAMERA. Answer"));
        assert!(front("activity=com.a.MainActivity behind=lock").contains("unlock") && front("activity=none behind=none").contains("press app"));
    }

    #[test]
    fn pictures_are_made_smaller() {
        let shot = Shot::new(4, 8, (0..32).flat_map(|n| [if n % 4 < 2 { 200 } else { 100 }, 0, 0, 255]).collect());
        let (png, w, h) = png(&shot, 4).unwrap();
        assert_eq!((w, h), (2, 4));
        let back = crate::ctl::decode_png(&png).unwrap();
        assert_eq!(back.rgba[..8], [200, 0, 0, 255, 100, 0, 0, 255]);
        assert_eq!(super::png(&shot, 100).unwrap().1, 4, "never larger than it is");
        assert!(super::png(&Shot::new(0, 0, vec![]), 100).is_err());
    }
}
