//! Categories: three tabs over the server's categories and rules.
//!
//! * Categories: every category with its icon (press: the icon picker),
//!   kind, fixed, reimbursable, hidden and the other flags; rename in
//!   place, merge into another, delete into another (or back to
//!   uncategorized), up / down to reorder.
//! * Rules: the rules in effective order (your rules, then the starter
//!   rules, each by priority) with an origin badge and an enabled switch;
//!   edit priority, pattern, category, direction and share in place; Test a
//!   description and amount to see which rule wins and why; delete.
//! * Categorize Other: the uncategorized rows clustered by merchant, the
//!   biggest first, each with a proposed rule: accept it in one press, pick
//!   another category, or edit the rule with a preview of what it moves.
//!
//! With almost no rules, the Rules and Categorize tabs offer the starter
//! set. Reads come from the local copy; every change goes to the server
//! (`anser_core::categories`), and its reply is shown at once (the
//! categories and rules it carries) while the copy syncs in the background.
//!
//! Changed from the GPUI page:
//! * The reply of a write is shown from the page's own copy and also
//!   handed to `anser_core::categories::set`, so the icons everywhere
//!   follow at once; the ledger itself is replaced by the background sync
//!   instead of being patched in place.
//! * "Edit rule" on a suggestion opens a form inside its card (pattern,
//!   direction, category, priority) with a preview of the rows it would
//!   move and the ones an earlier rule or a hand-set category keeps. The
//!   GPUI page jumped to Transactions' change-category picker on one
//!   sample row, which this app doesn't have yet.
//! * The icon picker, "merge into" and "delete into" open in place (a
//!   grid under the row, a searchable list under the button) instead of
//!   modal dialogs, and delete says what happens to the rows and rules.
//! * The rules filter matches the pattern and category case-insensitively
//!   (the GPUI one lowercased only the query), and says how many rules it
//!   shows.
//! * A failed load or write says so in the page (the server's words, or
//!   that the demo household never writes), and the starter offer isn't
//!   repeated above the suggestions it already sits beside.

mod cats_tab;
mod rules;
mod suggest;

use std::rc::Rc;

use anser_core::categories::{self as cats, Category, Preview, Rule, Suggestions, TestResult};
use anser_core::client::{BoxFuture, Reply, Request};
use nsh_base::{popover, theme};
use nsh_core::element::input;
use nsh_core::prelude::*;
use serde_json::{Value, json};

use crate::filterbar::POPUP;
use crate::store::Store;
use crate::ui::{self, Btn, ts};
use crate::zoom::px;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    Categories,
    Rules,
    Suggest,
}

