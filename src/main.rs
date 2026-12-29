//! A native console for apksim, built with Rune: running simulators, a live screen, device
//! controls, a UI-tree inspector and a command log, all over apksim's `--control` channel. Google's
//! emulators stand beside them with their screens and input.
//!
//! `cargo run` opens the window. Headless, with no simulator needed:
//! `cargo run -- --snap out.png --scene device` (see `--list-scenes`).

#![deny(unsafe_code)] // allowed only in ffi.rs

mod beside;
mod ctl;
mod debug;
mod detach;
mod emulator;
mod feed;
mod fold;
mod ffi;
mod inspect;
mod manage;
mod mcp;
mod menu;
mod mock;
mod model;
mod prefs;
mod queue;
mod quit;
mod settings;
mod skin;
mod token;
mod touch;
mod tray;
mod trouble;
mod ui;
mod view;

use std::sync::Arc;

use rune::{AppSpec, Tx};

use model::{State, Tab};

/// A state backed by the mock, with everything answered inline so a snapshot is deterministic.
fn mocked(s: &mut State) {
    s.backend = Arc::new(mock::Mock::new());
    s.sync = true;
    s.auto = false;
    s.refresh_instances();
}

/// The same with one of Google's emulators running, and whether its Android is up.
fn emulated(s: &mut State, up: bool) {
    let mock = mock::Mock::new();
    mock.emulator(up);
    (s.backend, s.sync, s.auto) = (Arc::new(mock), true, false);
    s.refresh_instances();
    emulator::view::look(s);
}

fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    // Any window with a simulator may be the only one in sight, so each keeps the time.
    let own = detach::port(tx.window_key());
    let ahead = detach::ahead(s, now, own);
    let now = now + ahead;
    detach::seen(s, own, tx.window_visible());
    s.tick(now); // sets the clock, and on the slow timer looks for instances
    // The console shows what is loading.
    let (step, busy) = if own.is_none() { emulator::getting::tick(s) } else { (false, false) };
    if busy && tx.window_visible() { tx.wake_at(now - ahead + 0.5); }
    let changed = s.drain() || step;
    if let Some(text) = s.virtuals.copied.take() { tx.copy(text); }
    // The map in the panel, which is only ever in the console.
    let (map, soon) = if own.is_none() && tx.window_visible() { emulator::map::sync(s) } else { (false, false) };
    if soon { tx.wake_at(now - ahead + 0.03); }
    let changed = changed || map;
    if changed { tray::sync(s); }
    if let Some(port) = own { detach::name(s, port, tx); }
    if tx.window_visible() {
        if let Some(at) = s.follow(now) { tx.wake_at(at - ahead); }
        if s.auto { tx.wake_at(s.next_poll - ahead); }
    }
    changed
}

/// Moves a simulator into its own window, as a scene has to open one.
fn own_window(s: &mut State, port: u16) {
    rune::scene_window(detach::window(s, port));
    detach::leave(s, port, None);
}

/// A Mac without apksim, on which it is on its way, as far as `at`.
fn without(s: &mut State, at: emulator::getting::Own) {
    (s.backend, s.sync, s.auto) = (Arc::new(mock::Mock::without()), true, false);
    s.refresh_instances();
    emulator::manager::look(s);
    s.drain();
    emulator::getting::own_scene(s, at);
}

/// The real backend with its frame stream, waited for until the first frame, so a snapshot shows it.
fn streamed(s: &mut State) {
    s.auto = false;
    s.refresh_instances();
    let end = std::time::Instant::now() + std::time::Duration::from_secs(8);
    while (!s.stream.as_ref().is_some_and(|x| x.live) || (s.dev.skin.is_some() && s.skin().is_none())) && std::time::Instant::now() < end {
        std::thread::sleep(std::time::Duration::from_millis(5));
        s.drain();
    }
}

