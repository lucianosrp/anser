//! Crypto profit / holdings math (plus the crypto export load): DCA profit (DCA-only and all-in), monthly
//! invested vs value, the transfer-proof monthly market rows behind the
//! Investments TWR, and holdings per exchange.
//!
//! What a coin cost is decided once, when the ledger is loaded (`set_flows`):
//! every event gets the money it put into crypto (`Event::flow`), and the
//! Crypto page, Investments, Holdings and the MCP tools all add up that one
//! figure. Coins sent somewhere the app doesn't follow leave at their value,
//! coins that arrive from there come in at theirs, and a move between two of
//! the owner's own wallets is neither.

use std::collections::HashMap;

use rusqlite::Connection;
use serde_json::{json, Map, Value};

use super::fx::Rates;
use super::{get_f64, get_str, month_date, ms_to_ym, next_month, num, r2, ym_of};

pub const ASSETS: [&str; 3] = ["BTC", "ETH", "BNB"];
/// Trades that only go one way, and the ones the sign tells apart: a coin
/// used to pay for another (`spot-quote`) and Revolut's old ledger.
const BUY_KINDS: [&str; 5] = ["convert-in", "auto-invest", "fiat", "p2p-buy", "spot-buy"];
const SELL_KINDS: [&str; 4] = ["convert-out", "spot-sell", "p2p-sell", "fiat-sell"];
const EITHER_KINDS: [&str; 2] = ["spot-quote", "revolut-btc"];
/// Coins on their way between wallets.
const MOVE_KINDS: [&str; 4] = ["withdraw", "deposit", "transfer-in", "trezor-tx"];
/// Coins that came or went without money: income, fees, and what the
/// exchange holds that its history doesn't explain.
const FREE_KINDS: [&str; 3] = ["reward", "spot-fee", "asset-adjust"];
/// What counts as a dollar when it pays for a trade.
const DOLLARS: [&str; 7] = ["USD", "USDT", "USDC", "BUSD", "FDUSD", "TUSD", "DAI"];
const DAY_MS: i64 = 86_400_000;

pub fn is_trade(kind: &str) -> bool {
    BUY_KINDS.contains(&kind) || SELL_KINDS.contains(&kind) || EITHER_KINDS.contains(&kind)
}

/// One crypto_events row.
#[derive(Clone, Debug, Default)]
pub struct Event {
    pub ts: i64,
    pub asset: String,
    pub delta: f64,
    /// what the coins cost, brought or were worth, in USD
    pub usd: Option<f64>,
    pub kind: String,
    pub detail: String,
    pub exchange: String,
    /// the money it put into crypto (+) or took out (-), in USD and in the
    /// base currency at that month's rate; see `set_flows`
    pub flow: f64,
    pub flow_base: f64,
}

impl Event {
    fn is_buy(&self) -> bool {
        is_trade(&self.kind) && self.delta > 0.0
    }
    fn is_sell(&self) -> bool {
        is_trade(&self.kind) && self.delta < 0.0
    }
}

pub struct Export {
    pub events: Vec<Event>,
    /// asset -> 'YYYY-MM' -> close
    pub prices_monthly: HashMap<String, HashMap<String, f64>>,
}

/// The crypto ledger and monthly closes.
pub fn load_export(conn: &Connection, rates: &Rates) -> Export {
    let mut events: Vec<Event> = conn
        .prepare_cached("SELECT ts, asset, delta, usd, kind, exchange, detail FROM crypto_events ORDER BY ts")
        .and_then(|mut s| {
            s.query_map([], |r| {
                Ok(Event {
                    ts: r.get(0)?,
                    asset: get_str(r, 1).unwrap_or_default(),
                    delta: get_f64(r, 2).unwrap_or(0.0),
                    usd: get_f64(r, 3),
                    kind: get_str(r, 4).unwrap_or_default(),
                    exchange: get_str(r, 5).unwrap_or_default(),
                    detail: get_str(r, 6).unwrap_or_default(),
                    ..Event::default()
                })
            })?
            .collect()
        })
        .unwrap_or_default();
    let mut pm: HashMap<String, HashMap<String, f64>> = HashMap::new();
    if let Ok(mut s) = conn.prepare_cached("SELECT asset, month, close FROM crypto_prices_monthly") {
        if let Ok(rows) = s.query_map([], |r| Ok((get_str(r, 0).unwrap_or_default(), get_str(r, 1).unwrap_or_default(), get_f64(r, 2)))) {
            for (a, m, c) in rows.flatten() {
                pm.entry(a).or_default().insert(m, c.unwrap_or(0.0));
            }
        }
    }
    set_flows(&mut events, &pm, rates);
    Export { events, prices_monthly: pm }
}

