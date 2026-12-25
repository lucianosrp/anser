//! led, shared expenses (github.com/lucianosrp/led): the groups the owner is
//! in, read with their personal link (`LED_LINK`, https://host/u/KEY).
//!
//! One GET, `/api/groups`, which changes nothing there and answers with what
//! changed since the revisions held ([`crate::shared`] keeps them), so asking
//! often costs next to nothing.
//!
//! What the person adds, changes or deletes on the Shared page goes there
//! with [`change`], and only then: an expense in a ledger the group keeps, no
//! money moves. Everything else led can do (groups, people, links) is refused
//! here.

use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::time::Duration;

use anyhow::{bail, Result};
use rusqlite::Connection;
use serde_json::{json, Value};

use super::{http, Log};
use crate::{config, shared};

pub const KEY: &str = "led";
pub const LINK: &str = "LED_LINK";
/// People add expenses all day: asked more often than a bank or a broker.
pub const EVERY_MS: i64 = 30 * 60_000;

const NOT_A_LINK: &str = "That isn't a personal led link. It looks like https://led.example/u/ and a long key.";

/// A personal link, taken apart: the server, and the key that is the person.
pub struct Link {
    pub base: String,
    pub key: String,
}

/// At home or on the tailnet, where plain HTTP is all right.
fn is_private(host: &str) -> bool {
    let name = host.rsplit_once(':').filter(|(_, p)| p.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(h, _)| h);
    match name.parse::<Ipv4Addr>() {
        Ok(ip) => ip.is_loopback() || ip.is_private() || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1])),
        Err(_) => name == "localhost" || name.ends_with(".local") || name.ends_with(".ts.net"),
    }
}

impl Link {
    pub fn parse(text: &str) -> Result<Link, &'static str> {
        let text = text.trim().split(['?', '#']).next().unwrap_or("");
        let (scheme, rest) = text.split_once("://").ok_or(NOT_A_LINK)?;
        let (host, path) = rest.split_once('/').ok_or(NOT_A_LINK)?;
        let key = path.trim_end_matches('/').strip_prefix("u/").ok_or(NOT_A_LINK)?;
        let word = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        if !(16..=64).contains(&key.len()) || !key.bytes().all(word) {
            return Err(NOT_A_LINK);
        }
        if host.is_empty() || !host.bytes().all(|b| word(b) || b == b'.' || b == b':') {
            return Err(NOT_A_LINK);
        }
        match scheme.to_ascii_lowercase().as_str() {
            "https" => {}
            "http" if is_private(host) => {}
            "http" => return Err("This link isn't encrypted (http). Use the https one."),
            _ => return Err(NOT_A_LINK),
        }
        Ok(Link { base: format!("{}://{}", scheme.to_ascii_lowercase(), host.to_ascii_lowercase()), key: key.into() })
    }
}

/// What changed since the revisions in `held` ({group: revision}).
pub fn read(link: &Link, held: &BTreeMap<String, i64>) -> Result<Value> {
    let since: Vec<(&str, String)> = held.iter().map(|(g, r)| (g.as_str(), r.to_string())).collect();
    let url = format!("{}/api/groups?{}", link.base, http::urlencode(&since));
    let auth = format!("Bearer {}", link.key);
    let r = http::get(&http::agent(Duration::from_secs(30)), &url, &[("Authorization", &auth), ("Accept", "application/json")], KEY)?;
    match r.status {
        200 => {}
        401 => bail!("led: the personal link doesn't work any more"),
        404 => bail!("led: this server can't be read by another program yet: update it"),
        s => bail!("led: HTTP {s}"),
    }
    let v = r.json().map_err(|_| anyhow::anyhow!("led: an answer that isn't understood"))?;
    anyhow::ensure!(v["groups"].is_array(), "led: an answer that isn't understood");
    Ok(v)
}

