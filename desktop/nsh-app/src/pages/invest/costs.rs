//! Investments › Income & costs: what the investments paid out (crypto
//! rewards, broker interest, dividends per holding) and what investing
//! costs (fund and platform fees, commissions, idle cash). With the broker
//! in view, the commission analysis: what set each fee, the order size
//! that keeps it under 0.25%, Fixed against Tiered (the GPUI app's Income
//! and Costs cards and Deep dive › Fees and Dividends, on one tab).

use std::collections::BTreeMap;

use anser_core::exposure::{self, Venue};
use anser_core::fees::{self, Plan, Totals, SCHEDULES, SCHEDULES_AS_OF};
use anser_core::invest;
use anser_core::portfolio::Account;
use anser_core::{Bundle, capabilities::Capabilities};
use nsh_base::theme;
use nsh_core::prelude::*;
use serde_json::Value;

use super::{Cell, Model, cell, head, note, table, toned, words};
use crate::store::{Store, date_label};
use crate::ui::{self, Btn, Tile, sp, ts};
use crate::zoom::px;
use crate::{fmt, logo};

/// The fee share the order-size table aims under.
const TARGET_PCT: f64 = 0.25;
/// Orders listed, newest first.
const ORDERS: usize = 20;

pub fn render(s: &Store, m: &Model, scope: Option<Account>, inv: super::Inv) -> Vec<AnyElement> {
    let b = &s.bundle;
    let mut out = vec![income(b, m, scope).into_element(), costs(b, m, scope).into_element()];
    if m.has(Account::Ibkr) && matches!(scope, None | Some(Account::Ibkr)) && !m.repriced.is_empty() {
        out.push(commissions(m, inv).into_element());
    }
    out
}

fn amount(v: f64, ccy: &str) -> String {
    if fmt::private() { fmt::MASK.into() } else { format!("{ccy} {}", fmt::dec2(v)) }
}

fn row_line(i: usize) -> impl Fn(View) -> View {
    move |v: View| if i > 0 { v.border_t_1().border_color(theme().border.opacity(0.6)) } else { v }
}

// ----------------------------------------------------------------- income

fn income(b: &Bundle, m: &Model, scope: Option<Account>) -> View {
    let usd = m.p.usd;
    let want = |a: Account| m.has(a) && (scope.is_none() || scope == Some(a));
    let (crypto, broker) = (want(Account::Crypto) && !m.p.rewards.is_empty(), want(Account::Ibkr));
    let total = m.p.rewards.iter().fold(0., |a, r| a + r.usd) * usd;
    let ytd = m.p.rewards.iter().fold(0., |a, r| a + r.usd_ytd) * usd;
    let count: usize = m.p.rewards.iter().map(|r| r.count).sum();
    let bi = &m.p.broker_income;
    let divs = invest::income(&m.extra.cash_flows);
    let first = m.p.rewards.iter().max_by(|a, b| a.usd.total_cmp(&b.usd));
    let parts: Vec<String> = [
        crypto.then(|| format!("{} in crypto rewards ({} this year){}", fmt::money(total), fmt::money(ytd),
            first.map(|r| format!(", mostly in {}", r.asset)).unwrap_or_default())),
        broker.then(|| format!("{}{}", if bi.interest_hkd > 0. { format!("{} of broker interest and ", fmt::money(bi.interest_hkd)) } else { String::new() },
            if bi.dividends_hkd > 0. { format!("{} of dividends", fmt::money(bi.dividends_hkd)) } else { "no dividends yet".into() })),
    ].into_iter().flatten().collect();
    let line = if parts.is_empty() {
        "Nothing paid out in cash: a fund's dividends stay inside its price.".to_string()
    } else {
        format!("The investments have paid {}.", parts.join("; "))
    };
    let mut tiles = view().flex_row().flex_wrap().gap(px(sp::GRID));
    if crypto {
        tiles = tiles.child(Tile::explained("Crypto rewards", "Earn and staking rewards on the exchanges, each valued when it arrived where a price exists for that day (BTC's weekly close, stablecoins at US$ 1), otherwise at today's price.",
            fmt::money(total)).sub(format!("{} payments · {} this year", fmt::count(count as f64), fmt::money(ytd))).min_w(190.).render());
    }
    if broker && bi.interest_hkd > 0. {
        tiles = tiles.child(Tile::explained("Broker interest", "Interest the broker paid on the account's cash, from its cash transactions.", fmt::money(bi.interest_hkd))
                .sub("credit interest on cash").min_w(190.).render());
    }
    if broker {
        tiles = tiles.child(Tile::explained("Dividends, net", "Dividends minus the tax withheld on them, from the broker's cash transactions.", fmt::money(bi.dividends_hkd - bi.withheld_hkd))
                .sub(if bi.dividends_hkd > 0. { format!("{} withheld", fmt::money(bi.withheld_hkd)) } else { "none recorded".into() }).min_w(190.).render());
    }
    let by_coin = ui::card().flex_1().min_w(px(300.0)).gap(px(2.0))
        .child(ui::section("Rewards by coin", "payments · all time · this year"))
        .children(m.p.rewards.iter().filter(|r| r.usd * usd >= 0.5).enumerate().map(|(i, r)| {
            row_line(i)(view().flex_row().items_center().gap(px(8.0)).py(px(5.0))
                .child(logo::tile(logo::for_coin(&r.asset), 18.0))
                .child(text(r.asset.clone()).flex_1().text_size(px(ts::BODY)))
                .child(ui::caption(fmt::count(r.count as f64)).tabular_nums())
                .child(text(fmt::money(r.usd * usd)).w(px(84.0)).text_right().text_size(px(ts::BODY)).tabular_nums())
                .child(text(fmt::money(r.usd_ytd * usd)).w(px(84.0)).text_right().text_size(px(ts::BODY)).tabular_nums().text_color(theme().muted_foreground)))
        }));
    view().gap(px(sp::GRID))
        .child(head("Income", "interest, rewards and dividends", "Cash or coins the investments paid out, as opposed to price gains.", line))
        .when(crypto || broker, |v| v.child(tiles))
        .when(crypto || broker, |v| v.child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
            .when(crypto && !m.p.rewards.is_empty(), |v| v.child(by_coin))
            .when(broker, |v| v.child(dividends(b, m, &divs)))))
}

