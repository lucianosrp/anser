//! Receivables: money the owner paid out but gets back. Deposits held (their
//! own part of them, per counterparty + currency; refunds close the oldest
//! open one), what shared expense groups say is owed
//! (crate::shared: the balance, and every entry that moved it), else the
//! partner's balance worked out from the bank rows (their part of shared bills
//! less what they paid back), and reimbursable office spend (information
//! only); the rules are spelled out in desktop/server/README.md.

use std::sync::OnceLock;

use chrono::{Datelike, NaiveDate};
use regex::Regex;
use serde_json::{json, Value};

use super::fx::{current_fx_rates, get_rate, Rates};
use super::{month_start, next_month, num, title_case, r2, take_chars, ym_of, Ctx};

use crate::shared::{self, Group};

pub use super::store::BankRow as Row;

impl Row {
    fn date10(&self) -> &str {
        take_chars(&self.txn_date, 10)
    }
}

/// counterparty_key: an account number wins; else the first two words that
/// aren't a transfer verb, a reference or a legal suffix.
pub fn counterparty_key(desc: &str) -> String {
    static ACCOUNT_NO: OnceLock<Regex> = OnceLock::new();
    static LEAD: OnceLock<Regex> = OnceLock::new();
    static WORD: OnceLock<Regex> = OnceLock::new();
    let d = desc.to_lowercase();
    let acc = ACCOUNT_NO.get_or_init(|| Regex::new(r"\b\d{2,4}-\d{3,8}-\d{2,4}\b|\b\d{9,}\b").unwrap());
    if let Some(m) = acc.find(&d) {
        return m.as_str().to_string();
    }
    let lead = LEAD.get_or_init(|| {
        Regex::new(r"^(?:(?:cr|dr|fps|payment|transfer|trf|to|from|by)\b[\s:/-]*)+").unwrap()
    });
    let d = lead.replace(d.trim(), "").into_owned();
    let word = WORD.get_or_init(|| Regex::new(r"[a-z][a-z&'.]*").unwrap());
    const STOP: [&str; 7] = ["the", "and", "ltd", "limited", "gmbh", "co", "inc"];
    let words: Vec<&str> = word.find_iter(&d).map(|m| m.as_str()).filter(|w| !STOP.contains(w)).take(2).collect();
    if words.is_empty() { "unknown".into() } else { words.join(" ") }
}

fn label(key: &str) -> String {
    if key.chars().any(|c| c.is_ascii_digit()) { key.to_string() } else { title_case(key) }
}

/// One open deposit after the replay.
#[derive(Clone, Debug)]
pub struct Deposit {
    pub key: String,
    pub currency: String,
    /// what is still out, the owner's part
    pub native: f64,
    pub since: String,
    pub note: Option<String>,
    /// each payment in full, the others' part included
    pub payments: Vec<(String, f64)>,
    pub refunded: f64,
}

