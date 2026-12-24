//! Names for payments a bank's account export cut short.
//!
//! HSBC also exports its FPS transfers alone, with the full name of whoever
//! was paid. Each of them is a payment of the current account too, a few days
//! later, under a name cut to fit. The list books nothing: its rows are kept
//! in `txn_details`, and each is tied to the payment it describes, which then
//! carries the full name (the ledger's `detail`). Payments are never touched.
//!
//! The table is not in `db::SCHEMA` (a connect leaves an older store's schema
//! as it was): it is made on the first list read, and readers treat a missing
//! one as no details.

use anyhow::Result;
use rusqlite::{params, Connection};

use crate::sources::DetailRow;

/// `source` is the ledger described, `n` the occurrence of otherwise equal
/// rows, `raw_hash` the payment found (NULL while there is none).
pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS txn_details (
  source    TEXT NOT NULL,
  date      TEXT NOT NULL,
  amount    REAL NOT NULL,
  currency  TEXT NOT NULL,
  text      TEXT NOT NULL,
  n         INTEGER NOT NULL DEFAULT 0,
  raw_hash  TEXT,
  PRIMARY KEY (source, date, amount, currency, text, n)
)";

/// How many days after the list's date the account may show the payment.
const DAYS: i64 = 5;
/// The shortest name worth comparing.
const MIN_NAME: usize = 4;

pub fn exists(conn: &Connection) -> bool {
    conn.query_row("SELECT 1 FROM sqlite_master WHERE type='table' AND name='txn_details'", [], |_| Ok(())).is_ok()
}

/// What reading one file did: its rows now tied to a payment, and those still
/// waiting for the account's own file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Linked {
    pub matched: usize,
    pub waiting: usize,
}

/// Keep a list's rows (the new ones only) and tie what can be tied.
pub fn load(conn: &Connection, rows: &[DetailRow]) -> Result<Linked> {
    conn.execute_batch(SCHEMA)?;
    let mut keyed: Vec<(&DetailRow, i64)> = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        let n = rows[..i].iter().filter(|o| same(o, r)).count() as i64;
        keyed.push((r, n));
    }
    let mut ins = conn.prepare("INSERT OR IGNORE INTO txn_details(source,date,amount,currency,text,n) VALUES(?,?,?,?,?,?)")?;
    for (r, n) in &keyed {
        ins.execute(params![r.describes, r.date, r.amount, r.currency, r.text, n])?;
    }
    for source in rows.iter().map(|r| r.describes.as_str()).collect::<std::collections::BTreeSet<_>>() {
        link(conn, source)?;
    }
    let mut out = Linked::default();
    let mut got = conn.prepare("SELECT raw_hash IS NOT NULL FROM txn_details WHERE source=? AND date=? AND amount=? AND currency=? AND text=? AND n=?")?;
    for (r, n) in &keyed {
        let tied: bool = got.query_row(params![r.describes, r.date, r.amount, r.currency, r.text, n], |x| x.get(0))?;
        if tied {
            out.matched += 1;
        } else {
            out.waiting += 1;
        }
    }
    Ok(out)
}

fn same(a: &DetailRow, b: &DetailRow) -> bool {
    (&a.describes, &a.date, a.amount, &a.currency, &a.text) == (&b.describes, &b.date, b.amount, &b.currency, &b.text)
}

/// Letters and digits, upper case; a `*` of a masked name stays as written.
fn plain(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric() || *c == '*').flat_map(char::to_uppercase).collect()
}

/// The list's name without its To / From.
fn listed_name(text: &str) -> String {
    let t = text.trim();
    let rest = ["to ", "from "]
        .iter()
        .find_map(|p| t.get(..p.len()).filter(|h| h.eq_ignore_ascii_case(p)).map(|_| &t[p.len()..]))
        .unwrap_or(t);
    plain(rest)
}

/// The account's name for a payment: its description up to the first run of
/// two spaces or more. None for `CR TO ...` / `CR FROM ...`, which name no one.
fn paid_name(description: &str) -> Option<String> {
    let d = description.trim();
    let up = d.to_uppercase();
    if up.starts_with("CR TO ") || up.starts_with("CR FROM ") {
        return None;
    }
    let head = d.split("  ").next().unwrap_or(d);
    Some(plain(head))
}

struct Payment {
    hash: String,
    date: chrono::NaiveDate,
    name: Option<String>,
    amount: f64,
    currency: String,
}

struct Detail {
    key: (String, f64, String, String, i64),
    date: chrono::NaiveDate,
    name: String,
}

fn cents(a: f64) -> i64 {
    (a * 100.0).round() as i64
}

