//! Year in review: one calendar year (or the running one, to date) told from
//! the bundle (income, spending, categories, net worth, investing: the
//! server's numbers, as on the Spending page) and the ledger (merchants,
//! purchases, trips, BTC buys, fun facts). UI-free.

use std::collections::{BTreeSet, HashMap};

use chrono::NaiveDate;
use serde_json::Value;

use crate::bundle::Bundle;
use crate::dca::{self, Scope};
use crate::drill;
use crate::ledger::{Kind, Ledger};
use crate::travel::Trip;

const TOP_CATEGORIES: usize = 8;
const TOP_MERCHANTS: usize = 8;
const BIGGEST: usize = 6;
const COFFEE: [&str; 9] = ["coffee", "starbucks", "arabica", "espresso", "caffe", "caffè", "cafe", "café", "cafè"];
/// "café" that isn't coffee (a Hong Kong fast-food chain)
const NOT_COFFEE: [&str; 2] = ["de coral", "decoral"];

#[derive(Debug, Clone, PartialEq)]
pub struct MonthRow {
    /// "YYYY-MM"
    pub month: String,
    pub income: f64,
    pub spend: f64,
    pub invested: f64,
}

impl MonthRow {
    /// The share of the month's income kept, %; None without income.
    pub fn savings_rate(&self) -> Option<f64> {
        (self.income > 0.).then(|| (self.income - self.spend) / self.income * 100.)
    }
}

/// What the investments did over a year, with the money put in taken out:
/// from the year before's last month-end to the year's last one.
#[derive(Debug, Clone, PartialEq)]
pub struct YearReturn {
    /// value at the start (0 when the investing began in the year)
    pub start: f64,
    pub end: f64,
    /// money put in over the year (less what came out)
    pub added: f64,
    /// what the markets (and currencies, less fees) made: end - start - added
    pub gain: f64,
    /// `gain` over the money at work on average: the start, plus what was
    /// added for the part of the year it was in (a modified Dietz return,
    /// each month's money taken as put in mid-month); None when that is nothing
    pub pct: Option<f64>,
    /// the gain since the investing began, up to `through`; None when it
    /// began in the year, where it is `gain`
    pub since_start: Option<f64>,
    /// the last month-end counted ("YYYY-MM")
    pub through: String,
}

/// [`YearReturn`] for `year` from the investments' month-ends
/// ([`crate::invest::all_split`]: value and money in to date). None
/// without a month-end in the year.
pub fn year_return(split: &[crate::invest::MonthSplit], year: i32) -> Option<YearReturn> {
    year_return_through(split, year, 12)
}

