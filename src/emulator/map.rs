//! Where a device believes it is, picked on Apple's map or by the name of a place. The map is a Mac view of its own in the
//! panel (native/map.m). It is made when it is opened and let go of when it is out of sight, for it takes more memory than all the rest.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rune::tok::{radius, space, type_};
use rune::{El, Icon, NativeView, TextEdit, col, el, row, text, text_input};

use super::device::place;
use crate::ffi;
use crate::model::{Msg, State, Tab};
use crate::ui::{NOTE, Ui, choices};

/// Where every emulator starts, then some on both sides of Greenwich and of the equator.
const PLACES: [(&str, &str); 8] = [("37.4220, -122.0840", "Mountain View"), ("37.7749, -122.4194", "San Francisco"), ("40.7128, -74.0060", "New York"), ("51.5074, -0.1278", "London"), ("48.8566, 2.3522", "Paris"),
    ("35.6762, 139.6503", "Tokyo"), ("-33.8688, 151.2093", "Sydney"), ("-23.5505, -46.6333", "São Paulo")];
const MAP: &str = "map";
/// A town, in degrees from north to south.
const TOWN: f64 = 0.12;
/// How long nothing has to be typed before Apple is asked.
const PAUSE: Duration = Duration::from_millis(180);
static PIN: Icon = Icon { name: "pin", view: 16.0, body: r#"<g stroke-linejoin="round" stroke="currentColor" stroke-width="1.3"><path d="M8 14S3.5 9.9 3.5 6.6a4.5 4.5 0 0 1 9 0C12.5 9.9 8 14 8 14Z"/><circle cx="8" cy="6.5" r="1.6"/></g>"# };

type At = (f64, f64);

/// A place that was looked for, and how many degrees of the map show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Found { pub name: String, pub at: At, pub span: f64 }

#[derive(Default)]
pub struct Picker {
    pub open: bool,
    pub typed: TextEdit,
    /// What it may be the start of: names, and where those are.
    guesses: Vec<(String, String)>,
    said: Option<String>,
    /// Counts what was asked, so that an answer to what is no longer typed is dropped.
    asked: Arc<AtomicU64>,
    /// What the place that was found last is called.
    named: Option<(String, At)>,
    span: f64,
    slot: Option<NativeView>,
    map: Option<ffi::Map>,
    /// Where the pin is, and where the device was when that was looked at last.
    pinned: At,
    seen: Option<At>,
}

impl Picker {
    /// Lets go of the map, not of its being open.
    pub fn put_away(&mut self) { (self.map, self.slot, self.seen) = (None, None, None); }
    fn next(&self) -> u64 { self.asked.fetch_add(1, Ordering::Relaxed) + 1 }
    fn quiet(&mut self) { self.next(); self.guesses.clear(); self.said = None; }
}

fn same(a: At, b: At) -> bool { (a.0 - b.0).abs() < 1e-4 && (a.1 - b.1).abs() < 1e-4 }

/// Which of the places on offer it is at.
fn known(now: At) -> Option<&'static (&'static str, &'static str)> { PLACES.iter().find(|p| place(p.0).is_some_and(|p| same(p, now))) }

/// What the place where it is is called, as far as that is known.
fn called(s: &State, now: At) -> Option<&str> { known(now).map(|p| p.1).or_else(|| s.virtuals.map.named.as_ref().filter(|n| same(n.1, now)).map(|n| n.0.as_str())) }

// ── what Apple says ────────────────────────────────────────────────────────

const SILENT: &str = "Apple Maps does not answer. Is this Mac online?";

/// The places whose names begin like that. Waits for the answer; not for the main thread.
pub fn guess(words: &str) -> Result<Vec<(String, String)>, String> { guesses(&ffi::map_guess(words)) }
fn guesses(said: &str) -> Result<Vec<(String, String)>, String> {
    if said == "!" { return Err(SILENT.into()); }
    Ok(said.lines().filter_map(|l| l.split_once('\t')).filter(|l| !l.0.is_empty()).map(|(a, b)| (a.to_owned(), b.to_owned())).collect())
}

/// Where that is.
pub fn locate(words: &str) -> Result<Option<Found>, String> { found(&ffi::map_find(words)) }
fn found(said: &str) -> Result<Option<Found>, String> {
    if said == "!" { return Err(SILENT.into()); }
    let mut w = said.split('\t');
    let name = w.next().unwrap_or("").to_owned();
    let mut n = || w.next()?.parse::<f64>().ok().filter(|n| n.is_finite());
    Ok((|| Some(Found { name, at: (n()?, n()?), span: n()? }))())
}

// ── picking ────────────────────────────────────────────────────────────────

/// Sends the selected device there.
fn go(s: &mut State, at: At, span: f64, name: Option<String>) {
    if !s.emulated() { return; }
    let round = |v: f64| (v * 1e6).round() / 1e6;
    let at = (round(at.0), round(at.1));
    let m = &mut s.virtuals.map;
    m.quiet();
    (m.span, m.named) = (span, name.map(|n| (n, at)));
    s.send(format!("location {}, {}", at.0, at.1));
}

/// Something was typed: coordinates wait for Return, and all else is looked up when the typing pauses.
pub(super) fn typed(s: &mut State) {
    let words = s.virtuals.map.typed.text.trim().to_owned();
    let m = &mut s.virtuals.map;
    m.said = None;
    let n = m.next();
    if words.is_empty() || place(&words).is_some() { m.guesses.clear(); return; }
    let (asked, pause) = (m.asked.clone(), if s.sync { Duration::ZERO } else { PAUSE });
    s.background(move |b| {
        std::thread::sleep(pause);
        (asked.load(Ordering::Relaxed) == n).then(|| b.guess(&words))
    }, move |s, got| {
        let m = &mut s.virtuals.map;
        let Some(got) = got.filter(|_| m.asked.load(Ordering::Relaxed) == n) else { return false };
        match got {
            Ok(g) => { m.said = g.is_empty().then(|| "No place has that name.".into()); m.guesses = g; }
            Err(e) => { m.guesses.clear(); m.said = Some(e); }
        }
        true
    });
}

/// Return: the coordinates, the first of the places on offer, or whatever Apple finds for it.
pub(super) fn enter(s: &mut State) {
    let words = s.virtuals.map.typed.text.trim().to_owned();
    if let Some(at) = place(&words) { s.virtuals.map.typed = TextEdit::default(); return go(s, at, TOWN, None); }
    match s.virtuals.map.guesses.first().cloned() { Some(g) => choose(s, &g), None if !words.is_empty() => look(s, words, None), None => {} }
}

fn choose(s: &mut State, (name, sub): &(String, String)) {
    let words = if sub.is_empty() { name.clone() } else { format!("{name}, {sub}") };
    look(s, words, Some(name.clone()));
}

fn look(s: &mut State, words: String, name: Option<String>) {
    let (n, port) = (s.virtuals.map.next(), s.selected);
    s.background(move |b| b.locate(&words), move |s, got| {
        // Another device may be selected by now, or something else asked.
        if s.selected != port || s.virtuals.map.asked.load(Ordering::Relaxed) != n { return false; }
        match got {
            Ok(Some(f)) => { s.virtuals.map.typed = TextEdit::default(); go(s, f.at, f.span, Some(name.unwrap_or(f.name))); }
            Ok(None) => s.virtuals.map.said = Some("That place was not found.".into()),
            Err(e) => s.virtuals.map.said = Some(e),
        }
        true
    });
}

// ── the map ────────────────────────────────────────────────────────────────

/// Has the map there while it is in sight, with its pin where the device is. With each look of the console's window.
/// Whether the window has to be drawn anew, and whether to look again soon.
pub fn sync(s: &mut State) -> (bool, bool) {
    let now = s.dev.place.filter(|_| s.virtuals.map.open && s.panel && s.tab == Tab::Device && s.emulated());
    let Some(now) = now else {
        let had = s.virtuals.map.slot.is_some();
        if had { s.virtuals.map.put_away(); }
        return (had, false);
    };
    let Some(slot) = &s.virtuals.map.slot else { s.virtuals.map.slot = Some(NativeView::new()); return (true, true) };
    if s.virtuals.map.map.is_none() {
        if !slot.in_window() { return (false, slot.is_backed()); }
        let (inbox, waker) = (s.inbox.clone(), s.waker.clone());
        s.virtuals.map.map = ffi::Map::new(slot, now, Box::new(move |lat, lon| {
            inbox.lock().unwrap().push(Msg::Then(Box::new(move |s| { clicked(s, (lat, lon)); true })));
            if let Some(w) = &waker { w() }
        }));
        (s.virtuals.map.pinned, s.virtuals.map.seen) = (now, Some(now));
        return (false, false);
    }
    // Only when the device has moved: just after a click it has not yet.
    let m = &mut s.virtuals.map;
    if m.seen.replace(now) != Some(now) && !same(m.pinned, now) {
        m.pinned = now;
        let span = if m.span > 0.0 { m.span } else { TOWN };
        if let Some(map) = &m.map { map.show(now, span); }
    }
    (false, false)
}

/// The pin is there already, and the map stays as it is.
pub(super) fn clicked(s: &mut State, at: At) {
    s.virtuals.map.pinned = at;
    go(s, at, 0.0, None);
}

// ── its rows ───────────────────────────────────────────────────────────────

pub(super) fn rows(s: &State, ui: Ui, at: At) -> Vec<El> {
    let m = &s.virtuals.map;
    let pin = ui.glyph("map-toggle", &PIN, if m.open { "Close the map" } else { "Choose on a map" }, if m.open { ui.accent() } else { ui.t.text_secondary }, |s| {
        let m = &mut s.virtuals.map;
        m.open = !m.open;
        m.quiet();
    }).checked(m.open);
    let menu = ui.menu("pick-place", "Location", called(s, at).unwrap_or("Custom"), |s| {
        let now = s.dev.place.and_then(|at| known(at).map(|p| p.0).or_else(|| called(s, at)));
        choices(PLACES.iter().map(|(at, name)| (*at, (*name).to_owned())), now).separator().item(rune::PopupItem::new(MAP, "Choose on Map…"))
    }, |s, id| if id == MAP { s.virtuals.map.open = true; } else if let Some(at) = place(id) { go(s, at, TOWN, None) });
    let mut rows = vec![ui.row("Location", Some(ui.note("place", format!("{:.4}, {:.4}", at.0, at.1))), row().gap(space::S1).center_y().child(pin).child(menu))];
    if !m.open { return rows; }
    let t = ui.t;
    let search = ui.field(true, text_input(&m.typed, type_::LABEL).key("place-typed").label("Search for a place").single_line().grow(1.0).color(t.text)
        .placeholder("City, address or 48.8584, 2.2945", t.text_secondary)
        .on_edit(|s: &mut State| &mut s.virtuals.map.typed)
        .on_input_change(|s: &mut State, _| typed(s))
        .on_submit(|s: &mut State, _| enter(s)), None);
    let list = (!m.guesses.is_empty()).then(|| col().key("guesses").w_full().children(m.guesses.iter().enumerate().map(|(i, g)| {
        let (label, g) = (if g.1.is_empty() { g.0.clone() } else { format!("{}, {}", g.0, g.1) }, g.clone());
        row().key(format!("guess-{i}")).role("button").label(label.clone()).focusable(true).w_full().h(28.0).px(space::S2).gap(space::S2).center_y().radius(radius::MD).hover(t.hover).press(t.press)
            .child(text(g.0.clone()).font(NOTE).color(t.text).max_w(200.0).truncate())
            .child(text(g.1.clone()).font(NOTE).color(t.text_secondary).grow(1.0).shrink().min_w(0.0).truncate().help_when_truncated(label))
            .on_press(move |s: &mut State| choose(s, &g))
    })));
    let map = el().key("map").label("Map").w_full().h(240.0).radius(radius::MD).fill(t.control_track);
    let map = match &m.slot { Some(slot) => map.native_view(slot), None => map };
    rows.push(col().key("place-row").w_full().px(space::S2).pt(space::S2).pb(10.0).gap(space::S2)
        .child(row().w_full().child(search)).children(m.said.as_ref().map(|e| ui.error("place-error", e.clone()))).children(list).child(map)
        .child(ui.note("map-hint", "Click the map to move the phone there.")));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_apple_says_is_read() {
        assert_eq!(guesses("Paris\tFrance\nParaguay\t\n\n").unwrap(), [("Paris".into(), "France".into()), ("Paraguay".into(), String::new())]);
        assert_eq!(guesses(""), Ok(vec![]));
        assert_eq!(found("Eiffel Tower\t48.858300\t2.294500\t0.006000"), Ok(Some(Found { name: "Eiffel Tower".into(), at: (48.8583, 2.2945), span: 0.006 })));
        for none in ["", "Paris\t1", "Paris\tx\t2\t3", "Paris\tnan\t2\t3"] { assert_eq!(found(none), Ok(None), "{none}"); }
        assert_eq!((guesses("!"), found("!")), (Err(SILENT.into()), Err(SILENT.into())));
    }
}
