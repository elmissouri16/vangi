//! adb: whether a simulator can be reached with it, under what name, and adding it to `adb devices`.
//!
//! apksim is its own adb device when it was launched with `--adb`, and writes the port to `adb.port`. It cannot be
//! turned on later. The adb server is spoken to directly, on its own port: that starts no process, and an `adb` program
//! of another version, which would restart the server under everyone using it, is never run while there is one.
//! Only a simulator's own address is ever named to it, so a phone on the same Mac is not touched.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rune::tok::space;
use rune::{El, Tx, col, el};

use super::launch;
use crate::ctl::Backend;
use crate::model::{Instance, State, Tab};
use crate::ui::{NOTE, Ui};

/// How a simulator is launched.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Mode {
    /// It listens, and is in `adb devices` once someone connects.
    #[default]
    Ready,
    /// It puts itself in `adb devices` as `emulator-N`.
    Emulator,
    Off,
}

impl Mode {
    pub fn flag(self) -> Option<&'static str> { match self { Mode::Ready => Some("auto"), Mode::Emulator => Some("emulator"), Mode::Off => None } }
    /// What stands for it in the menu.
    pub fn named(id: &str) -> Mode { match id { "emulator" => Mode::Emulator, "off" => Mode::Off, _ => Mode::Ready } }
}

pub const MODES: [(&str, &str); 3] = [("auto", "Ready"), ("emulator", "Emulator"), ("off", "Off")];

/// A simulator that was taken out of the list may only be restarting its app: `adb install` does that.
const GONE: Duration = Duration::from_secs(10);

/// What is known of the selected simulator.
#[derive(Clone, Debug, PartialEq)]
pub struct Look { pub port: u16, pub pid: u32, pub serial: Option<String>, pub listed: Listed }

#[derive(Clone, Debug, PartialEq)]
pub enum Listed {
    No,
    /// `device` when it works; `offline` and others.
    As(String),
    /// No adb server runs, so nothing is listed anywhere.
    NoServer,
    Unknown(String),
}

/// A simulator this window connected: where its adb is, and since when it is missing.
struct Ours { serial: String, missing: Option<Instant> }

pub struct Adb {
    pub look: Option<Look>,
    pub error: Option<String>,
    pub busy: bool,
    reading: bool,
    /// The simulator whose Relaunch was clicked, until it is confirmed.
    pub sure: Option<u32>,
    copied: bool,
    /// By control port.
    ours: HashMap<u16, Ours>,
    /// The adb server's port.
    pub server: u16,
}

impl Default for Adb {
    fn default() -> Self {
        Adb { look: None, error: None, busy: false, reading: false, sure: None, copied: false, ours: HashMap::new(), server: server() }
    }
}

// ── the adb server ─────────────────────────────────────────────────────────

/// The name a simulator goes by. In the range the adb server searches for emulators, that is what it calls it.
pub fn serial(port: u16) -> String {
    if (5555..=5585).contains(&port) && port % 2 == 1 { format!("emulator-{}", port - 1) } else { format!("localhost:{port}") }
}

fn itself(serial: &str) -> bool { serial.starts_with("emulator-") }

/// One question to the server. `Ok(None)`: there is no server.
fn ask(server: u16, what: &str, limit: Duration) -> Result<Option<String>, String> {
    let at = SocketAddr::from((Ipv4Addr::LOCALHOST, server));
    let mut s = match TcpStream::connect_timeout(&at, Duration::from_secs(1)) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::ConnectionRefused => return Ok(None),
        Err(e) => return Err(format!("adb server: {e}")),
    };
    let told = |e: std::io::Error| if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) { "the adb server did not answer".into() } else { format!("adb server: {e}") };
    s.set_read_timeout(Some(limit)).ok();
    s.write_all(format!("{:04x}{what}", what.len()).as_bytes()).map_err(told)?;
    let mut ok = [0; 4];
    s.read_exact(&mut ok).map_err(told)?;
    let mut len = [0; 4];
    s.read_exact(&mut len).map_err(told)?;
    let len = std::str::from_utf8(&len).ok().and_then(|l| usize::from_str_radix(l, 16).ok()).ok_or("the adb server gave an odd answer")?;
    let mut said = vec![0; len]; // at most 64 KB, from four digits
    s.read_exact(&mut said).map_err(told)?;
    let said = String::from_utf8_lossy(&said).trim().to_owned();
    match &ok { b"OKAY" => Ok(Some(said)), b"FAIL" => Err(said), _ => Err("the adb server gave an odd answer".into()) }
}

