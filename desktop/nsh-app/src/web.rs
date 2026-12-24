//! The NSH browser client uses same-origin fetch with
//! the session cookie for every call `anser_core::client` makes, the
//! sign-in's resume key and the look kept in localStorage, and the `?demo=1`
//! switch. The server that served the page is the server: the packaged site
//! is installed under its `/app/` (see the README).
//!
//! No `#[wasm_bindgen]` exports and no start function: NSH starts the app,
//! this only imports what the page offers.

use std::cell::RefCell;

use anser_core::client::{self, BoxFuture, Reply, Request, Response};
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;

thread_local! {
    /// the files the picker last chose
    static PICKED: RefCell<Option<web_sys::FileList>> = const { RefCell::new(None) };
}

/// An exception in words: its message, never its stack.
fn err(e: JsValue) -> String {
    match e.dyn_ref::<js_sys::Error>() {
        Some(x) => String::from(x.message()),
        None => e.as_string().unwrap_or_else(|| format!("{e:?}")),
    }
}

/// Why a data fetch has nothing.
#[derive(Debug)]
pub enum Fetch {
    /// 401: this browser isn't signed in (the sign-in screen, not an error)
    SignIn,
    Failed(String),
}

impl std::fmt::Display for Fetch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fetch::SignIn => f.write_str("this browser isn't signed in"),
            Fetch::Failed(e) => f.write_str(e),
        }
    }
}

async fn send(method: String, path: String, body: Option<JsValue>, content_type: Option<String>) -> Reply {
    let window = web_sys::window().ok_or("no window")?;
    let init = web_sys::RequestInit::new();
    init.set_method(&method);
    init.set_credentials(web_sys::RequestCredentials::SameOrigin);
    let headers = web_sys::Headers::new().map_err(err)?;
    // the server wants this header from a browser on any write
    headers.set("X-Anser-Request", "1").map_err(err)?;
    headers.set("Accept", "application/json").map_err(err)?;
    if let Some(ct) = &content_type {
        headers.set("Content-Type", ct).map_err(err)?;
    }
    init.set_headers(&headers);
    if let Some(b) = &body {
        init.set_body(b);
    }
    let req = web_sys::Request::new_with_str_and_init(&path, &init).map_err(err)?;
    let resp = wasm_bindgen_futures::JsFuture::from(window.fetch_with_request(&req)).await
        .map_err(|e| format!("the server couldn't be reached ({})", err(e)))?;
    let resp: web_sys::Response = resp.dyn_into().map_err(|_| "not a Response".to_string())?;
    let buf = wasm_bindgen_futures::JsFuture::from(resp.array_buffer().map_err(err)?).await.map_err(err)?;
    Ok(Response { status: resp.status(), body: js_sys::Uint8Array::new(&buf).to_vec() })
}

/// A GET of the page's origin, for the data (`/api/ledger.json`...): the
/// guard of `anser_core::signin` hears the status, as on the desktop.
pub async fn fetch_bytes(url: &str) -> Result<Vec<u8>, Fetch> {
    let r = send("GET".into(), url.to_owned(), None, None).await.map_err(|e| Fetch::Failed(format!("{url}: {e}")))?;
    anser_core::signin::note_status(r.status);
    match r.status {
        401 => Err(Fetch::SignIn),
        200..=299 => Ok(r.body),
        s => Err(Fetch::Failed(format!("{url}: HTTP {s}"))),
    }
}

/// Whether the tab is out of sight.
pub fn hidden() -> bool {
    web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.hidden())
}

/// Whether the server has another version of the app than this page runs
/// (its page starts another program). False when that can't be told.
pub async fn outdated() -> bool {
    let running = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("nsh-app")).and_then(|e| e.text_content());
    let Some(running) = running.filter(|t| !t.is_empty()) else { return false };
    match send("GET".into(), "/app/".into(), None, None).await {
        Ok(r) if r.status == 200 => String::from_utf8(r.body).is_ok_and(|page| page.contains("id=\"nsh-app\"") && !page.contains(&running)),
        _ => false,
    }
}

fn fetch(req: Request) -> BoxFuture {
    let body = req.body.as_ref().map(|b| JsValue::from(js_sys::Uint8Array::from(&b[..])));
    Box::pin(send(req.method, req.path, body, req.content_type))
}

fn spawn(fut: BoxFuture) {
    wasm_bindgen_futures::spawn_local(async move {
        let _ = fut.await;
    });
}

fn pick(accept: &'static str) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Vec<String>, String>>>> {
    Box::pin(async move {
        let doc = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
        let input: web_sys::HtmlInputElement = doc.create_element("input").map_err(err)?.dyn_into().map_err(|_| "not an input".to_string())?;
        input.set_type("file");
        input.set_multiple(!accept.starts_with("image/") && accept != ".pem");
        input.set_accept(accept);
        let (tx, rx) = client::oneshot::<()>();
        let tx = RefCell::new(Some(tx));
        let on_change = Closure::<dyn FnMut()>::new(move || {
            if let Some(t) = tx.borrow_mut().take() {
                t.send(());
            }
        });
        input.set_onchange(Some(on_change.as_ref().unchecked_ref()));
        input.click();
        rx.await;
        drop(on_change);
        let files = input.files().ok_or("no files chosen")?;
        let names = (0..files.length()).filter_map(|i| files.get(i)).map(|f| f.name()).collect();
        PICKED.with(|p| *p.borrow_mut() = Some(files));
        Ok(names)
    })
}

/// The first picked file's name and bytes, for a small one the page reads
/// itself (the bank key). The pick is forgotten with it.
pub async fn take_picked() -> Result<(String, Vec<u8>), String> {
    let file = PICKED.with(|p| p.borrow_mut().take()).and_then(|f| f.get(0)).ok_or("choose a file first")?;
    if file.size() > 64. * 1024. {
        return Ok((file.name(), Vec::new()));
    }
    let buf = wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await.map_err(err)?;
    Ok((file.name(), js_sys::Uint8Array::new(&buf).to_vec()))
}

