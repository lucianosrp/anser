//! One holding as a regular-buying (dollar-cost averaging) plan, for any
//! asset `anser_core::dca` analyses: BTC on its weekly candles, a broker
//! holding on its daily bars. Everything in the asset's quote currency.
//! The Investments page's holding detail draws it.

use anser_core::dca::Dca;
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::charts::{self, Axis, Line};
use crate::fmt;
use crate::ui::{self, Tile, sp, ts};
use crate::zoom::px;

pub const EXPLAIN_EDGE: &str = "A fixed amount on a schedule buys more units when the price is low and fewer when it is high, so a steady plan should pay less than the average price over the same period. This compares the average price you paid (fees aside) with the average close from your first to your last buy. Positive = the averaging worked.";
pub const EXPLAIN_LUMP: &str = "The same total, all invested at the first buy, valued today. In a market that mostly rose a lump sum usually wins: averaging trades some of that upside for not having to time the entry.";
const EXPLAIN_FEES: &str = "Commissions as a share of the money put in. The edge after fees puts them inside the price you paid: when it is lower than the edge, the fees took back more than the averaging won.";

/// How to read and label one plan.
pub struct Unit {
    /// the quote currency: "USD", "GBP"
    pub ccy: String,
    /// "BTC", "VWRA"
    pub asset: String,
    /// weekly bars (BTC) or daily (listings)
    pub weekly: bool,
}

impl Unit {
    fn money(&self, v: f64) -> String {
        let s = fmt::symbol_of(&self.ccy);
        if v < 0. { format!("−{s} {}", fmt::int(-v)) } else { format!("{s} {}", fmt::int(v)) }
    }

    fn signed(&self, v: f64) -> String {
        format!("{}{} {}", if v >= 0. { "+" } else { "−" }, fmt::symbol_of(&self.ccy), fmt::int(v.abs()))
    }

    /// A price: whole units from 1,000, cents below.
    fn price(&self, v: f64) -> String {
        let s = fmt::symbol_of(&self.ccy);
        if v.abs() >= 1000. { format!("{s} {}", fmt::int(v)) } else { format!("{s} {}", fmt::dec2(v)) }
    }

    fn period(&self) -> &'static str {
        if self.weekly { "week" } else { "day" }
    }
}

pub fn pct(v: f64) -> String {
    format!("{v:+.1}%")
}

/// Units held or bought: enough decimals to see a small buy.
pub fn units(v: f64) -> String {
    if fmt::private() {
        return fmt::MASK.into();
    }
    let a = v.abs();
    let s = if a >= 100. { fmt::dec2(a) } else if a >= 1. { format!("{a:.4}") } else { format!("{a:.6}") };
    let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
    if v < 0. { format!("−{s}") } else { s }
}

/// "2022-08-15" -> "Aug 22"
fn mon(date: &str) -> String {
    fmt::month_label(&date[..date.len().min(7)])
}

/// The plan in full: tiles, price, value, money per month, every buy.
pub fn render(d: &Dca, u: &Unit) -> Vec<AnyElement> {
    vec![
        tiles(d, u).into_element(),
        price_chart(d, u).into_element(),
        value_chart(d, u).into_element(),
        view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
            .child(view().flex_1().min_w(crate::shell::fit(360.)).child(monthly_chart(d, u)))
            .child(view().flex_1().min_w(crate::shell::fit(360.)).child(each_buy_chart(d, u)))
            .into_element(),
        buys(d, u).into_element(),
    ]
}

pub fn tiles(d: &Dca, u: &Unit) -> View {
    let first = &d.buys[0].date;
    let edge = d.edge_pct();
    let (active, span) = d.months_active();
    let median_month = {
        let mut m: Vec<f64> = d.months.iter().map(|m| m.cost).collect();
        m.sort_by(f64::total_cmp);
        m.get(m.len() / 2).copied().unwrap_or(0.)
    };
    view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::explained("DCA edge", EXPLAIN_EDGE, pct(edge))
            .sub(format!("paid {} on average vs {} average close", u.price(d.avg_price()), u.price(d.mean_close))).tone(ui::signed_color(edge)).min_w(170.).render())
        .child(Tile::new("Position", u.money(d.value()))
            .sub(format!("{} · {} on {} in", pct(d.gain_pct()), u.signed(d.gain()), u.money(d.bought - d.sold))).tone(ui::signed_color(d.gain())).min_w(170.).render())
        .child(Tile::explained("vs lump sum", EXPLAIN_LUMP, pct(d.vs_lump_pct()))
            .sub(format!("all at {} would be {} · worst dip {:.0}%", mon(first), u.money(d.lump_value()), d.worst_drawdown_pct()))
            .tone(ui::signed_color(d.vs_lump_pct())).min_w(170.).render())
        .when(d.fees > 0., |v| v.child(Tile::explained("Fees", EXPLAIN_FEES, format!("{:.2}%", d.fee_drag_pct()))
            .sub(format!("{} paid · edge after fees {}", u.money(d.fees), pct(d.edge_after_fees_pct()))).min_w(170.).render()))
        .child(Tile::new("Consistency", format!("{active} of {span} months"))
            .sub(format!("median {} a month · {} of {} buys in profit", u.money(median_month), d.buys_in_profit(), d.buys.len())).min_w(170.).render())
}

