//! The window: running simulators on the left, the live screen in the middle, and the controls,
//! UI tree and command log on the right.

use rune::tok::{self, Theme, radius, type_};
use rune::{Color, Cx, Drag, El, KeyEvent, MagnifyEvent, Phase, ScrollSpec, SurfaceFit, Tx, WheelEvent, col, el, row, text, text_input};

use crate::model::{NO_RADIO, Picture, State, Tab};

const SIDEBAR: f32 = 272.0;
const PANEL: f32 = 380.0;
/// The most the screen may take of the middle column.
const FIT: (f32, f32) = (420.0, 560.0);
/// What a skin, or without one the plain border, may add to that.
const BORDER: f32 = 8.0;
/// How wide the buttons under the screen are in one row.
const NAV_W: f32 = 330.0;
/// The permissions with a chip: its key, its label, and what it grants, in apksim's short names.
const PERMISSIONS: &[(&str, &str, &[&str])] = &[
    ("camera", "Camera", &["CAMERA"]),
    ("mic", "Microphone", &["RECORD_AUDIO"]),
    ("location", "Location", &["ACCESS_FINE_LOCATION", "ACCESS_COARSE_LOCATION"]),
    ("notify", "Notifications", &["POST_NOTIFICATIONS"]),
    ("photos", "Photos", &["READ_MEDIA_IMAGES"]),
    ("contacts", "Contacts", &["READ_CONTACTS"]),
    ("calendar", "Calendar", &["READ_CALENDAR"]),
    ("bluetooth", "Bluetooth", &["BLUETOOTH_CONNECT", "BLUETOOTH_SCAN"]),
];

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

/// Time zones with a chip: one with no summer time, two that change theirs on different days, one half an
/// hour off, and one a day ahead of the west.
const ZONES: &[(&str, &str)] = &[("UTC", "UTC"), ("America/New_York", "New York"), ("Europe/London", "London"), ("Asia/Kolkata", "Kolkata"), ("Asia/Tokyo", "Tokyo")];

/// A device preset's name for people: its skin's title if it has one, else made from the name.
fn device_label(s: &State, name: &str) -> String {
    match name {
        "tv" => return "TV".into(),
        "auto" => return "Car".into(),
        "watch-small" => return "Small watch".into(),
        "watch-large" => return "Large watch".into(),
        _ => {}
    }
    if let Some(k) = s.skins.iter().find(|k| k.name == name) { return k.title.clone(); }
    name.split('-').map(plain).collect::<Vec<_>>().join(" ")
}

/// `RECORD_AUDIO` or `com.example.permission.READ_THINGS` in words.
pub(crate) fn plain(permission: &str) -> String {
    let words = permission.rsplit('.').next().unwrap_or(permission).to_lowercase().replace('_', " ");
    let mut c = words.chars();
    c.next().map(|f| f.to_uppercase().chain(c).collect()).unwrap_or_default()
}

