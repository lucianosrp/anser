//! Crypto, as desktop/app/src/pages/crypto.rs and dca.rs. Overview: what
//! the coins are worth, what they cost and earned (recurring buys alone,
//! and all coins incl. ones deposited from elsewhere), how fresh the prices
//! are, where the coins sit, and the latest real moves. Whether the
//! regular buying works is the BTC holding's view on Investments.

use std::rc::Rc;

use chrono::Duration;
use anser_core::{Bundle, Kind, Ledger};
use nsh_base::theme;
use nsh_core::prelude::*;
use serde_json::Value;

use crate::charts::{self, Axis, Line};
use crate::store::Store;
use crate::ui::{self, Tile, sp, ts};
use crate::zoom::px;
use crate::{fmt, logo};

const RECENT: usize = 12;
const COINS: [&str; 3] = ["BTC", "ETH", "BNB"];
const STABLE: [&str; 7] = ["USDC", "USDT", "FDUSD", "BUSD", "USD", "EUR", "HKD"];

/// Ledger categories worth showing, and the verb for each. Everything else
/// is the exchange's bookkeeping: Earn rewards of a few satoshi, reconcile
/// adjustments, the cash legs of buys and conversions.
fn verb(category: &str) -> Option<&'static str> {
    Some(match category {
        "auto-invest" | "spot-buy" | "fiat" | "convert-in" | "revolut-btc" => "Buy",
        "spot-sell" | "convert-out" => "Sell",
        "withdraw" => "Withdraw",
        "deposit" => "Deposit",
        "transfer-in" => "Transfer in",
        "trezor-tx" => "Cold wallet",
        "cash-deposit" => "Cash in",
        "cash-withdraw" => "Cash out",
        _ => return None,
    })
}

/// "US$ 1,234", masked in private mode by `fmt::int`.
fn usd(v: f64) -> String {
    if v < 0. { format!("−US$ {}", fmt::int(-v)) } else { format!("US$ {}", fmt::int(v)) }
}

fn signed_usd(v: f64) -> String {
    format!("{}US$ {}", if v >= 0. { "+" } else { "−" }, fmt::int(v.abs()))
}

fn usd_compact(v: f64) -> String {
    format!("${}", fmt::compact(v))
}

fn base_compact(v: f64) -> String {
    format!("{}{}", fmt::sym(), fmt::compact(v))
}

fn pct(v: f64) -> String {
    format!("{v:+.1}%")
}

/// Coin quantities: enough decimals to see a weekly satoshi buy.
fn qty(v: f64) -> String {
    if fmt::private() {
        return fmt::MASK.into();
    }
    let a = v.abs();
    let s = if a >= 100. { fmt::dec2(a) } else if a >= 1. { format!("{a:.4}") } else { format!("{a:.6}") };
    if v < 0. { format!("−{s}") } else { s }
}

/// The page; `open_btc` opens the BTC plan (Investments › Holdings › BTC).
pub fn render(s: &Store, open_btc: Rc<dyn Fn()>) -> Vec<AnyElement> {
    let mut out = overview(&s.bundle, &s.ledger);
    if s.invest.p.btc.is_some() {
        out.insert(out.len().min(2), ui::card_interactive(move || open_btc()).flex_row().items_center().gap(px(12.0))
            .child(logo::tile(logo::for_coin("BTC"), 28.0))
            .child(view().flex_1().gap(px(2.0))
                .child(ui::title("The BTC plan"))
                .child(ui::caption("Is the regular buying working? Price and what you paid, against a lump sum, every buy: on Investments › Holdings › BTC.")))
            .child(ui::caption("→")).into_element());
    }
    out
}

// ---------------------------------------------------------------- overview

