//! The whole way through a made-up bank: key, approval, history, daily read.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use anser_core::banklink::Status;
use anser_engine::bankfeed::{self, api, banks, connect, connected, due, end_all, finish, put_key, read_first, remove_key, state, status, sync};
use anser_engine::tenant::Tenant;
use anser_engine::views::{self, Ctx, Offline};
use anser_engine::sources::format::{self, FormatDef};
use anser_engine::{config, db, export, fetch};
use anyhow::Result;
use chrono::{Days, NaiveDate};
use serde_json::{json, Value};

/// Made for these tests with openssl: it opens nothing.
const KEY: &str = include_str!("fixtures/bank_test_key.pem");
const DAY_MS: i64 = 86_400_000;

fn now_ms() -> i64 {
    db::now_ms()
}

/// Answers by path, and remembers what it was asked.
struct Fake {
    answers: Mutex<Vec<(String, VecDeque<(u16, Value)>)>>,
    asked: Mutex<Vec<String>>,
    /// the `state` of the last approval asked for
    state: Mutex<String>,
}

impl Fake {
    /// The answer to every "METHOD path-prefix"; several are given in turn,
    /// the last again and again.
    fn say(&self, what: &str, answers: Vec<(u16, Value)>) {
        let mut a = self.answers.lock().unwrap();
        a.retain(|(k, _)| k != what);
        a.push((what.into(), answers.into()));
        a.sort_by_key(|(k, _)| std::cmp::Reverse(k.len()));
    }

    fn asked(&self, what: &str) -> usize {
        self.asked.lock().unwrap().iter().filter(|a| a.starts_with(what)).count()
    }
}

impl api::Transport for Fake {
    fn send(&self, method: &str, path: &str, body: Option<&Value>, token: &str) -> Result<(u16, Value)> {
        assert_eq!(token.split('.').count(), 3);
        if path == "/auth" {
            let b = body.unwrap();
            assert_eq!(b["access"], json!({"balances": true, "transactions": true, "valid_until": b["access"]["valid_until"]}));
            *self.state.lock().unwrap() = b["state"].as_str().unwrap().to_string();
        }
        let what = format!("{method} {path}");
        self.asked.lock().unwrap().push(what.clone());
        let mut a = self.answers.lock().unwrap();
        let hit = a.iter_mut().find(|(k, _)| what.starts_with(k.as_str())).map(|(_, v)| if v.len() > 1 { v.pop_front().unwrap() } else { v[0].clone() });
        Ok(hit.unwrap_or((404, json!({"error": "ACCOUNT_DOES_NOT_EXIST"}))))
    }
}

fn txn(day: NaiveDate, amount: f64, who: &str) -> Value {
    let side = if amount < 0.0 { ("DBIT", "creditor") } else { ("CRDT", "debtor") };
    json!({"status": "BOOK", "booking_date": day.to_string(), "credit_debit_indicator": side.0, side.1: {"name": who},
           "transaction_amount": {"amount": format!("{:.2}", amount.abs()), "currency": "EUR"}, "remittance_information": []})
}

fn balance(x: f64) -> Value {
    json!({"balances": [{"balance_type": "CLBD", "balance_amount": {"amount": x.to_string(), "currency": "EUR"}}]})
}

const APP: &str = "0a1b2c3d-1111-2222-3333-444455556666";