pub(crate) fn group(t: Theme, label: &str, body: El) -> El {
    col().w_full().gap(8.0).child(heading(t, label)).child(body)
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
                .on_press(move |s: &mut State| s.select(port)),
        );
    }
    if s.instances.is_empty() {
        list = list.child(text("Nothing running").font(type_::BODY).color(t.text_secondary).px(10.0).py(6.0));
    }

    let chosen = s.apk.as_ref().and_then(|p| p.file_name()).map(|n| n.to_string_lossy().into_owned());
    let picker = row().key("apk").role("button").label(chosen.clone().unwrap_or_else(|| "Choose an APK".into())).focusable(true)
        .w_full().h(34.0).px(10.0).gap(8.0).center_y().radius(radius::SM).fill(t.control_track).hover(t.hover).press(t.press)
        .child(text(chosen.clone().unwrap_or_else(|| "Choose an APK…".into())).font(type_::BODY)
            .color(if chosen.is_some() { t.text } else { t.text_secondary }).grow(1.0).shrink().truncate_middle())
        .child(text("Browse").font(type_::LABEL).color(accent))
        .on_press(|s: &mut State, tx: &mut Tx| s.choose_apk(false, tx));
    let go = el().key("launch").role("button").label("Launch").focusable(true).w_full().h(32.0).center().radius(radius::SM)
        .fill(accent).press_scale(0.98)
        .child(text("Launch").font(type_::TITLE).color(Color::WHITE))
        // Nothing chosen yet: choose first, then launch it.
        .on_press(|s: &mut State, tx: &mut Tx| if s.apk.is_some() { s.launch() } else { s.choose_apk(true, tx) });
    let mut launch = col().w_full().gap(8.0).child(heading(t, "Launch an APK")).child(picker).child(go);
    if let Some(note) = &s.note {
        let (msg, color) = match note { Ok(m) => (m.as_str(), t.text_secondary), Err(e) => (e.as_str(), tok::accent(3, dark)) };
        launch = launch.child(text(msg.to_owned()).key("note").font(type_::LABEL).color(color).wrap());
    }

    col().w(SIDEBAR).h_full().padding(16.0).gap(18.0).fill(t.card)
        .child(col().gap(2.0)
            .child(text("apksim").font(type_::TITLE.lh(20.0)).color(t.text))
            .child(text("Simulator console").font(type_::LABEL).color(t.text_secondary)))
        .child(col().w_full().gap(8.0).grow(1.0).shrink().min_h(0.0)
            .child(heading(t, &format!("Running · {}", s.instances.len())))
            .child(list.scroll(ScrollSpec { stick_bottom: false }).shrink().min_h(0.0)))
        .child(launch)
}

// ── the screen ─────────────────────────────────────────────────────────────

