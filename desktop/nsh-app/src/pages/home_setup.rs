//! Settings › Home: the home setup (the `home` user setting): rent, mortgage
//! or none, the currency, the lease's dates and landlord text (rent), the
//! loan, its payments, the home's value, overpayments and rate changes
//! (mortgage), and the one-off costs (a deposit, an agency fee, stamp duty,
//! a legal fee). Spending's Home tab reads it (`anser_core::home`).
//!
//! The landlord's (or lender's) text is not a second matcher: on save it
//! becomes a rule (text -> Rent or Mortgage) through the categories API,
//! unless a rule with that text exists already; the sync that follows brings
//! the rule into the local copy.
//!
//! Ported from desktop/app/src/pages/home_setup.rs. Changed:
//! - fields are plain signals read by their own inputs, so typing never
//!   redraws the form (no entity-per-input bookkeeping, no ledger memo);
//! - the "suggested: why" captions and the "Use suggestions" button follow
//!   what is typed (they vanish once a field is filled), where the GPUI
//!   form recomputed them only when something else redrew it;
//! - the empty fields show the suggestion as their placeholder at every
//!   redraw, so there is no "placeholders_for" bookkeeping;
//! - overpayments, rate changes and one-off costs are one `Line` list type
//!   instead of two row structs;
//! - the writes reuse sources::json_of; the rule's sync is the shell's.

use std::rc::Rc;

use anser_core::categories::{self as cats, RuleDraft};
use anser_core::home::{self, HomeSetup, OneOff, Suggestion, ONEOFF_KINDS};
use anser_core::mortgage::{self, Third};
use anser_core::user_settings;
use nsh_core::element::input;
use nsh_core::prelude::*;
use serde_json::{Value, json};

use super::settings::{choice, row};
use super::sources::json_of;
use crate::store::Store;
use crate::ui::{self, Btn, sp, ts};
use crate::{fmt, zoom::px};

/// One row of a list: an overpayment (date, amount), a rate change (from,
/// rate) or a one-off cost (kind, amount, paid, returned).
#[derive(Clone, PartialEq, Default)]
struct Line {
    kind: &'static str,
    a: String,
    b: String,
    c: String,
}

/// Which list a row belongs to.
#[derive(Clone, Copy, PartialEq)]
enum List {
    Overs,
    Changes,
    Costs,
}

/// The tab's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Home {
    /// "rent", "mortgage" or "none"
    mode: Signal<&'static str>,
    principal: Signal<String>,
    rate: Signal<String>,
    term: Signal<String>,
    start: Signal<String>,
    pay_day: Signal<String>,
    lender: Signal<String>,
    home_value: Signal<String>,
    home_value_date: Signal<String>,
    monthly: Signal<String>,
    currency: Signal<String>,
    lease_start: Signal<String>,
    lease_end: Signal<String>,
    landlord: Signal<String>,
    overs: Signal<Vec<Line>>,
    changes: Signal<Vec<Line>>,
    costs: Signal<Vec<Line>>,
    /// bumped when a list gains or loses a row (the rows redraw, typing doesn't)
    shape: Signal<u32>,
    /// the inputs took the saved setting once
    filled: Signal<bool>,
    busy: Signal<bool>,
    /// (ok, text)
    note: Signal<Option<(bool, String)>>,
    /// the last save didn't get through: the line says where it stands
    unsaved: Signal<bool>,
}

/// A field the suggestions can fill.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Target {
    Monthly,
    Currency,
    LeaseStart,
    LeaseEnd,
    Landlord,
    LoanStart,
    Lender,
    Principal,
    Rate,
    Term,
}

struct Fill {
    target: Target,
    value: String,
    why: String,
}

/// What "Use suggestions" would do: the empty fields with a suggestion, the
/// mode (only before anything is saved), and the cost rows (only while there
/// are none).
struct Plan {
    mode: Option<&'static str>,
    fills: Vec<Fill>,
    oneoffs: Vec<(OneOff, String)>,
}

impl Plan {
    fn is_empty(&self) -> bool {
        self.mode.is_none() && self.fills.is_empty() && self.oneoffs.is_empty()
    }

