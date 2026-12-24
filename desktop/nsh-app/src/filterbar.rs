//! The filter bar, as desktop/app/src/filterbar.rs: a query's filters as
//! chips (× removes one, a press flips "only" and "not") and buttons that
//! add them (pickers with row counts, the date, amount and direction
//! menus). It keeps no state of its own: it reads the query and hands the
//! rewritten one to `on_query`. Transactions shows every button, Spending
//! the accounts and categories that count. "Saved" names a query and brings
//! it back (crate::saved; one popover, where the GPUI app has a menu and then
//! a dialog).

use crate::zoom::px;
use std::rc::Rc;

use anser_core::filter::{self, DateRange, Dim, Filter, Term};
use nsh_base::{menu, menu_item, popover, theme};
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::fmt;
use crate::store::Store;
use crate::ui::{self, ts};

/// Takes the rewritten query.
pub type OnQuery = Rc<dyn Fn(String)>;


/// An add button.
#[derive(Clone, Copy, PartialEq)]
pub enum Add {
    /// keep only the picked values
    Only(Dim),
    /// leave the picked values out
    Not(Dim),
    Date,
    Amount,
    Direction,
}

/// The Transactions page: everything.
pub const TRANSACTIONS: &[Add] = &[
    Add::Only(Dim::Account), Add::Only(Dim::Category), Add::Only(Dim::Merchant), Add::Date, Add::Amount,
    Add::Direction, Add::Only(Dim::Currency), Add::Only(Dim::Trip),
];

/// The Spending page: which accounts and categories count.
pub const SPENDING: &[Add] = &[
    Add::Only(Dim::Account), Add::Not(Dim::Account), Add::Not(Dim::Category), Add::Only(Dim::Category), Add::Only(Dim::Currency),
];

fn amount_label(t: &Term) -> Option<String> {
    Some(match t {
        Term::Above(v) => format!("Amount > {}", fmt::count(*v)),
        Term::Below(v) => format!("Amount < {}", fmt::count(*v)),
        Term::Between(Some(a), Some(b)) if a == b => format!("Amount = {}", fmt::count(*a)),
        Term::Between(Some(a), Some(b)) => format!("Amount {} – {}", fmt::count(*a), fmt::count(*b)),
        Term::Between(Some(a), None) => format!("Amount ≥ {}", fmt::count(*a)),
        Term::Between(None, Some(b)) => format!("Amount ≤ {}", fmt::count(*b)),
        _ => return None,
    })
}

/// What a chip says for term `t`, and whether it excludes.
pub fn chip_label(s: &Store, t: &Term) -> Option<(String, bool)> {
    Some(match t {
        Term::Text(_) => return None,
        Term::Clause(c) if c.values.is_empty() => return None,
        Term::Clause(c) => {
            let names: Vec<String> = c.values.iter().map(|v| filter::display(&s.ledger, &s.trips, c.dim, v)).collect();
            let shown = if names.len() > 2 { format!("{}, {} +{}", names[0], names[1], names.len() - 2) } else { names.join(", ") };
            let dim = if c.negate { c.dim.label().to_lowercase() } else { c.dim.label().to_owned() };
            (format!("{}{dim}: {shown}", if c.negate { "Not " } else { "" }), c.negate)
        }
        Term::Date(r) => (format!("Date: {}", filter::date_label(r, crate::store::today())), false),
        Term::Direction(true) => ("Money in".into(), false),
        Term::Direction(false) => ("Money out".into(), false),
        t => (amount_label(t)?, false),
    })
}

