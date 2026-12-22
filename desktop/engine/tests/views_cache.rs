//! The view cache and the serialized bundle, on a small made-up database:
//! a cached view is served while the data holds, any write the fingerprint
//! observes is seen by the very next call (no settle delay), and
//! export::bundle_bytes equals a fresh serialization of export::bundle.

use anser_engine::db::{self, NewBankTxn};
use anser_engine::export;
use anser_engine::views::{cache, fx, prices, Ctx, MarketFeed, Want};
use serde_json::Value;

fn txn(date: &str, amount: f64, desc: &str, i: usize) -> NewBankTxn {
    NewBankTxn {
        source: "hsbc".into(),
        account: String::new(),
        currency: "HKD".into(),
        txn_date: date.into(),
        amount: Some(amount),
        balance: Some(10_000.0 + amount),
        description: desc.into(),
        raw_hash: format!("h{i}"),
        source_file: "t.csv".into(),
        ingested_at: 1_700_000_000_000 + i as i64,
    }
}

fn fresh_db(name: &str) -> (std::path::PathBuf, rusqlite::Connection) {
    let dir = std::env::temp_dir().join(format!("anser-views-cache-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("anser.db");
    let conn = db::connect(&path).unwrap();
    let rows: Vec<NewBankTxn> = (0..40)
        .map(|i| txn(&format!("2026-{:02}-{:02}", 1 + i % 9, 1 + i % 27), -(10.0 + i as f64), &format!("SHOP {}", i % 7), i))
        .collect();
    db::insert_bank_transactions(&conn, &rows).unwrap();
    (dir, conn)
}

/// The wall-clock fields of a bundle, blanked.
fn untimed(mut v: Value) -> Value {
    v["generated_at"] = Value::Null;
    for path in ["/net_worth", "/overview/net_worth"] {
        if let Some(o) = v.pointer_mut(path).and_then(Value::as_object_mut) {
            o.insert("as_of".into(), Value::Null);
        }
    }
    v
}

#[test]
fn cached_views_follow_the_data() {
    let (dir, conn) = fresh_db("follow");
    let spend = |c: &rusqlite::Connection| cache::spending(&Ctx::offline(c), None, None).unwrap();
    // the first compute seeds the default category rules (a write the
    // fingerprint sees), so the cache holds from the second call on
    let _ = spend(&conn);
    let first = spend(&conn);
    let again = spend(&conn);
    assert!(std::sync::Arc::ptr_eq(&first, &again), "unchanged data: served from the cache");

    // a new row (COUNT) is seen right away, even inside the racy window
    db::insert_bank_transactions(&conn, &[txn("2026-09-15", -500.0, "BIG SHOP", 99)]).unwrap();
    let after_insert = spend(&conn);
    assert_ne!(*after_insert, *first);

    // a recategorization (category content) too
    conn.execute("UPDATE bank_transactions SET category='Rent' WHERE raw_hash='h99'", []).unwrap();
    let after_recat = spend(&conn);
    assert_ne!(*after_recat, *after_insert);

    // another connection's write (a sync, the CLI) as well
    let other = db::connect(&dir.join("anser.db")).unwrap();
    other.execute("DELETE FROM bank_transactions WHERE raw_hash='h99'", []).unwrap();
    drop(other);
    let after_delete = spend(&conn);
    assert_eq!(*after_delete, *first, "back to the original rows: the original view");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn bundle_bytes_equal_the_bundle() {
    let (dir, conn) = fresh_db("bytes");
    let ctx = Ctx::offline(&conn);
    let fresh = export::bundle(&ctx, None);
    let nw = fresh["net_worth"].clone();
    for round in 0..2 {
        // round 0 builds the serialized tail, round 1 serves it from the cache
        let bytes = export::bundle_bytes(&Ctx::offline(&conn), &nw);
        let parsed: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(untimed(parsed.clone()), untimed(fresh.clone()), "round {round}");
        // key order and formatting too: re-serializing gives the same bytes
        assert_eq!(serde_json::to_vec(&parsed).unwrap(), bytes, "round {round}");
        // the cached overview's as_of is stamped with the request time
        let as_of = parsed["overview"]["net_worth"]["as_of"].as_str().unwrap();
        assert_eq!(as_of.len(), 32);
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_context_that_saw_a_write_caches_nothing_stale() {
    let (dir, conn) = fresh_db("midwrite");
    anser_engine::invest_setup::ensure(&conn).unwrap();
    let _ = cache::costs(&Ctx::offline(&conn)); // settles the default rules' seed
    // a long request (the warm-up pass): reads the setup, then an admin edit
    // commits on another connection before it computes the costs
    let slow = Ctx::offline(&conn);
    assert!(slow.invest().platform().is_none());
    let other = db::connect(&dir.join("anser.db")).unwrap();
    let plan = anser_engine::invest_setup::Account {
        name: "Plan".into(),
        valued_by: "cost".into(),
        platform_flat_month: Some(5.0),
        platform_cliff: Some(0.0),
        ..Default::default()
    };
    anser_engine::invest_setup::put_account(&other, None, &plan).unwrap();
    drop(other);
    let stale = cache::costs(&slow).unwrap();
    assert!(stale["flexinvest"].is_null(), "it answers from what it read");
    let fresh = cache::costs(&Ctx::offline(&conn)).unwrap();
    assert_eq!(fresh["flexinvest"]["cliff_hkd"], serde_json::json!(0), "the next request sees the edit, not the stale value");
    let _ = std::fs::remove_dir_all(dir);
}

/// A feed that would rather refresh behind the caller, and counts what it
/// was asked to do.
#[derive(Default)]
struct Behind {
    asked: std::sync::Mutex<Vec<Want>>,
    waited: std::sync::atomic::AtomicUsize,
    epoch: std::sync::atomic::AtomicU64,
}

impl MarketFeed for Behind {
    fn behind(&self, want: Want) -> bool {
        self.asked.lock().unwrap().push(want);
        true
    }
    fn epoch(&self) -> u64 {
        self.epoch.load(std::sync::atomic::Ordering::SeqCst)
    }
    fn fx_monthly(&self, _: &str, _: &str, start: chrono::NaiveDate, _: chrono::NaiveDate) -> anyhow::Result<Vec<(chrono::NaiveDate, f64)>> {
        self.waited.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok(vec![(start, 9.0)])
    }
}

/// A Ctx on `feed` for a day in September 2026, whatever ANSER_OFFLINE says.
fn ctx_on<'a>(conn: &'a rusqlite::Connection, feed: &'a dyn MarketFeed) -> Ctx<'a> {
    let mut ctx = Ctx::offline(conn);
    ctx.feed = feed;
    ctx.today = chrono::NaiveDate::from_ymd_opt(2026, 9, 20).unwrap();
    ctx
}

#[test]
fn refreshes_wait_only_when_there_is_nothing_to_show() {
    let (dir, conn) = fresh_db("behind");
    let waited = |f: &Behind| f.waited.load(std::sync::atomic::Ordering::SeqCst);
    let month = chrono::NaiveDate::from_ymd_opt(2026, 9, 1).unwrap();

    // no rate at all: fetched on the spot, for every pair
    let feed = Behind::default();
    let rates = fx::monthly_rates(&ctx_on(&conn, &feed), month, month);
    assert_eq!(waited(&feed), rates.ccys.len());
    assert!(feed.asked.lock().unwrap().is_empty());
    assert!(rates.cols.iter().all(|c| c == &[Some(9.0)]));

    // a rate for the month: used as it is, its refresh is left to the feed
    let feed = Behind::default();
    let again = fx::monthly_rates(&ctx_on(&conn, &feed), month, month);
    assert_eq!(waited(&feed), 0);
    assert_eq!(feed.asked.lock().unwrap().len(), again.ccys.len());
    assert_eq!(again.cols, rates.cols);

    // a month missing in the past: fetched on the spot
    let feed = Behind::default();
    fx::monthly_rates(&ctx_on(&conn, &feed), chrono::NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(), month);
    assert_eq!(waited(&feed), again.ccys.len());

    // closes from weeks ago are shown (flagged stale) and refreshed behind
    let old = std::collections::BTreeMap::from([("2026-08-03".to_string(), (1.0, 1.0, 1.0, 1.0))]);
    prices::upsert_equity_bars(&conn, "TST", &old, None);
    let feed = Behind::default();
    let (hist, stale) = prices::equity_price_hist(&ctx_on(&conn, &feed), "TST", true, None, "1y");
    assert_eq!((hist.last_close(), stale), (Some(1.0), true));
    assert_eq!(*feed.asked.lock().unwrap(), [Want::Bars { symbol: "TST".into(), range: "1y".into(), want_ccy: None }]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_quote_that_landed_recomputes_the_views() {
    let (dir, conn) = fresh_db("epoch");
    let feed = Behind::default();
    let spend = || cache::spending(&ctx_on(&conn, &feed), None, None).unwrap();
    let _ = spend(); // seeds the default rules
    let first = spend();
    assert!(std::sync::Arc::ptr_eq(&first, &spend()));
    feed.epoch.store(1, std::sync::atomic::Ordering::SeqCst);
    assert!(!std::sync::Arc::ptr_eq(&first, &spend()), "computed again");
    let _ = std::fs::remove_dir_all(&dir);
}
