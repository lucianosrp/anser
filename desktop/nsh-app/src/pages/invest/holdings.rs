//! Investments › Holdings: one table for every account (or the picked
//! one), the week's and month's movers, and a holding's own view: its price
//! with your buys, the regular-buying analysis, its fees and its risk. This
//! is what the GPUI app spread over Broker › Overview, Broker › Monitoring,
//! Deep dive › DCA and Risk, Investments › Holdings and Crypto › BTC DCA.

use anser_core::portfolio::{Account, Holding};
use anser_core::Bundle;
use nsh_base::theme;
use nsh_core::prelude::*;

use super::{Inv, Model, Sort, head, holdings_in, key, mark, pct, pct_opt, short, subtitle, tone_opt, words};
use crate::pages::dca_view::{self, Unit};
use crate::store::Store;
use crate::ui::{self, Tile, sp, ts};
use crate::zoom::px;
use crate::{charts, fmt};

pub fn render(s: &Store, m: &Model, scope: Option<Account>, inv: Inv) -> Vec<AnyElement> {
    let open = inv.holding.get();
    if let Some(h) = open.as_deref().and_then(|k| m.p.holdings.iter().find(|h| key(h) == k)) {
        return detail(s, m, h, inv);
    }
    let rows = holdings_in(m, scope);
    if rows.is_empty() {
        return vec![ui::card().child(ui::caption("No holdings in this account.")).into_element()];
    }
    vec![summary(&s.bundle, m, scope, &rows).into_element(), table(m, &rows, inv).into_element(), movers(m, &rows, inv).into_element()]
}

/// A broker holding's yearly fund fee (TER) from the server's cost model:
/// (TER %, HKD a year).
fn ter(b: &Bundle, symbol: &str) -> Option<(Option<f64>, Option<f64>)> {
    b.arr(&["costs", "running", "holdings"]).iter()
        // "IBKR VWRA": the broker account's name, then the symbol
        .find(|h| h.get("holding").and_then(|x| x.as_str()).is_some_and(|n| n.strip_suffix(symbol).is_some_and(|a| a.ends_with(' '))))
        .map(|h| (h.get("ter_pct").and_then(|x| x.as_f64()), h.get("fee_yr_hkd").and_then(|x| x.as_f64())))
}

// ---------------------------------------------------------------- summary

/// Value, cost and gain of what's shown; the broker adds what it costs and
/// its idle cash.
fn summary(b: &Bundle, m: &Model, scope: Option<Account>, rows: &[&Holding]) -> View {
    let value: f64 = rows.iter().map(|h| h.value_hkd).sum();
    let cost: f64 = rows.iter().map(|h| h.cost_hkd).sum();
    let gain = value - cost;
    let on = |a: f64, b: f64| if b.abs() > 1e-9 { a / b * 100. } else { 0. };
    let broker = scope == Some(Account::Ibkr);
    let fees = m.p.plans.iter().filter(|p| p.dca.position_qty() > 1e-9).fold(0., |a, p| a + p.fees_hkd());
    // commissions are set against everything bought, sold units included
    let bought: f64 = rows.iter().map(|h| m.p.plans.iter().find(|p| p.symbol == h.symbol).map_or(h.cost_hkd, |p| p.cost_hkd())).sum();
    let fee_yr = rows.iter().filter_map(|h| ter(b, &h.symbol).and_then(|t| t.1)).fold(0., |a, v| a + v);
    let tiles = view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::explained("Market value", "Every holding at today's prices: the broker's marks, the coins' last price, the fund's units × NAV.", fmt::money(value))
            .sub(format!("{} holding{}", rows.len(), if rows.len() == 1 { "" } else { "s" })).min_w(150.).render())
        .child(Tile::explained("Cost", "What the units you hold cost, commissions included, each buy at the exchange rate of its day.", fmt::money(cost)).sub("incl. commissions").min_w(150.).render())
        .child(Tile::explained("Unrealized", "Market value minus cost. Because cost is at each buy's exchange rate, currency moves are part of this gain.", fmt::signed_money(gain))
            .tone(ui::signed_color(gain)).sub(format!("{} on cost", pct(on(gain, cost)))).min_w(150.).render())
        .when(broker, |v| v
            .child(Tile::explained("Commissions paid", "Every IBKR commission on these holdings. Small orders hit the per-order minimum, so fewer, larger buys cost less.", fmt::money(fees))
                .sub(format!("{:.2}% of buys", on(fees, bought))).min_w(150.).render())
            .child(Tile::explained("Fund fees / yr", "Each fund's yearly fee (TER) at today's value. It is taken inside the fund price, so it never shows as a transaction.", format!("{}/yr", fmt::money(fee_yr)))
                .sub(format!("{:.2}% of value", on(fee_yr, value))).min_w(150.).render())
            .child(Tile::explained("Uninvested cash", "Cash in the broker account, not in any position.", fmt::money(m.broker_cash))
                .sub(format!("{:.0}% of the account", on(m.broker_cash, value + m.broker_cash))).min_w(150.).render()));
    view().gap(px(8.0)).child(tiles).when(scope.is_none(), |d| d.child(ui::caption_wrap(
        "Why these differ from Worth now: market value counts only the holdings, while worth also holds the broker's uninvested cash. \
         Unrealized is against what the units cost; gain is against all the money put in.")))
}

