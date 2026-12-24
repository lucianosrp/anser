//! European banks, read through Enable Banking (core::banklink says what that
//! is and what the client sees): the owner's key, the approvals, and the
//! bank's rows into the ledger.
//!
//! * [`api`]: the requests, and all that can be sent
//! * [`state`]: the approvals, in `data/bank_links.json`
//! * [`rows`]: a bank's answer as rows
//! * [`places`]: which ledger an account is
//! * [`merge`]: those rows and the exported files' as one ledger, by [`pair`]
//!
//! An approval goes: [`connect`] gives the bank's page, the browser comes
//! back with a code ([`finish`]), and [`read_first`] fetches the history at
//! once: a bank shows all of it only in the first minutes. From then on
//! [`sync`] reads the last days once a day.
//!
//! Everything works on the active tenant, but an approval comes back in a
//! browser that may not be signed in: its random `state` says whose it is.

pub mod api;
pub mod merge;
pub mod pair;
pub mod places;
pub mod rows;
pub mod state;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Mutex;

use anyhow::{anyhow, bail, Context, Result};
use chrono::{Days, NaiveDate};
use rusqlite::Connection;
use serde_json::Value;

use anser_core::banklink::{self, Bank, Key, Status, Waiting};

use crate::config;
use crate::fetch::http::now_ms;
use crate::sources::{BalanceMethod, Kind, SourceSpec};
use crate::fetch::{status as log_status, Log};
use crate::tenant::{self, Tenant};
use crate::{categorize, db, secrets};
use api::{refused, Api, Aspsp};
use places::Place;
use state::{App, Link, DAY_MS, HOUR_MS};

/// The source key of the whole connection, for the sync and its log.
pub const KEY: &str = "banks";
const APP_ID: &str = "ENABLE_BANKING_APP_ID";
const PEM: &str = "ENABLE_BANKING_KEY";

/// An approval page left open longer than this is forgotten.
const APPROVE_WITHIN_MS: i64 = HOUR_MS;
/// Each read goes back over days already read: banks book some late.
const OVERLAP_DAYS: u64 = 14;
/// The first days of an answer may be missing rows (a bank picks them by one
/// date, the ledger has another): they don't count as read.
const EDGE_DAYS: u64 = 4;
/// As far back as a bank answers without its customer there.
const UNATTENDED_DAYS: u64 = 89;
/// Before any bank had to answer.
const HISTORY_FROM: &str = "2018-01-01";
/// An account not shown for so long is closed: a day's read and the next.
const GONE_MS: i64 = 20 * HOUR_MS;

fn connected_app() -> Option<(String, String)> {
    let set = |k| config::env(k).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    Some((set(APP_ID)?, set(PEM)?))
}

fn open_api() -> Result<Api> {
    let (id, pem) = connected_app().context("Add the key file first.")?;
    Api::new(&id, &pem)
}

/// So many payments the bank doesn't have are worth telling.
const STRAYS: usize = 3;

/// "7 June 2026"
fn in_words(day: NaiveDate) -> String {
    day.format("%-d %B %Y").to_string()
}

/// An error as the owner reads it: a refusal's own words, else scrubbed.
fn words(e: &anyhow::Error) -> String {
    refused(e).map(|r| r.to_string()).unwrap_or_else(|| log_status::scrub(&format!("{e:#}"), &log_status::secrets()))
}

// ---------- the key ----------

fn ask_app(api: &Api) -> App {
    let mut app = App { checked_ms: now_ms(), ..Default::default() };
    match api.application() {
        Ok(v) => {
            app.name = v["name"].as_str().unwrap_or("").to_string();
            app.active = v["active"].as_bool() == Some(true);
            app.redirects = v["redirect_urls"].as_array().map(|l| l.iter().filter_map(Value::as_str).map(String::from).collect()).unwrap_or_default();
        }
        Err(e) => app.error = Some(words(&e)),
    }
    app
}

