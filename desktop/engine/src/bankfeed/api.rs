//! Enable Banking's API (enablebanking.com/docs/api/reference), the part an
//! account's owner needs to read their own.
//!
//! Everything else in Anser only ever GETs (fetch/http.rs). Asking a bank for
//! access takes a POST, so this file has its own client, and [`allowed`] is
//! all it can send: approvals, sessions and reads, to one host. A payment
//! has another path, and none is asked for here.
//!
//! Requests carry a token signed with the owner's key (RS256), good for an
//! hour. Neither the key, a token, a session nor an approval's code is ever
//! logged or put in an error.

use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use base64::Engine;
use ring::signature::{RsaKeyPair, RSA_PKCS1_SHA256};
use serde_json::{json, Value};

use crate::fetch::http;

const HOST: &str = "https://api.enablebanking.com";
/// A bank may take its time over a long history; Enable Banking itself, where
/// someone waits for the answer, may not.
const BANK_TIMEOUT: Duration = Duration::from_secs(90);
const TIMEOUT: Duration = Duration::from_secs(20);
/// Pages of one account's history: more than anyone has.
const PAGES: usize = 400;
/// How long one approval may last at the most, whatever the list says.
const LONGEST: i64 = 2 * 366 * 86_400;

/// What the API answered, or why it didn't, by its own code.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub status: u16,
    pub code: String,
    pub message: String,
}

impl std::error::Error for Refused {}

impl std::fmt::Display for Refused {
    /// In words for the owner.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let words = match self.code.as_str() {
            "ASPSP_RATE_LIMIT_EXCEEDED" => "The bank answers no more requests today. Anser asks again in a few hours.",
            "EXPIRED_SESSION" | "CLOSED_SESSION" | "REVOKED_SESSION" | "SESSION_DOES_NOT_EXIST" | "WRONG_SESSION_STATUS" =>
                "The bank's access has ended. Renew it.",
            "ASPSP_ERROR" | "ASPSP_TIMEOUT" => "The bank didn't answer. Anser tries again later.",
            "ASPSP_PSU_ACTION_REQUIRED" => "The bank wants you to approve again. Renew it.",
            "ASPSP_ACCOUNT_NOT_ACCESSIBLE" | "ACCOUNT_DOES_NOT_EXIST" => "The bank doesn't show this account any more.",
            "EXPIRED_AUTHORIZATION_CODE" | "WRONG_AUTHORIZATION_CODE" | "ALREADY_AUTHORIZED" =>
                "This approval was used already or took too long. Start again.",
            "REDIRECT_URI_NOT_ALLOWED" => "Enable Banking doesn't know this server's address. Add it to the application's redirect URLs.",
            "NO_ACCOUNTS_ADDED" => "Link your accounts at Enable Banking first.",
            "WRONG_ASPSP_PROVIDED" => "Enable Banking doesn't have this bank.",
            _ if matches!(self.status, 401 | 403) => "Enable Banking doesn't accept this key.",
            _ => {
                let m = crate::fetch::status::scrub(&self.message, &[]);
                return write!(f, "Enable Banking answered {}{}{m}", self.status, if m.is_empty() { "" } else { ": " });
            }
        };
        f.write_str(words)
    }
}

/// The refusal behind an error, if that is what it was.
pub fn refused(e: &anyhow::Error) -> Option<&Refused> {
    e.downcast_ref::<Refused>()
}

impl Refused {
    /// The approval is over: only its owner can renew it.
    pub fn ended(&self) -> bool {
        matches!(self.code.as_str(), "EXPIRED_SESSION" | "CLOSED_SESSION" | "REVOKED_SESSION" | "SESSION_DOES_NOT_EXIST" | "WRONG_SESSION_STATUS")
    }

    pub fn too_many(&self) -> bool {
        self.code == "ASPSP_RATE_LIMIT_EXCEEDED" || self.status == 429
    }
}

/// How requests travel: the network, or a made-up bank in the tests.
pub trait Transport: Send + Sync {
    /// (HTTP status, JSON body)
    fn send(&self, method: &str, path: &str, body: Option<&Value>, token: &str) -> Result<(u16, Value)>;
}

