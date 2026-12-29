//! What happened in the app: apksim's event feed, with the requests that failed.
//!
//! The feed is a ring of 128 short events that each reader reads by number, so readers do not disturb one
//! another. Off by default; apksim's MCP server turns it on. Turning it on costs the app next to nothing and
//! takes nothing from another reader, so opening this list does that. Turning it *off* throws away what all of
//! them have not read, so this window never does, nor does it turn it on again once someone else has turned it off.

use std::collections::VecDeque;

use rune::tok::{space, type_};
use rune::{El, ScrollSpec, col, el, row, text};
use serde_json::Value;

use crate::model::State;
use crate::ui::{NOTE, Ui};
use crate::view::plain;

const KEEP: usize = 500;

#[derive(Clone, Debug, PartialEq)]
pub struct Event { pub seq: u64, pub ms: u64, pub kind: String, pub detail: String }

#[derive(Default)]
pub struct Events {
    pub list: VecDeque<Event>,
    next: u64,
    /// Events that were gone before they were read.
    pub missed: u64,
    /// Requests that failed since the app started, and the last few of them.
    pub failed: u64,
    pub failures: Vec<String>,
    /// `None`: not read yet.
    pub on: Option<bool>,
    pub error: Option<String>,
    busy: bool,
    asked: bool,
}

/// `{"next":3,"missed":0,"events":[{"seq":2,"timeMs":1798466574866,"kind":"screen","detail":"home"}]}`.
pub fn parse(raw: &str) -> Option<(u64, u64, Vec<Event>)> {
    let v: Value = serde_json::from_str(raw).ok()?;
    let text = |e: &Value, k: &str| e[k].as_str().unwrap_or("").to_owned();
    let list = v["events"].as_array()?.iter()
        .map(|e| Event { seq: e["seq"].as_u64().unwrap_or(0), ms: e["timeMs"].as_u64().unwrap_or(0), kind: text(e, "kind"), detail: text(e, "detail") }).collect();
    Some((v["next"].as_u64()?, v["missed"].as_u64().unwrap_or(0), list))
}

/// `2 failed: LAST | LAST`, the newest last.
pub fn parse_failures(raw: &str) -> Option<(u64, Vec<String>)> {
    let (count, rest) = raw.split_once(" failed")?;
    let list = rest.strip_prefix(": ").map(|r| r.split(" | ").map(str::to_owned).collect()).unwrap_or_default();
    Some((count.parse().ok()?, list))
}

/// Reads what is new: both questions in one round trip, the failures first, for asking for them is what makes apksim
/// put the last ones in the feed. `turn_on`: first turn the feed on.
pub fn read(s: &mut State, turn_on: bool) {
    let Some(port) = s.selected.filter(|_| !s.debug.events.busy) else { return };
    let e = &mut s.debug.events;
    e.busy = true;
    let ask = format!("events {}", e.next);
    // Once for each simulator: what someone turned off later stays off.
    let may = turn_on || !std::mem::replace(&mut e.asked, true);
    s.background(move |b| {
        let mut r = b.ask(port, &["network failures", &ask]);
        if may && r[1].as_ref().is_err_and(|e| e.contains("feed off")) {
            r = match b.command(port, "events on") { Ok(_) => b.ask(port, &["network failures", &ask]), Err(e) => vec![r.remove(0), Err(e)] };
        }
        r
    }, move |s, mut r| {
        if s.selected != Some(port) { return false; } // `switched` made a new list
        s.debug.events.busy = false;
        let feed = r.pop().unwrap_or_else(|| Err("no answer".into()));
        s.debug.events.take(feed, r.pop().and_then(Result::ok).as_deref())
    });
}

impl Events {
    /// True when there is something new.
    fn take(&mut self, feed: Result<String, String>, failures: Option<&str>) -> bool {
        let before = (self.on, self.error.clone(), self.failed);
        let mut news = 0;
        match feed.map(|r| parse(&r).ok_or(r)) {
            Ok(Ok((next, missed, list))) => {
                // Numbers only go up, so lower ones are a new process's.
                if next < self.next { *self = Events { asked: true, ..Events::default() }; return true; }
                (self.on, self.error, self.next) = (Some(true), None, next);
                if !self.list.is_empty() { self.missed += missed; }
                // Two answers may tell the same, when another simulator was looked at between the questions.
                let last = self.list.back().map_or(0, |e| e.seq);
                let list: Vec<Event> = list.into_iter().filter(|e| self.list.is_empty() || e.seq > last).collect();
                news = list.len();
                self.list.extend(list);
                let extra = self.list.len().saturating_sub(KEEP);
                self.list.drain(..extra);
            }
            Err(e) if e.contains("feed off") => (self.on, self.error) = (Some(false), None),
            Ok(Err(e)) | Err(e) => self.error = Some(e),
        }
        if let Some((count, last)) = failures.and_then(parse_failures) {
            // The feed says only that a request failed. When the numbers agree, say which, there too.
            let new = count.saturating_sub(self.failed) as usize;
            let from = self.list.len() - news.min(self.list.len());
            let mut blank: Vec<&mut Event> = self.list.iter_mut().skip(from).filter(|e| e.kind == "network").collect();
            if blank.len() == new {
                for (e, what) in blank.iter_mut().rev().zip(last.iter().rev()) { e.detail = what.clone(); }
            }
            (self.failed, self.failures) = (count, last);
        }
        news > 0 || before != (self.on, self.error.clone(), self.failed)
    }
}

