//! The search palette (Ctrl+K): one box over the window that finds pages,
//! actions, themes, trips and transactions, and takes you there.
//!
//! Ported from the GPUI app's palette (desktop/app/src/palette.rs plus the
//! dialog in app.rs). What changed, and why:
//! - Trips are searched too (a place or a year opens Travel on that trip);
//!   the GPUI palette only knew pages, actions, themes and transactions.
//! - A transaction hit opens Transactions filtered to its description *and*
//!   its detail sheet, not just the filter: one step less to read the row.
//! - No live theme preview while the highlight moves: NSH saves a theme to
//!   theme.toml when it is applied, and a preview that writes the owner's
//!   file on every arrow key is not worth it. Enter applies, the check mark
//!   says which one is current.
//! - No `ANSER_DESKTOP_PALETTE` env seeding and no Ctrl+Enter plot: the
//!   first was a GPUI screenshot aid, the second needs the plot dialog.
//! - Privacy is an action ("Hide / show amounts"), as the sidebar has it.
//!
//! [`filter`] is pure (unit-tested); [`Pal`] holds the state and draws it.

use std::rc::Rc;
use std::time::Duration;

use anser_core::travel::Trip;
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::pages::Page;
use crate::pages::transactions::find_row;
use crate::pages::travel::find_trip;
use crate::store::Store;
use crate::theme::PALETTES;
use crate::ui::{self, ts};
use crate::zoom::px;
use crate::Ui;

/// Transactions listed for a query.
const HITS: usize = 14;
/// Trips listed for a query.
const TRIPS: usize = 4;
const ROW: f32 = 36.0;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    SyncNow,
    RefreshLive,
    ToggleMode,
    TogglePrivacy,
}

/// (action, label, icon, extra keywords)
const ACTIONS: [(Action, &str, &str, &[&str]); 4] = [
    (Action::SyncNow, "Sync now", "rotate-cw", &["refresh", "pull", "update"]),
    (Action::RefreshLive, "Fetch from your accounts", "cloud", &["sync", "refresh", "live", "force", "update", "crypto", "ibkr", "okx", "binance", "prices", "broker"]),
    (Action::ToggleMode, "Toggle dark / light", "sun", &["theme", "mode", "dark", "light"]),
    (Action::TogglePrivacy, "Hide / show amounts", "eye-off", &["privacy", "private", "hide", "show", "amounts", "mask"]),
];

