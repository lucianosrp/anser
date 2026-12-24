//! Investments › Contributions: the money that went in and what became of
//! it. Money in per month against the plan with how regular it has been
//! (the GPUI app's Contributions card and Buying habits' streaks, merged),
//! then where the value came from: money in, the markets, currencies and
//! fees (Deep dive › Returns), and each holding's share of the gain.

use anser_core::jkb as sim;
use anser_core::portfolio::{Account, MonthIn};
use nsh_base::theme;
use nsh_core::prelude::*;

use super::{Model, account_name, account_token, head, note, short, words};
use crate::charts::{self, Axis, Line};
use crate::store::day_label;
use crate::ui::{self, sp, ts};
use crate::zoom::px;
use crate::fmt;

/// The accounts that take regular money (the Revolut pot was a one-off).
const PLAN: [Account; 3] = [Account::FlexInvest, Account::Ibkr, Account::Crypto];
/// Months of the money-in bars.
const MONTHS: usize = 18;

pub fn render(m: &Model, scope: Option<Account>) -> Vec<AnyElement> {
    let mut out = vec![money_in(m, scope).into_element()];
    out.extend(origin(m, scope).map(|v| v.into_element()));
    out.push(by_holding(m, scope).into_element());
    out
}

fn color(a: Account) -> AdaptiveColor {
    ui::tok(account_token(a))
}

// -------------------------------------------------------------- money in

