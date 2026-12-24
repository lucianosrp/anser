//! The demo account ("Just try it" on the wizard): a made-up household to
//! look around with, before (or instead of) setting up a server.
//!
//! * Desktop: a profile of its own (crate::profiles, id [`ID`], url
//!   [`URL`]) whose replica the app builds on this machine
//!   (anser_engine::demo, into `profiles/_demo/`). Its URL is not a
//!   server: nothing here ever sends a request for it. It is never
//!   encrypted, never synced, never uploaded; leaving it deletes it.
//! * Browser: the page fetched `/api/demo/*` at boot (the server builds
//!   the same household, no sign-in, no user data) and [`set_active`] says
//!   so for the rest of the session.
//!
//! While it is active every call a page makes ([`crate::client::send`])
//! is answered here, never by a server: reads that have an answer get it
//! (who is signed in, the profile), European banks are played through on
//! made-up state ([`bank_start`]), everything else, and every other write,
//! gets a gentle refusal ([`NOTE`]). Sync, pairing, uploads, backups and the
//! web app install refuse with the same words ([`refuse`]).

use std::sync::Mutex;

use serde_json::{json, Value};

use crate::banklink;
use crate::client::{Request, Response};

/// The demo profile's id (and its replica's folder name): no server's
/// profile can have it (profiles::slug never makes an underscore).
pub const ID: &str = "_demo";
/// Its "server": not a URL any HTTP client takes.
pub const URL: &str = "demo:";
/// Whose data it is (anser_engine::demo::NAME).
pub const NAME: &str = "Alex Demo";
/// What the app calls it.
pub const LABEL: &str = "Demo, made-up data";
/// What a refused action says.
pub const NOTE: &str = "Demo data, sign in to use your own.";

/// Is this the demo's URL?
pub fn is_url(url: &str) -> bool {
    url.trim().trim_end_matches('/') == URL
}

