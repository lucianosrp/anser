//! The bank connection's routes (core::banklink lists them and their
//! shapes; engine::bankfeed does the work). All are the caller's own tree's
//! and need a device, like a secret (gate.rs), except one: the page a bank
//! sends the browser back to. That browser may not be signed in here, so
//! the approval's random `state` says whose it is, once.

use anyhow::Result;
use serde_json::{json, Value};
use tiny_http::Request;

use anser_core::banklink::CALLBACK;
use anser_engine::{bankfeed, db, tenant};

use crate::log::log;
use crate::server::{read_body, Reply};

fn bad(e: impl std::fmt::Display) -> Reply {
    Reply::json_status(400, &json!({"ok": false, "error": e.to_string()}))
}

/// Also while the ledger can't be opened (an archive just goes in): then
/// without its rows.
fn status() -> Result<Reply> {
    Ok(Reply::json(&serde_json::to_value(bankfeed::status(db::open().ok().as_ref()))?))
}

/// The status after `done`, or why it wasn't.
fn then_status(what: &str, done: Result<()>) -> Result<Reply> {
    match done {
        Ok(()) => {
            log(&format!("[banks] {what}"));
            status()
        }
        Err(e) => {
            log(&format!("[banks] {what}: refused, {e}"));
            Ok(bad(e))
        }
    }
}

pub fn route(req: &mut Request, method: &str, path: &str) -> Option<Result<Reply>> {
    let rest = path.strip_prefix("/api/bank")?;
    if path == CALLBACK {
        return (method == "GET").then(|| Ok(came_back(req.url())));
    }
    let mut body = Value::Null;
    if matches!(method, "PUT" | "POST") {
        match read_body(req, 64 * 1024).map(|b| serde_json::from_slice(&b)) {
            Ok(Ok(v)) => body = v,
            _ => return Some(Ok(bad("the body is not JSON"))),
        }
    }
    let text = |k: &str| body.get(k).and_then(Value::as_str).unwrap_or("");
    Some(match (method, rest) {
        ("GET", "") => status(),
        ("PUT", "/key") => then_status("key saved", bankfeed::put_key(text("app_id"), text("key"))),
        ("DELETE", "/key") => then_status("key removed", bankfeed::remove_key()),
        ("GET", "/banks") => {
            let country = req.url().split_once('?').and_then(|(_, q)| q.split('&').find_map(|p| p.strip_prefix("country="))).unwrap_or("").to_string();
            Ok(match bankfeed::banks(&country) {
                Ok(b) => Reply::json(&json!({"banks": b})),
                Err(e) => bad(e),
            })
        }
        ("POST", "/connect") => Ok(match bankfeed::connect(text("bank"), text("country"), text("redirect")) {
            Ok(url) => {
                log(&format!("[banks] {}: waiting for approval", text("bank")));
                Reply::json(&json!({"url": url}))
            }
            Err(e) => bad(e),
        }),
        ("POST", "/finish") => then_status("approval taken", finish(text("address"), Some(tenant::uid())).map(|_| ())),
        ("DELETE", p) => match p.strip_prefix("/links/").filter(|id| !id.is_empty()) {
            Some(id) => then_status("access ended", bankfeed::remove_link(id)),
            None => return None,
        },
        _ => return None,
    })
}

/// Take the approval, and read the bank's history at once: it shows all of
/// it only in the first minutes.
fn finish(address: &str, uid: Option<i64>) -> Result<String> {
    let c = bankfeed::finish(address, uid)?;
    let start = || crate::syncer::start_bank(c.link.clone());
    match &c.tenant {
        Some(t) => t.enter(start),
        None => start(),
    }
    Ok(c.bank)
}

/// The page the browser ends on.
fn came_back(url: &str) -> Reply {
    let (status, title, text) = match finish(url, None) {
        Ok(bank) => {
            log(&format!("[banks] {bank}: approved"));
            (200, format!("{bank} is connected"), "Anser is reading your transactions now. You can close this page and go back to Anser.".to_string())
        }
        Err(e) => {
            log(&format!("[banks] an approval came back: refused, {e}"));
            (400, "Not connected".to_string(), e.to_string())
        }
    };
    let mut r = Reply::html(status, &PAGE.replace("{title}", &escape(&title)).replace("{text}", &escape(&text)));
    // the address holds the approval's code: used up, and passed on to nobody
    r.headers.push(("Referrer-Policy", "no-referrer".into()));
    r
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const PAGE: &str = r#"<!doctype html><meta charset=utf-8><meta name=viewport content="width=device-width,initial-scale=1">
<title>Anser: {title}</title>
<style>body{font:16px/1.5 system-ui,sans-serif;max-width:28em;margin:3em auto;padding:0 1em;color:#1f2328;background:#fff}
@media(prefers-color-scheme:dark){body{color:#e6e6e6;background:#16171a}a{color:#8ab4f8}}</style>
<h1>{title}</h1><p>{text}</p><p><a href="/">Open Anser</a></p>
<script>history.replaceState(null,'',location.pathname)</script>"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_says_no_to_a_stranger_and_escapes_what_it_shows() {
        let r = came_back("/api/bank/callback?state=guess&code=abc");
        let page = String::from_utf8(r.body).unwrap();
        assert_eq!(r.status, 400);
        assert!(page.contains("Start again") && !page.contains("abc"), "{page}");
        assert_eq!(escape("<b>\"A&B\"</b>"), "&lt;b&gt;&quot;A&amp;B&quot;&lt;/b&gt;");
    }
}