fn main() {
    // For AI assistants: no window, and nothing but answers on the standard output.
    if std::env::args().nth(1).as_deref() == Some("mcp") { return mcp::serve(); }
    let spec = AppSpec::<State> {
        scenes: &[
            ("empty", |s| { s.auto = false; }),
            // The real backend against whatever apksim is running, read once and inline.
            ("live", |s| { s.sync = true; s.auto = false; s.refresh_instances(); }),
            // The same through the frame stream.
            ("stream", streamed),
            ("device", |s| { mocked(s); }),
            ("dark", |s| { mocked(s); s.send("appearance dark"); s.send("device tablet"); }),
            // Changed behind the window's back: the controls follow.
            ("settings", |s| {
                mocked(s);
                for c in ["appearance dark", "device galaxy-s25", "fontscale 1.15", "locale ja-JP", "lock"] { let _ = s.backend.command(7400, c); }
                s.refresh_view();
            }),
            ("skin", |s| { mocked(s); for c in ["skin galaxy-s25", "timezone Asia/Kolkata", "memory low"] { s.send(c); } }),
            ("watch", |s| { mocked(s); s.send("device watch-large"); s.settings.size_open = true; s.size = rune::TextEdit::new("99999x99999"); s.set_size(); }),
            // The Device tab with its permissions unfolded.
            ("permissions", |s| { mocked(s); s.settings.permissions_open = true; s.send("permission grant CAMERA RECORD_AUDIO"); }),
            // The app asks for the camera on a slow network.
            ("ask", |s| {
                let mock = Arc::new(mock::Mock::new());
                mocked(s);
                mock.ask(7400, &["CAMERA"]);
                s.backend = mock;
                for c in ["network 3g", "permission grant POST_NOTIFICATIONS ACCESS_COARSE_LOCATION", "process-death"] { s.send(c); }
            }),
            ("inspector", |s| {
                mocked(s);
                s.tab = Tab::Inspect;
                s.collapsed.insert("c14".into());
                inspect::show(s, "c13", "");
            }),
            // Names and counts on, the list folded over its busy row, and a search.
            ("inspector-counts", |s| {
                mocked(s);
                s.tab = Tab::Inspect;
                for c in ["ui recompositions on", "recreate"] { s.send(c); }
                s.collapsed.insert("c20".into());
                inspect::show(s, "c21", "text");
            }),
            ("inspector-stale", |s| { mocked(s); s.tab = Tab::Inspect; s.send("ui names on"); }),
            ("inspector-release", |s| { mocked(s); s.tab = Tab::Inspect; s.select(7401); inspect::show(s, "v5", ""); }),
            // The first real simulator's, with its busiest composable picked if it is counting.
            ("inspector-live", |s| {
                streamed(s);
                (s.sync, s.tab) = (true, Tab::Inspect);
                s.inflight = 0;
                s.refresh_view();
                inspect::show_busiest(s);
            }),
            // Four thousand nodes, with the last one picked.
            ("inspector-large", |s| {
                mocked(s);
                s.tab = Tab::Inspect;
                s.send("open apksim://inspect?cells=1000");
                inspect::show(s, "c4998", "cell 99");
            }),
            // Managing simulators: rows on their way out, a launch that failed, the App tab, and someone else in control.
            ("manage-quit", |s| { mocked(s); manage::scene(s, "quit"); }),
            ("manage-launch", |s| { mocked(s); manage::scene(s, "launch"); }),
            ("manage-blocked", |s| { mocked(s); manage::scene(s, "blocked"); }),
            ("manage-fallen", |s| { mocked(s); manage::scene(s, "fallen"); }),
            ("manage-app", |s| { mocked(s); manage::scene(s, "app"); }),
            ("manage-adb", |s| { mocked(s); manage::scene(s, "adb"); }),
            ("manage-relaunch", |s| { mocked(s); manage::scene(s, "relaunch"); }),
            ("manage-erase", |s| { mocked(s); manage::scene(s, "erase"); }),
            ("manage-busy", |s| {
                let mock = Arc::new(mock::Mock::new());
                mocked(s);
                mock.others(7400, true);
                s.backend = mock;
                s.refresh_view();
            }),
            ("manage-takeover", |s| {
                let mock = Arc::new(mock::Mock::new());
                mocked(s);
                mock.others(7400, true);
                s.backend = mock;
                s.refresh_view();
                manage::scene(s, "takeover");
            }),
            // The Debug tab: the app's log with a crash in it, events, recordings and a test run.
            ("debug-log", |s| { mocked(s); debug::scene(s, "log"); }),
            ("debug-events", |s| { mocked(s); debug::scene(s, "events"); }),
            ("debug-record", |s| { mocked(s); debug::scene(s, "record"); }),
            ("debug-tests", |s| { mocked(s); debug::scene(s, "tests"); }),
            ("log", |s| { mocked(s); s.send("fontscale 1.3"); s.send("locale fr-FR"); s.send("nope"); s.tab = Tab::Log; }),
            // A simulator that hangs, one that wants a token, no apksim program, two fingers, a file over the window.
            ("trouble", |s| { mocked(s); s.trouble = Some(ctl::Trouble::Silent); }),
            // `flutter run` has quit, and the app with it.
            ("closed", |s| { mocked(s); s.dev.closed = true; }),
            ("locked", |s| {
                mocked(s);
                s.trouble = Some(ctl::Trouble::Locked(format!("It wants a control token. Start this app with {} set to its token file.", token::VAR)));
            }),
            ("no-program", |s| { s.auto = false; s.no_program = Some("APKSIM_BIN_PATH is not a program: /opt/apksim".into()); }),
            ("fingers", |s| { mocked(s); s.press_two((100.0, 200.0), (270.0, 585.0)); }),
            // Simulators in their own windows: the console, and with `--window screen-7400` such a window. The only one
            // on the stage; the same with a skin; two of three; and one beside its identical copy.
            ("detached", |s| { mocked(s); own_window(s, 7400); }),
            ("detached-skin", |s| { mocked(s); s.send("skin galaxy-s25"); own_window(s, 7400); }),
            ("detached-two", |s| { mocked(s); s.show_all(); own_window(s, 7400); own_window(s, 7402); }),
            ("copies", |s| {
                let mock = Arc::new(mock::Mock::new());
                mock.copy(7401);
                (s.backend, s.sync, s.auto) = (mock, true, false);
                s.refresh_instances();
                s.show_all();
            }),
            // Several at once, the last of them locked; the same with both sides closed; two, with the launch options open.
            ("several", |s| { mocked(s); s.show_all(); let _ = s.backend.command(7402, "lock"); s.look_beside(); }),
            ("several-wide", |s| { mocked(s); s.show_all(); s.select(7401); (s.sidebar, s.panel) = (false, false); }),
            ("two", |s| { mocked(s); s.show_beside(7401); s.send("skin galaxy-s25"); s.manage.options_open = true; manage::scene(s, "recent"); }),
            // Google's emulator beside them: running and selected, one that is starting, and one that would not.
            ("emulator", |s| { emulated(s, true); s.select(mock::EMULATOR); }),
            ("emulator-beside", |s| { emulated(s, false); s.show_beside(mock::EMULATOR); emulator::view::start(s, "tests".into()); }),
            // The two kinds, one of them turned: neither may look small.
            ("emulator-beside-turned", |s| { emulated(s, true); s.show_beside(mock::EMULATOR); let _ = s.backend.command(mock::EMULATOR, "rotate left"); s.look_beside(); s.drain(); }),
            // Turned on its side, unplugged and somewhere else; and the log of the app in it.
            ("emulator-turned", |s| {
                emulated(s, true);
                s.select(mock::EMULATOR);
                for c in ["rotate left", "battery 15", "battery charging off", "location 48.8584, 2.2945"] { s.send(c); }
                (s.virtuals.map.open, s.virtuals.map.typed) = (true, rune::TextEdit::new("48.8584, 2.2945"));
            }),
            ("emulator-log", |s| { emulated(s, true); s.select(mock::EMULATOR); debug::scene(s, "emulator"); }),
            // An app that apksim cannot run, to be opened in the emulator; and one in the way of another build there.
            ("emulator-offer", |s| { emulated(s, true); s.select(7400); manage::scene(s, "fallen"); }),
            ("emulator-replace", |s| {
                emulated(s, true);
                s.select(mock::EMULATOR);
                s.apk = Some("/apks/other-key.apk".into());
                s.virtuals.target = Some("/avd/pixel_9.avd".into());
                s.launch();
                s.drain();
            }),
            // What the emulator keeps, with `--window android`: as it is, and one version about to be deleted.
            ("android", |s| { emulated(s, true); rune::scene_window(emulator::manager::window()); emulator::manager::look(s); }),
            ("settings-window", |_| rune::scene_window(prefs::window())),
            ("quit-ask", |s| { emulated(s, true); quit::scene(s, "ask"); }),
            ("quit-going", |s| { emulated(s, true); quit::scene(s, "going"); }),
            ("quit-stayed", |s| { mocked(s); quit::scene(s, "stayed"); }),
            ("android-get", |s| { emulated(s, false); rune::scene_window(emulator::manager::window()); emulator::manager::look(s); s.drain(); emulator::getting::scene(s, false); }),
            ("android-licence", |s| { emulated(s, false); rune::scene_window(emulator::manager::window()); emulator::manager::look(s); s.drain(); emulator::getting::scene(s, true); }),
            ("android-coming", |s| { emulated(s, false); rune::scene_window(emulator::manager::window()); emulator::manager::look(s); s.drain(); emulator::getting::scene(s, false); emulator::getting::page(s, false); }),
            // In the console, while the window with the versions is closed.
            ("loading", |s| { emulated(s, false); emulator::manager::look(s); s.drain(); emulator::getting::scene(s, false); emulator::getting::page(s, false); }),
            ("loading-alone", |s| { emulated(s, false); emulator::manager::look(s); s.drain(); emulator::getting::scene(s, false); s.sidebar = false; }),
            ("loaded", |s| { emulated(s, false); emulator::getting::ended(s, Ok("Android 17 (Google Play) is ready")); }),
            ("loading-failed", |s| { emulated(s, false); emulator::getting::ended(s, Err("Android 17 (Google Play) did not arrive")); }),
            ("android-new", |s| { emulated(s, false); rune::scene_window(emulator::manager::window()); emulator::manager::look(s); s.drain(); emulator::editor::scene(s, false); }),
            // A Mac with nothing of Google's on it, and nothing running.
            ("first", |s| { s.backend = Arc::new(mock::Mock::bare()); s.sync = true; s.auto = false; s.misplaced = true; emulator::view::look(s); }),
            // The same without apksim: while it loads, once that stopped on the way, and when it failed.
            ("getting", |s| without(s, emulator::getting::Own::Loads)),
            ("getting-paused", |s| without(s, emulator::getting::Own::Paused)),
            ("getting-failed", |s| without(s, emulator::getting::Own::Failed)),
            ("getting-window", |s| { without(s, emulator::getting::Own::Loads); rune::scene_window(emulator::manager::window()); }),
            ("android-first", |s| { s.backend = Arc::new(mock::Mock::bare()); s.sync = true; rune::scene_window(emulator::manager::window()); emulator::manager::look(s); emulator::getting::look(s); }),
            ("android-first-new", |s| { s.backend = Arc::new(mock::Mock::bare()); s.sync = true; rune::scene_window(emulator::manager::window()); emulator::manager::look(s); emulator::getting::look(s); s.drain(); emulator::editor::new(s); }),
            ("android-first-licences", |s| { s.backend = Arc::new(mock::Mock::bare()); s.sync = true; rune::scene_window(emulator::manager::window()); emulator::manager::look(s); emulator::getting::look(s); s.drain(); emulator::getting::want(s, "android-35/default/arm64-v8a"); }),
            ("android-left", |s| { emulated(s, false); rune::scene_window(emulator::manager::window()); emulator::manager::look(s); s.drain(); emulator::manager::ask(s, emulator::disk::What::Left(emulator::left::Left::Emulator("emulator-2".into()))); }),
            ("android-edit", |s| { emulated(s, false); rune::scene_window(emulator::manager::window()); emulator::manager::look(s); s.drain(); emulator::editor::scene(s, true); }),
            ("android-camera", |s| { emulated(s, false); rune::scene_window(emulator::manager::window()); emulator::manager::look(s); s.drain(); emulator::editor::scene(s, false); emulator::editor::refused(s); }),
            ("android-delete", |s| { emulated(s, false); rune::scene_window(emulator::manager::window()); emulator::manager::look(s); emulator::manager::scene(s); }),
            // The sidebar with parts of it folded; and Launch alone, with something chosen.
            ("folded", |s| {
                emulated(s, false);
                manage::scene(s, "recent");
                s.folded = [fold::LAUNCH, fold::EMULATOR].map(String::from).into();
            }),
            ("no-sidebar", |s| { mocked(s); s.sidebar = false; }),
            ("no-panel", |s| { mocked(s); s.panel = false; }),
            ("drop", |s| { mocked(s); s.dropping = true; }),
            ("saved", |s| { mocked(s); s.saved = Some(Ok("/Users/me/screenshots/apksim-2026-12-28-101500.png".into())); }),
        ],
        setup: Some(|s, waker| s.waker = Some(waker)),
        poll: Some(poll),
        min_size: Some((960.0, 660.0)),
        ..AppSpec::new("Vangi", (1160.0, 720.0), || {
            let mut s = State::default();
            if let Some(with) = std::env::var_os("VANGI_MOCK") {
                let mock = mock::Mock::new();
                if with == "emulator" { mock.emulator(true); }
                s.backend = Arc::new(mock);
            } else {
                s.misplaced = ctl::misplaced();
                s.manage.folder = manage::recent::folder(); // read with the first tick, so never for a scene
            }
            s
        }, view::view)
    };
    // Without the console the app goes on: simulators have windows of their own, and there is the menu bar.
    let app = menu::install(rune::App::new(spec).titlebar(rune::Titlebar::new(view::BAND))).keep_running()
        .on_close(|s, _| { s.virtuals.map.put_away(); detach::console_closed(s) }).on_quit_request_with_reason(quit::asked).on_quit(|s, _| manage::closing(s));
    tray::install(&app);
    app.run();
}

#[cfg(test)]
mod tests;
