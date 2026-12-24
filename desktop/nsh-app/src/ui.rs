//! The pieces pages are built from, as desktop/app/src/ui.rs: the same
//! spacing and type scales, cards, labels, figures and tiles. Colors are the
//! theme's tokens, named (`"chart-3"`, `"money-in"`) so one name gives a
//! stroke and the matching Tailwind fill class.

use crate::zoom::px;
use nsh_base::{
    plot::{Curve, area, line, plot},
    theme, tooltip,
};
use nsh_core::{
    element::{RowAccessor, Rows},
    prelude::*,
};

/// Spacing scale (px).
pub mod sp {
    pub const XS: f32 = 4.;
    pub const M: f32 = 12.;
    pub const L: f32 = 16.;
    pub const XL: f32 = 24.;
    /// gap between cards in a grid / between page sections
    pub const GRID: f32 = 12.;
    pub const SECTION: f32 = 20.;
}

/// Type scale (px).
pub mod ts {
    pub const EYEBROW: f32 = 11.;
    pub const CAPTION: f32 = 12.;
    pub const BODY: f32 = 13.;
    pub const TITLE: f32 = 14.;
    pub const FIGURE: f32 = 22.;
    pub const HERO: f32 = 34.;
}

/// A theme color by name: shadcn's (`"primary"`, `"chart-2"`) or the app's
/// own (`"money-in"`, `"sidebar"`: theme.rs).
pub fn tok(name: &str) -> AdaptiveColor {
    let t = theme();
    t.color(name).unwrap_or(t.foreground)
}

pub fn money_in() -> AdaptiveColor {
    tok("money-in")
}

pub fn money_out() -> AdaptiveColor {
    tok("money-out")
}

/// Green for zero and up, red below.
pub fn signed_color(v: f64) -> AdaptiveColor {
    if v >= 0. { money_in() } else { money_out() }
}

/// A corner radius: none under the terminal look (its corners are square).
pub fn r(v: f32) -> Points {
    px(if crate::theme::terminal() { 0. } else { v })
}

/// The color of a page's one hero figure: the ink, or the accent under the
/// terminal look (a key figure is where the terminal's amber points).
pub fn hero_color() -> AdaptiveColor {
    if crate::theme::terminal() { theme().primary } else { theme().foreground }
}

/// The page's title in the header: its name, or under the terminal look a
/// prompt, `> overview`, and a block cursor (steady: a ready page doesn't
/// move).
pub fn page_title(label: &str) -> View {
    let base = |s: String| text(s).text_size(px(20.0)).line_height(px(26.0)).font_weight(FontWeight::SEMIBOLD).number_of_lines(1u32);
    if !crate::theme::terminal() {
        return view().child(base(label.to_owned()));
    }
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(base(">".into()).text_color(theme().primary))
        .child(base(label.to_lowercase()))
        .child(view().w(px(10.0)).h(px(20.0)).bg(theme().primary.opacity(0.85)))
}

/// The terminal look's rule beside a heading: a hairline, a short lead-in
/// or the fill to the end of the row (the GPUI app types box glyphs; a
/// line needs no clipping).
fn rule(fill: bool) -> View {
    let line = view().h(px(1.0)).bg(theme().muted_foreground.opacity(0.35));
    if fill { line.flex_1().min_w(px(sp::L)) } else { line.w(px(14.0)).flex_shrink_0() }
}

/// A surface: hairline border, the raised card color.
pub fn card() -> View {
    view()
        .gap(px(4.0))
        .p(px(sp::L))
        .rounded(r(10.0))
        .border_1()
        .border_color(theme().border)
        .bg(theme().card)
}

/// A card that leads somewhere: a pointer and a hover.
pub fn card_interactive(on_press: impl Fn() + 'static) -> View {
    card()
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(theme().accent))
        .on_press(move |_: &PressEvent| on_press())
}

/// Small uppercase label above a figure.
pub fn eyebrow(s: impl Into<SharedString>) -> Text {
    let s: SharedString = s.into();
    text(s.to_uppercase())
        .text_size(px(ts::EYEBROW))
        .font_weight(FontWeight::MEDIUM)
        .letter_spacing(px(0.4))
        .text_color(theme().muted_foreground)
        .number_of_lines(1u32)
}

/// Muted one-line caption.
pub fn caption(s: impl IntoReactive<SharedString>) -> Text {
    text(s).text_size(px(ts::CAPTION)).text_color(theme().muted_foreground).number_of_lines(1u32)
}