/// The bar for query `q`, with the buttons `adds`.
pub fn bar(s: &Rc<Store>, q: &str, adds: &[Add], on_query: OnQuery) -> View {
    let f = Filter::parse(q);
    let mut chips: Vec<AnyElement> = Vec::new();
    for (i, term) in f.terms.iter().enumerate() {
        let Some((label, exclude)) = chip_label(s, term) else { continue };
        let remove = {
            let (f, on_query) = (f.clone(), on_query.clone());
            move || {
                let mut g = f.clone();
                g.remove(i);
                on_query(g.query());
            }
        };
        let flips = matches!(term, Term::Clause(c) if c.dim != Dim::Merchant && c.dim != Dim::Trip);
        let flip = {
            let (f, on_query) = (f.clone(), on_query.clone());
            move || {
                let mut g = f.clone();
                if let Some(Term::Clause(c)) = g.terms.get_mut(i) {
                    c.negate = !c.negate;
                }
                on_query(g.query());
            }
        };
        chips.push(chip(label, exclude, flips.then_some(flip), remove).into_element());
    }
    let any = !chips.is_empty();
    let mut bar = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(crate::icon::icon("list-filter", 15.0).text_color(if any { theme().primary } else { theme().muted_foreground }))
        .children(chips);
    if any {
        let text_only = Filter::parse(&f.text()).query();
        let oq = on_query.clone();
        bar = bar
            .child(ghost_button("Clear all", None).on_press(move |_: &PressEvent| oq(text_only.clone())))
            .child(view().w(px(1.0)).h(px(16.0)).bg(theme().border));
    }
    for &a in adds {
        bar = bar.child(add_button(s, a, &f, on_query.clone()));
    }
    bar.child(saved_button(&f, on_query))
}

fn chip(label: String, exclude: bool, flip: Option<impl Fn() + 'static>, remove: impl Fn() + 'static) -> View {
    let (fg, bg, border) = if exclude {
        (ui::money_out(), ui::money_out().opacity(0.1), ui::money_out().opacity(0.35))
    } else {
        (theme().foreground, theme().primary.opacity(0.12), theme().primary.opacity(0.4))
    };
    let tip = if exclude { "Press to keep only these instead" } else { "Press to exclude these instead" };
    let mut label = view()
        .flex_row()
        .items_center()
        .h_full()
        .child(text(label).text_size(px(ts::CAPTION)).text_color(fg).tabular_nums().number_of_lines(1u32).max_w(px(300.0)));
    if let Some(flip) = flip {
        label = label
            .cursor(Cursor::Pointer)
            .on_press(move |_: &PressEvent| flip())
            .tooltip(nsh_base::tooltip().px(px(8.0)).py(px(5.0)).rounded(crate::ui::r(6.0)).bg(theme().popover).border_1()
                .border_color(theme().border).child(text(tip).text_size(px(ts::CAPTION))));
    }
    view()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .h(px(24.0))
        .pl(px(8.0))
        .pr(px(2.0))
        .gap(px(2.0))
        .rounded(crate::ui::r(6.0))
        .border_1()
        .border_color(border)
        .bg(bg)
        .child(label)
        .child(
            view()
                .w(px(20.0))
                .h(px(20.0))
                .rounded(crate::ui::r(4.0))
                .items_center()
                .justify_center()
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(theme().foreground.opacity(0.08)))
                .on_press(move |_: &PressEvent| remove())
                .child(crate::icon::icon("x", 12.0).text_color(fg)),
        )
}

pub fn ghost_button(label: &str, icon: Option<&str>) -> View {
    let mut b = view()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .gap(px(5.0))
        .h(px(24.0))
        .px(px(7.0))
        .rounded(crate::ui::r(6.0))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(theme().accent));
    if let Some(i) = icon {
        b = b.child(crate::icon::icon(i, 13.0).text_color(theme().muted_foreground));
    }
    b.child(text(label.to_owned()).text_size(px(ts::CAPTION)).text_color(theme().muted_foreground))
}

pub const POPUP: &str = "rounded-(--radius) border border-border bg-popover p-1 shadow-lg";

pub fn check_item(label: &str, checked: bool, press: impl Fn() + 'static) -> impl IntoElement {
    menu_item()
        .checked(Some(checked))
        .on_select(move || press())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(30.0))
                .min_w(px(180.0))
                .pl(px(6.0))
                .pr(px(12.0))
                .rounded(crate::ui::r(6.0))
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(theme().accent))
                .child(view().w(px(16.0)).items_center().child(if checked {
                    text("✓").text_size(px(ts::BODY)).text_color(theme().primary)
                } else {
                    text("")
                }))
                .child(text(label.to_owned()).text_size(px(ts::BODY)).number_of_lines(1u32)),
        )
}