/// Dividends per holding and the tax withheld; while there are none, why.
fn dividends(b: &Bundle, m: &Model, divs: &[invest::Income]) -> View {
    let card = ui::card().flex_1().flex_grow(1.4).min_w(crate::shell::fit(380.)).gap(px(8.0));
    if divs.is_empty() {
        let kinds = invest::flow_kinds(&m.extra.cash_flows);
        let have = if kinds.is_empty() {
            "There are no broker cash transactions in the data at all.".to_string()
        } else {
            format!("The broker's cash transactions here are only: {}.", kinds.iter().map(|(k, n)| format!("{k} ({n})")).collect::<Vec<_>>().join(", "))
        };
        // what would pay, and where it's domiciled (what decides the withholding)
        let positions = b.arr(&["ibkr", "snapshot", "positions"]);
        let payers: Vec<String> = m.p.holdings.iter().filter(|h| h.account == Some(Account::Ibkr)).filter_map(|h| {
            let p = positions.iter().find(|p| p.get("symbol").and_then(Value::as_str) == Some(h.symbol.as_str()));
            let desc = p.and_then(|p| p.get("description")).and_then(Value::as_str).unwrap_or("");
            let ccy = p.and_then(|p| p.get("currency")).and_then(Value::as_str).unwrap_or("");
            Some(format!("{} ({})", h.symbol, exposure::domicile_of(&h.symbol, desc, ccy)?))
        }).collect();
        return card
            .child(ui::section("Dividends", "none in the data yet"))
            .child(ui::caption_wrap(format!("{have} Dividends show up here once the broker's Flex query includes the Dividends, Payment In Lieu of Dividends and Withholding Tax types; the Doctor says whether it does. Accumulating funds never pay out (the dividends stay in the price); distributing funds and US-listed stocks do, usually quarterly.")))
            .when(!payers.is_empty(), |v| v.child(note(format!("Held: {}. US-domiciled funds and stocks usually have 30% withheld for holders without a US tax treaty; Irish UCITS funds pay out without withholding and bear about 15% on US dividends inside the fund.", payers.join(", ")))));
    }
    let gross = divs.iter().fold(0., |a, i| a + i.gross_hkd);
    let withheld = divs.iter().fold(0., |a, i| a + i.withheld_hkd);
    let rows: Vec<Vec<Cell>> = divs.iter().map(|i| vec![
        cell(i.symbol.clone()),
        cell(fmt::count(i.payments as f64)),
        cell(amount(i.gross, &i.currency)),
        cell(fmt::int(i.withheld_hkd)),
        if i.rate_pct() >= 25. { toned(format!("{:.0}%", i.rate_pct()), ui::tok("warning")) } else { cell(format!("{:.0}%", i.rate_pct())) },
        cell(fmt::int(i.net_hkd())),
        cell(crate::store::day_label(&i.last)),
    ]).collect();
    card.child(ui::section("Dividends", &format!("{} gross, {} withheld ({:.0}%)", fmt::money(gross), fmt::money(withheld), if gross > 0. { withheld / gross * 100. } else { 0. })))
        .child(table(&[("Holding", 0.), ("Paid", 44.), ("Gross", 100.), ("Withheld", 72.), ("Rate", 48.), ("Net", 72.), ("Last", 60.)], rows))
}

