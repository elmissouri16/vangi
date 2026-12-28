//! The app's log. `logwatch` turns a connection into it: what apksim has kept, then each line as it is
//! written. One thread reads it, only while it is on show, and hands over what came at most a few times a
//! second, so a chatty app costs as many redraws as a quiet one.

use std::collections::{HashMap, VecDeque};
use std::io::{ErrorKind, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune::tok::{self, Theme, radius, type_};
use rune::{Color, El, ScrollSpec, TextEdit, Tx, col, row, text, text_input};

use crate::ctl::Backend;
use crate::model::{Msg, State};
use crate::view::chip;

/// The lines kept, and how many more pile up before the oldest go: dropping some at a time keeps the list steady.
pub const KEEP: usize = 5000;
const SLACK: usize = 500;
/// The least time between two deliveries to the window.
const BATCH: Duration = Duration::from_millis(250);
/// After a quiet time, wait this much for the rest of what the app is saying.
const GATHER: Duration = Duration::from_millis(15);
/// A message is cut here. `Log` itself cuts at about 4000.
const MAX_MSG: usize = 4096;
/// A line longer than this is not one of apksim's.
const MAX_LINE: usize = 1 << 20;
/// Before a stream that broke is tried again.
const RETRY_SECS: f64 = 5.0;
const ROW: f32 = 20.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Line { pub level: u8, pub nanos: u64, pub tid: u32, pub tag: String, pub msg: String }

/// `LEVEL NANOS TID TAG<tab>MESSAGE`, with backslash, tab and line breaks escaped.
pub fn parse(raw: &str) -> Option<Line> {
    let (head, msg) = raw.split_once('\t')?;
    let mut w = head.splitn(4, ' ');
    let level = w.next().filter(|l| matches!(*l, "V" | "D" | "I" | "W" | "E" | "F"))?.as_bytes()[0];
    let (nanos, tid) = (w.next()?.parse().ok()?, w.next()?.parse().ok()?);
    Some(Line { level, nanos, tid, tag: unescape(w.next()?, 200), msg: unescape(msg, MAX_MSG) })
}

fn unescape(s: &str, most: usize) -> String {
    let mut out = String::with_capacity(s.len().min(most));
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if out.len() >= most { out.push('…'); break; }
        out.push(match c {
            '\\' => match chars.next() { Some('t') => '\t', Some('n') => '\n', Some('r') => '\r', Some(x) => x, None => '\\' },
            c => c,
        });
    }
    out
}

/// How bad a level is, for the filter.
fn rank(level: u8) -> usize { b"VDIWEF".iter().position(|l| *l == level).unwrap_or(0) }

// ── reading ────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Wire { stopped: bool, sock: Option<TcpStream> }

/// What the reader has for the window: lines, and why it ended once it has.
#[derive(Default)]
struct Pending { lines: VecDeque<Line>, end: Option<Result<(), String>>, told: bool }

/// Shared by the reader and the window.
#[derive(Default)]
pub struct Tail { wire: Mutex<Wire>, pending: Mutex<Pending> }

impl Tail {
    fn stop(&self) {
        let mut w = self.wire.lock().unwrap();
        w.stopped = true;
        // Wakes the reader out of its read at once.
        if let Some(s) = w.sock.take() { s.shutdown(Shutdown::Both).ok(); }
    }
    fn stopped(&self) -> bool { self.wire.lock().unwrap().stopped }
}

/// The window's end. Dropping it closes the connection and ends the thread.
pub struct Watch(Arc<Tail>);
impl Drop for Watch { fn drop(&mut self) { self.0.stop(); } }

