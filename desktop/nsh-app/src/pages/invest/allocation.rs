//! Investments › Allocation: what the money is in, and one target system
//! for it. First the asset mix (equity, bonds, cash, crypto, commodities)
//! with an optional target mix and the drift from it; then, inside the
//! broker, optional target weights per holding and how the next
//! contribution would split without selling. Both live in invest.toml (the
//! GPUI app had the mix on Investments and the weights in a separate
//! targets.toml under Broker › Deep dive). Then the exposure looked
//! through the funds (currencies, regions, sectors, overlaps) and how the
//! holdings move together. Facts and arithmetic on targets the owner
//! chose, never advice.

use std::collections::BTreeMap;
use std::rc::Rc;

use anser_core::exposure::class::{self, AssetClass, BondKind, Classification, Mix};
use anser_core::exposure::{self, Exposure, Kind, Position, Venue, WEIGHTS_AS_OF, venue_of};
use anser_core::fees::{self, Plan};
use anser_core::portfolio::Account;
use anser_core::{Bundle, rebalance, risk};
use nsh_base::theme;
use nsh_core::prelude::*;
use serde_json::Value;

use super::{Cell, Inv, Model, cell, head, note, short, stepper, table, toned, words};
use crate::fmt;
use crate::store::Store;
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;

pub fn render(s: &Rc<Store>, m: &Model, scope: Option<Account>, inv: Inv) -> Vec<AnyElement> {
    let mut out = vec![mix_section(s.clone(), scope, inv).into_element()];
    if m.has(Account::Ibkr) && matches!(scope, None | Some(Account::Ibkr)) {
        out.push(weights_section(s.clone(), inv).into_element());
    }
    let positions = match scope {
        None => all_positions(&s.bundle),
        Some(Account::Ibkr) => broker_positions(&s.bundle),
        _ => Vec::new(),
    };
    if !positions.is_empty() {
        out.push(look_through(&positions).into_element());
    }
    if matches!(scope, None | Some(Account::Ibkr)) {
        out.extend(together(s, m).map(|v| v.into_element()));
    }
    out
}

