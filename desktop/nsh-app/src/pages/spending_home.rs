//! Spending's Home tab, as desktop/app/src/pages/spending_home.rs and
//! home_mortgage.rs: what living costs, worked out from the ledger
//! (`finance_core::home`): the lease and deposit (rent) or the mortgage and
//! equity, the headline, the breakdown by group, twelve stacked months, and
//! the bills that come back. A category row opens the table on it.
//!
//! Not here yet: the "Set up in Settings" button (Settings isn't ported:
//! set the home up in Anser).

use crate::zoom::px;
use std::rc::Rc;

use chrono::{Datelike, NaiveDate};
use finance_core::filter::{Dim, Filter};
use finance_core::home::{self, Bill, DepositStatus, HomeSetup, LeaseState, Line, LivingCosts, MORTGAGE};
use finance_core::mortgage::{self, Params, Row};
use nsh_base::theme;
use nsh_core::element::input;
use nsh_core::prelude::*;

use super::spending::stacked_bars;
use super::transactions::Txn;
use crate::store::Store;
use crate::ui::{self, Tile, sp, ts};
use crate::{category, fmt};

/// The saved home setup (Settings › Home). Dev and screenshot aids, as in
/// the GPUI app: `FINANCE_DESKTOP_HOME_DEMO=mortgage` swaps it for a
/// made-up mortgage (the demo rents), `FINANCE_DESKTOP_HOME_SETUP=empty`
/// ignores it.
pub fn setup() -> Option<HomeSetup> {
    let aid = |k: &str| std::env::var(k).ok().map(|v| v.trim().to_ascii_lowercase());
    if aid("FINANCE_DESKTOP_HOME_SETUP").as_deref() == Some("empty") {
        return None;
    }
    if aid("FINANCE_DESKTOP_HOME_DEMO").as_deref() == Some("mortgage") {
        return demo_mortgage();
    }
    finance_core::user_settings::get(home::SETTING_KEY).as_ref().and_then(HomeSetup::parse)
}

fn demo_mortgage() -> Option<HomeSetup> {
    let today = crate::store::today();
    let start = today.checked_sub_months(chrono::Months::new(26)).unwrap_or(today);
    let d = |d: NaiveDate| Some(d.format("%Y-%m-%d").to_string());
    HomeSetup::parse(&serde_json::json!({
        "mode": "mortgage",
        "mortgage": {
            "principal": 420000.0, "annual_rate_pct": 3.4, "term_months": 300, "start": d(start), "payment_day": 1,
            "lender_match": "HOMELOAN SERVICING",
            "home_value": 560000.0, "home_value_date": d(today.checked_sub_months(chrono::Months::new(2)).unwrap_or(today)),
            "overpayments": [{"date": d(start.checked_add_months(chrono::Months::new(14)).unwrap_or(start)), "amount": 10000.0}],
            "rate_changes": [{"from": d(start.checked_add_months(chrono::Months::new(18)).unwrap_or(start)), "annual_rate_pct": 3.9}],
        },
        "oneoffs": [{"kind": "stamp_duty", "amount": 14000.0, "date": d(start)}, {"kind": "legal_fee", "amount": 2200.0, "date": d(start)}],
    }))
}

