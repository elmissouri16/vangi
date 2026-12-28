//! The window: running simulators on the left, the live screen in the middle, and the controls,
//! UI tree and command log on the right.

use rune::tok::{self, Theme, radius, space, type_};
use rune::{Color, Cx, Drag, El, KeyEvent, MagnifyEvent, Phase, ScrollSpec, SurfaceFit, Tx, WheelEvent, col, el, row, text};

use crate::model::{LogLine, Picture, State, Tab};
use crate::ui::{NOTE, Ui};

const SIDEBAR: f32 = 272.0;
const PANEL: f32 = 380.0;
/// The most the screen may take of the middle column.
const FIT: (f32, f32) = (420.0, 560.0);
/// What a skin, or without one the plain border, may add to that.
pub(crate) const BORDER: f32 = 8.0;
/// How wide the buttons under the screen are in one row.
const NAV_W: f32 = 406.0;

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let t = tok::theme(cx.system_dark());
    let dark = cx.system_dark();
    row().w_full().h_full().fill(t.bg)
        .child(sidebar(s, t, dark))
        .child(stage(s, t, dark, cx.layout_size("stage")))
        .child(el().w(1.0).h_full().fill(t.separator))
        .child(panel(s, t, dark))
        .on_drop_files(|s: &mut State, files: &[std::path::PathBuf], _: &mut Tx| { s.dropping = false; s.open_apks(files); })
        .on_drop_hover(|s: &mut State, over: bool, _: &mut Tx| s.dropping = over)
}

pub(crate) fn heading(t: Theme, label: &str) -> El {
    text(label.to_uppercase()).font(type_::SECTION).color(t.text_secondary)
}

pub(crate) fn chip(t: Theme, dark: bool, key: String, label: &str, on: bool, press: impl Fn(&mut State) + 'static) -> El {
    let accent = tok::accent(0, dark);
    el().key(key).role("button").label(label).checked(on).focusable(true).h(28.0).px(12.0).center().radius(radius::SM)
        .fill(if on { accent.alpha(0.22) } else { t.control_off })
        .hover(t.hover).press(t.press)
        .child(text(label).font(type_::LABEL).color(if on { accent } else { t.text }))
        .on_press(press)
}

/// `RECORD_AUDIO` or `com.example.permission.READ_THINGS` in words.
pub(crate) fn plain(permission: &str) -> String {
    let words = permission.rsplit('.').next().unwrap_or(permission).to_lowercase().replace('_', " ");
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

// ── sidebar ────────────────────────────────────────────────────────────────

fn sidebar(s: &State, t: Theme, dark: bool) -> El {
    let accent = tok::accent(0, dark);
    let mut list = col().w_full().gap(4.0);
    for i in &s.instances {
        let port = i.port;
        let on = s.selected == Some(port);
        let sub = if i.owner.is_empty() { format!("{} · :{}", s.device_of(i), i.port) } else { format!("{} · :{} · {}", s.device_of(i), i.port, i.owner) };
        list = list.child(
            row().key(format!("inst-{port}")).role("button").label(i.apk.clone()).checked(on).focusable(true)
                .w_full().px(10.0).py(8.0).gap(10.0).center_y().radius(radius::MD)
                .fill(if on { accent.alpha(0.18) } else { Color::TRANSPARENT })
                .hover(t.hover).press(t.press)
                .child(el().size(8.0, 8.0).radius(4.0).fill(tok::accent(if on && s.trouble.is_some() { 3 } else { 4 }, dark)))
                .child(col().grow(1.0).shrink().gap(2.0)
                    .child(text(i.apk.clone()).font(type_::TITLE).color(t.text).truncate())
                    .child(text(sub).font(type_::LABEL).color(t.text_secondary).truncate()))
                .children(crate::manage::row_end(s, i, t, dark))
                .on_press(move |s: &mut State| s.select(port)),
        ).children(crate::manage::row_note(s, i, dark));
    }
    if s.instances.is_empty() {
        list = list.child(text("Nothing running").font(type_::BODY).color(t.text_secondary).px(10.0).py(6.0));
    }

    col().w(SIDEBAR).h_full().padding(16.0).gap(18.0).fill(t.card)
        .child(col().gap(2.0)
            .child(text("apksim").font(type_::TITLE.lh(20.0)).color(t.text))
            .child(text("Simulator console").font(type_::LABEL).color(t.text_secondary)))
        .child(col().w_full().gap(8.0).grow(1.0).shrink().min_h(0.0)
            .child(heading(t, &format!("Running · {}", s.instances.len())))
            .child(list.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0)))
        .child(crate::manage::launcher(s, t, dark))
}

// ── the screen ─────────────────────────────────────────────────────────────