fn class_color(c: AssetClass) -> AdaptiveColor {
    match c {
        AssetClass::Equity => ui::tok("chart-1"),
        AssetClass::Bond => ui::tok("chart-2"),
        AssetClass::Cash => ui::tok("chart-4"),
        AssetClass::Crypto => ui::tok("chart-3"),
        AssetClass::Commodity => ui::tok("chart-5"),
        AssetClass::Unclassified => theme().muted_foreground.opacity(0.5),
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

/// "+2.5" points
fn points(v: f64) -> String {
    format!("{}{:.1}", if v >= 0. { "+" } else { "−" }, v.abs())
}

/// A checkbox with its label.
fn check(on: bool, label: String, press: impl Fn() + 'static) -> View {
    view().flex_row().items_center().gap(px(6.0)).px(px(8.0)).py(px(3.0)).rounded(ui::r(7.0)).border_1().border_color(theme().border)
        .cursor(Cursor::Pointer).hover(|s| s.bg(theme().muted)).on_press(move |_: &PressEvent| press())
        .child(view().w(px(12.0)).h(px(12.0)).rounded(ui::r(3.0)).border_1()
            .border_color(if on { theme().primary } else { theme().muted_foreground })
            .when(on, |v| v.bg(theme().primary)))
        .child(text(label).text_size(px(ts::CAPTION)).text_color(if on { theme().foreground } else { theme().muted_foreground }))
}

// --------------------------------------------------------------- asset mix

/// The mix of what's in view: the holdings, the broker's cash when the
/// broker is, the bank balances when asked for (every account only).
fn mix_of(m: &Model, scope: Option<Account>, bank: f64) -> Mix {
    let items: Vec<(Classification, f64)> = m.p.holdings.iter().zip(&m.classes)
        .filter(|(h, _)| scope.is_none() || h.account == scope).map(|(h, c)| (*c, h.value_hkd)).collect();
    let mut mix = Mix::of(&items);
    if m.broker_cash > 0. && matches!(scope, None | Some(Account::Ibkr)) {
        mix.add(&Classification::CASH, m.broker_cash);
    }
    if bank > 0. { mix.plus(AssetClass::Cash, bank) } else { mix }
}

/// The names in a class, biggest first.
fn members(m: &Model, scope: Option<Account>, c: AssetClass, bank: f64) -> Vec<String> {
    let mut v: Vec<(String, f64)> = m.p.holdings.iter().zip(&m.classes)
        .filter(|(h, k)| k.class == c && h.value_hkd > 0. && (scope.is_none() || h.account == scope))
        .map(|(h, _)| (short(h), h.value_hkd)).collect();
    if c == AssetClass::Cash {
        if m.broker_cash > 0. && matches!(scope, None | Some(Account::Ibkr)) {
            v.push(("broker cash".into(), m.broker_cash));
        }
        if bank > 0. {
            v.push(("bank cash".into(), bank));
        }
    }
    v.sort_by(|a, b| b.1.total_cmp(&a.1));
    v.into_iter().map(|x| x.0).collect()
}

fn mix_section(s: Rc<Store>, scope: Option<Account>, inv: Inv) -> View {
    view().child(dynamic(move || {
        let m = &s.invest;
        let target = inv.mix_target.get();
        let bank = if scope.is_none() && inv.bank_cash.get() { m.bank_cash } else { 0. };
        let mix = mix_of(m, scope, bank);
        let drift = class::drift(&mix, &target);
        let shown: Vec<AssetClass> = AssetClass::ALL.into_iter()
            .filter(|c| mix.hkd(*c) > 0.5 || target.get(c.key()).is_some_and(|w| *w > 0.)).collect();
        let bonds = mix.hkd(AssetClass::Bond);
        let sb = mix.stock_bond();

        let mut by_size: Vec<AssetClass> = shown.iter().copied().filter(|c| mix.hkd(*c) > 0.5).collect();
        by_size.sort_by(|a, b| mix.hkd(*b).total_cmp(&mix.hkd(*a)));
        let parts = by_size.iter().map(|c| format!("{} {:.0}%", c.label().to_lowercase(), mix.pct(*c))).collect::<Vec<_>>().join(", ");
        let ratio_line = match sb {
            Some((e, b)) if b > 0. => format!("Stock : bond is {e:.0} : {b:.0}."),
            Some(_) => "Stock : bond is 100 : 0, with no bond or T-bill holdings.".to_string(),
            None => String::new(),
        };
        let drift_line = drift.iter().filter(|d| d.0 != AssetClass::Unclassified).max_by(|a, b| a.3.abs().total_cmp(&b.3.abs()))
            .filter(|d| d.3.abs() >= 0.5)
            .map(|d| format!(" Against your target, the widest gap is {}: {} points ({} {}).", d.0.label().to_lowercase(), points(d.3),
                fmt::money(d.4.abs()), if d.4 >= 0. { "above" } else { "below" }))
            .unwrap_or_default();
        let line = format!("{}{}. {ratio_line}{drift_line}",
            if parts.is_empty() { "Nothing invested yet".to_string() } else { capitalize(&parts) },
            if bank > 0. { ", bank cash included" } else { "" });

        // the ratio, the bar, the legend, bonds by kind
        let bar = view().flex_row().w_full().h(px(14.0)).rounded(ui::r(4.0)).overflow_hidden().bg(theme().muted)
            .children(shown.iter().filter(|c| mix.pct(**c) > 0.).map(|c| view().h_full().w(relative((mix.pct(*c) / 100.) as f32)).bg(class_color(*c))));
        let legend = view().flex_row().flex_wrap().gap(px(sp::M))
            .children(shown.iter().filter(|c| mix.hkd(**c) > 0.5).map(|c| ui::legend(class_color(*c), &format!("{} {:.0}%", c.label(), mix.pct(*c)))));
        let ratio_card = ui::card().flex_1().min_w(px(300.0)).gap(px(8.0))
            .child(view().flex_row().items_end().gap(px(10.0))
                .child(text(sb.map(|(e, b)| format!("{e:.0} : {b:.0}")).unwrap_or("—".into())).text_size(px(ts::FIGURE)).line_height(px(28.0))
                    .font_weight(FontWeight::SEMIBOLD).tabular_nums())
                .child(ui::caption("stock : bond").pb(px(4.0))))
            .child(ui::caption(format!("of {} · equity {} · bonds {}", fmt::compact(mix.total), fmt::compact(mix.hkd(AssetClass::Equity)), fmt::compact(bonds))))
            .child(bar)
            .child(legend)
            .when(bonds > 0.5, |v| v.child(ui::eyebrow("Bonds by kind")).children(BondKind::ALL.iter().filter(|k| mix.by_bond[**k as usize] > 0.5).map(|k| {
                let x = mix.by_bond[*k as usize];
                view().flex_row().gap(px(8.0))
                    .child(text(k.label()).flex_1().text_size(px(ts::BODY)))
                    .child(ui::caption(format!("{:.0}% of bonds", x / bonds * 100.)))
                    .child(text(fmt::compact(x)).w(px(72.0)).text_right().text_size(px(ts::BODY)).tabular_nums())
            })))
            .when(bonds <= 0.5 && sb.is_some(), |v| v.child(note(
                "No bond, gilt or T-bill fund is held, so the ratio reads 100 : 0. Bond funds are recognised by symbol (IB01, BIL and SGOV as T-bills; IGLT as gilts; AGG and AGGU as aggregate) or by a description saying Treasury, T-Bill, Gilt or Bond.")));

        // the table, with the target steppers
        let has_target = !drift.is_empty();
        let weight_sum: f64 = AssetClass::ALL.iter().filter_map(|c| target.get(c.key())).sum();
        let hcell = |label: &str, w: f32| {
            let t = text(label.to_uppercase()).text_size(px(11.0)).font_weight(FontWeight::MEDIUM).text_color(theme().muted_foreground).number_of_lines(1u32);
            if w > 0. { view().w(px(w)).flex_shrink_0().items_end().child(t) } else { view().flex_1().min_w(px(140.0)).child(t) }
        };
        let header = view().flex_row().gap(px(10.0)).pb(px(6.0)).border_b_1().border_color(theme().border)
            .child(hcell("Class", 0.)).child(hcell("Value", 76.)).child(hcell("Share", 52.))
            .when(has_target && !crate::shell::compact(), |v| v.child(hcell("Target", 100.)).child(hcell("Drift", 110.)));
        let step = move |key: &'static str, by: f64| inv.edit(move |c| {
            let v = c.mix.entry(key.to_string()).or_insert(0.);
            *v = (*v + by).clamp(0., 100.);
            c.mix.retain(|_, w| *w > 0.);
        });
        let rows = shown.iter().enumerate().map(|(i, c)| {
            let names = members(m, scope, *c, bank);
            let names_line = if names.len() > 5 { format!("{} +{}", names[..5].join(", "), names.len() - 5) } else { names.join(", ") };
            let d = drift.iter().find(|d| d.0 == *c);
            let key = c.key();
            let weight = target.get(key).copied().unwrap_or(0.);
            let target_cell = if *c == AssetClass::Unclassified {
                view().w(px(100.0)).flex_shrink_0().items_end().child(ui::caption("—"))
            } else {
                view().w(px(100.0)).flex_shrink_0().items_end().child(stepper(move || format!("{weight:.0}"), move || step(key, -5.), move || step(key, 5.)))
            };
            // on the phone the target and drift are a second line
            let compact = crate::shell::compact();
            let drift_cell = view().w(px(110.0)).flex_shrink_0().items_end().child(match d {
                Some(d) if d.3.abs() >= 0.05 => view().items_end()
                    .child(text(format!("{} pts", points(d.3))).text_size(px(ts::BODY)).tabular_nums()
                        .text_color(if d.3.abs() >= 5. { ui::tok("warning") } else { theme().foreground }))
                    .child(ui::caption(format!("{} {}", fmt::compact(d.4.abs()), if d.4 >= 0. { "above" } else { "below" }))),
                Some(_) => view().child(ui::caption("on target")),
                None => view().child(ui::caption("—")),
            });
            let line = view().flex_row().gap(px(10.0)).items_center()
                .child(view().flex_row().flex_1().min_w(px(140.0)).gap(px(8.0)).items_center()
                    .child(ui::dot(class_color(*c), 8.0))
                    .child(view().min_w(px(0.0))
                        .child(text(c.label()).text_size(px(ts::BODY)))
                        .when(!names_line.is_empty(), |v| v.child(ui::caption(names_line).number_of_lines(1u32)))))
                .child(text(fmt::compact(mix.hkd(*c))).w(px(76.0)).flex_shrink_0().text_right().text_size(px(ts::BODY)).tabular_nums())
                .child(text(format!("{:.1}%", mix.pct(*c))).w(px(52.0)).flex_shrink_0().text_right().text_size(px(ts::BODY)).tabular_nums().text_color(theme().muted_foreground));
            let row = view().py(px(7.0)).gap(px(6.0)).when(i > 0, |v| v.border_t_1().border_color(theme().border.opacity(0.6)));
            if !has_target {
                row.child(line)
            } else if compact {
                row.child(line).child(view().flex_row().items_center().gap(px(8.0))
                    .child(ui::caption("target"))
                    .child(target_cell)
                    .child(view().flex_1())
                    .child(drift_cell))
            } else {
                row.child(line.child(target_cell).child(drift_cell))
            }
        }).collect::<Vec<_>>();
        let seed: Vec<(&'static str, f64)> = AssetClass::ALL.into_iter().filter(|c| *c != AssetClass::Unclassified)
            .map(|c| (c.key(), (mix.pct(c) / 5.).round() * 5.)).filter(|x| x.1 > 0.).collect();
        let table_card = ui::card().flex_1().flex_grow(1.4).min_w(crate::shell::fit(420.)).gap(px(8.0))
            .child(ui::section("By class", &if has_target {
                format!("target weights sum to {weight_sum:.0}{}", if (weight_sum - 100.).abs() > 0.5 { ", read as shares of it" } else { "" })
            } else { "no target set".into() }))
            .child(view().child(header).children(rows))
            .child(view().flex_row().gap(px(8.0)).pt(px(4.0))
                .child(if has_target {
                    ui::button("Clear the target", None, Btn::Outline, move || inv.edit(|c| c.mix.clear()))
                } else {
                    let seed = seed.clone();
                    ui::button("Set a target mix", None, Btn::Outline, move || {
                        let seed = seed.clone();
                        inv.edit(move |c| c.mix = seed.iter().map(|(k, v)| (k.to_string(), *v)).collect());
                    })
                }));

        let cash_own = words(&[m.has(Account::Ibkr).then_some("the broker's uninvested cash"), m.has(Account::Crypto).then_some("dollar stablecoins")]
            .into_iter().flatten().collect::<Vec<_>>(), "and");
        let on = inv.bank_cash.get_untracked();
        view().gap(px(sp::GRID))
            .child(view().flex_row().flex_wrap().items_end().justify_between().gap(px(8.0))
                .child(view().flex_1().min_w(px(300.0)).child(head("Asset mix", "equity, bonds, cash, crypto, and your target",
                    &format!("Every holding classified by a small table of known symbols (index ETFs, widely held stocks, T-bill, gilt, aggregate and corporate bond funds, gold), else by its description's words (Treasury, T-Bill, Gilt, Bond, Gold). {}Cash is {}{}. {}Stock : bond compares equity with bonds only. The target is yours, saved in invest.toml under [mix]; drift is the share now minus the target, and the money it is above or below at today's total.",
                        if m.has(Account::FlexInvest) { "The FlexInvest fund is equity (an MSCI World tracker). " } else { "" },
                        if cash_own.is_empty() { "the bank balances when included".to_string() } else { cash_own },
                        if m.has(Account::Ibkr) || m.has(Account::Crypto) { ", plus the bank balances when included" } else { "" },
                        if m.has(Account::Revolut) { "The Revolut pot is not classified: its contents aren't in the data. " } else { "" }),
                    line)))
                .when(scope.is_none() && m.bank_cash > 0., |v| v.child(check(on, format!("include bank cash ({})", fmt::compact(m.bank_cash)),
                    move || inv.edit(move |c| c.include_bank_cash = Some(!on))))))
            .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID)).child(ratio_card).child(table_card))
    }))
}

