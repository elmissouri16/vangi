//! Running an app's instrumented tests: `apksim --headless --instrument TEST.apk APP.apk`, a process of its own
//! with data of its own, so the running simulator is not touched. It prints what `am instrument -r` does.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::mpsc::{RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune::tok::{self, Theme, radius, type_};
use rune::{Color, El, FileDialogOptions, ScrollSpec, Tx, col, el, row, text};

use crate::model::{Msg, State};
use crate::view::{chip, group, heading};

const BATCH: Duration = Duration::from_millis(200);
/// Results kept, and the most of one failure's stack.
const KEEP: usize = 5000;
const MAX_STACK: usize = 8000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How { Passed, Failed, Skipped }

#[derive(Clone, Debug, PartialEq)]
pub struct Outcome { pub class: String, pub test: String, pub how: How, pub stack: String }

/// Reads the report line by line. A value may go on over several lines.
#[derive(Default)]
pub struct Parser { class: String, test: String, stack: String, total: usize, current: usize, key: Key }

#[derive(Default, PartialEq)]
enum Key { #[default] Other, Stack }

#[derive(Debug, PartialEq)]
pub enum Report { Started { name: String, current: usize, total: usize }, Done(Outcome), Problem(String), End }

impl Parser {
    pub fn line(&mut self, line: &str) -> Option<Report> {
        if let Some(v) = line.strip_prefix("INSTRUMENTATION_STATUS: ") {
            let (key, value) = v.split_once('=')?;
            self.key = Key::Other;
            match key {
                "class" => self.class = value.to_owned(),
                "test" => self.test = value.to_owned(),
                "numtests" => self.total = value.parse().unwrap_or(0),
                "current" => self.current = value.parse().unwrap_or(0),
                "stack" => { self.key = Key::Stack; self.stack = value.to_owned(); }
                _ => {}
            }
            return None;
        }
        if let Some(code) = line.strip_prefix("INSTRUMENTATION_STATUS_CODE: ") {
            self.key = Key::Other;
            let stack = std::mem::take(&mut self.stack);
            // `null`: the class failed before any test of its own.
            let test = if self.test == "null" { "(the whole class)" } else { &self.test }.to_owned();
            let how = match code.trim() {
                "1" => return Some(Report::Started { name: format!("{}.{test}", short(&self.class)), current: self.current, total: self.total }),
                "0" => How::Passed,
                "-1" | "-2" => How::Failed,
                "-3" | "-4" => How::Skipped,
                _ => return None, // a status of the test's own
            };
            return Some(Report::Done(Outcome { class: self.class.clone(), test, how, stack }));
        }
        if let Some(v) = line.strip_prefix("INSTRUMENTATION_RESULT: ") {
            self.key = Key::Other;
            // `shortMsg=Process crashed.`, then `longMsg=...`.
            return v.strip_prefix("shortMsg=").or(v.strip_prefix("longMsg=")).map(|m| Report::Problem(m.to_owned()));
        }
        if line.starts_with("INSTRUMENTATION_CODE: ") { return Some(Report::End); }
        if let Some(m) = line.strip_prefix("INSTRUMENTATION_FAILED: ") { return Some(Report::Problem(m.to_owned())); }
        if self.key == Key::Stack && self.stack.len() < MAX_STACK { self.stack.push('\n'); self.stack.push_str(line); }
        None
    }
}

fn short(class: &str) -> &str { class.rsplit('.').next().unwrap_or(class) }

/// Why a run ended without a report, from what apksim said meanwhile.
pub fn reason(said: &VecDeque<String>) -> Option<String> {
    let ours = || said.iter().rev().filter_map(|l| l.strip_prefix("[apksim] ")).filter(|l| !l.starts_with("known gaps") && !l.starts_with("saved "));
    let failed = ours().find_map(|l| l.split_once(": the launch failed: ").map(|x| x.1));
    // `java.lang.IllegalArgumentException: /path/x.apk has no <instrumentation>`: the words after the class.
    let plain = |l: &str| match l.split_once(": ") { Some((c, rest)) if c.ends_with("Exception") || c.ends_with("Error") => rest.to_owned(), _ => l.to_owned() };
    failed.map(plain).or_else(|| ours().find(|l| !l.ends_with(" ms")).map(plain)).or_else(|| said.back().cloned())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Phase { Running, Finished, Stopped, Broken(String) }

/// The process of a run, and whether it is to end, which may be said before it has begun.
#[derive(Default)]
struct Proc { stop: bool, child: Option<Child> }

pub struct Run {
    pub app: String,
    pub tests: String,
    pub phase: Phase,
    pub now: String,
    pub current: usize,
    pub total: usize,
    pub passed: usize,
    pub skipped: usize,
    pub failed: usize,
    /// Failures first, then the rest, each in the order they came.
    pub failures: Vec<Outcome>,
    pub others: Vec<Outcome>,
    proc: Arc<Mutex<Proc>>,
}

impl Run {
    fn stop(&self) {
        // Held while signalling, so the process cannot be waited for, and its number used again, in between.
        let mut p = self.proc.lock().unwrap();
        p.stop = true;
        if let Some(c) = &mut p.child {
            if matches!(c.try_wait(), Ok(None)) {
                let asked = std::process::Command::new("/bin/kill").arg(c.id().to_string()).status();
                if !asked.is_ok_and(|s| s.success()) { c.kill().ok(); }
            }
        }
    }

    fn take(&mut self, r: Report) {
        match r {
            Report::Started { name, current, total } => (self.now, self.current, self.total) = (name, current, total),
            Report::Done(o) => {
                match o.how { How::Passed => self.passed += 1, How::Skipped => self.skipped += 1, How::Failed => self.failed += 1 }
                let list = if o.how == How::Failed { &mut self.failures } else { &mut self.others };
                if list.len() < KEEP { list.push(o); }
            }
            Report::Problem(p) => self.phase = Phase::Broken(p),
            Report::End => {}
        }
    }
}

// A closed window must not leave tests running.
impl Drop for Run { fn drop(&mut self) { self.stop(); } }

#[derive(Default)]
pub struct Runs {
    pub apk: Option<PathBuf>,
    pub run: Option<Run>,
    pub error: Option<String>,
    /// The failure whose stack is shown.
    pub open: Option<usize>,
}

impl Runs {
    pub fn finished(&self) -> bool { self.run.as_ref().is_some_and(|r| r.phase != Phase::Running) }
}

pub fn choose(s: &mut State, tx: &mut Tx) {
    let options = FileDialogOptions {
        title: "Choose a test APK".into(),
        directory: s.debug.runs.apk.as_ref().or(s.apk.as_ref()).and_then(|p| p.parent()).map(Into::into),
        filters: vec![("Android test app".into(), vec!["apk".into()])],
        confirm_label: Some("Choose".into()),
        ..Default::default()
    };
    tx.open_file(options, |s: &mut State, picked, _: &mut Tx| match picked {
        Ok(Some(path)) => { s.debug.runs.apk = Some(path); s.debug.runs.error = None; }
        Ok(None) => {} // cancelled
        Err(e) => s.debug.runs.error = Some(e.to_string()),
    });
}

/// Where the selected app's APK is: its simulator notes that at launch.
fn app_apk(dir: &Path) -> Result<String, String> {
    let info = std::fs::read_to_string(dir.join("launch.info")).map_err(|_| "the simulator did not say where its APK is")?;
    let apk = info.lines().find_map(|l| l.strip_prefix("apk=")).unwrap_or("");
    if Path::new(apk).exists() { Ok(apk.to_owned()) } else { Err(format!("the app's APK is no longer there: {apk}")) }
}

pub fn start(s: &mut State) {
    let (Some(tests), Some(inst)) = (s.debug.runs.apk.clone(), s.current().cloned()) else { return };
    if s.debug.runs.run.as_ref().is_some_and(|r| r.phase == Phase::Running) { return; }
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let proc = Arc::new(Mutex::new(Proc::default()));
    s.debug.runs.error = None;
    s.debug.runs.open = None;
    s.debug.runs.run = Some(Run { app: inst.apk.clone(), tests: name(&tests), phase: Phase::Running, now: String::new(), current: 0, total: 0, passed: 0, skipped: 0,
        failed: 0, failures: vec![], others: vec![], proc: proc.clone() });
    let (backend, inbox, waker) = (s.backend.clone(), s.inbox.clone(), s.waker.clone());
    std::thread::spawn(move || {
        let tell = |reports: Vec<Report>, end: Option<Result<(), String>>| {
            let proc = proc.clone();
            inbox.lock().unwrap().push(Msg::Then(Box::new(move |s| {
                let Some(run) = s.debug.runs.run.as_mut().filter(|r| Arc::ptr_eq(&r.proc, &proc)) else { return false };
                for r in reports { run.take(r); }
                match end {
                    _ if run.phase != Phase::Running => {}
                    Some(Ok(())) => run.phase = Phase::Finished,
                    Some(Err(e)) => run.phase = Phase::Broken(e),
                    None => {}
                }
                true
            })));
            if let Some(w) = &waker { w() }
        };
        let begun = app_apk(&inst.dir).and_then(|app| {
            let mut c = backend.spawn(&["--headless", "--instrument", &tests.to_string_lossy(), &app])?;
            let pipes = c.stdout.take().zip(c.stderr.take()).ok_or("no output to read")?;
            let mut p = proc.lock().unwrap();
            if p.stop { c.kill().ok(); }
            p.child = Some(c);
            Ok(pipes)
        });
        let (out, err) = match begun { Ok(p) => p, Err(e) => return tell(vec![], Some(Err(e))) };
        let said = std::thread::spawn(move || last_lines(err));
        let (tx, rx) = sync_channel::<Report>(256);
        let reader = std::thread::spawn(move || {
            let mut parser = Parser::default();
            let mut raw = Vec::new();
            let mut out = BufReader::new(out);
            while out.read_until(b'\n', &mut raw).is_ok_and(|n| n > 0) {
                if let Some(r) = parser.line(String::from_utf8_lossy(&raw).trim_end_matches(['\n', '\r'])) { if tx.send(r).is_err() { return; } }
                raw.clear();
            }
        });
        // Whether the report came to its end: a process that dies leaves it open.
        let mut whole = false;
        while let Ok(first) = rx.recv() {
            let mut batch = vec![first];
            let until = Instant::now() + BATCH;
            while let Some(left) = until.checked_duration_since(Instant::now()) {
                match rx.recv_timeout(left) { Ok(r) => batch.push(r), Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => break }
            }
            whole |= batch.contains(&Report::End);
            tell(batch, None);
        }
        reader.join().ok();
        let said = said.join().unwrap_or_default();
        // Its output is closed, so it is ending. Polled, so that a stop can still get at it.
        let status = loop {
            match proc.lock().unwrap().child.as_mut().map(Child::try_wait) {
                Some(Ok(None)) => {}
                Some(Ok(Some(s))) => break s.to_string(),
                _ => break "no status".into(),
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        tell(vec![], Some(if whole { Ok(()) } else { Err(reason(&said).unwrap_or(format!("apksim ended early ({status})"))) }));
    });
}

/// The last lines of a stream, read to its end.
fn last_lines(from: impl Read) -> VecDeque<String> {
    let mut kept = VecDeque::new();
    let mut raw = Vec::new();
    let mut from = BufReader::new(from);
    while from.read_until(b'\n', &mut raw).is_ok_and(|n| n > 0) {
        let line = String::from_utf8_lossy(&raw).trim_end().to_owned();
        if !line.is_empty() { kept.push_back(line); }
        if kept.len() > 40 { kept.pop_front(); }
        raw.clear();
    }
    kept
}

pub fn stop(s: &mut State) {
    if let Some(r) = s.debug.runs.run.as_mut().filter(|r| r.phase == Phase::Running) {
        r.phase = Phase::Stopped;
        r.stop();
    }
}

fn outcome(o: &Outcome, i: Option<usize>, open: bool, t: Theme, dark: bool) -> El {
    let name = format!("{}.{}", short(&o.class), o.test);
    let Some(i) = i else {
        let mark = if o.how == How::Passed { "✓" } else { "–" };
        return row().w_full().h(24.0).px(8.0).gap(8.0).center_y()
            .child(text(mark).font(type_::LABEL).color(if o.how == How::Passed { tok::accent(4, dark) } else { t.text_secondary }).w(12.0))
            .child(text(name).font(type_::LABEL).color(t.text_secondary).shrink().truncate_middle());
    };
    let red = tok::accent(3, dark);
    let mut c = col().w_full().padding(10.0).gap(4.0).radius(radius::MD).fill(red.alpha(0.12))
        .child(text(name).font(type_::LABEL).color(red).w_full().wrap())
        .child(text(o.stack.lines().next().unwrap_or("Failed").to_owned()).font(type_::LABEL).color(t.text).w_full().wrap());
    if open { c = c.child(text(o.stack.lines().skip(1).collect::<Vec<_>>().join("\n").replace('\t', "  ")).key(format!("stack-{i}")).font(type_::LABEL.mono()).color(t.text_secondary).w_full().wrap().selectable(true)); }
    else { c = c.child(text("Show the stack").font(type_::LABEL).color(t.text_secondary)); }
    c.on_press(move |s: &mut State| s.debug.runs.open = (s.debug.runs.open != Some(i)).then_some(i))
}

pub fn view(s: &State, t: Theme, dark: bool) -> El {
    let r = &s.debug.runs;
    let accent = tok::accent(0, dark);
    let red = tok::accent(3, dark);
    let note = |key: &'static str, words: String, ink: Color| text(words).key(key).w_full().wrap().font(type_::LABEL).color(ink);
    let running = r.run.as_ref().is_some_and(|r| r.phase == Phase::Running);
    let chosen = r.apk.as_ref().map(|p| p.file_name().unwrap_or_default().to_string_lossy().into_owned());
    let picker = row().key("test-apk").role("button").label(chosen.clone().unwrap_or_else(|| "Choose a test APK".into())).focusable(true)
        .w_full().h(34.0).px(10.0).gap(8.0).center_y().radius(radius::SM).fill(t.control_track).hover(t.hover).press(t.press)
        .child(text(chosen.clone().unwrap_or_else(|| "Choose a test APK…".into())).font(type_::BODY)
            .color(if chosen.is_some() { t.text } else { t.text_secondary }).grow(1.0).shrink().truncate_middle())
        .child(text("Browse").font(type_::LABEL).color(accent))
        .on_press(choose);
    let mut head = col().w_full().gap(8.0).child(picker);
    if running { head = head.child(row().child(chip(t, dark, "tests-stop".into(), "Stop", false, stop))); }
    else if let Some(app) = s.current().filter(|_| r.apk.is_some()) { head = head.child(row().child(chip(t, dark, "tests-run".into(), &format!("Run on {}", app.apk), false, start))); }
    if let Some(e) = &r.error { head = head.child(note("tests-error", e.clone(), red)); }
    let mut c = col().w_full().h_full().min_h(0.0).gap(14.0).child(group(t, "Instrumented tests", head));
    let Some(run) = &r.run else {
        return c.child(note("tests-hint", "The app\u{2019}s androidTest APK. It runs beside the simulator, with data of its own, and changes nothing in it.".into(), t.text_secondary));
    };

    let done = run.passed + run.failed + run.skipped;
    let (title, ink) = match &run.phase {
        Phase::Running if run.total == 0 => ("Starting…".to_owned(), t.text),
        Phase::Running => (format!("Running {} of {}", run.current, run.total), t.text),
        Phase::Stopped => ("Stopped".to_owned(), t.text),
        Phase::Broken(_) => ("The run broke off".to_owned(), red),
        Phase::Finished if done == 0 => ("No tests ran".to_owned(), red),
        Phase::Finished if run.failed > 0 => (format!("{} failed", run.failed), red),
        Phase::Finished => ("All passed".to_owned(), tok::accent(4, dark)),
    };
    let mut sum = col().key("tests-sum").w_full().padding(12.0).gap(6.0).radius(radius::MD).fill(t.card)
        .child(text(title).key("tests-title").font(type_::TITLE).color(ink));
    match &run.phase {
        Phase::Running if !run.now.is_empty() => sum = sum.child(text(run.now.clone()).font(type_::LABEL).color(t.text_secondary).w_full().truncate_middle()),
        Phase::Broken(why) => sum = sum.child(note("tests-broken", why.clone(), t.text)),
        _ => {}
    }
    if run.total > 0 {
        let part = done as f32 / run.total.max(done) as f32;
        sum = sum.child(el().w_full().h(4.0).radius(2.0).fill(t.control_track).child(el().h(4.0).w(324.0 * part).radius(2.0).fill(if run.failed > 0 { red } else { tok::accent(4, dark) })));
    }
    let mut counts = format!("{} passed · {} failed", run.passed, run.failed);
    if run.skipped > 0 { counts += &format!(" · {} skipped", run.skipped); }
    c = c.child(sum.child(text(counts).key("tests-counts").font(type_::LABEL).color(t.text_secondary))
        .child(text(format!("{} on {}", run.tests, run.app)).font(type_::LABEL).color(t.text_secondary).w_full().truncate_middle()));
    if done == 0 { return c; }
    let (bad, open) = (run.failures.len(), r.open);
    let rows = col().key("test-rows").w_full().gap(4.0).virtual_rows(bad + run.others.len(), 24.0,
        |_: &State, i| format!("test-{i}").into(),
        move |s: &State, i| {
            let Some(run) = &s.debug.runs.run else { return el() };
            match run.failures.get(i) {
                Some(o) => outcome(o, Some(i), open == Some(i), t, dark),
                None => run.others.get(i - run.failures.len()).map_or_else(el, |o| outcome(o, None, false, t, dark)),
            }
        });
    c.child(heading(t, "Results")).child(col().key("tests").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows))
}