/// `room`: what the stage has in the window, once that is known.
fn stage(s: &State, t: Theme, dark: bool, room: Option<[f32; 2]>) -> El {
    let [room_w, room_h] = room.unwrap_or([1160.0, 720.0]);
    // Narrow, the buttons under the screen take two rows. They, the lines around them and the gaps are what the screen leaves free.
    let two_rows = room_w < NAV_W + 16.0;
    let fit = (FIT.0.min(room_w - 2.0 * BORDER - 16.0).max(80.0), FIT.1.min(room_h - 2.0 * BORDER - if two_rows { 154.0 } else { 118.0 }).max(80.0));
    let out = s.detached.open;
    let body = match (s.current(), &s.shot) {
        (Some(_), None) if out => away(t, dark),
        (None, _) | (_, None) => waiting(s, t, room_w - 32.0),
        (Some(inst), Some((_, w, h))) => {
            let caption = format!("{} · {}×{} px{}", inst.apk, w, h,
                s.tree.as_ref().filter(|t| !t.activity.is_empty()).map(|t| format!(" · {}", t.activity.rsplit('.').next().unwrap_or(""))).unwrap_or_default());
            let nav = row().key("nav").max_w(room_w - 16.0).flex_wrap().justify_center().gap(8.0)
                .child(chip(t, dark, "nav-back".into(), "Back", false, |s| s.send("back")))
                .child(chip(t, dark, "nav-home".into(), "Home", s.dev.behind.as_deref() == Some("home"), |s| s.send("home")))
                .child(chip(t, dark, "nav-resume".into(), "Resume", false, |s| s.send("resume")))
                .child(chip(t, dark, "nav-restart".into(), "Restart", false, |s| s.send("restart")))
                .child(chip(t, dark, "nav-pick".into(), "Pick", s.pick_mode, |s| s.pick_mode = !s.pick_mode))
                .children((!out).then(|| chip(t, dark, "nav-detach".into(), "Detach", false, |_| {}).on_press(crate::detach::toggle)));
            let hint = if s.pick_mode { "Click an element to inspect it" } else { "Click, hold, drag, scroll or pinch · click, then type" };
            col().items_center().gap(14.0)
                .child(if out { away(t, dark) } else { device(s, t, dark, fit).unwrap_or_else(|| waiting(s, t, room_w - 32.0)) })
                .child(text(caption).font(type_::LABEL).color(t.text_secondary).truncate_middle().max_w(FIT.0.min(room_w - 16.0)))
                .child(nav)
                .child(match &s.saved {
                    None if out && !s.pick_mode => el(),
                    None => text(hint).key("hint").font(type_::LABEL).color(t.text_secondary),
                    Some(Ok(path)) => {
                        let (name, path) = (path.file_name().unwrap_or_default().to_string_lossy().into_owned(), path.clone());
                        row().key("saved").gap(8.0).center_y()
                            .child(text(format!("Saved {name}")).font(type_::LABEL).color(t.text_secondary))
                            .child(text("Show").key("saved-show").role("button").focusable(true).font(type_::LABEL).color(tok::accent(0, dark))
                                .on_press(move |s: &mut State, tx: &mut Tx| s.saved = tx.reveal_path(&path).err().map(|e| Err(e.to_string()))))
                    }
                    Some(Err(e)) => text(format!("Screenshot not saved: {e}")).key("saved-failed").max_w(FIT.0.min(room_w - 16.0)).wrap().font(type_::LABEL).color(tok::accent(3, dark)),
                })
        }
    };
    let stage = col().key("stage").grow(1.0).h_full().min_w(0.0).center();
    if s.dropping {
        let accent = tok::accent(0, dark);
        return stage.padding(16.0).child(col().key("drop").w_full().h_full().center().gap(6.0).radius(radius::MD).fill(accent.alpha(0.12)).border(2.0, accent)
            .child(text("Drop an APK to launch it").font(type_::TITLE.lh(20.0)).color(t.text)));
    }
    stage.child(body)
}

/// Stands where the screen was while that has its own window.
fn away(t: Theme, dark: bool) -> El {
    col().key("away").items_center().gap(12.0).py(48.0)
        .child(text("The screen is in its own window").font(type_::TITLE.lh(20.0)).color(t.text))
        .child(row().gap(8.0)
            .child(chip(t, dark, "away-show".into(), "Show It", false, |_| {}).on_press(|_: &mut State, tx: &mut Tx| tx.focus_window(crate::detach::KEY)))
            .child(chip(t, dark, "away-back".into(), "Bring It Back", false, crate::detach::attach)))
}