/// Reads until the instance ends (`Ok`), the connection fails or the window lets go. `after`: the time of the
/// newest line the window has, for apksim tells the whole of what it keeps to each new watcher.
fn read(backend: &dyn Backend, port: u16, tail: &Tail, after: u64, deliver: &dyn Fn(Vec<Line>)) -> Result<(), String> {
    let mut sock = backend.open(port)?;
    {
        let mut w = tail.wire.lock().unwrap();
        if w.stopped { return Ok(()); }
        w.sock = Some(sock.try_clone().map_err(|e| e.to_string())?);
    }
    sock.write_all(b"logwatch\n").map_err(|e| e.to_string())?;
    let (mut buf, mut chunk) = (Vec::new(), vec![0; 64 << 10]);
    let mut batch: VecDeque<Line> = VecDeque::new();
    let (mut greeted, mut old) = (false, after > 0);
    let mut last: Option<Instant> = None; // the last delivery
    let mut due: Option<Instant> = None; // when `batch` must go
    loop {
        // Nothing waiting to be handed over: sleep until there is something to read, however long.
        let wait = due.map(|d| d.saturating_duration_since(Instant::now()));
        let over = wait.is_some_and(|w| w.is_zero());
        let got = if over { None } else {
            // A silent app is no failure, but one that never answers the command is.
            // macOS refuses this once the other end has gone. What it said last is still there to be read, and reading
            // no longer waits then.
            sock.set_read_timeout(wait.or((!greeted).then_some(Duration::from_secs(20)))).ok();
            match sock.read(&mut chunk) {
                Ok(n) => Some(n),
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) && greeted => None,
                Err(_) if tail.stopped() => return Ok(()),
                // The end of a process may reset the connection: an end like any other.
                Err(e) if e.kind() == ErrorKind::ConnectionReset && greeted => Some(0),
                Err(e) => return Err(e.to_string()),
            }
        };
        if let Some(n) = got.filter(|n| *n > 0) {
            buf.extend_from_slice(&chunk[..n]);
            let mut from = 0;
            while let Some(len) = buf[from..].iter().position(|b| *b == b'\n') {
                let raw = String::from_utf8_lossy(&buf[from..from + len]);
                from += len + 1;
                if !greeted {
                    if raw != "ok logwatch" { return Err(raw.trim_start_matches("error:").trim().to_owned()); }
                    greeted = true;
                    continue;
                }
                let Some(line) = parse(&raw) else { continue };
                old &= line.nanos <= after;
                if old { continue; }
                if batch.len() == KEEP { batch.pop_front(); }
                batch.push_back(line);
            }
            buf.drain(..from);
            if buf.len() > MAX_LINE { buf.clear(); }
            if !batch.is_empty() && due.is_none() {
                let soon = Instant::now() + GATHER;
                due = Some(last.map_or(soon, |l| soon.max(l + BATCH)));
            }
        }
        let ended = got == Some(0);
        if ended || due.is_some_and(|d| d <= Instant::now()) {
            if tail.stopped() { return Ok(()); }
            if !batch.is_empty() { deliver(std::mem::take(&mut batch).into()); }
            (last, due) = (Some(Instant::now()), None);
        }
        if ended { return if greeted { Ok(()) } else { Err("the simulator closed the connection".into()) }; }
    }
}

// ── the log as shown ───────────────────────────────────────────────────────

/// A log with its filter. Lines are known by a number that never changes, however many older ones are dropped.
pub struct Log {
    /// The simulator it is from, and that one's APK.
    pub port: u16,
    pub apk: String,
    lines: VecDeque<Line>,
    first: u64,
    /// The numbers of the lines the filter lets through.
    shown: VecDeque<u64>,
    /// Changes when `shown` is made anew, not when it grows.
    version: u64,
    pub level: u8,
    pub filter: TextEdit,
    /// Lines that came while paused.
    held: Option<VecDeque<Line>>,
    newest: u64,
    /// The line whose whole message is shown.
    pub open: Option<u64>,
    /// The start of the last crash, and what was thrown.
    pub crash: Option<(u64, String)>,
    /// The thread that is crashing: its lines go on with the stack.
    crashing: Option<u32>,
    pub at_end: bool,
    pub error: Option<String>,
    /// The app's process has gone.
    pub ended: bool,
}

