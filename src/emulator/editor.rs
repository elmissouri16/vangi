//! The part of the Android window that makes a virtual device, and changes one.

use rune::tok::{space, type_};
use rune::{El, PopupItem, PopupMenu, TextEdit, Tx, col, el, row, text, text_input};

use super::camera::Access;
use super::disk::What;
use super::make::{Eye, MODELS, Model, Setup, TABLETS, free_name, least};
use super::{getting, manager, virt};
use crate::model::State;
use crate::ui::{NOTE, Ui};

/// Choices, in MB.
const MEMORY: [u32; 7] = [1024, 2048, 3072, 4096, 6144, 8192, 12288];
const STORAGE: [u32; 7] = [2048, 4096, 6144, 8192, 16384, 32768, 65536];
const CORES: [u32; 6] = [1, 2, 4, 6, 8, 10];
const CUSTOM: &str = "custom";
const GET: &str = "get";

pub struct Editor {
    /// The device that is changed, and what it was set to. `None`: a new one.
    pub of: Option<(String, Setup)>,
    /// Never started: its Android and its storage can still change.
    fresh: bool,
    pub now: Setup,
    name: TextEdit,
    /// The name as it was made up here. It follows the model until someone types another.
    given: String,
    /// A screen of its own: the fields for it are there.
    custom: bool,
    size: TextEdit,
    dpi: TextEdit,
    saving: bool,
    error: Option<String>,
}

// ── what it does ───────────────────────────────────────────────────────────

fn names(s: &State, but: Option<&str>) -> Vec<String> { s.android.held.iter().flat_map(|h| &h.devices).filter(|d| Some(d.id.as_str()) != but).map(|d| d.name.clone()).collect() }

fn free(s: &State, want: &str) -> String { let all = names(s, None); free_name(want, &all.iter().map(String::as_str).collect::<Vec<_>>()) }

fn put(s: &mut State, of: Option<(String, Setup)>, fresh: bool, now: Setup, given: String) {
    let custom = now.model.is_none();
    let (size, dpi) = (format!("{} x {}", now.size.0, now.size.1), now.dpi.to_string());
    s.android.edit = Some(Editor { name: TextEdit::new(now.name.clone()), size: TextEdit::new(size), dpi: TextEdit::new(dpi), of, fresh, now, given, custom, saving: false, error: None });
    s.android.clear();
}

/// A new one, with the newest Android that is here and has a home screen.
pub fn new(s: &mut State) {
    let version = {
        let all: Vec<_> = s.android.held.iter().flat_map(|h| &h.versions).filter(|v| v.whole && v.foreign.is_none()).collect();
        all.iter().find(|v| !v.kind.starts_with("For tests")).or(all.first()).map(|v| v.path.clone()).unwrap_or_default()
    };
    let mut now = Setup::new(version);
    now.name = free(s, &now.name);
    let given = now.name.clone();
    put(s, None, true, now, given);
    suggest(s);
}

/// With no Android here, the newest that Google has. It is loaded once the device is made.
pub fn suggest(s: &mut State) {
    let Some(path) = getting::newest(s).map(|o| o.path.clone()) else { return };
    if let Some(e) = s.android.edit.as_mut().filter(|e| e.of.is_none() && e.now.version.is_empty()) { e.now.version = path; }
}

/// One that is there.
pub fn open(s: &mut State, id: &str) {
    let id = id.to_owned();
    s.background(move |b| { let set = b.setup(&id); (id, set) }, |s, (id, set)| {
        if let Some((set, fresh)) = set {
            if set.sees() { manager::may(s, false); }
            put(s, Some((id, set.clone())), fresh, set, String::new());
        }
        true
    });
}

/// A new one that is set like this one, with nothing in it.
fn again(s: &mut State) {
    let Some(e) = &s.android.edit else { return };
    let mut now = e.now.clone();
    now.name = free(s, &format!("{} copy", now.name.trim()));
    put(s, None, true, now, String::new());
}

pub fn close(s: &mut State) { s.android.edit = None; s.android.clear(); }

/// A version was asked for from here: the device is to have it.
pub fn chosen(s: &mut State, path: &str) { if let Some(e) = &mut s.android.edit { e.now.version = path.to_owned(); e.error = None; s.android.get.open = false; } }

