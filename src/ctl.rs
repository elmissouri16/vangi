//! Talks to a running apksim over its `--control` channel: one line out, one line back, on
//! `127.0.0.1:PORT`. Instances are found the way `scripts/ctl.py` finds them: each one writes
//! `control.port` and `launch.info` under `<state>/tmp/<pid>/`.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::{Duration, Instant};

use crate::manage::launch::Failure;
use crate::feed::Feed;
use crate::emulator::apps::{Refusal, Step};
use crate::emulator::camera::Access;
use crate::emulator::map::Found;
use crate::emulator::disk::{Held, What};
use crate::emulator::logcat::App;
use crate::emulator::make::Setup;
use crate::emulator::store::{Ended, Licence, Offer, Shop, Step as Getting, own};
use crate::emulator::virt::Virtual;
use crate::model::{Dev, Instance, Shot};
use crate::skin::SkinInfo;
use crate::token::{self, Token};

/// Why an instance that should be there cannot be talked to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// It takes the connection and says nothing: the app's main thread is stuck, or the process is stopped.
    Silent,
    /// The connection is refused or breaks off.
    Gone,
    /// It wants a control token, and why it did not get the right one.
    Locked(String),
}

/// What the UI needs from apksim. `Live` is the real thing, `crate::emulator::fleet::Fleet` that and Google's
/// emulators; `crate::mock::Mock` stands in for headless checks on a machine with no simulator.
pub trait Backend: Send + Sync {
    fn instances(&self) -> Vec<Instance>;
    /// One control command, answered with the reply line (without its newline).
    fn command(&self, port: u16, cmd: &str) -> Result<String, String>;
    /// Several questions at once, for the price of little more than one. Only for reads that are answered at
    /// once: if the connection breaks they are all asked again, and they are given up on after `READ_LIMIT`.
    fn ask(&self, port: u16, cmds: &[&str]) -> Vec<Result<String, String>> { cmds.iter().map(|c| self.command(port, c)).collect() }
    /// The settings of one that is not an apksim, if this port is one's: they are not read with commands.
    fn look(&self, _port: u16) -> Option<Option<Dev>> { None }
    fn screenshot(&self, inst: &Instance) -> Result<Shot, String>;
    fn launch(&self, apk: &str) -> Result<String, String>;
    /// Shows the instance's frames as it draws them, until the feed is stopped (`Ok`) or fails. Blocks:
    /// runs on a thread of its own. While it works, `screenshot` is not used.
    fn watch(&self, _: &Instance, _: &Feed) -> Result<(), String> { Err("no frame stream".into()) }
    /// A connection of one's own to an instance's control port, ready for a command, for those that turn it
    /// into a stream. A token, if the instance wants one, has been given.
    fn open(&self, _port: u16) -> Result<TcpStream, String> { Err("no live connection".into()) }
    /// Runs the `apksim` program with these arguments and gives what it printed.
    fn apksim(&self, _args: &[&str]) -> Result<String, String> { Err("no apksim program".into()) }
    /// Starts the `apksim` program and hands it over, its output in pipes: for what takes long.
    fn spawn(&self, _args: &[&str]) -> Result<Child, String> { Err("no apksim program".into()) }
    /// Lets go of the simulator that apksim keeps warm for the next launch, some 360 MB for up to an hour. Nobody waits for it.
    fn cool(&self) {}
    /// apksim's state folder.
    fn state(&self) -> Option<PathBuf> { None }
    /// The skins apksim has.
    fn skins(&self) -> Result<Vec<SkinInfo>, String> { Ok(vec![]) }
    /// A skin's picture, full size and upright.
    fn skin_picture(&self, _: &SkinInfo) -> Result<Shot, String> { Err("no skins".into()) }
    /// What was wrong the last time the instance on this port was asked something. `None`: it answered.
    fn trouble(&self, _port: u16) -> Option<Trouble> { None }
    /// Whether another program started this one and keeps control of it.
    fn foreign(&self, _port: u16) -> bool { false }
    /// The `apksim` program, or why there is none. Quick: a few looks at the disk, until it is found.
    fn program(&self) -> Result<PathBuf, String> { Ok("apksim".into()) }
    /// Whether the instance's process still runs.
    fn running(&self, _: &Instance) -> bool { true }
    /// Starts `apksim` with these arguments, the APK last. `failed` hears how, if it ends in
    /// failure, then or later.
    fn start(&self, args: &[String], _failed: Box<dyn FnOnce(Failure) + Send>) -> Result<String, String> { self.launch(args.last().map_or("", String::as_str)) }
    /// The write lease that connections to this port are to use, or none.
    fn hold(&self, _port: u16, _lease: Option<String>) {}
    /// The app in front in an emulator, unless that is Android's own.
    fn front(&self, _port: u16) -> Result<Option<App>, String> { Err("no Android Emulator".into()) }
    /// An emulator's log, as `logcat` writes it: this app's, or all of it, from the line with the time `after` on.
    fn logcat(&self, _port: u16, _of: Option<&App>, _after: u64) -> Result<TcpStream, String> { Err("no Android Emulator".into()) }
    /// Runs a line in an emulator's shell. What it printed.
    fn shell(&self, _port: u16, _line: &str) -> Result<String, String> { Err("no Android Emulator".into()) }
    /// The virtual devices Google's emulator could run here.
    fn virtuals(&self) -> Vec<Virtual> { vec![] }
    /// Google's SDK, which the emulator is part of.
    fn sdk(&self) -> Option<PathBuf> { None }
    /// What apksim says of an APK before it is started, as JSON.
    fn compat(&self, apk: &str) -> Result<String, String> { self.apksim(&["compat", "--json", apk]) }
    /// Whether this app has to get apksim: the release it was made for is not in its folder.
    fn wants(&self) -> bool { false }
    /// Deletes the releases of apksim that this app has got and that are of no use any more.
    fn tidy(&self) {}
    /// The Android versions and virtual devices, with what they take of the disk.
    fn held(&self) -> Held { Held::default() }
    /// Deletes one for good. How many bytes that freed.
    fn delete(&self, _: &What) -> Result<u64, String> { Err("no Android Emulator".into()) }
    /// The Android versions that Google has. Asks the network when it has not for a day.
    fn shop(&self) -> Result<Shop, String> { Err("no Android SDK".into()) }
    /// Notes that the user agreed to a licence.
    fn agree(&self, _: &Licence) -> Result<(), String> { Ok(()) }
    /// Gets a version. Blocks. What had arrived when it was stopped or broke off is kept.
    fn get(&self, _: &Offer, _stop: &AtomicBool, _step: &dyn Fn(Getting)) -> Result<(), Ended> { Err(Some("no Android SDK".into())) }
    /// Throws away what had arrived of a version.
    fn discard(&self, _path: &str) -> Result<(), String> { Ok(()) }
    /// What a device is set to, and whether it has never been started.
    fn setup(&self, _id: &str) -> Option<(Setup, bool)> { None }
    /// Makes a device. Its id.
    fn make(&self, _: &Setup) -> Result<String, String> { Err("no Android Emulator".into()) }
    fn change(&self, _id: &str, _old: &Setup, _new: &Setup) -> Result<(), String> { Err("no Android Emulator".into()) }
    /// Names of places that begin like that, and where those are. Waits for the answer.
    fn guess(&self, _words: &str) -> Result<Vec<(String, String)>, String> { Err("no map".into()) }
    /// Where a place is.
    fn locate(&self, _words: &str) -> Result<Option<Found>, String> { Err("no map".into()) }
    /// Whether a device may use the Mac's camera. With `ask` the user is asked if need be: that waits for the answer.
    fn camera(&self, _ask: bool) -> Access { Access::Yes }
    /// Starts one. `failed` hears why it ended, if that was not asked for, then or later. Says why it has a made-up picture
    /// where the Mac's camera was to be.
    fn start_virtual(&self, _id: &str, _failed: Box<dyn FnOnce(String) + Send>) -> Result<Option<&'static str>, String> { Err("no Android Emulator".into()) }
    /// Opens an APK in the virtual device of this folder, once that is up. Blocks. With a package to `replace`, that
    /// one and its data go first. `stop` ends the wait for the device.
    fn open_app(&self, _dir: &Path, _apk: &Path, _replace: Option<&str>, _stop: &AtomicBool, _step: &dyn Fn(Step)) -> Result<(), Refusal> { Err("no Android Emulator".to_owned().into()) }
}

