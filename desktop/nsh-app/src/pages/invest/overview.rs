//! Investments › Overview. Every account: the portfolio against the
//! benchmarks, the accounts, the next milestones. One account: its value
//! and result over time; the broker adds net deposits, the two return
//! figures and its latest trades (the GPUI app's Broker › Overview).

use std::rc::Rc;

use anser_core::portfolio::{Account, Periods};
use anser_core::{Bundle, Kind, Ledger};
use nsh_base::theme;
use nsh_core::prelude::*;
use serde_json::Value;

use super::{Inv, Model, account_name, account_token, head, mark, months_from_now, note, pct, pct_opt, return_stepper, tone_opt, words};
use crate::charts::{self, Axis, Line};
use crate::pages::Page;
use crate::store::Store;
use crate::ui::{self, Tile, sp, ts};
use crate::zoom::px;
use crate::{fmt, logo};

pub type Go = Rc<dyn Fn(Page)>;

pub fn render(s: &Store, m: &Model, scope: Option<Account>, inv: Inv, go: Go) -> Vec<AnyElement> {
    match scope {
        None => vec![hero(&s.bundle, m, inv).into_element(), accounts(m, inv).into_element(), milestones(m, inv).into_element()],
        Some(Account::Ibkr) => broker(&s.bundle, &s.ledger, m),
        Some(a) => account(m, a, go),
    }
}

// ------------------------------------------------------------------ hero

fn pct_tick(v: f64) -> String {
    format!("{v:+.0}%")
}

/// Fallback for bundles without the server's `twr_pct`: cumulative
/// time-weighted growth in % per month, each month modified Dietz
/// ((V1 - V0 - F) / (V0 + F/2)), chained.
fn twr_series(values: &[f64], flows: &[f64]) -> Vec<f64> {
    let mut growth = 1.0;
    let mut out = Vec::with_capacity(values.len());
    for i in 0..values.len() {
        if i > 0 {
            let base = values[i - 1] + flows[i] / 2.;
            if base > 1. && values[i].is_finite() && values[i - 1].is_finite() {
                growth *= 1. + (values[i] - values[i - 1] - flows[i]) / base;
            }
        }
        out.push((growth - 1.) * 100.);
    }
    out
}

/// The server's cumulative time-weighted growth, rebased to the window's
/// first row. None when a row lacks it (an older bundle).
fn server_twr(window: &[&Value], key: &str) -> Option<Vec<f64>> {
    let cum: Vec<f64> = window.iter().map(|r| r.get(key).and_then(Value::as_f64)).collect::<Option<_>>()?;
    let base = 1. + cum.first()? / 100.;
    (base > 0.).then(|| cum.iter().map(|c| ((1. + c / 100.) / base - 1.) * 100.).collect())
}

