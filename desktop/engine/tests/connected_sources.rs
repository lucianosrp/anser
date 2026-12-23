//! Crypto with only some of the API sources connected: the sweep asks those
//! and no other, and coins elsewhere (a wallet, an exchange whose keys are
//! gone) still count. Own process: it sets ANSER_HOME, where the keys go.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use anser_engine::db::{self, Event};
use anser_engine::tenant::Tenant;
use anser_engine::views::feed::MarketFeed;
use anser_engine::views::{networth, Ctx};
use anser_engine::{fetch, secrets};

/// What the server's feed answers with when only OKX is connected.
struct OkxOnly;

impl MarketFeed for OkxOnly {
    fn exchange_balances(&self) -> anyhow::Result<Vec<(String, BTreeMap<String, f64>)>> {
        Ok(vec![("okx".into(), BTreeMap::from([("BTC".into(), 0.5)]))])
    }
    fn crypto_prices(&self, _: &[String]) -> anyhow::Result<BTreeMap<String, f64>> {
        Ok(BTreeMap::from([("BTC".into(), 1000.0)]))
    }
}

#[test]
fn what_is_not_connected_neither_fails_nor_disappears() {
    let home = std::env::temp_dir().join(format!("anser-connected-{}", std::process::id()));
    std::env::set_var("ANSER_HOME", &home);
    std::env::remove_var("ANSER_OFFLINE");
    std::env::remove_var("ANSER_MASTER_KEY_FILE");
    Tenant::user_at(8, &home.join("users/8")).enter(|| {
        let sweep = || fetch::live::sweep(Duration::from_secs(3));
        assert!(fetch::connected().is_empty());
        let s = sweep();
        assert!(s.ok && s.balances.is_empty(), "nothing connected, so nothing failed");

        let connect = |ks: &[&str]| secrets::put(8, &ks.iter().map(|k| (k.to_string(), "test".to_string())).collect()).unwrap();
        connect(&["OKX_API_KEY", "OKX_API_SECRET"]);
        assert!(fetch::connected().is_empty(), "its passphrase is missing");
        connect(&["OKX_PASSPHRASE"]);
        assert_eq!(fetch::connected(), ["okx"]);
        std::env::set_var("ANSER_OFFLINE", "1"); // the network says no
        let t = Instant::now();
        assert!(!sweep().ok, "a connected one that fails is a failure");
        assert!(t.elapsed() < Duration::from_secs(2));
        std::env::remove_var("ANSER_OFFLINE");
    });

    let conn = db::memory().unwrap();
    conn.execute("INSERT INTO fx_rates (month, base, quote, rate, fetched_at) VALUES ('2025-01-01', 'USD', 'HKD', 8, 0)", []).unwrap();
    for (venue, btc) in [("binance", 0.2), ("okx", 0.1), ("trezor", 0.3)] {
        db::insert_crypto_events(&conn, venue, &[Event::new(1_735_700_000_000, "BTC", btc, None, "deposit", "")]).unwrap();
    }
    let nw = networth::net_worth_now(&Ctx::new(&conn, &OkxOnly), true);
    let crypto: BTreeMap<&str, f64> = nw["by_source"].as_array().unwrap().iter()
        .filter(|s| s["kind"] == "crypto")
        .map(|s| (s["key"].as_str().unwrap(), s["hkd_value"].as_f64().unwrap()))
        .collect();
    // OKX's own answer over its ledger; the others' ledgers
    assert_eq!(crypto, BTreeMap::from([("binance_btc", 1600.0), ("okx_btc", 4000.0), ("trezor_btc", 2400.0)]));
    let _ = std::fs::remove_dir_all(home);
}
