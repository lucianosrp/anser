//! What is kept about the connections between two runs:
//! `<data dir>/bank_links.json` (0600), beside the db rather than in it, like
//! fetch_status.json. The session ids in it open nothing without the key,
//! which is in the encrypted store.
//!
//! Which ledger an account is, and how far it was read, is in the db instead
//! (places.rs): that goes where the rows go.
//!
//! Writes go through [`update`]: one at a time, also across processes, a temp
//! file and a rename. No caller holds it over a network call.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{config, secrets};

pub const HOUR_MS: i64 = 3_600_000;
pub const DAY_MS: i64 = 24 * HOUR_MS;
/// Banks allow about four unattended reads a day.
const READS_A_DAY: usize = 4;
/// The first read of a history is tried again after this long: it stopped
/// halfway, or the server did.
const RETRY_FIRST_MS: i64 = 30 * 60_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    /// what Enable Banking last said of the key
    pub app: Option<App>,
    pub links: Vec<Link>,
    /// "bank_ing" -> "ING", for the sources Anser has no parser of
    pub labels: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    pub name: String,
    pub active: bool,
    pub redirects: Vec<String>,
    pub error: Option<String>,
    pub checked_ms: i64,
}

/// One approval at one bank.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Link {
    /// ours, for the client
    pub id: String,
    pub bank: String,
    pub country: String,
    pub session: String,
    pub until_ms: i64,
    pub ended: bool,
    /// the history wasn't read to its end yet
    pub importing: bool,
    pub since_ms: i64,
    pub last_ok_ms: Option<i64>,
    pub error: Option<String>,
    /// what the owner should know of it, until they approve it again
    pub notices: Vec<String>,
    /// no request before this: the bank said it was too many
    pub wait_until_ms: i64,
    /// when it was read, the last day's
    pub reads: Vec<i64>,
    pub accounts: Vec<Account>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    /// the account's address in this session; another one after the next
    /// approval
    pub uid: String,
    /// the same in every session
    pub hash: String,
    pub name: String,
    pub currency: String,
    /// what kind it is, in the bank's words ("Individual Space")
    pub product: String,
    /// the last four of its number
    pub tail: String,
    /// since when the bank doesn't show it
    pub gone_ms: Option<i64>,
    /// it is no more: not asked for again
    pub closed: bool,
}

impl Link {
    pub fn open(&self, now_ms: i64) -> bool {
        !self.ended && self.until_ms > now_ms
    }

    /// Whether a read may start now: the bank isn't asked more than it allows.
    pub fn may_read(&self, now_ms: i64) -> bool {
        self.open(now_ms) && now_ms >= self.wait_until_ms && self.reads.iter().filter(|t| now_ms - **t < DAY_MS).count() < READS_A_DAY
    }

    /// Whether the scheduler reads it now.
    pub fn due(&self, now_ms: i64) -> bool {
        if !self.may_read(now_ms) {
            return false;
        }
        let last = self.reads.last().copied().unwrap_or(0);
        if self.importing {
            return now_ms - last >= RETRY_FIRST_MS;
        }
        // a failure is tried again after six hours: four reads a day
        let wait = if self.error.is_some() { 6 * HOUR_MS } else { DAY_MS };
        now_ms - last >= wait
    }

    pub fn started(&mut self, now_ms: i64) {
        self.reads.retain(|t| now_ms - *t < 2 * DAY_MS);
        self.reads.push(now_ms);
    }

    pub fn notice(&mut self, text: String) {
        if !self.notices.contains(&text) {
            self.notices.push(text);
        }
    }
}

pub fn path() -> PathBuf {
    config::data_dir().join("bank_links.json")
}

/// What is kept; none of it where there is no file yet.
fn read() -> Result<State> {
    match std::fs::read(path()) {
        Ok(b) => serde_json::from_slice(&b).context("bank_links.json is damaged"),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(State::default()),
        Err(e) => Err(e).context("reading bank_links.json"),
    }
}

/// What is kept, for showing it: nothing where it can't be read.
pub fn load() -> State {
    read().unwrap_or_default()
}

static WRITING: Mutex<()> = Mutex::new(());

/// Change the state of the active tenant. One that can't be read stays as it
/// is: a session forgotten here would go on at the bank.
pub fn update<T>(f: impl FnOnce(&mut State) -> T) -> Result<T> {
    let _one = WRITING.lock().unwrap_or_else(|p| p.into_inner());
    // `anser-server sync` beside the server
    // (a bank may be the first thing a new account adds)
    std::fs::create_dir_all(config::data_dir())?;
    let lock = std::fs::File::options().create(true).truncate(false).write(true).open(path().with_extension("lock")).context("opening bank_links.lock")?;
    lock.lock().context("locking bank_links.lock")?;
    let mut s = read()?;
    let before = s.clone();
    let out = f(&mut s);
    if s != before {
        // like the secrets: a temp file, 0600, then a rename
        secrets::write_beside(&path(), &serde_json::to_vec_pretty(&s)?)?;
    }
    Ok(out)
}

/// Change one link, if it is still there.
pub fn update_link(id: &str, f: impl FnOnce(&mut Link)) -> Result<()> {
    update(|s| {
        if let Some(l) = s.links.iter_mut().find(|l| l.id == id) {
            f(l);
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bank_is_read_once_a_day_and_never_too_often() {
        let now = 100 * DAY_MS;
        let mut l = Link { until_ms: now + 50 * DAY_MS, ..Default::default() };
        assert!(l.due(now), "never read");
        l.started(now);
        assert!(!l.due(now + HOUR_MS) && !l.due(now + 23 * HOUR_MS));
        assert!(l.due(now + DAY_MS));
        assert!(l.may_read(now + HOUR_MS), "by hand it may be sooner");

        l.error = Some("the bank didn't answer".into());
        assert!(!l.due(now + 5 * HOUR_MS));
        assert!(l.due(now + 6 * HOUR_MS));
        for h in 1..4 {
            l.started(now + h * HOUR_MS);
        }
        assert!(!l.may_read(now + 4 * HOUR_MS), "four in a day");
        assert!(l.may_read(now + 25 * HOUR_MS));

        l = Link { importing: true, until_ms: now + DAY_MS, reads: vec![now], ..Default::default() };
        assert!(!l.due(now + HOUR_MS / 4) && l.due(now + HOUR_MS / 2), "a history read that stopped is tried again");
        assert!(!l.due(now + 2 * DAY_MS), "not after the approval ended");
        l.ended = true;
        assert!(!l.may_read(now + HOUR_MS));
        l = Link { until_ms: now + 9 * DAY_MS, wait_until_ms: now + 6 * HOUR_MS, ..Default::default() };
        assert!(!l.due(now) && l.due(now + 6 * HOUR_MS));
    }

    #[test]
    fn a_state_that_cannot_be_read_is_left_alone() {
        let home = std::env::temp_dir().join(format!("anser-bank-state-{}", std::process::id()));
        let t = crate::tenant::Tenant::user_at(61, &home);
        std::fs::create_dir_all(&t.data_dir).unwrap();
        t.enter(|| {
            update(|s| s.links.push(Link { id: "a".into(), session: "s".into(), ..Default::default() })).unwrap();
            assert_eq!(load().links.len(), 1);
            let half = b"{\"links\": [{\"id\": \"a\"";
            std::fs::write(path(), half).unwrap();
            assert!(update(|s| s.links.clear()).is_err() && load() == State::default());
            assert_eq!(std::fs::read(path()).unwrap(), half);
        });
        let _ = std::fs::remove_dir_all(home);
    }
}