/// Why there is no program, when that is only a matter of getting it.
pub const MISSING: &str = "apksim is not on this Mac yet.";

/// Whether `$APKSIM_BIN_PATH` says which program to use.
fn told() -> bool { std::env::var_os("APKSIM_BIN_PATH").is_some_and(|p| !p.is_empty()) }

/// The one inside this app, when it was packed with one.
fn bundled() -> Option<PathBuf> { std::env::current_exe().ok().and_then(|e| Some(e.parent()?.parent()?.join("Resources/apksim/apksim"))).filter(|p| runnable(p)) }

/// Where the `apksim` program is: `$APKSIM_BIN_PATH`, for work on this app, else the very release that this app was made for and
/// tried with, which it has got or came with. One that is installed on this Mac may be any other, and is left alone.
fn program() -> Option<PathBuf> {
    if told() { return std::env::var_os("APKSIM_BIN_PATH").map(PathBuf::from).filter(|p| runnable(p)); }
    ours(own::dir(), bundled(), &own::offer().revision)
}

fn ours(dir: Option<PathBuf>, bundled: Option<PathBuf>, revision: &str) -> Option<PathBuf> {
    dir.and_then(|d| own::have(&d, revision)).or(bundled.filter(|p| p.parent().is_some_and(|root| own::whole(root, revision))))
}