fn money_in(m: &Model, scope: Option<Account>) -> View {
    let today = &m.p.today;
    let this_month = &today[..7];
    let accts: Vec<Account> = match scope {
        Some(a) => vec![a],
        None => PLAN.into_iter().filter(|a| m.has(*a)).collect(),
    };
    let shown: Vec<&MonthIn> = m.p.months_in.iter().rev().take(MONTHS).rev().collect();
    let plan: f64 = accts.iter().map(|a| m.plan[a.index()].0).sum();
    let from_file = accts.iter().any(|a| m.plan[a.index()].1);
    let total = |x: &MonthIn| accts.iter().map(|a| x.by[a.index()]).sum::<f64>();
    let streaks: Vec<(Account, sim::Streak)> = accts.iter()
        .filter_map(|a| Some((*a, sim::streak(m.p.buy_months.get(a)?, this_month))))
        .filter(|(_, s)| s.active > 0).collect();
    let all: Vec<String> = accts.iter().filter_map(|a| m.p.buy_months.get(a)).flatten().cloned().collect();
    let overall = sim::streak(&all, this_month);

    let last_done = m.p.months_in.iter().rev().find(|x| x.month.as_str() < this_month);
    let line = format!("{}{}",
        last_done.map(|l| format!("{} went in during {}{}. ", fmt::money(total(l)), fmt::month_label(&l.month),
            if plan > 0. { format!(" against {} of about {} a month", if from_file { "a plan" } else { "your usual pace" }, fmt::money(plan)) } else { String::new() }))
            .unwrap_or_default(),
        streaks.iter().map(|(a, s)| if s.missed.is_empty() {
            format!("{} has had a buy every month since {}", account_name(*a),
                fmt::month_label(&sim::ym(anser_core::dca::month_index(today) - s.span as i64 + 1)))
        } else {
            format!("{} missed {} of {} months{}", account_name(*a), s.missed.len(), s.span,
                s.longest_gap.as_ref().map(|g| format!(" (longest gap {} months, {}–{})", g.2, fmt::month_label(&g.0), fmt::month_label(&g.1))).unwrap_or_default())
        }).collect::<Vec<_>>().join("; ") + if streaks.is_empty() { "" } else { "." });

    // the chart: a stack per month, one color per account, the plan across
    let labels: Vec<String> = shown.iter().map(|x| fmt::month_label(&x.month)).collect();
    let series: Vec<(&'static str, Vec<f64>, AdaptiveColor)> = accts.iter()
        .map(|a| (a.label(), shown.iter().map(|x| x.by[a.index()]).collect(), color(*a))).collect();
    let rows: Vec<(String, Vec<(Account, f64)>)> = shown.iter()
        .map(|x| (fmt::month_label(&x.month), accts.iter().map(|a| (*a, x.by[a.index()])).collect())).collect();
    let readout = move |i: Option<usize>| {
        let Some((month, by)) = i.and_then(|i| rows.get(i)).or(rows.last()) else { return String::new() };
        let sum: f64 = by.iter().map(|x| x.1).sum();
        if by.len() < 2 {
            return format!("{month} · {}", fmt::money(sum));
        }
        format!("{month} · {} · {}", fmt::money(sum),
            by.iter().filter(|x| x.1 > 0.).map(|(a, v)| format!("{} {}", account_name(*a), fmt::compact(*v))).collect::<Vec<_>>().join(", "))
    };
    let legend = view().flex_row().flex_wrap().items_center().gap(px(sp::M))
        .children(accts.iter().filter(|_| accts.len() > 1).map(|a| ui::legend(color(*a), account_name(*a))))
        .when(plan > 0., |v| v.child(view().flex_row().items_center().gap(px(6.0))
            .child(view().w(px(12.0)).h(px(1.5)).bg(theme().foreground.opacity(0.6)))
            .child(ui::caption(format!("{} {}", if from_file { "plan" } else { "usual pace" }, fmt::compact(plan))))));
    let chart = ui::card().flex_1().flex_grow(1.6).min_w(px(340.0)).gap(px(8.0))
        .child(ui::section("Money in per month", &format!("{}, last {} months", fmt::base_ccy(), shown.len())))
        .child(legend)
        .child(if shown.is_empty() { view().child(ui::caption("No money in yet.")) } else {
            charts::bars_with_line(labels, series, (plan > 0.).then_some(plan), 200., "Money in per month", readout)
        });

    let this = m.p.months_in.iter().find(|x| x.month.as_str() == this_month);
    let row = |i: usize, a: Account| {
        let (amount, file) = m.plan[a.index()];
        let s = streaks.iter().find(|x| x.0 == a).map(|x| &x.1);
        let mut facts = vec![format!("this month {}", fmt::compact(this.map(|x| x.by[a.index()]).unwrap_or(0.)))];
        if let Some(s) = s {
            facts.push(format!("buys in {} of {} months", s.active, s.span));
            facts.push(format!("streak {}", s.current));
            if s.longest > s.current {
                facts.push(format!("best {}", s.longest));
            }
        }
        view().gap(px(2.0)).py(px(7.0))
            .when(i > 0, |v| v.border_t_1().border_color(theme().border.opacity(0.6)))
            .child(view().flex_row().items_center().gap(px(8.0))
                .child(ui::dot(color(a), 8.0))
                .child(text(account_name(a)).flex_1().text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM))
                .child(text(if a == Account::Revolut { "one-off".to_string() } else { format!("{} / mo", fmt::compact(amount)) })
                    .text_size(px(ts::BODY)).tabular_nums())
                .child(ui::caption(if a == Account::Revolut { "" } else if file { "plan" } else { "recent" })))
            .child(ui::caption_wrap(facts.join(" · ")).pl(px(16.0)).tabular_nums())
    };
    let side = ui::card().flex_1().min_w(px(240.0)).gap(px(2.0))
        .child(ui::section("Consistency", &format!("buys in {} of {} months", overall.active, overall.span)))
        .children(accts.iter().enumerate().map(|(i, a)| row(i, *a)))
        .when(m.pause.is_some() && accts.contains(&Account::Crypto), |v| {
            let p = m.pause.as_ref().unwrap();
            let usd = |v: f64| fmt::money(v * m.p.usd);
            v.child(note(format!("BTC buying paused {} months ({} to {}). Buying the usual {} a month through it would have put in {}, worth {} today: the pause {} {}.",
                p.months, fmt::month_label(&p.from), fmt::month_label(&p.to), usd(p.monthly_usd), usd(p.money_usd), usd(p.value_usd),
                if p.cost_usd() >= 0. { "cost" } else { "saved" }, usd(p.cost_usd().abs()))))
        })
        .child(note(if from_file {
            "The plan is from your saved settings.".to_string()
        } else {
            // a server that keeps settings has its own copy: the file's [plan] isn't read
            let how = if anser_core::user_settings::server_side() { String::new() } else {
                format!(" Set a plan in invest.toml ([plan], one line per account, in {} a month).", fmt::base_ccy())
            };
            format!("No plan set, so the usual pace is each account's median of its last 3 complete months.{how}")
        }));

    view().gap(px(sp::GRID))
        .child(head("Money in", if from_file { "per month, against the plan" } else { "per month, against your usual pace" },
            &format!("Money in = {}. A buy month counts {}. The running month only counts as missed once it is over.",
                words(&m.mine(&[(Account::FlexInvest, "FlexInvest purchases"), (Account::Ibkr, "broker deposits (the money sits as cash until it buys something)"),
                    (Account::Crypto, "crypto purchases at their USD cost")]), "and"),
                words(&m.mine(&[(Account::FlexInvest, "FlexInvest purchases"), (Account::Ibkr, "broker trades"), (Account::Crypto, "crypto buys")]), "and")),
            line))
        // top-aligned: the chart has a fixed height
        .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID)).child(chart).child(side))
}