pub fn render(s: &Rc<Store>, txn: Txn) -> Vec<AnyElement> {
    let ledger = &s.ledger;
    let today_d = crate::store::today();
    let today = today_d.format("%Y-%m-%d").to_string();
    let current = today.get(..7).unwrap_or("").to_string();
    let setup = setup();
    let base = fmt::base_ccy();
    let rent = setup.as_ref().and_then(|s| s.rent_in(&base));
    let is_mortgage = setup.as_ref().is_some_and(|s| s.mode == "mortgage");
    let pay = setup.as_ref().and_then(|s| s.mortgage_payment_in(&base, today_d));
    let costs = home::living_costs(ledger, &current, home::MONTHS_BACK);
    let bills = home::bills_expecting(ledger, &today, &[("Rent", rent), (home::MORTGAGE, pay)]);
    let mut out: Vec<AnyElement> = Vec::new();
    match &setup {
        None => out.push(setup_card().into_element()),
        Some(h) if h.mode == "mortgage" => out.extend(mortgage_sections(h, &costs, today_d)),
        Some(h) => {
            let cards = setup_cards(h, &costs, s, &today);
            if !cards.is_empty() {
                out.push(view().flex_row().flex_wrap().gap(px(sp::GRID)).children(cards).into_element());
            }
        }
    }
    if costs.months.is_empty() {
        out.push(ui::card().p(px(28.0)).items_center().child(ui::caption("No full month of home costs yet")).into_element());
        return out;
    }
    out.push(headline(&costs).into_element());
    out.push(breakdown(&costs, is_mortgage, txn).into_element());
    out.push(chart(&costs).into_element());
    if !bills.is_empty() {
        out.push(bills_section(&bills, rent.is_some()).into_element());
    }
    out
}

/// "Set up your home": no setup saved yet.
fn setup_card() -> View {
    ui::card().gap(px(8.0))
        .child(ui::eyebrow("Set up your home"))
        .child(ui::caption_wrap("Add your rent or mortgage to see them here: the lease and the deposit with a reminder before the lease ends, or the balance, the payoff and your equity. Set it up in Anser, Settings › Home (Settings isn't in this app yet)."))
}

fn long_day(d: &str) -> String {
    NaiveDate::parse_from_str(d, "%Y-%m-%d").map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_else(|_| d.to_string())
}

fn days(n: i64) -> String {
    format!("{n} day{}", if n == 1 { "" } else { "s" })
}