impl Default for Log {
    fn default() -> Self {
        Log { port: 0, apk: String::new(), lines: VecDeque::new(), first: 0, shown: VecDeque::new(), version: 0, level: b'V', filter: TextEdit::default(),
            held: None, newest: 0, open: None, crash: None, crashing: None, at_end: true, error: None, ended: false }
    }
}

impl Log {
    pub fn paused(&self) -> bool { self.held.is_some() }
    pub fn len(&self) -> usize { self.lines.len() }
    pub fn shown(&self) -> usize { self.shown.len() }
    /// How many lines wait for the pause to end.
    #[cfg(test)]
    pub fn waiting(&self) -> usize { self.held.as_ref().map_or(0, VecDeque::len) }
    fn line(&self, n: u64) -> Option<&Line> { self.lines.get(n.checked_sub(self.first)? as usize) }
    #[cfg(test)]
    pub fn lines_last(&self) -> Option<u64> { self.lines.back().map(|l| l.nanos) }
    /// The message of the `i`th line on show.
    #[cfg(test)]
    pub fn at(&self, i: usize) -> Option<&Line> { self.line(*self.shown.get(i)?) }

    fn passes(level: u8, needle: &str, l: &Line) -> bool {
        rank(l.level) >= rank(level) && (needle.is_empty() || holds(&l.tag, needle) || holds(&l.msg, needle))
    }

    fn needle(&self) -> String { self.filter.text.trim().to_lowercase() }

    /// Takes on new lines. True when what is on show changed.
    pub fn add(&mut self, new: Vec<Line>) -> bool {
        if let Some(l) = new.last() { self.newest = self.newest.max(l.nanos); }
        if let Some(held) = &mut self.held {
            held.extend(new);
            let extra = held.len().saturating_sub(KEEP);
            held.drain(..extra);
            return false;
        }
        let needle = self.needle();
        let mut changed = false;
        for l in new {
            let n = self.first + self.lines.len() as u64;
            self.watch_for_crash(n, &l);
            if Self::passes(self.level, &needle, &l) { self.shown.push_back(n); changed = true; }
            self.lines.push_back(l);
        }
        if self.lines.len() > KEEP + SLACK {
            let extra = self.lines.len() - KEEP;
            self.lines.drain(..extra);
            self.first += extra as u64;
            let gone = self.shown.partition_point(|n| *n < self.first);
            self.shown.drain(..gone);
            if gone > 0 { self.version += 1; changed = true; }
            if self.crash.as_ref().is_some_and(|c| c.0 < self.first) { self.crash = None; }
        }
        changed
    }

    /// Android logs a crash as `AndroidRuntime`: a title, the process, what was thrown, then the stack, one line each.
    fn watch_for_crash(&mut self, n: u64, l: &Line) {
        if l.tag == "AndroidRuntime" && l.msg.starts_with("FATAL EXCEPTION") {
            self.crash = Some((n, l.msg.lines().next().unwrap_or("").to_owned()));
            self.crashing = Some(l.tid);
        } else if self.crashing == Some(l.tid) && l.tag == "AndroidRuntime" && !l.msg.starts_with("Process:") {
            if let Some(c) = &mut self.crash { c.1 = l.msg.lines().next().unwrap_or("").to_owned(); }
            self.crashing = None;
        }
    }

    fn is_crash(l: &Line) -> bool { l.level == b'F' || (l.level == b'E' && l.tag == "AndroidRuntime") }

    pub fn refilter(&mut self) {
        let needle = self.needle();
        self.shown = self.lines.iter().zip(self.first..).filter(|(l, _)| Self::passes(self.level, &needle, l)).map(|(_, n)| n).collect();
        self.version += 1;
    }

    /// Pauses, or goes on with what came meanwhile.
    pub fn pause(&mut self) {
        match self.held.take() {
            Some(held) => { self.add(held.into()); }
            None => self.held = Some(VecDeque::new()),
        }
    }

    pub fn clear(&mut self) {
        self.first += self.lines.len() as u64;
        self.lines.clear();
        self.shown.clear();
        if let Some(h) = &mut self.held { h.clear(); }
        (self.crash, self.crashing, self.open) = (None, None, None);
        self.version += 1;
    }
}

