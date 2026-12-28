//! The simulator's screen in a window of its own, to keep beside an editor while the console is covered or
//! minimised. Both windows share one `State`; while this one is open the console shows no screen, so an
//! instance's frames always go to one place.

use std::sync::Arc;
use std::time::Instant;

use rune::tok::{self, type_};
use rune::{Cx, El, LiveRev, SharedWindowSpec, Tx, Waker, WindowHandle, WindowPlacement, canvas_with_live, col, row, text};

use crate::model::State;
use crate::ui::{BACK, CONSOLE, HOME, Ui};
use crate::view::{BAND, BORDER, device, waiting};

pub const KEY: &str = "screen";
/// The most the screen takes of a window that opens for the first time, and what is around it there.
const FIRST: (f32, f32) = (560.0, 680.0);
/// Between the phone and the window's sides and bottom.
const EDGE: f32 = 10.0;
const AROUND: (f32, f32) = (2.0 * (BORDER + EDGE), 2.0 * BORDER + EDGE + BAND);

#[derive(Default)]
pub struct Detached {
    pub open: bool,
    window: Option<WindowHandle>,
    /// Bumped at each frame. The app's waker wakes only the console, and a window that follows this one
    /// draws the new frame without its view being built again.
    pub frames: LiveRev,
    /// Nobody can see the console; nobody can see this window.
    console_hidden: bool,
    hidden: bool,
    /// The console's clock when it was last read. Each window has its own, and the state goes by this one.
    clock: Option<(f64, Instant)>,
    /// How far this window's clock is behind the console's.
    behind: Option<f64>,
    title: String,
    /// Where the window was, for the next time it opens.
    place: Option<WindowPlacement>,
}

/// Wakes the console, to look at its inbox, and whichever window shows the frames.
pub fn waker(console: Option<Waker>, frames: LiveRev) -> Waker {
    Arc::new(move || { if let Some(w) = &console { w() } frames.bump(); })
}

/// What to add to the time of the window that is polled to get the state's.
pub fn ahead(s: &mut State, now: f64, own: bool) -> f64 {
    let d = &mut s.detached;
    if !own { d.clock = Some((now, Instant::now())); return 0.0; }
    let console = d.clock.map_or(now, |(t, at)| t + at.elapsed().as_secs_f64());
    *d.behind.get_or_insert(console - now)
}

/// One of the windows came on screen or left it. The instance is read while either can be
/// seen, and its frames come while the one that shows them can.
pub fn seen(s: &mut State, own: bool, visible: bool) {
    if own { s.detached.hidden = !visible; }
    else if s.detached.console_hidden == visible { s.detached.console_hidden = !visible; crate::debug::sync(s); }
    look(s);
    if !own { s.sync_stage(); }
}

fn look(s: &mut State) {
    let (console, own) = (s.detached.console(), !s.detached.hidden);
    let open = s.detached.open;
    s.set_visible(console || (open && own), if open { own } else { console });
}

impl Detached {
    /// Whether anyone can see the console.
    pub fn console(&self) -> bool { !self.console_hidden }
}

/// Names the window after the app in it.
pub fn name(s: &mut State, tx: &mut Tx) {
    let title = s.current().map_or("apksim", |i| &i.apk);
    if s.detached.title == title { return; }
    let title = title.to_owned();
    tx.set_title(title.clone());
    s.detached.title = title;
}

pub fn window(s: &State) -> SharedWindowSpec<State> {
    let (w, h) = s.shot.as_ref().map_or((411.0, 891.0), |x| (x.1.max(1) as f32, x.2.max(1) as f32));
    let k = (FIRST.0 / w).min(FIRST.1 / h);
    let spec = SharedWindowSpec::new(KEY, "apksim", ((w * k + AROUND.0).max(MIN.0), (h * k + AROUND.1).max(MIN.1)), view)
        .min_size(MIN)
        .titlebar(rune::Titlebar::new(BAND))
        .poll(crate::poll)
        .on_placement(|s, p, _| { s.detached.place = Some(p); false })
        .on_close(|s, _| closed(s));
    match s.detached.place { Some(p) => spec.window_placement(p), None => spec }
}
const MIN: (f32, f32) = (260.0, 320.0);

/// Moves the screen into its own window, or brings it back.
pub fn toggle(s: &mut State, tx: &mut Tx) {
    if s.detached.open { return attach(s); }
    if s.current().is_none() { return; }
    s.cancel_touch(); // the finger's screen goes
    let handle = tx.open_shared_window(window(s));
    let d = &mut s.detached;
    (d.open, d.hidden, d.behind, d.window) = (true, false, None, Some(handle));
    d.title.clear();
    look(s);
}

pub fn attach(s: &mut State) {
    if let Some(w) = s.detached.window.take() { w.close(); }
    closed(s);
}

/// The window is gone, by its own close button or by `attach`.
fn closed(s: &mut State) {
    if !s.detached.open { return; }
    s.cancel_touch();
    (s.detached.open, s.detached.window) = (false, None);
    look(s);
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let ui = Ui { t: tok::theme(dark), dark };
    let t = ui.t;
    let [w, h] = cx.layout_size("own").unwrap_or([MIN.0, MIN.1 - BAND]);
    let fit = ((w - 2.0 * (BORDER + EDGE)).max(80.0), (h - 2.0 * BORDER - EDGE).max(80.0));
    let screen = s.selected.and_then(|p| device(s, ui, s.phone(p)?, fit)).unwrap_or_else(|| waiting(s, t, w - 32.0));
    let ink = t.text_secondary;
    let go = |key: &str, glyph, says: &str, cmd: &'static str| ui.glyph(key, glyph, says, ink, move |s| s.send(cmd));
    let running = s.current();
    // Everything but the screen is in the band: the window's own buttons, whose screen it is, and what a phone has keys for.
    let band = row().key("band").w_full().h(BAND).pl(cx.chrome_insets().leading.max(2.0) + 12.0).pr(9.0).gap(2.0).center_y().window_drag()
        .child(text(running.map_or("apksim", |i| &i.apk).to_owned()).key("whose").font(type_::LABEL).color(ink).grow(1.0).shrink().min_w(0.0).truncate_middle())
        .children(running.map(|_| go("nav-back", &BACK, "Back", "back")))
        .children(running.map(|_| go("nav-home", &HOME, "Home", "home")))
        // Brings the console forward, also from the Dock.
        .child(ui.glyph("console", &CONSOLE, "Show the console", ink, |_| {}).on_press(|_: &mut State, tx: &mut Tx| tx.focus_window("main")));
    let c = col().w_full().h_full().fill(t.bg)
        .child(canvas_with_live(&s.detached.frames, |_, _, shape| shape).absolute(0.0, 0.0).size(1.0, 1.0).a11y_hidden())
        .child(band)
        .child(col().key("own").w_full().grow(1.0).shrink().min_h(0.0).pb(EDGE).center().child(screen));
    let hint = s.pick_mode.then(|| row().w_full().justify_center().pb(8.0).child(text("Click an element to inspect it").key("hint").font(type_::LABEL).color(ink)));
    c.children(hint).on_drop_files(|s: &mut State, files: &[std::path::PathBuf], _: &mut Tx| s.open_apks(files))
}

#[cfg(test)]
mod tests;