/// Keep the application's key, once Enable Banking takes it.
pub fn put_key(app_id: &str, pem: &str) -> Result<()> {
    let app_id = app_id.trim().to_ascii_lowercase();
    anyhow::ensure!(banklink::is_app_id(&app_id), "That isn't an application ID.");
    let app = ask_app(&Api::new(&app_id, pem)?);
    if let Some(e) = app.error {
        bail!("{e}");
    }
    // an approval belongs to the application it was given to, and only that
    // one can end it
    if connected_app().is_some_and(|(id, _)| id != app_id) {
        end_all();
    }
    secrets::put(secrets::active_user(), &BTreeMap::from([(APP_ID.to_string(), app_id), (PEM.to_string(), pem.trim().to_string())]))?;
    state::update(|s| s.app = Some(app))
}

/// End every approval at the banks, as far as they can be reached, and take
/// none that is still open.
pub fn end_all() {
    drop_pending(tenant::uid());
    let links = state::load().links;
    let now = now_ms();
    if links.iter().any(|l| l.open(now)) {
        if let Ok(api) = open_api() {
            for l in links.iter().filter(|l| l.open(now)) {
                let _ = api.end(&l.session);
            }
        }
        let _ = state::update(|s| s.links.iter_mut().for_each(|l| l.ended = true));
    }
}

/// Forget the key and end every approval. The rows stay.
pub fn remove_key() -> Result<()> {
    end_all();
    state::update(|s| (s.app, s.links) = (None, vec![]))?;
    log_status::forget_failures(KEY);
    secrets::remove(secrets::active_user(), &[APP_ID, PEM])
}

// ---------- approvals ----------

/// An approval page someone has open.
struct Pending {
    state: String,
    tenant: Option<Tenant>,
    uid: i64,
    bank: String,
    country: String,
    since_ms: i64,
}

/// Kept in memory only: a page is open for minutes, and a server that
/// restarts meanwhile just asks to start again.
static PENDING: Mutex<Vec<Pending>> = Mutex::new(Vec::new());
/// uid -> the last approval that came back refused
static REFUSED: Mutex<BTreeMap<i64, Waiting>> = Mutex::new(BTreeMap::new());

fn pending() -> std::sync::MutexGuard<'static, Vec<Pending>> {
    let mut p = PENDING.lock().unwrap_or_else(|p| p.into_inner());
    let now = now_ms();
    p.retain(|x| now - x.since_ms < APPROVE_WITHIN_MS);
    p
}

fn refusals() -> std::sync::MutexGuard<'static, BTreeMap<i64, Waiting>> {
    REFUSED.lock().unwrap_or_else(|p| p.into_inner())
}

fn drop_pending(uid: i64) {
    pending().retain(|p| p.uid != uid);
    refusals().remove(&uid);
}

/// country -> (when, its banks): the list is long and the search asks for it
/// again and again.
static BANKS: Mutex<BTreeMap<String, (i64, Vec<Aspsp>)>> = Mutex::new(BTreeMap::new());

fn aspsps(country: &str) -> Result<Vec<Aspsp>> {
    let country = country.trim().to_ascii_uppercase();
    anyhow::ensure!(banklink::COUNTRIES.iter().any(|c| c.0 == country), "Enable Banking doesn't cover this country.");
    let kept = || BANKS.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((at, list)) = kept().get(&country) {
        if now_ms() - at < DAY_MS {
            return Ok(list.clone());
        }
    }
    let list = open_api()?.banks(&country)?;
    kept().insert(country, (now_ms(), list.clone()));
    Ok(list)
}

/// The banks of a country.
pub fn banks(country: &str) -> Result<Vec<Bank>> {
    Ok(aspsps(country)?.into_iter().map(|b| Bank { name: b.name, country: b.country, days: b.seconds / 86_400 }).collect())
}

