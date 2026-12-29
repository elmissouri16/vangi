//! What the menu bar and its shortcuts do, and APKs opened with the app or dropped on its window. All
//! shortcuts have Command in them: every other key goes to the device while its screen has the focus.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{App, MenuItem, Shortcut, Tx};

use crate::emulator::parts;
use crate::fold;
use crate::model::{Shot, State, Tab};

fn item(title: &str, menu: &str, id: &str, keys: &str, act: fn(&mut State, &mut Tx)) -> MenuItem<State> {
    let i = MenuItem::new(title, act).id(id).menu(menu);
    match keys.parse::<Shortcut>() { Ok(k) => i.key_equivalent(k), Err(_) => i }
}

/// One for a phone: the one whose window is in front, or the selected one.
fn phone(title: &str, menu: &str, id: &str, keys: &str, act: fn(&mut State, &mut Tx)) -> MenuItem<State> {
    let i = MenuItem::with_action(title, move |s: &mut State, tx: &mut Tx| { crate::detach::select_front(s); act(s, tx) }).id(id).menu(menu);
    match keys.parse::<Shortcut>() { Ok(k) => i.key_equivalent(k), Err(_) => i }
}

/// The same as a click on the tab: what it shows starts to be read.
pub(crate) fn show(s: &mut State, tab: Tab) {
    (s.tab, s.panel) = (tab, true);
    crate::inspect::sync(s);
    crate::manage::shown(s);
    crate::debug::sync(s);
}

/// Opens or closes the panel. Closed, nothing is read for it.
pub fn toggle_panel(s: &mut State) {
    if !s.panel { return show(s, s.tab); }
    s.panel = false;
    crate::debug::sync(s);
}

pub fn toggle_sidebar(s: &mut State) { s.sidebar = !s.sidebar; }

/// Folds the lower part of the sidebar away or opens it, and the sidebar with it.
fn toggle_launch(s: &mut State) {
    if s.sidebar { fold::toggle(s, fold::LAUNCH) } else { s.sidebar = true; fold::unfold(s, fold::LAUNCH); }
}

pub(crate) fn items() -> Vec<MenuItem<State>> {
    // Without a menu of its own it stands in the app's, under About.
    let settings = MenuItem::new("Settings…", crate::prefs::open).id("settings");
    vec![
        match "mod+,".parse::<Shortcut>() { Ok(k) => settings.key_equivalent(k), Err(_) => settings },
        item("Launch an APK…", "File", "launch", "mod+o", |s, tx| s.choose_apk(true, tx)),
        phone("Save Screenshot", "File", "screenshot", "mod+s", |s, _| s.save_screen()),
        // A text field uses this chord itself: to delete to the start of the line.
        phone("Back", "Device", "back", "mod+backspace", |s, _| s.send("back")).keys_first(),
        phone("Home", "Device", "home", "mod+shift+h", |s, _| s.send("home")),
        phone("Return to the App", "Device", "resume", "mod+shift+u", |s, _| s.send(if s.dev.behind.as_deref() == Some("lock") { "unlock" } else { "resume" })),
        phone("Restart the App", "Device", "restart", "mod+r", |s, _| s.send("restart")),
        MenuItem::separator().menu("Device"),
        item("Next Simulator", "Device", "next", "mod+shift+]", |s, _| s.step(1)),
        item("Previous Simulator", "Device", "previous", "mod+shift+[", |s, _| s.step(-1)),
        item("Sidebar", "View", "sidebar", "mod+alt+s", |s, _| toggle_sidebar(s)),
        item("Launch Options", "View", "launcher", "mod+alt+l", |s, _| toggle_launch(s)),
        item("Controls", "View", "panel", "mod+alt+i", |s, _| toggle_panel(s)),
        MenuItem::separator().menu("View"),
        item("All Simulators at Once", "View", "all", "mod+shift+a", |s, _| if s.stage.len() > 1 { s.show_one() } else { s.show_all() }),
        phone("Screen in Its Own Window", "View", "detach", "mod+shift+d", crate::detach::toggle),
        MenuItem::separator().menu("View"),
        item("Android Versions and Devices…", "View", "android", "mod+alt+a", crate::emulator::manager::open),
        MenuItem::separator().menu("View"),
        item("Device", "View", "tab-1", "mod+1", |s, _| show(s, Tab::Device)),
        item("App", "View", "tab-2", "mod+2", |s, _| show(s, Tab::App)),
        item("Inspector", "View", "tab-3", "mod+3", |s, _| show(s, Tab::Inspect)),
        item("Debug", "View", "tab-4", "mod+4", |s, _| show(s, Tab::Debug)),
        item("Log", "View", "tab-5", "mod+5", |s, _| show(s, Tab::Log)),
        item("Licences", "Help", "licences", "", |s, _| match crate::ctl::licences() {
            Some(dir) => { std::process::Command::new("/usr/bin/open").arg(dir).status().ok(); }
            None => s.note = Some(Err("Only the packed app has the licences with it.".into())),
        }),
    ]
}

