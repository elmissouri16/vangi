//! Quitting Vangi while phones run. They can go on without it, so it asks what is to become of them, unless Settings says.

use std::path::Path;
use std::time::{Duration, Instant};

use rune::tok::{self, space, type_};
use rune::{Cx, El, Key, KeyEvent, QuitReason, QuitResponse, SharedWindowSpec, Tx, WindowHandle, col, el, row, text};

use crate::ctl::Trouble;
use crate::manage::{self, Leaving, recent};
use crate::model::{Instance, LogLine, Msg, State};
use crate::ui::Ui;
use crate::view::BAND;

pub const KEY: &str = "quit";
const EDGE: f32 = 16.0;
const SIZE: (f32, f32) = (400.0, 220.0);
const FILE: &str = "settings.json";
/// How often it is looked who is still there.
const LOOK: f64 = 0.4;
/// The list may wait this long for an emulator that is slow to answer.
const SLOW: Duration = Duration::from_millis(400);
/// What was launched just before has this long to show up, so that it does not outlive the others.
const COMING: Duration = Duration::from_secs(10);

/// What happens to the phones.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Choice { #[default] Ask, Keep, All }

const CHOICES: [(Choice, &str, &str); 3] = [(Choice::Ask, "ask", "Ask"), (Choice::Keep, "keep", "Keep Running"), (Choice::All, "all", "Quit All")];

#[derive(Default)]
pub struct Quit {
    pub choice: Choice,
    window: Option<WindowHandle>,
    /// The switch in the window.
    remember: bool,
    /// Quit All was pressed: Vangi goes when they have gone.
    going: Option<Instant>,
    /// When to look next who is still there, by the window's clock.
    next: f64,
    /// Vangi has been told to go.
    gone: bool,
}

// ── what was chosen ────────────────────────────────────────────────────────

