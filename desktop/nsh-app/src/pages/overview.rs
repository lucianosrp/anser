//! Overview, as desktop/app/src/pages/overview.rs: the headline (net worth,
//! its trajectory and where it sits), the few numbers that drive decisions
//! (runway, savings rate, cash drag, budgets, the next 30 days), the year in
//! review, the projection and the latest movements.

use crate::zoom::px;
use finance_core::{Bundle, Entry, Kind, budget};
use nsh_base::{
    plot::{AxisLabelPlacement, AxisPlacement, Curve, Scale, TickFormat, area, grid, line, plot, plot_axis},
    theme,
};
use nsh_core::{
    element::{RowAccessor, Rows},
    prelude::*,
};
use serde_json::Value;

use super::Page;
use super::projection::{self, Growth, nice_ticks};
use crate::store::Store;
use crate::ui::{self, Tile, sp, ts};
use crate::{fmt, logo};

/// Percent change from `a` to `b` (None when `a` is ~0).
fn change(a: f64, b: f64) -> Option<f64> {
    (a.abs() > 1e-9).then(|| (b - a) / a.abs() * 100.)
}

/// The spending trend's completed months (`Bundle::completed_trend`, with
/// the app's pinnable today).
pub fn completed_trend(b: &Bundle) -> Vec<&Value> {
    let current = crate::store::today().format("%Y-%m").to_string();
    b.arr(&["spending", "trend"]).iter()
        .filter(|t| t.get("month").and_then(|m| m.as_str()) != Some(current.as_str()))
        .collect()
}

const OWED_EXPLAIN: &str = "Money that left your accounts but is still yours: deposits held by a landlord (until refunded) and the partner's unpaid part of shared bills. It counts in net worth, not in cash. Office costs the employer repays inside salary are not included, because the data can't tell which are still outstanding.";

