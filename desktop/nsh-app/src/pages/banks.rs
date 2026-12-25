//! Banks, as desktop/app/src/pages/banks.rs: where the cash sits right now
//! (per bank, pockets grouped, native currency and base), whether each
//! bank's export is fresh enough to trust, the currency mix, and how the
//! cash pile and the monthly in/out move over time.

use std::collections::BTreeMap;

use chrono::{Datelike, NaiveDate};
use anser_core::{Bundle, user_settings};
use nsh_base::theme;
use nsh_core::prelude::*;
use serde_json::Value;

use crate::ui::{self, Btn, Tile, sp, ts};
use crate::zoom::px;
use crate::{fmt, logo};

/// A bank whose newest row is older than this needs a fresh export.
const STALE_DAYS: i64 = 45;
/// No movement for this long: a dead bank, shown apart.
const INACTIVE_DAYS: i64 = 365;
/// The accounts the user closed, a setting on the server: {account key: day}.
const CLOSED_KEY: &str = "closed";
/// A pocket untouched this long gets a quiet "idle since" note.
const IDLE_DAYS: i64 = 90;

struct Account {
    key: String,
    group: String,
    name: String,
    currency: String,
    native: f64,
    base: f64,
    last: Option<NaiveDate>,
}

struct Group {
    name: String,
    accounts: Vec<Account>,
}

impl Group {
    fn base(&self) -> f64 {
        self.accounts.iter().map(|a| a.base).sum()
    }
    fn last(&self) -> Option<NaiveDate> {
        self.accounts.iter().filter_map(|a| a.last).max()
    }
}

struct Flow {
    month: String,
    inflow: f64,
    outflow: f64,
    net: f64,
}

fn date(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d").ok()
}

fn days_since(d: Option<NaiveDate>, today: NaiveDate) -> i64 {
    d.map(|d| (today - d).num_days()).unwrap_or(i64::MAX)
}

/// "Feb 26"
fn short_day(d: NaiveDate) -> String {
    fmt::month_label(&format!("{:04}-{:02}", d.year(), d.month()))
}

/// The balance in its own currency, when that isn't the base.
fn native(a: &Account) -> String {
    if a.currency == fmt::base_ccy() { String::new() } else { fmt::amount_in(&a.currency, a.native) }
}

/// The current balances, grouped by bank (biggest first), and the banks
/// with no movement for a year.
fn groups(b: &Bundle, today: NaiveDate) -> (Vec<Group>, Vec<Account>) {
    let last_txn = b.at(&["banks", "last_txn"]);
    let mut groups: Vec<Group> = Vec::new();
    for s in b.arr(&["net_worth", "by_source"]) {
        if s.get("kind").and_then(Value::as_str) != Some("bank") {
            continue;
        }
        let key = s.get("key").and_then(Value::as_str).unwrap_or("");
        let label = s.get("label").and_then(Value::as_str).unwrap_or(key);
        let (group, name) = match label.split_once(" · ") {
            Some((g, n)) => (g.to_owned(), n.to_owned()),
            None => (label.to_owned(), String::new()),
        };
        let acc = Account {
            key: key.to_owned(),
            group,
            name,
            currency: s.get("currency").and_then(Value::as_str).unwrap_or("").to_owned(),
            native: s.get("native_amount").and_then(Value::as_f64).unwrap_or(0.),
            base: s.get("hkd_value").and_then(Value::as_f64).unwrap_or(0.),
            last: last_txn.get(key).and_then(Value::as_str).and_then(date),
        };
        match groups.iter_mut().find(|g| g.name == acc.group) {
            Some(g) => g.accounts.push(acc),
            None => groups.push(Group { name: acc.group.clone(), accounts: vec![acc] }),
        }
    }
    // a whole bank with no movement for a year is dead (an idle pocket at a
    // live bank is not: it still holds money the owner can see and use)
    let (mut live, dead): (Vec<Group>, Vec<Group>) = groups.into_iter().partition(|g| days_since(g.last(), today) <= INACTIVE_DAYS);
    for g in &mut live {
        g.accounts.sort_by(|a, b| b.base.total_cmp(&a.base));
    }
    live.sort_by(|a, b| b.base().total_cmp(&a.base()));
    (live, dead.into_iter().flat_map(|g| g.accounts).collect())
}

