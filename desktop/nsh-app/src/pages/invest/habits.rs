//! Investments › Buying habits: the core ideas of Nick Maggiulli's *Just
//! Keep Buying* tested on the user's own buys and prices, as facts and
//! what-ifs, never advice. Saving against returns, how the regular buying
//! did (every plan on one table, a row opens the holding), the perfect dip
//! buyer, idle cash and the lump sum, time in the market. Streaks live on
//! Contributions, next to the money in.

use std::rc::Rc;

use finance_core::jkb as sim;
use finance_core::portfolio::{Account, Holding};
use nsh_base::theme;
use nsh_core::prelude::*;

use super::{Cell, Inv, Model, cell, head, key, months_from_now, note, pct, pct_opt, return_stepper, short, stepper, table, table_with, toned, tone_opt, words};
use crate::fmt;
use crate::store::Store;
use crate::ui::{self, Tile, sp, ts};
use crate::zoom::px;

pub fn render(s: &Rc<Store>, m: &Model, scope: Option<Account>, inv: Inv) -> Vec<AnyElement> {
    let mut out = vec![ui::caption_wrap("Inspired by Nick Maggiulli's Just Keep Buying: its core ideas, tested on your own buys and prices. Facts and what-ifs, not advice.").into_element()];
    if scope.is_none() {
        out.push(crossover(s.clone(), inv).into_element());
    }
    out.push(plans(m, scope, inv).into_element());
    out.push(dips(m, scope).into_element());
    if matches!(scope, None | Some(Account::Ibkr)) {
        out.push(cash(s.clone(), scope, inv).into_element());
    }
    out.push(time_in(m, scope).into_element());
    out
}

/// A label, a proportional bar, a figure.
fn bar(label: String, figure: String, v: f64, max: f64, c: AdaptiveColor) -> View {
    let frac = if max > 0. { (v.abs() / max).clamp(0.004, 1.) as f32 } else { 0.004 };
    view().gap(px(4.0))
        .child(view().flex_row().justify_between().gap(px(8.0))
            .child(ui::caption(label))
            .child(text(figure).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).tabular_nums().number_of_lines(1u32)))
        .child(view().h(px(10.0)).w_full().rounded(ui::r(3.0)).bg(theme().muted)
            .child(view().h_full().rounded(ui::r(3.0)).bg(c).w(relative(frac))))
}

// ------------------------------------------------------- saving vs investing

fn crossover(s: Rc<Store>, inv: Inv) -> View {
    view().child(dynamic(move || {
        let m = &s.invest;
        let r = inv.return_pct.get();
        let (value, monthly) = (m.p.value(), m.pace.invest);
        let c = sim::crossover(value, monthly, r, 1200);
        let line = if c.ratio >= 1. {
            format!("Returns already move the needle more: at {r:.0}% a year the portfolio's expected gain is about {} a month, more than the {} going in.", fmt::money(c.gain_now), fmt::money(monthly))
        } else {
            format!("Your saving still moves the needle more than returns: at {r:.0}% a year the expected gain is about {} a month, {:.0}% of the {} going in. At this pace returns overtake contributions {}{}.",
                fmt::money(c.gain_now), c.ratio * 100., fmt::money(monthly),
                c.months.map(|n| months_from_now(n, &m.p.today)).unwrap_or("after more than 100 years".into()),
                c.months.map(|_| format!(", with about {} invested", fmt::compact(c.value_then))).unwrap_or_default())
        };
        let max = monthly.max(c.gain_now);
        view().gap(px(sp::GRID))
            .child(view().flex_row().flex_wrap().items_end().justify_between().gap(px(8.0))
                .child(view().flex_1().min_w(px(300.0)).child(head("Saving vs investing", "when returns overtake what you put in",
                    &format!("Contributions are the average of the last 6 months' investing ({}). The expected gain is today's value times the assumed yearly return, as a monthly rate. The crossover runs the same pace forward until the expected monthly gain reaches the monthly contribution.", m.pace_sources()),
                    line)))
                .child(return_stepper(inv)))
            .child(ui::card().gap(px(sp::M))
                .child(bar("Money you put in".into(), format!("{} /mo", fmt::money(monthly)), monthly, max, ui::tok("chart-2")))
                .child(bar(format!("Expected market gain at {r:.0}%"), format!("{} /mo", fmt::money(c.gain_now)), c.gain_now, max, theme().primary))
                .child(note(format!("Expected gain = {} invested × {r:.0}% a year, compounded monthly. The book's point: early on, how much you save matters more than what it earns; later the order flips.", fmt::compact(value)))))
    }))
}

// ----------------------------------------------------------- regular buying