/// The page where the owner approves reading `bank`. `redirect`: this
/// server's callback, as the asking device knows it.
pub fn connect(bank: &str, country: &str, redirect: &str) -> Result<String> {
    let country = country.trim().to_ascii_uppercase();
    let found = aspsps(&country)?.into_iter().find(|b| b.name == bank.trim()).context("Enable Banking doesn't have this bank.")?;
    // another device may know the server under another name: one that is
    // registered works as well
    let known = state::load().app.map(|a| a.redirects).unwrap_or_default();
    let redirect = if known.is_empty() || known.iter().any(|r| r == redirect) {
        redirect.to_string()
    } else {
        known.iter().find(|r| r.ends_with(banklink::CALLBACK)).cloned()
            .with_context(|| format!("Add {redirect} to the application's redirect URLs at Enable Banking."))?
    };
    // a little less than the most it takes: the clocks may differ
    let until = chrono::Utc::now() + chrono::Duration::seconds((found.seconds - 600).max(600));
    let state = hex::encode(secrets::random_bytes(24));
    let url = open_api()?.authorize(&found.name, &found.country, &until.to_rfc3339_opts(chrono::SecondsFormat::Secs, true), &state, &redirect)?;
    let uid = tenant::uid();
    refusals().remove(&uid);
    pending().push(Pending { state, tenant: tenant::current().map(|t| (*t).clone()), uid, bank: found.name, country: found.country, since_ms: now_ms() });
    Ok(url)
}

/// The name=value pairs of an address, or of its query alone.
fn params(address: &str) -> BTreeMap<String, String> {
    let q = address.trim().split_once('?').map_or(address.trim(), |x| x.1);
    let q = q.split('#').next().unwrap_or("");
    q.split('&').filter_map(|p| p.split_once('=')).map(|(k, v)| (unescape(k), unescape(v))).collect()
}

fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(x) => {
                out.push(x);
                i += 2;
            }
            None => out.push(if b[i] == b'+' { b' ' } else { b[i] }),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A new connection, ready for its first read.
#[derive(Debug, Clone)]
pub struct Connected {
    pub tenant: Option<Tenant>,
    pub link: String,
    pub bank: String,
}

/// The browser came back from the bank at `address` (or its query). `uid`:
/// only an approval this user asked for; None where nobody is signed in.
pub fn finish(address: &str, uid: Option<i64>) -> Result<Connected> {
    let q = params(address);
    let state = q.get("state").map(String::as_str).unwrap_or("");
    let p = {
        let mut all = pending();
        let i = all.iter().position(|p| !state.is_empty() && p.state == state && uid.is_none_or(|u| u == p.uid))
            .context("This approval isn't one Anser is waiting for, or it was used already. Start again.")?;
        all.remove(i)
    };
    let go = || -> Result<Connected> {
        let result = match q.get("code").filter(|c| !c.is_empty()) {
            Some(code) => take_session(&p, code),
            None if q.get("error").is_some_and(|e| e == "access_denied") => Err(anyhow!("You didn't approve it at the bank.")),
            None => Err(anyhow!("The bank didn't approve it: {}", log_status::scrub(q.get("error_description").map_or("no reason given", String::as_str), &[]))),
        };
        match result {
            Ok(link) => Ok(Connected { tenant: p.tenant.clone(), link, bank: p.bank.clone() }),
            Err(e) => {
                let e = words(&e);
                refusals().insert(p.uid, Waiting { bank: p.bank.clone(), since_ms: p.since_ms, error: Some(e.clone()) });
                Err(anyhow!("{e}"))
            }
        }
    };
    match &p.tenant {
        Some(t) => t.enter(go),
        None => go(),
    }
}