impl Tab {
    const ALL: [(&'static str, Tab); 3] = [("Categories", Tab::Categories), ("Rules", Tab::Rules), ("Categorize Other", Tab::Suggest)];

    /// ANSER_DESKTOP_CATS_TAB=rules|suggest (dev and screenshots), as the GPUI app.
    fn from_env() -> Self {
        match std::env::var("ANSER_DESKTOP_CATS_TAB").as_deref() {
            Ok("rules") => Tab::Rules,
            Ok("suggest") | Ok("other") => Tab::Suggest,
            _ => Tab::Categories,
        }
    }
}

/// Rows shown before "Show all" on the Rules tab.
const RULES_SHOWN: usize = 120;
/// Fewer enabled rules than this: offer the starter set.
const FEW_RULES: usize = 20;

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Cats {
    tab: Signal<Tab>,
    started: Signal<bool>,
    busy: Signal<bool>,
    /// (ok, text) of the last change
    note: Signal<Option<(bool, String)>>,
    // Categories
    new_name: Signal<String>,
    renaming: Signal<Option<String>>,
    rename_to: Signal<String>,
    /// the category whose icon picker is open
    icon_for: Signal<Option<String>>,
    // what the server last said, with the data_rev it was read at
    live_cats: Signal<Option<(i64, Vec<Category>)>>,
    live_rules: Signal<Option<(i64, Vec<Rule>)>>,
    load_error: Signal<Option<String>>,
    // Rules
    filter: Signal<String>,
    show_all: Signal<bool>,
    editing: Signal<Option<i64>>,
    e_priority: Signal<String>,
    e_pattern: Signal<String>,
    e_share: Signal<String>,
    e_category: Signal<Option<String>>,
    e_direction: Signal<Option<String>>,
    t_desc: Signal<String>,
    t_amount: Signal<String>,
    tested: Signal<Option<Result<TestResult, String>>>,
    // Categorize Other
    suggestions: Signal<Option<Result<Suggestions, String>>>,
    loading: Signal<bool>,
    /// the suggestion (by key) whose rule is being edited, and its draft
    draft_of: Signal<Option<String>>,
    d_pattern: Signal<String>,
    d_priority: Signal<String>,
    d_category: Signal<Option<String>>,
    d_direction: Signal<Option<String>>,
    previewed: Signal<Option<Result<Preview, String>>>,
}

impl Cats {
    pub fn new() -> Self {
        let tested_desc = std::env::var("ANSER_DESKTOP_CATS_TEST").unwrap_or_default();
        Cats {
            tab: signal(Tab::from_env()),
            started: signal(false),
            busy: signal(false),
            note: signal(None),
            new_name: signal(String::new()),
            renaming: signal(None),
            rename_to: signal(String::new()),
            icon_for: signal(None),
            live_cats: signal(None),
            live_rules: signal(None),
            load_error: signal(None),
            filter: signal(String::new()),
            show_all: signal(false),
            editing: signal(None),
            e_priority: signal(String::new()),
            e_pattern: signal(String::new()),
            e_share: signal(String::new()),
            e_category: signal(None),
            e_direction: signal(None),
            t_desc: signal(tested_desc),
            t_amount: signal(String::new()),
            tested: signal(None),
            suggestions: signal(None),
            loading: signal(false),
            draft_of: signal(None),
            d_pattern: signal(String::new()),
            d_priority: signal(String::new()),
            d_category: signal(None),
            d_direction: signal(None),
            previewed: signal(None),
        }
    }

    fn open(self, tab: Tab) {
        self.tab.set(tab);
        self.on_tab();
    }

    /// What a tab needs from the server when it opens.
    fn on_tab(self) {
        if anser_core::signin::needed() {
            return;
        }
        match self.tab.get_untracked() {
            Tab::Rules => self.load_rules(),
            Tab::Suggest => self.load_suggestions(),
            Tab::Categories => {}
        }
    }

    fn load_rules(self) {
        // the demo household's rules are the copy's: its server answers none
        if crate::store::demo() {
            return;
        }
        self.load_error.set(None);
        ui::task(async move {
            match reply_json(anser_core::client::send(Request::new("GET", "/api/rules")).await) {
                Ok(v) => {
                    let rev = v["data_rev"].as_i64().unwrap_or(0);
                    if let Ok(rules) = serde_json::from_value::<Vec<Rule>>(v["rules"].clone()) {
                        self.live_rules.set(Some((rev, rules)));
                    }
                }
                Err(e) => self.load_error.set(Some(e)),
            }
        });
    }

    fn load_suggestions(self) {
        self.loading.set(true);
        ui::task(async move {
            let r = reply_json(cats::suggestions().await).and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()));
            self.loading.set(false);
            self.suggestions.set(Some(r));
        });
    }

    /// Send a write; its reply is shown at once and the copy syncs behind it.
    fn send(self, what: String, fut: BoxFuture, sync: Rc<dyn Fn()>) {
        self.busy.set(true);
        self.note.set(None);
        ui::task(async move {
            let r = reply_json(fut.await);
            self.busy.set(false);
            match r {
                Ok(v) => {
                    self.note.set(Some((true, moved_note(&what, v["changed"].as_array().map_or(0, |a| a.len())))));
                    let rev = v["data_rev"].as_i64().unwrap_or(0);
                    if let Ok(cs) = serde_json::from_value::<Vec<Category>>(v["categories"].clone())
                        && !cs.is_empty()
                    {
                        cats::set(&cs);
                        self.live_cats.set(Some((rev, cs)));
                    }
                    if let Ok(rules) = serde_json::from_value::<Vec<Rule>>(v["rules"].clone()) {
                        self.live_rules.set(Some((rev, rules)));
                    }
                    if self.tab.get_untracked() == Tab::Suggest {
                        self.load_suggestions();
                    }
                    sync();
                }
                Err(e) => self.note.set(Some((false, e))),
            }
        });
    }