/// All that is ever sent.
fn allowed(method: &str, path: &str) -> bool {
    let p = path.split('?').next().unwrap_or("");
    match method {
        "GET" => p == "/application" || p == "/aspsps" || p.starts_with("/sessions/") || p.starts_with("/accounts/"),
        "POST" => p == "/auth" || p == "/sessions",
        "DELETE" => p.strip_prefix("/sessions/").is_some_and(|id| !id.is_empty() && !id.contains('/')),
        _ => false,
    }
}

struct Network;

impl Transport for Network {
    fn send(&self, method: &str, path: &str, body: Option<&Value>, token: &str) -> Result<(u16, Value)> {
        http::ensure_online()?;
        let url = format!("{HOST}{path}");
        let auth = format!("Bearer {token}");
        let agent = http::agent(if path.starts_with("/accounts/") { BANK_TIMEOUT } else { TIMEOUT });
        if method == "GET" {
            let r = http::get(&agent, &url, &[("Authorization", &auth)], "Enable Banking")?;
            return Ok((r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null)));
        }
        let sent = match (method, body) {
            ("DELETE", _) => agent.delete(&url).header("Authorization", &auth).call(),
            (_, b) => {
                let bytes = serde_json::to_vec(b.unwrap_or(&Value::Null))?;
                agent.post(&url).header("Authorization", &auth).header("Content-Type", "application/json").send(&bytes[..])
            }
        };
        let mut r = sent.map_err(|e| anyhow!("Enable Banking: {e}"))?;
        let status = r.status().as_u16();
        let bytes = r.body_mut().with_config().limit(16 << 20).read_to_vec().map_err(|e| anyhow!("Enable Banking: {e}"))?;
        Ok((status, serde_json::from_slice(&bytes).unwrap_or(Value::Null)))
    }
}

static TRANSPORT: RwLock<Option<Arc<dyn Transport>>> = RwLock::new(None);

/// Tests: a made-up bank instead of the network (None: the network again).
pub fn set_transport(t: Option<Arc<dyn Transport>>) {
    *TRANSPORT.write().unwrap_or_else(|p| p.into_inner()) = t;
}

fn transport() -> Arc<dyn Transport> {
    TRANSPORT.read().unwrap_or_else(|p| p.into_inner()).clone().unwrap_or_else(|| Arc::new(Network))
}

/// The DER inside a PEM file, and whether it is PKCS#8 (what their page
/// makes) or the older RSA form.
fn der(pem: &str) -> Result<(Vec<u8>, bool)> {
    for (label, pkcs8) in [("PRIVATE KEY", true), ("RSA PRIVATE KEY", false)] {
        let (a, b) = (format!("-----BEGIN {label}-----"), format!("-----END {label}-----"));
        let Some(inner) = pem.split_once(&a).and_then(|(_, r)| r.split_once(&b)).map(|(i, _)| i) else { continue };
        let text: String = inner.chars().filter(|c| !c.is_whitespace()).collect();
        return Ok((STANDARD.decode(text).map_err(|_| anyhow!("The key file is damaged."))?, pkcs8));
    }
    Err(anyhow!("That isn't the key file Enable Banking gave you."))
}

/// A signed token for the application, valid from now for an hour.
fn token(app_id: &str, pem: &str, now_s: i64) -> Result<String> {
    let (der, pkcs8) = der(pem)?;
    let key = if pkcs8 { RsaKeyPair::from_pkcs8(&der) } else { RsaKeyPair::from_der(&der) }
        .map_err(|_| anyhow!("Anser can't use this key: it must be an RSA key of 2048 to 4096 bits."))?;
    let part = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
    let head = part(json!({"typ": "JWT", "alg": "RS256", "kid": app_id}));
    let body = part(json!({"iss": "enablebanking.com", "aud": "api.enablebanking.com", "iat": now_s, "exp": now_s + 3600}));
    let text = format!("{head}.{body}");
    let mut sig = vec![0; key.public().modulus_len()];
    key.sign(&RSA_PKCS1_SHA256, &ring::rand::SystemRandom::new(), text.as_bytes(), &mut sig).map_err(|_| anyhow!("signing failed"))?;
    Ok(format!("{text}.{}", URL_SAFE_NO_PAD.encode(sig)))
}