// ------------------------------------------------------------------ table

fn sorted<'a>(rows: &[&'a Holding], (sort, desc): (Sort, bool)) -> Vec<&'a Holding> {
    let mut v = rows.to_vec();
    let k = |h: &Holding| -> f64 {
        match sort {
            Sort::Value | Sort::Name => h.value_hkd,
            Sort::Gain => h.gain_hkd(),
            Sort::M1 => h.ret_1m.unwrap_or(f64::NEG_INFINITY),
            Sort::Ytd => h.ret_ytd.unwrap_or(f64::NEG_INFINITY),
        }
    };
    if sort == Sort::Name {
        v.sort_by_key(|h| short(h).to_lowercase());
    } else {
        v.sort_by(|a, b| k(a).total_cmp(&k(b)));
    }
    // names read A→Z when "descending" (the first click)
    if desc != (sort == Sort::Name) {
        v.reverse();
    }
    v
}

/// The mark, the name (tagged when it has the buys analysis) and what it is.
fn name_cell(m: &Model, h: &Holding, has_plan: bool) -> View {
    let proxy = h.proxy.as_deref().map(|p| if p == "held at cost" { format!(" · {p}") } else { format!(" · returns via {p}") }).unwrap_or_default();
    view().flex_row().flex_1().min_w(px(120.0)).items_center().gap(px(8.0))
        .child(mark(m, h, 22.0))
        .child(view().flex_1().min_w(px(0.0))
            .child(view().flex_row().items_center().gap(px(6.0))
                .child(text(short(h)).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).number_of_lines(1u32))
                .when(has_plan, |v| v.child(ui::tag("buys"))))
            .child(ui::caption_wrap(format!("{}{proxy}", subtitle(m, h)))))
}

/// A holding on the phone: name and value, then gain, weight and returns.
fn compact_row(m: &Model, h: &Holding, weight: f64, has_plan: bool, token: &'static str) -> View {
    let figure = |label: &str, value: String, color: AdaptiveColor| view().flex_row().gap(px(3.0))
        .child(ui::caption(label.to_string()))
        .child(text(value).text_size(px(ts::CAPTION)).tabular_nums().text_color(color));
    view().gap(px(4.0)).py(px(8.0)).px(px(4.0)).rounded(ui::r(6.0)).border_t_1().border_color(theme().border)
        .cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(name_cell(m, h, has_plan))
            .child(view().flex_shrink_0().items_end()
                .child(text(fmt::compact(h.value_hkd)).text_size(px(ts::BODY)).tabular_nums())
                .child(text(format!("{} {}", fmt::compact(h.gain_hkd()), pct_opt(h.gain_pct()))).text_size(px(ts::CAPTION)).tabular_nums()
                    .text_color(ui::signed_color(h.gain_hkd())))))
        .child(view().flex_row().items_center().gap(px(10.0)).pl(px(30.0))
            .child(figure("weight", format!("{weight:.1}%"), theme().foreground))
            .child(figure("1M", pct_opt(h.ret_1m), tone_opt(h.ret_1m)))
            .child(figure("YTD", pct_opt(h.ret_ytd), tone_opt(h.ret_ytd)))
            .child(view().flex_1())
            .child(view().w(px(56.0)).h(px(18.0)).flex_shrink(1.0)
                .when(h.spark.len() >= 2, |v| v.child(ui::sparkline(&h.spark, token, 18.0)))))
}