/// `changed` runs once the server has a change made here (the app syncs).
pub fn render(b: &Bundle, upload: std::rc::Rc<dyn Fn()>, changed: std::rc::Rc<dyn Fn()>, open_group: super::owed::Open) -> Vec<AnyElement> {
    let today = crate::store::today();
    let this_month = today.format("%Y-%m").to_string();
    let (groups, inactive) = groups(b, today);
    if groups.is_empty() && inactive.is_empty() {
        return vec![ui::card().child(ui::caption("No bank data yet: sync first.")).into_element()];
    }
    let active: f64 = groups.iter().map(Group::base).sum();
    let inactive_sum: f64 = inactive.iter().map(|a| a.base).sum();
    let cash = b.f64(&["net_worth", "banks_hkd"]).unwrap_or(active + inactive_sum);
    let share = move |v: f64| if cash > 0. { v / cash * 100. } else { 0. };
    let n_accounts: usize = groups.iter().map(|g| g.accounts.len()).sum();

    // ---- cash over time: the bank columns of the monthly sheet ----
    let cols: Vec<&str> = b.arr(&["banks", "sheet", "columns"]).iter().filter_map(|c| c.get("key")?.as_str()).collect();
    let series: Vec<(String, f64)> = b.arr(&["banks", "sheet", "rows"]).iter()
        .filter_map(|r| Some((r.get("month")?.as_str()?.to_owned(), cols.iter().filter_map(|k| r.get(*k)?.as_f64()).sum())))
        .collect();
    let back = |n: usize| series.len().checked_sub(n + 1).map(|i| series[i].1);
    let delta3 = back(3).map(|v| cash - v);

    // ---- monthly in/out, completed months ----
    let flows: Vec<Flow> = b.arr(&["banks", "cashflows"]).iter()
        .filter(|f| f.get("month").and_then(Value::as_str) != Some(this_month.as_str()))
        .filter_map(|f| Some(Flow {
            month: f.get("month")?.as_str()?.to_owned(),
            inflow: f.get("inflow")?.as_f64()?,
            outflow: f.get("outflow")?.as_f64()?.abs(),
            net: f.get("net")?.as_f64()?,
        }))
        .collect();
    let last12 = &flows[flows.len().saturating_sub(12)..];
    let k = last12.len().max(1) as f64;
    let avg = |g: fn(&Flow) -> f64| last12.iter().map(g).sum::<f64>() / k;
    let (avg_net, avg_in, avg_out) = (avg(|f| f.net), avg(|f| f.inflow), avg(|f| f.outflow));
    let last_flow = flows.last();

    let mut out: Vec<AnyElement> = Vec::new();

    // ---- tiles ----
    let mut t3 = Tile::new("Last 3 months", delta3.map(fmt::signed_money).unwrap_or_else(|| "—".into()))
        .sub(delta3.zip(back(3)).filter(|(_, v)| *v > 0.).map(|(d, v)| format!("{:+.1}% vs 3 months ago", d / v * 100.)).unwrap_or_default());
    if let Some(d) = delta3 {
        t3 = t3.tone(ui::signed_color(d));
    }
    let mut tl = Tile::new("Last month net", last_flow.map(|f| fmt::signed_money(f.net)).unwrap_or_else(|| "—".into()))
        .sub(last_flow.map(|f| format!("{} · in {} · out {}", fmt::month_label(&f.month), fmt::compact(f.inflow), fmt::compact(f.outflow))).unwrap_or_default());
    if let Some(f) = last_flow {
        tl = tl.tone(ui::signed_color(f.net));
    }
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::new("Cash", fmt::money(cash)).sub(format!("{n_accounts} accounts at {} banks", groups.len())).min_w(220.).render())
        .child(t3.min_w(220.).render())
        .child(tl.min_w(220.).render())
        .child(Tile::new("12-month average", format!("{}/mo", fmt::signed_money(avg_net)))
            .sub(format!("in {} · out {} per month", fmt::compact(avg_in), fmt::compact(avg_out))).tone(ui::signed_color(avg_net)).min_w(220.).render())
        .into_element());

    // a banner when any bank's export is old: its balance is then stale
    let stale: Vec<String> = groups.iter()
        .map(|g| (g.name.as_str(), days_since(g.last(), today)))
        .filter(|(_, d)| *d > STALE_DAYS)
        .map(|(n, d)| if d == i64::MAX { format!("{n} (no date)") } else { format!("{n} ({d} days)") })
        .collect();
    if !stale.is_empty() {
        let warn = ui::tok("warning");
        out.push(view().flex_row().flex_wrap().items_center().gap(px(8.0)).px(px(12.0)).py(px(8.0))
            .rounded(ui::r(8.0)).bg(warn.opacity(0.12)).border_1().border_color(warn.opacity(0.4))
            .child(text("Old exports").text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD).text_color(warn))
            .child(text(format!("{}: balances may be out of date. Download a fresh statement and upload it.", stale.join(", "))).flex_1().min_w(px(180.0)).text_size(px(ts::BODY)))
            .child(ui::button("Upload", Some("arrow-up"), Btn::Outline, move || upload()))
            .into_element());
    }

    // ---- accounts, and the currency mix ----
    let accounts = ui::card().gap(px(0.0))
        .children(groups.iter().enumerate().map(|(i, g)| group_block(g, today, share(g.base()), &share, i + 1 == groups.len())))
        .when(!inactive.is_empty(), |d| d.child(inactive_block(&inactive, inactive_sum, changed)));

    let mut by_ccy: BTreeMap<&str, f64> = BTreeMap::new();
    for a in groups.iter().flat_map(|g| g.accounts.iter()).chain(inactive.iter()) {
        *by_ccy.entry(a.currency.as_str()).or_default() += a.base;
    }
    let mut mix: Vec<(&str, f64)> = by_ccy.into_iter().collect();
    mix.sort_by(|a, b| b.1.total_cmp(&a.1));
    let top = mix.first().map(|m| m.1).unwrap_or(0.).max(1.);
    let base = fmt::base_ccy();
    let foreign = 100. - mix.iter().find(|m| m.0 == base).map(|m| share(m.1)).unwrap_or(0.);
    let mix_card = ui::card().gap(px(0.0))
        .children(mix.iter().map(|(c, v)| ui::bar_row(c, v / top, format!("{:.1}% · {}", share(*v), fmt::compact(*v)), ui::tok("chart-1"))))
        .child(ui::caption_wrap(format!("{foreign:.0}% of cash is outside {base} and moves with FX")).pt(px(8.0)));

    let owed = anser_core::capabilities::Capabilities::of(b).has("receivables").then(|| super::owed::card(b, open_group)).flatten();
    out.push(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
        .child(view().flex_1().flex_grow(1.4).min_w(crate::shell::fit(460.)).gap(px(8.0))
            .child(ui::section("Accounts", &format!("balance now · native · {base} · share of cash")))
            .child(accounts))
        .child(view().flex_1().min_w(px(300.0)).gap(px(8.0))
            .child(ui::section("Currency mix", &format!("share of cash, in {base}")))
            .child(mix_card)
            .when_some(owed, |d, c| d.child(view().h(px(sp::XS))).child(c)))
        .into_element());

    // ---- charts ----
    let recent = &series[series.len().saturating_sub(36)..];
    let labels: Vec<String> = recent.iter().map(|(m, _)| fmt::month_label(m)).collect();
    let values: Vec<f64> = recent.iter().map(|(_, v)| *v).collect();
    let cash_chart = {
        let (labels, values) = (labels.clone(), values.clone());
        crate::charts::line_chart(labels.clone(), values.clone(), 220., true, theme().primary, "Cash over time",
            move |i| format!("{} · {}", labels.get(i).cloned().unwrap_or_default(), fmt::money(values.get(i).copied().unwrap_or(0.))))
    };
    let flow_labels: Vec<String> = last12.iter().map(|f| fmt::month_label(&f.month).split_whitespace().next().unwrap_or("").to_owned()).collect();
    let names: Vec<String> = last12.iter().map(|f| fmt::month_label(&f.month)).collect();
    let details: Vec<(f64, f64, f64)> = last12.iter().map(|f| (f.net, f.inflow, f.outflow)).collect();
    let up: Vec<f64> = last12.iter().map(|f| f.net.max(0.)).collect();
    let down: Vec<f64> = last12.iter().map(|f| f.net.min(0.)).collect();
    let last = details.len().saturating_sub(1);
    let flow_chart = crate::charts::stacked_bars(flow_labels, vec![("up", up, ui::money_in()), ("down", down, ui::money_out())], 220.,
        "Net cashflow per completed month", move |i| {
            let i = i.unwrap_or(last);
            let (n, a, o) = details.get(i).copied().unwrap_or_default();
            format!("{} · net {} · in {} · out {}", names.get(i).cloned().unwrap_or_default(), fmt::signed_money(n), fmt::compact(a), fmt::compact(o))
        });
    out.push(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
        .child(view().flex_1().min_w(crate::shell::fit(420.)).gap(px(8.0))
            .child(ui::section("Cash over time", &format!("all bank accounts, month-end, {base}")))
            .child(ui::card().child(cash_chart)))
        .child(view().flex_1().min_w(crate::shell::fit(420.)).gap(px(8.0))
            .child(ui::section("Net cashflow", &format!("in − out per completed month, {base}")))
            .child(ui::card().child(flow_chart)))
        .into_element());
    out
}

