//! Web build only: the data the page fetched before the app started.
//!
//! The browser can't open the SQLite replica, so the web entry point fetches
//! `/api/ledger.json` and `/api/export.json` from the server it was served
//! by, hands the bytes over here, and the app's ordinary `Ledger::load` /
//! `Bundle::load` calls read them back, unchanged.

use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Result};

use crate::{Bundle, Ledger};

static LEDGER: Mutex<Option<Arc<Ledger>>> = Mutex::new(None);
static BUNDLE: Mutex<Option<Arc<Bundle>>> = Mutex::new(None);
static AVATAR: Mutex<Option<Vec<u8>>> = Mutex::new(None);

/// The profile picture (`GET /api/profile/avatar`), when there is one.
pub fn set_avatar(png: Option<Vec<u8>>) {
    *AVATAR.lock().unwrap_or_else(|e| e.into_inner()) = png;
}

pub fn avatar() -> Option<Vec<u8>> {
    AVATAR.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Parse and keep the two payloads. Either may fail on its own; the app then
/// shows its "no data" page with the error.
pub fn set(ledger_json: &[u8], bundle_json: &[u8]) -> Result<()> {
    let ledger = Ledger::from_json(ledger_json)?;
    let bundle = Bundle(serde_json::from_slice(bundle_json).map_err(|e| anyhow!("parsing export.json: {e}"))?);
    *LEDGER.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(ledger));
    *BUNDLE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(bundle));
    *ERROR.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

static ERROR: Mutex<Option<String>> = Mutex::new(None);

pub fn failed(message: String) {
    *ERROR.lock().unwrap_or_else(|e| e.into_inner()) = Some(message);
}

fn missing() -> anyhow::Error {
    let error = ERROR.lock().unwrap_or_else(|e| e.into_inner());
    anyhow!("{}", error.as_deref().unwrap_or("No data loaded from the server"))
}

pub fn ledger() -> Result<Arc<Ledger>> {
    LEDGER.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or_else(missing)
}

pub fn bundle() -> Result<Arc<Bundle>> {
    BUNDLE.lock().unwrap_or_else(|e| e.into_inner()).clone().ok_or_else(missing)
}

/// Whether [`set`] succeeded (the age the app shows is the bundle's own).
pub fn loaded() -> bool {
    BUNDLE.lock().map(|b| b.is_some()).unwrap_or(false)
}

/// Both fetches in flight at once (no futures crate needed for two).
pub async fn join<A: std::future::Future, B: std::future::Future>(a: A, b: B) -> (A::Output, B::Output) {
    let a = std::pin::pin!(a);
    let b = std::pin::pin!(b);
    let mut a = Some(a);
    let mut b = Some(b);
    let (mut ra, mut rb) = (None, None);
    std::future::poll_fn(move |cx| {
        use std::task::Poll;
        if ra.is_none() {
            if let Some(f) = a.as_mut() {
                if let Poll::Ready(v) = f.as_mut().poll(cx) {
                    ra = Some(v);
                    a = None;
                }
            }
        }
        if rb.is_none() {
            if let Some(f) = b.as_mut() {
                if let Poll::Ready(v) = f.as_mut().poll(cx) {
                    rb = Some(v);
                    b = None;
                }
            }
        }
        if ra.is_some() && rb.is_some() {
            Poll::Ready((ra.take().unwrap(), rb.take().unwrap()))
        } else {
            Poll::Pending
        }
    })
    .await
}