/// Without the file, or with one that is not ours to understand, it asks.
pub fn read(folder: &Path) -> Choice {
    let all: serde_json::Value = std::fs::read(folder.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    CHOICES.iter().find(|c| all["quit"] == c.1).map_or(Choice::Ask, |c| c.0)
}

fn choose(s: &mut State, choice: Choice) {
    if std::mem::replace(&mut s.quit.choice, choice) == choice { return; }
    let (Some(folder), Some(c)) = (s.manage.folder.clone(), CHOICES.iter().find(|c| c.0 == choice)) else { return };
    // Here and not on a thread: the app may be gone in a moment.
    if let Err(e) = recent::write(&folder, FILE, serde_json::json!({ "quit": c.1 }).to_string().as_bytes()) {
        s.log.push(LogLine { cmd: "save the settings".into(), reply: Err(e.to_string()) });
    }
}

/// Its row in Settings.
pub fn setting(s: &State, ui: Ui) -> El {
    let items = CHOICES.map(|(_, key, label)| (format!("quit-{key}"), label));
    let on = CHOICES.iter().position(|c| c.0 == s.quit.choice);
    ui.section("When Quitting Vangi", vec![ui.row("Phones", None, ui.segmented(300.0, "radio", &items, on, |s, i| choose(s, CHOICES[i].0)))], None)
}

// ── quitting ───────────────────────────────────────────────────────────────

/// Those that Vangi can quit. An emulator that another program started is that one's.
fn ours(s: &State) -> Vec<Instance> {
    s.instances.iter().filter(|i| !s.backend.foreign(i.port) && !matches!(s.backend.trouble(i.port), Some(Trouble::Locked(_)))).cloned().collect()
}

/// Reads what runs, now: nobody looks while the windows are out of sight.
fn look_now(s: &mut State) {
    let now = if s.sync { Some(s.backend.instances()) } else {
        let (backend, (to, from)) = (s.backend.clone(), std::sync::mpsc::channel());
        std::thread::spawn(move || to.send(backend.instances()).ok());
        from.recv_timeout(SLOW).ok()
    };
    if let Some(now) = now { s.inbox.lock().unwrap().push(Msg::Instances(now, None)); }
    s.drain();
}

/// ⌘Q, the menus and the Dock all come here.
pub fn asked(s: &mut State, why: QuitReason, tx: &mut Tx) -> QuitResponse {
    // The Mac is shutting down, and must not wait for an answer.
    if matches!(why, QuitReason::SessionEnd | QuitReason::Update) { return QuitResponse::Quit; }
    if s.quit.window.is_none() {
        look_now(s);
        // To quit all takes in what was launched a moment ago and is not on the list yet.
        if ours(s).is_empty() && !(s.quit.choice == Choice::All && manage::coming(s)) {
            if s.quit.choice == Choice::All { s.backend.cool(); }
            return QuitResponse::Quit;
        }
        if s.quit.choice == Choice::Keep { return QuitResponse::Quit; }
        s.quit.window = Some(tx.open_shared_window(window()));
        if s.quit.choice == Choice::All { all(s); }
    }
    tx.focus_window(KEY);
    QuitResponse::Defer
}

/// Has them all quit. `step` sees to the rest.
fn all(s: &mut State) {
    if s.quit.going.is_some() { return; }
    if s.quit.remember { choose(s, Choice::All); }
    s.quit.going = Some(Instant::now());
    s.manage.leaving.clear();
    for i in ours(s) { manage::quit(s, i.pid, i.port); }
}

fn keep(s: &mut State, tx: &mut Tx) {
    if s.quit.remember && s.quit.going.is_none() { choose(s, Choice::Keep); }
    go(s, tx);
}

fn go(s: &mut State, tx: &mut Tx) { s.quit.gone = true; tx.quit(); }

/// Whether nothing is left to ask or to wait for.
fn step(s: &mut State) -> bool {
    let left = ours(s);
    let Some(since) = s.quit.going else { return left.is_empty() };
    manage::overdue(s);
    // One that was still on its way up when the others were told.
    for i in &left { if !s.manage.leaving.contains_key(&i.pid) { manage::quit(s, i.pid, i.port); } }
    left.is_empty() && (since.elapsed() > COMING || !manage::coming(s))
}

fn poll(s: &mut State, now: f64, tx: &mut Tx) -> bool {
    let changed = s.drain();
    if s.quit.gone { return changed; }
    if step(s) {
        if s.quit.going.is_some() { s.backend.cool(); }
        go(s, tx);
        return true;
    }
    if s.auto {
        if now >= s.quit.next { s.quit.next = now + LOOK; s.refresh_instances(); }
        tx.wake_at(s.quit.next);
    }
    changed
}

// ── what it looks like ─────────────────────────────────────────────────────

pub fn window() -> SharedWindowSpec<State> {
    SharedWindowSpec::new(KEY, "Quit Vangi", SIZE, view).titlebar(rune::Titlebar::new(BAND)).fit_content_height().centered().poll(poll)
        .on_key(|s, k: &KeyEvent, tx| match k.key {
            Key::Enter if s.quit.going.is_none() => { keep(s, tx); true }
            Key::Escape => { tx.close_window(); true }
            _ => false,
        })
        .on_close(|s, _| s.quit = Quit { choice: s.quit.choice, ..Quit::default() })
}

/// `One`, `One and Two`, `One, Two and 3 more`.
fn list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [a] => a.clone(),
        [a, b] => format!("{a} and {b}"),
        [a, b, c] => format!("{a}, {b} and {c}"),
        [a, b, more @ ..] => format!("{a}, {b} and {} more", more.len()),
    }
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let ui = Ui { t: tok::theme(dark), dark };
    let left = ours(s);
    let names = |of: &[&Instance]| list(&of.iter().map(|i| s.name_of(i)).collect::<Vec<_>>());
    let (one, everyone) = (left.len() == 1, left.iter().collect::<Vec<_>>());
    let stayed: Vec<(&Instance, &String)> = left.iter().filter_map(|i| match s.manage.leaving.get(&i.pid) { Some(Leaving::Stayed(why)) => Some((i, why)), _ => None }).collect();
    // They cannot be called back once they are told.
    let cancel = || ui.button("quit-cancel", if s.quit.going.is_none() { "Cancel" } else { "Keep Vangi Open" }, |_| {}).on_press(|_: &mut State, tx: &mut Tx| tx.close_window());
    let buttons = |of: Vec<El>| row().key("quit-buttons").w_full().gap(space::S2).center_y().child(cancel()).child(el().grow(1.0)).children(of);
    let title = |says: String| text(says).key("quit-title").w_full().wrap().font(type_::TITLE).color(ui.t.text);
    let c = col().key(KEY).w_full().px(EDGE).pt(space::S1).pb(EDGE).gap(space::S3);
    let c = if s.quit.going.is_none() {
        c.child(col().key("quit-says").w_full().gap(space::S1)
                .child(title(if one { "Quit the phone too?" } else { "Quit the phones too?" }.into()))
                .child(ui.note("quit-who", format!("{} {} still running and can go on without Vangi.", names(&everyone), if one { "is" } else { "are" }))))
            .child(ui.card().key("quit-once").child(ui.switch_with("quit-remember", "Don’t ask again", Some(ui.note("quit-where", "Settings can change it.")), s.quit.remember, |s| s.quit.remember = !s.quit.remember)))
            .child(buttons(vec![ui.button("quit-keep", "Keep Running", |_| {}).on_press(keep), ui.go("quit-all", "Quit All", all)]))
    } else if !left.is_empty() && stayed.len() == left.len() {
        c.child(col().key("quit-says").w_full().gap(space::S1).child(title(format!("{} did not quit", names(&everyone))))
                .children(stayed.iter().map(|(i, why)| ui.error(&format!("quit-stayed-{}", i.port), if one { (*why).clone() } else { format!("{}: {why}", s.name_of(i)) }))))
            .child(buttons(vec![ui.button("quit-anyway", "Quit Vangi Anyway", |_| {}).on_press(keep)]))
    } else {
        c.child(col().key("quit-says").w_full().gap(space::S1).child(title("Quitting…".into()))
                .child(ui.note("quit-who", if left.is_empty() { "Waiting for the app that was just launched.".into() } else { format!("Waiting for {}.", names(&everyone)) })))
            .child(buttons(vec![]))
    };
    let band = row().key("band").w_full().h(BAND).pl(cx.chrome_insets().leading.max(2.0) + 12.0).pr(12.0).center_y().window_drag()
        .child(text("Quit Vangi").font(type_::LABEL).color(ui.t.text_secondary));
    col().w_full().fill(ui.t.bg).child(band).child(c)
}