/// Give every event its `flow`: a buy what was paid, a sell what it brought,
/// and coins arriving from or leaving for a wallet the app doesn't follow
/// their value. Moves between the owner's own wallets and free coins are 0.
/// Without an amount of its own an event is valued at that month's close.
fn set_flows(events: &mut [Event], prices: &HashMap<String, HashMap<String, f64>>, rates: &Rates) {
    let own = own_moves(events);
    for (e, own) in events.iter_mut().zip(own) {
        if own || e.delta == 0.0 || FREE_KINDS.contains(&e.kind.as_str()) || !ASSETS.contains(&e.asset.as_str()) {
            continue;
        }
        let ym = ms_to_ym(e.ts);
        let usd = paid_usd(e, rates, &ym).unwrap_or_else(|| {
            let closes = prices.get(&e.asset);
            // the last close by then, or the first one there is
            let by_then = closes.and_then(|c| c.iter().filter(|(m, _)| **m <= ym).max_by_key(|(m, _)| m.as_str()));
            let close = by_then.or_else(|| closes.and_then(|c| c.iter().min_by_key(|(m, _)| m.as_str())));
            close.map(|(_, c)| c * e.delta.abs()).unwrap_or(0.0)
        });
        if usd > 0.0 {
            e.usd = Some(usd);
            e.flow = usd.copysign(e.delta);
            e.flow_base = e.flow * rates.rate("USD", &ym);
        }
    }
}

/// The two ends of each move between wallets the app follows: coins leaving
/// one venue and the same coins (less the fee) reaching another within four
/// days. A venue's clock can be a little behind the chain's.
fn own_moves(events: &[Event]) -> Vec<bool> {
    let mut own = vec![false; events.len()];
    let moves: Vec<usize> = (0..events.len()).filter(|i| MOVE_KINDS.contains(&events[*i].kind.as_str())).collect();
    for &i in &moves {
        let to = &events[i];
        if to.delta <= 0.0 {
            continue;
        }
        let from = moves.iter().copied().find(|&j| {
            let from = &events[j];
            from.delta < 0.0
                && !own[j]
                && from.asset == to.asset
                && from.exchange != to.exchange
                && (from.delta + to.delta).abs() <= (to.delta * 0.02).max(1e-6)
                && (-DAY_MS / 12..=4 * DAY_MS).contains(&(to.ts - from.ts))
        });
        if let Some(j) = from {
            own[i] = true;
            own[j] = true;
        }
    }
    own
}

/// The event's own amount in USD. The exchanges record a trade's amount in
/// the currency that paid for it, which `detail` names; Revolut's ledger has
/// it in `detail` alone ("... | exchange_out=GBP 50.00").
fn paid_usd(e: &Event, rates: &Rates, ym: &str) -> Option<f64> {
    let in_usd = |ccy: &str, amount: f64| {
        if DOLLARS.contains(&ccy) {
            return Some(amount);
        }
        let (rate, usd) = (rates.rate(ccy, ym), rates.rate("USD", ym));
        (rate > 0.0 && usd > 0.0).then(|| amount * rate / usd)
    };
    if let Some((_, paid)) = e.detail.split_once("exchange_out=") {
        let (ccy, amount) = paid.trim().split_once(' ')?;
        return in_usd(ccy, amount.replace(',', "").trim().parse::<f64>().ok()?.abs());
    }
    let amount = e.usd.map(f64::abs).filter(|u| *u > 0.0)?;
    if is_trade(&e.kind) && !e.detail.is_empty() { in_usd(&e.detail, amount) } else { Some(amount) }
}

