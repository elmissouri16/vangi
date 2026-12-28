//! The part of the Android window that gets versions: what Google has, how far a download is, and its licence. The
//! downloads belong to the app, not to the window, and go on when that is closed.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rune::tok::{radius, space};
use rune::{El, col, el, row, text};

use super::disk::Version;
use super::{editor, manager};
use super::store::{Licence, Offer, Part, Shop, Step, numbers};
use crate::manage::data::human;
use crate::model::State;
use crate::ui::{NOTE, TRASH, Ui};

/// What the lists call them, what they are called here, and what is in them.
const KINDS: [(&str, &str, &str); 4] = [
    ("google_apis_playstore", "Google Play", "With the Play Store and Google’s services, as on a phone in a shop. It cannot be rooted."),
    ("google_apis", "Google APIs", "With Google’s services but no Play Store. It can be rooted with adb."),
    ("default", "Plain", "Android alone, with nothing from Google in it. The smallest that has a home screen."),
    ("atd", "For tests", "For automated tests: quick to start, with no home screen and few apps."),
];

/// Shared with the thread that loads.
struct Way { stop: AtomicBool, step: Mutex<Step> }

struct Run { offer: Offer, way: Arc<Way>, seen: Step }

#[derive(Default)]
pub struct Gets {
    /// Whether the window shows what there is to get.
    pub open: bool,
    shop: Option<Result<Shop, String>>,
    asking: bool,
    kind: usize,
    special: bool,
    runs: Vec<Run>,
    /// By `Offer::path`.
    failed: BTreeMap<String, String>,
    /// To be agreed to before this one is loaded.
    licence: Option<(Offer, Licence)>,
    /// Wanted before the lists were there.
    wanted: Option<String>,
}

impl Gets {
    pub fn closed(&mut self) { (self.open, self.licence, self.wanted) = (false, None, None); self.failed.clear(); }
    pub fn shows_licence(&self) -> bool { self.licence.is_some() }
}

// ── what it does ───────────────────────────────────────────────────────────

/// Reads what Google has. That asks the network once a day.
pub fn look(s: &mut State) {
    let g = &mut s.android.get;
    if g.asking { return; }
    g.asking = true;
    s.background(|b| b.shop(), |s, shop| {
        let g = &mut s.android.get;
        (g.asking, g.shop) = (false, Some(shop));
        if let Some(path) = g.wanted.take() { want(s, &path); }
        true
    });
}

pub fn page(s: &mut State, open: bool) {
    let g = &mut s.android.get;
    (g.open, g.licence) = (open, None);
    if open && !matches!(g.shop, Some(Ok(_))) { look(s); }
}

fn offer<'a>(s: &'a State, path: &str) -> Option<&'a Offer> { s.android.get.shop.as_ref()?.as_ref().ok()?.offers.iter().find(|o| o.path == path) }

/// The newer images of an installed version.
fn newer<'a>(s: &'a State, v: &Version) -> Option<&'a Offer> {
    offer(s, &v.path).filter(|o| !v.whole || v.revision.as_ref().is_some_and(|r| numbers(&o.revision) > numbers(r)))
}

/// Gets it, or goes on with it; after its licence, when that is new.
fn want(s: &mut State, path: &str) {
    s.android.get.failed.remove(path);
    let Some(o) = offer(s, path).cloned() else {
        let g = &mut s.android.get;
        let why = match &g.shop {
            Some(Ok(_)) => "Google does not have it any more.".to_owned(),
            Some(Err(why)) if !g.asking && g.wanted.is_none() => why.clone(),
            _ => String::new(),
        };
        // The list may be missing only for now.
        if why.is_empty() { g.wanted = Some(path.into()); look(s); } else { if matches!(g.shop, Some(Err(_))) { g.shop = None; } g.failed.insert(path.into(), why); }
        return;
    };
    let g = &mut s.android.get;
    let new = g.shop.iter().flatten().flat_map(|p| &p.licences).find(|l| l.id == o.licence).cloned();
    match new { Some(l) => (g.licence, g.open) = (Some((o, l)), true), None => start(s, o) }
}

fn agree(s: &mut State) {
    let Some((o, l)) = s.android.get.licence.take() else { return };
    s.background(move |b| { let done = b.agree(&l); (o, l, done) }, |s, (o, l, done)| {
        match done {
            Ok(()) => { if let Some(Ok(p)) = &mut s.android.get.shop { p.licences.retain(|k| *k != l); } start(s, o); }
            Err(why) => { s.android.get.failed.insert(o.path, why); }
        }
        true
    });
}