// ------------------------------------------------------ weights in the broker

/// A contribution stepper's step: about a tenth, rounded.
fn step_of(v: f64) -> f64 {
    match v {
        v if v < 2_000. => 100.,
        v if v < 10_000. => 500.,
        v if v < 50_000. => 1_000.,
        _ => 5_000.,
    }
}

fn weights_section(s: Rc<Store>, inv: Inv) -> View {
    view().child(dynamic(move || {
        let m = &s.invest;
        let weights = inv.weights.get();
        let values: Vec<(String, f64)> = m.p.holdings.iter().filter(|h| h.account == Some(Account::Ibkr)).map(|h| (h.symbol.clone(), h.value_hkd)).collect();
        let mut symbols: Vec<String> = values.iter().map(|v| v.0.clone()).collect();
        symbols.extend(weights.keys().filter(|k| !values.iter().any(|v| &v.0 == *k)).cloned());
        let default = (m.plan[Account::Ibkr.index()].0 / 100.).round() * 100.;
        let contribution = inv.contribution.get().unwrap_or(if default > 0. { default } else { 1_000. });
        let has = !rebalance::normalize(&weights).is_empty();
        let total: f64 = values.iter().map(|v| v.1).sum();

        let bump = move |sym: String, by: f64| inv.edit(move |c| {
            let v = c.weights.entry(sym).or_insert(0.);
            *v = (*v + by).clamp(0., 100.);
            c.weights.retain(|_, w| *w > 0.);
        });
        let contribution_ctl = view().flex_row().items_center().gap(px(6.0))
            .child(ui::caption("next contribution"))
            .child(stepper(move || fmt::money(contribution),
                move || inv.edit(move |c| c.contribution = Some((contribution - step_of(contribution)).max(0.))),
                move || inv.edit(move |c| c.contribution = Some(contribution + step_of(contribution)))));

        if !has {
            let seed: BTreeMap<String, f64> = values.iter()
                .map(|(s, v)| (s.clone(), if total > 0. { (v / total * 100. / 5.).round() * 5. } else { 0. })).filter(|x| x.1 > 0.).collect();
            let rows: Vec<Vec<Cell>> = values.iter().map(|(s, v)| vec![cell(s.clone()), cell(fmt::int(*v)), cell(format!("{:.1}%", if total > 0. { v / total * 100. } else { 0. }))]).collect();
            return view().gap(px(sp::GRID))
                .child(head("Weights inside the broker", "optional: a target per holding",
                    "The second layer of the target: a weight per broker holding. With them set, each holding's drift and how a contribution would split without selling. Saved in invest.toml under [weights].",
                    "No holding weights set. Set them to see each holding's drift and how the next contribution would split without selling."))
                .child(ui::card().gap(px(8.0))
                    .child(ui::section("Weights now", "the broker's holdings, cash aside"))
                    .child(table(&[("Holding", 0.), ("Value", 90.), ("Weight", 64.)], rows))
                    .child(view().flex_row().pt(px(4.0)).child(ui::button("Set holding weights", None, Btn::Outline, move || {
                        let seed = seed.clone();
                        inv.edit(move |c| c.weights = seed);
                    }))));
        }

        let drift = rebalance::drift(&values, &weights);
        let split = rebalance::split(&values, &weights, contribution);
        let after: Vec<(String, f64)> = drift.iter().map(|r| (r.symbol.clone(), r.value + split.iter().find(|s| s.0 == r.symbol).map(|s| s.1).unwrap_or(0.))).collect();
        let drift_after = rebalance::drift(&after, &weights);
        let worst = drift.iter().max_by(|a, b| a.drift_pp.abs().total_cmp(&b.drift_pp.abs()));
        let worst_after = drift_after.iter().map(|r| r.drift_pp.abs()).fold(0., f64::max);
        let parts: Vec<String> = split.iter().filter(|s| s.1 >= 1.).map(|s| format!("{} {}", s.0, fmt::money(s.1))).collect();
        let line = format!("{}{} would split without selling as {}; the largest drift goes from {:.1} to {:.1} points.",
            worst.map(|w| format!("Furthest from target: {} at {} points. ", w.symbol, points(w.drift_pp))).unwrap_or_default(),
            fmt::money(contribution), if parts.is_empty() { "nothing".to_string() } else { parts.join(", ") },
            worst.map(|w| w.drift_pp.abs()).unwrap_or(0.), worst_after);

        let warn = ui::tok("warning");
        let hcell = |label: &str, w: f32| {
            let t = text(label.to_uppercase()).text_size(px(11.0)).font_weight(FontWeight::MEDIUM).text_color(theme().muted_foreground).number_of_lines(1u32);
            if w > 0. { view().w(px(w)).flex_shrink_0().items_end().child(t) } else { view().flex_1().min_w(px(90.0)).child(t) }
        };
        let num = |s: String, w: f32, c: AdaptiveColor| text(s).w(px(w)).flex_shrink_0().text_right().text_size(px(ts::BODY)).tabular_nums().text_color(c);
        let drift_rows = drift.iter().enumerate().map(|(i, r)| {
            let (sym, w) = (r.symbol.clone(), weights.get(&r.symbol).copied().unwrap_or(0.));
            let (a, b) = (sym.clone(), sym.clone());
            let steps = stepper(move || format!("{w:.0}"), move || bump(a.clone(), -5.), move || bump(b.clone(), 5.));
            let target = if r.target > 0. { format!("{:.1}%", r.target) } else { "—".into() };
            // on the phone: the holding, your weight's stepper, then the rest in words
            if crate::shell::compact() {
                return view().py(px(8.0)).gap(px(6.0))
                    .when(i > 0, |v| v.border_t_1().border_color(theme().border.opacity(0.6)))
                    .child(view().flex_row().items_center().gap(px(8.0))
                        .child(text(sym).flex_1().text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM))
                        .child(text(format!("{} · {:.1}%", fmt::int(r.value), r.weight)).text_size(px(ts::BODY)).tabular_nums()))
                    .child(view().flex_row().items_center().justify_between().gap(px(8.0))
                        .child(ui::caption("your weight"))
                        .child(steps))
                    .child(ui::caption_wrap(format!("target {target} · drift {} · to target {}", points(r.drift_pp), fmt::signed_money(r.gap)))
                        .when(r.drift_pp.abs() >= 5., |t| t.text_color(warn)));
            }
            view().flex_row().gap(px(10.0)).py(px(6.0)).items_center()
                .when(i > 0, |v| v.border_t_1().border_color(theme().border.opacity(0.6)))
                .child(text(sym).flex_1().min_w(px(90.0)).text_size(px(ts::BODY)))
                .child(num(fmt::int(r.value), 84., theme().foreground))
                .child(num(format!("{:.1}%", r.weight), 60., theme().muted_foreground))
                .child(view().w(px(100.0)).flex_shrink_0().items_end().child(steps))
                .child(num(target, 60., theme().muted_foreground))
                .child(num(points(r.drift_pp), 64., if r.drift_pp.abs() >= 5. { warn } else { theme().foreground }))
                .child(num(fmt::signed_money(r.gap), 104., if r.gap >= 0. { theme().foreground } else { theme().muted_foreground }))
        }).collect::<Vec<_>>();
        let drift_card = ui::card().gap(px(8.0))
            .child(ui::section_info("Drift", "the broker's holdings against your weights",
                "Weight: share of the broker's holdings (cash aside). Target: your weights scaled to 100%. Drift: weight minus target, in percentage points (amber from 5). To target: what it would take to sit exactly at the target today."))
            .when(!crate::shell::compact(), |v| v.child(view().flex_row().gap(px(10.0)).pb(px(6.0)).border_b_1().border_color(theme().border)
                .child(hcell("Holding", 0.)).child(hcell("Value", 84.)).child(hcell("Weight", 60.)).child(hcell("Your weight", 100.))
                .child(hcell("Target", 60.)).child(hcell("Drift", 64.)).child(hcell("To target", 104.))))
            .children(drift_rows)
            .child(view().flex_row().pt(px(4.0)).child(ui::button("Clear the weights", None, Btn::Outline, move || inv.edit(|c| c.weights.clear()))));

        // each part as an order: its size in the trading currency and its Fixed commission
        let split_rows: Vec<Vec<Cell>> = split.iter().map(|(sym, amount)| {
            let order = m.p.plans.iter().find(|h| &h.symbol == sym).filter(|_| *amount >= 1.).and_then(|h| {
                let x = amount / h.fx_now;
                let sch = fees::schedule(Plan::Fixed, venue_of(&h.symbol, &h.currency), &h.currency)?;
                let (fee, bind) = fees::commission(sch, x / h.dca.price, h.dca.price);
                Some((x, h.currency.clone(), fee, bind))
            });
            let w_after = drift_after.iter().find(|r| &r.symbol == sym).map(|r| r.weight).unwrap_or(0.);
            let in_ccy = |v: f64, c: &str| if fmt::private() { fmt::MASK.to_string() } else { format!("{c} {}", fmt::dec2(v)) };
            vec![
                cell(sym.clone()),
                cell(if *amount >= 1. { fmt::int(*amount) } else { "—".into() }),
                cell(order.as_ref().map(|o| in_ccy(o.0, &o.1)).unwrap_or("—".into())),
                order.as_ref().map(|o| {
                    let share = o.2 / o.0 * 100.;
                    let s = format!("{} ({share:.2}%)", in_ccy(o.2, &o.1));
                    if o.3.is_floor() && share > 0.25 { toned(s, warn) } else { cell(s) }
                }).unwrap_or(cell("—")),
                cell(format!("{w_after:.1}%")),
            ]
        }).collect();
        let split_card = ui::card().gap(px(8.0))
            .child(view().flex_row().flex_wrap().items_center().justify_between().gap(px(8.0))
                .child(ui::section_info("The next contribution", "split without selling",
                    "The split that leaves the holdings as close to the targets as the money allows, without selling: holdings under target get what they lack, the most underweight first. Order: the part in the trading currency at the last close. Fixed fee: what that order would pay on IBKR's Fixed plan (amber when the minimum makes it more than 0.25%)."))
                .child(contribution_ctl))
            .child(table(&[("Holding", 0.), ("Buy", 80.), ("Order", 110.), ("Fixed fee", 130.), ("Weight after", 90.)], split_rows));
        view().gap(px(sp::GRID))
            .child(head("Weights inside the broker", "your target per holding, and the next contribution",
                "The second layer of the target: a weight per broker holding, saved in invest.toml under [weights] (any numbers, scaled to 100%). Arithmetic on your own weights, not a recommendation.",
                line))
            .child(drift_card)
            .child(split_card)
            .when(m.broker_cash > 1., |v| v.child(note(format!("The account also holds {} of uninvested cash.", fmt::money(m.broker_cash)))))
    }))
}

