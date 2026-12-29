//! The part of the Android window that gets versions: what Google has, how far a download is, and its licence. The
//! downloads belong to the app, not to the window, and go on when that is closed: the console and the menu bar show
//! them too.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rune::tok::{radius, space, type_};
use rune::{El, Tx, col, el, row, text};

use super::disk::{Held, Version};
use super::{editor, manager};
use super::store::{self, ADB, APKSIM, EMULATOR, GRAPHICS, Licence, Offer, Part, Shop, Step, is_tool, numbers};
use crate::manage::data::human;
use crate::model::State;
use crate::ui::{CLOSE, NOTE, TRASH, Ui};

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
    /// To be agreed to before this is loaded: what was wanted, and the licences, each with what it is for.
    licence: Option<(String, Vec<(Vec<Offer>, Licence)>)>,
    /// Wanted before the lists were there.
    wanted: Option<String>,
    /// The bytes of those that have arrived since the first of these began.
    arrived: u64,
    /// How the last one ended, for who is not looking at the window.
    news: Option<Result<String, String>>,
}

impl Gets {
    pub fn closed(&mut self) { (self.open, self.licence, self.wanted) = (false, None, None); self.failed.retain(|p, _| p == APKSIM); self.seen(); }
    /// The window tells it itself.
    pub fn seen(&mut self) { self.news = None; }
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
        editor::suggest(s);
        true
    });
}

pub fn page(s: &mut State, open: bool) {
    let g = &mut s.android.get;
    (g.open, g.licence) = (open, None);
    if open && !matches!(g.shop, Some(Ok(_))) { look(s); }
}

fn offer<'a>(s: &'a State, path: &str) -> Option<&'a Offer> {
    if path == APKSIM { return Some(store::own::offer()); }
    let shop = s.android.get.shop.as_ref()?.as_ref().ok()?;
    if is_tool(path) { &shop.tools } else { &shop.offers }.iter().find(|o| o.path == path)
}

/// The newest version with the Play Store, for who has none.
pub fn newest(s: &State) -> Option<&Offer> { s.android.get.shop.as_ref()?.as_ref().ok()?.offers.iter().find(|o| !o.special && o.kind == "Google Play" && !beyond(s, o)) }

/// What is loaded for a version, with what comes along.
pub fn size(s: &State, path: &str) -> Option<String> { let o = offer(s, path)?; Some(human(o.bytes + with(s, o).map(|t| t.bytes).sum::<u64>())) }

/// Whether it needs an emulator that Google has not finished.
fn beyond(s: &State, o: &Offer) -> bool { o.lacks.as_ref().is_some_and(|v| offer(s, EMULATOR).is_none_or(|e| numbers(&e.revision) < numbers(v))) }

/// Google's programs that have to come with it: those that are missing, and an emulator that is too old for it.
fn with<'a>(s: &'a State, o: &Offer) -> impl Iterator<Item = &'a Offer> {
    let lacks = |t: &str| s.android.held.as_ref().is_some_and(|h| h.lacks.iter().any(|l| l == t));
    let wants = [(EMULATOR, !o.tool() && (lacks(EMULATOR) || o.lacks.is_some())), (ADB, ![ADB, GRAPHICS, APKSIM].contains(&o.path.as_str()) && lacks(ADB))];
    wants.into_iter().filter(|w| w.1).filter_map(|w| offer(s, w.0)).filter(|t| !s.android.get.runs.iter().any(|r| r.offer.path == t.path))
}

/// Gets apksim itself, by itself, when it is not on this Mac or only an older one is: that one goes on working meanwhile.
pub fn first(s: &mut State) {
    s.background(|b| { let wants = b.wants(); if !wants { b.tidy(); } wants }, |s, wants| { if wants { want(s, APKSIM); } wants });
}

/// Whether the empty stage tells of it: apksim is what is missing, and there is nothing else to show.
fn staged(s: &State) -> bool { s.instances.is_empty() && s.no_program.as_deref() == Some(crate::ctl::MISSING) }

/// Asked for from another window.
pub fn ask_for(s: &mut State, tx: &mut Tx, path: &str) {
    manager::open(s, tx);
    (s.android.edit, s.android.get.open) = (None, false);
    want(s, path);
}