/// Every regular-buying plan on one table: how its buys did against the
/// period's average price and a lump sum. A row opens the holding.
fn plans(m: &Model, scope: Option<Account>, inv: Inv) -> View {
    let held: Vec<&Holding> = super::holdings_in(m, scope).into_iter().filter(|h| m.dca_of(h).is_some()).collect();
    if held.is_empty() {
        return view();
    }
    let rows: Vec<(String, Vec<Cell>, f64, f64)> = held.iter().filter_map(|h| {
        let (d, _) = m.dca_of(h)?;
        let (active, span) = d.months_active();
        let (edge, lump) = (d.edge_pct(), d.vs_lump_pct());
        Some((key(h), vec![
            cell(short(h)),
            cell(fmt::count(d.buys.len() as f64)),
            cell(format!("{active} of {span}")),
            toned(pct(edge), ui::signed_color(edge)),
            toned(pct(lump), ui::signed_color(lump)),
            if d.fee_drag_pct() > 0.75 { toned(format!("{:.2}%", d.fee_drag_pct()), ui::tok("warning")) } else { cell(format!("{:.2}%", d.fee_drag_pct())) },
            cell(format!("{:.0}%", d.points_in_profit_pct())),
        ], edge, lump))
    }).collect();
    let beat = rows.iter().filter(|r| r.2 >= 0.).count();
    let ahead = rows.iter().filter(|r| r.3 >= 0.).count();
    let (dca_v, lump_v) = m.broker_lump;
    let broker = (lump_v > 0. && matches!(scope, None | Some(Account::Ibkr))).then(|| (dca_v / lump_v - 1.) * 100.);
    let line = format!("{beat} of {} plans bought below their period's average price; {ahead} {} ahead of a lump sum at the first buy{}.",
        rows.len(), if ahead == 1 { "is" } else { "are" },
        broker.map(|v| format!(". Together the broker's buys are {:.1}% {} the lump sum", v.abs(), if v >= 0. { "ahead of" } else { "behind" })).unwrap_or_default());
    let keys: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    let open: Rc<dyn Fn(usize)> = Rc::new(move |i| {
        if let Some(k) = keys.get(i) {
            inv.open(k);
        }
    });
    view().gap(px(sp::GRID))
        .child(head("Regular buying", "every plan, against the average price and a lump sum",
            "Edge: how far below the period's average close your buys came in (positive: cheaper than the average). Vs lump sum: today's value of your actual buys against the same money invested at the first buy. Fee drag: commissions as a share of what was bought. In profit: the share of days (weeks for BTC) the plan was worth more than what went in.",
            line))
        .child(ui::card().gap(px(8.0))
            .child(table_with(&[("Plan", 0.), ("Buys", 48.), ("Months", 70.), ("Edge", 64.), ("Vs lump", 70.), ("Fee drag", 70.), ("In profit", 70.)],
                rows.into_iter().map(|r| r.1).collect(), Some(open)))
            .child(note("Open a plan for its prices, every buy and its costs.")))
}

// ------------------------------------------------------------ the dip buyer

fn dips(m: &Model, scope: Option<Account>) -> View {
    let mine: Vec<&str> = super::holdings_in(m, scope).iter().map(|h| h.symbol.as_str()).collect();
    let cases: Vec<_> = m.dips.iter().filter(|c| mine.contains(&c.symbol.as_str())).collect();
    let ahead = cases.iter().filter(|c| c.r.dca_value() >= c.r.dip_value()).count();
    let btc = cases.iter().find(|c| c.symbol == "BTC");
    // base currency first, the asset's own currency as the caption
    let both = |v: f64, c: &finance_core::portfolio::DipCase| if c.currency == fmt::base_ccy() { fmt::money(v) } else { format!("{} ({})", fmt::money(v * c.fx), fmt::amount_in(&c.currency, v)) };
    let line = if cases.is_empty() {
        "Not enough price history to run the test yet.".to_string()
    } else {
        format!("On your own buys, steady buying ended level with or ahead of a perfect dip buyer in {ahead} of {} cases{}.", cases.len(),
            btc.map(|c| format!(". BTC: DCA {} against {} for the dip buyer, who still holds {} in cash waiting for a dip below the last all-time high",
                both(c.r.dca_value(), c), both(c.r.dip_value(), c), both(c.r.dip_cash, c))).unwrap_or_default())
    };
    let rows: Vec<Vec<Cell>> = cases.iter().map(|c| {
        let ahead = c.r.dca_ahead_pct();
        vec![
            cell(format!("{} · {} from {}", c.symbol, c.period, fmt::month_label(&c.first[..7]))),
            cell(fmt::count(c.buys as f64)),
            cell(fmt::money(c.r.money_in * c.fx)),
            cell(fmt::money(c.r.dca_value() * c.fx)),
            cell(fmt::money(c.r.dip_value() * c.fx)),
            cell(fmt::money(c.r.dip_cash * c.fx)),
            toned(pct(ahead), ui::signed_color(ahead)),
        ]
    }).collect();
    view().gap(px(sp::GRID))
        .child(head("Buy the dip vs DCA", "\"even God can't beat dollar-cost averaging\"",
            "The book's test on your own money: the same amounts arrive on the same dates. DCA buys at once, at that day's (or week's) close. The dip buyer knows the future: they hold the money in cash and buy only at the lowest close between two all-time highs. Money that arrives after the last such dip is still in cash. Both at closes, fees aside. Only holdings with 3+ buys and a year of prices before the first buy.",
            line))
        .when(!rows.is_empty(), |v| v.child(ui::card().gap(px(8.0))
            .child(table(&[("Asset", 0.), ("Buys", 48.), ("Money in", 100.), ("DCA", 100.), ("Dip buyer", 100.), ("Of it cash", 96.), ("DCA ahead", 76.)], rows))
            .child(note(format!("Amounts in {} at today's exchange rates. A dip buyer can only buy after a new all-time high confirms the bottom. A holding that keeps making new highs (or never got back to its old one) leaves the dip buyer in cash.", fmt::base_ccy())))))
}