/// Adds the menus, and takes the APKs that Finder opens with this app.
pub fn install(app: App<State>) -> App<State> {
    items().into_iter().fold(app, App::menu_item).on_open_files(|s, files, _| s.open_apks(files))
}

/// An app, in one file or in several.
fn is_app(p: &Path) -> bool { p.extension().is_some_and(|e| e.eq_ignore_ascii_case("apk")) || parts::is_kind(p) }

/// `apksim-2026-12-28-140501.png` in UTC, as apksim names its own but for the zone.
fn name(at: SystemTime) -> String {
    let secs = at.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    let (days, s) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Days to a date: Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let (d, m) = (doy - (153 * mp + 2) / 5 + 1, if mp < 10 { mp + 3 } else { mp - 9 });
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("apksim-{y}-{m:02}-{d:02}-{:02}{:02}{:02}.png", s / 3600, s / 60 % 60, s % 60)
}

/// Writes it to the last byte: what fails only when the writers are dropped, as on a full disk, nobody hears of.
fn encode(shot: &Shot, to: impl std::io::Write) -> Result<(), String> {
    let mut to = std::io::BufWriter::new(to);
    let mut enc = png::Encoder::new(&mut to, shot.w, shot.h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().and_then(|mut w| { w.write_image_data(&shot.rgba)?; w.finish() }).map_err(|e| e.to_string())?;
    to.flush().map_err(|e| e.to_string())
}

/// A new file: two in one second do not overwrite each other.
fn write_png(shot: &Shot, dir: &Path) -> Result<PathBuf, String> {
    let say = |e: std::io::Error| format!("{}: {e}", dir.display());
    std::fs::create_dir_all(dir).map_err(say)?;
    let first = name(SystemTime::now());
    let stem = first.trim_end_matches(".png");
    for n in 1..100 {
        let path = dir.join(if n == 1 { first.clone() } else { format!("{stem}-{n}.png") });
        let file = match std::fs::File::create_new(&path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(say(e)),
        };
        // Half a picture is of no use.
        if let Err(e) = encode(shot, file) { std::fs::remove_file(&path).ok(); return Err(e); }
        return Ok(path);
    }
    Err(format!("{}: too many screenshots at once", dir.display()))
}

impl State {
    /// Launches what was opened with the app or dropped on it.
    pub fn open_apks(&mut self, files: &[PathBuf]) {
        let (apks, other): (Vec<_>, Vec<_>) = files.iter().partition(|f| is_app(f));
        for a in &apks { self.apk = Some(a.to_path_buf()); self.launch(); }
        if let (true, Some(f)) = (apks.is_empty(), other.first()) {
            let more = if f.extension().is_some_and(|e| e.eq_ignore_ascii_case("aab")) { ". An .aab is for the Play Store; bundletool makes an .apks from it" } else { "" };
            self.note = Some(Err(format!("Not an APK: {}{more}", f.file_name().unwrap_or_default().to_string_lossy())));
        }
    }

    /// Selects the simulator `by` places further down the list, going round.
    pub fn step(&mut self, by: isize) {
        let n = self.instances.len() as isize;
        let Some(at) = self.instances.iter().position(|i| Some(i.port) == self.selected) else { return };
        let port = self.instances[(at as isize + by).rem_euclid(n) as usize].port;
        self.select(port);
    }

    /// Saves the screen as a picture where apksim's own window puts its screenshots.
    pub fn save_screen(&mut self) {
        let Some(inst) = self.current().cloned() else { return };
        self.background(move |b| {
            let dir = b.state().ok_or("no folder for screenshots")?.join("screenshots");
            write_png(&b.screenshot(&inst)?, &dir)
        }, |s, saved| { s.saved = Some(saved); true });
    }
}

#[cfg(test)]
mod tests;