fn figure(s: String) -> Text {
    text(s).text_size(px(ts::FIGURE)).line_height(px(28.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums().number_of_lines(1u32)
}

fn half_card() -> View {
    ui::card().flex_1().min_w(px(280.0)).gap(px(6.0))
}

fn setup_ccy(s: &HomeSetup) -> String {
    s.currency.clone().filter(|c| !c.trim().is_empty()).map(|c| c.trim().to_uppercase()).unwrap_or_else(fmt::base_ccy)
}

/// The Lease and Deposit cards a rent setup gives.
fn setup_cards(h: &HomeSetup, costs: &LivingCosts, s: &Store, today: &str) -> Vec<AnyElement> {
    let ccy = setup_ccy(h);
    let mut cards = Vec::new();
    if h.mode == "rent" {
        cards.push(lease_card(h, &ccy, costs, today).into_element());
    }
    if let Some(d) = h.deposit() {
        let held: Vec<(String, String)> = s.bundle.arr(&["receivables", "deposits"]).iter()
            .filter_map(|v| Some((v.get("since")?.as_str()?.to_string(), v.get("currency")?.as_str()?.to_string())))
            .collect();
        let status = home::deposit_status(d, &ccy, &held, &s.ledger);
        cards.push(deposit_card(d, &ccy, &status).into_element());
    }
    cards
}

fn lease_card(h: &HomeSetup, ccy: &str, costs: &LivingCosts, today: &str) -> View {
    let lease = &h.rent.lease;
    let explain = "From your home setup (Settings › Home). The renewal reminder shows from 60 days before the lease ends. \
        Rent changes are read from the Rent rows: a month that differs from the last month paid. The last paid is the Rent category's latest month.";
    let (fig, sub, chip) = match lease.state(today) {
        Some(LeaseState::Active { days_left, renew }) => (
            days(days_left),
            format!("left, ends {}", long_day(lease.end.as_deref().unwrap_or(""))),
            renew.then(|| ui::chip("renewal due", ui::tok("warning"))),
        ),
        Some(LeaseState::Ended { days_ago }) => (
            "Ended".to_string(),
            format!("{} ago, on {}", days(days_ago), long_day(lease.end.as_deref().unwrap_or(""))),
            Some(ui::chip("ended", ui::money_out())),
        ),
        None => ("No end date".to_string(), "add the lease's dates in Settings › Home".to_string(), None),
    };
    let rent = costs.housing.iter().find(|l| l.category == "Rent");
    let last = rent.and_then(|r| home::last_rent(r, &costs.months));
    let changes = rent.map(|r| home::rent_changes(r, &costs.months)).unwrap_or_default();
    let mut lines: Vec<String> = Vec::new();
    if h.rent.monthly > 0. {
        let set = format!("Rent set at {} a month", fmt::amount_in(ccy, h.rent.monthly));
        lines.push(match &last {
            Some((m, v)) => format!("{set}; last paid {} ({})", fmt::money(*v), fmt::month_label(m)),
            None => set,
        });
    } else if let Some((m, v)) = &last {
        lines.push(format!("Last rent paid {} ({})", fmt::money(*v), fmt::month_label(m)));
    }
    if rent.is_some() {
        lines.push(if changes.is_empty() {
            format!("No rent change in the last {} months", costs.months.len())
        } else {
            let shown: Vec<String> = changes.iter().rev().take(3).rev()
                .map(|c| format!("{}: {} to {}", fmt::month_label(&c.month), fmt::money(c.from), fmt::money(c.to))).collect();
            format!("Rent changed {}", shown.join("; "))
        });
    }
    let differs = ccy.eq_ignore_ascii_case(&fmt::base_ccy()) && h.rent.monthly > 0. && last.as_ref().is_some_and(|(_, v)| (v - h.rent.monthly).abs() > 1.);
    half_card()
        .child(view().h(px(18.0)).child(ui::eyebrow_info("Lease", explain)))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(figure(fig))
            .when_some(chip, |d, c| d.child(c))
            .when(differs, |d| d.child(ui::chip("rent differs from the setup", ui::tok("warning")))))
        .child(ui::caption(sub))
        .children(lines.into_iter().map(ui::caption_wrap))
}

fn deposit_card(d: &home::OneOff, ccy: &str, status: &DepositStatus) -> View {
    let explain = "From your home setup. Returned when you set a returned date, or when the bank rows show the deposit paid and since refunded (Owed to you no longer lists it). \
        A deposit that isn't in the bank rows can't be read, so it shows as held, as entered.";
    let (chip, note) = match status {
        DepositStatus::Held => (ui::chip("held", ui::tok("warning")), "Still held by the landlord".to_string()),
        DepositStatus::Returned { on: Some(on), by_setting } => (
            ui::chip(format!("returned {}", long_day(on)), ui::money_in()),
            if *by_setting { "Returned on the date in your setup".to_string() } else { "The bank rows show the refund".to_string() },
        ),
        DepositStatus::Returned { on: None, .. } => (ui::chip("returned", ui::money_in()), "The bank rows show it refunded".to_string()),
    };
    half_card()
        .child(view().h(px(18.0)).child(ui::eyebrow_info("Deposit", explain)))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0)).child(figure(fmt::amount_in(ccy, d.amount))).child(chip))
        .child(ui::caption(match d.date.as_deref().filter(|x| !x.trim().is_empty()) {
            Some(x) => format!("paid {}", long_day(x)),
            None => "no paid date in your setup".to_string(),
        }))
        .child(ui::caption_wrap(note))
}

fn pct(f: Option<f64>) -> String {
    f.map(|f| format!("{:.0}%", f * 100.)).unwrap_or_else(|| "no income".into())
}

