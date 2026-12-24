//! The window's chrome: the sidebar (full, or collapsed to an icon rail) and
//! the compact (phone) layout's bottom tab bar, with what GPUI's app.rs and
//! layout.rs do for them.
//!
//! * **Collapsed sidebar.** Ctrl+B or the chevron at the sidebar's foot flips
//!   it between 200 px (labels, key hints, the copy line) and a 56 px rail:
//!   the avatar (still the accounts menu), an icon per page with a tooltip
//!   (label and key), the groups as hairlines, the sync state as a dot (a
//!   press syncs). Saved in theme.toml (`sidebar_collapsed`, the GPUI app's
//!   key), so each app opens as the other left it.
//! * **Compact.** A window narrower than [`COMPACT_BELOW`] (at zoom 1; the
//!   breakpoint follows the zoom) loses the sidebar for a bottom tab bar
//!   ([`TABS`] and "More", a sheet with every page and the groups' names),
//!   the page gutter shrinks to [`GUTTER`].0, the header drops its subtitle
//!   and gets the avatar (the accounts menu: there is no sidebar to hold it),
//!   and touch targets are [`TOUCH`] tall. Pages ask [`compact()`]. The
//!   shell is the only part that is done; see the README for the pages.
//!   Unlike GPUI's `layout::update` (a per-frame static set from the render)
//!   the answer is a memo on the window's width, so only the crossing of the
//!   breakpoint draws the shell again, not every resize.
//!
//! Changed from the GPUI app: no key hints on the phone layout (no keyboard
//! to speak of), and the sidebar draws in a `dynamic` of its own, so
//! collapsing it does not rebuild the page beside it.

use std::sync::atomic::{AtomicBool, Ordering};

use nsh_base::theme as current_theme;
use nsh_base::sheet;
use nsh_core::prelude::*;

use crate::pages::{GROUPS, Page};
use crate::store::{self, Missing};
use crate::ui::{self, ts};
use crate::zoom::px;
use crate::{Ui, fmt};

/// Narrower than this (logical px at zoom 1) is compact.
pub const COMPACT_BELOW: f32 = 600.;
/// Minimum height of a tappable row or tab in compact mode.
pub const TOUCH: f32 = 44.;
/// Height of the bottom tab bar.
pub const TAB_BAR: f32 = 58.;
/// The page gutter: compact, regular.
pub const GUTTER: (f32, f32) = (12., 24.);
/// The sidebar's widths: full, rail.
const WIDTH: (f32, f32) = (200., 56.);

/// Pages on the tab bar; everything else is under "More".
pub const TABS: [Page; 4] = [Page::Overview, Page::Spending, Page::Transactions, Page::Investments];

/// The window's first size: 1280 x 860, or `ANSER_DESKTOP_WINDOW=500x800`
/// (a screenshot aid for the phone layout).
pub fn first_size() -> (i32, i32) {
    std::env::var("ANSER_DESKTOP_WINDOW")
        .ok()
        .and_then(|v| v.split_once('x').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?))))
        .unwrap_or((1280, 860))
}

static COMPACT: AtomicBool = AtomicBool::new(false);

/// Is the window compact now? (Pages built under the shell's `compact`
/// subscription draw again when it changes.)
pub fn compact() -> bool {
    COMPACT.load(Ordering::Relaxed)
}

/// A column's wanted width `w`, but no wider than the phone layout has
/// (a wrapping row of columns then puts each on its own line).
pub fn fit(w: f32) -> nsh_core::geometry::Points {
    px(if compact() { w.min(340.) } else { w })
}

/// The page gutter now.
pub fn gutter() -> f32 {
    if compact() { GUTTER.0 } else { GUTTER.1 }
}

/// The shell's state.
#[derive(Clone, Copy)]
pub struct Shell {
    /// the sidebar is a rail
    pub rail: Signal<bool>,
    /// the window is under the breakpoint (changes only when it crosses)
    pub compact: Memo<bool>,
    /// the "More" sheet is open
    more: Signal<bool>,
    pub add: crate::accounts_menu::Add,
}

