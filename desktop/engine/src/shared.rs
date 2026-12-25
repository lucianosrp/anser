//! Shared expenses: the groups this person is in on their led server
//! (fetch/led.rs reads it), as what every entry did to their own balance.
//! That ledger says who owes whom, so the receivables take the balance from
//! here and don't work one out from the bank rows (views/receivables.rs). The
//! entries themselves are kept as led has them, for the Shared page
//! ([`page`]).
//!
//! The tables are made on the first read, so a household without led has
//! none; every reader treats a missing table as no groups. Everything here can
//! be read again from led: tables of an older version are, whole ([`held`]
//! says nothing is held, [`take`] makes them anew).

use std::collections::BTreeMap;

use anyhow::Result;
use rusqlite::{params, Connection};
use serde_json::{json, Value};

pub const SCHEMA: &str = "CREATE TABLE IF NOT EXISTS shared_groups (
  id       TEXT PRIMARY KEY,
  name     TEXT NOT NULL,
  emoji    TEXT NOT NULL DEFAULT '',
  currency TEXT NOT NULL,
  digits   INTEGER NOT NULL,        -- decimals the currency has
  me       TEXT NOT NULL,           -- which member this person is
  people   TEXT NOT NULL,           -- JSON {member: name}
  rev      INTEGER NOT NULL,        -- led's revision: moves with every change
  url      TEXT NOT NULL,           -- the server, without the personal key
  trouble  TEXT,                    -- why led can't read the Tricount it follows
  doc      TEXT                     -- JSON {members, usual}: who is or was in it, its usual split
);
CREATE TABLE IF NOT EXISTS shared_entries (
  grp      TEXT NOT NULL,
  id       TEXT NOT NULL,
  date     TEXT NOT NULL,           -- YYYY-MM-DD
  added_at INTEGER NOT NULL,        -- unix s
  kind     TEXT NOT NULL,           -- expense, income, payment
  title    TEXT NOT NULL,
  payer    TEXT NOT NULL,           -- member
  amount   REAL NOT NULL,           -- in `currency`, for show
  currency TEXT NOT NULL,
  effect   INTEGER NOT NULL,        -- on this person's balance, in whole units (cents, yen) of the group's currency
  doc      TEXT,                    -- JSON: the entry as led has it
  PRIMARY KEY (grp, id)
) WITHOUT ROWID;";

/// One group, with everything that moved this person's balance in it, oldest
/// first.
#[derive(Clone, Debug)]
pub struct Group {
    pub id: String,
    pub name: String,
    pub emoji: String,
    pub currency: String,
    pub digits: i32,
    pub me: String,
    pub people: BTreeMap<String, String>,
    pub url: String,
    pub trouble: Option<String>,
    pub moves: Vec<Move>,
}

#[derive(Clone, Debug)]
pub struct Move {
    pub date: String,
    pub added_at: i64,
    pub kind: String,
    pub title: String,
    pub payer: String,
    pub amount: f64,
    pub currency: String,
    pub effect: i64,
}

impl Group {
    /// Whole units (cents, yen) as an amount.
    pub fn money(&self, units: i64) -> f64 {
        units as f64 / 10f64.powi(self.digits)
    }

    /// What is owed to this person (they owe: negative), in whole units, by
    /// the entries up to the day `until`.
    pub fn balance(&self, until: Option<&str>) -> i64 {
        self.moves.iter().filter(|m| until.is_none_or(|u| m.date.as_str() <= u)).map(|m| m.effect).sum()
    }
}

/// Whether this person is in any group.
pub fn any(conn: &Connection) -> bool {
    conn.query_row("SELECT 1 FROM shared_groups LIMIT 1", [], |_| Ok(())).is_ok()
}

