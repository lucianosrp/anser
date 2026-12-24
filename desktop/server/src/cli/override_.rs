//! `anser-server override ID [CATEGORY] [--share F] [--note TEXT] [--clear]
//! [--split AMOUNT:CATEGORY[:SHARE]]...` pin one transaction's category,
//! beating the rules; each --split takes an amount out of it into another
//! category (`--split none` takes them all back).

use anser_core::split::Part;
use anser_engine::sources::textfmt;
use anser_engine::{db, rules};

const USAGE: &str = "override [-h] [--share SHARE] [--note NOTE] [--clear] [--split AMOUNT:CATEGORY[:SHARE]] id [category]";

/// One `--split` value: an amount without a sign (it takes the payment's),
/// the category, and the owner's share of it if not all.
fn part(text: &str, payment: f64) -> Result<Part, String> {
    let bad = || format!("--split {text}: say AMOUNT:CATEGORY or AMOUNT:CATEGORY:SHARE");
    let (amount, rest) = text.split_once(':').ok_or_else(bad)?;
    let amount: f64 = amount.trim().parse().map_err(|_| bad())?;
    let (category, share) = match rest.rsplit_once(':') {
        Some((c, s)) if s.trim().parse::<f64>().is_ok() => (c, s.trim().parse().ok()),
        _ => (rest, None),
    };
    if category.trim().is_empty() {
        return Err(bad());
    }
    let signed = if payment < 0.0 { -amount.abs() } else { amount.abs() };
    Ok(Part { amount: signed, category: category.trim().to_string(), share, note: None })
}

pub fn run(args: &[String]) -> anyhow::Result<()> {
    let mut pos: Vec<String> = Vec::new();
    let (mut share, mut note, mut clear) = (None::<f64>, None::<String>, false);
    let mut split: Vec<String> = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let (flag, inline) = match a.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v.to_string())),
            _ => (a.as_str(), None),
        };
        let mut value = |name: &str| -> String {
            inline.clone().or_else(|| it.next().cloned()).unwrap_or_else(|| {
                super::args::usage_error(USAGE, &format!("argument {name}: expected one argument"))
            })
        };
        match flag {
            "--share" => {
                let v = value("--share");
                share = Some(super::args::float(USAGE, "--share", &v));
            }
            "--note" => note = Some(value("--note")),
            "--clear" => clear = true,
            "--split" => split.push(value("--split")),
            _ if a.starts_with("--") => super::args::usage_error(USAGE, &format!("unrecognized arguments: {a}")),
            _ => pos.push(a.clone()),
        }
    }
    if pos.is_empty() {
        super::args::usage_error(USAGE, "the following arguments are required: id");
    }
    if pos.len() > 2 {
        super::args::usage_error(USAGE, &format!("unrecognized arguments: {}", pos[2..].join(" ")));
    }
    let id = super::args::int(USAGE, "id", &pos[0]);
    let category = pos.get(1).cloned();
    if !clear && split.is_empty() && category.as_deref().unwrap_or("").is_empty() {
        eprintln!("give a CATEGORY, or --clear to remove the override");
        std::process::exit(1);
    }
    let conn = db::open()?;
    let (source, raw_hash, payment, current, current_share): (String, String, f64, Option<String>, Option<f64>) = conn
        .query_row("SELECT source, raw_hash, COALESCE(amount, 0), category, share FROM bank_transactions WHERE id = ?", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
        })
        .map_err(|_| anyhow::anyhow!("no bank transaction with id {id}"))?;
    // None keeps the parts there are, an empty list takes them away
    let parts: Option<Vec<Part>> = if split.is_empty() {
        None
    } else if split.len() == 1 && split[0] == "none" {
        Some(vec![])
    } else {
        Some(split.iter().map(|t| part(t, payment)).collect::<Result<_, _>>().unwrap_or_else(|e| super::args::usage_error(USAGE, &e)))
    };
    // a split alone leaves the rest as the payment is: its category, share and note
    let said = category.filter(|c| !c.is_empty());
    if said.is_none() && !clear {
        share = share.or(current_share);
        note = note.or_else(|| rules::note_of(&conn, &source, &raw_hash));
    }
    let category = if clear { None } else { said.or(current.filter(|c| !c.is_empty())) };
    rules::write(&conn, |c| rules::set_override(c, &source, &raw_hash, category.as_deref(), share, note.as_deref(), parts.as_deref()))?;
    let row = conn.query_row(
        "SELECT txn_date, amount, currency, description, category, share FROM bank_transactions WHERE id = ?",
        [id],
        |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<f64>>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<String>>(4)?, r.get::<_, Option<f64>>(5)?)),
    )?;
    let (date, amount, currency, description, cat, share) = row;
    let share = share.map(|s| format!(" x{}", textfmt::format_g(s))).unwrap_or_default();
    println!(
        "{id} {} {} {currency} {} -> {}{share}",
        textfmt::prefix_chars(&date, 10),
        textfmt::format_thousands(amount.unwrap_or(0.0), 2),
        textfmt::prefix_chars(&description, 40),
        cat.as_deref().unwrap_or("None"),
    );
    for line in super::txns::parts_lines(&conn, &source, &raw_hash, amount.unwrap_or(0.0)) {
        println!("{line}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::part;

    #[test]
    fn a_split_takes_the_payments_sign_and_an_optional_share() {
        let p = part("1200:Deposit", -2500.0).unwrap();
        assert_eq!((p.amount, p.category.as_str(), p.share), (-1200.0, "Deposit", None));
        assert_eq!(part("1200:Deposit", 2500.0).unwrap().amount, 1200.0);
        assert_eq!(part("-50:Utilities / Telecom:0.5", -10.0).unwrap().share, Some(0.5));
        let p = part("50:Rent: March", -10.0).unwrap();
        assert_eq!(p.category, "Rent: March", "a colon in a name is not a share");
        assert!(part("1200", -1.0).is_err() && part("x:Gifts", -1.0).is_err() && part("5: ", -1.0).is_err());
    }
}