/// The newer images of an installed version.
fn newer<'a>(s: &'a State, v: &Version) -> Option<&'a Offer> {
    offer(s, &v.path).filter(|o| !v.whole || v.revision.as_ref().is_some_and(|r| numbers(&o.revision) > numbers(r)))
}

/// Gets it, or goes on with it, and what it needs of Google's programs; after their licences, when those are new.
pub fn want(s: &mut State, path: &str) {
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
    let mut all: Vec<Offer> = with(s, &o).cloned().collect();
    all.push(o);
    let g = &mut s.android.get;
    // All at once: one page after another would look as if the first had not been taken.
    let mut new: Vec<_> = g.shop.iter().flatten().flat_map(|p| &p.licences).map(|l| (all.iter().filter(|o| o.licence == l.id).cloned().collect::<Vec<_>>(), l.clone())).filter(|n| !n.0.is_empty()).collect();
    new.sort_by_key(|n| n.1.text.len());
    if !new.is_empty() { s.android.done = None; return (g.licence, g.open) = (Some((path.to_owned(), new)), true); }
    for o in all { start(s, o); }
}

fn agree(s: &mut State) {
    let Some((path, all)) = s.android.get.licence.take() else { return };
    let all: Vec<Licence> = all.into_iter().map(|(_, l)| l).collect();
    // The one for the library is not Google's alone, and so not among those the SDK keeps.
    s.background(move |b| { let done = all.iter().filter(|l| l.id != GRAPHICS).try_for_each(|l| b.agree(l)); (path, all, done) }, |s, (path, all, done)| {
        match done {
            Ok(()) => { if let Some(Ok(p)) = &mut s.android.get.shop { p.licences.retain(|k| !all.contains(k)); } if is_tool(&path) { s.android.get.open = false; } want(s, &path); }
            Err(why) => { s.android.get.failed.insert(path, why); }
        }
        true
    });
}

/// Back to where it was asked for.
fn decline(s: &mut State) { if let Some((path, ..)) = s.android.get.licence.take() { if is_tool(&path) { s.android.get.open = false; } } }