// -------------------------------------------------------------- look-through

/// The broker: every position at the broker's mark, and its cash.
fn broker_positions(b: &Bundle) -> Vec<Position> {
    let mut v: Vec<Position> = b.arr(&["ibkr", "snapshot", "positions"]).iter().filter_map(|p| {
        let desc = p.get("description").and_then(Value::as_str).unwrap_or("");
        Some(Position::broker(p.get("symbol")?.as_str()?, desc, p.get("currency")?.as_str()?, p.get("value_base")?.as_f64()?))
    }).collect();
    let cash = b.f64(&["ibkr", "snapshot", "cash_base"]).unwrap_or(0.);
    if cash.abs() > 0.5 {
        v.push(Position { symbol: "CASH".into(), label: "Broker cash".into(), description: String::new(), currency: fmt::base_ccy(), value_hkd: cash, kind: Kind::Cash, venue: Venue::Account });
    }
    v
}

/// Every investment: the broker, the fund valued through an index proxy
/// (looked through as that index), the coins, the rest at the bundle's
/// values.
fn all_positions(b: &Bundle) -> Vec<Position> {
    let mut v = broker_positions(b);
    let class = |k: &str| b.arr(&["investments", "classes"]).iter()
        .find(|c| c.get("key").and_then(Value::as_str) == Some(k)).and_then(|c| c.get("value")?.as_f64());
    let fund = anser_core::base::get().fund_name();
    if let Some(f) = class(&fund).filter(|x| *x > 0. && !fund.is_empty()) {
        v.push(Position { symbol: anser_core::invest::fund_proxy(b), label: fund.clone(), description: String::new(), currency: fmt::base_ccy(),
            value_hkd: f, kind: Kind::Fund, venue: Venue::FundHouse });
    }
    if let Some(total) = class("Crypto").filter(|x| *x > 0.) {
        let assets: Vec<(String, f64)> = b.at(&["crypto", "assets"]).as_object().map(|m| m.iter()
            .filter_map(|(k, a)| Some((k.clone(), a.get("value")?.as_f64()?))).filter(|x| x.1 > 0.).collect()).unwrap_or_default();
        let sum: f64 = assets.iter().map(|a| a.1).sum();
        if sum > 0. {
            for (coin, usd) in assets {
                v.push(Position { symbol: coin.clone(), label: coin, description: String::new(), currency: "USD".into(), value_hkd: total * usd / sum, kind: Kind::Crypto, venue: Venue::CryptoVenue });
            }
        } else {
            v.push(Position { symbol: "CRYPTO".into(), label: "Crypto".into(), description: String::new(), currency: "USD".into(), value_hkd: total, kind: Kind::Crypto, venue: Venue::CryptoVenue });
        }
    }
    // the broker's class: by how it is valued, the GPUI app's name, or IBKR
    let broker_key = b.arr(&["investments", "classes"]).iter()
        .find(|c| c.get("valued_by").and_then(Value::as_str) == Some("ibkr")).and_then(|c| c.get("key")?.as_str()).unwrap_or("IBKR").to_string();
    for c in b.arr(&["investments", "classes"]) {
        let key = c.get("key").and_then(Value::as_str).unwrap_or("");
        if [fund.as_str(), "Crypto", "IBKR", broker_key.as_str()].contains(&key) {
            continue;
        }
        if let Some(x) = c.get("value").and_then(Value::as_f64).filter(|x| *x > 0.) {
            v.push(Position { symbol: key.into(), label: key.into(), description: String::new(), currency: "unknown".into(), value_hkd: x, kind: Kind::Other, venue: Venue::Unknown });
        }
    }
    v
}

