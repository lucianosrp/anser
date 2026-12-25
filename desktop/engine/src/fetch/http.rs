//! The one HTTP client every fetcher goes through. Centralised so three
//! rules hold everywhere:
//!
//! * ANSER_OFFLINE=1 means no network at all -- checked here, before any
//!   socket is opened, so no fetcher can forget it.
//! * Only GET. Nothing in this app may place trades or move money, and the
//!   exchange keys are read-only anyway; not having a POST helper makes that
//!   structural instead of a convention. The two POSTs there are ask a bank
//!   for read access (bankfeed/api.rs, which can send nothing else), and put
//!   an expense in the person's own shared ledger (led.rs `change`).
//! * URLs carrying secrets (the IBKR Flex token, signed Binance queries) are
//!   never logged; errors name the path only.
//!
//! A request that got no answer because the name didn't resolve or the
//! connection failed is tried again ([`ATTEMPTS`]): every one is a GET, and
//! some hosts (IBKR's statement server) fail one lookup in nine.

use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use crate::config;

/// A finished response: status, the headers fetchers look at, and the body.
pub struct Resp {
    pub status: u16,
    pub retry_after: Option<u64>,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn json(&self) -> Result<serde_json::Value> {
        serde_json::from_slice(&self.body).context("response is not JSON")
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Bail when the process must stay off the network.
pub fn ensure_online() -> Result<()> {
    if config::offline() {
        bail!("offline (ANSER_OFFLINE=1)");
    }
    Ok(())
}

/// An agent with a whole-request deadline. Status codes are returned, not
/// raised: the exchange clients decide themselves what a 429 or a 400 means.
pub fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .user_agent("Mozilla/5.0 (anser)")
        .build()
        .into()
}

/// How often a request is tried when the connection fails.
const ATTEMPTS: u32 = 4;
/// The wait before the second try; it doubles for each one after.
const RETRY_PAUSE: Duration = Duration::from_millis(300);
/// No new try once this much time has gone: the network is down, not flaky.
const RETRY_FOR: Duration = Duration::from_secs(8);

/// The connection failed before an answer came. A timeout isn't: the
/// caller's whole wait is spent by then.
fn no_connection(e: &ureq::Error) -> bool {
    matches!(e, ureq::Error::Io(_) | ureq::Error::HostNotFound | ureq::Error::ConnectionFailed)
}

fn retrying<T, E>(retry: impl Fn(&E) -> bool, pause: Duration, mut call: impl FnMut() -> Result<T, E>) -> Result<T, E> {
    let started = Instant::now();
    let mut n = 1;
    loop {
        match call() {
            Err(e) if n < ATTEMPTS && retry(&e) && started.elapsed() < RETRY_FOR => {
                std::thread::sleep(pause * (1 << (n - 1)));
                n += 1;
            }
            r => return r,
        }
    }
}

/// GET with extra headers. `what` names the request in errors (never the URL:
/// it may carry a token or a signature).
pub fn get(agent: &ureq::Agent, url: &str, headers: &[(&str, &str)], what: &str) -> Result<Resp> {
    ensure_online()?;
    let mut resp = retrying(no_connection, RETRY_PAUSE, || {
        let mut req = agent.get(url);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        req.call()
    })
    .map_err(|e| anyhow::anyhow!("{what}: {e}"))?;
    let status = resp.status().as_u16();
    let retry_after = resp
        .headers()
        .get("Retry-After")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok());
    let body = resp
        .body_mut()
        .with_config()
        .limit(256 << 20)
        .read_to_vec()
        .map_err(|e| anyhow::anyhow!("{what}: reading body: {e}"))?;
    Ok(Resp { status, retry_after, body })
}

/// `application/x-www-form-urlencoded` for query strings (space -> '+',
/// everything non-unreserved escaped).
pub fn urlencode(params: &[(&str, String)]) -> String {
    params
        .iter()
        .map(|(k, v)| format!("{}={}", escape(k), escape(v)))
        .collect::<Vec<_>>()
        .join("&")
}

pub fn escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_connection_is_tried_again_and_a_real_error_is_not() {
        let run = |fail: u32, retry: bool| {
            let mut n = 0;
            let r = retrying(|_: &&str| retry, Duration::ZERO, || {
                n += 1;
                if n <= fail { Err("down") } else { Ok(n) }
            });
            (r, n)
        };
        assert_eq!(run(0, true), (Ok(1), 1));
        assert_eq!(run(2, true), (Ok(3), 3));
        assert_eq!(run(99, true), (Err("down"), ATTEMPTS));
        assert_eq!(run(99, false), (Err("down"), 1));
        // the error a name that doesn't resolve really gives
        let direct: ureq::Agent = ureq::Agent::config_builder().proxy(None).timeout_global(Some(Duration::from_secs(5))).build().into();
        let e = direct.get("http://anser.invalid/").call().unwrap_err();
        assert!(no_connection(&e) || matches!(e, ureq::Error::Timeout(_)), "{e:?}");
        assert!(!no_connection(&ureq::Error::StatusCode(500)));
    }

    #[test]
    fn urlencode_is_form_encoding() {
        let q = urlencode(&[("symbols", r#"["BTCUSDT","ETHUSDT"]"#.into()), ("a b", "c&d".into())]);
        assert_eq!(q, "symbols=%5B%22BTCUSDT%22%2C%22ETHUSDT%22%5D&a+b=c%26d");
    }
}
