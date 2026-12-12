//! Money owed to you (the bundle's `receivables`), as
//! desktop/app/src/pages/owed.rs: the Overview tile and the Banks card.

use finance_core::Bundle;
use nsh_core::prelude::*;
use serde_json::Value;

use crate::fmt;
use crate::ui::{self, Tile, sp, ts};
use crate::zoom::px;

pub const EXPLAIN: &str = "Money that left your accounts but is still yours: deposits held by a landlord (until refunded) and the partner's unpaid part of shared bills. It counts in net worth, not in cash. Office costs the employer repays inside salary are not included, because the data can't tell which are still outstanding.";

fn section(b: &Bundle) -> Option<&Value> {
    let r = b.at(&["receivables"]);
    (r.is_object() && r.get("error").is_none()).then_some(r)
}

fn f(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(Value::as_f64).unwrap_or(0.)
}

fn s<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    v.get(k).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// "2025-03-02" -> "2 Mar 2025"
fn day(d: &str) -> String {
    chrono::NaiveDate::parse_from_str(d.get(..10).unwrap_or(d), "%Y-%m-%d")
        .map(|d| d.format("%-d %b %Y").to_string())
        .unwrap_or_else(|_| d.to_owned())
}

fn deposits(r: &Value) -> &[Value] {
    r.get("deposits").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

/// The Overview tile: the total and what it is made of.
pub fn tile(b: &Bundle, spark: Vec<f64>) -> Option<Tile> {
    let r = section(b)?;
    let deps = deposits(r);
    let partner = r.get("partner").cloned().unwrap_or(Value::Null);
    let mut parts = Vec::new();
    if !deps.is_empty() {
        parts.push(format!("{} deposit{}", deps.len(), if deps.len() == 1 { "" } else { "s" }));
    }
    let p = f(&partner, "amount_hkd");
    if p.abs() >= 0.5 {
        parts.push(format!("partner {}", fmt::compact(p)));
    }
    let since = deps.iter().filter_map(|d| s(d, "since")).chain(s(&partner, "since")).min();
    let sub = match (parts.is_empty(), since) {
        (true, _) => "nothing outstanding".to_owned(),
        (false, Some(d)) => format!("{} · since {}", parts.join(" + "), day(d)),
        (false, None) => parts.join(" + "),
    };
    Some(Tile::explained("Owed to you", EXPLAIN, fmt::money(f(r, "total_hkd"))).sub(sub).spark(spark, "chart-5"))
}

fn line(title: String, caption: String, amount: String, tone: Option<AdaptiveColor>, last: bool) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(sp::M))
        .py(px(8.0))
        .when(!last, |d| d.border_b_1().border_color(nsh_base::theme().border))
        .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
            .child(text(title).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(ui::caption(caption)))
        .child(text(amount).flex_shrink_0().text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).tabular_nums()
            .when_some(tone, |t, c| t.text_color(c)))
}

/// The Banks card: each deposit, the partner's share, reimbursed costs.
pub fn card(b: &Bundle) -> Option<View> {
    let r = section(b)?;
    let base = fmt::base_ccy();
    let mut rows: Vec<(String, String, String, Option<AdaptiveColor>)> = Vec::new();
    for d in deposits(r) {
        let label = s(d, "label").unwrap_or("deposit");
        let title = s(d, "note").map(str::to_owned).unwrap_or_else(|| format!("Deposit · {label}"));
        let n = d.get("payments").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
        let ccy = s(d, "currency").unwrap_or(&base);
        let native = if ccy == base { String::new() } else { format!(" · {}", fmt::amount_in(ccy, f(d, "native_amount"))) };
        let caption = format!("deposit to {label} · since {}{}{native}", s(d, "since").map(day).unwrap_or_default(),
            if n > 1 { format!(" · {n} payments") } else { String::new() });
        rows.push((title, caption, fmt::money(f(d, "amount_hkd")), None));
    }
    let p = r.get("partner").cloned().unwrap_or(Value::Null);
    let pa = f(&p, "amount_hkd");
    let p_caption = match s(&p, "since") {
        Some(since) => format!("since {} · their part {} · repaid {}", day(since), fmt::compact(f(&p, "shared_hkd")), fmt::compact(f(&p, "repaid_hkd"))),
        None => s(&p, "note").unwrap_or("starts with the first shared bill").to_owned(),
    };
    let p_title = if pa < -0.5 { "You owe your partner" } else { "Partner's share of shared bills" };
    // no shared bill yet: nothing to show
    if s(&p, "since").is_some() {
        rows.push((p_title.into(), p_caption, fmt::money(pa.abs()), (pa < -0.5).then(ui::money_out)));
    }

    let reimb = r.get("reimbursements").cloned().unwrap_or(Value::Null);
    let reimb_line = (f(&reimb, "t12m_hkd") > 0.).then(|| {
        let note = s(&reimb, "note").map(|n| format!("{}: {n}.", s(&reimb, "category").unwrap_or("Reimbursed"))).unwrap_or_default();
        view().flex_row().items_start().gap(px(6.0)).pt(px(10.0))
            .child(ui::info(note, ts::CAPTION))
            .child(ui::caption_wrap(format!("Reimbursed office costs: {} this year · {}/mo average · repaid in salary, not counted",
                fmt::money(f(&reimb, "ytd_hkd")), fmt::compact(f(&reimb, "monthly_avg_hkd")))).flex_1().min_w(px(0.0)))
    });
    let n = rows.len();
    Some(ui::card().gap(px(0.0))
        .child(view().flex_row().justify_between().items_center().pb(px(4.0))
            .child(view().flex_row().items_center().gap(px(6.0)).child(ui::title("Owed to you")).child(ui::info(EXPLAIN, ts::TITLE)))
            .child(ui::title(fmt::money(f(r, "total_hkd"))).tabular_nums()))
        .child(ui::caption("in net worth, not in cash"))
        .children(rows.into_iter().enumerate().map(|(i, (t, c, a, tone))| line(t, c, a, tone, i + 1 == n)))
        .when_some(reimb_line, |d, l| d.child(l)))
}