// ------------------------------------------------------------------ costs

/// The account a cost row belongs to: "HSBC …" is FlexInvest, "IBKR VWRA"
/// (or a bare symbol) the holding's.
fn cost_account(m: &Model, name: &str) -> Option<Account> {
    if name.starts_with("HSBC") {
        return Some(Account::FlexInvest);
    }
    let sym = name.split_whitespace().last()?;
    m.p.holdings.iter().find(|h| h.symbol == sym).and_then(|h| h.account)
}

fn costs(b: &Bundle, m: &Model, scope: Option<Account>) -> View {
    let cost = |p: &[&str]| b.f64(&[&["costs"], p].concat());
    let caps = Capabilities::of(b);
    let (has_fund, has_broker) = (caps.has("fund_proxy"), caps.has("broker"));
    let all = scope.is_none();
    let show_broker = has_broker && (all || scope == Some(Account::Ibkr));
    // the fund rows of what's in view
    let holdings: Vec<(String, Option<f64>, Option<f64>)> = b.arr(&["costs", "running", "holdings"]).iter().filter_map(|h| {
        let name = h.get("holding")?.as_str()?.to_string();
        (all || cost_account(m, &name) == scope).then(|| (name, h.get("ter_pct").and_then(Value::as_f64), h.get("fee_yr_hkd").and_then(Value::as_f64)))
    }).collect();
    let running = if all { cost(&["running", "total_yr_hkd"]).unwrap_or(0.) } else {
        holdings.iter().filter_map(|h| h.2).fold(0., |a, b| a + b)
            + if scope == Some(Account::FlexInvest) { cost(&["running", "platform_yr_hkd"]).unwrap_or(0.) } else { 0. }
    };
    let commissions = if show_broker { m.fees_yr.actual_yr_hkd } else { 0. };
    let fees_yr = running + commissions;
    let value: f64 = super::holdings_in(m, scope).iter().map(|h| h.value_hkd).sum();
    let rate = cost(&["cash_drag", "pct"]).unwrap_or(0.);
    let bank_drag = if all { cost(&["cash_drag", "yr_hkd"]).unwrap_or(0.) } else { 0. };
    let broker_drag = if show_broker { m.broker_cash.max(0.) * rate / 100. } else { 0. };
    let drag = bank_drag + broker_drag;
    let line = format!("{} about {} a year in fees ({:.2}% of what's invested){}.{}",
        if all { "Investing costs".to_string() } else { format!("{} costs", super::account_name(scope.unwrap_or(Account::Ibkr))) },
        fmt::money(fees_yr), if value > 0. { fees_yr / value * 100. } else { 0. },
        if commissions > 0. { format!(": {} in fund and platform fees and {} in commissions at the last 3 months' pattern", fmt::money(running), fmt::money(commissions)) } else { String::new() },
        if drag > 0. { format!(" Cash not invested forgoes about {} a year at the {rate:.2}% T-bill rate{}.", fmt::money(drag),
            if fees_yr > 0. && drag > fees_yr { format!(", about {:.0} times the fees", drag / fees_yr) } else { String::new() }) } else { String::new() });

    let row = |label: &str, sub: String, v: f64, strong: bool, c: Option<AdaptiveColor>| {
        let w = if strong { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
        view().flex_row().items_center().gap(px(8.0)).py(px(7.0))
            .child(view().flex_1().min_w(px(0.0))
                .child(text(label.to_string()).text_size(px(ts::BODY)).font_weight(w))
                .when(!sub.is_empty(), |v| v.child(ui::caption_wrap(sub))))
            .child(text(format!("{} /yr", if v < 0. { fmt::outflow(v) } else { fmt::money(v) })).text_size(px(ts::BODY)).font_weight(w).tabular_nums().number_of_lines(1u32)
                .text_color(c.unwrap_or(theme().foreground)))
    };
    let hr = || view().h(px(1.0)).bg(theme().border);
    let fees_sub = if has_fund && matches!(scope, None | Some(Account::FlexInvest)) {
        format!("each fund's TER at today's value, the FlexInvest platform fee ({:.2}%)", cost(&["running", "pct"]).unwrap_or(0.))
    } else {
        "each fund's TER at today's value".to_string()
    };
    let paid = cost(&["paid", "total_hkd"]).filter(|_| all);
    let summary = ui::card().flex_1().min_w(px(320.0)).gap(px(0.0))
        .child(ui::section("What it costs", &paid.map(|p| format!("{} paid so far", fmt::money(p))).unwrap_or_default()))
        .child(row("Fund and platform fees", fees_sub, running, false, None))
        .when(show_broker, |v| v.child(hr()).child(row("Commissions", format!("{} buys in the last {} days, scaled to a year", m.fees_yr.trades_in_window, m.fees_yr.window_days), commissions, false, None)))
        .child(hr())
        .child(row("Fees, total", "what leaves your money".into(), -fees_yr, true, Some(ui::money_out())))
        .when(drag > 0., |v| v.child(view().h(px(sp::M)))
            .when(bank_drag > 0., |v| v.child(row("Bank cash at the T-bill rate", format!("{} in the banks at {rate:.2}%", fmt::compact(cost(&["cash_drag", "cash_hkd"]).unwrap_or(0.))), bank_drag, false, None)).child(hr()))
            .when(broker_drag > 0., |v| v.child(row("Broker cash at the T-bill rate", format!("{} waiting in the broker account", fmt::compact(m.broker_cash)), broker_drag, false, None)).child(hr()))
            .child(row("Cash drag, total", "an opportunity cost, not a fee".into(), drag, true, Some(theme().muted_foreground))));
    let per = ui::card().flex_1().min_w(px(300.0)).gap(px(2.0))
        .child(ui::section("Fees per holding", "TER · per year"))
        .children(holdings.iter().enumerate().map(|(i, (name, ter, fee))| {
            row_line(i)(view().flex_row().items_center().gap(px(8.0)).py(px(6.0))
                .child(match m.p.holdings.iter().find(|h| Some(h.symbol.as_str()) == name.split_whitespace().last()) {
                    Some(h) if !name.starts_with("HSBC") => super::mark(m, h, 18.0),
                    _ if name.starts_with("HSBC") => logo::tile(logo::for_source("hsbc"), 18.0),
                    _ => logo::tile(logo::for_text(name), 18.0),
                })
                .child(text(m.p.holdings.iter().find(|h| !name.starts_with("HSBC") && Some(h.symbol.as_str()) == name.split_whitespace().last())
                    .map(|h| format!("{} · {}", h.symbol, h.name)).unwrap_or_else(|| name.clone())).flex_1().min_w(px(0.0)).text_size(px(ts::BODY))
                    // the phone wraps a fund's long name
                    .when(!crate::shell::compact(), |t| t.number_of_lines(1u32)))
                .child(ui::caption(ter.map(|x| format!("{x:.2}%")).unwrap_or("unknown".into())).w(px(56.0)).text_right().tabular_nums())
                .child(text(fee.map(fmt::int).unwrap_or("—".into())).w(px(64.0)).text_right().text_size(px(ts::BODY)).tabular_nums()))
        }))
        .when(holdings.is_empty(), |v| v.child(ui::caption("No fund fees here.")));
    view().gap(px(sp::GRID))
        .child(head("Costs", "fees, and what idle cash forgoes",
            &format!("Fees: {}. Cash drag: what {} would earn at today's 3-month US T-bill yield; an opportunity cost, not a fee.",
                words(&[Some("each fund's yearly charge (TER/OCF) at today's value"), has_fund.then_some("the FlexInvest platform fee"),
                    show_broker.then_some("broker commissions at the last 91 days' buying, scaled to a year")].into_iter().flatten().collect::<Vec<_>>(), "and"),
                match (all, show_broker) { (true, true) => "bank cash and the broker's uninvested cash", (true, false) => "bank cash", _ => "the broker's uninvested cash" }),
            line))
        .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID)).child(summary).child(per))
}

