//! A bank's answer as rows: per transaction its day, amount and the name the
//! category rules look at, and what an account is called.
//!
//! N26 and Revolut have the source of their exports, and the same names,
//! dates and wording. Every other bank gets a source of its own,
//! `bank_<name>`, unless its files are read by a format of the owner's:
//! places.rs finds the ledger.

use std::collections::{BTreeMap, HashMap};

use chrono::NaiveDate;
use md5::{Digest, Md5};
use serde_json::Value;

use super::state::Account;

/// Sources of banks Anser has no export parser of start with this.
pub const PREFIX: &str = "bank_";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    N26,
    Revolut,
    Other,
}

pub fn style(bank: &str) -> Style {
    match bank.trim().to_lowercase().as_str() {
        "n26" => Style::N26,
        b if b.starts_with("revolut") => Style::Revolut,
        _ => Style::Other,
    }
}

/// The ledger source of a bank.
pub fn source(bank: &str) -> String {
    match style(bank) {
        Style::N26 => "n26".into(),
        Style::Revolut => "revolut_new".into(),
        Style::Other => {
            let plain: String = bank.to_lowercase().chars().map(plain).collect();
            format!("{PREFIX}{}", plain.split(' ').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("_"))
        }
    }
}

/// A letter without its accent, a space for what isn't a letter or a digit:
/// source keys are plain.
fn plain(c: char) -> char {
    const FOLD: [(&str, char); 14] = [
        ("àáâäãåąā", 'a'), ("çćč", 'c'), ("ďđ", 'd'), ("èéêëęěēė", 'e'), ("ìíîïīį", 'i'), ("łľļ", 'l'), ("ñńňņ", 'n'), ("òóôöõøőō", 'o'),
        ("řŕ", 'r'), ("śšşșß", 's'), ("ťţț", 't'), ("ùúûüůűūų", 'u'), ("ýÿ", 'y'), ("źżž", 'z'),
    ];
    if c.is_ascii_alphanumeric() {
        return c;
    }
    FOLD.iter().find(|(all, _)| all.contains(c)).map_or(' ', |f| f.1)
}

/// An account as the approval lists it.
pub fn account(v: &Value) -> Account {
    let s = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
    let id = v.get("account_id");
    let number = id.and_then(|i| i.get("iban")).and_then(Value::as_str)
        .or_else(|| id.and_then(|i| i.get("other")).and_then(|o| o.get("identification")).and_then(Value::as_str))
        .unwrap_or("");
    let digits: Vec<char> = number.chars().filter(|c| c.is_alphanumeric()).collect();
    let tail = digits[digits.len().saturating_sub(4)..].iter().collect();
    // `name` is the holder's: `details` is what they called the account
    Account { uid: s("uid"), hash: s("identification_hash"), name: s("details"), currency: s("currency"), product: s("product"), tail, ..Default::default() }
}

/// What the bank calls an account, or what to call one it has no name for.
pub fn name(bank: &str, a: &Account) -> String {
    match style(bank) {
        Style::Revolut => a.currency.clone(),
        _ if !a.name.is_empty() => a.name.clone(),
        Style::N26 if is_current(a) => "Main Account".into(),
        Style::N26 => format!("Space {}", a.tail).trim_end().into(),
        Style::Other if !a.product.is_empty() => a.product.clone(),
        Style::Other => "Account".into(),
    }
}

/// N26's one account that isn't a Space.
fn is_current(a: &Account) -> bool {
    a.product.contains("Current Account") || a.name == "Main Account"
}

/// A currency code; None where the bank names none ("XXX": an account of
/// several).
fn code(s: &str) -> Option<String> {
    let c = s.trim().to_uppercase();
    (c.len() == 3 && c != "XXX" && c.bytes().all(|b| b.is_ascii_uppercase())).then_some(c)
}

