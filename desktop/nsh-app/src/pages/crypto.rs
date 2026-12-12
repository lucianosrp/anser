//! Crypto, as desktop/app/src/pages/crypto.rs and dca.rs. Overview: what
//! the coins are worth, what they cost and earned (recurring buys alone,
//! and all coins incl. ones deposited from elsewhere), how fresh the prices
//! are, where the coins sit, and the latest real moves. BTC DCA: is the
//! dollar-cost averaging working (`finance_core::dca`, USD throughout)?

use std::rc::Rc;

use chrono::Duration;
use finance_core::dca::{self, Dca, Scope};
use finance_core::{Bundle, Kind, Ledger};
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

pub const EXPLAIN_EDGE: &str = "A fixed amount on a schedule buys more coins when the price is low and fewer when it is high, so a steady plan should pay less than the average price over the same weeks. This compares the average price you paid with the average weekly close from your first to your last buy. Positive = the averaging worked.";
pub const EXPLAIN_LUMP: &str = "The same total, all invested at the first buy's week, valued today. In a market that mostly rose a lump sum usually wins: DCA trades some of that upside for not having to time the entry. Compare it with the worst drawdown: that is what averaging spared you.";

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    Overview,
    Dca,
}

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Crypto {
    tab: Signal<Tab>,
    scope: Signal<Scope>,
}

impl Crypto {
    pub fn new() -> Self {
        // dev/screenshot aid: FINANCE_DESKTOP_CRYPTO_TAB=dca
        let tab = if std::env::var("FINANCE_DESKTOP_CRYPTO_TAB").is_ok_and(|v| v == "dca") { Tab::Dca } else { Tab::Overview };
        Crypto { tab: signal(tab), scope: signal(Scope::default()) }
    }
}

impl Default for Crypto {
    fn default() -> Self {
        Self::new()
    }
}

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

fn btc(v: f64) -> String {
    if fmt::private() { format!("{} BTC", fmt::MASK) } else { format!("{v:.5} BTC") }
}

/// "2022-08-15" -> "Aug 22"
fn mon(date: &str) -> String {
    fmt::month_label(&date[..date.len().min(7)])
}

