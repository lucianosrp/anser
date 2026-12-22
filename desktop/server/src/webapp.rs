//! The web app: the desktop app's wasm build (desktop/nsh-app), served from the
//! data tree so installing it is copying files, no rebuild of the server.
//!
//! * `GET /app/` (and `/` once installed) -> `data/webapp/index.html`;
//!   `GET /app/<file>` -> that file. A `<file>.br` or `<file>.gz` sibling
//!   is sent instead when the client accepts it (the build writes them). A
//!   file named after its content (`nsh.acaa8e0d3b.wasm`) is kept by the
//!   browser for good; the others carry an ETag and `Cache-Control:
//!   no-cache`, so the page itself is checked on every visit and names the
//!   files of the installed version.
//! * `GET /sw.js` retires the legacy shell cache on existing devices.
//! * `GET /api/ledger.json` -> every ledger row (`anser_core::Ledger`,
//!   the same rows the desktop app reads from its SQLite replica), gzipped
//!   when accepted. The browser can't open SQLite.
//! * `POST /api/webapp` installs a bundle: `multipart/form-data` with the
//!   files in the `files` field (the /upload framing), plus the header
//!   `X-Anser-Install: 1`. Like /upload it is reachable from the tailnet
//!   only (tailscale serve); the custom header forces a CORS preflight this
//!   server never grants, so a web page elsewhere can't post a bundle
//!   through the owner's browser. The files land in `data/webapp.new/`,
//!   which then replaces `data/webapp/` in two renames.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{ ensure, Context, Result};
use serde_json::{json, Value};

use anser_engine::config;

/// Upper bound for one install request (the wasm, its .gz, glue, fonts).
pub const MAX_INSTALL_BYTES: usize = 128 * 1024 * 1024;
pub fn dir() -> PathBuf {
    config::root_data_dir().join("webapp")
}

pub fn installed() -> bool {
    dir().join("index.html").is_file()
}

/// A file served from the bundle (or a generated body), with its headers.
#[derive(Clone)]
pub struct Served {
    pub status: u16,
    pub content_type: &'static str,
    pub body: Vec<u8>,
    pub headers: Vec<(&'static str, String)>,
}

fn content_type(name: &str) -> &'static str {
    match name.rsplit('.').next().unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "wasm" => "application/wasm",
        "json" => "application/json; charset=utf-8",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "ttf" => "font/ttf",
        "woff2" => "font/woff2",
        "css" => "text/css; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Bundle file names: one path segment of `[A-Za-z0-9._-]`, no leading dot.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

pub(crate) fn accepts_gzip(accept_encoding: Option<&str>) -> bool {
    accepts(accept_encoding, "gzip")
}

/// Whether an Accept-Encoding header takes `coding` (named, and not `q=0`).
fn accepts(accept_encoding: Option<&str>, coding: &str) -> bool {
    accept_encoding.is_some_and(|v| v.split(',').any(|entry| {
        let mut parts = entry.split(';');
        parts.next().unwrap_or("").trim().eq_ignore_ascii_case(coding) && parts.all(|param| {
            let Some((key, value)) = param.split_once('=') else { return true };
            !key.trim().eq_ignore_ascii_case("q") || value.trim().parse::<f32>().is_ok_and(|q| q > 0. && q <= 1.)
        })
    }))
}

/// `name.<10 hex digits>.ext`: the build puts a file's hash in its name, so
/// a changed file is another file.
fn named_by_content(name: &str) -> bool {
    let mut parts = name.rsplit('.').skip(1);
    parts.next().is_some_and(|h| h.len() == 10 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))) && parts.next().is_some()
}

fn etag(path: &Path) -> Option<String> {
    let m = std::fs::metadata(path).ok()?;
    let mtime = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
    Some(format!("\"{:x}-{:x}\"", m.len(), mtime))
}

/// `name` from the installed bundle ("" = index.html). None = no such file.
pub fn file(name: &str, accept_encoding: Option<&str>, if_none_match: Option<&str>) -> Option<Served> {
    let name = if name.is_empty() { "index.html" } else { name };
    if !valid_name(name) {
        return None;
    }
    let plain = dir().join(name);
    if !plain.is_file() {
        return None;
    }
    let packed = [("br", "br"), ("gzip", "gz")].into_iter().find_map(|(coding, ext)| {
        let p = dir().join(format!("{name}.{ext}"));
        (accepts(accept_encoding, coding) && p.is_file()).then_some((coding, p))
    });
    let (coding, path) = match packed {
        Some((c, p)) => (Some(c), p),
        None => (None, plain),
    };
    let tag = etag(&path);
    let cache = if named_by_content(name) { "public, max-age=31536000, immutable" } else { "no-cache" };
    let mut headers = vec![("Cache-Control", cache.to_string()), ("Vary", "Accept-Encoding".to_string())];
    if let Some(t) = &tag {
        headers.push(("ETag", t.clone()));
    }
    if tag.is_some() && if_none_match.is_some_and(|v| v.split(',').any(|x| x.trim() == tag.as_deref().unwrap_or(""))) {
        return Some(Served { status: 304, content_type: content_type(name), body: vec![], headers });
    }
    let body = std::fs::read(&path).ok()?;
    if let Some(c) = coding {
        headers.push(("Content-Encoding", c.to_string()));
    }
    Some(Served { status: 200, content_type: content_type(name), body, headers })
}

