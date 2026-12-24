//! `anser-server txns TEXT [--limit N]`: find bank
//! transactions by description, with the ids `override` takes.

use anser_engine::db;
use anser_engine::sources::textfmt;
use rusqlite::Connection;

const USAGE: &str = "txns [-h] [--limit LIMIT] text";

/// The lines under a split payment: each part, then what stays in its own
/// category. Nothing for a payment that isn't split (or whose split no
/// longer fits its amount: it reads whole).
pub fn parts_lines(conn: &Connection, source: &str, raw_hash: &str, amount: f64) -> Vec<String> {
    let splits = anser_engine::categories::load_splits(conn);
    let Some(parts) = splits.get(&(source.to_string(), raw_hash.to_string())) else { return vec![] };
    let Some(rest) = anser_core::split::rest(amount, parts) else { return vec![] };
    let own: String = conn
        .query_row("SELECT category FROM txn_overrides WHERE source = ? AND raw_hash = ?", [source, raw_hash], |r| r.get(0))
        .unwrap_or_else(|_| "Other".into());
    let mut out: Vec<String> = parts
        .iter()
        .map(|p| {
            let share = p.share.map(|s| format!(" x{}", textfmt::format_g(s))).unwrap_or_default();
            format!("       split {:>11}  {}{share}", textfmt::format_thousands(p.amount, 2), p.category)
        })
        .collect();
    out.push(format!("       rest  {:>11}  {own}", textfmt::format_thousands(rest, 2)));
    out
}

pub fn run(args: &[String]) -> anyhow::Result<()> {
    let mut text: Option<String> = None;
    let mut limit: i64 = 20;
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if let Some(v) = a.strip_prefix("--limit=") {
            limit = super::args::int(USAGE, "--limit", v);
        } else if a == "--limit" {
            let v = it.next().unwrap_or_else(|| super::args::usage_error(USAGE, "argument --limit: expected one argument"));
            limit = super::args::int(USAGE, "--limit", v);
        } else if text.is_none() && !(a.starts_with('-') && a.len() > 1) {
            text = Some(a.clone());
        } else {
            super::args::usage_error(USAGE, &format!("unrecognized arguments: {a}"));
        }
    }
    let Some(text) = text else {
        super::args::usage_error(USAGE, "the following arguments are required: text")
    };
    let conn = db::open()?;
    let mut st = conn.prepare(
        "SELECT id, txn_date, source, amount, currency, category, share, description, raw_hash \
         FROM bank_transactions WHERE lower(description) LIKE ? ORDER BY txn_date DESC LIMIT ?",
    )?;
    let rows = st.query_map((format!("%{}%", text.to_lowercase()), limit), |r| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<f64>>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, Option<String>>(5)?,
            r.get::<_, Option<f64>>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
        ))
    })?;
    // collected first: the statement borrows the connection the parts are read with
    let rows: Vec<_> = rows.collect::<rusqlite::Result<_>>()?;
    for (id, date, source, amount, ccy, cat, share, desc, raw_hash) in rows {
        let share = share.map(|s| format!(" x{}", textfmt::format_g(s))).unwrap_or_default();
        let amount_raw = amount.unwrap_or(0.0);
        let amount = textfmt::format_thousands(amount_raw, 2);
        println!(
            "{id:6} {} {source:11} {amount:>11} {ccy}  {}{share}  {}",
            textfmt::prefix_chars(&date, 10),
            cat.filter(|c| !c.is_empty()).as_deref().unwrap_or("Other"),
            textfmt::prefix_chars(&desc, 50)
        );
        for line in parts_lines(&conn, &source, &raw_hash, amount_raw) {
            println!("{line}");
        }
    }
    Ok(())
}