/// The API, as one application.
pub struct Api {
    token: String,
    via: Arc<dyn Transport>,
}

/// One bank of [`Api::banks`].
#[derive(Debug, Clone, PartialEq)]
pub struct Aspsp {
    pub name: String,
    pub country: String,
    /// how long one approval may last
    pub seconds: i64,
}

fn text(v: &Value, key: &str) -> String {
    v.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

impl Api {
    pub fn new(app_id: &str, pem: &str) -> Result<Api> {
        Ok(Api { token: token(app_id, pem, http::now_ms() / 1000)?, via: transport() })
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        anyhow::ensure!(allowed(method, path), "not a request Anser makes");
        let (status, v) = self.via.send(method, path, body, &self.token)?;
        if (200..300).contains(&status) {
            return Ok(v);
        }
        Err(Refused { status, code: text(&v, "error"), message: text(&v, "message") }.into())
    }

    /// The registered application: {name, active, redirect_urls ...}.
    pub fn application(&self) -> Result<Value> {
        self.call("GET", "/application", None)
    }

    /// The banks of one country that a private person can connect.
    pub fn banks(&self, country: &str) -> Result<Vec<Aspsp>> {
        let v = self.call("GET", &format!("/aspsps?{}", http::urlencode(&[("country", country.into()), ("psu_type", "personal".into()), ("service", "AIS".into())])), None)?;
        let all = v.get("aspsps").and_then(Value::as_array).context("Enable Banking sent no list of banks")?;
        Ok(all.iter().map(|b| Aspsp {
            name: text(b, "name"),
            country: text(b, "country"),
            seconds: b.get("maximum_consent_validity").and_then(Value::as_i64).unwrap_or(90 * 86_400).clamp(3_600, LONGEST),
        }).collect())
    }

    /// The bank's page where its customer approves reading balances and
    /// transactions, and nothing else.
    pub fn authorize(&self, bank: &str, country: &str, until: &str, state: &str, redirect: &str) -> Result<String> {
        let v = self.call("POST", "/auth", Some(&json!({
            "access": {"balances": true, "transactions": true, "valid_until": until},
            "aspsp": {"name": bank, "country": country},
            "state": state,
            "redirect_url": redirect,
            "psu_type": "personal",
        })))?;
        let url = text(&v, "url");
        anyhow::ensure!(url.starts_with("https://"), "Enable Banking sent no page to approve on");
        Ok(url)
    }

    /// Trade the approval's code for a session: {session_id, accounts, aspsp,
    /// access}.
    pub fn session(&self, code: &str) -> Result<Value> {
        self.call("POST", "/sessions", Some(&json!({"code": code})))
    }

    pub fn end(&self, session: &str) -> Result<()> {
        self.call("DELETE", &format!("/sessions/{}", http::escape(session)), None).map(|_| ())
    }

    pub fn balances(&self, account: &str) -> Result<Value> {
        self.call("GET", &format!("/accounts/{}/balances", http::escape(account)), None)
    }

    /// Every page of an account's transactions.
    pub fn transactions(&self, account: &str, query: &[(&str, String)]) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        let mut next: Option<String> = None;
        for _ in 0..PAGES {
            let mut q = query.to_vec();
            if let Some(k) = next.take() {
                q.push(("continuation_key", k));
            }
            let mut v = self.call("GET", &format!("/accounts/{}/transactions?{}", http::escape(account), http::urlencode(&q)), None)?;
            // no list isn't an empty one: rows would look missing
            let Some(Value::Array(rows)) = v.get_mut("transactions").map(Value::take) else {
                return Err(anyhow!("the bank's answer has no list of transactions"));
            };
            let again = overlap(&out, &rows);
            out.extend(rows.into_iter().skip(again));
            next = v.get("continuation_key").and_then(Value::as_str).filter(|k| !k.is_empty()).map(String::from);
            if next.is_none() {
                return Ok(out);
            }
        }
        // half a page range is worse than none: rows would look missing
        Err(anyhow!("the bank's list of transactions doesn't end"))
    }
}