/// A service of the emulator with this console port, ready to be spoken to: `shell:LINE`, for one.
pub fn transport(server: u16, console: u16, what: &str, limit: Duration) -> Result<TcpStream, String> {
    let told = |e: std::io::Error| format!("adb server: {e}");
    let mut s = TcpStream::connect_timeout(&SocketAddr::from((Ipv4Addr::LOCALHOST, server)), Duration::from_secs(1)).map_err(told)?;
    s.set_read_timeout(Some(limit)).ok();
    for what in [&format!("host:transport:emulator-{console}"), what] {
        s.write_all(format!("{:04x}{what}", what.len()).as_bytes()).map_err(told)?;
        let mut ok = [0; 4];
        s.read_exact(&mut ok).map_err(told)?;
        if &ok != b"OKAY" { return Err(format!("adb refused {what}")); }
    }
    Ok(s)
}

/// Runs a line in the shell of the emulator with this console port, and waits until it has ended.
pub fn shell(server: u16, console: u16, line: &str) -> Result<String, String> {
    let mut said = vec![];
    transport(server, console, &format!("shell:{line}"), Duration::from_secs(20))?.read_to_end(&mut said).map_err(|e| format!("adb server: {e}"))?;
    Ok(String::from_utf8_lossy(&said).into_owned())
}

/// Waits until the server can reach the emulator with this console port, and starts a server if there is none.
pub fn reach(server: u16, console: u16) -> Result<(), String> {
    if ask(server, "host:version", Duration::from_secs(2))?.is_none() { serve(server)?; }
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        match shell(server, console, "echo up") {
            Ok(s) if s.trim() == "up" => return Ok(()),
            r if Instant::now() > end => return Err(r.err().unwrap_or_else(|| "adb cannot reach this device".into())),
            _ => std::thread::sleep(Duration::from_millis(300)),
        }
    }
}

