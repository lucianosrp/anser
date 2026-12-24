//! Cash flow, as desktop/app/src/pages/cashflow.rs: a calendar of what's
//! expected to come in and go out, this month or next. The recurring series
//! `anser_core::recurring` detects are projected forward (pay, the card
//! bill, the loan, subscriptions); commitments the data can't show yet (a
//! new lease) are the user's own entries, kept with the calendar settings
//! (`store::Calendar`). Under the grid: the projected cash balance day by
//! day against the low-balance threshold, and the next 30 days as a list.
//! A charge opens its latest row's detail sheet.

use std::rc::Rc;

use chrono::{Datelike, Duration, NaiveDate};
use anser_core::Bundle;
use anser_core::recurring::{self, Manual, Origin, Planned};
use nsh_base::{
    plot::{AxisLabelPlacement, AxisPlacement, Curve, Scale, TickFormat, grid, line, plot, plot_axis},
    theme,
};
use nsh_core::{
    element::{RowAccessor, Rows, input},
    prelude::*,
};

use super::projection::nice_ticks;
use super::transactions::{self, Txn};
use crate::store::{self, Calendar, Store};
use crate::ui::{self, Btn, Tile, sp, ts};
use crate::zoom::px;
use crate::{fmt, logo};

/// A payment at least this big (in the base currency, HKD-named in the
/// core) is "the next big payment" on Overview.
pub const BIG_PAYMENT: f64 = 2_000.;
/// Days listed under the grid, and on the Overview tile.
pub const HORIZON_DAYS: i64 = 30;
/// Items shown in one day cell before "+N more".
const PER_CELL: usize = 3;

const HEADER: &str = "# anser cash-flow calendar (edited by the app; hand edits are fine).\n\
# low_balance: flag days the projected cash dips under this.\n\
# accounts: by_source keys the balance follows, e.g. [\"my_bank\"]; empty = all bank cash.\n\
# [[entry]]: label, amount (negative = out), day, from/until (\"YYYY-MM\"),\n\
#   every (\"monthly\" or \"once\"), category (the entry steps aside once an active\n\
#   detected series of that category exists), account (a by_source key).\n\n";

/// The add-a-commitment form's fields, as typed.
#[derive(Clone, Default, PartialEq)]
struct Draft {
    label: String,
    amount: String,
    day: String,
    from: String,
    until: String,
    category: String,
}

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Cf {
    /// the calendar settings (loaded with the copy, edited here)
    pub cal: Signal<Calendar>,
    /// 0 = this month, 1 = next month
    month: Signal<i32>,
    form_open: Signal<bool>,
    money_in: Signal<bool>,
    draft: Signal<Draft>,
    /// the threshold field, as typed
    low: Signal<String>,
    /// (sent to the server, what was done or what is wrong)
    note: Signal<Option<(bool, String)>>,
}

impl Cf {
    pub fn new() -> Self {
        Cf {
            cal: signal(Calendar::default()),
            // dev/screenshot aids, as in the GPUI app
            month: signal(if std::env::var("ANSER_DESKTOP_CASHFLOW_MONTH").is_ok_and(|v| v == "next") { 1 } else { 0 }),
            form_open: signal(std::env::var_os("ANSER_DESKTOP_CASHFLOW_FORM").is_some()),
            money_in: signal(false),
            draft: signal(Draft::default()),
            low: signal(String::new()),
            note: signal(None),
        }
    }

    /// The copy loaded: its calendar settings.
    pub fn load(self, cal: Calendar) {
        self.low.set(format!("{:.0}", cal.low_balance));
        self.cal.set(cal);
    }

    /// Change the calendar and keep it; `what` opens the note.
    fn change(self, what: String, edit: impl FnOnce(&mut Calendar)) {
        let mut cal = self.cal.get_untracked();
        edit(&mut cal);
        self.note.set(Some(match save(&cal) {
            Ok(None) => (true, format!("{what}.")),
            Ok(Some(place)) => (false, format!("{what}. Saved to {place}.")),
            Err(e) => (false, format!("Could not save: {e:#}")),
        }));
        self.cal.set(cal);
    }

