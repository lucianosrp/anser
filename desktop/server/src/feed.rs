//! The live MarketFeed: the views' network seam (engine views/feed.rs) on
//! top of the engine fetchers. Under ANSER_OFFLINE=1 the views never see
//! it (views::Ctx::new swaps in feed::Offline), and the fetchers refuse the
//! network on their own anyway.
//!
//! * fx_monthly      -> fetch::fx::fetch_exchange_rates (frankfurter)
//! * equity_ohlc/now -> fetch::prices (Yahoo)
//! * crypto_prices   -> fetch::live::cached_live_prices (3s bound, 60s TTL)
//! * exchange_balances -> fetch::live::sweep (every source + the equity
//!   proxy quote in parallel, one 3s deadline). The proxy quote it gathered
//!   is kept, so the valuation's equity_now(proxy) right after the sweep
//!   doesn't pay a second round trip.
//!
//! [`REQUEST_FEED`] is the same feed for HTTP requests, which must not wait
//! on someone else's server when there is something to show:
//!
//! * the crypto tickers and the quotes come from what was fetched last,
//!   refetched behind the request when old;
//! * this month's rate and a symbol's newest closes ([`Want`]) are fetched
//!   and stored behind it (one worker per user, [`RETRY`] apart), which then
//!   warms the views again;
//! * what the database has nothing of (the first file in a new currency) is
//!   still fetched on the spot: without it the amounts would be wrong. One
//!   that failed isn't waited for again until [`RETRY_NEEDED`] has passed.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use chrono::NaiveDate;

use anser_engine::views::feed::{Bar, MarketFeed, Want};
use anser_engine::views::{fx, prices};
use anser_engine::{config, db, fetch};

/// The live valuation's wait on its parallel fetches, and
/// live_or_cached_prices' timeout.
const LIVE_TIMEOUT: Duration = Duration::from_secs(3);
/// How long a fetched quote (the sweep's, usually) stands in for a fresh
/// equity_now call.
const QUOTE_TTL: Duration = Duration::from_secs(10);
/// A request that uses a quote older than this has it refetched behind.
const QUOTE_REFRESH: Duration = Duration::from_secs(15 * 60);
/// Past this a request takes the last daily close instead.
const QUOTE_MAX_AGE: Duration = Duration::from_secs(24 * 3600);
/// The least time between two refreshes of one thing behind requests.
const RETRY: Duration = Duration::from_secs(3600);
/// The least time between two fetches a request has to wait for.
const RETRY_NEEDED: Duration = Duration::from_secs(600);
/// Past this, request paths stop serving the last tickers as live and fall
/// back to the snapshot (flagged stale): the refetches have been failing.
const PRICES_MAX_AGE: Duration = Duration::from_secs(300);

pub struct LiveFeed {
    /// wait for the tickers (CLI, MCP, the background live refresh), or
    /// serve what's cached and refetch behind (HTTP requests)
    blocking: bool,
}

/// symbol -> its last quote.
static QUOTES: Mutex<BTreeMap<String, (Instant, f64)>> = Mutex::new(BTreeMap::new());

/// Bumped when a quote fetched behind a request landed (MarketFeed::epoch).
static EPOCH: AtomicU64 = AtomicU64::new(0);

/// Waits on the network (bounded): the CLI, MCP and the server's
/// background live refresh.
pub static FEED: LiveFeed = LiveFeed { blocking: true };

/// What HTTP requests fetch through (module docs).
pub static REQUEST_FEED: LiveFeed = LiveFeed { blocking: false };

fn quote(symbol: &str) -> Option<(Duration, f64)> {
    QUOTES.lock().ok()?.get(symbol).map(|(at, px)| (at.elapsed(), *px))
}

fn keep_quote(symbol: &str, px: f64) {
    if let Ok(mut q) = QUOTES.lock() {
        q.insert(symbol.into(), (Instant::now(), px));
    }
}

/// What the worker behind the requests fetches.
#[derive(Clone, Debug, PartialEq)]
enum Job {
    Store(Want),
    Quote(String),
}

/// (the user's database, what) -> when it was last tried.
static TRIED: Mutex<BTreeMap<(PathBuf, String), Instant>> = Mutex::new(BTreeMap::new());

/// Claims a try at `what` for this user: false when the last one was less
/// than `every` ago.
fn claim(what: String, every: Duration) -> bool {
    let Ok(mut tried) = TRIED.lock() else { return false };
    tried.retain(|_, at| at.elapsed() < RETRY);
    let key = (config::db_path(), what);
    if tried.get(&key).is_some_and(|at| at.elapsed() < every) {
        return false;
    }
    tried.insert(key, Instant::now());
    true
}

