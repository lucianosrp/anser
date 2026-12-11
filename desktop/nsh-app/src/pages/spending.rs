//! Spending, one month at a time, as desktop/app/src/pages/spending.rs: the
//! month's numbers, the 12-month chart, where the money went (a Sankey),
//! fixed against variable and the commitments, where it went by category,
//! the biggest outflows, and the month-by-month and average tables. ← / →
//! (or [ and ]) and the arrow buttons move the month.
//!
//! The filter bar narrows every figure to the accounts and categories it
//! keeps: the numbers are then worked out from the ledger rows
//! (`finance_core::filter::month_figures`), not the server's.
//!
//! The Home tab (spending_home.rs) shows when some rows are in a home
//! category or a home setup is saved.
//!
//! Not here yet: the deep dives (a category opens the table on it, a row
//! its detail sheet) and "Categorize Other" (the Categories page).

use crate::zoom::px;
use std::rc::Rc;

use finance_core::filter::{Dim, Filter};
use finance_core::{Bundle, Entry, Ledger, drill, recurring};
use nsh_base::{
    plot::{
        AxisLabelPlacement, AxisPlacement, BandScale, BarCornerRadii, RowClass, Scale, SankeyLinkClass, SankeyLinks,
        SankeyValueLabel, TickFormat, bar, grid, plot, plot_axis, sankey,
    },
    theme,
};
use nsh_core::{
    element::{RowAccessor, RowText, Rows},
    geometry::Percentage,
    prelude::*,
};
use serde_json::Value;

use super::projection::nice_ticks;
use super::transactions::{self, Txn};
use crate::filterbar;
use crate::store::Store;
use crate::ui::{self, Tile, sp, ts};
use crate::{category, fmt, logo};

const BIGGEST: usize = 10;

/// The page's tabs: the month, and the Home costs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    Month,
    Home,
}

impl Tab {
    pub const ALL: [Tab; 2] = [Tab::Month, Tab::Home];

    pub fn label(self) -> &'static str {
        match self {
            Tab::Month => "This month",
            Tab::Home => "Home",
        }
    }

    /// `FINANCE_DESKTOP_SPEND_TAB=home` opens on that tab (dev and
    /// screenshots, as in the GPUI app).
    fn from_env() -> Tab {
        match std::env::var("FINANCE_DESKTOP_SPEND_TAB").ok().as_deref().map(str::trim) {
            Some(t) if t.eq_ignore_ascii_case("home") => Tab::Home,
            _ => Tab::Month,
        }
    }
}

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Spend {
    /// "YYYY-MM"; None: the last completed month
    pub month: Signal<Option<String>>,
    /// the filter bar's query
    pub query: Signal<String>,
    pub tab: Signal<Tab>,
}

impl Spend {
    pub fn new() -> Self {
        Spend { month: signal(None), query: signal(String::new()), tab: signal(Tab::from_env()) }
    }

    /// The month `step` months from the one shown (clamped).
    pub fn step(self, s: &Store, step: i32) {
        let months = months(&s.bundle);
        let from = self.month.get_untracked().or_else(|| default_month(&s.bundle));
        if let Some(m) = from.and_then(|f| step_month(&months, &f, step)) {
            self.month.set(Some(m));
        }
    }
}

impl Default for Spend {
    fn default() -> Self {
        Self::new()
    }
}

fn month_of(v: &Value) -> &str {
    v.get("month").and_then(|m| m.as_str()).unwrap_or("")
}

fn num(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.)
}

fn current_month() -> String {
    crate::store::today().format("%Y-%m").to_string()
}

/// Every month the trend knows, oldest first (the running one included).
pub fn months(b: &Bundle) -> Vec<String> {
    b.arr(&["spending", "trend"]).iter().map(|t| month_of(t).to_string()).filter(|m| !m.is_empty()).collect()
}

/// The month the page opens on: the last completed one.
pub fn default_month(b: &Bundle) -> Option<String> {
    super::overview::completed_trend(b).last().map(|t| month_of(t).to_string())
}

/// The month `step` months away from `from` within `months`, clamped.
pub fn step_month(months: &[String], from: &str, step: i32) -> Option<String> {
    let i = months.iter().position(|m| m == from)? as i32;
    let j = (i + step).clamp(0, months.len() as i32 - 1);
    months.get(j as usize).cloned()
}

/// (merchant, category, monthly average, last paid)
type Commitment = (String, String, f64, String);

/// What one filter gives: the trend and categories, and the commitments.
struct Figures {
    trend: Vec<Value>,
    cats: Vec<Value>,
    active: Vec<Commitment>,
    ended: Vec<Commitment>,
}

/// Compared by identity: a new filter, a new set.
#[derive(Clone)]
struct Figs(Rc<Figures>);

