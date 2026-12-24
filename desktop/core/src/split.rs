//! One payment over several categories (a deposit and the rent in one
//! transfer). The parts say what is NOT the payment's own category; what is
//! left, "the rest", keeps the override's category and share. Amounts are in
//! the payment's currency and carry its sign.
//!
//! Lives here, the lowest shared crate: the engine stores and expands splits,
//! the ledger and the app read them.

use serde::{Deserialize, Serialize};

/// Most parts one payment can have (the rest is one more line).
pub const MAX_PARTS: usize = 9;

/// A slice of a payment filed apart from the rest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    /// signed like the payment
    pub amount: f64,
    pub category: String,
    /// the owner's fraction of it, None = all
    #[serde(default)]
    pub share: Option<f64>,
    #[serde(default)]
    pub note: Option<String>,
}

/// The parts a column holds; nothing (not split) for NULL, "" or text that
/// isn't a list of parts.
pub fn parse(text: Option<&str>) -> Vec<Part> {
    text.filter(|t| !t.trim().is_empty()).and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default()
}

/// The column's text; None (NULL) when there are no parts.
pub fn to_json(parts: &[Part]) -> Option<String> {
    (!parts.is_empty()).then(|| serde_json::to_string(parts).unwrap_or_default())
}

fn round8(v: f64) -> f64 {
    (v * 1e8).round() / 1e8
}

/// What stays in the payment's own category once the parts are taken out.
/// None when the parts can't be taken from `amount`: one has the wrong sign
/// or is zero, there are too many, or nothing would be left. An empty list
/// leaves the whole amount.
pub fn rest(amount: f64, parts: &[Part]) -> Option<f64> {
    if parts.len() > MAX_PARTS || amount.abs() < 0.005 {
        return None;
    }
    let sign = amount.signum();
    if parts.iter().any(|p| !p.amount.is_finite() || p.amount * sign < 0.005) {
        return None;
    }
    let left = round8(amount - parts.iter().fold(0.0, |a, p| a + p.amount));
    (left * sign >= 0.005).then_some(left)
}

/// The lines a payment reads as: the rest first (None), then each part.
/// A payment without parts, or whose parts no longer fit its amount (it
/// changed), reads whole.
pub fn pieces(amount: f64, parts: &[Part]) -> Vec<(f64, Option<&Part>)> {
    match rest(amount, parts) {
        Some(r) if !parts.is_empty() => std::iter::once((r, None)).chain(parts.iter().map(|p| (p.amount, Some(p)))).collect(),
        _ => vec![(amount, None)],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(amount: f64, category: &str) -> Part {
        Part { amount, category: category.into(), share: None, note: None }
    }

    #[test]
    fn the_rest_is_what_the_parts_leave() {
        assert_eq!(rest(-2500.0, &[part(-1200.0, "Deposit")]), Some(-1300.0));
        assert_eq!(rest(-100.1, &[part(-0.1, "Fees"), part(-50.0, "Gifts")]), Some(-50.0));
        assert_eq!(rest(40.0, &[part(15.5, "Refunds")]), Some(24.5));
        assert_eq!(rest(-5.0, &[]), Some(-5.0));
    }

    #[test]
    fn a_split_that_does_not_fit_has_no_rest() {
        assert_eq!(rest(-100.0, &[part(100.0, "Deposit")]), None, "wrong sign");
        assert_eq!(rest(-100.0, &[part(0.0, "Deposit")]), None, "zero");
        assert_eq!(rest(-100.0, &[part(-100.0, "Deposit")]), None, "nothing left");
        assert_eq!(rest(-100.0, &[part(-60.0, "A"), part(-60.0, "B")]), None, "more than the payment");
        assert_eq!(rest(0.0, &[part(-1.0, "A")]), None);
        let many: Vec<Part> = (0..10).map(|_| part(-1.0, "A")).collect();
        assert_eq!(rest(-100.0, &many), None, "ten parts");
        assert!(rest(-100.0, &many[..9]).is_some());
    }

    #[test]
    fn pieces_read_the_rest_first_and_a_stale_split_whole() {
        let parts = [part(-30.0, "Deposit")];
        let p = pieces(-100.0, &parts);
        assert_eq!(p.iter().map(|x| x.0).collect::<Vec<_>>(), vec![-70.0, -30.0]);
        assert!(p[0].1.is_none() && p[1].1.is_some());
        // the amount changed: the split is ignored
        assert_eq!(pieces(-20.0, &parts), vec![(-20.0, None)]);
        assert_eq!(pieces(-20.0, &[]), vec![(-20.0, None)]);
    }

    #[test]
    fn the_column_round_trips() {
        let parts = vec![Part { amount: -1200.0, category: "Deposit".into(), share: Some(0.5), note: Some("flat".into()) }];
        let text = to_json(&parts).unwrap();
        assert_eq!(parse(Some(&text)), parts);
        assert_eq!(to_json(&[]), None);
        assert!(parse(None).is_empty() && parse(Some("")).is_empty() && parse(Some("{nope")).is_empty());
        // a part written without its optional fields still reads
        assert_eq!(parse(Some(r#"[{"amount": -3.0, "category": "A"}]"#)), vec![part(-3.0, "A")]);
    }
}