    fn why(&self, t: Target) -> Option<&str> {
        self.fills.iter().find(|f| f.target == t).map(|f| f.why.as_str())
    }
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "deposit" => "Deposit",
        "agency_fee" => "Agency fee",
        "legal_fee" => "Legal fee",
        _ => "Stamp duty",
    }
}

fn number(v: f64) -> String {
    format!("{v}")
}

/// A saved number as the field shows it: empty when unset.
fn num(v: f64) -> String {
    if v > 0. { number(v) } else { String::new() }
}

/// The one-off kinds each mode offers.
fn kinds_for(mode: &str) -> &'static [&'static str] {
    if mode == "mortgage" { &["stamp_duty", "legal_fee", "agency_fee"] } else { &["deposit", "agency_fee", "stamp_duty"] }
}

fn kind_of(s: &str) -> &'static str {
    ONEOFF_KINDS.iter().copied().find(|k| *k == s).unwrap_or("deposit")
}

fn cost_line(o: &OneOff) -> Line {
    Line { kind: kind_of(&o.kind), a: num(o.amount), b: o.date.clone().unwrap_or_default(), c: o.returned_on.clone().unwrap_or_default() }
}

impl Home {
    pub fn new() -> Self {
        Home {
            mode: signal("rent"),
            principal: signal(String::new()),
            rate: signal(String::new()),
            term: signal(String::new()),
            start: signal(String::new()),
            pay_day: signal(String::new()),
            lender: signal(String::new()),
            home_value: signal(String::new()),
            home_value_date: signal(String::new()),
            monthly: signal(String::new()),
            currency: signal(String::new()),
            lease_start: signal(String::new()),
            lease_end: signal(String::new()),
            landlord: signal(String::new()),
            overs: signal(Vec::new()),
            changes: signal(Vec::new()),
            costs: signal(Vec::new()),
            shape: signal(0),
            filled: signal(false),
            busy: signal(false),
            note: signal(None),
            unsaved: signal(false),
        }
    }

    fn singles(self) -> [Signal<String>; 13] {
        [self.principal, self.rate, self.term, self.start, self.pay_day, self.lender, self.home_value, self.home_value_date,
            self.monthly, self.currency, self.lease_start, self.lease_end, self.landlord]
    }

    /// Read every field (tracked): a reactive part calls it to follow typing.
    fn touch(self) {
        for s in self.singles() {
            let _ = s.get();
        }
        let _ = self.mode.get();
        let _ = self.shape.get();
    }

    fn text(s: Signal<String>) -> String {
        s.get_untracked().trim().to_string()
    }

    fn list(self, which: List) -> Signal<Vec<Line>> {
        match which {
            List::Overs => self.overs,
            List::Changes => self.changes,
            List::Costs => self.costs,
        }
    }

    fn reshape(self) {
        self.shape.update(|n| *n += 1);
    }

    /// Take the saved setting into the fields, once it is known.
    fn fill(self) {
        if self.filled.get_untracked() || !user_settings::server_side() {
            return;
        }
        self.filled.set(true);
        let Some(s) = super::spending_home::setup() else { return };
        self.mode.set(match s.mode.as_str() {
            "none" => "none",
            "mortgage" => "mortgage",
            _ => "rent",
        });
        let m = &s.mortgage;
        self.principal.set(num(m.principal));
        self.rate.set(if m.principal > 0. { number(m.annual_rate_pct) } else { String::new() });
        self.term.set(if m.term_months > 0 { m.term_months.to_string() } else { String::new() });
        self.start.set(m.start.clone().unwrap_or_default());
        self.pay_day.set(m.payment_day.map(|d| d.to_string()).unwrap_or_default());
        self.lender.set(m.lender_match.clone().unwrap_or_default());
        self.home_value.set(m.home_value.map(num).unwrap_or_default());
        self.home_value_date.set(m.home_value_date.clone().unwrap_or_default());
        self.overs.set(m.overpayments.iter().map(|o| Line { a: o.date.clone().unwrap_or_default(), b: num(o.amount), ..Default::default() }).collect());
        self.changes.set(m.rate_changes.iter().map(|c| Line { a: c.from.clone().unwrap_or_default(), b: number(c.annual_rate_pct), ..Default::default() }).collect());
        self.monthly.set(num(s.rent.monthly));
        self.currency.set(s.currency.clone().unwrap_or_default());
        self.lease_start.set(s.rent.lease.start.clone().unwrap_or_default());
        self.lease_end.set(s.rent.lease.end.clone().unwrap_or_default());
        self.landlord.set(s.rent.landlord_match.clone().unwrap_or_default());
        self.costs.set(s.oneoffs.iter().map(cost_line).collect());
        self.reshape();
    }

