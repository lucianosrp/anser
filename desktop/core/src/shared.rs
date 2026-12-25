//! Shared expenses as a client has them: the groups of the bundle's `shared`
//! section (led's own entries, `anser_engine::shared::page`), what follows from
//! them (who is owed what, who pays whom, what a month came to), and the form
//! that adds or changes one.
//!
//! Amounts are whole units (cents, yen). led does the sums that count, a rate
//! and each one's part, when an entry is saved; the same rules are here to
//! show them while it is typed (led's core/src/money.rs).

use std::collections::{BTreeMap, BTreeSet};

use chrono::{Datelike, Months, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::Bundle;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Member {
    pub id: String,
    pub name: String,
    /// left the group, still in what they were part of
    #[serde(default)]
    pub gone: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Split {
    /// equal, shares (weights), exact (whole units of the entry's currency)
    pub mode: String,
    #[serde(default)]
    pub of: BTreeMap<String, f64>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct Repeat {
    pub every: String,
    pub next: String,
    #[serde(default)]
    pub on: u8,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Entry {
    pub id: String,
    /// expense, income, payment
    pub kind: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub note: String,
    pub amount: i64,
    pub currency: String,
    /// YYYY-MM-DD
    pub date: String,
    /// who paid
    pub by: String,
    pub split: Split,
    /// set by hand: how many of the group's currency one of `currency` was
    #[serde(default)]
    pub rate: Option<f64>,
    /// in the group's currency
    pub total: i64,
    /// each one's part of `total`
    pub owed: BTreeMap<String, i64>,
    #[serde(default)]
    pub added_by: String,
    #[serde(default)]
    pub added_at: i64,
    #[serde(default)]
    pub changed_by: Option<String>,
    /// the series added it, nobody typed it
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub repeat: Option<Repeat>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub emoji: String,
    pub currency: String,
    /// which member this person is
    pub me: String,
    #[serde(default)]
    pub url: String,
    /// why led can't read the Tricount it follows
    #[serde(default)]
    pub trouble: Option<String>,
    pub members: Vec<Member>,
    /// how it is usually split: shares by member
    #[serde(default)]
    pub usual: Option<BTreeMap<String, f64>>,
    /// newest first
    #[serde(skip)]
    pub entries: Vec<Entry>,
}

/// The groups in the bundle, the one that changed last first. An entry that
/// isn't understood (a newer led's) is left out, not the group.
pub fn groups(b: &Bundle) -> Vec<Group> {
    b.at(&["shared", "groups"]).as_array().into_iter().flatten().filter_map(group).collect()
}

fn group(v: &Value) -> Option<Group> {
    let mut g = Group::deserialize(v).ok()?;
    g.entries = v["entries"].as_array().into_iter().flatten().filter_map(|e| Entry::deserialize(e).ok()).collect();
    Some(g)
}

impl Entry {
    fn sign(&self) -> i64 {
        if self.kind == "income" { -1 } else { 1 }
    }

    /// What it does to `who`'s balance.
    pub fn effect(&self, who: &str) -> i64 {
        let paid = if self.by == who { self.total } else { 0 };
        self.sign() * (paid - self.owed.get(who).copied().unwrap_or(0))
    }

    /// Who a payment went to.
    pub fn to(&self) -> Option<&str> {
        (self.kind == "payment").then(|| self.owed.keys().next().map(String::as_str)).flatten()
    }

    /// What it adds to the spending, and `who`'s part of that. Paying each
    /// other back isn't spending; money that came in takes from it.
    pub fn spent(&self, who: &str) -> (i64, i64) {
        if self.kind == "payment" {
            return (0, 0);
        }
        (self.sign() * self.total, self.sign() * self.owed.get(who).copied().unwrap_or(0))
    }

    /// When it was put in, if that was days after its own: the balance moved
    /// then.
    pub fn late(&self) -> Option<NaiveDate> {
        let added = chrono::DateTime::from_timestamp(self.added_at, 0)?.date_naive();
        (added - day(&self.date)? > chrono::Duration::days(3)).then_some(added)
    }

    /// Its title, or what it is.
    pub fn title(&self) -> &str {
        match (self.title.trim(), self.kind.as_str()) {
            ("", "payment") => "Payment",
            ("", "income") => "Money in",
            ("", _) => "Expense",
            (t, _) => t,
        }
    }
}

/// A day as entries have it.
pub fn day(s: &str) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()
}

/// What a month came to in a group.
#[derive(Clone, Debug, PartialEq)]
pub struct Month {
    /// 2026-12
    pub ym: String,
    /// spent by the group, and this person's part
    pub total: i64,
    pub mine: i64,
    /// this person's balance at its end
    pub balance: i64,
}

/// One payment that settles a debt.
#[derive(Clone, Debug, PartialEq)]
pub struct Pay {
    pub from: String,
    pub to: String,
    pub amount: i64,
}

impl Group {
    pub fn name_of<'a>(&'a self, who: &str) -> &'a str {
        self.members.iter().find(|m| m.id == who).map_or("Someone", |m| m.name.as_str())
    }

    /// Their name, or "You".
    pub fn you<'a>(&'a self, who: &str) -> &'a str {
        if who == self.me { "You" } else { self.name_of(who) }
    }

    /// Everyone still in it.
    pub fn here(&self) -> impl Iterator<Item = &Member> {
        self.members.iter().filter(|m| !m.gone)
    }

    /// Each member's balance, in the group's order: what they are owed (they
    /// owe: negative).
    pub fn nets(&self) -> Vec<(String, i64)> {
        self.members.iter().map(|m| (m.id.clone(), self.entries.iter().map(|e| e.effect(&m.id)).sum())).collect()
    }

    /// What this person is owed.
    pub fn balance(&self) -> i64 {
        self.entries.iter().map(|e| e.effect(&self.me)).sum()
    }

    /// Every month from the first entry to this one (or the last entry's, when
    /// that is later).
    pub fn months(&self, today: NaiveDate) -> Vec<Month> {
        let mut by: BTreeMap<&str, (i64, i64, i64)> = BTreeMap::new();
        for e in &self.entries {
            let Some(ym) = e.date.get(..7) else { continue };
            let (m, (total, mine)) = (by.entry(ym).or_default(), e.spent(&self.me));
            *m = (m.0 + total, m.1 + mine, m.2 + e.effect(&self.me));
        }
        let first = |ym: &str| day(&format!("{ym}-01"));
        let (Some(from), Some(last)) = (by.keys().next().and_then(|m| first(m)), by.keys().next_back().and_then(|m| first(m))) else { return vec![] };
        let until = last.max(today.with_day(1).unwrap_or(today));
        let mut balance = 0;
        // a year typed wrong isn't worth twenty thousand empty months
        let from = from.max(until - Months::new(12 * 50));
        std::iter::successors(Some(from), |d| d.checked_add_months(Months::new(1))).take_while(|d| *d <= until).map(|d| {
            let ym = d.format("%Y-%m").to_string();
            let (total, mine, moved) = by.get(ym.as_str()).copied().unwrap_or_default();
            balance += moved;
            Month { ym, total, mine, balance }
        }).collect()
    }

    /// Whether `e` has every word of `query` somewhere: its title, its note, a
    /// name, an amount, its day.
    pub fn finds(&self, e: &Entry, query: &str) -> bool {
        let to = e.to().map(|t| self.name_of(t)).unwrap_or("");
        let day = day(&e.date).map(|d| d.format("%B %Y %Y-%m-%d").to_string()).unwrap_or_default();
        let text = format!("{} {} {} {to} {} {} {} {day}", e.title(), e.note, self.name_of(&e.by),
            plain(e.amount, &e.currency), plain(e.total, &self.currency), e.currency).to_lowercase();
        // 1,250 is typed for 1250
        query.to_lowercase().split_whitespace().all(|w| text.contains(w) || (w.contains(',') && text.contains(&w.replace(',', ""))))
    }
}