pub fn render(s: &Rc<Store>, cr: Crypto) -> Vec<AnyElement> {
    let st = s.clone();
    vec![dynamic(move || {
        let tab = cr.tab.get();
        let body: Vec<AnyElement> = match tab {
            Tab::Overview => overview(&st.bundle, &st.ledger),
            Tab::Dca => dca_tab(&st.bundle, &st.ledger, cr.scope.get(), cr),
        };
        view().gap(px(sp::SECTION))
            .child(view().flex_row().child(ui::segmented(&[("Overview", Tab::Overview), ("BTC DCA", Tab::Dca)], tab, move |t| cr.tab.set(t))))
            .children(body)
    }).into_element()]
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

    let mut out: Vec<AnyElement> = Vec::new();
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::new("Holdings", fmt::money(held))
            .sub(format!("{}{} wallets and exchanges", fx.map(|r| format!("≈ {} · ", usd(held / r))).unwrap_or_default(), wallets.len())).min_w(220.).render())
        // one gain tile when no coins came from elsewhere: the two would match
        .children(if (pf_all - pf).abs() < 0.5 {
            vec![Tile::new("Gain", signed_usd(pf))
                .sub(format!("{} on {} bought", pct(tot("roi").unwrap_or(0.)), usd(tot("invested").unwrap_or(0.))))
                .tone(ui::signed_color(pf)).min_w(220.).render()]
        } else {
            vec![Tile::new("Gain · recurring buys", signed_usd(pf))
                .sub(format!("{} on {} bought (DCA only)", pct(tot("roi").unwrap_or(0.)), usd(tot("invested").unwrap_or(0.))))
                .tone(ui::signed_color(pf)).min_w(220.).render(),
            Tile::new("Gain · all coins", signed_usd(pf_all))
                .sub(format!("{} on {} · incl. coins deposited from elsewhere", pct(tot("roi_allin").unwrap_or(0.)), usd(tot("invested_allin").unwrap_or(0.))))
                .tone(ui::signed_color(pf_all)).min_w(220.).render()]
        })
        .child(Tile::new("BTC avg cost", btc_avg.map(usd).unwrap_or_else(|| "—".into()))
            .sub(match (btc_avg, price("BTC")) {
                (Some(a), Some(p)) if a > 0. => format!("now {} · {} vs avg", usd(p), pct((p / a - 1.) * 100.)),
                _ => "recurring buys".into(),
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
                .child(text(usd(p)).text_size(px(ts::BODY)).tabular_nums()))
        }))
        .child(if stale {
            ui::chip(format!("stale{}", as_of.map(|d| format!(" · as of {d}")).unwrap_or_default()), ui::tok("warning"))
        } else {
            ui::chip(format!("live at last sync{}", as_of.map(|d| format!(" · {d}")).unwrap_or_default()), theme().muted_foreground)
        })).into_element());

    // ---- value vs money in, month-end ----
    let recent_rows = &rows[rows.len().saturating_sub(36)..];
    let pts: Vec<(String, f64, f64)> = recent_rows.iter().filter_map(|r| Some((
        fmt::month_label(r.get("month")?.as_str()?), r.get("total_value")?.as_f64()?, r.get("total_invested")?.as_f64()?,
    ))).collect();
    let labels: Vec<String> = pts.iter().map(|p| p.0.clone()).collect();
    let value: Vec<f64> = pts.iter().map(|p| p.1).collect();
    let cost: Vec<f64> = pts.iter().map(|p| p.2).collect();
    let chart = charts::lines(labels, vec![Line::new(cost, theme().muted_foreground).width(1.5), Line::new(value, theme().primary)], None, 220.,
        Axis { format: usd_compact, ..Axis::default() }, "Crypto value against money in", move |i| {
            pts.get(i).map(|p| format!("{} · value {} · cost {}", p.0, usd(p.1), usd(p.2))).unwrap_or_default()
        });
    out.push(view().gap(px(8.0))
        .child(view().flex_row().flex_wrap().items_center().gap(px(16.0))
            .child(ui::section("Value vs money in", "BTC · ETH · BNB, month-end, US$"))
            .child(ui::legend(theme().primary, "value"))
            .child(ui::legend(theme().muted_foreground, "cost of recurring buys")))
        .child(ui::card().child(chart))
        .into_element());

    // ---- where it sits, and recent moves ----
    out.push(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
        .child(view().flex_1().min_w(px(460.0)).gap(px(8.0))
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
            view().flex_row().items_center().gap(px(12.0)).py(px(5.0))
                .child(view().flex_row().items_center().gap(px(8.0)).w(px(176.0)).flex_shrink(1.0).min_w(px(100.0))
                    .child(logo::tile(logo::for_coin(&coin), 20.0))
                    .child(text(label).flex_shrink(1.0).min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
                    .when(cold, |d| d.child(ui::chip("cold", ui::tok("chart-2")))))
                .child(view().flex_1().min_w(px(40.0)).h(px(6.0)).rounded_full().bg(theme().muted)
                    .child(view().h_full().rounded_full().bg(ui::tok("chart-1")).w(relative((v / top).clamp(0., 1.) as f32))))
                .child(num(format!("{} {}", qty(g(s, "native_amount")), gs(s, "currency")), 130.).flex_shrink(1.0).min_w(px(80.0)).text_color(theme().muted_foreground))
                .child(num(fmt::money(v), 100.))
                .child(num(format!("{:.0}%", if sum > 0. { v / sum * 100. } else { 0. }), 44.).text_color(theme().muted_foreground))
        }))
        .child(ui::caption_wrap(format!("Coins (BTC, ETH, BNB) {} · stablecoins and cash parked {} · other coins {}",
            fmt::compact(coins), fmt::compact(stable), fmt::compact(other))).pt(px(8.0)))
}

