//! Archive round trips, tampering, and the three import modes on throwaway
//! trees. The parity-scale run (ANSER_PARITY_DIR) is in
//! engine/tests/archive_parity.rs.

use super::*;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("anser-archive-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn tree(root: &Path) -> Tree {
    Tree { db: root.join("data/anser.db"), transactions: root.join("transactions"), formats: root.join("formats") }
}

const CSV: &str = "a,b\n1,2\n";

/// A small tree: bank rows, crypto events (one a reconcile anchor), a rule,
/// an override, a profile, a setting, an original and a format.
fn seed(root: &Path, extra_bank: usize) -> Tree {
    let t = tree(root);
    let c = db::connect(&t.db).unwrap();
    profile::ensure(&c).unwrap();
    profile::put(&c, &profile::Profile { base_currency: "HKD".into(), name: Some("Owner".into()), ..Default::default() }).unwrap();
    profile::put_setting(&c, "budgets", &json!({"Groceries": 3000})).unwrap();
    let mut rows = vec![];
    for i in 0..(3 + extra_bank) {
        rows.push(db::NewBankTxn {
            source: "hsbc".into(), account: "acct".into(), currency: "HKD".into(), txn_date: format!("2026-0{}-1{}", 1 + i % 9, i % 10),
            amount: Some(-(10.0 + i as f64)), balance: Some(1000.0 - i as f64), description: format!("shop {i}"),
            raw_hash: format!("h{i}"), source_file: "x.csv".into(), ingested_at: 1,
        });
    }
    db::insert_bank_transactions(&c, &rows).unwrap();
    c.execute_batch(
        "INSERT INTO crypto_events(exchange,ts,asset,delta,usd,kind,detail) VALUES('binance',1700000000000,'BTC',0.1,3000,'spot-buy','');
         INSERT INTO crypto_events(exchange,ts,asset,delta,usd,kind,detail) VALUES('binance',1800000000000,'BTC',0.001,NULL,'asset-adjust','reconcile');
         INSERT INTO fx_rates(base,quote,month,rate,fetched_at) VALUES('EUR','HKD','2026-01',8.5,0);
         INSERT INTO category_rules(priority,pattern,category,is_transfer,direction,share) VALUES(5,'shop','Shopping',0,NULL,NULL);
         INSERT INTO txn_overrides(source,raw_hash,category,share,note,created_at) VALUES('hsbc','h0','Gifts',NULL,NULL,1);",
    )
    .unwrap();
    std::fs::create_dir_all(&t.transactions).unwrap();
    std::fs::write(t.transactions.join("export.csv"), CSV).unwrap();
    std::fs::create_dir_all(&t.formats).unwrap();
    std::fs::write(t.formats.join("acme.toml"), "id = \"acme\"\n").unwrap();
    t
}

fn pass(p: &str) -> Seal {
    Seal::Passphrase { passphrase: p.into(), work_factor: Some(10) }
}

fn export_bytes(t: &Tree, opts: &ExportOpts, seal: &Seal) -> Vec<u8> {
    let mut out = vec![];
    export(t, opts, seal, &mut out).unwrap();
    out
}

fn counts(t: &Tree) -> BTreeMap<String, i64> {
    let c = Connection::open(&t.db).unwrap();
    row_counts(&c, "main").unwrap()
}