/// Whether this app runs from a disk image, or from the odd place where macOS puts one that was never moved from Downloads.
/// Its folder is another one each time then, and apksim's startup cache is only good for one folder. That matters only to one
/// that has apksim inside.
pub fn misplaced() -> bool { bundled().is_some() && std::env::current_exe().is_ok_and(|e| e.starts_with("/Volumes") || e.iter().any(|p| p == "AppTranslocation")) }

/// The licences of all that is in this app. A build that was not packed has none.
pub fn licences() -> Option<PathBuf> { Some(std::env::current_exe().ok()?.parent()?.parent()?.join("Resources/Licences")).filter(|p| p.is_dir()) }

/// Whether running `python3` runs Python. On a Mac without developer tools it opens a window that offers to install them.
fn python() -> bool {
    let elsewhere = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).filter(|d| d.is_absolute()).map(|d| d.join("python3")).find(|p| runnable(p));
    match elsewhere {
        Some(p) if p != Path::new("/usr/bin/python3") => true,
        Some(_) => Command::new("/usr/bin/xcode-select").arg("-p").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success()),
        None => false,
    }
}

/// Keeps the apksim of this app apart from an installed one: its own folder for the apps' data and the startup cache, which two
/// releases would take from each other, and nothing of what `apksim use` and `apksim config` set for the Terminal. Also says which
/// Android SDK is in use here: apksim looks in `~/Library/Android/sdk` alone for the library that Flutter apps draw with.
pub fn apart(c: &mut Command) -> &mut Command {
    let told = std::env::var_os("ANDROID_HOME").or_else(|| std::env::var_os("ANDROID_SDK_ROOT")).is_some();
    apart_in(c, &state_dir(), crate::emulator::virt::sdk().filter(|_| !told))
}

fn apart_in<'a>(c: &'a mut Command, state: &Path, sdk: Option<PathBuf>) -> &'a mut Command {
    if let Some(sdk) = sdk { c.env("ANDROID_HOME", sdk); }
    // Set and empty, the profile is none.
    c.env("APKSIM_HOME", state).env("APKSIM_SKINS_DIR", state.join("skins")).envs([("APKSIM_NO_PIN", "1"), ("APKSIM_NO_DEFAULTS", "1"), ("APKSIM_DEVICE_PROFILE", "")])
}

pub fn runnable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Some refusals come without the `error:` prefix.
fn verdict(reply: String) -> Result<String, String> {
    if ["unknown command: ", "unknown key: ", "usage: ", "no permission request is waiting"].iter().any(|p| reply.starts_with(p)) { return Err(reply); }
    match reply.strip_prefix("error:") { Some(e) => Err(e.trim().to_owned()), None => Ok(reply) }
}

/// How an instance answers a first line that is not `auth TOKEN` when it was given `--control-token-file`.
fn wants_token(reply: &str) -> bool { reply.contains("this control channel wants `auth TOKEN` first") }

type Conn = BufReader<TcpStream>;

/// What is known of the instance on a port.
#[derive(Default)]
struct Line {
    pid: u32,
    apk: String,
    /// Connections kept open for the next command: apksim answers any number on one, and each new one costs
    /// it a thread.
    kept: Vec<Conn>,
    /// The write lease this app holds there. It is a connection's own, so each new one has to name it.
    lease: Option<String>,
    /// How often the lease has changed: a connection made before then is not kept.
    leases: u32,
    token: Option<Token>,
    trouble: Option<Trouble>,
    answered: Option<Instant>,
    /// When it last turned out that there is no token for it.
    locked: Option<Instant>,
}