/// Muted caption that wraps (a note, an explanation).
pub fn caption_wrap(s: impl Into<SharedString>) -> Text {
    text(s.into()).text_size(px(ts::CAPTION)).text_color(theme().muted_foreground)
}

/// A section or card title.
pub fn title(s: impl Into<SharedString>) -> Text {
    text(s.into()).text_size(px(ts::TITLE)).font_weight(FontWeight::SEMIBOLD)
}

/// The ⓘ that explains a metric: its text in a tooltip.
pub fn info(explain: impl Into<SharedString>, size: f32) -> View {
    let explain: SharedString = explain.into();
    view()
        .child(crate::icon::icon("info", size).text_color(theme().muted_foreground.opacity(0.8)))
        .tooltip(
            tooltip()
                .max_w(px(300.0))
                .px(px(10.0))
                .py(px(8.0))
                .rounded(crate::ui::r(8.0))
                .bg(theme().popover)
                .border_1()
                .border_color(theme().border)
                .shadow_lg()
                .child(text(explain).text_size(px(ts::CAPTION)).text_color(theme().foreground)),
        )
}

/// An eyebrow with its ⓘ.
pub fn eyebrow_info(label: impl Into<SharedString>, explain: impl Into<SharedString>) -> View {
    view().flex_row().items_center().gap(px(5.0)).child(eyebrow(label)).child(info(explain, 12.0))
}

/// A section title, its caption, and the ⓘ. Under the terminal look a
/// rule, `── TITLE ⓘ caption ─────`, the title in capitals in the accent.
pub fn section_info(label: &str, caption_text: &str, explain: &str) -> View {
    section_with(label, caption_text, Some(explain))
}

/// [`section_info`] without the ⓘ.
pub fn section(label: &str, caption_text: &str) -> View {
    section_with(label, caption_text, None)
}