    fn patch(self, name: &str, fields: Value, sync: &Rc<dyn Fn()>) {
        self.send(format!("Updated {name}"), cats::patch_category(name, fields), sync.clone());
    }
}

impl Default for Cats {
    fn default() -> Self {
        Self::new()
    }
}

/// The JSON of a 2xx reply, else its error in words.
pub(crate) fn reply_json(r: Reply) -> Result<Value, String> {
    match r {
        Ok(resp) if resp.ok() => Ok(resp.json()),
        Ok(resp) if resp.status == 401 => Err("this device isn't signed in to the server: sign in under Settings, Account".into()),
        Ok(resp) => Err(resp.error()),
        Err(e) => Err(e),
    }
}

/// "Renamed A to B: 3 rows moved"
fn moved_note(what: &str, rows: usize) -> String {
    format!("{what}: {} {} moved", crate::fmt::count(rows as f64), if rows == 1 { "row" } else { "rows" })
}

/// "1 rule", "3 rules"
fn plural(n: i64, one: &str) -> String {
    format!("{} {one}{}", crate::fmt::count(n as f64), if n == 1 { "" } else { "s" })
}

/// The categories a picker offers: the table's (minus hidden ones), else
/// `used` (every category the bank and card rows use). "Other" last.
fn names_of(table: &[Category], used: impl FnOnce() -> Vec<String>) -> Vec<String> {
    let mut v: Vec<String> = if table.is_empty() {
        let mut v = used();
        v.sort_by_key(|a| a.to_lowercase());
        v.dedup();
        v
    } else {
        table.iter().filter(|c| !c.hidden).map(|c| c.name.clone()).collect()
    };
    v.retain(|n| n != cats::OTHER);
    v.push(cats::OTHER.into());
    v
}

/// The categories as the page shows them: the server's last reply when it
/// is as new as the local copy, else the copy's.
fn categories_now(s: &Store, c: Cats) -> Vec<Category> {
    c.live_cats.with(|l| match l {
        Some((rev, list)) if *rev >= s.ledger.data_rev => list.clone(),
        _ => s.ledger.categories.clone(),
    })
}

fn rules_now(s: &Store, c: Cats) -> Vec<Rule> {
    c.live_rules.with(|l| match l {
        Some((rev, list)) if *rev >= s.ledger.data_rev => list.clone(),
        _ => s.ledger.rules.clone(),
    })
}

pub(crate) fn picker_names(s: &Store, table: &[Category]) -> Vec<String> {
    names_of(table, || {
        s.ledger.entries.iter()
            .filter(|e| matches!(e.kind, anser_core::Kind::Bank | anser_core::Kind::Card))
            .map(|e| e.category.clone())
            .collect()
    })
}

/// "in", "out" or "both".
fn direction_label(d: Option<&str>) -> &'static str {
    match d {
        Some("in") => "in",
        Some("out") => "out",
        _ => "both",
    }
}

/// A share typed as "50%", "0.5" or "50" is a fraction; empty is none.
fn parse_share(s: &str) -> Option<f64> {
    let s = s.trim().trim_end_matches('%').trim();
    if s.is_empty() {
        return None;
    }
    s.parse::<f64>().ok().filter(|v| *v > 0.).map(|v| if v > 1. { v / 100. } else { v })
}

