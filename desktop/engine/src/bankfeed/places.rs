//! Which ledger a bank's account is. A file and the bank may call it
//! differently (a Space renamed meanwhile, a format of the owner's with a
//! source of its own), and two ledgers for one account would count its money
//! twice. So the payments decide, and a name only where they can't.
//!
//! It is found from both lists as they are now, each time either changes: an
//! export with more in it can tell what a short one couldn't.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, HashSet};

use chrono::NaiveDate;
use rusqlite::Connection;

use super::merge::day;
use super::pair::{pair, Covered, Item, List, Seen};
use super::rows::{self, PREFIX};
use crate::sources::format;

/// One of a bank's accounts.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub id: i64,
    pub bank: String,
    pub name: String,
    /// the bank calls it so; else the name is made up
    pub given: bool,
    /// the last characters of its number
    pub tail: String,
    /// its own ledger's
    pub currency: String,
    /// one per currency, its own first
    pub ledgers: Vec<Ledger>,
}

/// Where an account's rows in one currency are shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Ledger {
    pub currency: String,
    pub source: String,
    pub account: String,
    pub balance: Option<f64>,
    /// the last day of the rows in it
    pub as_of: Option<NaiveDate>,
}

/// identification hash -> the account
pub fn all(conn: &Connection) -> BTreeMap<String, Place> {
    let read = || -> rusqlite::Result<BTreeMap<String, Place>> {
        let mut st = conn.prepare("SELECT hash, id, bank, name, given, tail, currency FROM bank_accounts")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, Place {
            id: r.get(1)?, bank: r.get(2)?, name: r.get(3)?, given: r.get(4)?, tail: r.get(5)?, currency: r.get(6)?, ledgers: vec![],
        })))?;
        let mut out = rows.collect::<rusqlite::Result<BTreeMap<String, Place>>>()?;
        let mut st = conn.prepare("SELECT currency, source, account, balance, as_of FROM bank_ledgers WHERE account_id=? ORDER BY currency")?;
        for p in out.values_mut() {
            let rows = st.query_map([p.id], |r| Ok(Ledger { currency: r.get(0)?, source: r.get(1)?, account: r.get(2)?, balance: r.get(3)?, as_of: r.get::<_, Option<String>>(4)?.as_deref().and_then(day) }))?;
            p.ledgers = rows.collect::<rusqlite::Result<_>>()?;
            p.ledgers.sort_by_key(|l| l.currency != p.currency);
        }
        Ok(out)
    };
    // (no bank was ever connected: no such tables)
    read().unwrap_or_default()
}

/// The formats that read banks' files: id -> what the bank is called.
pub type Formats = BTreeMap<String, String>;

pub fn formats() -> Formats {
    format::formats().iter().map(|f| (f.def.id.clone(), f.def.label.clone())).collect()
}

/// Whether the files of `source` may be those of a bank whose own source is
/// `own`: any format's may, where Anser has no parser of the bank's exports.
pub fn may_be(formats: &Formats, source: &str, own: &str) -> bool {
    source == own || own.starts_with(PREFIX) && formats.contains_key(source)
}

/// Whether the format `id` is by name one of `bank_<name>`'s.
fn named_alike(formats: &Formats, id: &str, own: &str) -> bool {
    formats.get(id).is_some_and(|label| rows::source(label) == own || format!("{PREFIX}{id}") == own)
}

/// Whether a file calls no account by `account`: Revolut's exports give every
/// one its currency for a name.
pub fn nameless(account: &str, currency: &str) -> bool {
    account.is_empty() || account == currency
}

/// A ledger to compare. All its items are of one account and currency.
pub struct Book {
    /// a bank's: whose account it is (in the list of places)
    pub place: usize,
    /// a file's: its source and what it calls the account
    pub source: String,
    pub account: String,
    pub currency: String,
    pub items: Vec<Item>,
    /// a bank's: the days it told everything of
    pub days: Covered,
}

/// Where each ledger goes.
#[derive(Debug, Default)]
pub struct Homes {
    /// per ledger of a bank: (source, account)
    pub ledgers: Vec<(String, String)>,
    /// per ledger of files: the bank's that is the same account
    pub same: Vec<Option<usize>>,
    /// per ledger of files: what it is called
    pub names: Vec<String>,
}

fn beside(account: &str, currency: &str) -> String {
    format!("{account} {currency}").trim().to_string()
}