/// The currency an account's own ledger is in: what the bank says, else the
/// one most of its rows have, else its balance's.
pub fn currency(a: &Account, rows: &[Value], balances: &[Balance]) -> String {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for c in rows.iter().filter_map(|v| code(at(v, &["transaction_amount", "currency"]))) {
        *count.entry(c).or_default() += 1;
    }
    code(&a.currency).or_else(|| count.into_iter().max_by_key(|c| c.1).map(|c| c.0))
        .or_else(|| balances.iter().map(|b| b.currency.clone()).find(|c| !c.is_empty()))
        .unwrap_or_else(|| "EUR".into())
}

/// One transaction as the bank tells it.
#[derive(Debug, Clone, PartialEq)]
pub struct Fed {
    /// its account's identification hash
    pub of: String,
    pub currency: String,
    pub day: NaiveDate,
    pub amount: f64,
    pub description: String,
    /// the same whenever the bank sends this transaction again
    pub hash: String,
}

/// One transaction, before the other accounts are looked at.
struct Raw<'a> {
    of: usize,
    currency: String,
    day: NaiveDate,
    cents: i64,
    amount: f64,
    /// who the money went to or came from
    who: String,
    lines: Vec<&'a str>,
    code: &'a str,
    sub: &'a str,
    hash: String,
}

fn at<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    path.iter().try_fold(v, |v, k| v.get(k)).and_then(Value::as_str).unwrap_or("").trim()
}

fn cents(x: f64) -> i64 {
    (x * 100.0).round() as i64
}

fn number(v: &Value, path: &[&str]) -> Option<f64> {
    at(v, path).parse().ok().filter(|x: &f64| x.is_finite())
}

/// An amount with its sign: the indicator's, else its own.
fn signed(x: f64, v: &Value) -> f64 {
    match at(v, &["credit_debit_indicator"]) {
        "DBIT" => -x.abs(),
        "CRDT" => x.abs(),
        _ => x,
    }
}

/// `own`: the currency of the account's ledger.
fn raw<'a>(style: Style, of: usize, hash: &str, own: &str, v: &'a Value) -> Option<Raw<'a>> {
    // only what is booked; a card check is a transaction of nothing
    if !matches!(at(v, &["status"]), "BOOK" | "") {
        return None;
    }
    let amount = signed(number(v, &["transaction_amount", "amount"]).filter(|a| *a != 0.0)?, v);
    let out = amount < 0.0;
    let currency = code(at(v, &["transaction_amount", "currency"])).unwrap_or_else(|| own.to_string());
    // Revolut's exports are dated by the day the money left
    let order = if style == Style::Revolut { ["value_date", "booking_date", "transaction_date"] } else { ["booking_date", "value_date", "transaction_date"] };
    let day = order.iter().find_map(|k| at(v, &[k]).get(..10)?.parse().ok())?;
    let who = at(v, &[if out { "creditor" } else { "debtor" }, "name"]).to_string();
    let lines: Vec<&str> = v.get("remittance_information").and_then(Value::as_array)
        .map(|l| l.iter().filter_map(Value::as_str).map(str::trim).filter(|s| !s.is_empty()).collect()).unwrap_or_default();
    // a reference alone doesn't tell: a refund may carry its purchase's, a
    // standing order the same one every month
    let reference = at(v, &["entry_reference"]);
    let what = if reference.is_empty() { format!("{who}|{}", lines.join(" ")) } else { reference.to_string() };
    let hash = format!("{hash}|{day}|{} {currency}|{what}", cents(amount));
    Some(Raw { of, currency, day, cents: cents(amount), amount, who, lines, code: at(v, &["bank_transaction_code", "code"]),
               sub: at(v, &["bank_transaction_code", "sub_code"]), hash })
}

fn md5(s: &str) -> String {
    hex::encode(Md5::digest(s.as_bytes()))
}

/// N26's own name for a move between two of the owner's accounts: the other
/// one. "From Garden to Main Account", seen from either side.
fn other_side(line: &str, own: &str, out: bool) -> Option<String> {
    let rest = line.strip_prefix("From ")?;
    let other = if out { rest.strip_prefix(own)?.strip_prefix(" to ")? } else { rest.strip_suffix(own)?.strip_suffix(" to ")? };
    Some(other.trim().to_string()).filter(|s| !s.is_empty())
}

