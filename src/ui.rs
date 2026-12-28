//! The design language of the panels. A topic is a card with its name above it; a setting is one row, its name
//! on the left and one control on the right:
//! - two to four choices: `segmented`, all of them in sight;
//! - more: `menu`, a native pop-up menu that shows only the present one;
//! - on or off: `switch_row`;
//! - something to do: `button`.
//!
//! The accent colour says "on" and nothing else, so what is lit is what matters.

use rune::tok::{self, TextStyle, Theme, motion, radius, space, type_};
use rune::{Icon, icon, Color, El, HasPopup, PopupItem, PopupMenu, Tx, col, el, row, text};

use crate::model::State;

/// The height of every control in a row.
const CONTROL: f32 = 26.0;
static DOWN: Icon = Icon { name: "down", view: 16.0, body: r#"<path d="m5 6.5 3 3 3-3" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor" stroke-width="1.5"/>"# };
static RIGHT: Icon = Icon { name: "right", view: 16.0, body: r#"<path d="m6.5 5 3 3-3 3" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor" stroke-width="1.5"/>"# };
/// What stands under a name.
const NOTE: TextStyle = TextStyle::new(12.0, 400.0);

#[derive(Clone, Copy)]
pub struct Ui { pub t: Theme, pub dark: bool }

impl Ui {
    pub fn accent(self) -> Color { tok::accent(0, self.dark) }
    pub fn warn(self) -> Color { tok::accent(3, self.dark) }

    /// A card of rows with hairlines between them. `foot`: what is worth saying about all of it.
    pub fn section(self, title: &str, rows: Vec<El>, foot: Option<El>) -> El {
        let mut card = col().w_full().padding(space::S1).radius(radius::LG).fill(self.t.card).border(1.0, self.t.card_border);
        for (i, r) in rows.into_iter().enumerate() {
            if i > 0 { card = card.child(el().key(format!("line-{i}")).h(1.0).ml(space::S2).mr(space::S2).fill(self.t.separator).a11y_hidden()); }
            card = card.child(r);
        }
        col().w_full().gap(space::S2)
            .child(text(title.to_owned()).font(type_::TITLE).color(self.t.text).ml(space::S3))
            .child(card)
            .children(foot.map(|f| f.ml(space::S3)))
    }

    /// One setting. `sub` stands under its name.
    pub fn row(self, label: &str, sub: Option<El>, control: El) -> El {
        row().w_full().min_h(42.0).px(space::S2).py(6.0).gap(space::S3).center_y().radius(radius::MD)
            .child(col().grow(1.0).shrink().min_w(0.0).gap(1.0)
                .child(text(label.to_owned()).font(type_::BODY).color(self.t.text))
                .children(sub))
            .child(control)
    }

    /// The fill of what can be pressed. The theme's own is a dark grey on a white card.
    fn raised(self) -> Color { if self.dark { self.t.control_off } else { self.t.control_track } }

    /// The arrow of a menu (`down`), or of something folded.
    pub fn arrow(self, down: bool) -> El { icon(if down { &DOWN } else { &RIGHT }, 16.0).color(self.t.text_secondary).a11y_hidden() }

    /// A quiet line under a name or a card.
    pub fn note(self, key: &str, says: impl Into<String>) -> El { self.line(key, says, self.t.text_secondary) }
    pub fn error(self, key: &str, says: impl Into<String>) -> El { self.line(key, says, self.warn()) }
    fn line(self, key: &str, says: impl Into<String>, ink: Color) -> El {
        text(says.into()).key(key.to_owned()).w_full().wrap().font(NOTE).color(ink)
    }

    /// On or off. The whole row can be clicked.
    pub fn switch_row(self, key: impl Into<String>, label: &str, on: bool, press: impl Fn(&mut State) + 'static) -> El {
        let (w, h, knob, inset) = (36.0, 20.0, 16.0, 2.0);
        let switch = el().size(w, h).radius(h / 2.0).fill(if on { self.accent() } else { self.t.control_off }).motion(motion::SNAPPY).a11y_hidden()
            .child(el().key("knob").size(knob, knob).absolute(if on { w - knob - inset } else { inset }, inset).radius(knob / 2.0)
                .fill(self.t.knob).shadow(1.0, 3.0, self.t.knob_shadow));
        self.row(label, None, switch).key(key.into()).role("switch").label(label).checked(on).focusable(true)
            .hover(self.t.hover).press(self.t.press).on_press(press)
    }

    /// A few choices side by side: `(key, label)`, and which is on. None is when the value is none of them.
    pub fn segmented(self, w: f32, role: &'static str, items: &[(String, &str)], on: Option<usize>, press: impl Fn(&mut State, usize) + Clone + 'static) -> El {
        let pad = 2.0;
        let (h, each) = (CONTROL - 2.0 * pad, (w - 2.0 * pad) / items.len() as f32);
        let mut c = el().size(w, CONTROL).padding(pad).radius(radius::MD).fill(self.t.control_track).motion(motion::SNAPPY);
        if let Some(i) = on {
            c = c.child(el().key("on").size(each, h).absolute(pad + i as f32 * each, pad).radius(radius::SM).fill(self.t.indicator)
                .shadow(1.0, 3.0, self.t.shadow).lead(motion::LEAD, motion::DEFAULT).a11y_hidden());
        }
        c.child(items.iter().enumerate().fold(row(), |r, (i, (key, label))| {
            let (lit, press) = (on == Some(i), press.clone());
            r.child(el().key(key.clone()).role(role).label(*label).checked(lit).focusable(true).size(each, h).center().radius(radius::SM)
                .hover(if lit { Color::TRANSPARENT } else { self.t.hover })
                .child(text((*label).to_owned()).font(type_::LABEL).color(if lit { self.t.text } else { self.t.text_secondary }).a11y_hidden())
                .on_press(move |s: &mut State| press(s, i)))
        }))
    }

    /// The present value; a click opens the choices as a native menu. They are made only then.
    pub fn menu(self, key: &'static str, name: &str, value: &str, choices: impl Fn(&State) -> PopupMenu + 'static, pick: fn(&mut State, &str)) -> El {
        row().key(key).role("button").label(format!("{name}: {value}")).has_popup(HasPopup::Menu).focusable(true)
            .h(CONTROL).max_w(210.0).pl(10.0).pr(6.0).gap(space::S1).center_y().radius(radius::MD)
            .fill(self.raised()).hover(self.t.hover).press(self.t.press)
            .child(text(value.to_owned()).font(type_::LABEL).color(self.t.text).shrink().truncate().a11y_hidden())
            .child(self.arrow(true))
            .on_press(move |s: &mut State, tx: &mut Tx| tx.popup_menu(choices(s), key, move |s: &mut State, picked, _| if let Some(id) = picked { pick(s, id) }))
    }

    pub fn button(self, key: &'static str, label: &str, press: impl Fn(&mut State) + 'static) -> El {
        el().key(key).role("button").label(label).focusable(true).h(CONTROL).px(space::S3).center().radius(radius::MD)
            .fill(self.raised()).hover(self.t.hover).press(self.t.press)
            .child(text(label.to_owned()).font(type_::LABEL).color(self.t.text).a11y_hidden())
            .on_press(press)
    }
}

/// A menu's items, `(id, title)`, with a tick at the present one. A value that is none of them comes first, by its own name.
pub fn choices<'a>(items: impl IntoIterator<Item = (&'a str, String)>, now: Option<&str>) -> PopupMenu {
    let items: Vec<_> = items.into_iter().collect();
    let mut m = PopupMenu::new();
    if let Some(v) = now.filter(|v| !items.iter().any(|(id, _)| id == v)) { m = m.item(PopupItem::new(v, v).checked(true)).separator(); }
    m = m.items(items.into_iter().map(|(id, title)| PopupItem::new(id, title).checked(now == Some(id))));
    match now { Some(v) => m.selected(v), None => m }
}
