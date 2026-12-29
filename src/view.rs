//! The window: running simulators on the left, the live screen in the middle, and the controls,
//! UI tree and command log on the right.

use rune::tok::{self, TextStyle, Theme, radius, space, type_};
use rune::{ChromeInsets, Color, Cx, Drag, El, KeyEvent, MagnifyEvent, Phase, ScrollSpec, SurfaceFit, Tx, WheelEvent, col, el, row, text};

use crate::beside::Phone;
use crate::fold;
use crate::model::{Instance, LogLine, Picture, State, Tab, key_commands};
use crate::ui::{BESIDE, CLOSE, DETACH, LEFT_SIDE, NOTE, RIGHT_SIDE, Ui};

const SIDEBAR: f32 = 272.0;
const PANEL: f32 = 380.0;
/// The band across the top that moves the window, with macOS's window buttons in its left end.
pub const BAND: f32 = 44.0;
/// The most a screen is drawn at.
const FIT: (f32, f32) = (900.0, 1000.0);
/// Between the simulators on the stage, and the line under each.
const GAP: f32 = 20.0;
const CAPTION: f32 = 24.0;
/// What a skin, or without one the plain border, may add to that.
pub(crate) const BORDER: f32 = 8.0;
/// How wide the buttons under the screen are in one row.
const NAV_W: f32 = 406.0;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let ui = Ui { t: tok::theme(dark), dark };
    let chrome = cx.chrome_insets();
    let room = cx.layout_size("stage");
    row().w_full().h_full().fill(ui.t.bg)
        .children(s.sidebar.then(|| sidebar(s, ui).key("sidebar")))
        .child(col().key("middle").grow(1.0).h_full().min_w(0.0)
            .child(band(s, ui, chrome))
            .child(stage(s, ui, room)))
        .children(s.panel.then(|| el().key("edge").w(1.0).h_full().fill(ui.t.separator)))
        .children(s.panel.then(|| panel(s, ui).key("panel")))
        .on_drop_files(|s: &mut State, files: &[std::path::PathBuf], _: &mut Tx| { s.dropping = false; s.open_apks(files); })
        .on_drop_hover(|s: &mut State, over: bool, _: &mut Tx| s.dropping = over)
}

/// The top of the middle column. It has the way back to the sidebar, which has it itself while it is open.
fn band(s: &State, ui: Ui, chrome: ChromeInsets) -> El {
    row().key("band").w_full().h(BAND).pl(if s.sidebar { 9.0 } else { chrome.leading.max(9.0) + 9.0 }).pr(9.0).gap(4.0).center_y().window_drag()
        .children((!s.sidebar).then(|| sidebar_button(ui)))
        .child(el().grow(1.0))
        .children(if s.sidebar { None } else { crate::emulator::getting::pill(s, ui) })
        .child(ui.glyph("toggle-panel", &RIGHT_SIDE, if s.panel { "Hide the controls" } else { "Show the controls" }, ui.t.text_secondary, crate::menu::toggle_panel))
}

fn sidebar_button(ui: Ui) -> El { ui.glyph("toggle-sidebar", &LEFT_SIDE, "Show or hide the simulators", ui.t.text_secondary, crate::menu::toggle_sidebar) }

/// A small button, lit while it is `on`.
pub(crate) fn chip(t: Theme, dark: bool, key: String, label: &str, on: bool, press: impl Fn(&mut State) + 'static) -> El {
    let ui = Ui { t, dark };
    let b = ui.button(key, label, press).checked(on);
    if on { b.fill(ui.accent().alpha(0.3)) } else { b }
}

/// `RECORD_AUDIO` or `com.example.permission.READ_THINGS` in words.
pub(crate) fn plain(permission: &str) -> String {
    let words = permission.rsplit('.').next().unwrap_or(permission).to_lowercase().replace('_', " ");
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

// ── sidebar ────────────────────────────────────────────────────────────────

fn sidebar(s: &State, ui: Ui) -> El {
    // Those in their own windows are not the stage's.
    let several = s.instances.len() > s.detached.len() + 1;
    let all = s.stage.len() > 1;
    let open = !s.folded.contains(fold::SIMULATORS);
    let side = if !open { (!s.instances.is_empty()).then(|| text(s.instances.len().to_string()).key("how-many").font(NOTE).color(ui.t.text_secondary).pr(space::S2)) } else { several.then(|| ui.button("stage-all", if all { "Show One" } else { "Show All" }, move |s| if all { s.show_one() } else { s.show_all() })) };
    let mut list = col().w_full().gap(2.0);
    for i in s.instances.iter().filter(|_| open) { list = list.child(instance(s, i, several, ui)).children(crate::manage::row_note(s, i, ui)); }
    if s.instances.is_empty() && open { list = list.child(ui.note("none-running", "Nothing is running yet.").px(space::S2).py(6.0)); }
    list = list.children(crate::emulator::view::sidebar(s, ui));
    col().w(SIDEBAR).h_full().fill(ui.t.card)
        .child(row().w_full().h(BAND).pr(9.0).center_y().window_drag().child(el().grow(1.0)).child(sidebar_button(ui)))
        .child(col().w_full().px(space::S2).gap(space::S1).grow(1.0).shrink().min_h(0.0)
            .child(fold::part(s, ui, fold::SIMULATORS, "Running", side))
            .child(list.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0)))
        .children(crate::emulator::getting::aside(s, ui))
        .child(crate::manage::launcher(s, ui))
}