    fn set_low(self) {
        match super::budgets::parse_amount(&self.low.get_untracked()) {
            Some(v) => self.change(format!("Threshold set to {}", fmt::money(v)), |c| c.low_balance = v),
            None => self.note.set(Some((false, format!("The threshold must be a number of {}", fmt::sym())))),
        }
    }

    fn add(self) {
        let d = self.draft.get_untracked();
        let amount = super::budgets::parse_amount(&d.amount);
        let day = d.day.trim().parse::<u32>().ok().filter(|d| (1..=31).contains(d));
        let ym = |s: &str| -> Result<Option<String>, ()> {
            let s = s.trim();
            if s.is_empty() {
                return Ok(None);
            }
            NaiveDate::parse_from_str(&format!("{s}-01"), "%Y-%m-%d").map(|_| Some(s.to_owned())).map_err(|_| ())
        };
        let (from, until) = (ym(&d.from), ym(&d.until));
        let label = d.label.trim().to_owned();
        let err = if label.is_empty() {
            Some("Give it a label")
        } else if amount.is_none() {
            Some("The amount must be a positive number (choose in or out with the switch)")
        } else if day.is_none() {
            Some("The day must be 1–31")
        } else if from.is_err() || until.is_err() {
            Some("Months are YYYY-MM, e.g. 2026-12")
        } else {
            None
        };
        if let Some(e) = err {
            self.note.set(Some((false, e.into())));
            return;
        }
        let sign = if self.money_in.get_untracked() { 1. } else { -1. };
        let category = d.category.trim().to_owned();
        let entry = Manual {
            label: label.clone(),
            amount: amount.unwrap_or(0.) * sign,
            day: day.unwrap_or(1),
            from: from.unwrap_or(None),
            until: until.unwrap_or(None),
            every: None,
            category: (!category.is_empty()).then_some(category),
            account: None,
        };
        self.draft.set(Draft::default());
        self.form_open.set(false);
        self.change(format!("Added \u{201c}{label}\u{201d}"), |c| c.entries.push(entry));
    }

    fn remove(self, i: usize) {
        let Some(label) = self.cal.with_untracked(|c| c.entries.get(i).map(|m| m.label.clone())) else { return };
        self.change(format!("Removed \u{201c}{label}\u{201d}"), |c| {
            c.entries.remove(i);
        });
    }
}

impl Default for Cf {
    fn default() -> Self {
        Self::new()
    }
}

/// To the server when it keeps settings, else calendar.toml. Says where;
/// None: the server.
fn save(cal: &Calendar) -> anyhow::Result<Option<String>> {
    let file = store::setting_file("ANSER_DESKTOP_CALENDAR", store::calendar_path());
    store::keep_setting("calendar", serde_json::to_value(cal)?, file, || Ok(format!("{HEADER}{}", toml::to_string(cal)?)))
}

/// Cash today: all bank balances, or the followed accounts'.
fn cash_today(b: &Bundle, cal: &Calendar) -> f64 {
    if cal.accounts.is_empty() {
        return b.f64(&["net_worth", "banks_hkd"]).unwrap_or(0.);
    }
    b.arr(&["net_worth", "by_source"]).iter()
        .filter(|s| s.get("key").and_then(|k| k.as_str()).is_some_and(|k| cal.accounts.iter().any(|a| a == k)))
        .filter_map(|s| s.get("hkd_value").and_then(|v| v.as_f64()))
        .sum()
}

/// One thing on a day: expected, or (earlier this month) already paid.
struct Item {
    date: NaiveDate,
    label: String,
    cash: f64,
    /// moved with the card bill, not on the day
    on_card: bool,
    estimate: bool,
    done: bool,
    /// a ledger row for the detail sheet
    row: Option<usize>,
}

pub fn render(s: &Rc<Store>, cf: Cf, txn: Txn) -> Vec<AnyElement> {
    let st = s.clone();
    let body = dynamic(move || {
        let (cal, month, form_open, note) = (cf.cal.get(), cf.month.get(), cf.form_open.get(), cf.note.get());
        page(&st, &cal, month, form_open, note, cf, txn)
    });
    vec![view().gap(px(sp::SECTION)).child(body).into_element(), transactions::detail(s, txn).into_element()]
}