fn take_session(p: &Pending, code: &str) -> Result<String> {
    let api = open_api()?;
    let s = api.session(code)?;
    let session = s["session_id"].as_str().filter(|x| !x.is_empty()).context("Enable Banking sent no session")?.to_string();
    let found: Vec<_> = s["accounts"].as_array().map(|a| a.iter().map(rows::account).collect()).unwrap_or_default();
    let found: Vec<state::Account> = found.into_iter().filter(|a| !a.uid.is_empty() && !a.hash.is_empty()).collect();
    let bank = s["aspsp"]["name"].as_str().unwrap_or("");
    let problem = if !bank.eq_ignore_ascii_case(&p.bank) {
        Some("The approval is for another bank.")
    } else if found.is_empty() {
        Some("The bank shared no account. Tick at least one there.")
    } else {
        None
    };
    if let Some(e) = problem {
        let _ = api.end(&session);
        bail!("{e}");
    }
    let until = s["access"]["valid_until"].as_str().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok()).map(|t| t.timestamp_millis());
    let id = hex::encode(secrets::random_bytes(6));
    let now = now_ms();
    let source = rows::source(&p.bank);
    let replaced = state::update(|st| {
        if source.starts_with(rows::PREFIX) {
            st.labels.insert(source.clone(), p.bank.clone());
        }
        // the same accounts approved again: the older approval is over
        let same = |l: &Link| l.bank == p.bank && l.country == p.country
            && (!l.open(now) || l.accounts.iter().any(|a| found.iter().any(|b| b.hash == a.hash)));
        let (old, keep): (Vec<Link>, Vec<Link>) = std::mem::take(&mut st.links).into_iter().partition(same);
        st.links = keep;
        let mut link = Link {
            id: id.clone(), bank: p.bank.clone(), country: p.country.clone(), session,
            until_ms: until.unwrap_or(now + 90 * DAY_MS), importing: true, since_ms: now, accounts: found.clone(), ..Default::default()
        };
        let left: BTreeSet<String> = old.iter().flat_map(|l| &l.accounts).filter(|a| !a.closed && !found.iter().any(|b| b.hash == a.hash))
            .map(|a| format!("“{}”", rows::name(&p.bank, a))).collect();
        if !left.is_empty() {
            link.notice(format!("Not approved this time, so not read any more: {}. If you still have it, renew {} and tick it.",
                                left.into_iter().collect::<Vec<_>>().join(", "), p.bank));
        }
        st.links.push(link);
        old
    })?;
    // what it is called may have been guessed from the source until now
    forget_label(&source);
    for l in replaced.iter().filter(|l| l.open(now)) {
        let _ = api.end(&l.session);
    }
    Ok(id)
}

/// End one bank's access. The rows stay.
pub fn remove_link(id: &str) -> Result<()> {
    let gone = state::update(|s| s.links.iter().position(|l| l.id == id).map(|i| s.links.remove(i)))?.context("That bank isn't connected.")?;
    if gone.open(now_ms()) {
        let _ = open_api().and_then(|a| a.end(&gone.session));
    }
    Ok(())
}

/// What the client shows; without a ledger (`conn`), all but its rows. Asks
/// Enable Banking again while the key can't connect banks yet: that changes on
/// their site.
pub fn status(conn: Option<&Connection>) -> Status {
    let mut out = Status::default();
    let s = state::load();
    if let Some((id, pem)) = connected_app() {
        // one asks, the others show what was known
        static ASKING: Mutex<()> = Mutex::new(());
        let mut app = s.app.clone().unwrap_or_default();
        if !app.active && now_ms() - app.checked_ms > 5_000 {
            if let Ok(_one) = ASKING.try_lock() {
                app = Api::new(&id, &pem).map(|a| ask_app(&a)).unwrap_or_else(|e| App { error: Some(words(&e)), checked_ms: now_ms(), ..Default::default() });
                let fresh = app.clone();
                let _ = state::update(|s| s.app = Some(fresh));
            }
        }
        out.key = Some(Key { hint: secrets::hint(&id), name: app.name, active: app.active, redirects: app.redirects, error: app.error });
    }
    let known = conn.map(places::all).unwrap_or_default();
    out.links = s.links.iter().map(|l| view(l, conn, &known)).collect();
    let uid = tenant::uid();
    out.waiting = pending().iter().rev().find(|p| p.uid == uid).map(|p| Waiting { bank: p.bank.clone(), since_ms: p.since_ms, error: None })
        .or_else(|| refusals().get(&uid).cloned());
    out
}

