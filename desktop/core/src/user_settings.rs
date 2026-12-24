//! Budgets, the cash-flow calendar and saved filters, kept on the server
//! (the bundle's `user_settings` section) and shared by every device and the
//! web app. This is the client's copy: filled from each bundle, changed
//! locally at once on a write, and written through `PUT /api/settings/{key}`.
//!
//! A change the server hasn't confirmed is pending: it lies over every
//! bundle's value, and one that failed on the network or with a 5xx is sent
//! again after the next load (a sync) or by [`retry`]. A refusal (4xx) is
//! final. One write per key is in flight; a newer value waits for it. Pending
//! changes live in memory only, and a sign-in drops them: they belong to the
//! account before it.
//!
//! An older server sends no section: [`server_side`] is false and the app
//! keeps using its local toml files.

use std::collections::BTreeMap;
use std::sync::{Mutex, MutexGuard};

use serde_json::{Map, Value};

use crate::client::{self, BoxFuture, Reply, Request, Response, Sender};
use crate::Bundle;

/// Keys a server older than them refuses (404) without that being an error:
/// the value stays here for the session, and the app's local file has it.
const NEWER_KEYS: [&str; 1] = ["invest"];

const SIGNED_IN_SINCE: &str = "you signed in again before it got through, so make the change once more";

/// Where a key's last write stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Saving,
    Saved,
    /// it didn't get through (why); it is sent again
    NotSaved(String),
    /// the server said no (why); the value is dropped
    Refused(String),
}

#[derive(Debug, PartialEq)]
enum State {
    Sending,
    Unsent(String),
    Refused(String),
    Saved,
    /// an older server that doesn't know the key: never an error
    Unsupported,
}

struct Write {
    value: Value,
    /// counts the changes, so an answer to an older value doesn't settle a newer
    version: u64,
    state: State,
    /// who waits for the outcome
    waiters: Vec<Sender<Reply>>,
}

impl Write {
    fn pending(&self) -> bool {
        matches!(self.state, State::Sending | State::Unsent(_) | State::Unsupported)
    }
}

/// The settings and the writes, apart from how requests go out.
#[derive(Default)]
struct Settings {
    /// None: the server keeps no settings (or nothing loaded yet).
    values: Option<Map<String, Value>>,
    writes: BTreeMap<String, Write>,
}

impl Settings {
    /// A bundle's section, with what is pending laid over it.
    fn load(&mut self, mut server: Option<Map<String, Value>>) {
        match server.as_mut() {
            Some(m) => {
                // a server that has the key now does know it
                self.writes.retain(|k, w| !(w.state == State::Unsupported && m.contains_key(k)));
                self.lay_over(m);
            }
            // (one in flight still has someone waiting for its answer)
            None => self.writes.retain(|_, w| w.state == State::Sending),
        }
        self.values = server;
    }

    fn lay_over(&self, m: &mut Map<String, Value>) {
        for (k, w) in self.writes.iter().filter(|(_, w)| w.pending()) {
            m.insert(k.clone(), w.value.clone());
        }
    }

    /// Change `key` here. True when the caller must start sending it (else a
    /// write is in flight and takes this value next, or the server can't).
    fn change(&mut self, key: &str, value: Value) -> Option<bool> {
        self.values.as_mut()?.insert(key.to_string(), value.clone());
        let w = self.writes.entry(key.to_string()).or_insert_with(|| Write { value: Value::Null, version: 0, state: State::Saved, waiters: Vec::new() });
        w.value = value;
        w.version += 1;
        if matches!(w.state, State::Sending | State::Unsupported) {
            return Some(false);
        }
        w.state = State::Sending;
        Some(true)
    }

    /// What to send now.
    fn next(&self, key: &str) -> Option<(Value, u64)> {
        self.writes.get(key).filter(|w| w.state == State::Sending).map(|w| (w.value.clone(), w.version))
    }

    /// The server answered the write of `version`. None: a newer value
    /// waits, send it. Else the outcome is final: who to tell.
    fn answer(&mut self, key: &str, version: u64, reply: &Reply) -> Option<Vec<Sender<Reply>>> {
        let Some(w) = self.writes.get_mut(key) else { return Some(Vec::new()) };
        if w.version != version {
            return None;
        }
        w.state = match reply {
            Ok(r) if r.ok() => State::Saved,
            Ok(r) if r.status == 404 && NEWER_KEYS.contains(&key) => State::Unsupported,
            Ok(r) if (400..500).contains(&r.status) => State::Refused(r.error()),
            Ok(r) => State::Unsent(r.error()),
            Err(e) => State::Unsent(e.clone()),
        };
        Some(std::mem::take(&mut w.waiters))
    }

    /// The writes that failed and are to be sent again, marked as sending.
    fn resend(&mut self, only: Option<&str>) -> Vec<String> {
        self.writes.iter_mut()
            .filter(|(k, w)| matches!(w.state, State::Unsent(_)) && only.is_none_or(|o| o == k.as_str()))
            .map(|(k, w)| {
                w.state = State::Sending;
                k.clone()
            })
            .collect()
    }

