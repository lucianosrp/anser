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
use finance_core::{Bundle, Ledger, filter::Trips, recurring, search::Searcher};
use serde::Deserialize;

static DEMO: AtomicBool = AtomicBool::new(false);

/// `--demo`: open the demo household instead of the active profile.
pub fn set_demo(on: bool) {
    DEMO.store(on, Ordering::Relaxed);
    // every request (client::send, sync, uploads) is the demo's: answered
    // locally, never sent to the real server
    #[cfg(not(target_family = "wasm"))]
    finance_core::demo::force(on);
    #[cfg(target_family = "wasm")]
    finance_core::demo::set_active(on);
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
    /// the Investments page's portfolio and simulations
    pub invest: crate::pages::invest::Model,
    /// what `trip:` can name (the trips travel finds)
    pub trips: Trips,
    /// the trips, oldest first, and their routes (the Travel page)
    pub trip_list: Vec<finance_core::travel::Trip>,
    pub atlas: finance_core::travel::Atlas,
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
#[cfg(not(target_family = "wasm"))]
pub fn load() -> Result<Store, Missing> {
    let dir = if demo() {
        let dir = finance_core::profiles::dir_of(finance_core::demo::ID);
        finance_engine::demo::write(&dir, today()).map_err(|e| Missing::NoCopy(format!("the demo couldn't be built: {e:#}")))?;
        dir
    } else {
        // a keyring-kept key (or FINANCE_DESKTOP_PASSPHRASE) unlocks at
        // once; else the unlock screen asks (crate::unlock)
        if finance_core::replica::unlock_for_tools().is_err() && finance_core::replica::locked() {
            return Err(Missing::Locked);
        }
        finance_core::cache::dir()
    };
    // never synced: nothing to explain
    if !dir.join("finance.db").exists() {
        return Err(Missing::NoCopy(String::new()));
    }
    read(dir).map_err(|e| Missing::NoCopy(format!("{e:#}")))
}

/// The web's copy: the ledger and the export bundle, fetched from the server
/// that served the page (`/api/ledger.json`, `/api/export.json`; the demo's
/// are `/api/demo/*`, no sign-in), parked in `finance_core::preload` where
/// `Ledger::load` and `Bundle::load` find them, then read as on the desktop.
/// A 401 is no copy yet (the sign-in screen), not an error.
#[cfg(target_family = "wasm")]
pub async fn load_web() -> Result<Store, Missing> {
    let (lp, bp) = if demo() { ("/api/demo/ledger.json", "/api/demo/export.json") } else { ("/api/ledger.json", "/api/export.json") };
    let ledger = crate::web::fetch_bytes(lp).await;
    let bundle = crate::web::fetch_bytes(bp).await;
    let (l, b) = match (ledger, bundle) {
        (Ok(l), Ok(b)) => (l, b),
        (Err(crate::web::Fetch::SignIn), _) | (_, Err(crate::web::Fetch::SignIn)) => return Err(Missing::NoCopy(String::new())),
        (l, b) => return Err(Missing::NoCopy(l.err().or(b.err()).map(|e| e.to_string()).unwrap_or_default())),
    };
    finance_core::preload::set(&l, &b).map_err(|e| Missing::NoCopy(format!("{e:#}")))?;
    // the avatar, best effort (404: initials; the demo has none)
    if !demo() {
        if let Ok(png) = crate::web::fetch_bytes("/api/profile/avatar").await {
            if png.starts_with(b"\x89PNG") {
                finance_core::preload::set_avatar(Some(png));
            }
        }
    }
    read(finance_core::cache::dir()).map_err(|e| Missing::NoCopy(format!("{e:#}")))
}

fn read(dir: PathBuf) -> Result<Store> {
    let ledger = Ledger::load(&dir.join("finance.db")).context("reading the ledger")?;
    let bundle = Bundle::load(&dir.join("export.json")).context("reading the export bundle")?;
    // settings the server keeps (budgets, the calendar) ride in the bundle
    finance_core::user_settings::set_from_bundle(&bundle);
    let series = recurring::detect(&ledger);
    let trip_list = finance_core::travel::discover(&ledger);
    let atlas = finance_core::travel::atlas(&ledger, &trip_list);
    let trips = Trips::from_trips(&trip_list);
    let mut searcher = Searcher::default();
    searcher.set_trips(trips.clone());
    let by_month = finance_core::budget::by_month(&ledger);
    let invest = crate::pages::invest::Model::build(&ledger, &bundle, &dir.join("finance.db"), &today().format("%Y-%m-%d").to_string());
    Ok(Store { budgets: budgets(), by_month, calendar: Calendar::load(), invest, bundle, ledger, series, trips, trip_list, atlas, searcher: RefCell::new(searcher) })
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
/// the low-balance threshold, the accounts the balance follows and the
/// user's own entries. The Cash flow page edits it (pages/cashflow.rs).
#[derive(Clone, Debug, PartialEq, Deserialize, serde::Serialize)]
#[serde(default)]
pub struct Calendar {
    /// flag the days the projected balance dips under this
    pub low_balance: f64,
    /// `net_worth.by_source` keys the balance follows; empty = all bank cash
    pub accounts: Vec<String>,
    /// commitments the ledger can't see yet
    #[serde(rename = "entry")]
    pub entries: Vec<recurring::Manual>,
}

impl Default for Calendar {
    fn default() -> Self {
        Calendar { low_balance: 50_000., accounts: Vec::new(), entries: Vec::new() }
    }
}

/// `calendar.toml` next to theme.toml (`FINANCE_DESKTOP_CALENDAR` moves it).
pub fn calendar_path() -> PathBuf {
    std::env::var_os("FINANCE_DESKTOP_CALENDAR").map(PathBuf::from).unwrap_or_else(|| config_dir().join("calendar.toml"))
}

impl Calendar {
    fn load() -> Self {
        if let Some(v) = finance_core::user_settings::get("calendar") {
            return serde_json::from_value(v).unwrap_or_default();
        }
        std::fs::read_to_string(calendar_path()).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default()
    }

    /// Only the accounts the balance follows (all of them by default).
    pub fn filter(&self, plan: Vec<recurring::Planned>) -> Vec<recurring::Planned> {
        if self.accounts.is_empty() {
            return plan;
        }
        plan.into_iter().filter(|p| p.account.is_empty() || self.accounts.contains(&p.account) || !p.affects_cash).collect()
    }
}

/// Where a setting the pages edit is kept: the server's settings when it
/// keeps them (every device shares them), else the local file. The demo
/// writes only a file its env var names, and otherwise keeps the change
/// until quit: it never writes over your own settings.
pub fn keep_setting(key: &str, value: serde_json::Value, file: Option<PathBuf>, body: impl FnOnce() -> anyhow::Result<String>) -> anyhow::Result<String> {
    if !demo() && finance_core::user_settings::save(key, value) {
        return Ok("the server".into());
    }
    let Some(p) = file else { return Ok("this session (the demo saves nothing)".into()) };
    if let Some(dir) = p.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&p, body()?)?;
    Ok(p.display().to_string())
}

/// The file a setting goes to: in the demo only one its env var names.
pub fn setting_file(env: &str, path: PathBuf) -> Option<PathBuf> {
    if demo() { std::env::var_os(env).map(PathBuf::from) } else { Some(path) }
}

/// Expected cash in and out over the next 30 days (the Overview tile), as
/// the Cash flow page plans it.
pub fn next30(s: &Store, cal: &Calendar) -> recurring::Outlook {
    let today = today();
    let plan = cal.filter(recurring::plan(&s.series, &cal.entries, today, today + chrono::Duration::days(crate::pages::cashflow::HORIZON_DAYS)));
    recurring::outlook(&plan, crate::pages::cashflow::BIG_PAYMENT)
}

pub type Shared = Arc<Store>;

/// "2026-12-10" -> "10 Dec"; anything else comes back as given.
pub fn day_label(d: &str) -> String {
    NaiveDate::parse_from_str(d.get(..10).unwrap_or(d), "%Y-%m-%d")
        .map(|d| d.format("%-d %b").to_string())
        .unwrap_or_else(|_| d.to_string())
}

/// "2026-12-07" -> "7 Dec 2026"; anything else comes back as given.
pub fn date_label(d: &str) -> String {
    NaiveDate::parse_from_str(d.get(..10).unwrap_or(d), "%Y-%m-%d")
        .map(|d| d.format("%-d %b %Y").to_string())
        .unwrap_or_else(|_| d.to_string())
}