/// An insertion-ordered float map (missing keys read as 0).
#[derive(Clone, Debug, Default)]
struct OMap<K: PartialEq + Clone>(Vec<(K, f64)>);

impl<K: PartialEq + Clone> OMap<K> {
    fn add(&mut self, k: &K, v: f64) {
        match self.0.iter_mut().find(|(x, _)| x == k) {
            Some((_, s)) => *s += v,
            None => self.0.push((k.clone(), v)),
        }
    }
    /// The value at k, inserting 0.0 when absent
    fn touch(&mut self, k: &K) -> f64 {
        match self.0.iter().find(|(x, _)| x == k) {
            Some((_, v)) => *v,
            None => {
                self.0.push((k.clone(), 0.0));
                0.0
            }
        }
    }
    fn get(&self, k: &K) -> f64 {
        self.0.iter().find(|(x, _)| x == k).map(|(_, v)| *v).unwrap_or(0.0)
    }
    fn sum(&self) -> f64 {
        self.0.iter().fold(0.0, |a, (_, v)| a + v)
    }
}

pub struct MonthRow {
    pub month: String,
    /// None = the JSON integer 0 (a sum over nothing)
    pub total_invested: Option<f64>,
    pub total_value: Option<f64>,
    /// net money in so far, every event's `flow`
    pub net_in: f64,
    pub btc_coins: f64,
    pub btc_invested: f64,
    pub btc_dep_coins: f64,
    pub btc_dep_cost: f64,
    pub btc_price: f64,
}

impl MonthRow {
    fn fields(&self, m: &mut Map<String, Value>) {
        let n0 = |v: Option<f64>| v.map(num).unwrap_or(json!(0));
        m.insert("month".into(), json!(self.month));
        m.insert("total_invested".into(), n0(self.total_invested));
        m.insert("total_value".into(), n0(self.total_value));
        m.insert("net_in".into(), num(r2(self.net_in)));
        m.insert("BTC_coins".into(), num(self.btc_coins));
        m.insert("BTC_invested".into(), num(self.btc_invested));
        m.insert("BTC_dep_coins".into(), num(self.btc_dep_coins));
        m.insert("BTC_dep_cost".into(), num(self.btc_dep_cost));
        m.insert("BTC_price".into(), num(self.btc_price));
    }

    pub fn json(&self) -> Value {
        let mut m = Map::new();
        self.fields(&mut m);
        Value::Object(m)
    }
}

pub struct MarketRow {
    pub month: String,
    pub v0: f64,
    pub v1_traded: f64,
    pub flow: f64,
    pub priced: bool,
}

/// One coin's figures. The plain ones are about the buys (what they cost,
/// what those coins are worth now, wherever they went); `*_allin` is about
/// the coins held: net money in against their value, so it matches
/// Investments and Holdings.
pub struct Profit {
    pub invested: f64,
    pub bought: f64,
    pub realized: f64,
    pub owned: f64,
    pub value: f64,
    pub profit: f64,
    pub roi: f64,
    pub price: f64,
    pub avg: f64,
    pub deposited: f64,
    pub withdrawn: f64,
    pub invested_allin: f64,
    /// `invested_allin` in the base currency, each flow at its month's rate
    pub invested_base: f64,
    pub owned_allin: f64,
    pub value_allin: f64,
    pub profit_allin: f64,
    pub roi_allin: f64,
    /// what the coins held cost each, on average
    pub avg_allin: f64,
}

pub struct Computed {
    pub rows: Vec<MonthRow>,
    pub market_rows: Vec<MarketRow>,
    pub spend_rows: Vec<Value>,
    pub profit: Vec<(String, Profit)>,
    pub held: Vec<(String, f64)>,
    pub totals: Value,
    pub price: Vec<(String, f64)>,
}