/// `room`: what the stage has in the window, once that is known.
fn stage(s: &State, t: Theme, dark: bool, room: Option<[f32; 2]>) -> El {
    let [room_w, room_h] = room.unwrap_or([1160.0, 720.0]);
    // Narrow, the buttons under the screen take two rows. They, the lines around them and the gaps are what the screen leaves free.
    let two_rows = room_w < NAV_W + 16.0;
    let fit = (FIT.0.min(room_w - 2.0 * BORDER - 16.0).max(80.0), FIT.1.min(room_h - 2.0 * BORDER - if two_rows { 154.0 } else { 118.0 }).max(80.0));
    let body = match (s.current(), &s.shot) {
        (None, _) => empty(s, t),
        (Some(_), None) => match &s.trouble {
            Some(why) => col().key("trouble").w(360.0).items_center().gap(8.0)
                .child(text(why.title()).font(type_::TITLE.lh(20.0)).color(t.text))
                .child(text(why.detail().to_owned()).w_full().wrap().align(rune::Align::Center).font(type_::BODY).color(t.text_secondary)),
            None => text("Waiting for the first frame…").font(type_::BODY).color(t.text_secondary),
        },
        (Some(inst), Some((picture, w, h))) => {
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
            let caption = format!("{} · {}×{} px{}", inst.apk, w, h,
                s.tree.as_ref().filter(|t| !t.activity.is_empty()).map(|t| format!(" · {}", t.activity.rsplit('.').next().unwrap_or(""))).unwrap_or_default());
            let nav = row().key("nav").max_w(room_w - 16.0).flex_wrap().justify_center().gap(8.0)
                .child(chip(t, dark, "nav-back".into(), "Back", false, |s| s.send("back")))
                .child(chip(t, dark, "nav-home".into(), "Home", s.dev.behind.as_deref() == Some("home"), |s| s.send("home")))
                .child(chip(t, dark, "nav-resume".into(), "Resume", false, |s| s.send("resume")))
                .child(chip(t, dark, "nav-restart".into(), "Restart", false, |s| s.send("restart")))
                .child(chip(t, dark, "nav-pick".into(), "Pick", s.pick_mode, |s| s.pick_mode = !s.pick_mode));
            let hint = if s.pick_mode { "Click an element to inspect it" } else { "Click, hold, drag, scroll or pinch · click, then type" };
            col().items_center().gap(14.0)
                .child(match skin {
                    None => el().padding(BORDER).radius(corner + BORDER).fill(t.card).child(screen),
                    // The picture goes over the screen: it has the camera, and a hole for the rest.
                    Some((skin, picture)) => {
                        let (w, h) = (skin.frame.0 as f32 * k, skin.frame.1 as f32 * k);
                        el().key("skin").size(w, h)
                            .child(screen.absolute(skin.screen[0] as f32 * k, skin.screen[1] as f32 * k))
                            .child(el().absolute(0.0, 0.0).size(w, h).pixels_fit(picture, SurfaceFit::Stretch))
                    }
                })
                .child(text(caption).font(type_::LABEL).color(t.text_secondary).truncate_middle().max_w(FIT.0.min(room_w - 16.0)))
                .child(nav)
                .child(match &s.saved {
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
    let tab = |key: &'static str, label: &'static str, which: Tab| {
        let on = s.tab == which;
        el().key(key).role("tab").label(label).checked(on).focusable(true).grow(1.0).h(28.0).center().radius(radius::SM)
            .fill(if on { t.card } else { Color::TRANSPARENT })
            .hover(t.hover)
            .child(text(label).font(type_::LABEL).color(if on { t.text } else { t.text_secondary }))
            .on_press(move |s: &mut State| { s.tab = which; crate::inspect::sync(s); })
    };
    let tabs = row().w_full().padding(3.0).gap(2.0).radius(radius::MD).fill(t.control_track)
        .child(tab("tab-device", "Device", Tab::Device))
        .child(tab("tab-inspect", "Inspector", Tab::Inspect))
        .child(tab("tab-log", "Log", Tab::Log));
    let frame = col().w(PANEL).h_full().padding(16.0).gap(16.0).fill(t.bg).child(tabs);
    let body = if s.current().is_none() {
        text("Select a simulator to control it.").key("pane-none").font(type_::BODY).color(t.text_secondary)
    } else {
        let (key, pane) = match s.tab {
            Tab::Device => ("pane-device", device(s, t, dark)),
            Tab::Inspect => ("pane-inspect", crate::inspect::view(s, t, dark)),
            Tab::Log => ("pane-log", log(s, t)),
        };
        // This one may be long, so it shows only the rows in sight and scrolls itself.
        if s.tab == Tab::Inspect { return frame.child(col().key(key).w_full().grow(1.0).shrink().min_h(0.0).child(pane)); }
        col().key(key).w_full().child(pane)
    };
    frame
        .child(col().key("panel-body").w_full().grow(1.0).shrink().min_h(0.0).gap(18.0)
            .scroll(ScrollSpec { stick_bottom: false }).child(body))
}


fn device(s: &State, t: Theme, dark: bool) -> El {
    let d = &s.dev;
    // Each option is (value sent, label shown).
    let opts = |name: &'static str, vals: &[(&'static str, &'static str)], now: Option<&str>, verb: &'static str| {
        let mut r = row().gap(6.0);
        for &(v, label) in vals {
            r = r.child(chip(t, dark, format!("{name}-{v}"), label, now == Some(v), move |s| s.send(format!("{verb} {v}"))));
        }
        r
    };
    // A value set elsewhere that no chip stands for is named beside the heading.
    let choice = |label: &str, name: &'static str, vals: &[&'static str], now: Option<&str>, verb: &'static str| {
        let pairs: Vec<_> = vals.iter().map(|&x| (x, x)).collect();
        let mut head = row().gap(6.0).child(heading(t, label));
        if let Some(v) = now.filter(|v| !vals.contains(v)) {
            head = head.child(text(v.to_owned()).key(format!("{name}-other")).font(type_::LABEL).color(tok::accent(0, dark)));
        }
        col().w_full().gap(8.0).child(head).child(opts(name, &pairs, now, verb))
    };
    // Conditions and radios are separate: with both radios off, "online" is still offline.
    let radio = |key: &str, label: &str, name: &'static str, on: Option<bool>| chip(t, dark, key.into(), label, on == Some(true),
        move |s| s.send(format!("network {name} {}", if on == Some(true) { "off" } else { "on" })));
    let mut net_head = row().gap(6.0).child(heading(t, "Network"));
    if let Some(n) = d.net.as_deref().filter(|n| !["online", "3g", "lossy", "offline"].contains(n)) {
        let ink = if n == NO_RADIO { t.text_secondary } else { tok::accent(0, dark) };
        net_head = net_head.child(text(n.to_owned()).key("net-other").font(type_::LABEL).color(ink));
    }
    let network = col().w_full().gap(8.0).child(net_head)
        .child(opts("net", &[("online", "Online"), ("3g", "3G"), ("lossy", "Lossy"), ("offline", "Offline")], d.net.as_deref(), "network"))
        .child(row().gap(6.0).child(radio("wifi", "Wi-Fi", "wifi", d.wifi)).child(radio("cell", "Mobile data", "cellular", d.cell)));

    // A lit chip is a granted permission. Granted ones that no lit chip covers get their own.
    let has = |p: &str| d.granted.iter().any(|g| g == p);
    let toggle = |key: String, label: &str, on: bool, names: String|
        chip(t, dark, key, label, on, move |s| s.send(format!("permission {} {names}", if on { "revoke" } else { "grant" })));
    let mut chips = vec![];
    let mut covered: Vec<&str> = vec![];
    for (key, label, names) in PERMISSIONS {
        let on = names.iter().all(|n| has(n));
        if on { covered.extend(*names); }
        chips.push(toggle(format!("perm-{key}"), label, on, names.join(" ")));
    }
    for p in d.granted.iter().filter(|p| !covered.contains(&p.as_str())) { chips.push(toggle(format!("perm-{p}"), &plain(p), true, p.clone())); }
    if !d.granted.is_empty() { chips.push(chip(t, dark, "perm-reset".into(), "Reset all", false, |s| s.send("permission reset"))); }
    let wrap = |chips: Vec<El>| chips.into_iter().fold(row().w_full().flex_wrap().gap(6.0), El::child);
    let permissions = wrap(chips);


    let titled = |label: &str, key: &'static str, other: Option<&str>, body: El| {
        let mut head = row().gap(6.0).child(heading(t, label));
        if let Some(o) = other { head = head.child(text(o.to_owned()).key(key).font(type_::LABEL).color(tok::accent(0, dark))); }
        col().w_full().gap(8.0).child(head).child(body)
    };

    // Every device the instance knows, then any other size.
    let now = d.device.as_deref().map(|n| if n == "wear" { "watch" } else { n });
    let names = s.devices();
    let mut head = row().gap(6.0).child(heading(t, "Device"));
    if let Some(n) = now.filter(|n| !names.contains(n)) { head = head.child(text(n.to_owned()).key("dev-other").font(type_::LABEL).color(tok::accent(0, dark))); }
    if let Some((w, h)) = d.size { head = head.child(text(format!("{w} × {h} dp")).key("dev-size").font(type_::LABEL).color(t.text_secondary)); }
    let mut devices = col().w_full().gap(8.0).child(head)
        .child(wrap(names.iter().map(|n| {
            let cmd = format!("device {n}");
            chip(t, dark, format!("dev-{n}"), &device_label(s, n), now == Some(n), move |s| s.send(cmd.clone()))
        }).collect()))
        .child(row().w_full().gap(6.0)
            .child(row().h(28.0).px(10.0).grow(1.0).min_w(0.0).center_y().radius(radius::SM).fill(t.control_off)
                .child(text_input(&s.size, type_::LABEL).key("size").label("Custom size").single_line().grow(1.0).color(t.text)
                    .placeholder("Custom size in dp: 412x915", t.text_secondary)
                    .on_edit(|s: &mut State| &mut s.size)
                    .on_input_change(|s: &mut State, _| s.size_error = None)
                    .on_submit(|s: &mut State, _| s.set_size())))
            .child(chip(t, dark, "size-set".into(), "Set", false, State::set_size)));
    if let Some(e) = &s.size_error { devices = devices.child(text(e.clone()).key("size-error").w_full().wrap().font(type_::LABEL).color(tok::accent(3, dark))); }

    // Folding devices are left out for now.
    let on = d.skin.as_ref().map(|k| k.name.as_str());
    let flat: Vec<_> = s.skins.iter().filter(|k| k.kind != "foldable").collect();
    let mut chips = vec![chip(t, dark, "skin-off".into(), "None", on.is_none(), |s| s.send("skin off"))];
    for k in &flat {
        let cmd = format!("skin {}", k.name);
        chips.push(chip(t, dark, format!("skin-{}", k.name), &k.title, on == Some(k.name.as_str()), move |s| s.send(cmd.clone())));
    }
    let skins = titled("Skin", "skin-other", on.filter(|n| !flat.iter().any(|k| k.name == *n)), wrap(chips));

    let mac = s.zone.as_deref().filter(|m| !ZONES.iter().any(|z| z.0 == *m));
    let zones: Vec<_> = mac.map(|m| (m, "This Mac")).into_iter().chain(ZONES.iter().copied()).collect();
    let zone = d.zone.as_deref();
    let zones = titled("Time zone", "zone-other", zone.filter(|z| !zones.iter().any(|c| c.0 == *z)), wrap(zones.iter().map(|(z, label)| {
        let cmd = format!("timezone {z}");
        chip(t, dark, format!("zone-{z}"), label, zone == Some(z), move |s| s.send(cmd.clone()))
    }).collect()));

    let memory = col().w_full().gap(8.0)
        .child(["moderate", "low", "critical"].into_iter().fold(row().gap(6.0), |r, level|
            r.child(chip(t, dark, format!("mem-{level}"), &plain(level), false, move |s| s.send(format!("memory {level}"))))))
        .child(match &d.memory {
            None => text("Warns the app that memory is short. What it frees is up to it.").key("mem-hint").w_full().wrap().font(type_::LABEL).color(t.text_secondary),
            Some(Ok(level)) => text(format!("Sent the {level} warning")).key("mem-ok").w_full().wrap().font(type_::LABEL).color(t.text_secondary),
            Some(Err(e)) => text(e.clone()).key("mem-failed").w_full().wrap().font(type_::LABEL).color(tok::accent(3, dark)),
        });

    let mut process = col().w_full().gap(8.0)
        .child(row().child(chip(t, dark, "death".into(), "Process death", false, |s| s.send("process-death"))));
    process = process.child(match &d.rebuilt {
        None => text("Rebuilds every screen from its saved state. Not a cold start: statics survive.").key("death-hint").w_full().wrap().font(type_::LABEL).color(t.text_secondary),
        Some(Ok(r)) => text(r.trim_start_matches("ok, ").to_owned()).key("death-ok").w_full().wrap().font(type_::LABEL).color(t.text_secondary),
        Some(Err(e)) => text(e.clone()).key("death-failed").w_full().wrap().font(type_::LABEL).color(tok::accent(3, dark)),
    });

    col().w_full().gap(18.0)
        .child(group(t, "Appearance", row().gap(6.0)
            .child(chip(t, dark, "app-light".into(), "Light", d.dark == Some(false), |s| s.send("appearance light")))
            .child(chip(t, dark, "app-dark".into(), "Dark", d.dark == Some(true), |s| s.send("appearance dark")))))
        .child(devices)
        .child(skins)
        .child(choice("Font scale", "font", &["0.85", "1.0", "1.3", "1.5"], d.font.as_deref(), "fontscale"))
        .child(choice("Locale", "loc", &["en-US", "fr-FR", "ja-JP", "ar-EG"], d.locale.as_deref(), "locale"))
        .child(zones)
        .child(choice("Animation speed", "anim", &["0", "1", "10"], d.anim.as_deref(), "animscale"))
        .child(group(t, "Device state", row().gap(6.0)
            .child(chip(t, dark, "lock".into(), "Lock", d.behind.as_deref() == Some("lock"), |s| s.send("lock")))
            .child(chip(t, dark, "unlock".into(), "Unlock", false, |s| s.send("unlock")))))
        .child(network)
        .child(group(t, "Permissions", permissions))
        .child(group(t, "Memory pressure", memory))
        .child(group(t, "Saved state", process))
}

fn log(s: &State, t: Theme) -> El {
    if s.log.is_empty() {
        return text("Commands you send appear here.").font(type_::BODY).color(t.text_secondary);
    }
    let mut c = col().key("log").w_full().gap(8.0);
    for (i, l) in s.log.iter().enumerate().rev() {
        let (reply, color) = match &l.reply { Ok(r) => (r.as_str(), t.text_secondary), Err(e) => (e.as_str(), tok::accent(3, true)) };
        c = c.child(col().key(format!("log-{i}")).w_full().gap(2.0)
            .child(text(format!("› {}", l.cmd)).font(type_::BODY.mono()).color(t.text).wrap())
            .child(text(reply.to_owned()).font(type_::LABEL).color(color).wrap()));
    }
    c
}