    /// Someone signed in, maybe someone else: what the account before didn't
    /// get through isn't theirs. Who to tell.
    fn drop_unsent(&mut self) -> Vec<Sender<Reply>> {
        let mut waiters = Vec::new();
        for w in self.writes.values_mut().filter(|w| w.pending()) {
            // (the answer to one in flight settles nothing here any more)
            w.version += 1;
            w.state = State::Refused(SIGNED_IN_SINCE.into());
            waiters.append(&mut w.waiters);
        }
        waiters
    }

    fn status(&self, key: &str) -> Option<Status> {
        Some(match &self.writes.get(key)?.state {
            State::Sending => Status::Saving,
            State::Saved => Status::Saved,
            State::Unsent(e) => Status::NotSaved(e.clone()),
            State::Refused(e) => Status::Refused(e.clone()),
            State::Unsupported => return None,
        })
    }
}

static STATE: Mutex<Settings> = Mutex::new(Settings { values: None, writes: BTreeMap::new() });

fn state() -> MutexGuard<'static, Settings> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Take the server's settings from a freshly loaded bundle, and send again
/// what didn't get through.
pub fn set_from_bundle(b: &Bundle) {
    let resend = {
        let mut s = state();
        s.load(b.at(&["user_settings"]).as_object().cloned());
        s.resend(None)
    };
    resend.into_iter().for_each(start);
}

/// A bundle's `user_settings` section with what is pending laid over it, for
/// a reader of the raw bundle (crate::base).
pub(crate) fn overlaid(section: Option<&Value>) -> Value {
    let Some(mut m) = section.and_then(Value::as_object).cloned() else { return Value::Null };
    state().lay_over(&mut m);
    Value::Object(m)
}

pub fn server_side() -> bool {
    state().values.is_some()
}

pub fn get(key: &str) -> Option<Value> {
    state().values.as_ref()?.get(key).cloned()
}

/// Where the last write of `key` this run stands (None: there was none).
pub fn status(key: &str) -> Option<Status> {
    state().status(key)
}

/// Change a setting here now and write it to the server in the background.
/// False when the server keeps no settings (the caller saves locally).
pub fn save(key: &str, value: Value) -> bool {
    put(key, value).is_some()
}

/// Change a setting here now and write it to the server. The returned future
/// is the outcome of the latest value (the write goes on if it is dropped).
/// None when the server keeps no settings.
pub fn put(key: &str, value: Value) -> Option<BoxFuture> {
    let (tx, rx) = client::oneshot();
    let go = {
        let mut s = state();
        let go = s.change(key, value)?;
        match s.writes.get_mut(key) {
            Some(w) if w.state == State::Sending => w.waiters.push(tx),
            // an older server: nothing is sent
            _ => tx.send(Ok(Response { status: 404, body: Vec::new() })),
        }
        go
    };
    if go {
        start(key.to_string());
    }
    Some(Box::pin(rx))
}

/// Send a failed write again (the message's Retry).
pub fn retry(key: &str) {
    let resend = state().resend(Some(key));
    resend.into_iter().for_each(start);
}

/// After a sign-in in the running app: nothing pending may reach the account
/// signed in to, which may be another person's.
pub(crate) fn signed_in() {
    let waiters = state().drop_unsent();
    waiters.into_iter().for_each(|w| w.send(Err(SIGNED_IN_SINCE.into())));
}

/// Ready once no write of `key` is in flight.
pub fn settled(key: &str) -> BoxFuture {
    let (tx, rx) = client::oneshot();
    match state().writes.get_mut(key).filter(|w| w.state == State::Sending) {
        Some(w) => w.waiters.push(tx),
        None => tx.send(Ok(Response { status: 200, body: Vec::new() })),
    }
    Box::pin(rx)
}