/// deposits_held: replay deposit rows chronologically up to `until`
/// (inclusive); outflows open/top up, inflows refund (a differently
/// described payer closes the oldest open deposit in that currency; with
/// nothing open, the refund predates the data and is ignored). Only the
/// owner's `share` of a deposit is theirs to get back: the rest is owed by, and
/// goes back to, whoever shares it.
pub fn deposits_held(rows: &[Row], until: Option<&str>) -> Vec<Deposit> {
    let mut sorted: Vec<&Row> = rows.iter().collect();
    sorted.sort_by(|a, b| (a.txn_date.as_str(), a.id).cmp(&(b.txn_date.as_str(), b.id)));
    let mut open: Vec<Deposit> = Vec::new(); // insertion order: first insertion of a (key, ccy)
    for r in sorted {
        if until.is_some_and(|u| r.date10() > u) {
            break;
        }
        let amt = r.amount.unwrap_or(0.0);
        let key = counterparty_key(&r.description);
        let pos = open.iter().position(|s| s.key == key && s.currency == r.currency);
        if amt < 0.0 {
            let fresh = Deposit {
                key: key.clone(),
                currency: r.currency.clone(),
                native: 0.0,
                since: r.date10().to_string(),
                note: None,
                payments: vec![],
                refunded: 0.0,
            };
            let i = match pos {
                Some(i) if open[i].native > 1e-9 => i,
                Some(i) => {
                    open[i] = fresh; // re-assignment keeps the slot
                    i
                }
                None => {
                    open.push(fresh);
                    open.len() - 1
                }
            };
            let st = &mut open[i];
            st.native += -amt * r.share1().clamp(0.0, 1.0);
            st.payments.push((r.date10().to_string(), r2(-amt)));
            if st.note.as_deref().is_none_or(str::is_empty) {
                st.note = r.note.clone();
            }
        } else if amt > 0.0 {
            let mut target = pos.filter(|&i| open[i].native > 1e-9);
            if target.is_none() {
                let d = r.date10();
                let mut best: Option<usize> = None;
                for (i, s) in open.iter().enumerate() {
                    if s.currency == r.currency && s.native > 1e-9 && s.since.as_str() <= d
                        && best.is_none_or(|b| s.since < open[b].since)
                    {
                        best = Some(i);
                    }
                }
                target = best;
            }
            let Some(t) = target else { continue };
            let back = (amt * r.share1().clamp(0.0, 1.0)).min(open[t].native);
            open[t].native -= back;
            open[t].refunded += back;
        }
    }
    open.into_iter().filter(|s| s.native > 0.005).collect()
}

/// A deposit the home setup says came back: (currency, the one-off's date,
/// returned on).
pub type Return = (String, String, String);

/// The home setting's deposit one-offs that have a `returned_on`. Nothing
/// without a setting, so the receivables are then what the rows say.
pub fn returns(ctx: &Ctx) -> Vec<Return> {
    let Ok(Some(v)) = crate::profile::setting(ctx.conn, anser_core::home::SETTING_KEY) else { return vec![] };
    let Some(home) = anser_core::home::HomeSetup::parse(&v) else { return vec![] };
    let base = super::fx::base_currency(ctx.conn);
    let ccy = home.currency.as_deref().map(str::trim).filter(|c| !c.is_empty()).unwrap_or(&base).to_uppercase();
    home.oneoffs
        .iter()
        .filter(|o| o.kind == "deposit")
        .filter_map(|o| Some((ccy.clone(), o.date.clone().filter(|d| !d.trim().is_empty())?, o.returned_on.clone().filter(|d| !d.trim().is_empty())?)))
        .collect()
}

/// Close the held deposits the setup says were returned on or before
/// `as_of`: the one in that currency opened within a month of the one-off's
/// date. Each return closes one deposit.
pub fn without_returned(held: Vec<Deposit>, returned: &[Return], as_of: &str) -> Vec<Deposit> {
    let mut held = held;
    for (ccy, date, _) in returned.iter().filter(|r| r.2.as_str() <= as_of) {
        if let Some(i) = held.iter().position(|d| d.currency.eq_ignore_ascii_case(ccy) && anser_core::home::near(&d.since, date)) {
            held.remove(i);
        }
    }
    held
}

