//! Things to keep and send on: a replay from apksim's flight recorder, a movie, a picture.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use rune::tok::{self, Theme, radius, type_};
use rune::{El, ScrollSpec, Tx, col, row, text};

use crate::ctl::Backend;
use crate::model::{LogLine, State};
use crate::view::{chip, group};

/// What `rec` says of the flight recorder.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rec {
    /// What it keeps, as `input logcat net`; empty when it is off.
    pub channels: String,
    pub window: u32,
    /// What it holds now, in its own words.
    pub kept: String,
    /// The last file it saved, and how that went: `writing`, `37 KB in 241 ms` or `failed: ...`.
    pub last: Option<(PathBuf, String)>,
}

#[derive(Default)]
pub struct Record {
    /// `None`: not read yet.
    pub rec: Option<Rec>,
    /// Why what was asked for here last did not work.
    pub error: Option<String>,
    /// Why the recorder's state could not be read. Gone with the next read that works.
    pub unread: Option<String>,
    /// The movie each simulator is making, as far as this window knows: apksim does not tell.
    pub movies: HashMap<u16, Option<PathBuf>>,
    /// What was saved here, the newest first.
    pub saved: Vec<(&'static str, PathBuf)>,
    pub busy: Option<&'static str>,
    reading: bool,
}

/// `rec: input net; window 120 s; checkpoints every 30 s | input 4 events, ... | checkpoints: #1 2s ago (first) | last save: FILE: 36 KB in 241 ms`.
pub fn parse(raw: &str) -> Option<Rec> {
    let rest = raw.strip_prefix("rec: ")?;
    let (head, last) = match rest.split_once(" | last save: ") { Some((h, l)) => (h, Some(l)), None => (rest, None) };
    let mut parts = head.split(" | ");
    let mut state = parts.next()?.split("; ");
    let channels = state.next().filter(|c| *c != "off").unwrap_or("").to_owned();
    let window = state.find_map(|p| p.strip_prefix("window ")?.trim_end_matches(" s").parse().ok()).unwrap_or(0);
    let last = last.and_then(|l| {
        let at = l.find(".apkrec: ")? + ".apkrec".len();
        Some((l[..at].into(), l[at + 2..].to_owned()))
    });
    Some(Rec { channels, window, kept: parts.next().unwrap_or("").to_owned(), last })
}

fn status(b: &dyn Backend, port: u16) -> Result<Rec, String> { b.command(port, "rec").and_then(|r| parse(&r).ok_or(r)) }

/// Reads the recorder's state, which changes nothing.
pub fn read(s: &mut State) {
    let Some(port) = s.selected.filter(|_| !s.debug.record.reading) else { return };
    s.debug.record.reading = true;
    s.background(move |b| status(b, port), move |s, r| {
        if s.selected != Some(port) { return false; }
        s.debug.record.reading = false;
        s.debug.record.set(r)
    });
}

impl Record {
    pub fn set(&mut self, r: Result<Rec, String>) -> bool {
        match r {
            Ok(r) => { let news = self.unread.take().is_some() | (self.rec.as_ref() != Some(&r)); self.rec = Some(r); news }
            Err(e) => { let news = self.unread.as_ref() != Some(&e); self.unread = Some(e); news }
        }
    }
    fn keep(&mut self, what: &'static str, file: PathBuf) {
        self.saved.retain(|s| s.1 != file);
        self.saved.insert(0, (what, file));
        self.saved.truncate(8);
    }
}

pub fn switched(s: &mut State) {
    let live: Vec<u16> = s.instances.iter().map(|i| i.port).collect();
    let r = &mut s.debug.record;
    (r.rec, r.error, r.unread, r.reading) = (None, None, None, false);
    r.movies.retain(|p, _| live.contains(p));
}

/// Does `work` off the thread, one at a time, then `done`. A failure is said in the tab and in the log.
fn run<T: Send + 'static>(s: &mut State, doing: &'static str, cmd: &str, work: impl FnOnce(&dyn Backend, u16) -> Result<T, String> + Send + 'static,
    done: impl FnOnce(&mut State, u16, T) + Send + 'static) {
    let Some(port) = s.selected.filter(|_| s.debug.record.busy.is_none()) else { return };
    (s.debug.record.busy, s.debug.record.error) = (Some(doing), None);
    let cmd = cmd.to_owned();
    s.background(move |b| work(b, port), move |s, r| {
        s.debug.record.busy = None;
        s.log.push(LogLine { cmd, reply: r.as_ref().map(|_| "ok".to_owned()).map_err(Clone::clone) });
        match r { Ok(v) => done(s, port, v), Err(e) => s.debug.record.error = Some(e) }
        true
    });
}

