//! Number formatting, as desktop/app/src/fmt.rs: the same strings, so the two
//! apps read alike. The money colors (in green, out red, whatever the
//! accent) are theme tokens here (`money-in`, `money-out`: theme.rs).

use std::sync::atomic::{AtomicBool, Ordering};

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
    finance_core::base::currency()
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
}