fn alike(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// What the payments of two ledgers say. (the file's rows, the bank's)
#[derive(Debug, Default, Clone, Copy)]
struct Likeness {
    /// that the other has too
    both: (usize, usize),
    /// that it hasn't, though it has everything of those days
    alone: (usize, usize),
    /// how many amounts agree: a standing order is one, however often
    amounts: usize,
}

/// So many payments agree for each that doesn't, where two are one account.
const AGREE: usize = 4;

impl Likeness {
    fn new(file: &Book, bank: &Book) -> Likeness {
        let has: HashSet<i64> = bank.items.iter().map(|x| x.cents).collect();
        let (seen_file, seen_bank) = (Seen::of(&file.items), Seen::of(&bank.items));
        let days = Covered::new(seen_file, &seen_bank);
        let pairs = if file.items.iter().any(|x| has.contains(&x.cents)) {
            pair(List { items: &file.items, days: &days }, List { items: &bank.items, days: &bank.days })
        } else {
            vec![]
        };
        let (f, b): (BTreeSet<usize>, BTreeSet<usize>) = pairs.into_iter().unzip();
        let alone = |items: &[Item], both: &BTreeSet<usize>, other: &Covered| items.iter().enumerate().filter(|(i, x)| !both.contains(i) && other.surely(x)).count();
        let amounts = b.iter().map(|&j| bank.items[j].cents).collect::<BTreeSet<_>>().len();
        Likeness { both: (f.len(), b.len()), amounts, alone: (alone(&file.items, &f, &bank.days), alone(&bank.items, &b, &days)) }
    }

    /// One account, whatever they are called. `near`: they are the same
    /// bank's, so fewer will do; two banks can have one payment alike.
    fn same(&self, near: bool) -> bool {
        self.both.0 >= 3 && self.both.0 >= AGREE * self.alone.0 && self.both.1 >= AGREE * self.alone.1 || near && self.both.0 > 0 && self.alone == (0, 0)
    }

    /// The file has what the bank has, whatever else is in it.
    fn holds(&self, near: bool) -> bool {
        self.amounts >= if near { 2 } else { 3 } && self.both.1 >= AGREE * self.alone.1
    }

    /// Two accounts, whatever they are called.
    fn differ(&self) -> bool {
        self.alone.0 >= 2 && AGREE * self.both.0 < self.alone.0
    }

    /// Of all rows that say something, those that agree (in thousandths).
    fn share(&self) -> usize {
        self.both.0 * 1000 / (self.both.0 + self.alone.0 + self.alone.1).max(1)
    }
}

/// How a file's ledger and a bank's go together.
struct Match {
    file: usize,
    bank: usize,
    named: bool,
    /// the file doesn't say whose it is: all of a bank's accounts may be in it
    nameless: bool,
    /// and the bank has only this one
    only: bool,
    like: Likeness,
}

impl Match {
    fn same(&self, near: bool) -> bool {
        self.like.same(near) || self.nameless && self.like.holds(near)
    }

    /// How sure it is that they are one, least first; None: they aren't.
    fn sure(&self, near: bool) -> Option<(u8, Reverse<usize>)> {
        let rank = match (self.same(near), near && !self.like.differ()) {
            (true, _) => u8::from(!(near && self.named)),
            (_, true) if self.named => 2,
            (_, true) if self.only => 3,
            _ => return None,
        };
        Some((rank, Reverse(self.like.share())))
    }
}

/// Find the ledgers of `banks` (by place, each one's own currency first)
/// among those of `files`.
pub fn settle(places: &[Place], banks: &[Book], files: &[Book], formats: &Formats) -> Homes {
    let mut out = Homes { ledgers: vec![Default::default(); banks.len()], same: vec![None; files.len()], names: files.iter().map(|f| f.account.clone()).collect() };
    let name = |b: &Book| {
        let p = &places[b.place];
        if b.currency == p.currency { p.name.clone() } else { beside(&p.name, &b.currency) }
    };
    let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (i, b) in banks.iter().enumerate() {
        groups.entry(rows::source(&places[b.place].bank)).or_default().push(i);
    }
    for (own, group) in groups {
        // (a format that is gone since has left its rows)
        let before: BTreeSet<&str> = group.iter().flat_map(|&i| &places[banks[i].place].ledgers).map(|l| l.source.as_str()).collect();
        let mut found: Vec<Match> = Vec::new();
        for (k, f) in files.iter().enumerate().filter(|(k, f)| out.same[*k].is_none() && (may_be(formats, &f.source, &own) || before.contains(f.source.as_str()))) {
            let of: Vec<usize> = group.iter().copied().filter(|&i| banks[i].currency == f.currency).collect();
            for &i in &of {
                let named = alike(&f.account, &name(&banks[i])) || alike(&beside(&f.account, &f.currency), &name(&banks[i]));
                let nameless = nameless(&f.account, &f.currency);
                found.push(Match { file: k, bank: i, named, nameless, only: nameless && of.len() == 1, like: Likeness::new(f, &banks[i]) });
            }
        }
        // its files may be read by a format: then all of the bank is there
        let mut votes: BTreeMap<&str, usize> = BTreeMap::new();
        for m in &found {
            let source = files[m.file].source.as_str();
            if m.same(source == own || named_alike(formats, source, &own)) {
                *votes.entry(source).or_default() += m.like.both.0;
            }
        }
        let by_name = || found.iter().map(|m| files[m.file].source.as_str()).find(|s| named_alike(formats, s, &own));
        let source = votes.into_iter().max_by_key(|v| (v.1, Reverse(v.0))).map(|v| v.0).or_else(by_name).unwrap_or(&own).to_string();
        for k in found.iter().map(|m| m.file).collect::<BTreeSet<_>>().into_iter().filter(|&k| files[k].source == source) {
            let best = found.iter().filter(|m| m.file == k).filter_map(|m| Some((m.sure(true)?, m.bank))).min();
            out.same[k] = best.map(|b| b.1);
        }
        group.iter().for_each(|&i| out.ledgers[i].0.clone_from(&source));
    }
    name_all(places, banks, files, &mut out);
    out
}

/// A bank's account is called what the bank calls it, or what the files do
/// where the bank has no name; one of the files alone that is called like it,
/// "Rent (file)".
fn name_all(places: &[Place], banks: &[Book], files: &[Book], out: &mut Homes) {
    // (source, name) -> its currency
    let mut taken: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut take = |source: &str, name: String, currency: &str, tail: &str| -> String {
        let mut unique = name.clone();
        let mut n = 2;
        while taken.contains_key(&(source.to_string(), unique.clone())) {
            unique = if n == 2 && !tail.is_empty() { format!("{name} {tail}") } else { format!("{name} {n}") };
            n += 1;
        }
        taken.insert((source.to_string(), unique.clone()), currency.to_string());
        unique
    };
    let mut called: Vec<String> = vec![String::new(); places.len()];
    let own = |b: &Book| b.currency == places[b.place].currency;
    for (i, b) in banks.iter().enumerate().filter(|(_, b)| own(b)) {
        let p = &places[b.place];
        let given = |name: &str| places.iter().any(|o| o.id != p.id && o.given && alike(&o.name, name));
        let in_files = files.iter().zip(&out.same).filter(|(f, same)| **same == Some(i) && !f.account.is_empty() && !given(&f.account))
            .max_by_key(|(f, _)| f.items.iter().filter_map(|x| x.day).max()).map(|(f, _)| f.account.clone());
        let name = in_files.filter(|_| !p.given).unwrap_or_else(|| p.name.clone());
        let source = out.ledgers[i].0.clone();
        called[b.place] = take(&source, name, &b.currency, &p.tail);
        out.ledgers[i].1.clone_from(&called[b.place]);
    }
    for (i, b) in banks.iter().enumerate().filter(|(_, b)| !own(b)) {
        let source = out.ledgers[i].0.clone();
        out.ledgers[i].1 = take(&source, beside(&called[b.place], &b.currency), &b.currency, "");
    }
    let of_banks: BTreeMap<(String, String), String> = out.ledgers.iter().cloned().zip(banks.iter().map(|b| b.currency.clone())).collect();
    for (k, f) in files.iter().enumerate() {
        out.names[k] = match (out.same[k], of_banks.get(&(f.source.clone(), f.account.clone()))) {
            (Some(i), _) => out.ledgers[i].1.clone(),
            (None, None) => continue,
            // a ledger holds one currency
            (None, Some(c)) if *c != f.currency => take(&f.source, beside(&f.account, &f.currency), &f.currency, ""),
            (None, Some(_)) => take(&f.source, beside(&f.account, "(file)"), &f.currency, ""),
        };
    }
}