fn instance(s: &State, i: &Instance, several: bool, ui: Ui) -> El {
    let t = ui.t;
    let port = i.port;
    let (on, staged, out) = (s.selected == Some(port), s.stage.contains(&port), s.detached.has(port));
    let name = s.name_of(i);
    // What it runs in comes first and stands out, for the two behave differently.
    let kind = if i.emulated { "Emulator" } else { "apksim" };
    let sub = if i.emulated { crate::emulator::view::under(s, i) } else if i.owner.is_empty() { s.device_of(i).to_owned() } else { format!("{} · {}", s.device_of(i), i.owner) };
    let more = if i.emulated { "Google’s Android Emulator".into() } else if i.owner.is_empty() { format!("apksim, port {port}") } else { format!("apksim, port {port}, started by {}", i.owner) };
    let trouble = s.phone(port).is_some_and(|p| p.trouble.is_some());
    // The only one on the stage stays there, so it has no switch for that.
    let beside = (!out && several && (!staged || s.stage.len() > 1)).then(|| ui.glyph(format!("beside-{port}"), &BESIDE, if staged { "Take off the stage" } else { "Show beside the others" },
        if staged { ui.accent() } else { t.text_secondary }, move |s| if s.stage.contains(&port) { s.take_away(port) } else { s.show_beside(port) }).checked(staged));
    let back = out.then(|| ui.glyph(format!("back-{port}"), &DETACH, "In its own window. Bring it back", ui.accent(), move |s| crate::detach::attach(s, port)).checked(true));
    row().key(format!("inst-{port}")).role("button").label(name.clone()).checked(on).focusable(true)
        .w_full().h(46.0).pl(10.0).pr(6.0).gap(10.0).center_y().radius(radius::MD)
        .fill(if on { ui.accent().alpha(0.2) } else { Color::TRANSPARENT }).hover(t.hover).press(t.press)
        .child(el().size(8.0, 8.0).radius(4.0).fill(if trouble { ui.warn() } else { tok::accent(4, ui.dark) }))
        .child(col().grow(1.0).shrink().min_w(0.0).gap(1.0)
            .child(text(name.clone()).font(type_::BODY).color(t.text).truncate_middle().help_when_truncated(name))
            .child(row().key(format!("kind-{port}")).w_full().help(more).child(text(kind).font(TextStyle::new(12.0, 500.0)).color(t.text))
                .child(text(format!(" · {sub}")).font(NOTE).color(t.text_secondary).shrink().min_w(0.0).truncate())))
        .child(row().gap(0.0).center_y().children(beside).children(back).child(crate::manage::row_end(s, i, ui)))
        // A second press on one with its own window brings that forward.
        .on_press(move |s: &mut State, tx: &mut Tx| if s.selected == Some(port) && s.detached.has(port) { tx.focus_window(crate::detach::key(port)) } else { s.select(port) })
}

// ── the screens ────────────────────────────────────────────────────────────

/// Where one of several stands on the stage, with its line under it, and how large its screen may be.
#[derive(Clone, Copy, Debug)]
struct Place { x: f32, y: f32, w: f32, h: f32, fit: (f32, f32) }

