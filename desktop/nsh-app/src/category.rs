//! Category icons: one Lucide glyph per spending category, as the GPUI app
//! picks them (desktop/app/src/category.rs): the owner's pick from the
//! categories table, else the first keyword rule that matches the name.
//! Matching is on word starts ("rent" matches "Rent" and "Rental", not
//! "Current"); unknown names get a plain tag.

use crate::zoom::px;
use nsh_base::theme;
use nsh_core::prelude::*;

/// (keyword, icon). A keyword matches the start of a word of the category;
/// a short one (3 letters or less) the whole word or its plural ("bus" is not
/// "business"); one with a space or dash, anywhere. Order matters: specific
/// before general.
const RULES: &[(&str, &str)] = &[
    // money that isn't spending
    ("reimburs", "briefcase"), ("office", "briefcase"),
    ("salary", "banknote"), ("payroll", "banknote"), ("wage", "banknote"), ("bonus", "banknote"),
    ("income", "banknote"),
    ("interest", "percent"), ("rebate", "percent"), ("cashback", "percent"),
    ("dividend", "hand-coins"), ("refund", "undo-2"),
    ("transfer", "arrow-left-right"), ("credit-card", "credit-card"), ("card bill", "credit-card"),
    ("fx", "coins"), ("currency", "coins"), ("exchange", "coins"),
    ("deposit", "piggy-bank"), ("saving", "piggy-bank"),
    ("invest", "trending-up"), ("crypto", "bitcoin"), ("trade", "chart-candlestick"),
    ("reward", "gift"), ("buy", "arrow-down-left"), ("convert", "repeat-2"),
    ("sell", "arrow-up-right"), ("withdraw", "arrow-up-right"),
    // obligations
    ("student loan", "graduation-cap"), ("loan", "landmark"), ("mortgage", "house"),
    ("tax", "landmark"), ("government", "landmark"),
    ("insurance", "shield"),
    // getting around
    ("taxi", "car"), ("ride", "car"), ("car", "car"), ("parking", "car"),
    ("fuel", "fuel"), ("petrol", "fuel"), ("train", "train-front"), ("rail", "train-front"),
    ("bus", "bus"), ("bike", "bike"), ("transport", "tram-front"), ("commut", "tram-front"),
    ("travel", "plane"), ("flight", "plane"), ("airline", "plane"),
    ("hotel", "bed-double"), ("lodging", "bed-double"), ("accommodation", "bed-double"),
    ("holiday", "luggage"), ("vacation", "luggage"),
    // home
    ("rent", "house"), ("housing", "house"), ("home", "house"),
    ("utilit", "plug"), ("electric", "zap"), ("power", "zap"), ("water", "droplet"),
    ("gas", "flame"), ("telecom", "smartphone"), ("phone", "smartphone"), ("mobile", "smartphone"),
    ("internet", "wifi"), ("broadband", "wifi"),
    ("household", "sofa"), ("furniture", "sofa"), ("repair", "wrench"), ("hardware", "wrench"),
    // regular life
    ("subscription", "repeat"), ("streaming", "tv"), ("software", "cloud"),
    ("health", "heart-pulse"), ("medical", "stethoscope"), ("doctor", "stethoscope"),
    ("dental", "stethoscope"), ("pharma", "pill"),
    ("gym", "dumbbell"), ("fitness", "dumbbell"), ("sport", "dumbbell"),
    ("coffee", "coffee"), ("cafe", "coffee"), ("café", "coffee"),
    ("bar", "beer"), ("drink", "wine"), ("alcohol", "wine"),
    ("dining", "utensils"), ("restaurant", "utensils"), ("food", "utensils"),
    ("takeaway", "utensils"), ("eating", "utensils"), ("lunch", "utensils"),
    ("grocer", "shopping-cart"), ("supermarket", "shopping-cart"),
    // things and fun
    ("clothing", "shirt"), ("clothes", "shirt"), ("fashion", "shirt"), ("apparel", "shirt"),
    ("electronic", "laptop"), ("tech", "laptop"), ("online", "package"),
    ("shopping", "shopping-bag"), ("retail", "shopping-bag"),
    ("entertain", "clapperboard"), ("cinema", "clapperboard"), ("movie", "clapperboard"),
    ("music", "music"), ("game", "gamepad-2"), ("gaming", "gamepad-2"),
    ("concert", "ticket"), ("event", "ticket"), ("ticket", "ticket"),
    ("personal care", "sparkles"), ("beauty", "sparkles"), ("cosmetic", "sparkles"),
    ("hair", "scissors"), ("barber", "scissors"),
    ("education", "graduation-cap"), ("school", "graduation-cap"), ("tuition", "graduation-cap"),
    ("course", "book-open"), ("book", "book-open"),
    ("cash", "wallet"), ("atm", "wallet"),
    ("fee", "receipt"), ("charge", "receipt"), ("commission", "receipt"),
    ("gift", "gift"), ("donation", "hand-heart"), ("charity", "hand-heart"),
    ("family", "users"), ("partner", "heart"), ("kid", "baby"), ("child", "baby"),
    ("baby", "baby"), ("pet", "paw-print"),
    ("other", "circle-dashed"), ("uncategor", "circle-dashed"), ("misc", "circle-dashed"),
];

