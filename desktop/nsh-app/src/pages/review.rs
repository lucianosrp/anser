//! Year in review: one calendar year told from the ledger
//! (anser_core::review). Opens on the last complete year; the running
//! year reads "to date".
//!
//! Changed from the GPUI page: the year's months are one in/out chart with
//! a readout (it was drawn twice, as two tooltipped bar strips), the
//! biggest purchases are one-offs (not the rent six times) and open the
//! detail sheet here, and the Travel card opens that year's trips.

use std::cell::RefCell;
use std::rc::Rc;

use anser_core::drill;
use anser_core::review::{self, Review};
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::charts;
use crate::pages::transactions::{self, Txn};
use crate::store::Store;
use crate::ui::{self, sp, ts};
use crate::zoom::px;
use crate::{category, fmt, logo};

/// The year picked (None: the default, the last complete year).
#[derive(Clone, Copy)]
pub struct Rev {
    pub year: Signal<Option<i32>>,
}

impl Rev {
    pub fn new() -> Self {
        // dev and screenshot aid
        Rev { year: signal(std::env::var("ANSER_DESKTOP_YEAR").ok().and_then(|y| y.parse().ok())) }
    }
}

impl Default for Rev {
    fn default() -> Self {
        Self::new()
    }
}

thread_local! {
    /// The last review built, keyed by the copy it came from and its year:
    /// built once, not on every draw.
    static CACHE: RefCell<Option<(usize, i32, Rc<Review>)>> = const { RefCell::new(None) };
}

fn build(s: &Store, year: i32) -> Rc<Review> {
    let key = s as *const Store as usize;
    CACHE.with(|c| {
        if let Some((k, y, r)) = &*c.borrow() {
            if *k == key && *y == year {
                return r.clone();
            }
        }
        let r = Rc::new(review::build(&s.bundle, &s.ledger, &s.trip_list, year, crate::store::today()));
        *c.borrow_mut() = Some((key, year, r.clone()));
        r
    })
}

/// The year shown: the one picked if there is data for it, else the default.
fn current(s: &Store, picked: Option<i32>) -> Option<i32> {
    picked.filter(|y| review::years(&s.bundle).contains(y)).or_else(|| review::default_year(&s.bundle, crate::store::today()))
}

const ONE_OFFS: &str = "The year's biggest spending rows, one per merchant. Merchants paid three times or more in the year (rent, bills, the usual shop) are left out: they're recurring, and Where it went already counts them.";

/// The year's biggest spending rows (ledger indices), one per merchant,
/// leaving out merchants paid 3 times or more: the GPUI page listed the
/// year's rent six times over.
fn one_offs(s: &Store, year: i32) -> Vec<usize> {
    let y = year.to_string();
    let rows: Vec<(f64, usize, String)> = s.ledger.entries.iter().enumerate()
        .filter(|(_, e)| e.date.starts_with(&y) && drill::is_spending(e))
        .map(|(i, e)| (-drill::my_hkd(e).unwrap_or(0.), i, drill::merchant_key(&e.description)))
        .collect();
    let mut seen: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for r in &rows {
        *seen.entry(r.2.as_str()).or_default() += 1;
    }
    let mut big: Vec<&(f64, usize, String)> = rows.iter().filter(|r| r.0 > 0. && (r.2.is_empty() || seen[r.2.as_str()] < 3)).collect();
    big.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let mut out = Vec::new();
    let mut used = std::collections::HashSet::new();
    for r in big {
        if r.2.is_empty() || used.insert(r.2.as_str()) {
            out.push(r.1);
        }
        if out.len() == 6 {
            break;
        }
    }
    out
}

fn pct_change(now: f64, before: f64) -> Option<f64> {
    (before.abs() > 1.).then(|| (now - before) / before.abs() * 100.)
}

/// A change's size: "12%", or "×18.5" once it has more than tripled (a
/// percentage in the thousands reads as noise).
fn change_txt(p: f64) -> String {
    if p >= 200. { format!("×{:.1}", 1. + p / 100.) } else { format!("{:.0}%", p.abs()) }
}

/// "▲ 12% vs 2024", spending up in red, income up in green.
fn change_chip(now: f64, before: Option<f64>, up_is_good: bool, year: i32) -> Option<View> {
    let p = pct_change(now, before?)?;
    let color = if p.abs() < 0.5 { theme().muted_foreground } else if (p >= 0.) == up_is_good { ui::money_in() } else { ui::money_out() };
    Some(ui::chip(format!("{}{} vs {}", if p >= 0. { "▲ " } else { "▼ " }, change_txt(p), year - 1), color))
}