/// Places screens of these sizes in `room`, as large as they go there, and how much of it they take. Each gets the same area, so
/// that none looks small beside another: a phone that is turned, a tablet or a watch has another shape, but no more of the stage.
fn places(sizes: &[(f32, f32)], room: (f32, f32)) -> (Vec<Place>, (f32, f32)) {
    const UNDER: f32 = 8.0 + CAPTION;
    // The only one may be in its own window.
    if sizes.is_empty() { return (vec![], (0.0, 0.0)); }
    // Their shapes, at an area of one.
    let shapes: Vec<(f32, f32)> = sizes.iter().map(|(x, y)| { let k = (x.max(1.0) * y.max(1.0)).sqrt(); (x.max(1.0) / k, y.max(1.0) / k) }).collect();
    let tallest = |row: &[(f32, f32)]| row.iter().fold(0.0, |m: f32, u| m.max(u.1));
    let most = shapes.iter().map(|u| (FIT.0 / u.0).min(FIT.1 / u.1)).fold(f32::MAX, f32::min);
    let least = shapes.iter().map(|u| 80.0 / u.0.min(u.1)).fold(0.0, f32::max);
    let large = |cols: usize| {
        let rows = shapes.chunks(cols);
        let high = (room.1 - (rows.len() - 1) as f32 * GAP - rows.len() as f32 * (UNDER + 2.0 * BORDER)) / rows.clone().map(tallest).sum::<f32>();
        rows.map(|r| (room.0 - (r.len() - 1) as f32 * GAP - r.len() as f32 * 2.0 * BORDER) / r.iter().map(|u| u.0).sum::<f32>()).fold(high, f32::min)
    };
    let (cols, k) = (1..=shapes.len()).map(|c| (c, large(c))).fold((1, 0.0), |best, c| if c.1 > best.1 * 1.001 { c } else { best });
    let k = k.min(most).max(least);
    let width = |r: &[Place]| r.iter().map(|p| p.w).sum::<f32>() + (r.len() - 1) as f32 * GAP;
    let (mut all, mut wide, mut y) = (vec![], 0.0f32, 0.0);
    for row in shapes.chunks(cols) {
        let h = (tallest(row) * k + 2.0 * BORDER).ceil();
        let mut of: Vec<Place> = row.iter().map(|u| Place { x: 0.0, y, w: (u.0 * k + 2.0 * BORDER).ceil(), h, fit: (u.0 * k, u.1 * k) }).collect();
        // A name needs more than a narrow screen, where there is room.
        let spare = ((room.0 - width(&of)) / row.len() as f32).max(0.0).floor();
        for p in &mut of { p.w += spare.min((156.0 - p.w).max(16.0)); }
        wide = wide.max(width(&of));
        y += h + UNDER + GAP;
        all.push(of);
    }
    for row in &mut all {
        let mut x = ((wide - width(row)) / 2.0).floor();
        for p in row { p.x = x; x += p.w + GAP; }
    }
    (all.concat(), (wide, (y - GAP).max(0.0)))
}

/// `room`: what the stage has in the window, once that is known.
fn stage(s: &State, ui: Ui, room: Option<[f32; 2]>) -> El {
    let (t, dark) = (ui.t, ui.dark);
    let [room_w, room_h] = room.unwrap_or([1160.0, 676.0]);
    let stage = col().key("stage").w_full().grow(1.0).shrink().min_h(0.0).center();
    if s.dropping {
        let accent = ui.accent();
        return stage.padding(16.0).child(col().key("drop").w_full().h_full().center().gap(6.0).radius(radius::MD).fill(accent.alpha(0.12)).border(2.0, accent)
            .child(text("Drop an APK to launch it").font(type_::TITLE.lh(20.0)).color(t.text)));
    }
    // In the panel, when that is open.
    let banner = if s.panel { None } else { crate::manage::banner(s, ui).map(|b| b.max_w((room_w - 32.0).min(420.0))) };
    // In the sidebar, when that is open.
    let note = if s.sidebar { None } else { s.note.as_ref() }.map(|n| {
        let (says, ink) = match n { Ok(m) => (m, t.text_secondary), Err(e) => (e, ui.warn()) };
        text(says.clone()).key("note").font(NOTE).color(ink).max_w((room_w - 32.0).min(560.0)).truncate().help_when_truncated(says.clone())
    });
    let phones: Vec<Phone> = s.stage.iter().filter_map(|p| s.phone(*p)).collect();
    // The selected one, if it has its own window.
    let out = s.selected.filter(|p| s.detached.has(*p));
    if phones.is_empty() && out.is_none() || matches!(phones[..], [Phone { on: true, shot: None, .. }]) {
        return stage.gap(16.0).children(banner).child(waiting(s, ui, room_w - 32.0)).children(note);
    }
    // Narrow, the buttons under the screens take two rows. They, the line under them and the gaps are what the screens leave free.
    let under = if room_w < NAV_W + 16.0 { 118.0 } else { 84.0 } + if banner.is_some() { 132.0 } else { 0.0 };
    let free = (room_w - 24.0, room_h - under);
    let sizes: Vec<(f32, f32)> = phones.iter().map(|p| match (s.skin_on(*p), p.shot) {
        (Some((skin, _)), _) => (skin.frame.0 as f32, skin.frame.1 as f32),
        (_, Some((_, w, h))) => (*w as f32, *h as f32),
        _ => (1080.0, 2340.0),
    }).collect();
    let several = phones.len() > 1;
    let (places, (w, h)) = places(&sizes, free);
    // One element for each, wherever it stands, so that a press which selects one goes on as a touch.
    let grid = if let (true, Some(port)) = (phones.is_empty(), out) { away(s, ui, port, room_w - 32.0) } else { el().key("phones").size(w, h)
        .children(phones.iter().zip(places).map(|(p, at)| {
            let body = device(s, ui, *p, at.fit).unwrap_or_else(|| blank(p, ui, at.fit));
            col().key(format!("phone-{}", p.port)).absolute(at.x, at.y).w(at.w).items_center().gap(8.0).child(el().h(at.h).center().child(body)).child(caption(s, p, several, ui))
        })) };
    let nav = row().key("nav").max_w(room_w - 16.0).flex_wrap().justify_center().gap(8.0)
        .child(chip(t, dark, "nav-back".into(), "Back", false, |s| s.send("back")))
        .child(chip(t, dark, "nav-home".into(), "Home", s.dev.behind.as_deref() == Some("home"), |s| s.send("home")))
        .children(if s.emulated() { vec![chip(t, dark, "nav-recents".into(), "Recents", false, |s| s.send("recents")),
            chip(t, dark, "nav-rotate".into(), "Rotate", s.dev.turn.is_some_and(|n| n > 0), |s| s.send(if s.dev.turn == Some(0) { "rotate left" } else { "rotate upright" }))] } else { vec![
            chip(t, dark, "nav-resume".into(), "Resume", false, |s| s.send("resume")),
            chip(t, dark, "nav-restart".into(), "Restart", false, |s| s.send("restart")),
            chip(t, dark, "nav-pick".into(), "Pick", s.pick_mode, |s| s.pick_mode = !s.pick_mode)] })
        // Under each screen when it is not clear which one this would be.
        .children((!several && out.is_none()).then(|| chip(t, dark, "nav-detach".into(), "Detach", false, |_| {}).on_press(crate::detach::toggle)));
    let whose = || s.selected.map_or_else(|| "the marked one".into(), |p| s.name(p));
    let hint = if s.pick_mode { "Click an element to inspect it".into() }
        else if out.is_some() { format!("The controls are for {}, in its own window", whose()) }
        else if several { format!("The controls are for {}", whose()) }
        else { "Click, hold, drag, scroll or pinch · click, then type".into() };
    stage.gap(12.0).children(banner).child(grid).child(nav)
        .child(match &s.saved {
            None if note.is_some() => el().children(note),
            None if phones.is_empty() && !s.pick_mode => el(),
            None => text(hint).key("hint").font(NOTE).color(t.text_secondary).max_w(room_w - 16.0).truncate(),
            Some(Ok(path)) => {
                let (name, path) = (path.file_name().unwrap_or_default().to_string_lossy().into_owned(), path.clone());
                row().key("saved").gap(8.0).center_y()
                    .child(text(format!("Saved {name}")).font(NOTE).color(t.text_secondary))
                    .child(text("Show").key("saved-show").role("button").focusable(true).font(type_::LABEL).color(ui.accent())
                        .on_press(move |s: &mut State, tx: &mut Tx| s.saved = tx.reveal_path(&path).err().map(|e| Err(e.to_string()))))
            }
            Some(Err(e)) => text(format!("Screenshot not saved: {e}")).key("saved-failed").max_w((room_w - 16.0).min(420.0)).wrap().font(NOTE).color(ui.warn()),
        })
}