fn overview(b: &Bundle, ledger: &Ledger) -> Vec<AnyElement> {
    let tot = |k: &str| b.f64(&["crypto", "totals", k]);
    let price = |a: &str| b.f64(&["crypto", "price", a]);
    let wallets: Vec<&Value> = b.arr(&["net_worth", "by_source"]).iter()
        .filter(|s| s.get("kind").and_then(Value::as_str) == Some("crypto"))
        .collect();
    let held = b.f64(&["net_worth", "crypto_hkd"]);
    if held.is_none() && wallets.is_empty() && tot("value").is_none() {
        return vec![ui::card().child(ui::caption("No crypto data yet: sync first.")).into_element()];
    }
    let g = |s: &Value, k: &str| s.get(k).and_then(Value::as_f64).unwrap_or(0.);
    let gs = |s: &Value, k: &str| s.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let held = held.unwrap_or_else(|| wallets.iter().map(|s| g(s, "hkd_value")).sum());

    // base per USD: the server's current-month rate (bundle `fx`); older
    // bundles lack it, so read it off the BTC holdings
    let fx = b.f64(&["fx", "USD"]).filter(|r| *r > 0.).or_else(|| price("BTC").and_then(|p| {
        let (h, n) = wallets.iter().filter(|s| gs(s, "currency") == "BTC").fold((0., 0.), |(h, n), s| (h + g(s, "hkd_value"), n + g(s, "native_amount")));
        (n > 0. && p > 0.).then(|| h / (n * p))
    }));

    let rows = b.arr(&["crypto", "rows"]);
    // BTC average cost of the recurring buys: the per-asset block, else
    // the last monthly row
    let btc_avg = b.f64(&["crypto", "assets", "BTC", "avg"]).filter(|a| *a > 0.).or_else(|| rows.last().and_then(|r| {
        let (inv, coins) = (r.get("BTC_invested")?.as_f64()?, r.get("BTC_coins")?.as_f64()?);
        (coins > 0.).then(|| inv / coins)
    }));
    let pf = tot("profit").unwrap_or(0.);
    let pf_all = tot("profit_allin").unwrap_or(0.);
    let in_all = tot("invested_allin").unwrap_or(0.);

    // The bundle's crypto figures are USD: shown in the base currency (at the
    // bundle's own rate) with the USD figure beside, or USD alone without a rate.
    let m = |v: f64| match fx { Some(r) => fmt::money(v * r), None => usd(v) };
    let sm = |v: f64| match fx { Some(r) => fmt::signed_money(v * r), None => signed_usd(v) };
    let with_usd = |v: f64, signed: bool| if fx.is_some() { format!(" · {}", if signed { signed_usd(v) } else { usd(v) }) } else { String::new() };

    // every coin's gain as Investments has it: each month's money at that
    // month's rate (servers before v0.1.10: all at today's)
    let (gain_all, put_in, roi_all) = match (fx, tot("invested_base"), tot("value_allin")) {
        (Some(r), Some(cost), Some(v)) => {
            let gain = v * r - cost;
            (fmt::signed_money(gain), fmt::money(cost), if cost > 0. { gain / cost * 100. } else { 0. })
        }
        _ => (sm(pf_all), m(in_all), tot("roi_allin").unwrap_or(0.)),
    };

    let mut out: Vec<AnyElement> = Vec::new();
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::new("Holdings", fmt::money(held))
            .sub(format!("{}{} wallets and exchanges", fx.map(|r| format!("≈ {} · ", usd(held / r))).unwrap_or_default(), wallets.len())).min_w(220.).render())
        // one gain tile when no coins came from elsewhere: the two would match
        .children(if (pf_all - pf).abs() < 0.5 {
            vec![Tile::new("Gain", sm(pf))
                .sub(format!("{} on {} bought{}", pct(tot("roi").unwrap_or(0.)), m(tot("invested").unwrap_or(0.)), with_usd(pf, true)))
                .tone(ui::signed_color(pf)).min_w(220.).render()]
        } else {
            vec![Tile::new("Gain · recurring buys", sm(pf))
                .sub(format!("{} on {} bought (DCA only){}", pct(tot("roi").unwrap_or(0.)), m(tot("invested").unwrap_or(0.)), with_usd(pf, true)))
                .tone(ui::signed_color(pf)).min_w(220.).render(),
            Tile::new("Gain · all coins", gain_all)
                .sub(format!("{} on {} put in, net of coins moved out{}", pct(roi_all), put_in, with_usd(pf_all, true)))
                .tone(ui::signed_color(pf_all)).min_w(220.).render()]
        })
        .child(Tile::new("BTC avg cost · recurring buys", btc_avg.map(m).unwrap_or_else(|| "—".into()))
            .sub(match (btc_avg, price("BTC")) {
                (Some(a), Some(p)) if a > 0. => format!("now {} · {} vs avg{}", m(p), pct((p / a - 1.) * 100.), btc_avg.map(|a| with_usd(a, false)).unwrap_or_default()),
                _ => String::new(),
            }).min_w(220.).render())
        .into_element());

    // ---- prices ----
    let stale = b.at(&["crypto", "prices_stale"]).as_bool().unwrap_or(false);
    let as_of = b.str(&["crypto", "prices_as_of"]);
    out.push(ui::card().child(view().flex_row().flex_wrap().items_center().gap(px(16.0))
        .child(ui::eyebrow("Prices"))
        .children(COINS.iter().filter_map(|a| {
            let p = price(a).filter(|p| *p > 0.)?;
            Some(view().flex_row().items_center().gap(px(6.0)).child(logo::tile(logo::for_coin(a), 18.0))
                .child(text(a.to_string()).text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD))
                .child(text(m(p)).text_size(px(ts::BODY)).tabular_nums())
                .when(fx.is_some(), |d| d.child(ui::caption(usd(p)).tabular_nums())))
        }))
        .child(if stale {
            ui::chip(format!("stale{}", as_of.map(|d| format!(" · as of {d}")).unwrap_or_default()), ui::tok("warning"))
        } else {
            ui::chip(format!("live at last sync{}", as_of.map(|d| format!(" · {d}")).unwrap_or_default()), theme().muted_foreground)
        })).into_element());

    // ---- value vs money in, month-end ----
    let recent_rows = &rows[rows.len().saturating_sub(36)..];
    let pts: Vec<(String, f64, f64)> = recent_rows.iter().filter_map(|r| Some((
        fmt::month_label(r.get("month")?.as_str()?), r.get("total_value")?.as_f64()?,
        r.get("net_in").or_else(|| r.get("total_invested"))?.as_f64()?,
    ))).collect();
    let labels: Vec<String> = pts.iter().map(|p| p.0.clone()).collect();
    let k = fx.unwrap_or(1.);
    let pts: Vec<(String, f64, f64)> = pts.into_iter().map(|(l, v, c)| (l, v * k, c * k)).collect();
    let value: Vec<f64> = pts.iter().map(|p| p.1).collect();
    let cost: Vec<f64> = pts.iter().map(|p| p.2).collect();
    let (axis_fmt, money_of): (fn(f64) -> String, fn(f64) -> String) = if fx.is_some() { (base_compact, fmt::money) } else { (usd_compact, usd) };
    let chart = charts::lines(labels, vec![Line::new(cost, theme().muted_foreground).width(1.5), Line::new(value, theme().primary)], None, 220.,
        Axis { format: axis_fmt, ..Axis::default() }, "Crypto value against money in", move |i| {
            pts.get(i).map(|p| format!("{} · value {} · money in {}", p.0, money_of(p.1), money_of(p.2))).unwrap_or_default()
        });
    out.push(view().gap(px(8.0))
        .child(view().flex_row().flex_wrap().items_center().gap(px(16.0))
            .child(ui::section("Value vs money in", &format!("BTC · ETH · BNB, month-end, {}", if fx.is_some() { fmt::base_ccy() } else { "US$".to_string() })))
            .child(ui::legend(theme().primary, "value"))
            .child(ui::legend(theme().muted_foreground, "money in, net")))
        .child(ui::card().child(chart))
        .into_element());

    // ---- where it sits, and recent moves ----
    out.push(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
        .child(view().flex_1().min_w(crate::shell::fit(460.)).gap(px(8.0))
            .child(ui::section("Where it sits", "per wallet, valued at the prices above"))
            .child(wallets_card(&wallets)))
        .child(recent(ledger))
        .into_element());
    out
}