    fn set_mode(self, mode: &'static str) {
        self.mode.set(mode);
        // a cost's kind must be one the mode offers
        let kinds = kinds_for(mode);
        self.costs.update(|v| v.iter_mut().filter(|r| !kinds.contains(&r.kind)).for_each(|r| r.kind = kinds[0]));
        self.reshape();
    }

    /// What the suggestions would fill in now.
    fn plan(self, sug: &Suggestion) -> Plan {
        let saved = super::spending_home::setup().is_some();
        let cur = self.mode.get_untracked();
        let mode = match (&sug.mode, saved) {
            (Some(m), false) if m.value != cur => Some(m.value),
            _ => None,
        };
        let eff = mode.unwrap_or(cur);
        let mut fills = Vec::new();
        let mut add = |target: Target, sig: Signal<String>, s: Option<(String, &str)>| {
            if let Some((value, why)) = s.filter(|_| Self::text(sig).is_empty()) {
                fills.push(Fill { target, value, why: why.to_string() });
            }
        };
        fn s(x: &Option<home::Suggested<String>>) -> Option<(String, &str)> {
            x.as_ref().map(|x| (x.value.clone(), x.why.as_str()))
        }
        if sug.mode.as_ref().is_some_and(|m| m.value == eff) {
            add(Target::Currency, self.currency, s(&sug.currency));
        }
        if eff == "rent" {
            add(Target::Monthly, self.monthly, sug.rent_monthly.as_ref().map(|m| (number(m.value), m.why.as_str())));
            add(Target::LeaseStart, self.lease_start, s(&sug.lease_start));
            add(Target::LeaseEnd, self.lease_end, s(&sug.lease_end));
            add(Target::Landlord, self.landlord, s(&sug.landlord));
        }
        if eff == "mortgage" {
            add(Target::LoanStart, self.start, s(&sug.mortgage_start));
            add(Target::Lender, self.lender, s(&sug.lender));
            // two of amount, rate and term and the payment give the third
            let typed = |i: Signal<String>| Self::text(i).replace([',', ' '], "").parse::<f64>().ok();
            let (p, r, n) = (typed(self.principal), typed(self.rate), typed(self.term).map(|n| n.round() as u32));
            if let Some(pay) = &sug.mortgage_payment {
                let why = format!("what a payment of {} a month implies", fmt::amount_in(&fmt::base_ccy(), pay.value));
                match mortgage::third(p, r, n, pay.value) {
                    Some(Third::Term(m)) => add(Target::Term, self.term, Some((m.to_string(), why.as_str()))),
                    Some(Third::Principal(v)) => add(Target::Principal, self.principal, Some((format!("{}", v.round()), why.as_str()))),
                    Some(Third::Rate(v)) => add(Target::Rate, self.rate, Some((number(v), why.as_str()))),
                    None => {}
                }
            }
        }
        let oneoffs = if self.costs.with_untracked(|c| c.is_empty()) {
            sug.oneoffs.iter().filter(|o| kinds_for(eff).contains(&o.value.kind.as_str())).map(|o| (o.value.clone(), o.why.clone())).collect()
        } else {
            Vec::new()
        };
        Plan { mode, fills, oneoffs }
    }

    fn signal_of(self, t: Target) -> Signal<String> {
        match t {
            Target::Monthly => self.monthly,
            Target::Currency => self.currency,
            Target::LeaseStart => self.lease_start,
            Target::LeaseEnd => self.lease_end,
            Target::Landlord => self.landlord,
            Target::LoanStart => self.start,
            Target::Lender => self.lender,
            Target::Principal => self.principal,
            Target::Rate => self.rate,
            Target::Term => self.term,
        }
    }

