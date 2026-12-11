//! The data the pages draw: the local replica (the SQLite ledger and the
//! export bundle the GPUI app syncs into its profile folder), read once at
//! start, off the UI thread.
//!
//! This app doesn't sync yet: it reads the copy the GPUI app keeps current
//! (`finance_core::cache`). `--demo` builds the demo household (made-up data)
//! into the demo profile's folder first, as the GPUI app's demo does.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context as _, Result};
use chrono::NaiveDate;
use finance_core::{Bundle, Ledger, cache, filter::Trips, recurring, search::Searcher};
use serde::Deserialize;

static DEMO: AtomicBool = AtomicBool::new(false);

/// `--demo`: open the demo household instead of the active profile.
pub fn set_demo(on: bool) {
    DEMO.store(on, Ordering::Relaxed);
}

pub fn demo() -> bool {
    DEMO.load(Ordering::Relaxed)
}

/// Everything a page reads, loaded together.
pub struct Store {
    pub bundle: Bundle,
    pub ledger: Ledger,
    pub series: Vec<recurring::Series>,
    pub budgets: BTreeMap<String, f64>,
    /// spending per month and category (`finance_core::budget`), for Budgets
    pub by_month: finance_core::budget::ByMonth,
    pub calendar: Calendar,
    /// what `trip:` can name (the trips travel finds)
    pub trips: Trips,
    /// the Transactions search (its matcher keeps buffers between keystrokes)
    pub searcher: RefCell<Searcher>,
}

/// One load: a signal holds it, and compares it by identity.
impl PartialEq for Store {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other)
    }
}

/// Why there is nothing to show.
#[derive(Clone, Debug, PartialEq)]
pub enum Missing {
    /// The copy is encrypted with a passphrase and the keyring has no key.
    Locked,
    /// No copy yet (never synced), or it couldn't be read.
    NoCopy(String),
}

/// Load the local copy (blocking: call it off the UI thread).
pub fn load() -> Result<Store, Missing> {
    let dir = if demo() {
        let dir = finance_core::profiles::dir_of(finance_core::demo::ID);
        finance_engine::demo::write(&dir, today()).map_err(|e| Missing::NoCopy(format!("the demo couldn't be built: {e:#}")))?;
        dir
    } else {
        // a keyring-kept key unlocks at once; a passphrase copy needs
        // FINANCE_DESKTOP_PASSPHRASE until this app has its unlock screen
        if finance_core::replica::unlock_for_tools().is_err() && finance_core::replica::locked() {
            return Err(Missing::Locked);
        }
        cache::dir()
    };
    read(dir).map_err(|e| Missing::NoCopy(format!("{e:#}")))
}

fn read(dir: PathBuf) -> Result<Store> {
    let ledger = Ledger::load(&dir.join("finance.db")).context("reading the ledger")?;
    let bundle = Bundle::load(&dir.join("export.json")).context("reading the export bundle")?;
    // settings the server keeps (budgets, the calendar) ride in the bundle
    finance_core::user_settings::set_from_bundle(&bundle);
    let series = recurring::detect(&ledger);
    let trips = Trips::from_trips(&finance_core::travel::discover(&ledger));
    let mut searcher = Searcher::default();
    searcher.set_trips(trips.clone());
    let by_month = finance_core::budget::by_month(&ledger);
    Ok(Store { budgets: budgets(), by_month, calendar: Calendar::load(), bundle, ledger, series, trips, searcher: RefCell::new(searcher) })
}

/// Today, for the running month. `FINANCE_DESKTOP_TODAY=2026-09-18` pins it
/// (dev and screenshots), as in the GPUI app.
pub fn today() -> NaiveDate {
    std::env::var("FINANCE_DESKTOP_TODAY").ok()
        .and_then(|d| NaiveDate::parse_from_str(&d, "%Y-%m-%d").ok())
        .unwrap_or_else(|| chrono::Local::now().date_naive())
}

fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_default().join("finance-desktop")
}

/// Monthly budgets per category: the server's (user_settings), else
/// `budgets.toml` next to theme.toml (`FINANCE_DESKTOP_BUDGETS` moves it).
/// The Budgets page writes them (pages/budgets.rs).
pub fn budgets_path() -> PathBuf {
    std::env::var_os("FINANCE_DESKTOP_BUDGETS").map(PathBuf::from).unwrap_or_else(|| config_dir().join("budgets.toml"))
}

fn budgets() -> BTreeMap<String, f64> {
    #[derive(Default, Deserialize)]
    #[serde(default)]
    struct File {
        monthly: BTreeMap<String, f64>,
    }
    if let Some(v) = finance_core::user_settings::get("budgets") {
        return serde_json::from_value::<File>(v).unwrap_or_default().monthly;
    }
    std::fs::read_to_string(budgets_path()).ok().and_then(|s| toml::from_str::<File>(&s).ok()).unwrap_or_default().monthly
}

/// The cash-flow calendar's settings (`calendar.toml`, or the server's):
/// the accounts the balance follows and the user's own entries.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Calendar {
    pub accounts: Vec<String>,
    #[serde(rename = "entry")]
    pub entries: Vec<recurring::Manual>,
}

impl Calendar {
    fn load() -> Self {
        if let Some(v) = finance_core::user_settings::get("calendar") {
            return serde_json::from_value(v).unwrap_or_default();
        }
        let path = std::env::var_os("FINANCE_DESKTOP_CALENDAR").map(PathBuf::from).unwrap_or_else(|| config_dir().join("calendar.toml"));
        std::fs::read_to_string(path).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
    }
}

/// Expected cash in and out over the next 30 days (the Overview tile), as
/// the Cash flow page plans it.
pub fn next30(s: &Store) -> recurring::Outlook {
    const HORIZON_DAYS: i64 = 30;
    const BIG_PAYMENT_HKD: f64 = 2_000.;
    let today = today();
    let plan = recurring::plan(&s.series, &s.calendar.entries, today, today + chrono::Duration::days(HORIZON_DAYS));
    let plan: Vec<_> = if s.calendar.accounts.is_empty() {
        plan
    } else {
        plan.into_iter().filter(|p| p.account.is_empty() || s.calendar.accounts.contains(&p.account) || !p.affects_cash).collect()
    };
    recurring::outlook(&plan, BIG_PAYMENT_HKD)
}

pub type Shared = Arc<Store>;