impl Shell {
    pub fn new(zoom: Signal<f32>, rail: bool) -> Self {
        let compact = computed(move || {
            let c = window().width.0 < COMPACT_BELOW * zoom.get();
            COMPACT.store(c, Ordering::Relaxed);
            c
        });
        Shell { rail: signal(rail), compact, more: signal(false), add: crate::accounts_menu::Add::new() }
    }

    /// Whether "More" or the add-an-account sheet is open.
    pub fn sheet_open(self) -> bool {
        self.more.get_untracked() || self.add.is_open()
    }

    /// Ctrl+B
    pub fn toggle_rail(self) {
        let on = !self.rail.get_untracked();
        self.rail.set(on);
        crate::theme::save_key("sidebar_collapsed", on.into());
    }
}

fn tip(s: String) -> impl nsh_core::element::IntoTooltip {
    nsh_base::tooltip().px(px(8.0)).py(px(5.0)).rounded(crate::ui::r(6.0)).bg(current_theme().popover).border_1()
        .border_color(current_theme().border).child(text(s).text_size(px(ts::CAPTION)))
}

/// Who the server says is signed in, once it answered (tracked).
fn user_name(ui: Ui) -> String {
    ui.set.acct.who().and_then(|w| w.user).map(|u| u.name).unwrap_or_default()
}

/// The account's name and the server's short host, for the brand.
#[cfg(not(target_family = "wasm"))]
fn account_names(ui: Ui) -> (String, String) {
    let user = user_name(ui);
    let p = anser_core::profiles::active();
    let host = anser_core::profiles::short_host(&p.url).to_owned();
    (if p.label.is_empty() { user } else { p.label }, host)
}

/// The browser has no accounts list: the user over the server the page was
/// served from.
#[cfg(target_family = "wasm")]
fn account_names(ui: Ui) -> (String, String) {
    let url = anser_core::cache::server_url();
    let host = url.split("://").nth(1).unwrap_or(&url).to_owned();
    (user_name(ui), host)
}

/// The avatar tile and, when full, the name over the server.
fn brand(ui: Ui, rail: bool) -> AnyElement {
    let (title, who) = if store::demo() {
        (anser_core::demo::NAME.to_owned(), anser_core::demo::LABEL.to_owned())
    } else {
        let (label, host) = account_names(ui);
        let title = if label.is_empty() { "Anser".to_owned() } else { label };
        (title, if host.is_empty() { "local-first".to_owned() } else { host })
    };
    // initials, as the GPUI app's avatar: "Alex Demo" -> "AD"
    let initial: String = title.split_whitespace().take(2).filter_map(|w| w.chars().next()).collect::<String>().to_uppercase();
    let initial = if initial.is_empty() { "A".to_owned() } else { initial };
    let acct = ui.set.acct;
    let avatar = dynamic(move || vec![crate::pages::account::avatar(acct, 30.0).unwrap_or_else(|| avatar_tile(initial.clone(), 30.0)).into_element()]);
    let b = view().flex_row().items_center().gap(px(10.0)).pb(px(6.0)).child(avatar);
    let b = if rail {
        b.justify_center()
    } else {
        b.px(px(10.0)).child(view().flex_1().min_w(px(0.0))
            .child(text(title).text_size(px(14.0)).font_weight(FontWeight::SEMIBOLD).number_of_lines(1u32))
            .child(text(who).text_size(px(11.0)).text_color(current_theme().muted_foreground).number_of_lines(1u32)))
    };
    // the avatar menu: switch accounts, add one
    let b = view().cursor(Cursor::Pointer).child(b);
    crate::accounts_menu::menu_on(ui, b)
}