/// The adb server's port.
pub fn server() -> u16 { std::env::var("ANDROID_ADB_SERVER_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(5037) }

fn listed(server: u16, serial: &str) -> Listed {
    match ask(server, "host:devices", Duration::from_secs(2)) {
        Ok(None) => Listed::NoServer,
        Ok(Some(all)) => all.lines().find_map(|l| l.split_once('\t').filter(|(s, _)| *s == serial)).map_or(Listed::No, |(_, how)| Listed::As(how.to_owned())),
        Err(e) => Listed::Unknown(e),
    }
}

/// An `adb` program, to start a server with when there is none.
fn program(var: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let sdk = ["ANDROID_HOME", "ANDROID_SDK_ROOT"].iter().filter_map(|k| var(k)).map(|d| PathBuf::from(d).join("platform-tools"));
    let path = var("PATH").unwrap_or_default();
    let home = var("HOME").map(|h| PathBuf::from(h).join("Library/Android/sdk/platform-tools"));
    std::env::split_paths(&path).filter(|d| d.is_absolute()).chain(sdk).chain(["/opt/homebrew/bin".into(), "/usr/local/bin".into()]).chain(home)
        .map(|d| d.join("adb")).find(|p| p.is_file())
}

/// Whether there is one on this Mac.
pub fn here() -> bool { program(|k| std::env::var_os(k)).is_some() }

/// Where that could be mended, a button stands under it.
const NONE: &str = "Google’s adb is not on this Mac yet.";

/// Starts a server where there is none.
fn serve(server: u16) -> Result<(), String> {
    let adb = program(|k| std::env::var_os(k)).ok_or(NONE)?;
    // Its server lives on, so it gets none of our pipes.
    Command::new(&adb).args(["-P", &server.to_string(), "start-server"]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
        .status().map(drop).map_err(|e| format!("could not run {}: {e}", adb.display()))
}

fn connect(server: u16, serial: &str) -> Result<(), String> {
    let cmd = format!("host:connect:{serial}");
    let limit = Duration::from_secs(12);
    let said = match ask(server, &cmd, limit)? {
        Some(said) => said,
        None => {
            serve(server)?;
            ask(server, &cmd, limit)?.ok_or("the adb server did not start")?
        }
    };
    // A failure is an answer like any other.
    if said.starts_with("connected to") || said.starts_with("already connected to") { Ok(()) } else { Err(said) }
}

fn disconnect(server: u16, serial: &str) -> Result<(), String> { ask(server, &format!("host:disconnect:{serial}"), Duration::from_secs(3)).map(|_| ()) }

/// The port in an instance's folder; none when it was launched without adb.
fn port_in(dir: &Path) -> Option<u16> { std::fs::read_to_string(dir.join("adb.port")).ok()?.trim().parse().ok() }

// ── keeping it up to date ──────────────────────────────────────────────────

/// Reads the selected simulator's address and whether it is listed, off the thread.
pub fn read(s: &mut State) {
    let Some(i) = s.current().cloned().filter(|_| s.on_show(Tab::App) && !s.manage.adb.reading) else { return };
    s.manage.adb.reading = true;
    let server = s.manage.adb.server;
    s.background(move |_| {
        let serial = port_in(&i.dir).map(serial);
        let listed = serial.as_ref().map_or(Listed::No, |s| listed(server, s));
        Look { port: i.port, pid: i.pid, serial, listed }
    }, |s, look| {
        s.manage.adb.reading = false;
        if !s.current().is_some_and(|i| (i.port, i.pid) == (look.port, look.pid)) { read(s); return false; }
        let news = s.manage.adb.look.as_ref() != Some(&look);
        s.manage.adb.look = Some(look);
        news
    });
}

/// About once a second while the window can be seen.
pub fn tick(s: &mut State) {
    read(s);
    let State { instances, manage, .. } = s;
    let now = Instant::now();
    let mut gone = vec![];
    manage.adb.ours.retain(|port, o| {
        if instances.iter().any(|i| i.port == *port) { o.missing = None; return true; }
        if now - *o.missing.get_or_insert(now) < GONE { return true; }
        gone.push(o.serial.clone());
        false
    });
    // The server would list it as offline until it is told.
    let server = manage.adb.server;
    if !gone.is_empty() { s.background(move |_| for g in gone { disconnect(server, &g).ok(); }, |_, ()| false); }
}

/// The window is closing. What still runs stays connected: a terminal may be using it.
pub fn closing(s: &mut State) {
    let live: Vec<u16> = s.instances.iter().map(|i| i.port).collect();
    for (port, o) in std::mem::take(&mut s.manage.adb.ours) { if !live.contains(&port) { disconnect(s.manage.adb.server, &o.serial).ok(); } }
}

pub fn switched(s: &mut State) {
    let a = &mut s.manage.adb;
    (a.look, a.error, a.sure, a.copied) = (None, None, None, false);
    read(s);
}

fn set(s: &mut State, on: bool) {
    let Some(Look { port, serial: Some(serial), .. }) = s.manage.adb.look.clone().filter(|_| !s.manage.adb.busy) else { return };
    let server = s.manage.adb.server;
    (s.manage.adb.busy, s.manage.adb.error) = (true, None);
    let name = serial.clone();
    s.background(move |_| if on { connect(server, &name) } else { disconnect(server, &name) }, move |s, r| {
        s.manage.adb.busy = false;
        match (on, r.is_ok()) {
            (true, true) => { s.manage.adb.ours.insert(port, Ours { serial, missing: None }); }
            (false, true) => { s.manage.adb.ours.remove(&port); }
            _ => {}
        }
        if s.selected == Some(port) { s.manage.adb.error = r.err(); }
        read(s);
        true
    });
}

// ── starting again with it ─────────────────────────────────────────────────

/// Quits a simulator and waits until its process, and with it its hold on the app's data, is gone.
pub fn end(b: &dyn Backend, i: &Instance) -> Result<(), String> {
    if !b.instances().iter().any(|n| (n.pid, n.port) == (i.pid, i.port)) { return Err("it has quit already".into()); }
    if let Err(e) = b.command(i.port, "quit") { if super::refused(&e) { return Err("another program controls it".into()); } }
    let until = Instant::now() + super::PATIENCE;
    while b.running(i) || b.instances().iter().any(|n| n.pid == i.pid) {
        if Instant::now() > until { return Err("it has not quit, so it was not started again".into()); }
        std::thread::sleep(Duration::from_millis(50));
    }
    Ok(())
}

/// Starts the selected simulator again, now with adb, as the device and in the look it has now.
fn relaunch(s: &mut State) {
    let Some(i) = s.current().cloned().filter(|i| s.manage.adb.sure.take() == Some(i.pid)) else { return };
    let info = std::fs::read_to_string(i.dir.join("launch.info")).unwrap_or_default();
    let apk = PathBuf::from(info.lines().find_map(|l| l.strip_prefix("apk=")).unwrap_or(""));
    // Looked at before anything is quit.
    if !apk.exists() { s.manage.adb.error = Some(format!("The APK is no longer there: {}", apk.display())); return; }
    let mut args = vec!["--adb".to_owned(), "auto".to_owned()];
    let d = &s.dev;
    if let Some(v) = &d.device { args.extend(["--device".into(), v.clone()]); }
    if let Some(dark) = d.dark { args.extend(["--appearance".into(), if dark { "dark" } else { "light" }.into()]); }
    if let Some(l) = d.locale.as_deref().and_then(|l| launch::locale(l).ok()) { args.extend(["--locale".into(), l]); }
    super::rescue::run(s, apk, args, Some(i));
}

/// The data slot a new launch would open once this simulator is gone, if that is not the one it has now.
fn other_slot(s: &State) -> Option<&str> {
    let Some(Ok(st)) = &s.manage.stored else { return None };
    let free = st.slots.iter().find(|x| x.user.is_none() || x.user == Some(st.pid))?;
    (free.user.is_none() && st.slots.iter().any(|x| x.user == Some(st.pid))).then_some(free.name.as_str())
}

// ── drawing ────────────────────────────────────────────────────────────────

/// The adb part of the App tab.
pub fn view(s: &State, ui: Ui) -> El {
    let a = &s.manage.adb;
    let mut foot = vec![];
    let rows = match &a.look {
        None => vec![ui.note("adb-reading", "Reading…").px(space::S2).py(space::S2)],
        Some(Look { serial: None, pid, .. }) if a.sure == Some(*pid) => {
            let mut says = col().w_full().gap(space::S1).child(ui.note("adb-sure", "This quits the app and starts it again. What it has stored stays; what is on its screen does not.").color(ui.t.text));
            if let Some(slot) = other_slot(s) { says = says.child(ui.error("adb-slot", format!("It will open other data than now: {slot}, which is free and comes first."))); }
            vec![ui.confirm(says, ui.button("adb-cancel", "Cancel", |s| s.manage.adb.sure = None), ui.go("adb-relaunch-sure", "Quit and Relaunch", relaunch))]
        }
        Some(Look { serial: None, pid, .. }) => {
            let pid = *pid;
            vec![ui.row("Off", Some(ui.note("adb-off", "Needs a relaunch")), ui.button("adb-relaunch", "Relaunch with adb…", move |s| s.manage.adb.sure = Some(pid)))]
        }
        Some(Look { serial: Some(serial), listed, .. }) => {
            let copy = serial.clone();
            let on = matches!(listed, Listed::As(_));
            let words = match listed {
                Listed::As(how) if how == "device" => "Connected".to_owned(),
                Listed::As(how) => format!("Listed as {how}"),
                Listed::No if itself(serial) => "Not listed yet".into(),
                Listed::No | Listed::NoServer => "Not connected".into(),
                Listed::Unknown(e) => e.clone(),
            };
            let does = if itself(serial) { el() } else {
                ui.button("adb-connect", if a.busy { "Wait…" } else if on { "Disconnect" } else { "Connect" }, move |s| set(s, !on))
            };
            foot.push(ui.note("adb-use", format!("adb -s {serial} logcat")).font(NOTE.mono()).selectable(true));
            vec![
                ui.row(&words, None, does).key("adb-state"),
                ui.row("Address", Some(ui.note("adb-serial", serial.clone()).font(NOTE.mono()).selectable(true)), ui.button("adb-copy", if a.copied { "Copied" } else { "Copy" }, |_| {})
                    .on_press(move |s: &mut State, tx: &mut Tx| { tx.copy(copy.clone()); s.manage.adb.copied = true; })),
            ]
        }
    };
    if let Some(e) = &a.error {
        foot.push(ui.error("adb-error", e.clone()));
        if e == NONE { foot.push(rune::row().child(ui.button("adb-get", "Get It…", |_| {}).on_press(|s: &mut State, tx: &mut Tx| { s.manage.adb.error = None; crate::emulator::getting::ask_for(s, tx, crate::emulator::store::ADB); }))); }
    }
    ui.section("adb", rows, ui.foot(foot))
}

#[cfg(test)]
mod tests;
