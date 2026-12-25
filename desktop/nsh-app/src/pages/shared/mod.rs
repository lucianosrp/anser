//! Shared: the groups of the person's led, as a client of it. The balance and
//! who pays whom, what each month cost, and every expense, searched and
//! grouped by month; one is added, changed or deleted in a sheet (form.rs).
//!
//! The entries come with the copy (`anser_core::shared`), so the page works
//! offline. A change goes to the server, which has the led link and passes it
//! on; what led made of it is shown at once and the copy syncs behind it.
//! The page is there only when a led link is set (Settings, Data sources).

mod form;

use std::rc::Rc;

use anser_core::Bundle;
use anser_core::shared::{self, Entry, Group, Pay, money};
use chrono::{Datelike, NaiveDate};
use nsh_base::theme;
use nsh_core::element::input;
use nsh_core::prelude::*;
use serde_json::Value;

use super::categories::icon_btn;
use crate::store::{self, Store};
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;
use crate::{charts, fmt, icon, shell};

pub use form::detail;

/// How many expenses the list starts with, and how many more a press adds.
const SHOWN: usize = 60;
const MORE: usize = 120;
/// The months in the two charts.
const COSTS: usize = 12;
const BALANCES: usize = 36;

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Shared {
    /// as the copy has them, and what was saved since
    groups: Signal<Rc<Vec<Group>>>,
    /// the group shown; none picked: the one that changed last
    at: Signal<Option<String>>,
    query: Signal<String>,
    shown: Signal<usize>,
    /// a phone shows the expenses or the charts
    charts: Signal<bool>,
    /// what the last save says, when the page can't show it yet
    note: Signal<Option<&'static str>>,
    form: form::Fields,
}

impl Shared {
    pub fn new() -> Self {
        Shared { groups: signal(Rc::default()), at: signal(None), query: signal(String::new()), shown: signal(SHOWN), charts: signal(false), note: signal(None), form: form::Fields::new() }
    }

    /// A new copy.
    pub fn load(self, b: &Bundle) {
        self.groups.set(Rc::new(shared::groups(b)));
        self.note.set(None);
        // dev and screenshots: ANSER_DESKTOP_SHARED=add, pay or the id of an entry opens the form
        if let (Ok(what), Some(g)) = (std::env::var("ANSER_DESKTOP_SHARED"), self.group()) {
            match (what.as_str(), g.entries.iter().find(|e| e.id == what)) {
                ("add", _) => self.form.add(&g),
                ("pay", _) => shared::settle(&g.nets()).iter().take(1).for_each(|p| self.form.pay(&g, p)),
                (_, Some(e)) => self.form.change(&g, e),
                _ => {}
            }
        }
    }

    /// Show this group.
    pub fn show(self, group: String) {
        self.query.set(String::new());
        self.shown.set(SHOWN);
        self.at.set(Some(group));
    }

    fn group(self) -> Option<Group> {
        let all = self.groups.get_untracked();
        picked(&all, self.at.get_untracked().as_deref()).cloned()
    }

    /// led has it: `changed` is what it made of it.
    fn saved(self, changed: &Value) {
        if changed.as_array().is_none_or(Vec::is_empty) {
            return self.note.set(Some("Saved in led. It shows here after the next sync."));
        }
        self.note.set(None);
        self.groups.update(|all| shared::apply(Rc::<Vec<Group>>::make_mut(all), changed));
    }

    pub fn is_open(self) -> bool {
        self.form.is_open()
    }

    pub fn close(self) {
        self.form.close();
    }
}

impl Default for Shared {
    fn default() -> Self {
        Self::new()
    }
}

fn picked<'a>(all: &'a [Group], at: Option<&str>) -> Option<&'a Group> {
    all.iter().find(|g| Some(g.id.as_str()) == at).or(all.first())
}

/// The other one, in a group of two.
fn other(g: &Group) -> Option<&str> {
    let mut others = g.members.iter().filter(|m| m.id != g.me);
    match (others.next(), others.next()) {
        (Some(one), None) => Some(&one.name),
        _ => None,
    }
}

/// "Sam owes you", "You are owed", "You and Sam are even".
fn standing(g: &Group, balance: i64) -> String {
    match (other(g), balance) {
        (Some(who), 1..) => format!("{who} owes you"),
        (Some(who), ..=-1) => format!("You owe {who}"),
        (Some(who), 0) => format!("You and {who} are even"),
        (None, 1..) => "You are owed".into(),
        (None, ..=-1) => "You owe".into(),
        (None, 0) => "You are even".into(),
    }
}

