//! What the Investments page shows, computed once per data load (off the
//! UI thread, with the rest of the store): the portfolio
//! (`anser_core::portfolio`), the simulations' inputs, the asset mix. And
//! the page's assumptions: the server's `invest` setting, or `invest.toml`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anser_core::exposure::class::{Classification, Mix};
use anser_core::invest::{self, Extra, MonthSplit, Split};
use anser_core::jkb as sim;
use anser_core::portfolio::{Account, DipCase, Holding, Pause, Portfolio};
use anser_core::{Bundle, Ledger, user_settings};
use serde::{Deserialize, Serialize};

use crate::pages::projection::{self, Pace};

/// The server's `user_settings.invest` when it keeps settings, so every
/// device and the web app share it. `~/.config/anser/invest.toml`
/// (`ANSER_DESKTOP_INVEST` overrides), as the GPUI app keeps it, is read when
/// the server keeps none, or has no `invest` yet and this is the computer's
/// first account; that account's changes are written to it too.
///
/// ```toml
/// return_pct = 6        # the expected annual return (milestones, crossover)
/// buffer_months = 6     # bank cash kept aside, in months of spending
/// include_bank_cash = false   # the asset mix counts bank cash as cash
/// [plan]                # HKD a month per account; missing = the median of the last 3 months
/// flexinvest = 10000
/// [mix]                 # optional target asset mix, normalized to 100%
/// equity = 80
/// bond = 20
/// contribution = 10000  # the next broker contribution the weights split
/// [weights]             # optional target weights inside the broker, normalized
/// VWRA = 60
/// EQQQ = 25
/// ```
///
/// One target system: the mix is the first layer, the broker's holding
/// weights an optional second. The GPUI app kept the weights in
/// targets.toml; that file is read while invest.toml has none.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub return_pct: Option<f64>,
    pub buffer_months: Option<f64>,
    pub include_bank_cash: Option<bool>,
    pub plan: BTreeMap<String, f64>,
    pub mix: BTreeMap<String, f64>,
    pub contribution: Option<f64>,
    pub weights: BTreeMap<String, f64>,
}

pub const DEFAULT_RETURN_PCT: f64 = 6.;
pub const DEFAULT_BUFFER_MONTHS: f64 = 6.;

const KEY: &str = "invest";

const HEADER: &str = "# anser: the Investments page's assumptions (edited by the app).\n\
# A server that keeps settings has its own copy, which wins over hand edits here.\n\
# return_pct: expected annual return. buffer_months: bank cash kept aside. [plan]: HKD a month per account (flexinvest, ibkr, crypto).\n\
# include_bank_cash: the asset mix counts bank cash. [mix]: target asset mix (equity, bond, cash, crypto, commodity), normalized to 100%.\n\
# contribution: the next broker contribution, split by [weights]: symbol = target weight inside the broker, normalized to 100%.\n\n";

thread_local! {
    /// The demo's settings, changed this session.
    static SESSION: std::cell::RefCell<Option<Config>> = const { std::cell::RefCell::new(None) };
}

pub fn config_path() -> PathBuf {
    std::env::var_os("ANSER_DESKTOP_INVEST").map(PathBuf::from)
        .unwrap_or_else(|| dirs::config_dir().unwrap_or_default().join("anser").join("invest.toml"))
}

/// The settings the server's answer stands for. None: read the file.
fn from_server(value: Option<serde_json::Value>, server_side: bool, first_account: impl FnOnce() -> bool) -> Option<Config> {
    match value {
        _ if !server_side => None,
        Some(v) => Some(serde_json::from_value(v).unwrap_or_default()),
        // another account starts empty, not on someone else's targets
        None => (!first_account()).then(Config::default),
    }
}

/// Is the file's content to be sent: a server that keeps settings and has no
/// `invest` (as a copy under an hour old says), nothing sent yet, and the
/// first account's own file with something in it.
fn to_send(file: &Config, server_side: bool, value: bool, sent: bool, fresh: bool, first_account: impl FnOnce() -> bool) -> bool {
    server_side && !value && !sent && fresh && *file != Config::default() && first_account()
}