/// The day `days` before today, as the price returns count it.
fn ago(days: i64) -> String {
    anser_core::portfolio::days_before(&crate::store::today().format("%Y-%m-%d").to_string(), days)
}

fn table(m: &Model, rows: &[&Holding], inv: Inv) -> View {
    let total: f64 = rows.iter().map(|h| h.value_hkd).sum();
    let weight = |h: &Holding| if total > 0. { h.value_hkd / total * 100. } else { 0. };
    let by_value = sorted(rows, (Sort::Value, true));
    let top3: f64 = by_value.iter().take(3).map(|h| weight(h)).sum();
    let (up, down) = {
        let from = ago(30);
        let mut r: Vec<&Holding> = rows.iter().copied().filter(|h| h.ret_1m.is_some() && h.held_since(&from)).collect();
        r.sort_by(|a, b| a.ret_1m.unwrap_or(0.).total_cmp(&b.ret_1m.unwrap_or(0.)));
        (r.last().copied(), r.first().copied())
    };
    let line = format!("{} holdings. The biggest is {} at {:.0}% of the total{}{}",
        rows.len(), by_value.first().map(|h| short(h)).unwrap_or_default(), by_value.first().map(|h| weight(h)).unwrap_or(0.),
        if rows.len() > 3 { format!(", and the top three make {top3:.0}%") } else { String::new() },
        match (up, down) {
            (Some(u), Some(d)) if u.symbol != d.symbol => format!(". Over the past month {} did best ({}) and {} worst ({}).", short(u), pct_opt(u.ret_1m), short(d), pct_opt(d.ret_1m)),
            _ => ".".into(),
        });
    let order = inv.sort.get();
    let head_cell = move |label: &'static str, sort: Option<Sort>, w: Option<f32>| {
        let on = sort == Some(order.0);
        let arrow = if on { if order.1 != (order.0 == Sort::Name) { " ↓" } else { " ↑" } } else { "" };
        let t = text(format!("{}{arrow}", label.to_uppercase())).text_size(px(11.0)).font_weight(FontWeight::MEDIUM).number_of_lines(1u32)
            .text_color(if on { theme().foreground } else { theme().muted_foreground });
        let cell = match w {
            Some(w) => view().w(px(w)).flex_shrink(1.0).min_w(px(w * 0.75)).items_end().child(t),
            None => view().flex_1().min_w(px(120.0)).child(t),
        };
        match sort {
            Some(s) => cell.cursor(Cursor::Pointer).on_press(move |_: &PressEvent| {
                let (cur, desc) = inv.sort.get_untracked();
                inv.sort.set(if cur == s { (s, !desc) } else { (s, true) });
            }),
            None => cell,
        }
    };
    let num = |s: String, w: f32| text(s).w(px(w)).flex_shrink(1.0).min_w(px(w * 0.75)).text_right().text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32);
    let compact = crate::shell::compact();
    // the phone has no columns to head: the sorts are a line of their own
    let header = if compact {
        let sorts = [("Name", Sort::Name), ("Value", Sort::Value), ("Gain", Sort::Gain), ("1M", Sort::M1), ("YTD", Sort::Ytd)];
        view().flex_row().flex_wrap().pb(px(2.0)).children(sorts.map(|(l, s)| {
            head_cell(l, Some(s), Some(58.)).h(px(crate::shell::TOUCH)).justify_center().items_center()
        }))
    } else {
        view().flex_row().gap(px(10.0)).pb(px(6.0)).border_b_1().border_color(theme().border)
        .child(head_cell("Holding", Some(Sort::Name), None))
        .child(head_cell("Value", Some(Sort::Value), Some(90.)))
        .child(head_cell("Weight", None, Some(56.)))
        .child(head_cell("Gain", Some(Sort::Gain), Some(130.)))
        .child(head_cell("1M", Some(Sort::M1), Some(60.)))
        .child(head_cell("YTD", Some(Sort::Ytd), Some(60.)))
        .child(head_cell("3 months", None, Some(76.)))
    };
    let body = sorted(rows, order).into_iter().map(|h| {
        let k = key(h);
        let has_plan = m.dca_of(h).is_some();
        let token = h.account.map(super::account_token).unwrap_or("primary");
        if compact {
            return compact_row(m, h, weight(h), has_plan, token)
                .on_press(move |_: &PressEvent| inv.holding.set(Some(k.clone())));
        }
        view().flex_row().items_center().gap(px(10.0)).py(px(7.0)).px(px(4.0)).rounded(ui::r(6.0)).border_t_1().border_color(theme().border)
            .cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent))
            .on_press(move |_: &PressEvent| inv.holding.set(Some(k.clone())))
            .child(name_cell(m, h, has_plan))
            .child(num(fmt::compact(h.value_hkd), 90.))
            .child(num(format!("{:.1}%", weight(h)), 56.).text_color(theme().muted_foreground))
            .child(num(format!("{} {}", fmt::compact(h.gain_hkd()), pct_opt(h.gain_pct())), 130.).text_color(ui::signed_color(h.gain_hkd())))
            .child(num(pct_opt(h.ret_1m), 60.).text_color(tone_opt(h.ret_1m)))
            .child(num(pct_opt(h.ret_ytd), 60.).text_color(tone_opt(h.ret_ytd)))
            .child(view().w(px(76.0)).flex_shrink(1.0).min_w(px(48.0)).h(px(22.0))
                .when(h.spark.len() >= 2, |v| v.child(ui::sparkline(&h.spark, token, 22.0))))
    }).collect::<Vec<_>>();
    view().gap(px(sp::GRID))
        .child(head("Holdings", "every fund, ETF, stock and coin · a row opens it",
            &format!("Value at today's prices ({}). Gain = value minus cost, each buy at its own exchange rate; a broker holding's cost is what the shares still held cost, on average, so what selling earned is in the account's gain, not here. 1M and YTD are price returns of each holding's own listing{}, also from before you bought it; the best and worst of the month are among what you held all month.{} Click a column to sort; \"buys\" marks the holdings with the regular-buying analysis.",
                words(&m.mine(&[(Account::Ibkr, "the broker's marks"), (Account::Crypto, "the coins' last price"), (Account::FlexInvest, "FlexInvest units × NAV")]), "and"),
                if m.has(Account::FlexInvest) { ": the FlexInvest fund through MSCI World (URTH), its proxy" } else { "" },
                if m.has(Account::Crypto) { " The coins are split to add up to the server's crypto total." } else { "" }),
            line))
        .child(ui::card().child(header).children(body))
}