/// A number column of a fixed width.
fn num(s: String, w: f32) -> Text {
    text(s).w(px(w)).flex_shrink_0().text_right().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32)
}

/// The banks with no activity for a year. What their last export left in them
/// still counts, until the user says the account is closed.
fn inactive_block(inactive: &[Account], sum: f64, changed: std::rc::Rc<dyn Fn()>) -> View {
    let closed = user_settings::get(CLOSED_KEY).and_then(|v| v.as_object().cloned()).unwrap_or_default();
    let counted = if sum.abs() >= 0.5 { format!(" · {} still counted in Cash", fmt::money(sum)) } else { String::new() };
    view().pt(px(12.0)).gap(px(4.0))
        .child(ui::caption_wrap(format!("Inactive for over a year{counted}")))
        .children(inactive.iter().map(|a| {
            let name = if a.name.is_empty() { a.group.clone() } else { format!("{} {}", a.group, a.name) };
            let shut = closed.contains_key(&a.key);
            let since = match (shut, a.last) {
                (true, _) => "closed, counts as empty".to_owned(),
                (false, Some(d)) => format!("last activity {}", short_day(d)),
                (false, None) => String::new(),
            };
            let day = a.last.map(|d| d.to_string()).filter(|_| user_settings::server_side() && (shut || a.native.abs() >= 0.005));
            let (key, changed) = (a.key.clone(), changed.clone());
            view().flex_row().items_center().gap(px(12.0)).py(px(3.0))
                .child(view().flex_1().min_w(px(0.0))
                    .child(text(name).text_size(px(ts::BODY)).number_of_lines(1u32))
                    .child(ui::caption(since)))
                .child(text(fmt::amount_in(&a.currency, a.native)).flex_shrink_0().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32))
                .when_some(day, |d, day| d.child(ui::button(if shut { "Undo" } else { "It's closed" }, None, Btn::Outline, move || {
                    let mut all = user_settings::get(CLOSED_KEY).and_then(|v| v.as_object().cloned()).unwrap_or_default();
                    if shut {
                        all.remove(&key);
                    } else {
                        all.insert(key.clone(), Value::from(day.clone()));
                    }
                    if let Some(write) = user_settings::put(CLOSED_KEY, Value::Object(all)) {
                        crate::saving::sent();
                        let changed = changed.clone();
                        ui::task(async move {
                            let _ = write.await;
                            changed();
                        });
                    }
                })))
        }))
        .child(crate::saving::line(CLOSED_KEY, None, None))
}