// ------------------------------------------------------------ commissions

/// Orders on venues the schedules don't cover: what they paid, nothing
/// re-priced.
fn unpriced(m: &Model, all: &Totals, inv: super::Inv) -> View {
    let rows = &m.repriced;
    let proj = &m.fees_yr;
    let warn = ui::tok("warning");
    let mut venues: Vec<String> = rows.iter().filter(|r| r.venue != Venue::Unknown).map(|r| r.venue.label().to_string()).collect();
    venues.sort();
    venues.dedup();
    let small = rows.iter().filter(|r| r.actual_pct() > TARGET_PCT).count();
    let line = format!("{} so far on {} orders, {:.2}% of what was bought; about {} a year at the last {} days' pattern. {} of them paid more than {TARGET_PCT}% of the order.",
        fmt::money(all.actual_hkd), fmt::count(all.trades as f64), all.actual_pct(), fmt::money(proj.actual_yr_hkd), proj.window_days, fmt::count(small as f64));
    let tiles = view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::explained("Paid so far", "Every commission charged on the broker trades, at each trade's exchange rate.", fmt::money(all.actual_hkd))
            .sub(format!("{:.2}% of {} traded", all.actual_pct(), fmt::money(all.value_hkd))).min_w(200.).render())
        .child(Tile::explained("Next 12 months", "The buys of the last 91 days, scaled to a year: same symbols, same sizes, same fees.", format!("{}/yr", fmt::money(proj.actual_yr_hkd)))
            .sub(format!("{:.2}% of {} a year bought", proj.actual_pct(), fmt::money(proj.money_yr_hkd))).min_w(200.).render())
        .child(Tile::new(format!("Over {TARGET_PCT}% of the order"), format!("{small} of {}", all.trades)).sub("small orders pay the minimum").min_w(200.)
            .open(move || inv.tab.set(super::Tab::Habits)).render());
    let order_rows: Vec<Vec<Cell>> = rows.iter().rev().take(ORDERS).map(|r| {
        let fee_pct = r.actual_pct();
        vec![
            cell(date_label(&r.date)),
            cell(format!("{} {}", if r.buy { "Buy" } else { "Sell" }, r.symbol)),
            cell(amount(r.value, &r.currency)),
            cell(fmt::dec2(r.actual)),
            if fee_pct > TARGET_PCT { toned(format!("{fee_pct:.2}%"), warn) } else { cell(format!("{fee_pct:.2}%")) },
        ]
    }).collect();
    view().gap(px(sp::GRID))
        .child(head("Commissions", "what each broker order paid",
            "The commission on each broker trade, from the broker's own records.", line))
        .child(view().flex_row().child(ui::button("Buying habits", None, Btn::Outline, move || inv.tab.set(super::Tab::Habits))))
        .child(tiles)
        .child(ui::card().gap(px(8.0))
            .child(ui::section("Latest orders", &format!("newest {} of {} · fees in the trading currency", order_rows.len(), rows.len())))
            .child(table(&[("Date", 0.), ("Order", 90.), ("Value", 104.), ("Fee", 56.), ("Fee %", 56.)], order_rows)))
        .child(note(format!("Re-pricing on IBKR's Fixed and Tiered plans covers US and London listings; these orders trade {}, so the comparison and the order-size table are left out.",
            if venues.is_empty() { "elsewhere".to_string() } else { format!("on {}", words(&venues.iter().map(String::as_str).collect::<Vec<_>>(), "and")) })))
}