/// The newest real moves (rewards and reconcile noise hidden), and the
/// last 30 days' buys.
fn recent(ledger: &Ledger) -> View {
    let cutoff = (crate::store::today() - Duration::days(30)).format("%Y-%m-%d").to_string();
    let (mut buys, mut spent) = (0usize, 0.);
    let mut rows: Vec<(&finance_core::Entry, &str)> = Vec::with_capacity(RECENT);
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
        format!("last 30 days: {buys} buys, {} · rewards and reconcile noise hidden", fmt::money(spent))
    } else {
        "no buys in the last 30 days · rewards and reconcile noise hidden".into()
    };
    let n = rows.len();
    view().flex_1().min_w(px(460.0)).gap(px(8.0))
        .child(ui::section("Recent moves", &caption))
        .child(ui::card().gap(px(0.0)).children(rows.into_iter().enumerate().map(|(i, (e, v))| {
            let tone = match v {
                "Buy" | "Deposit" | "Transfer in" | "Cash in" => ui::money_in(),
                "Sell" | "Withdraw" | "Cash out" => ui::money_out(),
                _ => ui::tok("chart-2"),
            };
            view().flex_row().items_center().gap(px(12.0)).py(px(5.0))
                .when(i + 1 < n, |d| d.border_b_1().border_color(theme().border))
                .child(ui::caption(crate::store::day_label(&e.date)).w(px(52.0)).flex_shrink_0())
                .child(view().flex_row().w(px(104.0)).flex_shrink_0().child(ui::chip(v, tone)))
                .child(text(format!("{} {}", qty(e.amount), e.currency)).flex_1().min_w(px(90.0)).text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32))
                .child(ui::caption(e.source.clone()).w(px(72.0)).flex_shrink(1.0).min_w(px(0.0)))
                .child(text(e.hkd.filter(|h| h.abs() >= 0.01).map(|h| fmt::money(h.abs())).unwrap_or_else(|| "—".into()))
                    .w(px(84.0)).flex_shrink_0().text_right().text_size(px(ts::BODY)).tabular_nums())
        })))
}

// ---------------------------------------------------------------- BTC DCA

fn dca_tab(b: &Bundle, ledger: &Ledger, scope: Scope, cr: Crypto) -> Vec<AnyElement> {
    let live = b.f64(&["crypto", "assets", "BTC", "price"]).or_else(|| b.f64(&["crypto", "price", "BTC"]));
    let Some(d) = dca::analyze(ledger, live, scope) else {
        return vec![ui::card().gap(px(4.0)).child(ui::title("No BTC buys found"))
            .child(ui::caption_wrap("The DCA view needs BTC buys in the crypto ledger and BTC's weekly prices: sync first.")).into_element()];
    };
    let first = d.buys[0].date.clone();
    let edge = d.edge_pct();
    let (active, span) = d.months_active();
    let median_month = {
        let mut m: Vec<f64> = d.months.iter().map(|m| m.cost).collect();
        m.sort_by(f64::total_cmp);
        m.get(m.len() / 2).copied().unwrap_or(0.)
    };
    let mut out: Vec<AnyElement> = Vec::new();
    out.push(view().flex_row().flex_wrap().items_center().gap(px(12.0))
        .child(ui::segmented(&[(Scope::Plan.label(), Scope::Plan), (Scope::All.label(), Scope::All)], scope, move |s| cr.scope.set(s)))
        .child(ui::caption(format!("{} buys since {} · priced in USD · BTC at {}", d.buys.len(), mon(&first), usd(d.price))))
        .into_element());
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::explained("DCA edge", EXPLAIN_EDGE, pct(edge))
            .sub(format!("paid {} on average vs {} average close", usd(d.avg_cost()), usd(d.mean_close))).tone(ui::signed_color(edge)).min_w(220.).render())
        .child(Tile::new("Position", usd(d.value()))
            .sub(format!("{} · {} on {} in", pct(d.gain_pct()), usd(d.gain()), usd(d.bought))).tone(ui::signed_color(d.gain())).min_w(220.).render())
        .child(Tile::explained("vs lump sum", EXPLAIN_LUMP, pct(d.vs_lump_pct()))
            .sub(format!("all-in at {} would be {} · worst dip {:.0}%", mon(&first), usd(d.lump_value()), d.worst_drawdown_pct()))
            .tone(ui::signed_color(d.vs_lump_pct())).min_w(220.).render())
        .child(Tile::new("Consistency", format!("{active} of {span} months"))
            .sub(format!("median {} a month · {} of {} buys in profit", usd(median_month), d.buys_in_profit(), d.buys.len())).min_w(220.).render())
        .into_element());
    out.push(price_chart(&d).into_element());
    out.push(value_chart(&d).into_element());
    out.push(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
        .child(view().flex_1().min_w(px(380.0)).child(monthly_chart(&d)))
        .child(view().flex_1().min_w(px(380.0)).child(each_buy_chart(&d)))
        .into_element());
    out.push(venues(&d).into_element());
    out
}

/// The weekly charts' ticks: the first week, the first of each year, the
/// last, dropping any that would crowd its neighbour.
fn year_ticks(dates: &[String]) -> Vec<usize> {
    let n = dates.len();
    let gap = (n / 8).max(1);
    let mut out: Vec<usize> = vec![0];
    for i in 1..n {
        if dates[i][..4] != dates[i - 1][..4] && i - out[out.len() - 1] >= gap {
            out.push(i);
        }
    }
    if n > 1 {
        if n - 1 - out[out.len() - 1] < gap && out.len() > 1 {
            out.pop();
        }
        out.push(n - 1);
    }
    out
}