/// Tie each loose detail of `source` to the payment it describes, if there is
/// exactly one it can be. One payment takes one detail and the other way
/// round. Run it whenever either side has new rows, so the order the files
/// come in doesn't matter. Only `txn_details` is written.
pub fn link(conn: &Connection, source: &str) -> Result<()> {
    if !exists(conn) {
        return Ok(());
    }
    // one payment, one detail (a merge can bring two for the same payment)
    conn.execute(
        "UPDATE txn_details SET raw_hash=NULL WHERE source=?1 AND raw_hash IS NOT NULL
           AND rowid NOT IN (SELECT MIN(rowid) FROM txn_details WHERE source=?1 AND raw_hash IS NOT NULL GROUP BY raw_hash)",
        [source],
    )?;
    // a payment that was re-keyed or dropped frees its detail
    conn.execute(
        "UPDATE txn_details SET raw_hash=NULL WHERE source=?1 AND raw_hash IS NOT NULL
           AND raw_hash NOT IN (SELECT raw_hash FROM bank_transactions WHERE source=?1)",
        [source],
    )?;
    let mut details: Vec<Detail> = conn
        .prepare("SELECT date, amount, currency, text, n FROM txn_details WHERE source=? AND raw_hash IS NULL ORDER BY date, text, n")?
        .query_map([source], |r| Ok((r.get::<_, String>(0)?, r.get::<_, f64>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, i64>(4)?)))?
        .filter_map(|r| r.ok())
        .filter_map(|(date, amount, ccy, text, n)| {
            let d = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").ok()?;
            Some(Detail { name: listed_name(&text), key: (date, amount, ccy, text, n), date: d })
        })
        .collect();
    if details.is_empty() {
        return Ok(());
    }
    details.sort_by(|a, b| a.date.cmp(&b.date));
    let mut loose: Vec<Payment> = conn
        .prepare(
            "SELECT raw_hash, txn_date, description, amount, currency FROM bank_transactions
             WHERE source=?1 AND amount IS NOT NULL AND raw_hash NOT IN (SELECT raw_hash FROM txn_details WHERE source=?1 AND raw_hash IS NOT NULL)
             ORDER BY txn_date, rowid",
        )?
        .query_map([source], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, f64>(3)?, r.get::<_, String>(4)?)))?
        .filter_map(|r| r.ok())
        .filter_map(|(hash, date, desc, amount, currency)| {
            let date = chrono::NaiveDate::parse_from_str(date.get(..10)?, "%Y-%m-%d").ok()?;
            Some(Payment { hash, date, name: paid_name(&desc), amount, currency })
        })
        .collect();
    let mut set = conn.prepare("UPDATE txn_details SET raw_hash=? WHERE source=? AND date=? AND amount=? AND currency=? AND text=? AND n=?")?;
    let in_reach = |p: &Payment, d: &Detail| {
        let days = (p.date - d.date).num_days();
        p.currency == d.key.2 && cents(p.amount) == cents(d.key.1) && (0..=DAYS).contains(&days)
    };
    for (i, d) in details.iter().enumerate() {
        let reach: Vec<usize> = (0..loose.len()).filter(|&j| in_reach(&loose[j], d)).collect();
        // the nearest day first: the earlier one on a tie (the list is read
        // oldest first, so it takes the earliest payment)
        let named = reach
            .iter()
            .copied()
            .filter(|&j| loose[j].name.as_deref().is_some_and(|n| n.len() >= MIN_NAME && d.name.starts_with(n)))
            .min_by_key(|&j| loose[j].date);
        let pick = named.or_else(|| {
            // a payment with no name is this one only if nothing else could be
            // it, and no other detail could be it either
            let [only] = reach[..] else { return None };
            if loose[only].name.is_some() {
                return None;
            }
            let rivals = details.iter().enumerate().filter(|(k, o)| *k != i && in_reach(&loose[only], o)).count();
            (rivals == 0).then_some(only)
        });
        let Some(j) = pick else { continue };
        let p = loose.remove(j);
        set.execute(params![p.hash, source, d.key.0, d.key.1, d.key.2, d.key.3, d.key.4])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_compared_plainly() {
        assert_eq!(listed_name("To Acme Homes Limited 00-1234567"), "ACMEHOMESLIMITED001234567");
        assert_eq!(listed_name("From Sam L** K*** LUNCH"), "SAML**K***LUNCH");
        assert_eq!(paid_name("ACME HOMES LIMITED       HC126C1234567890   14DEC").as_deref(), Some("ACMEHOMESLIMITED"));
        assert_eq!(paid_name("CR TO 123-456789-001     N1234"), None);
        assert_eq!(paid_name("SAM L** K***   LUNCH").as_deref(), Some("SAML**K***"));
    }
}