/// A tree of its own, and "Example Bank" with one account. One test at a time:
/// the made-up bank answers for the whole process.
fn scene(uid: i64) -> (Tenant, Arc<Fake>, std::sync::MutexGuard<'static, ()>) {
    static ONE: Mutex<()> = Mutex::new(());
    let one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let home = std::env::temp_dir().join(format!("anser-bankfeed-{}", std::process::id()));
    std::env::set_var("ANSER_HOME", &home);
    let t = Tenant::user_at(uid, &home.join("users").join(uid.to_string()));
    let _ = std::fs::remove_dir_all(&t.home);
    std::fs::create_dir_all(&t.data_dir).unwrap();
    let f = Arc::new(Fake { answers: Mutex::default(), asked: Mutex::default(), state: Mutex::default() });
    f.say("GET /application", vec![(200, json!({"name": "Anser", "active": false, "redirect_urls": []})),
                                   (200, json!({"name": "Anser", "active": true, "redirect_urls": ["https://pi.example/api/bank/callback"]}))]);
    f.say("GET /aspsps", vec![(200, json!({"aspsps": [{"name": "Example Bank", "country": "DE", "maximum_consent_validity": 15552000}]}))]);
    f.say("POST /auth", vec![(200, json!({"url": "https://bank.example/approve"}))]);
    f.say("POST /sessions", vec![(200, json!({"session_id": "s1", "aspsp": {"name": "Example Bank", "country": "DE"},
        "access": {"valid_until": (chrono::Utc::now() + chrono::Duration::days(180)).to_rfc3339()},
        "accounts": [{"uid": "u1", "identification_hash": "h1", "details": "Girokonto", "currency": "EUR", "name": "Alex Example"}]}))]);
    f.say("DELETE /sessions/", vec![(200, json!({}))]);
    api::set_transport(Some(f.clone()));
    (t, f, one)
}