fn pick_model(s: &mut State, id: &str) {
    let given = s.android.edit.as_ref().is_some_and(|e| !e.given.is_empty() && e.name.text == e.given);
    let name = MODELS.iter().find(|m| m.id == id).map(|m| free(s, m.name));
    let Some(e) = &mut s.android.edit else { return };
    e.error = None;
    e.custom = id == CUSTOM;
    match MODELS.iter().find(|m| m.id == id) { Some(m) => e.now.like(m), None => e.now.model = None }
    (e.size, e.dpi) = (TextEdit::new(format!("{} x {}", e.now.size.0, e.now.size.1)), TextEdit::new(e.now.dpi.to_string()));
    if let Some(n) = name.filter(|_| given) { (e.name, e.given) = (TextEdit::new(n.clone()), n); }
}

/// What the fields say, or why it cannot be.
fn filled(e: &Editor) -> Result<Setup, String> {
    let mut now = e.now.clone();
    now.name = e.name.text.trim().to_owned();
    if e.custom {
        let size = e.size.text.split(['x', 'X', '×', '*']).map(|n| n.trim().parse().ok()).collect::<Option<Vec<u32>>>();
        let Some(&[w, h]) = size.as_deref() else { return Err("Type the screen’s width and height in pixels, like 1080 x 2400.".into()) };
        now.size = (w, h);
        now.dpi = e.dpi.text.trim().parse().map_err(|_| "Type the density as a number, like 420.")?;
    }
    if e.of.is_none() { now = now.raised(); }
    now.wrong().map_or(Ok(now), Err)
}

fn save(s: &mut State) {
    let Some(e) = s.android.edit.as_mut().filter(|e| !e.saving) else { return };
    let now = match filled(e) { Ok(n) => n, Err(why) => { e.error = Some(why); return; } };
    if e.of.as_ref().is_some_and(|(_, old)| *old == now) { return close(s); }
    e.saving = true;
    e.error = None;
    let of = e.of.clone();
    s.background(move |b| {
        let done = match &of { None => b.make(&now), Some((id, old)) => b.change(id, old, &now).map(|()| id.clone()) };
        (now, of.is_none(), done)
    }, |s, (now, new, done)| {
        match done {
            Ok(id) => {
                let runs = s.android.held.iter().flat_map(|h| &h.devices).any(|d| d.id == id && manager::runs(s, d));
                close(s);
                let here = s.android.held.iter().flat_map(|h| &h.versions).any(|v| v.path == now.version && v.whole);
                if !here && !now.version.is_empty() && !getting::on_the_way(s).any(|p| p == now.version) { getting::want(s, &now.version); }
                s.android.done = Some(if new { format!("Made {}.", now.name) } else if runs { format!("Saved. {} takes it over at its next start.", now.name) } else { format!("Saved {}.", now.name) });
            }
            Err(why) => if let Some(e) = &mut s.android.edit { (e.saving, e.error) = (false, Some(why)); },
        }
        manager::look(s);
        true
    });
}

/// For a picture.
pub fn scene(s: &mut State, change: bool) { if change { open(s, "tests"); s.drain(); } else { new(s); } }

/// The same, set to the Mac's camera, which macOS refuses.
pub fn refused(s: &mut State) { set(s, |n| (n.front, n.back) = (Eye::Mac, Eye::Mac)); s.android.camera = Some(Access::No); }

// ── what it looks like ─────────────────────────────────────────────────────

fn gb(mb: u32) -> String { match mb { 0 => "Automatic".into(), m if m % 1024 == 0 => format!("{} GB", m / 1024), m if m % 512 == 0 => format!("{:.1} GB", m as f32 / 1024.0), m => format!("{m} MB") } }

/// `Android 16 · Google Play`, for a version that is here or elsewhere.
fn version_name(path: &str) -> String {
    let mut parts = path.split('/');
    let (platform, tag) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
    if platform.is_empty() { return "Choose…".into(); }
    format!("{} · {}", virt::version(platform).0, super::disk::kind(tag))
}

fn versions(s: &State) -> PopupMenu {
    let now = s.android.edit.as_ref().map(|e| e.now.version.clone()).unwrap_or_default();
    let mut all: Vec<String> = s.android.held.iter().flat_map(|h| &h.versions).filter(|v| v.whole && v.foreign.is_none()).map(|v| v.path.clone()).collect();
    for p in getting::on_the_way(s).filter(|p| !super::store::is_tool(p)).chain((!now.is_empty()).then(|| now.clone())) { if !all.contains(&p) { all.push(p); } }
    let api = |p: &str| virt::version(p.split('/').next().unwrap_or_default()).1;
    let twice = |p: &String| all.iter().filter(|o| version_name(o) == version_name(p)).count() > 1;
    let items = all.iter().map(|p| PopupItem::new(p.clone(), if twice(p) { format!("{} · API {}", version_name(p), api(p)) } else { version_name(p) }).checked(*p == now));
    PopupMenu::new().items(items).separator().item(PopupItem::new(GET, "Get Another…"))
}

