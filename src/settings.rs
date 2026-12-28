//! The Device tab: what the simulated device is set to. Every control shows what the simulator says it is.

use rune::tok::{radius, space, type_};
use rune::{El, PopupItem, PopupMenu, col, row, text, text_input};

use crate::model::{NO_RADIO, State};
use crate::ui::{Ui, choices};
use crate::view::plain;

/// What is unfolded.
#[derive(Default)]
pub struct Settings { pub size_open: bool, pub permissions_open: bool }

/// Each permission's key, its label, and what it grants, in apksim's short names.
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

/// One with no summer time, two that change theirs on different days, one half an hour off, and one a day
/// ahead of the west.
const ZONES: &[(&str, &str)] = &[("UTC", "UTC"), ("America/New_York", "New York"), ("Europe/London", "London"), ("Asia/Kolkata", "Kolkata"), ("Asia/Tokyo", "Tokyo")];

const LOCALES: &[(&str, &str)] = &[("en-US", "English (US)"), ("fr-FR", "French"), ("ja-JP", "Japanese"), ("ar-EG", "Arabic, right to left")];

const FONTS: &[(&str, &str)] = &[("0.85", "85%"), ("1.0", "100%"), ("1.3", "130%"), ("1.5", "150%")];
const NETWORKS: &[(&str, &str)] = &[("online", "Online"), ("3g", "3G"), ("lossy", "Lossy"), ("offline", "Offline")];
/// apksim's `animscale` is how many times longer they take.
const ANIMATIONS: &[(&str, &str)] = &[("0", "Off"), ("1", "Normal"), ("10", "Slow")];
const MEMORY: &[&str] = &["moderate", "low", "critical"];

/// In the device menu, what opens the field for a size.
const CUSTOM: &str = "custom";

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
    // A typed size stays as typed.
    if name.starts_with(|c: char| c.is_ascii_digit()) { return name.replacen('x', " × ", 1); }
    name.split('-').map(plain).collect::<Vec<_>>().join(" ")
}

/// The device the simulator is, by the name it has in the list.
fn device_now(s: &State) -> Option<&str> { s.dev.device.as_deref().map(|n| if n == "wear" { "watch" } else { n }) }

fn device_menu(s: &State) -> PopupMenu {
    // The kinds of device first, then the phones one can buy.
    let (models, kinds): (Vec<_>, Vec<_>) = s.devices().into_iter().partition(|n| s.skins.iter().any(|k| k.name == *n) || n.starts_with("galaxy"));
    let now = device_now(s);
    let mut m = choices(kinds.iter().map(|n| (*n, device_label(s, n))), now.filter(|n| !models.contains(n)));
    if !models.is_empty() { m = m.separator().items(models.iter().map(|n| PopupItem::new(*n, device_label(s, n)).checked(now == Some(n)))); }
    m = m.separator().item(PopupItem::new(CUSTOM, "Custom Size…"));
    match now { Some(n) => m.selected(n), None => m }
}

/// The skins on offer. Folding devices are left out for now.
fn skins(s: &State) -> impl Iterator<Item = &crate::skin::SkinInfo> { s.skins.iter().filter(|k| k.kind != "foldable") }

/// The zones on offer: this Mac's own first, unless it is one of the others.
fn zones(s: &State) -> Vec<(&str, String)> {
    let mac = s.zone.as_deref().filter(|m| !ZONES.iter().any(|z| z.0 == *m));
    mac.map(|m| (m, format!("This Mac ({})", city(m)))).into_iter().chain(ZONES.iter().map(|(z, l)| (*z, (*l).to_owned()))).collect()
}

fn city(zone: &str) -> String { zone.rsplit('/').next().unwrap_or(zone).replace('_', " ") }

/// Segments that send `VERB VALUE`, their keys `NAME-VALUE`.
fn few(ui: Ui, name: &str, verb: &'static str, w: f32, all: &'static [(&str, &str)], now: Option<&str>) -> El {
    let items: Vec<_> = all.iter().map(|(v, label)| (format!("{name}-{v}"), *label)).collect();
    ui.segmented(w, "segment", &items, all.iter().position(|(v, _)| now == Some(*v)), move |s, i| s.send(format!("{verb} {}", all[i].0)))
}