/// The input worker and a tree read may be talking at once; more than that is not worth keeping.
const KEEP: usize = 2;
/// A command may take a while: a restart, another device.
const COMMAND_LIMIT: Duration = Duration::from_secs(20);
/// Settings are answered in under a millisecond, so this long without one means a stuck instance.
pub const READ_LIMIT: Duration = Duration::from_secs(4);
/// How soon to look for a token again: finding one means listing processes.
const TOKEN_RETRY: Duration = Duration::from_secs(10);
/// The most one answer may hold. The biggest real ones, UI trees, are well under a megabyte.
const MAX_REPLY: usize = 64 << 20;

/// How a conversation failed.
enum Fail {
    TimedOut,
    /// The other end closed the connection; `true` when part of an answer had come.
    Closed(bool),
    Refused(String),
    Locked(String),
}

impl Fail {
    fn trouble(&self) -> Trouble {
        match self {
            Fail::TimedOut => Trouble::Silent,
            Fail::Closed(_) | Fail::Refused(_) => Trouble::Gone,
            Fail::Locked(why) => Trouble::Locked(why.clone()),
        }
    }
    fn say(self, port: u16) -> String {
        match self {
            Fail::TimedOut => "the simulator did not answer".into(),
            Fail::Closed(_) => "the simulator closed the connection before it answered".into(),
            Fail::Refused(e) => format!("port {port}: {e}"),
            Fail::Locked(why) => why,
        }
    }
}

impl From<std::io::Error> for Fail {
    fn from(e: std::io::Error) -> Fail {
        match e.kind() {
            ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::ConnectionAborted => Fail::Closed(false),
            ErrorKind::WouldBlock | ErrorKind::TimedOut => Fail::TimedOut,
            _ => Fail::Refused(e.to_string()),
        }
    }
}

/// An instance while it may only be between two processes, and the first one it had, which gives its place in the list.
struct Seen { inst: Instance, first: u32, gone: Option<Instant> }

/// `adb install`, `flutter run` and `am force-stop` end the app's process, and another goes on with its port. Until
/// then its folder stays, as it does after a crash; one that quits takes it away. It was up to 0.8 s, on a busy Mac.
const RETURNS: Duration = Duration::from_secs(4);

pub struct Live {
    state: PathBuf,
    lines: Mutex<HashMap<u16, Line>>,
    /// The APK's name last seen on each port: see `named`.
    names: Mutex<HashMap<u16, String>>,
    /// The instances of the last look, by port.
    seen: Mutex<HashMap<u16, Seen>>,
    /// Held while looking for a token, so that several reads at once do it once.
    learning: Mutex<()>,
    program: Mutex<Option<PathBuf>>,
}

impl Live {
    pub fn new() -> Self { Self::at(state_dir()) }
    pub fn at(state: PathBuf) -> Self { Live { state, lines: Mutex::default(), names: Mutex::default(), seen: Mutex::default(), learning: Mutex::default(), program: Mutex::default() } }

    /// What to call the APK at `path`. After `adb install` the instance runs a copy of the new build,
    /// `cache/updates/<id>/base.apk`, on the port it had: it keeps the name it had too.
    fn named(&self, port: u16, path: &str) -> String {
        let mut names = self.names.lock().unwrap();
        // The port may be there before the rest.
        if path.is_empty() { return names.get(&port).cloned().unwrap_or_else(|| "?".into()); }
        if path.contains("/cache/updates/") { return names.get(&port).cloned().unwrap_or_else(|| "installed over adb".into()); }
        let name = path.rsplit('/').next().filter(|a| !a.is_empty()).unwrap_or("?").to_owned();
        names.insert(port, name.clone());
        name
    }

    fn line<T>(&self, port: u16, f: impl FnOnce(&mut Line) -> T) -> T { f(self.lines.lock().unwrap().entry(port).or_default()) }

    fn dial(port: u16) -> Result<Conn, Fail> {
        let addr = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let s = TcpStream::connect_timeout(&addr, Duration::from_secs(2))?;
        s.set_write_timeout(Some(READ_LIMIT)).ok();
        s.set_nodelay(true).ok();
        Ok(BufReader::new(s))
    }