/// The fields of a rule the form changed, for PATCH /api/rules/{id}: only
/// what differs. An error says what to fix.
fn rule_changes(r: &Rule, priority: &str, pattern: &str, share: &str, category: Option<&str>, direction: Option<&str>) -> Result<serde_json::Map<String, Value>, String> {
    let mut f = serde_json::Map::new();
    let p: i64 = priority.trim().parse().ok().filter(|p| (0..=1000).contains(p)).ok_or("the priority is a whole number, 0 to 1000")?;
    if p != r.priority {
        f.insert("priority".into(), json!(p));
    }
    if pattern.trim().is_empty() {
        return Err("the pattern can't be empty".into());
    }
    if pattern != r.pattern {
        f.insert("pattern".into(), json!(pattern));
    }
    let share = match share.trim() {
        "" => None,
        t => Some(parse_share(t).ok_or("the share is a percentage between 0 and 100, or empty for all")?),
    };
    if share != r.share {
        f.insert("share".into(), json!(share));
    }
    if let Some(c) = category.filter(|c| *c != r.category) {
        f.insert("category".into(), json!(c));
    }
    if direction != r.direction.as_deref() {
        f.insert("direction".into(), json!(direction.unwrap_or("any")));
    }
    Ok(f)
}

/// The rules a filter keeps: it names part of the pattern or the category.
fn filter_rules<'a>(rules: &'a [Rule], q: &str) -> Vec<&'a Rule> {
    let q = q.trim().to_lowercase();
    rules.iter().filter(|r| q.is_empty() || r.pattern.to_lowercase().contains(&q) || r.category.to_lowercase().contains(&q)).collect()
}

/// The order after moving `name` by `step` places, or None at an end.
fn moved_order(order: &[String], name: &str, step: i32) -> Option<Vec<String>> {
    let i = order.iter().position(|n| n == name)?;
    let j = usize::try_from(i as i32 + step).ok().filter(|j| *j < order.len())?;
    let mut v = order.to_vec();
    v.swap(i, j);
    Some(v)
}

// ---------- shared pieces ----------

fn tip(s: &str) -> impl nsh_core::element::IntoTooltip {
    nsh_base::tooltip().px(px(8.0)).py(px(5.0)).rounded(ui::r(6.0)).bg(theme().popover).border_1().border_color(theme().border)
        .child(text(s.to_owned()).text_size(px(ts::CAPTION)))
}

/// A small icon button; a disabled one is dimmed and presses nothing.
pub(crate) fn icon_btn(name: &str, tip_text: &str, enabled: bool, press: impl Fn() + 'static) -> View {
    let b = view().w(px(24.0)).h(px(24.0)).flex_shrink_0().rounded(ui::r(6.0)).items_center().justify_center()
        .child(crate::icon::icon(name, 14.0).text_color(theme().muted_foreground));
    if enabled {
        b.cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent)).on_press(move |_: &PressEvent| press()).tooltip(tip(tip_text))
    } else {
        b.opacity(0.3)
    }
}

/// A drop-down's face: the label and a chevron.
pub(crate) fn dropdown(label: &str, outline: bool) -> View {
    view().flex_row().flex_shrink_0().items_center().gap(px(4.0)).h(px(26.0)).px(px(8.0)).rounded(ui::r(6.0)).cursor(Cursor::Pointer)
        .border_1().border_color(if outline { theme().border } else { theme().border.opacity(0.0) })
        .hover(|s| s.bg(theme().accent))
        .child(text(label.to_owned()).text_size(px(ts::CAPTION)).number_of_lines(1u32).text_color(theme().foreground))
        .child(crate::icon::icon("chevron-down", 12.0).text_color(theme().muted_foreground))
}

/// An on / off switch (a press reports nothing itself: the page redraws).
fn switch(on: bool, press: impl Fn() + 'static) -> View {
    view().w(px(28.0)).h(px(16.0)).flex_shrink_0().rounded_full().cursor(Cursor::Pointer)
        .bg(if on { theme().primary } else { theme().muted })
        .border_1().border_color(if on { theme().primary } else { theme().border })
        .on_press(move |_: &PressEvent| press())
        .child(view().absolute().top(px(2.0)).left(px(if on { 14.0 } else { 2.0 })).w(px(10.0)).h(px(10.0)).rounded_full()
            .bg(if on { theme().primary_foreground } else { theme().foreground.opacity(0.55) }))
}