/// The line under a screen: whose it is. With several, the selected one's is lit, and each can be put away or have
/// its own window.
fn caption(s: &State, p: &Phone, several: bool, ui: Ui) -> El {
    let port = p.port;
    let name = s.name(port);
    let alone = !several && p.on;
    let size = p.shot.filter(|_| alone).map(|(_, w, h)| format!(" · {w}×{h} px")).unwrap_or_default();
    let activity = s.tree.as_ref().filter(|t| alone && !t.activity.is_empty()).map(|t| format!(" · {}", t.activity.rsplit('.').next().unwrap_or(""))).unwrap_or_default();
    let lit = several && p.on;
    row().key(format!("caption-{port}")).h(CAPTION).max_w_full().pl(10.0).pr(if alone { 10.0 } else { 0.0 }).gap(2.0).center_y().radius(CAPTION / 2.0)
        .fill(if lit { ui.accent().alpha(0.2) } else { Color::TRANSPARENT })
        .child(text(format!("{name}{size}{activity}")).font(NOTE).color(if lit { ui.t.text } else { ui.t.text_secondary }).shrink().min_w(0.0).truncate_middle())
        .children((!alone).then(|| ui.glyph(format!("detach-{port}"), &DETACH, "Move to its own window", ui.t.text_secondary, |_| {})
            .on_press(move |s: &mut State, tx: &mut Tx| crate::detach::detach(s, port, tx)).size(CAPTION, CAPTION).radius(CAPTION / 2.0)))
        .children(several.then(|| ui.glyph(format!("away-{port}"), &CLOSE, "Take off the stage", ui.t.text_secondary, move |s| s.take_away(port)).size(CAPTION, CAPTION).radius(CAPTION / 2.0)))
        .on_press(move |s: &mut State| s.select(port))
}