/// [`year_return`] up to the month `last` (1-12) at the latest: two years
/// set against each other over the same months.
pub fn year_return_through(split: &[crate::invest::MonthSplit], year: i32, last: u32) -> Option<YearReturn> {
    let (y, start_key) = (format!("{year:04}"), format!("{:04}-12", year - 1));
    let last_key = format!("{year:04}-{last:02}");
    let mut months: Vec<_> = split.iter().filter(|m| m.month.starts_with(&y) && m.month <= last_key).collect();
    months.sort_by(|a, b| a.month.cmp(&b.month));
    let end = *months.last()?;
    let before = split.iter().find(|m| m.month == start_key).filter(|m| m.value > 0.5 || m.money_in.abs() > 0.5);
    let (start, start_in) = before.map_or((0., 0.), |m| (m.value, m.money_in));
    let added = end.money_in - start_in;
    let gain = end.value - start - added;
    // the months that count begin with the first money
    let number = |m: &str| m.get(5..7).and_then(|n| n.parse::<f64>().ok()).unwrap_or(0.);
    let first = if before.is_some() { 1. } else { months.iter().find(|m| m.money_in.abs() > 0.5).map_or(1., |m| number(&m.month)) };
    let last = number(&end.month);
    let (mut base, mut money_in) = (start, start_in);
    for m in &months {
        base += (m.money_in - money_in) * (last - number(&m.month) + 0.5) / (last - first + 1.);
        money_in = m.money_in;
    }
    Some(YearReturn {
        start, end: end.value, added, gain,
        pct: (base > 1.).then(|| gain / base * 100.),
        since_start: before.map(|_| end.value - end.money_in),
        through: end.month.clone(),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct CategoryRow {
    pub category: String,
    pub hkd: f64,
    /// `hkd` over the compared (complete) months only
    pub compared: f64,
    /// the same months of the year before
    pub prev: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MerchantRow {
    pub name: String,
    /// the merchant key, for a search
    pub key: String,
    pub hkd: f64,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct BtcYear {
    pub buys: usize,
    pub usd: f64,
    pub btc: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Streak {
    pub days: i64,
    pub start: String,
    pub end: String,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Review {
    pub year: i32,
    /// the running year: everything is "to date"
    pub ytd: bool,
    /// the months covered, oldest first (the running month included when ytd)
    pub months: Vec<MonthRow>,
    pub income: f64,
    pub spending: f64,
    /// The last month set against the year before (1-12): 12 for a complete
    /// year, the last complete one of the running year, 0 in its January.
    pub compare_through: u32,
    /// this year's spending and income over those months (the running month
    /// is in `spending` and `income`, never in a comparison)
    pub compared_spending: f64,
    pub compared_income: f64,
    /// spending over the same months of the year before
    pub prev_spending: Option<f64>,
    pub prev_income: Option<f64>,
    /// month-end net worth: the end of the year before, then each month of this one
    pub net_worth: Vec<(String, f64)>,
    pub categories: Vec<CategoryRow>,
    pub merchants: Vec<MerchantRow>,
    /// ledger indices of the biggest single spending rows
    pub biggest: Vec<usize>,
    pub trips: Vec<usize>,
    pub trip_days: i64,
    pub travel_hkd: f64,
    pub funds_hkd: f64,
    pub broker_hkd: f64,
    pub crypto_hkd: f64,
    pub btc: BtcYear,
    pub coffee_count: usize,
    pub coffee_hkd: f64,
    /// bank and card rows
    pub txn_count: usize,
    pub spending_count: usize,
    /// (name, key, visits)
    pub most_visited: Option<(String, String, usize)>,
    pub no_spend: Option<Streak>,
    /// the last date the streak and counts look at
    pub through: String,
}

impl Review {
    pub fn saved(&self) -> f64 {
        self.income - self.spending
    }
    pub fn savings_rate(&self) -> Option<f64> {
        (self.income > 0.).then(|| self.saved() / self.income * 100.)
    }
    /// The rate over the compared months, to set against [`Self::prev_savings_rate`].
    pub fn compared_savings_rate(&self) -> Option<f64> {
        (self.compared_income > 0.).then(|| (self.compared_income - self.compared_spending) / self.compared_income * 100.)
    }
    /// "Jan–Nov": the months compared.
    pub fn compared_months(&self) -> Option<String> {
        const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        match self.compare_through {
            0 => None,
            1 => Some(M[0].to_string()),
            n => Some(format!("{}–{}", M[0], M.get(n as usize - 1)?)),
        }
    }
    /// The year before's rate over the same months, when comparable.
    pub fn prev_savings_rate(&self) -> Option<f64> {
        let (i, s) = (self.prev_income?, self.prev_spending?);
        (i > 0.).then(|| (i - s) / i * 100.)
    }
    /// Each finished month's rate and the year's so far (income and spending
    /// summed to that month), %; a month without income has no rate of its
    /// own. The running month is left out: its pay usually hasn't come yet.
    pub fn savings_rate_trend(&self) -> Vec<(String, Option<f64>, Option<f64>)> {
        let (mut inc, mut out) = (0., 0.);
        self.complete_months().map(|m| {
            inc += m.income;
            out += m.spend;
            (m.month.clone(), m.savings_rate(), (inc > 0.).then(|| (inc - out) / inc * 100.))
        }).collect()
    }
    pub fn invested(&self) -> f64 {
        self.funds_hkd + self.broker_hkd + self.crypto_hkd
    }
    /// (start, end) net worth
    pub fn net_worth_change(&self) -> Option<(f64, f64)> {
        Some((self.net_worth.first()?.1, self.net_worth.last()?.1))
    }
    /// completed months only: a running month would always be the cheapest
    fn complete_months(&self) -> impl Iterator<Item = &MonthRow> {
        self.months.iter().filter(|m| !self.ytd || month_no(&m.month) <= self.compare_through)
    }
    pub fn priciest_month(&self) -> Option<&MonthRow> {
        self.complete_months().max_by(|a, b| a.spend.total_cmp(&b.spend))
    }
    pub fn cheapest_month(&self) -> Option<&MonthRow> {
        self.complete_months().filter(|m| m.spend > 0.).min_by(|a, b| a.spend.total_cmp(&b.spend))
    }
    pub fn avg_month_spend(&self) -> f64 {
        let (n, s) = self.complete_months().fold((0, 0.), |(n, s), m| (n + 1, s + m.spend));
        if n > 0 { s / n as f64 } else { 0. }
    }
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

fn n(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.)
}

fn year_of(date: &str) -> i32 {
    date.get(..4).and_then(|y| y.parse().ok()).unwrap_or(0)
}

/// "2026-03" -> 3
fn month_no(ym: &str) -> u32 {
    ym.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(0)
}

/// Years with spending data, newest first.
pub fn years(b: &Bundle) -> Vec<i32> {
    let ys: BTreeSet<i32> = b.arr(&["spending", "trend"]).iter().map(|t| year_of(s(t, "month"))).filter(|y| *y > 0).collect();
    ys.into_iter().rev().collect()
}

/// The year the page opens on: the last complete one (else the running one).
pub fn default_year(b: &Bundle, today: NaiveDate) -> Option<i32> {
    let this = year_of(&today.format("%Y").to_string());
    let ys = years(b);
    ys.iter().copied().find(|y| *y < this).or_else(|| ys.first().copied())
}

/// "sushiro" -> "Sushiro", "city super" -> "City Super"
pub fn title(key: &str) -> String {
    key.split(' ')
        .map(|w| {
            let mut c = w.chars();
            c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn is_coffee(desc: &str) -> bool {
    let d = desc.to_lowercase();
    COFFEE.iter().any(|k| d.contains(k)) && !NOT_COFFEE.iter().any(|k| d.contains(k))
}

/// Longest run of whole days in `[from, to]` with no spending row.
fn no_spend_streak(days: &BTreeSet<NaiveDate>, from: NaiveDate, to: NaiveDate) -> Option<Streak> {
    let mut best: Option<(i64, NaiveDate, NaiveDate)> = None;
    let mut prev = from.pred_opt()?;
    for d in days.iter().copied().filter(|d| *d >= from && *d <= to).chain(to.succ_opt()) {
        let gap = (d - prev).num_days() - 1;
        if gap > 0 && best.is_none_or(|b| gap > b.0) {
            best = Some((gap, prev.succ_opt()?, d.pred_opt()?));
        }
        prev = d;
    }
    best.map(|(days, a, b)| Streak { days, start: a.format("%Y-%m-%d").to_string(), end: b.format("%Y-%m-%d").to_string() })
}

pub fn build(b: &Bundle, ledger: &Ledger, trips: &[Trip], year: i32, today: NaiveDate) -> Review {
    let ytd = year_of(&today.format("%Y").to_string()) == year;
    let y = format!("{year:04}");
    let py = format!("{:04}", year - 1);

    // ---- income, spending, invested: the bundle's months ----
    let trend = b.arr(&["spending", "trend"]);
    let months: Vec<MonthRow> = trend.iter().filter(|t| s(t, "month").starts_with(&y)).map(|t| MonthRow {
        month: s(t, "month").to_string(), income: n(t, "income"), spend: n(t, "spend"),
        invested: n(t, "invested") + n(t, "invested_crypto"),
    }).collect();
    // the year before, over the same complete months (all of it for a
    // complete year); the running month would be set against a whole one
    let running = today.format("%Y-%m").to_string();
    let compare_through = if ytd { months.iter().filter(|m| m.month < running).map(|m| month_no(&m.month)).max().unwrap_or(0) } else { 12 };
    let compared: Vec<&MonthRow> = months.iter().filter(|m| month_no(&m.month) <= compare_through).collect();
    let compared_spending = compared.iter().map(|m| m.spend).sum();
    let compared_income = compared.iter().map(|m| m.income).sum();
    let in_prev = |m: &str| m.starts_with(&py) && month_no(m) <= compare_through;
    let prev: Vec<&Value> = trend.iter().filter(|t| in_prev(s(t, "month"))).collect();
    // a year before with fewer months (the ledger starting mid-year) isn't comparable
    let (prev_spending, prev_income) = if prev.is_empty() || prev.len() < compared.len() {
        (None, None)
    } else {
        (Some(prev.iter().map(|t| n(t, "spend")).sum()), Some(prev.iter().map(|t| n(t, "income")).sum()))
    };
    let income = months.iter().map(|m| m.income).sum();
    let spending = months.iter().map(|m| m.spend).sum();
    let crypto_hkd = trend.iter().filter(|t| s(t, "month").starts_with(&y)).map(|t| n(t, "invested_crypto")).sum();

    // ---- categories against the year before ----
    let mut cur: HashMap<String, f64> = HashMap::new();
    let mut before: HashMap<String, f64> = HashMap::new();
    let mut cur_compared: HashMap<String, f64> = HashMap::new();
    for c in b.arr(&["spending", "by_category"]) {
        let m = s(c, "month");
        if m.starts_with(&y) {
            if month_no(m) <= compare_through {
                *cur_compared.entry(s(c, "category").to_string()).or_default() += n(c, "hkd");
            }
            *cur.entry(s(c, "category").to_string()).or_default() += n(c, "hkd");
        } else if in_prev(m) && prev_spending.is_some() {
            *before.entry(s(c, "category").to_string()).or_default() += n(c, "hkd");
        }
    }
    let mut categories: Vec<CategoryRow> = cur.into_iter().filter(|(_, v)| *v > 0.5)
        .map(|(c, v)| CategoryRow {
            prev: before.get(&c).copied().or(prev_spending.map(|_| 0.)),
            compared: cur_compared.get(&c).copied().unwrap_or(0.),
            category: c,
            hkd: v,
        })
        .collect();
    categories.sort_by(|a, b| b.hkd.total_cmp(&a.hkd));
    categories.truncate(TOP_CATEGORIES);

    // ---- net worth: end of the year before, then each month-end ----
    let rows = b.arr(&["overview", "sheet", "rows"]);
    let mut net_worth: Vec<(String, f64)> = Vec::new();
    let start_key = format!("{py}-12");
    if let Some(r) = rows.iter().find(|r| s(r, "month") == start_key) {
        net_worth.push((start_key, n(r, "total_hkd")));
    }
    net_worth.extend(rows.iter().filter(|r| s(r, "month").starts_with(&y)).map(|r| (s(r, "month").to_string(), n(r, "total_hkd"))));

    // ---- the ledger's year ----
    let through = if ytd { today.format("%Y-%m-%d").to_string() } else { format!("{y}-12-31") };
    let in_year = |d: &str| d.starts_with(&y) && d <= through.as_str();
    let mut merchants: HashMap<String, (f64, usize)> = HashMap::new();
    let mut spend_days: BTreeSet<NaiveDate> = BTreeSet::new();
    let (mut coffee_count, mut coffee_hkd, mut txn_count, mut spending_count) = (0, 0., 0, 0);
    let mut broker_hkd = 0.;
    let mut spend_rows: Vec<(f64, usize)> = Vec::new();
    for (i, e) in ledger.entries.iter().enumerate() {
        if !in_year(&e.date) {
            continue;
        }
        match e.kind {
            Kind::Broker => broker_hkd += -e.hkd.unwrap_or(0.),
            Kind::Bank | Kind::Card => txn_count += 1,
            Kind::Crypto => {}
        }
        if !drill::is_spending(e) {
            continue;
        }
        let v = -drill::my_hkd(e).unwrap_or(0.);
        spending_count += 1;
        spend_rows.push((v, i));
        if let Ok(d) = NaiveDate::parse_from_str(&e.date, "%Y-%m-%d") {
            spend_days.insert(d);
        }
        if is_coffee(&e.description) {
            coffee_count += 1;
            coffee_hkd += v;
        }
        // a place you chose: not the rent or a loan, cash from a machine
        let cat = e.category.to_lowercase();
        let place = !crate::categories::obligation(&e.category) && !cat.contains("cash") && !cat.contains("atm");
        let key = drill::merchant_key(&e.description);
        if place && !key.is_empty() {
            let m = merchants.entry(key).or_default();
            m.0 += v;
            m.1 += 1;
        }
    }
    spend_rows.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
    let biggest = spend_rows.iter().take(BIGGEST).map(|(_, i)| *i).collect();
    let most_visited = merchants.iter()
        .max_by(|a, b| a.1.1.cmp(&b.1.1).then(b.0.cmp(a.0)))
        .map(|(k, (_, c))| (title(k), k.clone(), *c));
    let mut merchant_rows: Vec<MerchantRow> = merchants.into_iter()
        .map(|(k, (v, c))| MerchantRow { name: title(&k), key: k, hkd: v, count: c })
        .collect();
    merchant_rows.sort_by(|a, b| b.hkd.total_cmp(&a.hkd).then(a.key.cmp(&b.key)));
    merchant_rows.truncate(TOP_MERCHANTS);
    let from = NaiveDate::from_ymd_opt(year, 1, 1);
    let to = NaiveDate::parse_from_str(&through, "%Y-%m-%d").ok();
    // only over the span the ledger covers (no rows before the first ingest isn't a streak)
    let first_row = ledger.entries.iter().filter(|e| matches!(e.kind, Kind::Bank | Kind::Card)).map(|e| e.date.as_str()).min()
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    let last_row = ledger.entries.iter().filter(|e| matches!(e.kind, Kind::Bank | Kind::Card)).map(|e| e.date.as_str()).max()
        .and_then(|d| NaiveDate::parse_from_str(d, "%Y-%m-%d").ok());
    let no_spend = match (from, to) {
        (Some(f), Some(t)) => {
            let f = first_row.map_or(f, |r| f.max(r));
            let t = last_row.map_or(t, |r| t.min(r));
            (f <= t).then(|| no_spend_streak(&spend_days, f, t)).flatten()
        }
        _ => None,
    };

    // ---- trips that started this year ----
    let trip_ix: Vec<usize> = trips.iter().enumerate().filter(|(_, t)| in_year(&t.start)).map(|(i, _)| i).collect();
    let trip_days = trip_ix.iter().map(|&i| trips[i].days()).sum();
    let travel_hkd = trip_ix.iter().map(|&i| trips[i].total_hkd()).sum();

    // ---- investing: fund purchases (bundle), broker trades (ledger), crypto (bundle) ----
    let funds_hkd = b.arr(&["flexinvest", "purchases"]).iter().filter(|p| in_year(s(p, "date"))).map(|p| n(p, "hkd")).sum();
    let btc = dca::analyze(ledger, None, Scope::All)
        .map(|d| d.buys.iter().filter(|x| in_year(&x.date)).fold(BtcYear::default(), |mut a, x| {
            a.buys += 1;
            a.usd += x.cost;
            a.btc += x.qty;
            a
        }))
        .unwrap_or_default();

    Review {
        year, ytd, months, income, spending, compare_through, compared_spending, compared_income, prev_spending, prev_income, net_worth, categories,
        merchants: merchant_rows, biggest, trips: trip_ix, trip_days, travel_hkd, funds_hkd, broker_hkd,
        crypto_hkd, btc, coffee_count, coffee_hkd, txn_count, spending_count, most_visited, no_spend, through,
    }
}

#[cfg(test)]
mod tests {
    use crate::invest::MonthSplit;

    fn ms(month: &str, value: f64, money_in: f64) -> MonthSplit {
        MonthSplit { month: month.into(), value, money_in, ..Default::default() }
    }

    #[test]
    fn a_year_return_takes_the_money_put_in_out() {
        let split = [ms("2025-11", 900., 900.), ms("2025-12", 1000., 950.), ms("2026-06", 1500., 1250.), ms("2026-08", 1700., 1350.)];
        let r = year_return(&split, 2026).unwrap();
        assert_eq!((r.start, r.end, r.added, r.gain, r.through.as_str()), (1000., 1700., 400., 300., "2026-08"));
        // 300 over 1000, 300 in for 2.5 of the 8 months and 100 for half a one
        assert!((r.pct.unwrap() - 300. / (1000. + 300. * 2.5 / 8. + 100. * 0.5 / 8.) * 100.).abs() < 1e-9);
        // 50 ahead before the year, 300 in it
        assert_eq!(r.since_start, Some(350.));
        // investing begun in the year: from nothing
        let r = year_return(&split, 2025).unwrap();
        assert_eq!((r.start, r.added, r.gain, r.since_start), (0., 950., 50., None));
        // the year counts from its first money: November and December
        assert!((r.pct.unwrap() - 50. / (900. * 1.5 / 2. + 50. * 0.5 / 2.) * 100.).abs() < 1e-9);
        assert!(year_return(&split, 2024).is_none());
    }

    #[test]
    fn money_put_in_late_counts_for_little() {
        // 10,000 put in in December lost 500: over the 1,000 there all year
        // it would be half; over 6,000 (half of what was added) 8%
        let split = [ms("2025-12", 1000., 800.), ms("2026-11", 1000., 800.), ms("2026-12", 10_500., 10_800.)];
        let r = year_return(&split, 2026).unwrap();
        assert_eq!((r.gain, r.since_start), (-500., Some(-300.)));
        assert!((r.pct.unwrap() + 500. / (1000. + 10_000. * 0.5 / 12.) * 100.).abs() < 1e-9);
        // everything taken out in January: nothing at work to measure against
        let split = [ms("2025-12", 100., 1000.), ms("2026-01", 0., 0.), ms("2026-12", 5., 0.)];
        assert_eq!(year_return(&split, 2026).unwrap().pct, None);
    }

    #[test]
    fn the_savings_rate_runs_through_the_year() {
        let row = |m: &str, i: f64, s: f64| MonthRow { month: m.into(), income: i, spend: s, invested: 0. };
        let r = Review { months: vec![row("2026-01", 100., 50.), row("2026-02", 0., 30.), row("2026-03", 100., 120.)],
            income: 200., spending: 200., compared_income: 200., compared_spending: 200., prev_income: Some(100.), prev_spending: Some(75.), ..Default::default() };
        let t = r.savings_rate_trend();
        assert_eq!((t[0].1, t[0].2), (Some(50.), Some(50.)));
        assert_eq!((t[1].1, t[1].2), (None, Some(20.)));
        assert_eq!((t[2].1, t[2].2), (Some(-20.), Some(0.)));
        assert_eq!(r.prev_savings_rate(), Some(25.));
    }
    use super::*;
    use crate::ledger::Entry;

    fn e(kind: Kind, date: &str, desc: &str, cat: &str, amount: f64) -> Entry {
        Entry {
            kind, date: date.into(), source: "card".into(), account: String::new(), description: desc.into(),
            category: cat.into(), amount, currency: "HKD".into(), hkd: Some(amount), share: 1., haystack: String::new(), raw_hash: String::new(), part: 0, detail: String::new(),
        }
    }

    fn bundle() -> Bundle {
        Bundle(serde_json::json!({
            "spending": {
                "trend": [
                    {"month": "2024-11", "income": 100.0, "spend": 50.0},
                    {"month": "2024-12", "income": 100.0, "spend": 80.0},
                    {"month": "2025-01", "income": 200.0, "spend": 120.0, "invested": 10.0, "invested_crypto": 5.0},
                    {"month": "2025-02", "income": 200.0, "spend": 60.0, "invested_crypto": 7.0},
                ],
                "by_category": [
                    {"month": "2024-12", "category": "Dining", "hkd": 40.0},
                    {"month": "2025-01", "category": "Dining", "hkd": 70.0},
                    {"month": "2025-02", "category": "Travel", "hkd": 30.0},
                ]
            },
            "overview": {"sheet": {"rows": [
                {"month": "2024-12", "total_hkd": 1000.0}, {"month": "2025-01", "total_hkd": 1100.0},
                {"month": "2025-02", "total_hkd": 1250.0},
            ]}},
            "flexinvest": {"purchases": [{"date": "2025-01-10", "hkd": 10.0}, {"date": "2024-05-01", "hkd": 99.0}]}
        }))
    }

    fn ledger() -> Ledger {
        Ledger { categories: Vec::new(), rules: Vec::new(), data_rev: 0, income: Vec::new(), trades: Vec::new(), bars: Default::default(), coins: Vec::new(), entries: vec![
            e(Kind::Card, "2025-02-20", "STARBUCKS COFFEE (1234 SHA TIN HK", "Dining", -40.),
            e(Kind::Card, "2025-02-10", "Cafe de Coral", "Dining", -50.),
            e(Kind::Broker, "2025-02-05", "BUY VWRA", "Trade", -500.),
            e(Kind::Card, "2025-01-30", "KPay*Noodle Bar Central HK", "Dining", -100.),
            e(Kind::Bank, "2025-01-20", "To savings", "Internal transfer", -9000.),
            e(Kind::Card, "2025-01-05", "KPay*Noodle Bar Kowloon", "Dining", -60.),
            e(Kind::Bank, "2025-01-02", "Salary", "Salary", 3000.),
            e(Kind::Card, "2024-12-30", "Old", "Dining", -10.),
        ]}
    }

    #[test]
    fn a_complete_year() {
        let today = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let b = bundle();
        assert_eq!(years(&b), vec![2025, 2024]);
        assert_eq!(default_year(&b, today), Some(2025));
        let r = build(&b, &ledger(), &[], 2025, today);
        assert!(!r.ytd);
        assert_eq!((r.income, r.spending, r.saved()), (400., 180., 220.));
        assert_eq!(r.prev_spending, Some(130.));
        assert_eq!(r.net_worth_change(), Some((1000., 1250.)));
        assert_eq!(r.categories[0], CategoryRow { category: "Dining".into(), hkd: 70., compared: 70., prev: Some(40.) });
        assert_eq!(r.categories[1].prev, Some(0.), "new this year");
        assert_eq!(r.priciest_month().map(|m| m.month.as_str()), Some("2025-01"));
        assert_eq!(r.cheapest_month().map(|m| m.month.as_str()), Some("2025-02"));
        assert_eq!((r.funds_hkd, r.broker_hkd, r.crypto_hkd), (10., 500., 12.));
        assert_eq!((r.coffee_count, r.coffee_hkd), (1, 40.));
        assert_eq!(r.txn_count, 6);
        assert_eq!(r.spending_count, 4);
        assert_eq!(r.merchants[0], MerchantRow { name: "Noodle".into(), key: "noodle".into(), hkd: 160., count: 2 });
        assert_eq!(r.most_visited.as_ref().map(|m| m.2), Some(2));
        assert_eq!(r.biggest.len(), 4);
        // spending on Jan 5, Jan 30, Feb 10, Feb 20; the ledger ends Feb 20
        assert_eq!(r.no_spend, Some(Streak { days: 24, start: "2025-01-06".into(), end: "2025-01-29".into() }));
    }

    #[test]
    fn the_running_year_is_to_date() {
        let today = NaiveDate::from_ymd_opt(2025, 2, 15).unwrap();
        let r = build(&bundle(), &ledger(), &[], 2025, today);
        assert!(r.ytd);
        assert_eq!(r.prev_spending, None, "no Jan–Feb in the year before");
        // the running month is never the cheapest
        assert_eq!(r.cheapest_month().map(|m| m.month.as_str()), Some("2025-01"));
        assert_eq!(r.coffee_count, 0, "after today");
    }

    #[test]
    fn the_running_month_is_not_compared() {
        let month = |m: &str, spend: f64| serde_json::json!({"month": m, "income": 100.0, "spend": spend});
        let cat = |m: &str, c: &str, hkd: f64| serde_json::json!({"month": m, "category": c, "hkd": hkd});
        let b = Bundle(serde_json::json!({"spending": {
            "trend": [month("2025-01", 40.), month("2025-02", 50.), month("2025-03", 60.),
                      month("2026-01", 70.), month("2026-02", 80.), month("2026-03", 5.)],
            "by_category": [cat("2025-01", "Dining", 20.), cat("2025-03", "Dining", 30.),
                            cat("2026-02", "Dining", 25.), cat("2026-03", "Dining", 5.)],
        }}));
        let at = |m: u32| build(&b, &ledger(), &[], 2026, NaiveDate::from_ymd_opt(2026, m, 10).unwrap());
        let r = at(3);
        assert_eq!((r.compare_through, r.compared_months().as_deref()), (2, Some("Jan–Feb")));
        // the totals keep March, the comparison doesn't, on either side
        assert_eq!((r.spending, r.compared_spending, r.prev_spending), (155., 150., Some(90.)));
        assert_eq!((r.income, r.compared_income, r.prev_income), (300., 200., Some(200.)));
        assert_eq!(r.compared_savings_rate(), Some(25.));
        assert_eq!(r.categories[0], CategoryRow { category: "Dining".into(), hkd: 30., compared: 25., prev: Some(20.) });
        assert_eq!(r.priciest_month().map(|m| m.month.as_str()), Some("2026-02"));
        // January: nothing to compare yet
        let jan = build(&b, &ledger(), &[], 2026, NaiveDate::from_ymd_opt(2026, 1, 20).unwrap());
        assert_eq!((jan.compare_through, jan.compared_months(), jan.prev_spending, jan.prev_income), (0, None, None, None));
        assert_eq!(jan.categories[0].prev, None);
        // a finished month without the running one in the trend still counts
        assert_eq!(at(4).compare_through, 3);
    }

    #[test]
    fn a_return_is_compared_over_the_same_months() {
        let split = [ms("2025-12", 1000., 1000.), ms("2026-02", 1100., 1000.), ms("2026-03", 1300., 1000.)];
        assert_eq!(year_return_through(&split, 2026, 2).map(|r| (r.through, r.gain)), Some(("2026-02".to_string(), 100.)));
        assert!(year_return_through(&split, 2026, 0).is_none());
    }

    #[test]
    fn coffee_and_titles() {
        assert!(is_coffee("BBMSL*% Arabica Sha Tin Hong Kong HK"));
        assert!(is_coffee("Caffè Stella"));
        assert!(!is_coffee("CAFE DE CORAL (123) HK"));
        assert_eq!(title("city super"), "City Super");
    }
}