/// A text field bound to `sig`; Enter calls `submit`.
pub(crate) fn field(sig: Signal<String>, placeholder: &str, w: Option<f32>, submit: impl Fn() + 'static) -> View {
    let f = view().h(px(28.0)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(theme().input)
        .child(input().w_full().text_size(px(ts::BODY)).placeholder(placeholder.to_owned())
            .value(move || sig.get())
            .on_change(move |v: &str| sig.set(v.to_owned()))
            .on_submit(move |_: &str| submit()));
    match w {
        Some(w) => f.w(px(w)).flex_shrink_0(),
        None => f.flex_1().min_w(px(200.0)),
    }
}

/// A searchable list of categories under `trigger`. `first` is an extra
/// choice on top, (value, label). A pick closes the list; Enter picks the
/// first of what was searched for.
pub(crate) fn chooser(trigger: View, names: Vec<String>, first: Option<(String, String)>, on_pick: Rc<dyn Fn(String)>) -> impl IntoElement {
    chooser_at(nsh_core::overlay::Align::End, trigger, names, first, on_pick)
}

/// [`chooser`], its list's `align` edge on the trigger's.
pub(crate) fn chooser_at(align: nsh_core::overlay::Align, trigger: View, names: Vec<String>, first: Option<(String, String)>, on_pick: Rc<dyn Fn(String)>) -> impl IntoElement {
    let choices = first.into_iter().chain(names.into_iter().map(|n| (n.clone(), n))).collect();
    choices_at(align, trigger, "Search categories…", true, choices, on_pick)
}

/// A searchable list under `trigger`: `choices` are (value, label), with
/// their category's icon when they are `categories`.
pub(crate) fn choices_at(align: nsh_core::overlay::Align, trigger: View, hint: &'static str, categories: bool, choices: Vec<(String, String)>, on_pick: Rc<dyn Fn(String)>) -> impl IntoElement {
    let open = signal(false);
    let needle = signal(String::new());
    let choices: Rc<Vec<(String, String)>> = Rc::new(choices);
    let enter = {
        let (choices, pick) = (choices.clone(), on_pick.clone());
        move || {
            let n = needle.get_untracked();
            if let Some((value, _)) = found(&choices, &n).next().filter(|_| !n.trim().is_empty()) {
                open.set(false);
                needle.set(String::new());
                pick(value.clone());
            }
        }
    };
    let content = dynamic(move || {
        if !open.get() {
            return vec![];
        }
        let n = needle.get();
        let mut out: Vec<AnyElement> = Vec::new();
        for (value, label) in found(&choices, &n).cloned() {
            let pick = on_pick.clone();
            let icon_of = value.clone();
            out.push(view().flex_row().items_center().gap(px(8.0)).h(px(28.0)).px(px(8.0)).rounded(ui::r(6.0)).cursor(Cursor::Pointer)
                .hover(|s| s.bg(theme().accent))
                .on_press(move |_: &PressEvent| {
                    open.set(false);
                    needle.set(String::new());
                    pick(value.clone());
                })
                .when(categories, |d| d.child(crate::icon::icon(&crate::category::icon(&icon_of), 14.0).text_color(theme().muted_foreground)))
                .child(text(label).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
                .into_element());
        }
        if out.is_empty() {
            out.push(ui::caption("Nothing matches").px(px(8.0)).py(px(6.0)).into_element());
        }
        out
    });
    popover()
        .placement(nsh_core::overlay::Placement::Bottom)
        .align(align)
        .popup_class(POPUP)
        .open(move || Some(open.get()))
        .on_open_change(move |e: &nsh_base::PopoverEvent| {
            let nsh_base::PopoverEvent::OpenChange(now, _) = e else { return };
            open.set(*now);
            if !*now {
                needle.set(String::new());
            }
        })
        .trigger(trigger)
        .child(view().w(px(300.0))
            .child(input().h(px(30.0)).px(px(8.0)).mb(px(4.0)).rounded(ui::r(6.0)).border_1().border_color(theme().input)
                .text_size(px(ts::BODY)).placeholder(hint).auto_focus(true)
                .value(move || needle.get())
                .on_change(move |v: &str| needle.set(v.to_owned()))
                .on_submit(move |_: &str| enter()))
            .child(scroll().max_h(px(320.0)).child(view().child(content))))
}

/// The choices whose label has `needle` in it (all of them for none).
fn found<'a>(choices: &'a [(String, String)], needle: &str) -> impl Iterator<Item = &'a (String, String)> {
    let n = needle.trim().to_lowercase();
    choices.iter().filter(move |(_, label)| label.to_lowercase().contains(&n))
}

