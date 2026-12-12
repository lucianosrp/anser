//! Logos for banks, exchanges, coins, tickers and well-known merchants:
//! single-colour Simple Icons (CC0, desktop/app/assets/logos), bundled so
//! nothing is fetched and no logo service learns which banks or merchants
//! the owner uses. The matching is desktop/app/src/logo.rs's; here a mark
//! is drawn with the theme's text color (`fill="currentColor"` is written
//! into each SVG, as GPUI tints its single-colour mask).

use crate::zoom::px;
use finance_core::exposure::class::{self as class, AssetClass, BondKind, Classification, Issuer, Vehicle};
use finance_core::{Entry, Kind};
use nsh_base::theme;
use nsh_core::{element::ImageSrc, prelude::*};

pub const LOGOS: &[(&str, &str)] = &[
    ("airbnb", include_str!("../../app/assets/logos/airbnb.svg")),
    ("airfrance", include_str!("../../app/assets/logos/airfrance.svg")),
    ("algorand", include_str!("../../app/assets/logos/algorand.svg")),
    ("alipay", include_str!("../../app/assets/logos/alipay.svg")),
    ("anthropic", include_str!("../../app/assets/logos/anthropic.svg")),
    ("apple", include_str!("../../app/assets/logos/apple.svg")),
    ("binance", include_str!("../../app/assets/logos/binance.svg")),
    ("bitcoin", include_str!("../../app/assets/logos/bitcoin.svg")),
    ("bnbchain", include_str!("../../app/assets/logos/bnbchain.svg")),
    ("bookingdotcom", include_str!("../../app/assets/logos/bookingdotcom.svg")),
    ("cardano", include_str!("../../app/assets/logos/cardano.svg")),
    ("circle", include_str!("../../app/assets/logos/circle.svg")),
    ("claude", include_str!("../../app/assets/logos/claude.svg")),
    ("deliveroo", include_str!("../../app/assets/logos/deliveroo.svg")),
    ("easyjet", include_str!("../../app/assets/logos/easyjet.svg")),
    ("ethereum", include_str!("../../app/assets/logos/ethereum.svg")),
    ("google", include_str!("../../app/assets/logos/google.svg")),
    ("googlepay", include_str!("../../app/assets/logos/googlepay.svg")),
    ("hsbc", include_str!("../../app/assets/logos/hsbc.svg")),
    ("ikea", include_str!("../../app/assets/logos/ikea.svg")),
    ("lufthansa", include_str!("../../app/assets/logos/lufthansa.svg")),
    ("mcdonalds", include_str!("../../app/assets/logos/mcdonalds.svg")),
    ("meta", include_str!("../../app/assets/logos/meta.svg")),
    ("mtr", include_str!("../../app/assets/logos/mtr.svg")),
    ("n26", include_str!("../../app/assets/logos/n26.svg")),
    ("netflix", include_str!("../../app/assets/logos/netflix.svg")),
    ("nordvpn", include_str!("../../app/assets/logos/nordvpn.svg")),
    ("nvidia", include_str!("../../app/assets/logos/nvidia.svg")),
    ("okx", include_str!("../../app/assets/logos/okx.svg")),
    ("paypal", include_str!("../../app/assets/logos/paypal.svg")),
    ("revolut", include_str!("../../app/assets/logos/revolut.svg")),
    ("ryanair", include_str!("../../app/assets/logos/ryanair.svg")),
    ("sncf", include_str!("../../app/assets/logos/sncf.svg")),
    ("solana", include_str!("../../app/assets/logos/solana.svg")),
    ("spacex", include_str!("../../app/assets/logos/spacex.svg")),
    ("spotify", include_str!("../../app/assets/logos/spotify.svg")),
    ("starbucks", include_str!("../../app/assets/logos/starbucks.svg")),
    ("tether", include_str!("../../app/assets/logos/tether.svg")),
    ("trezor", include_str!("../../app/assets/logos/trezor.svg")),
    ("tripdotcom", include_str!("../../app/assets/logos/tripdotcom.svg")),
    ("turkishairlines", include_str!("../../app/assets/logos/turkishairlines.svg")),
    ("uber", include_str!("../../app/assets/logos/uber.svg")),
    ("ubereats", include_str!("../../app/assets/logos/ubereats.svg")),
    ("uniqlo", include_str!("../../app/assets/logos/uniqlo.svg")),
    ("wechat", include_str!("../../app/assets/logos/wechat.svg")),
    ("wise", include_str!("../../app/assets/logos/wise.svg")),
];

/// What to draw: a bundled logo, an asset-class glyph (a Lucide name), or
/// a monogram.
#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Logo(&'static str),
    Icon(&'static str),
    Monogram(String),
}