fn venue_label(v: Venue, ccy: &str) -> String {
    match v {
        Venue::Lse => format!("London, {ccy}"),
        Venue::Us => "US".into(),
        other => other.label().into(),
    }
}

/// The broker's commissions: what set them, the order size under 0.25%,
/// Fixed against Tiered, the latest orders, the schedules used.
fn commissions(m: &Model, inv: super::Inv) -> View {
    let rows = &m.repriced;
    let all = Totals::of(rows);
    let proj = &m.fees_yr;
    let warn = ui::tok("warning");
    let model_matches = rows.iter().all(|r| r.fixed.is_some_and(|f| (f.0 - r.actual).abs() < 0.01));
    if rows.iter().all(|r| r.fixed.is_none()) {
        return unpriced(m, &all, inv);
    }
    let line = format!(
        "{} of {} orders paid the per-order minimum (or the 1% cap under it): {} so far, {:.2}% of what was bought. At the last {} days' pattern that is about {} a year. On IBKR Tiered (approximate) the same orders come to about {}, {} less.",
        fmt::count(all.floor_count as f64), fmt::count(all.trades as f64), fmt::money(all.actual_hkd), all.actual_pct(), proj.window_days,
        fmt::money(proj.actual_yr_hkd), fmt::money(all.tiered_hkd), fmt::money(all.tiered_saving_hkd()));
    let tiles = view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::explained("Paid so far", "Every commission charged on the broker trades, at each trade's exchange rate.", fmt::money(all.actual_hkd))
            .sub(format!("{:.2}% of {} traded", all.actual_pct(), fmt::money(all.value_hkd))).min_w(180.).render())
        .child(Tile::explained("Set by the minimum", "Orders whose commission the per-order minimum decided (or IBKR's 1% cap, which only bites under the minimum). For these the per-share rate never mattered: a bigger order would have paid the same fee.",
            format!("{} of {}", all.floor_count, all.trades))
            .sub(if model_matches { "the Fixed schedule reproduces every fee" } else { "per the Fixed schedule" }).min_w(180.).render())
        .child(Tile::explained("Next 12 months", "The buys of the last 91 days, scaled to a year: same symbols, same sizes, same fees.", format!("{}/yr", fmt::money(proj.actual_yr_hkd)))
            .sub(format!("{:.2}% of {} a year bought", proj.actual_pct(), fmt::money(proj.money_yr_hkd))).min_w(180.).render())
        .child(Tile::explained("On Tiered (approx.)", "The same orders priced with IBKR's Tiered components: a lower minimum plus exchange and clearing fees. Approximate: check IBKR's current schedule.",
            format!("{}/yr", fmt::money(proj.tiered_yr_hkd)))
            .sub(format!("history {} instead of {}", fmt::money(all.tiered_hkd), fmt::money(all.fixed_hkd))).min_w(180.).render());

    // the order size for a fee under 0.25%, per venue
    let mut venues: BTreeMap<(String, String), Vec<&fees::Repriced>> = BTreeMap::new();
    for r in rows.iter().filter(|r| r.buy) {
        venues.entry((format!("{:?}", r.venue), r.currency.clone())).or_default().push(r);
    }
    let size_rows: Vec<Vec<Cell>> = venues.values().filter_map(|v| {
        let r0 = v[0];
        let fixed = fees::schedule(Plan::Fixed, r0.venue, &r0.currency)?;
        let tiered = fees::schedule(Plan::Tiered, r0.venue, &r0.currency)?;
        let mut sizes: Vec<f64> = v.iter().map(|r| r.value).collect();
        sizes.sort_by(f64::total_cmp);
        let median = sizes[sizes.len() / 2];
        let price = v.iter().map(|r| r.price).sum::<f64>() / v.len() as f64;
        let (fee_now, _) = fees::commission(fixed, median / price, price);
        let share = fee_now / median * 100.;
        let ccy = &r0.currency;
        Some(vec![
            cell(venue_label(r0.venue, ccy)),
            cell(fmt::count(v.len() as f64)),
            cell(amount(median, ccy)),
            cell(amount(fee_now, ccy)),
            toned(format!("{share:.2}%"), if share > TARGET_PCT { warn } else { ui::money_in() }),
            cell(fees::order_size_for(fixed, price, TARGET_PCT).map(|s| amount(s, ccy)).unwrap_or("—".into())),
            cell(fees::order_size_for(tiered, price, TARGET_PCT).map(|s| amount(s, ccy)).unwrap_or("—".into())),
        ])
    }).collect();
    let sizes = ui::card().gap(px(8.0))
        .child(ui::section_info("Order size for fees under 0.25%", "per venue, at your typical order",
            "Typical order: the median buy at that venue. The last two columns: the smallest single order whose commission is at most 0.25% of it, at the holdings' average price. Fewer, larger orders reach it; the same money in smaller orders pays the minimum each time."))
        .child(table(&[("Venue", 0.), ("Buys", 44.), ("Typical", 100.), ("Fee", 76.), ("Fee %", 56.), ("≤0.25% Fixed", 104.), ("on Tiered", 100.)], size_rows));

    // Fixed against Tiered, per holding
    let mut by_sym: BTreeMap<&str, Totals> = BTreeMap::new();
    for r in rows {
        by_sym.entry(r.symbol.as_str()).or_default().add(r);
    }
    let mut sym: Vec<(&str, Totals)> = by_sym.into_iter().collect();
    sym.sort_by(|a, b| b.1.actual_hkd.total_cmp(&a.1.actual_hkd));
    let vs_row = |name: String, x: &Totals| vec![
        cell(name), cell(fmt::count(x.trades as f64)), cell(fmt::dec2(x.actual_hkd)), cell(fmt::dec2(x.fixed_hkd)), cell(fmt::dec2(x.tiered_hkd)),
        toned(fmt::dec2(x.tiered_saving_hkd()), ui::signed_color(x.tiered_saving_hkd())),
    ];
    let mut vs_rows: Vec<Vec<Cell>> = sym.iter().map(|(s, x)| vs_row(s.to_string(), x)).collect();
    vs_rows.push(vs_row("Total".into(), &all));
    let vs = ui::card().gap(px(8.0))
        .child(ui::section_info("Fixed vs Tiered", &format!("your trades re-priced on both plans, {}", fmt::base_ccy()),
            "Fixed is the account's plan: its model reproduces what was charged. Tiered adds exchange and clearing fees on top of a lower commission and minimum; on small orders the minimum dominates, so the gap is mostly the difference in minimums. Difference = Fixed minus Tiered (positive: Tiered is cheaper). Currency conversion costs are the same on both and left out."))
        .child(table(&[("Holding", 0.), ("Orders", 52.), ("Paid", 72.), ("Fixed", 72.), ("Tiered", 72.), ("Difference", 80.)], vs_rows));

    // the latest orders
    let order_rows: Vec<Vec<Cell>> = rows.iter().rev().take(ORDERS).map(|r| {
        let fee_pct = r.actual_pct();
        vec![
            cell(date_label(&r.date)),
            cell(format!("{} {}", if r.buy { "Buy" } else { "Sell" }, r.symbol)),
            cell(amount(r.value, &r.currency)),
            cell(fmt::dec2(r.actual)),
            if fee_pct > TARGET_PCT { toned(format!("{fee_pct:.2}%"), warn) } else { cell(format!("{fee_pct:.2}%")) },
            match r.fixed.map(|f| f.1) {
                Some(b) if b.is_floor() => toned(b.label(), warn),
                Some(b) => cell(b.label()),
                None => cell("—"),
            },
            cell(r.tiered.map(|f| fmt::dec2(f.0)).unwrap_or("—".into())),
        ]
    }).collect();
    let orders = ui::card().gap(px(8.0))
        .child(ui::section_info("Latest orders", &format!("newest {} of {} · fees in the trading currency", order_rows.len(), rows.len()),
            "Set by: what decided the commission on the Fixed plan: the per-order minimum, the 1% cap (an order so small that 1% of it is under the minimum), or the rate. Tiered: the same order on the Tiered plan, approximate."))
        .child(table(&[("Date", 0.), ("Order", 90.), ("Value", 104.), ("Fee", 56.), ("Fee %", 56.), ("Set by", 64.), ("Tiered", 56.)], order_rows));

    let sched = ui::card().gap(px(8.0))
        .child(ui::section("IBKR schedules used", &format!("approximate, check IBKR's current schedule · compiled {SCHEDULES_AS_OF}")))
        .children(SCHEDULES.iter().enumerate().map(|(i, s)| row_line(i)(view().flex_row().flex_wrap().gap(px(12.0)).py(px(6.0))
            .child(text(format!("{} · {}", s.plan.label(), venue_label(s.venue, s.currency))).w(px(170.0)).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM))
            .child(ui::caption_wrap(s.note).flex_1().min_w(px(200.0))))))
        .child(note("Left out: higher volume tiers, exchange rebates and per-venue maker/taker fees, regulatory fees on sells, currency conversion costs. UK-listed ETFs carry no stamp duty."));

    view().gap(px(sp::GRID))
        .child(head("Commissions", "what each broker order paid, and why",
            "Each broker trade re-priced on IBKR's Fixed plan (the account's) and on Tiered. The minimum per order decides most small orders: past it, the per-share rate applies.",
            line))
        .child(tiles)
        .child(sizes)
        .child(vs)
        .child(orders)
        .child(sched)
}
