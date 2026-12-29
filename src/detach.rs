//! Simulators in windows of their own, to keep beside an editor while the console is covered or minimised. Each
//! such window stays on its simulator, whichever is selected. All windows share one `State`, and a simulator is
//! either on the console's stage or in its own window, so its frames always go to one place.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use rune::tok::{self, type_};
use rune::{Cx, El, LiveRev, SharedWindowSpec, Tx, Waker, WindowHandle, WindowPlacement, canvas_with_live, col, el, row, text};

use crate::model::State;
use crate::ui::{BACK, CONSOLE, HOME, Ui};
use crate::view::{BAND, BORDER, blank, device};

/// The most the screen takes of a window that opens for the first time, and what is around it there.
const FIRST: (f32, f32) = (560.0, 680.0);
const MIN: (f32, f32) = (260.0, 320.0);
/// Between the phone and the window's sides and bottom.
const EDGE: f32 = 10.0;
const AROUND: (f32, f32) = (2.0 * (BORDER + EDGE), 2.0 * BORDER + EDGE + BAND);
/// Between two windows, and how far a third is from the one it has to lie over.
const APART: f64 = 12.0;
const STEP: f64 = 28.0;

#[derive(Default)]
pub struct Detached {
    /// In the order they were opened.
    own: Vec<Own>,
    /// Bumped at each frame of the simulator on this port. The app's waker wakes only the console, and a window
    /// that follows this one draws the new frame without its view being built again.
    frames: HashMap<u16, LiveRev>,
    /// Where each simulator's window was, for the next time it opens.
    places: HashMap<u16, WindowPlacement>,
    /// How much a screen takes, in square points, in the window that was sized last. The next window goes by it, or a simulator
    /// that was launched anew would open small beside one that was made larger.
    area: Option<f32>,
    /// Whose window has the keys.
    front: Option<u16>,
    /// Nobody can see the console; it has been closed.
    console_hidden: bool,
    console_closed: bool,
    /// The console's clock when it was last read. Each window has its own, and the state goes by this one.
    clock: Option<(f64, Instant)>,
}

/// A simulator's own window.
struct Own {
    port: u16,
    window: Option<WindowHandle>,
    hidden: bool,
    /// How far its clock is behind the console's.
    behind: Option<f64>,
    title: String,
    /// Which it was on the stage.
    at: usize,
}

/// The key of a simulator's window, and whose window a key is.
pub fn key(port: u16) -> String { format!("screen-{port}") }
pub fn port(key: Option<&str>) -> Option<u16> { key?.strip_prefix("screen-")?.parse().ok() }

/// Wakes the console, to look at its inbox, and whichever window shows the frames.
pub fn waker(console: Option<Waker>, frames: LiveRev) -> Waker {
    Arc::new(move || { if let Some(w) = &console { w() } frames.bump(); })
}

/// What to add to the time of the window that is polled to get the state's. `own`: whose window it is, if not the console.
pub fn ahead(s: &mut State, now: f64, own: Option<u16>) -> f64 {
    let d = &mut s.detached;
    let Some(port) = own else { d.clock = Some((now, Instant::now())); return 0.0 };
    let by = d.clock.map_or(now, |(t, at)| t + at.elapsed().as_secs_f64()) - now;
    d.own.iter_mut().find(|o| o.port == port).map_or(by, |o| *o.behind.get_or_insert(by))
}

/// One of the windows came on screen or left it. The instances are read while any can be
/// seen, and each one's frames come while the window that shows them can.
pub fn seen(s: &mut State, own: Option<u16>, visible: bool) {
    let hidden = match own {
        None => &mut s.detached.console_hidden,
        Some(p) => match s.detached.own.iter_mut().find(|o| o.port == p) { Some(o) => &mut o.hidden, None => return },
    };
    if std::mem::replace(hidden, !visible) != visible { return; }
    if own.is_none() {
        if visible { s.detached.console_closed = false; }
        crate::debug::sync(s);
    }
    look(s);
}

/// The console has been closed. The simulators' own windows stay.
pub fn console_closed(s: &mut State) {
    s.cancel_touch();
    seen(s, None, false);
    s.detached.console_closed = true;
    let_go(s);
}

/// With no window left, control of the simulators is given up, for whoever wants it next.
fn let_go(s: &mut State) { if s.detached.console_closed && s.detached.own.is_empty() { crate::manage::closing(s); } }

/// Goes by what can be seen now.
pub fn look(s: &mut State) {
    let console = s.detached.console();
    let any = console || s.detached.own.iter().any(|o| !o.hidden);
    s.set_visible(any, s.selected.map_or(console, |p| s.in_sight(p)));
    s.sync_stage();
}

impl Detached {
    /// Whether anyone can see the console.
    pub fn console(&self) -> bool { !self.console_hidden }