fn wallets_card(wallets: &[&Value]) -> View {
    let g = |s: &Value, k: &str| s.get(k).and_then(Value::as_f64).unwrap_or(0.);
    let gs = |s: &Value, k: &str| s.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
    let mut ws: Vec<&Value> = wallets.to_vec();
    ws.sort_by(|a, b| g(b, "hkd_value").total_cmp(&g(a, "hkd_value")));
    let bucket = |pred: &dyn Fn(&str) -> bool| -> f64 { wallets.iter().filter(|s| pred(&gs(s, "currency"))).map(|s| g(s, "hkd_value")).sum() };
    let coins = bucket(&|c| COINS.contains(&c));
    let stable = bucket(&|c| STABLE.contains(&c));
    let other = bucket(&|c| !COINS.contains(&c) && !STABLE.contains(&c));
    let sum: f64 = wallets.iter().map(|s| g(s, "hkd_value")).sum();
    let top = ws.first().map(|s| g(s, "hkd_value")).unwrap_or(0.).max(1.);
    let num = |s: String, w: f32| text(s).w(px(w)).flex_shrink_0().text_right().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32);
    ui::card().gap(px(0.0))
        .children(ws.iter().map(|s| {
            let label = gs(s, "label");
            let cold = gs(s, "key").starts_with("trezor");
            let v = g(s, "hkd_value");
            let coin = label.split_whitespace().last().unwrap_or("").to_owned();
            let compact = crate::shell::compact();
            view().flex_row().items_center().gap(px(if compact { 8.0 } else { 12.0 })).py(px(5.0))
                .child(view().flex_row().items_center().gap(px(8.0)).w(px(if compact { 0. } else { 176. })).flex_shrink(1.0).flex_grow(if compact { 1. } else { 0. }).min_w(px(if compact { 0. } else { 100. }))
                    .child(logo::tile(logo::for_coin(&coin), 20.0))
                    .child(text(label).flex_shrink(1.0).min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
                    .when(cold, |d| d.child(ui::chip("cold", ui::tok("chart-2")))))
                .when(!compact, |d| d.child(view().flex_1().min_w(px(40.0)).h(px(6.0)).rounded_full().bg(theme().muted)
                    .child(view().h_full().rounded_full().bg(ui::tok("chart-1")).w(relative((v / top).clamp(0., 1.) as f32))))
                    .child(num(format!("{} {}", qty(g(s, "native_amount")), gs(s, "currency")), 130.).flex_shrink(1.0).min_w(px(80.0)).text_color(theme().muted_foreground)))
                .child(num(fmt::money(v), if compact { 84. } else { 100. }))
                .child(num(format!("{:.0}%", if sum > 0. { v / sum * 100. } else { 0. }), if compact { 36. } else { 44. }).text_color(theme().muted_foreground))
        }))
        .child(ui::caption_wrap(format!("Coins (BTC, ETH, BNB) {} · stablecoins and cash parked {} · other coins {}",
            fmt::compact(coins), fmt::compact(stable), fmt::compact(other))).pt(px(8.0)))
}