fn page(s: &Store, cal: &Calendar, month: i32, form_open: bool, note: Option<(bool, String)>, cf: Cf, txn: Txn) -> Vec<AnyElement> {
    let today = store::today();
    let start = recurring::add_months(today, month, 1);
    let end = recurring::add_months(start, 1, 1) - Duration::days(1);
    let horizon = today + Duration::days(HORIZON_DAYS);
    let series = &s.series;

    // what's expected from today to the later of the month's end and the horizon
    let plan = cal.filter(recurring::plan(series, &cal.entries, today, end.max(horizon)));
    let cash = cash_today(&s.bundle, cal);
    let path = recurring::balance_path(cash, &plan, today, end);
    let low = cal.low_balance;
    let in_view: Vec<(NaiveDate, f64)> = path.iter().filter(|(d, _)| *d >= start).copied().collect();
    let low_point = in_view.iter().min_by(|a, b| a.1.total_cmp(&b.1)).copied();
    let first_dip = in_view.iter().find(|(_, v)| *v < low).map(|(d, _)| *d);
    let bal_on = |d: NaiveDate| path.iter().find(|(x, _)| *x == d).map(|x| x.1);

    // ---- the items of each day ----
    let row_of = |o: &Origin| match o {
        Origin::Series(i) => series.get(*i).and_then(|s| s.rows.first().copied()),
        Origin::Manual(_) => None,
    };
    let mut items: Vec<Item> = plan.iter().filter(|p| p.date >= start && p.date <= end).map(|p| Item {
        date: p.date, label: p.label.clone(), cash: p.cash_hkd, on_card: !p.affects_cash, estimate: p.estimate, done: false,
        row: row_of(&p.origin),
    }).collect();
    // earlier this month: the recurring payments that already happened
    for x in series {
        for &r in &x.rows {
            let e = &s.ledger.entries[r];
            let Some(d) = recurring::day(&e.date) else { continue };
            if d >= start && d < today && d <= end {
                items.push(Item { date: d, label: x.name.clone(), cash: e.hkd.unwrap_or(0.), on_card: x.on_card(), estimate: false, done: true, row: Some(r) });
            }
        }
    }
    items.sort_by(|a, b| a.date.cmp(&b.date).then(b.cash.abs().total_cmp(&a.cash.abs())));
    let ahead = || items.iter().filter(|i| !i.on_card && !i.done);
    let exp_out: f64 = ahead().filter(|i| i.cash < 0.).map(|i| -i.cash).sum();
    let exp_in: f64 = ahead().filter(|i| i.cash > 0.).map(|i| i.cash).sum();

    let mut out: Vec<AnyElement> = Vec::new();

    // ---- header: month switch, threshold ----
    let this = format!("This month · {}", recurring::add_months(today, 0, 1).format("%b"));
    let next = format!("Next month · {}", recurring::add_months(today, 1, 1).format("%b"));
    out.push(view().flex_row().flex_wrap().justify_between().items_center().gap(px(12.0))
        .child(ui::segmented(&[(this.as_str(), 0), (next.as_str(), 1)], month, move |m| cf.month.set(m)))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::caption(format!("Flag days under {}", fmt::sym())))
            .child(field(cf.low, "50000", 110.0, move |v| cf.low.set(v), move || cf.set_low()))
            .child(ui::button("Set", None, Btn::Ghost, move || cf.set_low())))
        .into_element());

    // ---- tiles ----
    let mut low_tile = Tile::explained("Low point",
        "The lowest projected end-of-day balance in the month: today's cash plus everything expected until then. Amounts that vary (pay, the card bill) use the median of recent months.",
        low_point.map(|(_, v)| fmt::money(v)).unwrap_or_else(|| "—".into()))
        .sub(low_point.map(|(d, _)| format!("on {}", d.format("%-d %b"))).unwrap_or_default());
    if first_dip.is_some() {
        low_tile = low_tile.tone(ui::tok("warning"));
    }
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::explained("Expected out",
            "Recurring charges paid from a bank account, the card bill, and your own entries, from today to the end of the month. Card charges ride on the card bill, so they're listed but not counted twice.",
            fmt::outflow(exp_out)).sub(if month == 0 { format!("{} · from today", start.format("%b")) } else { format!("all of {}", start.format("%B")) }).tone(ui::money_out()).min_w(200.).render())
        .child(Tile::new("Expected in", fmt::inflow(exp_in)).sub("pay and repayments").tone(ui::money_in()).min_w(200.).render())
        .child(low_tile.min_w(200.).render())
        .child(Tile::new("Cash today", fmt::money(cash))
            .sub(if cal.accounts.is_empty() { "all bank accounts".into() } else { cal.accounts.join(", ") }).min_w(200.).render())
        .into_element());

    // ---- the grid ----
    let first_col = start.weekday().num_days_from_monday() as i64;
    let weeks = (first_col + end.day() as i64 + 6) / 7;
    let mut grid_v = view().gap(px(4.0)).child(view().flex_row().gap(px(4.0)).children(["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
        .map(|d| view().flex_1().basis(px(0.0)).min_w(px(0.0)).px(px(4.0)).child(ui::caption(d)))));
    for w in 0..weeks {
        let mut week = view().flex_row().gap(px(4.0)).items_stretch();
        for c in 0..7 {
            let k = w * 7 + c - first_col;
            let d = start + Duration::days(k);
            // equal slots: a cell's padding and border never widen its column
            let slot = view().flex_1().basis(px(0.0)).min_w(px(0.0));
            week = week.child(if k < 0 || d > end {
                slot
            } else {
                let todays: Vec<&Item> = items.iter().filter(|i| i.date == d).collect();
                let dip = d >= today && bal_on(d).is_some_and(|b| b < low);
                slot.child(day_cell(d, today, dip, &todays, txn))
            });
        }
        grid_v = grid_v.child(week);
    }
    let legend = view().flex_row().flex_wrap().gap(px(16.0))
        .child(ui::legend(ui::money_out(), "out"))
        .child(ui::legend(ui::money_in(), "in"))
        .child(ui::legend(theme().muted_foreground, "on the card (paid with the card bill)"))
        .child(ui::legend(ui::tok("warning"), &format!("projected under {}", fmt::money(low))));
    out.push(ui::card().gap(px(10.0)).child(grid_v).child(legend).into_element());

    // ---- projected cash ----
    let caption = match (first_dip, low_point) {
        (Some(d), _) => format!("under {} from {}", fmt::compact(low), d.format("%-d %b")),
        (None, Some((d, v))) => format!("lowest {} on {} · stays above {}", fmt::compact(v), d.format("%-d %b"), fmt::compact(low)),
        _ => String::new(),
    };
    out.push(view().gap(px(8.0))
        .child(ui::section_info("Projected cash", &format!("{} · {caption}", start.format("%B %Y")),
            "Today's cash plus everything expected, day by day, to the end of the month. The line across is the threshold, drawn when the balance comes near it."))
        .child(ui::card().child(balance_chart(&in_view, low, low_point.is_some_and(|(_, v)| v < low * 1.5))))
        .into_element());

    // ---- the next 30 days, and your entries ----
    let upcoming: Vec<&Planned> = plan.iter().filter(|p| p.date <= horizon).collect();
    let list = if upcoming.is_empty() {
        ui::card().child(ui::caption("Nothing expected in the next 30 days."))
    } else {
        ui::card().p(px(6.0)).gap(px(0.0)).children(upcoming.iter().map(|p| upcoming_row(p, s, row_of(&p.origin), txn)))
    };
    out.push(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
        .child(view().flex_1().flex_grow(1.4).min_w(px(340.0)).gap(px(8.0))
            .child(ui::section_info("Next 30 days", "expected, from today",
                "What the calendar expects from today: recurring charges, the card bill, pay and your own entries. ≈ marks an amount that varies (the median of recent months)."))
            .child(list))
        .child(view().flex_1().min_w(px(300.0)).gap(px(8.0))
            .child(ui::section_info("Your entries", "commitments not in the data yet",
                "An entry with a category steps aside once a matching recurring charge shows up in the data, so it never counts twice."))
            .child(entries(cal, series, form_open, note, cf)))
        .into_element());
    out
}

