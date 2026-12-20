//! Pull the replica from the server. Blocking: call it off the UI thread.

use std::io::Read;
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};

use crate::cache;

#[derive(Debug, Clone)]
pub struct SyncReport {
    pub server: String,
    pub bundle_bytes: usize,
    pub db_bytes: usize,
    pub elapsed: Duration,
}

pub fn snapshot_tag(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("\"{}\"", crate::replica::hex_encode(&Sha256::digest(bytes)))
}

fn conditional_get(agent: &ureq::Agent, url: &str, limit: u64, bearer: Option<&str>, tag: Option<&str>) -> Result<Option<Vec<u8>>> {
    let mut req = agent.get(url);
    if let Some(tag) = tag { req = req.header("If-None-Match", tag); }
    if let Some(b) = bearer {
        req = req.header("Authorization", b);
    }
    let resp = req.call().with_context(|| format!("GET {url}"))?;
    if resp.status() == 401 {
        crate::signin::note_status(401);
        bail!("{}", crate::signin::NOT_SIGNED_IN);
    }
    if resp.status() == 304 && tag.is_some() { return Ok(None); }
    if resp.status() != 200 {
        bail!("GET {url}: HTTP {}", resp.status());
    }
    bounded(resp.into_body().into_reader(), limit).map(Some).with_context(|| format!("reading {url}"))
}

fn bounded(reader: impl Read, limit: u64) -> Result<Vec<u8>> {
    let mut body = Vec::new();
    reader.take(limit + 1).read_to_end(&mut body)?;
    anyhow::ensure!(body.len() as u64 <= limit, "download exceeds {limit} bytes");
    Ok(body)
}

fn validate_db(bytes: &[u8]) -> Result<()> {
    anyhow::ensure!(bytes.len() >= 100 && bytes.starts_with(b"SQLite format 3\0"), "invalid SQLite header");
    let mut conn = rusqlite::Connection::open_in_memory()?;
    conn.deserialize_read_exact("main", bytes, bytes.len(), true)?;
    let status: String = conn.query_row("PRAGMA quick_check(1)", [], |r| r.get(0))?;
    anyhow::ensure!(status == "ok", "invalid SQLite snapshot: {status}");
    conn.prepare("SELECT source, txn_date FROM bank_transactions LIMIT 0")?;
    Ok(())
}

#[test]
fn rejects_partial_downloads() {
    assert_eq!(bounded(&b"abc"[..], 3).unwrap(), b"abc");
    assert!(bounded(&b"abcd"[..], 3).is_err());
    let mut c = rusqlite::Connection::open_in_memory().unwrap();
    c.execute_batch("CREATE TABLE bank_transactions(source, txn_date)").unwrap();
    let data = c.serialize("main").unwrap();
    validate_db(&data).unwrap();
    assert!(validate_db(&data[..data.len()/2]).is_err());
}

/// Fetch both files, validate, then replace the cache. The database is only
/// swapped in when the bundle parsed, so a half-broken server never leaves
/// the two out of step. After a 401, asks again only once per user action
/// (`crate::signin`). The profile picture comes along (best effort).
pub fn pull() -> Result<SyncReport> {
    // the demo account has nothing to pull
    crate::demo::refuse(&cache::server_url())?;
    if !crate::signin::may_request() {
        bail!("{}", crate::signin::NOT_SIGNED_IN);
    }
    let server = cache::server_url();
    let dir = cache::dir();
    // another account on this machine, not signed in yet: never pull as
    // nobody (that would be whatever the server shows anonymous readers)
    let bearer = crate::auth::bearer(&server);
    if bearer.is_none() && crate::profiles::needs_token() {
        crate::signin::note_status(401);
        bail!("{}", crate::signin::NOT_SIGNED_IN);
    }
    let started = Instant::now();
    // tailnet-aware: a VPN owning the system DNS can't misroute the server's name
    let agent = crate::tailnet::agent(Duration::from_secs(120));

    let bundle = conditional_get(&agent, &format!("{server}/api/export.json"), 64 << 20, bearer.as_deref(), None)?
        .context("missing export")?;
    #[derive(serde::Deserialize)]
    struct Header { version: u64 }
    let parsed: Header = serde_json::from_slice(&bundle).context("invalid export.json")?;
    if parsed.version != crate::bundle::SUPPORTED_VERSION {
        bail!("server speaks bundle version {}, this app expects {}", parsed.version, crate::bundle::SUPPORTED_VERSION);
    }
    // Hash the actual local image, so deleting or damaging it forces a full pull.
    let path = dir.join(cache::DB_FILE);
    let tag = crate::replica::read(&path).ok().map(|bytes| snapshot_tag(&bytes));
    let db = conditional_get(&agent, &format!("{server}/api/db.sqlite"), 512 << 20, bearer.as_deref(), tag.as_deref())?;
    if let Some(bytes) = &db { validate_db(bytes)?; }
    anyhow::ensure!(cache::dir() == dir && cache::server_url() == server, "account changed during sync");
    crate::replica::publish(&dir, db.as_deref(), &bundle)?;
    crate::signin::note_status(200);
    pull_avatar(&agent, &server, &dir, bearer.as_deref());
    Ok(SyncReport { server, bundle_bytes: bundle.len(), db_bytes: db.as_ref().map_or(0, Vec::len), elapsed: started.elapsed() })
}