/// Everything the crypto page renders. None for an
/// empty ledger (`{"empty": true}`). `cur_month` is the running month (the
/// wall clock's, not utc_today(); the same day
/// unless ANSER_TODAY pins another).
pub fn compute(export: &Export, price: &[(String, f64)], cur_month: &str) -> Option<Computed> {
    let assets: Vec<String> = ASSETS.iter().map(|a| a.to_string()).collect();
    let mut events: Vec<&Event> = export.events.iter().collect();
    events.sort_by_key(|e| e.ts); // stable, like sorted(key=e[0])
    if events.is_empty() {
        return None;
    }
    let live = |a: &str| price.iter().find(|(k, _)| k == a).map(|(_, p)| *p).unwrap_or(0.0);

    let first = events.iter().map(|e| ms_to_ym(e.ts)).min().unwrap();
    let mut all_months: Vec<String> = Vec::new();
    let (mut m, end) = (month_date(&first), month_date(cur_month));
    while m <= end {
        all_months.push(ym_of(m));
        m = next_month(m);
    }
    // price_at(a, month index): the live price in the running month, else
    // the last monthly close at or before it
    let pmon_ff: HashMap<&str, Vec<f64>> = ASSETS
        .iter()
        .map(|a| {
            let mut last = 0.0;
            let series = all_months
                .iter()
                .map(|mm| {
                    if let Some(c) = export.prices_monthly.get(*a).and_then(|p| p.get(mm)) {
                        last = *c;
                    }
                    last
                })
                .collect();
            (*a, series)
        })
        .collect();
    let price_at = |a: &str, i: usize| -> f64 {
        if all_months[i] == cur_month {
            live(a)
        } else {
            pmon_ff.get(a).map(|s| s[i]).unwrap_or(0.0)
        }
    };

    let mut invested: OMap<String> = OMap::default();
    let mut net: OMap<(String, String)> = OMap::default();
    let mut stack: OMap<String> = OMap::default();
    let mut depc: OMap<String> = OMap::default();
    let mut depq: OMap<String> = OMap::default();
    let mut rows = Vec::with_capacity(all_months.len());
    let mut market_rows = Vec::with_capacity(all_months.len());
    let mut prev: Option<usize> = None;
    let mut ei = 0;
    let mut net_in = 0.0;
    for (mi, m) in all_months.iter().enumerate() {
        let mut q0: OMap<String> = OMap::default();
        for ((_, a), v) in &net.0 {
            q0.add(a, v.max(0.0));
        }
        let mut traded: OMap<String> = OMap::default();
        let mut flow_usd = 0.0;
        while ei < events.len() && ms_to_ym(events[ei].ts).as_str() <= m.as_str() {
            let e = events[ei];
            ei += 1;
            if !assets.contains(&e.asset) {
                continue;
            }
            net_in += e.flow;
            // coins sent away stay in the month's return: they were held
            // until then, and leave at the month's close
            if e.flow > 0.0 || (e.is_sell() && e.flow != 0.0) || e.kind == "reward" {
                traded.add(&e.asset, e.delta);
                flow_usd += e.flow;
            }
            net.add(&(e.exchange.clone(), e.asset.clone()), e.delta);
            if e.delta > 0.0 {
                if e.is_buy() || e.kind == "reward" {
                    stack.add(&e.asset, e.delta);
                }
                if e.is_buy() {
                    if let Some(u) = e.usd.filter(|u| *u != 0.0) {
                        invested.add(&e.asset, u);
                    }
                }
                if e.kind == "deposit" {
                    depq.add(&e.asset, e.delta);
                    depc.add(&e.asset, e.usd.unwrap_or(0.0));
                }
            }
        }
        let btc = "BTC".to_string();
        let total_invested = (!invested.0.is_empty()).then(|| r2(invested.sum()));
        let total_value = (!net.0.is_empty())
            .then(|| r2(net.0.iter().fold(0.0, |acc, ((_, a), v)| acc + v.max(0.0) * price_at(a, mi))));
        rows.push(MonthRow {
            month: m.clone(),
            total_invested,
            total_value,
            net_in,
            btc_coins: stack.touch(&btc),
            btc_invested: invested.touch(&btc),
            btc_dep_coins: depq.touch(&btc),
            btc_dep_cost: depc.touch(&btc),
            btc_price: r2(price_at("BTC", mi)),
        });
        let v0 = match prev {
            Some(p) => q0.0.iter().fold(0.0, |acc, (a, q)| acc + q * price_at(a, p)),
            None => 0.0,
        };
        let mut involved: Vec<&String> = q0.0.iter().map(|(a, _)| a).collect();
        for (a, _) in &traded.0 {
            if !involved.contains(&a) {
                involved.push(a);
            }
        }
        let v1_traded =
            involved.iter().fold(0.0, |acc, a| acc + (q0.get(a) + traded.get(a)).max(0.0) * price_at(a, mi));
        let mut check: Vec<&String> = q0.0.iter().filter(|(_, q)| *q >= 1e-8).map(|(a, _)| a).collect();
        for (a, d) in &traded.0 {
            if d.abs() >= 1e-8 && !check.contains(&a) {
                check.push(a);
            }
        }
        let priced = check.iter().all(|a| {
            price_at(a, mi) > 0.0 && (q0.get(a) < 1e-8 || prev.is_some_and(|p| price_at(a, p) > 0.0))
        });
        market_rows.push(MarketRow { month: m.clone(), v0, v1_traded, flow: flow_usd, priced });
        prev = Some(mi);
    }

    // spend bars: every buy, per month
    let mut spend: std::collections::BTreeMap<String, OMap<String>> = std::collections::BTreeMap::new();
    for e in &events {
        if e.is_buy() && assets.contains(&e.asset) {
            if let Some(u) = e.usd.filter(|u| *u != 0.0) {
                spend.entry(ms_to_ym(e.ts)).or_default().add(&e.asset, u);
            }
        }
    }
    let spend_rows: Vec<Value> = spend
        .iter_mut()
        .map(|(m, s)| {
            let mut o = Map::new();
            o.insert("month".into(), json!(m));
            for a in &assets {
                o.insert(a.clone(), num(s.touch(a)));
            }
            o.insert("total".into(), num(s.sum()));
            Value::Object(o)
        })
        .collect();

    // all-time profit (DCA-only + all-in)
    #[derive(Default, Clone, Copy)]
    struct Acc {
        inv: f64,
        bought: f64,
        proceeds: f64,
        sold: f64,
        dep: f64,
        wd: f64,
        flow: f64,
        flow_base: f64,
        /// the coins held and what they cost: selling or sending some away
        /// takes their share of the cost with them
        qty: f64,
        cost: f64,
    }
    let mut acc: HashMap<&str, Acc> = HashMap::new();
    for e in &events {
        if !assets.contains(&e.asset) {
            continue;
        }
        let a = acc.entry(e.asset.as_str()).or_default();
        a.flow += e.flow;
        a.flow_base += e.flow_base;
        if e.flow < 0.0 {
            a.cost *= if a.qty > 0.0 { (1.0 + e.delta / a.qty).max(0.0) } else { 0.0 };
        } else {
            a.cost += e.flow;
        }
        // one wallet to another: still held, on the way too
        if e.flow != 0.0 || !MOVE_KINDS.contains(&e.kind.as_str()) {
            a.qty = (a.qty + e.delta).max(0.0);
        }
        if e.is_buy() {
            a.bought += e.delta;
            if let Some(u) = e.usd.filter(|u| *u != 0.0) {
                a.inv += u;
            }
        } else if e.is_sell() {
            a.sold += -e.delta;
            if let Some(u) = e.usd.filter(|u| *u != 0.0) {
                a.proceeds += u;
            }
        } else if e.kind == "deposit" {
            a.dep += e.delta;
        } else if e.kind == "withdraw" {
            a.wd += -e.delta;
        }
    }
    let mut profit = Vec::new();
    for a in ASSETS {
        let c = acc.get(a).copied().unwrap_or_default();
        let owned = (c.bought - c.sold).max(0.0);
        let dca_sold = c.sold.min(c.bought);
        let realized = if c.sold != 0.0 { c.proceeds * (dca_sold / c.sold) } else { 0.0 };
        let px = live(a);
        let val = owned * px;
        let pf = val + realized - c.inv;
        let owned_ai = net.0.iter().filter(|((_, aa), _)| aa == a).fold(0.0, |acc, (_, v)| acc + v.max(0.0));
        let val_ai = owned_ai * px;
        let pf_ai = val_ai - c.flow;
        profit.push((a.to_string(), Profit {
            invested: c.inv,
            bought: c.bought,
            realized,
            owned,
            value: val,
            profit: pf,
            roi: if c.inv != 0.0 { pf / c.inv * 100.0 } else { 0.0 },
            price: px,
            avg: if c.bought != 0.0 { c.inv / c.bought } else { 0.0 },
            deposited: c.dep,
            withdrawn: c.wd,
            invested_allin: c.flow,
            invested_base: c.flow_base,
            owned_allin: owned_ai,
            value_allin: val_ai,
            profit_allin: pf_ai,
            roi_allin: if c.flow > 0.0 { pf_ai / c.flow * 100.0 } else { 0.0 },
            avg_allin: if owned_ai > 1e-8 { c.cost / owned_ai } else { 0.0 },
        }));
    }
    let s = |f: fn(&Profit) -> f64| profit.iter().fold(0.0, |acc, (_, p)| acc + f(p));
    let (ti, tv, tr) = (s(|p| p.invested), s(|p| p.value), s(|p| p.realized));
    let tp = tv + tr - ti;
    let (ai_inv, ai_val) = (s(|p| p.invested_allin), s(|p| p.value_allin));
    let ai_tp = ai_val - ai_inv;
    let totals = json!({
        "invested": num(ti), "value": num(tv), "realized": num(tr), "profit": num(tp),
        "roi": num(if ti != 0.0 { tp / ti * 100.0 } else { 0.0 }),
        "invested_allin": num(ai_inv), "invested_base": num(s(|p| p.invested_base)), "value_allin": num(ai_val), "profit_allin": num(ai_tp),
        "roi_allin": num(if ai_inv > 0.0 { ai_tp / ai_inv * 100.0 } else { 0.0 }),
    });
    let held = profit.iter().map(|(a, p)| (a.clone(), p.owned_allin)).collect();
    Some(Computed { rows, market_rows, spend_rows, profit, held, totals, price: price.to_vec() })
}