/// Stands where a screen will be.
pub(crate) fn blank(p: &Phone, ui: Ui, fit: (f32, f32)) -> El {
    let port = p.port;
    let (title, more) = p.trouble.map_or(("Waiting for the first frame…", ""), |w| (w.title(), w.detail()));
    col().key("screen").size((fit.1 * 0.46).min(fit.0) + 2.0 * BORDER, fit.1 + 2.0 * BORDER).padding(16.0).gap(6.0).center().radius(30.0).fill(ui.t.card)
        .child(text(title).w_full().wrap().align(rune::Align::Center).font(type_::LABEL).color(ui.t.text))
        .children((!more.is_empty()).then(|| text(more.to_owned()).w_full().wrap().align(rune::Align::Center).font(NOTE).color(ui.t.text_secondary)))
        .on_press(move |s: &mut State| s.select(port))
}

/// Stands on an empty stage while the selected one has its own window.
fn away(s: &State, ui: Ui, port: u16, w: f32) -> El {
    let Ui { t, dark } = ui;
    col().key("away").items_center().gap(12.0).py(48.0)
        .child(text(format!("{} is in its own window", s.name(port))).max_w(w).wrap().align(rune::Align::Center).font(type_::TITLE.lh(20.0)).color(t.text))
        .child(row().gap(8.0)
            .child(chip(t, dark, "away-show".into(), "Show It", false, |_| {}).on_press(move |_: &mut State, tx: &mut Tx| tx.focus_window(crate::detach::key(port))))
            .child(chip(t, dark, "away-back".into(), "Bring It Back", false, move |s| crate::detach::attach(s, port))))
}

/// What there is to say when there is no picture, in lines of `w` at most.
pub(crate) fn waiting(s: &State, ui: Ui, w: f32) -> El {
    let t = ui.t;
    match (s.current(), &s.trouble) {
        (None, _) => empty(s, ui),
        (_, Some(why)) => col().key("trouble").w(w.min(360.0)).items_center().gap(8.0)
            .child(text(why.title()).font(type_::TITLE.lh(20.0)).color(t.text))
            .child(text(why.detail().to_owned()).w_full().wrap().align(rune::Align::Center).font(type_::BODY).color(t.text_secondary)),
        _ => text("Waiting for the first frame…").font(type_::BODY).color(t.text_secondary),
    }
}