fn start(s: &mut State, o: Offer) {
    let g = &mut s.android.get;
    if g.runs.iter().any(|r| r.offer.path == o.path) { if !o.tool() { editor::chosen(s, &o.path); } return; }
    let way = Arc::new(Way { stop: false.into(), step: Mutex::new(Step::Waiting) });
    g.runs.push(Run { offer: o.clone(), way: way.clone(), seen: Step::Waiting });
    s.android.done = None;
    s.android.get.seen();
    if !o.tool() { editor::chosen(s, &o.path); }
    if o.path == APKSIM { s.no_program = s.backend.program().err(); }
    s.background(move |b| { let got = b.get(&o, &way.stop, &|at| *way.step.lock().unwrap() = at); (o, got) }, |s, (o, got)| {
        let quiet = o.path == APKSIM && staged(s);
        let g = &mut s.android.get;
        g.runs.retain(|r| r.offer.path != o.path);
        g.arrived = if g.runs.is_empty() { 0 } else { g.arrived + o.bytes };
        match &got {
            _ if quiet => {}
            // One of several: the others are still to be told of.
            Ok(()) if g.runs.is_empty() && !matches!(g.news, Some(Err(_))) => g.news = Some(Ok(format!("{} is ready", o.title()))),
            Err(Some(_)) => g.news = Some(Err(format!("{} did not arrive", o.title()))),
            _ => {}
        }
        match got {
            Ok(()) => {
                s.android.done = Some(format!("{} is ready.", o.title()));
                // Now it is known what else is out of date.
                if o.path == EMULATOR { look(s); }
                if o.path == GRAPHICS { crate::manage::rescue::drawn(s); }
                if o.path == APKSIM { s.no_program = s.backend.program().err(); crate::manage::rescue::begin(s); }
            }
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
/// Also Google's programs.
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

/// All that is loading, as one: its name, how far it is in words, and the share that is here.
pub struct Sum { pub name: String, pub says: String, pub share: f32 }

pub fn sum(s: &State) -> Option<Sum> {
    let g = &s.android.get;
    let first = g.runs.iter().find(|r| !r.offer.tool()).or(g.runs.first())?;
    let name = if first.offer.tool() { first.offer.title() } else { first.offer.name.clone() };
    let name = if g.runs.len() > 1 { format!("{name} and {} more", g.runs.len() - 1) } else { name };
    let all = g.arrived + g.runs.iter().map(|r| r.offer.bytes).sum::<u64>();
    let have = g.arrived + g.runs.iter().map(|r| match r.seen { Step::Waiting => 0, Step::Loading { have, .. } => have, Step::Checking | Step::Unpacking => r.offer.bytes }).sum::<u64>();
    // apksim's comes from elsewhere, and so beside one of Google's.
    let rate = g.runs.iter().filter_map(|r| if let Step::Loading { rate, .. } = r.seen { Some(rate) } else { None }).reduce(|a, b| a + b);
    let says = match rate {
        Some(rate) => [Some(format!("{} of {}", human(have), human(all))), left(all.saturating_sub(have), rate)].into_iter().flatten().collect::<Vec<_>>().join(" · "),
        None if g.runs.iter().any(|r| r.seen == Step::Unpacking) => "Unpacking…".into(),
        None if g.runs.iter().any(|r| r.seen == Step::Checking) => "Checking…".into(),
        None => "Starting…".into(),
    };
    Some(Sum { name, says, share: have as f32 / all.max(1) as f32 })
}

/// For a picture: how it ended.
pub fn ended(s: &mut State, how: Result<&str, &str>) { let g = &mut s.android.get; g.runs.clear(); g.news = Some(how.map(String::from).map_err(String::from)); }

/// For a picture: how far apksim is.
#[derive(Clone, Copy, PartialEq)]
pub enum Own { Loads, Paused, Failed }

pub fn own_scene(s: &mut State, at: Own) {
    let (o, g) = (store::own::offer().clone(), &mut s.android.get);
    if at == Own::Failed { g.failed.insert(APKSIM.into(), "The download broke off: Could not resolve host: github.com. What has arrived is kept.".into()); }
    if at == Own::Loads {
        let seen = Step::Loading { have: 118_000_000, rate: 24_000_000 };
        g.runs.push(Run { offer: o, way: Arc::new(Way { stop: false.into(), step: Mutex::new(seen) }), seen });
    } else if let Some(h) = &mut s.android.held { h.parts.push(Part { path: APKSIM.into(), name: o.name, kind: String::new(), api: String::new(), have: 118_000_000, all: o.bytes }); }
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

/// Whether all there is to tell is on the stage already.
fn alone(s: &State) -> bool { staged(s) && !s.android.get.runs.is_empty() && s.android.get.runs.iter().all(|r| r.offer.path == APKSIM) }

/// In the middle of the console, while apksim is not on this Mac: how far it is, and what can be done.
pub fn stage(s: &State, ui: Ui) -> El {
    let runs = s.android.get.runs.iter().any(|r| r.offer.path == APKSIM);
    let (why, u) = (s.android.get.failed.get(APKSIM).filter(|_| !runs), under(s, ui, "own", APKSIM));
    let title = if why.is_some() { "apksim did not arrive" } else if u.is_some() && !runs { "apksim is not here yet" } else { "Getting apksim…" };
    let line = |key: &str, says: String| ui.note(key, says).w_full().wrap().align(rune::Align::Center);
    let waiting = crate::manage::rescue::waiting(s);
    let names: Vec<&str> = waiting.iter().map(String::as_str).collect();
    let then = match names.len() { 0 => "An APK that you drop here meanwhile starts right after.".to_owned(), n => format!("{} start{} as soon as it is here.", manager::list(&names), if n == 1 { "s" } else { "" }) };
    let choose = ui.button("empty-choose", "Choose an APK…", |_| {}).on_press(|s: &mut State, tx: &mut Tx| s.choose_apk(true, tx));
    let again = why.map(|_| "Try Again").or(u.as_ref().map(|_| "Go On")).filter(|_| !runs).map(|label| ui.button("own-again", label, |s| want(s, APKSIM)));
    let (sub, side, bar) = match u { Some(u) => (Some(u.sub), again.or(Some(u.side)), u.bar), None => (None, again, None) };
    col().key("own-stage").w(360.0).items_center().gap(space::S2)
        .child(text(title).key("own-title").font(type_::TITLE.lh(20.0)).color(ui.t.text))
        .child(line("own-says", "It runs your apps on this Mac, and is loaded only once.".into()))
        .children(why.map(|w| ui.error("own-failed", w.clone()).w_full().wrap().align(rune::Align::Center)))
        .children(bar.map(|b| col().w(280.0).pt(space::S1).child(b)))
        .children(sub.map(|s| line("own-sub", s)))
        .child(line("own-then", then).pt(space::S1))
        .child(row().pt(space::S1).gap(space::S2).center_y().children(side).child(choose))
}

/// apksim's own part of the window, and whether something is to be seen or done there.
pub fn own(s: &State, h: &Held, ui: Ui) -> (El, bool) {
    let g = &s.android.get;
    let busy = on_the_way(s).any(|p| p == APKSIM) || g.failed.contains_key(APKSIM) || h.apksim.is_none();
    let here = h.apksim.as_ref().map(|a| {
        let name = format!("apksim {}", a.release);
        ui.row(name.trim_end(), Some(ui.note("own-from", a.from)), if a.bytes > 0 { text(human(a.bytes)).key("own-size").font(NOTE).color(ui.t.text_secondary).pr(6.0) } else { el() })
    });
    let o = store::own::offer();
    let coming = busy.then(|| line(s, ui, "own", &format!("apksim {}", o.revision), "", APKSIM, ui.button("own-get", if g.failed.contains_key(APKSIM) { "Try Again" } else { "Get It Now" }, |s| want(s, APKSIM)).help(format!("{} to load", human(o.bytes)))));
    (ui.section("Simulator", here.into_iter().chain(coming).collect(), ui.foot(goes_on(s, ui, true).into_iter().chain([ui.note("own-foot", "Runs apps by itself. The Android versions are for Google’s emulator.")]).collect())).key("own-part"), busy)
}

/// For the console's sidebar: what is loading, or how that ended. It leads to the window.
pub fn aside(s: &State, ui: Ui) -> Option<El> {
    if alone(s) { return None; }
    let c = col().key("loading").role("button").focusable(true).w_full().padding(space::S2).gap(6.0).radius(radius::MD).hover(ui.t.hover).press(ui.t.press)
        .on_press(|s: &mut State, tx: &mut Tx| manager::open(s, tx));
    let inset = |c: El| el().key("aside").w_full().px(space::S2).pb(space::S1).child(c);
    if let Some(sum) = sum(s) {
        return Some(inset(c.label(format!("{}: {}", sum.name, sum.says))
            .child(col().w_full().gap(1.0).child(text(sum.name).font(type_::BODY).color(ui.t.text).truncate()).child(ui.note("loading-says", sum.says)))
            .child(bar(ui, sum.share))));
    }
    let (says, ink) = match s.android.get.news.as_ref()? { Ok(says) => (says, ui.t.text), Err(says) => (says, ui.warn()) };
    Some(inset(c.label(says.clone()).child(row().w_full().gap(space::S1).center_y()
        .child(text(says.clone()).key("loading-news").font(type_::BODY).color(ink).grow(1.0).shrink().min_w(0.0).truncate().help_when_truncated(says.clone()))
        .child(ui.glyph("loading-seen", &CLOSE, "Dismiss", ui.t.text_secondary, |s| s.android.get.seen())))))
}

/// The same in short, for the console without its sidebar.
pub fn pill(s: &State, ui: Ui) -> Option<El> {
    if alone(s) { return None; }
    let (says, ink) = match (sum(s), &s.android.get.news) {
        (Some(sum), _) => (format!("{} · {}%", sum.name, percent(sum.share)), ui.t.text_secondary),
        (_, Some(Ok(says))) => (says.clone(), ui.t.text_secondary),
        (_, Some(Err(says))) => (says.clone(), ui.warn()),
        _ => return None,
    };
    Some(row().key("loading").role("button").label(says.clone()).focusable(true).h(26.0).px(10.0).center_y().radius(13.0).hover(ui.t.hover).press(ui.t.press)
        .child(text(says).font(NOTE).color(ink).truncate()).on_press(|s: &mut State, tx: &mut Tx| manager::open(s, tx)))
}

/// For the menu bar.
pub fn told(s: &State) -> Option<String> {
    sum(s).map(|sum| format!("Getting {} · {}%", sum.name, percent(sum.share))).or_else(|| s.android.get.news.as_ref().map(|n| match n { Ok(says) | Err(says) => says.clone() }))
}

/// All of it is here only once it is done.
fn percent(share: f32) -> u32 { ((share * 100.0) as u32).min(99) }

/// What is worth saying under a list while something loads.
pub fn goes_on(s: &State, ui: Ui, own: bool) -> Option<El> {
    s.android.get.runs.iter().any(|r| (r.offer.path == APKSIM) == own).then(|| ui.note("goes-on", "You can close this window. Loading goes on, and the main window shows how far it is."))
}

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
    let sub = sub.trim_start_matches(" · ").to_owned();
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
    runs.chain(parts).filter(|(path, ..)| *path != APKSIM && !h.versions.iter().any(|v| v.path == **path))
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

/// Over the devices, while the emulator is not here.
pub fn no_emulator(s: &State, ui: Ui) -> Option<El> {
    if !s.android.held.as_ref()?.lacks.iter().any(|l| l == EMULATOR) || on_the_way(s).any(|p| p == EMULATOR) { return None; }
    let g = &s.android.get;
    let size = offer(s, EMULATOR).map(|o| format!(" ({})", human(o.bytes))).unwrap_or_default();
    let (why, does) = match &g.shop {
        Some(Err(why)) if !g.asking => (Some(ui.error("emulator-why", why.clone()).px(space::S2).pb(space::S2)), ui.button("emulator-again", "Try Again", look)),
        _ if g.wanted.is_some() => (None, ui.note("emulator-looking", "Asking Google…").pr(6.0)),
        _ => (None, ui.button("emulator-get", "Get It Now", |s| want(s, EMULATOR))),
    };
    let says = ui.note("emulator-says", format!("It comes along with your first device or Android version{size}"));
    let rows = std::iter::once(ui.row("Not on this Mac yet", Some(says), does)).chain(why).chain(trouble(s, ui, "emulator", EMULATOR)).collect();
    Some(ui.section("Google’s Android Emulator", rows, Some(ui.note("emulator-foot", "Apps also run without it, in apksim’s own simulator."))).key("no-emulator"))
}

pub fn view(s: &State, ui: Ui) -> El {
    let g = &s.android.get;
    if let Some((_, all)) = &g.licence { return licences(ui, all); }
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
    page.child(ui.section("Android Versions", rows, ui.foot(goes_on(s, ui, false).into_iter().chain([ui.note("shop-foot", "The sizes are what is loaded. Unpacked, a version takes about twice as much.")]).collect())).key("shop-list"))
        .children(some.then(|| ui.section("More", vec![ui.switch_with("special", "Betas and special builds", Some(ui.note("special-sub", "Also 16 KB pages, and older versions with newer extensions")), g.special, |s| s.android.get.special ^= true)], None).key("shop-more")))
}

fn one(s: &State, ui: Ui, o: &Offer, kind: &str) -> El {
    let (key, path) = (format!("get-{}", o.path.replace('/', "-")), o.path.clone());
    let here = s.android.held.as_ref().and_then(|h| h.versions.iter().find(|v| v.path == o.path));
    let more = o.kind.strip_prefix(kind).unwrap_or(&o.kind).trim_start_matches(", ");
    let facts = [Some(format!("API {}", o.api)), Some(more.to_owned()).filter(|m| !m.is_empty()), Some(human(o.bytes))].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let idle = match here {
        Some(v) if newer(s, v).is_none() => text("Installed").key(format!("{key}-here")).font(NOTE).color(ui.t.text_secondary).pr(6.0),
        _ if beyond(s, o) => el(),
        Some(_) => ui.button(key.clone() + "-go", "Update", move |s| want(s, &path)),
        None => ui.button(key.clone() + "-go", "Get", move |s| want(s, &path)).help(format!("Get {} ({})", o.name, o.kind)),
    };
    let lacks = o.lacks.as_ref().filter(|_| here.is_none() && beyond(s, o)).map(|v| ui.error(&format!("{key}-lacks"), format!("Needs Android Emulator {v}, which Google has not finished yet.")).px(space::S2).pb(space::S2));
    // While it loads the line has the size already.
    let loads = s.android.get.runs.iter().any(|r| r.offer.path == o.path) || s.android.held.as_ref().is_some_and(|h| h.parts.iter().any(|p| p.path == o.path));
    let facts = if loads { format!("API {}", o.api) } else { facts };
    line(s, ui, &key, &o.name, &facts, &o.path, idle).children(lacks)
}

fn licences(ui: Ui, all: &[(Vec<Offer>, Licence)]) -> El {
    let library = all.iter().any(|(_, l)| l.id == GRAPHICS);
    let of = all.iter().flat_map(|(o, _)| o).map(Offer::title).collect::<Vec<_>>();
    let why = if library { "Apps made with Flutter draw with a library called ANGLE. apksim takes it from Google’s Android Emulator, under these terms.".to_owned() }
        else { format!("{} come{} from Google, under these terms. This Mac has not agreed to them yet.", manager::list(&of.iter().map(String::as_str).collect::<Vec<_>>()), if of.len() == 1 { "s" } else { "" }) };
    let title = if library { "Two licences" } else if all.len() == 1 { "Google’s licence" } else { "Google’s two licences" };
    let card = |i: usize, l: &Licence| col().w_full().padding(space::S3).radius(radius::LG).fill(ui.t.card).border(1.0, ui.t.card_border)
        .child(text(l.text.clone()).key(if i == 0 { "licence-text".to_owned() } else { format!("licence-text-{i}") }).w_full().wrap().font(NOTE).color(ui.t.text));
    col().key("licence").w_full().gap(space::S2)
        .child(ui.title(title, None)).child(ui.note("licence-why", why).px(space::S3))
        .children(all.iter().enumerate().flat_map(|(i, (o, l))| {
            // What each is for matters only when there are several.
            let names: Vec<String> = o.iter().map(Offer::title).collect();
            let head = (all.len() > 1).then(|| format!("For {}{}", manager::list(&names.iter().map(String::as_str).collect::<Vec<_>>()), all[..i].iter().find_map(|(_, k)| added(&k.text, &l.text)).unwrap_or_default()));
            [head.map(|h| ui.note(&format!("licence-for-{i}"), h).px(space::S3).pt(space::S2)), Some(card(i, l))]
        }.into_iter().flatten()))
}

/// What a licence has over one with the same words, by the numbers of the clauses. Google's differ in one.
fn added(one: &str, other: &str) -> Option<String> {
    let parts = |t: &str| t.split("\n\n").map(|p| p.trim().to_owned()).filter(|p| !p.is_empty()).collect::<Vec<_>>();
    let (one, other) = (parts(one), parts(other));
    let new: Vec<&String> = other.iter().filter(|p| !one.contains(p)).collect();
    if new.is_empty() || !one.iter().all(|p| other.contains(p)) { return None; }
    let numbers: Option<Vec<&str>> = new.iter().map(|p| p.split_whitespace().next().filter(|n| n.starts_with(|c: char| c.is_ascii_digit()))).collect();
    let numbers = numbers?;
    Some(format!(". It adds clause{} {} to the one above.", if numbers.len() == 1 { "" } else { "s" }, manager::list(&numbers)))
}

/// Stands under the licence, however far that is scrolled.
pub fn licence_buttons(s: &State, ui: Ui) -> El {
    let several = s.android.get.licence.as_ref().is_some_and(|(_, all)| all.len() > 1);
    row().key("licence-buttons").w_full().padding(space::S3).gap(space::S2).child(el().grow(1.0))
        .child(ui.button("licence-cancel", "Cancel", decline)).child(ui.button("licence-agree", if several { "Agree to Both and Get It" } else { "Agree and Get It" }, agree))
}

#[cfg(test)]
mod tests;