fn start(s: &mut State, o: Offer) {
    let g = &mut s.android.get;
    if g.runs.iter().any(|r| r.offer.path == o.path) { return editor::chosen(s, &o.path); }
    let way = Arc::new(Way { stop: false.into(), step: Mutex::new(Step::Waiting) });
    g.runs.push(Run { offer: o.clone(), way: way.clone(), seen: Step::Waiting });
    s.android.done = None;
    editor::chosen(s, &o.path);
    s.background(move |b| { let got = b.get(&o, &way.stop, &|at| *way.step.lock().unwrap() = at); (o, got) }, |s, (o, got)| {
        s.android.get.runs.retain(|r| r.offer.path != o.path);
        match got {
            Ok(()) => s.android.done = Some(format!("{} ({}) is ready.", o.name, o.kind)),
            Err(Some(why)) => { s.android.get.failed.insert(o.path, why); }
            Err(None) => {}
        }
        manager::look(s);
        true
    });
}

/// Stops it. What has arrived stays.
fn pause(s: &mut State, path: &str) { if let Some(r) = s.android.get.runs.iter().find(|r| r.offer.path == path) { r.way.stop.store(true, Ordering::Relaxed); } }

/// Throws away what has arrived of one that does not load.
fn discard(s: &mut State, path: &str) {
    let path = path.to_owned();
    s.android.get.failed.remove(&path);
    s.background(move |b| { let done = b.discard(&path); (path, done) }, |s, (path, done)| {
        if let Err(why) = done { s.android.get.failed.insert(path, why); }
        manager::look(s);
        true
    });
}

/// The versions that are loading, or whose download has stopped on the way.
pub fn on_the_way(s: &State) -> impl Iterator<Item = String> {
    s.android.get.runs.iter().map(|r| r.offer.path.clone()).chain(s.android.held.iter().flat_map(|h| &h.parts).map(|p| p.path.clone()))
}

/// What there is to say of a version that is not here yet. `None`: it is not on its way.
pub fn state(s: &State, path: &str) -> Option<String> {
    if let Some(r) = s.android.get.runs.iter().find(|r| r.offer.path == path) {
        return Some(match r.seen { Step::Loading { have, .. } => format!("On its way: {} of {}", human(have), human(r.offer.bytes)), Step::Waiting => "On its way: it waits for its turn".into(), _ => "On its way: nearly there".into() });
    }
    s.android.held.iter().flat_map(|h| &h.parts).any(|p| p.path == path).then(|| "Its download has stopped. It is among the Android versions.".into())
}

/// Takes over how far each is. Whether that is news, and whether any is under way.
pub fn tick(s: &mut State) -> (bool, bool) {
    let mut news = false;
    for r in &mut s.android.get.runs {
        let now = *r.way.step.lock().unwrap();
        if r.seen != now { (r.seen, news) = (now, true); }
    }
    (news, !s.android.get.runs.is_empty())
}

/// For a picture: one that loads, and one that waits for it.
pub fn scene(s: &mut State, licence: bool) {
    page(s, true);
    s.drain();
    if licence { return want(s, "android-35/default/arm64-v8a"); }
    for (path, seen) in [("android-37.2/google_apis_playstore/arm64-v8a", Step::Loading { have: 912_000_000, rate: 47_000_000 }), ("android-35/google_apis_playstore/arm64-v8a", Step::Waiting)] {
        let Some(offer) = offer(s, path).cloned() else { continue };
        s.android.get.runs.push(Run { offer, way: Arc::new(Way { stop: false.into(), step: Mutex::new(seen) }), seen });
    }
}

// ── what it looks like ─────────────────────────────────────────────────────

/// `20 s left`, in steps that do not flicker.
fn left(bytes: u64, rate: u64) -> Option<String> {
    let s = bytes.checked_div(rate)?;
    Some(match s { 0..60 => format!("{} s left", (s / 5 + 1) * 5), 60..5400 => format!("{} min left", s.div_ceil(60)), _ => format!("{} h left", s.div_ceil(3600)) })
}

fn bar(ui: Ui, share: f32) -> El {
    let part = |w: f32| el().h(4.0).grow(w.max(0.001)).min_w(0.0);
    row().w_full().h(4.0).radius(2.0).fill(ui.t.control_track).a11y_hidden().child(part(share).radius(2.0).fill(ui.accent())).child(part(1.0 - share))
}

/// A version that is loading, or that stopped on the way: a line on how far it is, and what can be done. `None`: neither.
struct Under { sub: String, side: El, bar: Option<El> }