    /// A new connection that has given its token, if one is known.
    fn connect(&self, port: u16) -> Result<Conn, Fail> {
        let mut s = Self::dial(port)?;
        let Some(token) = self.line(port, |l| l.token.clone()) else { return self.lend(port, s) };
        token.present(s.get_mut())?;
        if read_reply(&mut s, Instant::now() + READ_LIMIT)?.starts_with("ok") { return self.lend(port, s); }
        self.line(port, |l| l.token = None);
        Err(Fail::Closed(false))
    }

    /// Puts a new connection under the write lease, if this app holds one. One that has run out is forgotten.
    fn lend(&self, port: u16, mut s: Conn) -> Result<Conn, Fail> {
        let Some(lease) = self.line(port, |l| l.lease.clone()) else { return Ok(s) };
        if Self::exchange(&mut s, &[&format!("claim use {lease}")], READ_LIMIT)?[0] != "ok" {
            self.line(port, |l| if l.lease.as_ref() == Some(&lease) { l.lease = None; });
        }
        Ok(s)
    }

    /// Finds the token of an instance that asked for one, and proves it. Never says what it is.
    fn learn(&self, port: u16) -> Result<(), Fail> {
        let _one = self.learning.lock().unwrap_or_else(|e| e.into_inner());
        let (pid, apk, known, told) = self.line(port, |l| (l.pid, l.apk.clone(), l.token.is_some(), l.locked));
        if known { return Ok(()); }
        if let (Some(at), Some(Trouble::Locked(why))) = (told, self.trouble(port)) {
            if at.elapsed() < TOKEN_RETRY { return Err(Fail::Locked(why)); }
        }
        // Only one instance may claim an APK for its launcher's token to be taken as its own (see `token`).
        let alone = !apk.is_empty() && self.lines.lock().unwrap().values().filter(|l| l.apk == apk).count() == 1;
        let mut why = format!("It wants a control token. Start this app with {} set to its token file.", token::VAR);
        for file in token::files(pid, alone.then_some(apk.as_str())) {
            let token = match Token::read(&file) {
                Ok(t) => t,
                Err(e) => { why = format!("It wants a control token, and {} cannot be used: {e}", file.display()); continue; }
            };
            let mut s = Self::dial(port)?;
            token.present(s.get_mut())?;
            if read_reply(&mut s, Instant::now() + READ_LIMIT)?.starts_with("ok") {
                self.line(port, |l| { l.token = Some(token); l.locked = None; if l.kept.len() < KEEP { l.kept.push(s); } });
                return Ok(());
            }
            why = format!("It refused the control token in {}", file.display());
        }
        self.line(port, |l| { l.locked = Some(Instant::now()); l.trouble = Some(Trouble::Locked(why.clone())); });
        Err(Fail::Locked(why))
    }

    /// Sends the lines together and reads one back for each.
    fn exchange(s: &mut Conn, cmds: &[&str], limit: Duration) -> Result<Vec<String>, Fail> {
        let end = Instant::now() + limit;
        let lines: String = cmds.iter().flat_map(|c| [c, "\n"]).collect();
        s.get_mut().write_all(lines.as_bytes())?;
        let mut replies = Vec::with_capacity(cmds.len());
        for _ in cmds {
            let r = read_reply(s, end)?;
            // It has hung up after this line.
            if wants_token(&r) { return Err(Fail::Locked(r)); }
            replies.push(r);
        }
        Ok(replies)
    }

    /// The same over a kept connection, or a new one when none is kept or it had been closed since.
    fn converse(&self, port: u16, cmds: &[&str], limit: Duration) -> Result<Vec<String>, Fail> {
        if let Some(why) = self.still_locked(port) { return Err(Fail::Locked(why)); }
        let (kept, leases) = self.line(port, |l| (l.kept.pop(), l.leases));
        if let Some(mut s) = kept {
            match Self::exchange(&mut s, cmds, limit) {
                Ok(r) => { self.keep(port, s, leases); return Ok(r); }
                // Closed while it was idle: on to a new one. (Or it died of this command, and there is none to be had.)
                Err(Fail::Closed(false) | Fail::Locked(_)) => {}
                Err(e) => return Err(e),
            }
        }
        let mut s = self.connect(port)?;
        let r = match Self::exchange(&mut s, cmds, limit) {
            Err(Fail::Locked(_)) => {
                self.learn(port)?;
                s = self.connect(port)?;
                Self::exchange(&mut s, cmds, limit)?
            }
            r => r?,
        };
        self.keep(port, s, leases);
        Ok(r)
    }