/// Whether `s` has `needle`, which is in lower case, in any case.
fn holds(s: &str, needle: &str) -> bool {
    if !needle.is_ascii() { return s.to_lowercase().contains(needle); }
    let first = needle.as_bytes()[0];
    s.as_bytes().windows(needle.len()).any(|w| w[0].to_ascii_lowercase() == first && w.eq_ignore_ascii_case(needle.as_bytes()))
}

#[derive(Default)]
pub struct Live {
    pub log: Log,
    watch: Option<Watch>,
    retry: f64,
    /// Up to when each simulator's log was cleared: apksim would tell it all again.
    cleared: HashMap<u16, u64>,
    /// The log of a simulator that has ended, kept until it is closed: the last lines are the crash.
    pub past: Option<Log>,
}

impl Live {
    pub fn on_show(&self) -> &Log { self.past.as_ref().unwrap_or(&self.log) }
    pub fn on_show_mut(&mut self) -> &mut Log { self.past.as_mut().unwrap_or(&mut self.log) }
    pub fn reading(&self) -> bool { self.watch.is_some() }
}

/// Opens or closes the stream, as `wanted` says.
pub fn sync(s: &mut State, wanted: bool) {
    if !wanted { s.debug.log.watch = None; return; }
    let Some((port, apk)) = s.current().map(|i| (i.port, i.apk.clone())) else { return };
    let now = s.now;
    let live = &mut s.debug.log;
    if live.watch.is_some() || live.log.ended || now < live.retry { return; }
    if live.log.port != port { live.log = Log { port, apk, ..Log::default() }; }
    let after = live.log.newest.max(live.cleared.get(&port).copied().unwrap_or(0));
    let tail = Arc::new(Tail::default());
    live.watch = Some(Watch(tail.clone()));
    let (backend, inbox, waker) = (s.backend.clone(), s.inbox.clone(), s.waker.clone());
    let spawned = std::thread::Builder::new().name("logwatch".into()).spawn(move || {
        // One message at a time: a window too busy to take the last one finds the new lines with it.
        let tell = |add: &dyn Fn(&mut Pending)| {
            {
                let mut p = tail.pending.lock().unwrap();
                add(&mut p);
                if std::mem::replace(&mut p.told, true) { return; }
            }
            let tail = tail.clone();
            inbox.lock().unwrap().push(Msg::Then(Box::new(move |s| arrived(s, &tail))));
            if let Some(w) = &waker { w() }
        };
        let end = read(&*backend, port, &tail, after, &|lines| {
            let lines = std::cell::RefCell::new(lines);
            tell(&|p| {
                p.lines.extend(lines.borrow_mut().drain(..));
                let extra = p.lines.len().saturating_sub(KEEP);
                p.lines.drain(..extra);
            });
        });
        tail.wire.lock().unwrap().sock = None;
        if !tail.stopped() { tell(&|p| p.end = Some(end.clone())); }
    });
    if let Err(e) = spawned { s.debug.log.watch = None; s.debug.log.log.error = Some(e.to_string()); }
}

fn arrived(s: &mut State, tail: &Arc<Tail>) -> bool {
    let p = std::mem::take(&mut *tail.pending.lock().unwrap());
    let now = s.now;
    let live = &mut s.debug.log;
    if !live.watch.as_ref().is_some_and(|w| Arc::ptr_eq(&w.0, tail)) { return false; }
    let mut changed = live.log.add(p.lines.into()) | live.log.error.take().is_some();
    if let Some(end) = p.end {
        changed = true;
        live.watch = None;
        // Tried again soon. If the process is gone, `switched` or the next look at the instances says so.
        live.retry = now + RETRY_SECS;
        if let Err(e) = end { live.log.error = Some(e); }
    }
    changed
}