    /// "Use suggestions": every empty field with a suggestion takes it;
    /// typed values stay, and nothing is saved.
    fn use_suggestions(self, sug: &Suggestion) {
        let plan = self.plan(sug);
        if let Some(m) = plan.mode {
            self.set_mode(m);
        }
        for f in &plan.fills {
            self.signal_of(f.target).set(f.value.clone());
        }
        if !plan.oneoffs.is_empty() {
            self.costs.set(plan.oneoffs.iter().map(|(o, _)| cost_line(o)).collect());
            self.reshape();
        }
        self.note.set(Some((true, "Filled in from your transactions: check the values. Nothing is saved until you press Save.".into())));
    }

    /// The form as the setting's JSON, or what is wrong with it.
    fn build(self) -> Result<Value, String> {
        let opt = |s: String| if s.is_empty() { Value::Null } else { Value::String(s) };
        let number = |s: &str, what: &str| -> Result<f64, String> {
            let s = s.trim();
            if s.is_empty() {
                return Ok(0.);
            }
            s.replace([',', ' '], "").replace(&fmt::sym(), "").parse::<f64>().map_err(|_| format!("{what} must be a number"))
        };
        let n = |sig: Signal<String>, what: &str| number(&sig.get_untracked(), what);
        let mode = self.mode.get_untracked();
        let currency = Self::text(self.currency).to_uppercase();
        let mut v = json!({"mode": mode, "currency": if currency.is_empty() { fmt::base_ccy() } else { currency }});
        if mode == "rent" {
            v["rent"] = json!({
                "monthly": n(self.monthly, "The monthly rent")?,
                "landlord_match": Self::text(self.landlord),
                "lease": {"start": opt(Self::text(self.lease_start)), "end": opt(Self::text(self.lease_end))},
            });
        }
        if mode == "mortgage" {
            let day = Self::text(self.pay_day);
            let value = Self::text(self.home_value);
            let mut overs = Vec::new();
            for l in self.overs.get_untracked() {
                overs.push(json!({"date": opt(l.a.trim().to_string()), "amount": number(&l.b, "An overpayment")?}));
            }
            let mut changes = Vec::new();
            for l in self.changes.get_untracked() {
                changes.push(json!({"from": opt(l.a.trim().to_string()), "annual_rate_pct": number(&l.b, "A rate change")?}));
            }
            v["mortgage"] = json!({
                "principal": n(self.principal, "The amount borrowed")?,
                "annual_rate_pct": n(self.rate, "The rate")?,
                "term_months": n(self.term, "The term")?.round() as u32,
                "start": opt(Self::text(self.start)),
                "payment_day": if day.is_empty() { Value::Null } else { json!(day.parse::<u32>().map_err(|_| "The payment day must be a number from 1 to 28".to_string())?) },
                "lender_match": Self::text(self.lender),
                "home_value": if value.is_empty() { Value::Null } else { json!(n(self.home_value, "The home value")?) },
                "home_value_date": opt(Self::text(self.home_value_date)),
                "overpayments": overs,
                "rate_changes": changes,
            });
        }
        let mut one = Vec::new();
        for l in self.costs.get_untracked() {
            one.push(json!({
                "kind": l.kind,
                "amount": number(&l.a, "A cost's amount")?,
                "date": opt(l.b.trim().to_string()),
                "returned_on": opt(l.c.trim().to_string()),
            }));
        }
        v["oneoffs"] = Value::Array(one);
        // reject what the server would, before sending
        HomeSetup::check(&v)?;
        Ok(v)
    }