/// "Alex Demo" -> a tile with "AD".
fn avatar_tile(initial: String, size: f32) -> View {
    view().w(px(size)).h(px(size)).flex_shrink_0().rounded(crate::ui::r(7.0)).bg(current_theme().primary).items_center().justify_center()
        .child(text(initial).text_size(px(size * 0.4)).font_weight(FontWeight::BOLD).text_color(current_theme().primary_foreground))
}

/// The header's avatar on the phone layout: it opens the accounts menu.
pub(crate) fn header_avatar(ui: Ui) -> impl IntoElement {
    dynamic(move || vec![header_avatar_now(ui)])
}

fn header_avatar_now(ui: Ui) -> AnyElement {
    let name = if store::demo() { anser_core::demo::NAME.to_owned() } else { account_names(ui).0 };
    let initial: String = name.split_whitespace().take(2).filter_map(|w| w.chars().next()).collect::<String>().to_uppercase();
    let initial = if initial.is_empty() { "A".to_owned() } else { initial };
    let acct = ui.set.acct;
    let tile = view().cursor(Cursor::Pointer)
        .child(dynamic(move || vec![crate::pages::account::avatar(acct, 32.0).unwrap_or_else(|| avatar_tile(initial.clone(), 32.0)).into_element()]));
    crate::accounts_menu::menu_on(ui, tile)
}

/// The groups with their visible pages; one with none has no heading either.
fn groups(ui: Ui) -> Vec<(&'static str, Vec<Page>)> {
    GROUPS.iter().map(|(label, pages)| (*label, pages.iter().copied().filter(|p| ui.visible(*p)).collect::<Vec<_>>()))
        .filter(|(_, pages)| !pages.is_empty()).collect()
}

/// The sidebar, drawn again when it collapses or expands.
pub(crate) fn sidebar(ui: Ui) -> impl IntoElement {
    dynamic(move || vec![sidebar_now(ui, ui.shell.rail.get()).into_element()])
}

fn sidebar_now(ui: Ui, rail: bool) -> View {
    let pad = if rail { 8.0 } else { 10.0 };
    let nav = scroll().flex_1().child(view().gap(px(2.0)).child(dynamic(move || {
        let mut out: Vec<AnyElement> = Vec::new();
        for (label, pages) in groups(ui) {
            if rail {
                // the groups as hairlines between icons
                out.push(view().mx(px(10.0)).my(px(8.0)).h(px(1.0)).bg(ui::tok("sidebar-border")).into_element());
            } else {
                out.push(text(label.to_uppercase()).text_size(px(10.5)).font_weight(FontWeight::MEDIUM)
                    .text_color(current_theme().muted_foreground.opacity(0.8)).px(px(10.0)).pt(px(14.0)).pb(px(4.0)).into_element());
            }
            for p in pages {
                out.push(nav_item(ui, p, rail, pad).into_element());
            }
        }
        out
    })));

    let chevron = view()
        .flex_row()
        .h(px(28.0))
        .items_center()
        .when(rail, |d| d.justify_center())
        .when(!rail, |d| d.justify_end().px(px(4.0)))
        .child(
            view()
                .w(px(28.0))
                .h(px(28.0))
                .rounded(crate::ui::r(8.0))
                .items_center()
                .justify_center()
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(ui::tok("sidebar-accent").opacity(0.55)))
                .on_press(move |_: &PressEvent| ui.shell.toggle_rail())
                .child(crate::icon::icon(if rail { "chevron-right" } else { "chevron-left" }, 16.0).text_color(current_theme().muted_foreground))
                .tooltip(tip(format!("{} · Ctrl+B", if rail { "Expand the sidebar" } else { "Collapse the sidebar" }))),
        );

    let footer = view().gap(px(8.0)).pt(px(12.0)).border_t_1().border_color(current_theme().border);
    let footer = (if rail {
        // the sync state as a dot; a press syncs
        footer.items_center().child(dynamic(move || {
            let (color, label, detail) = crate::sync_status(ui);
            vec![view()
                .w(px(28.0))
                .h(px(28.0))
                .rounded(crate::ui::r(8.0))
                .items_center()
                .justify_center()
                .when(!store::demo(), |d| d.cursor(Cursor::Pointer).hover(|s| s.bg(ui::tok("sidebar-accent").opacity(0.55)))
                    .on_press(move |_: &PressEvent| ui.sync_pressed()))
                .child(ui::dot(color, 7.0))
                .tooltip(tip(format!("{label} · {detail}")))
                .into_element()]
        }))
    } else {
        footer.px(px(10.0))
            .child(dynamic(move || {
                let line = ui.store.with(|s| match s {
                    Some(Ok(s)) if ui::WEB => format!("{} entries", fmt::count(s.ledger.entries.len() as f64)),
                    Some(Ok(s)) => format!("{} entries on this machine", fmt::count(s.ledger.entries.len() as f64)),
                    Some(Err(Missing::Locked)) => "the local copy is locked".into(),
                    Some(Err(_)) => "no local copy yet".into(),
                    None if ui::WEB => "loading…".into(),
                    None => "loading the local copy…".into(),
                });
                vec![ui::caption(line).tabular_nums().into_element()]
            }))
            .child(view().flex_row().flex_wrap().gap(px(10.0))
                .child(view().flex_row().items_center().gap(px(4.0)).child(ui::kbd("ctrl-h")).child(ui::caption("private")))
                .child(view().flex_row().items_center().gap(px(4.0)).child(ui::kbd("ctrl-t")).child(ui::caption("theme"))))
    })
    .child(chevron);

    view()
        .w(px(if rail { WIDTH.1 } else { WIDTH.0 }))
        .flex_shrink_0()
        .h_full()
        .px(px(pad))
        .pt(px(16.0))
        .pb(px(14.0))
        .bg(ui::tok("sidebar"))
        .border_r_1()
        .border_color(current_theme().border)
        // drawn again when the server says who is signed in
        .child(dynamic(move || vec![brand(ui, rail)]))
        .child(nav)
        .child(footer)
}