impl Profit {
    pub fn json(&self) -> Value {
        json!({"invested": num(self.invested), "bought": num(self.bought), "realized": num(self.realized),
               "owned": num(self.owned), "value": num(self.value), "profit": num(self.profit),
               "roi": num(self.roi), "price": num(self.price), "avg": num(self.avg),
               "deposited": num(self.deposited), "withdrawn": num(self.withdrawn),
               "invested_allin": num(self.invested_allin), "invested_base": num(self.invested_base),
               "owned_allin": num(self.owned_allin),
               "value_allin": num(self.value_allin), "profit_allin": num(self.profit_allin),
               "roi_allin": num(self.roi_allin), "avg_allin": num(self.avg_allin)})
    }
}

fn price_json(price: &[(String, f64)]) -> Value {
    Value::Object(price.iter().map(|(k, v)| (k.clone(), num(*v))).collect())
}

impl Computed {
    /// The full compute() result (the crypto page).
    pub fn json(&self) -> Value {
        let btc_rows: Vec<Value> = self
            .rows
            .iter()
            .filter(|r| r.btc_coins > 0.0)
            .map(|r| {
                let coins = r.btc_coins;
                let aq = coins + r.btc_dep_coins;
                let ai = r.btc_invested + r.btc_dep_cost;
                let mut m = Map::new();
                r.fields(&mut m);
                m.insert("btc_avg".into(), num(r.btc_invested / coins));
                m.insert("btc_avg_allin".into(), num(if aq != 0.0 { ai / aq } else { r.btc_invested / coins }));
                Value::Object(m)
            })
            .collect();
        json!({
            "empty": false,
            "assets": ASSETS,
            "rows": self.rows.iter().map(MonthRow::json).collect::<Vec<_>>(),
            "market_rows": self.market_rows.iter().map(|r| json!({"month": r.month, "v0": num(r.v0),
                "v1_traded": num(r.v1_traded), "flow": num(r.flow), "priced": r.priced})).collect::<Vec<_>>(),
            "btc_rows": btc_rows,
            "spend_rows": self.spend_rows,
            "profit": Value::Object(self.profit.iter().map(|(a, p)| (a.clone(), p.json())).collect()),
            "held": Value::Object(self.held.iter().map(|(a, v)| (a.clone(), num(*v))).collect()),
            "totals": self.totals,
            "price": price_json(&self.price),
        })
    }