/// partner_balance.
pub fn partner_balance(rows: &[Row], rates: &Rates, until: Option<&str>, is_partner: &dyn Fn(&str) -> bool) -> Value {
    let mut rows: Vec<&Row> = rows.iter().filter(|r| until.is_none_or(|u| r.date10() <= u)).collect();
    rows.sort_by(|a, b| a.txn_date.cmp(&b.txn_date));
    let shared: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|r| r.amount.unwrap_or(0.0) < 0.0 && r.share.is_some_and(|s| s < 1.0))
        .collect();
    if shared.is_empty() {
        return json!({"amount_hkd": 0.0, "since": null, "shared_hkd": 0.0, "repaid_hkd": 0.0,
                      "paid_to_partner_hkd": 0.0, "shared_rows": 0, "last_repayment": null,
                      "note": "starts with the first shared bill"});
    }
    let since = shared[0].date10().to_string();
    let hkd = |r: &Row| r.amount.unwrap_or(0.0).abs() * rates.rate(&r.currency, r.ym());
    let their_part = shared.iter().fold(0.0, |a, r| a + (1.0 - r.share.unwrap_or(1.0).max(0.0)) * hkd(r));
    let partner: Vec<&Row> = rows
        .iter()
        .copied()
        .filter(|r| r.category.as_deref().is_some_and(is_partner) && r.date10() >= since.as_str())
        .collect();
    let amt = |r: &Row| r.amount.unwrap_or(0.0);
    let repaid = partner.iter().filter(|r| amt(r) > 0.0).fold(0.0, |a, r| a + hkd(r));
    let paid_out = partner.iter().filter(|r| amt(r) < 0.0).fold(0.0, |a, r| a + hkd(r));
    let last_in = partner.iter().filter(|r| amt(r) > 0.0).map(|r| r.date10()).max();
    let owes = their_part - repaid + paid_out;
    let n = shared.len();
    json!({"amount_hkd": num(r2(owes)), "since": since, "shared_hkd": num(r2(their_part)),
           "repaid_hkd": num(r2(repaid)), "paid_to_partner_hkd": num(r2(paid_out)),
           "shared_rows": n, "last_repayment": last_in,
           "note": format!("their part of {n} shared bill{} since {since}, less what they paid back",
                           if n != 1 { "s" } else { "" })})
}

/// reimbursable_spend: net office spend YTD and trailing 12 months.
pub fn reimbursable_spend(rows: &[Row], rates: &Rates, today: NaiveDate, category: &str) -> Value {
    let ytd_from = format!("{:04}-01-01", today.year());
    let t12_from = (today - chrono::Duration::days(365)).to_string();
    let total = |frm: &str| {
        r2(rows
            .iter()
            .filter(|r| r.date10() >= frm)
            .fold(0.0, |a, r| a + -r.amount.unwrap_or(0.0) * rates.rate(&r.currency, r.ym())))
    };
    let (ytd, t12) = (total(&ytd_from), total(&t12_from));
    // average over the months actually billed in the window, not a flat 12
    let span: Vec<&str> = rows.iter().filter(|r| r.date10() >= t12_from.as_str()).map(|r| r.ym()).collect();
    let n = match (span.iter().min(), span.iter().max()) {
        (Some(first), Some(last)) => {
            let p = |s: &str| s[..4].parse::<i64>().unwrap_or(0) * 12 + s[5..7].parse::<i64>().unwrap_or(0);
            p(last) - p(first) + 1
        }
        _ => 0,
    };
    let last_charge = rows.iter().filter(|r| r.amount.unwrap_or(0.0) < 0.0).map(|r| r.date10()).max();
    json!({"category": category, "ytd_hkd": num(ytd), "t12m_hkd": num(t12),
           "monthly_avg_hkd": num(if n != 0 { r2(t12 / n as f64) } else { 0.0 }), "months": n,
           "last_charge": last_charge,
           "note": "repaid inside salary, so what is still outstanding can't be read from the data; \
                    shown for information, not counted in net worth"})
}

/// The newest changes a group is sent with; all of them are in the db.
const CHANGES: usize = 200;
/// An entry put in this long after its day says when it was: the balance moved
/// then, not on that day.
const LATE_DAYS: i64 = 3;