fn models(s: &State) -> PopupMenu {
    let now = s.android.edit.as_ref().and_then(|e| e.now.model.clone());
    let item = |m: &Model| PopupItem::new(m.id, m.name).checked(now.as_deref() == Some(m.id));
    let own = now.as_ref().filter(|n| !MODELS.iter().any(|m| m.id == **n));
    let mut menu = PopupMenu::new();
    if let Some(n) = own { menu = menu.item(PopupItem::new(n.clone(), n.replace('_', " ")).checked(true)).separator(); }
    menu.items(MODELS[..TABLETS].iter().map(item)).separator().items(MODELS[TABLETS..].iter().map(item)).separator().item(PopupItem::new(CUSTOM, "Custom Screen…").checked(now.is_none()))
}

/// The choices that its Android leaves, from the least it needs on.
fn from(all: &[u32], least: u32) -> Vec<u32> { std::iter::once(least).chain(all.iter().copied().filter(|n| *n > least)).collect() }

/// A menu of numbers, with the present one in it.
fn numbers(all: &[u32], now: u32, name: fn(u32) -> String) -> PopupMenu {
    let mut all = all.to_vec();
    if !all.contains(&now) { all.push(now); all.sort_unstable(); }
    PopupMenu::new().items(all.into_iter().map(|n| PopupItem::new(n.to_string(), name(n)).checked(n == now)))
}

/// Edits the setup, and forgets what was wrong with it.
fn set(s: &mut State, f: impl FnOnce(&mut Setup)) { if let Some(e) = &mut s.android.edit { f(&mut e.now); e.error = None; } }
fn now<T: Default>(s: &State, f: impl Fn(&Setup) -> T) -> T { s.android.edit.as_ref().map(|e| f(&e.now)).unwrap_or_default() }

fn field(ui: Ui, e: &TextEdit, key: &'static str, label: &'static str, hint: &'static str, edit: fn(&mut Editor) -> &mut TextEdit) -> El {
    ui.field(false, text_input(e, type_::LABEL).key(key).label(label).single_line().grow(1.0).color(ui.t.text).placeholder(hint, ui.t.text_secondary)
        .on_edit(move |s: &mut State| edit(s.android.edit.as_mut().expect("the field is only there with it")))
        .on_input_change(|s: &mut State, _| if let Some(e) = &mut s.android.edit { e.error = None; })
        .on_submit(|s: &mut State, _| save(s)), None)
}

const EYES: [(&str, Eye, &str); 3] = [("none", Eye::None, "None"), ("drawn", Eye::Drawn, "Made-Up Picture"), ("mac", Eye::Mac, "This Mac’s Camera")];

fn eyes(now: Option<Eye>) -> PopupMenu { PopupMenu::new().items(EYES.iter().map(|e| PopupItem::new(e.0, e.2).checked(now == Some(e.1)))) }

fn pick_eye(s: &mut State, id: &str, side: fn(&mut Setup) -> &mut Eye) {
    let Some(eye) = EYES.iter().find(|e| e.0 == id).map(|e| e.1) else { return };
    set(s, |n| *side(n) = eye);
    // Now it is plain what the question is about.
    if eye == Eye::Mac { manager::may(s, true); }
}

fn cameras(s: &State, n: &Setup, ui: Ui) -> Vec<El> {
    let name = |e: Eye| EYES.iter().find(|x| x.1 == e).map_or("", |x| x.2);
    let now = |s: &State, f: fn(&Setup) -> Eye| s.android.edit.as_ref().map(|e| f(&e.now));
    // What is wrong stands once, below the first that has it.
    let wrong = |mac: bool| match s.android.camera.filter(|_| mac)? {
        Access::No => Some(ui.error("cameras-refused", "macOS does not let apksim UI use the camera")),
        Access::CannotAsk => Some(ui.error("cameras-finder", "Open apksim UI from Finder or the Dock: only then can it ask for the camera")),
        _ => None,
    };
    let refused = s.android.camera == Some(Access::No);
    let allow = |mac: bool| (mac && refused).then(|| ui.button("camera-settings", "Allow…", |s| if let Err(why) = super::camera::settings() { if let Some(e) = &mut s.android.edit { e.error = Some(why); } }));
    let (front, back) = (n.front == Eye::Mac, n.back == Eye::Mac && n.front != Eye::Mac);
    vec![
        ui.row("Front camera", wrong(front), row().gap(space::S2).center_y().children(allow(front))
            .child(ui.menu("pick-front", "Front camera", name(n.front), move |s| eyes(now(s, |n| n.front)), |s, id| pick_eye(s, id, |n| &mut n.front)))),
        ui.row("Back camera", wrong(back), row().gap(space::S2).center_y().children(allow(back))
            .child(ui.menu("pick-back", "Back camera", name(n.back), move |s| eyes(now(s, |n| n.back)), |s, id| pick_eye(s, id, |n| &mut n.back)))),
    ]
}

