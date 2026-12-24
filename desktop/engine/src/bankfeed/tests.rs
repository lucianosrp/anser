//! A bank's answers and exported files as one ledger, through what the app
//! calls: [`import`] and ingest's `load_parsed`. All of it is made up.

use std::collections::BTreeMap;

use chrono::{Days, NaiveDate};
use rusqlite::Connection;
use serde_json::{json, Value};

use super::rows::Balance;
use super::{first_day, import, merge, places, skips, state::Account, Answer, Stored, EDGE_DAYS, UNATTENDED_DAYS};
use crate::db::NewBankTxn;
use crate::ingest::load_parsed;
use crate::sources::{format, BankRow, Parsed, SourceSpec};

/// (day, amount, who)
type Row = (NaiveDate, f64, String);

fn d(s: &str) -> NaiveDate {
    s.parse().unwrap()
}

/// Rows of 2026: ("03-04", -3.5, "Bakery").
fn list(rows: &[(&str, f64, &str)]) -> Vec<Row> {
    rows.iter().map(|(day, x, who)| (d(&format!("2026-{day}")), *x, who.to_string())).collect()
}

/// A payment every other day for so many days, no two of one amount.
fn shop(from: &str, days: u64, start: u64) -> Vec<Row> {
    (0..days).step_by(2).map(|i| (d(from) + Days::new(i), -(10.0 + (start + i) as f64 * 1.01), format!("Shop {}", start + i))).collect()
}

fn between(rows: &[Row], from: &str, to: &str) -> Vec<Row> {
    rows.iter().filter(|r| r.0 >= d(from) && r.0 <= d(to)).cloned().collect()
}

fn late(rows: &[Row], days: u64) -> Vec<Row> {
    rows.iter().map(|r| (r.0 + Days::new(days), r.1, r.2.clone())).collect()
}

fn txn(r: &Row, currency: &str, reference: &str) -> Value {
    json!({"booking_date": r.0.to_string(), "credit_debit_indicator": if r.1 < 0.0 { "DBIT" } else { "CRDT" }, "creditor": {"name": r.2}, "debtor": {"name": r.2},
           "transaction_amount": {"amount": format!("{:.2}", r.1.abs()), "currency": currency}, "entry_reference": reference})
}

/// What a bank says of one account in euros.
fn answer(hash: &str, name: &str, rows: &[Row]) -> Answer {
    Answer {
        account: Account { uid: hash.into(), hash: hash.into(), name: name.into(), currency: "EUR".into(), product: "Giro".into(), tail: "1234".into(), ..Default::default() },
        rows: rows.iter().rev().map(|r| txn(r, "EUR", "")).collect(),
        balances: vec![Balance { currency: "EUR".into(), amount: 100.0, day: None }],
    }
}

fn read(c: &Connection, bank: &str, got: &[Answer]) -> Stored {
    import(c, bank, got, None, d("2026-12-20"), 2).unwrap()
}

/// A read of N26's main account from a day on, up to another.
fn week(c: &Connection, rows: &[Row], from: &str, to: &str) -> Stored {
    import(c, "N26", &[answer("h1", "Main Account", rows)], Some(d(from)), d(to), 3).unwrap()
}

fn filed(account: &str, currency: &str, rows: &[Row]) -> Vec<BankRow> {
    // two alike of a day are told apart, as the parsers do
    let mut nth: BTreeMap<String, usize> = BTreeMap::new();
    rows.iter().map(|r| {
        let n = nth.entry(format!("{r:?}")).or_default();
        *n += 1;
        BankRow { account: account.into(), currency: currency.into(), txn_date: r.0.to_string(), amount: Some(r.1), balance: None, description: r.2.clone(), fee: 0.0,
                  dedup: if *n > 1 { format!("#{n}") } else { String::new() } }
    }).collect()
}

fn load(c: &Connection, spec: &SourceSpec, rows: Vec<BankRow>) -> usize {
    load_parsed(c, spec, Parsed::Bank(rows), "a.csv", 1).unwrap().added
}

/// An export of N26's.
fn n26(c: &Connection, account: &str, rows: &[Row]) -> usize {
    load(c, &crate::sources::spec("n26").unwrap(), filed(account, "EUR", rows))
}

fn of_format(id: &str) -> &'static SourceSpec {
    format::FormatSource::spec_static(format::get(id).unwrap())
}

/// An export of Monzo's, read by a format: it names no account.
fn monzo(c: &Connection, rows: &[Row]) -> usize {
    load(c, of_format("monzo"), filed("", "EUR", rows))
}