    fn save(self, store: &Rc<Store>, changed: Rc<dyn Fn()>) {
        if self.busy.get_untracked() {
            return;
        }
        let v = match self.build() {
            Ok(v) => v,
            Err(e) => {
                self.note.set(Some((false, e)));
                return;
            }
        };
        let plan = match self.mode.get_untracked() {
            "rent" => rule_plan(store, &Self::text(self.landlord), "Rent"),
            "mortgage" => rule_plan(store, &Self::text(self.lender), "Mortgage"),
            _ => None,
        };
        let Some(write) = user_settings::put(home::SETTING_KEY, v) else {
            self.note.set(Some((false, "This server keeps no settings (it is older than the Home setup): update it first.".into())));
            return;
        };
        self.busy.set(true);
        self.note.set(None);
        self.unsaved.set(false);
        ui::task(async move {
            let saved = json_of(write.await);
            if saved.is_err() {
                // the line under the button says why, with Retry
                self.busy.set(false);
                self.unsaved.set(true);
                return;
            }
            let mut rule_made = false;
            let outcome = match (saved, plan) {
                (Err(e), _) => Err(e),
                (Ok(_), None) => Ok("Saved to the server.".to_string()),
                (Ok(_), Some((create, draft))) => {
                    let made = match create {
                        Some(body) => json_of(cats::create_category(body).await).map(|_| ()),
                        None => Ok(()),
                    };
                    match made.and(json_of(cats::create_rule(&draft).await)) {
                        Ok(_) => {
                            rule_made = true;
                            Ok(format!("Saved, and created a rule: rows matching \u{201c}{}\u{201d} are {}.", draft.pattern, draft.category))
                        }
                        Err(e) => Err(format!("Saved, but the rule wasn't created: {e}")),
                    }
                }
            };
            self.busy.set(false);
            self.note.set(Some(match outcome {
                Ok(t) => (true, t),
                Err(e) => (false, e),
            }));
            if rule_made {
                changed();
            }
        });
    }

    fn add(self, which: List) {
        let line = match which {
            List::Costs => {
                // the first one is the deposit, the usual start
                let kinds = kinds_for(self.mode.get_untracked());
                let have = self.costs.get_untracked();
                Line { kind: kinds.iter().copied().find(|k| !have.iter().any(|r| r.kind == *k)).unwrap_or(kinds[0]), ..Default::default() }
            }
            _ => Line::default(),
        };
        self.list(which).update(|v| v.push(line));
        self.reshape();
    }

    fn remove(self, which: List, i: usize) {
        self.list(which).update(|v| if i < v.len() { v.remove(i); });
        self.reshape();
    }
}

impl Default for Home {
    fn default() -> Self {
        Self::new()
    }
}

/// The rule the landlord's text needs, and the Rent category first when the
/// ledger has none: None when there is no text or a rule has it.
fn rule_plan(store: &Store, text: &str, category: &str) -> Option<(Option<Value>, RuleDraft)> {
    let text = text.trim();
    let ledger = &store.ledger;
    if text.is_empty() || ledger.rules.iter().any(|r| r.pattern.trim().eq_ignore_ascii_case(text)) {
        return None;
    }
    // every category counts, hidden ones too: a create would be refused
    let create = home::create_if_missing(category, ledger.categories.iter().map(|c| c.name.as_str()).chain(ledger.entries.iter().map(|e| e.category.as_str())));
    Some((create, RuleDraft { pattern: text.to_string(), direction: Some("out".into()), category: category.into(), ..Default::default() }))
}

