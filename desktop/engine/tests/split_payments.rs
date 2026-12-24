//! One payment over several categories: what is stored (rules::set_override
//! with a split), what a write reports, how the three readers expand it
//! (views::store::load_bank, analytics::month_breakdown, the receivables
//! that read the same rows), that balances and totals stay as they were,
//! and what renaming, merging and deleting a category does to the parts.
//! Made-up payees and amounts throughout.

use anser_core::split::Part;
use anser_engine::db::{self, NewBankTxn};
use anser_engine::views::analytics::month_breakdown;
use anser_engine::views::sheet::{self, LedgerRow};
use anser_engine::views::{cache, receivables, store, Ctx};
use anser_engine::{categories, rules};
use rusqlite::Connection;
use serde_json::Value;

fn part(amount: f64, category: &str) -> Part {
    Part { amount, category: category.into(), share: None, note: None }
}

fn txn(date: &str, amount: f64, balance: f64, desc: &str, hash: &str) -> NewBankTxn {
    NewBankTxn {
        source: "hsbc".into(),
        account: "main".into(),
        currency: "HKD".into(),
        txn_date: date.into(),
        amount: Some(amount),
        balance: Some(balance),
        description: desc.into(),
        raw_hash: hash.into(),
        source_file: "t.csv".into(),
        ingested_at: 1,
    }
}

/// Four payments; "pay" is the one that gets split.
fn db_with_rows() -> Connection {
    filled(db::memory().unwrap())
}

fn filled(c: Connection) -> Connection {
    db::insert_bank_transactions(
        &c,
        &[
            txn("2026-01-05", 10_000.0, 10_000.0, "Salary Wonder Works", "sal"),
            txn("2026-01-10", -2_500.0, 7_500.0, "To Acme Homes Limited 00-1234567", "pay"),
            txn("2026-01-20", -100.0, 7_400.0, "Tai Tai Noodles", "noodles"),
            txn("2026-02-02", -50.0, 7_350.0, "Tai Tai Noodles", "noodles2"),
        ],
    )
    .unwrap();
    categories::ensure(&c).unwrap();
    c
}

fn split(c: &Connection, category: &str, share: Option<f64>, parts: &[Part]) -> rules::Written<()> {
    rules::write(c, |t| rules::set_override(t, "hsbc", "pay", Some(category), share, None, Some(parts))).unwrap()
}

fn rows_of(bank: &[store::BankRow], hash_desc: &str) -> Vec<(f64, String, Option<f64>, Option<f64>)> {
    bank.iter()
        .filter(|b| b.description.contains(hash_desc))
        .map(|b| (b.amount.unwrap(), b.cat().to_string(), b.balance, b.share))
        .collect()
}

#[test]
fn a_split_payment_reads_as_one_row_per_part_with_the_balances_right() {
    let c = db_with_rows();
    assert_eq!(store::load_bank(&c).len(), 4);
    let w = split(&c, "Rent", None, &[part(-1_200.0, "Gifts"), part(-100.0, "Fees")]);
    // (the first write also files the rows nobody had categorized yet)
    let pay = w.changed.iter().find(|x| x.raw_hash == "pay").unwrap();
    assert_eq!(pay.category, "Rent");
    assert_eq!(pay.split.as_ref().map(Vec::len), Some(2), "the reply carries the parts");

    let bank = store::load_bank(&c);
    assert_eq!(bank.len(), 6, "the payment is three rows now");
    // the rest first, then the parts; only the last row has the payment's own balance
    assert_eq!(
        rows_of(&bank, "Acme"),
        vec![
            (-1_200.0, "Rent".into(), Some(8_800.0), None),
            (-1_200.0, "Gifts".into(), Some(7_600.0), None),
            (-100.0, "Fees".into(), Some(7_500.0), None),
        ]
    );
    // the same id, date and words on each
    let ids: Vec<i64> = bank.iter().filter(|b| b.description.contains("Acme")).map(|b| b.id).collect();
    assert!(ids.windows(2).all(|w| w[0] == w[1]));
    // others are as they were
    assert_eq!(rows_of(&bank, "Salary").len(), 1);
}