#[test]
fn from_the_key_to_the_daily_read() {
    let (t, bank, _one) = scene(41);
    t.enter(|| {
        let conn = db::connect(&config::db_path()).unwrap();
        let today = config::utc_today();
        let ago = |n: u64| today - Days::new(n);
        let log = |_: &str| {};
        assert_eq!(status(Some(&conn)), Status::default());

        // a key it doesn't take isn't kept
        bank.say("GET /application", vec![(401, json!({"message": "nope"}))]);
        assert_eq!(put_key(APP, KEY).unwrap_err().to_string(), "Enable Banking doesn't accept this key.");
        assert!(status(Some(&conn)).key.is_none());
        let app = |active: bool| (200, json!({"name": "Anser", "active": active, "redirect_urls": ["https://pi.example/api/bank/callback"]}));
        bank.say("GET /application", vec![app(false), app(true)]);
        put_key(APP, KEY).unwrap();
        let k = status(Some(&conn)).key.unwrap();
        assert_eq!((k.hint.as_str(), k.active), ("…6666", false));
        state::update(|s| s.app.as_mut().unwrap().checked_ms = 0).unwrap();
        assert!(status(Some(&conn)).key.unwrap().active, "linked there meanwhile");

        // an approval that comes back refused, then one that works
        assert_eq!(banks("DE").unwrap()[0].days, 180);
        assert!(banks("US").is_err());
        assert!(connect("Another Bank", "DE", "https://pi.example/api/bank/callback").is_err());
        assert_eq!(connect("Example Bank", "DE", "https://other.example/x").unwrap(), "https://bank.example/approve", "the registered address is used");
        assert_eq!(status(Some(&conn)).waiting.unwrap().bank, "Example Bank");
        let back = |more: &str| format!("https://pi.example/api/bank/callback?state={}&{more}", bank.state.lock().unwrap());
        assert!(finish("https://pi.example/api/bank/callback?state=guess&code=c", None).is_err());
        assert!(finish(&back("code=c"), Some(7)).is_err(), "someone else's");
        assert!(finish(&back("error=access_denied"), None).is_err());
        assert_eq!(status(Some(&conn)).waiting.unwrap().error.as_deref(), Some("You didn't approve it at the bank."));
        connect("Example Bank", "DE", "https://pi.example/api/bank/callback").unwrap();
        let address = back("code=a%2Bb");
        let c = finish(&address, Some(41)).unwrap();
        assert!(finish(&address, Some(41)).is_err(), "once only");
        let s = status(Some(&conn));
        assert!(s.waiting.is_none() && s.links[0].importing && s.links[0].source == "bank_example_bank");
        assert!(connected() && due(now_ms()), "the first read is due");

        // the history: two years at once, what is older by date
        bank.say("GET /accounts/u1/transactions?strategy", vec![
            (200, json!({"transactions": [txn(ago(3), -20.0, "Shop"), txn(ago(5), 100.0, "Employer")], "continuation_key": "k 1"})),
            (200, json!({"transactions": [txn(ago(700), -5.0, "Shop")]}))]);
        bank.say("GET /accounts/u1/transactions?date_from=2018", vec![(200, json!({"transactions": [txn(ago(900), 50.0, "Employer"), txn(ago(700), -5.0, "Shop")]}))]);
        bank.say("GET /accounts/u1/balances", vec![(200, balance(500.0))]);
        let ledger = || Ok((db::connect(&config::db_path())?, ()));
        read_first(&c.link, ledger, &log).unwrap();
        read_first(&c.link, ledger, &log).unwrap();
        assert_eq!(bank.asked("GET /accounts/u1/transactions?strategy"), 2, "one read, two pages");
        assert_eq!(bank.asked(&format!("GET /accounts/u1/transactions?date_from=2018-01-01&date_to={}", ago(700))), 1, "up to where the first ends");
        assert!(bank.asked("GET /accounts/u1/transactions?strategy=longest&continuation_key=k+1") == 1);
        let s = status(Some(&conn));
        let a = &s.links[0].accounts[0];
        assert_eq!((a.name.as_str(), a.rows, a.balance), ("Girokonto", 4, Some(500.0)));
        assert!(!s.links[0].importing && s.links[0].last_ok_ms.is_some() && s.links[0].error.is_none());
        assert_eq!(a.first, Some(ago(900).to_string()));

        // the ledger holds what the bank says, its rows how it got there
        let ctx = Ctx::new(&conn, &Offline);
        let bal = views::sheet::monthly_balance(&ctx.ledgers()[0], "cumsum");
        assert_eq!((bal[0].1, bal.last().unwrap().1), (Some(425.0), Some(500.0)));
        assert_eq!(views::source_label("bank_example_bank", "Girokonto"), "Example Bank · Girokonto");

        // the next day: only the last weeks, and one more payment
        let link = s.links[0].id.clone();
        assert!(!due(now_ms()));
        state::update_link(&link, |l| l.reads = vec![now_ms() - DAY_MS]).unwrap();
        assert!(due(now_ms()));
        bank.say("GET /accounts/u1/transactions?date_from=20", vec![(200, json!({"transactions": [txn(ago(0), -1.5, "Kiosk"), txn(ago(3), -20.0, "Shop"), txn(ago(5), 100.0, "Employer")]}))]);
        bank.say("GET /accounts/u1/balances", vec![(200, balance(498.5))]);
        sync(&conn, false, &log).unwrap();
        assert_eq!(bank.asked(&format!("GET /accounts/u1/transactions?date_from={}", ago(14))), 1);
        assert_eq!(status(Some(&conn)).links[0].accounts[0].rows, 5);
        let h = bankfeed::health(&conn, "bank_example_bank", now_ms()).unwrap();
        assert!(h.linked && h.problem.is_none() && h.last_ok_ms.is_some() && h.until_ms.is_some());
        // what the app is sent says so too, though no row moves with it
        let sent = || -> Value {
            let b: Value = serde_json::from_slice(&export::bundle_bytes(&Ctx::new(&conn, &Offline), &json!({}))).unwrap();
            b["capabilities"]["sources"].as_array().unwrap().iter().find(|s| s["key"] == "bank_example_bank").unwrap().clone()
        };
        assert_eq!((&sent()["linked"], &sent()["access_until"], sent().get("problem")), (&json!(true), &json!(h.until_ms), None));
        assert_eq!(bankfeed::health(&conn, "n26", now_ms()), None);

        // only an exchange or a broker is asked what it holds now
        let sweep = fetch::live::sweep(std::time::Duration::from_secs(5));
        assert!(sweep.ok && sweep.balances.is_empty() && fetch::connected() == ["banks"]);

        // an older ledger was put back: the days since it are asked for again
        let set = |day: NaiveDate| conn.execute("UPDATE bank_days SET last=?", [day.to_string()]).unwrap();
        set(ago(30));
        state::update_link(&link, |l| l.reads = vec![]).unwrap();
        sync(&conn, true, &log).unwrap();
        assert_eq!(bank.asked(&format!("GET /accounts/u1/transactions?date_from={}", ago(44))), 1);
        assert_eq!(status(Some(&conn)).links[0].accounts[0].rows, 5);
        assert_eq!(status(Some(&conn)).links[0].notice, None);
        // one from before the bank shows anything: said, not passed over
        set(ago(120));
        state::update_link(&link, |l| l.reads = vec![]).unwrap();
        sync(&conn, true, &log).unwrap();
        assert!(status(Some(&conn)).links[0].notice.as_deref().unwrap().contains(&format!("before {}", ago(85).format("%-d %B %Y"))));

        // no list isn't an empty one
        bank.say("GET /accounts/u1/transactions?date_from=20", vec![(200, json!({}))]);
        assert!(sync(&conn, true, &log).is_err());
        assert!(status(Some(&conn)).links[0].error.as_deref().unwrap().contains("no list"));

        // too many requests: it waits, and the rows stay
        bank.say("GET /accounts/u1/transactions?date_from=20", vec![(429, json!({"error": "ASPSP_RATE_LIMIT_EXCEEDED"}))]);
        assert!(sync(&conn, true, &log).is_err());
        let l = &status(Some(&conn)).links[0];
        assert!(l.error.as_deref().unwrap().contains("no more requests") && !l.ended);
        assert!(!state::load().links[0].may_read(now_ms()));
        assert_eq!(bankfeed::health(&conn, "bank_example_bank", now_ms()).unwrap().problem, None, "a failed read is not trouble yet");
        assert!(bankfeed::health(&conn, "bank_example_bank", now_ms() + 3 * DAY_MS).unwrap().problem.unwrap().contains("no more requests"));

        // ended at the bank: said on the link, not a failed sync
        state::update_link(&link, |l| (l.wait_until_ms, l.reads) = (0, vec![])).unwrap();
        bank.say("GET /accounts/u1/transactions?date_from=20", vec![(401, json!({"error": "REVOKED_SESSION"}))]);
        sync(&conn, false, &log).unwrap();
        assert!(status(Some(&conn)).links[0].ended && !connected());
        let h = bankfeed::health(&conn, "bank_example_bank", now_ms()).unwrap();
        assert!(!h.linked && h.until_ms.is_none() && h.problem.unwrap().contains("renew it"));
        assert!(sent()["linked"] == false && sent()["problem"].as_str().unwrap().contains("renew it"));

        // approved again: the same ledger goes on, one connection
        connect("Example Bank", "DE", "https://pi.example/api/bank/callback").unwrap();
        finish(&back("code=c"), None).unwrap();
        let s = status(Some(&conn));
        assert_eq!((s.links.len(), s.links[0].accounts[0].name.as_str(), s.links[0].accounts[0].rows), (1, "Girokonto", 5));
        assert_eq!(s.links[0].notice, None, "a new approval reads it all");

        let h = bankfeed::health(&conn, "bank_example_bank", now_ms()).unwrap();
        assert!(h.linked && h.last_ok_ms.is_none() && h.problem.is_none(), "not read since");
        remove_key().unwrap();
        assert_eq!(bank.asked("DELETE /sessions/s1"), 1);
        assert_eq!(status(Some(&conn)), Status::default());
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM bank_transactions", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 5, "the rows stay");
    });
    let _ = std::fs::remove_dir_all(&t.home);
}