fn headline(c: &LivingCosts) -> View {
    let (last, avg) = c.headline();
    let (share_last, share_avg) = c.income_share();
    let month = c.months.last().map(|m| fmt::month_label(m)).unwrap_or_default();
    let explain = "Housing, groceries and the other essentials (categories that are fixed or an obligation), at your share. \
        Income is what the bank and card rows of the same months brought in: pay, interest, refunds.";
    view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::explained("Cost of living", explain, fmt::money(last)).sub(format!("{month}, the last full month")).min_w(220.).render())
        .child(Tile::new("12-month average", fmt::money(avg)).sub(format!("a month, over {} months", c.months.len())).min_w(220.).render())
        .child(Tile::new("Share of income", pct(share_last)).sub(format!("average {}", pct(share_avg))).min_w(220.).render())
}

const AMOUNT_W: f32 = 110.;

/// One breakdown row: tile, name, last month, average. With `open`, a
/// press opens the table on the category.
fn row(name: &str, last: f64, avg: f64, indent: bool, strong: bool, open: Option<(Txn, String)>) -> View {
    let amount = |v: f64| text(fmt::money(v)).w(px(AMOUNT_W)).flex_shrink_0().text_right().tabular_nums().number_of_lines(1u32).text_size(px(ts::BODY));
    view()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .py(px(5.0))
        .px(px(4.0))
        .rounded(crate::ui::r(6.0))
        .child(view().flex_row().items_center().gap(px(8.0)).flex_1().min_w(px(0.0)).pl(px(if indent { sp::L } else { 0.0 }))
            .child(category::tile(name, 20.0))
            .child(text(name.to_owned()).text_size(px(ts::BODY)).number_of_lines(1u32)
                .font_weight(if strong { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })))
        .child(amount(last))
        .child(amount(avg).text_color(theme().muted_foreground))
        .when_some(open, |d, (txn, cat)| {
            let q = {
                let mut f = Filter::default();
                f.set_values(Dim::Category, false, std::slice::from_ref(&cat));
                f.query()
            };
            d.cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent)).on_press(move |_: &PressEvent| txn.show(q.clone()))
        })
}

fn breakdown(c: &LivingCosts, mortgage: bool, txn: Txn) -> View {
    let head = view().flex_row().gap(px(12.0)).px(px(4.0)).pb(px(4.0)).border_b_1().border_color(theme().border)
        .child(view().flex_1())
        .child(ui::caption(c.months.last().map(|m| fmt::month_label(m)).unwrap_or_default()).w(px(AMOUNT_W)).text_right())
        .child(ui::caption("average").w(px(AMOUNT_W)).text_right());
    let mut rows: Vec<View> = Vec::new();
    let group = |name: &str, total: &[f64], lines: &[Line], rows: &mut Vec<View>| {
        rows.push(row(name, total.last().copied().unwrap_or(0.), total.iter().sum::<f64>() / total.len().max(1) as f64, false, true, None));
        for l in lines {
            rows.push(row(&l.category, l.last(), l.avg(), true, false, Some((txn, l.category.clone()))));
        }
    };
    group("Housing", &c.housing_total(), &c.housing, &mut rows);
    rows.push(row(&c.groceries.category, c.groceries.last(), c.groceries.avg(), false, true, Some((txn, c.groceries.category.clone()))));
    if !c.essentials.is_empty() {
        group("Other essentials", &c.essentials_total(), &c.essentials, &mut rows);
    }
    rows.push(view().h(px(1.0)).my(px(4.0)).bg(theme().border));
    rows.push(row("Everything else", c.other.last(), c.other.avg(), false, false, None));
    let explain = format!("Housing is the home categories (Rent, Mortgage, Electricity, ...); Other essentials is every other category that is fixed or an obligation. \
        Everything else is the rest of your spending, for context. A category opens its rows in the table.{}", if mortgage {
        " Mortgage payments count in full, interest and principal alike, because both leave your account; the principal part is saving into your equity, not a cost."
    } else { "" });
    view().gap(px(8.0))
        .child(ui::section_info("Where living costs go", "a month, last full month and average", &explain))
        .child(ui::card().gap(px(2.0)).child(head).children(rows))
}