/// A simulator's screen in its frame, as large as `fit` allows, once there is a picture of it.
pub(crate) fn device(s: &State, ui: Ui, p: Phone, fit: (f32, f32)) -> Option<El> {
    let (t, dark, port, dev) = (ui.t, ui.dark, p.port, p.dev);
    let (picture, w, h) = p.shot?;
    // With a skin on, its picture is what has to fit.
    let skin = s.skin_on(p);
    let k = match skin {
        Some((skin, _)) => ((fit.0 + 2.0 * BORDER) / skin.frame.0 as f32).min((fit.1 + 2.0 * BORDER) / skin.frame.1 as f32),
        None => (fit.0 / *w as f32).min(fit.1 / *h as f32),
    };
    let (fw, fh) = (*w as f32 * k, *h as f32 * k);
    let corner = match skin {
        Some((skin, _)) => skin.corners as f32 * k,
        None if dev.round => fw.min(fh) / 2.0,
        None => 22.0,
    };
    let size = (fw, fh);
    let screen = el().key("screen").label("Device screen").size(fw, fh).radius(corner);
    let screen = match picture {
        Picture::Still(p) => screen.pixels_fit(p, SurfaceFit::Fit),
        Picture::Live(s) => screen.native_surface(s, SurfaceFit::Fit),
    };
    let mut screen = screen.clip_rounded(corner)
        // The pointer is a finger, the wheel scrolls, and keys type (once clicked).
        .focusable(true).focus_on_press()
        .on_drag(move |s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let (at, size) = ((d.x, d.y), (d.w, d.h));
            match d.phase {
                // The first touch on one beside the selected one selects it as well.
                Phase::Down if s.selected != Some(port) => { s.select(port); s.press(at, size); }
                // With Option held there are two fingers, as in Android Studio.
                Phase::Down if d.press_mods().alt => s.press_two(at, size),
                Phase::Down => s.press(at, size),
                // Nothing the view reads changes: the frames show it. Polling needs the timer, though,
                // and two fingers are drawn.
                Phase::Move => { s.drag(at, size); if s.stream.is_some() && s.second.is_none() { tx.live_only(); } }
                Phase::Up if d.cancelled => s.cancel_touch(),
                Phase::Up => s.release((d.start_x, d.start_y), at, size),
            }
        })
        // As with a drag, the frames show it.
        .on_wheel(move |s: &mut State, e: WheelEvent, tx: &mut Tx| {
            s.wheel_over(port, (e.x, e.y), e.dy, size);
            if s.phone(port).is_some_and(|p| matches!(p.shot, Some((Picture::Live(_), ..)))) { tx.live_only(); }
            true
        })
        .on_magnify(move |s: &mut State, e: MagnifyEvent, _: &mut Tx| { s.select(port); s.magnify(&e, size) })
        // In its own window what is typed is for it, whichever has been selected since.
        .on_key(move |s: &mut State, k: &KeyEvent, tx: &mut Tx| {
            if s.detached.has(port) && (!key_commands(k).is_empty() || crate::emulator::view::shortcut(k)) { s.select(port); }
            s.key(k) || crate::emulator::view::key(s, k, tx)
        });
    if let (true, Some((_, a)), Some(b)) = (p.on, s.touch, s.second) {
        for (key, p) in [("finger-1", a), ("finger-2", b)] {
            screen = screen.child(el().key(key).absolute(p.0 as f32 * k - 11.0, p.1 as f32 * k - 11.0).size(22.0, 22.0).radius(11.0)
                .fill(Color::WHITE.alpha(0.45)).border(1.5, Color::BLACK.alpha(0.55)));
        }
    }
    if let (true, Some(n), Some(tree)) = (p.on, s.picked_node(), &s.tree) {
        let (dw, dh) = (tree.display.0.max(1) as f32, tree.display.1.max(1) as f32);
        let [l, tp, r, b] = n.bounds.map(|v| v as f32);
        let accent = tok::accent(0, dark);
        screen = screen.child(el().key("pick").absolute(l / dw * fw, tp / dh * fh)
            .size((r - l) / dw * fw, (b - tp) / dh * fh).fill(accent.alpha(0.25)).border(2.0, accent).radius(2.0));
    }
    // The last picture must not look alive when nothing answers behind it.
    if let Some(why) = p.trouble {
        screen = screen.child(col().key("trouble").label(why.title()).absolute(0.0, 0.0).size(fw, fh).center().gap(6.0).px(20.0)
            .fill(Color::BLACK.alpha(0.82)).on_press(move |s: &mut State| s.select(port))
            .child(text(why.title()).font(type_::TITLE.lh(20.0)).color(Color::WHITE))
            .child(text(why.detail().to_owned()).w_full().wrap().align(rune::Align::Center).font(type_::LABEL).color(Color::WHITE.alpha(0.7))));
    }
    else if dev.booting {
        screen = screen.child(col().key("booting").absolute(0.0, 0.0).size(fw, fh).center().gap(6.0).px(20.0).fill(Color::BLACK.alpha(0.82)).on_press(move |s: &mut State| s.select(port))
            .child(text("Android is starting…").font(type_::TITLE.lh(20.0)).color(Color::WHITE))
            .child(text("This can take a minute").font(type_::LABEL).color(Color::WHITE.alpha(0.7))));
    }
    // A headless apksim leaves the app's last frame up when it is locked or sent home.
    else if let Some(b) = &dev.behind {
        let locked = b == "lock";
        let title = if locked { "Locked" } else { "On the home screen" };
        screen = screen.child(col().key("behind").role("button").label(title).focusable(true).absolute(0.0, 0.0).size(fw, fh)
            .center().gap(6.0).fill(Color::BLACK.alpha(0.82))
            .child(text(title).font(type_::TITLE.lh(20.0)).color(Color::WHITE))
            .child(text(if locked { "Click to unlock" } else { "Click to return to the app" }).font(type_::LABEL).color(Color::WHITE.alpha(0.7)))
            .on_press(move |s: &mut State| { s.select(port); s.send(if locked { "unlock" } else { "resume" }); }));
    }
    // What `flutter run` leaves when it quits, and `am force-stop`: a black screen.
    else if dev.closed {
        screen = screen.child(col().key("closed").role("button").label("The app is closed").focusable(true).absolute(0.0, 0.0).size(fw, fh)
            .center().gap(6.0).fill(Color::BLACK.alpha(0.82))
            .child(text("The app is closed").font(type_::TITLE.lh(20.0)).color(Color::WHITE))
            .child(text("Click to open it").font(type_::LABEL).color(Color::WHITE.alpha(0.7)))
            .on_press(move |s: &mut State| { s.select(port); s.send("restart"); }));
    }
    // A headless apksim shows nothing of a permission request: the app just waits.
    else if !dev.waiting.is_empty() {
        let answer = |key: &'static str, label: &'static str, cmd: &'static str, fill: Color, ink: Color| el().key(key).role("button").label(label)
            .focusable(true).w_full().h(34.0).center().radius(radius::MD).fill(fill).hover(t.hover).press(t.press)
            .child(text(label).font(type_::LABEL).color(ink))
            .on_press(move |s: &mut State| { s.select(port); s.send(cmd); });
        let asks: Vec<String> = dev.waiting.iter().map(|p| plain(p)).collect();
        screen = screen.child(col().key("ask").label("Permission request").absolute(0.0, 0.0).size(fw, fh).center().fill(Color::BLACK.alpha(0.5))
            .on_press(move |s: &mut State| s.select(port)) // the app behind it gets no clicks
            .child(col().w((fw - 32.0).min(260.0)).padding(16.0).gap(8.0).items_center().radius(radius::MD).fill(t.card)
                .child(text("The app asks for").font(type_::LABEL).color(t.text_secondary))
                .child(text(asks.join(", ")).font(type_::TITLE.lh(20.0)).color(t.text))
                .child(answer("ask-allow", "Allow", "permission allow", tok::accent(0, dark), Color::WHITE))
                .child(answer("ask-deny", "Don\u{2019}t allow", "permission deny", t.control_off, t.text))));
    }
    Some(match skin {
        None => {
            let frame = el().padding(BORDER).radius(corner + BORDER).fill(t.card).child(screen);
            if p.on && s.stage.len() > 1 && !s.detached.has(port) { frame.border(2.0, ui.accent()) } else { frame }
        }
        // The picture goes over the screen: it has the camera, and a hole for the rest.
        Some((skin, picture)) => {
            let (w, h) = (skin.frame.0 as f32 * k, skin.frame.1 as f32 * k);
            el().key("skin").size(w, h)
                .child(screen.absolute(skin.screen[0] as f32 * k, skin.screen[1] as f32 * k))
                .child(el().absolute(0.0, 0.0).size(w, h).pixels_fit(picture, SurfaceFit::Stretch))
        }
    })
}

