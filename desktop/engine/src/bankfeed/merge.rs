//! One ledger from two lists of an account: the bank's own and those of
//! exported files. The same payment differs between them (another day, a
//! nicer name, no reference), so a row's hash can't tell: [`super::pair`]
//! finds the pairs.
//!
//! Both lists are kept as they came, the bank's in `bank_rows`, and what the
//! ledger shows is worked out from the two whenever either changes ([`show`]).
//! So nothing depends on what came first, and what a short list got wrong the
//! next one puts right:
//!
//! * each of the bank's rows counts once
//! * a payment both have is shown as the file has it, with its name and day
//! * a file's row the bank doesn't have, though it was asked about its day, is
//!   hidden if one of the bank's stands for it (an amount before its fee). Else
//!   it is a payment, of another account in the same file maybe, and stays

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use chrono::NaiveDate;
use rusqlite::{params, Connection, OptionalExtension};

use super::pair::{pair, stood_for, Covered, Item, List, Seen, Stretch, APART};
use super::places::{self, Book, Formats, Place};
use super::{rows, Answer};
use crate::db::{self, NewBankTxn};
use crate::{categories, categorize};

/// `source_file` of a row the bank sent starts with this.
const FROM_BANK: &str = "bank:";

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS bank_accounts (
  id       INTEGER PRIMARY KEY,
  hash     TEXT NOT NULL UNIQUE,  -- the same in every approval
  bank     TEXT NOT NULL,
  name     TEXT NOT NULL,
  given    INTEGER NOT NULL,      -- 1: the bank's name for it, 0: made up
  tail     TEXT NOT NULL,         -- the end of its number
  currency TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS bank_ledgers (
  account_id INTEGER NOT NULL,
  currency   TEXT NOT NULL,
  source     TEXT NOT NULL,  -- where its rows are shown
  account    TEXT NOT NULL,
  balance    REAL,           -- what the bank said was in it ...
  as_of      TEXT,           -- ... at the end of this day's rows
  ahead      REAL NOT NULL DEFAULT 0,  -- of that, what files date later
  closed     TEXT,           -- the day it wasn't at the bank any more
  PRIMARY KEY (account_id, currency)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS bank_days (  -- the bank told everything of these
  account_id INTEGER NOT NULL,
  first      TEXT NOT NULL,
  last       TEXT NOT NULL,
  PRIMARY KEY (account_id, first)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS bank_rows (  -- all it sent
  id          TEXT PRIMARY KEY,
  account_id  INTEGER NOT NULL,
  currency    TEXT NOT NULL,
  day         TEXT NOT NULL,
  amount      REAL NOT NULL,
  description TEXT NOT NULL,
  ingested_at INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS bank_hidden (  -- rows of files the bank's stand for
  source      TEXT NOT NULL,
  account     TEXT NOT NULL,
  currency    TEXT NOT NULL,
  txn_date    TEXT NOT NULL,
  amount      REAL,
  balance     REAL,
  description TEXT NOT NULL,
  raw_hash    TEXT NOT NULL,
  source_file TEXT NOT NULL,
  ingested_at INTEGER NOT NULL,
  PRIMARY KEY (source, raw_hash)
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS bank_renamed (  -- rows of files shown under the bank's name
  txn_id  INTEGER PRIMARY KEY,
  account TEXT NOT NULL  -- what the file calls it
);";

const COLUMNS: &str = "source, account, currency, txn_date, amount, balance, description, raw_hash, source_file, ingested_at";

pub(super) fn day(s: &str) -> Option<NaiveDate> {
    s.get(..10)?.parse().ok()
}

/// Column `i` as a day.
fn day_at(r: &rusqlite::Row, i: usize) -> rusqlite::Result<NaiveDate> {
    day(&r.get::<_, String>(i)?).ok_or_else(|| rusqlite::Error::InvalidColumnType(i, "a day".into(), rusqlite::types::Type::Text))
}

// ---------- what the banks sent ----------

/// One row of `bank_rows`.
#[derive(Debug, Clone)]
struct Row {
    id: String,
    of: i64,
    currency: String,
    day: NaiveDate,
    amount: f64,
    description: String,
    ingested_at: i64,
}

impl Row {
    fn item(&self, ledger: &str) -> Item {
        Item::new(ledger, &self.currency, Some(self.day), Some(self.amount), &self.description)
    }
}

/// All a bank sent of an account (None: of every one), oldest first.
fn sent(conn: &Connection, schema: &str, of: Option<i64>) -> Result<Vec<Row>> {
    let mut st = conn.prepare(&format!("SELECT id, account_id, currency, day, amount, description, ingested_at FROM {schema}.bank_rows
                                        WHERE ?1 IS NULL OR account_id=?1 ORDER BY day, id"))?;
    let rows = st.query_map([of], |r| {
        Ok(Row { id: r.get(0)?, of: r.get(1)?, currency: r.get(2)?, day: day_at(r, 3)?, amount: r.get(4)?, description: r.get(5)?, ingested_at: r.get(6)? })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn keep(conn: &Connection, rows: &[Row]) -> Result<()> {
    let mut st = conn.prepare("INSERT OR IGNORE INTO main.bank_rows(id, account_id, currency, day, amount, description, ingested_at) VALUES(?,?,?,?,?,?,?)")?;
    for r in rows {
        st.execute(params![r.id, r.of, r.currency, r.day.to_string(), r.amount, r.description, r.ingested_at])?;
    }
    Ok(())
}

/// The days the bank told everything of, for one account.
fn days(conn: &Connection, schema: &str, of: i64) -> Result<Vec<Stretch>> {
    let mut st = conn.prepare(&format!("SELECT first, last FROM {schema}.bank_days WHERE account_id=? ORDER BY first"))?;
    let rows = st.query_map([of], |r| Ok((day_at(r, 0)?, day_at(r, 1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// The day an account was read up to. One the bank still shows (from `reach`
/// on) that has days nobody asked about behind it counts first: another
/// server's archive may have brought the later ones.
pub fn read_to(conn: &Connection, of: i64, reach: NaiveDate) -> Option<NaiveDate> {
    let days = days(conn, "main", of).ok()?;
    days.iter().find(|s| s.1 >= reach).or(days.last()).map(|s| s.1)
}

/// The days that are in both.
fn common(a: &[Stretch], b: &[Stretch]) -> Vec<Stretch> {
    a.iter().flat_map(|a| b.iter().map(|b| (a.0.max(b.0), a.1.min(b.1)))).filter(|s| s.0 <= s.1).collect()
}

/// Those and these, as few stretches as it takes.
fn add_days(conn: &Connection, of: i64, more: &[Stretch]) -> Result<()> {
    let mut all = days(conn, "main", of)?;
    all.extend(more);
    all.sort_unstable();
    let mut out: Vec<Stretch> = Vec::new();
    for s in all {
        match out.last_mut() {
            Some(l) if (s.0 - l.1).num_days() <= 1 => l.1 = l.1.max(s.1),
            _ => out.push(s),
        }
    }
    conn.execute("DELETE FROM main.bank_days WHERE account_id=?", [of])?;
    let mut st = conn.prepare("INSERT INTO main.bank_days(account_id, first, last) VALUES(?,?,?)")?;
    for s in out {
        st.execute(params![of, s.0.to_string(), s.1.to_string()])?;
    }
    Ok(())
}

/// Which of `new` are payments of `old` under another reference: a bank may
/// call them something else the next time, or correct an amount. Both lists
/// have all of `days`.
fn called_anew(new: &[Row], old: &[Row], days: &[Stretch]) -> Vec<(usize, usize)> {
    if new.is_empty() || old.is_empty() {
        return vec![];
    }
    let items = |rows: &[Row]| rows.iter().map(|r| r.item("")).collect::<Vec<_>>();
    let (new, old) = (items(new), items(old));
    let mut all = Covered::default();
    new.iter().for_each(|x| all.set("", &x.currency, days.to_vec()));
    let mut found = pair(List { items: &new, days: &all }, List { items: &old, days: &all });
    let (mut is_new, mut was): (HashSet<usize>, HashSet<usize>) = found.iter().copied().unzip();
    for (i, x) in new.iter().enumerate().filter(|(_, x)| !x.name.is_empty()) {
        let booked_again = |y: &Item| x.name == y.name && x.currency == y.currency && (x.cents < 0) == (y.cents < 0) && x.day.zip(y.day).is_some_and(|(a, b)| (a - b).num_days().abs() <= APART);
        if let Some(j) = (0..old.len()).find(|j| !is_new.contains(&i) && !was.contains(j) && booked_again(&old[*j])) {
            is_new.insert(i);
            was.insert(j);
            found.push((i, j));
        }
    }
    found
}

/// Without those at `gone`.
fn without(rows: Vec<Row>, gone: &HashSet<usize>) -> Vec<Row> {
    rows.into_iter().enumerate().filter(|(i, _)| !gone.contains(i)).map(|x| x.1).collect()
}

/// What an answer brought.
#[derive(Debug, Default)]
pub struct News {
    /// the ids of the rows no earlier answer had
    pub ids: Vec<String>,
    pub known: usize,
}

/// Keep what a bank answered: all it has since `from` (None: ever), up to
/// `today`.
pub fn add(conn: &Connection, bank: &str, got: &[Answer], from: Option<NaiveDate>, today: NaiveDate, now_ms: i64) -> Result<News> {
    let known = places::all(conn);
    let own: BTreeMap<String, String> = got.iter().map(|a| {
        let c = known.get(&a.account.hash).map_or_else(|| rows::currency(&a.account, &a.rows, &a.balances), |p| p.currency.clone());
        (a.account.hash.clone(), c)
    }).collect();
    let fed = rows::read(bank, &got.iter().map(|a| (&a.account, &a.rows[..])).collect::<Vec<_>>(), &own);
    let mut news = News::default();
    for a in got {
        let (acc, currency) = (&a.account, &own[&a.account.hash]);
        let id: i64 = conn.query_row(
            "INSERT INTO bank_accounts(hash, bank, name, given, tail, currency) VALUES(?,?,?,?,?,?)
             ON CONFLICT(hash) DO UPDATE SET bank=excluded.bank, name=CASE WHEN excluded.given THEN excluded.name ELSE name END, given=MAX(given, excluded.given)
             RETURNING id", params![acc.hash, bank, rows::name(bank, acc), !acc.name.is_empty(), acc.tail, currency], |r| r.get(0))?;
        // the days before `from` came in part: better than nothing where they
        // are new
        let read_to = days(conn, "main", id)?.last().map(|s| s.1);
        let rows: Vec<Row> = fed.iter().filter(|f| f.of == acc.hash && from.is_none_or(|d| f.day >= d || read_to.is_none_or(|r| f.day > r))).map(|f| Row {
            id: f.hash.clone(), of: id, currency: f.currency.clone(), day: f.day, amount: f.amount, description: f.description.clone(), ingested_at: now_ms,
        }).collect();
        let first = from.or_else(|| rows.iter().map(|r| r.day).min()).unwrap_or(today).min(today);
        let last = |c: &str| rows.iter().filter(|r| r.currency == c).map(|r| r.day).max();

        for b in &a.balances {
            let c = if b.currency.is_empty() { currency } else { &b.currency };
            // booked so far counts what is dated tomorrow too
            let day = b.day.filter(|d| *d <= today).unwrap_or_else(|| last(c).map_or(today, |d| d.max(today)));
            set_balance(conn, id, c, b.amount, day)?;
        }
        // paid in a currency the account holds none of
        for r in rows.iter().filter(|r| r.currency != *currency && !a.balances.is_empty() && !a.balances.iter().any(|b| b.currency == r.currency)) {
            set_balance(conn, id, &r.currency, 0.0, today.max(r.day))?;
        }

        let before = sent(conn, "main", Some(id))?;
        let had: HashSet<&str> = before.iter().map(|r| r.id.as_str()).collect();
        let has: HashSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
        let lost: Vec<Row> = before.iter().filter(|r| r.day >= first && !has.contains(r.id.as_str())).cloned().collect();
        let total = rows.len();
        let new: Vec<Row> = rows.iter().filter(|r| !had.contains(r.id.as_str())).cloned().collect();
        let anew = called_anew(&new, &lost, &[(first, NaiveDate::MAX)]);
        for (i, j) in &anew {
            conn.execute("DELETE FROM bank_rows WHERE id=?", [&lost[*j].id])?;
            conn.execute("UPDATE OR IGNORE txn_overrides SET raw_hash=? WHERE raw_hash=?", [&new[*i].id, &lost[*j].id])?;
        }
        keep(conn, &new)?;
        let new = without(new, &anew.iter().map(|x| x.0).collect());
        news.known += total - new.len();
        news.ids.extend(new.into_iter().map(|r| r.id));
        add_days(conn, id, &[(first, today)])?;
    }
    Ok(news)
}

/// What the bank says an account holds, after the rows up to `day`.
fn set_balance(conn: &Connection, of: i64, currency: &str, balance: f64, day: NaiveDate) -> Result<()> {
    conn.execute("INSERT INTO bank_ledgers(account_id, currency, source, account, balance, as_of) VALUES(?,?,'','',?,?)
                  ON CONFLICT(account_id, currency) DO UPDATE SET balance=excluded.balance, as_of=excluded.as_of, closed=NULL", params![of, currency, balance, day.to_string()])?;
    Ok(())
}

/// The account isn't at the bank any more: nothing is in it from `day` on.
pub fn close(conn: &Connection, of: i64, day: NaiveDate) -> Result<()> {
    conn.execute("UPDATE bank_ledgers SET closed=MAX(?1, date(as_of, '+1 day')) WHERE account_id=?2 AND balance IS NOT NULL AND closed IS NULL", params![day.to_string(), of])?;
    Ok(())
}

// ---------- the ledger both make ----------

/// One row of the files, as they have it.
struct Filed {
    rowid: i64,
    source: String,
    account: String,
    currency: String,
    hash: String,
    item: Item,
}

/// Put the ledger back to what the files alone say. (Its rows from the banks
/// stay until [`show`]: no file's row is compared with those.)
fn files_only(conn: &Connection, schema: &str) -> Result<()> {
    if !has_table_in(conn, schema, "bank_hidden") {
        return Ok(());
    }
    conn.execute_batch(&format!(
        "UPDATE {schema}.bank_transactions SET account=(SELECT account FROM {schema}.bank_renamed WHERE txn_id=id)
         WHERE id IN (SELECT txn_id FROM {schema}.bank_renamed);
         DELETE FROM {schema}.bank_renamed;
         INSERT OR IGNORE INTO {schema}.bank_transactions({COLUMNS}) SELECT {COLUMNS} FROM {schema}.bank_hidden;
         DELETE FROM {schema}.bank_hidden;"))?;
    Ok(())
}

fn filed(conn: &Connection) -> Result<Vec<Filed>> {
    let mut st = conn.prepare("SELECT id, source, account, currency, raw_hash, txn_date, amount, description FROM bank_transactions WHERE source_file NOT LIKE 'bank:%' ORDER BY id")?;
    let rows = st.query_map([], |r| {
        let currency: String = r.get(3)?;
        let item = Item::new("", &currency, day(&r.get::<_, String>(5)?), r.get(6)?, &r.get::<_, String>(7)?);
        Ok(Filed { rowid: r.get(0)?, source: r.get(1)?, account: r.get(2)?, currency, hash: r.get(4)?, item })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// `f` on the ledger as the files alone have it, if any bank's account may be
/// in the files of `source`; then the one both make.
pub fn among_files<T>(conn: &Connection, source: &str, f: impl FnOnce() -> Result<T>) -> Result<T> {
    let formats = places::formats();
    let fed = places::all(conn).values().map(|p| rows::source(&p.bank)).any(|own| places::may_be(&formats, source, &own) || crate::ingest::older_exports(&own).contains(&source));
    if !fed {
        return f();
    }
    db::atomic(conn, || {
        files_only(conn, "main")?;
        let out = f()?;
        show(conn, &formats)?;
        categorize::recategorize(conn)?;
        Ok(out)
    })
}

/// What the ledger shows.
#[derive(Debug, Default)]
pub struct Shown {
    /// the banks' rows that are in it as they are (their ids)
    pub ids: HashSet<String>,
    /// (source, account) -> how many payments the files have in it that the
    /// bank doesn't, though it told everything of those days
    pub strays: BTreeMap<(String, String), usize>,
}

/// Work out the ledger from the files' rows and the banks'.
pub fn show(conn: &Connection, formats: &Formats) -> Result<Shown> {
    work_out(conn, formats, &["main"])
}

/// The same with an archive's rows in it. What was set by hand there goes along
/// too, for it to be merged by the rows that are shown here.
pub fn show_archived(conn: &Connection, formats: &Formats) -> Result<Shown> {
    work_out(conn, formats, &["main", "src"])
}

fn work_out(conn: &Connection, formats: &Formats, schemas: &[&str]) -> Result<Shown> {
    files_only(conn, "main")?;
    let mut out = Shown::default();
    let mut places: Vec<Place> = places::all(conn).into_values().collect();
    if places.is_empty() {
        return Ok(out);
    }
    places.sort_by_key(|p| p.id);
    let (rows, files) = (sent(conn, "main", None)?, filed(conn)?);

    // the ledgers of each side
    let mut banks: Vec<Book> = Vec::new();
    let mut at: HashMap<(i64, String), usize> = HashMap::new();
    let mut by: HashMap<(i64, &str), Vec<&Row>> = HashMap::new();
    rows.iter().for_each(|r| by.entry((r.of, &r.currency)).or_default().push(r));
    let told: Vec<Vec<Stretch>> = places.iter().map(|p| days(conn, "main", p.id)).collect::<Result<_>>()?;
    for (n, p) in places.iter().enumerate() {
        let mut currencies: Vec<&str> = by.keys().filter(|k| k.0 == p.id).map(|k| k.1).chain(p.ledgers.iter().map(|l| l.currency.as_str())).chain([p.currency.as_str()]).collect();
        currencies.sort_by_key(|c| (*c != p.currency, *c));
        currencies.dedup();
        for c in currencies {
            let rows = by.get(&(p.id, c));
            let mut days = Covered::default();
            // an account it never says a payment of isn't one without any
            if rows.is_some() {
                days.set("", c, told[n].clone());
            }
            at.insert((p.id, c.to_string()), banks.len());
            let items = rows.into_iter().flatten().map(|r| r.item("")).collect();
            banks.push(Book { place: n, source: String::new(), account: String::new(), currency: c.to_string(), items, days });
        }
    }
    let mut books: Vec<Book> = Vec::new();
    let mut of_book: Vec<Vec<usize>> = Vec::new();
    let mut known: HashMap<(&str, &str, &str), usize> = HashMap::new();
    for (i, f) in files.iter().enumerate() {
        let b = *known.entry((&f.source, &f.account, &f.currency)).or_insert_with(|| {
            books.push(Book { place: 0, source: f.source.clone(), account: f.account.clone(), currency: f.currency.clone(), items: vec![], days: Covered::default() });
            of_book.push(vec![]);
            books.len() - 1
        });
        books[b].items.push(f.item.clone());
        of_book[b].push(i);
    }
    let homes = places::settle(&places, &banks, &books, formats);

    // a file's row that isn't shown, and the one that is instead
    let mut hidden: HashMap<usize, Option<usize>> = HashMap::new();
    let mut sides: (Vec<Item>, Vec<usize>) = Default::default();
    let mut in_banks = Covered::default();
    for (b, bank) in banks.iter().enumerate() {
        let name = b.to_string();
        let last = |k: usize| books[k].items.iter().filter_map(|x| x.day).max();
        let mut same: Vec<usize> = (0..books.len()).filter(|&k| homes.same[k] == Some(b)).collect();
        same.sort_by_key(|&k| (books[k].account != homes.ledgers[b].1, std::cmp::Reverse(last(k)), k));
        // two exports of one account, each under the name it had
        let mut shown: HashMap<(NaiveDate, i64), Vec<usize>> = HashMap::new();
        for k in same {
            let mut nth: HashMap<(NaiveDate, i64), usize> = HashMap::new();
            for &i in &of_book[k] {
                let x = &files[i].item;
                if let Some(d) = x.day {
                    let (all, n) = (shown.entry((d, x.cents)).or_default(), nth.entry((d, x.cents)).or_default());
                    *n += 1;
                    if let Some(&first) = all.get(*n - 1) {
                        hidden.insert(i, Some(first));
                        continue;
                    }
                    all.push(i);
                }
                sides.0.push(Item { account: name.clone(), ..x.clone() });
                sides.1.push(i);
            }
        }
        if !bank.items.is_empty() {
            in_banks.set(&name, &bank.currency, told[bank.place].clone());
        }
    }
    let ledger_of = |r: &Row| at[&(r.of, r.currency.clone())];
    let sent_items: Vec<Item> = rows.iter().map(|r| r.item(&ledger_of(r).to_string())).collect();
    let in_files = Covered::new(Seen::of(&sides.0), &Seen::of(&sent_items));
    let lists = || (List { items: &sides.0, days: &in_files }, List { items: &sent_items, days: &in_banks });
    let mut pairs = pair(lists().0, lists().1);
    // files may have several accounts as one: they name none, or a name was
    // given to another account since. What isn't this one's is looked for in the
    // bank's others
    let not_its = |i: usize, x: &Item| in_banks.surely(x) || places::nameless(&files[sides.1[i]].account, &x.currency);
    pairs.extend(elsewhere(&sides.0, &sent_items, &pairs, not_its, &banks, &homes.ledgers, &told));
    // a bank's row -> the file's that is the same payment, and the other way
    let mut twin: HashMap<usize, usize> = HashMap::new();
    let mut both: HashMap<usize, usize> = HashMap::new();
    for &(i, j) in &pairs {
        both.entry(sides.1[i]).or_insert(j);
        twin.entry(j).or_insert(sides.1[i]);
    }
    let stood = stood_for(lists().0, lists().1, &pairs);
    let stray: HashSet<usize> = sides.0.iter().enumerate().filter(|(i, x)| !both.contains_key(&sides.1[*i]) && !stood.contains(i) && in_banks.surely(x)).map(|(i, _)| sides.1[i]).collect();
    hidden.extend(stood.iter().map(|&i| (sides.1[i], None)));

    // the files' rows
    let mut rename = conn.prepare("UPDATE bank_transactions SET account=? WHERE id=?")?;
    let mut called = conn.prepare("INSERT INTO bank_renamed(txn_id, account) VALUES(?,?)")?;
    let mut hide = conn.prepare(&format!("INSERT INTO bank_hidden({COLUMNS}) SELECT {COLUMNS} FROM bank_transactions WHERE id=?"))?;
    let mut drop = conn.prepare("DELETE FROM bank_transactions WHERE id=?")?;
    let mut ahead: HashMap<usize, f64> = HashMap::new();
    for (k, all) in of_book.iter().enumerate() {
        for &i in all {
            if hidden.contains_key(&i) {
                hide.execute([files[i].rowid])?;
                drop.execute([files[i].rowid])?;
                continue;
            }
            // where a file has several accounts as one, its counterpart tells
            let theirs = both.get(&i).map(|&j| (ledger_of(&rows[j]), rows[j].day));
            let name = theirs.map_or(&homes.names[k], |(b, _)| &homes.ledgers[b].1);
            if *name != books[k].account {
                rename.execute(params![name, files[i].rowid])?;
                called.execute(params![files[i].rowid, books[k].account])?;
            }
            if stray.contains(&i) {
                *out.strays.entry((books[k].source.clone(), name.clone())).or_default() += 1;
            }
            // the two may date it on either side of the day the balance is of
            if let Some((b, theirs)) = theirs {
                let place = &places[banks[b].place];
                let as_of = place.ledgers.iter().find(|l| l.currency == banks[b].currency).and_then(|l| l.as_of);
                if let (Some(day), Some(at)) = (files[i].item.day, as_of) {
                    *ahead.entry(b).or_default() += f64::from(i8::from(day > at) - i8::from(theirs > at)) * files[i].item.cents as f64 / 100.0;
                }
            }
        }
    }

    // the banks', each in its ledger
    let mut ledger = conn.prepare("INSERT INTO bank_ledgers(account_id, currency, source, account, ahead) VALUES(?,?,?,?,?)
                                   ON CONFLICT(account_id, currency) DO UPDATE SET source=excluded.source, account=excluded.account, ahead=excluded.ahead")?;
    for (b, home) in homes.ledgers.iter().enumerate() {
        ledger.execute(params![places[banks[b].place].id, banks[b].currency, home.0, home.1, ahead.get(&b).copied().unwrap_or(0.0)])?;
    }
    let labels: HashMap<i64, &str> = places.iter().map(|p| (p.id, p.bank.as_str())).collect();
    let mut by_source: BTreeMap<&str, Vec<NewBankTxn>> = BTreeMap::new();
    for (_, r) in rows.iter().enumerate().filter(|(j, _)| !twin.contains_key(j)) {
        let (source, account) = &homes.ledgers[ledger_of(r)];
        by_source.entry(source).or_default().push(NewBankTxn {
            source: source.clone(), account: account.clone(), currency: r.currency.clone(), txn_date: r.day.to_string(), amount: Some(r.amount), balance: None,
            description: r.description.clone(), raw_hash: r.id.clone(), source_file: format!("{FROM_BANK}{}", labels[&r.of]), ingested_at: r.ingested_at,
        });
    }
    let mut want: BTreeMap<String, NewBankTxn> = BTreeMap::new();
    for (source, rows) in by_source {
        let (rows, _) = crate::ingest::skip_legacy_twins(conn, source, rows)?;
        want.extend(rows.into_iter().map(|r| (r.raw_hash.clone(), r)));
    }
    out.ids = want.keys().cloned().collect();
    let theirs: Vec<(i64, String, String, String)> = {
        let mut st = conn.prepare("SELECT id, raw_hash, source, account FROM bank_transactions WHERE source_file LIKE 'bank:%'")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (rowid, id, source, account) in theirs {
        match want.remove(&id) {
            Some(r) if (&r.source, &r.account) != (&source, &account) => {
                conn.execute("UPDATE bank_transactions SET source=?, account=? WHERE id=?", params![r.source, r.account, rowid])?;
            }
            Some(_) => {}
            None => {
                drop.execute([rowid])?;
            }
        }
    }
    let mut new: Vec<NewBankTxn> = want.into_values().collect();
    new.sort_by(|a, b| a.txn_date.cmp(&b.txn_date));
    db::insert_bank_transactions(conn, &new)?;

    // what was set by hand goes along to the row that is shown
    let mut instead: HashMap<&str, (&str, &str)> = HashMap::new();
    let file = |i: usize| (files[i].source.as_str(), files[i].hash.as_str());
    for (j, r) in rows.iter().enumerate() {
        instead.insert(&r.id, twin.get(&j).map_or((homes.ledgers[ledger_of(r)].0.as_str(), r.id.as_str()), |&i| file(i)));
    }
    instead.extend(hidden.iter().filter_map(|(&i, by)| Some((files[i].hash.as_str(), file((*by)?)))));
    for schema in schemas.iter().filter(|s| has_table_in(conn, s, "txn_overrides")) {
        move_overrides(conn, schema, &instead)?;
    }
    Ok(out)
}

/// What is in none of the `pairs`, once more: a file's row with what another of
/// the same bank's accounts has. Only those that may be another's.
fn elsewhere(files: &[Item], sent: &[Item], pairs: &[(usize, usize)], may: impl Fn(usize, &Item) -> bool, banks: &[Book], ledgers: &[(String, String)], told: &[Vec<Stretch>]) -> Vec<(usize, usize)> {
    let paired: (HashSet<usize>, HashSet<usize>) = pairs.iter().copied().unzip();
    let source = |x: &Item| x.account.parse::<usize>().map_or("", |b| ledgers[b].0.as_str());
    let of_source = |(i, x): (usize, &Item)| (i, Item { account: source(x).to_string(), ..x.clone() });
    let (of_file, a): (Vec<usize>, Vec<Item>) = files.iter().enumerate().filter(|(i, x)| !paired.0.contains(i) && may(*i, x)).map(of_source).unzip();
    let (of_bank, b): (Vec<usize>, Vec<Item>) = sent.iter().enumerate().filter(|(j, _)| !paired.1.contains(j)).map(of_source).unzip();
    let mut days: BTreeMap<(&str, &str), Vec<Stretch>> = BTreeMap::new();
    for (bank, home) in banks.iter().zip(ledgers).filter(|(b, _)| !b.items.is_empty()) {
        let told = &told[bank.place];
        days.entry((&home.0, &bank.currency)).and_modify(|d| *d = common(d, told)).or_insert_with(|| told.clone());
    }
    let mut in_banks = Covered::default();
    days.into_iter().for_each(|((source, currency), d)| in_banks.set(source, currency, d));
    let in_files = Covered::new(Seen::of(&a), &Seen::of(&b));
    let found = pair(List { items: &a, days: &in_files }, List { items: &b, days: &in_banks });
    found.into_iter().map(|(i, j)| (of_file[i], of_bank[j])).filter(|(i, j)| files[*i].account != sent[*j].account).collect()
}

/// `instead`: a row's hash -> the (source, hash) of the one shown. What that
/// one has of its own stays.
fn move_overrides(conn: &Connection, schema: &str, instead: &HashMap<&str, (&str, &str)>) -> Result<()> {
    let set: Vec<(String, String)> = {
        let mut st = conn.prepare(&format!("SELECT source, raw_hash FROM {schema}.txn_overrides"))?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (source, hash) in set {
        if let Some(to) = instead.get(hash.as_str()).filter(|to| **to != (source.as_str(), hash.as_str())) {
            conn.execute(&format!("UPDATE OR IGNORE {schema}.txn_overrides SET source=?, raw_hash=? WHERE source=? AND raw_hash=?"), params![to.0, to.1, source, hash])?;
            conn.execute(&format!("DELETE FROM {schema}.txn_overrides WHERE source=? AND raw_hash=?"), params![source, hash])?;
        }
    }
    Ok(())
}

// ---------- another ledger's (an archive merged into this one) ----------

/// Before an archive's rows are merged (it is attached as `src`): both ledgers
/// as the files alone have them.
pub fn part(conn: &Connection) -> Result<()> {
    files_only(conn, "src")?;
    files_only(conn, "main")
}

/// What the archive's banks sent that this ledger hasn't. (rows taken, left).
/// Then the ledger is to be worked out anew ([`show_archived`]).
pub fn take_archived(conn: &Connection) -> Result<(i64, i64)> {
    conn.execute_batch(SCHEMA)?;
    let theirs: Vec<(i64, String)> = {
        let mut st = conn.prepare("SELECT id, hash FROM src.bank_accounts ORDER BY id")?;
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    let (mut taken, mut left) = (0, 0);
    for (from, hash) in theirs {
        conn.execute("INSERT OR IGNORE INTO main.bank_accounts(hash, bank, name, given, tail, currency) SELECT hash, bank, name, given, tail, currency FROM src.bank_accounts WHERE id=?", [from])?;
        let of: i64 = conn.query_row("SELECT id FROM main.bank_accounts WHERE hash=?", [&hash], |r| r.get(0))?;
        let (ours, mut rows) = (sent(conn, "main", Some(of))?, sent(conn, "src", Some(from))?);
        rows.iter_mut().for_each(|r| r.of = of);
        let total = rows.len();
        // where both were told everything, one may have it under another reference
        let their_days = days(conn, "src", from)?;
        let common = common(&days(conn, "main", of)?, &their_days);
        let only = |a: &[Row], b: &[Row]| -> Vec<Row> {
            let has: HashSet<&str> = b.iter().map(|r| r.id.as_str()).collect();
            a.iter().filter(|r| !has.contains(r.id.as_str())).cloned().collect()
        };
        let shared = |r: &Row| common.iter().any(|s| r.day >= s.0 && r.day <= s.1);
        let (new, rest): (Vec<Row>, Vec<Row>) = only(&rows, &ours).into_iter().partition(|r| shared(r));
        let lost: Vec<Row> = only(&ours, &rows).into_iter().filter(|r| shared(r)).collect();
        let anew = called_anew(&new, &lost, &common);
        for (i, j) in anew.iter().filter(|_| has_table_in(conn, "src", "txn_overrides")) {
            conn.execute("UPDATE OR IGNORE src.txn_overrides SET raw_hash=? WHERE raw_hash=?", [&lost[*j].id, &new[*i].id])?;
        }
        let new = [without(new, &anew.iter().map(|x| x.0).collect()), rest].concat();
        keep(conn, &new)?;
        add_days(conn, of, &their_days)?;
        conn.execute("INSERT INTO main.bank_ledgers(account_id, currency, source, account, balance, as_of, closed)
                      SELECT ?1, currency, source, account, balance, as_of, closed FROM src.bank_ledgers WHERE account_id=?2
                      ON CONFLICT(account_id, currency) DO UPDATE SET balance=excluded.balance, as_of=excluded.as_of, closed=excluded.closed
                      WHERE excluded.as_of > COALESCE(bank_ledgers.as_of, '')", [of, from])?;
        taken += new.len() as i64;
        left += (total - new.len()) as i64;
    }
    Ok((taken, left))
}

/// Cut a copy of the ledger down to these sources, or these days.
pub fn cut(conn: &Connection, sources: Option<&[String]>, span: Option<(&str, &str)>) -> Result<()> {
    if !has_table_in(conn, "main", "bank_accounts") {
        return Ok(());
    }
    if let Some(sources) = sources {
        for p in places::all(conn).values().filter(|p| !p.ledgers.iter().any(|l| sources.contains(&l.source))) {
            for t in ["bank_ledgers", "bank_days", "bank_rows"] {
                conn.execute(&format!("DELETE FROM {t} WHERE account_id=?"), [p.id])?;
            }
            conn.execute("DELETE FROM bank_accounts WHERE id=?", [p.id])?;
        }
        let left: Vec<String> = {
            let mut st = conn.prepare("SELECT DISTINCT source FROM bank_hidden")?;
            let rows = st.query_map([], |r| r.get(0))?;
            rows.collect::<rusqlite::Result<_>>()?
        };
        for s in left.iter().filter(|s| !sources.contains(s)) {
            conn.execute("DELETE FROM bank_hidden WHERE source=?", [s])?;
        }
    }
    if let Some((from, to)) = span {
        conn.execute("DELETE FROM bank_rows WHERE day<?1 OR day>?2", [from, to])?;
        conn.execute("DELETE FROM bank_hidden WHERE substr(txn_date,1,10)<?1 OR substr(txn_date,1,10)>?2", [from, to])?;
        conn.execute("DELETE FROM bank_days WHERE last<?1 OR first>?2", [from, to])?;
        conn.execute("UPDATE bank_days SET first=MAX(first, ?1), last=MIN(last, ?2)", [from, to])?;
        conn.execute("UPDATE bank_ledgers SET balance=NULL, as_of=NULL, closed=NULL WHERE as_of<?1 OR as_of>?2", [from, to])?;
    }
    show(conn, &places::formats())?;
    Ok(())
}

fn has_table_in(conn: &Connection, schema: &str, table: &str) -> bool {
    conn.query_row(&format!("SELECT 1 FROM {schema}.sqlite_master WHERE type='table' AND name=?"), [table], |_| Ok(())).is_ok()
}

// ---------- balances ----------

/// A bank's word on one ledger's balance.
#[derive(Debug, Clone, PartialEq)]
pub struct Anchor {
    pub source: String,
    pub account: String,
    pub currency: String,
    pub balance: f64,
    pub as_of: String,
    /// less what the rows only show after `as_of`
    pub ahead: f64,
    /// empty from this day on
    pub closed: Option<String>,
}

pub fn anchors(conn: &Connection) -> Vec<Anchor> {
    if !categories::has_table(conn, "bank_ledgers") {
        return vec![];
    }
    let read = || -> rusqlite::Result<Vec<Anchor>> {
        let mut st = conn.prepare("SELECT source, account, currency, balance, as_of, ahead, closed FROM bank_ledgers WHERE balance IS NOT NULL ORDER BY source, account, currency")?;
        let rows = st.query_map([], |r| Ok(Anchor { source: r.get(0)?, account: r.get(1)?, currency: r.get(2)?, balance: r.get(3)?, as_of: r.get(4)?, ahead: r.get(5)?, closed: r.get(6)? }))?;
        rows.collect()
    };
    read().unwrap_or_default()
}

/// Rows of one ledger: (how many, first day, last day).
pub fn span(conn: &Connection, source: &str, account: &str, currency: &str) -> (i64, Option<String>, Option<String>) {
    conn.query_row("SELECT COUNT(*), MIN(txn_date), MAX(txn_date) FROM bank_transactions WHERE source=? AND account=? AND currency=?",
                   [source, account, currency], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional().ok().flatten().unwrap_or((0, None, None))
}