/// Twelve months stacked: housing, groceries, other essentials.
fn chart(c: &LivingCosts) -> View {
    let groups: [(&'static str, &str, Vec<f64>); 3] = [
        ("housing", "Housing", c.housing_total()),
        ("groceries", "Groceries", c.groceries.values.clone()),
        ("essentials", "Other essentials", c.essentials_total()),
    ];
    let colors = [ui::tok("chart-1"), ui::tok("chart-2"), ui::tok("chart-3")];
    let labels: Vec<String> = c.months.iter().map(|m| fmt::month_label(m).split_whitespace().next().unwrap_or("").to_string()).collect();
    let names: Vec<String> = c.months.iter().map(|m| fmt::month_label(m)).collect();
    let totals = c.living_total();
    let last = totals.len().saturating_sub(1);
    let chart = stacked_bars(labels, groups.iter().zip(colors).map(|((k, _, v), col)| (*k, v.clone(), col)).collect(), 160., "Living costs per month",
        move |i| {
            let i = i.unwrap_or(last);
            format!("{} · {}", names.get(i).cloned().unwrap_or_default(), fmt::money(totals.get(i).copied().unwrap_or(0.)))
        });
    let legend = view().flex_row().flex_wrap().gap(px(sp::M)).children(groups.iter().zip(colors).map(|((_, n, v), col)| {
        view().flex_row().items_center().gap(px(6.0)).child(ui::legend(col, n)).child(ui::caption(fmt::compact(v.last().copied().unwrap_or(0.))).tabular_nums())
    }));
    view().gap(px(8.0))
        .child(view().flex_row().flex_wrap().justify_between().items_center().gap(px(12.0))
            .child(ui::section_info("Living costs per month", "stacked, by group", "Housing, groceries and the other essentials each month, at your share."))
            .child(legend))
        .child(ui::card().child(chart))
}

fn day_label(d: &str) -> String {
    NaiveDate::parse_from_str(d, "%Y-%m-%d").map(|d| d.format("%b %-d").to_string()).unwrap_or_else(|_| d.to_string())
}

fn bills_section(bills: &[Bill], rent_set: bool) -> View {
    let explain = "What comes back: each home category with at least two months of payments. Typical is the usual amount before the last one; \
        missing means the next payment is a week overdue; high means the last one was over 1.5 times the typical.";
    let rows = bills.iter().map(|b| {
        let due = if b.missing { format!("was due {}", day_label(&b.next)) } else { format!("next {}", day_label(&b.next)) };
        view().flex_row().items_center().gap(px(12.0)).py(px(6.0)).px(px(4.0))
            .child(category::tile(&b.category, 26.0))
            .child(view().flex_1().min_w(px(0.0))
                .child(text(b.category.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
                .child(ui::caption(if rent_set && b.category == "Rent" {
                    format!("{} · {} set in your home setup", home::cadence(b.every), fmt::money(b.typical))
                } else {
                    format!("{} · typically {}", home::cadence(b.every), fmt::money(b.typical))
                })))
            .when(b.missing, |d| d.child(ui::chip("missing", ui::money_out())))
            .when(b.high, |d| d.child(ui::chip("high", ui::tok("warning"))))
            .child(view().items_end().flex_shrink_0()
                .child(text(fmt::money(b.last_amount)).text_size(px(ts::BODY)).tabular_nums())
                .child(ui::caption(format!("last {} · {due}", day_label(&b.last_date)))))
    });
    view().gap(px(8.0))
        .child(ui::section_info("Bills", "rent first, then what repeats", explain))
        .child(ui::card().gap(px(2.0)).children(rows))
}

// ---------------------------------------------------------------------------
// mortgage mode
// ---------------------------------------------------------------------------

fn long_month(d: NaiveDate) -> String {
    d.format("%b %Y").to_string()
}

fn span(months: usize) -> String {
    let (y, m) = (months / 12, months % 12);
    let s = |n: usize| if n == 1 { "" } else { "s" };
    match (y, m) {
        (0, m) => format!("{m} month{}", s(m)),
        (y, 0) => format!("{y} year{}", s(y)),
        (y, m) => format!("{y} year{} {m} month{}", s(y), s(m)),
    }
}

/// At most this many bars on the balance chart.
const MAX_BARS: usize = 120;

/// The mortgage sections, in order (the loan's setup, if it can't be worked
/// out yet, is one card saying so).
fn mortgage_sections(h: &HomeSetup, costs: &LivingCosts, now: NaiveDate) -> Vec<AnyElement> {
    let Some(loan) = h.loan() else {
        return vec![ui::card().gap(px(8.0)).child(ui::eyebrow("Mortgage"))
            .child(ui::caption_wrap("Add the amount borrowed, the term and the loan's start date in Settings › Home to see the balance, the payoff and the equity."))
            .into_element()];
    };
    let rows = mortgage::schedule(&loan);
    let ccy = setup_ccy(h);
    let base = ccy == fmt::base_ccy();
    let money: Rc<dyn Fn(f64) -> String> = { let ccy = ccy.clone(); Rc::new(move |v| fmt::amount_in(&ccy, v)) };
    let balance = if now < loan.start { loan.principal } else { mortgage::balance_on(&loan, &rows, now) };
    vec![
        view().flex_row().flex_wrap().gap(px(sp::GRID))
            .child(mortgage_card(&loan, &rows, balance, costs, now, base, &*money))
            .when_some(equity_card(h, balance, &*money), |d, c| d.child(c))
            .into_element(),
        balance_chart(&loan, &rows, now, money.clone()).into_element(),
        view().flex_row().flex_wrap().gap(px(sp::GRID))
            .child(split_card(&rows, now, money.clone()))
            .child(whatif_card(loan, now, money))
            .into_element(),
    ]
}

fn mortgage_card(loan: &Params, rows: &[Row], balance: f64, costs: &LivingCosts, now: NaiveDate, base: bool, money: &dyn Fn(f64) -> String) -> View {
    let explain = "From your home setup (Settings › Home): the loan's amount, rate, term and start, with the overpayments and rate changes you listed. \
        The balance is what is owed after the last scheduled payment; interest and payoff come from the same schedule. \
        Paid vs set compares your latest Mortgage row with the schedule's payment.";
    let started = now >= loan.start;
    let pay = mortgage::payment_now(rows, now).unwrap_or(0.);
    let rate = mortgage::rate_now(rows, now).unwrap_or(loan.annual_rate_pct);
    let left = mortgage::payments_left(rows, now);
    let year_from = NaiveDate::from_ymd_opt(now.year(), 1, 1).unwrap_or(now);
    let (this_year, to_date, total) = (mortgage::interest_between(rows, year_from, now), mortgage::interest_to(rows, now), mortgage::total_interest(rows));
    let mut lines = vec![
        format!("Payment {} a month at {}% a year", money(pay), rate),
        match mortgage::payoff_date(rows) {
            Some(d) if left > 0 => format!("Paid off {} ({} to go)", long_month(d), span(left)),
            Some(d) => format!("Paid off in {}", long_month(d)),
            None => "No payments scheduled".to_string(),
        },
        format!("Interest {} this year, {} to date, {} over the loan", money(this_year), money(to_date), money(total)),
    ];
    let line = costs.housing.iter().find(|l| l.category == MORTGAGE);
    let last = line.and_then(|l| home::last_rent(l, &costs.months));
    let mut chip = None;
    match &last {
        Some((m, v)) if base => {
            lines.push(format!("Last paid {} ({}) against {} set", fmt::money(*v), fmt::month_label(m), money(pay)));
            if (v - pay).abs() > 1. {
                chip = Some(ui::chip("differs from the schedule", ui::tok("warning")));
            }
        }
        Some((m, v)) => lines.push(format!("Last paid {} ({})", fmt::money(*v), fmt::month_label(m))),
        None => lines.push("No Mortgage rows yet: mark the payments as Mortgage in Transactions".to_string()),
    }
    half_card()
        .child(view().h(px(18.0)).child(ui::eyebrow_info("Mortgage", explain)))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0)).child(figure(money(balance))).when_some(chip, |d, c| d.child(c)))
        .child(ui::caption(if started { "owed today".to_string() } else { format!("borrowed from {}", long_month(loan.start)) }))
        .children(lines.into_iter().map(ui::caption_wrap))
}