fn empty(s: &State, ui: Ui) -> El {
    let t = ui.t;
    let c = col().items_center().gap(8.0);
    if let Some(why) = &s.no_program {
        if why == crate::ctl::MISSING { return crate::emulator::getting::stage(s, ui); }
        return c.key("no-program").child(text("apksim was not found").font(type_::TITLE.lh(20.0)).color(t.text)).child(text(why.clone()).font(type_::BODY).color(t.text_secondary));
    }
    c.child(text("No running simulators").font(type_::TITLE.lh(20.0)).color(t.text))
        .child(text("Drop an APK here to start it, or choose one").font(type_::BODY).color(t.text_secondary))
        .child(row().pt(space::S1).child(ui.button("empty-choose", "Choose an APK…", |_| {}).on_press(|s: &mut State, tx: &mut Tx| s.choose_apk(true, tx))))
        .children(s.misplaced.then(|| ui.note("misplaced", "Move Vangi to your Applications folder first. Opened from anywhere else, it has to set itself up again every time.").w(360.0).wrap().align(rune::Align::Center).pt(space::S3)))
}

// ── the right-hand panel ───────────────────────────────────────────────────

fn panel(s: &State, ui: Ui) -> El {
    let t = ui.t;
    const TABS: [(&str, &str, Tab); 5] = [("tab-device", "Device", Tab::Device), ("tab-manage", "App", Tab::App), ("tab-inspect", "Inspector", Tab::Inspect),
        ("tab-debug", "Debug", Tab::Debug), ("tab-log", "Log", Tab::Log)];
    let tabs: &'static [(&str, &str, Tab)] = if s.emulated() { &crate::emulator::view::TABS } else { &TABS };
    let at = tabs.iter().position(|x| x.2 == s.tab).or(s.emulated().then_some(0));
    let tabs = ui.segmented(PANEL - 32.0, "tab", &tabs.iter().map(|(key, label, _)| ((*key).to_owned(), *label)).collect::<Vec<_>>(), at, move |s, i| {
        s.tab = tabs[i].2;
        crate::inspect::sync(s);
        crate::manage::shown(s);
        crate::debug::sync(s);
    });
    let frame = col().w(PANEL).h_full().px(16.0).pb(16.0).gap(space::S2).fill(t.bg)
        .child(row().w_full().h(BAND).center_y().window_drag().child(tabs)).children(crate::manage::banner(s, ui));
    let body = if s.current().is_none() && !(s.tab == Tab::Debug && s.debug.keeps()) {
        text("Select a simulator to control it.").key("pane-none").font(type_::BODY).color(t.text_secondary)
    } else {
        let (key, pane) = match s.tab {
            Tab::Log => ("pane-log", log(s, ui)),
            _ if s.emulated() && s.tab != Tab::Debug => ("pane-emulator", crate::emulator::view::panel(s, ui)),
            Tab::Device => ("pane-device", crate::settings::view(s, ui)),
            Tab::App => ("pane-manage", crate::manage::view(s, ui)),
            Tab::Inspect => ("pane-inspect", crate::inspect::view(s, ui)),
            Tab::Debug => ("pane-debug", crate::debug::view(s, ui)),
        };
        // These may be long, so they show only the rows in sight and scroll themselves.
        if matches!(s.tab, Tab::Log | Tab::Debug) || !s.emulated() && s.tab == Tab::Inspect { return frame.child(col().key(key).w_full().grow(1.0).shrink().min_h(0.0).child(pane)); }
        col().key(key).w_full().child(pane)
    };
    frame
        .child(col().key("panel-body").w_full().grow(1.0).shrink().min_h(0.0).gap(18.0)
            .scroll(ScrollSpec { stick_bottom: false }).child(body))
}

