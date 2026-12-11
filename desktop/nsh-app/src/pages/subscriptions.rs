//! Subscriptions, as desktop/app/src/pages/subscriptions.rs: an audit of
//! every recurring charge `finance_core::recurring` finds (subscriptions,
//! bills, the loan, the gym). What each costs a year, when it lands next,
//! where it's paid from, and what deserves a look: a price rise, something
//! easy to forget, a duplicate, an ending. A charge opens its latest row's
//! detail sheet.

use std::collections::HashMap;
use std::rc::Rc;

use finance_core::recurring::{self, Cadence, Flag, Flow, Series};
use nsh_base::{menu, theme};
use nsh_core::prelude::*;

use super::transactions::{self, Txn};
use crate::filterbar;
use crate::store::Store;
use crate::ui::{self, Tile, sp, ts};
use crate::zoom::px;
use crate::{fmt, logo};

/// How the active list is ordered.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Sort {
    /// most expensive first
    #[default]
    Yearly,
    /// the next one due first
    Next,
    Name,
}

/// Which charges the page shows.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Status {
    #[default]
    All,
    Active,
    /// active and flagged (price up, maybe forgotten, duplicate)
    Flagged,
    Ended,
}

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Subs {
    sort: Signal<Sort>,
    status: Signal<Status>,
    /// one account (`Series::account_key`), or all
    account: Signal<Option<String>>,
}

impl Subs {
    pub fn new() -> Self {
        Subs { sort: signal(Sort::default()), status: signal(Status::default()), account: signal(None) }
    }
}

impl Default for Subs {
    fn default() -> Self {
        Self::new()
    }
}

pub const EXPLAIN: &str = "Found, not tagged: the same merchant charging on a steady rhythm (weekly, monthly, quarterly, yearly) at a steady amount. Subscriptions, utilities, telecom, the gym, rent and loans need less evidence; dining and groceries need a near-perfect pattern, so the coffee shop never shows up. Amounts are your share of shared bills, in your currency at the latest payment's rate. Something not charged for two months (1.5 periods for longer cadences) is ended.";

/// "€12.99/mo", "£80.33/yr", "≈ €23.50 a top-up"
fn per_payment(s: &Series) -> String {
    let unit = match s.cadence {
        Cadence::Weekly => "/wk",
        Cadence::Monthly => "/mo",
        Cadence::Quarterly => "/qtr",
        Cadence::Yearly => "/yr",
        Cadence::Irregular => " a top-up",
    };
    format!("{}{} {}{unit}", if s.varies { "≈ " } else { "" }, fmt::symbol_of(&s.currency), fmt::dec2(s.typical))
}

/// "2026-08-25" -> "25 Aug"
fn short_day(d: &str) -> String {
    recurring::day(d).map(|d| d.format("%-d %b").to_string()).unwrap_or_default()
}

/// "2026-08-25" -> "25 Aug 2026"
fn long_day(d: &str) -> String {
    recurring::day(d).map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_default()
}

pub fn render(s: &Rc<Store>, subs: Subs, txn: Txn) -> Vec<AnyElement> {
    let st = s.clone();
    let newest = s.ledger.entries.first().map(|e| e.date.clone()).unwrap_or_default();
    let flags = Rc::new(recurring::flags(&s.series, &newest));
    let body = dynamic(move || {
        let (sort, status, account) = (subs.sort.get(), subs.status.get(), subs.account.get());
        page(&st, &flags, &newest, sort, status, account, subs, txn)
    });
    vec![view().gap(px(sp::SECTION)).child(body).into_element(), transactions::detail(s, txn).into_element()]
}