/// One day of the grid: the date, a "low" mark, up to PER_CELL items.
fn day_cell(d: NaiveDate, today: NaiveDate, dip: bool, todays: &[&Item], txn: Txn) -> View {
    let past = d < today;
    let is_today = d == today;
    let more = todays.len().saturating_sub(PER_CELL);
    let warn = ui::tok("warning");
    view()
        .w_full()
        .h_full()
        .min_h(px(86.0))
        .p(px(5.0))
        .gap(px(3.0))
        .rounded(ui::r(6.0))
        .border_1()
        .border_color(if is_today { theme().primary } else { theme().border })
        .bg(if dip { warn.opacity(0.12) } else if past { theme().background.opacity(0.0) } else { theme().secondary })
        .when(past, |e| e.opacity(0.6))
        .child(view().flex_row().justify_between()
            .child(text(d.day().to_string()).text_size(px(ts::EYEBROW))
                .font_weight(if is_today { FontWeight::BOLD } else { FontWeight::NORMAL })
                .text_color(if is_today { theme().primary } else { theme().muted_foreground }))
            .when(dip, |e| e.child(text("low").text_size(px(10.0)).text_color(warn))))
        .children(todays.iter().take(PER_CELL).map(|it| {
            let color = if it.cash >= 0. { ui::money_in() } else if it.on_card { theme().muted_foreground } else { ui::money_out() };
            let amount = format!("{}{}", if it.estimate { "≈" } else { "" }, fmt::compact(it.cash.abs()));
            let row = it.row;
            view().flex_row().items_center().gap(px(4.0)).min_w(px(0.0)).rounded(ui::r(3.0))
                .when(row.is_some(), |e| e.cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent))
                    .on_press(move |_: &PressEvent| if let Some(r) = row { txn.open(r) }))
                .child(view().w(px(3.0)).h(px(12.0)).flex_shrink_0().rounded(ui::r(1.0)).bg(color))
                .child(text(it.label.clone()).flex_1().min_w(px(0.0)).text_size(px(10.5)).number_of_lines(1u32)
                    .when(it.done, |t| t.text_color(theme().muted_foreground)))
                .child(text(amount).flex_shrink_0().text_size(px(10.5)).tabular_nums().text_color(color))
        }))
        .when(more > 0, |e| e.child(text(format!("+{more} more")).text_size(px(10.0)).text_color(theme().muted_foreground)))
}