/// The newest real moves (rewards and reconcile noise hidden), and the
/// last 30 days' buys.
fn recent(ledger: &Ledger) -> View {
    let cutoff = (crate::store::today() - Duration::days(30)).format("%Y-%m-%d").to_string();
    let (mut buys, mut spent) = (0usize, 0.);
    let mut rows: Vec<(&anser_core::Entry, &str)> = Vec::with_capacity(RECENT);
    for e in ledger.entries.iter().filter(|e| e.kind == Kind::Crypto) {
        let in_window = e.date >= cutoff;
        if rows.len() >= RECENT && !in_window {
            break;
        }
        let Some(v) = verb(&e.category) else { continue };
        if in_window && v == "Buy" {
            buys += 1;
            spent += e.hkd.unwrap_or(0.).abs();
        }
        if rows.len() < RECENT {
            rows.push((e, v));
        }
    }
    let caption = if buys > 0 {
        format!("latest {} · {buys} buys in the last 30 days, {} · rewards and reconcile noise hidden", rows.len(), fmt::money(spent))
    } else {
        format!("latest {} · no buys in the last 30 days · rewards and reconcile noise hidden", rows.len())
    };
    let n = rows.len();
    view().flex_1().min_w(crate::shell::fit(460.)).gap(px(8.0))
        .child(ui::section("Recent moves", &caption))
        .child(ui::card().gap(px(0.0)).children(rows.into_iter().enumerate().map(|(i, (e, v))| {
            let tone = match v {
                "Buy" | "Deposit" | "Transfer in" | "Cash in" => ui::money_in(),
                "Sell" | "Withdraw" | "Cash out" => ui::money_out(),
                _ => ui::tok("chart-2"),
            };
            let compact = crate::shell::compact();
            let qty_text = format!("{} {}", qty(e.amount), e.currency);
            view().flex_row().items_center().gap(px(if compact { 8.0 } else { 12.0 })).py(px(5.0))
                .when(i + 1 < n, |d| d.border_b_1().border_color(theme().border))
                .child(ui::caption(crate::store::day_label(&e.date)).w(px(52.0)).flex_shrink_0())
                .child(view().flex_row().w(px(if compact { 52. } else { 104. })).flex_shrink_0().child(ui::chip(v, tone)))
                .child(text(qty_text).flex_1().min_w(px(if compact { 0. } else { 90. })).text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32))
                .when(!compact, |d| d.child(ui::caption(e.source.clone()).w(px(72.0)).flex_shrink(1.0).min_w(px(0.0))))
                .child(text(e.hkd.filter(|h| h.abs() >= 0.01).map(|h| fmt::money(h.abs())).unwrap_or_else(|| "—".into()))
                    .w(px(84.0)).flex_shrink_0().text_right().text_size(px(ts::BODY)).tabular_nums())
        })))
}