#[allow(clippy::too_many_arguments)]
fn page(s: &Rc<Store>, flags: &[Vec<Flag>], newest: &str, sort: Sort, status: Status, account: Option<String>, subs: Subs, txn: Txn) -> Vec<AnyElement> {
    let all = &s.series;
    // charges only: pay and the card bill belong to the cash-flow calendar
    let every: Vec<(usize, &Series)> = all.iter().enumerate().filter(|(_, x)| x.flow == Flow::Charge).collect();
    if every.is_empty() {
        return vec![ui::card().p(px(28.0)).items_center().gap(px(8.0))
            .child(ui::title("No recurring charges found yet"))
            .child(ui::caption_wrap("They appear once the same merchant has charged a few times on a steady rhythm."))
            .into_element()];
    }
    // the accounts charges come from, most charges first
    let mut accounts: Vec<(String, String, usize)> = Vec::new();
    for (_, x) in &every {
        match accounts.iter_mut().find(|a| a.0 == x.account_key()) {
            Some(a) => a.2 += 1,
            None => accounts.push((x.account_key(), x.account_label(), 1)),
        }
    }
    accounts.sort_by(|a, b| b.2.cmp(&a.2).then(a.1.cmp(&b.1)));
    let charges: Vec<(usize, &Series)> = every.into_iter().filter(|(_, x)| account.as_ref().is_none_or(|k| *k == x.account_key())).collect();
    let today = crate::store::today();
    let mut active: Vec<(usize, &Series)> = charges.iter().filter(|(_, x)| x.active).copied().collect();
    let ended: Vec<(usize, &Series)> = charges.iter().filter(|(_, x)| !x.active).copied().collect();
    let flagged_only = status == Status::Flagged;
    let (show_active, show_ended) = match status {
        Status::All => (true, true),
        Status::Active | Status::Flagged => (true, false),
        Status::Ended => (false, true),
    };
    match sort {
        Sort::Yearly => active.sort_by(|a, b| b.1.yearly_hkd.total_cmp(&a.1.yearly_hkd)),
        Sort::Name => active.sort_by_key(|(_, x)| x.name.to_lowercase()),
        Sort::Next => active.sort_by_key(|(_, x)| x.next_from(today)),
    }
    let worth = |i: usize| flags[i].iter().any(|f| !matches!(f, Flag::Ended));
    let listed: Vec<(usize, &Series)> = active.iter().filter(|(i, _)| !flagged_only || worth(*i)).copied().collect();

    let mut out: Vec<AnyElement> = vec![view_bar(subs, status, &account, &accounts).into_element()];

    // ---- tiles ----
    let yearly: f64 = active.iter().map(|(_, x)| x.yearly_hkd).sum();
    let yearly_cash: f64 = active.iter().map(|(_, x)| x.yearly_cash_hkd).sum();
    let flagged = active.iter().filter(|(i, _)| worth(*i)).count();
    let biggest = active.iter().max_by(|a, b| a.1.yearly_hkd.total_cmp(&b.1.yearly_hkd));
    let price_ups = active.iter().filter(|(i, _)| flags[*i].contains(&Flag::PriceUp)).count();
    let mut worth_tile = Tile::new("Worth a look", flagged.to_string()).sub(if price_ups > 0 {
        format!("{price_ups} price rise{} this year", if price_ups == 1 { "" } else { "s" })
    } else {
        "price rises, easy to forget, duplicates".into()
    });
    if flagged > 0 {
        worth_tile = worth_tile.tone(ui::tok("warning"));
    }
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::explained("Per month", "Every active recurring charge as a monthly figure: weekly ×52/12, quarterly ÷3, yearly ÷12. Your share of shared bills.", fmt::money(yearly / 12.))
            .sub(format!("{} active charges", active.len())).tone(ui::money_out()).min_w(200.).render())
        .child(Tile::new("Per year", fmt::money(yearly))
            .sub(if (yearly_cash - yearly).abs() > 1. { format!("{} in cash, shared bills in full", fmt::compact(yearly_cash)) } else { "your share, at today's pace".into() })
            .min_w(200.).render())
        .child(worth_tile.min_w(200.).render())
        .child(Tile::new("Biggest", biggest.map(|(_, x)| fmt::money(x.yearly_hkd)).unwrap_or_default())
            .sub(biggest.map(|(_, x)| format!("{} a year", x.name)).unwrap_or_default()).min_w(200.).render())
        .into_element());

    // ---- cost per month, 12 months (the running month faded) ----
    let months: Vec<String> = (0..12).rev().map(|k| recurring::add_months(today, -k, 1).format("%Y-%m").to_string()).collect();
    let shown: Vec<Series> = charges.iter().map(|(_, x)| (*x).clone()).collect();
    let totals = recurring::monthly_totals(&s.ledger, &shown, &months);
    let last = totals.len().saturating_sub(1);
    let done: Vec<f64> = totals.iter().enumerate().map(|(i, v)| if i == last { 0. } else { *v }).collect();
    let now: Vec<f64> = totals.iter().enumerate().map(|(i, v)| if i == last { *v } else { 0. }).collect();
    let labels: Vec<String> = months.iter().map(|m| fmt::month_label(m).split_whitespace().next().unwrap_or("").to_string()).collect();
    let names: Vec<String> = months.iter().map(|m| fmt::month_label(m)).collect();
    let c = ui::tok("chart-2");
    let chart = crate::charts::stacked_bars(labels, vec![("done", done, c), ("now", now, c.opacity(0.4))], 220., "Recurring charges per month", move |i| {
        let i = i.unwrap_or(last);
        format!("{} · {}{}", names.get(i).cloned().unwrap_or_default(), fmt::money(totals.get(i).copied().unwrap_or(0.)), if i == last { " so far" } else { "" })
    });
    out.push(view().gap(px(8.0))
        .child(ui::section_info("Recurring charges per month", "12 months · your share · this month so far is faded", EXPLAIN))
        .child(ui::card().child(chart))
        .into_element());

    // ---- worth a look, and by category ----
    let mut notes: Vec<(usize, AdaptiveColor, String, String)> = Vec::new();
    for (i, x) in &active {
        for f in &flags[*i] {
            match f {
                Flag::PriceUp => {
                    if let Some(c) = &x.change {
                        let sym = fmt::symbol_of(&x.currency);
                        notes.push((*i, ui::money_out(), format!("{} went up {:+.0}%", x.name, c.pct()),
                            format!("{sym} {} → {sym} {} from {} · +{}/yr", fmt::dec2(c.from), fmt::dec2(c.to), long_day(&c.date),
                                fmt::money((c.to_hkd - c.from_hkd) * 365.25 / x.period_days))));
                    }
                }
                Flag::MaybeForgotten(why) => notes.push((*i, ui::tok("warning"), format!("{}: still charging", x.name),
                    format!("{why} · {}/yr · last {}", fmt::money(x.yearly_hkd), short_day(&x.last)))),
                Flag::Duplicate(g) => notes.push((*i, ui::tok("chart-3"), format!("{}: another {g} service", x.name),
                    "two active charges doing the same job".into())),
                Flag::Ended => {}
            }
        }
    }
    for (i, x) in ended.iter().filter(|(_, x)| recurring::day(&x.last).zip(recurring::day(newest)).is_some_and(|(l, n)| (n - l).num_days() <= 365)) {
        notes.push((*i, theme().muted_foreground, format!("{} stopped", x.name), format!("last charged {} · was {}/yr", long_day(&x.last), fmt::money(x.yearly_hkd))));
    }
    let look = if notes.is_empty() {
        ui::card().child(ui::caption_wrap("Nothing stands out: no price rises, nothing easy to forget, no duplicates."))
    } else {
        ui::card().p(px(6.0)).gap(px(0.0)).children(notes.into_iter().map(|(i, c, title, detail)| {
            let row = all[i].rows.first().copied();
            view().flex_row().items_start().gap(px(12.0)).px(px(10.0)).py(px(7.0)).rounded(ui::r(6.0))
                .cursor(Cursor::Pointer).hover(|d| d.bg(theme().accent))
                .on_press(move |_: &PressEvent| if let Some(r) = row { txn.open(r) })
                .child(view().mt(px(5.0)).child(ui::dot(c, 7.0)))
                .child(view().flex_1().min_w(px(0.0))
                    .child(text(title).text_size(px(ts::BODY)).number_of_lines(1u32))
                    .child(ui::caption(detail)))
        }))
    };
    let mut cats: HashMap<&str, f64> = HashMap::new();
    for (_, x) in &active {
        *cats.entry(x.category.as_str()).or_default() += x.yearly_hkd;
    }
    let mut cats: Vec<(&str, f64)> = cats.into_iter().collect();
    cats.sort_by(|a, b| b.1.total_cmp(&a.1));
    let max = cats.first().map(|c| c.1).unwrap_or(0.);
    let by_cat = ui::card().children(cats.iter().map(|(c, v)| {
        ui::bar_row(c, if max > 0. { v / max } else { 0. }, format!("{}/yr · {}/mo", fmt::compact(*v), fmt::compact(v / 12.)), ui::tok("chart-2"))
    }));
    out.push(view().flex_row().flex_wrap().items_start().gap(px(sp::L))
        .child(view().flex_1().min_w(px(320.0)).gap(px(8.0))
            .child(ui::section_info("Worth a look", "press for the latest charge", "Price rises over the last year, charges that are easy to forget, two services doing the same job, and what stopped in the last year."))
            .child(look))
        .child(view().flex_1().min_w(px(320.0)).gap(px(8.0))
            .child(ui::section_info("By category", "active charges, per year", "What the active charges cost a year, by category."))
            .child(by_cat))
        .into_element());

    // ---- the lists ----
    if show_active {
        let total = listed.iter().map(|(_, x)| x.yearly_hkd).sum::<f64>() / 12.;
        out.push(view().gap(px(8.0))
            .child(view().flex_row().flex_wrap().justify_between().items_center().gap(px(8.0))
                .child(ui::section_info(if flagged_only { "Worth a look" } else { "Active" }, &format!("{} · ≈ {}/mo", listed.len(), fmt::money(total)),
                    "Each active charge: its yearly cost, what one payment is, where it is paid from and when it is next due."))
                .child(ui::segmented(&[("Yearly cost", Sort::Yearly), ("Next due", Sort::Next), ("Name", Sort::Name)], sort, move |v| subs.sort.set(v))))
            .child(if listed.is_empty() {
                ui::card().child(ui::caption("Nothing here with these filters."))
            } else {
                ui::card().p(px(6.0)).gap(px(0.0)).children(listed.iter().map(|(i, x)| row(x, &flags[*i], today, txn)))
            })
            .into_element());
    }
    // Only "All" hides an empty Ended list; asking for Ended gets an answer.
    if show_ended && (!ended.is_empty() || !show_active) {
        out.push(view().gap(px(8.0))
            .child(ui::section_info("Ended", "not charged for two months or more", "Not charged for two months or more (1.5 periods for longer cadences)."))
            .child(if ended.is_empty() {
                ui::card().child(ui::caption("Nothing has ended: every charge found is still running."))
            } else {
                ui::card().p(px(6.0)).gap(px(0.0)).children(ended.iter().map(|(_, x)| row(x, &[], today, txn).opacity(0.7)))
            })
            .into_element());
    }
    out
}

