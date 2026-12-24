//! HSBC's FPS list: read as names for payments the current account already
//! has (or will have), never booked. Made-up payees and amounts throughout.

mod ingest_common;
use ingest_common::{count, ingest, rows, tmp_dir, write};

use anser_engine::sources::{self, Kind, Parsed};
use anser_engine::{db, details, preview};
use rusqlite::Connection;

const FPS_HEADER: &str = "Transaction date,Description,Billing amount,Billing currency\r\n";

fn fps(lines: &[(&str, &str, &str)]) -> String {
    let mut s = FPS_HEADER.to_string();
    for (d, text, amount) in lines {
        s += &format!("{d},{text},\"{amount}\"\t,HKD\r\n");
    }
    s
}

/// The current account's file: date, description, amount; the balance runs on.
fn account(lines: &[(&str, &str, f64)]) -> String {
    let mut s = String::from("Date,Description,Billing amount,Balance\r\n");
    let mut bal = 50_000.0;
    for (d, text, amount) in lines {
        bal += amount;
        s += &format!("{d},{text},\"{amount:.2}\"\t,\"{bal:.2}\"\t\r\n");
    }
    s
}

const ACME: &str = "ACME HOMES LIMITED       HC126C1234567890   14DEC";
const TAI: &str = "TAI TAI NOODLES LTD     HC126C7777777777   15DEC";

fn names(db: &std::path::Path) -> Vec<String> {
    rows(db, "SELECT date, amount, text, n, COALESCE(raw_hash IS NOT NULL, 0) FROM txn_details")
}

fn tied(db: &std::path::Path, text: &str) -> Option<String> {
    let c = Connection::open(db).unwrap();
    c.query_row("SELECT d.raw_hash FROM txn_details d WHERE d.text=?", [text], |r| r.get::<_, Option<String>>(0)).unwrap()
}

fn description_of(db: &std::path::Path, hash: &str) -> String {
    let c = Connection::open(db).unwrap();
    c.query_row("SELECT description FROM bank_transactions WHERE raw_hash=?", [hash], |r| r.get(0)).unwrap()
}

/// The account's file, a list, and the dir to ingest them from.
fn files(tag: &str) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let root = tmp_dir(tag);
    let acct = write(
        &root.join("acct"),
        "TransactionHistory1.csv",
        &account(&[("15/12/2026", ACME, -1234.5), ("16/12/2026", TAI, -88.0), ("17/12/2026", "SALARY WONDER WORKS", 20_000.0)]),
    );
    let list = write(
        &root.join("fps"),
        "fps.csv",
        &fps(&[
            ("14/12/2026", "To Acme Homes Limited 00-1234567", "-1,234.50"),
            ("15/12/2026", "To Tai Tai Noodles Ltd 99-1", "-88.00"),
            ("20/12/2026", "To Sam Lee LUNCH", "-30.00"),
        ]),
    );
    (root, acct, list)
}