/// The fewest sensible payments that bring everyone to zero: equal debts
/// first, then the largest with the largest.
pub fn settle(nets: &[(String, i64)]) -> Vec<Pay> {
    let mut get: Vec<(&str, i64)> = nets.iter().filter(|n| n.1 > 0).map(|(m, v)| (m.as_str(), *v)).collect();
    let mut owe: Vec<(&str, i64)> = nets.iter().filter(|n| n.1 < 0).map(|(m, v)| (m.as_str(), -v)).collect();
    let mut out = Vec::new();
    let mut pay = |o: &mut (&str, i64), g: &mut (&str, i64)| {
        let amount = o.1.min(g.1);
        if amount > 0 {
            out.push(Pay { from: o.0.into(), to: g.0.into(), amount });
        }
        o.1 -= amount;
        g.1 -= amount;
    };
    for o in &mut owe {
        if let Some(g) = get.iter_mut().find(|g| g.1 == o.1) {
            pay(o, g);
        }
    }
    loop {
        owe.sort_by_key(|x| std::cmp::Reverse(x.1));
        get.sort_by_key(|x| std::cmp::Reverse(x.1));
        match (owe.first_mut(), get.first_mut()) {
            (Some(o), Some(g)) if o.1 > 0 && g.1 > 0 => pay(o, g),
            _ => return out,
        }
    }
}

// ---------- money ----------

/// What the currency list offers, after the group's own ones.
pub const CURRENCIES: [&str; 34] = [
    "EUR", "USD", "GBP", "HKD", "JPY", "CNY", "TWD", "KRW", "SGD", "THB", "AUD", "NZD", "CAD", "CHF", "SEK", "NOK", "DKK", "ISK", "PLN", "CZK", "HUF", "RON", "TRY",
    "AED", "ILS", "INR", "IDR", "MYR", "PHP", "VND", "MOP", "ZAR", "BRL", "MXN",
];

/// The most an entry can be.
const MOST: i64 = 10_000_000_000_000;