/// Merchant keywords (whole words or phrases, lowercase) -> logo slug.
/// Longer phrases first so "uber eats" wins over "uber".
const MERCHANTS: &[(&str, &str)] = &[
    ("uber eats", "ubereats"), ("ubereats", "ubereats"), ("uber *eats", "ubereats"),
    ("trip.com", "tripdotcom"), ("trip com", "tripdotcom"), ("booking.com", "bookingdotcom"),
    ("air france", "airfrance"), ("turkish airlines", "turkishairlines"), ("google pay", "googlepay"),
    ("spotify", "spotify"), ("uber", "uber"), ("airbnb", "airbnb"), ("starbucks", "starbucks"),
    ("mcdonald's", "mcdonalds"), ("mcdonalds", "mcdonalds"), ("mcdonald", "mcdonalds"),
    ("apple.com", "apple"), ("google", "google"), ("netflix", "netflix"), ("anthropic", "anthropic"),
    ("claude.ai", "claude"), ("deliveroo", "deliveroo"), ("ikea", "ikea"), ("uniqlo", "uniqlo"),
    ("paypal", "paypal"), ("easyjet", "easyjet"), ("ryanair", "ryanair"), ("lufthansa", "lufthansa"),
    ("sncf", "sncf"), ("nordvpn", "nordvpn"), ("a.nordvpn", "nordvpn"), ("oculus", "meta"), ("meta", "meta"),
    ("wechat", "wechat"), ("alipay", "alipay"), ("alipayhk", "alipay"), ("mtr", "mtr"), ("wise", "wise"),
    ("binance", "binance"), ("okx", "okx"), ("revolut", "revolut"), ("hsbc", "hsbc"), ("n26", "n26"),
];

/// Coins, and the tickers of the listed companies whose brand is bundled -> slug.
fn asset_slug(symbol: &str) -> Option<&'static str> {
    Some(match symbol.to_ascii_uppercase().as_str() {
        "BTC" => "bitcoin",
        "ETH" => "ethereum",
        "BNB" => "bnbchain",
        "SOL" => "solana",
        "ALGO" => "algorand",
        "ADA" => "cardano",
        "USDT" => "tether",
        "USDC" => "circle",
        "AAPL" => "apple",
        "GOOGL" | "GOOG" => "google",
        "META" => "meta",
        "NFLX" => "netflix",
        "SPOT" => "spotify",
        "ABNB" => "airbnb",
        "UBER" => "uber",
        "MCD" => "mcdonalds",
        "SBUX" => "starbucks",
        "PYPL" => "paypal",
        "BKNG" => "bookingdotcom",
        "NVDA" => "nvidia",
        "SPCX" => "spacex",
        _ => return None,
    })
}

/// A fund issuer's bundled logo (only HSBC is in the pinned Simple Icons).
fn issuer_slug(i: Issuer) -> Option<&'static str> {
    match i {
        Issuer::Hsbc => Some("hsbc"),
        Issuer::Vanguard | Issuer::Invesco | Issuer::IShares | Issuer::Spdr | Issuer::Schwab => None,
    }
}

/// The glyph for what a holding is.
fn class_icon(c: &Classification) -> Option<&'static str> {
    Some(match (c.class, c.bond, c.vehicle) {
        (AssetClass::Bond, Some(BondKind::TBill | BondKind::Government), _) => "landmark",
        (AssetClass::Bond, _, _) => "scroll-text",
        (AssetClass::Cash, _, Some(Vehicle::Coin)) => "coins",
        (AssetClass::Cash, _, _) => "banknote",
        (AssetClass::Crypto, _, _) => "coins",
        (AssetClass::Commodity, _, _) => "gem",
        (_, _, Some(Vehicle::Stock)) => "chart-candlestick",
        (_, _, Some(Vehicle::Etf | Vehicle::Fund)) => "layers",
        (AssetClass::Equity, _, _) => "chart-candlestick",
        _ => return None,
    })
}

fn monogram_of(symbol: &str) -> Mark {
    Mark::Monogram(symbol.chars().take(2).collect::<String>().to_uppercase())
}

/// A security: its own logo, else its issuer's, else its class glyph, else a monogram.
pub fn for_security(symbol: &str, description: &str) -> Mark {
    if let Some(slug) = asset_slug(symbol) {
        return Mark::Logo(slug);
    }
    let c = class::classify(symbol, description);
    if let Some(slug) = c.issuer.and_then(issuer_slug) {
        return Mark::Logo(slug);
    }
    class_icon(&c).map(Mark::Icon).unwrap_or_else(|| monogram_of(symbol))
}

/// A holding by what it is: its own logo, its issuer's, its class glyph.
pub fn for_class(symbol: &str, c: &Classification) -> Mark {
    if let Some(slug) = asset_slug(symbol).or(c.issuer.and_then(issuer_slug)) {
        return Mark::Logo(slug);
    }
    class_icon(c).map(Mark::Icon).unwrap_or_else(|| monogram_of(symbol))
}

/// A coin: its logo, else the coins glyph.
pub fn for_coin(symbol: &str) -> Mark {
    for_class(symbol, &class::classify_coin(symbol))
}