fn day(d: &str) -> String {
    chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").map(|d| d.format("%-d %b").to_string()).unwrap_or_else(|_| d.to_string())
}

fn month_name(ym: &str) -> String {
    chrono::NaiveDate::parse_from_str(&format!("{ym}-01"), "%Y-%m-%d").map(|d| d.format("%B").to_string()).unwrap_or_else(|_| ym.to_string())
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

/// A big figure with a label above and a line below.
fn big(label: &str, value: String, sub: String, tone: AdaptiveColor, chip: Option<View>) -> View {
    view().flex_1().min_w(px(170.0)).gap(px(4.0))
        .child(ui::eyebrow(label.to_owned()))
        .child(text(value).text_size(px(30.0)).line_height(px(36.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums().text_color(tone).number_of_lines(1u32))
        .when(!sub.is_empty(), |d| d.child(ui::caption(sub)))
        .when_some(chip, |d, c| d.child(view().flex_row().pt(px(2.0)).child(c)))
}

/// A card's head: icon and eyebrow.
fn card_head(icon: &str, color: AdaptiveColor, label: &str) -> View {
    view().flex_row().items_center().gap(px(8.0))
        .child(crate::icon::icon(icon, 15.0).text_color(color))
        .child(ui::eyebrow(label.to_owned()))
}

/// A fun fact: icon, a figure, what it means.
fn fact(icon: &str, color: AdaptiveColor, value: String, what: String) -> View {
    ui::card().flex_1().min_w(px(200.0)).gap(px(8.0))
        .child(view().w(px(30.0)).h(px(30.0)).rounded(ui::r(9.0)).bg(color.opacity(0.14)).items_center().justify_center()
            .child(crate::icon::icon(icon, 16.0).text_color(color)))
        .child(text(value).text_size(px(ts::FIGURE)).font_weight(FontWeight::SEMIBOLD).tabular_nums().number_of_lines(1u32))
        .child(ui::caption_wrap(what))
}

/// "▲ 6 pts vs 2025": a change in percentage points, up in green.
fn points_chip(now: f64, before: Option<f64>, year: i32) -> Option<View> {
    let d = now - before?;
    let color = if d.abs() < 0.5 { theme().muted_foreground } else if d > 0. { ui::money_in() } else { ui::money_out() };
    Some(ui::chip(format!("{}{:.0} pts vs {}", if d >= 0. { "▲ " } else { "▼ " }, d.abs(), year - 1), color))
}

fn pct_label(v: f64) -> String {
    format!("{v:.0}%")
}

/// The lowest rate the savings chart draws: a month with next to no income
/// is thousands of % down, and would press the others flat.
const RATE_FLOOR: f64 = -100.;

/// `v` no lower than [`RATE_FLOOR`]; NaN (no dot) stays NaN.
fn floored(v: f64) -> f64 {
    if v < RATE_FLOOR { RATE_FLOOR } else { v }
}

/// The savings rate: the year's, against the year before's, and how it
/// went month by month (each month a dot, the year so far a line).
fn savings_card(r: &review::Review, year: i32) -> Option<View> {
    let rate = r.savings_rate()?;
    let trend = r.savings_rate_trend();
    let labels: Vec<String> = trend.iter().map(|t| fmt::month_label(&t.0).get(..3).unwrap_or("").to_string()).collect();
    let running: Vec<f64> = trend.iter().map(|t| floored(t.2.unwrap_or(f64::NAN))).collect();
    let monthly: Vec<f64> = trend.iter().map(|t| floored(t.1.unwrap_or(f64::NAN))).collect();
    let radius: Vec<f64> = monthly.iter().map(|v| if v.is_finite() { 3.5 } else { f64::NAN }).collect();
    let rows = trend.clone();
    let readout = move |i: usize| match rows.get(i) {
        Some((m, own, run)) => format!("{} · {} · {} for the year to then", fmt::month_label(m),
            own.map_or("no income".to_owned(), |v| format!("kept {v:.0}%")), run.map_or("—".to_owned(), pct_label)),
        None => String::new(),
    };
    let chart = (trend.len() >= 2).then(|| charts::lines(labels, vec![charts::Line::new(running, theme().primary).width(2.5)],
        Some((monthly, radius, ui::tok("chart-2"))), 140.0, charts::Axis { format: pct_label, ..charts::Axis::default() },
        "Savings rate by month", readout));
    let best = trend.iter().filter_map(|t| Some((t.0.clone(), t.1?))).max_by(|a, b| a.1.total_cmp(&b.1));
    let sub = match &best {
        Some((m, v)) => format!("best month {} at {v:.0}% · dots: each month, line: the year so far{}", month_name(m),
            if trend.iter().any(|t| t.1.is_some_and(|v| v < RATE_FLOOR)) { " · below −100% is drawn at −100%" } else { "" }),
        None => String::new(),
    };
    Some(ui::card().flex_1().min_w(px(300.0)).gap(px(8.0))
        .child(card_head("piggy-bank", ui::money_in(), "Savings rate"))
        .child(view().flex_row().flex_wrap().items_center().gap(px(10.0))
            .child(text(pct_label(rate)).text_size(px(30.0)).line_height(px(36.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums()
                .text_color(ui::signed_color(rate)))
            .when_some(r.compared_savings_rate().and_then(|now| points_chip(now, r.prev_savings_rate(), year)), |d, c| d.child(c)))
        .child(ui::caption_wrap(sub))
        .when_some(chart, |d, c| d.child(c)))
}

/// What the investments made in the year: the gain with the money put in
/// taken out, and as a % of the money at work.
fn return_card(y: &review::YearReturn, vs: String, year: i32, ytd: bool) -> View {
    let made = if y.gain >= 0. { "made" } else { "lost" };
    let when = if ytd { format!("in {year} so far") } else { format!("in {year}") };
    let headline = format!("Your investments {made} {} {when}", fmt::money(y.gain.abs()));
    let pct = y.pct.map(|p| {
        let color = if p >= 0. { ui::money_in() } else { ui::money_out() };
        ui::chip(format!("{}{:.1}%", if p >= 0. { "▲ " } else { "▼ " }, p.abs()), color)
    });
    // start + put in + gain = end, one line each
    let line = |label: String, value: String, tone: Option<AdaptiveColor>, strong: bool| {
        let v = text(value).text_size(px(ts::BODY)).tabular_nums();
        let v = if strong { v.font_weight(FontWeight::SEMIBOLD) } else { v };
        view().flex_row().items_center().justify_between().gap(px(12.0)).py(px(3.0))
            .child(ui::caption(label))
            .child(match tone { Some(t) => v.text_color(t), None => v })
    };
    let start_label = if ytd || y.start > 0.5 { format!("Value at the end of {}", year - 1) } else { "Value at the start".to_owned() };
    let added_label = if y.added >= 0. { "You put in" } else { "You took out" };
    let breakdown = view().pt(px(4.0))
        .child(line(start_label, fmt::money(y.start), None, false))
        .child(line(added_label.to_owned(), fmt::signed_money(y.added), None, false))
        .child(line(format!("Markets {made}"), fmt::signed_money(y.gain), Some(ui::signed_color(y.gain)), false))
        .child(view().h(px(1.0)).bg(theme().border).my(px(2.0)))
        .child(line(format!("Value at {}", fmt::month_label(&y.through)), fmt::money(y.end), None, true))
        // the years before included, close to what Investments shows (it leaves
        // out the broker's cash)
        .when_some(y.since_start, |d, g| d.child(line(format!("Gain since you started, to {}", fmt::month_label(&y.through)), fmt::signed_money(g), Some(ui::signed_color(g)), false)));
    ui::card().flex_1().min_w(px(300.0)).gap(px(8.0))
        .child(card_head("trending-up", ui::tok("chart-4"), "Investment return"))
        .child(view().flex_row().flex_wrap().items_center().gap(px(10.0))
            .child(text(fmt::signed_money(y.gain)).text_size(px(30.0)).line_height(px(36.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums()
                .text_color(ui::signed_color(y.gain)))
            .when_some(pct, |d, c| d.child(c)))
        .child(text(headline).text_size(px(ts::BODY)))
        .child(breakdown)
        .child(ui::caption_wrap(format!("The gain leaves out the money you put in; the % is on the money at work on average, each amount for as long as it was in{vs}.")))
}

/// The return against the year before's: whole years, or the running one and
/// the year before over the same complete months.
fn return_vs(split: &[anser_core::invest::MonthSplit], r: &Review) -> String {
    let signed = |p: f64| format!("{}{p:.1}%", if p >= 0. { "+" } else { "" });
    let pct = |year: i32| review::year_return_through(split, year, r.compare_through).and_then(|y| y.pct);
    let Some(before) = pct(r.year - 1) else { return String::new() };
    match (pct(r.year), r.compared_months()) {
        (Some(now), Some(months)) if r.ytd => format!(" · {months}: {} against {} in {}", signed(now), signed(before), r.year - 1),
        (Some(_), _) if !r.ytd => format!(" · {} was {}", r.year - 1, signed(before)),
        _ => String::new(),
    }
}

/// A list row: a press does `on`.
fn press_row(on: impl Fn() + 'static) -> View {
    view().flex_row().items_center().gap(px(12.0)).py(px(6.0)).px(px(4.0)).rounded(ui::r(5.0))
        .cursor(Cursor::Pointer).hover(|s| s.bg(theme().muted)).on_press(move |_: &PressEvent| on())
}

pub fn render(s: &Rc<Store>, rv: Rev, txn: Txn, go_travel: Rc<dyn Fn(i32)>) -> Vec<AnyElement> {
    let st = s.clone();
    vec![dynamic(move || page(&st, rv, txn, go_travel.clone(), rv.year.get())).into_element(), transactions::detail(s, txn).into_element()]
}

fn page(s: &Store, rv: Rev, txn: Txn, go_travel: Rc<dyn Fn(i32)>, picked: Option<i32>) -> View {
    let Some(year) = current(s, picked) else {
        return view().child(ui::card().gap(px(4.0)).child(ui::title("No spending data yet"))
            .child(ui::caption_wrap("The review appears once there is a year of bank or card data.")));
    };
    let r = build(s, year);
    let this_year = chrono::Datelike::year(&crate::store::today());

    // ---- the year picker ----
    let mut years = review::years(&s.bundle);
    years.reverse();
    let labels: Vec<(String, i32)> = years.iter().map(|&y| (if y == this_year { format!("{y} to date") } else { y.to_string() }, y)).collect();
    let opts: Vec<(&str, i32)> = labels.iter().map(|(l, y)| (l.as_str(), *y)).collect();
    let span = if r.ytd { format!("1 Jan → {} {year}, to date", day(&r.through)) } else { format!("January → December {year}") };
    let head = view().flex_row().flex_wrap().items_center().justify_between().gap(px(12.0))
        .child(ui::segmented(&opts, year, move |y| rv.year.set(Some(y))))
        .child(ui::caption(span));

    // ---- the hero: earned, spent, kept ----
    let rate = r.savings_rate().unwrap_or(0.);
    let sentence = format!(
        "{} came in and {} went out{}. You kept {:.0}% of it{}.",
        fmt::money(r.income), fmt::money(r.spending),
        if r.ytd { " so far" } else { "" },
        rate.max(0.),
        if r.invested() > 0. { format!(", and put {} to work in funds, the broker and crypto", fmt::money(r.invested())) } else { String::new() },
    );
    let hero = ui::card().p(px(20.0)).gap(px(sp::L))
        .child(card_head("calendar-range", theme().primary, &format!("{year} in review")))
        .child(text(sentence).text_size(px(18.0)).line_height(px(26.0)).max_w(px(760.0)))
        .child(view().flex_row().flex_wrap().gap(px(sp::XL)).items_start()
            .child(big("Earned", fmt::inflow(r.income), String::new(), ui::money_in(), change_chip(r.compared_income, r.prev_income, true, year)))
            .child(big("Spent", fmt::outflow(r.spending), format!("{} a month on average", fmt::money(r.avg_month_spend())), ui::money_out(),
                change_chip(r.compared_spending, r.prev_spending, false, year)))
            .child(big("Saved", fmt::signed_money(r.saved()), format!("{rate:.0}% savings rate"), ui::signed_color(r.saved()), None)))
        .when_some(r.compared_months().filter(|_| r.ytd && r.prev_spending.is_some()), |d, m|
            d.child(ui::caption_wrap(format!("Changes compare {m} against {m} {}: the month still running is in the totals only.", year - 1))));

    // ---- net worth ----
    let nw = r.net_worth_change().map(|(a, b)| {
        let vals: Vec<f64> = r.net_worth.iter().map(|x| x.1).collect();
        let delta = b - a;
        let from_to = format!("{} {} · {} → {}", fmt::signed_money(delta), if delta >= 0. { "added" } else { "lost" },
            r.net_worth.first().map(|x| fmt::month_label(&x.0)).unwrap_or_default(),
            r.net_worth.last().map(|x| fmt::month_label(&x.0)).unwrap_or_default());
        ui::card().gap(px(sp::M))
            .child(view().flex_row().items_center().justify_between()
                .child(ui::eyebrow("Net worth"))
                .when_some(pct_change(b, a), |d, p| d.child(ui::delta_over(p, if r.ytd { "so far" } else { "in the year" }))))
            .child(view().flex_row().flex_wrap().items_end().gap(px(12.0))
                .child(text(fmt::money(a)).text_size(px(ts::FIGURE)).text_color(theme().muted_foreground).tabular_nums())
                .child(text("→").text_size(px(ts::FIGURE)).text_color(theme().muted_foreground))
                .child(text(fmt::money(b)).text_size(px(30.0)).line_height(px(36.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums()))
            .child(ui::caption(from_to))
            .child(ui::sparkline(&vals, "chart-1", 54.0))
    });

    // ---- savings rate over the year, investments' return ----
    let rate_card = savings_card(&r, year);
    let return_card = review::year_return(&s.invest.split, year).map(|y| return_card(&y, return_vs(&s.invest.split, &r), year, r.ytd));

    // ---- categories ----
    let cmax = r.categories.first().map(|c| c.hkd).unwrap_or(1.).max(1.);
    let cats = view().gap(px(2.0)).children(r.categories.iter().map(|c| {
        let q = format!("cat:{} {year} out", c.category.split_whitespace().next().unwrap_or("").to_lowercase());
        let share = if r.spending > 0. { c.hkd / r.spending * 100. } else { 0. };
        let change = c.prev.and_then(|p| {
            if p < 1. {
                if c.compared < 1. {
                    return None; // only in the month still running
                }
                return Some(ui::chip("new", theme().muted_foreground));
            }
            let pc = (c.compared - p) / p * 100.;
            (pc.abs() >= 0.5).then(|| ui::chip(match pc { x if x >= 200. => change_txt(x), x if x >= 0. => format!("+{}", change_txt(x)), x => format!("−{}", change_txt(x)) },
                if pc > 0. { ui::money_out() } else { ui::money_in() }))
        });
        press_row(move || txn.show(q.clone()))
            .child(category::tile(&c.category, 24.0))
            .child(view().flex_1().min_w(px(0.0)).gap(px(4.0))
                .child(view().flex_row().items_center().justify_between().gap(px(8.0))
                    .child(text(c.category.clone()).text_size(px(ts::BODY)).number_of_lines(1u32).flex_shrink(1.0).min_w(px(0.0)))
                    .child(view().flex_row().items_center().gap(px(8.0)).flex_shrink_0()
                        .when_some(change, |d, c| d.child(c))
                        .child(text(fmt::money(c.hkd)).text_size(px(ts::BODY)).tabular_nums())))
                .child(view().flex_row().items_center().gap(px(8.0))
                    .child(view().flex_1().h(px(5.0)).rounded_full().bg(theme().muted)
                        .child(view().h_full().rounded_full().bg(ui::tok("chart-1")).w(relative((c.hkd / cmax).clamp(0., 1.) as f32))))
                    .child(ui::caption(format!("{share:.0}%")).w(px(34.0)).text_right())))
    }));
    let top_cat = r.categories.first().map(|c| format!("{} led the way · press one for its rows", c.category)).unwrap_or_default();

    // ---- merchants ----
    let merchants = view().children(r.merchants.iter().enumerate().map(|(i, m)| {
        let q = m.key.clone();
        press_row(move || txn.show(q.clone()))
            .child(ui::caption(format!("{}", i + 1)).w(px(16.0)).tabular_nums())
            .child(logo::tile(logo::for_text(&m.name), 24.0))
            .child(view().flex_1().min_w(px(0.0))
                .child(text(m.name.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
                .child(ui::caption(plural(m.count, "visit"))))
            .child(text(fmt::money(m.hkd)).text_size(px(ts::BODY)).tabular_nums())
    }));

    // ---- month by month: in and out, the priciest and cheapest named ----
    let (hi, lo) = (r.priciest_month().cloned(), r.cheapest_month().cloned());
    let labels: Vec<String> = r.months.iter().map(|m| fmt::month_label(&m.month).get(..3).unwrap_or("").to_string()).collect();
    let months = r.months.clone();
    let readout = move |i: Option<usize>| match i.and_then(|i| months.get(i)) {
        Some(m) => format!("{} · in {} · out {} · kept {}", fmt::month_label(&m.month), fmt::money(m.income), fmt::money(m.spend), fmt::signed_money(m.income - m.spend)),
        None => "hover a month".into(),
    };
    let chart = charts::stacked_bars(labels, vec![
        ("in", r.months.iter().map(|m| m.income).collect(), ui::money_in()),
        ("out", r.months.iter().map(|m| -m.spend).collect(), ui::money_out()),
    ], 200.0, "Money in and out by month", readout);
    let named = |label: &str, m: &review::MonthRow, tone: AdaptiveColor| view()
        .child(ui::eyebrow(label.to_owned()))
        .child(text(month_name(&m.month)).text_size(px(ts::FIGURE)).font_weight(FontWeight::SEMIBOLD).text_color(tone))
        .child(ui::caption(format!("{} spent", fmt::money(m.spend))));
    let month_card = ui::card().gap(px(sp::M))
        .child(view().flex_row().flex_wrap().gap(px(sp::XL))
            .when_some(hi.as_ref(), |d, h| d.child(named("Most expensive", h, ui::money_out())))
            .when_some(lo.as_ref(), |d, l| d.child(named("Cheapest", l, ui::money_in())))
            .child(view().flex_row().gap(px(12.0)).items_end().child(ui::legend(ui::money_in(), "in")).child(ui::legend(ui::money_out(), "out"))))
        .child(chart);

    // ---- the biggest single purchases ----
    let biggest = view().children(one_offs(s, year).into_iter().filter_map(|i| {
        let e = s.ledger.entries.get(i)?;
        let (_, amount) = fmt::entry_amount(e, e.share, true, fmt::outflow);
        Some(press_row(move || txn.open(i))
            .child(ui::caption(day(&e.date)).w(px(46.0)).flex_shrink_0())
            .child(category::tile(&e.category, 24.0))
            .child(view().flex_1().min_w(px(0.0))
                .child(text(fmt::description(e)).text_size(px(ts::BODY)).number_of_lines(1u32))
                .child(ui::caption(e.category.clone()).number_of_lines(1u32)))
            .child(text(amount).text_size(px(ts::BODY)).tabular_nums().text_color(ui::money_out())))
    }));

    // ---- away, invested, BTC ----
    let places: Vec<String> = r.trips.iter().filter_map(|&i| s.trip_list.get(i)).map(|t| t.label()).collect();
    let travel_body = |c: View| c.flex_1().min_w(px(260.0)).gap(px(8.0))
        .child(card_head("plane", ui::tok("chart-2"), "Travel"))
        .child(text(plural(r.trips.len(), "trip")).text_size(px(30.0)).line_height(px(36.0)).font_weight(FontWeight::SEMIBOLD))
        .child(ui::caption(format!("{} days away · {} spent travelling", r.trip_days, fmt::money(r.travel_hkd))))
        .child(view().flex_row().flex_wrap().gap(px(4.0)).children(places.iter().take(8).map(|p| ui::chip(p.clone(), theme().muted_foreground))));
    let travel = if r.trips.is_empty() { travel_body(ui::card()) } else { travel_body(ui::card_interactive(move || go_travel(year))) };
    let parts = [("Funds", r.funds_hkd, "chart-2"), ("Broker", r.broker_hkd, "chart-4"), ("Crypto", r.crypto_hkd, "chart-5")];
    let total = r.invested().max(1.);
    let investing = ui::card().flex_1().min_w(px(260.0)).gap(px(8.0))
        .child(card_head("trending-up", ui::tok("chart-4"), "Invested"))
        .child(text(fmt::money(r.invested())).text_size(px(30.0)).line_height(px(36.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums())
        .child(view().flex_row().w_full().h(px(6.0)).gap(px(2.0)).rounded_full().overflow_hidden().bg(theme().muted)
            .children(parts.iter().filter(|p| p.1 > 0.5).map(|(_, v, c)| view().h_full().w(relative((v / total).clamp(0., 1.) as f32)).bg(ui::tok(c)))))
        .child(view().flex_row().flex_wrap().gap(px(12.0))
            .children(parts.iter().filter(|p| p.1 > 0.5).map(|(l, v, c)| ui::legend(ui::tok(c), &format!("{l} {}", fmt::compact(*v))))));
    let btc = &r.btc;
    let btc_card = (btc.buys > 0).then(|| ui::card().flex_1().min_w(px(260.0)).gap(px(8.0))
        .child(card_head("bitcoin", ui::tok("chart-5"), "Bitcoin bought"))
        .child(text(format!("₿ {}", fmt::held(format!("{:.5}", btc.btc)))).text_size(px(30.0)).line_height(px(36.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums())
        .child(ui::caption(format!("{} · US$ {} · average US$ {}", plural(btc.buys, "buy"), fmt::int(btc.usd), fmt::int(btc.usd / btc.btc.max(1e-12))))));

    // ---- fun facts ----
    let mut facts: Vec<View> = Vec::new();
    if r.coffee_count > 0 {
        facts.push(fact("coffee", ui::tok("chart-3"), plural(r.coffee_count, "coffee"),
            format!("{} on coffee, {} a cup", fmt::money(r.coffee_hkd), fmt::money(r.coffee_hkd / r.coffee_count as f64))));
    }
    facts.push(fact("receipt", ui::tok("chart-1"), fmt::int(r.txn_count as f64),
        format!("bank and card transactions, {} of them spending", fmt::int(r.spending_count as f64))));
    if let Some((name, _, n)) = &r.most_visited {
        let days = if r.ytd { chrono::NaiveDate::parse_from_str(&r.through, "%Y-%m-%d").map(|d| chrono::Datelike::ordinal(&d)).unwrap_or(365) } else { 365 } as usize;
        facts.push(fact("repeat", ui::tok("chart-2"), name.clone(), format!("most visited: {n} times, about every {} days", (days / (*n).max(1)).max(1))));
    }
    if let Some(st) = &r.no_spend {
        facts.push(fact("piggy-bank", ui::money_in(), plural(st.days as usize, "day"), format!("longest stretch without spending: {} → {}", day(&st.start), day(&st.end))));
    }

    let col = |min: f32, title: &str, caption: &str, body: View| view().flex_1().min_w(px(min)).gap(px(sp::M))
        .child(ui::section(title, caption)).child(ui::card().child(body));
    view().gap(px(sp::SECTION))
        .child(head)
        .child(hero)
        .when_some(nw, |d, c| d.child(c))
        .child(view().flex_row().flex_wrap().items_stretch().gap(px(sp::GRID))
            .when_some(rate_card, |d, c| d.child(c))
            .when_some(return_card, |d, c| d.child(c)))
        .child(view().gap(px(sp::M))
            .child(ui::section("Month by month", "money in up, spending down · hover a month"))
            .child(month_card))
        .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
            .child(col(340.0, "Where it went", &top_cat, cats))
            .child(col(300.0, "Favourite places", "by money spent", merchants)))
        .child(view().gap(px(sp::M))
            .child(ui::section_info("Biggest purchases", "one-offs, your share · press one for details", ONE_OFFS))
            .child(ui::card().child(biggest)))
        .child(view().gap(px(sp::M))
            .child(ui::section("Away and invested", if r.trips.is_empty() { "" } else { "press Travel for the year's trips" }))
            .child(view().flex_row().flex_wrap().items_stretch().gap(px(sp::GRID)).child(travel).child(investing).when_some(btc_card, |d, c| d.child(c))))
        .child(view().gap(px(sp::M))
            .child(ui::section("Fun facts", ""))
            .child(view().flex_row().flex_wrap().items_stretch().gap(px(sp::GRID)).children(facts)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changes_read_short() {
        assert_eq!(change_txt(12.4), "12%");
        assert_eq!(change_txt(-30.0), "30%");
        assert_eq!(change_txt(1750.0), "×18.5");
        assert_eq!(pct_change(110., 100.), Some(10.));
        assert_eq!(pct_change(5., 0.5), None);
    }

    #[test]
    fn names() {
        assert_eq!(month_name("2025-03"), "March");
        assert_eq!(day("2025-03-07"), "7 Mar");
        assert_eq!(plural(1, "trip"), "1 trip");
        assert_eq!(plural(3, "trip"), "3 trips");
    }

    #[test]
    fn a_month_without_pay_does_not_flatten_the_chart() {
        assert_eq!(floored(-2900.), -100.);
        assert_eq!(floored(-20.), -20.);
        assert!(floored(f64::NAN).is_nan(), "a month without a rate has no dot");
    }
}