/// Decimals a currency has.
pub fn digits(ccy: &str) -> u32 {
    match ccy {
        "BIF" | "CLP" | "DJF" | "GNF" | "ISK" | "JPY" | "KMF" | "KRW" | "PYG" | "RWF" | "UGX" | "VND" | "VUV" | "XAF" | "XOF" | "XPF" => 0,
        "BHD" | "IQD" | "JOD" | "KWD" | "LYD" | "OMR" | "TND" => 3,
        _ => 2,
    }
}

/// Whole units as an amount.
pub fn money(units: i64, ccy: &str) -> f64 {
    units as f64 / 10f64.powi(digits(ccy) as i32)
}

/// An amount as it is typed: "12.50", "18700", "1200" (yen).
pub fn plain(units: i64, ccy: &str) -> String {
    let d = digits(ccy) as usize;
    let unit = 10i64.pow(d as u32);
    if d == 0 || units % unit == 0 { (units / unit).to_string() } else { format!("{}.{:0d$}", units / unit, (units % unit).abs()) }
}

/// What someone typed, in whole units: 12.5, 1,234.50, 1.234,50, 1 234. None
/// when it isn't a positive amount.
pub fn typed(text: &str, ccy: &str) -> Option<i64> {
    let d = digits(ccy);
    let mut s: String = text.chars().filter(|c| !c.is_whitespace() && *c != '\'').collect();
    if s.is_empty() || !s.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') || !s.chars().any(|c| c.is_ascii_digit()) {
        return None;
    }
    if let Some(i) = s.rfind(['.', ',']) {
        let (head, mark, tail) = (&s[..i], &s[i..=i], &s[i + 1..]);
        // the last mark is a decimal one unless it repeats, or three digits follow it
        let thousands = head.contains(mark) || (tail.len() == 3 && d != 3 && i > 0 && head.chars().any(|c| c != '0'));
        let bare = |s: &str| s.replace(['.', ','], "");
        s = if thousands { bare(&s) } else { format!("{}.{tail}", bare(head)) };
    }
    let units = (s.parse::<f64>().ok()? * 10f64.powi(d as i32)).round();
    (units >= 1. && units <= MOST as f64).then_some(units as i64)
}

/// An amount in another currency. `rate`: how many `to` one `from` buys.
pub fn convert(amount: i64, rate: f64, from: &str, to: &str) -> i64 {
    (amount as f64 * rate * 10f64.powi(digits(to) as i32) / 10f64.powi(digits(from) as i32)).round() as i64
}

/// Share `total` out by weight. Always adds up to it: the units left after
/// rounding down go to the largest remainders, earlier ones first.
fn allocate(total: i64, weights: &[i64]) -> Vec<i64> {
    let sum: i128 = weights.iter().map(|w| i128::from(*w)).sum();
    if sum <= 0 {
        return vec![0; weights.len()];
    }
    let shares: Vec<i128> = weights.iter().map(|w| i128::from(total) * i128::from(*w)).collect();
    let mut out: Vec<i64> = shares.iter().map(|x| (x / sum) as i64).collect();
    let mut order: Vec<usize> = (0..out.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse(shares[*i] % sum));
    let left = total - out.iter().sum::<i64>();
    for i in order.into_iter().take(left.max(0) as usize) {
        out[i] += 1;
    }
    out
}

// ---------- the form ----------

/// An id for a new entry (led takes 4 to 40 letters, digits, - and _), made
/// from the time, so no two devices make the same one.
pub fn new_id(g: &Group, ms: i64) -> String {
    static NTH: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let me: String = g.me.chars().filter(char::is_ascii_alphanumeric).take(8).collect();
    format!("a{ms:x}-{me}-{:x}", NTH.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    /// the group's usual shares
    Usual,
    #[default]
    Equal,
    Shares,
    Exact,
}

/// What repeats, and how it is said.
pub const EVERY: [(&str, &str); 4] = [("week", "every week"), ("fortnight", "every 2 weeks"), ("month", "every month"), ("year", "every year")];

pub fn every(key: &str) -> Option<&'static str> {
    EVERY.iter().find(|e| e.0 == key).map(|e| e.1)
}

/// The form of an entry, as typed and picked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Form {
    /// the same when it is sent again, so it can't be added twice
    pub id: String,
    pub kind: String,
    pub title: String,
    pub note: String,
    pub amount: String,
    pub currency: String,
    pub date: String,
    pub by: String,
    /// a payment's other end
    pub to: String,
    pub mode: Mode,
    /// who it is for
    pub on: BTreeSet<String>,
    /// what was typed for each: shares, or amounts
    pub parts: BTreeMap<String, String>,
    /// what the bank charged, in the group's currency; empty: the day's rate
    pub charged: String,
    pub every: Option<String>,
    /// the entry it changes
    pub was: Option<Entry>,
}

