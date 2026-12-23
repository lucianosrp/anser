//! The market-data seam: every network read the views need (monthly FX,
//! equity OHLC / quotes, live crypto prices, exchange balances) as one
//! trait. The server's fetchers implement it; the views only ever see
//! Ok(data) or Err, and on Err take their cache fallback.

use std::collections::BTreeMap;

use anyhow::{bail, Result};
use chrono::NaiveDate;

/// One daily bar in the symbol's major currency unit: (open, high, low, close).
pub type Bar = (f64, f64, f64, f64);

/// Data a view holds an older, usable copy of and would like fresher.
#[derive(Clone, Debug, PartialEq)]
pub enum Want {
    /// this month's rate of a pair, over start..=end
    Fx { base: String, quote: String, start: NaiveDate, end: NaiveDate },
    /// a symbol's daily bars, as [`MarketFeed::equity_ohlc`] takes them
    Bars { symbol: String, range: String, want_ccy: Option<String> },
}

pub trait MarketFeed: Send + Sync {
    /// Asked before a refresh of something the database already has an older
    /// copy of. True: the feed fetches and stores it behind the caller, who
    /// goes on with the older copy (a request never waits on it). False: the
    /// caller fetches now. Never asked when there is nothing to show yet.
    fn behind(&self, want: Want) -> bool {
        let _ = want;
        false
    }

    /// Moves when something the views use but the database doesn't hold (a
    /// quote fetched behind a request) changed: part of the fingerprint, so
    /// the views computed without it are computed again.
    fn epoch(&self) -> u64 {
        0
    }

    /// One rate per month (the month's last daily
    /// rate) for base->quote over start..=end, as (month start, rate).
    fn fx_monthly(&self, base: &str, quote: &str, start: NaiveDate, end: NaiveDate) -> Result<Vec<(NaiveDate, f64)>> {
        let _ = (base, quote, start, end);
        bail!("offline")
    }

    /// {'YYYY-MM-DD': bar} daily bars of `symbol` over a
    /// Yahoo range ('1y', '5y', '10y'), pinned to the listing in `want_ccy`.
    fn equity_ohlc(&self, symbol: &str, range: &str, want_ccy: Option<&str>) -> Result<BTreeMap<String, Bar>> {
        let _ = (symbol, range, want_ccy);
        bail!("offline")
    }

    /// The current price of `symbol`, major unit.
    fn equity_now(&self, symbol: &str) -> Result<f64> {
        let _ = symbol;
        bail!("offline")
    }

    /// Current USD price per asset (stables = 1.0; a
    /// symbol absent from a successful response is 0.0). Err on transport
    /// failure -- the caller falls back to the last balance snapshot.
    fn crypto_prices(&self, assets: &[String]) -> Result<BTreeMap<String, f64>> {
        let _ = assets;
        bail!("offline")
    }

    /// Every connected source's live_balances() as (source key, {asset: amount}),
    /// each within the 3s budget. Err when any source failed or timed out
    /// (the views then fall back to the snapshot).
    fn exchange_balances(&self) -> Result<Vec<(String, BTreeMap<String, f64>)>> {
        bail!("offline")
    }
}

/// No network: every fetch fails, so every view serves its cache.
#[derive(Clone, Copy, Debug, Default)]
pub struct Offline;

impl MarketFeed for Offline {}