impl PartialEq for Figs {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// The server's monthly trend and categories, or -- with a filter on -- the
/// same shapes worked out from the ledger rows the filter keeps.
fn figures(s: &Store, query: &str) -> Figures {
    let (b, ledger) = (&s.bundle, &s.ledger);
    let flt = Filter::parse(query);
    let compiled = flt.compile(&s.trips);
    let keep = |i: usize, e: &Entry| compiled.matches(i, e);
    let (trend, cats) = if !flt.has_filters() {
        (b.arr(&["spending", "trend"]).to_vec(), b.arr(&["spending", "by_category"]).to_vec())
    } else {
        let fixed_names: Vec<String> = b.arr(&["spending", "fixed_merchants"]).iter()
            .filter_map(|m| m.get("merchant")?.as_str())
            .map(|n| n.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase())
            .collect();
        let by = finance_core::filter::month_figures(ledger, &keep, &fixed_names);
        let mut trend = Vec::new();
        let mut cats = Vec::new();
        for m in months(b) {
            let f = by.get(&m).cloned().unwrap_or_default();
            trend.push(serde_json::json!({
                "month": m, "income": f.income, "spend": f.spend, "net": f.income - f.spend, "fixed": f.fixed,
                "variable": f.spend - f.fixed, "invested": f.invested, "invested_crypto": 0.0,
            }));
            for (c, v) in &f.by_category {
                cats.push(serde_json::json!({"month": m, "category": c, "hkd": v}));
            }
        }
        (trend, cats)
    };
    let pass = |i: usize, e: &Entry| !flt.has_filters() || keep(i, e);
    let (active, ended) = commitments(b, ledger, &pass);
    Figures { trend, cats, active, ended }
}

/// The commitments: when was each last seen in the ledger? (the server picks
/// the merchants; "ended" is the rule the Subscriptions page uses too)
fn commitments(b: &Bundle, ledger: &Ledger, pass: &dyn Fn(usize, &Entry) -> bool) -> (Vec<Commitment>, Vec<Commitment>) {
    let newest = ledger.entries.first().map(|e| e.date.clone()).unwrap_or_default();
    let mut active = Vec::new();
    let mut ended = Vec::new();
    for fm in b.arr(&["spending", "fixed_merchants"]) {
        let Some(name) = fm.get("merchant").and_then(|x| x.as_str()) else { continue };
        let key = name.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
        let mut paid = ledger.entries.iter().enumerate().filter(|(_, e)| e.amount < 0. && e.description.to_lowercase().starts_with(&key)).peekable();
        let seen = paid.peek().is_some();
        let last = paid.find(|(i, e)| pass(*i, e)).map(|(_, e)| e.date.clone());
        if seen && last.is_none() {
            continue; // paid only from accounts (or as categories) the filter leaves out
        }
        let row = (name.to_string(), fm.get("category").and_then(|x| x.as_str()).unwrap_or("").to_string(),
                   num(fm, "avg_hkd"), last.unwrap_or_default());
        if recurring::is_ended(&row.3, &newest, recurring::Cadence::Monthly.days()) { ended.push(row) } else { active.push(row) }
    }
    (active, ended)
}

pub fn render(s: &Rc<Store>, sp: Spend, txn: Txn) -> Vec<AnyElement> {
    let has_home = finance_core::home::has_home_rows(&s.ledger) || super::spending_home::setup().is_some_and(|h| h.is_set());
    let st = s.clone();
    let figs = computed(move || {
        let q = sp.query.get();
        Figs(Rc::new(figures(&st, &q)))
    });
    let st = s.clone();
    let body = dynamic(move || {
        let tab = if has_home { sp.tab.get() } else { Tab::Month };
        match tab {
            Tab::Home => super::spending_home::render(&st, txn),
            Tab::Month => {
                let f = figs.get();
                let q = sp.query.get();
                let month = sp.month.get();
                month_view(&st, &f.0, &q, month, sp, txn)
            }
        }
    });
    let mut out: Vec<AnyElement> = Vec::new();
    if has_home {
        out.push(dynamic(move || vec![tab_switch(sp).into_element()]).into_element());
    }
    out.push(view().gap(px(sp::SECTION)).child(body).into_element());
    out.push(transactions::detail(s, txn).into_element());
    out
}

/// The tab switch: a segmented control.
fn tab_switch(sp: Spend) -> View {
    let tab = sp.tab.get();
    let seg = |this: Tab| {
        let on = tab == this;
        view()
            .px(px(12.0))
            .py(px(4.0))
            .rounded(crate::ui::r(6.0))
            .cursor(Cursor::Pointer)
            .bg(if on { theme().secondary } else { theme().secondary.opacity(0.0) })
            .on_press(move |_: &PressEvent| if !on { sp.tab.set(this) })
            .child(text(this.label()).text_size(px(ts::BODY)).number_of_lines(1u32)
                .font_weight(if on { FontWeight::MEDIUM } else { FontWeight::NORMAL })
                .text_color(if on { theme().foreground } else { theme().muted_foreground }))
    };
    view().flex_row().child(
        view().flex_row().p(px(3.0)).gap(px(2.0)).rounded(crate::ui::r(8.0)).border_1().border_color(theme().border)
            .children(Tab::ALL.map(seg)),
    )
}

fn month_view(s: &Rc<Store>, f: &Figures, query: &str, selected: Option<String>, sp: Spend, txn: Txn) -> Vec<AnyElement> {
    let b = &s.bundle;
    let ledger = &s.ledger;
    let flt = Filter::parse(query);
    let active = flt.has_filters();
    let compiled = flt.compile(&s.trips);
    let pass = |i: usize, e: &Entry| !active || compiled.matches(i, e);
    let trend: &[Value] = &f.trend;
    let current = current_month();
    let done: Vec<&Value> = trend.iter().filter(|t| month_of(t) != current).collect();

    let on_query: filterbar::OnQuery = Rc::new(move |q| sp.query.set(q));
    let mut strip = view().gap(px(8.0)).child(filterbar::bar(s, query, filterbar::SPENDING, on_query));
    if active {
        strip = strip.child(
            view().flex_row().items_center().gap(px(8.0)).px(px(12.0)).py(px(8.0)).rounded(crate::ui::r(10.0))
                .bg(ui::tok("warning").opacity(0.12)).border_1().border_color(ui::tok("warning").opacity(0.4))
                .child(crate::icon::icon("list-filter", 14.0).text_color(ui::tok("warning")))
                .child(ui::caption_wrap("Filtered: every number, chart and the flows below count only the bank and card rows the filter keeps, worked out from the ledger (so totals can differ a little from the unfiltered view).")
                    .flex_1().min_w(px(0.0)).text_color(theme().foreground))
                .child(filterbar::ghost_button("Show everything", None).on_press(move |_: &PressEvent| sp.query.set(String::new()))),
        );
    }
    let mut out: Vec<AnyElement> = vec![strip.into_element()];

    let fallback = default_month(b);
    let Some(month) = selected.or(fallback.clone()) else {
        out.push(empty("No spending data yet — sync first").into_element());
        return out;
    };
    let Some(ix) = trend.iter().position(|t| month_of(t) == month) else {
        out.push(empty("No spending data for that month").into_element());
        return out;
    };
    let cur = &trend[ix];
    let running = month == current;
    let (income, spend, fixed, variable) = (num(cur, "income"), num(cur, "spend"), num(cur, "fixed"), num(cur, "variable"));
    let net = income - spend;
    let prev_spend = ix.checked_sub(1).map(|p| num(&trend[p], "spend"));
    let label = fmt::month_label(&month);

    // ---- the month switcher ----
    let (first, last) = (ix == 0, ix + 1 >= trend.len());
    let st = s.clone();
    let arrow = |icon: &'static str, off: bool, step: i32| {
        let st = st.clone();
        view()
            .w(px(28.0))
            .h(px(28.0))
            .rounded(crate::ui::r(7.0))
            .items_center()
            .justify_center()
            .when(!off, |d| d.cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent)).on_press(move |_: &PressEvent| sp.step(&st, step)))
            .child(crate::icon::icon(icon, 16.0).text_color(if off { theme().muted_foreground.opacity(0.4) } else { theme().foreground }))
    };
    out.push(view().flex_row().items_center().gap(px(8.0))
        .child(arrow("chevron-left", first, -1))
        .child(text(label.clone()).min_w(px(84.0)).text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD).text_center())
        .child(arrow("chevron-right", last, 1))
        .child(ui::caption(if running { "month to date — still running" } else { "← → or [ ] to move" }))
        .when(active, |d| d.child(ui::chip("filtered", ui::tok("warning"))))
        .into_element());

    // ---- the four numbers ----
    let vs_prev = prev_spend.filter(|p| *p > 0.).map(|p| format!(" · {}{:.0}% vs prev", if spend >= p { "+" } else { "−" }, ((spend - p) / p * 100.).abs())).unwrap_or_default();
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::new("Income", fmt::money(income)).sub(label.clone()).tone(ui::money_in()).min_w(200.).render())
        .child(Tile::new("Spending", fmt::money(spend)).sub(format!("fixed {} · variable {}{vs_prev}", fmt::compact(fixed), fmt::compact(variable)))
            .tone(ui::money_out()).min_w(200.).render())
        .child(Tile::new("Saved", fmt::signed_money(net)).sub(if income > 0. { format!("{:.0}% of income", net / income * 100.) } else { String::new() })
            .tone(ui::signed_color(net)).min_w(200.).render())
        .child(Tile::new("Invested", fmt::money(num(cur, "invested") + num(cur, "invested_crypto")))
            .sub(if active { "sent to investments from these accounts" } else { "funds, broker and crypto" }).min_w(200.).render())
        .into_element());

    // ---- 12 months, the selected one highlighted ----
    // the window ends at the last completed month, or later / earlier to
    // keep the selected one in view
    let last_done = trend.iter().rposition(|t| Some(month_of(t)) == done.last().map(|d| month_of(d))).unwrap_or(ix);
    let end = if ix > last_done { ix } else if ix + 12 <= last_done { (ix + 6).min(trend.len() - 1) } else { last_done };
    let start = (end + 1).saturating_sub(12);
    let window = &trend[start..=end];
    out.push(spend_chart(window, ix - start).into_element());

    // ---- where the money went ----
    if let Some(flows) = flow_section(trend, ledger, &month, &pass) {
        out.push(flows.into_element());
    }

    // ---- fixed and variable ----
    out.push(fixed_section(f, window, &done, &month).into_element());

    // ---- by category, and the biggest rows ----
    let mut cats: Vec<(String, f64)> = f.cats.iter()
        .filter(|c| month_of(c) == month)
        .filter_map(|c| Some((c.get("category")?.as_str()?.to_string(), c.get("hkd")?.as_f64()?)))
        .filter(|(_, v)| *v > 0.5)
        .collect();
    cats.sort_by(|a, b| b.1.total_cmp(&a.1));
    let max = cats.first().map(|c| c.1).unwrap_or(0.);
    let month_q = format!("{} {month} out", flt.query()).trim().to_string();
    let cat_card = if cats.is_empty() {
        ui::card().child(ui::caption("No categorized spending this month"))
    } else {
        ui::card().p(px(8.0)).gap(px(0.0)).children(cats.iter().take(14).map(|(c, v)| {
            let q = {
                let mut g = Filter::parse(&month_q);
                g.set_values(Dim::Category, false, std::slice::from_ref(c));
                g.query()
            };
            bar_row(c, *v, max).on_press(move |_: &PressEvent| txn.show(q.clone()))
        }))
    };
    let big = drill::biggest_spending_where(ledger, &month, BIGGEST, pass);
    let big_card = if big.is_empty() {
        ui::card().child(ui::caption("No spending rows in the local ledger for this month"))
    } else {
        ui::card().p(px(8.0)).gap(px(0.0)).children(big.iter().filter_map(|&i| Some(big_row(ledger.entries.get(i)?).on_press(move |_: &PressEvent| txn.open(i)))))
    };
    let all_q = month_q.clone();
    out.push(view().flex_row().flex_wrap().items_start().gap(px(sp::L))
        .child(view().flex_1().min_w(px(340.0)).gap(px(8.0))
            .child(view().h(px(24.0)).justify_center().child(ui::section_info("Where it went", &label,
                "Spending by category this month, your share of shared bills. Press a category to see its rows in the table.")))
            .child(cat_card))
        .child(view().flex_1().min_w(px(340.0)).gap(px(8.0))
            .child(view().flex_row().justify_between().items_center().h(px(24.0))
                .child(ui::section_info("Biggest this month", "spending only, your share", "The month's largest single outflows that count as spending. Press one for its details."))
                .child(filterbar::ghost_button("all outflows →", None).on_press(move |_: &PressEvent| txn.show(all_q.clone()))))
            .child(big_card))
        .into_element());

    // ---- the tables ----
    out.push(summary_tables(&done, &month).into_element());
    out
}