/// A shared expense group as the pages show it: what it owes the owner (they
/// owe it: negative), at each month's end, and the changes that made it so,
/// newest first, each with the balance after it.
fn shared_group(g: &Group, rate: Option<f64>, today: NaiveDate) -> Value {
    let name = |m: &str| g.people.get(m).cloned().unwrap_or_default();
    let mut after = 0;
    let mut months: Vec<(String, i64)> = Vec::new();
    let mut changes: Vec<Value> = Vec::with_capacity(g.moves.len());
    for m in &g.moves {
        after += m.effect;
        let ym = take_chars(&m.date, 7);
        match months.last_mut() {
            Some(last) if last.0 == ym => last.1 = after,
            _ => months.push((ym.to_string(), after)),
        }
        let added = chrono::DateTime::from_timestamp(m.added_at, 0).map(|t| t.date_naive());
        let late = added.filter(|a| m.date.parse::<NaiveDate>().is_ok_and(|d| (*a - d).num_days() > LATE_DAYS));
        changes.push(json!({
            "date": m.date, "added": late.map(|d| d.to_string()), "kind": m.kind, "title": m.title,
            "by": (m.payer != g.me).then(|| name(&m.payer)), "amount": num(r2(m.amount)), "currency": m.currency,
            "effect": num(g.money(m.effect)), "after": num(g.money(after))}));
    }
    let total = changes.len();
    changes.reverse();
    changes.truncate(CHANGES);
    let native = g.money(after);
    json!({
        "key": g.id, "name": g.name, "emoji": g.emoji, "currency": g.currency,
        "people": g.people.iter().filter(|(m, _)| **m != g.me).map(|(_, n)| n).collect::<Vec<_>>(),
        "native_amount": num(native), "amount_hkd": num(rate.map_or(0.0, |r| r2(native * r))), "no_fx": rate.is_none(),
        "url": g.url, "trouble": g.trouble,
        "months": every_month(&months, today).into_iter().map(|(ym, b)| json!([ym, num(g.money(b))])).collect::<Vec<_>>(),
        "changes": changes, "changes_total": total,
    })
}

/// (month, balance at its end) for every month from the first (ten years back
/// at most) to this one: a month without entries keeps the balance before it.
/// An entry dated ahead counts now, as it does in the group.
fn every_month(moved: &[(String, i64)], today: NaiveDate) -> Vec<(String, i64)> {
    let Some(mut m) = moved.first().and_then(|(ym, _)| format!("{ym}-01").parse::<NaiveDate>().ok()) else { return vec![] };
    let now = ym_of(today);
    m = m.max(month_start(today) - chrono::Duration::days(3650));
    m = month_start(m);
    let mut out = Vec::new();
    loop {
        let ym = ym_of(m);
        if ym >= now {
            out.push((now, moved.last().map_or(0, |l| l.1)));
            return out;
        }
        let upto = moved.partition_point(|(x, _)| *x <= ym);
        out.push((ym, moved[upto - 1].1));
        m = next_month(m);
    }
}

struct Loaded {
    /// they have the balance between the people in them, so none is worked
    /// out from the bank rows
    shared: Vec<Group>,
    deposit: Vec<Row>,
    partner: Vec<Row>,
    office: Vec<Row>,
    /// the categories that are the partner settling up (kind partner)
    partner_cats: std::collections::HashSet<String>,
    reimbursed_name: String,
}

/// Anything a receivable comes from (deposits held, a shared group, a partner's
/// share, spend to be reimbursed): the Owed page and the receivables tiles need one.
pub fn has_rows(ctx: &Ctx) -> bool {
    shared::any(ctx.conn) || load(ctx).is_ok_and(|l| !(l.deposit.is_empty() && l.partner.is_empty() && l.office.is_empty()))
}

fn load(ctx: &Ctx) -> anyhow::Result<Loaded> {
    let bank = ctx.bank();
    let flags = ctx.flags();
    let pick = |f: &dyn Fn(&Row) -> bool| bank.iter().filter(|b| f(b)).cloned().collect::<Vec<Row>>();
    let shared = shared::groups(ctx.conn);
    Ok(Loaded {
        deposit: pick(&|b| b.category.as_deref().is_some_and(|c| flags.is_deposit(c))),
        partner: if !shared.is_empty() { vec![] } else { pick(&|b| {
            b.category.as_deref().is_some_and(|c| flags.is_partner(c)) || (b.share.is_some_and(|s| s < 1.0) && b.amount.is_some_and(|a| a < 0.0))
        }) },
        shared,
        office: pick(&|b| b.category.as_deref().is_some_and(|c| flags.is_reimbursable(c))),
        partner_cats: bank.iter().filter_map(|b| b.category.as_deref()).filter(|c| flags.is_partner(c)).map(String::from).collect(),
        reimbursed_name: flags.reimbursed_name(),
    })
}