// ---------------------------------------------------- where the value came from

/// One part of the value: label, amount, color, what it is.
struct Part {
    label: &'static str,
    v: f64,
    color: AdaptiveColor,
    what: &'static str,
}

/// Money in, then each part as a bar from the middle, then the value.
fn breakdown(parts: &[Part], money_in: f64, value: f64) -> View {
    let max = parts.iter().map(|p| p.v.abs()).fold(1e-9, f64::max);
    let row = |label: &str, what: &str, amount: String, bar: Option<(f64, AdaptiveColor)>, strong: bool| {
        let weight = if strong { FontWeight::SEMIBOLD } else { FontWeight::NORMAL };
        let name = view().child(text(label.to_string()).text_size(px(ts::BODY)).font_weight(weight))
            .when(!what.is_empty(), |v| v.child(ui::caption_wrap(what.to_string())));
        let track = view().h(px(8.0)).rounded_full().bg(theme().muted.opacity(0.6))
            .when_some(bar, |v, (frac, c)| v.child(view().h_full().rounded_full().bg(c).w(relative(frac.clamp(0.01, 1.) as f32))));
        let amount = text(amount).flex_shrink_0().text_right().text_size(px(ts::BODY)).font_weight(weight).tabular_nums().number_of_lines(1u32);
        // on the phone the bar goes under the words and the amount
        if crate::shell::compact() {
            return view().py(px(6.0)).gap(px(4.0))
                .child(view().flex_row().items_center().gap(px(12.0)).child(name.flex_1().min_w(px(0.0))).child(amount))
                .child(track);
        }
        view().flex_row().items_center().gap(px(12.0)).py(px(6.0))
            .child(name.w(px(180.0)).flex_shrink_0())
            .child(track.flex_1().min_w(px(60.0)))
            .child(amount.w(px(120.0)))
    };
    ui::card().gap(px(0.0))
        .child(row("Money in", "deposits minus withdrawals", fmt::money(money_in), None, false))
        // a part that's nothing here (no foreign lines) says nothing
        .children(parts.iter().filter(|p| p.v.abs() >= 0.5).map(|p| row(p.label, p.what, fmt::signed_money(p.v), Some((p.v.abs() / max, p.color)), false)))
        .child(view().h(px(1.0)).bg(theme().border))
        .child(row("Value now", "", fmt::money(value), None, true))
}

/// Months of the all-accounts charts.
const SPLIT_MONTHS: usize = 24;