fn month_labels(dates: &[String]) -> Vec<String> {
    dates.iter().map(|d| mon(d)).collect()
}

/// Weekly close (log) with the running average paid and every buy as a
/// dot sized by its amount.
fn price_chart(d: &Dca) -> View {
    let dates: Vec<String> = d.points.iter().map(|w| w.date.clone()).collect();
    let n = dates.len();
    let max_usd = d.buys.iter().map(|b| b.cost).fold(1., f64::max);
    let (mut dv, mut dr) = (vec![f64::NAN; n], vec![f64::NAN; n]);
    let mut paid = vec![0.; n];
    for b in &d.buys {
        // the week the buy falls in
        let Some(i) = dates.partition_point(|w| w.as_str() <= b.date.as_str()).checked_sub(1) else { continue };
        paid[i] += b.cost;
        dv[i] = b.price();
    }
    for i in 0..n {
        if paid[i] > 0. {
            dr[i] = 2. + 4. * (paid[i] / max_usd).sqrt();
        }
    }
    let closes: Vec<f64> = d.points.iter().map(|w| w.close).collect();
    let avg: Vec<f64> = d.points.iter().map(|w| if w.avg_cost > 0. { w.avg_cost } else { f64::NAN }).collect();
    let pts: Vec<(String, f64, f64)> = d.points.iter().map(|w| (w.date.clone(), w.close, w.avg_cost)).collect();
    let chart = charts::lines(month_labels(&dates), vec![Line::new(closes, theme().foreground.opacity(0.55)).width(1.4), Line::new(avg, theme().primary).width(1.8)],
        Some((dv, dr, ui::money_in())), 300., Axis { log: true, zero: false, format: usd_compact, ticks: year_ticks(&dates) },
        "BTC weekly close, your average price and every buy", move |i| {
            pts.get(i).map(|(dt, c, a)| format!("week of {} · close {} · your average {}", crate::store::date_label(dt), usd(*c), usd(*a))).unwrap_or_default()
        });
    view().gap(px(8.0))
        .child(view().flex_row().flex_wrap().items_center().gap(px(16.0))
            .child(ui::section("Price and what you paid", "log scale · hover for a week"))
            .child(ui::legend(theme().foreground.opacity(0.55), &format!("BTC weekly close {}", usd(d.price))))
            .child(ui::legend(theme().primary, &format!("your average {}", usd(d.avg_cost()))))
            .child(ui::legend(ui::money_in(), &format!("{} buys (size = amount)", d.buys.len()))))
        .child(ui::card().child(chart))
}

/// What the plan is worth each week against the money put in.
fn value_chart(d: &Dca) -> View {
    let dates: Vec<String> = d.points.iter().map(|w| w.date.clone()).collect();
    let value: Vec<f64> = d.points.iter().map(|w| w.value()).collect();
    let inv: Vec<f64> = d.points.iter().map(|w| w.invested).collect();
    let pts: Vec<(String, f64, f64)> = d.points.iter().map(|w| (w.date.clone(), w.value(), w.invested)).collect();
    let chart = charts::lines(month_labels(&dates), vec![Line::new(value, ui::money_in()).width(1.8).fill(), Line::new(inv, theme().muted_foreground).width(1.5)],
        None, 240., Axis { format: usd_compact, ticks: year_ticks(&dates), ..Axis::default() }, "The plan's value against money in", move |i| {
            pts.get(i).map(|(dt, v, m)| format!("week of {} · value {} · money in {}", crate::store::date_label(dt), usd(*v), usd(*m))).unwrap_or_default()
        });
    view().gap(px(8.0))
        .child(view().flex_row().flex_wrap().items_center().gap(px(16.0))
            .child(ui::section("Value vs money in", "the plan's coins at each week's close"))
            .child(ui::legend(ui::money_in(), &format!("value {}", usd(d.value()))))
            .child(ui::legend(theme().muted_foreground, &format!("money in {}", usd(d.bought - d.sold))))
            .child(ui::caption(format!("in profit {:.0}% of weeks", d.points_in_profit_pct()))))
        .child(ui::card().child(chart))
}