/// Lowercase words, punctuation as spaces, padded: " pending uber com ".
fn words(text: &str) -> String {
    let cleaned: String = text.to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
    format!(" {} ", cleaned.split_whitespace().collect::<Vec<_>>().join(" "))
}

/// A known merchant in free text (whole-word match).
pub fn merchant_slug(text: &str) -> Option<&'static str> {
    let w = words(text);
    MERCHANTS.iter().find(|(k, _)| w.contains(&words(k))).map(|(_, v)| *v)
}

/// Bank / exchange / wallet behind a source key -> slug.
pub fn source_slug(source: &str) -> Option<&'static str> {
    let s = source.to_ascii_lowercase();
    [("hsbc", "hsbc"), ("n26", "n26"), ("revolut", "revolut"), ("binance", "binance"), ("okx", "okx"), ("trezor", "trezor")]
        .into_iter()
        .find(|(k, _)| s.starts_with(k))
        .map(|(_, v)| v)
}

/// The mark for a data source ("hsbc_card", "binance").
pub fn for_source(source: &str) -> Mark {
    source_slug(source).map(Mark::Logo).unwrap_or_else(|| Mark::Monogram(monogram(source)))
}

/// The mark for a name in free text (a merchant): its logo, else a monogram.
pub fn for_text(text: &str) -> Mark {
    merchant_slug(text).map(Mark::Logo).unwrap_or_else(|| Mark::Monogram(monogram(text)))
}

/// One or two letters for a name: skips card-terminal prefixes and digits.
pub fn monogram(text: &str) -> String {
    const NOISE: &[&str] = &["pos", "mdc", "gpay", "sales:", "kpay", "bbmsl", "qfpay", "yeahpay", "cr", "to", "the"];
    let word = text
        .split(|c: char| c.is_whitespace() || c == '*')
        .map(|w| w.trim_matches(|c: char| !c.is_alphanumeric()))
        .find(|w| w.chars().next().is_some_and(|c| c.is_alphabetic()) && !w.contains('(')
            && !NOISE.contains(&w.to_lowercase().as_str()))
        .unwrap_or("?");
    word.chars().filter(|c| c.is_alphanumeric()).take(2).collect::<String>().to_uppercase()
}

/// The mark for a ledger row: the merchant if known; coins by asset; trades
/// by ticker; otherwise a monogram of the description.
pub fn for_entry(e: &Entry) -> Mark {
    match e.kind {
        Kind::Crypto => for_coin(&e.currency),
        Kind::Broker => {
            let symbol = e.description.split_whitespace().nth(2).unwrap_or("");
            for_security(symbol, &e.haystack)
        }
        _ => merchant_slug(&e.description).map(Mark::Logo).unwrap_or_else(|| Mark::Monogram(monogram(&e.description))),
    }
}

/// A `size`-px rounded tile with the mark, in the theme's colors.
static ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Logos on (theme.toml `logos`); off, a logo's place shows initials.
pub fn set_on(on: bool) {
    ON.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn tile(mark: Mark, size: f32) -> View {
    let mark = match mark {
        Mark::Logo(slug) if !ON.load(std::sync::atomic::Ordering::Relaxed) => Mark::Monogram(slug.chars().take(2).collect::<String>().to_uppercase()),
        m => m,
    };
    let base = view()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .rounded(px(size * 0.28))
        .bg(theme().muted)
        .items_center()
        .justify_center();
    match mark {
        Mark::Logo(slug) => {
            let markup = LOGOS.iter().find(|(s, _)| *s == slug).map(|(_, m)| m.replacen("<svg ", "<svg fill=\"currentColor\" ", 1)).unwrap_or_default();
            base.child(svg(ImageSrc::svg_markup(&markup)).w(px(size * 0.58)).h(px(size * 0.58)).text_color(theme().foreground.opacity(0.85)))
        }
        Mark::Icon(name) => base.child(crate::icon::icon(name, size * 0.6).text_color(theme().muted_foreground)),
        Mark::Monogram(t) => base.child(
            text(t.clone())
                .text_size(px(size * if t.chars().count() > 2 { 0.3 } else { 0.38 }))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme().muted_foreground),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_match_the_gpui_app() {
        assert_eq!(for_security("NVDA", ""), Mark::Logo("nvidia"));
        assert_eq!(for_security("VWRA", ""), Mark::Icon("layers"));
        assert_eq!(for_security("IB01", ""), Mark::Icon("landmark"));
        assert_eq!(merchant_slug("UBER *TRIP HELP.UBER.COM"), Some("uber"));
        assert_eq!(merchant_slug("SWISE GARDEN"), None);
        assert_eq!(monogram("BBMSL*042 Sushiro MOS"), "SU");
    }

    #[test]
    fn every_logo_and_glyph_is_bundled() {
        for (slug, svg) in LOGOS {
            assert!(svg.contains("<svg "), "{slug}");
        }
    }
}
