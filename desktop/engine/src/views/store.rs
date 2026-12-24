//! The tables the views scan over and over, read once per Ctx. Rather than a
//! dozen differently filtered SELECTs over bank_transactions per bundle,
//! the rows are loaded in one pass (rowid order, which is what those
//! unindexed scans return) and filtered in memory -- reading the rows was
//! costing more than all the math.

use std::collections::HashMap;

use rusqlite::Connection;

use anser_core::split::Part;

use super::{get_f64, get_str, take_chars};

/// One bank_transactions row.
#[derive(Clone, Debug)]
pub struct BankRow {
    pub id: i64,
    pub source: String,
    pub account: String,
    pub currency: String,
    pub txn_date: String,
    pub amount: Option<f64>,
    pub balance: Option<f64>,
    pub description: String,
    pub category: Option<String>,
    pub share: Option<f64>,
    /// txn_overrides.note of the row (hand categorization), if any
    pub note: Option<String>,
}

impl BankRow {
    /// substr(txn_date,1,7)
    pub fn ym(&self) -> &str {
        take_chars(&self.txn_date, 7)
    }

    /// COALESCE(category,'Other')
    pub fn cat(&self) -> &str {
        self.category.as_deref().unwrap_or("Other")
    }

    /// COALESCE(share,1)
    pub fn share1(&self) -> f64 {
        self.share.unwrap_or(1.0)
    }

    pub fn is(&self, category: &str) -> bool {
        self.category.as_deref() == Some(category)
    }
}

/// What the payments' own override rows say of them: the note and the parts.
struct Own {
    source: String,
    note: Option<String>,
    parts: Vec<Part>,
}

pub fn load_bank(conn: &Connection) -> Vec<BankRow> {
    // raw_hash -> [(source, note, parts)]: looked up by the row's borrowed
    // hash, so the scan below allocates nothing for rows without either
    let mut own: HashMap<String, Vec<Own>> = HashMap::new();
    let split = if crate::categories::has_split(conn) { "split" } else { "NULL" };
    let sql = format!("SELECT source, raw_hash, note, {split} FROM txn_overrides WHERE note IS NOT NULL OR {split} IS NOT NULL");
    if let Ok(mut s) = conn.prepare(&sql) {
        if let Ok(rows) = s.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?))) {
            for (source, hash, note, parts) in rows.flatten() {
                own.entry(hash).or_default().push(Own { source, note, parts: anser_core::split::parse(parts.as_deref()) });
            }
        }
    }
    let sql = "SELECT id, source, account, currency, txn_date, amount, balance, description, category, share, raw_hash \
               FROM bank_transactions ORDER BY rowid";
    let Ok(mut stmt) = conn.prepare(sql) else { return vec![] };
    let mut out = Vec::new();
    let rows = stmt.query_map([], |r| {
        let source = get_str(r, 1).unwrap_or_default();
        let mine = if own.is_empty() {
            None
        } else {
            let hash = match r.get_ref_unwrap(10) {
                rusqlite::types::ValueRef::Text(t) => std::str::from_utf8(t).ok(),
                _ => None,
            };
            hash.and_then(|h| own.get(h)).and_then(|v| v.iter().find(|o| o.source == source))
        };
        let row = BankRow {
            id: r.get::<_, Option<i64>>(0)?.unwrap_or(0),
            account: get_str(r, 2).unwrap_or_default(),
            currency: get_str(r, 3).unwrap_or_default(),
            txn_date: get_str(r, 4).unwrap_or_default(),
            amount: get_f64(r, 5),
            balance: get_f64(r, 6),
            description: get_str(r, 7).unwrap_or_default(),
            category: get_str(r, 8),
            share: get_f64(r, 9),
            note: mine.and_then(|o| o.note.clone()),
            source,
        };
        Ok((row, mine.map(|o| o.parts.as_slice()).unwrap_or(&[])))
    });
    let Ok(rows) = rows else { return vec![] };
    for (row, parts) in rows.flatten() {
        expand(row, parts, &mut out);
    }
    out
}

/// A split payment as one row per part, the rest first. The ledger's own
/// running balance stays right: only the last of them carries the payment's
/// balance, each earlier one that less the amounts after it (None stays
/// None). A part's note, else the payment's. A payment without parts, or
/// whose parts no longer fit its amount, stays one row.
pub fn expand(row: BankRow, parts: &[Part], out: &mut Vec<BankRow>) {
    let pieces = match row.amount.filter(|_| !parts.is_empty()) {
        Some(amount) => anser_core::split::pieces(amount, parts),
        None => vec![],
    };
    if pieces.len() < 2 {
        out.push(row);
        return;
    }
    let mut after = 0.0;
    let first = out.len();
    for (amount, part) in pieces.iter().rev() {
        let mut piece = row.clone();
        piece.amount = Some(*amount);
        piece.balance = row.balance.map(|b| if after == 0.0 { b } else { ((b - after) * 1e8).round() / 1e8 });
        if let Some(p) = part {
            piece.category = Some(p.category.clone());
            piece.share = p.share;
            piece.note = p.note.clone().or_else(|| row.note.clone());
        }
        after += amount;
        out.push(piece);
    }
    out[first..].reverse();
}