/// The projected balance from today (or the month's first day) to the
/// month's end; the threshold across when the balance comes near it.
fn balance_chart(days: &[(NaiveDate, f64)], low: f64, near: bool) -> View {
    if days.is_empty() {
        return view().child(ui::caption("Nothing to project."));
    }
    let values: Vec<f64> = days.iter().map(|(_, v)| *v).collect();
    let (lo, hi) = values.iter().fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    let (lo, hi) = if near { (lo.min(low), hi.max(low)) } else { (lo, hi) };
    let ticks = nice_ticks(lo.min(0.), hi.max(1.));
    let labels: Vec<String> = days.iter().map(|(d, _)| d.format("%a %-d %b").to_string()).collect();
    let hovered = signal(None::<u32>);
    let readout = {
        let (labels, values) = (labels.clone(), values.clone());
        move || {
            let i = hovered.get().map(|i| i as usize).unwrap_or(0);
            format!("{} · {}", labels.get(i).cloned().unwrap_or_default(), fmt::money(values.get(i).copied().unwrap_or(0.)))
        }
    };
    // ticks under the plot: the first day, each Monday, the last day
    let n = days.len();
    let wanted: Vec<usize> = days.iter().enumerate()
        .filter(|(i, (d, _))| *i == 0 || *i == n - 1 || (d.weekday() == chrono::Weekday::Mon && *i > 3 && *i + 3 < n))
        .map(|(i, _)| i).collect();
    let tick_labels: Vec<String> = days.iter().map(|(d, _)| d.format("%-d %b").to_string()).collect();
    let room = crate::charts::label_room(&tick_labels);
    let warn = ui::tok("warning");
    let draw = move |w: f32| -> AnyElement {
    let x_ticks: Vec<f64> = crate::charts::fit(&wanted, n, w, room, false).into_iter().map(|i| i as f64).collect();
    let tick_labels = tick_labels.clone();
    let chart = plot()
        .data(Rows::from_columns(n, [("v".into(), values.clone())]))
        .y(RowAccessor::key("v"))
        .y_scale(Scale::Linear { domain: Some([ticks[0], *ticks.last().unwrap_or(&1.)]), reverse: false })
        .accessibility_label("Projected cash, day by day")
        .w_full()
        .h(px(190.0))
        .stroke_width(px(2.0))
        .cross_line_class("w-px bg-primary/40")
        .dot_class("size-2 rounded-full bg-primary border-2 border-card")
        .on_hover_change(move |i: &Option<u32>| hovered.set(*i))
        .child(grid().y(ticks.clone()).stroke_color(theme().border).stroke_width(px(1.0)))
        .when(near, |p| p.child(grid().y(vec![low]).stroke_color(warn).stroke_width(px(1.5))))
        .child(plot_axis().placement(AxisPlacement::Left).label_placement(AxisLabelPlacement::Outside)
            .tick_values(ticks.clone()).format(TickFormat::from_fn(|v, _| fmt::compact(v).into()))
            .label_class(format!("text-{} text-muted-foreground", crate::zoom::class_px(11.))))
        .child(plot_axis().placement(AxisPlacement::Bottom).label_placement(AxisLabelPlacement::Outside)
            .tick_values(x_ticks).format(TickFormat::from_fn(move |v, _| tick_labels.get(v.round() as usize).cloned().unwrap_or_default().into()))
            .label_class(format!("text-{} text-muted-foreground", crate::zoom::class_px(11.))))
        // an end-of-day balance holds until the next day: steps, not a curve
        .child(line().curve(Curve::StepAfter).stroke_color(ui::tok("chart-2")));
    chart.into_element()
    };
    view().gap(px(6.0))
        .child(ui::caption(readout).tabular_nums())
        .child(view().pl(px(40.0)).pb(px(22.0)).child(crate::charts::measured(draw)))
}

