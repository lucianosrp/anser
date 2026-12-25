//! Money owed to you (the bundle's `receivables`): the Overview tile, the
//! Banks card, and the sheet of a shared expense group, with its balance over
//! time and every change that made it so.

use std::rc::Rc;

use anser_core::Bundle;
use nsh_base::sheet;
use nsh_core::prelude::*;
use serde_json::Value;

use crate::store::Store;
use crate::ui::{self, Btn, Tile, sp, ts};
use crate::zoom::px;
use crate::{fmt, icon};

pub const EXPLAIN: &str = "Money that is yours but not in your accounts: deposits held by a landlord (your part of them, until refunded) and what your shared expense groups say you are owed, less what you owe in them. Without a shared group it counts a partner's unpaid part of shared bills instead. It counts in net worth, not in cash. Office costs the employer repays inside salary are not included, because the data can't tell which are still outstanding.";

/// How many changes the sheet starts with, and how many more a press adds.
const SHOWN: usize = 40;
const MORE: usize = 80;

/// The sheet's state.
#[derive(Clone, Copy)]
pub struct Owed {
    /// the open group's key
    open: Signal<Option<String>>,
    shown: Signal<usize>,
}

impl Owed {
    /// `ANSER_DESKTOP_OWED=weekends` opens that group (dev and screenshots).
    pub fn new() -> Self {
        Owed { open: signal(std::env::var("ANSER_DESKTOP_OWED").ok()), shown: signal(SHOWN) }
    }

    pub fn show(self, key: String) {
        self.shown.set(SHOWN);
        self.open.set(Some(key));
    }

    pub fn close(self) {
        if self.is_open() {
            self.open.set(None);
        }
    }

    pub fn is_open(self) -> bool {
        self.open.get_untracked().is_some()
    }
}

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

/// Who paid what: "Sam paid € 28.40".
fn paid(c: &Value) -> String {
    let verb = if s(c, "kind") == Some("income") { "received" } else { "paid" };
    format!("{} {verb} {}", s(c, "by").unwrap_or("you"), fmt::exact_in(s(c, "currency").unwrap_or(""), f(c, "amount")))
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

/// A group's line on the card: how it stands and what moved it last; a press
/// opens all of it.
fn group_line(g: &Value, several: bool, last: bool, owed: Owed) -> View {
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
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(nsh_base::theme().accent))
        .on_press(move |_: &PressEvent| owed.show(key.clone()))
        .child(icon::icon("chevron-right", 14.0).flex_shrink_0().text_color(nsh_base::theme().muted_foreground))
}

/// All that is held of a deposit someone else has a part in; None when it is
/// the owner's alone.
fn shared_of(d: &Value) -> Option<f64> {
    let all = list(d, "payments").iter().map(|p| f(p, "native")).sum::<f64>() - f(d, "refunded_native");
    (all - f(d, "native_amount") > 0.01).then_some(all)
}

/// The Banks card: each shared group, each deposit, the partner's share,
/// reimbursed costs.
pub fn card(b: &Bundle, owed: Owed) -> Option<View> {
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
        .children(shared.iter().enumerate().map(|(i, g)| group_line(g, groups > 1, n == 0 && i + 1 == groups, owed)))
        .children(rows.into_iter().enumerate().map(|(i, (t, c, a, tone))| line(t, c, a, tone, i + 1 == n)))
        .when_some(reimb_line, |d, l| d.child(l)))
}

// ---------- the sheet ----------

/// The sheet, while a group is open: over any page, redrawn when a new copy
/// comes in.
pub fn detail(owed: Owed, store: impl Fn() -> Option<Rc<Store>> + 'static) -> impl IntoElement {
    dynamic(move || {
        let Some(key) = owed.open.get() else { return vec![] };
        let Some(st) = store() else { return vec![] };
        let Some(g) = section(&st.bundle).and_then(|r| list(r, "shared").iter().find(|g| s(g, "key") == Some(&key)).cloned()) else { return vec![] };
        // a phone has no room beside it: the sheet takes the screen
        let width = if crate::shell::compact() { "w-full".to_owned() } else { format!("w-{}", crate::zoom::class_px(460.)) };
        vec![sheet()
            .default_open(true)
            .side(nsh_core::overlay::Placement::Right)
            .popup_class(format!("{width} bg-background border-l border-border"))
            .on_close(move || owed.close())
            .child(scroll().flex_1().child(body(Rc::new(g), owed)))
            .into_element()]
    })
}