fn hero(b: &Bundle, m: &Model, inv: Inv) -> View {
    let tot = |k: &str| b.f64(&["investments", "totals", k]).unwrap_or(0.);
    let (value, invested, gain) = (tot("value"), tot("invested"), tot("gain"));
    let irr = b.f64(&["investments", "totals", "irr_pct"]);
    let spx_irr = b.f64(&["investments", "spx", "irr_pct"]);
    let spx_value = b.f64(&["investments", "spx", "value"]);
    let bench_name = anser_core::base::get().benchmark_label();

    // the last two years, by month
    let rows = b.arr(&["investments", "rows"]);
    let window: Vec<&Value> = rows.iter().rev().take(24).rev().collect();
    let num = |r: &Value, k: &str| r.get(k).and_then(Value::as_f64);
    let flows: Vec<f64> = window.iter().map(|r| num(r, "flow").unwrap_or(0.)).collect();
    let vals: Vec<f64> = window.iter().map(|r| num(r, "value").unwrap_or(f64::NAN)).collect();
    let spxs: Vec<f64> = window.iter().map(|r| num(r, "spx_value").unwrap_or(f64::NAN)).collect();
    let you_pct = server_twr(&window, "twr_pct").unwrap_or_else(|| twr_series(&vals, &flows));
    let spx_pct = server_twr(&window, "spx_twr_pct").unwrap_or_else(|| twr_series(&spxs, &flows));
    let labels: Vec<String> = window.iter().map(|r| r.get("month").and_then(Value::as_str).map(fmt::month_label).unwrap_or_default()).collect();
    let has_spx = spxs.iter().any(|v| v.is_finite());
    let chart_box = dynamic(move || {
        let on = inv.pct.get();
        let (you, spx) = if on { (you_pct.clone(), spx_pct.iter().zip(&spxs).map(|(p, v)| if v.is_finite() { *p } else { f64::NAN }).collect()) } else { (vals.clone(), spxs.clone()) };
        let mut lines = vec![Line::new(you.clone(), theme().primary).width(2.0).fill()];
        if has_spx {
            lines.push(Line::new(spx.clone(), theme().muted_foreground).width(1.5));
        }
        let names = labels.clone();
        let chart = charts::lines(labels.clone(), lines, None, 150., Axis { zero: !on, format: if on { pct_tick } else { fmt::compact }, ..Axis::default() },
            "The portfolio against the benchmark with the same deposits", move |i| {
                let f = |v: f64| if !v.is_finite() { "—".to_string() } else if on { pct(v) } else { fmt::money(v) };
                format!("{} · portfolio {}{}", names.get(i).cloned().unwrap_or_default(), f(you[i]),
                    if has_spx { format!(" · {} {}", anser_core::base::get().benchmark_label(), f(spx[i])) } else { String::new() })
            });
        view().gap(px(6.0))
            .child(view().flex_row().flex_wrap().items_center().gap(px(12.0))
                .child(ui::legend(theme().primary, "Portfolio"))
                .when(has_spx, |d| d.child(ui::legend(theme().muted_foreground, &format!("{}, same deposits", anser_core::base::get().benchmark_label()))))
                .child(view().flex_1())
                .when(on, |d| d.child(ui::caption("time-weighted, deposits removed")))
                .child(ui::segmented(&[(fmt::sym().as_str(), false), ("%", true)], on, move |v| inv.pct.set(v))))
            .child(chart)
    });

    let headline = view().flex_1().min_w(px(240.0)).gap(px(10.0))
        .child(ui::eyebrow("Worth now"))
        .child(view().flex_row().items_end().gap(px(6.0))
            .child(text(fmt::sym()).text_size(px(16.0)).text_color(theme().muted_foreground).pb(px(6.0)))
            .child(text(fmt::int(value)).text_size(px(ts::HERO)).line_height(px(40.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums().text_color(ui::hero_color())))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(ui::delta_over(tot("roi_pct"), "total return"))
            .child(ui::caption(format!("{} put in", fmt::money(invested)))));
    let kpi = |label: &str, explain: String, v: String, tone: Option<AdaptiveColor>, sub: String| view().flex_1().min_w(px(150.0)).gap(px(2.0))
        .child(ui::eyebrow_info(label.to_owned(), explain))
        .child(text(v).text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums().number_of_lines(1u32).text_color(tone.unwrap_or(theme().foreground)))
        .child(ui::caption(sub));
    let kpis = view().flex_row().flex_wrap().gap(px(sp::XL)).mt(px(sp::L)).pt(px(sp::L)).border_t_1().border_color(theme().border)
        .child(kpi("Gain", gain_info(m), fmt::signed_money(gain), Some(ui::signed_color(gain)), format!("{} of the money in", pct(tot("roi_pct")))))
        .child(kpi("Money-weighted", format!("Money-weighted return (IRR): one yearly rate that accounts for when each deposit was made. The {bench_name} figure applies your same deposits on the same dates."),
            irr.map(|v| format!("{} /yr", pct(v))).unwrap_or("—".into()), irr.map(ui::signed_color),
            spx_irr.map(|s| format!("{bench_name}: {} /yr", pct(s))).unwrap_or_default()))
        .child(kpi(&format!("vs {bench_name}"), format!("Your portfolio's value minus what the same deposits, made on the same dates, would be worth in the {bench_name} today."),
            spx_value.map(|s| fmt::signed_money(value - s)).unwrap_or("—".into()), spx_value.map(|s| ui::signed_color(value - s)),
            spx_value.map(|s| format!("the index: {}", fmt::money(s))).unwrap_or_default()));

    // time-weighted returns against the benchmarks
    let first = rows.first().and_then(|r| r.get("month")?.as_str()).map(fmt::month_label).unwrap_or_default();
    let mut bench: Vec<(String, Periods)> = vec![("Your portfolio".into(), m.p.twr), (bench_name.to_string(), m.p.spx)];
    if let Some(w) = m.p.msci {
        bench.push(("MSCI World (URTH)".into(), w));
    }
    // on the phone narrower columns, so "Since May 24" keeps its month
    let (name_w, fig_w, since_w) = if crate::shell::compact() { (96.0, 56.0, 88.0) } else { (110.0, 88.0, 88.0) };
    let cell = |v: Option<f64>, strong: bool, w: f32| text(pct_opt(v)).w(px(w)).flex_shrink(1.0).min_w(px(56.0)).text_right().text_size(px(ts::BODY)).tabular_nums()
        .font_weight(if strong { FontWeight::MEDIUM } else { FontWeight::NORMAL }).text_color(tone_opt(v));
    let grid = view().gap(px(4.0))
        .child(view().flex_row().gap(px(8.0))
            .child(view().flex_1().min_w(px(name_w)).child(ui::eyebrow("Time-weighted")))
            .children([("Month".to_string(), fig_w), ("YTD".to_string(), fig_w), (format!("Since {first}"), since_w)]
                .map(|(h, w)| ui::eyebrow(h).w(px(w)).flex_shrink(1.0).min_w(px(w.min(56.0))).text_right())))
        .children(bench.iter().enumerate().map(|(i, (name, p))| view().flex_row().gap(px(8.0))
            .child(text(name.clone()).flex_1().min_w(px(name_w)).text_size(px(ts::BODY)).number_of_lines(1u32)
                .text_color(if i == 0 { theme().foreground } else { theme().muted_foreground }))
            .child(cell(p.month, i == 0, fig_w)).child(cell(p.ytd, i == 0, fig_w)).child(cell(p.since, i == 0, since_w))));
    let ytd_gap = m.p.twr.ytd.zip(m.p.spx.ytd).map(|(a, s)| a - s);
    let sym = fmt::sym();
    let line = format!(
        "{sym} {} is invested, {sym} {} above the {sym} {} put in. Money-weighted, that is {} a year against {} for the {bench_name} on the same dates{}.",
        fmt::compact(value), fmt::compact(gain), fmt::compact(invested),
        irr.map(pct).unwrap_or("—".into()), spx_irr.map(pct).unwrap_or("—".into()),
        ytd_gap.map(|g| format!("; this year, time-weighted, {:.1} points {} it", g.abs(), if g >= 0. { "ahead of" } else { "behind" })).unwrap_or_default());

    view().gap(px(sp::M))
        .child(super::takeaway(line))
        .child(ui::card().p(px(20.0))
            .child(view().flex_row().flex_wrap().items_start().gap(px(sp::XL))
                .child(headline)
                .child(view().flex_1().flex_grow(1.6).min_w(px(320.0)).child(chart_box)))
            .child(kpis)
            .child(view().mt(px(sp::L)).pt(px(sp::M)).border_t_1().border_color(theme().border).child(grid))
            .child(note(format!("Time-weighted strips out the timing of deposits: it is how {sym} 100 held from the start did. The {bench_name} row gets your same deposits; MSCI World is URTH's price return (dividends aside), shown when the copy has its prices.")).mt(px(8.0))))
}

/// The Gain figure's ⓘ, naming the accounts the user has.
fn gain_info(m: &Model) -> String {
    let across = words(&m.mine(&[(Account::FlexInvest, "FlexInvest"), (Account::Ibkr, "IBKR"), (Account::Crypto, "crypto"), (Account::Revolut, "the Revolut pot")]), "and");
    format!("Value now minus everything put in (net of withdrawals){}. Includes gains not yet sold.",
        if across.is_empty() { String::new() } else { format!(", across {across}") })
}

// -------------------------------------------------------------- accounts

/// An account's own mark.
fn account_mark(a: Account) -> logo::Mark {
    match a {
        Account::FlexInvest => logo::for_source("hsbc"),
        Account::Ibkr => logo::Mark::Icon("building-2"),
        Account::Crypto => logo::for_coin("BTC"),
        Account::Revolut => logo::for_source("revolut"),
    }
}

/// One card per account; a card picks the account.
fn accounts(m: &Model, inv: Inv) -> View {
    let total = m.p.value();
    let share = |v: f64| if total > 0. { v / total * 100. } else { 0. };
    let mut by_share: Vec<_> = m.p.accounts.iter().filter(|a| a.value > 0.).collect();
    by_share.sort_by(|a, b| b.value.total_cmp(&a.value));
    let best = m.p.accounts.iter().filter(|a| a.gain().abs() > 1.).max_by(|a, b| a.gain().total_cmp(&b.gain()));
    let line = format!("{}{}",
        by_share.iter().map(|a| format!("{} {:.0}%", account_name(a.account), share(a.value))).collect::<Vec<_>>().join(", "),
        best.map(|a| format!(". {} has the biggest gain: {} ({}).", account_name(a.account), fmt::signed_money(a.gain()), pct_opt(a.gain_pct()))).unwrap_or(".".into()));
    let cards = m.p.accounts.iter().filter(|a| a.value > 0. || a.invested > 0.).map(|a| {
        let acct = a.account;
        let mut inside: Vec<_> = m.p.holdings.iter().filter(|h| h.account == Some(acct) && h.value_hkd > 0.).collect();
        inside.sort_by(|x, y| y.value_hkd.total_cmp(&x.value_hkd));
        let more = inside.len().saturating_sub(6);
        let from = a.spark.iter().position(|v| *v > 0.).unwrap_or(0);
        ui::card_interactive(move || inv.show(Some(acct))).flex_1().min_w(px(200.0)).gap(px(6.0))
            .child(view().flex_row().items_center().gap(px(8.0))
                .child(logo::tile(account_mark(acct), 20.0))
                .child(text(account_name(acct)).flex_1().min_w(px(0.0)).text_size(px(ts::TITLE)).font_weight(FontWeight::SEMIBOLD).number_of_lines(1u32))
                .child(ui::caption(format!("{:.0}%", share(a.value))))
                .child(ui::caption("→")))
            .child(text(fmt::money(a.value)).text_size(px(ts::FIGURE)).line_height(px(28.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums().number_of_lines(1u32))
            .when(inside.len() >= 2, |d| d.child(view().flex_row().items_center().gap(px(3.0))
                .children(inside.iter().take(6).map(|h| mark(m, h, 16.0)))
                .when(more > 0, |d| d.child(ui::caption(format!("+{more}"))))))
            .child(view().flex_row().flex_wrap().gap(px(6.0))
                .child(text(fmt::signed_money(a.gain())).text_size(px(ts::CAPTION)).tabular_nums().text_color(ui::signed_color(a.gain())))
                .child(text(pct_opt(a.gain_pct())).text_size(px(ts::CAPTION)).tabular_nums().text_color(tone_opt(a.gain_pct()))))
            .children(match (acct, a.gain_ytd) {
                (Account::Revolut, _) => Some("held at cost".to_string()),
                (_, Some(y)) => Some(format!("this year {}", fmt::signed_money(y))),
                (_, None) => None,
            }.map(ui::caption))
            .when(a.spark[from..].iter().filter(|v| **v > 0.).count() >= 2, |d| d.child(view().mt(px(4.0)).child(ui::sparkline(&a.spark[from..], account_token(acct), 30.0))))
    }).collect::<Vec<_>>();
    view().gap(px(sp::GRID))
        .child(head("Accounts", "where it's held · pick one to see only it",
            &format!("Each account's value and gain are the server's (the same numbers as the Overview). This year = the market result since 1 January, money put in during the year excluded.{}",
                if m.has(Account::Ibkr) { " The broker's comes from its daily NAV, so it includes its cash." } else { "" }),
            line))
        .child(view().flex_row().flex_wrap().gap(px(sp::GRID)).children(cards))
}

// ------------------------------------------------------------ milestones

const MARKS: [f64; 13] = [50e3, 100e3, 250e3, 500e3, 750e3, 1e6, 1.5e6, 2e6, 3e6, 4e6, 5e6, 7.5e6, 10e6];
const HORIZON: usize = 600;

/// (target, months at the rate, months with no growth)
pub fn next_marks(value: f64, monthly: f64, annual_pct: f64, k: usize) -> Vec<(f64, Option<usize>, Option<usize>)> {
    let grown = anser_core::jkb::grow(value, monthly, annual_pct, HORIZON);
    let flat = anser_core::jkb::grow(value, monthly, 0., HORIZON);
    MARKS.iter().filter(|m| **m > value).take(k).map(|target| {
        (*target, grown.iter().position(|v| v >= target), flat.iter().position(|v| v >= target))
    }).collect()
}

fn milestones(m: &Model, inv: Inv) -> View {
    let (value, monthly, today, sources) = (m.p.value(), m.pace.invest, m.p.today.clone(), m.pace_sources());
    view().child(dynamic(move || {
        let r = inv.return_pct.get();
        let marks = next_marks(value, monthly, r, 3);
        let line = match marks.first() {
            Some((target, Some(g), flat)) => format!("At {} a month and {r:.0}% a year, the investments pass {} {}{}.",
                fmt::money(monthly), fmt::money(*target), months_from_now(*g, &today),
                flat.filter(|f| f > g).map(|f| format!(", {} months sooner than with no growth", f - g)).unwrap_or_default()),
            _ => "No milestone within 50 years at the current pace.".into(),
        };
        let tiles = marks.iter().map(|(target, g, flat)| {
            ui::card().flex_1().min_w(px(180.0)).gap(px(4.0))
                .child(ui::eyebrow(fmt::money(*target)))
                .child(text(g.map(|g| months_from_now(g, &today).trim_start_matches("in ").to_string()).unwrap_or("50+ years".into()))
                    .text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).number_of_lines(1u32))
                .child(ui::caption(match (g, flat) {
                    (Some(g), Some(f)) => format!("{} with no growth", if f == g { "the same".to_string() } else { months_from_now(*f, &today).trim_start_matches("in ").to_string() }),
                    _ => "not reached without growth".into(),
                }))
        }).collect::<Vec<_>>();
        view().gap(px(sp::GRID))
            .child(view().flex_row().flex_wrap().items_end().justify_between().gap(px(8.0))
                .child(view().flex_1().min_w(px(300.0)).child(head("Milestones", "the next round numbers at the current pace",
                    &format!("The Overview projection's model on the investments alone: today's value grows at the assumed yearly rate, compounded monthly, and each month the average of the last 6 months' investing goes in ({sources}). The no-growth date is the same money with 0% return."),
                    line)))
                .child(return_stepper(inv)))
            .child(view().flex_row().flex_wrap().gap(px(sp::GRID)).children(tiles))
            .child(ui::caption_wrap(format!("Pace: {} a month, the last 6 months' average. Value now: {}.", fmt::money(monthly), fmt::money(value))))
    }))
}

// ------------------------------------------------------------ one account

/// FlexInvest, crypto or the Revolut pot: value, result, over time.
fn account(m: &Model, a: Account, go: Go) -> Vec<AnyElement> {
    let Some(s) = m.p.accounts.iter().find(|x| x.account == a) else { return Vec::new() };
    let total = m.p.value();
    let share = if total > 0. { s.value / total * 100. } else { 0. };
    let held = super::holdings_in(m, Some(a));
    let mut out: Vec<AnyElement> = Vec::new();
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::new("Value", fmt::money(s.value)).sub(format!("{share:.0}% of everything invested · {} holding{}", held.len(), if held.len() == 1 { "" } else { "s" })).min_w(200.).render())
        .child(Tile::new("Put in", fmt::money(s.invested)).sub("net of withdrawals").min_w(200.).render())
        .child(Tile::new("Gain", fmt::signed_money(s.gain())).tone(ui::signed_color(s.gain())).sub(format!("{} on the money in", pct_opt(s.gain_pct()))).min_w(200.).render())
        .child(Tile::new("This year", s.gain_ytd.map(fmt::signed_money).unwrap_or("—".into())).tone(tone_opt(s.gain_ytd))
            .sub(if a == Account::Revolut { "held at cost".to_string() } else { "market result since 1 January".to_string() }).min_w(200.).render())
        .into_element());
    let from = s.spark.iter().position(|v| *v > 0.).unwrap_or(0);
    if s.spark.len() - from >= 2 {
        let vals = s.spark[from..].to_vec();
        let n = vals.len();
        let v2 = vals.clone();
        out.push(view().gap(px(8.0))
            .child(ui::section(&format!("{} over time", account_name(a)), "value at each month's end"))
            .child(ui::card().child(charts::line_chart((0..n).map(|i| format!("{}", n - 1 - i)).map(|k| if k == "0" { "now".into() } else { format!("−{k}m") }).collect(),
                vals, 180., true, ui::tok(account_token(a)), "The account's value", move |i| format!("{} · {}", if i + 1 == n { "now".to_string() } else { format!("{} months ago", n - 1 - i) }, fmt::money(v2[i]))))).into_element());
    }
    if a == Account::Crypto {
        out.push(ui::card_interactive(move || go(Page::Crypto)).flex_row().items_center().gap(px(12.0))
            .child(logo::tile(logo::for_coin("BTC"), 28.0))
            .child(view().flex_1().gap(px(2.0))
                .child(ui::title("Wallets, prices and the latest moves"))
                .child(ui::caption("on the Crypto page; the BTC plan is under Holdings › BTC")))
            .child(ui::caption("→")).into_element());
    }
    out
}