/// Another simulator is selected. The log of one that has ended stays, for the end is what one wants to read.
pub fn switched(s: &mut State) {
    let gone = !s.instances.iter().any(|i| i.port == s.debug.log.log.port);
    let live = &mut s.debug.log;
    if s.selected == Some(live.log.port) { return; }
    // What the reader had not handed over yet.
    if let Some(w) = live.watch.take() {
        let rest = std::mem::take(&mut w.0.pending.lock().unwrap().lines);
        live.log.add(rest.into());
    }
    let mut old = std::mem::take(&mut live.log);
    live.retry = 0.0;
    if gone && old.port != 0 {
        live.cleared.remove(&old.port);
        if old.paused() { old.pause(); }
        if old.len() > 0 { old.ended = true; live.past = Some(old); }
    }
}

fn clear(s: &mut State) {
    let live = &mut s.debug.log;
    if live.past.is_none() { live.cleared.insert(live.log.port, live.log.newest); }
    live.on_show_mut().clear();
}

/// Shows the last crash, whatever the filter hides.
fn show_crash(s: &mut State, tx: &mut Tx) {
    let log = s.debug.log.on_show_mut();
    let Some(n) = log.crash.as_ref().map(|c| c.0) else { return };
    if !log.shown.contains(&n) {
        (log.level, log.filter) = (b'V', TextEdit::default());
        log.refilter();
    }
    log.at_end = false;
    tx.scroll_center_in("log-lines", n.to_string());
}

// ── drawing ────────────────────────────────────────────────────────────────

fn ink(level: u8, t: Theme, dark: bool) -> Color {
    match level { b'E' | b'F' => tok::accent(3, dark), b'W' => tok::accent(2, dark), b'V' | b'D' => t.text_secondary, _ => t.text }
}

fn line_row(s: &State, i: usize, t: Theme, dark: bool) -> El {
    let log = s.debug.log.on_show();
    let Some((n, l)) = log.shown.get(i).and_then(|n| Some((*n, log.line(*n)?))) else { return col() };
    let open = log.open == Some(n);
    let color = ink(l.level, t, dark);
    // A warning's letter says so; whole lines in colour are for errors.
    let words = if l.level == b'W' { t.text } else { color };
    let font = type_::LABEL.mono();
    let tint = if Log::is_crash(l) { tok::accent(3, dark).alpha(0.14) } else { Color::TRANSPARENT };
    let first = l.msg.lines().next().unwrap_or("");
    let head = row().w_full().h(ROW).px(4.0).gap(6.0).center_y()
        .child(text((l.level as char).to_string()).font(font).color(color).w(9.0))
        .child(text(l.tag.clone()).font(font).color(t.text_secondary).max_w(96.0).truncate())
        .child(text(first.trim_start().to_owned()).font(font).color(words).grow(1.0).shrink().min_w(0.0).truncate())
        .on_press(move |s: &mut State| { let log = s.debug.log.on_show_mut(); log.open = (log.open != Some(n)).then_some(n); });
    let mut c = col().key("line").w_full().radius(radius::SM).fill(if open { t.card } else { tint }).child(head);
    if open {
        c = c.child(col().w_full().px(8.0).pb(8.0).gap(4.0)
            .child(text(format!("{} · thread {} · {}", super::clock(l.nanos / 1_000_000, s.debug.zone, true), l.tid, l.tag)).font(type_::LABEL).color(t.text_secondary).w_full().wrap())
            .child(text(l.msg.clone()).font(font).color(words).w_full().wrap().selectable(true)));
    }
    c
}