/// One bank: logo, name, export freshness, total and share, its bar, then
/// its pockets (a bank of one unnamed account shows only the header).
fn group_block(g: &Group, today: NaiveDate, pct: f64, share: &dyn Fn(f64) -> f64, last: bool) -> View {
    let age = days_since(g.last(), today);
    let single = g.accounts.len() == 1 && g.accounts[0].name.is_empty();
    let fresh = match g.last() {
        Some(_) if age > STALE_DAYS => ui::chip(format!("export {age} days old"), ui::tok("warning")),
        Some(_) => ui::chip(format!("updated {}", if age == 0 { "today".into() } else { format!("{age} d ago") }), theme().muted_foreground),
        None => ui::chip("no export date", ui::tok("warning")),
    };
    let muted = theme().muted_foreground;
    let compact = crate::shell::compact();
    let name = view().flex_row().items_center().gap(px(8.0))
        .child(logo::tile(logo::for_source(&g.name), 22.0))
        .child(text(g.name.clone()).text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD).number_of_lines(1u32));
    // the phone layout: the freshness under the name, no native column
    let title = if compact {
        view().flex_1().min_w(px(0.0)).child(name).child(view().flex_row().pl(px(30.0)).child(fresh))
    } else {
        view().flex_row().flex_1().min_w(px(0.0)).items_center().gap(px(8.0)).child(name).child(fresh)
    };
    let header = view().flex_row().items_center().gap(px(if compact { 8.0 } else { 12.0 })).py(px(4.0))
        .child(title)
        .when(!compact, |d| d.child(num(if single { native(&g.accounts[0]) } else { String::new() }, 130.).text_color(muted)))
        .child(num(fmt::money(g.base()), if compact { 84. } else { 110. }).font_weight(FontWeight::SEMIBOLD))
        .child(num(format!("{pct:.0}%"), if compact { 36. } else { 48. }).text_color(muted));
    let bar = view().h(px(4.0)).rounded_full().bg(theme().muted)
        .child(view().h_full().rounded_full().bg(theme().primary).w(relative((pct / 100.).clamp(0., 1.) as f32)));
    view().py(px(8.0))
        .when(!last, |d| d.border_b_1().border_color(theme().border))
        .child(header)
        .child(bar)
        .when(!single, |d| d.child(view().pt(px(4.0)).children(g.accounts.iter().filter(|a| a.base.abs() >= 0.5 || a.native.abs() >= 0.005).map(|a| {
            let idle = days_since(a.last, today);
            view().flex_row().items_center().gap(px(12.0)).py(px(3.0)).pl(px(16.0))
                .child(view().flex_row().flex_1().min_w(px(0.0)).items_center().gap(px(8.0))
                    .child(if a.name.is_empty() {
                        text("Main").text_size(px(ts::BODY)).text_color(muted).number_of_lines(1u32)
                    } else {
                        text(a.name.clone()).text_size(px(ts::BODY)).number_of_lines(1u32)
                    })
                    .when(idle > IDLE_DAYS && idle != i64::MAX, |d| d.child(ui::caption(format!("idle since {}", short_day(a.last.unwrap_or(today)))))))
                .when(!compact, |d| d.child(num(native(a), 130.).text_color(muted)))
                .child(num(fmt::money(a.base), if compact { 84. } else { 110. }))
                .child(num(format!("{:.0}%", share(a.base)), if compact { 36. } else { 48. }).text_color(muted))
        }))))
}
