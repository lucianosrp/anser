//! The bank connection over HTTP, with a made-up bank behind it: who may
//! ask, the page a browser comes back to, and the first read.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anser_engine::bankfeed::api::{set_transport, Transport};
use anser_server::{auth, server};
use serde_json::{json, Value};

const KEY: &str = include_str!("../../engine/tests/fixtures/bank_test_key.pem");
const APP: &str = "0a1b2c3d-1111-2222-3333-444455556666";

#[derive(Default)]
struct Bank {
    state: Mutex<String>,
    ended: AtomicUsize,
}

impl Transport for Bank {
    fn send(&self, method: &str, path: &str, body: Option<&Value>, _: &str) -> anyhow::Result<(u16, Value)> {
        Ok((200, match (method, path.split('?').next().unwrap()) {
            ("GET", "/application") => json!({"name": "Anser", "active": true, "redirect_urls": ["https://pi.example.ts.net/api/bank/callback"]}),
            ("GET", "/aspsps") => json!({"aspsps": [{"name": "Example Bank", "country": "DE", "maximum_consent_validity": 15552000}]}),
            ("POST", "/auth") => {
                *self.state.lock().unwrap() = body.unwrap()["state"].as_str().unwrap().into();
                json!({"url": "https://bank.example/approve"})
            }
            ("POST", "/sessions") if body.unwrap()["code"] == "good" => json!({"session_id": "s", "aspsp": {"name": "Example Bank", "country": "DE"},
                "access": {"valid_until": "2099-01-01T00:00:00+00:00"},
                "accounts": [{"uid": "u", "identification_hash": "h", "details": "Girokonto", "currency": "EUR"}]}),
            ("GET", "/accounts/u/transactions") if path.contains("longest") => json!({"transactions": [
                {"status": "BOOK", "booking_date": "2026-05-04", "credit_debit_indicator": "DBIT", "creditor": {"name": "Shop"},
                 "transaction_amount": {"amount": "12.00", "currency": "EUR"}}]}),
            ("GET", "/accounts/u/balances") => json!({"balances": [{"balance_type": "CLBD", "balance_amount": {"amount": "88.00", "currency": "EUR"}}]}),
            ("DELETE", "/sessions/s") => {
                self.ended.fetch_add(1, Ordering::SeqCst);
                json!({})
            }
            _ => return Ok((400, json!({"error": "WRONG_AUTHORIZATION_CODE"}))),
        }))
    }
}

