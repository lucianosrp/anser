//! Which payments of one list are which of another: a bank's own and those of
//! an exported file. The two differ in the day, the name and the reference, so
//! only the ledger and the amount tell, one to one and in the order they were
//! made.
//!
//! The same fare every day makes that a question of odds. A row without a
//! counterpart is odd on a day the other list has everything of, and expected
//! where it ends: a bank shows ninety days, a file stops in June. So of all the
//! ways to pair two lists the likeliest is taken, not the one with the most
//! pairs, which would eat a payment at each such end.

use std::collections::{BTreeMap, HashMap, HashSet};

use chrono::{Days as Ahead, NaiveDate};

/// A bank and an export date the same payment up to this far apart.
pub const APART: i64 = 5;
const SHIFTS: usize = 2 * APART as usize + 1;
/// And the same amount, where nothing else fits, up to this far.
const LATE: i64 = 3 * APART;
/// How often a list lacks a payment of a day it has everything of: next to
/// never, or a tidy shift with a few rows left over looks better than the truth.
const MISSING: f64 = 0.000_01;
/// So many rows of the other list, in a stretch of days where a list has none,
/// say it doesn't have those days.
const HOLE: usize = 4;

/// One payment as one list has it.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub account: String,
    pub currency: String,
    pub day: Option<NaiveDate>,
    pub cents: i64,
    pub name: String,
}

impl Item {
    pub fn new(account: &str, currency: &str, day: Option<NaiveDate>, amount: Option<f64>, name: &str) -> Item {
        Item { account: account.into(), currency: currency.into(), day, cents: (amount.unwrap_or(0.0) * 100.0).round() as i64, name: name.trim().to_lowercase() }
    }

    fn ledger(&self) -> Ledger {
        (self.account.clone(), self.currency.clone())
    }
}

/// (account, currency)
type Ledger = (String, String);

/// Its first and its last day.
pub type Stretch = (NaiveDate, NaiveDate);

/// The days a list has rows on, by ledger.
#[derive(Debug, Clone, Default)]
pub struct Seen(HashMap<Ledger, Vec<NaiveDate>>);

impl Seen {
    pub fn add(&mut self, x: &Item, day: Option<NaiveDate>) {
        self.0.entry(x.ledger()).or_default().extend(day);
    }

    pub fn of(items: &[Item]) -> Seen {
        let mut s = Seen::default();
        items.iter().for_each(|x| s.add(x, x.day));
        s
    }
}

/// The days a list has everything of, by ledger: from its first row to its
/// last, but for a stretch without any where the other list has several (a
/// month nobody exported).
#[derive(Debug, Clone, Default)]
pub struct Covered(HashMap<Ledger, Vec<Stretch>>);

impl Covered {
    pub fn new(mine: Seen, other: &Seen) -> Covered {
        let none = Vec::new();
        Covered(mine.0.into_iter().map(|(ledger, mut days)| {
            days.sort_unstable();
            let other = other.0.get(&ledger).unwrap_or(&none);
            let mut out: Vec<Stretch> = Vec::new();
            for d in days {
                match out.last_mut() {
                    Some(s) if (d - s.1).num_days() <= 2 * APART || other.iter().filter(|o| (**o - s.1).num_days() > APART && (d - **o).num_days() > APART).count() < HOLE => s.1 = d,
                    _ => out.push((d, d)),
                }
            }
            (ledger, out)
        }).collect())
    }

    /// The days of one ledger, as its sender tells them.
    pub fn set(&mut self, account: &str, currency: &str, days: Vec<Stretch>) {
        self.0.insert((account.to_string(), currency.to_string()), days);
    }

    /// Whether the list would have `x`, however far apart the two date it.
    pub fn surely(&self, x: &Item) -> bool {
        let far = Ahead::new(APART as u64);
        x.day.is_some_and(|d| self.stretches(&x.account, &x.currency).iter().any(|s| s.0 + far <= d && d + far <= s.1))
    }