fn first_account() -> bool {
    #[cfg(not(target_family = "wasm"))]
    return anser_core::profiles::is_first_account();
    // a browser has no file
    #[cfg(target_family = "wasm")]
    false
}

/// Send invest.toml to a server that has no `invest` yet, once.
pub fn migrate(bundle: &Bundle) {
    if crate::store::demo() {
        return;
    }
    // an older copy may predate another device's: the start-up sync comes first
    let fresh = bundle.generated_at().is_some_and(|ms| chrono::Utc::now().timestamp_millis() - ms <= 3_600_000);
    let file = Config::from_file();
    let (has, sent) = (user_settings::get(KEY).is_some(), user_settings::status(KEY).is_some());
    if to_send(&file, user_settings::server_side(), has, sent, fresh, first_account)
        && let Ok(v) = serde_json::to_value(&file)
    {
        user_settings::save(KEY, v);
    }
}

impl Config {
    /// The saved assumptions. The demo reads only the file its env var
    /// names, else what this session changed: never the owner's own.
    pub fn load() -> Config {
        if !crate::store::demo()
            && let Some(c) = from_server(user_settings::get(KEY), user_settings::server_side(), first_account)
        {
            return c;
        }
        Config::from_file()
    }

    fn from_file() -> Config {
        let Some(path) = crate::store::setting_file("ANSER_DESKTOP_INVEST", config_path()) else {
            return SESSION.with(|s| s.borrow().clone()).unwrap_or_default();
        };
        // sealed (.enc) while the local copy is encrypted
        let mut c: Config = anser_core::replica::read_text(&path).and_then(|s| toml::from_str(&s).ok()).unwrap_or_default();
        if c.weights.is_empty() {
            #[derive(Deserialize, Default)]
            #[serde(default)]
            struct Legacy {
                contribution: Option<f64>,
                weights: BTreeMap<String, f64>,
            }
            let legacy = crate::store::setting_file("ANSER_DESKTOP_TARGETS",
                dirs::config_dir().unwrap_or_default().join("anser").join("targets.toml"));
            if let Some(l) = legacy.and_then(|p| anser_core::replica::read_text(&p)).and_then(|s| toml::from_str::<Legacy>(&s).ok()) {
                c.weights = l.weights;
                c.contribution = c.contribution.or(l.contribution);
            }
        }
        c
    }

    /// Kept with the server's settings, and in the file for the first account
    /// (so an older server still works); the demo keeps it for the session only.
    pub fn save(&self) {
        let Some(p) = crate::store::setting_file("ANSER_DESKTOP_INVEST", config_path()) else {
            SESSION.with(|s| *s.borrow_mut() = Some(self.clone()));
            return;
        };
        let server = !crate::store::demo() && serde_json::to_value(self).is_ok_and(|v| user_settings::save(KEY, v));
        // a browser has no file; another account's doesn't go over the first's
        if cfg!(target_family = "wasm") || (server && !first_account()) {
            return;
        }
        let written = toml::to_string(self).map_err(anyhow::Error::from)
            .and_then(|s| anser_core::replica::write_text(&p, &format!("{HEADER}{s}")));
        if let Err(e) = written {
            log::warn!("invest.toml: {e:#}");
        }
    }

    pub fn plan_key(a: Account) -> &'static str {
        match a {
            Account::FlexInvest => "flexinvest",
            Account::Ibkr => "ibkr",
            Account::Crypto => "crypto",
            Account::Revolut => "revolut",
        }
    }
}