fn ledger(bank: &[store::BankRow], anchor: Option<(String, f64)>) -> sheet::Ledger {
    let mut rows: Vec<LedgerRow> = bank.iter().map(|b| (b.txn_date.clone(), b.amount, b.balance)).collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    sheet::Ledger { source: "hsbc".into(), account: "main".into(), rows, anchor, closed: None }
}

#[test]
fn balances_are_the_same_split_or_not() {
    let c = db_with_rows();
    let whole = store::load_bank(&c);
    split(&c, "Rent", None, &[part(-1_200.0, "Gifts"), part(-100.0, "Fees")]);
    let parts = store::load_bank(&c);
    for anchor in [None, Some(("2026-02-02".to_string(), 7_350.0)), Some(("2026-01-10".to_string(), 7_500.0))] {
        for method in ["cumsum", "reported"] {
            assert_eq!(
                sheet::monthly_balance(&ledger(&parts, anchor.clone()), method),
                sheet::monthly_balance(&ledger(&whole, anchor.clone()), method),
                "{method}, anchor {anchor:?}"
            );
        }
    }
    // a payment the bank gave no balance for keeps none on any of its rows
    c.execute("UPDATE bank_transactions SET balance = NULL WHERE raw_hash = 'pay'", []).unwrap();
    let bank = store::load_bank(&c);
    assert!(rows_of(&bank, "Acme").iter().all(|r| r.2.is_none()));
}

fn total(v: &Value, key: &str) -> f64 {
    v[key].as_f64().unwrap_or(0.0)
}

#[test]
fn a_months_totals_do_not_move_and_the_owners_share_is_only_the_rests() {
    let c = db_with_rows();
    let before = month_breakdown(&c, "2026-01");
    split(&c, "Rent", None, &[part(-1_200.0, "Gifts")]);
    let after = month_breakdown(&c, "2026-01");
    for k in ["income_hkd", "spend_hkd", "net_hkd", "transfer_out_hkd", "transfer_in_hkd"] {
        assert!((total(&before, k) - total(&after, k)).abs() < 1e-6, "{k}: {before} vs {after}");
    }
    let outflows = after["outflows"].as_array().unwrap();
    let hkd = |cat: &str| outflows.iter().find(|o| o["category"] == cat).map(|o| o["hkd"].as_f64().unwrap());
    assert_eq!((hkd("Rent"), hkd("Gifts")), (Some(-1_300.0), Some(-1_200.0)));

    // the owner's half of the rest only: the part is hers in full
    split(&c, "Rent", Some(0.5), &[part(-1_200.0, "Gifts")]);
    let halved = month_breakdown(&c, "2026-01");
    let outflows = halved["outflows"].as_array().unwrap();
    let hkd = |cat: &str| outflows.iter().find(|o| o["category"] == cat).map(|o| o["hkd"].as_f64().unwrap());
    assert_eq!((hkd("Rent"), hkd("Gifts")), (Some(-650.0), Some(-1_200.0)));
    let bank = store::load_bank(&c);
    assert_eq!(rows_of(&bank, "Acme").iter().map(|r| r.3).collect::<Vec<_>>(), vec![Some(0.5), None]);
}

#[test]
fn a_deposit_part_counts_as_owed() {
    let c = db_with_rows();
    let owed = |c: &Connection| {
        let mut ctx = Ctx::offline(c);
        ctx.today = "2026-03-01".parse().unwrap();
        receivables::compute(&ctx, Some(&[])).unwrap()["deposits_hkd"].as_f64().unwrap()
    };
    assert_eq!(owed(&c), 0.0);
    split(&c, "Rent", None, &[part(-1_200.0, "Deposit")]);
    assert_eq!(owed(&c), 1_200.0, "the part, not the whole payment");
    // and in the month, a deposit is money moved, not spent
    let m = month_breakdown(&c, "2026-01");
    assert_eq!((total(&m, "transfer_out_hkd"), total(&m, "spend_hkd")), (1_200.0, 1_300.0 + 100.0));
}