/// Receivables now. `fx_now` values the open deposits
/// (default: the latest cached rates, network-free).
pub fn compute(ctx: &Ctx, fx_now: Option<&[(String, f64)]>) -> anyhow::Result<Value> {
    let today = ctx.today;
    let rows = load(ctx)?;
    let rates = ctx.rates();
    let owned;
    let fx_now = match fx_now {
        Some(f) => f,
        None => {
            owned = current_fx_rates(ctx, false);
            &owned
        }
    };
    let base = rates.base().to_string();
    let now_rate = |ccy: &str| if ccy == base { Some(1.0) } else { get_rate(fx_now, ccy) };
    let held = without_returned(deposits_held(&rows.deposit, None), &returns(ctx), &today.to_string());
    let mut deposits: Vec<(String, Value, f64)> = held
        .into_iter()
        .map(|s| {
            let r = now_rate(&s.currency);
            let amount_hkd = match r {
                Some(r) if r != 0.0 => r2(s.native * r),
                _ => 0.0,
            };
            let v = json!({
                "key": format!("deposit_{}", s.key).replace(' ', "_"), "label": label(&s.key),
                "note": s.note, "currency": s.currency, "native_amount": num(r2(s.native)),
                "amount_hkd": num(amount_hkd), "no_fx": r.is_none(), "since": s.since,
                "payments": s.payments.iter().map(|(d, n)| json!({"date": d, "native": num(*n)})).collect::<Vec<_>>(),
                "refunded_native": num(r2(s.refunded))});
            (s.since.clone(), v, amount_hkd)
        })
        .collect();
    deposits.sort_by(|a, b| a.0.cmp(&b.0));
    let partner = partner_balance(&rows.partner, &rates, None, &|c| rows.partner_cats.contains(c));
    let shared: Vec<Value> = rows.shared.iter().map(|g| shared_group(g, now_rate(&g.currency).filter(|r| *r != 0.0), today)).collect();
    let shared_hkd = r2(shared.iter().fold(0.0, |a, g| a + g["amount_hkd"].as_f64().unwrap_or(0.0)));
    let deposits_hkd = r2(deposits.iter().fold(0.0, |a, d| a + d.2));
    let p_amt = partner.get("amount_hkd").and_then(Value::as_f64).unwrap_or(0.0);
    let mut out = json!({
        "as_of": today.to_string(),
        "total_hkd": num(r2(deposits_hkd + shared_hkd + p_amt)),
        "deposits_hkd": num(deposits_hkd),
        "deposits": deposits.into_iter().map(|d| d.1).collect::<Vec<_>>(),
        "partner": partner,
        "reimbursements": reimbursable_spend(&rows.office, &rates, today, &rows.reimbursed_name),
    });
    if !shared.is_empty() {
        out["shared_hkd"] = num(shared_hkd);
        out["shared"] = json!(shared);
    }
    Ok(out)
}

/// (key, label, currency, native, hkd) net-worth rows.
pub fn by_source(rec: &Value, base: &str) -> Vec<(String, String, String, f64, f64)> {
    let s = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let f = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    let mut out: Vec<_> = rec
        .get("deposits")
        .and_then(Value::as_array)
        .map(|ds| {
            ds.iter()
                .map(|d| (s(d, "key"), format!("Deposit · {}", s(d, "label")), s(d, "currency"),
                          f(d, "native_amount"), f(d, "amount_hkd")))
                .collect()
        })
        .unwrap_or_default();
    for g in rec["shared"].as_array().into_iter().flatten().filter(|g| f(g, "native_amount") != 0.0) {
        out.push((format!("shared_{}", s(g, "key")), format!("Shared · {}", s(g, "name")), s(g, "currency"), f(g, "native_amount"), f(g, "amount_hkd")));
    }
    let p = f(&rec["partner"], "amount_hkd");
    if p.abs() > 0.005 {
        out.push(("partner_balance".into(), "Partner balance".into(), base.to_string(), p, p));
    }
    out
}