    /// Whether this simulator has its own window.
    pub fn has(&self, port: u16) -> bool { self.own.iter().any(|o| o.port == port) }

    /// Whether it has one that can be seen.
    pub fn shows(&self, port: u16) -> bool { self.own.iter().any(|o| o.port == port && !o.hidden) }

    pub fn ports(&self) -> impl Iterator<Item = u16> + '_ { self.own.iter().map(|o| o.port) }

    pub fn len(&self) -> usize { self.own.len() }

    pub fn frames(&mut self, port: u16) -> LiveRev { self.frames.entry(port).or_default().clone() }

    /// Lets go of those that have ended, and closes their windows.
    pub fn retain(&mut self, live: &HashSet<u16>) {
        self.own.retain_mut(|o| {
            let stays = live.contains(&o.port);
            if let Some(w) = o.window.take_if(|_| !stays) { w.close(); }
            stays
        });
        self.frames.retain(|p, _| live.contains(p));
        self.places.retain(|p, _| live.contains(p));
    }
}

/// Names the window after the app in it.
pub fn name(s: &mut State, port: u16, tx: &mut Tx) {
    let title = s.name(port);
    let Some(o) = s.detached.own.iter_mut().find(|o| o.port == port && o.title != title) else { return };
    tx.set_title(title.clone());
    o.title = title;
}

/// The size of this one's picture, or what it will likely be.
fn shape(s: &State, port: u16) -> (f32, f32) { s.phone(port).and_then(|p| p.shot).map_or((411.0, 891.0), |x| (x.1.max(1) as f32, x.2.max(1) as f32)) }

/// Notes where a window is now, and how large the screen in it.
fn placed(s: &mut State, port: u16, at: WindowPlacement) {
    if !at.maximized && !at.minimized && !at.full_screen {
        let ((w, h), k) = (shape(s, port), if at.scale > 0.0 { at.scale as f32 } else { 1.0 });
        let fit = (at.content_size.0 as f32 / k - AROUND.0, at.content_size.1 as f32 / k - AROUND.1);
        let k = (fit.0 / w).min(fit.1 / h).max(0.0);
        if k > 0.0 { s.detached.area = Some(w * h * k * k); }
    }
    s.detached.places.insert(port, at);
}

/// How large a window opens for a screen of this shape. `most`: the room on its display.
fn first(shape: (f32, f32), area: Option<f32>, most: Option<(f32, f32)>) -> (f32, f32) {
    let (w, h) = shape;
    let within = |room: (f32, f32)| (room.0 / w).min(room.1 / h);
    let k = area.map_or(within(FIRST), |a| (a / (w * h)).sqrt());
    let k = most.map_or(k, |m| k.min(within((m.0 - AROUND.0, m.1 - AROUND.1)).max(0.1)));
    ((w * k + AROUND.0).max(MIN.0), (h * k + AROUND.1).max(MIN.1))
}

pub fn window(s: &State, port: u16) -> SharedWindowSpec<State> {
    let last = s.detached.own.last().and_then(|o| o.window.as_ref().and_then(WindowHandle::placement).or_else(|| s.detached.places.get(&o.port).cloned()));
    let most = last.as_ref().and_then(|p| { let ((_, size), k) = (p.work_area.or(p.display)?, if p.scale > 0.0 { p.scale as f32 } else { 1.0 }); Some((size.0 as f32 / k, size.1 as f32 / k)) });
    let size = first(shape(s, port), s.detached.area, most);
    let spec = SharedWindowSpec::new(key(port), s.name(port), size, view)
        .min_size(MIN)
        .titlebar(rune::Titlebar::new(BAND))
        .poll(crate::poll)
        // The window in use is the one that the keys, the menus and the console's controls are for.
        .on_focus(|s, on, tx| if let Some(p) = crate::detach::port(tx.window_key()) { focused(s, p, on) })
        .on_placement(|s, at, tx| { if let Some(p) = crate::detach::port(tx.window_key()) { placed(s, p, at); } false })
        .on_close(|s, tx| if let Some(p) = crate::detach::port(tx.window_key()) { closed(s, p) });
    if let Some(at) = s.detached.places.get(&port) { return spec.window_placement(at.clone()); }
    match last { Some(p) => spec.logical_position(next_to(&p, f64::from(size.0))), None => spec }
}

/// Where a window of this width stands beside another, or over it where the screen ends.
fn next_to(p: &WindowPlacement, width: f64) -> (f64, f64) {
    let k = if p.scale > 0.0 { p.scale } else { 1.0 };
    let (x, y) = (f64::from(p.position.0) / k, f64::from(p.position.1) / k);
    let right = x + f64::from(p.content_size.0) / k + APART;
    let end = p.work_area.or(p.display).map(|((at, _), (w, _))| (f64::from(at) + f64::from(w)) / k);
    if end.is_none_or(|end| right + width <= end) { (right, y) } else { (x + STEP, y + STEP) }
}

