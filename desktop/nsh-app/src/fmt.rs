//! Number formatting, as desktop/app/src/fmt.rs: the same strings, so the two
//! apps read alike. The money colors (in green, out red, whatever the
//! accent) are theme tokens here (`money-in`, `money-out`: theme.rs).

use std::sync::atomic::{AtomicBool, Ordering};

use anser_core::{Entry, Kind};

fn group(int: u64) -> String {
    let s = int.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Privacy mode (Ctrl+H): every amount renders as MASK, so the app can be
/// shown or screen-shared. Percentages, dates and counts stay.
static PRIVATE: AtomicBool = AtomicBool::new(false);
pub const MASK: &str = "•••••";

pub fn private() -> bool {
    PRIVATE.load(Ordering::Relaxed)
}

pub fn set_private(on: bool) {
    PRIVATE.store(on, Ordering::Relaxed);
}

/// A figure that says how much someone has without being money (coins,
/// shares, a suggested rent): masked like an amount.
pub fn held(s: String) -> String {
    if private() { MASK.into() } else { s }
}

/// A ledger row's description as every page draws it: in privacy mode its
/// quantities are masked, as Holdings masks a buy's units and price. A
/// bank's text stays.
pub fn description(e: &Entry) -> String {
    if private() { redact(e.kind, &e.description, MASK) } else { e.description.clone() }
}

/// The description without its quantities: what the search box is filled
/// with to show a row, so no amount is left standing in it.
pub fn description_query(e: &Entry) -> String {
    redact(e.kind, &e.description, "")
}

/// `desc` with its quantities replaced by `with` (empty: taken out, with the
/// "@"): a broker trade's "Buy 10 X @ 150.00 USD", and a coin buy's fee and
/// what it paid, "… Fee: 0.00001 BTC | exchange_out=GBP 50.00".
fn redact(kind: Kind, desc: &str, with: &str) -> String {
    let join = |words: Vec<&str>| words.into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ");
    let number = |w: &str| w.chars().any(|c| c.is_ascii_digit());
    match kind {
        Kind::Broker => {
            let mut words: Vec<&str> = desc.split(' ').collect();
            // by place, not by shape: a symbol may be digits too
            let Some(at) = words.iter().position(|w| *w == "@").filter(|at| *at >= 3 && at + 1 < words.len()) else { return desc.to_string() };
            words[1] = with;
            words[at + 1] = with;
            if with.is_empty() {
                words[at] = with;
            }
            join(words)
        }
        // after "Fee:" and "exchange_out="; the rate before them is the market's
        Kind::Crypto => {
            let mut amount = false;
            join(desc.split(' ').map(|w| {
                let hide = amount && number(w);
                amount = w == "Fee:" || w.starts_with("exchange_out=");
                if hide { with } else { w }
            }).collect())
        }
        Kind::Bank | Kind::Card => desc.to_string(),
    }
}

/// What a ledger row came to (`share` of it) and how it reads: the base
/// currency through `show` when the row was converted, else its own amount
/// with its own currency code, never under the base's sign. `signed`: a
/// plus on money in (money out always has its minus when unconverted).
pub fn entry_amount(e: &Entry, share: f64, signed: bool, show: impl FnOnce(f64) -> String) -> (f64, String) {
    match e.hkd {
        Some(h) => (h * share, show(h * share)),
        None => {
            let v = e.amount * share;
            let n = if private() { MASK.into() } else { unconverted(e.kind, v.abs()) };
            (v, native_label(v, n, &e.currency, signed))
        }
    }
}

/// An unconverted amount's digits: money to the cent, a coin with every
/// decimal it has (up to 8).
fn unconverted(kind: Kind, a: f64) -> String {
    if kind != Kind::Crypto {
        let cents = (a * 100.).round() as u64;
        return format!("{}.{:02}", group(cents / 100), cents % 100);
    }
    let s = format!("{a:.8}");
    let (int, frac) = s.split_once('.').unwrap_or((&s, ""));
    let frac = frac.trim_end_matches('0');
    let int = group(int.parse().unwrap_or(0));
    if frac.is_empty() { int } else { format!("{int}.{frac}") }
}

/// "+1,000 USDC", "−50.00 CHF"
fn native_label(v: f64, digits: String, ccy: &str, signed: bool) -> String {
    let sign = if !signed || v == 0. { "" } else if v > 0. { "+" } else { "−" };
    format!("{sign}{digits} {ccy}")
}

/// A count of things (rows, files): never masked.
pub fn count(v: f64) -> String {
    let s = group(v.abs().round() as u64);
    if v < -0.5 { format!("−{s}") } else { s }
}

/// 1234567.8 -> "1,234,568"
pub fn int(v: f64) -> String {
    if private() {
        return MASK.into();
    }
    let s = group(v.abs().round() as u64);
    if v < -0.5 { format!("−{s}") } else { s }
}

/// 1234.5 -> "1,234.50" (two decimals, grouped).
pub fn dec2(v: f64) -> String {
    if private() {
        return MASK.into();
    }
    let cents = (v.abs() * 100.).round() as u64;
    let s = format!("{}.{:02}", group(cents / 100), cents % 100);
    if v < 0. && cents > 0 { format!("−{s}") } else { s }
}

/// The base currency's code: the profile's.
pub fn base_ccy() -> String {
    anser_core::base::currency()
}

/// A currency's symbol as the amounts show it: "HK$", "€", "£", "US$" ...
pub fn symbol_of(ccy: &str) -> String {
    match ccy {
        "HKD" => "HK$",
        "EUR" => "€",
        "GBP" => "£",
        "USD" => "US$",
        "JPY" => "¥",
        "CNY" => "CN¥",
        "SGD" => "S$",
        "AUD" => "A$",
        "CAD" => "C$",
        "NZD" => "NZ$",
        "TWD" => "NT$",
        "MOP" => "MOP$",
        "INR" => "₹",
        "KRW" => "₩",
        other => return other.to_string(),
    }
    .to_string()
}

/// The base currency's symbol ("HK$").
pub fn sym() -> String {
    symbol_of(&base_ccy())
}

/// An amount in the base currency: "HK$ 1,234". (`hkd` in the GPUI app,
/// named for the first base currency.)
pub fn money(v: f64) -> String {
    format!("{} {}", sym(), int(v))
}

/// An amount in any currency: "€ 1,234".
pub fn amount_in(ccy: &str, v: f64) -> String {
    format!("{} {}", symbol_of(ccy), int(v))
}

/// An amount in any currency to its last unit: "£ 1,234.50", "¥ 1,200".
pub fn exact_in(ccy: &str, v: f64) -> String {
    // the currencies without cents a group is likely to meet
    let whole = matches!(ccy, "JPY" | "KRW" | "VND" | "ISK" | "CLP" | "XAF" | "XOF" | "XPF");
    format!("{} {}", symbol_of(ccy), if whole { int(v) } else { dec2(v) })
}

/// [`exact_in`] with its sign in front: "+£ 12.50", "−£ 12.50".
pub fn signed_in(ccy: &str, v: f64) -> String {
    let s = exact_in(ccy, v.abs());
    if private() { s } else { format!("{}{s}", if v < 0. { "−" } else { "+" }) }
}

/// Money coming in, always with its sign: "+HK$ 1,234".
pub fn inflow(v: f64) -> String {
    format!("+{}", money(v.abs()))
}

/// Money going out, always with its sign: "−HK$ 1,234" (an amount that
/// rounds to nothing carries none).
pub fn outflow(v: f64) -> String {
    if v.abs() < 0.5 { money(0.) } else { format!("−{}", money(v.abs())) }
}

/// "+12k" / "−12k": a compact amount with its sign.
pub fn compact_signed(v: f64) -> String {
    if v < 0. { compact(v) } else { format!("+{}", compact(v)) }
}

/// "+HK$ 1,234" / "−HK$ 1,234"
pub fn signed_money(v: f64) -> String {
    let s = sym();
    if private() {
        return format!("{s} {MASK}");
    }
    let sign = if v >= 0. { "+" } else { "−" };
    format!("{sign}{s} {}", int(v.abs()))
}

/// 1234567 -> "1.23M", 12345 -> "12.3k"
pub fn compact(v: f64) -> String {
    if private() {
        return MASK.into();
    }
    let a = v.abs();
    let sign = if v < 0. { "−" } else { "" };
    if a >= 1e6 {
        format!("{sign}{:.2}M", a / 1e6)
    } else if a >= 1e3 {
        format!("{sign}{:.1}k", a / 1e3)
    } else {
        format!("{sign}{a:.0}")
    }
}

/// "2026-09" -> "Sep 26"
pub fn month_label(ym: &str) -> String {
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let mo: usize = ym.get(5..7).and_then(|m| m.parse().ok()).unwrap_or(1);
    format!("{} {}", M[mo.clamp(1, 12) - 1], ym.get(2..4).unwrap_or(""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn amounts_read_as_in_the_gpui_app() {
        assert_eq!(int(1234567.8), "1,234,568");
        assert_eq!(int(-12.), "−12");
        assert_eq!(compact(12345.), "12.3k");
        assert_eq!(compact(-2_500_000.), "−2.50M");
        assert_eq!(month_label("2026-09"), "Sep 26");
    }

    #[test]
    fn unconverted_amounts_keep_their_own_currency() {
        let row = |kind, amount, currency: &str, hkd| Entry {
            kind, date: String::new(), source: String::new(), account: String::new(), description: String::new(),
            category: String::new(), amount, currency: currency.into(), hkd, share: 0.5, haystack: String::new(), raw_hash: String::new(), part: 0, detail: String::new(),
        };
        let show = |v: f64| format!("base {v}");
        let usdc = row(Kind::Crypto, 1000., "USDC", None);
        assert_eq!(entry_amount(&usdc, 1., true, show), (1000., "+1,000 USDC".into()));
        assert_eq!(entry_amount(&usdc, 1., false, show).1, "1,000 USDC");
        assert_eq!(entry_amount(&row(Kind::Crypto, -0.012345, "BTC", None), 1., true, show).1, "−0.012345 BTC");
        assert_eq!(entry_amount(&row(Kind::Card, -100., "CHF", None), 0.5, true, show), (-50., "−50.00 CHF".into()));
        assert_eq!(entry_amount(&row(Kind::Card, -100., "CHF", Some(-800.)), 0.5, true, show), (-400., "base -400".into()));
    }

    #[test]
    fn descriptions_lose_their_quantities() {
        let trade = "Buy 10 VWRA @ 150.00 USD";
        assert_eq!(redact(Kind::Broker, trade, MASK), "Buy ••••• VWRA @ ••••• USD");
        assert_eq!(redact(Kind::Broker, trade, ""), "Buy VWRA USD");
        // a numbered symbol and one with a space stay
        assert_eq!(redact(Kind::Broker, "Sell 500 700 @ 320.00 HKD", MASK), "Sell ••••• 700 @ ••••• HKD");
        assert_eq!(redact(Kind::Broker, "Buy 3 BRK B @ 400.00 USD", MASK), "Buy ••••• BRK B @ ••••• USD");
        let coin = "revolut-btc · Exchanged | exchange_out=GBP 1,050.00";
        assert_eq!(redact(Kind::Crypto, coin, MASK), "revolut-btc · Exchanged | exchange_out=GBP •••••");
        assert_eq!(redact(Kind::Crypto, coin, ""), "revolut-btc · Exchanged | exchange_out=GBP");
        // the fee is a share of the buy, so it says its size; the rate doesn't
        let fee = "revolut-btc · Bought BTC with GBP FX Rate 1 BTC = £30,000.00, Fee: 0.00001234 BTC | exchange_out=GBP 50.00";
        assert_eq!(redact(Kind::Crypto, fee, MASK), "revolut-btc · Bought BTC with GBP FX Rate 1 BTC = £30,000.00, Fee: ••••• BTC | exchange_out=GBP •••••");
        assert_eq!(redact(Kind::Crypto, "trezor-tx · SENT txid=ab12", MASK), "trezor-tx · SENT txid=ab12");
        assert_eq!(redact(Kind::Card, "BBMSL*042 SHOP 17 @ 3", MASK), "BBMSL*042 SHOP 17 @ 3");
    }
}