    fn stretches(&self, account: &str, currency: &str) -> &[Stretch] {
        self.0.get(&(account.to_string(), currency.to_string())).map_or(&[], Vec::as_slice)
    }
}

fn within(s: &[Stretch], day: NaiveDate) -> bool {
    s.iter().any(|s| day >= s.0 && day <= s.1)
}

/// One of the two lists.
pub struct List<'a> {
    pub items: &'a [Item],
    /// what all of it covers, of which `items` may be a part
    pub days: &'a Covered,
}

/// (index in `new`, index in `held`) of what is the same payment. A few
/// tickets one list has as the day's total are the same money: then a row may
/// be in several pairs.
pub fn pair(new: List, held: List) -> Vec<(usize, usize)> {
    let odds = Odds::new(new.items, held.items);
    let mut out = Vec::new();
    let mut used = (vec![false; new.items.len()], vec![false; held.items.len()]);
    let mut same = |x: &Unit, y: &Unit, used: &mut (Vec<bool>, Vec<bool>)| {
        // each row of either has at least one counterpart
        let (x, y) = (&x.rows, &y.rows);
        x.iter().for_each(|&i| used.0[i] = true);
        y.iter().for_each(|&j| used.1[j] = true);
        out.extend((0..x.len().max(y.len())).map(|k| (x[k.min(x.len() - 1)], y[k.min(y.len() - 1)])));
    };
    for (x, y) in day_totals(new.items, held.items, odds.steady()) {
        same(&x, &y, &mut used);
    }
    // each row by itself, then what is left of a name in a day as one, then
    // the same where the two name it differently
    for (totals, named) in [(false, false), (true, true), (true, false)] {
        type Sides<'a> = (Vec<Unit<'a>>, Vec<Unit<'a>>);
        let mut groups: BTreeMap<(&str, &str, i64, &str), Sides> = BTreeMap::new();
        let (a, b) = (units(new.items, &used.0, totals), units(held.items, &used.1, totals));
        fn key<'a>(u: &Unit<'a>, named: bool) -> (&'a str, &'a str, i64, &'a str) {
            (&u.first.account, &u.first.currency, u.cents, if named { &u.first.name } else { "" })
        }
        for u in a {
            groups.entry(key(&u, named)).or_default().0.push(u);
        }
        for u in b {
            if let Some(g) = groups.get_mut(&key(&u, named)) {
                g.1.push(u);
            }
        }
        for ((account, currency, ..), (a, b)) in groups.into_iter().filter(|g| !g.1 .1.is_empty()) {
            let days = (new.days.stretches(account, currency), held.days.stretches(account, currency));
            for (i, j) in align(&a, &b, &odds, days) {
                same(&a[i], &b[j], &mut used);
            }
        }
    }
    out
}

/// The rows of `new` in none of the `pairs` that a row of `held` in none stands
/// for all the same: an amount before its fee, a day's total that is a ticket
/// short, a payment booked weeks later. Each stands for one, the most alike
/// first. A row that nothing stands for is a payment `held` doesn't have.
pub fn stood_for(new: List, held: List, pairs: &[(usize, usize)]) -> HashSet<usize> {
    let paired: (HashSet<usize>, HashSet<usize>) = pairs.iter().copied().unzip();
    let mut free: HashMap<(&str, &str, bool), Vec<(NaiveDate, usize)>> = HashMap::new();
    for (j, y) in held.items.iter().enumerate().filter(|(j, _)| !paired.1.contains(j)) {
        free.entry((&y.account, &y.currency, y.cents < 0)).or_default().extend(y.day.map(|d| (d, j)));
    }
    free.values_mut().for_each(|v| v.sort_unstable());
    let mut found = Vec::new();
    for (i, x) in new.items.iter().enumerate().filter(|(i, x)| !paired.0.contains(i) && held.days.surely(x)) {
        let (Some(d), Some(all)) = (x.day, free.get(&(x.account.as_str(), x.currency.as_str(), x.cents < 0))) else { continue };
        let first = all.partition_point(|y| (d - y.0).num_days() > LATE);
        for &(day, j) in all[first..].iter().take_while(|y| (y.0 - d).num_days() <= LATE) {
            let (off, far) = ((x.cents - held.items[j].cents).abs(), (day - d).num_days().abs());
            // that `new` lacks this one, on a day it has everything of, says
            // most; where it ends they must be nearly the same
            if far <= APART && off * 10 <= x.cents.abs() || (far <= APART || off == 0) && new.days.surely(&held.items[j]) {
                found.push((off, far, i, j));
            }
        }
    }
    found.sort_unstable();
    let mut used: (HashSet<usize>, HashSet<usize>) = Default::default();
    for (_, _, i, j) in found {
        if !used.0.contains(&i) && used.1.insert(j) {
            used.0.insert(i);
        }
    }
    used.0
}