#[test]
fn a_split_that_no_longer_fits_reads_whole() {
    let c = db_with_rows();
    split(&c, "Rent", None, &[part(-1_200.0, "Gifts")]);
    assert_eq!(store::load_bank(&c).len(), 5);
    // the bank corrected the amount: the parts would take it all
    c.execute("UPDATE bank_transactions SET amount = -1000 WHERE raw_hash = 'pay'", []).unwrap();
    let bank = store::load_bank(&c);
    assert_eq!(rows_of(&bank, "Acme").len(), 1);
    let m = month_breakdown(&c, "2026-01");
    assert_eq!(total(&m, "spend_hkd"), 1_000.0 + 100.0);
    // the counts don't take it for parts either
    let gifts = categories::list(&c).unwrap().into_iter().find(|x| x.name == "Gifts").map(|x| x.rows);
    assert_eq!(gifts, Some(0));
}

#[test]
fn what_a_write_reports_and_keeps() {
    let c = db_with_rows();
    let rev = categories::data_rev(&c);
    let w = split(&c, "Rent", None, &[part(-1_200.0, "Gifts")]);
    assert_eq!(w.data_rev, rev + 1);
    // a plain category change keeps the parts, and says nothing of them
    let w = rules::write(&c, |t| rules::set_override(t, "hsbc", "pay", Some("Fees"), None, None, None)).unwrap();
    assert_eq!((w.changed.len(), w.changed[0].category.as_str(), w.changed[0].split.is_none()), (1, "Fees", true));
    let text: String = c.query_row("SELECT split FROM txn_overrides WHERE raw_hash = 'pay'", [], |r| r.get(0)).unwrap();
    assert_eq!(anser_core::split::parse(Some(&text)), vec![part(-1_200.0, "Gifts")]);
    // an empty list takes them away, and the row is reported with none
    let w = rules::write(&c, |t| rules::set_override(t, "hsbc", "pay", Some("Fees"), None, None, Some(&[]))).unwrap();
    assert_eq!(w.changed.len(), 1);
    assert_eq!(w.changed[0].split, Some(vec![]));
    assert_eq!(store::load_bank(&c).len(), 4);
    // no category: the override goes, split and all
    split(&c, "Rent", None, &[part(-1_200.0, "Gifts")]);
    let w = rules::write(&c, |t| rules::set_override(t, "hsbc", "pay", None, None, None, None)).unwrap();
    assert_eq!(w.changed.iter().find(|x| x.raw_hash == "pay").map(|x| x.split.clone()), Some(Some(vec![])));
    let n: i64 = c.query_row("SELECT COUNT(*) FROM txn_overrides", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}

#[test]
fn a_split_the_payment_cannot_have_is_refused_in_words() {
    let c = db_with_rows();
    let try_split = |parts: &[Part]| {
        rules::write(&c, |t| rules::set_override(t, "hsbc", "pay", Some("Rent"), None, None, Some(parts))).err().map(|e| e.to_string())
    };
    assert!(try_split(&[part(1_200.0, "Gifts")]).unwrap().contains("like the payment"));
    assert!(try_split(&[part(0.0, "Gifts")]).unwrap().contains("like the payment"));
    assert!(try_split(&[part(-1_300.0, "Gifts"), part(-1_200.0, "Fees")]).unwrap().contains("add up"));
    assert!(try_split(&[part(-2_500.0, "Gifts")]).unwrap().contains("add up"));
    let ten: Vec<Part> = (0..10).map(|_| part(-10.0, "Gifts")).collect();
    assert!(try_split(&ten).unwrap().contains("9 parts"));
    assert!(try_split(&[Part { share: Some(2.0), ..part(-10.0, "Gifts") }]).unwrap().contains("share"));
    assert!(try_split(&[part(-10.0, "  ")]).is_some(), "a part needs a category");
    // nothing of it was written
    let n: i64 = c.query_row("SELECT COUNT(*) FROM txn_overrides", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
    // amounts are kept to the cent, a new category is made
    split(&c, "Rent", None, &[part(-10.004, "Brand New")]);
    let text: String = c.query_row("SELECT split FROM txn_overrides", [], |r| r.get(0)).unwrap();
    assert_eq!(anser_core::split::parse(Some(&text))[0].amount, -10.0);
    assert!(categories::get(&c, "Brand New").unwrap().is_some());
}

fn parts_in(c: &Connection) -> Vec<String> {
    let text: String = c.query_row("SELECT split FROM txn_overrides WHERE raw_hash = 'pay'", [], |r| r.get(0)).unwrap();
    anser_core::split::parse(Some(&text)).into_iter().map(|p| p.category).collect()
}

#[test]
fn renaming_merging_and_deleting_a_category_follow_into_the_parts() {
    let c = db_with_rows();
    split(&c, "Rent", None, &[part(-1_200.0, "Gifts"), part(-100.0, "Fees")]);
    let count = |name: &str| categories::get(&c, name).unwrap().map(|x| x.rows);
    assert_eq!((count("Gifts"), count("Fees"), count("Rent")), (Some(1), Some(1), Some(1)), "the parts count as payments in their categories");

    let w = rules::write(&c, |t| categories::rename(t, "Gifts", "Presents")).unwrap();
    assert_eq!(parts_in(&c), ["Presents", "Fees"]);
    assert_eq!(w.changed.iter().find(|x| x.raw_hash == "pay").map(|x| x.split.as_ref().map(Vec::len)), Some(Some(2)), "the client is told the parts moved");
    assert!(categories::get(&c, "Presents").unwrap().is_some());

    rules::write(&c, |t| categories::merge(t, "Fees", "Presents")).unwrap();
    assert_eq!(parts_in(&c), ["Presents", "Presents"]);
    let bank = store::load_bank(&c);
    assert_eq!(rows_of(&bank, "Acme").iter().filter(|r| r.1 == "Presents").count(), 2);

    // deleted into Other: the parts go to Other, the split stays
    rules::write(&c, |t| categories::delete(t, "Presents", categories::OTHER)).unwrap();
    assert_eq!(parts_in(&c), ["Other", "Other"]);
    assert_eq!(store::load_bank(&c).len(), 6);

    // the rest's own category deleted: the rest falls to Other, the parts stay
    let c = db_with_rows();
    split(&c, "Rent", None, &[part(-1_200.0, "Gifts")]);
    rules::write(&c, |t| categories::delete(t, "Rent", categories::OTHER)).unwrap();
    let bank = store::load_bank(&c);
    let cats: Vec<String> = rows_of(&bank, "Acme").into_iter().map(|r| r.1).collect();
    assert_eq!(cats, ["Other", "Gifts"]);
}

#[test]
fn a_split_alone_changes_what_the_views_cache_serves() {
    // a file, as the cache keys on the database's path
    let dir = std::env::temp_dir().join(format!("anser-split-cache-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let c = filled(db::connect(&dir.join("anser.db")).unwrap());
    let spend = |c: &Connection| cache::spending(&Ctx::offline(c), None, None).unwrap();
    split(&c, "Rent", None, &[part(-1_200.0, "Gifts")]);
    let _ = spend(&c);
    let first = spend(&c);
    assert!(std::sync::Arc::ptr_eq(&first, &spend(&c)), "unchanged: served from the cache");
    // only the parts' text moves: the same category, the same count, no other write
    c.execute(
        "UPDATE txn_overrides SET split = REPLACE(split, '-1200.0', '-1100.0') WHERE raw_hash = 'pay'",
        [],
    )
    .unwrap();
    assert_ne!(*spend(&c), *first);
    let _ = std::fs::remove_dir_all(dir);
}

/// A store that never splits keeps its txn_overrides as it was: the column
/// comes with the first split, not with the categories or a plain override.
#[test]
fn the_column_is_made_by_the_first_split_only() {
    let c = db_with_rows();
    let has = |c: &Connection| categories::has_split(c);
    assert!(!has(&c), "categories::ensure leaves the table alone");
    rules::write(&c, |t| rules::set_override(t, "hsbc", "pay", Some("Rent"), None, Some("march"), None)).unwrap();
    assert!(!has(&c), "a plain override too");
    assert_eq!(rules::note_of(&c, "hsbc", "pay").as_deref(), Some("march"));
    assert_eq!(store::load_bank(&c).len(), 4);
    rules::write(&c, |t| rules::set_override(t, "hsbc", "pay", Some("Rent"), None, Some("march"), Some(&[part(-1_200.0, "Gifts")][..]))).unwrap();
    assert!(has(&c));
    assert_eq!(rules::note_of(&c, "hsbc", "pay").as_deref(), Some("march"));
}