fn view(l: &Link, conn: Option<&Connection>, known: &BTreeMap<String, Place>) -> banklink::Link {
    let accounts = l.accounts.iter().filter(|a| !a.closed).flat_map(|a| {
        let Some(p) = known.get(&a.hash) else {
            // not read yet: what the bank calls it
            return vec![banklink::Account { name: rows::name(&l.bank, a), currency: a.currency.clone(), ..Default::default() }];
        };
        p.ledgers.iter().filter(|l| l.balance.is_some() || l.currency == p.currency).map(|l| {
            let (rows, first, last) = conn.map(|c| merge::span(c, &l.source, &l.account, &l.currency)).unwrap_or_default();
            banklink::Account { name: l.account.clone(), currency: l.currency.clone(), balance: l.balance, rows, first, last }
        }).collect()
    }).collect();
    banklink::Link {
        id: l.id.clone(),
        bank: l.bank.clone(),
        country: l.country.clone(),
        source: source_of(l, known),
        until_ms: l.until_ms,
        ended: l.ended,
        importing: l.importing && !l.ended,
        last_ok_ms: l.last_ok_ms,
        error: l.error.clone(),
        notice: (!l.notices.is_empty()).then(|| l.notices.join(" ")),
        accounts,
    }
}

/// The ledger source a bank feeds.
fn source_of(l: &Link, known: &BTreeMap<String, Place>) -> String {
    l.accounts.iter().find_map(|a| known.get(&a.hash)?.ledgers.first()).map_or_else(|| rows::source(&l.bank), |l| l.source.clone())
}

// ---------- reading ----------

/// Whether any bank answers: the sync asks only then.
pub fn connected() -> bool {
    connected_app().is_some() && { let now = now_ms(); state::load().links.iter().any(|l| l.open(now)) }
}

/// Whether the scheduler should [`sync`] now.
pub fn due(now_ms: i64) -> bool {
    state::load().links.iter().any(|l| l.due(now_ms))
}

/// How the connection behind a ledger source is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Health {
    /// the bank still answers: no statement to upload
    pub linked: bool,
    pub last_ok_ms: Option<i64>,
    /// its access ends then
    pub until_ms: Option<i64>,
    /// why no new rows come any more, in words
    pub problem: Option<String>,
}

/// A read that failed for this long is worth telling.
const TROUBLE_MS: i64 = 2 * 24 * HOUR_MS;

/// The state of `source`'s connection; None: no bank feeds it.
pub fn health(conn: &Connection, source: &str, now_ms: i64) -> Option<Health> {
    let links = state::load().links;
    if links.is_empty() {
        return None;
    }
    let known = places::all(conn);
    of_links(&links.iter().filter(|l| source_of(l, &known) == source).collect::<Vec<_>>(), now_ms)
}

fn of_links(links: &[&Link], now_ms: i64) -> Option<Health> {
    let newest = links.iter().max_by_key(|l| (l.open(now_ms), l.until_ms))?;
    let last_ok_ms = links.iter().filter_map(|l| l.last_ok_ms).max();
    let linked = newest.open(now_ms);
    let problem = if !linked {
        Some("Its access has ended: renew it in Settings, Data sources.".to_string())
    } else {
        newest.error.clone().filter(|_| last_ok_ms.is_none_or(|t| now_ms - t > TROUBLE_MS))
    };
    Some(Health { linked, last_ok_ms, until_ms: linked.then_some(newest.until_ms), problem })
}

/// Read one bank for the first time, all it has. Right after [`finish`].
/// `ledger` opens the db, and holds what else must wait meanwhile: only once
/// the bank has answered, which can take minutes.
pub fn read_first<L>(link: &str, ledger: impl FnOnce() -> Result<(Connection, L)>, log: Log) -> Result<()> {
    let Some(link) = claim(link, |l, _| l.importing && l.reads.is_empty())? else { return Ok(()) };
    let got = ask(&link, None);
    match ledger() {
        Ok((conn, _held)) => take(&conn, &link, None, got, log),
        Err(e) => failed(&link, &e, log),
    }
}

/// Read every bank that is due; `by_hand`: every bank that may be asked.
pub fn sync(conn: &Connection, by_hand: bool, log: Log) -> Result<()> {
    let ids: Vec<String> = state::load().links.into_iter().map(|l| l.id).collect();
    let mut errors = Vec::new();
    for id in ids {
        let read = || -> Result<()> {
            let Some(link) = claim(&id, |l, now| if by_hand && !l.importing { l.may_read(now) } else { l.due(now) })? else { return Ok(()) };
            // the first day to ask for; None: all there is
            let since = (!link.importing).then(|| first_day(read_to(conn, &link, config::utc_today()), config::utc_today()));
            take(conn, &link, since, ask(&link, since), log)
        };
        if let Err(e) = read() {
            errors.push(format!("{e:#}"));
        }
    }
    if errors.is_empty() { Ok(()) } else { Err(anyhow!("{}", errors.join("; "))) }
}