/// One expected payment: date, logo, label over account · category, amount.
fn upcoming_row(p: &Planned, s: &Store, row: Option<usize>, txn: Txn) -> View {
    let color = if p.cash_hkd >= 0. { ui::money_in() } else if p.affects_cash { ui::money_out() } else { theme().muted_foreground };
    let acct = match p.origin {
        Origin::Series(i) => s.series.get(i).map(|x| x.account_label()).unwrap_or_default(),
        Origin::Manual(_) => "your entry".into(),
    };
    let meta = format!("{acct}{}{}", if p.category.is_empty() { String::new() } else { format!(" · {}", p.category) },
        if p.affects_cash { "" } else { " · paid with the card bill" });
    let amount = format!("{}{}", if p.estimate { "≈ " } else { "" }, fmt::signed_money(p.cash_hkd));
    view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .px(px(10.0))
        .py(px(6.0))
        .rounded(ui::r(6.0))
        .when(row.is_some(), |e| e.cursor(Cursor::Pointer).hover(|d| d.bg(theme().accent))
            .on_press(move |_: &PressEvent| if let Some(r) = row { txn.open(r) }))
        .child(ui::caption(p.date.format("%a %-d %b").to_string()).w(px(84.0)).flex_shrink_0())
        .child(logo::tile(logo::for_text(&p.label), 24.0))
        .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
            .child(text(p.label.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(ui::caption(meta)))
        .child(text(amount).flex_shrink_0().text_size(px(ts::BODY)).tabular_nums().text_color(color))
}

/// The user's own entries, and the form that adds one.
fn entries(cal: &Calendar, series: &[recurring::Series], form_open: bool, note: Option<(bool, String)>, cf: Cf) -> View {
    let rows = cal.entries.iter().enumerate().map(|(i, m)| {
        let when = if m.once() {
            format!("once, {} {}", m.day, m.from.clone().unwrap_or_default())
        } else {
            format!("monthly on the {}{}{}", ordinal(m.day),
                m.from.as_ref().map(|f| format!(" from {f}")).unwrap_or_default(),
                m.until.as_ref().map(|u| format!(" until {u}")).unwrap_or_default())
        };
        let when = if m.superseded(series) { format!("{when} · now found in the data, so it's skipped") } else { when };
        view().flex_row().items_center().gap(px(12.0))
            .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
                .child(text(m.label.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
                .child(ui::caption(when)))
            .child(text(fmt::signed_money(m.amount)).text_size(px(ts::BODY)).tabular_nums().text_color(ui::signed_color(m.amount)))
            .child(ui::button("", Some("x"), Btn::Ghost, move || cf.remove(i)))
    }).collect::<Vec<_>>();
    ui::card().gap(px(10.0))
        .when(rows.is_empty(), |d| d.child(ui::caption_wrap("None yet. Add what the data can't show: a new lease, a partner's share, a one-off bill.")))
        .children(rows)
        .child(if form_open {
            form(cf)
        } else {
            view().flex_row().child(ui::button("Add a commitment", Some("plus"), Btn::Ghost, move || cf.form_open.set(true)))
        })
        .map(|d| match note {
            Some((true, t)) => d.child(crate::saving::line("calendar", Some(t), None)),
            Some((false, t)) => d.child(ui::caption_wrap(t)).child(crate::saving::line("calendar", None, None)),
            None => d.child(crate::saving::line("calendar", None, None)),
        })
}

/// A text field bound to a signal; Enter submits.
fn field(sig: Signal<String>, placeholder: &str, min_w: f32, set: impl Fn(String) + 'static, submit: impl Fn() + 'static) -> View {
    view().w(px(min_w)).h(px(30.0)).px(px(8.0)).justify_center()
        .rounded(ui::r(6.0)).border_1().border_color(theme().input)
        // its one user is the threshold, a saved amount: dots in privacy mode
        .child(input().w_full().text_size(px(ts::BODY)).placeholder(placeholder.to_owned()).masked(fmt::private())
            .value(move || sig.get())
            .on_change(move |v: &str| set(v.to_owned()))
            .on_submit(move |_: &str| submit()))
}

/// A draft field: reads and writes one of the form's strings.
fn draft_field(cf: Cf, placeholder: &str, min_w: f32, get: fn(&Draft) -> &String, put: fn(&mut Draft) -> &mut String) -> View {
    view().flex_1().min_w(px(min_w)).h(px(30.0)).px(px(8.0)).justify_center()
        .rounded(ui::r(6.0)).border_1().border_color(theme().input)
        .child(input().w_full().text_size(px(ts::BODY)).placeholder(placeholder.to_owned())
            .value(move || cf.draft.with(|d| get(d).clone()))
            .on_change(move |v: &str| cf.draft.update(|d| *put(d) = v.to_owned()))
            .on_submit(move |_: &str| cf.add()))
}

fn form(cf: Cf) -> View {
    let money_in = dynamic(move || {
        ui::segmented(&[("Money out", false), ("Money in", true)], cf.money_in.get(), move |v| cf.money_in.set(v))
    });
    view().gap(px(8.0)).pt(px(10.0)).border_t_1().border_color(theme().border)
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(money_in)
            .child(draft_field(cf, "Label, e.g. Rent", 140.0, |d| &d.label, |d| &mut d.label))
            .child(draft_field(cf, &format!("Amount, {}", fmt::sym()), 100.0, |d| &d.amount, |d| &mut d.amount)))
        .child(view().flex_row().flex_wrap().gap(px(8.0))
            .child(draft_field(cf, "Day (1–31)", 70.0, |d| &d.day, |d| &mut d.day))
            .child(draft_field(cf, "From YYYY-MM", 100.0, |d| &d.from, |d| &mut d.from))
            .child(draft_field(cf, "Until YYYY-MM (optional)", 120.0, |d| &d.until, |d| &mut d.until))
            .child(draft_field(cf, "Category (optional)", 120.0, |d| &d.category, |d| &mut d.category)))
        .child(view().flex_row().gap(px(8.0))
            .child(ui::button("Add", None, Btn::Primary, move || cf.add()))
            .child(ui::button("Cancel", None, Btn::Ghost, move || cf.form_open.set(false))))
}

/// 1 -> "1st", 22 -> "22nd", 13 -> "13th"
fn ordinal(d: u32) -> String {
    let suffix = match (d % 10, d % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{d}{suffix}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn ordinals() {
        assert_eq!(super::ordinal(1), "1st");
        assert_eq!(super::ordinal(12), "12th");
        assert_eq!(super::ordinal(22), "22nd");
        assert_eq!(super::ordinal(31), "31st");
    }
}