/// The icons a category can be given by hand, in the picker's order (the
/// GPUI app's `NAMED`).
pub const NAMED: &[&str] = &[
    "utensils", "coffee", "beer", "wine", "shopping-cart", "tram-front", "car", "fuel", "train-front", "bus", "bike", "plane",
    "bed-double", "luggage", "house", "plug", "zap", "droplet", "flame", "smartphone", "wifi", "repeat", "repeat-2", "tv", "cloud",
    "heart-pulse", "stethoscope", "pill", "shield", "dumbbell", "banknote", "trending-up", "bitcoin", "chart-candlestick", "receipt",
    "shopping-bag", "shirt", "laptop", "package", "clapperboard", "music", "gamepad-2", "ticket", "sofa", "wrench", "sparkles",
    "scissors", "graduation-cap", "book-open", "wallet", "arrow-left-right", "circle-dashed", "tag", "briefcase", "percent",
    "hand-coins", "undo-2", "credit-card", "coins", "landmark", "gift", "hand-heart", "users", "heart", "baby", "paw-print",
    "piggy-bank", "arrow-down-left", "arrow-up-right",
];

/// "gamepad-2" -> "Gamepad2": the name the server's categories table keeps.
pub fn pascal(kebab: &str) -> String {
    kebab.split('-').map(|w| {
        let mut c = w.chars();
        c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
    }).collect()
}

/// The icon the owner picked for a category (a [`NAMED`] one), if any.
pub fn picked(category: &str) -> Option<String> {
    let k = kebab(&finance_core::categories::icon(category)?);
    NAMED.contains(&k.as_str()).then_some(k)
}

/// "ShoppingCart" (a categories-table pick) -> "shopping-cart".
fn kebab(name: &str) -> String {
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in name.chars() {
        if let Some(p) = prev {
            if (c.is_ascii_uppercase() || c.is_ascii_digit()) && (p.is_ascii_lowercase() || (p.is_ascii_digit() && c.is_ascii_uppercase())) {
                out.push('-');
            }
        }
        out.push(c.to_ascii_lowercase());
        prev = Some(c);
    }
    out
}

/// The icon for a category: the owner's pick, else one matched from the name.
pub fn icon(category: &str) -> String {
    if let Some(pick) = finance_core::categories::icon(category) {
        let k = kebab(&pick);
        if crate::icon::has(&k) {
            return k;
        }
    }
    from_name(category).to_owned()
}

/// The icon the name alone suggests.
pub fn from_name(category: &str) -> &'static str {
    let lower = category.to_lowercase();
    if lower.trim().is_empty() {
        return "circle-dashed";
    }
    let words: Vec<&str> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    RULES.iter()
        .find(|(k, _)| {
            if k.contains([' ', '-']) {
                lower.contains(k)
            } else if k.chars().count() <= 3 {
                words.iter().any(|w| *w == *k || w.strip_suffix('s') == Some(k))
            } else {
                words.iter().any(|w| w.starts_with(k))
            }
        })
        .map(|(_, i)| *i)
        .unwrap_or("tag")
}

/// The category's icon on a tinted rounded square, `size` px.
pub fn tile(category: &str, size: f32) -> View {
    view()
        .w(px(size))
        .h(px(size))
        .flex_shrink_0()
        .rounded(px(size * 0.28))
        .bg(theme().muted)
        .items_center()
        .justify_center()
        .child(crate::icon::icon(&icon(category), size * 0.58).text_color(theme().muted_foreground))
}

/// Icon + name, muted: table cells and captions.
pub fn label(category: &str) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_w(px(0.0))
        .child(crate::icon::icon(&icon(category), 13.0).text_color(theme().muted_foreground.opacity(0.85)))
        .child(text(category.to_owned()).text_size(px(crate::ui::ts::BODY)).text_color(theme().muted_foreground).number_of_lines(1u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_the_gpui_rules() {
        assert_eq!(from_name("Dining"), "utensils");
        assert_eq!(from_name("Current account"), "tag");
        assert_eq!(from_name("Rental"), "house");
        assert_eq!(from_name("Business"), "tag");
        assert_eq!(from_name("Buses"), "tag");
        assert_eq!(from_name(""), "circle-dashed");
        assert_eq!(kebab("Gamepad2"), "gamepad-2");
        assert_eq!(kebab("ArrowLeftRight"), "arrow-left-right");
    }

    #[test]
    fn picker_names_round_trip_and_are_bundled() {
        for n in NAMED {
            assert!(crate::icon::has(n), "{n}");
            assert_eq!(&kebab(&pascal(n)), n);
        }
        assert_eq!(pascal("gamepad-2"), "Gamepad2");
        assert_eq!(pascal("arrow-down-left"), "ArrowDownLeft");
    }

    #[test]
    fn every_rule_icon_is_bundled() {
        for (k, i) in RULES {
            assert!(crate::icon::has(i), "{k}: {i}");
        }
    }
}