/// Every group, the one that moved last first.
pub fn groups(conn: &Connection) -> Vec<Group> {
    let read = || -> rusqlite::Result<Vec<Group>> {
        let mut st = conn.prepare_cached("SELECT id, name, emoji, currency, digits, me, people, url, trouble FROM shared_groups")?;
        let mut out = st
            .query_map([], |r| {
                Ok(Group {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    emoji: r.get(2)?,
                    currency: r.get(3)?,
                    digits: r.get(4)?,
                    me: r.get(5)?,
                    people: serde_json::from_str(&r.get::<_, String>(6)?).unwrap_or_default(),
                    url: r.get(7)?,
                    trouble: r.get(8)?,
                    moves: vec![],
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut st = conn.prepare_cached(
            "SELECT date, added_at, kind, title, payer, amount, currency, effect FROM shared_entries WHERE grp = ? AND effect <> 0 ORDER BY date, added_at, id",
        )?;
        for g in out.iter_mut() {
            g.moves = st
                .query_map([&g.id], |r| {
                    Ok(Move {
                        date: r.get(0)?,
                        added_at: r.get(1)?,
                        kind: r.get(2)?,
                        title: r.get(3)?,
                        payer: r.get(4)?,
                        amount: r.get(5)?,
                        currency: r.get(6)?,
                        effect: r.get(7)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
        }
        out.sort_by(|a, b| {
            let last = |g: &Group| g.moves.last().map(|m| (m.date.clone(), m.added_at));
            last(b).cmp(&last(a)).then_with(|| a.id.cmp(&b.id))
        });
        Ok(out)
    };
    read().unwrap_or_default()
}

/// The groups with every entry, newest first, as the Shared page shows them;
/// amounts are in whole units (cents, yen). None without a group, or while the
/// tables are an older version's.
pub fn page(conn: &Connection) -> Option<Value> {
    if is_old(conn) {
        return None;
    }
    let read = || -> rusqlite::Result<Vec<Value>> {
        let parse = |s: String| serde_json::from_str::<Value>(&s).unwrap_or(Value::Null);
        let mut entries = conn.prepare("SELECT doc FROM shared_entries WHERE grp = ? ORDER BY date DESC, added_at DESC, id")?;
        let mut st = conn.prepare("SELECT id, name, emoji, currency, digits, me, url, trouble, doc FROM shared_groups")?;
        let mut out = st
            .query_map([], |r| {
                let id: String = r.get(0)?;
                let doc = parse(r.get(8)?);
                Ok(json!({"id": id, "name": r.get::<_, String>(1)?, "emoji": r.get::<_, String>(2)?, "currency": r.get::<_, String>(3)?,
                          "digits": r.get::<_, i64>(4)?, "me": r.get::<_, String>(5)?, "url": r.get::<_, String>(6)?,
                          "trouble": r.get::<_, Option<String>>(7)?, "members": doc["members"], "usual": doc["usual"],
                          "entries": entries.query_map([&id], |r| Ok(parse(r.get(0)?)))?.collect::<rusqlite::Result<Vec<Value>>>()?}))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        // the one something was added to last comes first
        let last = |g: &Value| g["entries"].as_array().into_iter().flatten().filter_map(|e| e["added_at"].as_i64()).max();
        out.sort_by_cached_key(|g| (std::cmp::Reverse(last(g)), text(g, "id").to_string()));
        Ok(out)
    };
    read().ok().filter(|g| !g.is_empty()).map(|g| json!({"groups": g}))
}

/// One entry as [`page`] has it; None when it is gone.
pub fn entry(conn: &Connection, group: &str, id: &str) -> Option<Value> {
    let doc: String = conn.query_row("SELECT doc FROM shared_entries WHERE grp = ? AND id = ?", [group, id], |r| r.get(0)).ok()?;
    serde_json::from_str(&doc).ok()
}

/// The tables, or something in them, are an older version's (one that was
/// updated, gone back to, or in an archive): all of it is read again.
fn is_old(conn: &Connection) -> bool {
    const WHOLE: &str = "SELECT NOT EXISTS (SELECT 1 FROM shared_groups WHERE doc IS NULL) AND NOT EXISTS (SELECT 1 FROM shared_entries WHERE doc IS NULL)";
    crate::categories::has_table(conn, "shared_groups") && !conn.query_row(WHOLE, [], |r| r.get(0)).unwrap_or(false)
}

/// What is held of the server at `url`: each group's revision and who this
/// person is in it.
pub fn held(conn: &Connection, url: &str) -> BTreeMap<String, (i64, String)> {
    if is_old(conn) {
        return BTreeMap::new();
    }
    let read = || -> rusqlite::Result<_> {
        conn.prepare("SELECT id, rev, me FROM shared_groups WHERE url = ?")?.query_map([url], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?.collect()
    };
    read().unwrap_or_default()
}

/// What an answer changed: groups, entries.
#[derive(Debug, Default, PartialEq)]
pub struct Taken {
    pub groups: usize,
    pub entries: usize,
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("")
}

/// Bring the tables in line with led's answer (`GET /api/groups`) from the
/// server at `url`. Nothing is written when nothing changed: the db's
/// fingerprint stays, and with it every cached view.
pub fn take(conn: &Connection, url: &str, answer: &Value) -> Result<Taken> {
    let list = |v: &Value| v.as_array().cloned().unwrap_or_default();
    let (groups, gone) = (list(&answer["groups"]), list(&answer["gone"]));
    let elsewhere: bool = conn.query_row("SELECT 1 FROM shared_groups WHERE url <> ? LIMIT 1", [url], |_| Ok(())).is_ok();
    let mut done = Taken::default();
    if groups.is_empty() && gone.is_empty() && !elsewhere {
        return Ok(done);
    }
    let digits = |ccy: &str| answer["digits"][ccy].as_i64().unwrap_or(2) as i32;
    let tx = conn.unchecked_transaction()?;
    if is_old(&tx) {
        tx.execute_batch("DROP TABLE shared_groups; DROP TABLE shared_entries;")?;
    }
    tx.execute_batch(SCHEMA)?;
    // another server's groups went with its link
    for g in gone.iter().filter_map(Value::as_str) {
        done.groups += tx.execute("DELETE FROM shared_groups WHERE id = ?", [g])?;
    }
    if elsewhere {
        done.groups += tx.execute("DELETE FROM shared_groups WHERE url <> ?", [url])?;
    }
    tx.execute("DELETE FROM shared_entries WHERE grp NOT IN (SELECT id FROM shared_groups)", [])?;
    for g in &groups {
        let (id, me, ccy) = (text(g, "id"), text(g, "me"), text(g, "currency"));
        anyhow::ensure!(!id.is_empty() && !me.is_empty() && ccy.len() == 3, "led: an answer that isn't understood");
        // an answer asked for before a write, come after the one that followed it
        let rev = g["rev"].as_i64().unwrap_or(0);
        if g["full"] != true && tx.query_row("SELECT rev FROM shared_groups WHERE id = ?", [id], |r| r.get::<_, i64>(0)).is_ok_and(|now| rev < now) {
            continue;
        }
        let people: BTreeMap<&str, &str> = g["members"].as_array().into_iter().flatten().map(|m| (text(m, "id"), text(m, "name"))).collect();
        tx.execute(
            "INSERT OR REPLACE INTO shared_groups(id, name, emoji, currency, digits, me, people, rev, url, trouble, doc) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
            params![id, text(g, "name"), text(g, "emoji"), ccy, digits(ccy), me, serde_json::to_string(&people)?, rev, url, g["tricount"]["why"].as_str(),
                    json!({"members": g["members"], "usual": g["usual"]}).to_string()],
        )?;
        done.groups += 1;
        if g["full"] == true {
            tx.execute("DELETE FROM shared_entries WHERE grp = ?", [id])?;
        }
        let mut put = tx.prepare_cached(
            "INSERT OR REPLACE INTO shared_entries(grp, id, date, added_at, kind, title, payer, amount, currency, effect, doc) VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        )?;
        for e in g["entries"].as_array().into_iter().flatten() {
            done.entries += 1;
            if e["gone"] == true {
                tx.execute("DELETE FROM shared_entries WHERE grp = ? AND id = ?", params![id, text(e, "id")])?;
                continue;
            }
            let (units, theirs) = (|k: &str| e[k].as_i64().unwrap_or(0), text(e, "currency"));
            put.execute(params![
                id, text(e, "id"), text(e, "date"), units("added_at"), text(e, "kind"), text(e, "title"), text(e, "by"),
                units("amount") as f64 / 10f64.powi(digits(theirs)), theirs, effect(e, me),
                as_kept(e)
            ])?;
        }
    }
    tx.commit()?;
    Ok(done)
}

/// An entry as the page wants it: a rate is only worth its room when it was
/// set by hand.
fn as_kept(e: &Value) -> String {
    let mut e = e.clone();
    if let Some(all) = e.as_object_mut() {
        if all.get("rate_src").and_then(Value::as_str) != Some("manual") {
            all.remove("rate");
            all.remove("rate_src");
        }
    }
    e.to_string()
}

/// What an entry does to `me`: up by what they paid for the group, down by
/// their own part of it (the other way round for income).
fn effect(e: &Value, me: &str) -> i64 {
    let sign = if text(e, "kind") == "income" { -1 } else { 1 };
    let paid = if text(e, "by") == me { e["total"].as_i64().unwrap_or(0) } else { 0 };
    sign * (paid - e["owed"][me].as_i64().unwrap_or(0))
}

/// The link was removed: what was read with it goes too.
pub fn forget(conn: &Connection) -> Result<()> {
    if any(conn) {
        conn.execute_batch("DELETE FROM shared_entries; DELETE FROM shared_groups;")?;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub const URL: &str = "https://led.example";

    pub fn entry(id: &str, date: &str, kind: &str, by: &str, total: i64, owed: Value) -> Value {
        json!({"id": id, "kind": kind, "title": format!("{kind} {id}"), "amount": total, "currency": "GBP", "date": date, "by": by,
               "split": {"mode": "equal"}, "rate": 1.0, "rate_src": "same", "total": total, "owed": owed, "added_by": by, "added_at": 1_790_000_000})
    }

    pub fn group(rev: i64, full: bool, entries: Vec<Value>) -> Value {
        json!({"id": "flat", "name": "Flat", "emoji": "🏠", "currency": "GBP", "rev": rev, "me": "ann", "full": full,
               "members": [{"id": "ann", "name": "Ann"}, {"id": "bo", "name": "Bo"}], "tricount": null, "entries": entries})
    }

    #[test]
    fn the_page_has_every_entry_as_led_has_it() {
        let c = crate::db::memory().unwrap();
        assert!(page(&c).is_none(), "no table: no page");
        let mut ramen = entry("2", "2026-03-02", "expense", "bo", 600, json!({"ann": 300, "bo": 300}));
        (ramen["amount"], ramen["currency"], ramen["rate_src"], ramen["rate"]) = (json!(1200), json!("JPY"), json!("manual"), json!(0.005));
        let notheirs = entry("3", "2026-03-04", "expense", "bo", 900, json!({"bo": 900}));
        let mut g = group(5, true, vec![entry("1", "2026-01-05", "expense", "ann", 4000, json!({"ann": 2000, "bo": 2000})), ramen, notheirs]);
        g["usual"] = json!({"ann": 60.0, "bo": 40.0});
        g["members"][1]["gone"] = json!(true);
        take(&c, URL, &answer(vec![g], vec![])).unwrap();
        let p = page(&c).unwrap();
        let g = &p["groups"][0];
        assert_eq!((g["id"].as_str(), g["me"].as_str(), g["digits"].as_i64(), g["usual"]["bo"].as_f64()), (Some("flat"), Some("ann"), Some(2), Some(40.0)));
        assert_eq!(g["members"][1], json!({"id": "bo", "name": "Bo", "gone": true}));
        let ids: Vec<&str> = g["entries"].as_array().unwrap().iter().map(|e| text(e, "id")).collect();
        assert_eq!(ids, ["3", "2", "1"], "newest first, one that isn't theirs too");
        let (ramen, groceries) = (&g["entries"][1], &g["entries"][2]);
        assert_eq!((ramen["rate"].as_f64(), ramen["owed"]["bo"].as_i64()), (Some(0.005), Some(300)));
        assert!(groceries.get("rate").is_none() && groceries["split"]["mode"] == "equal");
    }

    #[test]
    fn an_older_versions_tables_are_read_again() {
        let c = crate::db::memory().unwrap();
        let old = SCHEMA.replace("  trouble  TEXT, ", "  trouble  TEXT  ").lines().filter(|l| !l.starts_with("  doc ")).collect::<Vec<_>>().join("\n");
        c.execute_batch(&old).unwrap();
        c.execute("INSERT INTO shared_groups VALUES ('flat', 'Flat', '', 'GBP', 2, 'ann', '{}', 7, ?, NULL)", [URL]).unwrap();
        c.execute("INSERT INTO shared_entries VALUES ('flat', '1', '2026-01-05', 1, 'expense', 'Old', 'ann', 1, 'GBP', 50)", []).unwrap();
        assert!(held(&c, URL).is_empty() && page(&c).is_none(), "nothing is held as it should be");
        assert_eq!(groups(&c)[0].balance(None), 50, "and the balance stands until it is");
        assert_eq!(take(&c, URL, &answer(vec![], vec![])).unwrap(), Taken::default());
        assert_eq!(groups(&c)[0].balance(None), 50, "an empty answer drops nothing");
        let e = entry("1", "2026-01-05", "expense", "ann", 1000, json!({"ann": 400, "bo": 600}));
        take(&c, URL, &answer(vec![group(7, true, vec![e])], vec![])).unwrap();
        assert_eq!((groups(&c)[0].balance(None), held(&c, URL)["flat"].0), (600, 7));
        assert!(page(&c).is_some());
        // an older version wrote into these tables
        c.execute("UPDATE shared_entries SET doc = NULL", []).unwrap();
        assert!(page(&c).is_none() && held(&c, URL).is_empty() && groups(&c)[0].balance(None) == 600);
    }

    #[test]
    fn an_answer_overtaken_by_a_later_one_is_left_out() {
        let c = crate::db::memory().unwrap();
        let e = |total: i64| entry("1", "2026-01-05", "expense", "ann", total, json!({"bo": total}));
        take(&c, URL, &answer(vec![group(7, true, vec![e(700)])], vec![])).unwrap();
        assert_eq!(take(&c, URL, &answer(vec![group(6, false, vec![e(600)])], vec![])).unwrap(), Taken::default());
        assert_eq!((groups(&c)[0].balance(None), held(&c, URL)["flat"].0), (700, 7));
        // a whole one is the server's word: its ledger was put back from a backup
        take(&c, URL, &answer(vec![group(2, true, vec![e(200)])], vec![])).unwrap();
        assert_eq!((groups(&c)[0].balance(None), held(&c, URL)["flat"].0), (200, 2));
    }

    pub fn answer(groups: Vec<Value>, gone: Vec<&str>) -> Value {
        json!({"name": "Ann", "groups": groups, "gone": gone, "digits": {"GBP": 2, "JPY": 0}})
    }

    #[test]
    fn each_entry_moves_the_balance_by_what_it_did() {
        let c = crate::db::memory().unwrap();
        assert!(!any(&c) && groups(&c).is_empty(), "no table: no groups");
        let mut ramen = entry("3", "2026-03-02", "expense", "bo", 600, json!({"ann": 300, "bo": 300}));
        (ramen["amount"], ramen["currency"]) = (json!(1200), json!("JPY"));
        let all = vec![
            entry("1", "2026-01-05", "expense", "ann", 4000, json!({"ann": 2000, "bo": 2000})),
            entry("2", "2026-02-10", "payment", "bo", 500, json!({"ann": 500})),
            ramen,
            entry("4", "2026-03-03", "income", "ann", 100, json!({"ann": 50, "bo": 50})),
            entry("5", "2026-03-04", "expense", "bo", 900, json!({"bo": 900})),
        ];
        assert_eq!(take(&c, URL, &answer(vec![group(5, true, all)], vec![])).unwrap(), Taken { groups: 1, entries: 5 });
        let g = &groups(&c)[0];
        assert_eq!(g.moves.iter().map(|m| m.effect).collect::<Vec<_>>(), [2000, -500, -300, -50], "one that isn't theirs moves nothing");
        assert_eq!((g.balance(None), g.balance(Some("2026-02-28")), g.money(1150)), (1150, 1500, 11.5));
        assert_eq!((g.moves[2].amount, g.moves[2].currency.as_str()), (1200.0, "JPY"));
        assert_eq!(held(&c, URL)["flat"], (5, "ann".into()));
        assert!(held(&c, "https://other.example").is_empty());
    }

    #[test]
    fn only_what_changed_is_taken_and_nothing_written_without_a_change() {
        let c = crate::db::memory().unwrap();
        let e = |id: &str, total: i64| entry(id, "2026-01-05", "expense", "ann", total, json!({"ann": total / 2, "bo": total / 2}));
        take(&c, URL, &answer(vec![group(2, true, vec![e("1", 1000), e("2", 2000)])], vec![])).unwrap();
        let before = c.total_changes();
        assert_eq!(take(&c, URL, &answer(vec![], vec![])).unwrap(), Taken::default());
        assert_eq!(c.total_changes(), before);
        // one edited, one deleted, one new
        let mut next = group(5, false, vec![e("1", 3000), json!({"id": "2", "gone": true}), e("3", 100)]);
        next["tricount"] = json!({"read": 1, "why": "Tricount said 404"});
        take(&c, URL, &answer(vec![next], vec![])).unwrap();
        let g = &groups(&c)[0];
        assert_eq!((g.balance(None), g.moves.len(), g.trouble.as_deref()), (1550, 2, Some("Tricount said 404")));
        // a whole answer replaces what was held
        take(&c, URL, &answer(vec![group(6, true, vec![e("9", 10)])], vec![])).unwrap();
        assert_eq!(groups(&c)[0].balance(None), 5);
        assert!(take(&c, URL, &answer(vec![json!({"id": "flat"})], vec![])).is_err());
        assert_eq!(groups(&c)[0].balance(None), 5, "an answer that isn't understood changes nothing");
    }

    #[test]
    fn groups_left_and_another_servers_go() {
        let c = crate::db::memory().unwrap();
        let one = |id: &str| {
            let mut g = group(1, true, vec![entry("1", "2026-01-05", "expense", "ann", 1000, json!({"bo": 1000}))]);
            g["id"] = json!(id);
            g
        };
        let entries = |c: &Connection| c.query_row("SELECT COUNT(*) FROM shared_entries", [], |r| r.get::<_, i64>(0)).unwrap();
        take(&c, URL, &answer(vec![one("a"), one("b")], vec![])).unwrap();
        take(&c, URL, &answer(vec![], vec!["a"])).unwrap();
        assert_eq!((groups(&c).len(), entries(&c)), (1, 1));
        take(&c, "https://new.example", &answer(vec![one("c")], vec![])).unwrap();
        assert_eq!((groups(&c)[0].id.as_str(), groups(&c).len(), entries(&c)), ("c", 1, 1));
        forget(&c).unwrap();
        assert!(!any(&c) && entries(&c) == 0);
        forget(&crate::db::memory().unwrap()).unwrap();
    }
}