/// Receivables at each month's end (deposits and shared groups at
/// that month's rate, the partner balance at each row's own rate).
pub fn monthly_hkd(ctx: &Ctx, months: &[NaiveDate]) -> anyhow::Result<Vec<f64>> {
    let rows = load(ctx)?;
    if rows.deposit.is_empty() && rows.partner.is_empty() && rows.shared.is_empty() {
        return Ok(vec![0.0; months.len()]);
    }
    let rates = ctx.rates();
    let returned = returns(ctx);
    let this_month = ym_of(ctx.today);
    Ok(months
        .iter()
        .map(|m| {
            let end = (next_month(*m) - chrono::Duration::days(1)).to_string();
            let ym = ym_of(*m);
            let dep = without_returned(deposits_held(&rows.deposit, Some(&end)), &returned, &end)
                .iter()
                .fold(0.0, |a, s| a + s.native * rates.rate(&s.currency, &ym));
            let p = partner_balance(&rows.partner, &rates, Some(&end), &|c| rows.partner_cats.contains(c))["amount_hkd"].as_f64().unwrap_or(0.0);
            // this month as it is now, an entry dated ahead included
            let until = (ym < this_month).then_some(end.as_str());
            let shared = rows.shared.iter().fold(0.0, |a, g| a + g.money(g.balance(until)) * rates.rate(&g.currency, &ym));
            r2(dep + shared + p)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{self, NewBankTxn};

    fn deposit(since: &str) -> Deposit {
        Deposit { key: "landlord".into(), currency: "HKD".into(), native: 2400.0, since: since.into(), note: None, payments: vec![], refunded: 0.0 }
    }

    #[test]
    fn a_setups_return_closes_the_matching_deposit_only() {
        let back = vec![("HKD".to_string(), "2026-01-02".to_string(), "2026-06-30".to_string())];
        let held = vec![deposit("2026-01-03"), deposit("2025-05-01")];
        let left = without_returned(held.clone(), &back, "2026-07-01");
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].since, "2025-05-01", "the one within a month of the date goes");
        assert_eq!(without_returned(held.clone(), &back, "2026-06-29").len(), 2, "not yet returned that day");
        assert_eq!(without_returned(held.clone(), &[("EUR".into(), "2026-01-02".into(), "2026-02-01".into())], "2026-07-01").len(), 2, "another currency");
        assert_eq!(without_returned(held.clone(), &[], "2026-07-01").len(), 2, "no setting: untouched");
        let once = vec![back[0].clone(), back[0].clone()];
        assert_eq!(without_returned(vec![deposit("2026-01-03"), deposit("2026-01-05")], &once, "2026-07-01").len(), 0, "each return closes one");
        assert_eq!(without_returned(vec![deposit("2026-01-03")], &once, "2026-07-01").len(), 0);
    }

    #[test]
    fn a_shared_group_has_the_balance_and_its_changes() {
        use crate::shared::tests::{answer, entry, group, URL};
        let c = db::memory().unwrap();
        // a shared bill of their own bank rows, which would make a partner balance
        db::insert_bank_transactions(&c, &[NewBankTxn {
            source: "n26".into(), account: "main".into(), currency: "HKD".into(), txn_date: "2026-01-02".into(), amount: Some(-1000.0), balance: None,
            description: "RENT".into(), raw_hash: "rent".into(), source_file: "f.csv".into(), ingested_at: 1,
        }]).unwrap();
        c.execute("UPDATE bank_transactions SET category = 'Rent', share = 0.6", []).unwrap();
        c.execute("INSERT INTO fx_rates(base, quote, month, rate, fetched_at) VALUES ('GBP','HKD','2026-01-01',10,1),('GBP','HKD','2026-02-01',11,1)", []).unwrap();
        let mut ctx = Ctx::offline(&c);
        ctx.today = "2026-03-20".parse().unwrap();
        let fx = [("GBP".to_string(), 12.0)];
        assert_eq!(compute(&ctx, Some(&fx)).unwrap()["partner"]["amount_hkd"], 400.0, "no group: worked out from the rows");

        let mut late = entry("3", "2026-01-20", "expense", "ann", 1000, json!({"ann": 0, "bo": 1000}));
        late["added_at"] = json!(1_773_964_800); // 20 Mar 2026
        let mut on_time = entry("1", "2026-01-05", "expense", "ann", 4000, json!({"ann": 2000, "bo": 2000}));
        on_time["added_at"] = json!(1_767_657_600); // 6 Jan 2026
        let ahead = entry("4", "2026-04-02", "payment", "bo", 500, json!({"ann": 500}));
        crate::shared::take(&c, URL, &answer(vec![group(3, true, vec![on_time, late, ahead])], vec![])).unwrap();
        let ctx = { let mut x = Ctx::offline(&c); x.today = ctx.today; x };
        let v = compute(&ctx, Some(&fx)).unwrap();
        assert_eq!((v["total_hkd"].as_f64(), v["partner"]["amount_hkd"].as_f64()), (Some(300.0), Some(0.0)), "the group alone says it");
        let g = &v["shared"][0];
        assert_eq!((g["native_amount"].as_f64(), g["people"].clone(), g["no_fx"].clone()), (Some(25.0), json!(["Bo"]), json!(false)));
        assert_eq!(g["months"], json!([["2026-01", 30.0], ["2026-02", 30.0], ["2026-03", 25.0]]));
        let line = |i: usize| (g["changes"][i]["effect"].as_f64().unwrap(), g["changes"][i]["after"].as_f64().unwrap());
        assert_eq!((line(0), line(1), line(2)), ((-5.0, 25.0), (10.0, 30.0), (20.0, 20.0)), "newest first, with the balance after each");
        assert_eq!((g["changes"][0]["by"].as_str(), g["changes"][1]["by"].as_str()), (Some("Bo"), None));
        assert_eq!((g["changes"][1]["added"].as_str(), g["changes"][2]["added"].as_str()), (Some("2026-03-20"), None), "put in much later than its day");
        assert_eq!(by_source(&v, "HKD"), [("shared_flat".to_string(), "Shared · Flat".to_string(), "GBP".to_string(), 25.0, 300.0)]);
        assert!(has_rows(&ctx));
        let months: Vec<NaiveDate> = ["2025-12-01", "2026-01-01", "2026-02-01", "2026-03-01"].iter().map(|d| d.parse().unwrap()).collect();
        assert_eq!(monthly_hkd(&ctx, &months).unwrap(), [0.0, 300.0, 330.0, 275.0], "each month's end at its own rate");
        // no rate for it: named, not guessed
        let v = compute(&ctx, Some(&[])).unwrap();
        assert_eq!((v["shared"][0]["no_fx"].clone(), v["shared"][0]["native_amount"].as_f64(), v["total_hkd"].as_f64()), (json!(true), Some(25.0), Some(0.0)));
    }

    fn conn_with_deposit() -> rusqlite::Connection {
        let c = db::memory().unwrap();
        db::insert_bank_transactions(&c, &[NewBankTxn {
            source: "n26".into(), account: "main".into(), currency: "HKD".into(), txn_date: "2026-01-02".into(), amount: Some(-2400.0), balance: None,
            description: "RENTAL DEPOSIT LINDEN".into(), raw_hash: "dep1".into(), source_file: "f.csv".into(), ingested_at: 1,
        }]).unwrap();
        c.execute("UPDATE bank_transactions SET category = 'Deposit'", []).unwrap();
        c
    }

    #[test]
    fn a_shared_deposit_counts_for_the_owners_part() {
        let c = conn_with_deposit();
        c.execute("UPDATE bank_transactions SET share = 0.6", []).unwrap();
        assert_eq!(held(&c, "2026-09-01"), (1440.0, 1));
        let v = compute(&Ctx::offline(&c), Some(&[])).unwrap();
        assert_eq!(v["deposits"][0]["payments"], json!([{"date": "2026-01-02", "native": 2400.0}]), "what was paid, in full");
        // no shared group: the partner owes the rest, and the whole counts once
        assert_eq!((v["partner"]["amount_hkd"].as_f64(), v["total_hkd"].as_f64()), (Some(960.0), Some(2400.0)));
        assert_eq!(monthly_hkd(&Ctx::offline(&c), &["2026-07-01".parse().unwrap()]).unwrap(), [2400.0]);
        // all of it comes back: nothing is held any more
        db::insert_bank_transactions(&c, &[NewBankTxn {
            source: "n26".into(), account: "main".into(), currency: "HKD".into(), txn_date: "2026-08-02".into(), amount: Some(2400.0), balance: None,
            description: "LINDEN".into(), raw_hash: "back".into(), source_file: "f.csv".into(), ingested_at: 1,
        }]).unwrap();
        c.execute("UPDATE bank_transactions SET category = 'Deposit' WHERE raw_hash = 'back'", []).unwrap();
        assert_eq!(held(&c, "2026-09-01"), (0.0, 0));
    }

    fn held(c: &rusqlite::Connection, today: &str) -> (f64, usize) {
        let mut ctx = Ctx::offline(c);
        ctx.today = today.parse().unwrap();
        let v = compute(&ctx, Some(&[])).unwrap();
        (v["deposits_hkd"].as_f64().unwrap(), v["deposits"].as_array().unwrap().len())
    }

    #[test]
    fn receivables_with_and_without_returned_on() {
        let c = conn_with_deposit();
        assert_eq!(held(&c, "2026-09-01"), (2400.0, 1), "no setting: the rows alone");
        let home = |back: serde_json::Value| serde_json::json!({"mode": "rent", "oneoffs": [{"kind": "deposit", "amount": 2400.0, "date": "2026-01-02", "returned_on": back}]});
        crate::profile::put_setting(&c, "home", &home(serde_json::Value::Null)).unwrap();
        assert_eq!(held(&c, "2026-09-01"), (2400.0, 1), "a setting without returned_on changes nothing");
        crate::profile::put_setting(&c, "home", &home(serde_json::json!("2026-08-15"))).unwrap();
        assert_eq!(held(&c, "2026-09-01"), (0.0, 0), "returned: no longer owed");
        assert_eq!(held(&c, "2026-08-01"), (2400.0, 1), "still held before the day it came back");
        crate::profile::put_setting(&c, "home", &serde_json::json!({"mode": "rent", "oneoffs": [{"kind": "deposit", "amount": 1.0, "date": "2025-01-02", "returned_on": "2025-06-01"}]})).unwrap();
        assert_eq!(held(&c, "2026-09-01"), (2400.0, 1), "a one-off for another deposit leaves this one");
        // the month-end series follows the same rule
        crate::profile::put_setting(&c, "home", &home(serde_json::json!("2026-08-15"))).unwrap();
        let ctx = Ctx::offline(&c);
        let months: Vec<chrono::NaiveDate> = ["2026-07-01", "2026-08-01", "2026-09-01"].iter().map(|d| d.parse().unwrap()).collect();
        let m = monthly_hkd(&ctx, &months).unwrap();
        assert_eq!((m[0] > 0.0, m[1], m[2]), (true, 0.0, 0.0), "held at July's end, closed by August's");
    }
}