impl Form {
    /// A new expense: this person paid, split as usual.
    pub fn new(g: &Group, id: String, today: NaiveDate) -> Form {
        let usual = g.usual.as_ref().filter(|u| u.keys().all(|m| g.here().any(|h| h.id == *m)));
        // on a trip the next one is in the same currency too
        let mine = g.entries.iter().filter(|e| e.added_by == g.me && e.kind != "payment").max_by_key(|e| e.added_at);
        Form {
            id,
            kind: "expense".into(),
            currency: mine.map_or(&g.currency, |e| &e.currency).clone(),
            date: today.to_string(),
            by: g.me.clone(),
            to: g.here().find(|m| m.id != g.me).map(|m| m.id.clone()).unwrap_or_default(),
            mode: if usual.is_some() { Mode::Usual } else { Mode::Equal },
            on: usual.map_or_else(|| g.here().map(|m| m.id.clone()).collect(), |u| u.keys().cloned().collect()),
            ..Form::default()
        }
    }

    /// `p`, paid today.
    pub fn paying(g: &Group, id: String, today: NaiveDate, p: &Pay) -> Form {
        Form { kind: "payment".into(), amount: plain(p.amount, &g.currency), currency: g.currency.clone(), by: p.from.clone(), to: p.to.clone(), ..Form::new(g, id, today) }
    }

    /// To change `e`.
    pub fn of(g: &Group, e: &Entry) -> Form {
        let mode = match e.split.mode.as_str() {
            "shares" if g.usual.as_ref() == Some(&e.split.of) => Mode::Usual,
            "shares" => Mode::Shares,
            "exact" => Mode::Exact,
            _ => Mode::Equal,
        };
        let parts = e.split.of.iter().map(|(m, v)| (m.clone(), if mode == Mode::Exact { plain(*v as i64, &e.currency) } else { v.to_string() }));
        Form {
            id: e.id.clone(),
            kind: e.kind.clone(),
            title: e.title.clone(),
            note: e.note.clone(),
            amount: plain(e.amount, &e.currency),
            currency: e.currency.clone(),
            date: e.date.clone(),
            by: e.by.clone(),
            to: e.to().unwrap_or_default().to_owned(),
            mode,
            on: e.split.of.keys().cloned().collect(),
            parts: if matches!(mode, Mode::Shares | Mode::Exact) { parts.collect() } else { BTreeMap::new() },
            charged: if e.rate.is_some() { plain(e.total, &g.currency) } else { String::new() },
            every: e.repeat.as_ref().map(|r| r.every.clone()),
            was: Some(e.clone()),
        }
    }

    /// Who can be picked, in the group's order: everyone here, and whoever
    /// was in the entry and left since.
    pub fn people(&self, g: &Group) -> Vec<Member> {
        let was = |m: &Member| self.was.as_ref().is_some_and(|e| e.by == m.id || e.split.of.contains_key(&m.id));
        g.members.iter().filter(|m| !m.gone || was(m)).cloned().collect()
    }

    /// Another kind or payer: a payment goes to someone else than who paid it.
    pub fn choose(&mut self, g: &Group, kind: &str, by: &str) {
        (self.kind, self.by) = (kind.into(), by.into());
        if self.to.is_empty() || self.to == self.by {
            self.to = self.people(g).iter().find(|m| m.id != self.by).map(|m| m.id.clone()).unwrap_or_default();
        }
    }

    /// Another way to split. Typing starts from what the entry had that way,
    /// else shares from what is usual: shares are no amounts.
    pub fn split_as(&mut self, g: &Group, mode: Mode) {
        if mode == self.mode {
            return;
        }
        let was = self.was.as_ref().map(|e| Form::of(g, e)).filter(|f| f.mode == mode);
        let usual = g.usual.as_ref().filter(|_| mode == Mode::Usual || self.mode == Mode::Usual);
        if let Some(u) = usual {
            self.on = u.keys().cloned().collect();
        }
        self.parts = match (was, usual) {
            (Some(f), _) => f.parts,
            (None, Some(u)) if mode == Mode::Shares => u.iter().map(|(m, v)| (m.clone(), v.to_string())).collect(),
            _ => BTreeMap::new(),
        };
        self.mode = mode;
    }