/// What is paired: a row, or a day's rows of one name.
struct Unit<'a> {
    day: NaiveDate,
    cents: i64,
    first: &'a Item,
    rows: Vec<usize>,
    /// all the day has of its name
    total: bool,
}

/// The rows not used yet, by day and name.
fn units<'a>(items: &'a [Item], used: &[bool], totals: bool) -> Vec<Unit<'a>> {
    let mut out: Vec<Unit> = Vec::new();
    let mut rows: Vec<(NaiveDate, usize)> = (0..items.len()).filter(|&i| !used[i]).filter_map(|i| Some((items[i].day?, i))).collect();
    let by = |i: usize| (&items[i].account, &items[i].currency, items[i].cents < 0, &items[i].name);
    rows.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| by(a.1).cmp(&by(b.1))));
    for (day, i) in rows {
        match out.last_mut() {
            Some(u) if totals && !items[i].name.is_empty() && u.day == day && by(u.rows[0]) == by(i) => {
                u.cents += items[i].cents;
                u.rows.push(i);
            }
            _ => out.push(Unit { day, cents: items[i].cents, first: &items[i], rows: vec![i], total: totals }),
        }
    }
    out
}

/// The tickets of a day that the other list has as one row, the usual days
/// apart. They are told first: one by one they are like any other day's, and
/// would be paired with those. Not where the total may be a payment itself.
fn day_totals<'a>(new: &'a [Item], held: &'a [Item], steady: i64) -> Vec<(Unit<'a>, Unit<'a>)> {
    let split = |items: &'a [Item]| -> (Vec<Unit<'a>>, Vec<Unit<'a>>) { units(items, &vec![false; items.len()], true).into_iter().partition(|u| u.rows.len() == 1) };
    let ((ones, many), (held_ones, held_many)) = (split(new), split(held));
    let mut out = Vec::new();
    for (ones, many, own, turned) in [(ones, held_many, held, false), (held_ones, many, new, true)].into_iter().filter(|x| !x.1.is_empty()) {
        let single: HashSet<(&str, &str, i64, NaiveDate)> = own.iter().filter_map(|x| Some((x.account.as_str(), x.currency.as_str(), x.cents, x.day?))).collect();
        let mut at: HashMap<(&str, &str, i64, NaiveDate), Vec<Unit>> = HashMap::new();
        for u in many {
            at.entry((&u.first.account, &u.first.currency, u.cents, u.day)).or_default().push(u);
        }
        for x in ones {
            let on = |d: i64| x.day.checked_add_signed(chrono::Duration::days(d)).map(|d| (x.first.account.as_str(), x.first.currency.as_str(), x.cents, d));
            let Some(all) = on(if turned { steady } else { -steady }).and_then(|k| at.get_mut(&k)) else { continue };
            if (-APART..=APART).any(|d| on(d).is_some_and(|k| single.contains(&k))) {
                continue;
            }
            if let Some(y) = all.pop() {
                out.push(if turned { (y, x) } else { (x, y) });
            }
        }
    }
    out
}

/// -ln(p) in thousandths.
fn cost(p: f64) -> i64 {
    (-p.max(1e-9).ln() * 1000.0).round() as i64
}

