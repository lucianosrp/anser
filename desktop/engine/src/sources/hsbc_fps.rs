//! HSBC's list of FPS transfers: its own export of the transfers alone, with
//! the full name of whoever was paid or paid us. Every one of them is also in
//! the current account's export (`hsbc`), a day or so later, under a name cut
//! to fit. This list books nothing: its rows only say more about those
//! payments (`details`).
//!
//! Columns: Transaction date (dd/mm/yyyy), Description ("To Acme Homes Limited
//! 00-1234567", "From Sam Lee LUNCH"), Billing amount ("-1,234.50" followed by
//! a tab), Billing currency.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, Result};
use chrono::NaiveDate;

use super::csvread::{cast_f64, dict_rows};
use super::{has_all, sniff_header, BalanceMethod, DetailRow, FileSource, Kind, Parsed, SourceSpec};

pub struct HsbcFpsSource;

/// The ledger these rows describe.
pub const DESCRIBES: &str = "hsbc";

static SPEC: SourceSpec = SourceSpec {
    key: "hsbc_fps",
    kind: Kind::Details,
    currency: None,
    balance_method: BalanceMethod::None,
    cashflow: false,
    label: "HSBC FPS list",
};

const COLUMNS: [&str; 4] = ["Transaction date", "Description", "Billing amount", "Billing currency"];

/// The current account's file has a Balance, the card's a Post date and a
/// merchant list a Merchant name: none of those is this list.
const NOT_THESE: [&str; 3] = ["Post date", "Balance", "Merchant name"];

impl FileSource for HsbcFpsSource {
    fn spec(&self) -> &SourceSpec {
        &SPEC
    }

    fn matches(&self, path: &Path) -> bool {
        let header = sniff_header(path);
        has_all(&header, &COLUMNS) && !NOT_THESE.iter().any(|c| header.contains(*c))
    }

    fn parse(&self, paths: &[PathBuf]) -> Result<Parsed> {
        let mut out = Vec::new();
        for f in paths {
            // the amounts end in a stray tab
            let raw: Vec<u8> = std::fs::read(f)?.into_iter().filter(|b| *b != b'\t').collect();
            let (header, rows) = dict_rows(&raw)?;
            let col = |name: &str| header.iter().position(|h| h == name).ok_or_else(|| anyhow!("column {name:?} not found"));
            let (d, desc, amt, ccy) = (col(COLUMNS[0])?, col(COLUMNS[1])?, col(COLUMNS[2])?, col(COLUMNS[3])?);
            for r in rows {
                let Some(date) = &r[d] else { continue };
                let date = NaiveDate::parse_from_str(date.trim(), "%d/%m/%Y")
                    .map_err(|_| anyhow!("{}: bad Transaction date {date:?}", f.display()))?;
                let amount = cast_f64(&r[amt].as_ref().map(|s| s.replace(',', "").trim().to_string()))?;
                let text = r[desc].as_deref().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
                let (Some(amount), false) = (amount, text.is_empty()) else { continue };
                let currency = r[ccy].as_deref().map(str::trim).filter(|c| !c.is_empty()).unwrap_or("HKD").to_uppercase();
                out.push(DetailRow { describes: DESCRIBES.into(), date: date.format("%Y-%m-%d").to_string(), amount, currency, text });
            }
        }
        Ok(Parsed::Details(out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(dir: &Path, name: &str, text: &str) -> PathBuf {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        p
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("anser-fps-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn reads_the_list_with_its_tabs_and_crlf() {
        let d = tmp("parse");
        let p = file(
            &d,
            "fps.csv",
            "Transaction date,Description,Billing amount,Billing currency\r\n\
             14/12/2026,To Acme Homes Limited 00-1234567,\"-1,234.50\"\t,HKD\r\n\
             15/12/2026,From Sam Lee  LUNCH,\"80.00\"\t,HKD\r\n",
        );
        let src = HsbcFpsSource;
        assert!(src.matches(&p));
        let Parsed::Details(rows) = src.parse(&[p]).unwrap() else { panic!("not details") };
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].date.as_str(), rows[0].amount, rows[0].text.as_str()), ("2026-12-14", -1234.5, "To Acme Homes Limited 00-1234567"));
        assert_eq!((rows[1].amount, rows[1].text.as_str(), rows[1].currency.as_str()), (80.0, "From Sam Lee LUNCH", "HKD"));
        assert_eq!(rows[0].describes, "hsbc");
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn only_this_header_matches() {
        let d = tmp("header");
        let fps = file(&d, "a.csv", "Transaction date,Description,Billing amount,Billing currency\n");
        let account = file(&d, "transactionhistory.csv", "Date,Description,Billing amount,Balance\n");
        let card = file(&d, "card.csv", "Transaction date,Post date,Description,Billing amount,Credit / Debit\n");
        let wide = file(&d, "b.csv", "Transaction date,Description,Billing amount,Billing currency,Balance\n");
        let src = HsbcFpsSource;
        assert!(src.matches(&fps));
        assert!(!src.matches(&account) && !src.matches(&card) && !src.matches(&wide));
        // and the registry gives each its own source
        let key = |p: &Path| crate::sources::source_for(p).map(|s| s.spec().key);
        assert_eq!(key(&fps), Some("hsbc_fps"));
        assert_eq!(key(&account), Some("hsbc"));
        assert_eq!(key(&card), Some("hsbc_card"));
        let _ = std::fs::remove_dir_all(d);
    }
}