    /// The split as led wants it, or why there is none.
    fn split(&self, g: &Group, amount: i64) -> Result<Split, String> {
        if self.kind == "payment" {
            if self.to.is_empty() || self.to == self.by {
                return Err("Choose who the payment went to.".into());
            }
            return Ok(Split { mode: "equal".into(), of: BTreeMap::from([(self.to.clone(), 1.)]) });
        }
        if let (Mode::Usual, Some(u)) = (self.mode, &g.usual) {
            return Ok(Split { mode: "shares".into(), of: u.clone() });
        }
        if self.on.is_empty() {
            return Err("Choose who it is for.".into());
        }
        let text = |m: &String| self.parts.get(m).map(|t| t.trim()).filter(|t| !t.is_empty());
        let mut of = BTreeMap::new();
        for m in &self.on {
            let v = match self.mode {
                Mode::Shares => {
                    let t = text(m).unwrap_or("1").replace(',', ".");
                    t.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.).ok_or_else(|| format!("\u{201c}{t}\u{201d} isn't a number of shares."))?
                }
                Mode::Exact => match text(m) {
                    None | Some("0") => 0.,
                    Some(t) => typed(t, &self.currency).ok_or_else(|| format!("\u{201c}{t}\u{201d} isn't an amount."))? as f64,
                },
                Mode::Usual | Mode::Equal => 1.,
            };
            of.insert(m.clone(), v);
        }
        let sum: f64 = of.values().sum();
        match self.mode {
            Mode::Exact if sum as i64 != amount => Err("The parts don't add up to the amount.".into()),
            _ if sum <= 0. => Err("Choose who it is for.".into()),
            mode => Ok(Split { mode: match mode { Mode::Shares => "shares", Mode::Exact => "exact", _ => "equal" }.into(), of }),
        }
    }

    /// Each one's part of the amount as it stands, in its currency; empty
    /// while it can't be split.
    pub fn preview(&self, g: &Group) -> BTreeMap<String, i64> {
        let Some(amount) = typed(&self.amount, &self.currency) else { return BTreeMap::new() };
        let Ok(split) = self.split(g, amount) else { return BTreeMap::new() };
        let who: Vec<&String> = g.members.iter().map(|m| &m.id).filter(|m| split.of.contains_key(*m)).collect();
        let weights: Vec<i64> = who.iter().map(|m| match split.mode.as_str() {
            "equal" => 1,
            "shares" => (split.of[*m].min(1e9) * 10_000.).round() as i64,
            _ => split.of[*m] as i64,
        }).collect();
        who.into_iter().cloned().zip(allocate(amount, &weights)).collect()
    }

    /// What the typed parts leave of the amount (too much: negative).
    pub fn left(&self) -> Option<i64> {
        let amount = typed(&self.amount, &self.currency).filter(|_| self.mode == Mode::Exact && self.kind != "payment")?;
        Some(amount - self.on.iter().filter_map(|m| typed(self.parts.get(m)?, &self.currency)).sum::<i64>())
    }

    /// The change to ask for, or why the form can't be saved.
    pub fn op(&self, g: &Group, today: NaiveDate) -> Result<Value, String> {
        let t = self.amount.trim();
        if t.is_empty() {
            return Err("Enter an amount.".into());
        }
        let amount = typed(t, &self.currency).ok_or_else(|| format!("\u{201c}{t}\u{201d} isn't an amount."))?;
        if digits(&self.currency) == 0 && t.rfind(['.', ',']).is_some_and(|i| t.len() - i <= 3) {
            return Err(format!("{} has no cents. Is the currency right?", self.currency));
        }
        let day = day(&self.date).filter(|d| (2000..=2100).contains(&d.year())).ok_or("Choose the day it was.")?;
        let split = self.split(g, amount)?;
        let mut entry = json!({"id": self.id, "kind": self.kind, "title": self.title.trim(), "note": self.note.trim(), "amount": amount,
            "currency": self.currency, "date": day.to_string(), "by": self.by, "split": split, "repeat": self.repeat(day, today)});
        if self.currency != g.currency && !self.charged.trim().is_empty() {
            let c = self.charged.trim();
            let charged = typed(c, &g.currency).ok_or_else(|| format!("\u{201c}{c}\u{201d} isn't an amount."))?;
            entry["rate"] = json!(money(charged, &g.currency) / money(amount, &self.currency));
            entry["rate_src"] = json!("manual");
        }
        Ok(json!({"op": "put_entry", "group": g.id, "entry": entry}))
    }

    /// When it comes back. What it was stays, unless this or the day changed.
    pub fn repeat(&self, day: NaiveDate, today: NaiveDate) -> Option<Repeat> {
        let every = self.every.as_deref()?;
        if let Some(r) = self.was.as_ref().filter(|w| w.date == day.to_string()).and_then(|w| w.repeat.as_ref()).filter(|r| r.every == every) {
            return Some(r.clone());
        }
        let next = std::iter::successors(after(day, every, day.day()), |d| after(*d, every, day.day())).find(|d| *d >= today)?;
        Some(Repeat { every: every.into(), next: next.to_string(), on: day.day() as u8 })
    }
}

/// The next day of a series meant for the day `on` of the month: the 31st is
/// the 28th in February, and the 31st again in March.
fn after(day: NaiveDate, every: &str, on: u32) -> Option<NaiveDate> {
    let months = match every {
        "week" => return day.checked_add_days(chrono::Days::new(7)),
        "fortnight" => return day.checked_add_days(chrono::Days::new(14)),
        "year" => 12,
        _ => 1,
    };
    let first = day.with_day(1)?.checked_add_months(Months::new(months))?;
    (28..=on.max(28)).rev().chain([on]).filter(|d| *d <= on).find_map(|d| first.with_day(d))
}