fn switch(s: &mut State, on: bool) {
    let cmd = if on { "rec on" } else { "rec off" };
    run(s, if on { "Starting…" } else { "Stopping…" }, cmd, move |b, port| { b.command(port, cmd)?; status(b, port) },
        |s, port, r| if s.selected == Some(port) { s.debug.record.set(Ok(r)); });
}

/// Saves a replay and waits for the file: `rec save` answers before it is written.
fn save(s: &mut State) {
    run(s, "Saving…", "rec save", |b, port| {
        let r = b.command(port, "rec save")?;
        let file = r.strip_prefix("saving ").and_then(|f| Some(PathBuf::from(&f[..f.find(".apkrec")? + ".apkrec".len()]))).ok_or(r)?;
        for wait in [50, 150, 300, 500].into_iter().chain(std::iter::repeat_n(1000, 60)) {
            std::thread::sleep(Duration::from_millis(wait));
            let now = status(b, port)?;
            match now.last.as_ref().filter(|l| l.0 == file).map(|l| l.1.as_str()) {
                Some("writing") => {}
                Some(how) => return match how.strip_prefix("failed: ") { Some(e) => Err(e.to_owned()), None => Ok((file, now)) },
                // Another save has been made since: whether this one worked, only the file can say.
                None => return if file.metadata().is_ok_and(|m| m.len() > 0) { Ok((file, now)) } else { Err(format!("nothing was written to {}", file.display())) },
            }
        }
        Err(format!("still writing {} after a minute", file.display()))
    }, |s, port, (file, now)| {
        s.debug.record.keep("Replay", file);
        if s.selected == Some(port) { s.debug.record.set(Ok(now)); }
    });
}

fn movie(s: &mut State) {
    let Some(port) = s.selected else { return };
    // Never a bare `record`: that is a toggle.
    let making = s.debug.record.movies.contains_key(&port);
    if making {
        run(s, "Stopping…", "record stop", |b, port| b.command(port, "record stop"), |s, port, r| {
            let known = s.debug.record.movies.remove(&port).flatten();
            // `saved FILE (1.014 s)`, or `not recording`: turning the device, for one, ends a movie.
            let file = r.strip_prefix("saved ").and_then(|f| f.rfind(" (").map(|at| PathBuf::from(&f[..at])));
            match file.or(known) {
                Some(f) => s.debug.record.keep("Movie", f),
                None => s.debug.record.error = Some(r),
            }
        });
    } else {
        run(s, "Starting…", "record start", |b, port| {
            let r = b.command(port, "record start")?;
            match r.strip_prefix("recording to ") {
                Some(f) => Ok(Some(PathBuf::from(f))),
                None if r == "already recording" => Ok(None), // by someone else, to a file we are told of at the end
                None => Err(r),
            }
        }, |s, port, file| { s.debug.record.movies.insert(port, file); });
    }
}

/// A picture of the screen, in its skin if it has one, beside apksim's own files.
fn picture(s: &mut State) {
    let Some(name) = s.current().map(|i| i.apk.clone()) else { return };
    let skin = s.dev.skin.is_some();
    let cmd = if skin { "shot --skin" } else { "shot" };
    run(s, "Taking a picture…", cmd, move |b, port| {
        let folder = b.state().ok_or("no folder to save in")?.join("screenshots");
        // `shot` takes a name without spaces, and apksim's folder has one: to the temporary folder first.
        let part = std::env::temp_dir().join(format!("apksim-ui-{}-{port}-keep.png", std::process::id()));
        if part.to_string_lossy().contains(char::is_whitespace) { return Err(format!("temp folder has a space: {}", part.display())); }
        let saved = b.command(port, &format!("{cmd} {}", part.display()))
            .and_then(|r| std::fs::read(&part).map_err(|e| format!("{r}: {e}")))
            .and_then(|png| put(&folder, &format!("{}-{}", name.trim_end_matches(".apk"), stamp()), "png", &png));
        std::fs::remove_file(&part).ok();
        saved
    }, |s, _, file| s.debug.record.keep("Picture", file));
}

/// The Mac's own date and time, for a file's name.
fn stamp() -> String {
    std::process::Command::new("/bin/date").arg("+%Y-%m-%d-%H%M%S").output().ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).filter(|t| !t.is_empty()).unwrap_or_else(|| "picture".into())
}