/// The states of the window for snapshots.
pub fn scene(s: &mut State, name: &str) {
    match name {
        "going" => { s.quit.going = Some(Instant::now()); for i in ours(s) { s.manage.leaving.insert(i.pid, Leaving::Going(Instant::now())); } }
        "stayed" => {
            s.quit.going = Some(Instant::now());
            let of = ours(s);
            let Some(last) = of.last().cloned() else { return };
            s.instances.retain(|i| i.pid == last.pid);
            s.manage.leaving.insert(last.pid, Leaving::Stayed("Another program controls it. Take over first, in the App tab.".into()));
        }
        _ => {}
    }
    rune::scene_window(window());
}


#[cfg(test)]
mod tests {
    use rune::{Env, Runtime};

    use super::*;
    use crate::ctl::Backend;
    use crate::mock::Mock;
    use crate::tests::{scratch, tap};

    /// The window over the three simulators of the stand-in, after a ⌘Q.
    fn asking() -> (Runtime<State>, std::sync::Arc<Mock>) {
        let mock = std::sync::Arc::new(Mock::new());
        let s = State { backend: mock.clone(), sync: true, auto: false, ..State::default() };
        let mut rt = Runtime::new(s, view, SIZE, Env { system_dark: true, scale: 1.0 });
        rt.set_window_key(Some(KEY));
        assert_eq!(ask(&mut rt, QuitReason::User), QuitResponse::Defer);
        rt.frame(1.0 / 60.0);
        (rt, mock)
    }
    fn ask(rt: &mut Runtime<State>, why: QuitReason) -> QuitResponse {
        let mut said = None;
        rt.update(|s, tx| said = Some(asked(s, why, tx)));
        said.unwrap()
    }
    fn look(rt: &mut Runtime<State>) { rt.update(|s, tx| { poll(s, 0.0, tx); }); rt.frame(1.0 / 60.0); }
    fn quits(mock: &Mock) -> usize { mock.sent().iter().filter(|c| *c == "quit").count() }
    fn says(rt: &Runtime<State>, what: &str) -> bool { rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).any(|t| t.contains(what)) }

    #[test]
    fn it_asks_while_phones_run_and_leaves_them_alone_unless_told() {
        let (mut rt, mock) = asking();
        assert!(says(&rt, "Quit the phones too?") && says(&rt, "ComposeApp-debug.apk, rn-demo-release.apk and flutter-gallery.apk are"));
        look(&mut rt);
        assert!(!rt.state.quit.gone, "it waits for an answer");
        assert_eq!(ask(&mut rt, QuitReason::User), QuitResponse::Defer, "a second ⌘Q is not one");
        tap(&mut rt, "quit-keep");
        assert!(rt.state.quit.gone);
        assert_eq!((quits(&mock), rt.state.quit.choice), (0, Choice::Ask));
        assert!(!mock.sent().contains(&"cool".to_owned()));
    }

    #[test]
    fn quit_all_goes_when_the_last_one_has() {
        let (mut rt, mock) = asking();
        mock.others(7401, true);
        tap(&mut rt, "quit-all");
        look(&mut rt);
        assert_eq!(rt.state.instances.iter().map(|i| i.port).collect::<Vec<_>>(), [7401]);
        assert!(!rt.state.quit.gone && says(&rt, "rn-demo-release.apk did not quit") && says(&rt, "Take over"));
        mock.others(7401, false);
        mock.command(7401, "quit").unwrap();
        rt.state.refresh_instances();
        look(&mut rt);
        assert!(rt.state.quit.gone, "it went after all");

        let (mut rt, mock) = asking();
        mock.others(7401, true);
        tap(&mut rt, "quit-all");
        look(&mut rt);
        tap(&mut rt, "quit-anyway");
        assert!(rt.state.quit.gone);
    }

    #[test]
    fn nothing_is_asked_with_nothing_running_or_when_the_mac_shuts_down() {
        let (mut rt, mock) = asking();
        rt.state.quit = Quit::default();
        assert_eq!(ask(&mut rt, QuitReason::SessionEnd), QuitResponse::Quit);
        for p in [7400, 7401, 7402] { mock.command(p, "quit").unwrap(); }
        assert_eq!(rt.state.instances.len(), 3, "the list is from before");
        assert_eq!(ask(&mut rt, QuitReason::User), QuitResponse::Quit);
        assert!(rt.state.quit.window.is_none());
    }

    #[test]
    fn quit_all_waits_for_what_was_just_launched_also_when_nothing_else_runs() {
        let (mut rt, mock) = asking();
        for p in [7400, 7401, 7402] { mock.command(p, "quit").unwrap(); }
        rt.state.refresh_instances();
        rt.state.quit = Quit { choice: Choice::All, ..Quit::default() };
        rt.state.apk = Some("/apks/app.apk".into());
        rt.state.launch();
        assert!(rt.state.instances.is_empty() && manage::coming(&rt.state), "it takes a second or two");
        let before = quits(&mock);
        assert_eq!(ask(&mut rt, QuitReason::User), QuitResponse::Defer, "it would go on without Vangi, unseen");
        look(&mut rt);
        assert!(!rt.state.quit.gone && says(&rt, "just launched"));
        mock.comes();
        mock.start(&["/apks/app.apk".into()], Box::new(|_| ())).unwrap();
        rt.state.refresh_instances();
        for _ in 0..2 { look(&mut rt); }
        assert_eq!((quits(&mock) - before, rt.state.quit.gone), (1, true), "{:?}", rt.state.instances);
    }

    #[test]
    fn an_answer_can_be_kept() {
        let folder = scratch("quit");
        assert_eq!(read(&folder), Choice::Ask);
        let (mut rt, mock) = asking();
        rt.state.manage.folder = Some(folder.clone());
        tap(&mut rt, "quit-remember");
        assert_eq!(read(&folder), Choice::Ask, "not before there is an answer");
        tap(&mut rt, "quit-keep");
        assert_eq!((read(&folder), quits(&mock)), (Choice::Keep, 0));
        rt.state.quit = Quit { choice: Choice::Keep, ..Quit::default() };
        assert_eq!(ask(&mut rt, QuitReason::User), QuitResponse::Quit);
        // With Quit All nothing is asked either, but it waits for them.
        rt.update(|s, _| choose(s, Choice::All));
        assert_eq!(read(&folder), Choice::All);
        assert_eq!(ask(&mut rt, QuitReason::User), QuitResponse::Defer);
        look(&mut rt);
        assert!(quits(&mock) == 3 && rt.state.quit.gone);
        assert!(mock.sent().contains(&"cool".to_owned()), "and leaves nothing of apksim's behind");
        std::fs::write(folder.join(FILE), "not ours").unwrap();
        assert_eq!(read(&folder), Choice::Ask);
    }

    #[test]
    #[ignore = "launches a real simulator"]
    fn real_quit_all_waits_until_the_simulator_is_gone() {
        let real = crate::tests::Real::launch();
        // Only its own simulator is in this state, and no emulator.
        let mut s = real.state();
        s.instances = vec![real.inst.clone()];
        let mut tx = Tx::default();
        assert!(ours(&s).len() == 1 && !step(&mut s));
        s.quit.going = Some(Instant::now());
        manage::quit(&mut s, real.inst.pid, real.inst.port);
        let began = Instant::now();
        while !s.quit.gone && began.elapsed() < Duration::from_secs(15) {
            std::thread::sleep(Duration::from_millis(50));
            s.post(|b| Msg::Instances(b.instances(), None));
            poll(&mut s, 0.0, &mut tx);
        }
        assert!(s.quit.gone, "{:?}", s.manage.leaving);
        // It leaves the list a moment before its process ends.
        while crate::ffi::alive(real.inst.pid) { assert!(began.elapsed() < Duration::from_secs(20)); std::thread::sleep(Duration::from_millis(50)); }
        println!("gone after {:?}", began.elapsed());
    }

    #[test]
    fn many_are_counted() {
        let of = |n: usize| list(&["A", "B", "C", "D", "E"][..n].iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!([of(1), of(2), of(3), of(5)], ["A", "A and B", "A, B and C", "A, B and 3 more"]);
    }
}