fn equity_card(h: &HomeSetup, balance: f64, money: &dyn Fn(f64) -> String) -> Option<View> {
    let value = h.mortgage.home_value.filter(|v| *v > 0.)?;
    let (ltv, equity) = mortgage::equity(balance, value)?;
    let explain = "The home's value is the figure you entered (Settings › Home), not a live estimate. Equity is that value less what you owe; \
        loan to value is what you owe as a share of the value.";
    let when = h.mortgage.home_value_date.as_deref().filter(|d| !d.trim().is_empty())
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok()).map(|d| format!("valued {}", d.format("%-d %b %Y"))).unwrap_or_else(|| "as entered".to_string());
    Some(half_card()
        .child(view().h(px(18.0)).child(ui::eyebrow_info("Equity", explain)))
        .child(figure(money(equity)))
        .child(ui::caption(format!("home {} ({when})", money(value))))
        .child(ui::caption_wrap(format!("Loan to value {ltv:.0}%"))))
}

/// The balance after each payment (every nth when long): paid ones solid,
/// the rest muted.
fn balance_chart(loan: &Params, rows: &[Row], now: NaiveDate, money: Rc<dyn Fn(f64) -> String>) -> View {
    let step = rows.len().div_ceil(MAX_BARS).max(1);
    let mut points: Vec<(NaiveDate, f64)> = vec![(loan.start, loan.principal)];
    points.extend(rows.iter().enumerate().filter(|(i, _)| i % step == step - 1 || *i + 1 == rows.len()).map(|(_, r)| (r.date, r.balance)));
    let paid: Vec<f64> = points.iter().map(|(d, b)| if *d <= now { *b } else { 0. }).collect();
    let to_come: Vec<f64> = points.iter().map(|(d, b)| if *d <= now { 0. } else { *b }).collect();
    let c = ui::tok("chart-1");
    let labels: Vec<String> = points.iter().map(|(d, _)| d.year().to_string()).collect();
    let pts = points.clone();
    let chart = stacked_bars(labels, vec![("paid", paid, c), ("to_come", to_come, c.opacity(0.35))], 120., "Mortgage balance over time",
        move |i| match i.and_then(|i| pts.get(i)) {
            Some((d, b)) => format!("{}: {} owed", long_month(*d), money(*b)),
            None => "hover a bar for the balance".to_string(),
        });
    ui::card().gap(px(sp::M))
        .child(view().flex_row().flex_wrap().justify_between().items_center().gap(px(12.0))
            .child(ui::section_info("Balance over time", "what is owed after each payment", "The loan's schedule: the balance after each payment (every few when the loan is long)."))
            .child(view().flex_row().gap(px(sp::M)).child(ui::legend(c, "paid so far")).child(ui::legend(c.opacity(0.35), "to come"))))
        .child(chart)
}