fn under(s: &State, ui: Ui, key: &str, path: &str) -> Option<Under> {
    let (go, off) = (path.to_owned(), path.to_owned());
    if let Some(r) = s.android.get.runs.iter().find(|r| r.offer.path == path) {
        let all = r.offer.bytes;
        let (sub, share) = match r.seen {
            Step::Waiting => ("Waiting for its turn".into(), 0.0),
            Step::Loading { have, rate } => {
                let speed = (rate > 0).then(|| format!("{}/s", human(rate)));
                ([Some(format!("{} of {}", human(have), human(all))), speed, left(all.saturating_sub(have), rate)].into_iter().flatten().collect::<Vec<_>>().join(" · "), have as f32 / all.max(1) as f32)
            }
            Step::Checking => ("Checking…".into(), 1.0),
            Step::Unpacking => ("Unpacking…".into(), 1.0),
        };
        let stops = r.way.stop.load(Ordering::Relaxed);
        let side = if stops { text("Stopping…").font(NOTE).color(ui.t.text_secondary).pr(6.0) } else { ui.button(format!("{key}-pause"), "Pause", move |s| pause(s, &go)) };
        return Some(Under { sub, side, bar: (r.seen != Step::Waiting).then(|| bar(ui, share).key(format!("{key}-bar"))) });
    }
    let p: &Part = s.android.held.as_ref()?.parts.iter().find(|p| p.path == path)?;
    let waits = s.android.get.wanted.as_deref() == Some(path);
    let side = row().gap(space::S1).center_y()
        .child(if waits { text("Looking…").font(NOTE).color(ui.t.text_secondary).pr(6.0) } else { ui.button(format!("{key}-on"), "Go On", move |s| want(s, &go)) })
        .child(ui.glyph(format!("{key}-discard"), &TRASH, "Throw away what has arrived", ui.t.text_secondary, move |s| discard(s, &off)));
    Some(Under { sub: format!("Paused · {} of {}", human(p.have), human(p.all)), side, bar: None })
}

/// One row, with the line, the bar and the trouble that go with it.
fn line(s: &State, ui: Ui, key: &str, name: &str, facts: &str, path: &str, idle: El) -> El {
    let u = under(s, ui, key, path);
    let (sub, side, bar) = match u { Some(u) => (if facts.is_empty() { u.sub } else { format!("{facts} · {}", u.sub) }, u.side, u.bar), None => (facts.to_owned(), idle, None) };
    col().key(key.to_owned()).w_full().child(ui.row(name, Some(ui.note(&format!("{key}-sub"), sub)), side))
        .children(bar.map(|b| col().w_full().px(space::S2).pb(space::S2).child(b)))
        .children(trouble(s, ui, key, path))
}

fn trouble(s: &State, ui: Ui, key: &str, path: &str) -> Option<El> { s.android.get.failed.get(path).map(|why| ui.error(&format!("{key}-failed"), why.clone()).px(space::S2).pb(space::S2)) }

/// The versions that are on their way here, for the list of those that are here.
pub fn coming(s: &State, ui: Ui) -> Vec<El> {
    let Some(h) = &s.android.held else { return vec![] };
    let g = &s.android.get;
    let runs = g.runs.iter().map(|r| (&r.offer.path, &r.offer.name, &r.offer.kind));
    let parts = h.parts.iter().filter(|p| !g.runs.iter().any(|r| r.offer.path == p.path)).map(|p| (&p.path, &p.name, &p.kind));
    runs.chain(parts).filter(|(path, ..)| !h.versions.iter().any(|v| v.path == **path))
        .map(|(path, name, kind)| line(s, ui, &format!("coming-{}", path.replace('/', "-")), name, kind, path, el())).collect()
}

/// For the row of an installed version: its update, offered or under way.
pub fn update(s: &State, ui: Ui, key: &str, v: &Version) -> (Option<El>, Option<El>) {
    if let Some(u) = under(s, ui, key, &v.path) {
        let below = col().w_full().px(space::S2).pb(space::S2).gap(6.0).child(ui.note(&format!("{key}-update-sub"), format!("Update · {}", u.sub))).children(u.bar).children(trouble(s, ui, key, &v.path).map(|t| t.px(0.0).pb(0.0)));
        return (Some(u.side), Some(below));
    }
    let path = v.path.clone();
    (newer(s, v).map(|o| ui.button(format!("{key}-update"), if v.whole { "Update" } else { "Get Again" }, move |s| want(s, &path)).help(format!("{} to load", human(o.bytes)))), trouble(s, ui, key, &v.path))
}

