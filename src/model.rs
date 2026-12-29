//! State, and everything that changes it. The view reads this and never talks to apksim itself.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rune::{FileDialogOptions, Key, KeyEvent, NativeSurface, Pixels, TextEdit, Tx, Waker};
use serde_json::Value;

use crate::beside::{Kept, Phone};
use crate::ctl::{Backend, Trouble};
use crate::emulator::device::Battery;
use crate::feed::{Feed, Link};
use crate::queue::{Job, Kind, Queue};
use crate::skin::{self, Skin, SkinInfo};

#[derive(Clone, Debug, PartialEq)]
pub struct Instance {
    pub pid: u32,
    pub port: u16,
    pub apk: String,
    pub device: String,
    pub owner: String,
    /// The instance's own state folder (`<state>/tmp/<pid>`), where its screenshots land.
    pub dir: PathBuf,
    /// Google's emulator, known by its console port. `apk` is then the device's name and `dir` its folder.
    pub emulated: bool,
}

pub struct Shot { pub w: u32, pub h: u32, pub rgba: Vec<u8>, pub hash: u64 }

impl Shot {
    /// `hash` lets the UI tell an unchanged frame from a new one without comparing pixels on its thread.
    pub fn new(w: u32, h: u32, rgba: Vec<u8>) -> Shot {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (w, h).hash(&mut hasher);
        rgba.hash(&mut hasher);
        Shot { w, h, rgba, hash: hasher.finish() }
    }
    pub fn picture(self) -> (Picture, u32, u32) { (Picture::Still(Pixels::from_rgba(self.w, self.h, self.rgba)), self.w, self.h) }
}

/// The screen as shown: a screenshot, or the surface the instance's frames arrive in.
#[derive(Clone)]
pub enum Picture { Still(Pixels), Live(NativeSurface) }

/// One row of the `ui tree` outline, already flattened with its depth.
#[derive(Clone, Debug)]
pub struct Node {
    pub id: String,
    pub depth: usize,
    pub title: String,
    pub detail: String,
    pub bounds: [i32; 4],
    pub has_kids: bool,
    pub fields: Vec<(String, String)>,
}

#[derive(Default)]
pub struct Tree { pub nodes: Vec<Node>, pub display: (u32, u32), pub activity: String, pub rev: u64, pub extra: crate::inspect::Extra }

/// The answer to `ui tree`.
#[cfg(test)]
pub fn parse_tree(raw: &str) -> Result<Option<Tree>, String> { parse_tree_since(raw, None) }

/// The answer to `ui tree since=REV`: `None` when nothing has changed since then. `kept` are the calls
/// that came with the trees before, or `None` when this one was asked for whole.
pub fn parse_tree_since(raw: &str, kept: Option<&crate::inspect::Calls>) -> Result<Option<Tree>, String> {
    // Two levels of JSON a node: a deep Compose screen goes past the parser's usual limit of 128.
    let mut de = serde_json::Deserializer::from_str(raw);
    de.disable_recursion_limit();
    let v = de.into_iter::<Value>().next().ok_or("ui tree: no answer")?.map_err(|e| format!("ui tree: {e}"))?;
    if v["unchanged"] == true { return Ok(None); }
    let num = |p: &str| v["display"][p].as_u64().unwrap_or(0) as u32;
    let mut tree = Tree {
        display: (num("width"), num("height")),
        activity: v["activity"].as_str().unwrap_or("").to_owned(),
        nodes: vec![],
        rev: v["rev"].as_u64().unwrap_or(0),
        extra: crate::inspect::extra(&v, kept),
    };
    for w in v["windows"].as_array().into_iter().flatten() { walk(w, 0, &mut tree.nodes); }
    Ok(Some(tree))
}