/// The last twelve payments (or fewer, early on): interest over principal.
fn split_card(rows: &[Row], now: NaiveDate, money: Rc<dyn Fn(f64) -> String>) -> View {
    let paid: Vec<&Row> = rows.iter().filter(|r| r.date <= now).collect();
    let recent: Vec<Row> = paid[paid.len().saturating_sub(12)..].iter().map(|r| (*r).clone()).collect();
    // the scale is the regular payments: an overpayment is drawn apart, capped
    let max = recent.iter().map(|r| r.interest + r.principal - r.extra).fold(0., f64::max).max(1.);
    let any_extra = recent.iter().any(|r| r.extra > 0.);
    let explain = "Each scheduled payment of the last 12 split into the interest charged and the principal repaid (an overpayment is drawn apart, and its bar is capped so it doesn't flatten the rest). Principal is not spent: it is saving into your equity.";
    let (ci, cp, cx) = (ui::tok("chart-3"), ui::tok("chart-2"), ui::tok("chart-4"));
    let (i, p) = recent.last().map(|r| (r.interest, r.principal - r.extra)).unwrap_or((0., 0.));
    let legend = view().flex_row().flex_wrap().gap(px(sp::M))
        .child(view().flex_row().items_center().gap(px(6.0)).child(ui::legend(ci, "interest")).child(ui::caption(money(i)).tabular_nums()))
        .child(view().flex_row().items_center().gap(px(6.0)).child(ui::legend(cp, "principal")).child(ui::caption(money(p)).tabular_nums()))
        .when(any_extra, |d| d.child(ui::legend(cx, "overpayment")));
    let body = if recent.is_empty() {
        ui::caption("No payment yet").into_element()
    } else {
        let labels: Vec<String> = recent.iter().map(|r| r.date.format("%b").to_string()).collect();
        let series = vec![
            ("interest", recent.iter().map(|r| r.interest).collect(), ci),
            ("principal", recent.iter().map(|r| r.principal - r.extra).collect(), cp),
            ("extra", recent.iter().map(|r| r.extra.min(max * 0.35)).collect(), cx),
        ];
        stacked_bars(labels, series, 100., "Interest and principal of the last payments", move |i| {
            match i.and_then(|i| recent.get(i)) {
                Some(r) => format!("{}: interest {}, principal {}{}", long_month(r.date), money(r.interest), money(r.principal - r.extra),
                    if r.extra > 0. { format!(", overpayment {}", money(r.extra)) } else { String::new() }),
                None => String::new(),
            }
        }).into_element()
    };
    half_card()
        .child(view().h(px(18.0)).child(ui::eyebrow_info("Interest and principal", explain)))
        .child(legend)
        .child(body)
}