/// The coins' month-end closes and BTC's daily and weekly candles, once a day
/// per ledger with coins. True: new ones are stored. Waits on the network: for
/// background threads.
pub fn refresh_coin_prices() -> bool {
    let today = config::utc_today();
    let Ok(conn) = db::open() else { return false };
    if config::offline() || !fetch::prices::coin_prices_due(&conn, today).unwrap_or(false) || !claim("coin prices".into(), RETRY_NEEDED) {
        return false;
    }
    match fetch::prices::refresh_coin_prices(&conn, today) {
        Ok(()) => true,
        Err(e) => {
            crate::log::log(&format!("[live] coin prices: {e}"));
            false
        }
    }
}

/// The jobs waiting, per user (its db path). An entry means its worker runs.
static QUEUE: Mutex<BTreeMap<PathBuf, Vec<Job>>> = Mutex::new(BTreeMap::new());

/// Hands `job` to this user's worker, starting it if needed.
fn fetch_behind(job: Job) {
    let key = config::db_path();
    {
        let Ok(mut q) = QUEUE.lock() else { return };
        if let Some(jobs) = q.get_mut(&key) {
            jobs.push(job);
            return;
        }
        q.insert(key.clone(), vec![job]);
    }
    let k = key.clone();
    // the tenant goes with it: the rows land in this user's database
    let spawned = anser_engine::tenant::spawn("market-refresh", move || {
        let mut changed = false;
        while let Some(job) = next_job(&k) {
            // (a panic must not leave the entry behind: nothing would run again)
            changed |= std::panic::catch_unwind(|| run_job(&job, &FEED)).unwrap_or(false);
        }
        if changed {
            crate::server::warm_views_async();
        }
    });
    if spawned.is_err() {
        if let Ok(mut q) = QUEUE.lock() {
            q.remove(&key);
        }
    }
}

/// The next job, or None and the worker is done (its entry goes with it).
fn next_job(key: &PathBuf) -> Option<Job> {
    let mut q = QUEUE.lock().ok()?;
    let jobs = q.get_mut(key)?;
    if jobs.is_empty() {
        q.remove(key);
        return None;
    }
    Some(jobs.remove(0))
}

/// Fetches one job's data through `feed` and stores it. False: it failed,
/// and what is cached stays.
fn run_job(job: &Job, feed: &dyn MarketFeed) -> bool {
    match job {
        Job::Quote(symbol) => {
            let Ok(px) = feed.equity_now(symbol) else { return false };
            keep_quote(symbol, px);
            EPOCH.fetch_add(1, Ordering::SeqCst);
        }
        Job::Store(Want::Fx { base, quote, start, end }) => {
            let Ok(rows) = feed.fx_monthly(base, quote, *start, *end) else { return false };
            let Ok(conn) = db::open() else { return false };
            fx::upsert_rates(&conn, base, quote, &rows);
        }
        Job::Store(Want::Bars { symbol, range, want_ccy }) => {
            let Ok(bars) = feed.equity_ohlc(symbol, range, want_ccy.as_deref()) else { return false };
            let Ok(conn) = db::open() else { return false };
            prices::upsert_equity_bars(&conn, symbol, &bars, want_ccy.as_deref());
        }
    }
    true
}

impl MarketFeed for LiveFeed {
    fn behind(&self, want: Want) -> bool {
        if self.blocking {
            return false;
        }
        if claim(format!("{want:?}"), RETRY) {
            fetch_behind(Job::Store(want));
        }
        true
    }

    fn epoch(&self) -> u64 {
        EPOCH.load(Ordering::SeqCst)
    }

    fn fx_monthly(&self, base: &str, quote: &str, start: NaiveDate, end: NaiveDate) -> Result<Vec<(NaiveDate, f64)>> {
        if !self.blocking && !claim(format!("fx {base} {quote} {start} {end}"), RETRY_NEEDED) {
            bail!("{base}/{quote} was just tried");
        }
        Ok(fetch::fx::fetch_exchange_rates(start, end, base, quote)?.into_iter().collect())
    }

    fn equity_ohlc(&self, symbol: &str, range: &str, want_ccy: Option<&str>) -> Result<BTreeMap<String, Bar>> {
        if !self.blocking && !claim(format!("bars {symbol} {range} {want_ccy:?}"), RETRY_NEEDED) {
            bail!("{symbol} was just tried");
        }
        fetch::prices::equity_ohlc(symbol, range, want_ccy)
    }