fn walk(v: &Value, depth: usize, out: &mut Vec<Node>) {
    let s = |k: &str| v[k].as_str().filter(|s| !s.is_empty());
    let sem = &v["semantics"];
    let sem_s = |k: &str| sem[k].as_str().filter(|s| !s.is_empty());
    let short = |c: &str| c.rsplit('.').next().unwrap_or(c).to_owned();
    let mods: Vec<&str> = v["modifiers"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let is_window = s("type") == Some("window");
    // A Compose node is named for its composable when apksim has names on; a view for its class.
    // With names off (the default) a Compose node has neither, so fall back to what it does say:
    // its semantics role, then what its modifiers show.
    let guess = || {
        if mods.iter().any(|m| m.starts_with("TextString") || m.starts_with("TextAnnotated")) { "Text" }
        else if mods.iter().any(|m| m.contains("Painter") || m.starts_with("Image")) { "Image" }
        else if sem["clickable"] == true { "Clickable" }
        else { "Layout" }
    };
    let title = if is_window { "Window".to_owned() } else {
        s("name").map(str::to_owned).or_else(|| s("class").map(short))
            .or_else(|| sem_s("role").map(str::to_owned)).unwrap_or_else(|| guess().to_owned())
    };
    let quote = |t: &str| format!("\u{201c}{t}\u{201d}");
    let detail = if is_window {
        [s("activity").or(s("title")).map(|a| a.rsplit('/').next().unwrap_or(a).trim_start_matches('.').to_owned()), s("state").map(str::to_owned)]
            .into_iter().flatten().collect::<Vec<_>>().join("  ")
    } else {
        [s("resId").or(s("testTag")).or(sem_s("testTag")).map(|r| format!("#{}", r.rsplit('/').next().unwrap_or(r))),
            s("text").or(sem_s("text")).map(quote),
            s("desc").or(sem_s("desc")).map(quote),
            sem_s("toggle").map(|t| t.to_lowercase()),
            (sem["selected"] == true).then(|| "selected".to_owned())]
            .into_iter().flatten().collect::<Vec<_>>().join("  ")
    };
    let b = &v["bounds"];
    let bounds = std::array::from_fn(|i| b[i].as_i64().unwrap_or(0) as i32);
    let mut fields = vec![];
    let mut scalars = |prefix: &str, o: &serde_json::Map<String, Value>| {
        for (k, val) in o {
            if matches!(k.as_str(), "children" | "bounds" | "compose" | "modifiers" | "semantics") { continue; }
            let key = if prefix.is_empty() { k.clone() } else { format!("{prefix}.{k}") };
            match val {
                Value::String(x) if x.is_empty() => {}
                Value::String(x) => fields.push((key, x.clone())),
                Value::Bool(x) => fields.push((key, x.to_string())),
                Value::Number(x) => fields.push((key, x.to_string())),
                _ => {}
            }
        }
    };
    if let Some(o) = v.as_object() { scalars("", o); }
    if let Some(o) = sem.as_object() { scalars("semantics", o); }
    if !mods.is_empty() { fields.push(("modifiers".into(), mods.iter().map(|m| m.trim_end_matches("Element")).collect::<Vec<_>>().join(", "))); }
    let kids = v["children"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    out.push(Node { id: s("id").unwrap_or("?").to_owned(), depth, title, detail, bounds, has_kids: !kids.is_empty(), fields });
    for k in kids { walk(k, depth + 1, out); }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab { Device, App, Inspect, Debug, Log }

/// The instance's settings, read from it with the questions in `READS` (`None`: not read
/// yet). All but `anim`, `rebuilt` and `memory`, which apksim does not report: those are what this window did.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Dev {
    pub dark: Option<bool>,
    pub device: Option<String>,
    /// Its display as it is turned now, in dp.
    pub size: Option<(u32, u32)>,
    /// A round watch: the corners of its square of pixels are not part of the screen.
    pub round: bool,
    pub font: Option<String>,
    pub locale: Option<String>,
    /// What is in front of the app: `lock` or `home`.
    pub behind: Option<String>,
    /// Since when nothing of the app is open. While it starts, that is so too.
    pub empty: Option<Instant>,
    /// It has been so for longer than a start takes: someone has closed the app.
    pub closed: bool,
    pub anim: Option<String>,
    /// The network conditions: `online`, `offline`, `3g`, `latency 500`, ...
    pub net: Option<String>,
    pub wifi: Option<bool>,
    pub cell: Option<bool>,
    /// The runtime permissions granted, without `android.permission.`.
    pub granted: Vec<String>,
    /// What the app is asking for now, and waiting to hear.
    pub waiting: Vec<String>,
    /// The time zone the app sees.
    pub zone: Option<String>,
    /// The skin around its screen.
    pub skin: Option<Skin>,
    /// The names of the skins it could have, as one line.
    pub stored: String,
    /// How the last `process-death` went.
    pub rebuilt: Option<Result<String, String>>,
    /// The memory warning last sent, or how that failed.
    pub memory: Option<Result<String, String>>,
    /// Of an emulator: how far its picture is turned, in quarters; its battery; and where it is.
    pub turn: Option<u8>,
    pub battery: Option<Battery>,
    pub place: Option<(f64, f64)>,
    /// An emulator whose Android is not up yet.
    pub booting: bool,
    /// Who may change anything (`claim status`): `free`, `owned` by this window, or `busy` with another program.
    pub lease: Option<String>,
}

/// An app with nothing open for this long is not starting any more.
const CLOSED: Duration = Duration::from_secs(3);

/// `network` with both radios off: `network online` does not undo that.
pub const NO_RADIO: &str = "Wi-Fi and mobile data are off";

impl Dev {
    /// These settings read after `old`, with what is only known from having been done here.
    pub(crate) fn over(self, old: &Dev) -> Dev {
        // apksim counts the bare `timezone` as a write, and refuses it while another program is in control.
        let zone = self.zone.or_else(|| old.zone.clone().filter(|_| self.lease.as_deref() == Some("busy")));
        let empty = self.empty.map(|now| old.empty.unwrap_or(now));
        Dev { anim: old.anim.clone(), rebuilt: old.rebuilt.clone(), memory: old.memory.clone(), zone, empty, closed: empty.is_some_and(|t| t.elapsed() >= CLOSED), ..self }
    }

    /// Whether the app draws nothing now, not even for a new watcher.
    pub(crate) fn still(&self) -> bool { self.behind.is_some() || self.closed }

    /// `network` answers `network: live, 3g (rtt 300 ms, ...); ...; wifi on, ...; mobile data off`, or
    /// `network: off (no --network option); ...` until conditions are first set.
    pub(crate) fn read_network(&mut self, raw: &str) {
        let Some(rest) = raw.strip_prefix("network: ") else { return };
        let mut parts = rest.split("; ");
        let now = parts.next().unwrap_or("");
        let now = now.strip_prefix("live, ").unwrap_or(now);
        let name = now.split(" (").next().unwrap_or(now);
        self.net = Some(if name == "off" { "online" } else if now.contains(NO_RADIO) { NO_RADIO } else { name }.to_owned());
        for p in parts {
            if let Some(w) = p.strip_prefix("wifi ") { self.wifi = Some(w.starts_with("on")); }
            if let Some(c) = p.strip_prefix("mobile data ") { self.cell = Some(c.starts_with("on")); }
        }
    }

    /// `permission` answers `waiting: CAMERA; granted: none`, each a comma-separated list.
    pub(crate) fn read_permissions(&mut self, raw: &str) {
        let Some((waiting, granted)) = raw.strip_prefix("waiting: ").and_then(|r| r.split_once("; granted: ")) else { return };
        let list = |s: &str| s.split(", ").filter(|p| !p.is_empty() && *p != "none").map(str::to_owned).collect();
        (self.waiting, self.granted) = (list(waiting), list(granted));
    }
}

/// `info` answers `KEY=VALUE` words, `name` last because it may hold spaces. `None` when it is
/// something else, as from an apksim without the command.
pub fn parse_info(raw: &str) -> Option<Dev> {
    let (words, name) = raw.split_once(" name=")?;
    let get = |k: &str| words.split(' ').find_map(|w| w.strip_prefix(k)?.strip_prefix('=')).map(str::to_owned);
    let dp = |k: &str| Some((get(k)?.parse::<f32>().ok()? / get("density")?.parse::<f32>().ok().filter(|d| *d > 0.0)?).round() as u32);
    Some(Dev {
        dark: Some(get("night")? == "true"),
        size: dp("width").zip(dp("height")),
        round: get("round").as_deref() == Some("true"),
        device: Some(name.trim().to_owned()),
        font: get("fontScale"),
        // An app can be given several, best first.
        locale: get("locales").and_then(|l| l.split(',').next().map(str::to_owned)),
        behind: get("behind").filter(|b| b != "none"),
        empty: (get("activity").as_deref() == Some("none")).then(Instant::now),
        ..Dev::default()
    })
}

/// `device` alone answers `phone 411x891 dp (822x1782 px); presets: phone, foldable, ...`. Folding devices
/// are left out for now, and so is `wear`, another name for `watch`.
pub fn parse_presets(raw: &str) -> Vec<String> {
    let names = raw.split_once("; presets: ").map_or("", |p| p.1);
    names.split(", ").map(str::trim).filter(|n| !n.is_empty() && *n != "wear" && !n.contains("fold") && !n.contains("flip")).map(str::to_owned).collect()
}

/// The longest side a custom display may have. apksim takes any size, but draws it in full: asked for
/// 99999x99999 it runs out of memory and dies, the app with it.
const MAX_SIDE_PX: f32 = 4096.0;

/// A typed display size as `device` takes it: `412x915`, `412 x 915 dp @ 2.625` or `1080x2400px@420dpi`.
pub fn custom_size(typed: &str) -> Result<String, String> {
    const HOW: &str = "Type a size in dp, like 412x915 or 412x915@2.625";
    let t: String = typed.to_lowercase().replace('×', "x").chars().filter(|c| !c.is_whitespace()).collect();
    let (size, scale) = match t.split_once('@') { Some((s, d)) => (s, Some(d)), None => (t.as_str(), None) };
    let (w, h) = size.trim_end_matches("dp").trim_end_matches("px").split_once('x').ok_or(HOW)?;
    let (w, h): (u32, u32) = (w.parse().map_err(|_| HOW)?, h.parse().map_err(|_| HOW)?);
    let in_px = size.ends_with("px");
    let number = |s: &str| s.parse::<f32>().ok().filter(|n| n.is_finite());
    let (density, name) = match (in_px, scale) {
        (true, Some(d)) => (number(d.trim_end_matches("dpi")).ok_or(HOW)? / 160.0, format!("{w}x{h}px@{}dpi", d.trim_end_matches("dpi"))),
        (true, None) => return Err("A size in px needs its dpi, like 1080x2400px@420dpi".into()),
        (false, Some(d)) => (number(d).ok_or(HOW)?, format!("{w}x{h}@{d}")),
        (false, None) => (2.0, format!("{w}x{h}")),
    };
    if !(0.75..=4.0).contains(&density) {
        return Err(if in_px { "The dpi must be from 120 to 640" } else { "The scale after @ must be from 0.75 to 4" }.into());
    }
    let (px, dp) = if in_px { (1.0, 1.0 / density) } else { (density, 1.0) };
    if w.min(h) as f32 * dp < 160.0 { return Err("Each side must be at least 160 dp".into()); }
    let long = w.max(h) as f32 * px;
    if long > MAX_SIDE_PX { return Err(format!("That is {long:.0} px on its long side; {MAX_SIDE_PX} is the most")); }
    Ok(name)
}

pub struct LogLine { pub cmd: String, pub reply: Result<String, String> }

pub enum Msg {
    /// What is running, and the settings of the one that was selected.
    Instances(Vec<Instance>, Option<(u16, Dev)>),
    /// The same after a look at the selected one, with no list when that one was stuck.
    Looked(u16, Option<Dev>, Option<Vec<Instance>>),
    /// `quiet`: input from the screen (taps, swipes, keys), logged only if it fails.
    Done { port: u16, cmd: String, res: Result<String, String>, quiet: bool },
    /// The UI tree, and the settings read with it.
    Tree(u16, Result<Option<Tree>, String>, Option<Dev>),
    Shot(u16, Result<Shot, String>),
    /// The instance's own frames now arrive in this surface, at this size.
    Screen(Arc<Link>, NativeSurface, u32, u32),
    /// The frame stream was refused or broke off.
    StreamEnd(Arc<Link>, String),
    /// What `ui at X Y` found: the node's id and its ancestors, outermost first.
    At(u16, Result<(String, Vec<String>), String>),
    /// The settings of one on the stage that is not selected, and its screen if that is not streamed.
    Beside(u16, Option<Dev>, Option<Result<Shot, String>>),
    /// The devices an instance can be, by name.
    Presets(u16, Result<String, String>),
    /// What `background` was asked to do with its answer. True when the view has something new to show.
    Then(Box<dyn FnOnce(&mut State) -> bool + Send>),
    /// The skins apksim has.
    Skins(Result<Vec<SkinInfo>, String>),
    /// A skin's picture, turned this far.
    SkinPicture(String, u16, Result<Shot, String>),
}

/// While picking, a press that moves less than this many points is a pick.
const TAP_SLOP: f32 = 5.0;
/// Device pixels one `wheel` unit scrolls (measured on apksim 0.109.0: 3 units moved a list 384 px).
const WHEEL_UNIT_PX: f32 = 128.0;
/// A skin's picture is kept at this many pixels or more on its long side: the most it is drawn at, on a 2x display.
const SKIN_PX: u32 = 1160;
/// After input, look at the settings this soon: a tap may have made the app ask for a permission, which
/// draws no frame.
const ASK_SECS: f64 = 0.25;
/// After input, keep re-reading the screen this long so scrolls and flings are seen settling.
pub const FOLLOW_SECS: f64 = 1.2;
/// How long after its stream has ended an instance may take to be gone.
const LEAVING: Duration = Duration::from_millis(600);
/// How long to poll screenshots before trying a frame stream that failed again.
const STREAM_RETRY_SECS: f64 = 5.0;
/// While frames stream: the least time between reads of the UI tree, with it on show and without.
const TREE_SECS: (f64, f64) = (0.25, 1.0);

/// A frame stream being opened (`live` false) or running. Dropping it stops the reader.
pub(crate) struct Stream { pub(crate) link: Arc<Link>, pub(crate) live: bool }
impl Drop for Stream { fn drop(&mut self) { self.link.stop(); } }

pub struct State {
    pub backend: Arc<dyn Backend>,
    pub inbox: Arc<Mutex<Vec<Msg>>>,
    pub waker: Option<Waker>,
    /// Run backend calls inline instead of on a thread: headless scenes and tests.
    pub sync: bool,
    /// Poll for instances and screens on a timer.
    pub auto: bool,
    pub next_poll: f64,
    pub instances: Vec<Instance>,
    pub selected: Option<u16>,
    /// The APK chosen to launch.
    pub apk: Option<PathBuf>,
    pub note: Option<Result<String, String>>,
    pub tab: Tab,
    pub dev: Dev,
    pub tree: Option<Tree>,
    pub collapsed: HashSet<String>,
    pub picked: Option<String>,
    pub shot: Option<(Picture, u32, u32)>,
    pub shot_hash: u64,
    /// What is kept of each other instance.
    pub stash: HashMap<u16, Kept>,
    /// The instances on the stage, from left to right. The selected one is among them or has its own window.
    pub stage: Vec<u16>,
    /// Whether the simulators on the left and the controls on the right are open.
    pub sidebar: bool,
    pub panel: bool,
    pub log: Vec<LogLine>,
    /// A click on the screen selects the node under it (`ui at`) instead of tapping.
    pub pick_mode: bool,
    /// Commands run in order on one worker for each simulator, so a tap and the swipe after it cannot swap
    /// places, and one that hangs holds up no other.
    pub(crate) queues: HashMap<u16, Queue>,
    /// What keeps the selected simulator from answering, and whether a finger was left down on it when it began.
    pub trouble: Option<Trouble>,
    pub(crate) cut: bool,
    /// The settings are being read for the once-a-second look.
    pub(crate) looking: bool,
    /// The second finger on the screen, while `touch` is the first, and the trackpad pinch that moves both.
    pub(crate) second: Option<(i32, i32)>,
    pub(crate) pinch: Option<crate::touch::Pinch>,
    /// Where the last screenshot was saved, or why not.
    pub saved: Option<Result<PathBuf, String>>,
    /// Files are held over the window.
    pub dropping: bool,
    /// Why no simulator can be started here.
    pub no_program: Option<String>,
    /// An app that came with apksim, to try things with.
    /// This app was opened from a disk image, or from where it was downloaded to.
    pub misplaced: bool,
    pub(crate) now: f64,
    pub(crate) burst_until: f64,
    pub(crate) next_follow: f64,
    /// Screen and tree reads started and not yet answered; only one pair runs at a time.
    pub(crate) inflight: u8,
    pub(crate) refresh_again: bool,
    /// The finger now on a device's screen: which instance, and where in its pixels.
    pub(crate) touch: Option<(u16, (i32, i32))>,
    pub(crate) wheel_acc: f32,
    /// The selected instance's frames. While this is set, `shot` is not used.
    pub(crate) stream: Option<Stream>,
    pub(crate) stream_retry: f64,
    /// Instances whose refusal is in the log already.
    pub(crate) stream_told: HashSet<u16>,
    pub(crate) next_tree: f64,
    pub zone: Option<String>,
    /// Each instance's device presets; empty while they are being read. They never change.
    pub(crate) presets: HashMap<u16, Vec<String>>,
    /// The custom size being typed, and what is wrong with it.
    pub size: TextEdit,
    pub size_error: Option<String>,
    pub settings: crate::settings::Settings,
    pub detached: crate::detach::Detached,
    /// The item in the menu bar.
    pub icon: Option<crate::tray::Icon>,
    /// Which each process is of those running the same app.
    pub(crate) numbers: HashMap<u32, usize>,
    pub inspect: crate::inspect::Inspect,
    pub manage: crate::manage::Manage,
    /// The parts of the sidebar that are folded away.
    pub folded: crate::fold::Folded,
    pub android: crate::emulator::manager::Manager,
    pub prefs: crate::prefs::Prefs,
    pub quit: crate::quit::Quit,
    pub virtuals: crate::emulator::view::Virtuals,
    pub debug: crate::debug::Debug,
    pub skins: Vec<SkinInfo>,
    /// The `Dev::stored` for which `skins` was read (or is being).
    pub(crate) skins_for: String,
    /// Skins' pictures by name and turn. `None`: on its way, or not to be had.
    pub(crate) skin_pictures: HashMap<(String, u16), Option<Pixels>>,
    /// Whether anyone can see a window. Hidden, nothing is read at all.
    pub(crate) visible: bool,
    /// Whether anyone can see the window with the screen. If not it is neither streamed nor polled.
    pub(crate) watched: bool,
}

impl Default for State {
    fn default() -> Self {
        State {
            backend: Arc::new(crate::emulator::fleet::Fleet::new()), inbox: Default::default(), waker: None, sync: false, auto: true, next_poll: 0.0,
            instances: vec![], selected: None, apk: None, note: None, tab: Tab::Device,
            dev: Dev::default(), tree: None, collapsed: HashSet::new(), picked: None, shot: None, shot_hash: 0,
            stash: HashMap::new(), stage: vec![], sidebar: true, panel: true, log: vec![], pick_mode: false, queues: HashMap::new(), now: 0.0,
            trouble: None, cut: false, looking: false, second: None, pinch: None, saved: None, dropping: false, no_program: None, misplaced: false, burst_until: 0.0,
            next_follow: 0.0, inflight: 0, refresh_again: false, touch: None, wheel_acc: 0.0,
            stream: None, stream_retry: 0.0, stream_told: HashSet::new(), next_tree: 0.0, visible: true, watched: true,
            inspect: Default::default(), manage: Default::default(), folded: Default::default(), android: Default::default(), prefs: Default::default(), quit: Default::default(), virtuals: Default::default(), debug: Default::default(),
            presets: HashMap::new(), size: TextEdit::default(), size_error: None, settings: Default::default(), detached: Default::default(), numbers: HashMap::new(), icon: None,
            zone: mac_zone(), skins: vec![], skins_for: String::new(), skin_pictures: HashMap::new(),
        }
    }
}

/// A point `(x, y)` in a view of size `(w, h)` points, in the pixels of the screen it shows.
fn point((sw, sh): (u32, u32), (x, y): (f32, f32), (w, h): (f32, f32)) -> Option<(i32, i32)> {
    if w <= 0.0 || h <= 0.0 { return None; }
    let px = |v: f32, span: f32, size: u32| (v / span * size as f32).round().clamp(0.0, size as f32 - 1.0) as i32;
    Some((px(x, w, sw), px(y, h, sh)))
}

/// What a key press means to the device, as control commands (empty: not forwarded). Names are
/// Android's `KEYCODE_*` without the prefix, which `key` accepts. Text is split at newlines because
/// a newline inside a command would end it.
pub fn key_commands(k: &KeyEvent) -> Vec<String> {
    let m = &k.mods;
    if m.cmd || m.ctrl || m.alt { return vec![]; }
    let key = |name: &str| vec![if m.shift && name == "TAB" { "key TAB 1 shift".to_owned() } else { format!("key {name}") }];
    match &k.key {
        Key::Text(t) => {
            let mut out = vec![];
            for (i, line) in t.split('\n').enumerate() {
                if i > 0 { out.push("key ENTER".to_owned()); }
                let clean: String = line.chars().filter(|c| !c.is_control()).collect();
                match clean.as_str() {
                    "" => {}
                    " " => out.push("key SPACE".to_owned()),
                    _ => out.push(format!("type {clean}")),
                }
            }
            out
        }
        Key::Enter => key("ENTER"),
        Key::Backspace => key("DEL"),
        Key::Delete => key("FORWARD_DEL"),
        Key::Left => key("DPAD_LEFT"),
        Key::Right => key("DPAD_RIGHT"),
        Key::Up => key("DPAD_UP"),
        Key::Down => key("DPAD_DOWN"),
        Key::Home => key("MOVE_HOME"),
        Key::End => key("MOVE_END"),
        Key::PageUp => key("PAGE_UP"),
        Key::PageDown => key("PAGE_DOWN"),
        Key::Tab => key("TAB"),
        Key::Escape => vec!["back".to_owned()],
        _ => vec![],
    }
}

/// The questions that read an instance's settings. None of them changes anything; that is not so of every
/// command without its argument (`appearance` toggles, `memory` sends a warning).
const READS: [&str; 6] = ["info", "network", "permission", "timezone", "skin", "claim status"];

pub(crate) fn read_info(b: &dyn Backend, port: u16) -> Option<Dev> {
    if let Some(dev) = b.look(port) { return dev; }
    let [info, network, permission, zone, skin, lease] = <[_; 6]>::try_from(b.ask(port, &READS)).ok()?;
    let mut dev = parse_info(&info.ok()?)?;
    dev.lease = lease.ok();
    if let Ok(r) = network { dev.read_network(&r); }
    if let Ok(r) = permission { dev.read_permissions(&r); }
    // `Asia/Tokyo (android.icu: UTC)` when the two libraries disagree: the first is what most code sees.
    dev.zone = zone.ok().and_then(|z| z.split(' ').next().map(str::to_owned));
    if let Some((skin, stored)) = skin.ok().as_deref().and_then(skin::parse) { (dev.skin, dev.stored) = (skin, stored); }
    Some(dev)
}

/// The Mac's own time zone, which a simulator starts in.
fn mac_zone() -> Option<String> {
    let link = std::fs::read_link("/etc/localtime").ok()?;
    Some(link.to_str()?.split_once("zoneinfo/")?.1.to_owned())
}

/// What the UI hears of a finished job.
fn answered(job: Job, res: Result<String, String>) -> Option<Msg> {
    let Job { port, cmd, kind } = job;
    match kind {
        Kind::Move => None,
        Kind::Down if res.is_ok() => None,
        _ => Some(Msg::Done { port, cmd, res, quiet: kind != Kind::Command }),
    }
}

impl State {
    /// Runs `f` against the backend, on a worker thread (or inline when `sync`), then applies its message.
    pub(crate) fn post(&mut self, f: impl FnOnce(&dyn Backend) -> Msg + Send + 'static) {
        if self.sync {
            let msg = f(&*self.backend);
            self.apply(msg);
            return;
        }
        let (backend, inbox, waker) = (self.backend.clone(), self.inbox.clone(), self.waker.clone());
        std::thread::spawn(move || {
            let msg = f(&*backend);
            inbox.lock().unwrap().push(msg);
            if let Some(w) = waker { w() }
        });
    }

    /// Runs `work` off the UI thread and then `done` on it: how the inspector, the App and the Debug tab
    /// ask for things. By then another simulator may be selected: `done` has to check.
    pub(crate) fn background<T: Send + 'static>(&mut self, work: impl FnOnce(&dyn Backend) -> T + Send + 'static, done: impl FnOnce(&mut State, T) -> bool + Send + 'static) {
        self.post(move |b| { let v = work(b); Msg::Then(Box::new(move |s| done(s, v))) });
    }

    /// Queues one control command behind the ones before it.
    pub(crate) fn enqueue(&mut self, port: u16, cmd: String, kind: Kind) {
        // Typed at a screen that is covered.
        if kind != Kind::Command && self.trouble.is_some() && self.selected == Some(port) { return; }
        if self.sync {
            let res = self.backend.command(port, &cmd);
            if let Some(m) = answered(Job { port, cmd, kind }, res) { self.apply(m); }
            return;
        }
        let (backend, inbox, waker) = (&self.backend, &self.inbox, &self.waker);
        let queue = self.queues.entry(port).or_insert_with(|| {
            let queue = Queue::default();
            let (jobs, backend, inbox, waker) = (queue.jobs(), backend.clone(), inbox.clone(), waker.clone());
            std::thread::spawn(move || {
                for job in jobs {
                    let res = backend.command(job.port, &job.cmd);
                    let Some(m) = answered(job, res) else { continue };
                    inbox.lock().unwrap().push(m);
                    if let Some(w) = &waker { w() }
                }
            });
            queue
        });
        queue.push(Job { port, cmd, kind });
    }

    /// Applies what the workers have answered. True when that changed anything the view shows.
    pub fn drain(&mut self) -> bool {
        let msgs: Vec<Msg> = std::mem::take(&mut *self.inbox.lock().unwrap());
        msgs.into_iter().fold(false, |changed, m| self.apply(m) | changed)
    }

    /// Opens the selected instance's frame stream, unless it is open or answers must come inline.
    fn start_stream(&mut self) {
        if self.sync || !self.watched || self.stream.is_some() || self.dev.still() || self.trouble.is_some() || self.now < self.stream_retry { return; }
        let Some(inst) = self.current().cloned() else { return };
        self.stream = Some(self.open_stream(&inst));
    }

    pub(crate) fn open_stream(&mut self, inst: &Instance) -> Stream {
        let inst = inst.clone();
        let link = Arc::new(Link::default());
        let feed = Feed { link: link.clone(), inbox: self.inbox.clone(), waker: self.waker.clone(), frames: self.detached.frames(inst.port) };
        let stream = Stream { link: link.clone(), live: false };
        let backend = self.backend.clone();
        std::thread::spawn(move || {
            let Err(mut e) = backend.watch(&inst, &feed) else { return };
            // The connection closes a moment before the process is gone, longer on a busy Mac. One that has
            // quit is no failure.
            let until = Instant::now() + LEAVING;
            while link.began() && !link.stopped() && Instant::now() < until && backend.running(&inst) { std::thread::sleep(Duration::from_millis(20)); }
            if !backend.running(&inst) { e.clear(); }
            feed.send(Msg::StreamEnd(link, e));
        });
        stream
    }

    /// The one beside the selected one whose stream this is.
    fn kept_of(&mut self, link: &Arc<Link>) -> Option<(u16, &mut Kept)> {
        self.stash.iter_mut().find(|(_, k)| k.stream.as_ref().is_some_and(|s| Arc::ptr_eq(&s.link, link))).map(|(p, k)| (*p, k))
    }

    /// Whether this tab can be seen, so that what it shows has to be read.
    pub fn on_show(&self, tab: Tab) -> bool { self.panel && self.tab == tab && !(self.emulated() && !matches!(tab, Tab::Log | Tab::Debug)) }

    /// Whether the selected one is Google's emulator, which has a screen, fingers and keys, and little of the rest.
    pub fn emulated(&self) -> bool { self.current().is_some_and(|i| i.emulated) }

    fn is_mine(&self, link: &Arc<Link>) -> bool { self.stream.as_ref().is_some_and(|s| Arc::ptr_eq(&s.link, link)) }

    /// A window came on screen or left it: is any in sight, and the one with the screen? Out of sight the
    /// stream is closed, so the instance copies no frames for it; the last one stays up until the first new one.
    pub fn set_visible(&mut self, visible: bool, watched: bool) {
        if self.watched != watched {
            self.watched = watched;
            if watched { self.next_poll = 0.0; self.start_stream(); } else { self.cancel_touch(); self.stream = None; self.burst_until = 0.0; }
        }
        if self.visible != visible {
            self.visible = visible;
            if visible { self.next_poll = 0.0; }
            crate::debug::sync(self);
            self.sync_stage();
        }
    }

    pub fn current(&self) -> Option<&Instance> {
        let port = self.selected?;
        self.instances.iter().find(|i| i.port == port)
    }

    /// Looks for instances. Reads the selected one's settings too: locking, for one, draws no frame
    /// that would say to look.
    pub fn refresh_instances(&mut self) {
        let port = self.selected.filter(|_| !self.looking);
        let stuck = self.trouble.is_some();
        // The list does not wait for one that is stuck.
        if port.is_none() || stuck { self.post(|b| Msg::Instances(b.instances(), None)); }
        let Some(port) = port else { return };
        self.looking = true;
        self.post(move |b| {
            // One plain command waits longer than a read: a stuck app's answer comes the moment it goes on, and
            // it gets no new connection every second meanwhile.
            let dev = if stuck && b.command(port, "info").is_err() { None } else { read_info(b, port) };
            Msg::Looked(port, dev, (!stuck).then(|| b.instances()))
        });
    }

    /// Reads the screen and its tree again after a break.
    pub(crate) fn resume_view(&mut self) { self.start_stream(); self.refresh_view(); }

    /// Lets go of the selected simulator: it is gone, or another has taken its port.
    fn drop_selected(&mut self) {
        self.selected = None; self.tree = None; self.shot = None; self.picked = None; self.stream = None;
        (self.touch, self.second, self.pinch, self.saved) = (None, None, None, None);
        self.dev = Dev::default();
    }

    /// Takes on settings read from the selected instance. True when they are news.
    fn set_dev(&mut self, dev: Dev) -> bool {
        let dev = dev.over(&self.dev);
        if dev == self.dev { return false; }
        self.dev = dev;
        self.load_skins();
        self.load_presets();
        // Back in front after a time when there was nothing to stream.
        self.start_stream();
        true
    }

    /// Reads apksim's skins the first time and when there are others, and the picture of the one that is on.
    fn load_skins(&mut self) {
        if !self.dev.stored.is_empty() && self.skins_for != self.dev.stored {
            self.skins_for = self.dev.stored.clone();
            self.skin_pictures.clear();
            self.post(|b| Msg::Skins(b.skins()));
            return; // the picture once they are known
        }
        let on = self.dev.skin.clone();
        self.load_skin(on.as_ref());
        for skin in self.stash.values().filter_map(|k| k.dev.skin.clone()).collect::<Vec<_>>() { self.load_skin(Some(&skin)); }
    }

    /// Reads the picture of a skin that is on somewhere, once.
    pub(crate) fn load_skin(&mut self, on: Option<&Skin>) {
        let Some(on) = on else { return };
        let (key, turn) = ((on.name.clone(), on.turn), on.turn);
        let Some(info) = self.skins.iter().find(|i| i.name == on.name).cloned() else { return };
        if self.skin_pictures.contains_key(&key) { return; }
        self.skin_pictures.insert(key, None);
        self.post(move |b| Msg::SkinPicture(info.name.clone(), turn, b.skin_picture(&info).map(|p| skin::ready(&p, turn, SKIN_PX))));
    }

    /// Asks the selected instance once which devices it can be.
    fn load_presets(&mut self) {
        let Some(port) = self.selected.filter(|p| !self.emulated() && !self.presets.contains_key(p)) else { return };
        self.presets.insert(port, vec![]);
        self.post(move |b| Msg::Presets(port, b.command(port, "device")));
    }

    /// The devices to offer: until the instance has answered, the ones every version has.
    pub fn devices(&self) -> Vec<&str> {
        match self.selected.and_then(|p| self.presets.get(&p)).filter(|l| !l.is_empty()) {
            Some(l) => l.iter().map(String::as_str).collect(),
            None => vec!["phone", "tablet", "desktop", "tv"],
        }
    }

    /// Switches to the size typed, or says what is wrong with it.
    pub fn set_size(&mut self) {
        self.size_error = match custom_size(&self.size.text) {
            Ok(name) => { self.send(format!("device {name}")); None }
            Err(e) => Some(e),
        };
    }

    /// The skin to draw around the screen as it is now: `None` until its picture is here, and while
    /// the screen on show is from before a turn or a change of device.
    pub fn skin(&self) -> Option<(&Skin, &Pixels)> { self.skin_on(self.phone(self.selected?)?) }

    pub(crate) fn skin_on<'a>(&'a self, p: Phone<'a>) -> Option<(&'a Skin, &'a Pixels)> {
        let (on, (_, w, h)) = (p.dev.skin.as_ref()?, p.shot?);
        let picture = self.skin_pictures.get(&(on.name.clone(), on.turn))?.as_ref()?;
        (on.screen[2..] == [*w, *h]).then_some((on, picture))
    }

    /// The selected instance's tree, and its screen unless that is streamed. One read at a time: asked
    /// again meanwhile, it reads once more when the first answers, so the last request is never lost.
    pub fn refresh_view(&mut self) {
        let Some(inst) = self.current().cloned().filter(|_| self.trouble.is_none()) else { return };
        if self.inflight > 0 { self.refresh_again = true; return; }
        let (port, streamed) = (inst.port, self.stream.is_some());
        let shoot = !streamed && self.watched;
        self.inflight = if shoot { 2 } else { 1 };
        if shoot { self.post(move |b| Msg::Shot(port, b.screenshot(&inst))); }
        if self.emulated() { return self.post(move |b| Msg::Tree(port, Ok(None), read_info(b, port))); }
        // Revision 0 is no tree's: this one lacks something, and is asked for whole.
        let since = self.tree.as_ref().filter(|t| t.rev > 0);
        let ask = match since { Some(t) => format!("ui tree since={}", t.rev), None => "ui tree".into() };
        let kept = since.map(|t| t.extra.calls.clone());
        self.post(move |b| {
            let tree = b.command(port, &ask).and_then(|r| parse_tree_since(&r, kept.as_deref()));
            Msg::Tree(port, tree, read_info(b, port))
        });
    }

    fn read_done(&mut self) {
        self.inflight = self.inflight.saturating_sub(1);
        if self.inflight == 0 && std::mem::take(&mut self.refresh_again) { self.refresh_view(); }
    }

    /// Makes this one the selected one. If it is neither on the stage nor in its own window it takes the place on
    /// the stage of the one that was, or of the last one there.
    pub fn select(&mut self, port: u16) {
        if self.selected == Some(port) { return; }
        self.cancel_touch();
        if !self.stage.contains(&port) && !self.detached.has(port) {
            let last = self.stage.len().checked_sub(1).filter(|_| self.selected.is_some());
            match self.stage.iter().position(|p| self.selected == Some(*p)).or(last) { Some(at) => self.stage[at] = port, None => self.stage.push(port) }
        }
        if let Some(old) = self.selected {
            // On the stage still, its frames go on.
            self.stash.insert(old, Kept { shot: self.shot.take(), hash: self.shot_hash, tree: self.tree.take(), dev: std::mem::take(&mut self.dev),
                stream: self.stream.take(), retry: self.stream_retry, looking: false, trouble: self.trouble.take() });
        }
        let left = self.selected.replace(port).filter(|_| self.cut);
        // It does not answer now, and gets this once it does.
        if let Some(old) = left { self.enqueue(old, "touch cancel 0 0".into(), Kind::Down); }
        self.pick_mode &= !self.emulated();
        self.watched = self.in_sight(port);
        let k = self.stash.remove(&port).unwrap_or_default();
        (self.shot, self.shot_hash, self.tree, self.dev) = (k.shot, k.hash, k.tree, k.dev);
        (self.stream, self.stream_retry) = (k.stream.filter(|_| self.watched), 0.0);
        self.picked = None;
        // The last one's reads are not waited for: it may be stuck.
        (self.inflight, self.refresh_again, self.looking, self.trouble, self.cut, self.saved) = (0, false, false, None, false, None);
        self.load_skins();
        self.start_stream();
        self.sync_stage();
        self.refresh_view();
        self.switched();
    }

    fn switched(&mut self) {
        crate::inspect::switched(self);
        crate::manage::switched(self);
        crate::debug::switched(self);
    }

    /// Sends one control command and shows it in the log, then refreshes the screen.
    pub fn send(&mut self, cmd: impl Into<String>) {
        let (Some(port), cmd) = (self.selected, cmd.into()) else { return };
        self.enqueue(port, cmd, Kind::Command);
    }

    /// Input from the screen: like `send`, but only failures reach the log.
    pub(crate) fn input(&mut self, cmd: String) {
        // It would only be refused, key by key; the panel says so.
        let Some(port) = self.selected.filter(|_| !crate::manage::busy(self)) else { return };
        self.enqueue(port, cmd, Kind::Input);
    }

    /// Opens the system's file dialog for an APK, starting beside the last one chosen. With `launch`,
    /// starts it as soon as it is chosen.
    pub fn choose_apk(&mut self, launch: bool, tx: &mut Tx) {
        let options = FileDialogOptions {
            title: "Choose an APK".into(),
            directory: self.apk.as_ref().and_then(|p| p.parent()).map(Into::into),
            filters: vec![("Android app".into(), ["apk"].into_iter().chain(crate::emulator::parts::KINDS).map(Into::into).collect())],
            confirm_label: Some(if launch { "Launch" } else { "Choose" }.into()),
            ..Default::default()
        };
        tx.open_file(options, move |s: &mut State, picked, _: &mut Tx| match picked {
            Ok(Some(path)) => {
                s.apk = Some(path);
                s.note = None;
                if launch { s.launch(); }
            }
            Ok(None) => {} // cancelled
            Err(e) => s.note = Some(Err(e.to_string())),
        });
    }

    pub fn launch(&mut self) { crate::manage::launch(self); }

    // ── the screen as an input surface ─────────────────────────────────────

    /// A point `(x, y)` in the on-screen view of size `(w, h)` points, as device pixels.
    pub fn device_point(&self, (x, y): (f32, f32), (w, h): (f32, f32)) -> Option<(i32, i32)> {
        let (_, sw, sh) = self.shot.as_ref()?;
        point((*sw, *sh), (x, y), (w, h))
    }

    /// A press on the screen: a finger goes down there and then, so the app shows its press and times
    /// its long press itself. Picking, nothing is sent.
    pub fn press(&mut self, at: (f32, f32), size: (f32, f32)) {
        self.cancel_touch();
        let (Some(port), Some(p), false) = (self.selected, self.device_point(at, size), self.pick_mode || crate::manage::busy(self)) else { return };
        self.touch = Some((port, p));
        self.enqueue(port, format!("touch down {} {}", p.0, p.1), Kind::Down);
    }

    /// The pointer moved while pressed: so does the finger. Past the screen's edge it stays at the edge.
    pub fn drag(&mut self, at: (f32, f32), size: (f32, f32)) {
        let (Some((port, last)), Some(p)) = (self.touch, self.device_point(at, size)) else { return };
        if p == last { return; }
        if self.second.is_some() { return self.drag_two(p); }
        self.touch = Some((port, p));
        // Without a stream, follow the drag with screenshots.
        if self.stream.is_none() { self.burst_until = self.now + FOLLOW_SECS; }
        self.enqueue(port, format!("touch move {} {}", p.0, p.1), Kind::Move);
    }

    /// The press ended: the finger lifts, and the app makes a tap, a scroll or a fling of it.
    pub fn release(&mut self, start: (f32, f32), at: (f32, f32), size: (f32, f32)) {
        if self.touch.is_none() {
            let near = (at.0 - start.0).hypot(at.1 - start.1) < TAP_SLOP;
            if let (true, true, Some(p)) = (self.pick_mode, near, self.device_point(start, size)) { self.pick_at(p); }
            return;
        }
        self.drag(at, size);
        self.second_up();
        if let Some((port, p)) = self.touch.take() { self.enqueue(port, format!("touch up {} {}", p.0, p.1), Kind::Input); }
    }

    /// Takes the finger away without the app acting on it.
    pub fn cancel_touch(&mut self) {
        (self.second, self.pinch) = (None, None);
        if let Some((port, p)) = self.touch.take() { self.enqueue(port, format!("touch cancel {} {}", p.0, p.1), Kind::Input); }
    }

    /// Wheel or trackpad scroll over the screen, `dy` points (positive moves content down).
    /// Small deltas pile up until they are worth a command.
    pub fn wheel(&mut self, at: (f32, f32), dy: f32, size: (f32, f32)) {
        let Some((_, w, h)) = self.shot else { return };
        if let Some(cmd) = self.wheel_command((w, h), at, dy, size) { self.input(cmd); }
    }

    /// `px`: the size of the screen in its own pixels.
    pub(crate) fn wheel_command(&mut self, px: (u32, u32), at: (f32, f32), dy: f32, size: (f32, f32)) -> Option<String> {
        let p = point(px, at, size)?;
        self.wheel_acc += dy * (px.0 as f32 / size.0.max(1.0)) / WHEEL_UNIT_PX;
        if self.wheel_acc.abs() < 0.2 { return None; }
        let amount = std::mem::take(&mut self.wheel_acc);
        Some(format!("wheel {} {} {amount:.2}", p.0, p.1))
    }

    /// Forwards a key typed while the screen has focus. True when it went to the device.
    pub fn key(&mut self, k: &KeyEvent) -> bool {
        if self.selected.is_none() { return false; }
        let cmds = key_commands(k);
        for c in &cmds { self.input(c.clone()); }
        !cmds.is_empty()
    }

    /// Selects the node at device point `p`, as the inspector's own hit test.
    pub fn pick_at(&mut self, p: (i32, i32)) {
        let Some(port) = self.selected else { return };
        self.post(move |b| Msg::At(port, b.command(port, &format!("ui at {} {}", p.0, p.1)).and_then(|r| parse_at(&r))));
    }

    /// True when the view has something new to show.
    pub fn apply(&mut self, msg: Msg) -> bool {
        let changed = match msg {
            Msg::Instances(list, info) => {
                let mut changed = list != self.instances;
                let others = changed;
                // Another instance on a port that was in use: nothing known of the last one holds. If it is the same app,
                // in a new process, its picture stays up until there is a new one.
                let same = |p: u16, old: &[Instance]| old.iter().any(|o| o.port == p && list.iter().any(|n| n.port == p && n.apk == o.apk));
                let reused: Vec<u16> = self.instances.iter().filter(|o| list.iter().any(|n| n.port == o.port && n.pid != o.pid)).map(|o| o.port).collect();
                let again = self.selected.filter(|p| reused.contains(p));
                let shot = again.filter(|p| same(*p, &self.instances)).and_then(|_| self.shot.take());
                for p in reused {
                    let shot = self.stash.remove(&p).filter(|_| same(p, &self.instances)).and_then(|k| k.shot);
                    if shot.is_some() { self.stash.insert(p, Kept { shot, ..Kept::default() }); }
                    self.presets.remove(&p); self.stream_told.remove(&p); self.queues.remove(&p);
                }
                if changed {
                    self.instances = list;
                    let live: HashSet<u16> = self.instances.iter().map(|i| i.port).collect();
                    self.queues.retain(|p, _| live.contains(p));
                    self.stash.retain(|p, _| live.contains(p));
                    self.stage.retain(|p| live.contains(p));
                    self.stream_told.retain(|p| live.contains(p));
                    self.presets.retain(|p, _| live.contains(p));
                    self.detached.retain(&live);
                    self.number();
                }
                if let Some(p) = again { self.drop_selected(); self.switched(); self.select(p); if self.shot.is_none() { self.shot = shot; } }
                if self.instances.is_empty() {
                    let why = self.backend.program().err();
                    changed |= why != self.no_program;
                    self.no_program = why;
                    // It may also have been got by another copy of this app meanwhile.
                    if self.no_program.is_none() { crate::manage::rescue::begin(self); }
                }
                if let Some((_, dev)) = info.filter(|(p, _)| self.selected == Some(*p)) { changed |= self.set_dev(dev); }
                match self.selected {
                    Some(p) if !self.instances.iter().any(|i| i.port == p) => {
                        self.drop_selected();
                        self.switched();
                    }
                    _ => {}
                }
                if self.selected.is_none() {
                    // One that can be seen already, if there is one.
                    if let Some(next) = self.stage.first().copied().or(self.instances.first().map(|i| i.port)) { self.select(next); }
                }
                if others { crate::detach::look(self); }
                if others { crate::manage::listed(self); crate::emulator::view::listed(self); }
                changed
            }
            Msg::Looked(port, dev, list) => {
                if self.selected == Some(port) { self.looking = false; }
                let dev = dev.map(|d| (port, d));
                match (list, dev) {
                    (Some(list), dev) => self.apply(Msg::Instances(list, dev)),
                    (None, Some((_, dev))) if self.selected == Some(port) => self.set_dev(dev),
                    _ => false,
                }
            }
            Msg::Done { port, cmd, mut res, quiet } => {
                if res.is_ok() && self.selected == Some(port) { self.remember(&cmd); }
                let refused = res.as_ref().is_err_and(|e| crate::manage::refused(e));
                if refused && self.selected == Some(port) { self.dev.lease = Some("busy".into()); }
                // Input lost to a simulator in trouble is not worth a line each: the cover over its screen says it.
                let told = !quiet || res.is_err() && !refused && self.backend.trouble(port).is_none();
                if cmd == "process-death" && self.selected == Some(port) { self.dev.rebuilt = Some(res.clone()); }
                if let (Some(level), true) = (cmd.strip_prefix("memory "), self.selected == Some(port)) {
                    self.dev.memory = Some(res.clone().map(|_| level.to_owned()));
                }
                let cmd = crate::emulator::view::done(self, port, cmd, &mut res, quiet);
                if told { self.log.push(LogLine { cmd, reply: res }); }
                if self.selected == Some(port) {
                    if quiet { self.next_poll = self.next_poll.min(self.now + ASK_SECS); }
                    self.burst_until = self.now + FOLLOW_SECS;
                    self.next_follow = self.now;
                    self.refresh_view();
                }
                told || refused
            }
            Msg::Tree(port, res, dev) => {
                let mut changed = self.selected == Some(port) && !matches!(res, Ok(None));
                if self.selected == Some(port) {
                    if let Some(dev) = dev { changed |= self.set_dev(dev); }
                    match res {
                        Ok(None) => {}
                        Ok(t) => { self.tree = t; crate::inspect::tree_changed(self); }
                        Err(e) => { self.fault(Some(port), "ui tree", e); }
                    }
                    self.read_done();
                }
                changed
            }
            Msg::Shot(port, res) => {
                // A screenshot that a stream has overtaken is older than what is on screen.
                let changed = self.selected == Some(port) && self.stream.is_none() && match res {
                    Ok(s) if s.hash == self.shot_hash && self.shot.is_some() => false, // unchanged: keep the texture
                    Ok(s) => { self.shot_hash = s.hash; self.shot = Some(s.picture()); true }
                    Err(e) => self.fault(Some(port), "shot", e),
                };
                if self.selected == Some(port) { self.read_done(); }
                changed
            }
            Msg::Screen(link, surface, w, h) => {
                if !self.is_mine(&link) {
                    let Some((_, k)) = self.kept_of(&link) else { return false };
                    if let Some(s) = &mut k.stream { s.live = true; }
                    (k.hash, k.shot) = (0, Some((Picture::Live(surface), w, h)));
                    return true;
                }
                if let Some(s) = &mut self.stream { s.live = true; }
                self.shot_hash = 0;
                self.shot = Some((Picture::Live(surface), w, h));
                true
            }
            Msg::StreamEnd(link, why) => {
                if !self.is_mine(&link) {
                    let retry = self.now + STREAM_RETRY_SECS;
                    let Some((port, k)) = self.kept_of(&link) else { return false };
                    k.stream = None;
                    let quiet = k.dev.still() || k.dev.empty.is_some();
                    if !why.is_empty() { k.retry = if quiet { 0.0 } else { retry }; }
                    if why.is_empty() { self.refresh_instances(); return false; }
                    return !quiet && self.stream_failed(port, why);
                }
                self.stream = None;
                // It has quit: the list says so.
                if why.is_empty() { self.refresh_instances(); return false; }
                self.stream_retry = self.now + STREAM_RETRY_SECS;
                // Locked or closed before the first frame came: no failure. It is opened again when the app is back.
                if self.dev.still() || self.dev.empty.is_some() { self.stream_retry = 0.0; self.refresh_view(); return false; }
                let told = self.selected.is_some_and(|p| self.stream_failed(p, why));
                self.refresh_view();
                told
            }
            Msg::At(port, res) if self.selected == Some(port) => { match res {
                Ok((id, path)) => {
                    for p in &path { self.collapsed.remove(p); }
                    self.picked = Some(id);
                    (self.tab, self.panel) = (Tab::Inspect, true);
                    // The node may be newer than the tree on hand.
                    if self.picked_node().is_none() { self.refresh_view(); }
                    crate::inspect::sync(self);
                }
                Err(e) => self.log.push(LogLine { cmd: "ui at".into(), reply: Err(e) }),
            } true }
            Msg::At(..) => false,
            Msg::Beside(port, dev, shot) => self.looked_beside(port, dev, shot),
            Msg::Presets(port, res) => {
                match res {
                    Ok(r) => { self.presets.insert(port, parse_presets(&r)); }
                    Err(_) => { self.presets.remove(&port); } // asked again with the next change
                }
                true
            }
            Msg::Then(done) => done(self),
            Msg::Skins(res) => {
                match res {
                    Ok(list) => self.skins = list,
                    Err(e) => self.log.push(LogLine { cmd: "apksim skin list".into(), reply: Err(e) }),
                }
                self.load_skins();
                true
            }
            Msg::SkinPicture(name, turn, res) => {
                match res {
                    Ok(p) => { self.skin_pictures.insert((name, turn), Some(Pixels::from_rgba(p.w, p.h, p.rgba))); }
                    Err(e) => self.log.push(LogLine { cmd: format!("apksim skin export {name}"), reply: Err(e) }),
                }
                true
            }
        };
        let changed = self.check_trouble() | self.check_beside() | changed;
        let extra = self.log.len().saturating_sub(200);
        self.log.drain(..extra);
        changed
    }

    /// Logs, once for each instance, that its frames do not come. True when it did.
    fn stream_failed(&mut self, port: u16, why: String) -> bool {
        let told = self.backend.trouble(port).is_none() && self.stream_told.insert(port);
        if told { self.log.push(LogLine { cmd: "frames".into(), reply: Err(format!("{why}; polling screenshots instead")) }); }
        told
    }

    /// The device profile of a running instance: what it reports, or before that, was launched as.
    pub fn device_of<'a>(&'a self, i: &'a Instance) -> &'a str {
        let dev = if self.selected == Some(i.port) { Some(&self.dev) } else { self.stash.get(&i.port).map(|s| &s.dev) };
        dev.and_then(|d| d.device.as_deref()).unwrap_or(&i.device)
    }

    /// Notes a setting the instance accepted, so its control reads as selected at once. The `info`
    /// read after it has the last word.
    fn remember(&mut self, cmd: &str) {
        let mut w = cmd.split_whitespace();
        let (verb, arg) = (w.next().unwrap_or(""), w.next().map(str::to_owned));
        match verb {
            "appearance" => self.dev.dark = arg.map(|a| a == "dark"),
            "device" => self.dev.device = arg,
            "fontscale" => self.dev.font = arg,
            "locale" => self.dev.locale = arg,
            "animscale" => self.dev.anim = arg,
            // Gone at once, so that a second click cannot answer the request after it unseen.
            "permission" if matches!(arg.as_deref(), Some("allow" | "deny")) => self.dev.waiting.clear(),
            "rotate" | "battery" | "location" => crate::emulator::view::remember(self, verb, cmd[verb.len()..].trim()),
            "lock" | "home" => self.dev.behind = Some(verb.to_owned()),
            "unlock" | "resume" => { self.dev.behind = None; self.start_stream(); }
            _ => {}
        }
    }

    /// The timer: look for instances, and without a stream keep the selected one's screen current.
    pub fn tick(&mut self, now: f64) -> bool {
        self.now = now;
        if !self.auto || !self.visible || now < self.next_poll { return false; }
        self.next_poll = now + 1.0;
        self.refresh_instances();
        crate::emulator::view::tick(self);
        self.sync_stage();
        self.look_beside();
        // Nothing else is asked of a simulator that does not answer.
        if self.trouble.is_some() { crate::manage::tick(self); return true; }
        if self.stream.is_none() {
            self.start_stream();
            // A covered app stays as it is: one picture will do.
            let shown = self.watched || self.on_show(Tab::Inspect);
            if shown && (!self.dev.still() || self.shot.is_none()) { self.refresh_view(); }
        }
        crate::inspect::tick(self);
        crate::manage::tick(self);
        crate::debug::tick(self);
        true
    }

    /// Returns when to look again, or `None` when nothing is due. With a stream: re-read the UI tree
    /// if frames have come since the last read. Without: after input, re-read the screen ten times a
    /// second until it has had time to settle.
    pub fn follow(&mut self, now: f64) -> Option<f64> {
        self.now = now;
        if let Some(s) = &self.stream {
            if !s.live || !s.link.dirty() { return None; }
            if now < self.next_tree { return Some(self.next_tree); }
            s.link.clear_dirty();
            let shown = self.on_show(Tab::Inspect) || self.picked.is_some() && self.panel;
            self.next_tree = now + if shown { TREE_SECS.0 } else { TREE_SECS.1 };
            self.refresh_view();
            return None;
        }
        if !self.watched || now >= self.burst_until { return None; }
        if now >= self.next_follow {
            self.next_follow = now + 0.1;
            self.refresh_view();
        }
        Some(self.next_follow)
    }

    /// The nodes the outline shows: everything below a collapsed node is skipped.
    #[cfg(test)]
    pub fn visible(&self) -> Vec<&Node> {
        let Some(t) = &self.tree else { return vec![] };
        crate::inspect::rows(t, &self.collapsed).into_iter().map(|i| &t.nodes[i as usize]).collect()
    }

    pub fn picked_node(&self) -> Option<&Node> {
        let id = self.picked.as_deref()?;
        self.tree.as_ref()?.nodes.iter().find(|n| n.id == id)
    }
}

/// `ui at X Y` answers `{"id":"c1977","path":["w1","v1",...,"c1977"],"node":{...}}`.
pub fn parse_at(raw: &str) -> Result<(String, Vec<String>), String> {
    let v: Value = serde_json::from_str(raw).map_err(|e| format!("ui at: {e}"))?;
    let id = v["id"].as_str().ok_or("nothing at that point")?.to_owned();
    let path = v["path"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect();
    Ok((id, path))
}