fn empty(msg: &str) -> View {
    ui::card().p(px(28.0)).items_center().child(ui::caption(SharedString::from(msg.to_owned())))
}

/// Upright bars, one stack per row: `series` are (key, values, color), drawn
/// bottom to top. Labels go under the bands; hovering a band shows
/// `readout(i)`.
pub(super) fn stacked_bars(labels: Vec<String>, series: Vec<(&'static str, Vec<f64>, AdaptiveColor)>, h: f32, accessibility: &str,
                readout: impl Fn(Option<usize>) -> String + 'static) -> View {
    let n = labels.len();
    let totals: Vec<f64> = (0..n).map(|i| series.iter().map(|s| s.1[i].max(0.)).sum()).collect();
    let max = totals.iter().copied().fold(0., f64::max);
    let mut ticks = nice_ticks(0., max.max(1.));
    // a short chart: only zero and the top
    if h < 140. && ticks.len() > 2 {
        ticks = vec![0., *ticks.last().unwrap_or(&1.)];
    }
    let rows = Rows::from_columns(n, series.iter().map(|(k, v, _)| ((*k).into(), v.clone())).collect::<Vec<_>>());
    let mut band = BandScale::default();
    band.padding_inner = Percentage(0.3);
    band.padding_outer = Percentage(0.15);
    band.max_band_width = Some(px(36.0));
    let mut top = BarCornerRadii::default();
    top.top_left = px(3.0);
    top.top_right = px(3.0);
    // every band labelled, or only the ends when there are too many
    let shown: Vec<f64> = if n <= 24 { (0..n).map(|i| i as f64).collect() } else { vec![0., (n - 1) as f64] };
    let label_class = format!("text-{} text-muted-foreground", crate::zoom::class_px(11.));
    let hovered = signal(None::<u32>);
    let mut chart = plot()
        .data(rows)
        .x_scale(Scale::Band(band))
        .y_scale(Scale::Linear { domain: Some([0., *ticks.last().unwrap_or(&1.)]), reverse: false })
        .accessibility_label(accessibility.to_owned())
        .w_full()
        .h(px(h))
        .on_hover_change(move |i: &Option<u32>| hovered.set(*i))
        .child(grid().y(ticks.clone()).stroke_color(theme().border).stroke_width(px(1.0)))
        // the labels sit outside the plot (the wrapper's padding): they never cover a bar
        .child(plot_axis().placement(AxisPlacement::Left).label_placement(AxisLabelPlacement::Outside)
            .tick_values(ticks).format(TickFormat::from_fn(|v, _| fmt::compact(v).into())).label_class(label_class.clone()))
        .child(plot_axis().placement(AxisPlacement::Bottom).label_placement(AxisLabelPlacement::Outside)
            .tick_values(shown).format(TickFormat::from_fn(move |v, _| labels.get(v as usize).cloned().unwrap_or_default().into()))
            .label_class(label_class));
    let last = series.len() - 1;
    for (k, (key, _, color)) in series.iter().enumerate() {
        let mut b = bar().value(RowAccessor::key(*key)).stack("s").fill_color(*color);
        if k == last {
            b = b.corner_radii(top);
        }
        chart = chart.child(b);
    }
    view()
        .gap(px(6.0))
        .child(ui::caption(move || -> SharedString { readout(hovered.get().map(|i| i as usize)).into() }).tabular_nums())
        .child(view().pl(px(40.0)).pb(px(22.0)).child(chart))
}

/// Spending per month: the selected month in full color.
fn spend_chart(window: &[Value], sel: usize) -> View {
    let labels: Vec<String> = window.iter().map(|t| short_month(month_of(t))).collect();
    let v: Vec<f64> = window.iter().map(|t| num(t, "spend")).collect();
    let on: Vec<f64> = v.iter().enumerate().map(|(i, x)| if i == sel { *x } else { 0. }).collect();
    let off: Vec<f64> = v.iter().enumerate().map(|(i, x)| if i == sel { 0. } else { *x }).collect();
    let names: Vec<String> = window.iter().map(|t| fmt::month_label(month_of(t))).collect();
    let sel_name = names.get(sel).cloned().unwrap_or_default();
    let sel_v = v.get(sel).copied().unwrap_or(0.);
    let chart = stacked_bars(labels, vec![("off", off, theme().primary.opacity(0.35)), ("on", on, theme().primary)], 220., "Spending per month",
        move |i| match i {
            Some(i) => format!("{} · {}", names.get(i).cloned().unwrap_or_default(), fmt::money(v.get(i).copied().unwrap_or(0.))),
            None => format!("{sel_name} · {}", fmt::money(sel_v)),
        });
    view().gap(px(8.0))
        .child(ui::section_info("Spending per month", "12 months · selected month highlighted",
            "Spending each month: card and bank outflows that count as spending, your share of shared bills. Moves between your own accounts, investing and card-bill payments are left out."))
        .child(ui::card().child(chart))
}

/// "Sep" (the axis); the year when it is January.
fn short_month(ym: &str) -> String {
    let l = fmt::month_label(ym);
    if ym.ends_with("-01") { l } else { l.split_whitespace().next().unwrap_or("").to_string() }
}

/// A category: its tile, name and amount, a bar of its share of the biggest.
fn bar_row(c: &str, v: f64, max: f64) -> View {
    let frac = if max > 0. { (v / max).clamp(0., 1.) as f32 } else { 0. };
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(8.0))
        .py(px(5.0))
        .rounded(crate::ui::r(7.0))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(theme().accent))
        .child(category::tile(c, 24.0))
        .child(view().flex_1().min_w(px(0.0)).gap(px(4.0))
            .child(view().flex_row().justify_between().gap(px(8.0))
                .child(text(c.to_owned()).text_size(px(ts::BODY)).number_of_lines(1u32).flex_1().min_w(px(0.0)))
                .child(text(fmt::money(v)).text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32)))
            .child(view().h(px(4.0)).w_full().rounded_full().bg(theme().muted)
                .child(view().h_full().rounded_full().bg(ui::tok("chart-1")).w(relative(frac)))))
}