/// How likely two rows so many days apart (new less held, from -APART), or
/// named so, are one payment.
struct Odds {
    shift: [f64; SHIFTS],
    same_name: i64,
    other_name: i64,
}

impl Odds {
    /// An export dates a card payment one to four days after the bank and
    /// never before it, and a transfer on its day: the rows that can only be
    /// one pair show it.
    fn new(new: &[Item], held: &[Item]) -> Odds {
        type Rows<'a> = (Vec<(NaiveDate, &'a str)>, Vec<(NaiveDate, &'a str)>);
        let mut by: HashMap<(&str, &str, i64), Rows> = HashMap::new();
        for x in new {
            by.entry((&x.account, &x.currency, x.cents)).or_default().0.extend(x.day.map(|d| (d, x.name.as_str())));
        }
        for x in held {
            if let Some(g) = by.get_mut(&(x.account.as_str(), x.currency.as_str(), x.cents)) {
                g.1.extend(x.day.map(|d| (d, x.name.as_str())));
            }
        }
        let gap = |a: NaiveDate, b: NaiveDate| (a - b).num_days();
        let mut seen = [0.0; SHIFTS];
        let (mut same, mut all) = (3.0, 4.0);
        for (a, b) in by.values() {
            for &(x, name) in a {
                let mut near = b.iter().filter(|y| gap(x, y.0).abs() <= APART);
                if let (Some(&(y, other)), None) = (near.next(), near.next()) {
                    if a.iter().filter(|z| gap(z.0, y).abs() <= APART).count() == 1 {
                        seen[(gap(x, y) + APART) as usize] += 1.0;
                        all += 1.0;
                        same += f64::from(name == other);
                    }
                }
            }
        }
        // before any is known the nearest day is the likeliest, and a shift
        // not seen yet stays possible
        let near: [f64; SHIFTS] = std::array::from_fn(|i| 1.0 / (1.0 + (i as i64 - APART).abs() as f64));
        let (near_all, seen_all) = (near.iter().sum::<f64>(), seen.iter().sum::<f64>());
        let trust = 0.9 * seen_all / (seen_all + 4.0);
        let shift = std::array::from_fn(|i| (1.0 - trust) * near[i] / near_all + trust * seen[i] / seen_all.max(1.0));
        let named = f64::clamp(same / all, 0.5, 0.95);
        Odds { shift, same_name: cost(named), other_name: cost(1.0 - named) }
    }

    /// The usual days apart.
    fn steady(&self) -> i64 {
        (-APART..=APART).max_by(|a, b| self.shift[(a + APART) as usize].total_cmp(&self.shift[(b + APART) as usize]).then(b.abs().cmp(&a.abs()))).unwrap_or(0)
    }

    /// The same for payments that mostly are `steady` (its index) apart.
    fn mostly(&self, steady: usize) -> Odds {
        Odds { shift: std::array::from_fn(|i| 0.25 * self.shift[i] + if i == steady { 0.75 } else { 0.0 }), ..*self }
    }

    fn of(&self, a: &Unit, b: &Unit) -> Option<i64> {
        let gap = (a.day - b.day).num_days();
        // two single rows were looked at before the totals
        let may = gap.abs() <= APART && (!a.total || a.rows.len() + b.rows.len() > 2);
        may.then(|| cost(self.shift[(gap + APART) as usize]) + if a.first.name == b.first.name { self.same_name } else { self.other_name })
    }

    /// What it costs that a row has no counterpart, in a list that has
    /// everything of `days`. `sign`: 1 for a row of `held`.
    fn alone(&self, day: NaiveDate, days: &[Stretch], sign: i64) -> i64 {
        let there: f64 = (-APART..=APART).filter(|g| {
            let g = g * sign;
            let d = if g < 0 { day.checked_sub_days(Ahead::new(g.unsigned_abs())) } else { day.checked_add_days(Ahead::new(g as u64)) };
            d.is_some_and(|d| within(days, d))
        }).map(|g| self.shift[(g + APART) as usize]).sum();
        cost(1.0 - there.min(1.0) * (1.0 - MISSING))
    }
}