    fn equity_now(&self, symbol: &str) -> Result<f64> {
        let last = quote(symbol);
        if self.blocking {
            if let Some((_, px)) = last.filter(|(age, _)| *age < QUOTE_TTL) {
                return Ok(px);
            }
            let px = fetch::prices::equity_now(symbol)?;
            keep_quote(symbol, px);
            return Ok(px);
        }
        if last.is_none_or(|(age, _)| age >= QUOTE_REFRESH) && claim(format!("quote {symbol}"), RETRY_NEEDED) {
            fetch_behind(Job::Quote(symbol.into()));
        }
        match last {
            Some((age, px)) if age < QUOTE_MAX_AGE => Ok(px),
            _ => bail!("no recent quote for {symbol} yet"),
        }
    }

    fn crypto_prices(&self, assets: &[String]) -> Result<BTreeMap<String, f64>> {
        if self.blocking {
            fetch::live::cached_live_prices(assets, LIVE_TIMEOUT)
        } else {
            fetch::live::swr_live_prices(assets, LIVE_TIMEOUT, PRICES_MAX_AGE)
        }
    }

    fn exchange_balances(&self) -> Result<Vec<(String, BTreeMap<String, f64>)>> {
        let sweep = fetch::live::sweep(LIVE_TIMEOUT);
        if let Some((sym, px)) = sweep.equity_now {
            keep_quote(&sym, px);
        }
        if !sweep.ok {
            bail!("a live balance source failed or timed out");
        }
        Ok(sweep.balances.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers with fixed data.
    struct Fixed;

    impl MarketFeed for Fixed {
        fn fx_monthly(&self, _: &str, _: &str, start: NaiveDate, _: NaiveDate) -> Result<Vec<(NaiveDate, f64)>> {
            Ok(vec![(start, 8.75)])
        }
        fn equity_ohlc(&self, _: &str, _: &str, _: Option<&str>) -> Result<BTreeMap<String, Bar>> {
            Ok(BTreeMap::from([("2026-09-18".to_string(), (1.0, 2.0, 0.5, 1.5))]))
        }
        fn equity_now(&self, _: &str) -> Result<f64> {
            Ok(42.0)
        }
    }

    #[test]
    fn jobs_land_in_the_database_and_quotes_move_the_epoch() {
        let home = std::env::temp_dir().join(format!("anser-feed-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let tenant = anser_engine::tenant::Tenant::user_at(7, &home);
        tenant.enter(|| {
            drop(db::connect(&config::db_path()).unwrap());
            let month = NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();
            assert!(run_job(&Job::Store(Want::Fx { base: "EUR".into(), quote: "HKD".into(), start: month, end: month }), &Fixed));
            assert!(run_job(&Job::Store(Want::Bars { symbol: "TST".into(), range: "1y".into(), want_ccy: Some("USD".into()) }), &Fixed));
            let conn = db::open().unwrap();
            let rate: f64 = conn.query_row("SELECT rate FROM fx_rates WHERE base='EUR' AND quote='HKD' AND month='2026-09-01'", [], |r| r.get(0)).unwrap();
            assert_eq!(rate, 8.75);
            assert_eq!(prices::load_equity_prices(&conn, "TST").last_close(), Some(1.5));

            let before = REQUEST_FEED.epoch();
            assert!(run_job(&Job::Quote("TST".into()), &Fixed));
            assert!(REQUEST_FEED.epoch() > before);
            // a request gets the kept quote, without the network
            assert_eq!(REQUEST_FEED.equity_now("TST").unwrap(), 42.0);
            // what failed leaves everything as it is
            assert!(!run_job(&Job::Quote("TST".into()), &anser_engine::views::Offline));
        });
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn one_try_per_user_at_a_time() {
        let dir = std::env::temp_dir();
        let a = anser_engine::tenant::Tenant::user_at(8, &dir.join("feed-a"));
        let b = anser_engine::tenant::Tenant::user_at(9, &dir.join("feed-b"));
        assert!(a.enter(|| claim("x".into(), RETRY)));
        assert!(!a.enter(|| claim("x".into(), RETRY)));
        assert!(b.enter(|| claim("x".into(), RETRY)), "each user's database needs its own copy");
        assert!(a.enter(|| claim("x".into(), Duration::ZERO)));
    }
}