/// A look the palette can apply.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Choice {
    Palette(&'static str),
    /// true = dark
    Mode(bool),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Entry {
    Page(Page),
    Action(Action),
    /// the choice, its label, whether it is the saved one
    Theme(Choice, String, bool),
    /// index into the oldest-first trip list
    Trip(usize),
    /// index into the ledger
    Hit(usize),
}

/// The groups, in display order.
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Results {
    pub pages: Vec<Entry>,
    pub actions: Vec<Entry>,
    pub themes: Vec<Entry>,
    pub trips: Vec<Entry>,
    pub hits: Vec<Entry>,
}

impl Results {
    pub fn groups(&self) -> [(&'static str, &[Entry]); 5] {
        [("Go to", &self.pages), ("Actions", &self.actions), ("Themes", &self.themes), ("Trips", &self.trips), ("Transactions", &self.hits)]
    }

    /// Every entry, top to bottom: what the arrow keys walk.
    pub fn flat(&self) -> Vec<&Entry> {
        self.groups().into_iter().flat_map(|(_, g)| g.iter()).collect()
    }
}

const THEME_WORDS: [&str; 5] = ["theme", "palette", "colors", "colours", "appearance"];

/// Pages (already limited to the visible ones), actions, themes and trips
/// matching `q`. Themes and trips show only for a non-empty query, to keep
/// the empty palette tidy; transaction hits are the searcher's, added by the
/// caller. `palette` / `mode` are the saved ones (they carry the check).
pub fn filter(q: &str, pages: impl IntoIterator<Item = Page>, trips: &[Trip], palette: &str, mode: &str) -> Results {
    let ql = q.trim().to_lowercase();
    let pages = pages.into_iter().filter(|p| ql.is_empty() || p.label().to_lowercase().contains(&ql)).map(Entry::Page).collect();
    let actions = ACTIONS.iter()
        .filter(|(_, label, _, kw)| ql.is_empty() || label.to_lowercase().contains(&ql) || kw.contains(&ql.as_str()))
        .map(|(a, ..)| Entry::Action(*a))
        .collect();
    Results { pages, actions, themes: themes(&ql, palette, mode), trips: find_trips(&ql, trips), hits: Vec::new() }
}

fn themes(ql: &str, palette: &str, mode: &str) -> Vec<Entry> {
    if ql.is_empty() {
        return Vec::new();
    }
    let by_word = THEME_WORDS.contains(&ql);
    let palettes = PALETTES.iter().map(|(id, label)| (Choice::Palette(id), label.to_string(), palette == *id, by_word));
    let modes = [(true, "Dark mode", "dark"), (false, "Light mode", "light")]
        .map(|(dark, label, word)| (Choice::Mode(dark), label.to_string(), mode == word, by_word || ql == word));
    palettes.chain(modes)
        .filter(|(_, label, _, kw)| *kw || label.to_lowercase().contains(ql))
        .map(|(choice, label, current, _)| Entry::Theme(choice, label, current))
        .collect()
}

/// The newest trips whose places or dates contain `ql` ("japan", "2025", "jun").
fn find_trips(ql: &str, trips: &[Trip]) -> Vec<Entry> {
    if ql.is_empty() {
        return Vec::new();
    }
    trips.iter().enumerate().rev()
        .filter(|(_, t)| t.label().to_lowercase().contains(ql) || t.start.starts_with(ql) || t.end.starts_with(ql))
        .take(TRIPS)
        .map(|(i, _)| Entry::Trip(i))
        .collect()
}

/// The palette's state, kept across rebuilds of the window.
#[derive(Clone, Copy)]
pub struct Pal {
    open: Signal<bool>,
    query: Signal<String>,
    /// the highlighted row, an index into [`Results::flat`]
    sel: Signal<usize>,
    res: Signal<Rc<Results>>,
    /// the highlighted row, so the arrow keys can scroll it into view
    row: ElementRef,
}

impl Pal {
    pub fn new() -> Self {
        Pal { open: signal(false), query: signal(String::new()), sel: signal(0), res: signal(Rc::new(Results::default())), row: element_ref() }
    }

    pub(crate) fn is_open(self) -> bool {
        self.open.get_untracked()
    }

    /// On screen (tracked): the browser's Back closes it.
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))] // Back: history.rs
    pub(crate) fn shown(self) -> bool {
        self.open.get()
    }

    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))] // Back: history.rs
    pub(crate) fn set_open(self, on: bool) {
        self.open.set(on);
    }

    /// Ctrl+K: open, or close when open.
    pub(crate) fn toggle(self, ui: Ui) {
        if self.open.get_untracked() {
            self.open.set(false);
        } else {
            self.query.set(String::new());
            self.sel.set(0);
            self.res.set(Rc::new(run(ui, "")));
            self.open.set(true);
        }
    }

    /// A new copy shows: its hits and trips are numbered anew, so search
    /// again and keep the highlight on the one it was on.
    pub(crate) fn carry(self, ui: Ui, old: &Store, new: &Store) {
        if !self.open.get_untracked() {
            return;
        }
        let at = self.sel.get_untracked();
        let was = self.res.with_untracked(|r| r.flat().get(at).map(|e| (*e).clone()));
        let now = match was {
            Some(Entry::Hit(i)) => find_row(&old.ledger, i, &new.ledger).map(Entry::Hit),
            Some(Entry::Trip(i)) => find_trip(&old.trip_list, i, &new.trip_list).map(Entry::Trip),
            e => e,
        };
        let res = run(ui, &self.query.get_untracked());
        let flat = res.flat();
        let sel = flat.iter().position(|e| Some(*e) == now.as_ref()).unwrap_or(at.min(flat.len().saturating_sub(1)));
        self.sel.set(sel);
        self.res.set(Rc::new(res));
    }

    fn search(self, ui: Ui, q: &str) {
        self.query.set(q.to_owned());
        self.sel.set(0);
        self.res.set(Rc::new(run(ui, q)));
    }

    fn step(self, down: bool) {
        let n = self.res.with_untracked(|r| r.flat().len());
        if n == 0 {
            return;
        }
        let at = self.sel.get_untracked();
        self.sel.set(if down { (at + 1) % n } else { (at + n - 1) % n });
        // after the rows are drawn again: show the highlighted one
        let row = self.row;
        set_timeout(Duration::from_millis(0), move || row.reveal(RevealOptions::default().vertical(ScrollAlignment::Nearest).animated(false)));
    }

    /// Close, then go where `e` says.
    fn pick(self, ui: Ui, e: Entry) {
        self.open.set(false);
        match e {
            Entry::Page(p) => ui.go(p),
            Entry::Action(Action::SyncNow) => ui.sync_pressed(),
            Entry::Action(Action::RefreshLive) => ui.refresh_live(),
            Entry::Action(Action::ToggleMode) => ui.toggle_dark(),
            Entry::Action(Action::TogglePrivacy) => ui.toggle_private(),
            Entry::Theme(Choice::Palette(id), ..) => ui.set_look("palette", id.into()),
            Entry::Theme(Choice::Mode(dark), ..) => ui.set_look("mode", if dark { "dark" } else { "light" }.into()),
            Entry::Trip(i) => {
                ui.trav.year.set(None);
                ui.trav.open.set(Some(i));
                ui.go(Page::Travel);
            }
            Entry::Hit(i) => {
                let desc = ui.store.with_untracked(|s| match s {
                    Some(Ok(s)) => s.ledger.entries.get(i).map(crate::fmt::description_query),
                    _ => None,
                });
                if let Some(d) = desc {
                    ui.go(Page::Transactions);
                    ui.txn.show(d);
                    ui.txn.open(i);
                }
            }
        }
    }

    /// The overlay: nothing while closed.
    pub(crate) fn view(self, ui: Ui) -> View {
        // box-none: the closed palette must not take the window's clicks
        view().absolute().top(px(0.0)).left(px(0.0)).right(px(0.0)).bottom(px(0.0))
            .pointer_events(PointerEvents::BoxNone).child(dynamic(move || {
            if !self.open.get() {
                return vec![];
            }
            vec![self.panel(ui).into_element()]
        }))
    }

    fn panel(self, ui: Ui) -> View {
        let t = nsh_base::theme();
        let field = view()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .px(px(14.0))
            .h(px(48.0))
            .border_b_1()
            .border_color(t.border)
            .child(crate::icon::icon("search", 16.0).text_color(t.muted_foreground))
            .child(
                input()
                    .flex_1()
                    .min_w(px(0.0))
                    .auto_focus(true)
                    .text_size(px(ts::BODY + 1.0))
                    .placeholder("Search transactions, trips, pages, actions, themes…")
                    .value(move || self.query.get())
                    .on_change(move |v: &str| self.search(ui, v))
                    .on_key_press(move |k: &str| match k {
                        "ArrowDown" => self.step(true),
                        "ArrowUp" => self.step(false),
                        "Escape" => self.open.set(false),
                        "Enter" => {
                            let e = self.res.with_untracked(|r| r.flat().get(self.sel.get_untracked()).map(|e| (*e).clone()));
                            if let Some(e) = e {
                                self.pick(ui, e);
                            }
                        }
                        _ => {}
                    }),
            );
        let list = scroll().max_h(px(440.0)).child(dynamic(move || vec![self.list(ui).into_element()]));
        let footer = view()
            .flex_row()
            .items_center()
            .gap(px(14.0))
            .px(px(14.0))
            .py(px(8.0))
            .border_t_1()
            .border_color(t.border)
            .child(view().flex_row().items_center().gap(px(5.0)).child(ui::kbd("up")).child(ui::kbd("down")).child(ui::caption("move")))
            .child(view().flex_row().items_center().gap(px(5.0)).child(ui::kbd("enter")).child(ui::caption("open")))
            .child(view().flex_row().items_center().gap(px(5.0)).child(ui::kbd("esc")).child(ui::caption("close")));
        // no keyboard hints on the phone layout (and nothing to say there)
        let footer = view().when(ui::show_shortcuts(), |d| d.child(footer));
        let panel = view()
            .w_full()
            .max_w(px(640.0))
            .flex_shrink_0()
            .rounded(ui::r(12.0))
            .border_1()
            .border_color(t.border)
            .bg(t.popover)
            .overflow_hidden()
            // a press on the panel is not a press on the backdrop
            .on_press(|_: &PressEvent| {})
            .child(field)
            .child(list)
            .child(footer);
        view()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .bottom(px(0.0))
            .items_center()
            .pt(px(if crate::shell::compact() { 24.0 } else { 90.0 }))
            .px(px(if crate::shell::compact() { 8.0 } else { 16.0 }))
            .bg(t.background.opacity(0.7))
            .on_press(move |_: &PressEvent| self.open.set(false))
            .child(panel)
    }

    /// The grouped rows for the current results and highlight.
    fn list(self, ui: Ui) -> View {
        let t = nsh_base::theme();
        let res = self.res.get();
        let at = self.sel.get();
        let mut col = view().py(px(4.0));
        if res.flat().is_empty() {
            return col.child(ui::caption("Nothing matches").px(px(14.0)).py(px(10.0)));
        }
        let mut n = 0;
        for (label, group) in res.groups() {
            if group.is_empty() {
                continue;
            }
            col = col.child(ui::caption(label.to_uppercase()).text_size(px(10.5)).px(px(14.0)).pt(px(8.0)).pb(px(4.0)));
            for e in group {
                let ix = n;
                n += 1;
                let on = ix == at;
                let e2 = e.clone();
                let mut row = view()
                    .flex_row()
                    .items_center()
                    .gap(px(10.0))
                    .h(px(ROW))
                    .mx(px(6.0))
                    .px(px(8.0))
                    .rounded(ui::r(8.0))
                    .cursor(Cursor::Pointer)
                    .bg(if on { t.accent } else { t.accent.opacity(0.0) })
                    .hover(|s| s.bg(t.accent.opacity(0.7)))
                    .on_press(move |_: &PressEvent| self.pick(ui, e2.clone()))
                    .child(self.row_body(ui, e));
                if on {
                    row = row.element_ref(&self.row);
                }
                col = col.child(row);
            }
        }
        col
    }

    fn row_body(self, ui: Ui, e: &Entry) -> View {
        let t = nsh_base::theme();
        let name = |s: String| text(s).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32);
        let lead = |icon: &str| crate::icon::icon(icon, 16.0).text_color(t.muted_foreground);
        match e {
            Entry::Page(p) => view().flex_row().items_center().gap(px(10.0)).flex_1().min_w(px(0.0)).child(lead(p.icon())).child(name(p.label().into()))
                .child(ui::caption(p.key().to_string()).text_color(t.muted_foreground.opacity(0.7))),
            Entry::Action(a) => {
                let (_, label, icon, _) = ACTIONS.iter().find(|(x, ..)| x == a).copied().unwrap_or(ACTIONS[0]);
                view().flex_row().items_center().gap(px(10.0)).flex_1().min_w(px(0.0)).child(lead(icon)).child(name(label.into()))
            }
            Entry::Theme(c, label, current) => {
                let icon = match (current, c) {
                    (true, _) => "check",
                    (_, Choice::Mode(true)) => "moon",
                    (_, Choice::Mode(false)) => "sun",
                    _ => "settings",
                };
                view().flex_row().items_center().gap(px(10.0)).flex_1().min_w(px(0.0)).child(lead(icon)).child(name(label.clone()))
            }
            Entry::Trip(i) => ui.store.with_untracked(|s| match s {
                Some(Ok(s)) => match s.trip_list.get(*i) {
                    Some(tr) => view().flex_row().items_center().gap(px(10.0)).flex_1().min_w(px(0.0)).child(lead("map")).child(name(tr.label()))
                        .child(ui::caption(format!("{} → {}", tr.start, tr.end)).tabular_nums())
                        .child(text(fmt::money(tr.total_hkd())).w(px(100.0)).text_right().flex_shrink_0().text_size(px(ts::BODY)).tabular_nums().text_color(ui::money_out())),
                    None => view(),
                },
                _ => view(),
            }),
            Entry::Hit(i) => ui.store.with_untracked(|s| match s {
                Some(Ok(s)) => match s.ledger.entries.get(*i) {
                    Some(en) => {
                        let (hkd, amount) = crate::fmt::entry_amount(en, 1., true, fmt::signed_money);
                        view().flex_row().items_center().gap(px(10.0)).flex_1().min_w(px(0.0))
                            .child(ui::caption(en.date.clone()).w(px(82.0)).flex_shrink_0().tabular_nums())
                            .child(crate::logo::tile(crate::logo::for_entry(en), 20.0))
                            .child(name(crate::fmt::description(en)))
                            .when(!crate::shell::compact(), |d| d.child(view().max_w(px(150.0)).child(crate::category::label(&en.category))))
                            .child(text(amount).w(px(110.0)).text_right().flex_shrink_0().text_size(px(ts::BODY)).tabular_nums().text_color(ui::signed_color(hkd)))
                    }
                    None => view(),
                },
                _ => view(),
            }),
        }
    }
}