/// What one more payment of this kind costs: the rarer they are, the more.
fn one_more(a: &[Unit], b: &[Unit]) -> i64 {
    let rate = |u: &[Unit]| match (u.first(), u.last()) {
        (Some(x), Some(y)) => (u.len() as f64 - 0.99) / ((y.day - x.day).num_days() as f64 + 3.0),
        _ => 0.0,
    };
    cost(rate(a).max(rate(b)).min(1.0))
}

/// The likeliest pairs of two lists of equal payments, both by day. Payments
/// of one kind are mostly the same days apart, whatever the others are: each
/// such shift is tried, and the one that explains both lists best is taken.
fn align(a: &[Unit], b: &[Unit], odds: &Odds, days: (&[Stretch], &[Stretch])) -> Vec<(usize, usize)> {
    let half = one_more(a, b) / 2;
    let (mut least, mut pairs) = cheapest(a, b, odds, days, half);
    if a.len() > 1 && b.len() > 1 {
        for steady in 0..SHIFTS {
            let (c, p) = cheapest(a, b, &odds.mostly(steady), days, half);
            let c = c + cost(odds.shift[steady]);
            if c < least {
                (least, pairs) = (c, p);
            }
        }
    }
    // two shops' equal payments may cross: each to its own name
    if pairs.iter().any(|&(i, j)| a[i].first.name != b[j].first.name) {
        for p in 0..pairs.len() {
            for q in p + 1..pairs.len() {
                let ((i, j), (k, l)) = (pairs[p], pairs[q]);
                if (a[k].day - a[i].day).num_days() > 2 * APART {
                    break;
                }
                if let (Some(now), Some(other)) = (odds.of(&a[i], &b[j]).zip(odds.of(&a[k], &b[l])), odds.of(&a[i], &b[l]).zip(odds.of(&a[k], &b[j]))) {
                    if other.0 + other.1 < now.0 + now.1 {
                        (pairs[p].1, pairs[q].1) = (l, j);
                    }
                }
            }
        }
    }
    pairs
}