fn send_picked(path: String) -> BoxFuture {
    Box::pin(async move {
        let form = web_sys::FormData::new().map_err(err)?;
        let files = PICKED.with(|p| p.borrow().clone()).ok_or("choose files first")?;
        for i in 0..files.length() {
            if let Some(f) = files.get(i) {
                // the server lowercases nothing: ingest globs lowercase extensions
                let raw = f.name();
                let name = match raw.rfind('.') {
                    Some(i) if i > 0 => format!("{}{}", &raw[..i], raw[i..].to_lowercase()),
                    _ => raw,
                };
                form.append_with_blob_and_filename("files", &f, &name).map_err(err)?;
            }
        }
        // the browser writes the multipart boundary itself: no Content-Type here
        send("POST".into(), path, Some(form.into()), None).await
    })
}

/// A download: the bytes as a Blob behind a temporary object URL, clicked.
fn save(name: &str, bytes: &[u8]) -> Result<(), String> {
    let arr = js_sys::Uint8Array::from(bytes);
    let parts = js_sys::Array::new();
    parts.push(&arr.buffer());
    let blob = web_sys::Blob::new_with_u8_array_sequence(&parts).map_err(err)?;
    let url = web_sys::Url::create_object_url_with_blob(&blob).map_err(err)?;
    let doc = web_sys::window().and_then(|w| w.document()).ok_or("no document")?;
    let a: web_sys::HtmlAnchorElement = doc.create_element("a").map_err(err)?.dyn_into().map_err(|_| "not an anchor".to_string())?;
    a.set_href(&url);
    a.set_download(name);
    a.click();
    let _ = web_sys::Url::revoke_object_url(&url);
    Ok(())
}

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// A localStorage value. An `anser-*` key saved before the rename under
/// `finance-*` is moved to its new name on first read.
pub fn local_get(key: &str) -> Option<String> {
    let s = storage()?;
    if let Some(v) = s.get_item(key).ok().flatten() {
        return Some(v);
    }
    let old = format!("finance-{}", key.strip_prefix("anser-")?);
    let v = s.get_item(&old).ok().flatten()?;
    let _ = s.set_item(key, &v);
    let _ = s.remove_item(&old);
    Some(v)
}

pub fn local_set(key: &str, value: &str) {
    if let Some(s) = storage() {
        let _ = s.set_item(key, value);
    }
}

/// localStorage key: this browser's resume key for the server it was loaded
/// from (`anser_core::signin`; the origin is the server). Never the session
/// cookie, which the server alone sets and ends.
const RESUME_KEY: &str = "anser-resume-key";

fn resume_held() -> Option<String> {
    local_get(RESUME_KEY).filter(|k| !k.is_empty())
}

/// [`resume_held`], or 32 random bytes (hex) kept now.
fn resume_ensure() -> Option<String> {
    if let Some(k) = resume_held() {
        return Some(k);
    }
    let mut b = [0u8; 32];
    web_sys::window()?.crypto().ok()?.get_random_values_with_u8_array(&mut b).ok()?;
    let k: String = b.iter().map(|x| format!("{x:02x}")).collect();
    local_set(RESUME_KEY, &k);
    // storage can be off or full: a key that wasn't kept is no key
    resume_held()
}

/// `?name=value` from the page's URL ("" when absent).
pub fn query_value(name: &str) -> String {
    let search = web_sys::window().and_then(|w| w.location().search().ok()).unwrap_or_default();
    search.trim_start_matches('?').split('&').find_map(|kv| kv.strip_prefix(name)?.strip_prefix('=').map(str::to_string)).unwrap_or_default()
}

/// The pairing code a scanned link carries (`#code=...`), once: it leaves the
/// address bar and the history with this.
pub fn take_link_code() -> Option<String> {
    let w = web_sys::window()?;
    let code = anser_core::signin::code_in_fragment(&w.location().hash().ok()?)?;
    let url = format!("{}{}", w.location().pathname().ok()?, w.location().search().ok()?);
    let h = w.history().ok()?;
    // keeping the entry's place in the history (history.rs)
    let _ = h.replace_state_with_url(&h.state().unwrap_or(JsValue::NULL), "", Some(&url));
    Some(code)
}

/// The demo in (`?demo=1`) or out: the page again, with or without it.
fn navigate(demo: bool) {
    if let Some(w) = web_sys::window() {
        let path = w.location().pathname().unwrap_or_else(|_| "/".into());
        let _ = w.location().set_href(&if demo { format!("{path}?demo=1") } else { path });
    }
}

/// Once, before the first page: the origin is the server, calls go through
/// `fetch`, starting over is a reload, and `?demo=1` is the demo household.
pub fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let origin = web_sys::window().and_then(|w| w.location().origin().ok()).unwrap_or_default();
        anser_core::cache::set_server_url(&origin);
        client::set_save_hook(save);
        client::set_fetch_hook(fetch);
        client::set_spawn_hook(spawn);
        client::set_file_hooks(pick, send_picked);
        anser_core::signin::set_resume_hooks(resume_held, resume_ensure);
        anser_core::sync::set_reload_hook(|| {
            if let Some(w) = web_sys::window() {
                let _ = w.location().reload();
            }
        });
        anser_core::demo::set_web_hooks(|| navigate(true), || navigate(false));
        if let Some(l) = web_sys::window().and_then(|w| w.navigator().language()) {
            anser_core::locale::set_browser_tag(l);
        }
        crate::store::set_demo(query_value("demo") == "1");
    });
}