/// The Log tab: every command sent, the newest first.
fn log(s: &State, ui: Ui) -> El {
    let c = col().w_full().h_full().min_h(0.0).gap(space::S2).child(ui.title("Commands", None));
    if s.log.is_empty() { return c.child(ui.note("log-none", "What you do here is sent to the simulator as commands. They appear here with its answers.").pl(space::S3)); }
    let at = |s: &State, i: usize| s.log.len().checked_sub(i + 1);
    let rows = col().key("log").w_full().virtual_rows(s.log.len(), 34.0,
        move |s: &State, i| at(s, i).map_or(String::new(), |i| format!("log-{i}")).into(),
        move |s: &State, i| at(s, i).and_then(|i| s.log.get(i)).map_or_else(el, |l| command(l, i > 0, ui)));
    c.child(ui.pane(col().key("log-scroll").w_full().grow(1.0).shrink().min_h(0.0).scroll(ScrollSpec { stick_bottom: false }).child(rows)))
}

/// A short answer stands beside its command, a long one under it.
fn command(l: &LogLine, line: bool, ui: Ui) -> El {
    let (reply, ink) = match &l.reply { Ok(r) => (r.as_str(), ui.t.text_secondary), Err(e) => (e.as_str(), ui.warn()) };
    let beside = l.reply.is_ok() && reply.len() <= 12;
    let answer = |e: El| e.font(NOTE).color(ink);
    col().w_full().children(line.then(|| ui.hairline()))
        .child(col().w_full().min_h(34.0).px(space::S2).py(space::S2).gap(2.0)
            .child(row().w_full().gap(space::S3).items_start()
                .child(text(l.cmd.clone()).font(NOTE.mono()).color(ui.t.text).grow(1.0).shrink().min_w(0.0).wrap_anywhere())
                .children(beside.then(|| answer(text(reply.to_owned())))))
            .children((!beside).then(|| answer(text(reply.to_owned())).w_full().wrap_anywhere())))
}

#[cfg(test)]
mod tests {
    use super::*;

    const UPRIGHT: (f32, f32) = (822.0, 1782.0);
    /// An emulator upright and turned, tablets both ways, a watch, a desktop.
    const OTHERS: [(f32, f32); 6] = [(1080.0, 2340.0), (2340.0, 1080.0), (1600.0, 2560.0), (2560.0, 1600.0), (454.0, 454.0), (1920.0, 1080.0)];

    #[test]
    fn no_screen_looks_small_beside_another() {
        let area = |p: &Place| p.fit.0 * p.fit.1;
        for room in [(284.0, 498.0), (484.0, 632.0), (604.0, 672.0), (764.0, 772.0), (1136.0, 632.0), (2400.0, 1300.0)] {
            for a in OTHERS { for b in OTHERS {
                for sizes in [vec![UPRIGHT, a], vec![UPRIGHT, a, b], vec![a, UPRIGHT, b, UPRIGHT]] {
                    let (all, (w, h)) = places(&sizes, room);
                    for (n, p) in all.iter().enumerate() {
                        let what = format!("{sizes:?} in {room:?}: {all:?}");
                        assert!((area(p) / area(&all[0]) - 1.0).abs() < 0.01, "{what}");
                        assert!((p.fit.0 / p.fit.1 / (sizes[n].0 / sizes[n].1) - 1.0).abs() < 0.01, "{what}");
                        assert!(p.x >= 0.0 && p.x + p.w <= w + 1.0 && p.y + p.h + 8.0 + CAPTION <= h + 1.0 && p.fit.0 + 2.0 * BORDER <= p.w + 0.1 && p.fit.1 + 2.0 * BORDER <= p.h + 0.1, "{what}");
                        assert!(all[..n].iter().all(|o| o.x + o.w <= p.x || o.y + o.h + CAPTION < p.y), "{what}");
                    }
                    // Only the least size may ask for more than there is.
                    if all.iter().all(|p| p.fit.0.min(p.fit.1) > 80.5) { assert!(w <= room.0 + sizes.len() as f32 && h <= room.1 + sizes.len() as f32, "{sizes:?} in {room:?}: {w}x{h}"); }
                }
            } }
        }
    }

    #[test]
    fn a_turned_emulator_leaves_the_phone_beside_it_large() {
        // The window as it first opens, with both sides open.
        let (all, _) = places(&[UPRIGHT, (2340.0, 1080.0)], (484.0, 632.0));
        assert!(all[0].fit.1 > 330.0 && (all[0].fit.1 - all[1].fit.0).abs() < 2.0, "{all:?}");
        assert!(places(&[], (484.0, 632.0)).0.is_empty());
        // Alone, it has all the room.
        let (one, _) = places(&[UPRIGHT], (484.0, 632.0));
        assert!(one[0].fit.1 > 580.0, "{one:?}");
    }
}