    fn keep(&self, port: u16, s: Conn, leases: u32) { self.line(port, |l| if l.kept.len() < KEEP && l.leases == leases { l.kept.push(s) }) }

    fn still_locked(&self, port: u16) -> Option<String> {
        self.line(port, |l| match (&l.trouble, l.locked) {
            (Some(Trouble::Locked(why)), Some(at)) if at.elapsed() < TOKEN_RETRY => Some(why.clone()),
            _ => None,
        })
    }

    fn talk(&self, port: u16, cmds: &[&str], limit: Duration) -> Result<Vec<String>, String> {
        let asked = Instant::now();
        self.settle(port, asked, self.converse(port, cmds, limit))
    }

    /// Notes how a conversation begun at `asked` went.
    fn settle(&self, port: u16, asked: Instant, r: Result<Vec<String>, Fail>) -> Result<Vec<String>, String> {
        self.line(port, |l| match &r {
            Ok(_) => (l.answered, l.trouble) = (Some(Instant::now()), None),
            // It may have answered someone else since: one slow command is no trouble then.
            Err(e) if l.answered.is_none_or(|at| at < asked) => {
                l.trouble = Some(e.trouble());
                l.kept.clear();
            }
            Err(_) => {}
        });
        r.map_err(|e| e.say(port))
    }
}

/// One line, by `end`: however slowly it trickles in, it takes no longer than that.
fn read_reply(s: &mut Conn, end: Instant) -> Result<String, Fail> {
    let mut line: Vec<u8> = vec![];
    loop {
        if s.buffer().is_empty() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() { return Err(Fail::TimedOut); }
            s.get_ref().set_read_timeout(Some(left)).ok();
        }
        let buf = match s.fill_buf() {
            Ok(b) => b,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(e) => return Err(if line.is_empty() { e.into() } else { match Fail::from(e) { Fail::Closed(_) => Fail::Closed(true), f => f } }),
        };
        if buf.is_empty() { return Err(Fail::Closed(!line.is_empty())); }
        let (n, whole) = match buf.iter().position(|b| *b == b'\n') { Some(i) => (i + 1, true), None => (buf.len(), false) };
        line.extend_from_slice(&buf[..n]);
        s.consume(n);
        if whole {
            line.truncate(line.trim_ascii_end().len());
            return Ok(String::from_utf8(line).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()));
        }
        if line.len() > MAX_REPLY { return Err(Fail::Refused("the answer is too long".into())); }
    }
}

impl Default for Live { fn default() -> Self { Self::new() } }

/// Where the apksim of this app keeps what it writes: `$APKSIM_HOME`, else a folder of this app.
fn state_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("APKSIM_HOME").filter(|h| !h.is_empty()) { return home.into(); }
    crate::manage::recent::folder().unwrap_or_default().join("data")
}