/// The profile picture next to the replica, so the app shows it offline:
/// 200 keeps it, 404 (initials) drops the old one, anything else leaves it.
fn pull_avatar(agent: &ureq::Agent, server: &str, dir: &std::path::Path, bearer: Option<&str>) {
    let mut req = agent.get(&format!("{server}/api/profile/avatar"));
    if let Some(b) = bearer {
        req = req.header("Authorization", b);
    }
    let Ok(resp) = req.call() else { return };
    if cache::dir() != dir { return; }
    match resp.status().as_u16() {
        200 => {
            let Ok(png) = bounded(resp.into_body().into_reader(), 4 << 20) else { return };
            if png.starts_with(b"\x89PNG") && cache::dir() == dir {
                let _ = cache::set_avatar(Some(&png));
            }
        }
        404 => {
            let _ = cache::set_avatar(None);
        }
        _ => {}
    }
}

/// The port `anser server serve` listens on unless told otherwise.
pub const DEFAULT_PORT: u16 = 8787;

/// The addresses to try for what someone typed as their server, most
/// likely first, so that any way of writing it works: with or without
/// `http://` / `https://`, with or without a port, with a trailing slash.
///
/// * the scheme typed first, then the other one; none typed: https first
///   (a server behind TLS answers plain http with a bare 400 that a client
///   can wait on until it times out), except on this computer, whose own
///   server is plain http
/// * the port typed; none: the scheme's default (a reverse proxy) and then
///   [`DEFAULT_PORT`] (the app's server as it starts); on this computer
///   [`DEFAULT_PORT`] first
/// * a path after the host (a server behind a proxy's sub-path) is kept
pub fn server_candidates(typed: &str) -> Vec<String> {
    let t = typed.trim();
    let lower = t.to_ascii_lowercase();
    let (scheme, rest) = if lower.starts_with("https://") {
        (Some("https"), &t[8..])
    } else if lower.starts_with("http://") {
        (Some("http"), &t[7..])
    } else {
        (None, t)
    };
    let rest = rest.trim_end_matches('/');
    let (auth, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    if auth.is_empty() || auth.contains(char::is_whitespace) {
        return vec![];
    }
    // host and port: "[::1]:8787", "host:8787", "host"
    let close = auth.rfind(']').map_or(0, |i| i + 1);
    let (host, port) = match auth[close..].rsplit_once(':') {
        Some((h, p)) if p.parse::<u16>().is_ok() => (format!("{}{h}", &auth[..close]), Some(p.to_string())),
        Some((h, "")) => (format!("{}{h}", &auth[..close]), None),
        _ => (auth.to_string(), None),
    };
    let local = crate::local_server::is_loopback(&format!("http://{host}"));
    let schemes = match scheme {
        Some("https") => ["https", "http"],
        Some(_) => ["http", "https"],
        None if local => ["http", "https"],
        None => ["https", "http"],
    };
    let default = Some(DEFAULT_PORT.to_string());
    let ports = match port {
        Some(p) => vec![Some(p)],
        None if local => vec![default, None],
        None => vec![None, default],
    };
    let mut out: Vec<String> = Vec::new();
    for port in &ports {
        for s in schemes {
            let url = match port {
                Some(p) => format!("{s}://{host}:{p}{path}"),
                None => format!("{s}://{host}{path}"),
            };
            if !out.contains(&url) {
                out.push(url);
            }
        }
    }
    out
}

/// `typed` with its host made `host.suffix` when the host is one short name
/// (no dot, not this computer, not an IP): "pi:8787" -> "pi.tail1.ts.net:8787".
fn with_suffix(typed: &str, suffix: &str) -> Option<String> {
    let t = typed.trim();
    let lower = t.to_ascii_lowercase();
    let start = if lower.starts_with("https://") { 8 } else if lower.starts_with("http://") { 7 } else { 0 };
    let rest = &t[start..];
    let end = rest.find([':', '/']).unwrap_or(rest.len());
    let host = &rest[..end];
    if host.is_empty() || host.contains('.') || host.starts_with('[') || host.eq_ignore_ascii_case("localhost") {
        return None;
    }
    Some(format!("{}{host}.{suffix}{}", &t[..start], &rest[end..]))
}

/// The most likely of [`server_candidates`] that answers `/healthz`. They
/// are all asked at once, so a wrong guess costs no extra wait; the answer
/// comes as soon as every likelier one has failed. None answers: the
/// first candidate's error (what was typed is what the person expects to
/// hear about). Blocking: call it off the UI thread.
pub fn find_server(typed: &str) -> Result<String> {
    let mut urls = server_candidates(typed);
    // a short tailnet name ("raspberrypi"): its full name first, the one
    // its https certificate is for
    if let Some(full) = crate::tailnet::dns_suffix().and_then(|s| with_suffix(typed, &s)) {
        let mut first = server_candidates(&full);
        first.retain(|u| !urls.contains(u));
        first.extend(urls);
        urls = first;
    }
    if urls.is_empty() {
        bail!("type the server's address, like myserver.example.ts.net");
    }
    let (tx, rx) = std::sync::mpsc::channel();
    for (i, url) in urls.iter().enumerate() {
        let (tx, url) = (tx.clone(), url.clone());
        std::thread::spawn(move || {
            let _ = tx.send((i, healthz(&url)));
        });
    }
    drop(tx);
    let mut got: Vec<Option<Result<Duration>>> = urls.iter().map(|_| None).collect();
    while let Ok((i, r)) = rx.recv() {
        got[i] = Some(r);
        for (j, g) in got.iter().enumerate() {
            match g {
                Some(Ok(_)) => return Ok(urls[j].clone()),
                Some(Err(_)) => continue,
                None => break,
            }
        }
    }
    match got.into_iter().next().flatten() {
        Some(Err(e)) => Err(e.context(format!("{typed} doesn't answer over https or http, on its own port or {DEFAULT_PORT}"))),
        _ => bail!("{typed} doesn't answer"),
    }
}

/// `GET {server}/healthz` with a short timeout; the round trip on "ok".
/// Blocking: call it off the UI thread.
pub fn healthz(server: &str) -> Result<Duration> {
    if crate::demo::is_url(server) {
        bail!("{}", crate::demo::NOTE);
    }
    let started = Instant::now();
    let agent = crate::tailnet::agent(Duration::from_secs(6));
    let url = format!("{}/healthz", server.trim().trim_end_matches('/'));
    // Discovery probes candidate addresses before the user selects a server.
    let response = agent.get(&url).call()?;
    anyhow::ensure!(response.status() == 200, "GET {url}: HTTP {}", response.status());
    let body = bounded(response.into_body().into_reader(), 1024)?;
    if !body.starts_with(b"ok") {
        bail!("unexpected reply from {url}");
    }
    Ok(started.elapsed())
}

#[cfg(test)]
mod server_address_tests {
    use super::server_candidates as c;

    #[test]
    fn any_way_of_typing_a_server_is_tried() {
        let h = "pi.tail.ts.net";
        assert_eq!(c(h), [format!("https://{h}"), format!("http://{h}"), format!("https://{h}:8787"), format!("http://{h}:8787")]);
        assert_eq!(c(&format!("  HTTP://{h}:8787/ ")), [format!("http://{h}:8787"), format!("https://{h}:8787")]);
        assert_eq!(c(&format!("https://{h}:9000")), [format!("https://{h}:9000"), format!("http://{h}:9000")]);
        assert_eq!(c(&format!("{h}:")), c(h), "a dangling colon is no port");
        assert_eq!(c(&format!("{h}/anser/"))[0], format!("https://{h}/anser"));
        assert!(c("").is_empty() && c("https://").is_empty() && c("a b").is_empty());
    }

    #[test]
    fn a_short_tailnet_name_gets_the_suffix() {
        let w = |t: &str| super::with_suffix(t, "tail1.ts.net");
        assert_eq!(w("pi").as_deref(), Some("pi.tail1.ts.net"));
        assert_eq!(w("https://pi:8787/x").as_deref(), Some("https://pi.tail1.ts.net:8787/x"));
        assert_eq!((w("pi.tail1.ts.net"), w("localhost"), w("[::1]"), w("")), (None, None, None, None));
    }

    /// A real server, by hand: `ANSER_FIND_SERVER=myhost cargo test -p
    /// anser-core finds_a_real_server -- --ignored --nocapture` (only
    /// `/healthz` is read).
    #[test]
    #[ignore = "needs a server: ANSER_FIND_SERVER"]
    fn finds_a_real_server() {
        let typed = std::env::var("ANSER_FIND_SERVER").expect("ANSER_FIND_SERVER");
        let t = std::time::Instant::now();
        let r = super::find_server(&typed);
        println!("{typed} -> {r:?} in {:?}", t.elapsed());
        assert!(r.is_ok());
    }

    #[test]
    fn this_computer_is_plain_http_on_the_app_port_first() {
        assert_eq!(c("localhost"), ["http://localhost:8787", "https://localhost:8787", "http://localhost", "https://localhost"]);
        assert_eq!(c("127.0.0.1:9000")[0], "http://127.0.0.1:9000");
        assert_eq!(c("[::1]:8787"), ["http://[::1]:8787", "https://[::1]:8787"]);
        assert_eq!(c("[::1]")[0], "http://[::1]:8787");
    }
}