/// Shares as bars: label, bar, share and amount.
fn shares(title: &str, caption: &str, split: &[(String, f64, f64)], color: AdaptiveColor) -> View {
    let max = split.iter().map(|s| s.2).fold(1e-9, f64::max);
    ui::card().flex_1().min_w(px(280.0)).gap(px(6.0))
        .child(ui::section(title, caption))
        .children(split.iter().map(|(l, v, p)| view().gap(px(3.0))
            .child(view().flex_row().gap(px(8.0))
                .child(text(l.clone()).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
                .child(ui::caption(format!("{p:.1}% · {}", fmt::compact(*v))).tabular_nums()))
            .child(view().h(px(6.0)).w_full().rounded_full().bg(theme().muted)
                .child(view().h_full().rounded_full().bg(color).w(relative((p / max).clamp(0.01, 1.) as f32))))))
}

fn look_through(positions: &[Position]) -> View {
    let e: Exposure = exposure::exposure(positions);
    let share = |label: &str, s: &[(String, f64, f64)]| s.iter().find(|x| x.0 == label).map(|x| x.2).unwrap_or(0.);
    let (us, tech, cash) = (share("United States", &e.by_region), share("Information technology", &e.by_sector), share("Cash", &e.by_kind));
    let invested: f64 = positions.iter().filter(|p| p.kind != Kind::Cash).map(|p| p.value_hkd).sum();
    let overlap: f64 = e.overlaps.iter().map(|o| o.2).sum();
    let seen = e.looked_through_hkd > 0.5;
    let mut line = if seen {
        format!("Looking through the funds, about {us:.0}% of what's invested sits in US companies and {tech:.0}% in information technology.")
    } else {
        format!("{} of it trades in {}.", e.by_currency.first().map(|c| format!("{:.0}%", c.2)).unwrap_or_default(),
            e.by_currency.first().map(|c| c.0.as_str()).unwrap_or("one currency"))
    };
    if !e.overlaps.is_empty() {
        line.push_str(&format!(" {} track (nearly) the same index: together {}, {:.0}% of the invested money.",
            e.overlaps.iter().map(|o| format!("{} and {}", o.0, o.1)).collect::<Vec<_>>().join(", and "), fmt::money(overlap),
            if invested > 0. { overlap / invested * 100. } else { 0. }));
    }
    if cash >= 10. {
        line.push_str(&format!(" {cash:.0}% is uninvested cash."));
    }
    let callout = (!e.overlaps.is_empty()).then(|| {
        let held = |s: &str| positions.iter().filter(|p| p.symbol == s).map(|p| p.value_hkd).sum::<f64>();
        ui::card().border_color(ui::tok("warning").opacity(0.6)).gap(px(8.0))
            .child(view().flex_row().items_center().gap(px(8.0)).child(ui::chip("Overlap", ui::tok("warning"))).child(ui::title("Funds that hold the same thing")))
            .children(e.overlaps.iter().map(|(a, b, v, why)| view().gap(px(2.0)).py(px(4.0))
                .child(view().flex_row().flex_wrap().gap(px(8.0))
                    .child(text(format!("{a} ≈ {b}")).text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD))
                    .child(ui::caption(format!("{a} {} + {b} {} = {}", fmt::compact(held(a)), fmt::compact(held(b)), fmt::money(*v))).tabular_nums()))
                .child(note(*why))))
            .child(note("Holding both lines of one index adds no spread of risk; the trade-offs between them are the fund's domicile (withholding tax on dividends), its fee, and the commission at its venue."))
    });
    let twice = e.held_twice.iter().map(|h| {
        let total = h.direct_hkd + h.in_funds_hkd;
        ui::card().gap(px(4.0))
            .child(ui::section(&format!("{}, held twice", h.name), "single-name look-through, approximate"))
            .child(text(format!("{} directly plus about {} inside the funds = {}, {:.1}% of what's invested.",
                fmt::money(h.direct_hkd), fmt::money(h.in_funds_hkd), fmt::money(total), if invested > 0. { total / invested * 100. } else { 0. })).text_size(px(ts::BODY)))
    }).collect::<Vec<_>>();
    let (c1, c2, c3, c4) = (ui::tok("chart-1"), ui::tok("chart-2"), ui::tok("chart-3"), ui::tok("chart-4"));
    view().gap(px(sp::GRID))
        .child(head("Exposure", "what the money is in, looking through the funds",
            &format!("Trading currency is what a holding is quoted in, not what it owns. Regions and sectors look through each fund with a small table of approximate index weights ({WEIGHTS_AS_OF}), so read them as \"roughly\"; the issuer's factsheet has the exact ones. Crypto and cash have no region or sector{}.",
                if e.unknown_hkd > 0.5 { format!("; {} has no table row and is left out of the look-through", fmt::money(e.unknown_hkd)) } else { String::new() }),
            line))
        .children(callout)
        .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
            .child(shares("By trading currency", "", &e.by_currency, c1))
            .child(shares("By where it trades", "", &e.by_venue, c2))
            .child(shares("By asset type", "", &e.by_kind, c3)))
        .when(seen, |v| v.child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
            .child(shares("Regions", &format!("looking through, of {}", fmt::compact(e.looked_through_hkd)), &e.by_region, c2))
            .child(shares("Sectors", "looking through", &e.by_sector, c4))))
        .when(!seen, |v| v.child(note("None of these holdings is in the look-through table yet, so regions and sectors aren't shown.")))
        .children(twice)
}