/// Writes a new file: `NAME.EXT`, or `NAME-2.EXT` and so on when there is one already.
pub fn put(folder: &Path, name: &str, ext: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let told = |e: std::io::Error| format!("{}: {e}", folder.display());
    std::fs::create_dir_all(folder).map_err(told)?;
    for n in 1..1000 {
        let path = folder.join(if n == 1 { format!("{name}.{ext}") } else { format!("{name}-{n}.{ext}") });
        match std::fs::File::create_new(&path) {
            Ok(mut f) => { f.write_all(bytes).map_err(told)?; return Ok(path); }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(told(e)),
        }
    }
    Err(format!("{}: too many files named {name}", folder.display()))
}

pub fn view(s: &State, t: Theme, dark: bool) -> El {
    let r = &s.debug.record;
    let hint = |key: &'static str, words: &str| text(words.to_owned()).key(key).w_full().wrap().font(type_::LABEL).color(t.text_secondary);
    let mut c = col().w_full().gap(18.0);

    let on = r.rec.as_ref().is_some_and(|r| !r.channels.is_empty());
    let mut replay = col().w_full().gap(8.0);
    replay = replay.child(match &r.rec {
        None => hint("rec-state", "Reading…"),
        Some(k) if on => text(format!("On: the last {} seconds are kept", k.window)).key("rec-state").w_full().wrap().font(type_::TITLE).color(tok::accent(3, dark)),
        Some(_) => text("Off").key("rec-state").font(type_::TITLE).color(t.text),
    });
    if let Some(k) = r.rec.as_ref().filter(|k| on || k.kept.contains("events") && !k.kept.starts_with("input 0 events, screen 0")) {
        replay = replay.child(hint("rec-kept", &format!("Kept: {}", k.kept)));
    }
    replay = replay.child(row().gap(6.0)
            .child(chip(t, dark, "rec-switch".into(), if on { "Stop" } else { "Start" }, on, move |s| switch(s, !on)))
            .child(chip(t, dark, "rec-save".into(), "Save replay", false, save)))
        .child(hint("rec-hint", "Touches, log, network, database and screen. Play one back with: apksim replay FILE. While it is on, the app is paused and resumed now and then, and a crash saves a replay by itself."));
    c = c.child(group(t, "Flight recorder", replay));

    let making = s.selected.is_some_and(|p| r.movies.contains_key(&p));
    let avi = s.selected.and_then(|p| r.movies.get(&p)?.as_ref()?.extension()).is_some_and(|e| e == "avi");
    c = c.child(group(t, "Movie", col().w_full().gap(8.0)
        .child(row().child(chip(t, dark, "movie".into(), if making { "Stop recording" } else { "Record the screen" }, making, movie)))
        .children(avi.then(|| hint("movie-hint", "This simulator writes AVI, about 2 MB a second.")))));
    c = c.child(group(t, "Picture", row().child(chip(t, dark, "picture".into(), if s.dev.skin.is_some() { "Take a picture in the skin" } else { "Take a picture" }, false, picture))));

    if let Some(b) = r.busy { c = c.child(hint("record-busy", b)); }
    if let Some(e) = r.error.as_ref().or(r.unread.as_ref()) { c = c.child(text(e.clone()).key("record-error").w_full().wrap().font(type_::LABEL).color(tok::accent(3, dark))); }
    if !r.saved.is_empty() {
        let mut list = col().w_full().gap(6.0);
        for (i, (what, file)) in r.saved.iter().enumerate() {
            let path = file.clone();
            list = list.child(row().key(format!("saved-{i}")).w_full().padding(10.0).gap(8.0).center_y().radius(radius::MD).fill(t.card)
                .child(col().grow(1.0).shrink().min_w(0.0).gap(2.0)
                    .child(text(*what).font(type_::LABEL).color(t.text))
                    .child(text(file.file_name().unwrap_or_default().to_string_lossy().into_owned()).font(type_::LABEL).color(t.text_secondary).w_full().truncate_middle()))
                .child(chip(t, dark, format!("reveal-{i}"), "Show in Finder", false, |_| {})
                    .on_press(move |s: &mut State, tx: &mut Tx| if let Err(e) = tx.reveal_path(&path) { s.debug.record.error = Some(e.to_string()); })));
        }
        c = c.child(group(t, "Saved", list));
    }
    c.h_full().min_h(0.0).scroll(ScrollSpec { stick_bottom: false })
}

/// What the buttons do, in the order one would press them.
pub fn scene(s: &mut State) {
    switch(s, true);
    save(s);
    movie(s);
    movie(s);
}