/// What there is to say when there is no picture, in lines of `w` at most.
pub(crate) fn waiting(s: &State, t: Theme, w: f32) -> El {
    match (s.current(), &s.trouble) {
        (None, _) => empty(s, t),
        (_, Some(why)) => col().key("trouble").w(w.min(360.0)).items_center().gap(8.0)
            .child(text(why.title()).font(type_::TITLE.lh(20.0)).color(t.text))
            .child(text(why.detail().to_owned()).w_full().wrap().align(rune::Align::Center).font(type_::BODY).color(t.text_secondary)),
        _ => text("Waiting for the first frame…").font(type_::BODY).color(t.text_secondary),
    }
}

/// The simulator's screen in its frame, as large as `fit` allows, once there is a picture of it.
pub(crate) fn device(s: &State, t: Theme, dark: bool, fit: (f32, f32)) -> Option<El> {
    s.current()?;
    let (picture, w, h) = s.shot.as_ref()?;
    // With a skin on, its picture is what has to fit.
    let skin = s.skin();
    let k = match skin {
        Some((skin, _)) => ((fit.0 + 2.0 * BORDER) / skin.frame.0 as f32).min((fit.1 + 2.0 * BORDER) / skin.frame.1 as f32),
        None => (fit.0 / *w as f32).min(fit.1 / *h as f32),
    };
    let (fw, fh) = (*w as f32 * k, *h as f32 * k);
    let corner = match skin {
        Some((skin, _)) => skin.corners as f32 * k,
        None if s.dev.round => fw.min(fh) / 2.0,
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
        .on_drag(|s: &mut State, d: &mut Drag, tx: &mut Tx| {
            let (at, size) = ((d.x, d.y), (d.w, d.h));
            match d.phase {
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
        .on_wheel(move |s: &mut State, e: WheelEvent, _: &mut Tx| { s.wheel((e.x, e.y), e.dy, size); true })
        .on_magnify(move |s: &mut State, e: MagnifyEvent, _: &mut Tx| s.magnify(&e, size))
        .on_key(|s: &mut State, k: &KeyEvent, _: &mut Tx| s.key(k));
    if let (Some((_, a)), Some(b)) = (s.touch, s.second) {
        for (key, p) in [("finger-1", a), ("finger-2", b)] {
            screen = screen.child(el().key(key).absolute(p.0 as f32 * k - 11.0, p.1 as f32 * k - 11.0).size(22.0, 22.0).radius(11.0)
                .fill(Color::WHITE.alpha(0.45)).border(1.5, Color::BLACK.alpha(0.55)));
        }
    }
    if let (Some(n), Some(tree)) = (s.picked_node(), &s.tree) {
        let (dw, dh) = (tree.display.0.max(1) as f32, tree.display.1.max(1) as f32);
        let [l, tp, r, b] = n.bounds.map(|v| v as f32);
        let accent = tok::accent(0, dark);
        screen = screen.child(el().key("pick").absolute(l / dw * fw, tp / dh * fh)
            .size((r - l) / dw * fw, (b - tp) / dh * fh).fill(accent.alpha(0.25)).border(2.0, accent).radius(2.0));
    }
    // The last picture must not look alive when nothing answers behind it.
    if let Some(why) = &s.trouble {
        screen = screen.child(col().key("trouble").label(why.title()).absolute(0.0, 0.0).size(fw, fh).center().gap(6.0).px(20.0)
            .fill(Color::BLACK.alpha(0.82)).on_press(|_: &mut State| {})
            .child(text(why.title()).font(type_::TITLE.lh(20.0)).color(Color::WHITE))
            .child(text(why.detail().to_owned()).w_full().wrap().align(rune::Align::Center).font(type_::LABEL).color(Color::WHITE.alpha(0.7))));
    }
    // A headless apksim leaves the app's last frame up when it is locked or sent home.
    else if let Some(b) = &s.dev.behind {
        let locked = b == "lock";
        let title = if locked { "Locked" } else { "On the home screen" };
        screen = screen.child(col().key("behind").role("button").label(title).focusable(true).absolute(0.0, 0.0).size(fw, fh)
            .center().gap(6.0).fill(Color::BLACK.alpha(0.82))
            .child(text(title).font(type_::TITLE.lh(20.0)).color(Color::WHITE))
            .child(text(if locked { "Click to unlock" } else { "Click to return to the app" }).font(type_::LABEL).color(Color::WHITE.alpha(0.7)))
            .on_press(move |s: &mut State| s.send(if locked { "unlock" } else { "resume" })));
    }
    // A headless apksim shows nothing of a permission request: the app just waits.
    else if !s.dev.waiting.is_empty() {
        let answer = |key: &'static str, label: &'static str, cmd: &'static str, fill: Color, ink: Color| el().key(key).role("button").label(label)
            .focusable(true).w_full().h(34.0).center().radius(radius::MD).fill(fill).hover(t.hover).press(t.press)
            .child(text(label).font(type_::LABEL).color(ink))
            .on_press(move |s: &mut State| s.send(cmd));
        let asks: Vec<String> = s.dev.waiting.iter().map(|p| plain(p)).collect();
        screen = screen.child(col().key("ask").label("Permission request").absolute(0.0, 0.0).size(fw, fh).center().fill(Color::BLACK.alpha(0.5))
            .on_press(|_: &mut State| {}) // the app behind it gets no clicks
            .child(col().w((fw - 32.0).min(260.0)).padding(16.0).gap(8.0).items_center().radius(radius::MD).fill(t.card)
                .child(text("The app asks for").font(type_::LABEL).color(t.text_secondary))
                .child(text(asks.join(", ")).font(type_::TITLE.lh(20.0)).color(t.text))
                .child(answer("ask-allow", "Allow", "permission allow", tok::accent(0, dark), Color::WHITE))
                .child(answer("ask-deny", "Don\u{2019}t allow", "permission deny", t.control_off, t.text))));
    }
    Some(match skin {
        None => el().padding(BORDER).radius(corner + BORDER).fill(t.card).child(screen),
        // The picture goes over the screen: it has the camera, and a hole for the rest.
        Some((skin, picture)) => {
            let (w, h) = (skin.frame.0 as f32 * k, skin.frame.1 as f32 * k);
            el().key("skin").size(w, h)
                .child(screen.absolute(skin.screen[0] as f32 * k, skin.screen[1] as f32 * k))
                .child(el().absolute(0.0, 0.0).size(w, h).pixels_fit(picture, SurfaceFit::Stretch))
        }
    })
}

fn empty(s: &State, t: Theme) -> El {
    let c = col().items_center().gap(8.0);
    if let Some(why) = &s.no_program {
        let missing = why.ends_with(crate::ctl::INSTALL);
        let c = c.key("no-program").child(text(if missing { "apksim is not installed" } else { "apksim was not found" }).font(type_::TITLE.lh(20.0)).color(t.text));
        if !missing { return c.child(text(why.clone()).font(type_::BODY).color(t.text_secondary)); }
        return c.child(text("Install it in Terminal with").font(type_::BODY).color(t.text_secondary))
            .child(text(crate::ctl::INSTALL).selectable(true).font(type_::BODY.mono()).color(t.text));
    }
    c.child(text("No running simulators").font(type_::TITLE.lh(20.0)).color(t.text))
        .child(text("Launch an APK from the sidebar or drop one here, or start one with").font(type_::BODY).color(t.text_secondary))
        .child(text("apksim --control auto app-debug.apk").font(type_::BODY.mono()).color(t.text))
}

// ── the right-hand panel ───────────────────────────────────────────────────

fn panel(s: &State, t: Theme, dark: bool) -> El {
    let ui = Ui { t, dark };
    const TABS: [(&str, &str, Tab); 5] = [("tab-device", "Device", Tab::Device), ("tab-manage", "App", Tab::App), ("tab-inspect", "Inspector", Tab::Inspect),
        ("tab-debug", "Debug", Tab::Debug), ("tab-log", "Log", Tab::Log)];
    let tabs = ui.segmented(PANEL - 32.0, "tab", &TABS.map(|(key, label, _)| (key.to_owned(), label)), TABS.iter().position(|x| x.2 == s.tab), |s, i| {
        s.tab = TABS[i].2;
        crate::inspect::sync(s);
        crate::manage::shown(s);
        crate::debug::sync(s);
    });
    let frame = col().w(PANEL).h_full().padding(16.0).gap(16.0).fill(t.bg).child(tabs).children(crate::manage::banner(s, ui));
    let body = if s.current().is_none() && !(s.tab == Tab::Debug && s.debug.keeps()) {
        text("Select a simulator to control it.").key("pane-none").font(type_::BODY).color(t.text_secondary)
    } else {
        let (key, pane) = match s.tab {
            Tab::Device => ("pane-device", crate::settings::view(s, ui)),
            Tab::App => ("pane-manage", crate::manage::view(s, ui)),
            Tab::Inspect => ("pane-inspect", crate::inspect::view(s, ui)),
            Tab::Debug => ("pane-debug", crate::debug::view(s, ui)),
            Tab::Log => ("pane-log", log(s, ui)),
        };
        // These may be long, so they show only the rows in sight and scroll themselves.
        if matches!(s.tab, Tab::Inspect | Tab::Debug | Tab::Log) { return frame.child(col().key(key).w_full().grow(1.0).shrink().min_h(0.0).child(pane)); }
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