/// All accounts (month-ends) or the broker (daily statement values); none
/// for an account without the split.
fn origin(m: &Model, scope: Option<Account>) -> Option<View> {
    let (cm, cf, cfee, co) = (ui::money_in(), ui::tok("chart-3"), ui::money_out(), theme().muted_foreground);
    let legend = |items: &[(AdaptiveColor, &str)]| view().flex_row().flex_wrap().gap(px(sp::M))
        .children(items.iter().map(|(c, l)| ui::legend(*c, l)));
    match scope {
        None => {
            let rows: Vec<_> = m.split.iter().filter(|x| x.money_in > 0. || x.value > 0.).collect();
            let rows = rows[rows.len().saturating_sub(SPLIT_MONTHS)..].to_vec();
            let last = rows.last().copied()?;
            let line = format!("Everything is worth {}: {} put in, {} from the markets{} and {} in broker commissions.",
                fmt::money(last.value), fmt::money(last.money_in), fmt::signed_money(last.market),
                if last.fx.abs() >= 0.5 { format!(", {} from the broker's currency moves", fmt::signed_money(last.fx)) } else { String::new() }, fmt::money(last.fees));
            let parts = [
                Part { label: "Market", v: last.market, color: cm, what: "funds, coins, broker prices" },
                Part { label: "Currency", v: last.fx, color: cf, what: "the broker's foreign lines" },
                Part { label: "Fees", v: -last.fees, color: cfee, what: "broker commissions" },
            ];
            let labels: Vec<String> = rows.iter().map(|r| fmt::month_label(&r.month)).collect();
            // where the value first passed the money in, for good
            let crossed = rows.iter().rposition(|r| r.value < r.money_in).map(|i| i + 1).filter(|i| *i < rows.len() && *i > 0);
            let pts: Vec<(String, f64, f64)> = rows.iter().map(|r| (fmt::month_label(&r.month), r.value, r.money_in)).collect();
            let value_chart = charts::lines(labels.clone(), vec![
                Line::new(rows.iter().map(|r| r.value).collect(), theme().primary).fill(),
                Line::new(rows.iter().map(|r| r.money_in).collect(), theme().muted_foreground).width(1.5),
            ], None, 220., Axis::default(), "Value against money in", move |i| {
                let (mo, v, inn) = &pts[i];
                format!("{mo} · value {} · in {} · {}", fmt::money(*v), fmt::money(*inn), fmt::signed_money(v - inn))
            });
            let gp: Vec<(String, f64, f64, f64, f64)> = rows.iter().map(|r| (fmt::month_label(&r.month), r.value - r.money_in, r.market, r.fx, r.fees)).collect();
            let parts_chart = charts::lines(labels, vec![
                Line::new(gp.iter().map(|x| x.1).collect(), theme().foreground),
                Line::new(gp.iter().map(|x| x.2).collect(), cm).width(1.5),
                Line::new(gp.iter().map(|x| x.3).collect(), cf).width(1.5),
                Line::new(gp.iter().map(|x| -x.4).collect(), cfee).width(1.5),
            ], None, 220., Axis::default(), "The gain, split", move |i| {
                let (mo, g, mk, fx, fee) = &gp[i];
                format!("{mo} · gain {} · market {} · currency {} · fees {}", fmt::compact(*g), fmt::compact(*mk), fmt::compact(*fx), fmt::compact(-fee))
            });
            Some(view().gap(px(sp::GRID))
                .child(head("Where the value came from", "money in, then what the markets, currencies and fees did",
                    "Month-ends. Market: price moves of every holding (funds, coins and the broker's, each in its own currency). Currency: what the broker's foreign-currency holdings gained or lost against your currency since each buy. Fees: broker commissions. Past broker months use its month-end value.",
                    line))
                .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
                    .child(view().flex_1().min_w(px(320.0)).child(breakdown(&parts, last.money_in, last.value)))
                    .child(ui::card().flex_1().flex_grow(1.3).min_w(px(340.0)).gap(px(8.0))
                        .child(ui::section("Value vs money in", &match crossed {
                            Some(i) => format!("ahead of the money in since {}", fmt::month_label(&rows[i].month)),
                            None if last.value >= last.money_in => "ahead of the money in all along".into(),
                            None => "below the money in".into(),
                        }))
                        .child(legend(&[(theme().primary, "value"), (theme().muted_foreground, "money in")]))
                        .child(value_chart)))
                .child(ui::card().gap(px(8.0))
                    .child(ui::section("The gain, split", "month-ends"))
                    .child(legend(&[(theme().foreground, "gain"), (cm, "market"), (cf, "currency"), (cfee, "fees")]))
                    .child(parts_chart))
                .child(note("Only the broker has a currency part here: a fund priced in your currency carries its currency moves inside its price, and crypto is priced in USD.")))
        }
        Some(Account::Ibkr) => {
            let s = m.broker_split.last()?;
            let first = m.broker_split.first().map(|x| x.date.clone()).unwrap_or_default();
            let line = format!("Of the broker's {} gain since {}, the market added {}{}, and commissions took {}; {} is cash interest, conversion spreads and pricing differences.",
                fmt::signed_money(s.gain()), crate::store::date_label(&first), fmt::signed_money(s.market),
                if s.fx.abs() >= 0.5 { format!(", currency moves {}", fmt::signed_money(s.fx)) } else { String::new() }, fmt::money(s.fees), fmt::signed_money(s.other));
            let parts = [
                Part { label: "Market", v: s.market, color: cm, what: "prices, in each holding's currency" },
                Part { label: "Currency", v: s.fx, color: cf, what: "trading currencies since each buy" },
                Part { label: "Fees", v: -s.fees, color: cfee, what: "commissions" },
                Part { label: "Other", v: s.other, color: co, what: "interest, FX spread, marks" },
            ];
            let d = &m.broker_split;
            let pts: Vec<(String, f64, f64, f64, f64, f64)> = d.iter().map(|x| (x.date.clone(), x.gain(), x.market, x.fx, x.fees, x.other)).collect();
            let chart = charts::lines(d.iter().map(|x| day_label(&x.date)).collect(), vec![
                Line::new(pts.iter().map(|x| x.1).collect(), theme().foreground),
                Line::new(pts.iter().map(|x| x.2).collect(), cm).width(1.5),
                Line::new(pts.iter().map(|x| x.3).collect(), cf).width(1.5),
                Line::new(pts.iter().map(|x| -x.4).collect(), cfee).width(1.5),
                Line::new(pts.iter().map(|x| x.5).collect(), co).width(1.2),
            ], None, 240., Axis::default(), "The broker's gain, split", move |i| {
                let (d, g, mk, fx, fee, o) = &pts[i];
                format!("{} · gain {} · market {} · currency {} · fees {} · other {}", crate::store::date_label(d),
                    fmt::compact(*g), fmt::compact(*mk), fmt::compact(*fx), fmt::compact(-fee), fmt::compact(*o))
            });
            Some(view().gap(px(sp::GRID))
                .child(head("Where the value came from", "money in, then what the markets, currencies and fees did",
                    "Daily. Holdings are valued at each day's close in their own currency (within a few units of the broker's marks), cost at the price and rate of each buy. Market: price moves at the buy's rate. Currency: what the trading currencies did against yours on those units since. Other: cash interest, conversion spreads and the broker's marks against the closes.",
                    line))
                .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
                    .child(view().flex_1().min_w(px(320.0)).child(breakdown(&parts, s.money_in, s.value)))
                    .child(ui::card().flex_1().flex_grow(1.3).min_w(px(340.0)).gap(px(8.0))
                        .child(ui::section("The gain, split", "daily statement values"))
                        .child(legend(&[(theme().foreground, "gain"), (cm, "market"), (cf, "currency"), (cfee, "fees"), (co, "other")]))
                        .child(chart))))
        }
        _ => None,
    }
}