/// (source/account, its rows) of each ledger with rows or a balance
fn ledgers(c: &Connection) -> Vec<(String, i64)> {
    let mut st = c.prepare("SELECT source || '/' || account, SUM(n) FROM (SELECT source, account, COUNT(*) n FROM bank_transactions GROUP BY 1, 2
                            UNION ALL SELECT source, account, 0 FROM bank_ledgers WHERE balance IS NOT NULL) GROUP BY 1 ORDER BY 1").unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

fn of(l: &[(&str, i64)]) -> Vec<(String, i64)> {
    l.iter().map(|x| (x.0.into(), x.1)).collect()
}

fn sum(c: &Connection) -> f64 {
    c.query_row("SELECT ROUND(SUM(amount), 2) FROM bank_transactions", [], |r| r.get(0)).unwrap()
}

/// Day, amount and name of each row, by day.
fn shown(c: &Connection) -> Vec<(String, f64, String)> {
    let mut st = c.prepare("SELECT substr(txn_date, 6), amount, description FROM bank_transactions ORDER BY txn_date, amount").unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap();
    rows.map(Result::unwrap).collect()
}

fn total(rows: &[Row]) -> f64 {
    (rows.iter().map(|r| r.1).sum::<f64>() * 100.0).round() / 100.0
}

/// What the net worth pages show in the main account, the last month they have.
fn balance(c: &Connection) -> f64 {
    let ctx = crate::views::Ctx::new(c, &crate::views::Offline);
    let l = ctx.ledgers().iter().find(|l| l.account == "Main Account").unwrap().clone();
    crate::views::sheet::monthly_balance(&l, "cumsum").last().unwrap().1.unwrap()
}

// ---------- one payment, one row ----------

#[test]
fn a_payment_both_have_is_the_files_row_whatever_came_first() {
    // the bank books cards two days before the export does
    let bank = list(&[("03-01", -9.0, "Before the file"), ("03-02", -3.5, "BAKERY 12"), ("03-03", -3.5, "BAKERY 12"), ("03-04", -20.0, "BOOKS AND MORE"), ("03-20", -3.5, "BAKERY 12")]);
    let file = list(&[("02-10", -7.0, "Before the bank"), ("03-04", -3.5, "Bakery"), ("03-05", -3.5, "Bakery"), ("03-06", -20.0, "Books")]);
    let want = [("02-10", -7.0, "Before the bank"), ("03-01", -9.0, "Before the file"), ("03-04", -3.5, "Bakery"), ("03-05", -3.5, "Bakery"), ("03-06", -20.0, "Books"),
                ("03-20", -3.5, "BAKERY 12")].map(|x| (x.0.to_string(), x.1, x.2.to_string()));
    let got = [answer("h1", "Main Account", &bank)];
    let c = crate::db::memory().unwrap();
    n26(&c, "Main Account", &file);
    assert_eq!(read(&c, "N26", &got), Stored { added: 2, matched: 3, ..Default::default() });
    assert_eq!(shown(&c), want);
    assert_eq!(read(&c, "N26", &got), Stored { known: 5, ..Default::default() }, "again: nothing new");
    let c = crate::db::memory().unwrap();
    assert_eq!(read(&c, "N26", &got).added, 5);
    assert_eq!(n26(&c, "Main Account", &file), 1);
    assert_eq!(shown(&c), want);
    assert_eq!(n26(&c, "Main Account", &file), 0);
    assert_eq!(shown(&c), want);
}

#[test]
fn a_daily_read_brings_what_is_new() {
    let c = crate::db::memory().unwrap();
    let days = list(&[("03-02", -3.5, "Cafe"), ("03-05", -3.5, "Cafe"), ("03-08", -3.5, "Cafe"), ("03-10", -3.5, "Cafe"), ("03-10", -3.5, "Cafe")]);
    week(&c, &days[..3], "2026-03-01", "2026-03-09");
    assert_eq!(week(&c, &days[1..], "2026-03-04", "2026-03-11"), Stored { added: 2, known: 2, ..Default::default() }, "two alike on a day are two");
    // the bank calls a payment something else than the last time
    let mut again = answer("h1", "Main Account", &days[2..]);
    again.rows.iter_mut().enumerate().for_each(|(i, v)| v["entry_reference"] = json!(format!("ref-{i}")));
    assert_eq!(import(&c, "N26", &[again], Some(d("2026-03-07")), d("2026-03-12"), 4).unwrap(), Stored { known: 3, ..Default::default() });
    assert_eq!(sum(&c), -17.5);
    // it corrects what one cost
    let mut other = answer("h1", "Main Account", &list(&[("03-10", -3.5, "Cafe"), ("03-10", -4.5, "Cafe")]));
    other.rows.iter_mut().enumerate().for_each(|(i, v)| v["entry_reference"] = json!(format!("ref-{}", i + 1)));
    assert_eq!(import(&c, "N26", &[other], Some(d("2026-03-09")), d("2026-03-12"), 4).unwrap(), Stored { known: 2, ..Default::default() });
    assert_eq!(sum(&c), -18.5);
    week(&c, &days[3..], "2026-03-09", "2026-03-12");
    assert_eq!(sum(&c), -17.5);
    // one it doesn't send any more stays
    assert_eq!(week(&c, &[], "2026-03-01", "2026-03-13"), Stored::default());
    assert_eq!(sum(&c), -17.5);
}

#[test]
fn the_same_fare_every_day_with_new_references() {
    // the files are three days behind the bank and end a month before it
    let c = crate::db::memory().unwrap();
    let all: Vec<Row> = (0..100).flat_map(|i| [(d("2026-01-05") + Days::new(i), -2.8, "Metro".to_string()), (d("2026-01-05") + Days::new(i), -100.0 - i as f64, "Shop".to_string())]).collect();
    n26(&c, "Main Account", &late(&all[..120], 3));
    let of = |rows: &[Row], tag: &str| {
        let mut a = answer("h1", "Main Account", rows);
        a.rows.iter_mut().enumerate().for_each(|(i, v)| v["entry_reference"] = json!(format!("{tag}{i}")));
        a
    };
    let today = all[199].0;
    let n = || c.query_row("SELECT COUNT(*) FROM bank_transactions", [], |r| r.get::<_, i64>(0)).unwrap();
    import(&c, "N26", &[of(&all, "a")], None, today, 1).unwrap();
    assert_eq!(n(), 200);
    import(&c, "N26", &[of(&all[176..], "b")], Some(all[176].0), today, 1).unwrap();
    assert_eq!(n(), 200);
    import(&c, "N26", &[of(&all, "c")], None, today, 1).unwrap();
    assert_eq!(n(), 200);
}

#[test]
fn the_bank_is_the_record_for_its_days() {
    // one to three tickets a day at the bank, the day's total in the file, and
    // an amount the file has without its fee
    let day = |i: usize| d("2026-02-01") + Days::new(i as u64);
    let tickets = [1, 2, 1, 0, 0, 2, 3, 1, 0, 0, 0, 0, 3, 2, 1, 3, 2, 0, 0, 3, 2, 1, 1, 0, 0, 0, 2];
    let mut bank = between(&shop("2026-01-01", 90, 0), "2026-01-01", "2026-03-31");
    let mut file = bank.clone();
    for (i, n) in tickets.iter().enumerate().filter(|x| *x.1 > 0) {
        bank.extend(vec![(day(i), -2.8, "Metro".to_string()); *n]);
        file.push((day(i), -2.8 * *n as f64, "Metro".into()));
    }
    bank.push((day(3), -50.6, "Hotel".into()));
    file.push((day(3), -50.0, "Hotel".into()));
    bank.sort_by_key(|r| r.0);
    file.sort_by_key(|r| r.0);
    let total = (bank.iter().map(|r| r.1).sum::<f64>() * 100.0).round() / 100.0;
    for bank_first in [false, true] {
        let c = crate::db::memory().unwrap();
        let steps: [&dyn Fn(); 2] = [&|| { n26(&c, "Main Account", &file); }, &|| { read(&c, "N26", &[answer("h1", "Main Account", &bank)]); }];
        steps[usize::from(bank_first)]();
        steps[usize::from(!bank_first)]();
        assert_eq!(sum(&c), total, "bank first: {bank_first}");
        assert_eq!(shown(&c).iter().filter(|r| r.2 == "Hotel").map(|r| r.1).collect::<Vec<_>>(), [-50.6]);
    }
}

#[test]
fn a_days_total_is_its_tickets_whatever_they_are_called() {
    // a week's export with more totals than payments, two days behind
    let day = |i: u64| d("2026-03-02") + Days::new(i);
    let mut bank = shop("2026-01-01", 180, 0);
    let mut file = between(&bank, "2026-03-02", "2026-03-08");
    for (i, n) in [2, 1, 3, 2, 1, 2].into_iter().enumerate() {
        bank.extend(vec![(day(i as u64), -2.8, "METRO 0123".to_string()); n]);
        file.push((day(i as u64), -2.8 * n as f64, "Metro".to_string()));
    }
    bank.sort_by_key(|r| r.0);
    file.sort_by_key(|r| r.0);
    for behind in [0, 2] {
        let c = crate::db::memory().unwrap();
        read(&c, "N26", &[answer("h1", "Main Account", &bank)]);
        n26(&c, "Main Account", &late(&file, behind));
        assert_eq!(sum(&c), total(&bank), "{behind} days behind");
        assert_eq!(shown(&c).iter().filter(|r| r.2 == "Metro").count(), 6);
    }
}

#[test]
fn a_file_goes_on_after_the_banks_last_day() {
    // access ended on the 20th; the files date a card payment two days later,
    // which is in the bank's last balance already
    let c = crate::db::memory().unwrap();
    let mut a = answer("h1", "Main Account", &list(&[("12-01", 500.0, "Employer"), ("12-10", -20.0, "Shop"), ("12-19", -30.0, "Books")]));
    a.balances[0].amount = 450.0;
    read(&c, "N26", &[a]);
    assert_eq!(balance(&c), 450.0);
    n26(&c, "Main Account", &list(&[("12-01", 500.0, "Employer"), ("12-12", -20.0, "Shop"), ("12-21", -30.0, "Books"), ("12-28", -10.0, "Cafe")]));
    assert_eq!((sum(&c), balance(&c)), (440.0, 440.0));
    // closed for good: nothing is in it, whatever a file dates later
    merge::close(&c, places::all(&c)["h1"].id, d("2026-12-21")).unwrap();
    assert_eq!(balance(&c), 0.0);
}

#[test]
fn days_the_bank_was_not_asked_about_are_the_files() {
    let c = crate::db::memory().unwrap();
    let all = shop("2026-01-01", 200, 0);
    // read in March, and not again until June
    import(&c, "N26", &[answer("h1", "Main Account", &between(&all, "2026-02-01", "2026-03-10"))], None, d("2026-03-10"), 1).unwrap();
    week(&c, &between(&all, "2026-06-01", "2026-07-20"), "2026-06-01", "2026-07-20");
    let missing = between(&all, "2026-01-01", "2026-01-31").len() + between(&all, "2026-03-11", "2026-05-31").len();
    // the gap is asked for again as long as the bank shows it
    let read_to = |today: &str| merge::read_to(&c, places::all(&c)["h1"].id, d(today) - Days::new(UNATTENDED_DAYS));
    assert_eq!((read_to("2026-06-01"), read_to("2026-07-20")), (Some(d("2026-03-10")), Some(d("2026-07-20"))));
    assert_eq!(n26(&c, "Main Account", &late(&all, 1)), missing);
    assert_eq!(ledgers(&c), of(&[("n26/Main Account", all.len() as i64)]));
}

#[test]
fn what_an_answer_leaves_out_is_known() {
    let today = d("2026-12-20");
    for off in 0..=95u64 {
        let read_to = today - Days::new(off);
        let from = first_day(Some(read_to), today) + Days::new(EDGE_DAYS);
        assert_eq!(skips(Some(read_to), from), off > 86, "not read for {off} days");
        // what did come of the days in between is kept
        let c = crate::db::memory().unwrap();
        let all: Vec<Row> = (0..120).rev().map(|i| (today - Days::new(i), -10.0 - i as f64, "Shop".into())).collect();
        let ask = |since: Option<NaiveDate>, to: NaiveDate| [answer("h1", "Main Account", &all.iter().filter(|r| since.is_none_or(|s| r.0 >= s) && r.0 <= to).cloned().collect::<Vec<_>>())];
        import(&c, "N26", &ask(None, read_to), None, read_to, 1).unwrap();
        import(&c, "N26", &ask(Some(first_day(Some(read_to), today)), today), Some(from), today, 2).unwrap();
        assert_eq!(ledgers(&c)[0].1, 120 - off.saturating_sub(90) as i64);
    }
}

#[test]
fn revolut_leaves_out_what_the_old_statement_has() {
    let old = NewBankTxn { source: "revolut_old_gbp".into(), account: String::new(), currency: "GBP".into(), txn_date: "2026-03-04".into(), amount: Some(-3.5), balance: None,
                           description: "Shop".into(), raw_hash: "o1".into(), source_file: "old.csv".into(), ingested_at: 1 };
    let mut gbp = answer("h1", "", &[]);
    gbp.account.currency = "GBP".into();
    gbp.balances.clear();
    gbp.rows = list(&[("03-04", -3.5, "Shop"), ("03-09", -3.5, "Shop")]).iter().map(|r| txn(r, "GBP", "")).collect();
    for bank_first in [false, true] {
        let c = crate::db::memory().unwrap();
        let steps: [&dyn Fn(); 2] = [&|| { merge::among_files(&c, "revolut_old_gbp", || crate::db::insert_bank_transactions(&c, &[old.clone()])).unwrap(); }, &|| { read(&c, "Revolut", &[gbp.clone()]); }];
        steps[usize::from(bank_first)]();
        steps[usize::from(!bank_first)]();
        assert_eq!(ledgers(&c), of(&[("revolut_new/GBP", 1), ("revolut_old_gbp/", 1)]), "bank first: {bank_first}");
    }
}

#[test]
fn what_was_set_by_hand_stays_with_its_payment() {
    let c = crate::db::memory().unwrap();
    let rows = list(&[("03-02", -3.5, "Bakery"), ("03-08", -20.0, "Books"), ("03-20", -7.0, "Shop")]);
    let set = || -> Vec<(String, String)> {
        let mut st = c.prepare("SELECT description, o.category FROM bank_transactions JOIN txn_overrides o USING (source, raw_hash) ORDER BY 1").unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get::<_, String>(1)?))).unwrap();
        rows.map(Result::unwrap).collect()
    };
    let by_hand = |who: &str, what: &str| c.execute("INSERT INTO txn_overrides(source, raw_hash, category, created_at) SELECT source, raw_hash, ?2, 1 FROM bank_transactions WHERE description=?1", [who, what]).unwrap();
    read(&c, "Monzo", &[answer("h1", "Giro", &rows)]);
    by_hand("Bakery", "Treats");
    by_hand("Shop", "Gifts");
    // a payment split over two categories keeps its parts wherever it goes
    crate::categories::ensure_split(&c).unwrap();
    let parts = r#"[{"amount":-1.0,"category":"Gifts","share":null,"note":null}]"#;
    c.execute("UPDATE txn_overrides SET split = ?1 WHERE category = 'Treats'", [parts]).unwrap();
    let split_of = |who: &str| -> Option<String> {
        c.query_row("SELECT o.split FROM bank_transactions JOIN txn_overrides o USING (source, raw_hash) WHERE description = ?", [who], |r| r.get(0)).unwrap()
    };
    // the file brings two of them, and the source its rows have
    monzo(&c, &late(&list(&[("03-02", -3.5, "The Bakery"), ("03-08", -20.0, "The Books")]), 1));
    let want = [("Shop".to_string(), "Gifts".to_string()), ("The Bakery".to_string(), "Treats".to_string())];
    assert_eq!(set(), want);
    let of_row: String = c.query_row("SELECT category FROM bank_transactions WHERE description='The Bakery'", [], |r| r.get(0)).unwrap();
    assert_eq!(of_row, "Treats");
    assert_eq!(split_of("The Bakery").as_deref(), Some(parts), "the parts went with it");
    assert_eq!(split_of("Shop"), None);
    // the bank has another reference for one
    let mut again = answer("h1", "Giro", &rows);
    again.rows.iter_mut().for_each(|v| v["entry_reference"] = json!("x"));
    read(&c, "Monzo", &[again]);
    assert_eq!(set(), want);
    assert_eq!(split_of("The Bakery").as_deref(), Some(parts));
}