/// Everything the page shows, computed once per data load.
pub struct Model {
    pub p: Portfolio,
    pub extra: Extra,
    pub pace: Pace,
    /// the broker's value per day split into money in, market, currency, fees
    pub broker_split: Vec<Split>,
    /// every month: value split into money in and market (broker NAV fixed)
    pub split: Vec<MonthSplit>,
    pub dips: Vec<DipCase>,
    pub pause: Option<Pause>,
    /// the broker's best 5 days and BTC's best 5 weeks
    pub broker_best: sim::BestShare,
    pub btc_best: sim::BestShare,
    /// a year of commissions at the last 91 days' pattern
    pub fees_yr: anser_core::fees::Projection,
    /// every broker trade priced on both IBKR plans
    pub repriced: Vec<anser_core::fees::Repriced>,
    /// HKD a month per account: (amount, from the config file)
    pub plan: [(f64, bool); 4],
    /// IBKR cash in the account, HKD
    pub broker_cash: f64,
    /// what each holding is, in `p.holdings` order
    pub classes: Vec<Classification>,
    /// the asset mix: the holdings plus IBKR's cash (bank cash not included)
    pub mix: Mix,
    /// bank balances, HKD (the mix's optional extra cash)
    pub bank_cash: f64,
    /// the broker's buys valued today against the same money at each
    /// holding's first buy: (DCA, lump sum), HKD
    pub broker_lump: (f64, f64),
}

impl Model {
    pub fn build(ledger: &Ledger, b: &Bundle, db: &Path, today: &str) -> Model {
        let extra = Extra::load(db).unwrap_or_default().with_ledger(ledger, b);
        let p = Portfolio::build(b, ledger, &extra, today);
        let broker_split = invest::broker_split(ledger, &extra.fx, &invest::nav_days(b));
        let split = invest::all_split(b, &broker_split);
        let dips = p.dip_cases(ledger);
        let pause = p.btc_pause(ledger);
        let broker_best = sim::best_share(&p.broker_daily_pnl().iter().map(|d| d.1).collect::<Vec<_>>(), 5);
        let btc_best = sim::best_share(&p.btc_weekly_pnl().iter().map(|d| d.1).collect::<Vec<_>>(), 5);
        let repriced = anser_core::fees::reprice(&ledger.trades);
        let fees_yr = anser_core::fees::projection(&repriced, today, 91);
        let cfg = Config::load();
        let done: Vec<_> = p.months_in.iter().filter(|m| m.month.as_str() < &today[..7]).collect();
        let plan = Account::ALL.map(|a| match cfg.plan.get(Config::plan_key(a)) {
            Some(v) => (*v, true),
            None => (sim::median(&done.iter().rev().take(3).map(|m| m.by[a.index()]).collect::<Vec<_>>()), false),
        });
        let classes: Vec<Classification> = p.holdings.iter().map(|h| h.classification()).collect();
        let broker_cash = b.f64(&["ibkr", "snapshot", "cash_base"]).unwrap_or(0.);
        let mut mix = Mix::of(&classes.iter().zip(&p.holdings).map(|(c, h)| (*c, h.value_hkd)).collect::<Vec<_>>());
        if broker_cash > 0. {
            mix.add(&Classification::CASH, broker_cash);
        }
        Model {
            classes,
            mix,
            bank_cash: b.f64(&["net_worth", "banks_hkd"]).unwrap_or(0.).max(0.),
            pace: projection::pace(b),
            broker_lump: p.plans.iter().fold((0., 0.), |(v, l), h| (v + h.value_hkd() + h.dca.sold * h.fx_now, l + h.lump_hkd())),
            broker_cash,
            p, extra, broker_split, split, dips, pause, broker_best, btc_best, fees_yr, repriced, plan,
        }
    }

    /// Does the user have this account (its source has data)?
    pub fn has(&self, a: Account) -> bool {
        self.p.accounts.iter().any(|x| x.account == a && (x.value > 0. || x.invested > 0.))
    }

    /// The accounts the user has, in the usual order.
    pub fn accounts(&self) -> Vec<Account> {
        Account::ALL.into_iter().filter(|a| self.has(*a)).collect()
    }

