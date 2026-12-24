//! One payment over several categories through the row route: set, kept on
//! a plain category change, taken away, refused in words (400), and what the
//! ledger the apps read then shows. Made-up payees and amounts.

use std::time::Duration;

use serde_json::{json, Value};

use anser_server::{auth, server};

fn tree() -> std::path::PathBuf {
    let home = std::env::temp_dir().join(format!("anser-split-routes-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(home.join("data")).unwrap();
    std::fs::create_dir_all(home.join("transactions")).unwrap();
    std::env::set_var("ANSER_HOME", &home);
    std::env::set_var("ANSER_DATA_DIR", home.join("data"));
    std::env::set_var("ANSER_DB", home.join("data/anser.db"));
    std::env::set_var("ANSER_TRANSACTIONS_DIR", home.join("transactions"));
    std::env::set_var("ANSER_OFFLINE", "1");
    std::env::remove_var("ANSER_AUTH");
    let c = anser_engine::db::connect(&home.join("data/anser.db")).unwrap();
    c.execute_batch(
        "INSERT INTO bank_transactions(source, account, currency, txn_date, amount, description, raw_hash, source_file, ingested_at) VALUES
           ('hsbc','','HKD','2026-08-02',-2500,'To Acme Homes Limited 00-1234567','pay','f',0),
           ('hsbc','','HKD','2026-08-06',-60,'Tai Tai Noodles','noodles','f',0);",
    )
    .unwrap();
    anser_engine::categorize::categorize_all(&c).unwrap();
    home
}

#[test]
fn a_payment_split_over_the_route() {
    let home = tree();
    auth::bootstrap().unwrap();
    auth::set_mode(auth::Mode::Writes).unwrap();
    let (code, _) = auth::new_pair_code(1).unwrap();
    let (token, _) = auth::pair(&code, "split test").unwrap();
    let bearer = format!("Bearer {token}");
    let srv = server::bind("127.0.0.1:0").unwrap();
    let base = format!("http://{}", srv.server_addr().to_ip().unwrap());
    std::thread::spawn(move || server::run(srv));
    let agent: ureq::Agent = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(20))).http_status_as_error(false).build().into();

    let get = |p: &str| -> Value {
        let mut r = agent.get(&format!("{base}{p}")).call().unwrap();
        assert_eq!(r.status().as_u16(), 200, "GET {p}");
        serde_json::from_slice(&r.body_mut().read_to_vec().unwrap()).unwrap()
    };
    let put = |body: Value| -> (u16, Value) {
        let bytes = serde_json::to_vec(&body).unwrap();
        let mut r = agent
            .put(&format!("{base}/api/txn/hsbc/pay/category"))
            .header("Content-Type", "application/json")
            .header("Authorization", &bearer)
            .send(&bytes[..])
            .unwrap();
        (r.status().as_u16(), serde_json::from_slice(&r.body_mut().read_to_vec().unwrap()).unwrap_or(Value::Null))
    };
    // the rows of the payment as the apps read them: (part, amount, category)
    let lines = || -> Vec<(u64, f64, String)> {
        get("/api/ledger.json")["entries"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["raw_hash"] == "pay")
            .map(|e| (e["part"].as_u64().unwrap_or(0), e["amount"].as_f64().unwrap(), e["category"].as_str().unwrap().to_string()))
            .collect()
    };
    let note = || -> Option<String> {
        let c = anser_engine::db::connect(&home.join("data/anser.db")).unwrap();
        c.query_row("SELECT note FROM txn_overrides WHERE raw_hash = 'pay'", [], |r| r.get(0)).unwrap()
    };
    assert_eq!(lines().len(), 1);

    // set: the reply carries the parts, the ledger shows one row each
    let parts = json!([{"amount": -1200.0, "category": "Deposit"}]);
    let (s, v) = put(json!({"category": "Rent", "note": "flat", "split": parts}));
    assert_eq!(s, 200, "{v}");
    let pay = v["changed"].as_array().unwrap().iter().find(|c| c["raw_hash"] == "pay").unwrap().clone();
    assert_eq!((pay["category"].as_str(), pay["split"][0]["category"].as_str(), pay["split"][0]["amount"].as_f64()), (Some("Rent"), Some("Deposit"), Some(-1200.0)));
    assert!(v["categories"].as_array().unwrap().iter().any(|c| c["name"] == "Deposit"));
    assert_eq!(lines(), vec![(0, -1300.0, "Rent".into()), (1, -1200.0, "Deposit".into())]);

    // a plain category change keeps the parts (and a note left out stays)
    let (s, v) = put(json!({"category": "Fees"}));
    assert_eq!(s, 200, "{v}");
    let pay = v["changed"].as_array().unwrap().iter().find(|c| c["raw_hash"] == "pay").unwrap().clone();
    assert!(pay.get("split").is_none(), "the parts didn't move: {pay}");
    assert_eq!(lines(), vec![(0, -1300.0, "Fees".into()), (1, -1200.0, "Deposit".into())]);
    assert_eq!(note().as_deref(), Some("flat"));
    // a note sent as null clears it, as it always did
    assert_eq!(put(json!({"category": "Fees", "note": null})).0, 200);
    assert_eq!(note(), None);

    // refused, in words, and nothing changes
    for (body, words) in [
        (json!({"category": "Rent", "split": [{"amount": 100.0, "category": "Deposit"}]}), "like the payment"),
        (json!({"category": "Rent", "split": [{"amount": -2500.0, "category": "Deposit"}]}), "add up"),
        (json!({"category": "Rent", "split": [{"amount": -1.0, "category": "Deposit", "share": 3.0}]}), "share"),
        (json!({"category": "Rent", "split": "nope"}), "list of parts"),
        (json!({"category": "Rent", "split": (0..10).map(|_| json!({"amount": -1.0, "category": "Gifts"})).collect::<Vec<_>>()}), "9 parts"),
    ] {
        let (s, v) = put(body.clone());
        assert_eq!(s, 400, "{body}");
        assert!(v["error"].as_str().unwrap().contains(words), "{v}");
    }
    assert_eq!(lines().len(), 2);

    // taken away
    let (s, v) = put(json!({"category": "Fees", "split": []}));
    assert_eq!(s, 200, "{v}");
    let pay = v["changed"].as_array().unwrap().iter().find(|c| c["raw_hash"] == "pay").unwrap().clone();
    assert_eq!(pay["split"], json!([]));
    assert_eq!(lines(), vec![(0, -2500.0, "Fees".into())]);

    // split again, then no category at all: the override goes, parts and all
    assert_eq!(put(json!({"category": "Rent", "split": parts})).0, 200);
    assert_eq!(lines().len(), 2);
    let (s, v) = put(json!({"category": null}));
    assert_eq!(s, 200, "{v}");
    assert_eq!(lines().len(), 1);
    let _ = std::fs::remove_dir_all(&home);
}