fn nav_item(ui: Ui, p: Page, rail: bool, pad: f32) -> View {
    let active = move || ui.page.get() == p;
    let key = p.key();
    let item = view()
        .flex_row()
        .items_center()
        .h(px(if rail { 36.0 } else { 32.0 }))
        .gap(px(10.0))
        .rounded(crate::ui::r(8.0))
        .cursor(Cursor::Pointer)
        .bg(move || if active() { ui::tok("sidebar-accent") } else { ui::tok("sidebar-accent").opacity(0.0) })
        .hover(|s| s.bg(ui::tok("sidebar-accent").opacity(0.55)))
        .on_press(move |_: &PressEvent| ui.go(p))
        // the active page's accent bar, on the sidebar's edge
        .child(view().absolute().left(px(-pad)).top(px(if rail { 10.0 } else { 8.0 })).w(px(3.0)).h(px(16.0)).rounded_full()
            .bg(move || if active() { current_theme().primary } else { current_theme().primary.opacity(0.0) }))
        .child(crate::icon::icon(p.icon(), 16.0)
            .text_color(move || if active() { current_theme().primary } else { current_theme().muted_foreground }));
    if rail {
        let label = if key.is_empty() { p.label().to_owned() } else { format!("{} · Ctrl+{key}", p.label()) };
        return item.justify_center().tooltip(tip(label));
    }
    item.px(px(10.0))
        .child(text(p.label()).flex_1().text_size(px(13.5)).number_of_lines(1u32)
            .text_color(move || if active() { current_theme().foreground } else { current_theme().muted_foreground }))
        .child(text(key).text_size(px(10.5)).text_color(current_theme().muted_foreground.opacity(0.6)))
}

// ---------------------------------------------------------------------------
// the phone layout
// ---------------------------------------------------------------------------