/// "Example Bank" with two accounts, approved and not read yet.
fn two_accounts(bank: &Fake) -> String {
    put_key(APP, KEY).unwrap();
    approve(bank, &["Girokonto", "Garden"])
}

fn approve(bank: &Fake, names: &[&str]) -> String {
    let accounts: Vec<Value> = names.iter().map(|n| json!({"uid": format!("u-{n}"), "identification_hash": format!("h-{n}"), "details": n, "currency": "EUR"})).collect();
    bank.say("POST /sessions", vec![(200, json!({"session_id": format!("s-{}", names.len()), "aspsp": {"name": "Example Bank", "country": "DE"},
        "access": {"valid_until": (chrono::Utc::now() + chrono::Duration::days(180)).to_rfc3339()}, "accounts": accounts}))]);
    connect("Example Bank", "DE", "https://pi.example/api/bank/callback").unwrap();
    let address = format!("?state={}&code=c", bank.state.lock().unwrap());
    finish(&address, None).unwrap().link
}

fn active(bank: &Fake) {
    bank.say("GET /application", vec![(200, json!({"name": "Anser", "active": true, "redirect_urls": []}))]);
}

#[test]
fn an_account_nobody_used_for_years_keeps_its_history() {
    let (t, bank, _one) = scene(47);
    t.enter(|| {
        let conn = db::connect(&config::db_path()).unwrap();
        let ago = |n: u64| config::utc_today() - Days::new(n);
        active(&bank);
        let link = two_accounts(&bank);
        bank.say("GET /accounts/u-Girokonto/transactions?strategy", vec![(200, json!({"transactions": [txn(ago(9), 100.0, "Employer")]}))]);
        bank.say("GET /accounts/u-Garden/transactions?strategy", vec![(200, json!({"transactions": []}))]);
        bank.say("GET /accounts/u-Girokonto/transactions?date_from=2018", vec![(422, json!({"error": "WRONG_TRANSACTIONS_PERIOD"}))]);
        bank.say("GET /accounts/u-Garden/transactions?date_from=2018", vec![(200, json!({"transactions": [txn(ago(890), -50.0, "Me"), txn(ago(900), 90.0, "Me")]}))]);
        bank.say("GET /accounts/u-Girokonto/balances", vec![(200, balance(100.0))]);
        bank.say("GET /accounts/u-Garden/balances", vec![(200, balance(40.0))]);
        read_first(&link, || Ok((db::connect(&config::db_path())?, ())), &|_: &str| {}).unwrap();
        assert_eq!(bank.asked(&format!("GET /accounts/u-Garden/transactions?date_from=2018-01-01&date_to={}", ago(730))), 1);
        let l = &status(Some(&conn)).links[0];
        assert_eq!((l.accounts.iter().map(|a| a.rows).collect::<Vec<_>>(), l.notice.as_deref()), (vec![1, 2], None));
        assert_eq!((l.accounts[1].first.clone(), l.accounts[1].balance), (Some(ago(900).to_string()), Some(40.0)));
    });
    let _ = std::fs::remove_dir_all(&t.home);
}