// ---------------------------------------------------------------- broker

const RECENT: usize = 10;

/// The broker account: what it's worth against what went in, the two
/// return figures and what each means, gain over time, the latest trades.
fn broker(b: &Bundle, ledger: &Ledger, m: &Model) -> Vec<AnyElement> {
    let perf = |k: &str| b.f64(&["ibkr", "performance", k]);
    let snap = |k: &str| b.f64(&["ibkr", "snapshot", k]);
    let Some(nav) = perf("nav_base").or(snap("total_base")).or(b.f64(&["ibkr", "value_hkd"])) else {
        return vec![ui::card().child(ui::caption("No broker data yet: sync first.")).into_element()];
    };
    let ccy = b.str(&["ibkr", "performance", "base_ccy"]).or(b.str(&["ibkr", "snapshot", "base_ccy"])).map(str::to_string).unwrap_or_else(fmt::base_ccy);
    let money = |v: f64| fmt::amount_in(&ccy, v);
    let signed = |v: f64| format!("{}{}", if v >= 0. { "+" } else { "−" }, fmt::amount_in(&ccy, v.abs()));
    let deposits = perf("net_deposits_base").or(b.f64(&["ibkr", "cost_hkd"]));
    let gain = perf("gain_base").or(deposits.map(|d| nav - d));
    let as_of = b.str(&["ibkr", "performance", "as_of"]).or(b.str(&["ibkr", "snapshot", "as_of"])).unwrap_or("");
    let first = b.str(&["ibkr", "performance", "first_day"]).unwrap_or("");
    let days = perf("days");
    let (twr, mwr, simple) = (perf("twr_pct"), perf("mwr_pct"), perf("simple_pct"));
    let cash = m.broker_cash;

    let mut out: Vec<AnyElement> = Vec::new();
    if let (Some(w), Some(r)) = (twr, mwr) {
        out.push(super::takeaway(format!(
            "Time-weighted {} is how the holdings did, ignoring when money arrived (IBKR's headline). Money-weighted {}/yr is what your money earned given when it went in, annualized{}. {}",
            pct(w), pct(r),
            days.filter(|d| *d < 365.).map(|d| format!(" from {d:.0} days, so it swings a lot")).unwrap_or_default(),
            if r > w { "Higher money-weighted: deposits landed before the gains." } else { "Lower money-weighted: deposits landed before the losses." })).into_element());
    }
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::new("Account value", money(nav)).sub(format!("NAV of {}{}", crate::store::day_label(as_of), days.map(|d| format!(" · {d:.0} days in")).unwrap_or_default())).min_w(190.).render())
        .child(Tile::new("Net deposits", deposits.map(money).unwrap_or("—".into()))
            .sub(if first.is_empty() { "money in minus money out".to_string() } else { format!("in minus out since {}", fmt::month_label(&first[..first.len().min(7)])) }).min_w(190.).render())
        .child(Tile::new("Gain", gain.map(signed).unwrap_or("—".into())).tone(tone_opt(gain))
            .sub(simple.map(|s| format!("{} on net deposits", pct(s))).unwrap_or_default()).min_w(190.).render())
        .child(Tile::explained("Money-weighted", "One yearly rate that accounts for when each deposit landed. Time-weighted (below it) ignores the timing: it is how the holdings did.",
            mwr.map(|r| format!("{}/yr", pct(r))).unwrap_or("—".into())).tone(tone_opt(mwr))
            .sub(twr.map(|w| format!("time-weighted {}", pct(w))).unwrap_or_default()).min_w(190.).render())
        .child(Tile::explained("Uninvested cash", "Cash sitting in the account, not in any position.", money(cash))
            .sub(format!("{:.0}% of the account", if nav > 0. { cash / nav * 100. } else { 0. })).min_w(190.).render())
        .into_element());

    // gain over time: NAV minus the deposits so far, daily
    let mut cum = 0.;
    let pts: Vec<(String, f64, f64)> = b.arr(&["ibkr", "performance", "nav"]).iter().filter_map(|r| {
        cum += r.get("flow").and_then(Value::as_f64).unwrap_or(0.);
        Some((r.get("date")?.as_str()?.to_string(), r.get("nav")?.as_f64()?, cum))
    }).collect();
    if pts.len() >= 2 {
        let labels: Vec<String> = pts.iter().map(|p| crate::store::day_label(&p.0)).collect();
        let gains: Vec<f64> = pts.iter().map(|p| p.1 - p.2).collect();
        let c2 = ccy.clone();
        out.push(view().gap(px(8.0))
            .child(ui::section("Gain over time", &format!("NAV minus net deposits, daily, {ccy}")))
            .child(ui::card().child(charts::line_chart(labels, gains, 200., true, theme().primary, "The broker's gain over time", move |i| {
                let (d, nav, dep) = &pts[i];
                let g = nav - dep;
                format!("{} · {}{} · NAV {} · in {}", crate::store::date_label(d), if g >= 0. { "+" } else { "−" }, fmt::amount_in(&c2, g.abs()), fmt::compact(*nav), fmt::compact(*dep))
            }))).into_element());
    }
    out.push(trades(ledger).into_element());
    out
}