/// The page, top to bottom. `go` opens another page; `growth` is the
/// projection's choice (kept by the app, so it survives a page switch).
pub fn render(s: &Store, budgets: &std::collections::BTreeMap<String, f64>, cal: &crate::store::Calendar, go: impl Fn(Page) + Clone + 'static, growth: Signal<Growth>) -> Vec<AnyElement> {
    let b = &s.bundle;
    let nw = |k: &str| b.f64(&["net_worth", k]).unwrap_or(0.);
    let total = nw("total_hkd");
    let (cash, inv, crypto) = (nw("banks_hkd"), nw("investments_hkd"), nw("crypto_hkd"));
    let owed = nw("receivables_hkd");
    // a mortgage setup: the loan is a negative line and the home's value a
    // positive one, both inside the total; shares are of what you own
    let (liab, property) = (nw("liabilities_hkd"), nw("property_hkd"));
    let has_home = b.f64(&["net_worth", "liabilities_hkd"]).is_some();
    let gross = total - liab.min(0.);
    let pct_of = |v: f64| if gross > 0. { v / gross * 100. } else { 0. };

    // month-end series (the last row is the current month so far)
    let rows = b.arr(&["overview", "sheet", "rows"]);
    let col = |key: &str| -> Vec<f64> { rows.iter().map(|r| r.get(key).and_then(|v| v.as_f64()).unwrap_or(0.)).collect() };
    let s_total = col("total_hkd");
    let s_inv = col("investments_hkd");
    let s_crypto = col("crypto_hkd");
    let s_owed = col("receivables_hkd");
    let s_cash: Vec<f64> = s_total.iter().zip(&s_inv).zip(&s_crypto).zip(&s_owed).map(|(((t, i), c), o)| t - i - c - o).collect();
    let tail = |s: &[f64], n: usize| s[s.len().saturating_sub(n)..].to_vec();
    let back = |s: &[f64], n: usize| (s.len() > n).then(|| s[s.len() - 1 - n]);
    let d1 = |s: &[f64]| back(s, 1).zip(s.last()).and_then(|(a, b)| change(a, *b));

    // trailing 6 completed months
    let trend = completed_trend(b);
    let last6: Vec<_> = trend.iter().rev().take(6).collect();
    let k = last6.len().max(1) as f64;
    let avg = |key: &str| last6.iter().map(|t| t.get(key).and_then(|v| v.as_f64()).unwrap_or(0.)).sum::<f64>() / k;
    let (spend, income) = (avg("spend"), avg("income"));
    let rate = if income > 0. { (income - spend) / income * 100. } else { 0. };
    let runway = if spend > 0. { cash / spend } else { 0. };
    let drag = b.f64(&["costs", "cash_drag", "mo_hkd"]);
    let g = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.);
    let last12: Vec<_> = trend.iter().rev().take(12).rev().collect();
    let s_rate: Vec<f64> = last12.iter().map(|m| { let i = g(m, "income"); if i > 0. { (i - g(m, "spend")) / i * 100. } else { 0. } }).collect();

    // only what the server has sources for
    let caps = finance_core::capabilities::Capabilities::of(b);
    let (has_cash, has_inv, has_crypto, has_owed) =
        (caps.has("banks"), caps.has("broker") || caps.has("fund_proxy"), caps.has("crypto"), caps.has("receivables"));
    let buckets: Vec<(&str, f64, &'static str)> = [("Cash", cash, "chart-3", has_cash), ("Investments", inv, "chart-2", has_inv),
        ("Crypto", crypto, "chart-4", has_crypto), ("Owed", owed, "chart-5", has_owed), ("Home", property, "chart-1", property > 0.)]
        .into_iter().filter(|b| b.3).map(|(l, v, c, _)| (l, v, c)).collect();

    let mut out: Vec<AnyElement> = vec![hero(b, total, liab, property, has_home, &buckets, &pct_of, d1(&s_total),
        back(&s_total, 12).and_then(|a| change(a, total - liab - property))).into_element()];

    // ---------- where it sits ----------
    let owed_tile = owed_tile(b, tail(&s_owed, 13)).filter(|_| has_owed);
    let tile_w = if owed_tile.is_some() { 240. } else { 170. };
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .when(has_cash, |d| d.child(Tile::explained("Cash", "All bank and pocket balances, each converted at the current rate. Credit-card balances owed are not deducted.", fmt::money(cash))
            .sub("banks, all currencies").delta_opt(d1(&s_cash), "1m").spark(tail(&s_cash, 13), "chart-3").min_w(tile_w).render()))
        .when(has_inv, |d| d.child(Tile::explained("Investments", "Funds and the broker at their latest marks (the broker's valuation, or the fund's NAV). The gain is value minus money put in.", fmt::money(inv))
            .sub(format!("gain {}", fmt::signed_money(nw("investments_gain_hkd")))).delta_opt(d1(&s_inv), "1m").spark(tail(&s_inv, 13), "chart-2").min_w(tile_w).render()))
        .when(has_crypto, |d| d.child(Tile::explained("Crypto", "Every exchange and wallet account, at live prices (or the last snapshot when offline).", fmt::money(crypto))
            .sub("exchanges + cold storage").delta_opt(d1(&s_crypto), "1m").spark(tail(&s_crypto, 13), "chart-4").min_w(tile_w).render()))
        .when_some(owed_tile, |d, t| d.child(t.min_w(tile_w).render()))
        .when(has_home, |d| d.child(Tile::explained("Home", "Your home's value as you entered it (Settings › Home) less what is left of the mortgage, from the loan's schedule as of today. Both are in net worth: the home as property, the mortgage as a liability. With no home value set it shows only what you owe.",
                fmt::signed_money(property + liab))
            .sub(if property > 0. { format!("home {} − mortgage {}", fmt::compact(property), fmt::compact(-liab)) } else { format!("mortgage owed {}", fmt::compact(-liab)) })
            .min_w(tile_w).render()))
        .into_element());

    // ---------- what drives decisions ----------
    out.push(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::explained("Runway", "How many months your bank cash alone would last at your average spending of the last 6 completed months, if all income stopped. Investments and crypto are not counted.", format!("{runway:.0} months"))
            .sub(format!("cash ÷ {}/mo spend ({} mo avg)", fmt::compact(spend), last6.len())).render())
        .child(Tile::explained("Savings rate", "(Income − spending) ÷ income over the last 6 completed months. Moves between your own accounts, investing and card-bill payments are neither income nor spending.", format!("{rate:.0}%"))
            .sub(format!("{} in · {} out a month", fmt::compact(income), fmt::compact(spend))).tone(ui::signed_color(rate))
            .spark(s_rate, "muted-foreground").render())
        .child(Tile::explained("Cash drag", "What your bank cash would earn each month at today's 3-month US T-bill yield (for example in IB01). It is an opportunity cost, not a fee you pay.", drag.map(|d| format!("{}/mo", fmt::money(d))).unwrap_or("—".into()))
            .sub(format!("idle cash at {}% T-bill", b.f64(&["costs", "cash_drag", "pct"]).unwrap_or(0.))).tone(ui::money_out()).render())
        .child(budgets_tile(s, budgets, go.clone()))
        .when(caps.has("cashflow"), |d| d.child(next30_tile(&crate::store::next30(s, cal))))
        .into_element());

    // ---------- the year in review ----------
    if let Some(year) = finance_core::review::default_year(b, crate::store::today()) {
        let go = go.clone();
        out.push(ui::card_interactive(move || go(Page::Review))
            .child(view().flex_row().items_center().gap(px(12.0))
                .child(view().w(px(34.0)).h(px(34.0)).rounded(crate::ui::r(10.0)).bg(theme().primary.opacity(0.14)).items_center().justify_center()
                    .child(crate::icon::icon("calendar-range", 17.0).text_color(theme().primary)))
                .child(view().flex_1().min_w(px(0.0))
                    .child(ui::title(format!("Your {year} in review")))
                    .child(ui::caption("income, spending, net worth, trips, favourite places and a few fun facts")))
                .child(ui::kbd("ctrl-y")))
            .into_element());
    }

    // ---------- the projection ----------
    let bundle = b.clone();
    out.push(view().pt(px(sp::XS)).child(dynamic(move || vec![projection::render(&bundle, growth).into_element()])).into_element());

    // ---------- latest activity ----------
    out.push(latest(s, go).into_element());
    out
}