/// "Sam paid", "You received", "Sam paid you".
fn who(g: &Group, e: &Entry) -> String {
    let by = g.you(&e.by);
    match e.to() {
        Some(to) if to == g.me => format!("{by} paid you"),
        Some(to) => format!("{by} paid {}", g.name_of(to)),
        None if e.kind == "income" => format!("{by} received"),
        None => format!("{by} paid"),
    }
}

/// "Sam pays you", "You pay Sam".
fn pays(g: &Group, p: &Pay) -> String {
    let to = if p.to == g.me { "you" } else { g.name_of(&p.to) };
    format!("{} {} {to}", g.you(&p.from), if p.from == g.me { "pay" } else { "pays" })
}

/// "5 Dec", with the year when it isn't this one.
fn short(d: NaiveDate) -> String {
    d.format(if d.year() == store::today().year() { "%-d %b" } else { "%-d %b %Y" }).to_string()
}

/// "Dec", with the year in January and at the start.
fn axis(ym: &str, first: bool) -> String {
    let label = fmt::month_label(ym);
    if first || ym.ends_with("-01") { label } else { label.split(' ').next().unwrap_or_default().to_owned() }
}

fn exact(units: i64, ccy: &str) -> String {
    fmt::exact_in(ccy, money(units, ccy))
}

fn signed(units: i64, ccy: &str) -> String {
    if units == 0 { exact(0, ccy) } else { fmt::signed_in(ccy, money(units, ccy)) }
}

pub fn render(s: &Rc<Store>, sh: Shared, sync: Rc<dyn Fn()>) -> Vec<AnyElement> {
    let s = s.clone();
    let page = dynamic(move || {
        let all = sh.groups.get();
        let Some(g) = picked(&all, sh.at.get().as_deref()) else { return vec![nothing(sync.clone())] };
        let g = Rc::new(g.clone());
        let mut out: Vec<AnyElement> = Vec::new();
        if all.len() > 1 {
            let names: Vec<(&str, usize)> = all.iter().enumerate().map(|(i, g)| (g.name.as_str(), i)).collect();
            let at = all.iter().position(|x| x.id == g.id).unwrap_or(0);
            let ids: Vec<String> = all.iter().map(|g| g.id.clone()).collect();
            out.push(ui::segmented(&names, at, move |i| sh.show(ids[i].clone())).into_element());
        }
        let nets = g.nets();
        out.push(hero(&s.bundle, &g, &nets, sh).into_element());
        if nets.len() > 2 {
            out.extend(balances(&g, &nets, sh).map(View::into_element));
        }
        let months = g.months(store::today());
        let charts = costs(&g, &months);
        // a phone's charts would push the expenses off the screen
        let one = shell::compact() && charts.is_some();
        if one {
            out.push(ui::segmented(&[("Expenses", false), ("Charts", true)], sh.charts.get(), move |c| sh.charts.set(c)).into_element());
        }
        out.extend(charts.filter(|_| !one || sh.charts.get()).map(View::into_element));
        if !one || !sh.charts.get() {
            out.push(list(g, months, sh, !one).into_element());
        }
        vec![view().gap(px(sp::SECTION)).children(out).into_element()]
    });
    vec![page.into_element()]
}

/// A link, but nothing read with it yet.
fn nothing(sync: Rc<dyn Fn()>) -> AnyElement {
    ui::card().p(px(28.0)).gap(px(8.0))
        .child(ui::title("No shared group yet"))
        .child(ui::caption_wrap("Your groups appear here once Anser has read them from led. If they don't, check the link under Settings, Data sources."))
        .child(view().flex_row().pt(px(4.0)).child(ui::button("Sync now", Some("rotate-cw"), Btn::Outline, move || sync())))
        .into_element()
}