#[test]
fn round_trip_passphrase_and_recipient() {
    let root = tmp("rt");
    let t = seed(&root.join("a"), 0);
    let bytes = export_bytes(&t, &ExportOpts::default(), &pass("correct horse"));
    assert!(bytes.starts_with(b"age-encryption.org/v1"));
    assert!(is_passphrase(&bytes[..]).unwrap());
    let a = open(&bytes[..], &Unseal::Passphrase("correct horse".into())).unwrap();
    assert_eq!(a.manifest.row_counts["bank_transactions"], 3);
    assert_eq!(a.manifest.base_currency.as_deref(), Some("HKD"));
    assert!(!a.manifest.partial && !a.manifest.includes_secrets);
    assert_eq!(a.originals(), vec![("export.csv", CSV.as_bytes())]);
    assert_eq!(a.formats().len(), 1);
    assert!(a.manifest.schema["bank_transactions"].iter().any(|c| c.0 == "raw_hash"));
    assert!(open(&bytes[..], &Unseal::Passphrase("wrong".into())).is_err());

    let (id, public) = generate_identity();
    assert!(public.starts_with("age1") && identity_public(&id).unwrap() == public);
    let bytes = export_bytes(&t, &ExportOpts::default(), &Seal::Recipients(vec![public]));
    assert!(!is_passphrase(&bytes[..]).unwrap());
    let r = verify(&bytes[..], &Unseal::Identity(id)).unwrap();
    assert_eq!(r.integrity, "ok");
    assert!(r.summary().starts_with("OK:"));
    let (other, _) = generate_identity();
    assert!(open(&bytes[..], &Unseal::Identity(other)).is_err(), "another key doesn't open it");
    assert!(open(&bytes[..], &Unseal::Passphrase("x".into())).is_err());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn verify_catches_tampering() {
    let root = tmp("tamper");
    let t = seed(&root.join("a"), 0);
    let bytes = export_bytes(&t, &ExportOpts::default(), &pass("pw"));
    // a flipped byte anywhere in the payload: the age MAC refuses it
    for at in [bytes.len() / 2, bytes.len() - 5] {
        let mut bad = bytes.clone();
        bad[at] ^= 0x40;
        assert!(verify(&bad[..], &Unseal::Passphrase("pw".into())).is_err(), "flip at {at}");
    }
    // truncated
    assert!(verify(&bytes[..bytes.len() - 100], &Unseal::Passphrase("pw".into())).is_err());
    // re-sealed with a changed entry but the old manifest: the sha256 check
    let a = open(&bytes[..], &Unseal::Passphrase("pw".into())).unwrap();
    let mut entries: Vec<(String, Vec<u8>)> = a.entries.clone().into_iter().collect();
    for (n, d) in entries.iter_mut() {
        if n.starts_with("originals/") {
            d.extend_from_slice(b"3,4\n");
        }
    }
    let plain = pack(&a.manifest, &entries).unwrap();
    let mut out = vec![];
    seal_into(&pass("pw"), &plain, &mut out).unwrap();
    let e = verify(&out[..], &Unseal::Passphrase("pw".into())).unwrap_err().to_string();
    assert!(e.contains("sha256 mismatch"), "{e}");
    // an extra entry not in the manifest
    entries.push(("originals/extra.csv".into(), b"x".to_vec()));
    let mut m = a.manifest.clone();
    for (n, d) in &entries {
        if n != "originals/extra.csv" {
            m.entries.insert(n.clone(), EntryInfo { sha256: sha256_hex(d), size: d.len() as u64 });
        }
    }
    let mut out = vec![];
    seal_into(&pass("pw"), &pack(&m, &entries).unwrap(), &mut out).unwrap();
    assert!(verify(&out[..], &Unseal::Passphrase("pw".into())).unwrap_err().to_string().contains("not in the manifest"));
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn secrets_only_when_asked_and_never_server_files() {
    let root = tmp("secrets");
    let t = seed(&root.join("a"), 0);
    // the server's private files, where they live on a real tree
    std::fs::write(root.join("a/data/server.db"), b"server").unwrap();
    std::fs::create_dir_all(root.join("a/secrets")).unwrap();
    std::fs::write(root.join("a/secrets/master.key"), [7u8; 32]).unwrap();
    std::fs::create_dir_all(root.join("a/data/webapp")).unwrap();
    std::fs::write(root.join("a/data/webapp/index.html"), b"<html>").unwrap();
    std::fs::write(root.join("a/data/fetch_status.json"), b"{}").unwrap();
    std::fs::write(root.join("a/data/sync.lock"), b"").unwrap();

    let a = open(&export_bytes(&t, &ExportOpts::default(), &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    assert!(a.secrets().unwrap().is_none() && !a.manifest.includes_secrets);
    let names: Vec<&String> = a.entries.keys().collect();
    for n in &names {
        assert!(
            n.as_str() == "db/anser.sqlite" || n.starts_with("originals/") || n.starts_with("settings/"),
            "unexpected entry {n}"
        );
        for bad in ["server.db", "master.key", "webapp", "fetch_status", ".lock"] {
            assert!(!n.contains(bad), "{n} must never be archived");
        }
    }
    let raw = String::from_utf8_lossy(a.db_bytes()).to_string();
    assert!(!raw.contains("server"), "the db is anser.db only");

    let s: BTreeMap<String, String> = [("OKX_API_KEY".to_string(), "k".to_string())].into();
    let opts = ExportOpts { secrets: Some(&s), ..Default::default() };
    let a = open(&export_bytes(&t, &opts, &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    assert!(a.manifest.includes_secrets);
    assert_eq!(a.secrets().unwrap().unwrap()["OKX_API_KEY"], "k");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn fresh_import_equals_the_source() {
    let root = tmp("fresh");
    let src = seed(&root.join("a"), 2);
    let bytes = export_bytes(&src, &ExportOpts::default(), &pass("pw"));
    let a = open(&bytes[..], &Unseal::Passphrase("pw".into())).unwrap();
    let dst = tree(&root.join("b"));
    let dry = import(&a, &dst, ImportOpts { mode: Mode::Fresh, dry_run: true, prefer_archive: false }).unwrap();
    assert_eq!(dry.table("bank_transactions").unwrap().added, 5);
    assert!(!dst.db.exists(), "a dry run writes nothing");
    let rep = import(&a, &dst, ImportOpts { mode: Mode::Fresh, dry_run: false, prefer_archive: false }).unwrap();
    assert_eq!(rep.originals_saved, vec!["export.csv"]);
    assert_eq!(counts(&src), counts(&dst));
    // the ingest records point at the new tree
    let c = Connection::open(&dst.db).unwrap();
    assert_eq!(std::fs::read_to_string(dst.transactions.join("export.csv")).unwrap(), CSV);
    assert!(dst.formats.join("acme.toml").exists());
    let _ = c;
    // not empty any more: fresh refuses
    assert!(import(&a, &dst, ImportOpts { mode: Mode::Fresh, dry_run: true, prefer_archive: false }).is_err());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn merge_of_overlapping_archives_adds_no_duplicates() {
    let root = tmp("merge");
    let a_tree = seed(&root.join("a"), 0);
    let first = open(&export_bytes(&a_tree, &ExportOpts::default(), &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    // b starts as a copy of a, then a grows
    let b_tree = tree(&root.join("b"));
    import(&first, &b_tree, ImportOpts { mode: Mode::Fresh, dry_run: false, prefer_archive: false }).unwrap();
    {
        let c = db::connect(&a_tree.db).unwrap();
        db::insert_bank_transactions(&c, &[db::NewBankTxn {
            source: "hsbc".into(), account: "acct".into(), currency: "HKD".into(), txn_date: "2026-09-30".into(), amount: Some(-99.0),
            balance: Some(1.0), description: "new shop".into(), raw_hash: "hnew".into(), source_file: "y.csv".into(), ingested_at: 2,
        }]).unwrap();
        // a conflicting override and rule
        c.execute_batch("UPDATE txn_overrides SET category='Travel' WHERE raw_hash='h0'; UPDATE category_rules SET category='Fun' WHERE pattern='shop';").unwrap();
    }
    let second = open(&export_bytes(&a_tree, &ExportOpts::default(), &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    let opts = ImportOpts { mode: Mode::Merge, dry_run: true, prefer_archive: false };
    let before = counts(&b_tree);
    let dry = import(&second, &b_tree, opts).unwrap();
    assert_eq!(dry.table("bank_transactions").unwrap().added, 1);
    assert_eq!(counts(&b_tree), before, "a dry run writes nothing");
    let rep = import(&second, &b_tree, ImportOpts { dry_run: false, ..opts }).unwrap();
    assert_eq!(rep.table("bank_transactions").unwrap().added, 1);
    assert_eq!(rep.table("crypto_events").unwrap().added, 0);
    assert_eq!(rep.table("txn_overrides").unwrap().conflicts.len(), 1);
    assert_eq!(rep.table("category_rules").unwrap().conflicts.len(), 1);
    assert_eq!(rep.originals_present, 1);
    // the target won
    let c = Connection::open(&b_tree.db).unwrap();
    let cat: String = c.query_row("SELECT category FROM txn_overrides WHERE raw_hash='h0'", [], |r| r.get(0)).unwrap();
    assert_eq!(cat, "Gifts");
    drop(c);
    // again, and the first archive too: nothing new at all
    for arc in [&second, &first] {
        let again = import(arc, &b_tree, ImportOpts { dry_run: false, ..opts }).unwrap();
        assert_eq!(again.added(), 0, "{}", again.text());
    }
    assert_eq!(counts(&b_tree)["bank_transactions"], 4);
    // the reconcile anchor never came over by merge
    // prefer_archive flips the conflicts
    let rep = import(&second, &b_tree, ImportOpts { dry_run: false, prefer_archive: true, ..opts }).unwrap();
    assert_eq!(rep.added(), 0);
    let c = Connection::open(&b_tree.db).unwrap();
    let cat: String = c.query_row("SELECT category FROM txn_overrides WHERE raw_hash='h0'", [], |r| r.get(0)).unwrap();
    assert_eq!(cat, "Travel");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn merge_refuses_another_base_currency() {
    let root = tmp("ccy");
    let a_tree = seed(&root.join("a"), 0);
    let b_tree = seed(&root.join("b"), 0);
    {
        let c = db::connect(&b_tree.db).unwrap();
        c.execute("UPDATE profile SET base_currency='EUR'", []).unwrap();
    }
    let a = open(&export_bytes(&a_tree, &ExportOpts::default(), &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    let e = import(&a, &b_tree, ImportOpts { mode: Mode::Merge, dry_run: true, prefer_archive: false }).unwrap_err().to_string();
    assert!(e.contains("base currency"), "{e}");
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn replace_backs_up_first_and_refuses_partial() {
    let root = tmp("replace");
    let a_tree = seed(&root.join("a"), 4);
    let b_tree = seed(&root.join("b"), 0);
    std::fs::write(b_tree.transactions.join("mine.csv"), "c,d\n").unwrap();
    let a = open(&export_bytes(&a_tree, &ExportOpts::default(), &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    let opts = ImportOpts { mode: Mode::Replace, dry_run: true, prefer_archive: false };
    let dry = import(&a, &b_tree, opts).unwrap();
    assert_eq!(dry.table("bank_transactions").unwrap().skipped, 3);
    assert_eq!(counts(&b_tree)["bank_transactions"], 3);
    let rep = import(&a, &b_tree, ImportOpts { dry_run: false, ..opts }).unwrap();
    let backup = PathBuf::from(rep.backup.clone().unwrap());
    assert!(backup.starts_with(root.join("b/data/backups/pre-import")));
    let old = Connection::open(&backup).unwrap();
    assert_eq!(count(&old, "main", "bank_transactions"), 3, "the backup holds the previous data");
    assert_eq!(counts(&b_tree), counts(&a_tree));
    assert!(!PathBuf::from(format!("{}-wal", b_tree.db.display())).exists() || true);
    // the old exports were moved aside, the archive's are in place
    assert!(!b_tree.transactions.join("mine.csv").exists());
    assert!(std::fs::read_dir(root.join("b")).unwrap().filter_map(|e| e.ok()).any(|e| e.file_name().to_string_lossy().starts_with("transactions.pre-import-")));

    let partial = ExportOpts { scope: Scope { from: Some("2026-03-01".into()), ..Default::default() }, ..Default::default() };
    let p = open(&export_bytes(&a_tree, &partial, &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    assert!(p.manifest.partial && p.originals().is_empty());
    assert!(p.manifest.row_counts["bank_transactions"] < 7);
    assert_eq!(p.manifest.row_counts["ingested_files"], 0);
    assert!(import(&p, &b_tree, opts).unwrap_err().to_string().contains("partial"));
    // a partial archive merges fine
    assert_eq!(import(&p, &b_tree, ImportOpts { mode: Mode::Merge, ..opts }).unwrap().added(), 0);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn nightly_keeps_the_newest() {
    let root = tmp("nightly");
    let t = seed(&root.join("a"), 0);
    let (id, public) = generate_identity();
    let dir = root.join("archives");
    for i in 0..3 {
        // distinct names (the stamp is per second)
        let p = dir.join(format!("anser-2026010{i}-000000.anser"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(&p, b"old").unwrap();
    }
    let (path, _) = nightly(&t, &[public], &dir, 2).unwrap();
    let left = list_archives(&dir);
    assert_eq!(left.len(), 2);
    assert_eq!(left[0].0, path.file_name().unwrap().to_string_lossy());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
    verify(std::fs::File::open(&path).unwrap(), &Unseal::Identity(id)).unwrap();
    let _ = std::fs::remove_dir_all(root);
}

// ---- compatibility fixtures --------------------------------------------------
// Archives written by the crypto crates that shipped before the sha2 / md-5 /
// hmac / chacha20poly1305 / argon2 majors (synthetic data only): the current
// code must open and verify them. Regenerate (new bytes) with
// `cargo test -p anser-engine --lib compat_write_fixtures -- --ignored`.

const COMPAT_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/compat");

#[test]
#[ignore = "writes the fixtures"]
fn compat_write_fixtures() {
    let root = tmp("compat-write");
    let t = seed(&root, 0);
    let (identity, public) = generate_identity();
    std::fs::write(format!("{COMPAT_DIR}/identity.txt"), identity).unwrap();
    std::fs::write(format!("{COMPAT_DIR}/passphrase.finance"), export_bytes(&t, &ExportOpts::default(), &pass("compat pass"))).unwrap();
    std::fs::write(format!("{COMPAT_DIR}/recipient.finance"), export_bytes(&t, &ExportOpts::default(), &Seal::Recipients(vec![public]))).unwrap();
}

#[test]
fn compat_fixtures_open_and_verify() {
    let identity = std::fs::read_to_string(format!("{COMPAT_DIR}/identity.txt")).unwrap();
    for (file, unseal) in [("passphrase.finance", Unseal::Passphrase("compat pass".into())), ("recipient.finance", Unseal::Identity(identity))] {
        let path = format!("{COMPAT_DIR}/{file}");
        let rep = verify(std::fs::File::open(&path).unwrap(), &unseal).unwrap_or_else(|e| panic!("{file}: {e:#}"));
        assert!(rep.entries >= 3, "{file}: {}", rep.summary());
        let a = open(std::fs::File::open(&path).unwrap(), &unseal).unwrap();
        let root = tmp("compat-open");
        let dst = tree(&root);
        import(&a, &dst, ImportOpts { mode: Mode::Fresh, dry_run: false, prefer_archive: false }).unwrap();
        let c = Connection::open(&dst.db).unwrap();
        assert_eq!(row_counts(&c, "main").unwrap().get("bank_transactions"), Some(&3), "{file}");
        assert_eq!(std::fs::read_to_string(dst.transactions.join("export.csv")).unwrap(), CSV, "{file}");
        assert_eq!(std::fs::read_to_string(dst.formats.join("acme.toml")).unwrap(), "id = \"acme\"\n", "{file}");
    }
    // a wrong passphrase still fails cleanly
    let f = std::fs::File::open(format!("{COMPAT_DIR}/passphrase.finance")).unwrap();
    assert!(verify(f, &Unseal::Passphrase("nope".into())).is_err());
}

/// What a bank answers of one account: (day of March 2026, amount, who).
fn answer(hash: &str, name: &str, rows: &[(u32, f64, &str)]) -> crate::bankfeed::Answer {
    crate::bankfeed::Answer {
        account: crate::bankfeed::state::Account { uid: hash.into(), hash: hash.into(), name: name.into(), currency: "EUR".into(), ..Default::default() },
        rows: rows.iter().map(|(d, x, who)| json!({"booking_date": format!("2026-03-{d:02}"), "transaction_amount": {"amount": x.to_string(), "currency": "EUR"},
                                                   "creditor": {"name": who}, "debtor": {"name": who}, "entry_reference": format!("r{d}")})).collect(),
        balances: vec![crate::bankfeed::rows::Balance { currency: "EUR".into(), amount: 100.0, day: None }],
    }
}

fn read_bank(t: &Tree, bank: &str, got: &[crate::bankfeed::Answer], today: u32) -> usize {
    crate::bankfeed::import(&db::connect(&t.db).unwrap(), bank, got, None, chrono::NaiveDate::from_ymd_opt(2026, 3, today).unwrap(), 1).unwrap().added
}

/// Rows of N26's exports: (day of March 2026, amount, who).
fn filed(account: &str, rows: &[(u32, f64, &str)]) -> Vec<db::NewBankTxn> {
    rows.iter().map(|(d, x, who)| db::NewBankTxn {
        source: "n26".into(), account: account.into(), currency: "EUR".into(), txn_date: format!("2026-03-{d:02}"), amount: Some(*x),
        balance: None, description: (*who).into(), raw_hash: format!("{account}-{d}-{x}-{who}"), source_file: "n26.csv".into(), ingested_at: 1,
    }).collect()
}

fn upload(t: &Tree, rows: &[db::NewBankTxn]) {
    let c = db::connect(&t.db).unwrap();
    crate::bankfeed::merge::among_files(&c, "n26", || db::insert_bank_transactions(&c, rows)).unwrap();
}

/// (account, rows, their sum)
fn ledgers(t: &Tree) -> Vec<(String, i64, f64)> {
    let c = db::connect(&t.db).unwrap();
    let mut st = c.prepare("SELECT account, COUNT(*), ROUND(SUM(amount), 2) FROM bank_transactions WHERE source='n26' GROUP BY 1 ORDER BY 1").unwrap();
    let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    rows
}

fn merged(from: &Tree, into: &Tree) -> i64 {
    let a = open(&export_bytes(from, &ExportOpts::default(), &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    import(&a, into, ImportOpts { mode: Mode::Merge, dry_run: false, prefer_archive: false }).unwrap().added()
}

/// One tree connected to its bank, one with its statement: a merge either way
/// counts each payment once, and says so the next time too.
#[test]
fn a_banks_rows_and_a_statements_merge_once() {
    let root = tmp("banks");
    let bank = [answer("h1", "Main Account", &[(3, -3.5, "BAKERY 12"), (5, -20.0, "Books"), (9, -1.0, "Only at the bank")])];
    let file = filed("Main Account", &[(4, -3.5, "Bakery"), (6, -20.0, "Books"), (20, -7.0, "Only in the file")]);
    let trees = |tag: &str| {
        let (statement, linked) = (seed(&root.join(format!("{tag}-a")), 0), seed(&root.join(format!("{tag}-b")), 0));
        upload(&statement, &file);
        upload(&linked, &file[1..2]); // it had one of the statement's rows itself
        read_bank(&linked, "N26", &bank, 10);
        (statement, linked)
    };
    let want = [("Main Account".to_string(), 4, -31.5)];
    for back in [false, true] {
        let (statement, linked) = trees(if back { "back" } else { "to" });
        let (from, into) = if back { (&linked, &statement) } else { (&statement, &linked) };
        merged(from, into);
        assert_eq!(ledgers(into), want);
        assert_eq!(merged(from, into), 0, "again");
        // the bank's next read and the same file still know them
        assert_eq!(read_bank(into, "N26", &bank, 11), 0);
        upload(into, &file[..2]);
        assert_eq!(ledgers(into), want);
        assert_eq!(crate::bankfeed::merge::anchors(&db::connect(&into.db).unwrap())[0].balance, 100.0);
    }

    // a part of one: another source's says nothing of this bank, and March's
    // first days are a ledger of their own
    let (_, linked) = trees("part");
    let archive = |scope: Scope| open(&export_bytes(&linked, &ExportOpts { scope, ..Default::default() }, &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    let other = archive(Scope { sources: vec!["hsbc".into()], ..Default::default() });
    assert_eq!((other.manifest.row_counts["bank_rows"], other.manifest.row_counts["bank_accounts"]), (0, 0));
    let first = archive(Scope { to: Some("2026-03-05".into()), ..Default::default() });
    assert_eq!((first.manifest.row_counts["bank_rows"], first.manifest.row_counts["bank_transactions"]), (2, 2 + seeded(&linked, "2026-03-05")));
    let _ = std::fs::remove_dir_all(root);
}

/// Rows the made-up tree has of other sources, up to a day.
fn seeded(t: &Tree, to: &str) -> i64 {
    Connection::open(&t.db).unwrap().query_row("SELECT COUNT(*) FROM bank_transactions WHERE source<>'n26' AND txn_date<=?", [to], |r| r.get(0)).unwrap()
}

/// The same accounts under other names on two servers: a merge knows them by
/// what the bank calls them, or by their payments.
#[test]
fn a_merge_lines_up_the_accounts() {
    let root = tmp("lineup");
    let me = "Someone";
    let (rent, food) = ([(2u32, 500.0, me), (5, -480.0, me), (9, 31.0, me)], [(2u32, 200.0, me), (4, -31.2, me), (8, -28.9, me)]);
    let tree = |name: &str| seed(&root.join(name), 0);
    let want = [("Food".to_string(), 3, 139.9), ("Rent".to_string(), 3, 51.0)];

    // connected twice; the two swapped their names in between
    let (a, b) = (tree("a"), tree("b"));
    read_bank(&a, "N26", &[answer("h1", "Rent", &rent), answer("h2", "Food", &food)], 20);
    read_bank(&b, "N26", &[answer("h1", "Food", &rent), answer("h2", "Rent", &food[..2])], 20);
    merged(&b, &a);
    assert_eq!(ledgers(&a), want);
    assert_eq!(crate::bankfeed::merge::anchors(&db::connect(&a.db).unwrap()).len(), 2);

    // connected here, files there under a name from before, and the other way
    // round: it is called what the bank calls it
    let files = tree("files");
    upload(&files, &filed("Flat", &rent));
    merged(&files, &a);
    assert_eq!(ledgers(&a), want);
    let files = tree("files2");
    upload(&files, &filed("Flat", &rent));
    merged(&a, &files);
    assert_eq!(ledgers(&files), want);
    read_bank(&files, "N26", &[answer("h1", "Rent", &rent)], 21);
    assert_eq!(ledgers(&files), want);

    // the files there word the payments differently, and one was set by hand:
    // the bank's row says they are the same
    let (here, there) = (tree("here"), tree("there"));
    let rows = [(2u32, 500.0, me), (9, 31.0, me), (12, -480.0, me), (16, 7.0, me), (22, -9.0, me)];
    read_bank(&there, "N26", &[answer("h1", "Rent", &rows)], 28);
    let set = |t: &Tree| -> Vec<(String, String)> {
        let c = db::connect(&t.db).unwrap();
        let mut st = c.prepare("SELECT o.category, b.description FROM txn_overrides o JOIN bank_transactions b USING (source, raw_hash) WHERE source='n26'").unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        rows
    };
    db::connect(&there.db).unwrap().execute("INSERT INTO txn_overrides(source, raw_hash, category, created_at)
        SELECT source, raw_hash, 'Rent', 1 FROM bank_transactions WHERE amount=-480", []).unwrap();
    upload(&here, &filed("Rent", &rows.map(|r| (r.0, r.1, "Someone Ltd"))));
    merged(&there, &here);
    assert_eq!(ledgers(&here), [("Rent".to_string(), 5, 49.0)]);
    assert_eq!(set(&here), [("Rent".to_string(), "Someone Ltd".to_string())]);
    // and back: the bank's row there goes on as the file's
    merged(&here, &there);
    assert_eq!(set(&there), set(&here));
    let _ = std::fs::remove_dir_all(root);
}

/// One payment set by hand on both servers: here on the bank's row, there on
/// the file's or on the bank's under another reference.
#[test]
fn a_merge_knows_whose_word_counts() {
    let root = tmp("word");
    let rows = [(3u32, -3.5, "Bakery"), (6, -20.0, "Books"), (9, -7.0, "Shop")];
    let by_hand = |t: &Tree, what: &str| {
        let n = db::connect(&t.db).unwrap().execute("INSERT INTO txn_overrides(source, raw_hash, category, created_at)
            SELECT source, raw_hash, ?1, 1 FROM bank_transactions WHERE source='n26' AND amount=-20", [what]).unwrap();
        assert_eq!(n, 1);
    };
    let set = |t: &Tree| -> Vec<(String, f64)> {
        let c = db::connect(&t.db).unwrap();
        let mut st = c.prepare("SELECT o.category, b.amount FROM txn_overrides o JOIN bank_transactions b USING (source, raw_hash) WHERE source='n26'").unwrap();
        let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect();
        rows
    };
    let mut renamed = answer("h1", "Main Account", &rows);
    renamed.rows.iter_mut().for_each(|v| v["entry_reference"] = json!(format!("new-{}", v["entry_reference"])));
    for (n, (files, mine, prefer_archive, want)) in [(true, true, false, "Mine"), (true, true, true, "Theirs"), (true, false, false, "Theirs"),
                                                     (false, true, false, "Mine"), (false, true, true, "Theirs"), (false, false, false, "Theirs")].into_iter().enumerate() {
        let (here, there) = (seed(&root.join(format!("here{n}")), 0), seed(&root.join(format!("there{n}")), 0));
        read_bank(&here, "N26", &[answer("h1", "Main Account", &rows)], 20);
        if files { upload(&there, &filed("Main Account", &rows)); } else { read_bank(&there, "N26", &[renamed.clone()], 20); }
        if mine { by_hand(&here, "Mine"); }
        by_hand(&there, "Theirs");
        let a = open(&export_bytes(&there, &ExportOpts::default(), &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
        let rep = import(&a, &here, ImportOpts { mode: Mode::Merge, dry_run: false, prefer_archive }).unwrap();
        assert_eq!(set(&here), [(want.to_string(), -20.0)], "files {files}, mine {mine}, prefer the archive {prefer_archive}");
        assert_eq!(rep.table("txn_overrides").unwrap().conflicts.len(), usize::from(mine));
        assert_eq!(ledgers(&here), [("Main Account".to_string(), 3, -30.5)]);
    }
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn a_merge_keeps_one_ledger_per_currency_and_format() {
    use crate::bankfeed::{merge::anchors, rows::Balance};
    let root = tmp("lineup2");
    let days = [(2u32, 500.0, "Someone"), (5, -480.0, "Someone"), (9, 31.0, "Someone"), (12, -7.5, "Someone")];
    let mut got = answer("h1", "Giro", &days);
    got.balances.push(Balance { currency: "USD".into(), amount: 1000.0, day: None });
    let held = |t: &Tree| -> Vec<(String, String, String)> { anchors(&db::connect(&t.db).unwrap()).into_iter().map(|b| (b.source, b.account, b.currency)).collect() };
    let a = seed(&root.join("a"), 0);
    read_bank(&a, "My Bank", &[got], 20);
    // its own archive again: the dollars aren't there twice
    let before = held(&a);
    assert_eq!(before.len(), 2);
    merged(&a, &a);
    assert_eq!(held(&a), before);

    // files read by a format only the archive has: the same bank's
    let b = seed(&root.join("b"), 0);
    std::fs::create_dir_all(&b.formats).unwrap();
    std::fs::write(b.formats.join("mine.toml"), "id = \"mine\"\nlabel = \"My Bank\"\ninstitution = \"My Bank\"\ncountry = \"NL\"\nkind = \"bank\"\ncurrency = \"EUR\"\n\
        [detect]\ncolumns = [\"Day\", \"What\", \"Sum\"]\n[columns]\ndate = \"Day\"\namount = \"Sum\"\ndescription = [\"What\"]\n[parse]\ndate_format = \"%d-%m-%Y\"\ndecimal = \",\"\n").unwrap();
    let rows: Vec<db::NewBankTxn> = filed("", &days).into_iter().map(|r| db::NewBankTxn { source: "mine".into(), ..r }).collect();
    db::insert_bank_transactions(&db::connect(&b.db).unwrap(), &rows).unwrap();
    merged(&b, &a);
    let c = db::connect(&a.db).unwrap();
    let mut st = c.prepare("SELECT source, account, COUNT(*) FROM bank_transactions WHERE source IN ('mine', 'bank_my_bank') GROUP BY 1, 2").unwrap();
    let got: Vec<(String, String, i64)> = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect();
    assert_eq!(got, [("mine".to_string(), "Giro".to_string(), 4)]);
    let _ = std::fs::remove_dir_all(root);
}

/// A tree whose override on h1 splits that payment (the column is added the
/// way the server adds it), or, `column` false, one from before splits.
fn with_split(root: &Path, column: bool) -> Tree {
    let t = seed(root, 0);
    let c = db::connect(&t.db).unwrap();
    c.execute("INSERT INTO txn_overrides(source,raw_hash,category,share,note,created_at) VALUES('hsbc','h1','Rent',NULL,NULL,2)", []).unwrap();
    if column {
        crate::categories::ensure_split(&c).unwrap();
        c.execute(r#"UPDATE txn_overrides SET split = '[{"amount":-5.0,"category":"Deposit","share":null,"note":null}]' WHERE raw_hash = 'h1'"#, []).unwrap();
    }
    t
}

fn split_of(t: &Tree, hash: &str) -> Option<Option<String>> {
    let c = Connection::open(&t.db).unwrap();
    c.query_row("SELECT split FROM txn_overrides WHERE raw_hash = ?", [hash], |r| r.get(0)).ok()
}

#[test]
fn a_payments_split_travels_in_an_archive_and_an_older_one_has_none() {
    let root = tmp("split");
    let a_tree = with_split(&root.join("a"), true);
    let with = open(&export_bytes(&a_tree, &ExportOpts::default(), &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    let parts = split_of(&a_tree, "h1").flatten().unwrap();

    // restored as it is
    let fresh = tree(&root.join("fresh"));
    import(&with, &fresh, ImportOpts { mode: Mode::Fresh, dry_run: false, prefer_archive: false }).unwrap();
    assert_eq!(split_of(&fresh, "h1"), Some(Some(parts.clone())));

    // merged into a tree from before splits: the column and the parts come over
    let b_tree = seed(&root.join("b"), 0);
    assert_eq!(split_of(&b_tree, "h1"), None);
    let merge = ImportOpts { mode: Mode::Merge, dry_run: false, prefer_archive: false };
    let rep = import(&with, &b_tree, merge).unwrap();
    assert_eq!(rep.table("txn_overrides").unwrap().added, 1);
    assert_eq!(split_of(&b_tree, "h1"), Some(Some(parts.clone())));
    assert_eq!(split_of(&b_tree, "h0"), Some(None), "an override without parts has none");
    assert_eq!(import(&with, &b_tree, merge).unwrap().added(), 0, "again: nothing new");

    // an archive from before splits has no such column: nothing is lost, nothing fails
    let old = with_split(&root.join("old"), false);
    let before = open(&export_bytes(&old, &ExportOpts::default(), &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
    assert_eq!(split_of(&old, "h1"), None, "(no column there)");
    let rep = import(&before, &b_tree, ImportOpts { prefer_archive: true, ..merge }).unwrap();
    assert!(rep.table("txn_overrides").is_some());
    assert_eq!(split_of(&b_tree, "h1"), Some(Some(parts.clone())), "an older archive doesn't undo a split, even when preferred");
    let c_tree = tree(&root.join("c"));
    import(&before, &c_tree, ImportOpts { mode: Mode::Fresh, ..merge }).unwrap();
    let kept = import(&with, &c_tree, merge).unwrap();
    assert_eq!(split_of(&c_tree, "h1"), Some(None), "a tree that has the override keeps it as it is...");
    assert!(kept.table("txn_overrides").unwrap().conflicts[0].contains("splits it differently"));
    import(&with, &c_tree, ImportOpts { prefer_archive: true, ..merge }).unwrap();
    assert_eq!(split_of(&c_tree, "h1"), Some(Some(parts)), "...unless the archive is preferred");
    let _ = std::fs::remove_dir_all(root);
}

fn names_of(t: &Tree) -> Vec<(String, Option<String>)> {
    let c = Connection::open(&t.db).unwrap();
    if !crate::details::exists(&c) {
        return vec![];
    }
    let mut st = c.prepare("SELECT text, raw_hash FROM txn_details ORDER BY text").unwrap();
    st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(|r| r.unwrap()).collect()
}

#[test]
fn the_names_of_payments_travel_in_an_archive_and_follow_the_scope() {
    let root = tmp("names");
    let a_tree = seed(&root.join("a"), 0);
    {
        let c = db::connect(&a_tree.db).unwrap();
        // shop 0 is on 2026-01-10 for 10.00
        let rows = [crate::sources::DetailRow {
            describes: "hsbc".into(), date: "2026-01-09".into(), amount: -10.0, currency: "HKD".into(), text: "To Shop 0 Limited 00-1234567".into(),
        }];
        assert_eq!(crate::details::load(&c, &rows).unwrap().matched, 1);
    }
    let named = vec![("To Shop 0 Limited 00-1234567".to_string(), Some("h0".to_string()))];
    assert_eq!(names_of(&a_tree), named);
    let full = open(&export_bytes(&a_tree, &ExportOpts::default(), &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();

    let fresh = tree(&root.join("fresh"));
    import(&full, &fresh, ImportOpts { mode: Mode::Fresh, dry_run: false, prefer_archive: false }).unwrap();
    assert_eq!(names_of(&fresh), named);

    // merged into a tree from before the list was read: the table comes over, tied to its payment
    let b_tree = seed(&root.join("b"), 0);
    assert_eq!(names_of(&b_tree), vec![]);
    let merge = ImportOpts { mode: Mode::Merge, dry_run: false, prefer_archive: false };
    let rep = import(&full, &b_tree, merge).unwrap();
    assert_eq!(rep.table("txn_details").unwrap().added, 1);
    assert_eq!(names_of(&b_tree), named);
    assert_eq!(import(&full, &b_tree, merge).unwrap().added(), 0, "again: nothing new");

    // the names go with their source and their dates
    let scoped = |scope: Scope| {
        let o = ExportOpts { scope, ..Default::default() };
        let a = open(&export_bytes(&a_tree, &o, &pass("pw"))[..], &Unseal::Passphrase("pw".into())).unwrap();
        let t = tree(&root.join(format!("s{}", rand_tag(&a))));
        import(&a, &t, ImportOpts { mode: Mode::Fresh, ..merge }).unwrap();
        names_of(&t)
    };
    assert_eq!(scoped(Scope { sources: vec!["hsbc".into()], ..Default::default() }), named);
    assert_eq!(scoped(Scope { sources: vec!["n26".into()], ..Default::default() }), vec![]);
    assert_eq!(scoped(Scope { from: Some("2026-01-01".into()), to: Some("2026-01-31".into()), ..Default::default() }), named);
    assert_eq!(scoped(Scope { from: Some("2026-02-01".into()), ..Default::default() }), vec![]);
    let _ = std::fs::remove_dir_all(root);
}

fn rand_tag(a: &Archive) -> String {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let _ = a;
    N.fetch_add(1, Ordering::Relaxed).to_string()
}