// -------------------------------------------------------------- by holding

/// A row of a diverging bar: gains right of the middle, losses left.
fn diverging(label: String, v: f64, max: f64, c: AdaptiveColor) -> View {
    let frac = if max > 0. { (v.abs() / max).clamp(0., 1.) as f32 } else { 0. };
    let half = |on: bool, right: bool| view().flex_1().h(px(8.0)).flex_row().when(!right, |v| v.justify_end())
        .child(view().h_full().rounded(ui::r(2.0)).when(on, |v| v.w(relative(frac)).bg(c)));
    view().flex_row().items_center().gap(px(8.0)).py(px(4.0))
        .child(text(label).w(px(124.0)).flex_shrink_0().text_size(px(ts::BODY)).number_of_lines(1u32))
        .child(view().flex_row().flex_1().min_w(px(60.0)).items_center()
            .child(half(v < 0., false))
            .child(view().w(px(1.0)).h(px(14.0)).bg(theme().border))
            .child(half(v >= 0., true)))
        .child(text(fmt::signed_money(v)).w(px(110.0)).flex_shrink_0().text_right().text_size(px(ts::BODY)).tabular_nums()
            .text_color(ui::signed_color(v)).number_of_lines(1u32))
}

fn by_holding(m: &Model, scope: Option<Account>) -> View {
    let held = super::holdings_in(m, scope);
    let paint = |a: Option<Account>| a.map(color).unwrap_or(theme().primary);
    let broker = m.p.accounts.iter().find(|a| a.account == Account::Ibkr).filter(|_| scope.is_none() || scope == Some(Account::Ibkr));
    let in_broker = |f: &dyn Fn(&anser_core::portfolio::Holding) -> Option<f64>| -> f64 {
        m.p.holdings.iter().filter(|h| h.account == Some(Account::Ibkr)).filter_map(f).fold(0., |a, b| a + b)
    };
    let mut since: Vec<(String, f64, AdaptiveColor)> = held.iter().filter(|h| h.gain_hkd().abs() >= 1.)
        .map(|h| (short(h), h.gain_hkd(), paint(h.account))).collect();
    let mut ytd: Vec<(String, f64, AdaptiveColor)> = held.iter()
        .filter_map(|h| Some((short(h), h.gain_ytd_hkd?, paint(h.account)))).filter(|x| x.1.abs() >= 1.).collect();
    // the broker's account result beyond its holdings: cash, fees, currency on cash
    if let Some(a) = broker {
        let rest = a.gain() - in_broker(&|h| Some(h.gain_hkd()));
        if rest.abs() >= 1. {
            // what selling shares earned is the account's, not a holding's
            let sold = m.p.plans.iter().any(|p| p.dca.sold_qty > 0.);
            since.push((if sold { "Broker sales, cash, fees" } else { "Broker cash, fees" }.into(), rest, theme().muted_foreground));
        }
        if let Some(rest) = a.gain_ytd.map(|g| g - in_broker(&|h| h.gain_ytd_hkd)).filter(|r| r.abs() >= 1.) {
            ytd.push(("Broker cash, fees".into(), rest, theme().muted_foreground));
        }
    }
    since.sort_by(|a, b| b.1.total_cmp(&a.1));
    ytd.sort_by(|a, b| b.1.total_cmp(&a.1));
    let missing: Vec<String> = held.iter().filter(|h| h.gain_ytd_hkd.is_none()).map(|h| short(h)).collect();
    let sum = |v: &[(String, f64, AdaptiveColor)]| v.iter().fold(0., |a, x| a + x.1);
    let (total_since, total_ytd) = (sum(&since), sum(&ytd));
    let line = match (since.first(), ytd.first()) {
        (Some(s), Some(y)) => format!("Since the start, {} made the most: {} of the {} gain. This year the biggest contributor is {} ({}), out of {} in total.",
            s.0, fmt::signed_money(s.1), fmt::signed_money(total_since), y.0, fmt::signed_money(y.1), fmt::signed_money(total_ytd)),
        (Some(s), None) => format!("Since the start, {} made the most: {} of the {} gain.", s.0, fmt::signed_money(s.1), fmt::signed_money(total_since)),
        _ => "Not enough history to split the gain yet.".into(),
    };
    let block = |title: &str, rows: &[(String, f64, AdaptiveColor)], total: f64, foot: Option<String>| {
        let max = rows.iter().map(|r| r.1.abs()).fold(0., f64::max);
        ui::card().flex_1().min_w(px(320.0)).gap(px(8.0))
            .child(ui::section(title, &format!("total {}", fmt::signed_money(total))))
            .child(view().children(rows.iter().map(|r| diverging(r.0.clone(), r.1, max, r.2))))
            .when(rows.is_empty(), |v| v.child(ui::caption("Nothing measurable yet.")))
            .when_some(foot, |v, n| v.child(note(n)))
    };
    view().gap(px(sp::GRID))
        .child(head("By holding", "each holding's share of the gain, since the start and this year",
            "Since the start: each holding's value minus its cost (a broker holding: what the shares still held cost; a coin: the net money put in). What selling shares earned is in the broker's row. This year: the market result since 1 January (units held × each day's or week's price move), so money put in during the year never counts as gain. The broker's account result also includes its cash, commissions and currency moves on cash, shown as their own row.",
            line))
        .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
            .child(block("Since the start", &since, total_since, None))
            .child(block("This year", &ytd, total_ytd,
                (!missing.is_empty()).then(|| format!("Not measurable this year (no price history): {}.", missing.join(", "))))))
}