/// The link as it was, if it is to be read now. Claimed before the first
/// request, so two readers don't both ask.
fn claim(id: &str, when: impl Fn(&Link, i64) -> bool) -> Result<Option<Link>> {
    let now = now_ms();
    state::update(|s| {
        let l = s.links.iter_mut().find(|l| l.id == id).filter(|l| l.open(now) && when(l, now))?;
        let before = l.clone();
        l.started(now);
        Some(before)
    })
}

/// What a bank said of its accounts.
struct Got {
    answers: Vec<Answer>,
    /// accounts it doesn't show any more (their hashes)
    gone: Vec<String>,
    /// what is missing in it, for the owner
    notice: Option<String>,
}

/// One account's answer: its transactions, newest first, and its balances.
#[derive(Debug, Clone)]
pub struct Answer {
    pub account: state::Account,
    pub rows: Vec<Value>,
    pub balances: Vec<rows::Balance>,
}

/// Ask one bank for the days since `since` (None: all it has).
fn ask(link: &Link, since: Option<NaiveDate>) -> Result<Got> {
    let api = open_api()?;
    let mut got = Got { answers: Vec::new(), gone: Vec::new(), notice: None };
    let mut refusal = None;
    for a in link.accounts.iter().filter(|a| !a.closed) {
        let rows = match since {
            None => history(&api, &a.uid).map(|(rows, missing)| {
                if let Some(first) = missing {
                    got.notice = Some(format!("The bank didn't answer for the days before {}. Renew it in Settings, Data sources, to ask once more.", in_words(first)));
                }
                rows
            }),
            Some(d) => api.transactions(&a.uid, &[("date_from", d.to_string())]),
        };
        match rows {
            // rows without a balance are still rows
            Ok(rows) => got.answers.push(Answer { account: a.clone(), rows, balances: api.balances(&a.uid).map(|v| rows::balances(&v)).unwrap_or_default() }),
            // one account closed meanwhile: the others go on
            Err(e) if refused(&e).is_some_and(|r| matches!(r.code.as_str(), "ASPSP_ACCOUNT_NOT_ACCESSIBLE" | "ACCOUNT_DOES_NOT_EXIST")) => {
                got.gone.push(a.hash.clone());
                refusal = Some(e);
            }
            Err(e) => return Err(e),
        }
    }
    // not one left: that is the approval's trouble, not an account's
    match refusal {
        Some(e) if got.answers.is_empty() => Err(e),
        _ => Ok(got),
    }
}

/// All a bank has, and the first day it did answer for if it failed at what
/// is before that. "longest" stops at two years, even for one that has more:
/// that is asked for by date.
fn history(api: &Api, account: &str) -> Result<(Vec<Value>, Option<NaiveDate>)> {
    let mut rows = api.transactions(account, &[("strategy", "longest".into())])?;
    let day = |v: &Value| ["booking_date", "value_date", "transaction_date"].iter().find_map(|k| v[*k].as_str()).map(|d| d.chars().take(10).collect::<String>());
    // (an account with nothing in those years may still have older rows)
    let first = rows.iter().filter_map(day).min().unwrap_or_else(|| (config::utc_today() - Days::new(2 * 365)).to_string());
    let query = [("date_from", HISTORY_FROM.into()), ("date_to", first.clone())];
    // most banks have no more, and say so with this error
    let no_more = |e: &anyhow::Error| refused(e).is_some_and(|r| r.code == "WRONG_TRANSACTIONS_PERIOD");
    let older = match api.transactions(account, &query) {
        Err(e) if !no_more(&e) && !refused(&e).is_some_and(|r| r.too_many()) => api.transactions(account, &query),
        r => r,
    };
    match older {
        Ok(older) => {
            rows.extend(older.into_iter().filter(|v| day(v).is_some_and(|d| d < first)));
            Ok((rows, None))
        }
        Err(e) if no_more(&e) => Ok((rows, None)),
        // it shows them now or, for most banks, not until the next approval:
        // what did come is worth more than another try
        Err(_) => Ok((rows, first.parse().ok())),
    }
}