fn short_label(p: Page) -> &'static str {
    match p {
        Page::Investments => "Invest",
        Page::Review => "Year",
        Page::Subscriptions => "Subs",
        p => p.label(),
    }
}

/// The bottom tab bar: [`TABS`] and "More" (every page, in a sheet).
pub(crate) fn tab_bar(ui: Ui) -> impl IntoElement {
    let more = ui.shell.more;
    let bar = dynamic(move || {
        let page = ui.page.get();
        let on_more = !TABS.contains(&page);
        let tab = |icon: &str, label: &str, on: bool, press: Box<dyn Fn()>| {
            let c = if on { current_theme().primary } else { current_theme().muted_foreground };
            view()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .items_center()
                .justify_center()
                .gap(px(3.0))
                .cursor(Cursor::Pointer)
                .on_press(move |_: &PressEvent| press())
                .child(crate::icon::icon(icon, 20.0).text_color(c))
                .child(text(label.to_owned()).text_size(px(10.5)).text_color(c).number_of_lines(1u32)
                    .font_weight(if on { FontWeight::MEDIUM } else { FontWeight::NORMAL }))
        };
        let mut row = view()
            .flex_row()
            .flex_shrink_0()
            .w_full()
            .h(px(TAB_BAR))
            .px(px(4.0))
            .bg(ui::tok("sidebar"))
            .border_t_1()
            .border_color(current_theme().border);
        for p in TABS.into_iter().filter(|p| ui.visible(*p)) {
            row = row.child(tab(p.icon(), short_label(p), p == page, Box::new(move || ui.go(p))));
        }
        row = row.child(tab("menu", if on_more { short_label(page) } else { "More" }, on_more, Box::new(move || more.set(true))));
        vec![row.into_element()]
    });
    view().child(bar).child(more_sheet(ui))
}

/// "More": every page as a big tappable row, in a sheet from the bottom.
fn more_sheet(ui: Ui) -> impl IntoElement {
    let more = ui.shell.more;
    dynamic(move || {
        if !more.get() {
            return vec![];
        }
        let page = ui.page.get_untracked();
        let mut list = view().gap(px(2.0)).px(px(12.0)).pb(px(12.0));
        for (label, pages) in groups(ui) {
            list = list.child(ui::eyebrow(label).px(px(12.0)).pt(px(8.0)).pb(px(2.0)));
            for p in pages {
                let on = p == page;
                list = list.child(
                    view()
                        .flex_row()
                        .items_center()
                        .h(px(TOUCH))
                        .px(px(12.0))
                        .gap(px(14.0))
                        .rounded(crate::ui::r(8.0))
                        .cursor(Cursor::Pointer)
                        .when(on, |d| d.bg(ui::tok("sidebar-accent")))
                        .on_press(move |_: &PressEvent| {
                            more.set(false);
                            ui.go(p);
                        })
                        .child(crate::icon::icon(p.icon(), 20.0).text_color(if on { current_theme().primary } else { current_theme().muted_foreground }))
                        .child(text(p.label()).text_size(px(15.0)).font_weight(if on { FontWeight::MEDIUM } else { FontWeight::NORMAL })),
                );
            }
        }
        vec![sheet()
            .default_open(true)
            .side(nsh_core::overlay::Placement::Bottom)
            .popup_class("bg-background border-t border-border")
            .on_close(move || more.set(false))
            .child(view()
                .child(view().flex_row().items_center().justify_between().h(px(TOUCH)).pl(px(24.0)).pr(px(8.0))
                    .child(ui::title("More"))
                    .child(view().w(px(TOUCH)).h(px(TOUCH)).items_center().justify_center().rounded(crate::ui::r(8.0)).cursor(Cursor::Pointer)
                        .on_press(move |_: &PressEvent| more.set(false))
                        .child(crate::icon::icon("x", 18.0).text_color(current_theme().muted_foreground))))
                .child(scroll().max_h(px(560.0)).child(list)))
            .into_element()]
    })
}