/// One of the month's biggest outflows.
fn big_row(e: &Entry) -> View {
    let mine = drill::my_hkd(e).unwrap_or(e.amount);
    let cat = if e.share < 1. { format!("{} · your {:.0}%", e.category, e.share * 100.) } else { e.category.clone() };
    view()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .px(px(8.0))
        .py(px(5.0))
        .rounded(crate::ui::r(7.0))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(theme().accent))
        .child(ui::caption(e.date.get(5..).unwrap_or("").to_string()).w(px(40.0)).tabular_nums())
        .child(logo::tile(logo::for_entry(e), 26.0))
        .child(view().flex_1().min_w(px(0.0)).gap(px(1.0))
            .child(text(e.description.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(view().flex_row().items_center().gap(px(5.0))
                .child(crate::icon::icon(&category::icon(&e.category), 11.0).text_color(theme().muted_foreground))
                .child(ui::caption(cat))))
        .child(text(fmt::signed_money(-mine.abs())).text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32).text_color(ui::money_out()))
}

/// Fixed vs variable: the committed part of each month (rent, loans, bills,
/// subscriptions, steady recurring charges) under everything else, three
/// tiles for the selected month, and the commitments themselves -- active
/// ones first, ended ones (not seen for a month's cadence) folded away.
fn fixed_section(f: &Figures, window: &[Value], done: &[&Value], month: &str) -> View {
    let labels: Vec<String> = window.iter().map(|t| short_month(month_of(t))).collect();
    let sel = window.iter().position(|m| month_of(m) == month);
    let split = |key: &str, on: bool| -> Vec<f64> {
        window.iter().enumerate().map(|(i, m)| if (Some(i) == sel) == on { num(m, key) } else { 0. }).collect()
    };
    let (fixed_c, var_c) = (ui::tok("chart-2"), theme().primary.opacity(0.45));
    let names: Vec<String> = window.iter().map(|t| fmt::month_label(month_of(t))).collect();
    let fv: Vec<(f64, f64)> = window.iter().map(|m| (num(m, "fixed"), num(m, "variable"))).collect();
    let tip = move |i: usize| {
        let (f, v) = fv.get(i).copied().unwrap_or((0., 0.));
        format!("{} · fixed {} · variable {} · fixed share {:.0}%", names.get(i).cloned().unwrap_or_default(), fmt::money(f), fmt::money(v),
            if f + v > 0. { f / (f + v) * 100. } else { 0. })
    };
    let sel_ix = sel.unwrap_or(0);
    let chart = stacked_bars(labels, vec![
        ("f_off", split("fixed", false), fixed_c.opacity(0.6)),
        ("v_off", split("variable", false), var_c.opacity(0.6)),
        ("f_on", split("fixed", true), fixed_c),
        ("v_on", split("variable", true), var_c),
    ], 160., "Fixed and variable spending per month", move |i| tip(i.unwrap_or(sel_ix)));

    let (fx, vr) = window.iter().find(|m| month_of(m) == month).map(|m| (num(m, "fixed"), num(m, "variable"))).unwrap_or((0., 0.));
    let recent: Vec<_> = done.iter().rev().take(6).collect();
    let avg_fixed = if recent.is_empty() { 0. } else { recent.iter().map(|m| num(m, "fixed")).sum::<f64>() / recent.len() as f64 };
    let tiles = view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::new("Fixed", fmt::money(fx)).sub(fmt::month_label(month)).min_w(200.).render())
        .child(Tile::new("Fixed, 6-month average", fmt::money(avg_fixed)).sub("completed months").min_w(200.).render())
        .child(Tile::new("Fixed share", if fx + vr > 0. { format!("{:.0}%", fx / (fx + vr) * 100.) } else { "—".into() })
            .sub(format!("variable {}", fmt::money(vr))).min_w(200.).render());

    let active_total: f64 = f.active.iter().map(|r| r.2).sum();
    let mut list = view();
    for (name, cat, avg, last) in &f.active {
        list = list.child(view().flex_row().items_center().gap(px(10.0)).py(px(6.0)).border_b_1().border_color(theme().border)
            .child(logo::tile(logo::for_text(name), 22.0))
            .child(text(name.clone()).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(category::label(cat).w(px(150.0)))
            .child(ui::caption(format!("last {}", last.get(5..).unwrap_or(""))).w(px(80.0)).tabular_nums())
            .child(text(format!("{}/mo", fmt::money(*avg))).w(px(110.0)).text_right().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32)));
    }
    if f.active.is_empty() {
        list = list.child(ui::caption("No active fixed commitments found"));
    }
    if !f.ended.is_empty() {
        let names: Vec<&str> = f.ended.iter().take(6).map(|r| r.0.as_str()).collect();
        list = list.child(ui::caption_wrap(format!("Ended: {}{}", names.join(" · "), if f.ended.len() > 6 { " …" } else { "" })).pt(px(8.0)));
    }

    view()
        .gap(px(sp::M))
        .child(ui::section_info("Fixed vs variable", "committed before the month starts vs everything else",
            "Fixed is what the month owes before it starts: rent, loans, bills, subscriptions and other steady recurring charges (the server's fixed merchants). Variable is everything else."))
        .child(tiles)
        .child(ui::card().gap(px(8.0))
            .child(view().flex_row().gap(px(sp::M)).child(ui::legend(fixed_c, "fixed")).child(ui::legend(var_c, "variable")))
            .child(chart))
        .child(ui::card()
            .child(view().flex_row().justify_between().pb(px(4.0))
                .child(ui::title("Active commitments"))
                .child(ui::caption(format!("≈ {}/mo", fmt::money(active_total))).tabular_nums()))
            .child(list))
}