/// Where this person stands, and what to do about it.
fn hero(b: &Bundle, g: &Rc<Group>, nets: &[(String, i64)], sh: Shared) -> View {
    let n = nets.iter().find(|n| n.0 == g.me).map_or(0, |n| n.1);
    let this = store::today().format("%Y-%m").to_string();
    let moved: i64 = g.entries.iter().filter(|e| e.date.starts_with(&this)).map(|e| e.effect(&g.me)).sum();
    let base = fmt::base_ccy();
    let rate = form::rate(b, &g.currency, &base).filter(|_| g.currency != base);
    let mut said = vec![];
    if let Some(r) = rate.filter(|_| n != 0) {
        said.push(ui::caption(format!("≈ {}", fmt::money(money(n.abs(), &g.currency) * r))).tabular_nums());
    }
    said.push(if moved == 0 { ui::caption("no change this month") } else {
        ui::caption(format!("{} this month", signed(moved, &g.currency))).text_color(ui::signed_color(moved as f64)).tabular_nums()
    });
    let settle = shared::settle(nets).into_iter().next().filter(|_| nets.len() == 2);
    let (add, pay) = (g.clone(), g.clone());
    let url = g.url.clone();
    let actions = view().flex_row().flex_wrap().gap(px(8.0))
        .child(ui::button("Add expense", Some("plus"), Btn::Primary, move || sh.form.add(&add)))
        .when_some(settle, |d, p| d.child(ui::button("Settle up", Some("hand-coins"), Btn::Outline, move || sh.form.pay(&pay, &p))))
        .when(!url.is_empty() && !store::demo(), |d| d.child(ui::button("Open led", Some("external-link"), Btn::Ghost, move || {
            let _ = open_url(url.clone());
        })));
    ui::card().p(px(sp::XL)).gap(px(sp::L))
        .child(view().flex_row().flex_wrap().items_end().justify_between().gap(px(sp::L))
            .child(view().gap(px(4.0))
                .child(ui::caption(standing(g, n)))
                .child(text(exact(n.abs(), &g.currency)).text_size(px(ts::HERO)).font_weight(FontWeight::BOLD).tabular_nums()
                    .text_color(if n < 0 { ui::money_out() } else { ui::hero_color() }))
                .child(view().flex_row().flex_wrap().gap(px(10.0)).children(said)))
            .child(actions))
        .when_some(g.trouble.clone(), |d, t| d.child(ui::caption_wrap(format!("Its Tricount isn't followed right now, so newer entries may be missing. {t}")).text_color(ui::tok("warning"))))
        .child(dynamic(move || sh.note.get().map(|n| vec![ui::caption_wrap(n).into_element()]).unwrap_or_default()))
}

fn line(last: bool) -> View {
    view().flex_row().items_center().gap(px(sp::M)).py(px(8.0)).when(!last, |d| d.border_b_1().border_color(theme().border))
}

fn figure(s: String) -> Text {
    text(s).flex_shrink_0().text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).tabular_nums()
}