// ------------------------------------------------------------ cash and lump

fn cash(s: Rc<Store>, scope: Option<Account>, inv: Inv) -> View {
    view().child(dynamic(move || {
        let (b, m) = (&s.bundle, &s.invest);
        let (r, months) = (inv.return_pct.get(), inv.buffer.get());
        let rate = b.f64(&["costs", "cash_drag", "pct"]).unwrap_or(0.);
        let all = scope.is_none();
        let banks = if all { m.bank_cash } else { 0. };
        let buffer = m.pace.spend * months;
        let beyond = (banks - buffer).max(0.);
        let broker = m.has(Account::Ibkr);
        let nav = b.f64(&["ibkr", "snapshot", "total_base"]).unwrap_or(0.);
        let ibkr_share = if nav > 0. { m.broker_cash / nav * 100. } else { 0. };
        let idle = beyond + if broker { m.broker_cash.max(0.) } else { 0. };
        let (at_bill, at_return) = (idle * rate / 100., idle * r / 100.);
        let bill = if rate > 0. { format!("{} a year at the {rate:.2}% T-bill rate, or ", fmt::money(at_bill)) } else { String::new() };
        let line = format!("{}{} {bill}{} a year at {r:.0}% in the portfolio.",
            if all { format!("{} of bank cash sits beyond a {months:.0}-month buffer", fmt::money(beyond)) } else { String::new() },
            match (all, broker) {
                (true, true) => format!(", and {ibkr_share:.0}% of the broker account is uninvested cash. Together that is"),
                (true, false) => ". That is".into(),
                _ => format!("{ibkr_share:.0}% of the broker account, {}, is uninvested cash. That is", fmt::money(m.broker_cash)),
            },
            fmt::money(at_return));
        let buffer_ctl = view().flex_row().items_center().gap(px(6.0))
            .child(ui::caption("emergency buffer"))
            .child(stepper(move || format!("{:.0} mo", inv.buffer.get()),
                move || inv.set_buffer(inv.buffer.get_untracked() - 1.),
                move || inv.set_buffer(inv.buffer.get_untracked() + 1.)));
        let mut tiles = view().flex_row().flex_wrap().gap(px(sp::GRID));
        if all {
            tiles = tiles.child(Tile::explained("Beyond the buffer", "Bank cash minus the buffer, in months of average spending (the last 6 months).", fmt::money(beyond))
                .sub(format!("{} kept for {months:.0} months of {}", fmt::compact(buffer.min(banks)), fmt::compact(m.pace.spend))).min_w(190.).render());
        }
        if broker {
            tiles = tiles.child(Tile::explained("Broker cash", "The broker account's uninvested cash, from the latest snapshot.", fmt::money(m.broker_cash))
                .sub(format!("{ibkr_share:.0}% of the account")).min_w(190.).render());
        }
        if rate > 0. {
            tiles = tiles.child(Tile::explained("A year at the T-bill rate", "The idle cash above at today's 3-month US T-bill yield.", fmt::money(at_bill)).sub(format!("{rate:.2}% a year")).min_w(190.).render());
        }
        tiles = tiles
            .child(Tile::explained("A year in the portfolio", "The idle cash above at the assumed yearly return.", fmt::money(at_return)).sub(format!("{r:.0}% a year, assumed")).min_w(190.).render());
        view().gap(px(sp::GRID))
            .child(view().flex_row().flex_wrap().items_end().justify_between().gap(px(8.0))
                .child(view().flex_1().min_w(px(300.0)).child(head("Cash drag", "money waiting to be invested",
                    &format!("{}What it would earn: a year at the 3-month US T-bill yield, or at the assumed portfolio return. The book cites studies where a lump sum beat averaging in about two thirds of 12-month periods, because markets rise more often than they fall; a statement about odds, not every period.",
                        words(&[all.then_some("Bank cash beyond the buffer is the bank total minus the buffer in months of spending (the last 6 months' average). "),
                            broker.then_some("The broker's cash is its uninvested balance. ")].into_iter().flatten().collect::<Vec<_>>(), "")),
                    line)))
                .when(all, |v| v.child(buffer_ctl)))
            .child(tiles)
    }))
}

