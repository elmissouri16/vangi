//! The item in the Mac's menu bar: the running simulators, the last APKs, and the way back to the console, which
//! may be closed while the app goes on. Nothing is read for it until its menu is opened.

use rune::{App, AppHandle, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec, Tx};

use crate::manage::Leaving;
use crate::model::State;

pub struct Icon {
    tray: Tray,
    menu: Vec<TrayItem>,
    app: AppHandle<State>,
}

/// Puts the item in the menu bar. A run without windows, for a picture or a script, has none.
pub fn install(app: &App<State>) {
    if std::env::args().skip(1).any(|a| a.starts_with("--")) { return; }
    let to = app.handle();
    let spec = TraySpec::new("app.vangi", "Vangi", glyph()).tooltip("Android simulators").menu(menu(&State::default()))
        .menu_on_primary_click(true).accept_file_drops(true);
    let made = Tray::new(spec, move |event| match event {
        // The open menu is brought up to date in place.
        TrayEvent::MenuOpened => to.update(|s, _| { s.refresh_instances(); s.drain(); crate::emulator::getting::tick(s); sync(s); }),
        TrayEvent::Menu(id) => to.update(move |s, tx| act(s, &id, tx)),
        TrayEvent::FilesDropped(files) => to.update(move |s, tx| { s.open_apks(&files); console(s, tx); }),
        _ => {}
    });
    let to = app.handle();
    match made {
        Ok(tray) => app.handle().update(move |s, _| { s.icon = Some(Icon { tray, menu: vec![], app: to }); sync(s); }),
        Err(e) => eprintln!("no item in the menu bar: {e}"),
    }
}

/// Gives the item its menu when that has changed.
pub fn sync(s: &mut State) {
    if s.icon.is_none() { return; }
    let menu = menu(s);
    let Some(icon) = s.icon.as_mut().filter(|i| i.menu != menu) else { return };
    icon.tray.set_menu(menu.clone());
    icon.menu = menu;
}

/// Brings the console forward, also when it has been closed.
pub fn console(s: &State, tx: &mut Tx) {
    match &s.icon { Some(i) => i.app.open(), None => tx.focus_window("main") }
}

pub fn menu(s: &State) -> Vec<TrayItem> {
    let mut items: Vec<TrayItem> = s.instances.iter().map(|i| {
        let port = i.port;
        if let Some(Leaving::Going(_)) = s.manage.leaving.get(&i.pid) { return TrayItem::action("", format!("{} is quitting…", s.name_of(i))).enabled(false); }
        TrayItem::submenu(s.name_of(i), [
            TrayItem::action(format!("show:{port}"), "Show"),
            TrayItem::check(format!("own:{port}"), "In Its Own Window", s.detached.has(port)),
            TrayItem::Separator,
            TrayItem::action(format!("quit:{port}"), if i.emulated { "Quit This Emulator" } else { "Quit This Simulator" }),
        ])
    }).collect();
    if items.is_empty() { items.push(TrayItem::action("", "Nothing Is Running").enabled(false)); }
    if let Some(says) = crate::emulator::getting::told(s) { items.extend([TrayItem::Separator, TrayItem::action("loading", says)]); }
    let recent = s.manage.recent.iter().filter(|r| !r.missing)
        .map(|r| TrayItem::action(format!("launch:{}", r.path.display()), r.path.file_name().unwrap_or_default().to_string_lossy()));
    let mut launch: Vec<TrayItem> = recent.collect();
    if !launch.is_empty() { launch.push(TrayItem::Separator); }
    launch.push(TrayItem::action("choose", "Choose an APK…"));
    items.extend([
        TrayItem::Separator,
        TrayItem::submenu("Launch", launch),
        TrayItem::action("console", "Show the Console"),
        TrayItem::action("settings", "Settings…"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Vangi"),
    ]);
    items
}

fn act(s: &mut State, id: &str, tx: &mut Tx) {
    let (what, of) = id.split_once(':').unwrap_or((id, ""));
    // The menu may be older than the list.
    let inst = of.parse().ok().and_then(|p: u16| s.instances.iter().find(|i| i.port == p)).map(|i| (i.pid, i.port));
    match (what, inst) {
        ("show", Some((_, port))) => {
            s.select(port);
            if s.detached.has(port) { tx.focus_window(crate::detach::key(port)) } else { console(s, tx) }
        }
        ("own", Some((_, port))) if s.detached.has(port) => { crate::detach::attach(s, port); console(s, tx); }
        ("own", Some((_, port))) => crate::detach::detach(s, port, tx),
        ("quit", Some((pid, port))) => crate::manage::quit(s, pid, port),
        // What becomes of it is told in the console.
        ("launch", _) => { s.open_apks(&[of.into()]); console(s, tx); }
        ("choose", _) => { console(s, tx); s.choose_apk(true, tx); }
        ("loading", _) => crate::emulator::manager::open(s, tx),
        ("console", _) => console(s, tx),
        ("settings", _) => crate::prefs::open(s, tx),
        ("quit", _) if of.is_empty() => tx.request_quit(),
        _ => {}
    }
    sync(s);
}

/// The app's icon in outline, a phone with a prompt in it, for macOS to tint. 18 points, at one and two pixels each.
fn glyph() -> TrayIcon {
    TrayIcon::rgba(18, 18, drawn(1)).with_rgba(36, 36, drawn(2)).point_size(18.0, 18.0).template(true)
}

fn drawn(scale: u32) -> Vec<u8> {
    /// How far a point is from a line.
    fn line((x, y): (f32, f32), (ax, ay): (f32, f32), (bx, by): (f32, f32)) -> f32 {
        let (dx, dy) = (bx - ax, by - ay);
        let t = (((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (x - ax - t * dx).hypot(y - ay - t * dy)
    }
    let k = scale as f32;
    let n = 18 * scale;
    (0..n * n).flat_map(|i| {
        let (x, y) = (((i % n) as f32 + 0.5) / k, ((i / n) as f32 + 0.5) / k);
        // A box with round corners, 9 by 15: its lines run through the middle of a pixel at 1x.
        let (qx, qy) = ((x - 9.0).abs() - 4.5 + 2.4, (y - 9.0).abs() - 7.5 + 2.4);
        let frame = (qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - 2.4).abs();
        let prompt = line((x, y), (7.9, 6.7), (10.2, 9.0)).min(line((x, y), (10.2, 9.0), (7.9, 11.3)));
        let ink = (0.7 - frame.min(prompt)) * k + 0.5;
        [0, 0, 0, (ink.clamp(0.0, 1.0) * 255.0) as u8]
    }).collect()
}

#[cfg(test)]
mod tests;
