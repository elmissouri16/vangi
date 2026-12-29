//! The design language of the panels. A topic is a card with its name above it; a setting is one row, its name
//! on the left and one control on the right:
//! - two to four choices: `segmented`, all of them in sight;
//! - more: `menu`, a native pop-up menu that shows only the present one;
//! - on or off: `switch_row`;
//! - something to do: `button`; what cannot be undone asks first, with `confirm`;
//! - only to be read: `fact`.
//!
//! A list with no end gets a `pane`: a card that takes the height that is left and scrolls inside.
//!
//! The accent colour says "on" and amber says "trouble", so what is lit is what matters. Only Launch, the one thing
//! this app is opened for, has the accent as well.
//!
//! The sidebar is narrow: there every choice is a `menu`.

use rune::tok::{self, TextStyle, Theme, motion, radius, space, type_};
use rune::{Icon, icon, Color, El, HasPopup, PopupItem, PopupMenu, Tx, col, el, row, text};

use crate::model::State;

/// The height of every control in a row.
pub const CONTROL: f32 = 26.0;
static DOWN: Icon = Icon { name: "down", view: 16.0, body: r#"<path d="m5 6.5 3 3 3-3" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor" stroke-width="1.5"/>"# };
static RIGHT: Icon = Icon { name: "right", view: 16.0, body: r#"<path d="m6.5 5 3 3-3 3" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor" stroke-width="1.5"/>"# };
static LEFT: Icon = Icon { name: "left", view: 16.0, body: r#"<path d="m9.5 5-3 3 3 3" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor" stroke-width="1.5"/>"# };
pub static CLOSE: Icon = Icon { name: "close", view: 16.0, body: r#"<path d="m5 5 6 6m0-6-6 6" stroke-linecap="round" stroke="currentColor" stroke-width="1.5"/>"# };
pub static POWER: Icon = Icon { name: "power", view: 16.0, body: r#"<g stroke-linecap="round" stroke="currentColor" stroke-width="1.4"><path d="M8 2.75v4.5"/><path d="M5 4.4a4.6 4.6 0 1 0 6 0"/></g>"# };
pub static TRASH: Icon = Icon { name: "trash", view: 16.0, body: r#"<g stroke-linecap="round" stroke-linejoin="round" stroke="currentColor" stroke-width="1.3"><path d="M2.75 4.25h10.5M6 4.25V2.9c0-.4.3-.65.65-.65h2.7c.35 0 .65.25.65.65v1.35M4 4.25l.55 8.3c.05.7.6 1.2 1.3 1.2h4.3c.7 0 1.25-.5 1.3-1.2l.55-8.3"/><path d="M6.75 7v4M9.25 7v4"/></g>"# };
/// Knobs on their lines: to change how something is set.
pub static SET: Icon = Icon { name: "set", view: 16.0, body: r#"<g stroke-linecap="round" stroke="currentColor" stroke-width="1.3"><path d="M2.5 5h5.2M11.3 5h2.2M2.5 11h2.2M8.3 11h5.2"/><circle cx="9.5" cy="5" r="1.7"/><circle cx="6.5" cy="11" r="1.7"/></g>"# };
/// Two screens side by side; a window with its left part marked, and with its right one.
pub static BESIDE: Icon = Icon { name: "beside", view: 16.0, body: r#"<g stroke="currentColor" stroke-width="1.3"><rect x="2.5" y="3" width="4.5" height="10" rx="1.2"/><rect x="9" y="3" width="4.5" height="10" rx="1.2"/></g>"# };
pub static LEFT_SIDE: Icon = Icon { name: "left-side", view: 16.0, body: r#"<g stroke="currentColor" stroke-width="1.2"><rect x="1.75" y="3" width="12.5" height="10" rx="2.2"/><path d="M6.25 3v10"/></g>"# };
pub static RIGHT_SIDE: Icon = Icon { name: "right-side", view: 16.0, body: r#"<g stroke="currentColor" stroke-width="1.2"><rect x="1.75" y="3" width="12.5" height="10" rx="2.2"/><path d="M9.75 3v10"/></g>"# };
pub static BACK: Icon = Icon { name: "back", view: 16.0, body: r#"<path d="M13 8H3.5M7.5 4l-4 4 4 4" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor" stroke-width="1.4"/>"# };
pub static HOME: Icon = Icon { name: "home", view: 16.0, body: r#"<path d="M2.75 7.5 8 3l5.25 4.5M4.25 6.5V13h7.5V6.5" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor" stroke-width="1.3"/>"# };
/// A window behind another.
pub static CONSOLE: Icon = Icon { name: "console", view: 16.0, body: r#"<g stroke-linejoin="round" stroke="currentColor" stroke-width="1.2"><rect x="1.75" y="6" width="9" height="7.25" rx="1.6"/><path d="M5 6V4.35c0-.9.7-1.6 1.6-1.6h6.05c.9 0 1.6.7 1.6 1.6v4.3c0 .9-.7 1.6-1.6 1.6h-1.9"/></g>"# };
/// Out of the frame it was in.
pub static DETACH: Icon = Icon { name: "detach", view: 16.0, body: r#"<path d="M9.75 2.75h3.5v3.5M13 3 8 8M6.75 3.75H4.6c-1 0-1.85.85-1.85 1.85v5.8c0 1 .85 1.85 1.85 1.85h5.8c1 0 1.85-.85 1.85-1.85V9.25" stroke-linecap="round" stroke-linejoin="round" stroke="currentColor" stroke-width="1.3"/>"# };
static SEARCH: Icon = Icon { name: "search", view: 16.0, body: r#"<g stroke-linecap="round" stroke="currentColor" stroke-width="1.5"><circle cx="7" cy="7" r="3.75"/><path d="m10 10 3 3"/></g>"# };
/// What stands under a name.
pub const NOTE: TextStyle = TextStyle::new(12.0, 400.0);

#[derive(Clone, Copy)]
pub struct Ui { pub t: Theme, pub dark: bool }

impl Ui {
    pub fn accent(self) -> Color { tok::accent(0, self.dark) }
    /// Amber as an ink: the theme's own is too pale to be read on a white card.
    pub fn warn(self) -> Color { if self.dark { tok::accent(3, true) } else { rune::oklch(0.55, 0.14, 50.0) } }

    /// A card of rows with hairlines between them. `foot`: what is worth saying about all of it.
    pub fn section(self, title: &str, rows: Vec<El>, foot: Option<El>) -> El {
        self.section_with(title, None, rows, foot)
    }

    /// The same with something small at the right of its name.
    pub fn section_with(self, title: &str, side: Option<El>, rows: Vec<El>, foot: Option<El>) -> El {
        let mut card = self.card();
        for (i, r) in rows.into_iter().enumerate() {
            if i > 0 { card = card.child(self.hairline().key(format!("line-{i}"))); }
            card = card.child(r);
        }
        col().w_full().gap(space::S2)
            .child(self.title(title, side))
            .child(card)
            .children(foot.map(|f| f.pl(space::S3).pr(space::S3)))
    }

    /// Several lines under a card, or none.
    pub fn foot(self, lines: Vec<El>) -> Option<El> { (!lines.is_empty()).then(|| col().w_full().gap(space::S1).children(lines)) }

    /// The name of a card. `side` stands above its right edge.
    pub fn title(self, title: &str, side: Option<El>) -> El {
        let r = row().w_full().pl(space::S3).gap(space::S2).center_y();
        let r = if side.is_some() { r.h(CONTROL) } else { r };
        r.child(text(title.to_owned()).font(type_::TITLE).color(self.t.text).grow(1.0).shrink().truncate()).children(side)
    }

    pub fn card(self) -> El { col().w_full().padding(space::S1).radius(radius::LG).fill(self.t.card).border(1.0, self.t.card_border) }
    pub fn hairline(self) -> El { el().h(1.0).ml(space::S2).mr(space::S2).fill(self.t.separator).a11y_hidden() }

    /// A card that takes the height that is left. What is in it scrolls itself.
    pub fn pane(self, inside: El) -> El { self.card().grow(1.0).shrink().min_h(0.0).child(inside) }

    /// Something went wrong, or is in the way: it stands above everything else.
    pub fn notice(self, key: &'static str, title: &str) -> El {
        col().key(key).w_full().padding(space::S3).gap(space::S1).radius(radius::LG).fill(self.warn().alpha(0.13))
            .child(text(title.to_owned()).font(type_::TITLE).color(self.warn()))
    }

    /// Something to know, on one line. A long one loses its middle.
    pub fn fact(self, label: &str, sub: Option<El>, value: &str) -> El {
        row().w_full().min_h(34.0).px(space::S2).py(6.0).gap(space::S3).center_y()
            .child(col().grow(1.0).min_w(0.0).gap(1.0).child(text(label.to_owned()).font(type_::BODY).color(self.t.text)).children(sub))
            .child(text(value.to_owned()).font(NOTE).color(self.t.text_secondary).shrink().min_w(0.0).truncate_middle())
    }

    /// Says what will happen and asks. The way out comes first.
    pub fn confirm(self, says: El, cancel: El, go: El) -> El {
        col().w_full().px(space::S2).py(space::S2).gap(10.0).child(says)
            .child(row().w_full().gap(space::S2).child(el().grow(1.0)).child(cancel).child(go))
    }

    /// The frame of a text field. `end` stands at its right.
    pub fn field(self, search: bool, input: El, end: Option<El>) -> El {
        row().h(CONTROL).pl(if search { 6.0 } else { 10.0 }).pr(10.0).gap(6.0).grow(1.0).min_w(0.0).center_y().radius(radius::MD).fill(self.t.control_track)
            .children(search.then(|| icon(&SEARCH, 16.0).color(self.t.text_secondary).a11y_hidden())).child(input).children(end)
    }

    /// The parts of a tab. No track of their own: they stand right under the tabs.
    pub fn parts(self, items: &[(&'static str, &'static str)], on: usize, press: impl Fn(&mut State, usize) + Clone + 'static) -> El {
        items.iter().enumerate().fold(row().w_full().gap(2.0), |r, (i, (key, label))| {
            let (lit, press) = (on == i, press.clone());
            r.child(el().key(*key).role("tab").label(*label).checked(lit).focusable(true).h(CONTROL).px(space::S3).center().radius(radius::MD)
                .fill(if lit { self.raised() } else { Color::TRANSPARENT }).hover(self.t.hover)
                .child(text((*label).to_owned()).font(type_::LABEL).color(if lit { self.t.text } else { self.t.text_secondary }).a11y_hidden())
                .on_press(move |s: &mut State| press(s, i)))
        })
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
    pub fn raised(self) -> Color { if self.dark { self.t.control_off } else { self.t.control_track } }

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
        self.switch_with(key, label, None, on, press)
    }

    /// The same with a line under its name.
    pub fn switch_with(self, key: impl Into<String>, label: &str, sub: Option<El>, on: bool, press: impl Fn(&mut State) + 'static) -> El {
        self.row(label, sub, self.switch(on)).key(key.into()).role("switch").label(label).checked(on).focusable(true)
            .hover(self.t.hover).press(self.t.press).on_press(press)
    }

    /// Only the switch, to stand in a row that is pressed.
    pub fn switch(self, on: bool) -> El {
        let (w, h, knob, inset) = (36.0, 20.0, 16.0, 2.0);
        el().size(w, h).radius(h / 2.0).fill(if on { self.accent() } else { self.t.control_off }).motion(motion::SNAPPY).a11y_hidden()
            .child(el().key("knob").size(knob, knob).absolute(if on { w - knob - inset } else { inset }, inset).radius(knob / 2.0)
                .fill(self.t.knob).shadow(1.0, 3.0, self.t.knob_shadow))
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

    pub fn button(self, key: impl Into<String>, label: &str, press: impl Fn(&mut State) + 'static) -> El {
        el().key(key.into()).role("button").label(label).focusable(true).h(CONTROL).px(space::S3).center().radius(radius::MD)
            .fill(self.raised()).hover(self.t.hover).press(self.t.press)
            .child(text(label.to_owned()).font(type_::LABEL).color(self.t.text).a11y_hidden())
            .on_press(press)
    }

    /// The button of a `confirm` that goes through with it.
    pub fn go(self, key: impl Into<String>, label: &str, press: impl Fn(&mut State) + 'static) -> El {
        el().key(key.into()).role("button").label(label).focusable(true).h(CONTROL).px(space::S3).center().radius(radius::MD).fill(tok::accent(3, self.dark)).press_scale(0.98)
            .child(text(label.to_owned()).font(type_::LABEL).color(Color::BLACK.alpha(0.85)).a11y_hidden())
            .on_press(press)
    }

    /// A button that is only a glyph, with no ground of its own. `help` says what it does, on hover and to a screen reader.
    pub fn glyph(self, key: impl Into<String>, glyph: &'static Icon, help: &str, ink: Color, press: impl Fn(&mut State) + 'static) -> El {
        el().key(key.into()).role("button").label(help).help(help).focusable(true).size(CONTROL, CONTROL).center().radius(radius::MD)
            .hover(self.t.hover).press(self.t.press).child(icon(glyph, 16.0).color(ink).a11y_hidden()).on_press(press)
    }

    /// A button with only an arrow: back, or on.
    pub fn step(self, key: &'static str, label: &str, back: bool, press: impl Fn(&mut State) + 'static) -> El {
        el().key(key).role("button").label(label).focusable(true).size(CONTROL, CONTROL).center().radius(radius::MD)
            .fill(self.raised()).hover(self.t.hover).press(self.t.press)
            .child(icon(if back { &LEFT } else { &RIGHT }, 16.0).color(self.t.text).a11y_hidden())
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