/// The newest broker trades, currency conversions aside.
fn trades(ledger: &Ledger) -> View {
    let mut fx_hidden = 0usize;
    let mut list: Vec<&anser_core::Entry> = Vec::with_capacity(RECENT);
    for e in ledger.entries.iter().filter(|e| e.kind == Kind::Broker) {
        // "Buy 459.99 USD.HKD @ 7.85 HKD": a currency conversion, not a trade
        let symbol = e.description.split_whitespace().nth(2).unwrap_or("");
        if symbol.len() == 7 && symbol.as_bytes()[3] == b'.' && symbol.chars().all(|c| c == '.' || c.is_ascii_uppercase()) {
            fx_hidden += 1;
            continue;
        }
        list.push(e);
        if list.len() >= RECENT {
            break;
        }
    }
    let rows = list.iter().map(|e| {
        let buy = e.description.starts_with("Buy");
        let desc = fmt::description(e);
        let (_, amount) = fmt::entry_amount(e, 1., false, |v| fmt::money(v.abs()));
        let date = ui::caption(crate::store::day_label(&e.date));
        let chip = view().w(px(44.0)).flex_shrink_0().child(ui::chip(if buy { "Buy" } else { "Sell" }, if buy { ui::money_in() } else { ui::money_out() }));
        let what = text(desc.split_once(' ').map(|x| x.1).unwrap_or(&desc).to_string()).text_size(px(ts::BODY));
        let amount = text(amount).w(px(110.0)).flex_shrink(1.0).min_w(px(80.0)).text_right().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32);
        let row = view().flex_row().items_center().py(px(6.0)).border_t_1().border_color(theme().border);
        // on the phone the date goes under what was traded
        if crate::shell::compact() {
            return row.gap(px(8.0))
                .child(chip)
                .child(logo::tile(logo::for_entry(e), 20.0))
                .child(view().flex_1().min_w(px(0.0)).child(what).child(date))
                .child(amount.w(px(80.0)));
        }
        row.gap(px(12.0))
            .child(date.w(px(56.0)).flex_shrink_0())
            .child(chip)
            .child(logo::tile(logo::for_entry(e), 20.0))
            .child(what.flex_1().min_w(px(0.0)).number_of_lines(1u32))
            .child(amount)
    }).collect::<Vec<_>>();
    view().gap(px(8.0))
        .child(ui::section("Recent trades", if fx_hidden > 0 { "newest first · currency conversions hidden" } else { "newest first" }))
        .child(if rows.is_empty() { ui::card().child(ui::caption("No trades in the local copy yet.")) } else { ui::card().gap(px(0.0)).children(rows) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deposits_are_not_growth() {
        assert!(twr_series(&[100., 200.], &[100., 100.])[1].abs() < 1e-9);
        assert!((twr_series(&[100., 110.], &[100., 0.])[1] - 10.).abs() < 1e-9);
    }

    #[test]
    fn server_twr_rebases() {
        let rows: Vec<Value> = [10., 21., 32.].iter().map(|c| serde_json::json!({ "twr_pct": c })).collect();
        let g = server_twr(&rows.iter().collect::<Vec<_>>(), "twr_pct").unwrap();
        assert!(g[0].abs() < 1e-9 && (g[1] - 10.).abs() < 1e-9 && (g[2] - 20.).abs() < 1e-9);
        let old = [serde_json::json!({ "twr_pct": 1. }), serde_json::json!({})];
        assert!(server_twr(&old.iter().collect::<Vec<_>>(), "twr_pct").is_none());
    }

    #[test]
    fn marks_and_months() {
        let v = next_marks(222_000., 22_000., 6., 3);
        assert_eq!(v.iter().map(|x| x.0).collect::<Vec<_>>(), vec![250e3, 500e3, 750e3]);
        assert_eq!((v[0].1, v[0].2), (Some(2), Some(2)));
        assert!(v[2].1.unwrap() < v[2].2.unwrap());
        assert!(next_marks(1e9, 0., 6., 3).is_empty());
    }
}