/// Bring what the bank said into the ledger, and note how it went.
fn take(conn: &Connection, link: &Link, since: Option<NaiveDate>, got: Result<Got>, log: Log) -> Result<()> {
    let (today, now) = (config::utc_today(), now_ms());
    let mut notices: Vec<String> = Vec::new();
    let from = since.map(|d| d + Days::new(EDGE_DAYS));
    // days nobody read, before it is read up to today: a ledger put back to an
    // older one, or a server that was off for months
    if let Some(from) = from.filter(|f| skips(read_to(conn, link, today), *f)) {
        notices.push(format!("Days before {} may be missing: the bank shows no older ones now. Renew it in Settings, Data sources, to read them.", in_words(from)));
    }
    let done = got.and_then(|got| {
        let stored = import(conn, &link.bank, &got.answers, from, today, now)?;
        Ok((got, stored))
    });
    let (got, stored) = match done {
        Ok(x) => x,
        Err(e) => return failed(link, &e, log),
    };
    log(&format!("[sync] {}: {} new row(s), {} known", link.bank, stored.added, stored.known + stored.matched));
    notices.extend(got.notice);
    let known = places::all(conn);
    if since.is_none() {
        let own = got.answers.iter().filter_map(|a| known.get(&a.account.hash)).flat_map(|p| &p.ledgers);
        for (l, n) in own.filter_map(|l| Some((l, stored.strays.get(&(l.source.clone(), l.account.clone()))?))).filter(|x| *x.1 >= STRAYS) {
            notices.push(format!("“{}” has {n} payments from your files that the bank doesn't show. If they are another account's, renew {} and tick that one too.", l.account, link.bank));
        }
    }
    let mut closed = BTreeSet::new();
    for a in link.accounts.iter().filter(|a| got.gone.contains(&a.hash) && a.gone_ms.is_some_and(|t| now - t >= GONE_MS)) {
        let place = known.get(&a.hash);
        let name = place.and_then(|p| p.ledgers.first()).map_or_else(|| rows::name(&link.bank, a), |l| l.account.clone());
        if let Some(p) = place {
            merge::close(conn, p.id, today)?;
        }
        notices.push(format!("The bank doesn't show “{name}” any more: it counts as closed, with nothing in it. If you still have it, renew {} and tick it.", link.bank));
        closed.insert(a.hash.clone());
    }
    state::update_link(&link.id, |l| {
        l.importing = false;
        l.last_ok_ms = Some(now_ms());
        l.error = None;
        l.wait_until_ms = 0;
        for a in &mut l.accounts {
            a.gone_ms = got.gone.contains(&a.hash).then(|| a.gone_ms.unwrap_or(now));
            a.closed |= closed.contains(&a.hash);
        }
        notices.into_iter().for_each(|n| l.notice(n));
    })
}

/// Say why a bank wasn't read.
fn failed(link: &Link, e: &anyhow::Error, log: Log) -> Result<()> {
    let text = words(e);
    log(&format!("[sync] {}: {text}", link.bank));
    let (ended, too_many) = refused(e).map_or((false, false), |r| (r.ended() || r.code == "ASPSP_PSU_ACTION_REQUIRED", r.too_many()));
    state::update_link(&link.id, |l| {
        l.ended |= ended;
        l.error = Some(text.clone());
        if too_many {
            l.wait_until_ms = now_ms() + 6 * HOUR_MS;
        }
    })?;
    // ended is for the owner to renew, not a sync that failed
    if ended { Ok(()) } else { Err(anyhow!("{}: {text}", link.bank)) }
}

/// The day all of `link`'s accounts were read up to, as this ledger knows it.
/// None: it has one that was never read into it.
fn read_to(conn: &Connection, link: &Link, today: NaiveDate) -> Option<NaiveDate> {
    let known = places::all(conn);
    let reach = today - Days::new(UNATTENDED_DAYS - OVERLAP_DAYS);
    link.accounts.iter().filter(|a| !a.closed && a.gone_ms.is_none()).map(|a| merge::read_to(conn, known.get(&a.hash)?.id, reach)).min()?
}