/// How many rows a page begins with that the one before it ended with. Only
/// rows with a reference: two coffees a minute apart look the same.
fn overlap(before: &[Value], page: &[Value]) -> usize {
    let named = |v: &Value| v.get("entry_reference").and_then(Value::as_str).is_some_and(|r| !r.is_empty());
    let most = page.iter().take_while(|v| named(v)).count().min(before.len());
    (1..=most).rev().find(|&n| before[before.len() - n..] == page[..n]).unwrap_or(0)
}

#[cfg(test)]
pub(crate) const TEST_KEY: &str = include_str!("../../tests/fixtures/bank_test_key.pem");

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{KeyPair, UnparsedPublicKey, RSA_PKCS1_2048_8192_SHA256};

    #[test]
    fn a_token_is_signed_with_the_key() {
        let t = token("app-1", TEST_KEY, 1_800_000_000).unwrap();
        let parts: Vec<&str> = t.split('.').collect();
        let json = |p: &str| serde_json::from_slice::<Value>(&URL_SAFE_NO_PAD.decode(p).unwrap()).unwrap();
        assert_eq!(json(parts[0]), json!({"typ": "JWT", "alg": "RS256", "kid": "app-1"}));
        assert_eq!(json(parts[1])["aud"], "api.enablebanking.com");
        assert_eq!(json(parts[1])["exp"], 1_800_003_600);
        let key = RsaKeyPair::from_pkcs8(&der(TEST_KEY).unwrap().0).unwrap();
        UnparsedPublicKey::new(&RSA_PKCS1_2048_8192_SHA256, key.public_key())
            .verify(format!("{}.{}", parts[0], parts[1]).as_bytes(), &URL_SAFE_NO_PAD.decode(parts[2]).unwrap())
            .unwrap();
        assert!(token("app-1", "-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----", 0).is_err());
        assert!(token("app-1", "hello", 0).is_err());
    }

    #[test]
    fn only_reads_and_approvals_are_sent() {
        for (m, p) in [("GET", "/application"), ("GET", "/aspsps?country=DE"), ("GET", "/accounts/a/transactions?x=1"),
                       ("POST", "/auth"), ("POST", "/sessions"), ("DELETE", "/sessions/abc")] {
            assert!(allowed(m, p), "{m} {p}");
        }
        for (m, p) in [("POST", "/payments"), ("GET", "/payments/1"), ("POST", "/accounts/a"), ("DELETE", "/sessions/"),
                       ("DELETE", "/sessions/a/b"), ("DELETE", "/accounts/a"), ("PUT", "/sessions"), ("PATCH", "/application")] {
            assert!(!allowed(m, p), "{m} {p}");
        }
    }

    #[test]
    fn a_page_may_begin_with_the_last_ones_rows() {
        let row = |r: &str| json!({"entry_reference": r, "transaction_amount": {"amount": "3.50"}});
        let first = [row("a"), row("b"), row("c")];
        assert_eq!(overlap(&first, &[row("b"), row("c"), row("d")]), 2);
        assert_eq!(overlap(&first, &[row("d"), row("c")]), 0);
        assert_eq!(overlap(&[], &first), 0);
        assert_eq!(overlap(&[row("")], &[row("")]), 0, "two coffees");
    }

    #[test]
    fn refusals_are_in_plain_words() {
        let r = |status, code: &str| Refused { status, code: code.into(), message: "Internal: token abcdefghijklmnopqrstuvwxyz0123".into() };
        assert!(r(429, "ASPSP_RATE_LIMIT_EXCEEDED").too_many() && !r(400, "ASPSP_ERROR").too_many());
        assert!(r(401, "EXPIRED_SESSION").ended() && r(401, "EXPIRED_SESSION").to_string().contains("Renew it"));
        assert_eq!(r(401, "").to_string(), "Enable Banking doesn't accept this key.");
        assert!(!r(500, "").to_string().contains("abcdefghijkl"));
    }
}
