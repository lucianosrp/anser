//! `POST /api/shared` {ops}: what the person adds, changes or deletes on the
//! Shared page, passed on to their led server with the link kept here (no
//! client ever has it). gate.rs calls it a write.
//!
//! An op is led's own: `{"op": "put_entry", group, entry: {...}}` or
//! `{"op": "del_entry", group, entry: id}`; led works out the rate and each
//! one's part. The answer has what became of each entry, `changed: [{group, id,
//! entry (null: gone)}]`, read back from led, so a page can show it before the
//! next sync; it is empty when it couldn't be read back yet. A refusal is a 400
//! with led's reason.

use std::collections::BTreeMap;

use anser_engine::fetch::{self, led};
use anser_engine::{config, db, shared};
use anyhow::Result;
use serde_json::{json, Value};
use tiny_http::Request;

use crate::log::log;
use crate::server::{read_body, Reply};

/// The route here; None = not it.
pub fn route(req: &mut Request, method: &str, path: &str) -> Option<Result<Reply>> {
    (method == "POST" && path == "/api/shared").then(|| change(req))
}

fn change(req: &mut Request) -> Result<Reply> {
    let body: Value = serde_json::from_slice(&read_body(req, 256 * 1024)?).unwrap_or(Value::Null);
    let ops = body["ops"].as_array().cloned().unwrap_or_default();
    match apply(&ops) {
        Ok(v) => {
            crate::server::warm_views_async();
            Ok(Reply::json(&v))
        }
        Err(why) => {
            log(&format!("[shared] refused: {why:#}"));
            Ok(Reply::json_status(400, &json!({"ok": false, "error": format!("{why:#}")})))
        }
    }
}

/// Send the changes to led and read back what they came to: the route's answer.
pub fn apply(ops: &[Value]) -> Result<Value> {
    let conn = db::open()?;
    send(&conn, ops)?;
    // it is saved there: when it can't be read back now, the next sync does
    let read = fetch::fetch_source(&conn, led::KEY, false, &|l| log(l)).is_ok();
    log(&format!("[shared] {} change(s) sent{}", ops.len(), if read { "" } else { ", not read back yet" }));
    let changed: Vec<Value> = ops
        .iter()
        .filter(|_| read)
        .map(|o| {
            let (group, id) = (o["group"].as_str().unwrap_or(""), o["entry"]["id"].as_str().or(o["entry"].as_str()).unwrap_or(""));
            json!({"group": group, "id": id, "entry": shared::entry(&conn, group, id)})
        })
        .collect();
    Ok(json!({"ok": true, "changed": changed}))
}

fn send(conn: &rusqlite::Connection, ops: &[Value]) -> Result<()> {
    let link = config::env(led::LINK).unwrap_or_default();
    let link = led::Link::parse(&link).map_err(|_| anyhow::anyhow!("There is no led link here. Set yours in Settings, Data sources."))?;
    let held: BTreeMap<String, i64> = shared::held(conn, &link.base).into_iter().map(|(g, h)| (g, h.0)).collect();
    led::change(&link, &held, ops)
}