fn error_line(e: String) -> View {
    view().child(text(e).text_size(px(ts::CAPTION)).text_color(ui::money_out()))
}

// ---------- the page ----------

pub fn render(s: &Rc<Store>, c: Cats, sync: Rc<dyn Fn()>) -> Vec<AnyElement> {
    if !c.started.get_untracked() {
        c.started.set(true);
        c.on_tab();
    }
    let tabs = dynamic(move || {
        let note = c.note.get();
        view().flex_row().flex_wrap().items_center().gap(px(12.0))
            .child(ui::segmented(&Tab::ALL, c.tab.get(), move |t| c.open(t)))
            .children(note.map(|(ok, n)| view().flex_1().min_w(px(200.0)).child(
                text(n).text_size(px(ts::CAPTION)).text_color(if ok { theme().muted_foreground } else { ui::money_out() }))))
    });
    let s = s.clone();
    let body = dynamic(move || match c.tab.get() {
        Tab::Categories => cats_tab::tab(&s, c, sync.clone()),
        Tab::Rules => rules::tab(&s, c, sync.clone()),
        Tab::Suggest => suggest::tab(&s, c, sync.clone()),
    });
    vec![tabs.into_element(), body.into_element()]
}

/// "Starting from zero?": the starter set, when there are few rules.
fn starter_offer(c: Cats, enabled: usize, sync: Rc<dyn Fn()>, other: Option<Tab>) -> Option<AnyElement> {
    (enabled < FEW_RULES).then(|| {
        let busy = c.busy.get();
        let mut actions = view().flex_row().items_center().gap(px(8.0))
            .child(ui::button("Add the starter set", Some("plus"), Btn::Primary, move || {
                if !c.busy.get_untracked() {
                    c.send("Starter set added".into(), cats::install_starter(), sync.clone());
                }
            }));
        if let Some(t) = other {
            actions = actions.child(ui::button("Categorize Other", None, Btn::Outline, move || c.open(t)));
        }
        ui::card().flex_row().flex_wrap().items_center().gap(px(12.0)).opacity(if busy { 0.6 } else { 1.0 })
            .child(view().w(px(32.0)).h(px(32.0)).flex_shrink_0().rounded(ui::r(9.0)).bg(theme().primary.opacity(0.14)).items_center().justify_center()
                .child(crate::icon::icon("sparkles", 18.0).text_color(theme().primary)))
            .child(view().flex_1().min_w(px(240.0)).gap(px(2.0))
                .child(ui::title("Starting from zero?"))
                .child(ui::caption_wrap(format!("{enabled} rule{} so far. The starter set files common merchants (groceries, transport, dining, \
                    subscriptions, travel…) into a ready category set; your own rules always come first.", if enabled == 1 { "" } else { "s" }))))
            .child(actions)
            .into_element()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule() -> Rule {
        Rule { id: 7, priority: 50, pattern: "sushiro".into(), category: "Dining".into(), direction: None, share: None, enabled: true, ..Default::default() }
    }

    #[test]
    fn the_list_is_searched_by_label_and_none_asks_for_all() {
        let c: Vec<(String, String)> = [("", "Other (no category)"), ("Deposit", "Deposit"), ("Dining", "Dining")].map(|(v, l)| (v.into(), l.into())).into();
        let hits = |n: &str| found(&c, n).map(|x| x.0.as_str()).collect::<Vec<_>>();
        assert_eq!(hits(""), ["", "Deposit", "Dining"]);
        assert_eq!(hits(" DEP "), ["Deposit"]);
        assert!(hits("xyz").is_empty());
    }

    #[test]
    fn shares_are_fractions() {
        assert_eq!(parse_share("50%"), Some(0.5));
        assert_eq!(parse_share("0.25"), Some(0.25));
        assert_eq!(parse_share(" 40 "), Some(0.4));
        assert_eq!(parse_share(""), None);
        assert_eq!(parse_share("abc"), None);
        assert_eq!(parse_share("0"), None);
    }

    #[test]
    fn a_rule_form_sends_only_what_changed() {
        let r = rule();
        let same = rule_changes(&r, "50", "sushiro", "", Some("Dining"), None).unwrap();
        assert!(same.is_empty());
        let f = rule_changes(&r, "10", "sushi", "50%", Some("Groceries"), Some("out")).unwrap();
        assert_eq!(f["priority"], 10);
        assert_eq!(f["pattern"], "sushi");
        assert_eq!(f["share"], 0.5);
        assert_eq!(f["category"], "Groceries");
        assert_eq!(f["direction"], "out");
        // direction back to both
        let both = rule_changes(&Rule { direction: Some("in".into()), ..rule() }, "50", "sushiro", "", None, None).unwrap();
        assert_eq!(both["direction"], "any");
        // a share removed
        let gone = rule_changes(&Rule { share: Some(0.5), ..rule() }, "50", "sushiro", "", None, None).unwrap();
        assert!(gone["share"].is_null());
    }

    #[test]
    fn a_rule_form_says_what_is_wrong() {
        let r = rule();
        assert!(rule_changes(&r, "x", "a", "", None, None).unwrap_err().contains("priority"));
        assert!(rule_changes(&r, "1001", "a", "", None, None).is_err());
        assert!(rule_changes(&r, "5", "  ", "", None, None).unwrap_err().contains("pattern"));
        assert!(rule_changes(&r, "5", "a", "lots", None, None).unwrap_err().contains("share"));
    }

    #[test]
    fn the_filter_ignores_case() {
        let rules = vec![rule(), Rule { id: 8, pattern: "mtr".into(), category: "Transport".into(), ..Default::default() }];
        assert_eq!(filter_rules(&rules, "").len(), 2);
        assert_eq!(filter_rules(&rules, "SUSHI").len(), 1);
        assert_eq!(filter_rules(&rules, " transp ")[0].id, 8);
        assert!(filter_rules(&rules, "zzz").is_empty());
    }

    #[test]
    fn moving_a_category_swaps_it_with_its_neighbour() {
        let o: Vec<String> = ["A", "B", "C"].map(String::from).to_vec();
        assert_eq!(moved_order(&o, "B", -1).unwrap(), ["B", "A", "C"]);
        assert_eq!(moved_order(&o, "B", 1).unwrap(), ["A", "C", "B"]);
        assert!(moved_order(&o, "A", -1).is_none());
        assert!(moved_order(&o, "C", 1).is_none());
        assert!(moved_order(&o, "Z", 1).is_none());
    }

    #[test]
    fn pickers_hide_hidden_categories_and_end_with_other() {
        let table = vec![
            Category { name: "Dining".into(), ..Default::default() },
            Category { name: "Other".into(), ..Default::default() },
            Category { name: "Old".into(), hidden: true, ..Default::default() },
        ];
        assert_eq!(names_of(&table, Vec::new), ["Dining", "Other"]);
        let used = || vec!["b".to_string(), "A".into(), "b".into(), "Other".into()];
        assert_eq!(names_of(&[], used), ["A", "b", "Other"]);
    }

    #[test]
    fn notes_count_rows() {
        assert_eq!(moved_note("Reordered", 1), "Reordered: 1 row moved");
        assert_eq!(moved_note("Merged", 1200), "Merged: 1,200 rows moved");
        assert_eq!(plural(1, "rule"), "1 rule");
        assert_eq!(plural(0, "row"), "0 rows");
    }

    #[test]
    fn replies_turn_into_json_or_words() {
        use anser_core::client::Response;
        let ok = Ok(Response { status: 200, body: br#"{"a":1}"#.to_vec() });
        assert_eq!(reply_json(ok).unwrap()["a"], 1);
        let bad = Ok(Response { status: 403, body: br#"{"error":"nope"}"#.to_vec() });
        assert_eq!(reply_json(bad).unwrap_err(), "nope");
        assert!(reply_json(Ok(Response { status: 401, body: vec![] })).unwrap_err().contains("signed in"));
        assert_eq!(reply_json(Err("offline".into())).unwrap_err(), "offline");
    }
}