/// Ticks under a dated axis: the first bar, each new month (spans up to
/// 14 months) or year, the last; none crowding its neighbour.
fn date_ticks(dates: &[String]) -> Vec<usize> {
    let n = dates.len();
    if n == 0 {
        return Vec::new();
    }
    let months = |d: &str| d[..4].parse::<i64>().unwrap_or(0) * 12 + d[5..7].parse::<i64>().unwrap_or(0);
    let yearly = months(&dates[n - 1]) - months(&dates[0]) > 14;
    let key = |d: &str| if yearly { d[..4].to_string() } else { d[..7].to_string() };
    let gap = (n / 8).max(1);
    let mut out: Vec<usize> = vec![0];
    for i in 1..n {
        if key(&dates[i]) != key(&dates[i - 1]) && i - out[out.len() - 1] >= gap {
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

/// The close with the running average paid and every buy as a dot sized by
/// its amount; a log axis when the price moved more than threefold.
fn price_chart(d: &Dca, u: &Unit) -> View {
    let dates: Vec<String> = d.points.iter().map(|w| w.date.clone()).collect();
    let n = dates.len();
    let max_cost = d.buys.iter().map(|b| b.cost).fold(1e-9, f64::max);
    let (mut dv, mut dr) = (vec![f64::NAN; n], vec![f64::NAN; n]);
    let mut paid = vec![0.; n];
    for b in &d.buys {
        // the bar the buy falls in
        let Some(i) = dates.partition_point(|w| w.as_str() <= b.date.as_str()).checked_sub(1) else { continue };
        paid[i] += b.cost;
        dv[i] = b.paid_price();
    }
    for i in 0..n {
        if paid[i] > 0. {
            dr[i] = 2. + 4. * (paid[i] / max_cost).sqrt();
        }
    }
    let closes: Vec<f64> = d.points.iter().map(|w| w.close).collect();
    let (lo, hi) = closes.iter().filter(|c| **c > 0.).fold((f64::MAX, 0f64), |(l, h), c| (l.min(*c), h.max(*c)));
    let log = hi > lo * 3.;
    let avg: Vec<f64> = d.points.iter().map(|w| if w.avg_cost > 0. { w.avg_cost } else { f64::NAN }).collect();
    let pts: Vec<(String, f64, f64)> = d.points.iter().map(|w| (w.date.clone(), w.close, w.avg_cost)).collect();
    let (ccy, weekly) = (u.ccy.clone(), u.weekly);
    let label = move |v: f64| Unit { ccy: ccy.clone(), asset: String::new(), weekly }.price(v);
    let format: fn(f64) -> String = if u.ccy == "USD" { usd_compact } else { fmt::compact };
    let chart = charts::lines(dates.iter().map(|d| mon(d)).collect(), vec![Line::new(closes, theme().foreground.opacity(0.55)).width(1.4), Line::new(avg, theme().primary).width(1.8)],
        Some((dv, dr, ui::money_in())), 280., Axis { log, zero: false, format, ticks: date_ticks(&dates), ..Axis::default() },
        &format!("{} close, your average price and every buy", u.asset), move |i| {
            pts.get(i).map(|(dt, c, a)| format!("{} {} · close {} · your average {}", if weekly { "week of" } else { "" }, crate::store::date_label(dt), label(*c), label(*a)).trim().to_string()).unwrap_or_default()
        });
    view().gap(px(8.0))
        .child(view().flex_row().flex_wrap().items_center().gap(px(16.0))
            .child(ui::section("Price and what you paid", &format!("{} · {}{}", u.ccy, if u.weekly { "weekly" } else { "daily" }, if log { " · log scale" } else { "" })))
            .child(ui::legend(theme().foreground.opacity(0.55), &format!("close {}", u.price(d.price))))
            .child(ui::legend(theme().primary, &format!("your average {}", u.price(d.avg_cost()))))
            .child(ui::legend(ui::money_in(), &format!("{} buys (size = amount)", d.buys.len()))))
        .child(ui::card().child(chart))
}

fn usd_compact(v: f64) -> String {
    format!("${}", fmt::compact(v))
}

/// What the plan is worth at each bar against the money put in.
fn value_chart(d: &Dca, u: &Unit) -> View {
    let dates: Vec<String> = d.points.iter().map(|w| w.date.clone()).collect();
    let value: Vec<f64> = d.points.iter().map(|w| w.value()).collect();
    let inv: Vec<f64> = d.points.iter().map(|w| w.invested).collect();
    let pts: Vec<(String, f64, f64)> = d.points.iter().map(|w| (w.date.clone(), w.value(), w.invested)).collect();
    let (ccy, weekly) = (u.ccy.clone(), u.weekly);
    let money = move |v: f64| Unit { ccy: ccy.clone(), asset: String::new(), weekly }.money(v);
    let format: fn(f64) -> String = if u.ccy == "USD" { usd_compact } else { fmt::compact };
    let chart = charts::lines(dates.iter().map(|d| mon(d)).collect(), vec![Line::new(value, ui::money_in()).width(1.8).fill(), Line::new(inv, theme().muted_foreground).width(1.5)],
        None, 220., Axis { format, ticks: date_ticks(&dates), ..Axis::default() }, "The plan's value against money in", move |i| {
            pts.get(i).map(|(dt, v, m)| format!("{} {} · value {} · money in {}", if weekly { "week of" } else { "" }, crate::store::date_label(dt), money(*v), money(*m)).trim().to_string()).unwrap_or_default()
        });
    view().gap(px(8.0))
        .child(view().flex_row().flex_wrap().items_center().gap(px(16.0))
            .child(ui::section("Value vs money in", &format!("the plan's units at each {}'s close", u.period())))
            .child(ui::legend(ui::money_in(), &format!("value {}", u.money(d.value()))))
            .child(ui::legend(theme().muted_foreground, &format!("money in {}", u.money(d.bought - d.sold))))
            .child(ui::caption(format!("in profit {:.0}% of {}s", d.points_in_profit_pct(), u.period()))))
        .child(ui::card().child(chart))
}

/// Money bought per month, every month of the span (gaps show pauses).
fn monthly_chart(d: &Dca, u: &Unit) -> View {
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
    let (ccy, weekly) = (u.ccy.clone(), u.weekly);
    let chart = charts::stacked_bars(labels, vec![("v", vals, theme().primary)], 200., "Money bought per month", move |i| {
        let i = i.unwrap_or(last);
        format!("{} · {}", names.get(i).cloned().unwrap_or_default(), Unit { ccy: ccy.clone(), asset: String::new(), weekly }.money(v2.get(i).copied().unwrap_or(0.)))
    });
    view().gap(px(8.0)).child(ui::section("Bought per month", &format!("{} · empty months are pauses", u.ccy))).child(ui::card().child(chart))
}

/// Every buy's result at today's price, oldest first.
fn each_buy_chart(d: &Dca, _u: &Unit) -> View {
    let ret: Vec<f64> = d.buys.iter().map(|b| d.buy_return_pct(b)).collect();
    let labels: Vec<String> = d.buys.iter().map(|b| mon(&b.date)).collect();
    let dates: Vec<String> = d.buys.iter().map(|b| b.date.clone()).collect();
    let up: Vec<f64> = ret.iter().map(|v| v.max(0.)).collect();
    let down: Vec<f64> = ret.iter().map(|v| v.min(0.)).collect();
    let last = ret.len().saturating_sub(1);
    let chart = charts::stacked_bars(labels, vec![("up", up, ui::money_in()), ("down", down, ui::money_out())], 200., "Each buy's return today", move |i| {
        let i = i.unwrap_or(last);
        format!("{} · {}", dates.get(i).map(|d| crate::store::date_label(d)).unwrap_or_default(), pct(ret.get(i).copied().unwrap_or(0.)))
    });
    view().gap(px(8.0)).child(ui::section("Every buy today", "each buy's return at today's price, fees included")).child(ui::card().child(chart))
}

/// The buys, newest first: where (when there's more than one place), units,
/// price, money, fee, today's return.
fn buys(d: &Dca, u: &Unit) -> View {
    const SHOWN: usize = 24;
    let venues = {
        let mut v: Vec<&str> = d.buys.iter().map(|b| b.venue.as_str()).collect();
        v.sort_unstable();
        v.dedup();
        v.len()
    };
    let has_fees = d.fees > 0.;
    let cell = |s: String, w: f32| text(s).w(px(w)).flex_shrink(1.0).min_w(px(w * 0.7)).text_right().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32);
    let head_cell = |s: &str, w: f32| ui::caption(s.to_owned()).w(px(w)).flex_shrink(1.0).min_w(px(w * 0.7)).text_right();
    let head = view().flex_row().gap(px(12.0)).pb(px(4.0))
        .child(ui::caption("Date").w(px(96.0)).flex_shrink_0())
        .when(venues > 1, |v| v.child(ui::caption("Where").flex_1().min_w(px(60.0))))
        .when(venues <= 1, |v| v.child(view().flex_1()))
        .child(head_cell("Units", 96.))
        .child(head_cell("Price", 96.))
        .child(head_cell("Paid", 90.))
        .when(has_fees, |v| v.child(head_cell("Fee", 64.)))
        .child(head_cell("Today", 64.));
    let compact = crate::shell::compact();
    let rows = d.buys.iter().rev().take(SHOWN).map(|b| {
        let r = d.buy_return_pct(b);
        // on the phone: date and paid, then the rest of the buy under them
        if compact {
            let detail = format!("{} at {}{}", units(b.qty), u.price(b.paid_price()), if venues > 1 { format!(" · {} · {}", b.venue, b.kind) } else { String::new() });
            return view().py(px(6.0)).gap(px(2.0)).border_t_1().border_color(theme().border)
                .child(view().flex_row().items_center().gap(px(8.0))
                    .child(text(crate::store::date_label(&b.date)).flex_1().text_size(px(ts::BODY)).tabular_nums())
                    .child(text(u.money(b.cost)).text_size(px(ts::BODY)).tabular_nums()))
                .child(view().flex_row().items_start().gap(px(8.0))
                    .child(ui::caption_wrap(detail).flex_1().min_w(px(0.0)))
                    .when(has_fees, |v| v.child(ui::caption(format!("fee {:.2}%", b.fee_pct())).when(b.fee_pct() >= 0.75, |t| t.text_color(ui::tok("warning")))))
                    .child(ui::caption(pct(r)).text_color(ui::signed_color(r))));
        }
        view().flex_row().items_center().gap(px(12.0)).py(px(6.0)).border_t_1().border_color(theme().border)
            .child(text(crate::store::date_label(&b.date)).w(px(96.0)).flex_shrink_0().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32))
            .when(venues > 1, |v| v.child(text(format!("{} · {}", b.venue, b.kind)).flex_1().min_w(px(60.0)).text_size(px(ts::BODY)).text_color(theme().muted_foreground).number_of_lines(1u32)))
            .when(venues <= 1, |v| v.child(view().flex_1()))
            .child(cell(units(b.qty), 96.))
            .child(cell(u.price(b.paid_price()), 96.))
            .child(cell(u.money(b.cost), 90.))
            .when(has_fees, |v| v.child(cell(format!("{:.2}%", b.fee_pct()), 64.).text_color(if b.fee_pct() >= 0.75 { ui::tok("warning") } else { theme().foreground })))
            .child(cell(pct(r), 64.).text_color(ui::signed_color(r)))
    }).collect::<Vec<_>>();
    let more = d.buys.len().saturating_sub(SHOWN);
    view().gap(px(8.0))
        .child(ui::section("Every buy", &format!("newest first · {}{}", u.ccy, if has_fees { " · fee = the commission, amber from 0.75%" } else { "" })))
        .child(ui::card().gap(px(0.0)).when(!compact, |v| v.child(head)).children(rows)
            .when(more > 0, |v| v.child(ui::caption(format!("and {more} older buys")).pt(px(8.0))))
            .when(d.rewards_qty > 0. || d.sold_qty > 0., |v| v.child(ui::caption_wrap(format!(
                "Rewards added {} {} for free; sells took out {} for {}.", units(d.rewards_qty), u.asset, units(d.sold_qty), u.money(d.sold))).pt(px(8.0)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_by_month_or_year() {
        let short: Vec<String> = (0..120).map(|i| format!("2026-{:02}-{:02}", 1 + i / 30, 1 + i % 28)).collect();
        let t = date_ticks(&short);
        assert_eq!((t[0], *t.last().unwrap()), (0, 119));
        assert!(t.len() <= 9);
        let long: Vec<String> = (0..150).map(|i| format!("{}-{:02}-01", 2020 + i / 52, 1 + (i % 52) / 5)).collect();
        assert!(date_ticks(&long).len() <= 9);
    }

    #[test]
    fn unit_counts() {
        assert_eq!(units(1.5), "1.5");
        assert_eq!(units(0.000123), "0.000123");
        assert_eq!(units(250.), "250");
    }
}