    /// The export bundle's crypto section: per held coin qty/value (every
    /// venue) next to the buys' figures (invested/avg/profit) and the held
    /// coins' (*_allin, see `Profit`); dust below a satoshi is dropped.
    pub fn bundle_json(&self, stale: bool, as_of: Option<&str>) -> Value {
        let mut assets = Map::new();
        for (a, p) in &self.profit {
            let qty = self.held.iter().find(|(k, _)| k == a).map(|(_, v)| *v).unwrap_or(0.0);
            if qty < 1e-8 && p.owned_allin < 1e-8 {
                continue;
            }
            assets.insert(a.clone(), json!({
                "qty": num(qty), "price": num(p.price), "value": num(r2(qty * p.price)),
                "invested": num(r2(p.invested)), "avg": num(r2(p.avg)), "profit": num(r2(p.profit)),
                "roi": num(r2(p.roi)), "realized": num(r2(p.realized)),
                "invested_allin": num(r2(p.invested_allin)), "invested_base": num(r2(p.invested_base)),
                "avg_allin": num(r2(p.avg_allin)),
                "profit_allin": num(r2(p.profit_allin)), "roi_allin": num(r2(p.roi_allin)),
                "bought": num(p.bought), "owned": num(p.owned), "owned_allin": num(p.owned_allin)}));
        }
        json!({"totals": self.totals, "price": price_json(&self.price),
               "rows": self.rows.iter().map(MonthRow::json).collect::<Vec<_>>(),
               "assets": assets, "prices_stale": stale, "prices_as_of": as_of})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    /// (venue, date, asset, delta, usd, kind, detail)
    type Row<'a> = (&'a str, &'a str, &'a str, f64, Option<f64>, &'a str, &'a str);