/// "What if": an extra amount every month, worked out as it is typed.
fn whatif_card(loan: Params, now: NaiveDate, money: Rc<dyn Fn(f64) -> String>) -> View {
    let explain = "Pays this much extra every month from the next payment, on top of the schedule (and its overpayments and rate changes), \
        and shows how many months sooner the loan ends and how much interest that saves.";
    let typed = signal(String::new());
    let result = move || -> SharedString {
        let t = typed.get();
        let extra = t.replace([',', ' '], "").replace(&fmt::sym(), "").parse::<f64>().ok().filter(|v| *v > 0.);
        match (extra, t.trim().is_empty()) {
            (Some(x), _) => {
                let w = mortgage::what_if(&loan, x, now);
                if w.months_saved <= 0 {
                    "Nothing sooner: that is too small to move the end date".into()
                } else {
                    format!("{} sooner (paid off {}), {} less interest", span(w.months_saved as usize), w.payoff.map(long_month).unwrap_or_default(), money(w.interest_saved)).into()
                }
            }
            (None, true) => "Type an extra amount to see what it saves".into(),
            (None, false) => "Type a positive number".into(),
        }
    };
    half_card()
        .child(view().h(px(18.0)).child(ui::eyebrow_info("Pay a little more", explain)))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(input().w(px(120.0)).h(px(30.0)).px(px(8.0)).rounded(crate::ui::r(6.0)).border_1().border_color(theme().input)
                .text_size(px(ts::BODY)).placeholder("0").value(move || typed.get()).on_change(move |v: &str| typed.set(v.to_owned())))
            .child(ui::caption("extra a month")))
        .child(text(result).text_size(px(ts::BODY)))
}