/// The cheapest way through both lists, never one pair across another, and
/// what it costs. A row is compared with those within APART days only, so this
/// takes as long as the lists are, not their product.
fn cheapest(a: &[Unit], b: &[Unit], odds: &Odds, days: (&[Stretch], &[Stretch]), half: i64) -> (i64, Vec<(usize, usize)>) {
    // up_to[j]: the first j of b alone
    let mut up_to = vec![0i64; b.len() + 1];
    for (j, y) in b.iter().enumerate() {
        up_to[j + 1] = up_to[j] + odds.alone(y.day, days.0, 1) + half;
    }
    // best[j - from]: the rows of a so far with the first j of b, j up to `to`;
    // past that the rest of b is alone
    let (mut from, mut to, mut best) = (0, 0, vec![0i64]);
    let mut steps: Vec<(usize, Vec<u8>)> = Vec::with_capacity(a.len());
    for x in a {
        let lo = from + b[from..].iter().take_while(|y| (x.day - y.day).num_days() > APART).count();
        let hi = lo + b[lo..].iter().take_while(|y| (y.day - x.day).num_days() <= APART).count();
        let before = |j: usize| if j <= to { best[j - from] } else { best[to - from] + up_to[j] - up_to[to] };
        let alone = odds.alone(x.day, days.1, -1) + half;
        let mut now = vec![before(lo) + alone];
        let mut took = Vec::with_capacity(hi - lo);
        for j in lo..hi {
            let (skip_a, skip_b) = (before(j + 1) + alone, now[j - lo] + up_to[j + 1] - up_to[j]);
            let without = skip_a.min(skip_b);
            let (c, step) = match odds.of(x, &b[j]).map(|c| before(j) + c) {
                Some(w) if w <= without => (w, 0),
                _ if skip_a <= skip_b => (skip_a, 1),
                _ => (skip_b, 2),
            };
            now.push(c);
            took.push(step);
        }
        steps.push((lo, took));
        (from, to, best) = (lo, hi, now);
    }
    let least = best[to - from] + up_to[b.len()] - up_to[to];
    let mut pairs = Vec::new();
    let mut j = b.len();
    for (i, (lo, took)) in steps.iter().enumerate().rev() {
        j = j.min(lo + took.len());
        while j > *lo {
            match took[j - lo - 1] {
                0 => {
                    j -= 1;
                    pairs.push((i, j));
                    break;
                }
                1 => break,
                _ => j -= 1,
            }
        }
    }
    pairs.reverse();
    (least, pairs)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Payments of one amount and name on these days of March.
    fn run(days: &[u32]) -> Vec<Item> {
        days.iter().map(|d| Item::new("Main", "EUR", NaiveDate::from_ymd_opt(2026, 3, *d), Some(-3.5), "Cafe")).collect()
    }

    /// Two lists that both have all of the month, and those around it.
    fn pair(new: &[Item], held: &[Item]) -> Vec<(usize, usize)> {
        let mut days = Seen::default();
        for x in new.iter().chain(held) {
            days.add(x, NaiveDate::from_ymd_opt(2026, 2, 1));
            days.add(x, NaiveDate::from_ymd_opt(2026, 4, 30));
        }
        let days = Covered::new(days, &Seen::default());
        super::pair(List { items: new, days: &days }, List { items: held, days: &days })
    }

    /// Two lists that have what is between their first and last rows.
    fn pair_ends(new: &[Item], held: &[Item]) -> Vec<(usize, usize)> {
        let days = |a: &[Item], b: &[Item]| Covered::new(Seen::of(a), &Seen::of(b));
        super::pair(List { items: new, days: &days(new, held) }, List { items: held, days: &days(held, new) })
    }

    fn pairs(new: &[Item], held: &[Item]) -> Vec<(u32, u32)> {
        use chrono::Datelike;
        let day = |x: &Item| x.day.unwrap().day();
        let mut v: Vec<(u32, u32)> = pair(new, held).into_iter().map(|(i, j)| (day(&new[i]), day(&held[j]))).collect();
        v.sort_unstable();
        v
    }

    #[test]
    fn a_run_of_equal_payments_is_matched_in_order() {
        // the export has each two days after the bank: the nearest first would
        // leave the first and the last alone
        assert_eq!(pairs(&run(&[1, 4, 7]), &run(&[3, 6, 9])), [(1, 3), (4, 6), (7, 9)]);
        let daily: Vec<u32> = (1..=20).collect();
        let later: Vec<u32> = (3..=22).collect();
        assert_eq!(pairs(&run(&daily), &run(&later)).len(), 20);
        assert_eq!(pairs(&run(&[1, 1, 2]), &run(&[1, 1, 2])), [(1, 1), (1, 1), (2, 2)]);
        // one more on either side stays alone, and the others keep their day
        assert_eq!(pairs(&run(&[1, 5, 9, 9]), &run(&[5, 9])), [(5, 5), (9, 9)]);
        assert_eq!(pairs(&run(&[1]), &run(&[7])), []);
    }

    #[test]
    fn the_shift_the_others_show_decides() {
        // cards come a day or two later in the file, never earlier
        let of = |day: u32, x: f64| Item::new("Main", "EUR", NaiveDate::from_ymd_opt(2026, 3, day), Some(x), "Shop");
        let (mut bank, mut file) = (run(&[13, 16, 19]), run(&[15, 18]));
        for (i, late) in [1u32, 2, 2, 2, 1, 2].iter().enumerate() {
            bank.push(of(2 * i as u32 + 1, -10.0 - i as f64));
            file.push(of(2 * i as u32 + 1 + late, -10.0 - i as f64));
        }
        let got = pairs(&bank, &file);
        assert!(got.contains(&(13, 15)) && got.contains(&(16, 18)) && !got.iter().any(|p| p.0 == 19), "{got:?}: the 19th isn't in the file yet");
        // alone, the nearest day is as good as it gets
        assert_eq!(pairs(&run(&[13, 16, 19]), &run(&[15, 18])), [(16, 15), (19, 18)]);
    }

    #[test]
    fn where_a_list_ends_its_last_rows_stay_alone() {
        // a fare every weekday, two days later in the file; the bank begins on
        // the 9th, the file ends on the 20th
        let fares = |days: std::ops::RangeInclusive<u32>| days.filter(|d| d % 7 < 5).collect::<Vec<_>>();
        let (bank, file) = (run(&fares(9..=30)), run(&fares(1..=18).iter().map(|d| d + 2).collect::<Vec<_>>()));
        let shared = fares(9..=18).len();
        assert_eq!((pair_ends(&bank, &file).len(), pair_ends(&file, &bank).len()), (shared, shared));
        // one ends the day before the other begins: nothing is shared
        assert_eq!(pair_ends(&run(&[1, 2, 3, 4, 5, 6, 7, 8]), &run(&[9, 10, 11, 12, 13, 14, 15])), []);
        // a month nobody exported ends it as well
        let at = |month: u32, day: u32, x: f64| Item::new("Main", "EUR", NaiveDate::from_ymd_opt(2026, month, day), Some(x), "Shop");
        let bank: Vec<Item> = (1..=4).flat_map(|m| (1..=28).map(move |d| at(m, d, if d % 3 == 0 { -3.5 } else { -10.0 * m as f64 - d as f64 }))).collect();
        let file: Vec<Item> = bank.iter().filter(|x| x.day < NaiveDate::from_ymd_opt(2026, 2, 1) || x.day >= NaiveDate::from_ymd_opt(2026, 4, 1)).cloned().collect();
        let got = pair_ends(&bank, &file);
        assert!(got.len() == file.len() && got.iter().all(|&(i, j)| bank[i].day == file[j].day), "{got:?}");
    }

    #[test]
    fn the_same_name_goes_first() {
        let at = |day: u32, name: &str| Item::new("Main", "EUR", NaiveDate::from_ymd_opt(2026, 3, day), Some(-3.5), name);
        let (new, held) = (vec![at(4, "Bakery"), at(4, "Cafe")], vec![at(4, "Cafe 12"), at(6, "BAKERY")]);
        assert_eq!(pair(&new, &held), [(0, 1), (1, 0)]);
        // another ledger, currency or amount never is the same
        let other = vec![Item { account: "Rent".into(), ..new[0].clone() }, Item { currency: "USD".into(), ..new[0].clone() }, Item { cents: -351, ..new[0].clone() }];
        assert!(pair(&new, &other).is_empty());
    }

    #[test]
    fn tickets_and_their_total_are_one_sum() {
        let of = |day: u32, x: f64| Item::new("Main", "EUR", NaiveDate::from_ymd_opt(2026, 3, day), Some(x), "Metro");
        let (one_by_one, total) = (vec![of(3, -2.5), of(3, -2.5), of(3, -2.5)], vec![of(4, -5.0), of(5, -2.5)]);
        // every row has a counterpart, on both sides
        for (a, b) in [(&one_by_one, &total), (&total, &one_by_one)] {
            let got = pair(a, b);
            assert!((0..a.len()).all(|i| got.iter().any(|p| p.0 == i)) && (0..b.len()).all(|j| got.iter().any(|p| p.1 == j)), "{got:?}");
        }
        assert_eq!(pair(&[of(3, -2.5), of(3, -2.0)], &[of(4, -5.0)]), []);
        // day after day, and one list has two days more
        let tickets: Vec<Item> = (1..=20).flat_map(|d| [of(d, -2.5), of(d, -2.5), of(d, -2.5)]).collect();
        let totals: Vec<Item> = (2..=19).map(|d| of(d, -7.5)).collect();
        let got: std::collections::BTreeSet<usize> = pair_ends(&tickets, &totals).iter().map(|p| p.0).collect();
        assert_eq!(got.len(), 3 * 18);
    }
}