/// Send `key`'s value, and again while newer ones arrive.
fn start(key: String) {
    client::spawn(Box::pin(async move {
        loop {
            let Some((value, version)) = state().next(&key) else { break };
            let reply = client::send(Request::new("PUT", &format!("/api/settings/{key}")).json(&value)).await;
            let done = state().answer(&key, version, &reply);
            if let Some(waiters) = done {
                waiters.into_iter().for_each(|w| w.send(reply.clone()));
                break;
            }
        }
        Ok(Response::default())
    }));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn section(v: Value) -> Option<Map<String, Value>> {
        v.as_object().cloned()
    }

    fn reply(status: u16, error: &str) -> Reply {
        Ok(Response { status, body: serde_json::to_vec(&json!({"error": error})).unwrap() })
    }

    fn loaded() -> Settings {
        let mut s = Settings::default();
        s.load(section(json!({"budgets": 1})));
        s
    }

    fn value(s: &Settings, key: &str) -> Value {
        s.values.as_ref().unwrap().get(key).cloned().unwrap_or(Value::Null)
    }

    #[test]
    fn follows_the_bundle() {
        let mut s = Settings::default();
        s.load(None);
        assert_eq!(s.change("budgets", json!({})), None, "an older server: stay local");
        s.load(section(json!({"budgets": {"monthly": {"Dining": 1.0}}})));
        assert_eq!(value(&s, "budgets"), json!({"monthly": {"Dining": 1.0}}));
        assert_eq!(value(&s, "calendar"), Value::Null);
        assert_eq!(s.status("budgets"), None);
    }

    #[test]
    fn a_failed_write_stays_over_every_bundle_and_is_sent_again() {
        for failed in [Err("no route".to_string()), reply(503, "busy")] {
            let mut s = loaded();
            assert_eq!(s.change("budgets", json!(2)), Some(true));
            assert_eq!(s.status("budgets"), Some(Status::Saving), "never saved before the answer");
            s.load(section(json!({"budgets": 1})));
            assert_eq!(value(&s, "budgets"), json!(2), "a sync meanwhile doesn't undo it");
            assert!(s.resend(None).is_empty(), "in flight already");
            let (v, ver) = s.next("budgets").unwrap();
            assert_eq!(v, json!(2));
            assert!(s.answer("budgets", ver, &failed).is_some());
            assert!(matches!(s.status("budgets"), Some(Status::NotSaved(_))));
            s.load(section(json!({"budgets": 1})));
            assert_eq!(value(&s, "budgets"), json!(2));
            assert_eq!(s.resend(Some("calendar")), Vec::<String>::new());
            assert_eq!(s.resend(None), ["budgets"]);
            let (_, ver) = s.next("budgets").unwrap();
            s.answer("budgets", ver, &reply(200, ""));
            assert_eq!(s.status("budgets"), Some(Status::Saved));
            s.load(section(json!({"budgets": 3})));
            assert_eq!(value(&s, "budgets"), json!(3), "saved: the server's from here on");
        }
    }

    #[test]
    fn a_refusal_is_final() {
        let mut s = loaded();
        s.change("budgets", json!(2));
        let (_, ver) = s.next("budgets").unwrap();
        s.answer("budgets", ver, &reply(400, "too large"));
        assert_eq!(s.status("budgets"), Some(Status::Refused("too large".into())));
        assert!(s.resend(None).is_empty());
        s.load(section(json!({"budgets": 1})));
        assert_eq!(value(&s, "budgets"), json!(1));
    }

    #[test]
    fn a_sign_in_drops_what_the_account_before_did_not_get_through() {
        let mut s = loaded();
        s.change("budgets", json!(2));
        let (_, old) = s.next("budgets").unwrap();
        s.answer("budgets", old, &Err("offline".into()));
        s.change("calendar", json!("in flight"));
        let (_, flying) = s.next("calendar").unwrap();
        s.drop_unsent();
        assert!(s.resend(None).is_empty() && s.next("calendar").is_none(), "nothing goes to the new account");
        assert!(matches!(s.status("budgets"), Some(Status::Refused(_))), "and it says so");
        // the answer to the one in flight comes late: it isn't sent again
        assert!(s.answer("calendar", flying, &Err("offline".into())).is_none() && s.next("calendar").is_none());
        s.load(section(json!({"budgets": 7})));
        assert_eq!((value(&s, "budgets"), value(&s, "calendar")), (json!(7), Value::Null), "the new account's own");
        assert_eq!(s.change("budgets", json!(8)), Some(true), "a new change goes out as ever");
    }

    #[test]
    fn the_latest_value_wins() {
        for first in [reply(200, ""), reply(400, "no"), Err("offline".to_string())] {
            let mut s = loaded();
            assert_eq!(s.change("budgets", json!(2)), Some(true));
            let (_, old) = s.next("budgets").unwrap();
            assert_eq!(s.change("budgets", json!(3)), Some(false), "waits for the one in flight");
            assert!(s.answer("budgets", old, &first).is_none(), "not settled: the newer value goes out");
            assert_eq!(s.status("budgets"), Some(Status::Saving));
            let (v, ver) = s.next("budgets").unwrap();
            assert_eq!(v, json!(3));
            s.answer("budgets", ver, &reply(200, ""));
            assert_eq!(s.status("budgets"), Some(Status::Saved));
        }
    }

    #[test]
    fn an_older_server_refusing_a_newer_key_is_no_error() {
        let mut s = loaded();
        s.change("invest", json!({"return_pct": 5}));
        let (_, ver) = s.next("invest").unwrap();
        s.answer("invest", ver, &reply(404, "no such setting"));
        assert_eq!(s.status("invest"), None);
        s.load(section(json!({})));
        assert_eq!(value(&s, "invest"), json!({"return_pct": 5}), "kept for the session");
        assert!(s.resend(None).is_empty());
        assert_eq!(s.change("invest", json!({"return_pct": 4})), Some(false), "not sent again");
        s.load(section(json!({"invest": {"return_pct": 7}})));
        assert_eq!(value(&s, "invest"), json!({"return_pct": 7}), "an updated server");
        // any other key's 404 is a refusal
        s.change("budgets", json!(2));
        let (_, ver) = s.next("budgets").unwrap();
        s.answer("budgets", ver, &reply(404, "no such setting"));
        assert!(matches!(s.status("budgets"), Some(Status::Refused(_))));
    }
}