/// Month-by-month and trailing-average tables (completed months). They
/// scroll sideways when narrow instead of squeezing the figures.
fn summary_tables(done: &[&Value], selected: &str) -> View {
    let invested = |m: &Value| num(m, "invested") + num(m, "invested_crypto");
    let rate = |inc: f64, sp: f64| if inc > 0. { format!("{:.0}%", (inc - sp) / inc * 100.) } else { "—".into() };
    const W: [f32; 8] = [86., 104., 104., 92., 96., 108., 64., 104.];
    let cell = |i: usize, txt: String, color: Option<AdaptiveColor>| {
        let t = text(txt).w(px(W[i])).flex_shrink_0().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32);
        if i > 0 { t.text_right() } else { t }
            .text_color(color.unwrap_or(theme().foreground))
    };
    let head = |cols: [&'static str; 8]| {
        view().flex_row().gap(px(8.0)).py(px(6.0)).px(px(6.0)).border_b_1().border_color(theme().border)
            .children(cols.into_iter().enumerate().map(|(i, c)| cell(i, c.to_string(), Some(theme().muted_foreground)).text_size(px(ts::CAPTION))))
    };
    let row = |label: String, inc: f64, sp: f64, fx: f64, vr: f64, inv: f64, highlight: bool| {
        let net = inc - sp;
        view().flex_row().gap(px(8.0)).py(px(5.0)).px(px(6.0)).rounded(crate::ui::r(5.0))
            .bg(if highlight { theme().accent } else { theme().accent.opacity(0.0) })
            .child(cell(0, label, None))
            .child(cell(1, fmt::int(inc), Some(ui::money_in())))
            .child(cell(2, fmt::int(sp), Some(ui::money_out())))
            .child(cell(3, fmt::int(fx), None))
            .child(cell(4, fmt::int(vr), None))
            .child(cell(5, signed_int(net), Some(ui::signed_color(net))))
            .child(cell(6, rate(inc, sp), None))
            .child(cell(7, fmt::int(inv), None))
    };
    let monthly = view()
        .child(head(["Month", "Income", "Spending", "Fixed", "Variable", "Saved", "Rate", "Invested"]))
        .children(done.iter().rev().take(12).map(|m| {
            row(fmt::month_label(month_of(m)), num(m, "income"), num(m, "spend"), num(m, "fixed"), num(m, "variable"), invested(m), month_of(m) == selected)
        }));
    let windows: [(usize, &str); 6] = [(1, "1 month"), (3, "3 months"), (6, "6 months"), (12, "1 year"), (24, "2 years"), (0, "all")];
    let averages = view()
        .child(head(["Window", "Income", "Spending", "Fixed", "Variable", "Saved", "Rate", "Invested"]))
        .children(windows.into_iter().filter(|(w, _)| *w <= done.len()).map(|(w, label)| {
            let win: Vec<_> = if w == 0 { done.iter().collect() } else { done.iter().rev().take(w).collect() };
            let k = win.len().max(1) as f64;
            let avg = |f: &dyn Fn(&Value) -> f64| win.iter().map(|m| f(m)).sum::<f64>() / k;
            let label = if w == 0 { format!("all ({} mo)", win.len()) } else { label.to_string() };
            row(label, avg(&|m| num(m, "income")), avg(&|m| num(m, "spend")), avg(&|m| num(m, "fixed")), avg(&|m| num(m, "variable")), avg(&|m| invested(m)), false)
        }));
    let wide = |body: View| scroll().horizontal().child(body.min_w(px(W.iter().sum::<f32>() + 7. * 8. + 12.)));
    view()
        .gap(px(sp::M))
        .child(ui::section_info("Month by month", &format!("last 12 completed months, {}", fmt::sym()),
            "Income and spending exclude moves between your own accounts, investing and card-bill payments. Saved = income − spending; Rate = saved ÷ income. Invested = money sent to funds, the broker and crypto that month."))
        .child(ui::card().p(px(10.0)).child(wide(monthly)))
        .child(ui::section_info("Averages", "per month, over trailing windows of completed months",
            "Read it like a yield curve: the top rows are your recent pace, the bottom ones the long run. Saved above Invested means cash is piling up; the reverse means you are investing earlier savings."))
        .child(ui::card().p(px(10.0)).child(wide(averages)))
}