impl Backend for Live {
    fn instances(&self) -> Vec<Instance> {
        let Ok(dir) = std::fs::read_dir(self.state.join("tmp")) else { return vec![] };
        let mut found: Vec<Instance> = dir.flatten().filter_map(|e| {
            let pid: u32 = e.file_name().to_str()?.parse().ok()?;
            let port: u16 = std::fs::read_to_string(e.path().join("control.port")).ok()?.trim().parse().ok()?;
            if !crate::ffi::alive(pid) { return None; }
            let info = std::fs::read_to_string(e.path().join("launch.info")).unwrap_or_default();
            let get = |k: &str| info.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('=')).unwrap_or("").to_owned();
            let path = get("apk");
            let apk = self.named(port, &path);
            let device = Some(get("device")).filter(|d| !d.is_empty()).unwrap_or_else(|| "phone".into());
            let mut lines = self.lines.lock().unwrap();
            let line = lines.entry(port).or_default();
            // Another instance on the same port: nothing known of the last one holds.
            if line.pid != pid { *line = Line { pid, ..Line::default() }; }
            line.apk = path;
            drop(lines);
            Some(Instance { pid, port, apk, device, owner: get("owner"), dir: e.path(), emulated: false })
        }).collect();
        let mut seen = self.seen.lock().unwrap();
        for i in &found {
            let s = seen.entry(i.port).or_insert_with(|| Seen { inst: i.clone(), first: i.pid, gone: None });
            (s.inst, s.gone) = (i.clone(), None);
        }
        seen.retain(|port, s| found.iter().any(|i| i.port == *port) || {
            let left = std::fs::read_to_string(s.inst.dir.join("control.port")).is_ok_and(|p| p.trim() == port.to_string());
            let returns = left && !crate::ffi::alive(s.inst.pid) && s.gone.get_or_insert_with(Instant::now).elapsed() < RETURNS;
            if returns { found.push(s.inst.clone()); }
            returns
        });
        found.sort_by_key(|i| seen[&i.port].first);
        drop(seen);
        self.lines.lock().unwrap().retain(|port, _| found.iter().any(|i| i.port == *port));
        found
    }

    fn command(&self, port: u16, cmd: &str) -> Result<String, String> {
        verdict(self.talk(port, &[cmd], COMMAND_LIMIT)?.pop().unwrap_or_default())
    }

    fn ask(&self, port: u16, cmds: &[&str]) -> Vec<Result<String, String>> {
        let asked = Instant::now();
        let mut r = self.converse(port, cmds, READ_LIMIT);
        // Broken off among several: one at a time, until one of them breaks off by itself.
        if matches!(r, Err(Fail::Closed(_))) && cmds.len() > 1 {
            r = cmds.iter().map(|c| self.converse(port, &[c], READ_LIMIT.saturating_sub(asked.elapsed()))).try_fold(vec![], |mut all, one| { all.extend(one?); Ok(all) });
        }
        match self.settle(port, asked, r) {
            Ok(replies) => replies.into_iter().map(verdict).collect(),
            Err(e) => vec![Err(e); cmds.len()],
        }
    }

    fn screenshot(&self, inst: &Instance) -> Result<Shot, String> {
        // `shot FILE` takes one whitespace-free token, and apksim's state folder on macOS is
        // `~/Library/Application Support/...`, so the temp folder is used instead (apksim writes anywhere).
        // Its own name each time: a picture being saved must not be the next poll's half-written file.
        static N: AtomicU32 = AtomicU32::new(0);
        let path = std::env::temp_dir().join(format!("vangi-{}-{}.png", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        if path.to_string_lossy().contains(char::is_whitespace) { return Err(format!("temp folder has a space: {}", path.display())); }
        let png = self.command(inst.port, &format!("shot {}", path.display())).and_then(|_| std::fs::read(&path).map_err(|e| e.to_string()));
        std::fs::remove_file(&path).ok();
        decode_png(&png?)
    }

    fn watch(&self, inst: &Instance, feed: &Feed) -> Result<(), String> {
        let attach = || {
            let token = self.line(inst.port, |l| l.token.clone());
            crate::ffi::watch(inst.port, token.as_ref().and_then(Token::to_c).as_deref(), feed)
        };
        match attach() {
            Err(e) if wants_token(&e) => { self.learn(inst.port).map_err(|e| e.say(inst.port))?; attach() }
            r => r,
        }
    }

    fn open(&self, port: u16) -> Result<TcpStream, String> {
        // One that wants a token says so to the first line, which must not be the caller's: ask something first.
        if self.line(port, |l| l.answered.is_none() && l.token.is_none()) { self.talk(port, &["info"], READ_LIMIT)?; }
        let s = self.connect(port).map_err(|e| e.say(port))?.into_inner();
        s.set_read_timeout(Some(COMMAND_LIMIT)).ok();
        Ok(s)
    }

    fn apksim(&self, args: &[&str]) -> Result<String, String> { Ok(String::from_utf8_lossy(&output(&self.program()?, args)?).into_owned()) }

    fn spawn(&self, args: &[&str]) -> Result<Child, String> {
        let program = self.program()?;
        apart(&mut Command::new(&program)).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
            .spawn().map_err(|e| format!("could not run {}: {e}", program.display()))
    }

    fn cool(&self) {
        // It takes some seconds, in which this app may end: no pipe may break under it.
        let Ok(program) = self.program() else { return };
        apart(&mut Command::new(program)).arg("--stop-standbys").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().ok();
    }

    fn trouble(&self, port: u16) -> Option<Trouble> {
        let lines = self.lines.lock().unwrap();
        // Without its process it is on its way out, or between two of them (`RETURNS`).
        lines.get(&port).filter(|l| l.pid == 0 || crate::ffi::alive(l.pid))?.trouble.clone()
    }

    fn program(&self) -> Result<PathBuf, String> {
        let mut known = self.program.lock().unwrap();
        if !known.as_deref().is_some_and(runnable) { *known = program(); }
        known.clone().ok_or_else(|| match std::env::var_os("APKSIM_BIN_PATH") {
            Some(p) if !p.is_empty() => format!("APKSIM_BIN_PATH is not a program: {}", p.to_string_lossy()),
            _ => MISSING.into(),
        })
    }

    fn compat(&self, apk: &str) -> Result<String, String> { if python() { self.apksim(&["compat", "--json", apk]) } else { Err("there is no Python on this Mac".into()) } }

    fn wants(&self) -> bool { !told() && self.program().is_err() }
    fn tidy(&self) { if let (false, Some(dir), Ok(program)) = (told(), own::dir(), self.program()) { own::tidy(&dir, &program); } }

    fn running(&self, inst: &Instance) -> bool { crate::ffi::alive(inst.pid) }

    fn state(&self) -> Option<PathBuf> { Some(self.state.clone()) }

    fn skins(&self) -> Result<Vec<SkinInfo>, String> { crate::skin::parse_list(&self.apksim(&["skin", "list", "--json"])?) }

    /// The built-in skins are inside apksim's own archive, so the way to a picture is `skin export`.
    fn skin_picture(&self, skin: &SkinInfo) -> Result<Shot, String> {
        if !skin.name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') { return Err(format!("odd skin name: {}", skin.name)); }
        // Its own name each time: two that are turned differently may be asked for at once.
        static N: AtomicU32 = AtomicU32::new(0);
        let zip = std::env::temp_dir().join(format!("vangi-{}-{}-{}.zip", std::process::id(), skin.name, N.fetch_add(1, Ordering::Relaxed)));
        let path = zip.to_string_lossy();
        let png = output(&self.program()?, &["skin", "export", &skin.name, "--out", &path])
            .and_then(|_| output(Path::new("/usr/bin/unzip"), &["-p", &path, &format!("*{}", skin.file)]));
        std::fs::remove_file(&zip).ok();
        decode_png(&png?)
    }

    fn launch(&self, apk: &str) -> Result<String, String> {
        if !std::path::Path::new(apk).is_file() { return Err(format!("no such file: {apk}")); }
        // Flags go before the APK: `apksim APK --control auto` starts the app with no control port.
        let program = self.program()?;
        let child = apart(&mut Command::new(&program)).args(["--control", "auto"]).arg(apk)
            .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null())
            .spawn().map_err(|e| format!("could not run {}: {e}", program.display()))?;
        reap(child);
        Ok(format!("launching {apk}"))
    }

    fn start(&self, args: &[String], failed: Box<dyn FnOnce(Failure) + Send>) -> Result<String, String> {
        let apk = args.last().map_or("", String::as_str);
        if !Path::new(apk).is_file() { return Err(format!("no such file: {apk}")); }
        crate::manage::launch::start(&self.program()?, args, failed)?;
        Ok("Launching…".into())
    }

    fn hold(&self, port: u16, lease: Option<String>) {
        self.line(port, |l| { l.kept.clear(); l.leases += 1; l.lease = lease; });
    }
}