/// More than two people: where each one stands, and the payments that settle it.
fn balances(g: &Rc<Group>, nets: &[(String, i64)], sh: Shared) -> Option<View> {
    let shown: Vec<_> = nets.iter().filter(|(m, n)| *n != 0 || g.here().any(|h| h.id == *m)).collect();
    let owed = shared::settle(nets);
    let (people, payments) = (shown.len(), owed.len());
    let each = shown.into_iter().enumerate().map(|(i, (m, n))| {
        line(i + 1 == people).child(text(g.you(m).to_owned()).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(figure(signed(*n, &g.currency)).when(*n != 0, |t| t.text_color(ui::signed_color(*n as f64))))
    });
    let settle = owed.into_iter().enumerate().map(|(i, p)| {
        let g2 = g.clone();
        line(i + 1 == payments).child(text(pays(g, &p)).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(figure(exact(p.amount, &g.currency)))
            .child(icon_btn("check", "Add this payment", true, move || sh.form.pay(&g2, &p)))
    });
    let half = || ui::card().flex_1().min_w(shell::fit(340.)).gap(px(0.0));
    Some(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
        .child(half().child(ui::title("Balances").pb(px(4.0))).children(each))
        .when(payments > 0, |d| d.child(half().child(ui::title("To settle up").pb(px(4.0))).children(settle))))
}

/// What each month cost, and the balance at each one's end.
fn costs(g: &Group, months: &[shared::Month]) -> Option<View> {
    // a first month alone says nothing over time
    if months.len() < 2 {
        return None;
    }
    let half = || ui::card().flex_1().min_w(shell::fit(340.)).gap(px(sp::M));
    let recent = &months[months.len().saturating_sub(COSTS)..];
    let ccy = g.currency.clone();
    let of = |f: &dyn Fn(&shared::Month) -> i64| -> Vec<f64> { recent.iter().map(|m| money(f(m), &g.currency)).collect() };
    let labels = recent.iter().enumerate().map(|(i, m)| axis(&m.ym, i == 0)).collect();
    let (mine, rest) = (theme().primary, theme().primary.opacity(0.35));
    let bars = {
        let (recent, ccy) = (recent.to_vec(), ccy.clone());
        charts::stacked_bars(labels, vec![("mine", of(&|m| m.mine), mine), ("rest", of(&|m| m.total - m.mine), rest)], 180., "Spending per month", move |i| {
            let m = &recent[i.unwrap_or(recent.len() - 1).min(recent.len() - 1)];
            format!("{} · {} · your part {}", fmt::month_label(&m.ym), exact(m.total, &ccy), exact(m.mine, &ccy))
        })
    };
    let ends = months[months.len().saturating_sub(BALANCES)..].to_vec();
    // always even: a flat line at 0 says nothing
    let balance = ends.iter().any(|m| m.balance != 0).then(|| {
        let names = ends.iter().map(|m| fmt::month_label(&m.ym)).collect();
        let line = charts::Line::new(ends.iter().map(|m| money(m.balance, &ccy)).collect(), ui::tok("chart-5"));
        let axis = charts::Axis { straight: true, ..charts::Axis::default() };
        charts::lines(names, vec![line], None, 180., axis, "Balance at each month's end", move |i| {
            let m = &ends[i.min(ends.len() - 1)];
            format!("{} · {}", fmt::month_label(&m.ym), signed(m.balance, &ccy))
        })
    });
    Some(view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(half()
            .child(view().flex_row().flex_wrap().items_center().justify_between().gap(px(8.0)).child(ui::title("Spending per month"))
                .child(view().flex_row().gap(px(12.0)).child(ui::legend(mine, "Your part")).child(ui::legend(rest, "The others"))))
            .child(bars))
        .when_some(balance, |d, b| d.child(half().child(ui::title("Your balance over time")).child(b))))
}

/// Every expense, newest first, by month; what is searched for, wherever it is.
fn list(g: Rc<Group>, months: Vec<shared::Month>, sh: Shared, titled: bool) -> View {
    let search = view().flex_row().items_center().h(px(36.0)).px(px(10.0)).gap(px(8.0)).rounded(ui::r(8.0)).border_1().border_color(theme().input).bg(theme().background)
        .child(icon::icon("search", 15.0).text_color(theme().muted_foreground))
        .child(input().flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).placeholder("Search expenses, people, amounts or months…")
            .value(move || sh.query.get())
            .on_change(move |v: &str| {
                sh.query.set(v.to_owned());
                sh.shown.set(SHOWN);
            }))
        .child(dynamic(move || {
            if sh.query.with(|q| q.is_empty()) { vec![] } else { vec![icon_btn("x", "Clear", true, move || sh.query.set(String::new())).into_element()] }
        }));
    let rows = dynamic(move || {
        let q = sh.query.get();
        let searching = !q.trim().is_empty();
        let found: Vec<&Entry> = g.entries.iter().filter(|e| g.finds(e, &q)).collect();
        let shown = sh.shown.get().min(found.len());
        let mut out: Vec<AnyElement> = Vec::with_capacity(shown + 12);
        if found.is_empty() {
            let none = if searching { "Nothing matches." } else { "Nothing here yet. Add the first expense." };
            return vec![ui::card().p(px(28.0)).items_center().child(ui::caption(none)).into_element()];
        }
        if searching {
            let (total, mine) = found.iter().map(|e| e.spent(&g.me)).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
            out.push(ui::caption_wrap(format!("{} found · {} · your part {}", fmt::count(found.len() as f64), exact(total, &g.currency), exact(mine, &g.currency)))
                .tabular_nums().into_element());
        }
        let mut at = "";
        for e in &found[..shown] {
            let ym = e.date.get(..7).unwrap_or("");
            if ym != at {
                at = ym;
                out.push(month(ym, months.iter().find(|m| m.ym == ym).filter(|_| !searching), &g.currency).into_element());
            }
            out.push(row(&g, e, sh).into_element());
        }
        if shown < found.len() {
            out.push(view().flex_row().pt(px(12.0))
                .child(ui::button("Show older", Some("chevron-down"), Btn::Outline, move || sh.shown.update(|n| *n += MORE))).into_element());
        }
        out
    });
    view().gap(px(sp::M)).when(titled, |d| d.child(ui::section("Expenses", "press one to change it"))).child(search).child(view().child(rows))
}

/// "DECEMBER 2026    £ 812.40 · balance +£ 45.20"
fn month(ym: &str, m: Option<&shared::Month>, ccy: &str) -> View {
    let name = shared::day(&format!("{ym}-01")).map_or_else(|| ym.to_owned(), |d| d.format("%B %Y").to_string());
    view().flex_row().items_center().justify_between().gap(px(sp::M)).pt(px(16.0)).pb(px(6.0)).border_b_1().border_color(theme().border)
        .child(ui::eyebrow(name))
        .when_some(m, |d, m| d.child(ui::caption(format!("{} · balance {}", exact(m.total, ccy), signed(m.balance, ccy))).tabular_nums()))
}

/// One entry: its day, what it was and who paid, what it came to and what it
/// did to this person's balance.
fn row(g: &Rc<Group>, e: &Entry, sh: Shared) -> View {
    let day = shared::day(&e.date);
    let part = |f: &str| day.map(|d| d.format(f).to_string()).unwrap_or_default();
    let mut said = who(g, e);
    if let Some(r) = &e.repeat {
        said.push_str(&format!(" · {}", shared::every(&r.every).unwrap_or("repeats")));
    }
    if let Some(d) = e.late() {
        said.push_str(&format!(" · added {}", short(d)));
    }
    let effect = e.effect(&g.me);
    let (g2, e2) = (g.clone(), e.clone());
    view().flex_row().items_center().gap(px(sp::M)).py(px(8.0)).px(px(6.0)).rounded(ui::r(8.0))
        .min_h(px(if shell::compact() { shell::TOUCH } else { 0. }))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(theme().accent))
        .on_press(move |_: &PressEvent| sh.form.change(&g2, &e2))
        .child(view().w(px(30.0)).flex_shrink_0().items_center()
            .child(text(part("%-d")).text_size(px(ts::TITLE)).font_weight(FontWeight::MEDIUM).tabular_nums())
            .child(text(part("%a")).text_size(px(ts::EYEBROW)).text_color(theme().muted_foreground)))
        .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
            .child(text(e.title().to_owned()).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(ui::caption(said)))
        .child(view().flex_shrink_0().items_end().gap(px(2.0))
            .child(figure(exact(e.amount, &e.currency)))
            .child(if effect == 0 { ui::caption("no change") } else {
                ui::caption(signed(effect, &g.currency)).text_color(ui::signed_color(effect as f64)).tabular_nums()
            }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use anser_core::shared::Member;

    fn group(names: &[&str]) -> Group {
        let members = names.iter().map(|n| Member { id: n.to_lowercase(), name: n.to_string(), gone: false }).collect();
        Group { me: "ann".into(), currency: "GBP".into(), members, ..Group::default() }
    }

    #[test]
    fn a_group_in_words() {
        let two = group(&["Ann", "Bo"]);
        assert_eq!([standing(&two, 5), standing(&two, -5), standing(&two, 0)], ["Bo owes you", "You owe Bo", "You and Bo are even"]);
        let more = group(&["Ann", "Bo", "Cy"]);
        assert_eq!([standing(&more, 5), standing(&more, -5), standing(&more, 0)], ["You are owed", "You owe", "You are even"]);
        let pay = |from: &str, to: &str| pays(&more, &Pay { from: from.into(), to: to.into(), amount: 1 });
        assert_eq!([pay("bo", "ann"), pay("ann", "bo"), pay("cy", "bo")], ["Bo pays you", "You pay Bo", "Cy pays Bo"]);
    }

    #[test]
    fn who_did_what() {
        let g = group(&["Ann", "Bo"]);
        let e = |kind: &str, by: &str, to: &str| Entry { kind: kind.into(), by: by.into(), owed: [(to.to_string(), 1)].into(), ..Entry::default() };
        assert_eq!([who(&g, &e("expense", "bo", "ann")), who(&g, &e("income", "ann", "bo"))], ["Bo paid", "You received"]);
        assert_eq!([who(&g, &e("payment", "bo", "ann")), who(&g, &e("payment", "ann", "bo"))], ["Bo paid you", "You paid Bo"]);
    }

    #[test]
    fn an_axis_names_the_year_once() {
        assert_eq!([axis("2026-11", true), axis("2026-12", false), axis("2027-01", false)], ["Nov 26", "Dec", "Jan 27"]);
    }

    #[test]
    fn the_group_that_was_picked_stays() {
        let all: Vec<Group> = ["flat", "trip"].map(|id| Group { id: id.into(), ..Group::default() }).into();
        let at = |id: Option<&str>| picked(&all, id).map(|g| g.id.as_str());
        assert_eq!([at(None), at(Some("trip")), at(Some("gone"))], [Some("flat"), Some("trip"), Some("flat")]);
        assert!(picked(&[], None).is_none());
    }
}
