//! A change on the Shared page, from the ops to what the page gets back, with
//! a small led in between: it keeps the entry, and the answer is what led made
//! of it. The route around it is in auth_routes.rs and isolation.rs.

use std::sync::{Arc, Mutex};

use serde_json::{json, Value};

const KEY: &str = "AAAAAAAAAAAAAAAAAAAAAA";

/// A led with one group: a POST adds or removes, a GET answers all of it.
fn led(entries: Arc<Mutex<Vec<Value>>>) -> String {
    let srv = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let at = srv.server_addr().to_string();
    std::thread::spawn(move || {
        for mut r in srv.incoming_requests() {
            let mut body = String::new();
            r.as_reader().read_to_string(&mut body).unwrap();
            let mut held = entries.lock().unwrap();
            for op in serde_json::from_str::<Value>(&body).unwrap_or_default()["ops"].as_array().into_iter().flatten() {
                let id = op["entry"]["id"].as_str().or(op["entry"].as_str()).unwrap().to_string();
                held.retain(|e| e["id"] != id.as_str());
                if let Some(mut e) = op["entry"].as_object().cloned() {
                    // led's part: whose it is
                    let half = e["amount"].as_i64().unwrap() / 2;
                    e.extend(json!({"total": half * 2, "owed": {"ann": half, "bo": half}, "added_by": "ann", "added_at": 1}).as_object().cloned().unwrap());
                    held.push(e.into());
                }
            }
            let group = json!({"id": "flat", "name": "Flat", "currency": "GBP", "rev": 9, "me": "ann", "full": true,
                "members": [{"id": "ann", "name": "Ann"}, {"id": "bo", "name": "Bo"}], "entries": *held});
            let v = json!({"name": "Ann", "groups": [group], "gone": [], "digits": {"GBP": 2}, "refused": []});
            let _ = r.respond(tiny_http::Response::from_string(v.to_string()));
        }
    });
    format!("http://{at}/u/{KEY}")
}

#[test]
fn what_is_saved_comes_back_as_led_made_it() {
    let home = std::env::temp_dir().join(format!("anser-shared-change-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("data")).unwrap();
    for (k, v) in [("ANSER_HOME", home.clone()), ("ANSER_DATA_DIR", home.join("data")), ("ANSER_DB", home.join("data/anser.db"))] {
        std::env::set_var(k, v);
    }
    for k in ["ANSER_OFFLINE", "HTTP_PROXY", "http_proxy", "HTTPS_PROXY", "https_proxy", "ALL_PROXY", "all_proxy", "LED_LINK"] {
        std::env::remove_var(k);
    }
    let change = |ops: Value| anser_server::shared::apply(ops.as_array().unwrap());
    let put = json!({"op": "put_entry", "group": "flat", "entry": {"id": "new1", "kind": "expense", "title": "Dinner", "amount": 4000, "currency": "GBP",
        "date": "2026-01-05", "by": "ann", "split": {"mode": "equal", "of": {"ann": 1, "bo": 1}}}});
    assert!(change(json!([put])).unwrap_err().to_string().contains("no led link"));

    std::env::set_var("LED_LINK", led(Arc::default()));
    let conn = anser_engine::db::open().unwrap();
    assert!(change(json!([put])).unwrap_err().to_string().contains("your own groups"), "nothing was read yet: no group is known");
    anser_engine::fetch::fetch_source(&conn, "led", false, &|_| {}).unwrap();

    let v = change(json!([put])).unwrap();
    assert_eq!((v["changed"][0]["id"].as_str(), v["changed"][0]["entry"]["owed"]["bo"].as_i64()), (Some("new1"), Some(2000)));
    // the page's own data has it too
    let groups = |v: Value| anser_core::shared::groups(&anser_core::Bundle(json!({"shared": v})));
    assert_eq!(groups(anser_engine::shared::page(&conn).unwrap())[0].balance(), 2000);

    let v = change(json!([{"op": "del_entry", "group": "flat", "entry": "new1"}])).unwrap();
    assert_eq!(v, json!({"ok": true, "changed": [{"group": "flat", "id": "new1", "entry": null}]}));
    assert_eq!(groups(anser_engine::shared::page(&conn).unwrap())[0].balance(), 0);
    let _ = std::fs::remove_dir_all(&home);
}