#[test]
fn an_account_that_is_no_more_is_empty() {
    let (t, bank, _one) = scene(42);
    t.enter(|| {
        let conn = db::connect(&config::db_path()).unwrap();
        let ago = |n: u64| config::utc_today() - Days::new(n);
        let log = |_: &str| {};
        active(&bank);
        let link = two_accounts(&bank);
        // the older rows don't come: what did is kept, and the rest is said
        bank.say("GET /accounts/u-Girokonto/transactions?strategy", vec![(200, json!({"transactions": [txn(ago(9), 100.0, "Employer")]}))]);
        bank.say("GET /accounts/u-Garden/transactions?strategy", vec![(200, json!({"transactions": [txn(ago(40), 650.0, "Me")]}))]);
        bank.say("GET /accounts/u-Girokonto/transactions?date_from=2018", vec![(408, json!({"error": "ASPSP_TIMEOUT"}))]);
        bank.say("GET /accounts/u-Garden/transactions?date_from=2018", vec![(422, json!({"error": "WRONG_TRANSACTIONS_PERIOD"}))]);
        bank.say("GET /accounts/u-Girokonto/balances", vec![(200, balance(100.0))]);
        bank.say("GET /accounts/u-Garden/balances", vec![(200, balance(650.0))]);
        read_first(&link, || Ok((db::connect(&config::db_path())?, ())), &log).unwrap();
        assert_eq!((bank.asked("GET /accounts/u-Girokonto/transactions?date_from=2018"), bank.asked("GET /accounts/u-Garden/transactions?date_from=2018")), (2, 1));
        let l = &status(Some(&conn)).links[0];
        assert!(!l.importing && l.notice.as_deref().unwrap().contains(&format!("before {}", ago(9).format("%-d %B %Y"))), "{l:?}");
        assert_eq!(l.accounts.iter().map(|a| a.rows).collect::<Vec<_>>(), [1, 1]);
        state::update_link(&link, |l| l.notices.clear()).unwrap();

        // the bank stops showing one: a day later it still does, it is gone
        bank.say("GET /accounts/u-Girokonto/transactions?date_from=20", vec![(200, json!({"transactions": []}))]);
        let garden = || -> f64 {
            let ctx = Ctx::new(&conn, &Offline);
            let l = ctx.ledgers().iter().find(|l| l.account == "Garden").unwrap().clone();
            let months = views::sheet::monthly_balance(&l, "cumsum");
            assert_eq!(months[0].1, Some(650.0), "it was there before");
            months.last().unwrap().1.unwrap()
        };
        let again = || {
            state::update_link(&link, |l| l.reads = vec![]).unwrap();
            sync(&conn, true, &log).unwrap();
            status(Some(&conn)).links[0].clone()
        };
        let l = again();
        assert_eq!((l.accounts.len(), l.notice, garden()), (2, None, 650.0));
        state::update_link(&link, |l| l.accounts[1].gone_ms = Some(now_ms() - DAY_MS)).unwrap();
        let l = again();
        assert!(l.accounts.len() == 1 && l.notice.unwrap().contains("“Garden”"));
        assert_eq!(garden(), 0.0);
        let asked = bank.asked("GET /accounts/u-Garden");
        again();
        assert_eq!(bank.asked("GET /accounts/u-Garden"), asked, "not asked for again");
        // all of them refused is the approval's trouble
        bank.say("GET /accounts/u-Girokonto/transactions?date_from=20", vec![(403, json!({"error": "ASPSP_ACCOUNT_NOT_ACCESSIBLE"}))]);
        state::update_link(&link, |l| l.reads = vec![]).unwrap();
        assert!(sync(&conn, true, &log).is_err() && state::load().links[0].accounts[0].gone_ms.is_none());

        // approved again without one that was still read: said
        let link = approve(&bank, &["Garden"]);
        let l = &status(Some(&conn)).links[0];
        assert!(l.id == link && l.notice.as_deref().unwrap().contains("“Girokonto”"), "{l:?}");
        // it is back
        read_first(&link, || Ok((db::connect(&config::db_path())?, ())), &log).unwrap();
        assert_eq!(garden(), 650.0);
    });
    let _ = std::fs::remove_dir_all(&t.home);
}