/// This one's window has been given the keys, or has lost them.
fn focused(s: &mut State, port: u16, on: bool) {
    if on && s.detached.has(port) { s.detached.front = Some(port); s.select(port); }
    else if s.detached.front == Some(port) { s.detached.front = None; }
}

/// Selects the simulator whose window is in use. Another may be selected meanwhile, as one that has just been launched is.
pub fn select_front(s: &mut State) { if let Some(p) = s.detached.front.filter(|p| s.detached.has(*p)) { s.select(p) } }

/// Moves the selected simulator into its own window, or brings it back.
pub fn toggle(s: &mut State, tx: &mut Tx) {
    let Some(port) = s.current().map(|i| i.port) else { return };
    if s.detached.has(port) { attach(s, port) } else { detach(s, port, tx) }
}

/// Moves a simulator from the stage into a window of its own.
pub fn detach(s: &mut State, port: u16, tx: &mut Tx) {
    if s.detached.has(port) || !s.instances.iter().any(|i| i.port == port) { return; }
    let window = tx.open_shared_window(window(s, port));
    leave(s, port, Some(window));
}

/// The part of `detach` that is not the window: for a scene, whose windows open differently.
pub fn leave(s: &mut State, port: u16, window: Option<WindowHandle>) {
    if s.selected == Some(port) { s.cancel_touch(); } // the finger's screen goes
    let at = s.stage.iter().position(|p| *p == port).unwrap_or(s.stage.len());
    s.stage.retain(|p| *p != port);
    s.detached.frames(port); // there for the window to follow, also before the first stream
    s.detached.own.push(Own { port, window, hidden: false, behind: None, title: String::new(), at });
    look(s);
}

/// Brings a simulator back to the stage.
pub fn attach(s: &mut State, port: u16) {
    if let Some(w) = s.detached.own.iter_mut().find(|o| o.port == port).and_then(|o| o.window.take()) { w.close(); }
    closed(s, port);
}

/// Its window is gone, by its own close button or by `attach`, or with its simulator, which is off the list then.
fn closed(s: &mut State, port: u16) {
    let Some(i) = s.detached.own.iter().position(|o| o.port == port) else { return let_go(s) };
    let o = s.detached.own.remove(i);
    if s.detached.front == Some(port) { s.detached.front = None; }
    if s.selected == Some(port) { s.cancel_touch(); }
    s.stage.insert(o.at.min(s.stage.len()), port);
    look(s);
    let_go(s);
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let ui = Ui { t: tok::theme(dark), dark };
    let t = ui.t;
    let Some(port) = port(cx.window_key()) else { return el() };
    let [w, h] = cx.layout_size("own").unwrap_or([MIN.0, MIN.1 - BAND]);
    let fit = ((w - 2.0 * (BORDER + EDGE)).max(80.0), (h - 2.0 * BORDER - EDGE).max(80.0));
    let screen = s.phone(port).map(|p| device(s, ui, p, fit).unwrap_or_else(|| blank(&p, ui, fit)));
    let ink = t.text_secondary;
    let go = |key: &str, glyph, says: &str, cmd: &'static str| ui.glyph(key, glyph, says, ink, move |s| { s.select(port); s.send(cmd); });
    // Everything but the screen is in the band: the window's own buttons, whose screen it is, and what a phone has keys for.
    let band = row().key("band").w_full().h(BAND).pl(cx.chrome_insets().leading.max(2.0) + 12.0).pr(9.0).gap(2.0).center_y().window_drag()
        .child(text(s.name(port)).key("whose").font(type_::LABEL).color(ink).grow(1.0).shrink().min_w(0.0).truncate_middle())
        .child(go("nav-back", &BACK, "Back", "back"))
        .child(go("nav-home", &HOME, "Home", "home"))
        // Brings the console forward, also from the Dock.
        .child(ui.glyph("console", &CONSOLE, "Show the console", ink, |_| {}).on_press(|s: &mut State, tx: &mut Tx| crate::tray::console(s, tx)));
    let c = col().w_full().h_full().fill(t.bg)
        .children(s.detached.frames.get(&port).map(|f| canvas_with_live(f, |_, _, shape| shape).absolute(0.0, 0.0).size(1.0, 1.0).a11y_hidden()))
        .child(band)
        .child(col().key("own").w_full().grow(1.0).shrink().min_h(0.0).pb(EDGE).center().children(screen));
    let hint = s.pick_mode.then(|| row().w_full().justify_center().pb(8.0).child(text("Click an element to inspect it").key("hint").font(type_::LABEL).color(ink)));
    c.children(hint).on_drop_files(|s: &mut State, files: &[std::path::PathBuf], _: &mut Tx| s.open_apks(files))
}

#[cfg(test)]
mod tests;
