//! The parts of the sidebar, each folded away by a click on its name. Which are is remembered.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use rune::tok::{radius, space, type_};
use rune::{El, row, text};

use crate::manage::recent;
use crate::model::{LogLine, State};
use crate::ui::Ui;

pub const SIMULATORS: &str = "simulators";
pub const EMULATOR: &str = "emulator";
pub const LAUNCH: &str = "launch";
pub const RECENT: &str = "recent";
const FILE: &str = "folded.json";

/// The names of the folded ones.
pub type Folded = BTreeSet<String>;

/// Without the file, or with one that is not ours to understand, nothing is folded.
pub fn read(folder: &Path) -> Folded { std::fs::read(folder.join(FILE)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default() }

pub fn toggle(s: &mut State, part: &'static str) {
    if !s.folded.remove(part) { s.folded.insert(part.into()); }
    save(s);
}

/// Has it in sight, for what it has to say.
pub fn unfold(s: &mut State, part: &str) { if s.folded.remove(part) { save(s); } }

fn save(s: &mut State) {
    static ASKED: AtomicU64 = AtomicU64::new(1);
    static WRITTEN: Mutex<u64> = Mutex::new(0);
    let Some(folder) = s.manage.folder.clone() else { return };
    let (n, now) = (ASKED.fetch_add(1, Ordering::Relaxed), s.folded.clone());
    s.background(move |_| {
        // Two quick clicks are saved on two threads: the later one counts.
        let mut last = WRITTEN.lock().unwrap_or_else(|e| e.into_inner());
        if *last > n { return None; }
        *last = n;
        recent::write(&folder, FILE, &serde_json::to_vec(&now).ok()?).err()
    }, |s, failed| {
        let Some(e) = failed else { return false };
        s.log.push(LogLine { cmd: "save what is folded".into(), reply: Err(e.to_string()) });
        true
    });
}

/// The name of a part, which folds it. `side` stands at the right.
pub fn part(s: &State, ui: Ui, key: &'static str, title: &str, side: Option<El>) -> El {
    let (t, open) = (ui.t, !s.folded.contains(key));
    row().w_full().h(26.0).gap(space::S2).center_y()
        .child(row().key(format!("fold-{key}")).role("button").label(title).expanded(open).focusable(true).h(26.0).pl(space::S2).pr(4.0).gap(2.0).center_y()
            .grow(1.0).shrink().min_w(0.0).radius(radius::MD).hover(t.hover).press(t.press)
            .child(text(title.to_owned()).font(type_::LABEL).color(t.text_secondary).shrink().truncate().a11y_hidden()).child(ui.arrow(open))
            .on_press(move |s: &mut State| toggle(s, key)))
        .children(side)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{app, scratch, tap};

    #[test]
    fn a_part_folds_with_a_click_on_its_name_and_stays_so() {
        let folder = scratch("folded");
        let (mut rt, _) = app();
        rt.state.manage.folder = Some(folder.clone());
        assert!(rt.find("inst-7400").is_some() && rt.find("how-many").is_none());
        tap(&mut rt, "fold-simulators");
        assert!(rt.find("inst-7400").is_none() && rt.find("how-many").is_some() && rt.find("screen").is_some(), "only the list is gone");
        tap(&mut rt, "fold-launch");
        assert_eq!(read(&folder), Folded::from([LAUNCH.into(), SIMULATORS.into()]));
        tap(&mut rt, "fold-simulators");
        assert!(rt.find("inst-7400").is_some());
        assert_eq!(read(&folder), Folded::from([LAUNCH.into()]));
        std::fs::write(folder.join(FILE), "not ours").unwrap();
        assert!(read(&folder).is_empty());
    }

    #[test]
    fn launch_still_launches_when_folded_and_says_with_what() {
        let (mut rt, mock) = app();
        rt.state.apk = Some("/apks/app.apk".into());
        tap(&mut rt, "options");
        assert!(rt.find("options-body").is_some());
        tap(&mut rt, "fold-launch");
        assert!(rt.find("options").is_none() && rt.find("options-body").is_none() && rt.find("apk").is_some() && rt.find("launch-says").is_none());
        rt.update(|s, _| s.manage.options.device = Some("tablet"));
        rt.frame(1.0 / 60.0);
        assert!(rt.find("launch-says").is_some());
        tap(&mut rt, "launch");
        assert!(mock.sent().iter().any(|c| c.starts_with("apksim ") && c.contains("--device tablet") && c.ends_with("/apks/app.apk")), "{:?}", mock.sent());
        // What is wrong with an option is shown where it can be put right.
        rt.update(|s, _| s.manage.options.other = rune::TextEdit::new("99999999x1"));
        tap(&mut rt, "launch");
        assert!(rt.state.folded.is_empty() && rt.find("options-body").is_some(), "{:?}", rt.state.note);
    }
}