/// The account menu, the status switch, and Clear.
fn view_bar(subs: Subs, status: Status, account: &Option<String>, accounts: &[(String, String, usize)]) -> View {
    let current = account.as_ref().and_then(|k| accounts.iter().find(|a| &a.0 == k)).map(|a| a.1.clone());
    let mut m = menu().popup_class(filterbar::POPUP)
        .trigger(view().flex_row().items_center().gap(px(6.0)).h(px(30.0)).px(px(10.0)).rounded(ui::r(7.0)).border_1().border_color(theme().border)
            .cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent))
            .child(crate::icon::icon("list-filter", 14.0).text_color(theme().muted_foreground))
            .child(text(current.unwrap_or_else(|| "All accounts".into())).text_size(px(ts::BODY))))
        .child(filterbar::check_item("All accounts", account.is_none(), move || subs.account.set(None)));
    for (key, label, n) in accounts {
        let k = key.clone();
        m = m.child(filterbar::check_item(&format!("{label} · {n}"), account.as_ref() == Some(key), move || subs.account.set(Some(k.clone()))));
    }
    let filtered = account.is_some() || status != Status::All;
    view().flex_row().flex_wrap().items_center().gap(px(12.0))
        .child(m)
        .child(ui::segmented(&[("All", Status::All), ("Active", Status::Active), ("Worth a look", Status::Flagged), ("Ended", Status::Ended)], status,
            move |v| subs.status.set(v)))
        .when(filtered, |d| d.child(filterbar::ghost_button("Clear", None).on_press(move |_: &PressEvent| {
            subs.account.set(None);
            subs.status.set(Status::All);
        })))
}