    /// The phrases of `of` for the accounts the user has, so a help text
    /// names only their own.
    pub fn mine<'a>(&self, of: &[(Account, &'a str)]) -> Vec<&'a str> {
        of.iter().filter(|(a, _)| self.has(*a)).map(|(_, s)| *s).collect()
    }

    /// "bank to FlexInvest and IBKR, plus crypto": where the monthly
    /// investing goes.
    pub fn pace_sources(&self) -> String {
        let banked = words(&self.mine(&[(Account::FlexInvest, "FlexInvest"), (Account::Ibkr, "IBKR")]), "and");
        match (banked.is_empty(), self.has(Account::Crypto)) {
            (false, true) => format!("bank to {banked}, plus crypto"),
            (false, false) => format!("bank to {banked}"),
            (true, true) => "crypto".into(),
            (true, false) => "your investing".into(),
        }
    }

    pub fn plan_total(&self) -> f64 {
        self.plan.iter().map(|p| p.0).sum()
    }

    /// What a holding of `p.holdings` is.
    pub fn class_of(&self, h: &Holding) -> Classification {
        self.p.holdings.iter().position(|x| std::ptr::eq(x, h))
            .and_then(|i| self.classes.get(i).copied())
            .unwrap_or_else(|| h.classification())
    }

    /// The regular-buying analysis behind a holding: a broker holding's
    /// plan on its daily bars, or BTC's on its weekly candles.
    pub fn dca_of(&self, h: &Holding) -> Option<(&anser_core::dca::Dca, String)> {
        match h.account {
            Some(Account::Ibkr) => self.p.plans.iter().find(|x| x.symbol == h.symbol).map(|x| (&x.dca, x.currency.clone())),
            Some(Account::Crypto) if h.symbol == "BTC" => self.p.btc.as_ref().map(|d| (d, "USD".to_string())),
            _ => None,
        }
    }
}

/// "a, b and c" (`conj` "and" or "or"); empty for none.
pub fn words(v: &[&str], conj: &str) -> String {
    match v {
        [] => String::new(),
        [one] => one.to_string(),
        [init @ .., last] => format!("{} {conj} {last}", init.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_file() {
        let c: Config = toml::from_str("return_pct = 5\ninclude_bank_cash = true\n[plan]\nflexinvest = 10000\n[mix]\nequity = 80\n").unwrap();
        assert_eq!((c.return_pct, c.buffer_months, c.include_bank_cash), (Some(5.), None, Some(true)));
        assert_eq!((c.plan.get("flexinvest"), c.mix.get("equity")), (Some(&10000.), Some(&80.)));
        assert_eq!(toml::from_str::<Config>(&toml::to_string(&c).unwrap()).unwrap(), c);
    }

    #[test]
    fn where_the_settings_come_from() {
        let v = serde_json::json!({"return_pct": 4.0, "buffer_months": null, "weights": {"VWRA": 1.0}});
        assert_eq!(from_server(None, false, || false), None, "no settings on the server: the file");
        assert_eq!(from_server(Some(v), true, || false).unwrap().return_pct, Some(4.));
        assert_eq!(from_server(None, true, || true), None, "the first account falls back to the file");
        assert_eq!(from_server(None, true, || false), Some(Config::default()), "another account starts empty");
    }

    #[test]
    fn the_file_is_sent_once_and_only_as_the_first_accounts() {
        let file = Config { return_pct: Some(5.), ..Default::default() };
        assert!(to_send(&file, true, false, false, true, || true));
        assert!(!to_send(&file, false, false, false, true, || true), "a server without settings");
        assert!(!to_send(&file, true, true, false, true, || true), "the server has one");
        assert!(!to_send(&file, true, false, true, true, || true), "sent already");
        assert!(!to_send(&file, true, false, false, false, || true), "an old copy");
        assert!(!to_send(&file, true, false, false, true, || false), "someone else's");
        assert!(!to_send(&Config::default(), true, false, false, true, || true), "nothing to send");
    }

    #[test]
    fn word_lists() {
        assert_eq!(words(&[], "and"), "");
        assert_eq!(words(&["a"], "and"), "a");
        assert_eq!(words(&["a", "b", "c"], "or"), "a, b or c");
    }
}