fn section_with(label: &str, caption_text: &str, explain: Option<&str>) -> View {
    let term = crate::theme::terminal();
    let title = if term {
        text(label.to_uppercase()).text_size(px(ts::CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(theme().primary).number_of_lines(1u32)
    } else {
        text(label.to_owned()).text_size(px(16.0)).font_weight(FontWeight::SEMIBOLD).number_of_lines(1u32)
    };
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .when(term, |d| d.child(rule(false)))
        .child(title)
        .when_some(explain, |d, e| d.child(info(e.to_owned(), if term { 12.0 } else { 13.0 })))
        .child(if crate::shell::compact() {
            caption_wrap(caption_text.to_owned()).flex_1().min_w(px(0.0))
        } else {
            caption(SharedString::from(caption_text.to_owned())).flex_shrink(1.0).min_w(px(0.0))
        })
        .when(term, |d| d.flex_1().child(rule(true)))
}

/// A small colored tag: tinted background, colored text. Under the
/// terminal look the text in brackets, `[held]`, unfilled.
pub fn chip(s: impl Into<SharedString>, fg: AdaptiveColor) -> View {
    let s: SharedString = s.into();
    if crate::theme::terminal() {
        return view().flex_row().flex_shrink_0().items_center().h(px(18.0))
            .child(text(format!("[{s}]")).text_size(px(11.0)).font_weight(FontWeight::MEDIUM).tabular_nums().text_color(fg).number_of_lines(1u32));
    }
    view()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .h(px(18.0))
        .px(px(6.0))
        .rounded(crate::ui::r(5.0))
        .bg(fg.opacity(0.12))
        .child(text(s).text_size(px(11.0)).font_weight(FontWeight::MEDIUM).tabular_nums().text_color(fg).number_of_lines(1u32))
}

/// "▲ 4.4% 1m": a change, green up, red down, muted when flat.
pub fn delta_over(pct: f64, period: &str) -> View {
    // the terminal look signs it, [+4.4% 1m], where the others draw an arrow
    let term = crate::theme::terminal();
    let (arrow, color) = if pct >= 0.05 {
        (if term { "+" } else { "▲ " }, money_in())
    } else if pct <= -0.05 {
        (if term { "−" } else { "▼ " }, money_out())
    } else {
        ("", theme().muted_foreground)
    };
    let space = if period.is_empty() { "" } else { " " };
    chip(format!("{arrow}{:.1}%{space}{period}", pct.abs()), color)
}

/// A colored dot.
pub fn dot(color: AdaptiveColor, size: f32) -> View {
    view().w(px(size)).h(px(size)).flex_shrink_0().rounded_full().bg(color)
}

/// Legend entry: dot + label.
pub fn legend(color: AdaptiveColor, label: &str) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(dot(color, 7.0))
        .child(text(label.to_owned()).text_size(px(ts::CAPTION)))
}

/// Do key hints mean anything here? Not on the phone layout (no keyboard to
/// speak of): every key cap, "← → to move" line and Keys card goes away.
/// Like the GPUI app's `ui::show_shortcuts`.
/// The browser build: words that name "this computer" or files on it say
/// "this browser" there.
pub const WEB: bool = cfg!(target_family = "wasm");

pub fn show_shortcuts() -> bool {
    !crate::shell::compact()
}

/// A key hint: "Ctrl" "K". Nothing where [`show_shortcuts`] says no.
pub fn kbd(keys: &str) -> View {
    if !show_shortcuts() {
        return view();
    }
    view().flex_row().gap(px(3.0)).children(keys.split('-').map(|k| {
        let label = match k {
            "ctrl" => "Ctrl".to_owned(),
            "shift" => "Shift".to_owned(),
            other => other.to_uppercase(),
        };
        view()
            .px(px(4.0))
            .h(px(17.0))
            .justify_center()
            .rounded(crate::ui::r(4.0))
            .border_1()
            .border_color(theme().border)
            .child(text(label).text_size(px(10.0)).text_color(theme().muted_foreground))
    }))
}

/// A line with a soft fill and no hover, `h` tall: a tile's last months.
pub fn sparkline(values: &[f64], color: &'static str, h: f32) -> impl IntoElement {
    let rows = Rows::from_columns(values.len(), [("v".into(), values.to_vec())]);
    plot()
        .data(rows)
        .y(RowAccessor::key("v"))
        .interactive(false)
        .w_full()
        .h(px(h))
        .stroke_width(px(1.5))
        .child(area().curve(Curve::Natural).background_class(format!("bg-linear-to-b from-{color}/25 to-{color}/0")))
        .child(line().curve(Curve::Natural).stroke_color(tok(color)))
}

/// Budget progress: the spent share filled, a tick at how much of the month
/// has gone.
pub fn pace_bar(spent: f64, budget: f64, elapsed: f64, color: AdaptiveColor, height: f32) -> View {
    let frac = if budget > 0. { (spent / budget).clamp(0., 1.) } else { 0. } as f32;
    view()
        .w_full()
        .h(px(height))
        .child(
            view().absolute().top(px(0.0)).bottom(px(0.0)).left(px(0.0)).right(px(0.0)).rounded_full().bg(theme().muted).overflow_hidden()
                .child(view().h_full().rounded_full().bg(color).w(relative(frac))),
        )
        .child(
            view().absolute().top(px(-3.0)).h(px(height + 6.0)).w(px(2.0)).rounded_full()
                .left(relative(elapsed.clamp(0., 1.) as f32)).bg(theme().foreground.opacity(0.75)),
        )
}

/// A metric tile: label (with its ⓘ), the change, the figure, a caption, a
/// sparkline.
pub struct Tile {
    label: SharedString,
    value: SharedString,
    sub: Option<SharedString>,
    tone: Option<AdaptiveColor>,
    delta: Option<(f64, &'static str)>,
    spark: Option<(Vec<f64>, &'static str)>,
    info: Option<SharedString>,
    min_w: f32,
    open: Option<std::rc::Rc<dyn Fn()>>,
}

impl Tile {
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Tile { label: label.into(), value: value.into(), sub: None, tone: None, delta: None, spark: None, info: None, min_w: 170., open: None }
    }

    /// With an ⓘ that says what it is and how it is computed.
    pub fn explained(label: impl Into<SharedString>, explain: impl Into<SharedString>, value: impl Into<SharedString>) -> Self {
        Tile { info: Some(explain.into()), ..Tile::new(label, value) }
    }

    pub fn sub(mut self, s: impl Into<SharedString>) -> Self {
        self.sub = Some(s.into());
        self
    }

    pub fn tone(mut self, c: AdaptiveColor) -> Self {
        self.tone = Some(c);
        self
    }

    /// The change over `period`, when there is one.
    pub fn delta_opt(mut self, pct: Option<f64>, period: &'static str) -> Self {
        self.delta = pct.filter(|p| p.is_finite()).map(|p| (p, period));
        self
    }

    /// A sparkline under the figure, in the color token `color`.
    pub fn spark(mut self, values: Vec<f64>, color: &'static str) -> Self {
        if values.len() >= 2 {
            self.spark = Some((values, color));
        }
        self
    }

    pub fn min_w(mut self, w: f32) -> Self {
        self.min_w = w;
        self
    }

    /// The tile leads somewhere: a press on it runs `f`.
    pub fn open(mut self, f: impl Fn() + 'static) -> Self {
        self.open = Some(std::rc::Rc::new(f));
        self
    }

    pub fn render(self) -> View {
        let label = match self.info {
            Some(explain) => eyebrow_info(self.label, explain),
            None => view().child(eyebrow(self.label)),
        };
        let value = text(self.value).text_size(px(ts::FIGURE)).line_height(px(28.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums()
            .number_of_lines(if crate::shell::compact() { 2u32 } else { 1 });
        let open = self.open;
        card()
            .flex_1()
            .min_w(px(self.min_w))
            .gap(px(6.0))
            .when_some(open, |d, f| d.cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent)).on_press(move |_: &PressEvent| f()))
            .child(
                view().flex_row().justify_between().items_center().gap(px(8.0)).h(px(18.0))
                    .child(label)
                    .when_some(self.delta, |d, (p, period)| d.child(delta_over(p, period))),
            )
            .child(match self.tone {
                Some(c) => value.text_color(c),
                None => value,
            })
            // the phone's tiles are narrow: the line wraps rather than cuts
            .when_some(self.sub, |d, s| d.child(if crate::shell::compact() { caption_wrap(s) } else { caption(s) }))
            .when_some(self.spark, |d, (vals, color)| d.child(view().mt(px(4.0)).child(sparkline(&vals, color, 30.0))))
    }
}

/// How a [`button`] looks.
#[derive(Clone, Copy, PartialEq)]
pub enum Btn {
    /// the one main action: filled with the accent
    Primary,
    /// a hairline border
    Outline,
    /// text only
    Ghost,
    /// what can't be undone: money-out red, outlined
    Danger,
}

/// The QR code, module by module: dark on white whatever the theme
/// (scanners want that contrast), with the standard 4-module quiet zone.
pub fn qr_view(qr: std::rc::Rc<anser_core::qr::Qr>, side: f32) -> View {
    let s = side * crate::zoom::get();
    view().w(px(side)).h(px(side)).flex_shrink_0().child(canvas(move || {
        let n = qr.size + 8;
        let m = (s / n as f32).floor().max(1.);
        let off = ((s - m * n as f32) / 2.).floor();
        let white = nsh_core::color::Hsla { h: 0., s: 0., l: 1., a: 1. };
        let black = nsh_core::color::Hsla { h: 0., s: 0., l: 0., a: 1. };
        let mut p = Painter::new().begin_path().rect(Bounds::new(point(nsh_core::prelude::px(0.), nsh_core::prelude::px(0.)),
            size(nsh_core::prelude::px(s), nsh_core::prelude::px(s)))).fill_color(white).fill().begin_path();
        for y in 0..qr.size {
            for x in 0..qr.size {
                if qr.dark(x, y) {
                    p = p.rect(Bounds::new(point(nsh_core::prelude::px(off + m * (x + 4) as f32), nsh_core::prelude::px(off + m * (y + 4) as f32)),
                        size(nsh_core::prelude::px(m), nsh_core::prelude::px(m))));
                }
            }
        }
        p.fill_color(black).fill()
    }).absolute().inset_0())
}

/// A small button: an optional icon and a label.
pub fn button(label: &str, icon: Option<&str>, kind: Btn, press: impl Fn() + 'static) -> View {
    let (fg, bg, border) = match kind {
        Btn::Primary => (theme().primary_foreground, theme().primary, theme().primary),
        Btn::Outline => (theme().foreground, theme().background.opacity(0.0), theme().border),
        Btn::Ghost => (theme().muted_foreground, theme().background.opacity(0.0), theme().background.opacity(0.0)),
        Btn::Danger => (money_out(), money_out().opacity(0.08), money_out().opacity(0.5)),
    };
    let mut b = view()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .gap(px(6.0))
        .h(px(30.0))
        .px(px(11.0))
        .rounded(r(7.0))
        .border_1()
        .border_color(border)
        .bg(bg)
        .cursor(Cursor::Pointer)
        .on_press(move |_: &PressEvent| press());
    b = if kind == Btn::Primary { b.hover(|s| s.opacity(0.9)) } else { b.hover(|s| s.bg(theme().accent)) };
    if let Some(i) = icon {
        b = b.child(crate::icon::icon(i, 14.0).text_color(fg));
    }
    b.child(text(label.to_owned()).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).text_color(fg).number_of_lines(1u32))
}

/// A segmented control: one option on. `options` are (label, value).
pub fn segmented<T: Copy + PartialEq + 'static>(options: &[(&str, T)], current: T, on: impl Fn(T) + Clone + 'static) -> View {
    // on the phone layout the options wrap onto more lines rather than run off the screen
    let compact = crate::shell::compact();
    view().flex_row().min_w(px(0.0)).flex_shrink(1.0).child(
        view().flex_row().when(compact, |d| d.flex_wrap().min_w(px(0.0)).flex_shrink(1.0)).p(px(3.0)).gap(px(2.0)).rounded(r(8.0)).border_1().border_color(theme().border)
            .children(options.iter().map(|(label, value)| {
                let (v, is_on, on) = (*value, *value == current, on.clone());
                view()
                    .px(px(11.0))
                    .py(px(4.0))
                    .rounded(r(6.0))
                    .cursor(Cursor::Pointer)
                    .bg(if is_on { theme().secondary } else { theme().secondary.opacity(0.0) })
                    .on_press(move |_: &PressEvent| if !is_on { on(v) })
                    .child(text(label.to_string()).text_size(px(ts::BODY)).number_of_lines(1u32)
                        .font_weight(if is_on { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                        .text_color(if is_on { theme().foreground } else { theme().muted_foreground }))
            })),
    )
}

/// A neutral tag (muted text, the muted surface).
pub fn tag(s: impl Into<SharedString>) -> View {
    let c = chip(s, theme().muted_foreground);
    if crate::theme::terminal() { c } else { c.bg(theme().muted) }
}

/// A horizontal bar row: the label, a bar of `frac`, the value.
pub fn bar_row(label: &str, frac: f64, value: String, color: AdaptiveColor) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .py(px(5.0))
        .child(text(label.to_owned()).w(px(150.0)).flex_shrink(1.0).min_w(px(56.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
        .child(view().flex_1().min_w(px(40.0)).h(px(6.0)).rounded_full().bg(theme().muted)
            .child(view().h_full().rounded_full().bg(color).w(relative(frac.clamp(0., 1.) as f32))))
        .child(text(value).w(px(170.0)).flex_shrink(1.0).min_w(px(96.0)).text_right().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32))
}

thread_local! {
    static DARK: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// The appearance the page is drawn in (set by the shell before each
/// page), for drawings that need plain colors (the travel map's canvas).
pub fn set_dark(on: bool) {
    DARK.with(|d| d.set(on));
}

pub fn is_dark() -> bool {
    DARK.with(|d| d.get())
}

/// The color as drawn now.
pub fn hsla(c: AdaptiveColor) -> nsh_core::color::Hsla {
    if is_dark() { c.dark } else { c.light }
}

/// `#rrggbb` (or `#rgb`) as a color, the same in both modes (a swatch).
pub fn hex_color(hex: &str) -> AdaptiveColor {
    let h = hex.trim().trim_start_matches('#');
    let full: String = if h.len() == 3 { h.chars().flat_map(|c| [c, c]).collect() } else { h.chars().take(6).collect() };
    let v = u32::from_str_radix(&full, 16).unwrap_or(0x808080);
    AdaptiveColor::rgb(v, v)
}

/// Runs `fut` on the engine thread, owned by no view: a click's work goes
/// on when the click redraws its own button (NSH ends a plain `spawn` with
/// the owner it was made under). It only writes long-lived signals.
pub fn task(fut: impl std::future::Future<Output = ()> + 'static) {
    Owner::detached().run(|| {
        spawn(fut);
    });
}

/// `nsh_core::blocking` has no WebAssembly build (no threads): there, the
/// work runs inline, which only the quick local jobs do (the desktop's slow
/// ones, SQLite and HTTP, don't exist on the web).
#[cfg(target_family = "wasm")]
pub fn blocking<R>(f: impl FnOnce() -> R) -> impl std::future::Future<Output = Result<R, String>> {
    async move { Ok(f()) }
}

/// A page, or a card, that only the desktop app has: a short note in place
/// of it (the web build's stand-ins, `pages/*_web.rs`).
#[cfg(target_family = "wasm")]
pub fn desktop_only(title: &str, why: &str) -> View {
    card().p(px(sp::XL)).gap(px(sp::XS)).max_w(px(760.0)).child(self::title(title.to_owned())).child(caption_wrap(why.to_owned()))
}