#[allow(clippy::too_many_arguments)]
fn hero(b: &Bundle, total: f64, liab: f64, property: f64, has_home: bool, buckets: &[(&str, f64, &'static str)],
        pct_of: &dyn Fn(f64) -> f64, d_month: Option<f64>, d_year: Option<f64>) -> View {
    let alloc = view().flex_row().w_full().h(px(6.0)).gap(px(2.0)).rounded(ui::r(3.0)).overflow_hidden()
        .children(buckets.iter().filter(|(_, v, _)| *v > 0.).map(|(_, v, c)| view().h_full().flex_grow(pct_of(*v).max(0.5) as f32).bg(ui::tok(c))));
    let legend = view().flex_row().flex_wrap().gap(px(sp::L))
        .children(buckets.iter().filter(|(l, v, _)| *l != "Owed" || *v > 0.).map(|(l, v, c)| {
            view().gap(px(2.0))
                .child(view().flex_row().items_center().gap(px(6.0)).child(ui::dot(ui::tok(c), 7.0)).child(ui::caption(SharedString::from(l.to_string()))))
                .child(text(format!("{:.0}%", pct_of(*v))).text_size(px(ts::TITLE)).font_weight(FontWeight::MEDIUM).tabular_nums().ml(px(13.0)))
        }));
    let as_of = b.str(&["net_worth", "as_of"]).and_then(|s| s.get(..10))
        .and_then(|d| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").ok())
        .map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_default();
    let headline = view()
        .flex_1()
        .min_w(px(280.0))
        .gap(px(10.0))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::eyebrow("Net worth"))
            .when(!as_of.is_empty(), |d| d.child(ui::caption(format!("as of {as_of}")))))
        .child(view().flex_row().items_baseline().gap(px(6.0))
            .child(text(fmt::sym()).text_size(px(16.0)).text_color(theme().muted_foreground))
            .child(text(fmt::int(total)).text_size(px(ts::HERO)).line_height(px(40.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums().text_color(ui::hero_color())))
        .child(view().flex_row().flex_wrap().gap(px(8.0))
            .when_some(d_month, |d, p| d.child(ui::delta_over(p, "this month")))
            .when_some(d_year, |d, p| d.child(ui::delta_over(p, "in 12 months")))
            // the second figure, in EUR (none when EUR is the base)
            .when(fmt::base_ccy() != "EUR", |d| d.child(ui::caption(format!("≈ € {}", fmt::int(b.f64(&["net_worth", "total_eur"]).unwrap_or(0.)))))))
        .when(has_home, |d| d.child(ui::caption_wrap(if property > 0. {
            format!("includes your home {} less the mortgage {}", fmt::money(property), fmt::money(-liab))
        } else {
            format!("includes the mortgage you owe, {}", fmt::money(-liab))
        })))
        .child(view().flex_1().min_h(px(4.0)))
        .child(view().gap(px(10.0)).child(alloc).child(legend));

    // the 3-year month-end chart
    let rows = b.arr(&["overview", "sheet", "rows"]);
    let last36: Vec<&Value> = rows.iter().rev().take(36).rev().collect();
    let months: Vec<String> = last36.iter().map(|r| fmt::month_label(r.get("month").and_then(|m| m.as_str()).unwrap_or(""))).collect();
    let series: Vec<f64> = last36.iter().map(|r| r.get("total_hkd").and_then(|v| v.as_f64()).unwrap_or(0.)).collect();
    let (lo, hi) = series.iter().fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    let ticks = nice_ticks(lo.min(0.), hi);
    let hovered = signal(None::<u32>);
    let readout = {
        let (months, series) = (months.clone(), series.clone());
        move || match hovered.get() {
            Some(i) => format!("{} · {}", months.get(i as usize).cloned().unwrap_or_default(), fmt::money(series.get(i as usize).copied().unwrap_or(0.))),
            None => "Month-end, last 3 years".to_owned(),
        }
    };
    let x_ticks: Vec<String> = if months.len() < 2 { months.clone() } else {
        let n = months.len() - 1;
        [0, n / 3, 2 * n / 3, n].iter().map(|&i| months[i].clone()).collect()
    };
    let chart = view()
        .flex_1()
        .flex_grow(1.6)
        .min_w(px(300.0))
        .gap(px(4.0))
        .child(ui::caption(readout).tabular_nums())
        .child(
            plot()
                .data(Rows::from_columns(series.len(), [("v".into(), series)]))
                .y(RowAccessor::key("v"))
                .y_scale(Scale::Linear { domain: Some([ticks[0], *ticks.last().unwrap_or(&1.)]), reverse: false })
                .accessibility_label("Net worth, month-end, last 3 years")
                .w_full()
                .h(px(168.0))
                .stroke_width(px(2.0))
                .cross_line_class("w-px bg-primary/40")
                .dot_class("size-2 rounded-full bg-primary border-2 border-card")
                .on_hover_change(move |i: &Option<u32>| hovered.set(*i))
                .child(grid().y(ticks.clone()).stroke_color(theme().border).stroke_width(px(1.0)))
                .child(plot_axis().placement(AxisPlacement::Left).label_placement(AxisLabelPlacement::Inside)
                    .tick_values(ticks).format(TickFormat::from_fn(|v, _| fmt::compact(v).into())).label_class(format!("text-{} text-muted-foreground", crate::zoom::class_px(11.))))
                .child(area().curve(Curve::Natural).background_class("bg-linear-to-b from-primary/30 to-primary/0"))
                .child(line().curve(Curve::Natural).stroke_color(theme().primary)),
        )
        .child(view().flex_row().justify_between().children(x_ticks.into_iter().map(|t| ui::caption(t))));

    ui::card().p(px(20.0)).child(view().flex_row().flex_wrap().items_stretch().gap(px(sp::XL)).child(headline).child(chart))
}

/// Money owed to you (the bundle's `receivables`): the total and what it is made of.
fn owed_tile(b: &Bundle, spark: Vec<f64>) -> Option<Tile> {
    let r = b.at(&["receivables"]);
    if !r.is_object() || r.get("error").is_some() {
        return None;
    }
    let f = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.);
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned);
    let deposits = r.get("deposits").and_then(Value::as_array).cloned().unwrap_or_default();
    let partner = r.get("partner").cloned().unwrap_or(Value::Null);
    let mut parts = Vec::new();
    if !deposits.is_empty() {
        parts.push(format!("{} deposit{}", deposits.len(), if deposits.len() == 1 { "" } else { "s" }));
    }
    let p = f(&partner, "amount_hkd");
    if p.abs() >= 0.5 {
        parts.push(format!("partner {}", fmt::compact(p)));
    }
    let since = deposits.iter().filter_map(|d| s(d, "since")).chain(s(&partner, "since")).min();
    let day = |d: &str| chrono::NaiveDate::parse_from_str(d.get(..10).unwrap_or(d), "%Y-%m-%d").map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_else(|_| d.to_owned());
    let sub = match (parts.is_empty(), since) {
        (true, _) => "nothing outstanding".to_string(),
        (false, Some(d)) => format!("{} · since {}", parts.join(" + "), day(&d)),
        (false, None) => parts.join(" + "),
    };
    Some(Tile::explained("Owed to you", OWED_EXPLAIN, fmt::money(f(r, "total_hkd"))).sub(sub).spark(spark, "chart-5"))
}

/// This month against the budgets; "Not set" leads to the Budgets page.
fn budgets_tile(s: &Store, budgets: &std::collections::BTreeMap<String, f64>, go: impl Fn(Page) + 'static) -> View {
    let open = move || go(Page::Budgets);
    if budgets.is_empty() {
        return ui::card_interactive(open).flex_1().min_w(px(170.0)).gap(px(6.0))
            .child(ui::eyebrow("Budgets"))
            .child(text("Not set").text_size(px(ts::FIGURE)).line_height(px(28.0)).font_weight(FontWeight::SEMIBOLD).text_color(theme().muted_foreground))
            .child(ui::caption("suggest them from your history →"));
    }
    let st = budget::month_status(&s.ledger, budgets, crate::store::today());
    let (bt, spent) = (st.budget_total(), st.spent_total());
    let (over, near) = (st.count(budget::Status::Over), st.count(budget::Status::Near));
    let tone = if over > 0 { ui::money_out() } else if near > 0 { ui::tok("warning") } else { ui::money_in() };
    let headline = match (over, near) {
        (0, 0) => "All on track".to_string(),
        (o, 0) => format!("{o} over"),
        (0, n) => format!("{n} ahead of pace"),
        (o, n) => format!("{o} over · {n} ahead"),
    };
    let elapsed = st.elapsed();
    Tile::explained("Budgets", "This month's spending in budgeted categories against their budgets. Over = spent more than the budget already; ahead of pace = on course to end the month over it. The tick is how much of the month has gone.", headline)
        .sub(format!("{} of {} · {:.0}% used, {:.0}% of month", fmt::compact(spent), fmt::compact(bt), if bt > 0. { spent / bt * 100. } else { 0. }, elapsed * 100.))
        .tone(tone)
        .render()
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(theme().accent))
        .on_press(move |_: &PressEvent| open())
        .child(view().mt(px(4.0)).child(ui::pace_bar(spent, bt, elapsed, tone, 6.0)))
}