// ----------------------------------------------------------------- movers

fn movers(m: &Model, rows: &[&Holding], inv: Inv) -> View {
    let ranked = |days: i64, f: fn(&Holding) -> Option<f64>| -> Vec<(&Holding, f64, f64)> {
        let from = ago(days);
        let mut v: Vec<(&Holding, f64, f64)> = rows.iter().filter(|h| h.held_since(&from)).filter_map(|h| f(h).map(|r| (*h, r, h.moved_hkd(r)))).collect();
        v.sort_by(|a, b| b.2.abs().total_cmp(&a.2.abs()));
        v.truncate(4);
        v
    };
    let week = ranked(7, |h| h.ret_1w);
    let month = ranked(30, |h| h.ret_1m);
    let phrase = |v: &[(&Holding, f64, f64)], when: &str| v.first()
        .map(|(h, r, x)| format!("{when} the biggest move was {} ({}, {})", short(h), pct(*r), fmt::signed_money(*x)))
        .unwrap_or_default();
    let line = [phrase(&week, "This week"), phrase(&month, "over the past month")]
        .into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("; ");
    let list = |title: &str, v: &[(&Holding, f64, f64)]| {
        let net: f64 = v.iter().map(|x| x.2).sum();
        ui::card().flex_1().min_w(px(280.0)).gap(px(4.0))
            .child(view().flex_row().justify_between().items_center().gap(px(8.0))
                .child(ui::title(title.to_owned()))
                .child(ui::caption(format!("these: {}", fmt::signed_money(net)))))
            .children(v.iter().map(|(h, r, x)| {
                let k = key(h);
                view().flex_row().items_center().gap(px(8.0)).py(px(6.0)).border_t_1().border_color(theme().border)
                    .cursor(Cursor::Pointer).on_press(move |_: &PressEvent| inv.holding.set(Some(k.clone())))
                    .child(mark(m, h, 18.0))
                    .child(text(short(h)).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
                    .child(text(pct(*r)).w(px(64.0)).text_right().text_size(px(ts::BODY)).tabular_nums().text_color(ui::signed_color(*r)))
                    .child(text(fmt::signed_money(*x)).w(px(96.0)).flex_shrink(1.0).min_w(px(70.0)).text_right().text_size(px(ts::BODY)).tabular_nums().text_color(ui::signed_color(*x)))
            }).collect::<Vec<_>>())
            .when(v.is_empty(), |d| d.child(ui::caption("No prices for this period.")))
    };
    view().gap(px(sp::GRID))
        .child(head("Top movers", "the biggest moves in money, this week and this month",
            &format!("Each holding's price return over the last 7 and 30 days, and what that move is in {} at today's value. Ranked by the size of that move, up or down. Holdings bought within the period, and those without daily or weekly prices{}, are left out.",
                fmt::base_ccy(), if m.has(Account::Revolut) { " (such as the Revolut pot)" } else { "" }),
            if line.is_empty() { "No price moves to show.".to_string() } else { format!("{line}.") }))
        .child(view().flex_row().flex_wrap().gap(px(sp::GRID))
            .child(list("This week", &week))
            .child(list("This month", &month)))
}

// ----------------------------------------------------------------- detail

/// One holding: what it is and how it did, then everything about its buys.
fn detail(s: &Store, m: &Model, h: &Holding, inv: Inv) -> Vec<AnyElement> {
    let total = m.p.value();
    let mut out: Vec<AnyElement> = Vec::new();
    let back = ui::button("All holdings", Some("arrow-left"), ui::Btn::Ghost, move || inv.holding.set(None));
    let figure = |label: &str, v: String, tone: AdaptiveColor| view().gap(px(2.0)).items_end()
        .child(text(v).text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums().number_of_lines(1u32).text_color(tone))
        .child(ui::caption(label.to_owned()));
    // BTC's page has two scopes, so each block says its own
    let is_btc = h.account == Some(Account::Crypto) && h.symbol == "BTC";
    let heading = |title: &str, scope: String| view().gap(px(2.0)).child(ui::section(title, "")).child(ui::caption_wrap(scope));
    out.push(view().gap(px(8.0)).child(view().flex_row().child(back))
        .when(is_btc, |v| v.child(heading("All your BTC",
            format!("Every BTC you hold, however you got it · today's value · {}", fmt::base_ccy()))))
        .child(ui::card().p(px(20.0)).flex_row().flex_wrap().items_center().gap(px(sp::XL))
        .child(view().flex_row().flex_1().min_w(px(240.0)).items_center().gap(px(12.0))
            .child(mark(m, h, 36.0))
            .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
                .child(text(short(h)).text_size(px(ts::TITLE + 2.0)).font_weight(FontWeight::SEMIBOLD).number_of_lines(1u32))
                .child({
                    let about = if short(h) == h.name { subtitle(m, h) } else { format!("{} · {}", h.name, subtitle(m, h)) };
                    // the phone wraps a fund's long name
                    if crate::shell::compact() { ui::caption_wrap(about) } else { ui::caption(about) }
                })))
        .child(figure("value", fmt::money(h.value_hkd), theme().foreground))
        .child(figure(&format!("gain {}", pct_opt(h.gain_pct())), fmt::signed_money(h.gain_hkd()), ui::signed_color(h.gain_hkd())))
        .child(figure("of everything", format!("{:.1}%", if total > 0. { h.value_hkd / total * 100. } else { 0. }), theme().foreground))
        .child(figure("1 week", pct_opt(h.ret_1w), tone_opt(h.ret_1w)))
        .child(figure("1 month", pct_opt(h.ret_1m), tone_opt(h.ret_1m)))
        .child(figure("this year", pct_opt(h.ret_ytd), tone_opt(h.ret_ytd)))).into_element());

    // BTC: the current plan or every BTC buy ever (mixing eras makes the
    // lump-sum comparison meaningless, so the plan is the default)
    let btc = is_btc.then(|| {
        let scope = inv.btc_scope.get();
        let live = s.bundle.f64(&["crypto", "assets", "BTC", "price"]).or_else(|| s.bundle.f64(&["crypto", "price", "BTC"]));
        (scope, anser_core::dca::analyze(&s.ledger, live, scope))
    });
    if let Some((scope, d)) = &btc {
        use anser_core::dca::Scope;
        let title = match scope {
            Scope::Plan => "The current plan",
            Scope::All => "All BTC buys",
        };
        out.push(view().gap(px(8.0))
            .child(heading(title, btc_caption(*scope, d.as_ref().map(|d| d.buys.as_slice()))))
            .child(view().flex_row().child(ui::segmented(&[(Scope::Plan.label(), Scope::Plan), (Scope::All.label(), Scope::All)], *scope, move |v| inv.btc_scope.set(v))))
            .into_element());
    }
    let plan = match &btc {
        Some((_, d)) => d.as_ref().map(|d| (d, "USD".to_string())),
        None => m.dca_of(h).map(|(d, c)| (d, c)),
    };
    match plan {
        Some((d, ccy)) if !d.buys.is_empty() => {
            let broker = h.account == Some(Account::Ibkr);
            out.extend(dca_view::render(d, &Unit { ccy, asset: h.symbol.clone(), weekly: !broker }));
            if broker {
                out.push(costs_and_risk(s, h, d).into_element());
            }
        }
        _ => {
            if h.spark.len() >= 2 {
                let n = h.spark.len();
                let v = h.spark.clone();
                out.push(view().gap(px(8.0))
                    .child(ui::section("Price", &match &h.proxy { Some(p) if p != "held at cost" => format!("recent closes, measured through {p}"), _ => "recent closes".to_string() }))
                    .child(ui::card().child(charts::line_chart((0..n).map(|_| String::new()).collect(), h.spark.clone(), 160., false, theme().primary, "Recent closes",
                        move |i| format!("{} of {} · {}", i + 1, n, fmt::dec2(v[i]))))).into_element());
            }
            out.push(super::note(match h.account {
                Some(Account::FlexInvest) => "FlexInvest's buys arrive as monthly bank transfers into the fund, so it has no per-buy prices: Contributions shows its money in.",
                Some(Account::Revolut) => "The Revolut pot's contents aren't in the data; it is held at cost.",
                _ => "No buys with prices for this holding in the local copy.",
            }).into_element());
        }
    }
    out
}