/// "+12,345" / "−1,234" (no currency symbol: the table's head says it).
fn signed_int(v: f64) -> String {
    if fmt::private() {
        return fmt::int(v);
    }
    format!("{}{}", if v >= 0. { "+" } else { "−" }, fmt::int(v.abs()))
}

/// Where the month's money went: income sources → Income → spending by
/// category, invested, kept as cash. Spending more than came in shows as a
/// "From savings" source, so the picture always balances.
fn flow_section(trend: &[Value], ledger: &Ledger, month: &str, pass: &dyn Fn(usize, &Entry) -> bool) -> Option<View> {
    const TOP: usize = 6;
    // flows smaller than this share of the month are grouped, so labels never pile up
    const MIN_SHARE: f64 = 0.03;
    let (income, spend) = drill::month_flows_where(ledger, month, pass);
    let group = |rows: Vec<(String, f64)>, total: f64, other: &str| -> Vec<(String, f64)> {
        let (mut keep, mut rest, mut n) = (Vec::new(), 0., 0);
        for (i, (c, v)) in rows.into_iter().enumerate() {
            if i < TOP && v >= total * MIN_SHARE { keep.push((c, v)) } else { rest += v; n += 1 }
        }
        if rest > 0.5 {
            keep.push((format!("{other} ({n})"), rest));
        }
        keep
    };
    let invested = trend.iter().find(|m| month_of(m) == month).map(|m| num(m, "invested") + num(m, "invested_crypto")).unwrap_or(0.).max(0.);
    let total_in: f64 = income.iter().map(|x| x.1).sum();
    let total_out: f64 = spend.iter().map(|x| x.1).sum();
    if total_in <= 0. && total_out <= 0. {
        return None;
    }
    let kept = total_in - total_out - invested;
    let scale = total_in.max(total_out + invested);
    let income = group(income, scale, "Other income");
    let spend = group(spend, scale, "Other spending");

    // (name, value, color token)
    let palette = ["chart-1", "chart-2", "chart-3", "chart-4", "chart-5"];
    let mut nodes: Vec<(String, f64, &'static str)> = Vec::new();
    let mut links: Vec<(usize, usize, f64)> = Vec::new();
    for (cat, v) in &income {
        nodes.push((cat.clone(), *v, "money-in"));
    }
    if kept < 0. {
        nodes.push(("From savings".into(), -kept, "warning"));
    }
    let hub = nodes.len();
    nodes.push(("Income".into(), total_in + (-kept).max(0.), "foreground/70"));
    for i in 0..hub {
        links.push((i, hub, nodes[i].1));
    }
    let mut push_out = |name: String, v: f64, color: &'static str| {
        if v > 0.5 {
            nodes.push((name, v, color));
            links.push((hub, nodes.len() - 1, v));
        }
    };
    for (k, (cat, v)) in spend.iter().enumerate() {
        let color = if cat.starts_with("Other spending") { "muted-foreground" } else { palette[k % palette.len()] };
        push_out(cat.clone(), *v, color);
    }
    push_out("Invested".into(), invested, "primary");
    push_out("Kept as cash".into(), kept, "money-in/60");

    let n = nodes.len();
    let names: Vec<SharedString> = nodes.iter().map(|n| SharedString::from(n.0.clone())).collect();
    let colors: Vec<&'static str> = nodes.iter().map(|n| n.2).collect();
    let fill = colors.clone();
    let link_ends: Vec<(usize, usize)> = links.iter().map(|l| (l.0, l.1)).collect();
    // a ribbon fades from its source's color to its target's
    let base = |c: &str| c.split('/').next().unwrap_or(c).to_string();
    let ribbons: Vec<String> = link_ends.iter().map(|(a, b)| format!("bg-linear-to-r from-{}/30 to-{}/30", base(colors[*a]), base(colors[*b]))).collect();
    let chart = plot()
        .data(Rows::from_columns(n, [("v".into(), nodes.iter().map(|n| n.1).collect())]))
        .accessibility_label(format!("Where the money went in {}", fmt::month_label(month)))
        .w_full()
        .h(px(360.0))
        .child(sankey()
            .links(SankeyLinks::new(links))
            .node_width(px(10.0))
            .node_padding(px(12.0))
            .node_corner_radius(px(2.0))
            .hover_dim(Percentage(0.6))
            .node_class(RowClass::from_fn(move |i| format!("fill-{}", fill.get(i).copied().unwrap_or("muted-foreground")).into()))
            .link_background_class(SankeyLinkClass::from(RowClass::from_fn(move |i| ribbons.get(i).cloned().unwrap_or_default().into())))
            .node_label(RowText::from_fn(move |i| names.get(i).cloned().unwrap_or_default()))
            .value_label(SankeyValueLabel::from_fn(|_, v| fmt::compact(v).into()))
            .node_label_class(format!("px-2 text-{} text-muted-foreground max-w-{} truncate", crate::zoom::class_px(12.), crate::zoom::class_px(140.)))
            .value_label_class("text-foreground font-medium"));
    let caption = format!("{} in · {} spent · {} invested · {} {}", fmt::compact(total_in), fmt::compact(total_out), fmt::compact(invested),
        if kept >= 0. { "kept" } else { "drawn from savings" }, fmt::compact(kept.abs()));
    Some(view().gap(px(8.0))
        .child(ui::section_info("Where the money went", &format!("{} · {caption}", fmt::month_label(month)),
            "Income by source flows into one pot, then out to spending by category (your share of shared bills), to investing (funds, broker, crypto), and what stayed as cash. When spending and investing exceed income, the difference comes from savings and appears as a source on the left. Transfers between your own accounts are left out."))
        // the labels sit outside the outer columns: room for them
        .child(ui::card().child(view().px(px(150.0)).child(chart))))
}

#[cfg(test)]
mod tests {
    use super::step_month;

    #[test]
    fn steps_clamp() {
        let ms: Vec<String> = ["2026-07", "2026-08", "2026-09"].iter().map(|s| s.to_string()).collect();
        assert_eq!(step_month(&ms, "2026-08", -1).as_deref(), Some("2026-07"));
        assert_eq!(step_month(&ms, "2026-07", -1).as_deref(), Some("2026-07"));
        assert_eq!(step_month(&ms, "2026-09", 1).as_deref(), Some("2026-09"));
        assert_eq!(step_month(&ms, "2025-01", 1), None);
    }
}