/// One charge: logo, name and flags over category · cadence · account ·
/// dates; the yearly cost over the per-payment amount.
fn row(x: &Series, flags: &[Flag], today: chrono::NaiveDate, txn: Txn) -> View {
    let mut chips: Vec<View> = flags.iter().filter_map(|f| match f {
        Flag::PriceUp => x.change.as_ref().map(|c| ui::chip(format!("price up {:+.0}%", c.pct()), ui::money_out())),
        Flag::MaybeForgotten(_) => Some(ui::chip("maybe forgotten", ui::tok("warning"))),
        Flag::Duplicate(g) => Some(ui::chip(format!("duplicate · {g}"), ui::tok("chart-3"))),
        Flag::Ended => None,
    }).collect();
    if x.category.to_lowercase().contains("reimburs") {
        chips.push(ui::tag("reimbursed"));
    }
    if !x.active {
        chips.push(ui::tag("ended"));
    }
    let next = if x.active { x.next_from(today).map(|d| format!(" · next {}", d.format("%-d %b"))).unwrap_or_default() } else { String::new() };
    let meta = format!("{} · {} · {} · last {}{next}", x.category, x.cadence.label(), x.account_label(), short_day(&x.last));
    let first = x.rows.first().copied();
    view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(10.0))
        .py(px(8.0))
        .rounded(ui::r(6.0))
        .cursor(Cursor::Pointer)
        .hover(|d| d.bg(theme().accent))
        .on_press(move |_: &PressEvent| if let Some(r) = first { txn.open(r) })
        .child(logo::tile(logo::for_text(&x.name), 30.0))
        .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
            .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                .child(text(x.name.clone()).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).number_of_lines(1u32))
                .children(chips))
            .child(ui::caption(meta)))
        .child(view().flex_shrink_0().items_end().gap(px(2.0))
            .child(text(format!("{}/yr", fmt::money(x.yearly_hkd))).text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD).tabular_nums())
            .child(ui::caption(if x.share < 0.999 { format!("{} · your {:.0}%", per_payment(x), x.share * 100.) } else { per_payment(x) })))
}