    /// BTC closes: 100 in January, 200 in February, 400 in March; one USD is
    /// 8 HKD, one GBP 10.
    fn export(rows: &[Row]) -> Export {
        let conn = db::memory().unwrap();
        for (venue, date, asset, delta, usd, kind, detail) in rows {
            let ts = chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap().and_hms_opt(12, 0, 0).unwrap().and_utc().timestamp_millis();
            db::insert_crypto_events(&conn, venue, &[db::Event::new(ts, asset, *delta, *usd, kind, detail)]).unwrap();
        }
        for (month, close) in [("2025-01", 100.0), ("2025-02", 200.0), ("2025-03", 400.0)] {
            conn.execute("INSERT INTO crypto_prices_monthly (asset, month, close) VALUES ('BTC', ?, ?)", rusqlite::params![month, close]).unwrap();
        }
        for (base, rate) in [("USD", 8.0), ("GBP", 10.0)] {
            conn.execute("INSERT INTO fx_rates (month, base, quote, rate, fetched_at) VALUES ('2025-01-01', ?, 'HKD', ?, 0)", rusqlite::params![base, rate]).unwrap();
        }
        load_export(&conn, &Rates::load(&conn))
    }

    fn flows(rows: &[Row]) -> Vec<f64> {
        export(rows).events.iter().map(|e| r2(e.flow)).collect()
    }

    fn btc(rows: &[Row], price: f64) -> (Computed, Profit) {
        let mut c = compute(&export(rows), &[("BTC".into(), price)], "2025-03").unwrap();
        let p = c.profit.remove(0).1;
        (c, p)
    }