pub fn view(s: &State, ui: Ui) -> El {
    col().w_full().gap(22.0).pb(space::S2)
        .child(display(s, ui)).child(region(s, ui)).child(network(s, ui)).child(system(s, ui)).child(permissions(s, ui))
}

fn display(s: &State, ui: Ui) -> El {
    let d = &s.dev;
    let themes = [("app-light".to_owned(), "Light"), ("app-dark".to_owned(), "Dark")];
    let device = device_now(s).map_or_else(|| "…".into(), |n| device_label(s, n));
    let mut rows = vec![
        ui.row("Appearance", None, ui.segmented(132.0, "segment", &themes, d.dark.map(usize::from), |s, i| s.send(["appearance light", "appearance dark"][i]))),
        ui.row("Device", d.size.map(|(w, h)| ui.note("dev-size", format!("{w} × {h} dp"))), ui.menu("pick-device", "Device", &device, device_menu, |s, id| {
            s.settings.size_open = id == CUSTOM;
            s.size_error = None;
            if id != CUSTOM { s.send(format!("device {id}")); }
        })),
    ];
    if s.settings.size_open { rows.push(size(s, ui)); }
    let on = d.skin.as_ref().map(|k| k.name.as_str());
    let skin = on.map_or_else(|| "None".into(), |n| device_label(s, n));
    rows.push(ui.row("Frame", None, ui.menu("pick-skin", "Frame", &skin, |s| {
        let on = s.dev.skin.as_ref().map_or("off", |k| k.name.as_str());
        choices([("off", "None".to_owned())].into_iter().chain(skins(s).map(|k| (k.name.as_str(), k.title.clone()))), Some(on))
    }, |s, id| s.send(format!("skin {id}")))));
    let font = d.font.as_deref();
    // One set elsewhere that no segment stands for.
    let other = font.filter(|f| !FONTS.iter().any(|(v, _)| v == f)).map(|f| ui.note("font-other", f.parse::<f32>().map_or_else(|_| f.to_owned(), |x| format!("{:.0}%", x * 100.0))));
    rows.push(ui.row("Text size", other, few(ui, "font", "fontscale", 208.0, FONTS, font)));
    ui.section("Display", rows, None)
}

/// The field for a size, under the device.
fn size(s: &State, ui: Ui) -> El {
    col().key("size-row").w_full().px(space::S2).py(space::S2).gap(6.0)
        .child(row().w_full().gap(space::S2)
            .child(row().h(26.0).px(10.0).grow(1.0).min_w(0.0).center_y().radius(radius::MD).fill(ui.t.control_track)
                .child(text_input(&s.size, type_::LABEL).key("size").label("Custom size").single_line().grow(1.0).color(ui.t.text)
                    .placeholder("Width × height, like 412x915", ui.t.text_secondary)
                    .on_edit(|s: &mut State| &mut s.size)
                    .on_input_change(|s: &mut State, _| s.size_error = None)
                    .on_submit(|s: &mut State, _| s.set_size())))
            .child(ui.button("size-set", "Set", State::set_size)))
        .children(s.size_error.as_ref().map(|e| ui.error("size-error", e.clone())))
}

fn region(s: &State, ui: Ui) -> El {
    let label = |all: &[(&str, String)], now: Option<&str>| now.map_or_else(|| "…".into(), |n| all.iter().find(|(v, _)| *v == n).map_or_else(|| n.to_owned(), |(_, l)| l.clone()));
    fn locales() -> Vec<(&'static str, String)> { LOCALES.iter().map(|(v, l)| (*v, (*l).to_owned())).collect() }
    let (locale, zone) = (label(&locales(), s.dev.locale.as_deref()), label(&zones(s), s.dev.zone.as_deref()));
    ui.section("Language and region", vec![
        ui.row("Language", None, ui.menu("pick-locale", "Language", &locale, |s| choices(locales(), s.dev.locale.as_deref()), |s, id| s.send(format!("locale {id}")))),
        ui.row("Time zone", None, ui.menu("pick-zone", "Time zone", &zone, |s| choices(zones(s), s.dev.zone.as_deref()), |s, id| s.send(format!("timezone {id}")))),
    ], None)
}

fn network(s: &State, ui: Ui) -> El {
    let d = &s.dev;
    // Conditions and radios are separate: with both radios off, "online" is still offline.
    let radio = |key: &str, label: &str, name: &'static str, on: Option<bool>| {
        let on = on == Some(true);
        ui.switch_row(key, label, on, move |s| s.send(format!("network {name} {}", if on { "off" } else { "on" })))
    };
    let other = d.net.as_deref().filter(|n| !NETWORKS.iter().any(|(v, _)| v == n));
    ui.section("Network", vec![
        ui.row("Connection", None, few(ui, "net", "network", 222.0, NETWORKS, d.net.as_deref())),
        radio("wifi", "Wi-Fi", "wifi", d.wifi),
        radio("cell", "Mobile data", "cellular", d.cell),
    ], other.map(|n| ui.note("net-other", if n == NO_RADIO { "Offline: Wi-Fi and mobile data are both off.".to_owned() } else { format!("Now: {n}") })))
}