fn add_button(s: &Rc<Store>, a: Add, f: &Filter, on_query: OnQuery) -> AnyElement {
    let edit = {
        let (f, on_query) = (f.clone(), on_query.clone());
        move |change: &dyn Fn(&mut Filter)| {
            let mut g = f.clone();
            change(&mut g);
            on_query(g.query());
        }
    };
    match a {
        Add::Only(dim) => picker(s, dim, false, f, on_query).into_element(),
        Add::Not(dim) => picker(s, dim, true, f, on_query).into_element(),
        Add::Date => {
            let cur = f.date().cloned();
            let mut m = menu().popup_class(POPUP).trigger(ghost_button("Date", Some("calendar")));
            for (name, r) in filter::date_presets(crate::store::today()) {
                let checked = cur.as_ref() == Some(&r);
                let edit = edit.clone();
                m = m.child(check_item(name, checked, move || edit(&|g| g.set_date((!checked).then(|| r.clone())))));
            }
            if cur.is_some() {
                let edit = edit.clone();
                m = m.child(menu_line()).child(check_item("Any time", false, move || edit(&|g| g.set_date(None::<DateRange>))));
            }
            m.into_element()
        }
        Add::Amount => {
            let cur: Vec<Term> = f.terms.iter().filter(|t| matches!(t, Term::Above(_) | Term::Below(_) | Term::Between(..))).cloned().collect();
            let presets: [(&str, Term); 6] = [
                ("Over 100", Term::Above(100.)), ("Over 500", Term::Above(500.)), ("Over 1,000", Term::Above(1000.)),
                ("Over 5,000", Term::Above(5000.)), ("Under 50", Term::Below(50.)), ("100 to 500", Term::Between(Some(100.), Some(500.))),
            ];
            let mut m = menu().popup_class(POPUP).trigger(ghost_button("Amount", Some("asterisk")))
                .child(view().px(px(8.0)).py(px(4.0)).child(ui::caption(format!("{}, either direction", fmt::sym()))));
            for (name, term) in presets {
                let checked = cur.len() == 1 && cur[0] == term;
                let edit = edit.clone();
                m = m.child(check_item(name, checked, move || edit(&|g| g.set_amount((!checked).then(|| term.clone())))));
            }
            if !cur.is_empty() {
                let edit = edit.clone();
                m = m.child(menu_line()).child(check_item("Any amount", false, move || edit(&|g| g.set_amount(None))));
            }
            m.into_element()
        }
        Add::Direction => {
            let cur = f.direction();
            let mut m = menu().popup_class(POPUP).trigger(ghost_button("In / out", Some("chevrons-up-down")));
            for (name, d) in [("Money in", Some(true)), ("Money out", Some(false)), ("Both", None)] {
                let edit = edit.clone();
                m = m.child(check_item(name, cur == d, move || edit(&|g| g.set_direction(d))));
            }
            m.into_element()
        }
    }
}