#[test]
fn a_read_that_fails_leaves_nothing_behind() {
    let c = crate::db::memory().unwrap();
    let r: anyhow::Result<()> = crate::db::atomic(&c, || {
        read(&c, "N26", &[answer("h1", "Main Account", &shop("2026-01-01", 9, 0))]);
        anyhow::bail!("the disk is full")
    });
    assert!(r.is_err() && !crate::categories::has_table(&c, "bank_accounts"));
    assert_eq!(c.query_row("SELECT COUNT(*) FROM bank_transactions", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

// ---------- which ledger an account is ----------

fn rent() -> Vec<Row> {
    list(&[("01-02", 500.0, "Me"), ("01-05", -480.0, "Landlord"), ("02-02", 500.0, "Me"), ("02-05", -480.0, "Landlord"), ("03-02", 510.0, "Me")])
}

fn food() -> Vec<Row> {
    list(&[("01-02", 200.0, "Me"), ("01-09", -31.2, "Market"), ("02-02", 200.0, "Me"), ("02-11", -28.9, "Market")])
}

/// Both orders of an upload and a read end the same.
fn either_way(upload: impl Fn(&Connection), read: impl Fn(&Connection), want: &[(&str, i64)]) {
    for bank_first in [false, true] {
        let c = crate::db::memory().unwrap();
        if bank_first { read(&c) }
        upload(&c);
        if !bank_first { read(&c) }
        assert_eq!(ledgers(&c), of(want), "bank first: {bank_first}");
        upload(&c);
        read(&c);
        assert_eq!(ledgers(&c), of(want), "again, bank first: {bank_first}");
    }
}

#[test]
fn an_account_is_called_what_the_bank_calls_it() {
    // "Rent" is "Flat" now, and a new Space took the old name; the export is
    // from before
    let new = list(&[("03-15", 75.0, "Me")]);
    let got = [answer("h1", "Flat", &rent()), answer("h2", "food", &food()), answer("h3", "Rent", &new)];
    either_way(|c| { n26(c, "Rent", &rent()[..4]); n26(c, "Food", &food()[..3]); }, |c| { read(c, "N26", &got); },
               &[("n26/Flat", 5), ("n26/Rent", 1), ("n26/food", 4)]);
    // two that swapped their names
    let got = [answer("h1", "Food", &rent()), answer("h2", "Rent", &food())];
    either_way(|c| { n26(c, "Rent", &rent()); n26(c, "Food", &food()); }, |c| { read(c, "N26", &got); }, &[("n26/Food", 5), ("n26/Rent", 4)]);
    // renamed once more, with an export from each time: one account
    let c = crate::db::memory().unwrap();
    n26(&c, "Rent", &rent()[..3]);
    n26(&c, "Flat", &rent()[..4]);
    read(&c, "N26", &[answer("h1", "Flat", &rent())]);
    read(&c, "N26", &[answer("h1", "Home", &rent())]);
    assert_eq!(ledgers(&c), of(&[("n26/Home", 5)]));
    // a bank that says no name: the file's
    either_way(|c| { n26(c, "Holiday", &rent()); }, |c| { read(c, "N26", &[answer("h1", "", &rent())]); }, &[("n26/Holiday", 5)]);
}

#[test]
fn a_short_overlap_is_still_one_account() {
    // the last export ends three days after the bank's history begins, dated
    // two days later
    let pays: Vec<Row> = (0..180).flat_map(|i| (0..5).map(move |k| (d("2026-01-01") + Days::new(i), -(5.0 + (i * 5 + k) as f64 * 0.37), "Shop".to_string()))).collect();
    let c = crate::db::memory().unwrap();
    n26(&c, "Main Account", &between(&late(&pays, 2), "2026-01-01", "2026-04-03"));
    read(&c, "N26", &[answer("h1", "Main Account", &between(&pays, "2026-04-01", "2026-12-01"))]);
    assert_eq!(ledgers(&c), of(&[("n26/Main Account", 900)]));
    n26(&c, "Main Account", &late(&pays, 2));
    assert_eq!(ledgers(&c), of(&[("n26/Main Account", 900)]));
}

#[test]
fn another_account_of_the_same_name_is_the_files_own() {
    let mut other: Vec<Row> = (0..8).map(|i| (d("2026-01-03") + Days::new(7 * i), 3.0 + i as f64 * 1.13, "Gift".to_string())).collect();
    let bank = shop("2026-01-01", 90, 0);
    other[1] = (bank[5].0, bank[5].1, "One alike by chance".into());
    either_way(|c| { n26(c, "Rent", &other); }, |c| { read(c, "N26", &[answer("h1", "Rent", &bank)]); }, &[("n26/Rent", 45), ("n26/Rent (file)", 8)]);
    // too little to tell at first, and put right by the next export
    let c = crate::db::memory().unwrap();
    read(&c, "N26", &[answer("h1", "Rent", &bank)]);
    n26(&c, "Rent", &other[..2]);
    n26(&c, "Rent", &other);
    assert_eq!(ledgers(&c), of(&[("n26/Rent", 45), ("n26/Rent (file)", 8)]));
    // one that isn't called like any of the bank's
    n26(&c, "Old", &list(&[("01-07", 12.0, "Me"), ("01-20", -12.0, "Me")]));
    assert_eq!(ledgers(&c), of(&[("n26/Old", 2), ("n26/Rent", 45), ("n26/Rent (file)", 8)]));
}

#[test]
fn a_bank_whose_files_a_format_reads_has_one_source() {
    // by its payments, whatever it is called
    for bank in ["Monzo", "Some Other Name"] {
        let got = [answer("h1", "Giro", &rent()), answer("h2", "Savings", &food())];
        either_way(|c| { monzo(c, &rent()[..4]); }, |c| { read(c, bank, &got); }, &[("monzo/Giro", 5), ("monzo/Savings", 4)]);
    }
    // older files of a bank with one account, before anything it shows
    either_way(|c| { monzo(c, &rent()[..2]); }, |c| { read(c, "Monzo", &[answer("h1", "Giro", &rent()[3..])]); }, &[("monzo/Giro", 4)]);
    // with two it can't be told whose they are, until a longer export
    let year = shop("2026-01-01", 340, 0);
    let c = crate::db::memory().unwrap();
    monzo(&c, &between(&year, "2026-01-01", "2026-03-31"));
    read(&c, "Monzo", &[answer("h1", "Giro", &between(&year, "2026-07-01", "2026-12-20")), answer("h2", "Pot", &[])]);
    assert_eq!(ledgers(&c), of(&[("monzo/", 45), ("monzo/Giro", 79), ("monzo/Pot", 0)]));
    monzo(&c, &year);
    assert_eq!(ledgers(&c), of(&[("monzo/Giro", 170), ("monzo/Pot", 0)]));
}

#[test]
fn a_file_may_have_two_accounts_as_one() {
    // one's own and a joint one: Monzo's exports name neither, Revolut's call
    // both by the currency
    let revolut = |c: &Connection, rows: &[Row]| load(c, &crate::sources::spec("revolut_new").unwrap(), filed("EUR", "EUR", rows));
    for (bank, upload, joint_days) in [("Monzo", &monzo as &dyn Fn(&Connection, &[Row]) -> usize, 60), ("Monzo", &monzo, 120), ("Revolut", &revolut, 60), ("Revolut", &revolut, 120)] {
        let (mine, joint) = (shop("2026-01-01", 90, 0), shop("2026-01-02", joint_days, 200));
        let both = total(&[mine.clone(), joint.clone()].concat());
        for bank_first in [false, true] {
            // only one is ticked: the other's payments stay, and are told
            let c = crate::db::memory().unwrap();
            let files = || { upload(&c, &late(&mine, 1)); upload(&c, &late(&joint, 1)); };
            if !bank_first { files() }
            let got = read(&c, bank, &[answer("h1", "Giro", &mine)]);
            if bank_first { files() }
            assert_eq!((sum(&c), ledgers(&c).len()), (both, 1), "{bank}, bank first: {bank_first}");
            assert!(bank_first || got.strays.values().sum::<usize>() >= joint.len() - 5, "{:?}", got.strays);
            // both: each payment is where its bank has it
            let got = read(&c, bank, &[answer("h1", "Giro", &mine), answer("h2", "Joint", &joint)]);
            assert_eq!((sum(&c), got.strays.len()), (both, 0), "{bank}, both, bank first: {bank_first}");
            assert_eq!(ledgers(&c).iter().map(|l| l.1).collect::<Vec<_>>(), [45, joint.len() as i64]);
        }
    }
}

#[test]
fn an_account_that_is_much_like_another_is_not_it() {
    // two Spaces with the same monthly rule, one closed before the bank was read
    let monthly = |n: u32| (0..n).map(|i| (NaiveDate::from_ymd_opt(2025 + i as i32 / 12, i % 12 + 1, 1).unwrap(), 50.0, "Me".to_string()));
    let own = |start: u64, who: &str| (0..8u64).map(|i| (d("2025-01-10") + Days::new(start + i * 37), -(21.0 + (start * 3 + i) as f64 * 1.37), who.to_string())).collect::<Vec<_>>();
    let car: Vec<Row> = monthly(23).chain(own(5, "Garage")).collect();
    let holiday: Vec<Row> = monthly(20).chain(own(11, "Hotel")).collect();
    either_way(|c| { n26(c, "Car", &car); n26(c, "Holiday", &holiday); }, |c| { read(c, "N26", &[answer("h1", "Car", &car)]); }, &[("n26/Car", 31), ("n26/Holiday", 28)]);
}

#[test]
fn another_banks_files_stay_another_banks() {
    let old = list(&[("01-02", 500.0, "Me"), ("01-05", -480.0, "Landlord"), ("01-12", 500.0, "Me"), ("01-17", -9.99, "Shop")]);
    let new = list(&[("02-02", 1000.0, "Employer"), ("02-09", -20.0, "Shop"), ("03-02", 1000.0, "Employer")]);
    // files that name no account, and a bank with one: no day in common
    either_way(|c| { monzo(c, &old); }, |c| { read(c, "Some Bank", &[answer("h1", "Giro", &new)]); }, &[("bank_some_bank/Giro", 3), ("monzo/", 4)]);
    // nor by an account's name, nor by one payment alike
    let got = [answer("h1", "Savings", &list(&[("01-16", -9.99, "Shop"), ("02-02", 10.0, "Me")])), answer("h2", "Giro", &new)];
    either_way(|c| { load(c, of_format("barclays_uk"), filed("Savings", "EUR", &old)); }, |c| { read(c, "Some Bank", &got); },
               &[("bank_some_bank/Giro", 3), ("bank_some_bank/Savings", 2), ("barclays_uk/Savings", 4)]);
}

#[test]
fn a_second_currency_is_a_ledger_beside_it() {
    let (eur, usd) = (shop("2026-01-01", 40, 0), shop("2026-01-02", 40, 100));
    let mut a = answer("h1", "Giro", &eur);
    a.rows.extend(usd.iter().map(|r| txn(r, "USD", "")));
    a.rows.push(txn(&list(&[("01-11", -7.0, "Pub")])[0], "GBP", ""));
    a.balances.push(Balance { currency: "USD".into(), amount: 41.0, day: None });
    let c = crate::db::memory().unwrap();
    read(&c, "ING", &[a.clone()]);
    let got: Vec<(String, f64)> = merge::anchors(&c).into_iter().map(|b| (format!("{} {}", b.account, b.currency), b.balance)).collect();
    assert_eq!(got, [("Giro EUR".into(), 100.0), ("Giro GBP GBP".into(), 0.0), ("Giro USD USD".into(), 41.0)], "it holds no pounds");
    // the file has both, under its own name or none
    for name in ["", "Current"] {
        either_way(|c| { load(c, of_format("monzo"), [filed(name, "EUR", &eur), filed(name, "USD", &usd)].concat()); }, |c| { read(c, "Monzo", &[a.clone()]); },
                   &[("monzo/Giro", 20), ("monzo/Giro GBP", 1), ("monzo/Giro USD", 20)]);
    }
    // a real account that is called like it
    let mut b = answer("h2", "Giro USD", &[]);
    b.account.currency = "USD".into();
    b.balances.clear();
    b.rows = usd[..3].iter().map(|r| txn(r, "USD", "")).collect();
    let c = crate::db::memory().unwrap();
    read(&c, "ING", &[a, b]);
    assert_eq!(ledgers(&c), of(&[("bank_ing/Giro", 20), ("bank_ing/Giro GBP", 1), ("bank_ing/Giro USD", 3), ("bank_ing/Giro USD 2", 20)]));
}

#[test]
fn two_accounts_of_one_name_have_two_ledgers() {
    let c = crate::db::memory().unwrap();
    let got = ["1", "2", "3"].map(|h| answer(h, "", &[]));
    read(&c, "ING", &got);
    assert_eq!(ledgers(&c), of(&[("bank_ing/Giro", 0), ("bank_ing/Giro 1234", 0), ("bank_ing/Giro 3", 0)]));
    assert_eq!(merge::read_to(&c, places::all(&c)["1"].id, d("2026-10-01")), Some(d("2026-12-20")));
}

#[test]
fn a_file_of_an_account_the_bank_tells_no_payments_of() {
    // its balance, and nothing of what happened in it
    either_way(|c| { n26(c, "Savings", &rent()); }, |c| { read(c, "N26", &[answer("h1", "Savings", &[])]); }, &[("n26/Savings", 5)]);
}

#[test]
fn a_move_to_ones_own_account_is_no_spending() {
    let c = crate::db::memory().unwrap();
    let of = |who: &str| -> String { c.query_row("SELECT category FROM bank_transactions WHERE description=?", [who], |r| r.get(0)).unwrap() };
    // the other account has no rows at all: its name is enough
    let main = answer("h1", "Main Account", &list(&[("06-08", -44.47, "Holidays"), ("06-09", -3.5, "Holidays Kiosk")]));
    read(&c, "N26", &[main, answer("h2", "Holidays", &[])]);
    assert_eq!((of("Holidays").as_str(), of("Holidays Kiosk").as_str()), ("Internal transfer", crate::categorize::UNCATEGORIZED));
    // the same name on another bank's rows says nothing
    c.execute("INSERT INTO bank_transactions(source, account, currency, txn_date, amount, description, raw_hash, source_file, ingested_at)
               VALUES('hsbc', '', 'HKD', '2026-06-08', -9, 'HOLIDAYS', 'x', 'f', 0)", []).unwrap();
    crate::categorize::categorize_all(&c).unwrap();
    assert_eq!((of("Holidays").as_str(), of("HOLIDAYS").as_str()), ("Internal transfer", crate::categorize::UNCATEGORIZED));
    // the owner's own rule goes first
    c.execute("INSERT INTO category_rules(priority, pattern, category, is_transfer) VALUES(1, '=holidays', 'Travel', 0)", []).unwrap();
    crate::categorize::recategorize(&c).unwrap();
    assert_eq!(of("Holidays"), "Travel");
}