/// The first day a read asks for: some days again, and no more than a bank
/// shows without the owner there.
fn first_day(read_to: Option<NaiveDate>, today: NaiveDate) -> NaiveDate {
    let longest = today - Days::new(UNATTENDED_DAYS);
    read_to.map_or(longest, |d| (d.min(today) - Days::new(OVERLAP_DAYS)).max(longest))
}

/// Whether an answer that has everything from `from` on leaves out days.
fn skips(read_to: Option<NaiveDate>, from: NaiveDate) -> bool {
    read_to.is_none_or(|d| d + Days::new(1) < from)
}

/// What [`import`] did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stored {
    pub added: usize,
    /// rows the files had already brought
    pub matched: usize,
    /// rows of an earlier read
    pub known: usize,
    /// (source, account) -> payments of the files the bank doesn't have
    pub strays: BTreeMap<(String, String), usize>,
}

/// Bring one bank's answers into the ledger, all of them or none. They have
/// all the bank has since `from` (None: ever).
pub fn import(conn: &Connection, bank: &str, got: &[Answer], from: Option<NaiveDate>, today: NaiveDate, now_ms: i64) -> Result<Stored> {
    db::atomic(conn, || {
        conn.execute_batch(merge::SCHEMA)?;
        let news = merge::add(conn, bank, got, from, today, now_ms)?;
        let shown = merge::show(conn, &places::formats())?;
        categorize::recategorize(conn)?;
        let added = news.ids.iter().filter(|id| shown.ids.contains(*id)).count();
        Ok(Stored { added, matched: news.ids.len() - added, known: news.known, strays: shown.strays })
    })
}

// ---------- the sources it brings ----------

/// The label of a bank Anser has no parser of ("bank_ing" -> "ING").
fn label(source: &str) -> Option<String> {
    let words = source.strip_prefix(rows::PREFIX)?;
    if let Some(l) = state::load().labels.get(source) {
        return Some(l.clone());
    }
    // a ledger moved to another server: the name from the key
    Some(words.split('_').map(|w| match w.chars().next() {
        Some(c) if w.len() > 3 => c.to_uppercase().chain(w.chars().skip(1)).collect(),
        _ => w.to_uppercase(),
    }).collect::<Vec<String>>().join(" "))
}

/// (user, source) -> its spec. The label is what that user's bank is called.
static SPECS: Mutex<BTreeMap<(i64, String), &'static SourceSpec>> = Mutex::new(BTreeMap::new());

fn forget_label(source: &str) {
    SPECS.lock().unwrap_or_else(|p| p.into_inner()).remove(&(tenant::uid(), source.to_string()));
}

/// The spec of a source only the banks feed.
pub fn spec(source: &str) -> Option<&'static SourceSpec> {
    if !source.starts_with(rows::PREFIX) {
        return None;
    }
    let mut known = SPECS.lock().unwrap_or_else(|p| p.into_inner());
    let key = (tenant::uid(), source.to_string());
    if let Some(s) = known.get(&key) {
        return Some(s);
    }
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    let s: &'static SourceSpec = Box::leak(Box::new(SourceSpec {
        key: leak(source.to_string()),
        kind: Kind::Bank,
        currency: None,
        balance_method: BalanceMethod::Cumsum,
        cashflow: true,
        label: leak(label(source)?),
    }));
    known.insert(key, s);
    Some(s)
}

/// The sources in the ledger that only the banks feed. (One of the owner's
/// formats may be called like that: it is a file source.)
pub fn sources(conn: &Connection) -> Vec<&'static SourceSpec> {
    let read = || -> rusqlite::Result<Vec<String>> {
        let mut st = conn.prepare_cached("SELECT DISTINCT source FROM bank_transactions WHERE source >= 'bank_' AND source < 'bank`' ORDER BY source")?;
        let rows = st.query_map([], |r| r.get(0))?;
        rows.collect()
    };
    read().unwrap_or_default().iter().filter(|s| crate::sources::format::get(s).is_none()).filter_map(|s| spec(s)).collect()
}