#[test]
fn payments_the_bank_does_not_have_are_told() {
    let (t, bank, _one) = scene(45);
    t.enter(|| {
        let conn = db::connect(&config::db_path()).unwrap();
        let ago = |n: u64| config::utc_today() - Days::new(n);
        active(&bank);
        // an export of two accounts, of which one is ticked
        let mine: Vec<(u64, f64)> = (0..20).map(|i| (60 - 2 * i, -10.0 - i as f64)).collect();
        let joint: Vec<(u64, f64)> = (0..4).map(|i| (45 - 3 * i, -80.5 - i as f64)).collect();
        let filed = |x: &(u64, f64)| db::NewBankTxn { source: "monzo".into(), account: String::new(), currency: "EUR".into(), txn_date: ago(x.0).to_string(), amount: Some(x.1), balance: None,
                                                      description: "Shop".into(), raw_hash: format!("{x:?}"), source_file: "a.csv".into(), ingested_at: 1 };
        db::insert_bank_transactions(&conn, &mine.iter().chain(&joint).map(filed).collect::<Vec<_>>()).unwrap();
        put_key(APP, KEY).unwrap();
        let link = approve(&bank, &["Girokonto"]);
        bank.say("GET /accounts/u-Girokonto/transactions?strategy", vec![(200, json!({"transactions": mine.iter().rev().map(|x| txn(ago(x.0), x.1, "Shop")).collect::<Vec<_>>()}))]);
        bank.say("GET /accounts/u-Girokonto/transactions?date_from=2018", vec![(422, json!({"error": "WRONG_TRANSACTIONS_PERIOD"}))]);
        read_first(&link, || Ok((db::connect(&config::db_path())?, ())), &|_: &str| {}).unwrap();
        let l = &status(Some(&conn)).links[0];
        assert_eq!((l.source.as_str(), l.accounts[0].rows), ("monzo", 24));
        assert!(l.notice.as_deref().unwrap().starts_with("“Girokonto” has 4 payments from your files that the bank doesn't show."), "{l:?}");
    });
    let _ = std::fs::remove_dir_all(&t.home);
}