// ------------------------------------------------------- time in the market

fn time_in(m: &Model, scope: Option<Account>) -> View {
    let today = chrono::NaiveDate::parse_from_str(&m.p.today, "%Y-%m-%d").ok();
    let days = |d: &str| today.zip(chrono::NaiveDate::parse_from_str(d.get(..10)?, "%Y-%m-%d").ok()).map(|(a, b)| (a - b).num_days());
    let mut held: Vec<(&Holding, i64)> = super::holdings_in(m, scope).into_iter().filter_map(|h| Some((h, days(h.first_buy.as_deref()?)?))).collect();
    held.sort_by(|a, b| b.1.cmp(&a.1));
    let want = |a: Account| scope.is_none() || scope == Some(a);
    let bb = Some(m.broker_best).filter(|s| s.periods > s.n && want(Account::Ibkr));
    let wb = Some(m.btc_best).filter(|s| s.periods > s.n && want(Account::Crypto));
    let best = |s: sim::BestShare, unit: &str, what: &str| format!(
        "{what}: over {} {unit}s the market result was {}; the best {} {unit}s made {}, so without them it would be {}",
        fmt::count(s.periods as f64), fmt::signed_money(s.total), s.n, fmt::signed_money(s.best), fmt::signed_money(s.without()));
    let parts: Vec<String> = [wb.map(|s| best(s, "week", "BTC")), bb.map(|s| best(s, "trading day", "The broker"))].into_iter().flatten().collect();
    let line = if parts.is_empty() { "Not enough history yet.".to_string() } else { format!("{}.", parts.join(". ")) };
    let span = |d: i64| if d >= 730 { format!("{:.1} years", d as f64 / 365.25) } else if d >= 60 { format!("{} months", d / 30) } else { format!("{d} days") };
    let list = ui::card().flex_1().min_w(px(300.0)).gap(px(8.0))
        .child(ui::section("Held for", "since the first buy · return"))
        .child(table(&[("Holding", 0.), ("Held", 90.), ("Return", 70.)], held.iter().map(|(h, d)| vec![
            cell(short(h)), cell(span(*d)), (pct_opt(h.gain_pct()), Some(tone_opt(h.gain_pct()))),
        ]).collect()));
    let bars = |s: sim::BestShare, title: &str, unit: &str| {
        let max = s.total.abs().max(s.best.abs()).max(s.without().abs()).max(1.);
        ui::card().flex_1().min_w(px(260.0)).gap(px(sp::M))
            .child(ui::section(title, &format!("{} {unit}s held", fmt::count(s.periods as f64))))
            .child(bar("Whole market result".into(), fmt::signed_money(s.total), s.total, max, theme().primary))
            .child(bar(format!("Best {} {unit}s", s.n), fmt::signed_money(s.best), s.best, max, ui::money_in()))
            .child(bar(format!("Without those {} {unit}s", s.n), fmt::signed_money(s.without()), s.without(), max,
                if s.without() >= 0. { theme().muted_foreground } else { ui::money_out() }))
    };
    view().gap(px(sp::GRID))
        .child(head("Time in the market", "days held, and how much the best few days made",
            "Market result = the units held going into each day (broker, daily closes, at today's exchange rates) or week (BTC, weekly closes) times that period's price move; money put in never counts. The best periods are the few with the biggest gains. Missing them, by being out of the market on those days, would have changed the result by that much: the book's argument for staying invested.",
            line))
        .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
            .child(list)
            .when_some(wb, |v, s| v.child(bars(s, "BTC", "week")))
            .when_some(bb, |v, s| v.child(bars(s, "Broker", "day"))))
}