    #[test]
    fn a_trade_counts_in_dollars_whatever_paid_for_it() {
        assert_eq!(
            flows(&[
                ("binance", "2025-01-02", "BTC", 1.0, Some(90.0), "auto-invest", "USDC"),
                ("binance", "2025-01-03", "BTC", 1.0, Some(80.0), "fiat", "GBP"), // £80 = $100
                ("revolut", "2025-01-04", "BTC", 1.0, None, "revolut-btc", "Bought BTC with GBP | exchange_out=GBP 1,040.00"),
                ("binance", "2025-01-05", "BTC", 1.0, None, "convert-in", "ADA"), // no amount: the month's close
                ("binance", "2025-02-01", "BTC", -1.0, Some(190.0), "spot-sell", "USDT"),
                ("binance", "2025-02-02", "BTC", -1.0, None, "convert-out", "ADA"),
                ("binance", "2025-02-03", "BTC", 0.1, Some(0.0), "reward", "Flexible"),
                ("binance", "2025-02-04", "BTC", 0.2, None, "asset-adjust", "reconcile"),
                ("binance", "2025-02-05", "ADA", 5.0, Some(3.0), "spot-buy", "USDT"), // not a coin the pages follow
            ]),
            [90.0, 100.0, 1300.0, 100.0, -190.0, -200.0, 0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn only_coins_that_leave_or_reach_the_owners_wallets_are_money() {
        assert_eq!(
            flows(&[
                ("binance", "2025-01-02", "BTC", 3.0, Some(270.0), "auto-invest", "USDC"),
                // to the Trezor, less the network's fee
                ("binance", "2025-02-01", "BTC", -1.0, Some(0.0), "withdraw", "bc1q"),
                ("trezor", "2025-02-02", "BTC", 0.99, Some(180.0), "trezor-tx", "RECV txid=1"),
                // nothing followed received this one, and one arrival can't be two
                ("binance", "2025-02-03", "BTC", -0.99, Some(0.0), "withdraw", "bc1q"),
                // from a wallet the app never saw
                ("trezor", "2025-03-20", "BTC", 0.5, Some(190.0), "trezor-tx", "RECV txid=2"),
            ]),
            [270.0, 0.0, 0.0, -198.0, 190.0]
        );
    }

    #[test]
    fn coins_sent_away_are_no_loss() {
        let rows: &[Row] = &[
            ("binance", "2025-01-02", "BTC", 2.0, Some(200.0), "spot-buy", "USDT"),
            ("binance", "2025-02-01", "BTC", -1.0, Some(0.0), "withdraw", "bc1q"),
        ];
        let (c, p) = btc(rows, 400.0);
        // $200 in, $200 out at February's close; the coin left cost $100
        assert_eq!((p.invested_allin, p.invested_base, p.owned_allin), (0.0, 0.0, 1.0));
        assert_eq!((p.profit_allin, p.avg_allin), (400.0, 100.0));
        assert_eq!(c.rows.iter().map(|r| r.net_in).collect::<Vec<_>>(), [200.0, 0.0, 0.0]);
        // held all month, so the month's return has it, and no flow
        let feb = &c.market_rows[1];
        assert_eq!((feb.v0, feb.v1_traded, feb.flow), (200.0, 400.0, 0.0));
        // the buys themselves: both coins, wherever they are
        assert_eq!((p.invested, p.owned, p.avg), (200.0, 2.0, 100.0));
    }

    #[test]
    fn a_move_between_own_wallets_changes_nothing() {
        let mut rows: Vec<Row> = vec![("binance", "2025-01-02", "BTC", 2.0, Some(200.0), "spot-buy", "USDT")];
        let (_, before) = btc(&rows, 400.0);
        rows.push(("binance", "2025-02-01", "BTC", -1.0, Some(0.0), "withdraw", "bc1q"));
        rows.push(("trezor", "2025-02-01", "BTC", 1.0, Some(200.0), "trezor-tx", "RECV txid=1"));
        let (_, after) = btc(&rows, 400.0);
        assert_eq!((after.invested_allin, after.profit_allin, after.avg_allin), (200.0, 600.0, 100.0));
        assert_eq!((before.invested_allin, before.profit_allin, before.avg_allin), (200.0, 600.0, 100.0));
    }
}