#[test]
fn an_approval_ends_with_what_asked_for_it() {
    let (t, bank, _one) = scene(43);
    t.enter(|| {
        active(&bank);
        two_accounts(&bank);
        // another application's key: the old one ends its session first
        put_key("9a1b2c3d-1111-2222-3333-444455556666", KEY).unwrap();
        assert_eq!(bank.asked("DELETE /sessions/s-2"), 1);
        assert!(state::load().links[0].ended);
        // the user goes: nothing open is taken any more
        connect("Example Bank", "DE", "https://pi.example/api/bank/callback").unwrap();
        end_all();
        let address = format!("?state={}&code=c", bank.state.lock().unwrap());
        assert!(finish(&address, None).is_err());
        assert_eq!(status(None).links.len(), 1, "without a ledger too");
    });
    let _ = std::fs::remove_dir_all(&t.home);
}

#[test]
fn a_bank_is_called_what_its_owner_calls_it() {
    let (t, _bank, _one) = scene(44);
    // two people, two names that make the same key
    let other = Tenant::user_at(45, &t.home.with_file_name("45"));
    for (who, name) in [(&t, "Example Bank"), (&other, "EXAMPLE bank"), (&t, "Example Bank")] {
        who.enter(|| {
            state::update(|s| s.labels.insert("bank_example_bank".into(), name.into())).unwrap();
            assert_eq!(views::source_label("bank_example_bank", "Girokonto"), format!("{name} · Girokonto"));
        });
    }
    t.enter(|| {
        // a file format called like a bank's source is not a bank: listed once
        let def = "id = \"bank_acme\"\nlabel = \"Acme\"\ninstitution = \"Acme\"\ncountry = \"NL\"\nkind = \"bank\"\ncurrency = \"EUR\"\n\
                   [detect]\ncolumns = [\"Day\", \"What\", \"Sum\"]\n[columns]\ndate = \"Day\"\namount = \"Sum\"\ndescription = [\"What\"]\n\
                   [parse]\ndate_format = \"%d-%m-%Y\"\ndecimal = \",\"\n";
        format::save(&format::default_dir(), &FormatDef::from_toml(def).unwrap()).unwrap();
        let conn = db::connect(&config::db_path()).unwrap();
        for source in ["bank_acme", "bank_example_bank"] {
            conn.execute("INSERT INTO bank_transactions (source, account, currency, txn_date, amount, description, raw_hash, source_file, ingested_at)
                          VALUES (?1, 'Main', 'EUR', '2026-05-04', -1, 'Shop', 'x', 'x', 0)", [source]).unwrap();
        }
        assert_eq!(bankfeed::sources(&conn).iter().map(|s| s.key).collect::<Vec<_>>(), ["bank_example_bank"]);
        let caps = views::capabilities::capabilities(&Ctx::new(&conn, &Offline));
        assert_eq!(caps["sources"].as_array().unwrap().iter().filter(|s| s["key"] == "bank_acme").count(), 1);
    });
    for x in [&t, &other] {
        let _ = std::fs::remove_dir_all(&x.home);
    }
}