/// Ask led for `ops`, in order: `put_entry` {group, entry} adds or changes
/// one, `del_entry` {group, entry: id} takes one away, in the groups `held`.
/// Err: why it wasn't done, in words for the person who asked. One sent again
/// after no answer isn't added twice, since its id is the same.
pub fn change(link: &Link, held: &BTreeMap<String, i64>, ops: &[Value]) -> Result<()> {
    let known = |o: &Value| matches!(o["op"].as_str(), Some("put_entry" | "del_entry")) && o["group"].as_str().is_some_and(|g| held.contains_key(g));
    if ops.is_empty() || ops.len() > MAX_OPS || !ops.iter().all(known) {
        bail!("Only expenses of your own groups can be changed from here.");
    }
    http::ensure_online()?;
    let body = serde_json::to_vec(&json!({"since": held, "ops": ops}))?;
    let mut r = http::agent(Duration::from_secs(20))
        .post(format!("{}/api/sync", link.base))
        .header("Authorization", format!("Bearer {}", link.key))
        .content_type("application/json")
        .send(&body[..])
        .map_err(|_| anyhow::anyhow!("led didn't answer, so this may not be saved. Try again: it won't be added twice."))?;
    let body = r.body_mut().with_config().limit(64 << 20).read_to_vec().unwrap_or_default();
    let answer: Value = serde_json::from_slice(&body).unwrap_or_default();
    match r.status().as_u16() {
        200 if answer["refused"].is_array() => {}
        401 => bail!("Your personal led link doesn't work any more. Set the new one in Settings."),
        s => bail!("led couldn't save this (HTTP {s})."),
    }
    match answer["refused"][0]["why"].as_str() {
        Some(why) => bail!("{why}"),
        None => Ok(()),
    }
}

/// More than one form can ask for.
const MAX_OPS: usize = 20;

pub fn connected() -> bool {
    config::env(LINK).is_some_and(|v| !v.trim().is_empty())
}

pub fn fetch(conn: &Connection, log: Log) -> Result<()> {
    let link = Link::parse(&config::env(LINK).unwrap_or_default()).map_err(|e| anyhow::anyhow!("led: {e}"))?;
    let held = shared::held(conn, &link.base);
    let mut answer = read(&link, &held.iter().map(|(g, h)| (g.clone(), h.0)).collect())?;
    // someone else in a group than before: every entry does something else to them
    let moved = |g: &Value| held.get(g["id"].as_str().unwrap_or("")).is_some_and(|h| g["me"] != h.1.as_str());
    if answer["groups"].as_array().into_iter().flatten().any(|g| g["full"] != true && moved(g)) {
        let gone = answer["gone"].take();
        answer = read(&link, &BTreeMap::new())?;
        answer["gone"] = gone;
    }
    // removed while the answer was on its way: it isn't wanted any more
    if !connected() {
        return Ok(());
    }
    let done = shared::take(conn, &link.base, &answer)?;
    if done != shared::Taken::default() {
        log(&format!("[led] {} group(s) changed, {} entries", done.groups, done.entries));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_personal_link_and_nothing_else() {
        let key = "AAAAAAAAAAAAAAAAAAAAAA";
        let base = |l: &str| Link::parse(l).map(|l| (l.base, l.key));
        let ok = |b: &str| Ok((b.to_string(), key.to_string()));
        assert_eq!(base(&format!(" https://led.example/u/{key}\n")), ok("https://led.example"));
        assert_eq!(base(&format!("HTTPS://Led.Example:8443/u/{key}/?x=1#a")), ok("https://led.example:8443"));
        for home in ["192.168.1.9:8790", "100.100.1.2:8790", "10.0.0.2", "localhost:8790", "nas.local", "nas.tail1234.ts.net"] {
            assert_eq!(base(&format!("http://{home}/u/{key}")), ok(&format!("http://{home}")));
        }
        for bad in ["", "led.example", "https://led.example", "https://led.example/g/AAAAAAAAAAAAAAAAAAAAAA", "https://led.example/u/short",
                    "https://me:pw@led.example/u/AAAAAAAAAAAAAAAAAAAAAA", "ftp://led.example/u/AAAAAAAAAAAAAAAAAAAAAA", "https:///u/AAAAAAAAAAAAAAAAAAAAAA"] {
            assert!(base(bad).is_err(), "{bad}");
        }
        for open in ["led.example", "100.200.1.2", "8.8.8.8", "192.168.1.9.example.com"] {
            assert!(base(&format!("http://{open}/u/{key}")).unwrap_err().contains("https"), "{open}");
        }
    }
}