#[cfg(not(feature = "native"))]
static WEB: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The browser loaded the demo (the entry point, at boot).
#[cfg(not(feature = "native"))]
pub fn set_active(on: bool) {
    WEB.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// A desktop app opened on the demo without switching profiles (the NSH
/// app's `--demo`): every request is answered here, as for the demo profile.
#[cfg(feature = "native")]
static FORCED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Treat this process as the demo whatever the active profile ([`FORCED`]).
#[cfg(feature = "native")]
pub fn force(on: bool) {
    FORCED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// Is the demo what's on screen? Desktop: the active profile is the demo's
/// (read only when the profiles exist: this never makes them), or [`force`]d.
pub fn active() -> bool {
    #[cfg(feature = "native")]
    {
        FORCED.load(std::sync::atomic::Ordering::Relaxed) || (crate::profiles::file().exists() && is_url(&crate::profiles::active().url))
    }
    #[cfg(not(feature = "native"))]
    {
        WEB.load(std::sync::atomic::Ordering::Relaxed)
    }
}

/// An error with [`NOTE`] when the demo is on, or `server` is its URL.
pub fn refuse(server: &str) -> anyhow::Result<()> {
    if is_url(server) || active() {
        anyhow::bail!("{NOTE}");
    }
    Ok(())
}

/// The source catalog the engine serves, as a file kept in step with it by
/// a test (engine/tests/catalog_docs.rs), so the demo shows the real text
/// without core seeing the engine.
const CATALOG: &str = include_str!("catalog.json");

/// The demo's profile, as its bundle has it (crate::Bundle::load keeps it).
static PROFILE: Mutex<Option<Value>> = Mutex::new(None);

/// The demo's capabilities, as its bundle has them: what GET /api/sources
/// reports as set up, so Data sources agrees with Supported sources.
static CAPS: Mutex<Option<Value>> = Mutex::new(None);

pub fn remember(bundle: &Value) {
    if let Some(c) = bundle.get("capabilities").filter(|c| c.is_object()) {
        *CAPS.lock().unwrap_or_else(|e| e.into_inner()) = Some(c.clone());
    }
    if let Some(p) = bundle.get("profile").filter(|p| p.is_object()) {
        *PROFILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(p.clone());
    }
}

/// Who the demo is signed in as: its own user, on a server that wants
/// nothing (so no page asks to sign in).
pub fn whoami() -> Value {
    json!({"paired": true, "device": {"id": 0, "name": "this computer"}, "auth_mode": "off", "auth_mode_from_env": false,
           "household": false, "signup": "", "user": {"id": 0, "name": NAME, "role": "user", "data": true}})
}

/// GET /api/sources in the demo: each API source of the catalog, set up
/// when the demo's capabilities say it has data (or a key) for it.
fn sources() -> Value {
    let caps = crate::capabilities::Capabilities::from_value(CAPS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().unwrap_or(&Value::Null));
    let catalog: Value = serde_json::from_str(CATALOG).unwrap_or(Value::Null);
    let api: Vec<Value> = catalog["api"].as_array().into_iter().flatten().map(|a| {
        let key = a["key"].as_str().unwrap_or("");
        let on = caps.sources.iter().any(|s| s.key == key && (s.has_data || s.configured));
        json!({"key": key, "label": a["label"], "configured": on, "env_keys": [], "configured_via": if on { json!("store") } else { Value::Null }, "fields": []})
    }).collect();
    json!({"generated_ms": 0, "api": api, "files": []})
}

// ---------- European banks (banklink) ----------

/// The made-up connections, and when what is under way comes through.
struct Banks {
    status: banklink::Status,
    /// unix ms: the added key works from then (Enable Banking's activation)
    active_at: i64,
    /// the bank being approved, and unix ms: it comes back then
    approving: Option<(String, String, i64)>,
    /// unix ms: the new connection's history is read by then
    read_at: i64,
}

static BANKS: Mutex<Option<Banks>> = Mutex::new(None);

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn made_up(status: banklink::Status) -> Banks {
    Banks { status, active_at: i64::MAX, approving: None, read_at: 0 }
}

/// Where the demo's banks start: `stage` is the dev aid's ("join" .. "connected",
/// see the NSH app's banklink); "" is [`banklink::demo`], what Settings shows.
pub fn bank_start(stage: &str) {
    let now = now_ms();
    let key = |active| Some(banklink::Key { hint: "…4d1e".into(), name: "Anser".into(), active, ..Default::default() });
    let status = match stage {
        "" | "connected" => banklink::demo(now),
        "activate" => banklink::Status { key: key(false), ..Default::default() },
        "banks" | "chosen" | "waiting" => banklink::Status { key: key(true), ..Default::default() },
        _ => banklink::Status::default(),
    };
    *BANKS.lock().unwrap_or_else(|e| e.into_inner()) = Some(made_up(status));
}

/// The demo's short bank list.
fn bank_list(country: &str) -> Vec<banklink::Bank> {
    let mut names = vec!["N26", "Revolut", "ING", "Wise"];
    names.extend_from_slice(match country {
        "DE" => &["Deutsche Bank", "Commerzbank", "DKB", "Sparkasse"],
        "FR" => &["BNP Paribas", "Crédit Agricole", "Boursorama"],
        "IT" => &["Intesa Sanpaolo", "UniCredit", "Fineco"],
        "ES" => &["Santander", "BBVA", "CaixaBank"],
        _ => &["Example Bank"],
    });
    names.into_iter().map(|n| banklink::Bank { name: n.into(), country: country.into(), days: 180 }).collect()
}

/// The `/api/bank*` calls, answered from made-up state: a key works a few
/// seconds after it was added, an approval comes back after two.
fn bank(req: &Request, path: &str, now: i64) -> Option<Value> {
    let mut held = BANKS.lock().unwrap_or_else(|e| e.into_inner());
    let b = held.get_or_insert_with(|| made_up(banklink::demo(now)));
    let body: Value = req.body.as_deref().and_then(|x| serde_json::from_slice(x).ok()).unwrap_or(Value::Null);
    let text = |k: &str| body[k].as_str().unwrap_or("").to_string();
    // what came through since the last call
    if b.status.key.as_ref().is_some_and(|k| !k.active) && now >= b.active_at {
        b.status.key.iter_mut().for_each(|k| k.active = true);
    }
    if let Some((name, country, at)) = b.approving.clone() {
        if now >= at {
            b.approving = None;
            b.status.waiting = None;
            b.read_at = now + 6_000;
            let source = match name.as_str() {
                "N26" => "n26".to_string(),
                "Revolut" => "revolut_new".to_string(),
                _ => format!("bank_{}", name.to_lowercase().replace(' ', "_")),
            };
            // a renewal keeps what the bank already brought
            let old = b.status.links.iter().position(|l| l.bank == name).map(|i| b.status.links.remove(i));
            let account = banklink::Account { name: "Main Account".into(), currency: "EUR".into(), balance: Some(1250.0), ..Default::default() };
            b.status.links.push(banklink::Link {
                id: format!("demo-{now}"), bank: name, country, source, until_ms: now + 180 * 86_400_000, importing: true,
                last_ok_ms: old.as_ref().and_then(|l| l.last_ok_ms), accounts: old.map_or_else(|| vec![account], |l| l.accounts), ..Default::default()
            });
        }
    }
    if now >= b.read_at {
        for l in b.status.links.iter_mut().filter(|l| l.importing) {
            l.importing = false;
            l.last_ok_ms = Some(now);
            l.accounts.iter_mut().filter(|a| a.rows == 0).for_each(|a| a.rows = 184);
        }
    }
    match (req.method.as_str(), path) {
        ("GET", "/api/bank") => {}
        ("GET", "/api/bank/banks") => {
            let country = req.path.split("country=").nth(1).unwrap_or("DE");
            return Some(json!({"banks": bank_list(country)}));
        }
        ("PUT", "/api/bank/key") => {
            b.status.key = Some(banklink::Key { hint: "…4d1e".into(), name: "Anser".into(), ..Default::default() });
            b.active_at = now + 6_000;
        }
        ("DELETE", "/api/bank/key") => *b = made_up(Default::default()),
        ("POST", "/api/bank/connect") => {
            let bank = text("bank");
            b.status.waiting = Some(banklink::Waiting { bank: bank.clone(), since_ms: now, error: None });
            b.approving = Some((bank, text("country"), now + 2_000));
            // no address: the demo opens nothing
            return Some(json!({"url": ""}));
        }
        ("POST", "/api/bank/finish") => b.approving.iter_mut().for_each(|a| a.2 = now),
        ("DELETE", p) => {
            let id = p.strip_prefix("/api/bank/links/")?;
            b.status.links.retain(|l| l.id != id);
        }
        _ => return None,
    }
    serde_json::to_value(&b.status).ok()
}

/// The answer to a page's call while the demo is on.
pub fn reply(req: &Request) -> Response {
    let ok = |v: Value| Response { status: 200, body: serde_json::to_vec(&v).unwrap_or_default() };
    let path = req.path.split('?').next().unwrap_or("");
    if path == "/api/bank" || path.starts_with("/api/bank/") {
        if let Some(v) = bank(req, path, now_ms()) {
            return ok(v);
        }
    }
    if req.method == "GET" {
        match path {
            "/api/whoami" => return ok(whoami()),
            "/api/profile" => {
                let p = PROFILE.lock().unwrap_or_else(|e| e.into_inner()).clone();
                return ok(p.unwrap_or_else(|| json!({"name": NAME, "base_currency": "EUR", "onboarding_step": "done"})));
            }
            "/api/sources" => return ok(sources()),
            "/api/sources/catalog" => return Response { status: 200, body: CATALOG.as_bytes().to_vec() },
            // initials: no picture
            "/api/profile/avatar" => return Response { status: 404, body: vec![] },
            _ => {}
        }
    }
    Response { status: 403, body: serde_json::to_vec(&json!({"ok": false, "error": NOTE})).unwrap_or_default() }
}

// ---------- the browser's way in and out ----------

static WEB_HOOKS: std::sync::OnceLock<(fn(), fn())> = std::sync::OnceLock::new();

/// Web: how to open the demo and how to leave it (the entry point: a
/// navigation to the page with or without `?demo=1`).
pub fn set_web_hooks(enter: fn(), leave: fn()) {
    let _ = WEB_HOOKS.set((enter, leave));
}

/// Web: open the demo. False when this build can't.
pub fn enter_web() -> bool {
    WEB_HOOKS.get().map(|(e, _)| e()).is_some()
}

/// Web: back to the real thing (the sign-in screen, or the data).
pub fn leave_web() -> bool {
    WEB_HOOKS.get().map(|(_, l)| l()).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_banks_are_played_through() {
        let call = |m: &str, path: &str, v: Value| reply(&Request::new(m, path).json(&v)).json();
        bank_start("join");
        assert!(call("GET", "/api/bank", json!(null))["key"].is_null());
        assert_eq!(call("PUT", "/api/bank/key", json!({}))["key"]["active"], false);
        assert!(!call("GET", "/api/bank/banks?country=FR", json!(null))["banks"].as_array().unwrap().is_empty());
        assert_eq!(call("POST", "/api/bank/connect", json!({"bank": "N26", "country": "DE"}))["url"], "");
        assert_eq!(call("GET", "/api/bank", json!(null))["waiting"]["bank"], "N26");
        let s = call("POST", "/api/bank/finish", json!({"address": "x"}));
        assert_eq!(s["waiting"]["bank"], "N26", "it comes through with the next read");
        let s = call("GET", "/api/bank", json!(null));
        assert_eq!((s["links"][0]["source"].as_str(), s["links"][0]["importing"].as_bool()), (Some("n26"), Some(true)));
        let id = s["links"][0]["id"].as_str().unwrap().to_string();
        assert!(call("DELETE", &format!("/api/bank/links/{id}"), json!(null))["links"].as_array().unwrap().is_empty());
        bank_start("");
    }

    #[test]
    fn answers_reads_and_refuses_writes() {
        assert!(is_url("demo:") && is_url(" demo:/") && !is_url("https://server.ts.net"));
        let who: crate::client::WhoAmI = serde_json::from_slice(&reply(&Request::new("GET", "/api/whoami")).body).unwrap();
        assert!(who.known() && !who.no_data_yet() && !who.admin());
        assert_eq!(who.user.unwrap().name, NAME);
        remember(&json!({"profile": {"name": NAME, "base_currency": "EUR"}}));
        let p = reply(&Request::new("GET", "/api/profile"));
        assert_eq!((p.status, p.json()["base_currency"].as_str()), (200, Some("EUR")));
        for (m, path) in [("PUT", "/api/profile"), ("POST", "/upload"), ("PUT", "/api/settings/budgets"), ("POST", "/sync")] {
            let r = reply(&Request::new(m, path));
            assert_eq!((r.status, r.error()), (403, NOTE.to_string()), "{m} {path}");
        }
        assert_eq!(reply(&Request::new("GET", "/api/profile/avatar")).status, 404);
        // the sources report follows the capabilities
        remember(&json!({"capabilities": {"features": {}, "sources": [{"key": "binance", "kind": "exchange", "group": "crypto", "label": "Binance", "has_data": true}]}}));
        let src = reply(&Request::new("GET", "/api/sources")).json();
        let on = |k: &str| src["api"].as_array().unwrap().iter().find(|a| a["key"] == k).map(|a| a["configured"] == true);
        assert_eq!((on("binance"), on("ibkr")), (Some(true), Some(false)));
        let c = reply(&Request::new("GET", "/api/sources/catalog")).json();
        assert!(c["files"].as_array().is_some_and(|f| !f.is_empty()) && c["api"].as_array().is_some_and(|a| !a.is_empty()));
        assert!(refuse("demo:").is_err());
    }
}