/// An event in words, and whether it is bad news.
fn say(e: &Event) -> (String, String, bool) {
    let class = |c: &str| c.rsplit('.').next().unwrap_or(c).to_owned();
    let (what, more, bad) = match (e.kind.as_str(), e.detail.as_str()) {
        ("activity", "none") => ("No screen", String::new(), false),
        ("activity", a) => ("Screen", class(a), false),
        ("dialog", "shown") => ("Dialog opened", String::new(), false),
        ("dialog", _) => ("Dialog closed", String::new(), false),
        ("toast", t) => ("Toast", t.to_owned(), false),
        ("ime", "shown") => ("Keyboard shown", String::new(), false),
        ("ime", _) => ("Keyboard hidden", String::new(), false),
        ("permission", p) => ("Asked for permission", p.split(", ").map(plain).collect::<Vec<_>>().join(", "), false),
        ("network", "request failed") => ("Request failed", String::new(), true),
        ("network", d) => ("Request failed", d.to_owned(), true),
        ("exception", x) => ("Crashed", class(x), true),
        ("screen", "home") => ("Sent to the home screen", String::new(), false),
        ("screen", "resume") => ("Back in front", String::new(), false),
        ("screen", "lock") => ("Locked", String::new(), false),
        (kind, d) => return (plain(kind), d.to_owned(), false),
    };
    (what.to_owned(), more, bad)
}

fn event_row(e: &Event, zone: i32, line: bool, ui: Ui) -> El {
    let (what, more, bad) = say(e);
    let one = col().w_full().px(space::S2).py(space::S2).gap(2.0)
        .child(row().w_full().gap(space::S3).center_y()
            .child(text(what).font(type_::BODY).color(if bad { ui.warn() } else { ui.t.text }).grow(1.0).shrink().min_w(0.0).truncate())
            .child(text(super::clock(e.ms, zone, false)).font(NOTE.mono()).color(ui.t.text_secondary)))
        .children((!more.is_empty()).then(|| text(more).font(NOTE).color(ui.t.text_secondary).w_full().wrap_anywhere()));
    col().w_full().children(line.then(|| ui.hairline())).child(one)
}

pub fn view(s: &State, ui: Ui) -> El {
    let e = &s.debug.events;
    let mut c = col().w_full().h_full().min_h(0.0).gap(space::S3);
    if let Some(why) = &e.error { c = c.child(ui.error("events-error", format!("Could not read the events: {why}")).pl(space::S3)); }
    if e.on == Some(false) {
        c = c.child(row().w_full().pl(space::S3).gap(space::S2).center_y()
            .child(ui.note("events-off", "Another program turned the events off.").grow(1.0).shrink())
            .child(ui.button("events-on", "Turn On", |s| read(s, true))));
    }
    if e.failed > 0 {
        let mut n = ui.notice("failures", &format!("{} failed request{}", e.failed, if e.failed == 1 { "" } else { "s" }));
        for (i, f) in e.failures.iter().rev().enumerate() { n = n.child(text(f.clone()).key(format!("failure-{i}")).w_full().wrap_anywhere().selectable(true).font(NOTE.mono()).color(ui.t.text)); }
        c = c.child(n.child(ui.note("failures-hint", "The last five. Answers of 500 and up count only while a recording runs.").pt(space::S1)));
    }
    let mut list = col().w_full().grow(1.0).shrink().min_h(0.0).gap(space::S2).child(ui.title("What happened", None).key("events-title"));
    if e.list.is_empty() {
        let says = if e.on.is_none() && e.error.is_none() { "Reading…" } else { "Nothing yet. Screens, dialogs, toasts, permission requests and crashes show here." };
        return c.child(list.child(ui.note("events-empty", says).pl(space::S3)));
    }
    // The newest first.
    let zone = s.debug.zone;
    let at = |s: &State, i: usize| s.debug.events.list.len().checked_sub(i + 1);
    let rows = col().key("event-rows").w_full().virtual_rows(e.list.len(), 34.0,
        move |s: &State, i| at(s, i).and_then(|i| s.debug.events.list.get(i)).map_or(String::new(), |e| format!("event-{}", e.seq)).into(),
        move |s: &State, i| at(s, i).and_then(|i| s.debug.events.list.get(i)).map_or_else(el, |e| event_row(e, zone, i > 0, ui)));
    list = list.child(ui.pane(col().key("events").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows)));
    if e.missed > 0 { list = list.child(ui.note("events-missed", format!("{} came too fast to be read.", e.missed)).pl(space::S3)); }
    c.child(list)
}
