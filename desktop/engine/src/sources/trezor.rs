//! Trezor cold-wallet parser ->
//! crypto_events (coin deltas + USD cost basis).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};

use super::csvread::{cast_f64, read_table};
use super::{has_all, name_lower, sniff_header, BalanceMethod, CryptoRow, FileSource, Kind, Parsed, SourceSpec};

const TREZOR_HEADERS: [&str; 5] = ["Timestamp", "Transaction ID", "Amount", "Amount unit", "Fiat (USD)"];

/// The coin of an "Amount unit", and what one unit is of it. Suite can show
/// Bitcoin in satoshis; an export without the column is a Bitcoin account's.
fn coin(unit: &str) -> (String, f64) {
    match unit.trim().to_uppercase().as_str() {
        "" => ("BTC".into(), 1.0),
        "SAT" | "SATS" => ("BTC".into(), 1e-8),
        u => (u.into(), 1.0),
    }
}

pub struct TrezorSource;

static SPEC: SourceSpec = SourceSpec {
    key: "trezor",
    kind: Kind::CryptoWallet,
    currency: None,
    balance_method: BalanceMethod::Reported,
    cashflow: false,
    label: "Trezor (cold wallet)",
};

impl FileSource for TrezorSource {
    fn spec(&self) -> &SourceSpec {
        &SPEC
    }

    fn matches(&self, path: &Path) -> bool {
        name_lower(path).starts_with("bitcoin") || has_all(&sniff_header(path), &TREZOR_HEADERS)
    }

    fn parse(&self, paths: &[PathBuf]) -> Result<Parsed> {
        // rows are unique on (ts, txid, coin); of a duplicate group the first
        // one is kept. Rows of one tx id and coin carry the same type and
        // amount in every export seen so far; a token transfer has a second
        // row, for the coin that paid its fee.
        let mut seen: HashSet<(Option<i64>, Option<String>, String)> = HashSet::new();
        let mut out = Vec::new();
        for f in paths {
            let t = read_table(&std::fs::read(f)?)?;
            let (ts_c, ty, amt, fiat, txid, label) = (
                t.col("Timestamp")?,
                t.col("Type")?,
                t.col("Amount")?,
                t.col("Fiat (USD)")?,
                t.col("Transaction ID")?,
                t.col("Label")?,
            );
            let unit = t.col("Amount unit").ok();
            for r in &t.rows {
                let ts = match &r[ts_c] {
                    None => None,
                    Some(s) => Some(
                        s.parse::<i64>().map_err(|_| anyhow!("{}: bad Timestamp {s:?}", f.display()))? * 1000,
                    ),
                };
                let (asset, scale) = coin(unit.and_then(|u| r[u].as_deref()).unwrap_or(""));
                if !seen.insert((ts, r[txid].clone(), asset.clone())) {
                    continue;
                }
                let ts = ts.ok_or_else(|| anyhow!("{}: row without Timestamp", f.display()))?;
                let amount = cast_f64(&r[amt])?.map(|a| a * scale);
                let usd = cast_f64(&r[fiat].as_ref().map(|s| s.replace(',', "").trim_matches('"').to_string()))?;
                // RECV credits the wallet, anything else (SENT, ...) debits it
                let delta = match amount {
                    Some(a) if r[ty].as_deref() == Some("RECV") => a,
                    Some(a) => -a,
                    None => anyhow::bail!("{}: row without Amount", f.display()),
                };
                let detail = match (&r[ty], &r[label]) {
                    (Some(t), Some(l)) if !l.is_empty() => Some(format!("{t}: {l}")),
                    (Some(t), Some(_)) | (Some(t), None) => Some(t.clone()),
                    (None, _) => None,
                };
                let detail = match (detail, &r[txid]) {
                    (Some(d), Some(id)) => {
                        let short: String = id.chars().take(12).collect();
                        format!("{d} txid={short}")
                    }
                    _ => String::new(), // concat_str with a null is null -> ""
                };
                out.push(CryptoRow { ts, asset, delta, usd, kind: "trezor-tx".into(), detail });
            }
        }
        Ok(Parsed::Crypto(out))
    }
}