fn system(s: &State, ui: Ui) -> El {
    let d = &s.dev;
    let locked = d.behind.as_deref() == Some("lock");
    let memory = d.memory.as_ref().map(|m| match m {
        Ok(level) => ui.note("mem-ok", format!("Sent: {level}")),
        Err(e) => ui.error("mem-failed", e.clone()),
    });
    let process = match &d.rebuilt {
        None => ui.note("death-hint", "Rebuilds the screens from saved state"),
        Some(Ok(r)) => ui.note("death-ok", r.trim_start_matches("ok, ").to_owned()),
        Some(Err(e)) => ui.error("death-failed", e.clone()),
    };
    ui.section("System", vec![
        ui.row("Animations", d.anim.is_none().then(|| ui.note("anim-unknown", "Not reported")), few(ui, "anim", "animscale", 186.0, ANIMATIONS, d.anim.as_deref())),
        ui.switch_row("lock", "Screen lock", locked, move |s| s.send(if locked { "unlock" } else { "lock" })),
        ui.row("Memory warning", memory, ui.menu("pick-memory", "Memory warning", "Send", |_| choices(MEMORY.iter().map(|l| (*l, plain(l))), None), |s, id| s.send(format!("memory {id}")))),
        ui.row("Process death", Some(process), ui.button("death", "Simulate", |s| s.send("process-death"))),
    ], None)
}

fn permissions(s: &State, ui: Ui) -> El {
    let d = &s.dev;
    // Granted ones that no switch below stands for get their own.
    let has = |p: &str| d.granted.iter().any(|g| g == p);
    let mut covered: Vec<&str> = vec![];
    let mut all: Vec<(String, String, bool, String)> = vec![];
    for (key, label, names) in PERMISSIONS {
        let on = names.iter().all(|n| has(n));
        if on { covered.extend(*names); }
        all.push((format!("perm-{key}"), (*label).to_owned(), on, names.join(" ")));
    }
    for p in d.granted.iter().filter(|p| !covered.contains(&p.as_str())) { all.push((format!("perm-{p}"), plain(p), true, p.clone())); }
    let allowed = all.iter().filter(|p| p.2).count();
    let open = s.settings.permissions_open;
    // Folded, the names of the allowed ones say more than their number.
    let names = all.iter().filter(|p| p.2).map(|p| p.1.as_str()).collect::<Vec<_>>().join(", ");
    let says = if allowed == 0 { "None allowed".to_owned() } else if open { format!("{allowed} allowed") } else { names };
    let head = row().key("permissions").role("button").label(format!("Permissions: {says}")).expanded(open).focusable(true)
        .w_full().min_h(42.0).px(space::S2).py(6.0).gap(space::S3).center_y().radius(radius::MD).hover(ui.t.hover).press(ui.t.press)
        .child(text(says).font(type_::BODY).color(if allowed == 0 { ui.t.text_secondary } else { ui.t.text }).grow(1.0).shrink().min_w(0.0).truncate())
        .child(ui.arrow(open))
        .on_press(|s: &mut State| s.settings.permissions_open = !s.settings.permissions_open);
    let mut rows = vec![head];
    if open {
        rows.extend(all.into_iter().map(|(key, label, on, names)|
            ui.switch_row(key, &label, on, move |s| s.send(format!("permission {} {names}", if on { "revoke" } else { "grant" })))));
        if allowed > 0 { rows.push(ui.row("All of them", None, ui.button("perm-reset", "Reset All", |s| s.send("permission reset")))); }
    }
    ui.section("Permissions", rows, None)
}