pub fn view(s: &State, e: &Editor, ui: Ui) -> El {
    let n = &e.now;
    let id = e.of.as_ref().map(|o| o.0.as_str());
    let device = id.and_then(|id| s.android.held.iter().flat_map(|h| &h.devices).find(|d| d.id == id));
    let runs = device.is_some_and(|d| manager::runs(s, d));
    // What only a device with nothing in it can change.
    let fixed = |now: String| text(now).font(NOTE).color(ui.t.text_secondary).pr(6.0);
    let here = s.android.held.iter().flat_map(|h| &h.versions).any(|v| v.path == n.version && v.whole);
    let android = if !e.fresh { ui.row("Android", Some(ui.note("android-fixed", "Fixed until its data is erased")), fixed(version_name(&n.version))) } else {
        let sub = if n.version.is_empty() { None } else if here { Some(ui.note("android-api", format!("API {}", virt::version(n.version.split('/').next().unwrap_or_default()).1))) } else {
            Some(match getting::state(s, &n.version) { Some(how) => ui.note("android-way", how), None if e.of.is_none() && getting::size(s, &n.version).is_some() => ui.note("android-comes", format!("Loaded once you make the device: {}", getting::size(s, &n.version).unwrap_or_default())), None => ui.error("android-gone", "It is not on this Mac.") }) };
        ui.row("Android", sub, ui.menu("pick-android", "Android", &version_name(&n.version), versions, |s, id| if id == GET { getting::page(s, true) } else { let id = id.to_owned(); set(s, |n| n.version = id) }))
    };
    let known = MODELS.iter().find(|m| n.model.as_deref() == Some(m.id));
    let shown = known.map(|m| m.name.to_owned()).or_else(|| n.model.as_ref().map(|m| m.replace('_', " "))).unwrap_or_else(|| "Custom Screen".into());
    let screen = format!("{}{} × {} px, {} dpi", known.map(|m| format!("{:.1} in · ", m.inches)).unwrap_or_default(), n.size.0, n.size.1, n.dpi);
    let mut main = vec![
        row().w_full().min_h(42.0).px(space::S2).py(6.0).gap(space::S3).center_y().child(text("Name").font(type_::BODY).color(ui.t.text))
            .child(el().grow(1.0)).child(row().w(260.0).child(field(ui, &e.name, "device-name", "Name", "Name", |e| &mut e.name))),
        android,
        ui.row("Model", (!e.custom).then(|| ui.note("model-screen", screen)), ui.menu("pick-model", "Model", &shown, models, pick_model)),
    ];
    if e.custom {
        main.push(ui.row("Screen", Some(ui.note("size-hint", "Width x height in pixels, and dots per inch")), row().gap(space::S2)
            .child(row().w(130.0).child(field(ui, &e.size, "device-size", "Screen size", "1080 x 2400", |e| &mut e.size))).child(row().w(64.0).child(field(ui, &e.dpi, "device-dpi", "Density", "420", |e| &mut e.dpi)))));
    }
    // What it is set to can be less than it gets.
    let gets = n.clone().raised();
    let needs = virt::version(n.version.split('/').next().unwrap_or_default()).0;
    let storage = if e.fresh { ui.row("Storage", Some(ui.note("storage-note", "The most it can hold. Only what is used takes room")), ui.menu("pick-storage", "Storage", &gb(gets.storage), |s| numbers(&from(&STORAGE, now(s, |n| least(&n.version).1)), now(s, |n| n.clone().raised().storage), gb), |s, v| if let Ok(v) = v.parse() { set(s, |n| n.storage = v) })) }
        else { ui.row("Storage", Some(ui.note("storage-fixed", "Fixed until its data is erased")), fixed(gb(gets.storage))) };
    let power = vec![
        ui.row("Memory", (!n.version.is_empty()).then(|| ui.note("ram-note", format!("{needs} needs at least {}", gb(least(&n.version).0)))), ui.menu("pick-ram", "Memory", &gb(gets.ram), |s| numbers(&from(&MEMORY, now(s, |n| least(&n.version).0)), now(s, |n| n.clone().raised().ram), gb), |s, v| if let Ok(v) = v.parse() { set(s, |n| n.ram = v) })),
        ui.row("Processor cores", None, ui.menu("pick-cores", "Processor cores", &n.cores.to_string(), |s| {
            let most = std::thread::available_parallelism().map_or(4, |n| n.get() as u32);
            numbers(&CORES.into_iter().filter(|c| *c <= most).collect::<Vec<_>>(), now(s, |n| n.cores), |n| n.to_string())
        }, |s, v| if let Ok(v) = v.parse() { set(s, |n| n.cores = v) })),
        storage,
    ];
    let parts = vec![
        ui.switch_with("set-keyboard", "Mac keyboard", Some(ui.note("keyboard-note", "Off: what you type on the Mac does not reach it")), n.keyboard, |s| set(s, |n| n.keyboard ^= true)),
        ui.switch_row("set-sound", "Sound", n.sound, |s| set(s, |n| n.sound ^= true)),
        ui.switch_with("set-quick", "Quick start", Some(ui.note("quick-note", "It goes on where it was, and keeps 2 to 3 GB on the Mac for that")), n.quick, |s| set(s, |n| n.quick ^= true)),
    ];
    let mut page = col().key("editor").w_full().gap(20.0);
    if runs { page = page.child(ui.note("editor-runs", "It is running. What you change here counts from its next start.").px(space::S3)); }
    page.child(ui.section("Device", main, None).key("editor-device")).child(ui.section("Power", power, None).key("editor-power")).child(ui.section("Parts", parts, None).key("editor-parts")).child(ui.section("Cameras", cameras(s, n, ui), None).key("editor-cameras"))
        .children(device.map(|d| {
            let (dir, id) = (d.dir.clone(), d.id.clone());
            let sure = s.android.asked.as_ref() == Some(&What::Data(id.clone()));
            let erase = if s.android.going.is_some() { fixed("Erasing…".into()) } else { ui.button("erase", "Erase…", move |s| manager::ask(s, What::Data(id.clone()))) };
            let erases = col().w_full().child(ui.row("Its data", Some(ui.note("erase-note", if e.fresh { "There is none yet" } else { "Its apps and all they have stored" })), if e.fresh { el() } else { erase }))
                .children(s.android.failed.as_ref().filter(|f| f.0 == What::Data(d.id.clone())).map(|f| ui.error("erase-failed", f.1.clone()).px(space::S2).pb(space::S2)))
                .children(sure.then(|| if runs { row().w_full().px(space::S2).pb(space::S2).gap(space::S2).center_y().child(ui.error("erase-busy", format!("{} is running. Quit it first.", d.name)).grow(1.0).shrink()).child(ui.button("erase-cancel", "Cancel", |s| s.android.asked = None)) }
                    else { ui.confirm(ui.note("erase-sure", format!("This erases all that is in {}: its apps, accounts and files. It starts as new. It cannot be undone.", d.name)).color(ui.t.text), ui.button("erase-cancel", "Cancel", |s| s.android.asked = None), ui.go("erase-go", "Erase", manager::delete)) }));
            ui.section("More", vec![
                ui.row("Another one like it", Some(ui.note("again-note", "The same settings, with nothing in it")), ui.button("duplicate", "Duplicate…", again)),
                ui.row("Its folder", None, ui.button("device-reveal", "Show in Finder", |_| {}).on_press(move |s: &mut State, tx: &mut Tx| if let Err(why) = tx.reveal_path(&dir) { if let Some(e) = &mut s.android.edit { e.error = Some(why.to_string()); } })),
                erases,
            ], None).key("editor-more")
        }))
}

/// Stands under the page, however far that is scrolled. The buttons are always in the same place: one that slid in under
/// the pointer would be clicked by mistake. For the same reason those of a new device are not those of another.
pub fn buttons(e: &Editor, ui: Ui) -> El {
    let new = e.of.is_none();
    let word = match (new, e.saving) { (_, true) => "Saving…", (true, _) => "Make Device", _ => "Save" };
    row().key(if new { "editor-make" } else { "editor-change" }).w_full().padding(space::S3).gap(space::S2).center_y()
        .child(match &e.error { Some(why) => ui.error("editor-error", why.clone()).grow(1.0).shrink().min_w(0.0), None => el().key("editor-error").grow(1.0) })
        .child(ui.button("editor-cancel", "Cancel", close)).child(ui.button("editor-save", word, save))
}

#[cfg(test)]
mod tests;