fn gzip(bytes: &[u8]) -> Result<Vec<u8>> {
    let mut enc = flate2::write::GzEncoder::new(Vec::with_capacity(bytes.len() / 6), flate2::Compression::fast());
    enc.write_all(bytes)?;
    Ok(enc.finish()?)
}

/// JSON, gzipped when the client takes it (the ledger is a few MB of
/// repetitive text: ~10x smaller over the phone's link).
pub fn json_bytes(body: Vec<u8>, accept_encoding: Option<&str>) -> Served {
    let ct = "application/json; charset=utf-8";
    if accepts_gzip(accept_encoding) {
        if let Ok(z) = gzip(&body) {
            return Served { status: 200, content_type: ct, body: z, headers: vec![("Content-Encoding", "gzip".into()), ("Vary", "Accept-Encoding".into())] };
        }
    }
    Served { status: 200, content_type: ct, body, headers: vec![("Vary", "Accept-Encoding".into())] }
}

/// Every ledger row of the server's database, as `anser_core::Ledger` JSON.
pub fn ledger_json() -> Result<Vec<u8>> {
    anser_core::Ledger::load(&config::db_path())?.to_json()
}

/// Install a bundle from (file name, bytes) parts. Every name must be
/// valid and the required files present; then the new tree replaces the
/// old one. Returns what was installed.
pub fn install(parts: &[(String, Vec<u8>)]) -> Result<Value> {
    ensure!(!parts.is_empty(), "no files in the request");
    for (name, _) in parts {
        ensure!(valid_name(name), "bad file name {name:?}");
    }
    anser_core::webapp::validate(parts)?;
    let root = config::root_data_dir();
    std::fs::create_dir_all(&root)?;
    let new = root.join("webapp.new");
    let old = root.join("webapp.old");
    let _ = std::fs::remove_dir_all(&new);
    let _ = std::fs::remove_dir_all(&old);
    std::fs::create_dir_all(&new).with_context(|| format!("creating {}", new.display()))?;
    let mut bytes = 0usize;
    for (name, data) in parts {
        std::fs::write(new.join(name), data).with_context(|| format!("writing {name}"))?;
        bytes += data.len();
    }
    let cur = dir();
    if cur.exists() {
        std::fs::rename(&cur, &old).context("moving the old bundle aside")?;
    }
    std::fs::rename(&new, &cur).context("putting the new bundle in place")?;
    let _ = std::fs::remove_dir_all(&old);
    let mut names: Vec<&str> = parts.iter().map(|(n, _)| n.as_str()).collect();
    names.sort();
    Ok(json!({"installed": names, "bytes": bytes, "dir": cur.display().to_string()}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert!(valid_name("anser_web_bg.wasm.gz"));
        assert!(valid_name("index.html"));
        assert!(!valid_name("../x"));
        assert!(!valid_name(".env"));
        assert!(!valid_name("a/b"));
        assert!(!valid_name(""));
    }

    #[test]
    fn only_files_named_by_content_are_kept_for_good() {
        assert!(named_by_content("nsh.acaa8e0d3b.wasm"));
        assert!(named_by_content("nsh-start.c2514b10c2.js"));
        assert!(!named_by_content("index.html"));
        assert!(!named_by_content("sw.js"));
        assert!(!named_by_content("manifest.webmanifest"));
        assert!(!named_by_content("acaa8e0d3b.wasm"));
        assert!(!named_by_content("anser.ACAA8E0D3B.js"));
    }

    #[test]
    fn gzip_negotiation() {
        assert!(accepts_gzip(Some("gzip, deflate, br")));
        assert!(accepts_gzip(Some("br;q=1.0, gzip;q=0.8")));
        assert!(!accepts_gzip(Some("br")));
        assert!(accepts(Some("gzip, deflate, br"), "br"));
        assert!(!accepts(Some("gzip, br;q=0"), "br"));
        assert!(!accepts_gzip(None));
        assert!(!accepts_gzip(Some("br, GZip; q=0.00")));
    }
}