#[test]
fn the_list_is_read_by_its_header_alone() {
    let (root, acct, list) = files("fps-header");
    assert_eq!(sources::source_for(&list).unwrap().spec().key, "hsbc_fps");
    assert_eq!(sources::source_for(&list).unwrap().spec().kind, Kind::Details);
    assert_eq!(sources::source_for(&acct).unwrap().spec().key, "hsbc");
    // the card export's header is not the list's, nor does it match the account's
    let card = write(&root, "card.csv", "Transaction date,Post date,Description,Billing amount,Credit / Debit\r\n");
    assert_eq!(sources::source_for(&card).unwrap().spec().key, "hsbc_card");
    // the upload page's dry run knows it too, and does not offer to map columns
    let pf = preview::parse_file(&list).unwrap().unwrap();
    assert!(matches!(pf.parsed, Parsed::Details(ref r) if r.len() == 3));
    assert_eq!(pf.range, Some(("2026-12-14".into(), "2026-12-20".into())));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_list_first_then_the_account_ties_names_to_payments() {
    let (root, acct, list) = files("fps-list-first");
    let dbp = root.join("a.db");
    assert_eq!(ingest(&dbp, list.parent().unwrap()), 0, "a list books nothing");
    assert_eq!(count(&dbp, "SELECT COUNT(*) FROM bank_transactions"), 0);
    assert_eq!(count(&dbp, "SELECT COUNT(*) FROM txn_details WHERE raw_hash IS NULL"), 3, "all wait");

    assert_eq!(ingest(&dbp, acct.parent().unwrap()), 3);
    let acme = tied(&dbp, "To Acme Homes Limited 00-1234567").expect("tied once the payment came");
    assert_eq!(description_of(&dbp, &acme), ACME, "the payment's own text is left as it was");
    assert!(tied(&dbp, "To Tai Tai Noodles Ltd 99-1").is_some());
    assert_eq!(tied(&dbp, "To Sam Lee LUNCH"), None, "no such payment (yet)");
    // nothing was booked beyond the account's three rows
    assert_eq!(count(&dbp, "SELECT COUNT(*) FROM bank_transactions"), 3);
    assert_eq!(count(&dbp, "SELECT COUNT(*) FROM bank_transactions WHERE source<>'hsbc'"), 0);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn the_account_first_then_the_list_ties_the_same_names() {
    let (root, acct, list) = files("fps-account-first");
    let (a, b) = (root.join("a.db"), root.join("b.db"));
    ingest(&a, list.parent().unwrap());
    ingest(&a, acct.parent().unwrap());
    assert_eq!(ingest(&b, acct.parent().unwrap()), 3);
    assert_eq!(ingest(&b, list.parent().unwrap()), 0);
    assert_eq!(names(&a), names(&b), "the order of the uploads makes no difference");
    assert_eq!(count(&b, "SELECT COUNT(*) FROM txn_details WHERE raw_hash IS NOT NULL"), 2);
    // reading either again changes nothing
    assert_eq!(ingest(&b, list.parent().unwrap()), 0);
    assert_eq!(names(&a), names(&b));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_file_load_says_what_was_tied_and_what_waits() {
    let (root, acct, list) = files("fps-load");
    let c = db::memory().unwrap();
    let load = |c: &Connection, p: &std::path::Path| {
        let pf = preview::parse_file(p).unwrap().unwrap();
        preview::dedupe(c, &pf, "f.csv").unwrap()
    };
    let l = load(&c, &list);
    assert_eq!((l.rows, l.added, l.matched, l.waiting), (3, 0, 0, 3));
    let a = load(&c, &acct);
    assert_eq!((a.rows, a.added), (3, 3));
    let l = load(&c, &list);
    assert_eq!((l.added, l.matched, l.waiting), (0, 2, 1), "read again: two have their payment, one still waits");
    assert_eq!(details_told(&l), "HSBC FPS list: full names for 2 payments you already have");
    let _ = std::fs::remove_dir_all(root);
}

fn details_told(l: &anser_engine::ingest::FileLoad) -> String {
    anser_core::sources::told("HSBC FPS list", l.matched)
}

#[test]
fn two_payments_of_the_same_amount_each_get_their_own_name() {
    let c = db::memory().unwrap();
    let pay = |d: &str, hash: &str| db::NewBankTxn {
        source: "hsbc".into(), account: String::new(), currency: "HKD".into(), txn_date: d.into(), amount: Some(-500.0), balance: None,
        description: ACME.into(), raw_hash: hash.into(), source_file: "t.csv".into(), ingested_at: 1,
    };
    db::insert_bank_transactions(&c, &[pay("2026-12-15", "p1"), pay("2026-12-17", "p2")]).unwrap();
    let row = |d: &str, text: &str| anser_engine::sources::DetailRow {
        describes: "hsbc".into(), date: d.into(), amount: -500.0, currency: "HKD".into(), text: text.into(),
    };
    let linked = details::load(&c, &[row("2026-12-14", "To Acme Homes Limited 00-1111111"), row("2026-12-16", "To Acme Homes Limited 00-2222222")]).unwrap();
    assert_eq!((linked.matched, linked.waiting), (2, 0));
    let of = |text: &str| -> String { c.query_row("SELECT raw_hash FROM txn_details WHERE text=?", [text], |r| r.get(0)).unwrap() };
    assert_eq!(of("To Acme Homes Limited 00-1111111"), "p1", "the nearest day");
    assert_eq!(of("To Acme Homes Limited 00-2222222"), "p2");
    // identical rows of one file are kept apart by their number
    let twin = row("2026-12-30", "To Sam Lee LUNCH");
    details::load(&c, &[twin.clone(), twin]).unwrap();
    assert_eq!(c.query_row::<i64, _, _>("SELECT COUNT(*) FROM txn_details WHERE text='To Sam Lee LUNCH'", [], |r| r.get(0)).unwrap(), 2);
    // and one payment never takes two details
    let c2 = db::memory().unwrap();
    db::insert_bank_transactions(&c2, &[pay("2026-12-15", "only")]).unwrap();
    let linked = details::load(&c2, &[row("2026-12-14", "To Acme Homes Limited 00-1"), row("2026-12-14", "To Acme Homes Limited 00-2")]).unwrap();
    assert_eq!((linked.matched, linked.waiting), (1, 1));
}

#[test]
fn a_name_that_does_not_fit_is_not_tied() {
    let c = db::memory().unwrap();
    let pay = |desc: &str, d: &str, amount: f64, hash: &str| db::NewBankTxn {
        source: "hsbc".into(), account: String::new(), currency: "HKD".into(), txn_date: d.into(), amount: Some(amount), balance: None,
        description: desc.into(), raw_hash: hash.into(), source_file: "t.csv".into(), ingested_at: 1,
    };
    let row = |d: &str, amount: f64, text: &str| anser_engine::sources::DetailRow {
        describes: "hsbc".into(), date: d.into(), amount, currency: "HKD".into(), text: text.into(),
    };
    db::insert_bank_transactions(
        &c,
        &[
            pay(ACME, "2026-12-15", -500.0, "acme"),
            pay("CR TO 123-456789-001     N1234", "2026-12-15", -70.0, "nameless"),
            pay("SAM L** K***   LUNCH", "2026-12-16", 40.0, "masked"),
            pay(ACME, "2026-12-30", -900.0, "late"),
        ],
    )
    .unwrap();
    let linked = details::load(
        &c,
        &[
            row("2026-12-14", -500.0, "To Wonder Works Limited 11-1"),  // another name
            row("2026-12-14", -70.0, "To Own Savings 123-456789-001"),  // the payment names no one, and is the only one
            row("2026-12-15", 40.0, "From Sam L** K*** LUNCH"),         // masked as written
            row("2026-12-14", -900.0, "To Acme Homes Limited 00-1"),    // 16 days earlier
            row("2026-12-16", -500.0, "To Acme Homes Limited 00-1"),    // the payment is a day before
        ],
    )
    .unwrap();
    assert_eq!((linked.matched, linked.waiting), (2, 3));
    let tied = |text: &str, d: &str| -> Option<String> {
        c.query_row("SELECT raw_hash FROM txn_details WHERE text=? AND date=?", [text, d], |r| r.get(0)).unwrap()
    };
    assert_eq!(tied("To Wonder Works Limited 11-1", "2026-12-14"), None);
    assert_eq!(tied("To Own Savings 123-456789-001", "2026-12-14"), Some("nameless".into()));
    assert_eq!(tied("From Sam L** K*** LUNCH", "2026-12-15"), Some("masked".into()));
    assert_eq!(tied("To Acme Homes Limited 00-1", "2026-12-14"), None, "too far apart");
    assert_eq!(tied("To Acme Homes Limited 00-1", "2026-12-16"), None, "the payment came before the list's date");

    // a nameless payment next to another that could be it is not guessed
    let c = db::memory().unwrap();
    db::insert_bank_transactions(&c, &[pay("CR TO 123-456789-001     N1234", "2026-12-15", -70.0, "n"), pay(TAI, "2026-12-15", -70.0, "t")]).unwrap();
    let linked = details::load(&c, &[row("2026-12-14", -70.0, "To Own Savings 123-456789-001")]).unwrap();
    assert_eq!((linked.matched, linked.waiting), (0, 1));
}

#[test]
fn a_database_without_a_list_is_left_alone() {
    let (root, acct, list) = files("fps-ledger");
    // reading only the account never makes the table
    let plain = root.join("plain.db");
    ingest(&plain, acct.parent().unwrap());
    let c = Connection::open(&plain).unwrap();
    assert!(!details::exists(&c));
    assert_eq!(count(&plain, "SELECT COUNT(*) FROM sqlite_master WHERE name='txn_details'"), 0);
    // ...and a list makes it, once
    let dbp = root.join("named.db");
    ingest(&dbp, acct.parent().unwrap());
    ingest(&dbp, list.parent().unwrap());
    assert_eq!(count(&dbp, "SELECT COUNT(*) FROM sqlite_master WHERE name='txn_details'"), 1);
    let _ = std::fs::remove_dir_all(root);
}