/// What the Cash flow page expects over the next 30 days.
fn next30_tile(o: &finance_core::recurring::Outlook) -> View {
    let figure = |label: &str, v: f64, c: AdaptiveColor| view().gap(px(2.0))
        .child(ui::caption(SharedString::from(label.to_owned())))
        .child(text(fmt::compact(v)).text_size(px(17.0)).line_height(px(24.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums().text_color(c));
    let next = o.next_big.as_ref().map(|p| format!("next big: {} {} on {}", p.label, fmt::money(-p.cash_hkd), p.date.format("%-d %b")))
        .unwrap_or_else(|| "nothing big expected".into());
    ui::card().flex_1().min_w(px(170.0)).gap(px(6.0))
        .child(view().h(px(18.0)).child(ui::eyebrow_info("Next 30 days", "What the Cash flow page expects from today: recurring charges paid from a bank account, the card bill, salary, and your own entries. Card charges ride on the card bill. Amounts that vary use recent medians.")))
        .child(view().flex_row().flex_wrap().gap(px(sp::L))
            .child(figure("out", o.out_hkd, ui::money_out()))
            .child(figure("in", o.in_hkd, ui::money_in())))
        .child(ui::caption(next))
}

/// The latest things that happened, by day: not the exchange's
/// bookkeeping (reconcile adjustments, Earn rewards of a few satoshi).
fn latest(s: &Store, go: impl Fn(Page) + 'static) -> View {
    let noise = |e: &&Entry| e.kind == Kind::Crypto && (e.category.ends_with("-adjust") || e.category == "reward");
    let today = crate::store::today();
    let day_label = |d: &str| -> String {
        match chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d") {
            Ok(x) if x == today => "Today".into(),
            Ok(x) if Some(x) == today.pred_opt() => "Yesterday".into(),
            Ok(x) => x.format("%a %-d %b").to_string(),
            Err(_) => d.to_string(),
        }
    };
    let mut list = view();
    let mut last_day = String::new();
    for e in s.ledger.entries.iter().filter(|e| !noise(e)).take(10) {
        if e.date != last_day {
            last_day = e.date.clone();
            list = list.child(view().pt(px(10.0)).pb(px(4.0)).px(px(sp::L)).child(ui::eyebrow(day_label(&e.date))));
        }
        list = list.child(activity_row(e));
    }
    ui::card()
        .p(px(0.0))
        .pb(px(6.0))
        .child(view().flex_row().justify_between().items_center().px(px(sp::L)).pt(px(14.0))
            .child(ui::title("Latest activity"))
            .child(view().flex_row().items_center().gap(px(6.0)).cursor(Cursor::Pointer)
                .on_press(move |_: &PressEvent| go(Page::Transactions))
                .child(ui::caption("all of it in Transactions"))
                .child(ui::kbd("ctrl-5"))))
        .child(list)
}

/// One movement: its mark, description over category · source, amount.
fn activity_row(e: &Entry) -> View {
    let amount = e.hkd.unwrap_or(e.amount);
    view()
        .flex_row()
        .items_center()
        .gap(px(sp::M))
        .px(px(sp::L))
        .py(px(7.0))
        .hover(|s| s.bg(theme().accent.opacity(0.6)))
        .child(logo::tile(logo::for_entry(e), 30.0))
        .child(view().flex_1().min_w(px(0.0))
            .child(text(e.description.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(ui::caption(format!("{} · {}", e.category, e.source))))
        .child(text(fmt::signed_money(amount)).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).tabular_nums().text_color(ui::signed_color(amount)))
}
