//! Money owed to you (the bundle's `receivables`): the Overview tile and the
//! Banks card. A shared expense group in them opens its page (shared/).

use std::rc::Rc;

use anser_core::Bundle;
use nsh_core::prelude::*;
use serde_json::Value;

use crate::ui::{self, Tile, sp, ts};
use crate::zoom::px;
use crate::{fmt, icon};

pub const EXPLAIN: &str = "Money that is yours but not in your accounts: deposits held by a landlord (your part of them, until refunded) and what your shared expense groups say you are owed, less what you owe in them. Without a shared group it counts a partner's unpaid part of shared bills instead. It counts in net worth, not in cash. Office costs the employer repays inside salary are not included, because the data can't tell which are still outstanding.";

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

fn list<'a>(v: &'a Value, k: &str) -> &'a [Value] {
    v.get(k).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn as_date(d: &str) -> Option<chrono::NaiveDate> {
    chrono::NaiveDate::parse_from_str(d.get(..10).unwrap_or(d), "%Y-%m-%d").ok()
}

/// "2025-03-02" -> "2 Mar 2025"
fn day(d: &str) -> String {
    as_date(d).map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_else(|| d.to_owned())
}

/// "2 Mar", with the year when it isn't this one.
fn short_day(d: &str) -> String {
    use chrono::Datelike;
    match as_date(d) {
        Some(x) if x.year() == crate::store::today().year() => x.format("%-d %b").to_string(),
        _ => day(d),
    }
}

// ---------- a shared group in words ----------

/// Who is on the other side: the one other person, else the group.
fn others(g: &Value) -> String {
    match list(g, "people") {
        [one] => one.as_str().unwrap_or_default().to_owned(),
        _ => s(g, "name").unwrap_or("the group").to_owned(),
    }
}

/// "Sam owes you", "You owe Sam", "You and Sam are even".
fn standing(g: &Value) -> String {
    let (who, n) = (others(g), f(g, "native_amount"));
    if n >= 0.005 {
        format!("{who} owes you")
    } else if n <= -0.005 {
        format!("You owe {who}")
    } else {
        format!("You and {who} are even")
    }
}

/// The newest change: "Brunch −€ 14.20, 20 Dec".
fn latest(g: &Value) -> Option<String> {
    let c = list(g, "changes").first()?;
    Some(format!("{} {}, {}", s(c, "title").unwrap_or("Entry"), fmt::signed_in(s(g, "currency")?, f(c, "effect")), short_day(s(c, "date")?)))
}

/// The group the tile opens: the one that changed last.
pub fn newest(b: &Bundle) -> Option<String> {
    s(list(section(b)?, "shared").first()?, "key").map(str::to_owned)
}