/// Waits for a child to end. Until someone does it stays a zombie, which looks like a running instance.
fn reap(mut child: Child) { std::thread::Builder::new().name("reap".into()).stack_size(64 << 10).spawn(move || child.wait()).ok(); }

/// What a program printed, or why it failed.
fn output(program: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let out = apart(&mut Command::new(program)).args(args).stdin(Stdio::null()).output().map_err(|e| format!("could not run {}: {e}", program.display()))?;
    if out.status.success() { return Ok(out.stdout); }
    let name = program.file_name().unwrap_or_default().to_string_lossy();
    Err(format!("{name} {}: {}", args[0], String::from_utf8_lossy(&out.stderr).trim()))
}

pub fn decode_png(bytes: &[u8]) -> Result<Shot, String> {
    let mut dec = png::Decoder::new(bytes);
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().map_err(|e| e.to_string())?;
    let mut buf = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let px = &buf[..info.buffer_size()];
    let rgba = match info.color_type {
        png::ColorType::Rgba => px.to_vec(),
        png::ColorType::Rgb => px.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        png::ColorType::Grayscale => px.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => px.chunks_exact(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        png::ColorType::Indexed => return Err("indexed png".into()),
    };
    Ok(Shot::new(info.width, info.height, rgba))
}

#[cfg(test)]
pub(crate) mod tests;