fn is_round_up(r: &Raw) -> bool {
    r.who.is_empty() && r.lines.iter().any(|l| l.to_lowercase().contains("round-up"))
}

/// Every account's transactions (each list newest first, as banks send them),
/// oldest first. `own`: the currency of each account's own ledger, by its hash.
pub fn read(bank: &str, accounts: &[(&Account, &[Value])], own: &BTreeMap<String, String>) -> Vec<Fed> {
    let style = style(bank);
    let names: Vec<String> = accounts.iter().map(|(a, _)| name(bank, a)).collect();
    let own: Vec<String> = accounts.iter().map(|(a, rows)| own.get(&a.hash).cloned().unwrap_or_else(|| currency(a, rows, &[]))).collect();
    let ledger = |i: usize| names[i].as_str();
    let mut all: Vec<Raw> = Vec::new();
    for (i, (a, rows)) in accounts.iter().enumerate() {
        all.extend(rows.iter().rev().filter_map(|v| raw(style, i, &a.hash, &own[i], v)));
    }
    // two alike on one day are two: the second is counted
    let mut seen: HashMap<String, u32> = HashMap::new();
    for r in &mut all {
        let n = seen.entry(r.hash.clone()).or_insert(0);
        *n += 1;
        r.hash = md5(&if *n > 1 { format!("{}|{n}", r.hash) } else { r.hash.clone() });
    }

    // the owner's moves between their N26 accounts name nobody: the other
    // side is the same amount the same day in another account
    let main = accounts.iter().position(|(a, _)| is_current(a));
    let mut partner: Vec<Option<usize>> = vec![None; all.len()];
    if style == Style::N26 {
        let mut open: HashMap<(NaiveDate, i64), Vec<usize>> = HashMap::new();
        for (i, r) in all.iter().enumerate() {
            if !r.who.is_empty() || is_round_up(r) {
                continue;
            }
            let waiting = open.entry((r.day, -r.cents)).or_default();
            let hit = waiting.iter().position(|&j| all[j].of != r.of && all[j].lines == r.lines)
                .or_else(|| waiting.iter().position(|&j| all[j].of != r.of));
            match hit {
                Some(k) => {
                    let j = waiting.remove(k);
                    (partner[i], partner[j]) = (Some(all[j].of), Some(r.of));
                }
                None => open.entry((r.day, r.cents)).or_default().push(i),
            }
        }
    }

    let describe = |i: usize, r: &Raw| -> String {
        let out = r.cents < 0;
        let last = r.lines.last().copied().unwrap_or("");
        let whole = r.lines.join(" ");
        let text = match style {
            Style::Revolut => match r.code {
                "TRANSFER" if !r.who.is_empty() => format!("Transfer {} {}", if out { "to" } else { "from" }, r.who),
                _ if last.is_empty() => r.who.clone(),
                _ => last.strip_prefix("Refund from ").unwrap_or(last).to_string(),
            },
            Style::N26 if r.who.is_empty() => {
                if is_round_up(r) {
                    main.filter(|m| *m != r.of).map_or(whole, |m| ledger(m).to_string())
                } else if r.sub == "INTR" || r.sub == "TAXE" {
                    String::new() // as in N26's exports: the rules know both by their sign
                } else if r.sub == "FEES" {
                    "N26".into()
                } else {
                    other_side(&whole, &accounts[r.of].0.name, out)
                        .or_else(|| partner[i].map(|o| ledger(o).to_string()))
                        .or_else(|| main.filter(|m| *m != r.of).map(|m| ledger(m).to_string()))
                        .unwrap_or(whole)
                }
            }
            _ if r.who.is_empty() => whole,
            _ => r.who.clone(),
        };
        text.chars().take(200).collect()
    };

    let mut out: Vec<Fed> = all.iter().enumerate().map(|(i, r)| Fed {
        of: accounts[r.of].0.hash.clone(),
        currency: r.currency.clone(),
        day: r.day,
        amount: r.amount,
        description: describe(i, r),
        hash: r.hash.clone(),
    }).collect();
    // N26 books a round-up into its Space and says so in the account it came
    // from on that day at most: that side is added, or called what it will be
    // once it is gone there
    if let Some(m) = main.filter(|_| style == Style::N26) {
        let mut said: Vec<usize> = all.iter().enumerate().filter(|(_, r)| r.of == m && r.cents < 0 && is_round_up(r)).map(|x| x.0).collect();
        for r in all.iter().filter(|r| r.of != m && r.cents > 0 && is_round_up(r)) {
            let (description, hash) = (ledger(r.of).to_string(), md5(&format!("round-up|{}", r.hash)));
            if let Some(k) = said.iter().position(|&i| (all[i].day, -all[i].cents) == (r.day, r.cents)) {
                let i = said.remove(k);
                (out[i].description, out[i].hash) = (description, hash);
                continue;
            }
            out.push(Fed { of: accounts[m].0.hash.clone(), currency: own[m].clone(), day: r.day, amount: -r.amount, description, hash });
        }
    }
    out.sort_by_key(|f| f.day);
    out
}