pub fn view(s: &State, t: Theme, dark: bool) -> El {
    let live = &s.debug.log;
    let log = live.on_show();
    let mut c = col().w_full().h_full().min_h(0.0).gap(8.0);
    if live.past.is_some() {
        c = c.child(row().key("log-past").w_full().gap(8.0).center_y()
            .child(text(format!("{} has ended. This is its log.", log.apk)).font(type_::LABEL).color(t.text_secondary).grow(1.0).shrink().wrap())
            .child(chip(t, dark, "log-close".into(), "Close", false, |s| { s.debug.log.past = None; super::sync(s); })));
    }
    if let Some((_, what)) = &log.crash {
        let red = tok::accent(3, dark);
        c = c.child(row().key("log-crash").role("button").label("Show the crash").focusable(true).w_full().padding(10.0).gap(8.0).center_y().radius(radius::MD).fill(red.alpha(0.16)).hover(t.hover)
            .child(col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                .child(text("The app crashed").font(type_::TITLE).color(red))
                .child(text(what.clone()).font(type_::LABEL).color(t.text).w_full().wrap()))
            .child(text("Show").font(type_::LABEL).color(red))
            .on_press(show_crash));
    }
    let levels = [(b'V', "All"), (b'D', "Debug"), (b'I', "Info"), (b'W', "Warn"), (b'E', "Error")];
    c = c.child(levels.into_iter().fold(row().key("log-levels").w_full().gap(6.0), |r, (l, name)| r.child(chip(t, dark, format!("level-{}", l as char), name, log.level == l,
        move |s| { let log = s.debug.log.on_show_mut(); log.level = l; log.refilter(); }))));
    let search = row().h(28.0).px(10.0).grow(1.0).min_w(0.0).center_y().radius(radius::SM).fill(t.control_off)
        .child(text_input(&log.filter, type_::LABEL).key("log-filter").label("Filter by text or tag").single_line().grow(1.0).color(t.text)
            .placeholder("Text or tag", t.text_secondary)
            .on_edit(|s: &mut State| &mut s.debug.log.on_show_mut().filter)
            .on_input_change(|s: &mut State, _| s.debug.log.on_show_mut().refilter()));
    let mut tools = row().key("log-tools").w_full().gap(6.0).child(search);
    if live.past.is_none() { tools = tools.child(chip(t, dark, "log-pause".into(), if log.paused() { "Go on" } else { "Pause" }, log.paused(), |s| s.debug.log.on_show_mut().pause())); }
    c = c.child(tools.child(chip(t, dark, "log-clear".into(), "Clear", false, clear)));
    if let Some(e) = &log.error {
        c = c.child(text(format!("The log stopped: {e}")).key("log-error").w_full().wrap().font(type_::LABEL).color(tok::accent(3, dark)));
    }
    let why = if log.shown() > 0 { None } else if log.len() > 0 { Some("No line matches the filter.") }
        else if live.reading() { Some("No lines yet. The log starts when it is first opened.") } else { Some("No lines.") };
    if let Some(why) = why { return c.child(text(why).key("log-empty").w_full().wrap().font(type_::BODY).color(t.text_secondary)); }

    let rows = col().key("log-rows").w_full()
        .virtual_rows_key_with(log.shown(), ROW,
            |s: &State, i, emit: &mut dyn FnMut(&str)| {
                let mut b = [0u8; 20];
                emit(digits(s.debug.log.on_show().shown.get(i).copied().unwrap_or(0), &mut b));
            }, move |s: &State, i| line_row(s, i, t, dark))
        .virtual_rows_version((log.port, log.version)).virtual_rows_append_only().virtual_overscan(0.5, 0.25);
    c = c.child(col().key("log-lines").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: true }).child(rows)
        .on_at_bottom(|s: &mut State, at| s.debug.log.on_show_mut().at_end = at));
    let count = if log.shown() == log.len() { format!("{} lines", log.len()) } else { format!("{} of {} lines", log.shown(), log.len()) };
    let mut foot = row().key("log-foot").w_full().h(28.0).gap(8.0).center_y().child(text(count).key("log-count").font(type_::LABEL).color(t.text_secondary).grow(1.0));
    if !log.at_end { foot = foot.child(chip(t, dark, "log-newest".into(), "Newest", false, |_| {}).on_press(|_: &mut State, tx: &mut Tx| tx.scroll_to_bottom("log-lines"))); }
    c.child(foot)
}

/// `n` in decimal, without a string of its own: there is one key for each line.
fn digits(mut n: u64, b: &mut [u8; 20]) -> &str {
    let mut at = b.len();
    loop {
        at -= 1;
        b[at] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 { break; }
    }
    std::str::from_utf8(&b[at..]).unwrap_or("0")
}