// ----------------------------------------------------------- moving together

/// Days of daily returns behind each correlation.
const LOOKBACK: usize = 252;

/// The broker holdings' swings and how they move together (with the
/// FlexInvest fund's proxy), from daily closes.
fn together(s: &Store, m: &Model) -> Option<View> {
    let held: Vec<_> = m.p.plans.iter().filter(|h| s.ledger.bars.contains_key(&h.symbol)).collect();
    let risks: Vec<risk::Risk> = held.iter().filter_map(|h| risk::risk(&h.symbol, s.ledger.bars.get(&h.symbol)?, h.dca.buys.first().map(|b| b.date.as_str()))).collect();
    if risks.is_empty() {
        return None;
    }
    let mut series: Vec<(String, &[anser_core::Bar])> = held.iter().filter_map(|h| Some((h.symbol.clone(), s.ledger.bars.get(&h.symbol)?.as_slice()))).collect();
    if m.extra.proxy_bars.len() > 30 {
        series.push(("FlexInvest".into(), m.extra.proxy_bars.as_slice()));
    }
    let mx = risk::matrix(&series, LOOKBACK);
    let by_vol = |r: &&risk::Risk| r.vol_1y.unwrap_or(0.);
    let (wild, calm) = (risks.iter().max_by(|a, b| by_vol(a).total_cmp(&by_vol(b))), risks.iter().min_by(|a, b| by_vol(a).total_cmp(&by_vol(b))));
    let mut pairs: Vec<(usize, usize, f64)> = Vec::new();
    for i in 0..mx.symbols.len() {
        for j in i + 1..mx.symbols.len() {
            if let Some(c) = mx.m[i][j] {
                pairs.push((i, j, c));
            }
        }
    }
    pairs.sort_by(|a, b| b.2.total_cmp(&a.2));
    let mut line = String::new();
    if let (Some(w), Some(c)) = (wild, calm) {
        if w.symbol != c.symbol {
            line.push_str(&format!("{} is the bumpiest: {:.0}% a year of volatility, {}. {} is the calmest at {:.0}%.", w.symbol, by_vol(&w),
                if w.from_high > -0.5 { "now at its high".to_string() } else { format!("now {:.0}% under its high", -w.from_high) }, c.symbol, by_vol(&c)));
        }
    }
    if let (Some(hi), Some(lo)) = (pairs.first(), pairs.last()) {
        line.push_str(&format!(" {} and {} move most alike ({:+.2}); {} and {} least ({:+.2}).", mx.symbols[hi.0], mx.symbols[hi.1], hi.2, mx.symbols[lo.0], mx.symbols[lo.1], lo.2));
    }
    let warn = ui::tok("warning");
    let rows: Vec<Vec<Cell>> = risks.iter().map(|r| vec![
        cell(r.symbol.clone()),
        cell(r.vol_1y.map(|v| format!("{v:.0}%")).unwrap_or("—".into())),
        r.dd_since_buy.map(|x| if x < -15. { toned(format!("{x:.1}%"), warn) } else { cell(format!("{x:.1}%")) }).unwrap_or(cell("—")),
        if r.dd_all < -30. { toned(format!("{:.1}%", r.dd_all), warn) } else { cell(format!("{:.1}%", r.dd_all)) },
        cell(format!("{:.1}%", r.from_high)),
    ]).collect();
    let risk_card = ui::card().flex_1().min_w(crate::shell::fit(360.)).gap(px(8.0))
        .child(ui::section_info("Swings", "from daily closes in the trading currency",
            "Vol: the yearly standard deviation of daily returns over the last year. Since buy: the deepest fall from a peak since your first buy. Worst: the deepest peak-to-trough fall in the cached history (up to five years). vs high: the last close against the highest close cached. Currency moves are not in these."))
        .child(table(&[("Holding", 0.), ("Vol 1y", 56.), ("Since buy", 72.), ("Worst", 64.), ("vs high", 60.)], rows));
    // the heatmap: one cell per pair, the ink's strength the correlation
    let k = mx.symbols.len();
    let cell_w = 56.0;
    let grid = view().gap(px(2.0))
        .child(view().flex_row().gap(px(2.0)).child(view().w(px(80.0)))
            .children(mx.symbols.iter().map(|s| text(s.clone()).w(px(cell_w)).text_center().text_size(px(11.0)).text_color(theme().muted_foreground).number_of_lines(1u32))))
        .children((0..k).map(|i| view().flex_row().items_center().gap(px(2.0))
            .child(text(mx.symbols[i].clone()).w(px(80.0)).text_size(px(11.0)).text_color(theme().muted_foreground).number_of_lines(1u32))
            .children((0..k).map(|j| {
                let c = if i == j { Some(1.) } else { mx.m[i][j] };
                let bg = match c {
                    Some(c) if c >= 0. => theme().primary.opacity((c.abs() * 0.85) as f32),
                    Some(c) => ui::money_out().opacity((c.abs() * 0.85) as f32),
                    None => theme().muted,
                };
                view().w(px(cell_w)).h(px(30.0)).rounded(ui::r(4.0)).bg(bg).items_center().justify_center()
                    .child(text(c.map(|c| format!("{c:+.2}")).unwrap_or("—".into())).text_size(px(11.0)).tabular_nums()
                        .text_color(if c.is_some_and(|c| c.abs() > 0.55) { theme().primary_foreground } else { theme().foreground }))
            }))));
    let heat_card = ui::card().flex_1().min_w(px(80.0 + (cell_w + 2.) * k as f32 + 40.)).gap(px(8.0))
        .child(ui::section_info("Moving together", &format!("correlation of daily returns, last {LOOKBACK} shared days"),
            &format!("+1: they move as one; 0: unrelated; −1: opposite. Each pair uses the days both traded. London closes hours before New York, so a move that hits both can land a day apart and London–US pairs read lower than they are.{}",
                if mx.symbols.iter().any(|s| s == "FlexInvest") { " FlexInvest is the fund's MSCI World proxy (URTH)." } else { "" }))
        )
        .child(grid);
    Some(view().gap(px(sp::GRID))
        .child(head("Swings and correlation", "how bumpy each holding is, and what moves together", "From each broker holding's daily closes. Past swings describe the ride so far; they don't forecast the next one.", line.trim().to_string()))
        .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID)).child(risk_card).child(heat_card)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phrases_and_steps() {
        assert_eq!(points(2.46), "+2.5");
        assert_eq!(points(-0.04), "−0.0");
        assert_eq!(capitalize("equity 70%"), "Equity 70%");
        assert_eq!((step_of(500.), step_of(5_000.), step_of(20_000.), step_of(80_000.)), (100., 500., 1_000., 5_000.));
    }
}