/// What the bank says an account holds in one currency.
#[derive(Debug, Clone, PartialEq)]
pub struct Balance {
    /// "": the account's own
    pub currency: String,
    pub amount: f64,
    /// the last day it counts; None: everything booked so far
    pub day: Option<NaiveDate>,
}

/// One balance per currency: what is booked now, before the last closing
/// day's, before what counts what is still coming.
pub fn balances(v: &Value) -> Vec<Balance> {
    const KINDS: [&str; 5] = ["ITBD", "CLBD", "XPCD", "ITAV", "CLAV"];
    let mut best: BTreeMap<String, (usize, Balance)> = BTreeMap::new();
    for b in v.get("balances").and_then(Value::as_array).into_iter().flatten() {
        let Some(x) = number(b, &["balance_amount", "amount"]) else { continue };
        let kind = at(b, &["balance_type"]);
        let rank = KINDS.iter().position(|k| *k == kind).unwrap_or(KINDS.len());
        let currency = code(at(b, &["balance_amount", "currency"])).unwrap_or_default();
        if best.get(&currency).is_none_or(|x| rank < x.0) {
            let day = matches!(kind, "CLBD" | "CLAV" | "PRCD").then(|| at(b, &["reference_date"]).get(..10)?.parse().ok()).flatten();
            best.insert(currency.clone(), (rank, Balance { currency, amount: signed(x, b), day }));
        }
    }
    best.into_values().map(|b| b.1).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::collections::HashSet;

    fn acc(hash: &str, name: &str, product: &str) -> Account {
        Account { uid: format!("uid-{hash}"), hash: hash.into(), name: name.into(), currency: "EUR".into(), product: product.into(), ..Default::default() }
    }

    fn read_all(bank: &str, accounts: &[(Account, Vec<Value>)]) -> Vec<Fed> {
        read(bank, &accounts.iter().map(|(a, r)| (a, &r[..])).collect::<Vec<_>>(), &BTreeMap::new())
    }

    fn txn(day: &str, amount: f64, who: &str, line: &str, code: (&str, &str)) -> Value {
        let out = amount < 0.0;
        let mut v = json!({"status": "BOOK", "booking_date": day, "value_date": day, "credit_debit_indicator": if out { "DBIT" } else { "CRDT" },
            "transaction_amount": {"amount": format!("{:.2}", amount.abs()), "currency": "EUR"},
            "bank_transaction_code": {"code": code.0, "sub_code": code.1}, "remittance_information": [line]});
        if !who.is_empty() {
            v[if out { "creditor" } else { "debtor" }] = json!({"name": who});
        }
        v
    }

    #[test]
    fn n26_moves_between_spaces_name_the_other_side() {
        const MOVE: (&str, &str) = ("ICDT", "ESCT");
        let accounts = vec![
            (acc("m", "Main Account", "Individual Current Account"), vec![
                txn("2026-05-05", -4.9, "", "N26 Smart Membership", ("MDOP", "FEES")),
                txn("2026-05-04", 500.0, "", "Monthly Rule", MOVE),
                txn("2026-05-03", 80.0, "", "From Old Space to Main Account", MOVE),
                txn("2026-05-02", -3.5, "Example Bakery", "", ("CCRD", "POSD")),
                txn("2026-05-02", -3.5, "Example Bakery", "", ("CCRD", "POSD")),
                txn("2026-04-30", -0.2, "", "2x Round-up", MOVE),
            ]),
            (acc("s", "Garden", "Individual Space"), vec![
                txn("2026-05-04", -500.0, "", "Monthly Rule", MOVE),
                txn("2026-05-02", 0.5, "", "2x Round-up", ("RCDT", "ESCT")),
                txn("2026-04-30", 0.2, "", "2x Round-up", ("RCDT", "ESCT")),
            ]),
            (acc("i", "Instant Savings", "Individual Instant Saving"), vec![
                txn("2026-05-01", -0.26, "", "", ("MDOP", "TAXE")),
                txn("2026-05-01", 1.0, "", "", ("MCOP", "INTR")),
            ]),
        ];
        let rows = read_all("N26", &accounts);
        let got: Vec<(&str, f64, &str)> = rows.iter().map(|r| (r.of.as_str(), r.amount, r.description.as_str())).collect();
        assert_eq!(got, [
            ("m", -0.2, "Garden"), ("s", 0.2, "Main Account"),
            ("i", 1.0, ""), ("i", -0.26, ""),
            ("m", -3.5, "Example Bakery"), ("m", -3.5, "Example Bakery"),
            ("s", 0.5, "Main Account"), ("m", -0.5, "Garden"),
            ("m", 80.0, "Old Space"),
            ("m", 500.0, "Garden"), ("s", -500.0, "Main Account"),
            ("m", -4.9, "N26"),
        ]);
        let ids: HashSet<&str> = rows.iter().map(|r| r.hash.as_str()).collect();
        assert_eq!(ids.len(), rows.len(), "every row has its own identity");
        assert_eq!(rows, read_all("N26", &accounts), "and keeps it");
        // the next day the main account says nothing of the round-up any more
        let mut later = accounts.clone();
        later[0].1.pop();
        let ids_of = |rows: &[Fed]| rows.iter().map(|r| (r.hash.clone(), r.description.clone())).collect::<HashSet<_>>();
        assert_eq!(ids_of(&read_all("N26", &later)), ids_of(&rows), "it is still that one");
    }

    #[test]
    fn revolut_reads_like_its_export() {
        let mut card = txn("2026-05-02", -3.1, "Example Cafe 123456", "Example Cafe", ("CARD_PAYMENT", ""));
        card["value_date"] = json!("2026-05-03");
        card["entry_reference"] = json!("r1");
        let mut refund = txn("2026-05-04", 3.1, "ALEX EXAMPLE", "Refund from Example Cafe", ("CARD_REFUND", ""));
        refund["entry_reference"] = json!("r1");
        let mut pending = card.clone();
        pending["status"] = json!("PDNG");
        let check = txn("2026-05-02", 0.0, "Example Cafe", "Example Cafe", ("CARD_PAYMENT", ""));
        let accounts = vec![(acc("e", "", ""), vec![
            refund, card, pending, check,
            txn("2026-05-01", -8.0, "Sam Example", "To Sam E", ("TRANSFER", "")),
            txn("2026-05-01", 100.0, "ALEX EXAMPLE", "Payment from Alex Example", ("TOPUP", "")),
        ])];
        let rows = read_all("Revolut", &accounts);
        let got: Vec<(String, f64, &str)> = rows.iter().map(|r| (r.day.to_string(), r.amount, r.description.as_str())).collect();
        assert_eq!(got, [("2026-05-01".into(), 100.0, "Payment from Alex Example"), ("2026-05-01".into(), -8.0, "Transfer to Sam Example"),
                         ("2026-05-03".into(), -3.1, "Example Cafe"), ("2026-05-04".into(), 3.1, "Example Cafe")]);
        assert_ne!(rows[2].hash, rows[3].hash, "a refund isn't its purchase");
    }

    #[test]
    fn what_a_bank_and_its_accounts_are_called() {
        assert_eq!((source("N26").as_str(), source("Revolut").as_str(), source("Crédit Agricole (Paris)").as_str()),
                   ("n26", "revolut_new", "bank_credit_agricole_paris"));
        let got = account(&json!({"uid": "u", "identification_hash": "h", "currency": "EUR", "name": "Alex Example", "details": null,
                                  "product": "Giro", "account_id": {"iban": "DE00 1234 5678", "other": null}}));
        assert_eq!((got.name.as_str(), got.tail.as_str(), name("ING", &got).as_str()), ("", "5678", "Giro"), "the holder's name isn't the account's");
        assert_eq!(name("N26", &acc("m", "", "Individual Current Account")), "Main Account", "whatever the bank leaves out");
        assert_eq!(name("N26", &Account { tail: "5678".into(), ..acc("s", "", "Individual Space") }), "Space 5678");
        assert_eq!((name("ING", &acc("x", "", "")).as_str(), name("Revolut", &acc("e", "", "")).as_str()), ("Account", "EUR"));
    }

    #[test]
    fn a_balance_is_the_booked_one_of_each_currency() {
        let b = |k: &str, x: &str, c: &str| json!({"balance_type": k, "balance_amount": {"amount": x, "currency": c}, "reference_date": "2026-05-04"});
        let of = |l: &[Value]| balances(&json!({"balances": l})).into_iter().map(|b| (b.currency, b.amount, b.day.map(|d| d.to_string()))).collect::<Vec<_>>();
        assert_eq!(of(&[b("ITAV", "5", "EUR"), b("CLBD", "4.50", "EUR")]), [("EUR".into(), 4.5, Some("2026-05-04".into()))]);
        assert_eq!(of(&[b("CLBD", "4.50", "EUR"), b("ITBD", "7", "EUR")]), [("EUR".into(), 7.0, None)], "now before the last closing");
        assert_eq!(of(&[b("ITBD", "7", "USD"), b("ITAV", "3", "EUR")]), [("EUR".into(), 3.0, None), ("USD".into(), 7.0, None)]);
        assert_eq!(of(&[b("XYZ", "-7.10", "XXX")]), [("".into(), -7.1, None)]);
        assert_eq!(of(&[b("ITBD", "NaN", "EUR"), b("ITBD", "", "EUR")]), []);
        assert!(balances(&json!({})).is_empty());
    }

    #[test]
    fn each_row_has_its_own_currency_and_sign() {
        let mut usd = txn("2026-05-02", -8.0, "Hotel", "", ("", ""));
        usd["transaction_amount"]["currency"] = json!("USD");
        let mut bare = txn("2026-05-03", 12.0, "Shop", "", ("", ""));
        bare["credit_debit_indicator"] = Value::Null;
        bare["transaction_amount"]["amount"] = json!("-12.00");
        let own = Account { currency: "XXX".into(), ..acc("g", "Giro", "") };
        let rows = read_all("ING", &[(own.clone(), vec![bare, usd, txn("2026-05-01", 100.0, "Employer", "", ("", ""))])]);
        let got: Vec<(&str, f64)> = rows.iter().map(|r| (r.currency.as_str(), r.amount)).collect();
        assert_eq!(got, [("EUR", 100.0), ("USD", -8.0), ("EUR", -12.0)]);
        assert_eq!(currency(&own, &[], &[Balance { currency: "SEK".into(), amount: 1.0, day: None }]), "SEK");
    }

    #[test]
    fn a_reference_used_every_month_is_not_one_payment() {
        let rent = |day: &str| {
            let mut v = txn(day, -500.0, "Landlord", "", ("", ""));
            v["entry_reference"] = json!("standing-1");
            v
        };
        let rows = read_all("ING", &[(acc("g", "Giro", ""), vec![rent("2026-05-01"), rent("2026-04-01")])]);
        assert!(rows.len() == 2 && rows[0].hash != rows[1].hash);
    }
}