#[test]
fn a_bank_is_connected_from_a_browser_that_is_not_signed_in() {
    let home = std::env::temp_dir().join(format!("anser-bank-routes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("transactions")).unwrap();
    for (k, v) in [("ANSER_HOME", home.clone()), ("ANSER_DATA_DIR", home.join("data")), ("ANSER_DB", home.join("data/anser.db")),
                   ("ANSER_TRANSACTIONS_DIR", home.join("transactions")), ("ANSER_OFFLINE", "1".into())] {
        std::env::set_var(k, v);
    }
    for k in anser_engine::secrets::SECRET_KEYS {
        std::env::remove_var(k);
    }
    let bank = Arc::new(Bank::default());
    set_transport(Some(bank.clone()));
    auth::bootstrap().unwrap();
    auth::ensure_owner().unwrap();
    let srv = server::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", srv.server_addr().to_ip().unwrap());
    std::thread::spawn(move || server::run(srv));
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(10))).http_status_as_error(false).build().into();
    let pair = |uid: i64| -> String {
        let (code, _) = auth::new_pair_code(uid).unwrap();
        let mut r = agent.post(&format!("{base}/api/pair")).send(json!({"code": code, "device_name": "laptop"}).to_string().as_bytes()).unwrap();
        format!("Bearer {}", serde_json::from_slice::<Value>(&r.body_mut().read_to_vec().unwrap()).unwrap()["token"].as_str().unwrap())
    };
    let token = pair(1);

    let call = |method: &str, path: &str, token: Option<&str>, body: Value| -> (u16, String) {
        let url = format!("{base}{path}");
        let t = token.unwrap_or("");
        let mut r = match method {
            "GET" => agent.get(&url).header("Authorization", t).call(),
            "DELETE" => agent.delete(&url).header("Authorization", t).call(),
            "PUT" => agent.put(&url).header("Authorization", t).send(body.to_string().as_bytes()),
            _ => agent.post(&url).header("Authorization", t).send(body.to_string().as_bytes()),
        }.unwrap();
        (r.status().as_u16(), String::from_utf8(r.body_mut().read_to_vec().unwrap()).unwrap())
    };
    let me = Some(token.as_str());
    let get = |path: &str| -> Value { serde_json::from_str(&call("GET", path, me, Value::Null).1).unwrap() };

    for (m, p) in [("GET", "/api/bank"), ("PUT", "/api/bank/key"), ("GET", "/api/bank/banks?country=DE"), ("POST", "/api/bank/connect"),
                   ("POST", "/api/bank/finish"), ("DELETE", "/api/bank/links/x")] {
        assert_eq!(call(m, p, None, json!({})).0, 401, "{m} {p} needs a device");
    }
    assert_eq!(get("/api/bank"), json!({"key": null, "links": [], "waiting": null}));
    assert_eq!(call("PUT", "/api/bank/key", me, json!({"app_id": "x", "key": KEY})).0, 400);
    let (s, b) = call("PUT", "/api/bank/key", me, json!({"app_id": APP, "key": KEY}));
    assert_eq!(s, 200, "{b}");
    assert!(b.contains("…6666") && !b.contains("PRIVATE") && !b.contains(APP), "{b}");
    assert_eq!(get("/api/bank/banks?country=DE")["banks"][0]["days"], 180);

    let connect = || {
        let (s, b) = call("POST", "/api/bank/connect", me, json!({"bank": "Example Bank", "country": "DE", "redirect": "https://pi.example.ts.net/api/bank/callback"}));
        assert_eq!((s, b.contains("https://bank.example/approve")), (200, true), "{b}");
        bank.state.lock().unwrap().clone()
    };
    // a code the bank doesn't take: said on the page and to the waiting app
    let state = connect();
    let (s, page) = call("GET", &format!("/api/bank/callback?code=bad&state={state}"), None, Value::Null);
    assert!(s == 400 && page.contains("Not connected") && !page.contains(&state), "{page}");
    assert!(get("/api/bank")["waiting"]["error"].as_str().unwrap().contains("Start again"));

    let state = connect();
    let (s, page) = call("GET", &format!("/api/bank/callback?code=good&state={state}"), None, Value::Null);
    assert!(s == 200 && page.contains("Example Bank is connected"), "{page}");
    assert_eq!(call("GET", &format!("/api/bank/callback?code=good&state={state}"), None, Value::Null).0, 400, "once only");
    let link = (0..100).map(|_| {
        std::thread::sleep(Duration::from_millis(50));
        get("/api/bank")["links"][0].clone()
    }).find(|l| l["importing"] == false).expect("the history is read at once");
    assert_eq!((&link["accounts"][0]["rows"], &link["accounts"][0]["balance"], &link["error"]), (&json!(1), &json!(88.0), &Value::Null));

    // the ledger has it, under the bank's own name, with the bank's balance
    let caps = get("/api/capabilities");
    let src = caps["sources"].as_array().unwrap().iter().find(|s| s["key"] == "bank_example_bank").unwrap();
    assert_eq!((&src["label"], &src["kind"], &src["linked"]), (&json!("Example Bank"), &json!("bank"), &json!(true)));
    let export = get("/api/export.json");
    let net = export["net_worth"]["by_source"].as_array().unwrap().iter().find(|s| s["key"] == "bank_example_bank_Girokonto").unwrap();
    assert_eq!(net["native_amount"], 88.0);

    // by hand, for a server the browser can't come back to
    let state = connect();
    let (s, b) = call("POST", "/api/bank/finish", me, json!({"address": format!("https://localhost/api/bank/callback?state={state}&code=good")}));
    assert_eq!((s, serde_json::from_str::<Value>(&b).unwrap()["links"].as_array().unwrap().len()), (200, 1), "the same accounts again: one connection");
    let id = get("/api/bank")["links"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(call("DELETE", &format!("/api/bank/links/{id}"), me, Value::Null).0, 200);
    assert_eq!(call("DELETE", &format!("/api/bank/links/{id}"), me, Value::Null).0, 400);
    assert_eq!(get("/api/bank")["links"], json!([]));
    assert!(call("DELETE", "/api/bank/key", me, Value::Null).1.contains("\"key\":null"));

    // another account, with no ledger to open: the connection still shows
    let sam = auth::add_user("Sam", None, false).unwrap();
    let theirs = pair(sam);
    let sams = Some(theirs.as_str());
    let db = home.join(format!("users/{sam}/data/anser.db"));
    std::fs::remove_file(&db).unwrap();
    std::fs::create_dir(&db).unwrap();
    assert_eq!(call("PUT", "/api/bank/key", sams, json!({"app_id": APP, "key": KEY})).0, 200);
    assert_eq!(call("POST", "/api/bank/connect", sams, json!({"bank": "Example Bank", "country": "DE", "redirect": "https://pi.example.ts.net/api/bank/callback"})).0, 200);
    let state = bank.state.lock().unwrap().clone();
    assert_eq!(call("GET", &format!("/api/bank/callback?code=good&state={state}"), None, Value::Null).0, 200);
    let (s, b) = call("GET", "/api/bank", sams, Value::Null);
    assert_eq!((s, serde_json::from_str::<Value>(&b).unwrap()["links"][0]["accounts"][0]["name"].clone()), (200, json!("Girokonto")), "{b}");
    assert_eq!(get("/api/bank")["links"], json!([]), "not the owner's");
    // the account goes, its data stays: nobody may read the bank for it
    let before = bank.ended.load(Ordering::SeqCst);
    auth::remove_user(sam, false).unwrap();
    assert_eq!(bank.ended.load(Ordering::SeqCst), before + 1);
    let _ = std::fs::remove_dir_all(&home);
}