/// The Overview tile: the total and what it is made of.
pub fn tile(b: &Bundle, spark: Vec<f64>) -> Option<Tile> {
    let r = section(b)?;
    let (deps, shared) = (list(r, "deposits"), list(r, "shared"));
    let partner = r.get("partner").cloned().unwrap_or(Value::Null);
    let mut parts = Vec::new();
    for g in shared.iter().filter(|g| f(g, "amount_hkd").abs() >= 0.5) {
        parts.push(format!("{} {}", others(g), fmt::compact(f(g, "amount_hkd"))));
    }
    if !deps.is_empty() {
        parts.push(format!("{} deposit{}", deps.len(), if deps.len() == 1 { "" } else { "s" }));
    }
    let p = f(&partner, "amount_hkd");
    if p.abs() >= 0.5 {
        parts.push(format!("partner {}", fmt::compact(p)));
    }
    let since = deps.iter().filter_map(|d| s(d, "since")).chain(s(&partner, "since")).min();
    let sub = match (parts.is_empty(), shared.first().and_then(latest), since) {
        (true, None, _) => "nothing outstanding".to_owned(),
        // the balance that moves all the time: what moved it last
        (_, Some(last), _) => format!("last: {last}"),
        (false, None, Some(d)) => format!("{} · since {}", parts.join(" + "), day(d)),
        (false, None, None) => parts.join(" + "),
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

/// What opens a group's page, by its key; None: the server has no such page.
pub type Open = Option<Rc<dyn Fn(String)>>;

/// A group's line on the card: how it stands and what moved it last; a press
/// opens all of it.
fn group_line(g: &Value, several: bool, last: bool, open: Open) -> View {
    let ccy = s(g, "currency").unwrap_or("");
    let n = f(g, "native_amount");
    let foreign = ccy != fmt::base_ccy();
    let mut said: Vec<String> = Vec::new();
    // two groups may be with the same person
    if several {
        said.push(s(g, "name").unwrap_or("").to_owned());
    }
    if foreign {
        said.push(fmt::exact_in(ccy, n.abs()));
    }
    said.extend(latest(g).map(|l| format!("last: {l}")));
    // no rate for its currency yet: its own amount, not a zero
    let amount = if g["no_fx"] == true { fmt::exact_in(ccy, n.abs()) } else { fmt::money(f(g, "amount_hkd").abs()) };
    let key = s(g, "key").unwrap_or("").to_owned();
    line(standing(g), said.join(" · "), amount, (n < 0.).then(ui::money_out), last)
        .min_h(px(if crate::shell::compact() { crate::shell::TOUCH } else { 0. }))
        .when_some(open, |d, open| d
            .cursor(Cursor::Pointer)
            .hover(|s| s.bg(nsh_base::theme().accent))
            .on_press(move |_: &PressEvent| open(key.clone()))
            .child(icon::icon("chevron-right", 14.0).flex_shrink_0().text_color(nsh_base::theme().muted_foreground)))
}

/// All that is held of a deposit someone else has a part in; None when it is
/// the owner's alone.
fn shared_of(d: &Value) -> Option<f64> {
    let all = list(d, "payments").iter().map(|p| f(p, "native")).sum::<f64>() - f(d, "refunded_native");
    (all - f(d, "native_amount") > 0.01).then_some(all)
}

/// The Banks card: each shared group, each deposit, the partner's share,
/// reimbursed costs.
pub fn card(b: &Bundle, open: Open) -> Option<View> {
    let r = section(b)?;
    let base = fmt::base_ccy();
    let shared = list(r, "shared");
    let mut rows: Vec<(String, String, String, Option<AdaptiveColor>)> = Vec::new();
    for d in list(r, "deposits") {
        let label = s(d, "label").unwrap_or("deposit");
        let title = s(d, "note").map(str::to_owned).unwrap_or_else(|| format!("Deposit · {label}"));
        let n = list(d, "payments").len();
        let ccy = s(d, "currency").unwrap_or(&base);
        let native = if ccy == base { String::new() } else { format!(" · {}", fmt::amount_in(ccy, f(d, "native_amount"))) };
        let part = shared_of(d).map(|all| format!(" · your part of {}", fmt::amount_in(ccy, all))).unwrap_or_default();
        let caption = format!("deposit to {label} · since {}{}{native}{part}", s(d, "since").map(day).unwrap_or_default(),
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
    let (n, groups) = (rows.len(), shared.len());
    Some(ui::card().gap(px(0.0))
        .child(view().flex_row().justify_between().items_center().pb(px(4.0))
            .child(view().flex_row().items_center().gap(px(6.0)).child(ui::title("Owed to you")).child(ui::info(EXPLAIN, ts::TITLE)))
            .child(ui::title(fmt::money(f(r, "total_hkd"))).tabular_nums()))
        .child(ui::caption("in net worth, not in cash"))
        .children(shared.iter().enumerate().map(|(i, g)| group_line(g, groups > 1, n == 0 && i + 1 == groups, open.clone())))
        .children(rows.into_iter().enumerate().map(|(i, (t, c, a, tone))| line(t, c, a, tone, i + 1 == n)))
        .when_some(reimb_line, |d, l| d.child(l)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn group(native: f64, people: &[&str]) -> Value {
        json!({"key": "a", "name": "Trip", "currency": "GBP", "people": people, "native_amount": native,
               "changes": [{"date": "2020-03-02", "title": "Dinner", "effect": -12.5, "after": native, "by": "Bo", "amount": 25.0, "currency": "GBP", "kind": "expense"}]})
    }

    #[test]
    fn a_group_in_words() {
        assert_eq!(standing(&group(10., &["Bo"])), "Bo owes you");
        assert_eq!(standing(&group(-10., &["Bo"])), "You owe Bo");
        assert_eq!(standing(&group(0.001, &["Bo"])), "You and Bo are even");
        assert_eq!(standing(&group(10., &["Bo", "Cy"])), "Trip owes you");
        assert_eq!(latest(&group(10., &["Bo"])).as_deref(), Some("Dinner −£ 12.50, 2 Mar 2020"));
        assert_eq!(latest(&json!({"currency": "GBP", "changes": []})), None);
    }

    #[test]
    fn a_deposit_says_when_it_is_shared() {
        let d = |own: f64, back: f64| json!({"native_amount": own, "refunded_native": back, "payments": [{"native": 600.0}, {"native": 200.0}]});
        assert_eq!(shared_of(&d(400., 0.)), Some(800.));
        assert_eq!((shared_of(&d(800., 0.)), shared_of(&d(500., 300.))), (None, None), "all theirs, some of it back already");
    }

}