fn body(g: Rc<Value>, owed: Owed) -> View {
    let ccy = s(&g, "currency").unwrap_or("").to_owned();
    let n = f(&g, "native_amount");
    let months: Vec<(String, f64)> = list(&g, "months").iter().filter_map(|m| Some((m[0].as_str()?.to_owned(), m[1].as_f64()?))).collect();
    let moved = |i: usize| months[i].1 - if i == 0 { 0. } else { months[i - 1].1 };
    let foreign = ccy != fmt::base_ccy() && g["no_fx"] != true;

    let head = view()
        .gap(px(4.0))
        .child(ui::caption(standing(&g)))
        .child(text(fmt::exact_in(&ccy, n.abs())).text_size(px(30.0)).font_weight(FontWeight::BOLD).tabular_nums()
            .when(n < 0., |t| t.text_color(ui::money_out())))
        .child(view().flex_row().flex_wrap().gap(px(8.0))
            .when(foreign, |d| d.child(ui::caption(format!("≈ {}", fmt::money(f(&g, "amount_hkd").abs()))).tabular_nums()))
            .when(!months.is_empty(), |d| {
                let v = moved(months.len() - 1);
                d.child(if v.abs() < 0.005 { ui::caption("no change this month") } else {
                    ui::caption(format!("{} this month", fmt::signed_in(&ccy, v))).text_color(ui::signed_color(v)).tabular_nums()
                })
            }));

    // the last three years of month-ends
    let recent = &months[months.len().saturating_sub(36)..];
    let chart = (recent.len() > 1).then(|| {
        let names: Vec<String> = recent.iter().map(|m| fmt::month_label(&m.0)).collect();
        let values: Vec<f64> = recent.iter().map(|m| m.1).collect();
        let (labels, at, c) = (names.clone(), values.clone(), ccy.clone());
        view().gap(px(6.0))
            .child(ui::title("Balance over time"))
            .child(crate::charts::line_chart(names, values, 150., true, ui::tok("chart-5"), "Balance at each month's end", move |i| {
                format!("{} · {}", labels.get(i).cloned().unwrap_or_default(), fmt::exact_in(&c, at.get(i).copied().unwrap_or(0.)))
            }))
    });

    let by_month: std::collections::HashMap<String, f64> = (0..months.len()).map(|i| (months[i].0.clone(), moved(i))).collect();
    let url = s(&g, "url").map(str::to_owned).filter(|_| !crate::store::demo());
    let changes = {
        let g = g.clone();
        dynamic(move || {
            let all = list(&g, "changes");
            let shown = owed.shown.get().min(all.len());
            let mut out: Vec<AnyElement> = Vec::with_capacity(shown + 12);
            let mut month = "";
            for c in &all[..shown] {
                let m = s(c, "date").and_then(|d| d.get(..7)).unwrap_or("");
                if m != month {
                    month = m;
                    out.push(month_line(m, by_month.get(m).copied(), &ccy).into_element());
                }
                out.push(change_line(c, &ccy).into_element());
            }
            let total = f(&g, "changes_total") as usize;
            if shown < all.len() {
                out.push(view().flex_row().pt(px(10.0))
                    .child(ui::button("Show older", Some("chevron-down"), Btn::Outline, move || owed.shown.update(|n| *n += MORE))).into_element());
            } else if total > all.len() {
                out.push(ui::caption_wrap(format!("The newest {} of {total} changes. The older ones are in led.", all.len())).pt(px(10.0)).into_element());
            }
            out
        })
    };

    view()
        .p(px(sp::XL))
        .gap(px(sp::L))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::title(s(&g, "name").unwrap_or("Shared expenses").to_owned()).number_of_lines(1u32).flex_1().min_w(px(0.0)))
            .when_some(url, |d, u| d.child(ui::button("Open led", Some("external-link"), Btn::Ghost, move || {
                let _ = open_url(u.clone());
            })))
            .child(super::categories::icon_btn("x", "Close", true, move || owed.close())))
        .child(head)
        .when_some(s(&g, "trouble").map(str::to_owned), |d, t| d.child(ui::caption_wrap(format!("Its Tricount isn't followed right now, so newer entries may be missing. {t}")).text_color(ui::tok("warning"))))
        .when_some(chart, |d, c| d.child(c))
        .child(view().gap(px(0.0)).child(ui::title("What changed it")).child(view().child(changes)))
        .when(!crate::shell::compact(), |d| d.child(ui::caption("Esc closes")))
}

/// "December 2026    +€ 45.20": what the month did to the balance.
fn month_line(ym: &str, net: Option<f64>, ccy: &str) -> View {
    let name = as_date(&format!("{ym}-01")).map(|d| d.format("%B %Y").to_string()).unwrap_or_else(|| ym.to_owned());
    view()
        .flex_row()
        .items_center()
        .justify_between()
        .pt(px(16.0))
        .pb(px(4.0))
        .border_b_1()
        .border_color(nsh_base::theme().border)
        .child(ui::eyebrow(name))
        .when_some(net, |d, v| d.child(ui::caption(fmt::signed_in(ccy, v)).tabular_nums()))
}

/// One change: what it was and who paid, what it did, and the balance after.
fn change_line(c: &Value, ccy: &str) -> View {
    let effect = f(c, "effect");
    let mut said = format!("{} · {}", short_day(s(c, "date").unwrap_or("")), paid(c));
    if let Some(a) = s(c, "added") {
        said.push_str(&format!(" · added {}", short_day(a)));
    }
    view()
        .flex_row()
        .items_center()
        .gap(px(sp::M))
        .py(px(7.0))
        .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
            .child(text(s(c, "title").unwrap_or("Entry").to_owned()).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(ui::caption(said)))
        .child(view().flex_shrink_0().items_end().gap(px(2.0))
            .child(text(fmt::signed_in(ccy, effect)).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).tabular_nums().text_color(ui::signed_color(effect)))
            .child(ui::caption(fmt::exact_in(ccy, f(c, "after"))).tabular_nums()))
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

    #[test]
    fn who_paid_what() {
        let c = |by: Value, kind: &str, ccy: &str| json!({"by": by, "kind": kind, "amount": 1200.0, "currency": ccy});
        assert_eq!(paid(&c(json!("Bo"), "expense", "JPY")), "Bo paid ¥ 1,200");
        assert_eq!(paid(&c(Value::Null, "payment", "GBP")), "you paid £ 1,200.00");
        assert_eq!(paid(&c(Value::Null, "income", "GBP")), "you received £ 1,200.00");
    }
}