/// What the BTC analysis under the switch covers: which coins, since when,
/// in which currency (`dca::analyze`: what was bought, on the exchanges).
fn btc_caption(scope: anser_core::dca::Scope, buys: Option<&[anser_core::dca::Buy]>) -> String {
    let Some(buys) = buys.filter(|b| !b.is_empty()) else { return "No BTC buys with prices in the local copy.".into() };
    // without a recurring buy the current plan is every buy
    let start = buys.iter().find(|b| b.kind == "auto-invest").filter(|_| scope == anser_core::dca::Scope::Plan);
    let which = match start {
        Some(b) => format!("Only BTC bought since the recurring buys began on {}", crate::store::date_label(&b.date)),
        None => format!("Every BTC buy since {}", crate::store::date_label(&buys[0].date)),
    };
    format!("{which} (sales and rewards since then count) · USD, on weekly candles")
}

/// A broker holding's costs (commissions, the fund's yearly fee) and its
/// risk from the daily closes.
fn costs_and_risk(s: &Store, h: &Holding, d: &anser_core::dca::Dca) -> View {
    let plan = s.invest.p.plans.iter().find(|p| p.symbol == h.symbol);
    let fees = plan.map(|p| p.fees_hkd()).unwrap_or(0.);
    let cost = plan.map(|p| p.cost_hkd()).unwrap_or(h.cost_hkd);
    let (ter_pct, fee_yr) = ter(&s.bundle, &h.symbol).unwrap_or((None, None));
    let bars = s.ledger.bars.get(&h.symbol).map(Vec::as_slice).unwrap_or(&[]);
    let r = anser_core::risk::risk(&h.symbol, bars, d.buys.first().map(|b| b.date.as_str()));
    let on = |a: f64, b: f64| if b.abs() > 1e-9 { a / b * 100. } else { 0. };
    let mon = |d: &str| fmt::month_label(&d[..d.len().min(7)]);
    view().gap(px(8.0))
        .child(ui::section_info("Costs and risk", "what holding it costs, and how bumpy it has been",
            "Commissions: every one charged on this holding's buys, in your currency at each buy's rate. Fund fee: the yearly TER at today's value, taken inside the price. Volatility: the yearly standard deviation of daily returns (√252), the last year and all cached bars (up to five years). Worst fall: the deepest drop from a peak. Currency moves against your currency aren't in these. Past swings describe the ride so far; they don't forecast the next one."))
        .child(view().flex_row().flex_wrap().gap(px(sp::GRID))
            .child(Tile::new("Commissions", fmt::money(fees)).sub(format!("{:.2}% of cost", on(fees, cost))).tone(if on(fees, cost) >= 0.75 { ui::tok("warning") } else { theme().foreground }).min_w(170.).render())
            .child(Tile::new("Fund fee", ter_pct.map(|t| format!("{t:.2}%/yr")).unwrap_or("none".into()))
                .sub(fee_yr.map(|f| format!("{} a year at today's value", fmt::money(f))).unwrap_or("a single stock, no yearly fee".into())).min_w(170.).render())
            .children(r.map(|r| [
                Tile::new("Volatility", r.vol_1y.map(|v| format!("{v:.0}%/yr")).unwrap_or("—".into()))
                    .sub(r.vol_all.map(|v| format!("{v:.0}% over all {} days", fmt::count(r.bars as f64))).unwrap_or_default()).min_w(170.).render(),
                Tile::new("Worst fall", format!("{:.1}%", r.dd_all)).tone(if r.dd_all < -30. { ui::tok("warning") } else { theme().foreground })
                    .sub(format!("{} → {}{}", mon(&r.dd_all_from), mon(&r.dd_all_to), r.dd_since_buy.map(|x| format!(" · {x:.0}% since you bought")).unwrap_or_default())).min_w(170.).render(),
                Tile::new("vs its high", format!("{:.1}%", r.from_high)).sub(format!("prices from {}", mon(&r.first_bar))).min_w(170.).render(),
            ]).into_iter().flatten()))
}

#[cfg(test)]
mod tests {
    use anser_core::dca::{Buy, Scope};

    #[test]
    fn the_btc_analysis_says_what_it_covers() {
        let buy = |date: &str, kind: &str| Buy { date: date.into(), kind: kind.into(), ..Default::default() };
        let buys = [buy("2024-02-01", "spot-buy"), buy("2025-03-04", "auto-invest")];
        let says = |scope, b: &[Buy]| super::btc_caption(scope, Some(b));
        assert!(says(Scope::All, &buys).starts_with("Every BTC buy since 1 Feb 2024"));
        assert!(says(Scope::Plan, &buys).starts_with("Only BTC bought since the recurring buys began on 4 Mar 2025"));
        assert!(says(Scope::Plan, &buys).ends_with("· USD, on weekly candles"));
        // no recurring buy: the plan is every buy
        assert!(says(Scope::Plan, &buys[..1]).starts_with("Every BTC buy since 1 Feb 2024"));
    }
}
