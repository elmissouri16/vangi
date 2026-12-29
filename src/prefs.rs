//! Vangi's own settings, in a window of their own as on any Mac: what is not about one phone. What becomes of
//! the phones when it quits, and how an AI assistant gets to use Vangi.

use rune::tok::{self, space, type_};
use rune::{Cx, El, SharedWindowSpec, Tx, WindowHandle, col, row, text};

use crate::mcp;
use crate::model::State;
use crate::ui::Ui;
use crate::view::BAND;

pub const KEY: &str = "settings";
const EDGE: f32 = 16.0;
const SIZE: (f32, f32) = (480.0, 344.0);

#[derive(Default)]
pub struct Prefs {
    window: Option<WindowHandle>,
    /// The button that has copied last.
    copied: Option<&'static str>,
}

/// Opens the window, or brings it forward.
pub fn open(s: &mut State, tx: &mut Tx) {
    if s.prefs.window.is_some() { return tx.focus_window(KEY); }
    s.prefs.window = Some(tx.open_shared_window(window()));
}

pub fn window() -> SharedWindowSpec<State> {
    SharedWindowSpec::new(KEY, "Settings", SIZE, view).min_size(SIZE).titlebar(rune::Titlebar::new(BAND)).on_close(|s: &mut State, _| s.prefs = Prefs::default())
}

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let dark = cx.system_dark();
    let ui = Ui { t: tok::theme(dark), dark };
    let band = row().key("band").w_full().h(BAND).pl(cx.chrome_insets().leading.max(2.0) + 12.0).pr(12.0).center_y().window_drag()
        .child(text("Settings").font(type_::LABEL).color(ui.t.text_secondary));
    col().w_full().h_full().fill(ui.t.bg).child(band).child(col().key(KEY).w_full().px(EDGE).pt(space::S1).pb(EDGE).gap(16.0).child(crate::quit::setting(s, ui)).child(assistants(s, ui, mcp::for_claude(), mcp::for_others())))
}

/// What each assistant is to be told, and where. The setup names the place where Vangi is, so there is none until it has one.
fn assistants(s: &State, ui: Ui, claude: Option<String>, others: Option<String>) -> El {
    let foot = vec![ui.note("assistants-can", "They can open your apps here, use them and tell you what they see. They cannot delete devices, agree to Google’s licences or use the Mac’s camera.")];
    let (Some(claude), Some(others)) = (claude, others) else {
        return ui.section("AI Assistants (MCP)", vec![ui.error("assistants-move", "Move Vangi to the Applications folder first, then open it from there.").px(space::S2).py(10.0)], ui.foot(foot));
    };
    let line = |key: &'static str, name: &str, how: &str, label: &str, what: String| {
        let copied = s.prefs.copied == Some(key);
        ui.row(name, Some(ui.note(&format!("{key}-how"), how)), ui.button(key, if copied { "Copied" } else { label }, |_| {}).on_press(move |s: &mut State, tx: &mut Tx| {
            tx.copy(what.clone());
            s.prefs.copied = Some(key);
        }))
    };
    ui.section("AI Assistants (MCP)", vec![
        line("mcp-claude", "Claude Code", "Paste the command into Terminal and press Return.", "Copy Command", claude),
        line("mcp-others", "Other assistants", "Paste the setup into the assistant’s MCP settings.", "Copy Setup", others),
    ], ui.foot(foot))
}

#[cfg(test)]
mod tests {
    use rune::{Env, Runtime};

    use super::*;
    use crate::tests::tap;

    fn texts(rt: &Runtime<State>) -> Vec<String> { rt.elements().into_iter().filter(|e| !e.exiting).filter_map(|e| e.text).collect() }

    #[test]
    fn each_assistant_gets_its_setup_with_a_click() {
        let mut rt = Runtime::new(State { auto: false, ..State::default() }, view, SIZE, Env { system_dark: true, scale: 1.0 });
        rt.set_window_key(Some(KEY));
        let board = rune::clipboard::memory();
        rt.use_clipboard(&board);
        rt.frame(1.0 / 60.0);
        let says = |rt: &Runtime<State>, what: &str| texts(rt).iter().any(|t| t == what);
        assert!(says(&rt, "Copy Command") && says(&rt, "Copy Setup") && !says(&rt, "Copied"));
        tap(&mut rt, "mcp-claude");
        assert_eq!(board.text().as_deref().cloned(), mcp::for_claude());
        assert!(says(&rt, "Copied") && says(&rt, "Copy Setup"));
        tap(&mut rt, "mcp-others");
        assert_eq!(board.text().as_deref().cloned(), mcp::for_others());
        assert!(says(&rt, "Copied") && says(&rt, "Copy Command"), "only the last one says so");
    }

    #[test]
    fn without_a_place_of_its_own_there_is_nothing_to_copy() {
        let mut rt = Runtime::new(State::default(), |s: &State, cx: &mut Cx<State>| { let dark = cx.system_dark(); assistants(s, Ui { t: tok::theme(dark), dark }, None, None) }, SIZE, Env { system_dark: false, scale: 1.0 });
        rt.frame(1.0 / 60.0);
        assert!(rt.find("assistants-move").is_some() && rt.find("mcp-claude").is_none() && rt.find("mcp-others").is_none());
    }
}