use crate::fmt;

/// What `q` finds in the open copy (just pages and actions while it loads).
fn run(ui: Ui, q: &str) -> Results {
    let cfg = crate::theme::Config::load();
    let pages = crate::pages::GROUPS.iter().flat_map(|(_, p)| p.iter().copied()).filter(|p| ui.visible(*p));
    ui.store.with_untracked(|s| match s {
        Some(Ok(s)) => {
            let mut r = filter(q, pages, &s.trip_list, &cfg.palette, &cfg.mode);
            if !q.trim().is_empty() {
                r.hits = s.searcher.borrow_mut().search(&s.ledger, q, HITS).into_iter().map(Entry::Hit).collect();
            }
            r
        }
        _ => filter(q, pages, &[], &cfg.palette, &cfg.mode),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trip(places: &[&str], start: &str, end: &str) -> Trip {
        Trip { start: start.into(), end: end.into(), places: places.iter().map(|s| s.to_string()).collect(), home: "HK".into(), away_rows: vec![],
            booked_rows: vec![], away_hkd: 0., booked_hkd: 0., by_category: vec![] }
    }

    fn all() -> Vec<Page> {
        crate::pages::GROUPS.iter().flat_map(|(_, p)| p.iter().copied()).collect()
    }

    fn themes_of(r: &Results) -> Vec<String> {
        r.themes.iter().filter_map(|e| match e { Entry::Theme(_, l, _) => Some(l.clone()), _ => None }).collect()
    }

    #[test]
    fn an_empty_query_lists_pages_and_actions_only() {
        let r = filter("  ", all(), &[trip(&["Japan"], "2025-01-01", "2025-01-09")], "warm", "dark");
        assert_eq!(r.pages.len(), all().len());
        assert_eq!(r.actions.len(), ACTIONS.len());
        assert!(r.themes.is_empty() && r.trips.is_empty());
    }

    #[test]
    fn themes_show_for_a_theme_word_or_a_name() {
        assert_eq!(themes_of(&filter("theme", all(), &[], "warm", "dark")).len(), PALETTES.len() + 2);
        assert_eq!(themes_of(&filter("term", all(), &[], "warm", "dark")), ["Terminal"]);
        assert_eq!(themes_of(&filter("LIGHT", all(), &[], "warm", "dark")), ["Light mode"]);
        assert!(themes_of(&filter("zzz", all(), &[], "warm", "dark")).is_empty());
    }

    #[test]
    fn the_saved_palette_and_mode_carry_the_check() {
        let checked: Vec<_> = filter("theme", all(), &[], "nord", "light").themes.into_iter()
            .filter_map(|e| match e { Entry::Theme(_, l, true) => Some(l), _ => None })
            .collect();
        assert_eq!(checked, ["Nord", "Light mode"]);
    }

    #[test]
    fn trips_are_found_by_place_or_date_newest_first() {
        let trips = [trip(&["Japan"], "2024-03-01", "2024-03-09"), trip(&["Italy", "Europe"], "2025-06-01", "2025-06-12"), trip(&["Japan"], "2025-11-02", "2025-11-10")];
        assert_eq!(filter("japan", all(), &trips, "", "").trips, [Entry::Trip(2), Entry::Trip(0)]);
        assert_eq!(filter("2025-06", all(), &trips, "", "").trips, [Entry::Trip(1)]);
        assert_eq!(filter("italy", all(), &trips, "", "").trips, [Entry::Trip(1)]);
        assert!(filter("peru", all(), &trips, "", "").trips.is_empty());
    }

    #[test]
    fn the_arrow_keys_walk_the_groups_top_to_bottom() {
        let r = filter("sync", all(), &[], "", "");
        assert_eq!(r.flat(), [&Entry::Action(Action::SyncNow), &Entry::Action(Action::RefreshLive)]);
        let r = filter("", all(), &[], "", "");
        assert_eq!(r.flat().len(), r.pages.len() + r.actions.len());
        assert_eq!(r.flat()[r.pages.len()], &Entry::Action(Action::SyncNow));
    }
}