/// USD bought per month, every month of the span (gaps show pauses).
fn monthly_chart(d: &Dca) -> View {
    let (Some(a), Some(z)) = (d.months.first(), d.months.last()) else { return view() };
    let (mut y, mut m) = (a.month[..4].parse::<i32>().unwrap_or(2000), a.month[5..7].parse::<u32>().unwrap_or(1));
    let (mut labels, mut vals) = (Vec::new(), Vec::new());
    loop {
        let key = format!("{y:04}-{m:02}");
        vals.push(d.months.iter().find(|x| x.month == key).map_or(0., |x| x.cost));
        labels.push(fmt::month_label(&key));
        if key >= z.month {
            break;
        }
        (y, m) = if m == 12 { (y + 1, 1) } else { (y, m + 1) };
    }
    let (names, v2) = (labels.clone(), vals.clone());
    let last = vals.len().saturating_sub(1);
    let chart = charts::stacked_bars(labels, vec![("v", vals, theme().primary)], 220., "USD bought per month", move |i| {
        let i = i.unwrap_or(last);
        format!("{} · {}", names.get(i).cloned().unwrap_or_default(), usd(v2.get(i).copied().unwrap_or(0.)))
    });
    view().gap(px(8.0)).child(ui::section("Bought per month", "USD · empty months are pauses")).child(ui::card().child(chart))
}

/// Every buy's result at today's price, oldest first.
fn each_buy_chart(d: &Dca) -> View {
    let ret: Vec<f64> = d.buys.iter().map(|b| (d.price / b.price() - 1.) * 100.).collect();
    let labels: Vec<String> = d.buys.iter().map(|b| mon(&b.date)).collect();
    let dates: Vec<String> = d.buys.iter().map(|b| b.date.clone()).collect();
    let up: Vec<f64> = ret.iter().map(|v| v.max(0.)).collect();
    let down: Vec<f64> = ret.iter().map(|v| v.min(0.)).collect();
    let last = ret.len().saturating_sub(1);
    let chart = charts::stacked_bars(labels, vec![("up", up, ui::money_in()), ("down", down, ui::money_out())], 220., "Each buy's return today", move |i| {
        let i = i.unwrap_or(last);
        format!("{} · {}", dates.get(i).map(|d| crate::store::date_label(d)).unwrap_or_default(), pct(ret.get(i).copied().unwrap_or(0.)))
    });
    view().gap(px(8.0)).child(ui::section("Every buy today", "return of each buy at today's price")).child(ui::card().child(chart))
}

/// Where the buys happened: count, money, coins, average price.
fn venues(d: &Dca) -> View {
    let mut rows: Vec<(String, usize, f64, f64)> = Vec::new();
    for b in &d.buys {
        let key = format!("{} · {}", b.venue, b.kind);
        match rows.iter_mut().find(|r| r.0 == key) {
            Some(r) => {
                r.1 += 1;
                r.2 += b.cost;
                r.3 += b.qty;
            }
            None => rows.push((key, 1, b.cost, b.qty)),
        }
    }
    rows.sort_by(|a, b| b.2.total_cmp(&a.2));
    let cell = |s: String, w: f32| text(s).w(px(w)).flex_shrink_0().text_right().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32);
    let head = view().flex_row().gap(px(12.0)).pb(px(4.0))
        .child(ui::caption("Where").flex_1())
        .child(ui::caption("Buys").w(px(60.0)).text_right())
        .child(ui::caption("Paid").w(px(100.0)).text_right())
        .child(ui::caption("Coins").w(px(120.0)).text_right())
        .child(ui::caption("Avg price").w(px(100.0)).text_right());
    view().gap(px(8.0))
        .child(ui::section("Where you bought", "recurring and one-off buys"))
        .child(ui::card().gap(px(0.0)).child(head)
            .children(rows.into_iter().map(|(k, n, u, c)| view().flex_row().items_center().gap(px(12.0)).py(px(6.0)).border_t_1().border_color(theme().border)
                .child(text(k).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
                .child(cell(n.to_string(), 60.))
                .child(cell(usd(u), 100.))
                .child(cell(btc(c), 120.))
                .child(cell(usd(u / c), 100.))))
            .when(d.rewards_qty > 0. || d.sold_qty > 0., |v| v.child(ui::caption_wrap(format!(
                "Rewards added {} for free; sells took out {} for {}.", btc(d.rewards_qty), btc(d.sold_qty), usd(d.sold))).pt(px(8.0)))))
}