/// A searchable list of `dim`'s values with their row counts (accounts also
/// offer whole kinds and sources); a press toggles one and the list stays
/// open for more. The counts are made when it opens.
fn picker(s: &Rc<Store>, dim: Dim, negate: bool, f: &Filter, on_query: OnQuery) -> impl IntoElement {
    let label = match (dim, negate) {
        (Dim::Account, false) => "Account".to_owned(),
        (d, false) => d.label().to_owned(),
        (d, true) => format!("Exclude {}", d.label().to_lowercase()),
    };
    let dims = if dim == Dim::Account { vec![Dim::Account, Dim::Source] } else { vec![dim] };
    let opened = signal(false);
    let needle = signal(String::new());
    let s = s.clone();
    let f = f.clone();
    let content = dynamic(move || {
        if !opened.get() {
            return vec![];
        }
        let n = needle.get().to_lowercase();
        let groups: Vec<(Dim, Vec<filter::Choice>)> = dims
            .iter()
            .map(|&d| (d, filter::choices(&s.ledger, &f, &s.trips, d)))
            .filter(|(_, c)| !c.is_empty())
            .collect();
        let several = groups.len() > 1;
        let mut out: Vec<AnyElement> = Vec::new();
        for (d, choices) in groups {
            let on = f.values(d, negate);
            let other = f.values(d, !negate);
            let heading = match (d, several) {
                (Dim::Source, _) => "Kinds and sources".to_owned(),
                (Dim::Account, true) => "Accounts".to_owned(),
                _ => format!("{} · rows", d.label()),
            };
            out.push(ui::eyebrow(heading).px(px(8.0)).pt(px(8.0)).pb(px(4.0)).into_element());
            for c in choices.into_iter().filter(|c| n.is_empty() || c.label.to_lowercase().contains(&n)) {
                let checked = on.contains(&c.value);
                let note = match (other.contains(&c.value), negate) {
                    (false, _) => "",
                    (true, false) => " · excluded",
                    (true, true) => " · kept only",
                };
                let (f, on_query) = (f.clone(), on_query.clone());
                out.push(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .h(px(28.0))
                        .px(px(8.0))
                        .rounded(crate::ui::r(6.0))
                        .cursor(Cursor::Pointer)
                        .hover(|s| s.bg(theme().accent))
                        .on_press(move |_: &PressEvent| {
                            let mut g = f.clone();
                            g.toggle(d, negate, &c.value);
                            on_query(g.query());
                        })
                        .child(view().w(px(14.0)).child(if checked {
                            text("✓").text_size(px(ts::BODY)).text_color(theme().primary)
                        } else {
                            text("")
                        }))
                        .child(text(format!("{}{note}", c.label)).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
                        .child(ui::caption(fmt::count(c.count as f64)).tabular_nums())
                        .into_element(),
                );
            }
        }
        if out.is_empty() {
            out.push(ui::caption("Nothing matches").px(px(8.0)).py(px(6.0)).into_element());
        }
        out
    });
    popover()
        .placement(nsh_core::overlay::Placement::Bottom)
        .align(nsh_core::overlay::Align::Start)
        .popup_class(POPUP)
        .on_open(move || opened.set(true))
        .on_close(move || {
            opened.set(false);
            needle.set(String::new());
        })
        .trigger(ghost_button(&label, Some(if negate { "minus" } else { "plus" })))
        .child(
            view()
                .w(px(340.0))
                .child(
                    input()
                        .h(px(32.0))
                        .px(px(8.0))
                        .mb(px(4.0))
                        .rounded(crate::ui::r(6.0))
                        .border_1()
                        .border_color(theme().input)
                        .text_size(px(ts::BODY))
                        .placeholder(format!("Search {}…", dim.label().to_lowercase()))
                        .auto_focus(true)
                        .value(move || needle.get())
                        .on_change(move |v: &str| needle.set(v.to_owned())),
                )
                .child(scroll().max_h(px(380.0)).child(view().child(content))),
        )
}


/// A menu's plain row: an icon and what a press does.
pub fn menu_row(label: &str, icon: &str, press: impl Fn() + 'static) -> impl IntoElement {
    menu_item().on_select(move || press()).child(
        view()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .h(px(30.0))
            .min_w(px(220.0))
            .pl(px(6.0))
            .pr(px(12.0))
            .rounded(crate::ui::r(6.0))
            .cursor(Cursor::Pointer)
            .hover(|s| s.bg(theme().accent))
            .child(view().w(px(16.0)).items_center().child(crate::icon::icon(icon, 13.0).text_color(theme().muted_foreground)))
            .child(text(label.to_owned()).text_size(px(ts::BODY)).number_of_lines(1u32)),
    )
}

/// A line of text in a menu, not a choice.
pub fn menu_note(s: impl Into<SharedString>) -> View {
    view().px(px(8.0)).py(px(4.0)).max_w(px(300.0)).child(crate::ui::caption_wrap(s))
}

pub fn menu_line() -> View {
    view().h(px(1.0)).my(px(4.0)).bg(theme().border)
}

/// "Saved": the saved filters (a press applies one, × deletes it), and when
/// the bar has filters a name to save them under.
fn saved_button(f: &Filter, on_query: OnQuery) -> AnyElement {
    use crate::saved::SavedFilters;
    let query = f.query();
    let has = f.has_filters();
    let opened = signal(false);
    let name = signal(String::new());
    // (sent to the server, what was done or what is wrong)
    let note: Signal<Option<(bool, String)>> = signal(None);
    // bumps when the list changes (the file is read again)
    let rev = signal(0u32);
    let save = {
        let query = query.clone();
        move || {
            let n = name.get_untracked().trim().to_owned();
            if n.is_empty() {
                note.set(Some((false, "Give it a name first.".into())));
                return;
            }
            let mut list = SavedFilters::load();
            list.put(&n, &query);
            match list.save() {
                Ok(sent) => {
                    note.set(Some((sent, if sent { format!("\u{201c}{n}\u{201d}.") } else { format!("Saved as \u{201c}{n}\u{201d}.") })));
                    name.set(String::new());
                    rev.update(|r| *r += 1);
                }
                Err(e) => note.set(Some((false, format!("Could not save: {e}")))),
            }
        }
    };
    let list = {
        let query = query.clone();
        dynamic(move || {
            if !opened.get() {
                return vec![];
            }
            let _ = rev.get();
            let saved = SavedFilters::load();
            let mut out: Vec<AnyElement> = Vec::new();
            let sent = match note.get() {
                Some((true, t)) => Some(t),
                Some((false, t)) => {
                    out.push(ui::caption_wrap(t).px(px(8.0)).pb(px(4.0)).into_element());
                    None
                }
                None => None,
            };
            out.push(view().px(px(8.0)).child(crate::saving::line(crate::saved::FILTERS_KEY, sent, None)).into_element());
            out.push(ui::eyebrow("Saved").px(px(8.0)).pt(px(8.0)).pb(px(4.0)).into_element());
            if saved.filters.is_empty() {
                out.push(ui::caption_wrap("Nothing saved yet. Set some filters, then save them here.").px(px(8.0)).pb(px(6.0)).into_element());
            }
            for s in saved.filters {
                let (on_query, apply, gone) = (on_query.clone(), s.query.clone(), s.name.clone());
                let current = s.query == query;
                out.push(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .px(px(8.0))
                        .py(px(5.0))
                        .rounded(crate::ui::r(6.0))
                        .cursor(Cursor::Pointer)
                        .hover(|s| s.bg(theme().accent))
                        .on_press(move |_: &PressEvent| on_query(apply.clone()))
                        .child(crate::icon::icon("bookmark", 13.0).text_color(if current { theme().primary } else { theme().muted_foreground }))
                        .child(
                            view()
                                .flex_1()
                                .min_w(px(0.0))
                                .child(text(s.name).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).number_of_lines(1u32))
                                .child(ui::caption(s.query).tabular_nums()),
                        )
                        .child(
                            view()
                                .w(px(22.0))
                                .h(px(22.0))
                                .rounded(crate::ui::r(5.0))
                                .items_center()
                                .justify_center()
                                .hover(|s| s.bg(theme().foreground.opacity(0.08)))
                                .on_press(move |_: &PressEvent| {
                                    let mut l = SavedFilters::load();
                                    l.remove(&gone);
                                    match l.save() {
                                        Ok(sent) => note.set(sent.then(|| (true, format!("Deleted \u{201c}{gone}\u{201d}.")))),
                                        Err(e) => note.set(Some((false, format!("Could not delete: {e}")))),
                                    }
                                    rev.update(|r| *r += 1);
                                })
                                .child(crate::icon::icon("trash", 13.0).text_color(theme().muted_foreground)),
                        )
                        .into_element(),
                );
            }
            out.push(ui::caption_wrap(format!("Stored in {}", crate::saved::path().display())).px(px(8.0)).pt(px(6.0)).into_element());
            out
        })
    };
    let save_form = has.then(|| {
        let save2 = save.clone();
        view()
            .gap(px(6.0))
            .px(px(8.0))
            .pb(px(4.0))
            .child(ui::eyebrow("Save the current filter").pt(px(8.0)))
            .child(ui::caption_wrap(query.clone()).tabular_nums())
            .child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(
                        input()
                            .flex_1()
                            .h(px(32.0))
                            .px(px(8.0))
                            .rounded(crate::ui::r(6.0))
                            .border_1()
                            .border_color(theme().input)
                            .text_size(px(ts::BODY))
                            .placeholder("A name, e.g. HK dining")
                            .value(move || name.get())
                            .on_change(move |v: &str| name.set(v.to_owned()))
                            .on_submit(move |_: &str| save2()),
                    )
                    .child(ui::button("Save", None, ui::Btn::Primary, save)),
            )
    });
    popover()
        .placement(nsh_core::overlay::Placement::Bottom)
        .align(nsh_core::overlay::Align::Start)
        .popup_class(POPUP)
        .on_open(move || opened.set(true))
        .on_close(move || {
            opened.set(false);
            note.set(None);
        })
        .trigger(ghost_button("Saved", Some("bookmark")))
        .child(view().w(px(340.0)).children(save_form).child(scroll().max_h(px(320.0)).child(view().child(list))))
        .into_element()
}