/// An input bound to a getter and a setter (a signal, or a row's cell);
/// `amount`: money, shown as dots in privacy mode.
fn bound(amount: bool, ph: String, get: impl Fn() -> String + 'static, set: impl Fn(String) + 'static) -> View {
    view().h(px(30.0)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(nsh_base::theme().input)
        .child(input().w_full().text_size(px(ts::BODY)).placeholder(ph).masked(amount && fmt::private())
            .value(move || get())
            .on_change(move |v: &str| set(v.to_owned())))
}

/// A small caption over an input.
fn labelled(label: &str, w: f32, inner: View) -> View {
    view().flex_1().min_w(px(w)).gap(px(2.0)).child(ui::caption(label.to_owned())).child(inner)
}

fn sig_field(label: &str, w: f32, sig: Signal<String>, ph: impl Into<String>) -> View {
    labelled(label, w, bound(false, ph.into(), move || sig.get(), move |v| sig.set(v)))
}

fn amount_field(label: &str, w: f32, sig: Signal<String>, ph: impl Into<String>) -> View {
    labelled(label, w, bound(true, ph.into(), move || sig.get(), move |v| sig.set(v)))
}

/// A list row's cell.
fn cell(label: &str, w: f32, h: Home, which: List, i: usize, col: u8, ph: &str) -> View {
    let list = h.list(which);
    let get = move || list.with(|v| v.get(i).map(|l| match col { 0 => l.a.clone(), 1 => l.b.clone(), _ => l.c.clone() }).unwrap_or_default());
    let set = move |s: String| list.update(|v| if let Some(l) = v.get_mut(i) {
        match col { 0 => l.a = s, 1 => l.b = s, _ => l.c = s }
    });
    // a one-off cost's amount, an overpayment's (a rate change's is a rate)
    let amount = matches!((which, col), (List::Costs, 0) | (List::Overs, 1));
    labelled(label, w, bound(amount, ph.to_string(), get, set))
}

pub fn render(h: Home, store: &Rc<Store>, changed: Rc<dyn Fn()>) -> View {
    h.fill();
    let sug = Rc::new(anser_core::home::suggest(&store.ledger, &crate::store::today().format("%Y-%m-%d").to_string()));
    let store = store.clone();
    let (retry_store, retry_changed) = (store.clone(), changed.clone());
    let body = dynamic(move || {
        let (mode, _, busy, note) = (h.mode.get(), h.shape.get(), h.busy.get(), h.note.get());
        let unsaved = h.unsaved.get() && !busy;
        let sug = sug.clone();
        let rent = mode == "rent";
        let mortgage = mode == "mortgage";
        let saved = super::spending_home::setup().is_some();

        // "suggested: why", gone once the field has a value
        let hint = {
            let sug = sug.clone();
            move |t: Target| {
                let sug = sug.clone();
                dynamic(move || {
                    h.touch();
                    h.plan(&sug).why(t).map(|w| ui::caption_wrap(format!("suggested: {w}")))
                })
            }
        };
        // the empty fields show the suggestion as their placeholder
        let ph = |x: &Option<home::Suggested<String>>, default: &str| x.as_ref().map(|x| x.value.clone()).unwrap_or_else(|| default.to_string());

        let use_button = {
            let sug = sug.clone();
            dynamic(move || {
                h.touch();
                let plan = h.plan(&sug);
                let sug = sug.clone();
                (!plan.is_empty()).then(|| view().flex_row().flex_wrap().items_center().gap(px(8.0))
                    .child(ui::button("Use suggestions", Some("star"), Btn::Outline, move || h.use_suggestions(&sug)))
                    .child(ui::caption_wrap("fills the empty fields from your transactions; nothing is saved until Save").flex_1().min_w(px(200.0))))
            })
        };
        let mode_hint = (!saved).then(|| sug.mode.as_ref().map(|m| m.why.clone())).flatten().map(ui::caption_wrap);

        let modes = view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(ui::segmented(&[("Rent", "rent"), ("Mortgage", "mortgage"), ("None", "none")], mode, move |m| h.set_mode(m)))
            .child(ui::caption(match mode {
                "rent" => "pay rent for my home",
                "mortgage" => "pay a mortgage on my home",
                _ => "have no rent or mortgage to track (I own outright, or live free)",
            }))
            .children(mode_hint);

        let mut card = ui::card().gap(px(4.0))
            .child(row("Mode", modes))
            .child(row("Currency", view().gap(px(4.0))
                .child(view().w(px(90.0)).child(bound(false, ph(&sug.currency, &fmt::base_ccy()), move || h.currency.get(), move |v| h.currency.set(v))))
                .child(hint(Target::Currency))));

        if rent {
            let rule = move |what: &'static str| dynamic(move || {
                let t = Home::text(if what == "Rent" { h.landlord } else { h.lender });
                ui::caption_wrap(if t.is_empty() {
                    format!("Optional. Creates a rule: money-out rows matching this text are {what}.")
                } else {
                    format!("Creates a rule: money-out rows matching \u{201c}{t}\u{201d} are {what}.")
                })
            });
            card = card
                .child(row("Monthly rent", view().gap(px(4.0))
                    .child(view().max_w(px(220.0)).child(bound(true, sug.rent_monthly.as_ref().map(|m| fmt::held(number(m.value))).unwrap_or_else(|| "e.g. 1250".into()), move || h.monthly.get(), move |v| h.monthly.set(v))))
                    .child(hint(Target::Monthly))))
                .child(row("Lease", view().gap(px(4.0))
                    .child(view().flex_row().flex_wrap().gap(px(8.0))
                        .child(sig_field("Start", 130.0, h.lease_start, ph(&sug.lease_start, "YYYY-MM-DD")))
                        .child(sig_field("End", 130.0, h.lease_end, ph(&sug.lease_end, "YYYY-MM-DD"))))
                    .child(hint(Target::LeaseStart)).child(hint(Target::LeaseEnd))))
                .child(row("Landlord", view().gap(px(4.0))
                    .child(bound(false, ph(&sug.landlord, "Text on the landlord's payments"), move || h.landlord.get(), move |v| h.landlord.set(v)))
                    .child(hint(Target::Landlord))
                    .child(rule("Rent"))));
        }
        if mortgage {
            let list = |title: &'static str, note: &'static str, which: List, w: (&'static str, &'static str, &'static str)| {
                let n = h.list(which).with_untracked(|v| v.len());
                view().gap(px(4.0)).pt(px(8.0)).border_t(px(1.0)).border_color(nsh_base::theme().border)
                    .child(ui::eyebrow(title)).child(ui::caption_wrap(note))
                    .children((0..n).map(|i| view().flex_row().flex_wrap().items_end().gap(px(8.0))
                        .child(cell(w.0, 130.0, h, which, i, 0, "YYYY-MM-DD"))
                        .child(cell(w.1, 100.0, h, which, i, 1, w.2))
                        .child(ui::button("", Some("x"), Btn::Ghost, move || h.remove(which, i)))))
                    .child(view().flex_row().child(ui::button("Add", Some("plus"), Btn::Outline, move || h.add(which))))
            };
            card = card
                .child(row("Loan", view().gap(px(4.0))
                    .child(view().flex_row().flex_wrap().gap(px(8.0))
                        .child(amount_field("Borrowed", 110.0, h.principal, "Amount borrowed"))
                        .child(sig_field("Rate % a year", 90.0, h.rate, "Yearly rate, %"))
                        .child(sig_field("Term, months", 90.0, h.term, "e.g. 300")))
                    .child(hint(Target::Principal)).child(hint(Target::Rate)).child(hint(Target::Term))))
                .child(row("Payments", view().gap(px(4.0))
                    .child(view().flex_row().flex_wrap().gap(px(8.0))
                        .child(sig_field("Loan start", 130.0, h.start, ph(&sug.mortgage_start, "YYYY-MM-DD")))
                        .child(sig_field("Payment day", 90.0, h.pay_day, "1-28, optional")))
                    .child(hint(Target::LoanStart))))
                .child(row("Home value", view().flex_row().flex_wrap().gap(px(8.0))
                    .child(amount_field("Value", 110.0, h.home_value, "Optional"))
                    .child(sig_field("As of", 130.0, h.home_value_date, "YYYY-MM-DD"))))
                .child(row("Lender", view().gap(px(4.0))
                    .child(bound(false, ph(&sug.lender, "Text on the lender's payments"), move || h.lender.get(), move |v| h.lender.set(v)))
                    .child(hint(Target::Lender))
                    .child(dynamic(move || {
                        let t = Home::text(h.lender);
                        ui::caption_wrap(if t.is_empty() {
                            "Optional. Creates a rule: money-out rows matching this text are Mortgage.".to_string()
                        } else {
                            format!("Creates a rule: money-out rows matching \u{201c}{t}\u{201d} are Mortgage.")
                        })
                    }))))
                .child(list("Overpayments", "Extra principal you paid: it shortens the term and keeps the payment.", List::Overs, ("Date", "Amount", "Amount")))
                .child(list("Rate changes", "From that date the new yearly rate applies and the payment is recomputed for the rest.", List::Changes, ("From", "Rate % a year", "Yearly rate, %")));
        }

        // the one-off costs
        let costs = h.costs.get_untracked();
        let rows = costs.iter().enumerate().map(|(i, l)| {
            let kinds = kinds_for(mode).iter().copied().map(move |k| {
                choice(kind_label(k), l.kind == k, move || {
                    h.costs.update(|v| if let Some(r) = v.get_mut(i) { r.kind = k });
                    h.reshape();
                })
            });
            view().gap(px(4.0)).py(px(8.0)).border_t(px(1.0)).border_color(nsh_base::theme().border)
                .child(view().flex_row().flex_wrap().items_center().justify_between().gap(px(8.0))
                    .child(view().flex_row().p(px(2.0)).gap(px(2.0)).rounded(ui::r(7.0)).border_1().border_color(nsh_base::theme().border).children(kinds))
                    .child(ui::button("Remove", Some("x"), Btn::Ghost, move || h.remove(List::Costs, i))))
                .child(view().flex_row().flex_wrap().gap(px(8.0))
                    .child(cell("Amount", 90.0, h, List::Costs, i, 0, "Amount"))
                    .child(cell("Paid on", 130.0, h, List::Costs, i, 1, "YYYY-MM-DD"))
                    .when(l.kind == "deposit", |d| d.child(cell("Returned on", 130.0, h, List::Costs, i, 2, "YYYY-MM-DD"))))
        }).collect::<Vec<_>>();
        let cost_hints = dynamic({
            let sug = sug.clone();
            move || {
                h.touch();
                let plan = h.plan(&sug);
                (!plan.oneoffs.is_empty()).then(|| view().gap(px(2.0))
                    .child(ui::caption("From your Deposit, Agency fee and Stamp duty rows:"))
                    .children(plan.oneoffs.iter().map(|(o, why)| ui::caption_wrap(format!("{} {} ({why})", kind_label(&o.kind), fmt::held(number(o.amount)))))))
            }
        });
        let store = store.clone();
        let changed = changed.clone();
        card = card
            .child(view().pt(px(8.0)).child(ui::eyebrow(if mortgage { "What buying cost" } else { "What moving in cost" })))
            .when(!mortgage, |d| d.child(ui::caption_wrap("A deposit's returned date also closes it under Owed to you. Leave it empty while you still hold it.")))
            .children(rows)
            .child(cost_hints)
            .child(view().flex_row().child(ui::button("Add a cost", Some("plus"), Btn::Outline, move || h.add(List::Costs))))
            .child(view().flex_row().flex_wrap().items_center().gap(px(8.0)).pt(px(8.0))
                .child(ui::button(if busy { "Saving…" } else { "Save" }, None, Btn::Primary, move || h.save(&store, changed.clone())))
                .when_some(note, |d, (ok, t)| d.child(ui::caption_wrap(t).text_color(if ok { ui::money_in() } else { ui::money_out() })))
                .when(unsaved, |d| {
                    // Retry is Save again, so the rule is made too
                    let (store, changed) = (retry_store.clone(), retry_changed.clone());
                    d.child(crate::saving::line(home::SETTING_KEY, Some(String::new()), Some(Rc::new(move || h.save(&store, changed.clone())))))
                }));

        view().gap(px(sp::M)).max_w(px(760.0))
            .child(ui::section("Home", "rent or mortgage, and what moving in cost"))
            .child(use_button)
            .child(card)
    });
    view().child(body)
}

#[cfg(test)]
mod tests {
    use super::{kind_label, kind_of, kinds_for, ONEOFF_KINDS};

    #[test]
    fn kinds_have_labels() {
        assert_eq!(ONEOFF_KINDS.map(kind_label), ["Deposit", "Agency fee", "Stamp duty", "Legal fee"]);
        assert_eq!(kind_of("stamp_duty"), "stamp_duty");
        assert_eq!(kind_of("bribe"), "deposit");
        assert!(kinds_for("mortgage").iter().all(|k| ONEOFF_KINDS.contains(k)));
        assert!(kinds_for("rent").iter().all(|k| ONEOFF_KINDS.contains(k)));
    }
}