pub fn view(s: &State, ui: Ui) -> El {
    let g = &s.android.get;
    if let Some((o, l)) = &g.licence { return licence(ui, o, l); }
    let choices: Vec<(String, &str)> = KINDS.iter().map(|k| (format!("kind-{}", k.0), k.1)).collect();
    let (tag, title, says) = KINDS[g.kind];
    let top = col().key("kinds").w_full().gap(space::S2)
        .child(row().w_full().child(el().grow(1.0)).child(ui.segmented(400.0, "radio", &choices, Some(g.kind), |s, i| s.android.get.kind = i)).child(el().grow(1.0)))
        .child(ui.note("kind-says", says).px(space::S3));
    let page = col().key("get-page").w_full().gap(20.0).child(top);
    let shop = match &g.shop {
        Some(Ok(shop)) => shop,
        Some(Err(why)) if !g.asking => return page.child(ui.notice("shop-failed", "Google’s list is not here").child(ui.note("shop-why", why.clone())).child(row().w_full().pt(space::S1).child(ui.button("shop-again", "Try Again", look)))),
        _ => return page.child(ui.note("shop-looking", "Asking Google…").px(space::S3)),
    };
    let of = |o: &&Offer| { let t = o.path.split('/').nth(1).unwrap_or_default(); let t = t.strip_suffix("_ps16k").unwrap_or(t); t == tag || tag == "atd" && t.ends_with("_atd") };
    let rows: Vec<El> = shop.offers.iter().filter(of).filter(|o| g.special || !o.special).map(|o| one(s, ui, o, title)).collect();
    let some = shop.offers.iter().filter(of).any(|o| o.special);
    page.child(ui.section("Android Versions", rows, Some(ui.note("shop-foot", "The sizes are what is loaded. Unpacked, a version takes about twice as much."))).key("shop-list"))
        .children(some.then(|| ui.section("More", vec![ui.switch_with("special", "Betas and special builds", Some(ui.note("special-sub", "Also 16 KB pages, and older versions with newer extensions")), g.special, |s| s.android.get.special ^= true)], None).key("shop-more")))
}

fn one(s: &State, ui: Ui, o: &Offer, kind: &str) -> El {
    let (key, path) = (format!("get-{}", o.path.replace('/', "-")), o.path.clone());
    let here = s.android.held.as_ref().and_then(|h| h.versions.iter().find(|v| v.path == o.path));
    let more = o.kind.strip_prefix(kind).unwrap_or(&o.kind).trim_start_matches(", ");
    let facts = [Some(format!("API {}", o.api)), Some(more.to_owned()).filter(|m| !m.is_empty()), Some(human(o.bytes))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let idle = match here {
        Some(v) if newer(s, v).is_none() => text("Installed").key(format!("{key}-here")).font(NOTE).color(ui.t.text_secondary).pr(6.0),
        _ if o.lacks.is_some() => el(),
        Some(_) => ui.button(key.clone() + "-go", "Update", move |s| want(s, &path)),
        None => ui.button(key.clone() + "-go", "Get", move |s| want(s, &path)).help(format!("Get {} ({})", o.name, o.kind)),
    };
    let lacks = o.lacks.as_ref().filter(|_| here.is_none()).map(|v| ui.error(&format!("{key}-lacks"), format!("Needs Android Emulator {v}. Android Studio’s SDK Manager updates it.")).px(space::S2).pb(space::S2));
    // While it loads the line has the size already.
    let loads = s.android.get.runs.iter().any(|r| r.offer.path == o.path) || s.android.held.as_ref().is_some_and(|h| h.parts.iter().any(|p| p.path == o.path));
    let facts = if loads { format!("API {}", o.api) } else { facts };
    line(s, ui, &key, &o.name, &facts, &o.path, idle).children(lacks)
}

fn licence(ui: Ui, o: &Offer, l: &Licence) -> El {
    col().key("licence").w_full().gap(space::S2)
        .child(ui.title("Google’s licence", None))
        .child(ui.note("licence-why", format!("{} ({}) comes from Google, under these terms. This Mac has not agreed to them yet.", o.name, o.kind)).px(space::S3))
        .child(col().w_full().padding(space::S3).radius(radius::LG).fill(ui.t.card).border(1.0, ui.t.card_border)
            .child(text(l.text.clone()).key("licence-text").w_full().wrap().font(NOTE).color(ui.t.text)))
}

/// Stands under the licence, however far that is scrolled.
pub fn licence_buttons(ui: Ui) -> El {
    row().key("licence-buttons").w_full().padding(space::S3).gap(space::S2).child(el().grow(1.0))
        .child(ui.button("licence-cancel", "Cancel", |s| s.android.get.licence = None)).child(ui.button("licence-agree", "Agree and Get It", agree))
}

#[cfg(test)]
mod tests;