/// Put what a save came to in `groups`: `changed` is the server's answer
/// ([{group, id, entry (null: gone)}]).
pub fn apply(groups: &mut [Group], changed: &Value) {
    for c in changed.as_array().into_iter().flatten() {
        let Some(g) = groups.iter_mut().find(|g| c["group"] == g.id.as_str()) else { continue };
        g.entries.retain(|e| c["id"] != e.id.as_str());
        if let Ok(e) = Entry::deserialize(&c["entry"]) {
            let at = g.entries.partition_point(|x| (&x.date, x.added_at) > (&e.date, e.added_at));
            g.entries.insert(at, e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn entry(id: &str, date: &str, kind: &str, by: &str, total: i64, owed: Value) -> Value {
        let of: serde_json::Map<String, Value> = owed.as_object().unwrap().keys().map(|m| (m.clone(), json!(1))).collect();
        json!({"id": id, "kind": kind, "title": id, "amount": total, "currency": "GBP", "date": date, "by": by, "total": total, "owed": owed,
               "split": {"mode": "equal", "of": of}, "added_by": by, "added_at": 1})
    }

    fn flat(entries: Vec<Value>) -> Group {
        group(&json!({"id": "flat", "name": "Flat", "emoji": "", "currency": "GBP", "digits": 2, "me": "ann", "url": "https://led.example", "trouble": null,
            "members": [{"id": "ann", "name": "Ann", "gone": false, "joined": true}, {"id": "bo", "name": "Bo", "gone": false}, {"id": "cy", "name": "Cy", "gone": true}],
            "usual": {"ann": 60.0, "bo": 40.0}, "entries": entries})).unwrap()
    }

    fn pays(v: &[(&str, &str, i64)]) -> Vec<Pay> {
        v.iter().map(|(f, t, a)| Pay { from: f.to_string(), to: t.to_string(), amount: *a }).collect()
    }

    #[test]
    fn a_group_says_who_is_owed_and_what_a_month_cost() {
        let g = flat(vec![
            entry("Groceries", "2026-03-02", "expense", "bo", 600, json!({"ann": 300, "bo": 300})),
            entry("back", "2026-02-10", "payment", "bo", 500, json!({"ann": 500})),
            entry("Refund", "2026-02-03", "income", "ann", 100, json!({"ann": 50, "bo": 50})),
            entry("Sofa", "2025-12-05", "expense", "ann", 4000, json!({"ann": 2000, "bo": 2000})),
            json!({"id": "newer led", "kind": 7}),
        ]);
        assert_eq!((g.entries.len(), g.balance()), (4, 2000 - 50 - 500 - 300));
        assert_eq!(g.nets(), [("ann".to_string(), 1150), ("bo".to_string(), -1150), ("cy".to_string(), 0)]);
        let m: Vec<_> = g.months(d("2026-04-20")).into_iter().map(|m| (m.ym, m.total, m.mine, m.balance)).collect();
        let is = |ym: &str, t, mine, b| (ym.to_string(), t, mine, b);
        assert_eq!(m, [is("2025-12", 4000, 2000, 2000), is("2026-01", 0, 0, 2000), is("2026-02", -100, -50, 1450), is("2026-03", 600, 300, 1150), is("2026-04", 0, 0, 1150)]);
        assert!(flat(vec![]).months(d("2026-04-20")).is_empty());
        assert_eq!(flat(vec![entry("typo", "0026-01-01", "expense", "ann", 1, json!({"bo": 1})), entry("x", "2026-01-01", "expense", "ann", 1, json!({"bo": 1}))]).months(d("2026-04-20")).len(), 601);
        assert_eq!((g.you("ann"), g.you("bo"), g.entries[1].to(), g.entries[0].to()), ("You", "Bo", Some("ann"), None));
    }

    #[test]
    fn everyone_is_settled_with_few_payments() {
        let of = |v: &[(&str, i64)]| settle(&v.iter().map(|(m, n)| (m.to_string(), *n)).collect::<Vec<_>>());
        assert_eq!(of(&[("a", 0), ("b", 0)]), []);
        assert_eq!(of(&[("a", 30), ("b", 70), ("c", -70), ("d", -30)]), pays(&[("c", "b", 70), ("d", "a", 30)]));
        assert_eq!(of(&[("a", 100), ("b", -60), ("c", -40)]), pays(&[("b", "a", 60), ("c", "a", 40)]));
        assert_eq!(of(&[("a", -90), ("b", 50), ("c", 50), ("d", -10)]), pays(&[("a", "b", 50), ("a", "c", 40), ("d", "c", 10)]));
    }

    #[test]
    fn amounts_as_people_type_them() {
        for (text, ccy, is) in [("12.5", "GBP", 1250), ("1,234.50", "GBP", 123450), ("1.234,50", "GBP", 123450), ("1 234", "GBP", 123400), ("1,234", "GBP", 123400),
                                ("0,125", "GBP", 13), ("1.234.567", "GBP", 123456700), ("1200", "JPY", 1200), ("1.234", "KWD", 1234), ("18,700", "HKD", 1870000)] {
            assert_eq!(typed(text, ccy), Some(is), "{text} {ccy}");
        }
        for no in ["", " ", "abc", "-5", "0", ".", "1e9", "99999999999999"] {
            assert_eq!(typed(no, "GBP"), None, "{no}");
        }
        assert_eq!([plain(1250, "GBP"), plain(1205, "GBP"), plain(1200, "GBP"), plain(1200, "JPY"), plain(1234, "KWD")], ["12.50", "12.05", "12", "1200", "1.234"]);
        assert_eq!((convert(320000, 0.0494, "JPY", "HKD"), convert(8802, 20.6635, "HKD", "JPY")), (1580800, 1819));
        assert_eq!((allocate(100, &[1, 1, 1]), allocate(1000, &[677500, 322500]), allocate(10, &[0, 0])), (vec![34, 33, 33], vec![678, 322], vec![0, 0]));
    }

    #[test]
    fn a_new_expense_is_split_as_usual() {
        let g = flat(vec![]);
        let mut f = Form::new(&g, "new1".into(), d("2026-12-26"));
        assert_eq!(f.op(&g, d("2026-12-26")).unwrap_err(), "Enter an amount.");
        (f.amount, f.title) = ("18,700".into(), " Rent ".into());
        assert_eq!(f.preview(&g), BTreeMap::from([("ann".to_string(), 1122000), ("bo".to_string(), 748000)]));
        let op = f.op(&g, d("2026-12-26")).unwrap();
        assert_eq!(op, json!({"op": "put_entry", "group": "flat", "entry": {"id": "new1", "kind": "expense", "title": "Rent", "note": "", "amount": 1870000, "currency": "GBP",
            "date": "2026-12-26", "by": "ann", "split": {"mode": "shares", "of": {"ann": 60.0, "bo": 40.0}}, "repeat": null}}));
        // the usual names someone who left: evenly among who is here
        let mut left = g.clone();
        left.usual = Some(BTreeMap::from([("cy".to_string(), 1.), ("ann".to_string(), 1.)]));
        let f = Form::new(&left, "new2".into(), d("2026-12-26"));
        assert_eq!((f.mode, f.on.len(), f.people(&left).len()), (Mode::Equal, 2, 2));
    }

    #[test]
    fn other_splits_and_what_stops_a_save() {
        let g = flat(vec![]);
        let today = d("2026-12-26");
        let f = Form { amount: "10".into(), mode: Mode::Exact, ..Form::new(&g, "new1".into(), today) };
        let with = |parts: &[(&str, &str)]| Form { parts: parts.iter().map(|(m, t)| (m.to_string(), t.to_string())).collect(), ..f.clone() };
        assert_eq!((with(&[("ann", "2.50")]).left(), with(&[("ann", "2.50"), ("bo", "9")]).left()), (Some(750), Some(-150)));
        assert_eq!(with(&[("ann", "2.50")]).op(&g, today).unwrap_err(), "The parts don't add up to the amount.");
        let exact = with(&[("ann", "2.50"), ("bo", "7.5")]);
        assert_eq!(exact.op(&g, today).unwrap()["entry"]["split"], json!({"mode": "exact", "of": {"ann": 250.0, "bo": 750.0}}));
        let shares = Form { mode: Mode::Shares, ..with(&[("ann", "2")]) };
        assert_eq!(shares.preview(&g), BTreeMap::from([("ann".to_string(), 667), ("bo".to_string(), 333)]));
        let why = |f: Form| f.op(&g, today).unwrap_err();
        assert!(why(Form { mode: Mode::Shares, ..with(&[("ann", "two")]) }).contains("isn't a number"));
        assert!(why(Form { on: BTreeSet::new(), mode: Mode::Equal, ..f.clone() }).contains("who it is for"));
        assert!(why(Form { mode: Mode::Shares, ..with(&[("ann", "0"), ("bo", "0")]) }).contains("who it is for"));
        assert!(why(Form { date: "25/12/2026".into(), ..exact.clone() }).contains("the day"));
        assert!(why(Form { currency: "JPY".into(), amount: "12.50".into(), mode: Mode::Equal, ..f.clone() }).contains("no cents"));
        assert!(why(Form { kind: "payment".into(), to: "ann".into(), ..f.clone() }).contains("went to"));
        let paid = Form::paying(&g, "p".into(), today, &Pay { from: "bo".into(), to: "ann".into(), amount: 1150 }).op(&g, today).unwrap();
        assert_eq!((&paid["entry"]["amount"], &paid["entry"]["by"], &paid["entry"]["split"]), (&json!(1150), &json!("bo"), &json!({"mode": "equal", "of": {"ann": 1.0}})));
    }

    #[test]
    fn choices_that_change_others() {
        let g = flat(vec![]);
        let mut f = Form::new(&g, new_id(&g, 1_766_000_000_000), d("2026-12-26"));
        assert!((4..=40).contains(&f.id.len()) && f.id != new_id(&g, 1_766_000_000_000), "{}", f.id);
        f.choose(&g, "payment", "bo");
        assert_eq!((f.by.as_str(), f.to.as_str()), ("bo", "ann"));
        f.split_as(&g, Mode::Shares);
        assert_eq!((f.parts["ann"].as_str(), f.on.len()), ("60", 2));
        f.on.remove("bo");
        f.split_as(&g, Mode::Equal);
        assert_eq!(f.on.len(), 1, "who it is for stays");
        assert!(f.parts.is_empty());
        f.split_as(&g, Mode::Usual);
        assert_eq!(f.on.len(), 2);
        // back to how the entry was split: what it had
        let mut e = entry("Taxi", "2026-11-30", "expense", "bo", 900, json!({"ann": 300, "bo": 600}));
        e["split"] = json!({"mode": "exact", "of": {"ann": 300, "bo": 600}});
        let mut f = Form::of(&g, &Entry::deserialize(&e).unwrap());
        f.split_as(&g, Mode::Shares);
        assert!(f.parts.is_empty());
        f.split_as(&g, Mode::Exact);
        assert_eq!((f.parts["ann"].as_str(), f.op(&g, d("2026-12-26")).unwrap()["entry"]["split"]["of"]["bo"].as_f64()), ("3", Some(600.)));
        let mut e = Entry { date: "2026-12-01".into(), added_at: 1_764_600_000, ..Entry::default() };
        assert_eq!(e.late(), None);
        e.added_at = 1_796_515_200;
        assert_eq!(e.late(), Some(d("2026-12-06")));
    }

    #[test]
    fn a_change_starts_from_the_entry_and_keeps_what_it_says() {
        let mut e = entry("Sake", "2026-11-30", "expense", "cy", 600, json!({"ann": 200, "cy": 400}));
        (e["currency"], e["amount"], e["rate"], e["split"]) = (json!("JPY"), json!(1200), json!(0.005), json!({"mode": "shares", "of": {"ann": 1, "cy": 2}}));
        e["repeat"] = json!({"every": "month", "next": "2026-12-31", "on": 31});
        let g = flat(vec![e]);
        let today = d("2026-12-26");
        let f = Form::of(&g, &g.entries[0]);
        assert_eq!((f.mode, f.amount.as_str(), f.charged.as_str(), f.parts["cy"].as_str()), (Mode::Shares, "1200", "6", "2"));
        assert_eq!(f.people(&g).iter().map(|m| m.id.as_str()).collect::<Vec<_>>(), ["ann", "bo", "cy"], "who left stays in what they were part of");
        let op = f.op(&g, today).unwrap();
        assert_eq!((&op["entry"]["rate"], &op["entry"]["rate_src"]), (&json!(0.005), &json!("manual")));
        assert_eq!(op["entry"]["repeat"], json!({"every": "month", "next": "2026-12-31", "on": 31}));
        // another day, another series
        let moved = Form { date: "2026-10-31".into(), charged: String::new(), ..f.clone() }.op(&g, today).unwrap();
        assert_eq!(moved["entry"]["repeat"], json!({"every": "month", "next": "2026-12-31", "on": 31}));
        assert!(moved["entry"].get("rate").is_none(), "no charge typed: the day's rate");
        assert!(Form { every: None, ..f }.op(&g, today).unwrap()["entry"]["repeat"].is_null());
    }

    #[test]
    fn a_series_keeps_its_day() {
        let on = |from: &str, every: &str, today: &str| Form { every: Some(every.into()), ..Form::default() }.repeat(d(from), d(today)).unwrap().next;
        assert_eq!(on("2026-01-31", "month", "2026-02-01"), "2026-02-28");
        assert_eq!(on("2026-01-31", "month", "2026-03-01"), "2026-03-31");
        assert_eq!(on("2024-02-29", "year", "2025-01-01"), "2025-02-28");
        assert_eq!(on("2024-02-29", "year", "2027-06-01"), "2028-02-29");
        assert_eq!((on("2026-12-20", "week", "2026-12-20"), on("2026-12-20", "fortnight", "2026-12-28")), ("2026-12-27".into(), "2027-01-03".into()));
        assert_eq!(on("2026-12-01", "month", "2026-12-26"), "2027-01-01");
    }

    #[test]
    fn found_by_word_name_amount_and_day() {
        let mut e = entry("Café Nero", "2026-11-20", "expense", "bo", 125000, json!({"ann": 1}));
        e["note"] = json!("with Mum");
        let g = flat(vec![e]);
        let has = |q: &str| g.finds(&g.entries[0], q);
        assert!(["", "café", "nero bo", "mum", "1250", "1,250", "november", "2026-11", "gbp nov"].iter().all(|q| has(q)));
        assert!(["ann", "nero cy", "december"].iter().all(|q| !has(q)));
    }

    #[test]
    fn a_save_shows_at_once() {
        let mut all = vec![flat(vec![entry("b", "2026-03-02", "expense", "bo", 600, json!({"ann": 600})), entry("a", "2026-01-02", "expense", "bo", 100, json!({"ann": 100}))])];
        apply(&mut all, &json!([{"group": "flat", "id": "c", "entry": entry("c", "2026-02-02", "expense", "ann", 50, json!({"bo": 50}))},
                                {"group": "flat", "id": "b", "entry": null}, {"group": "other", "id": "a", "entry": null}]));
        assert_eq!((all[0].entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), all[0].balance()), (vec!["c", "a"], -50));
        apply(&mut all, &json!([{"group": "flat", "id": "a", "entry": entry("a", "2026-04-02", "expense", "bo", 200, json!({"ann": 200}))}]));
        assert_eq!((all[0].entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), all[0].balance()), (vec!["a", "c"], -150));
    }
}
