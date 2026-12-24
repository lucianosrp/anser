//! Split one payment over several categories, in the transaction sheet: a
//! deposit and the rent paid in one transfer. A payment that isn't split
//! offers "Split payment"; the form (in the sheet, not a dialog) takes a
//! line per part, an amount and a category, and says where the rest stays.
//! A split one lists its pieces with "Change" and "Undo split".
//!
//! The write is the server's (`anser_core::categories::set_split`); its
//! reply is shown at once and the copy syncs behind it, as on the Categories
//! page. What the server refuses (the demo household never writes, a device
//! that isn't signed in) is told in its words.

use std::cell::RefCell;
use std::rc::Rc;

use anser_core::categories::{self as cats, Category};
use anser_core::split::{self, Part};
use anser_core::{Entry, Kind, Ledger};
use nsh_base::theme;
use nsh_core::overlay::Align;
use nsh_core::prelude::*;

use super::categories::{chooser_at, dropdown, field, icon_btn, picker_names, reply_json};
use crate::store::Store;
use crate::ui::{self, Btn, ts};
use crate::zoom::px;
use crate::{category, fmt};

/// How many lines the form has room for.
const MAX: usize = split::MAX_PARTS;

thread_local! {
    /// What the app does after a write landed (it syncs the local copy).
    static SAVED: RefCell<Option<Rc<dyn Fn()>>> = const { RefCell::new(None) };
}

/// The app's way to pull a fresh copy once a split is saved.
pub fn on_saved(f: Rc<dyn Fn()>) {
    SAVED.with(|s| *s.borrow_mut() = Some(f));
}

/// The form's state, kept with the sheet (`Txn`). Fixed pools of signals:
/// a line is made no later than the page.
#[derive(Clone, Copy)]
pub struct Form {
    /// the payment the form is open on, (source, raw_hash)
    open: Signal<Option<(String, String)>>,
    count: Signal<usize>,
    amounts: [Signal<String>; MAX],
    cats: [Signal<Option<String>>; MAX],
    /// the owner's fraction a part already has (None = all): shown, and kept
    /// when the split is changed
    shares: [Signal<Option<f64>>; MAX],
    /// the category the rest stays in
    rest: Signal<Option<String>>,
    busy: Signal<bool>,
    error: Signal<Option<String>>,
    /// what the last save did, and the server's `data_rev` after it: a copy
    /// from before that is still to be updated
    note: Signal<Option<(&'static str, i64)>>,
}

impl Form {
    pub fn new() -> Self {
        Form {
            open: signal(None),
            count: signal(0),
            amounts: std::array::from_fn(|_| signal(String::new())),
            cats: std::array::from_fn(|_| signal(None)),
            shares: std::array::from_fn(|_| signal(None)),
            rest: signal(None),
            busy: signal(false),
            error: signal(None),
            note: signal(None),
        }
    }

    /// Another row is open (or none): nothing typed here belongs to it.
    pub fn reset(self) {
        self.open.set(None);
        self.count.set(0);
        for i in 0..MAX {
            self.clear_line(i);
        }
        self.rest.set(None);
        self.busy.set(false);
        self.error.set(None);
        self.note.set(None);
    }

    fn clear_line(self, i: usize) {
        self.amounts[i].set(String::new());
        self.cats[i].set(None);
        self.shares[i].set(None);
    }

    /// The lines as typed: (amount text, category).
    fn lines(self) -> Vec<(String, Option<String>)> {
        (0..self.count.get().min(MAX)).map(|i| (self.amounts[i].get(), self.cats[i].get())).collect()
    }

    fn add(self) {
        let n = self.count.get_untracked();
        if n < MAX {
            self.clear_line(n);
            self.count.set(n + 1);
        }
    }

    fn drop_line(self, i: usize) {
        let n = self.count.get_untracked();
        for j in i..n.saturating_sub(1) {
            self.amounts[j].set(self.amounts[j + 1].get_untracked());
            self.cats[j].set(self.cats[j + 1].get_untracked());
            self.shares[j].set(self.shares[j + 1].get_untracked());
        }
        if n > 0 {
            self.clear_line(n - 1);
            self.count.set(n - 1);
        }
    }

    /// Open the form on `p`: its parts as they are, or one empty line.
    fn begin(self, p: &Payment) {
        self.error.set(None);
        self.note.set(None);
        let parts = p.parts();
        for (i, (amount, category, share)) in parts.iter().enumerate().take(MAX) {
            self.amounts[i].set(format!("{:.2}", amount.abs()));
            self.cats[i].set(Some(category.clone()));
            self.shares[i].set(Some(*share).filter(|s| *s < 1.0));
        }
        self.count.set(parts.len().clamp(1, MAX));
        if parts.is_empty() {
            self.clear_line(0);
        }
        self.rest.set(Some(p.rest_category()));
        self.open.set(Some(p.key.clone()));
    }
}

/// One payment as the ledger has it, in its pieces: the rest, then the parts.
#[derive(Clone)]
struct Payment {
    key: (String, String),
    /// the whole payment, signed
    total: f64,
    currency: String,
    /// (part, amount, category, share), the rest first
    pieces: Vec<(u32, f64, String, f64)>,
    /// the piece the sheet is open on
    shown: u32,
}

impl Payment {
    /// None for what isn't a bank or card payment with a key of its own.
    fn of(l: &Ledger, e: &Entry) -> Option<Payment> {
        if !matches!(e.kind, Kind::Bank | Kind::Card) || e.raw_hash.is_empty() {
            return None;
        }
        let pieces: Vec<(u32, f64, String, f64)> = l
            .entries
            .iter()
            .filter(|x| x.source == e.source && x.raw_hash == e.raw_hash)
            .map(|x| (x.part, x.amount, x.category.clone(), x.share))
            .collect();
        let total = (pieces.iter().fold(0.0, |a, p| a + p.1) * 1e8).round() / 1e8;
        Some(Payment { key: (e.source.clone(), e.raw_hash.clone()), total, currency: e.currency.clone(), pieces, shown: e.part })
    }

    fn is_split(&self) -> bool {
        self.pieces.len() > 1
    }

    /// The parts (not the rest): (amount, category, share).
    fn parts(&self) -> Vec<(f64, String, f64)> {
        self.pieces.iter().filter(|p| p.0 > 0).map(|p| (p.1, p.2.clone(), p.3)).collect()
    }

    fn rest_piece(&self) -> Option<&(u32, f64, String, f64)> {
        self.pieces.iter().find(|p| p.0 == 0)
    }

    fn rest_category(&self) -> String {
        self.rest_piece().map(|p| p.2.clone()).unwrap_or_default()
    }

    /// What the rest has of the owner's share, kept as it is.
    fn rest_share(&self) -> Option<f64> {
        self.rest_piece().map(|p| p.3).filter(|s| *s < 1.0)
    }

    fn money(&self, v: f64) -> String {
        format!("{} {}", fmt::dec2(v), self.currency)
    }
}

/// What a typed amount says: a positive number (the payment's sign is
/// taken), with thousands commas and spaces allowed.
fn parse_amount(text: &str) -> Option<f64> {
    let t: String = text.chars().filter(|c| !matches!(c, ',' | ' ' | '\u{a0}' | '+' | '-' | '−')).collect();
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// The form's lines as parts of a payment of `total`, and what is left of
/// it, or why they can't be saved (one plain sentence).
pub fn check(total: f64, lines: &[(String, Option<String>)]) -> Result<(Vec<Part>, f64), String> {
    if lines.is_empty() {
        return Err("Add a part: an amount and the category it belongs in.".into());
    }
    if lines.len() > MAX {
        return Err(format!("A payment splits into {MAX} parts at most."));
    }
    let sign = if total < 0.0 { -1.0 } else { 1.0 };
    let mut parts = Vec::with_capacity(lines.len());
    for (amount, category) in lines {
        if amount.trim().is_empty() {
            return Err("Give every part an amount.".into());
        }
        let Some(v) = parse_amount(amount) else {
            return Err(format!("\u{201c}{}\u{201d} isn't an amount.", amount.trim()));
        };
        if v < 0.005 {
            return Err("A part can't be nothing.".into());
        }
        let Some(category) = category.as_ref().filter(|c| !c.trim().is_empty()) else {
            return Err("Pick a category for every part.".into());
        };
        parts.push(Part { amount: sign * (v * 100.0).round() / 100.0, category: category.clone(), share: None, note: None });
    }
    match split::rest(total, &parts) {
        Some(rest) => Ok((parts, rest)),
        None => Err("The parts take the whole payment or more: something has to stay in the rest.".into()),
    }
}

/// What is left of `total` after the amounts that can be read (a line not
/// filled in yet takes nothing): the rest line's figure while typing.
fn left(total: f64, lines: &[(String, Option<String>)]) -> f64 {
    let taken: f64 = lines.iter().filter_map(|l| parse_amount(&l.0)).sum();
    let sign = if total < 0.0 { -1.0 } else { 1.0 };
    ((total - sign * taken) * 100.0).round() / 100.0
}

/// The sheet's part for a payment: "Split payment", its form, or the list
/// of its pieces. None for rows that aren't a bank or card payment.
pub fn section(s: &Rc<Store>, e: &Entry, form: Form) -> Option<AnyElement> {
    let p = Payment::of(&s.ledger, e)?;
    let names = picker_names(s, &s.ledger.categories);
    let rev = s.ledger.data_rev;
    Some(
        dynamic(move || {
            let here = form.open.get().as_ref() == Some(&p.key);
            let body = if here { editor(&p, &names, form) } else { resting(&p, form) };
            view().gap(px(8.0)).child(body).child(status(form, rev)).into_element()
        })
        .into_element(),
    )
}

/// Saving…, the server's words, or what the last save did (`rev`: the
/// `data_rev` of the copy shown).
fn status(form: Form, rev: i64) -> AnyElement {
    dynamic(move || {
        if form.busy.get() {
            return ui::caption("Saving…").into_element();
        }
        if let Some(e) = form.error.get() {
            return ui::caption_wrap(e).text_color(ui::money_out()).into_element();
        }
        match form.note.get() {
            Some((said, at)) if rev < at => ui::caption_wrap(format!("{said} Updating the list…")).into_element(),
            Some((said, _)) => ui::caption(said).into_element(),
            None => view().into_element(),
        }
    })
    .into_element()
}

/// "your 50%".
fn yours(share: f64) -> String {
    format!("your {:.0}%", share * 100.0)
}

/// The form closed: the button, or the pieces with Change and Undo.
fn resting(p: &Payment, form: Form) -> AnyElement {
    if !p.is_split() {
        let p = p.clone();
        return view()
            .flex_row()
            .child(ui::button("Split payment", Some("scissors"), Btn::Outline, move || form.begin(&p)))
            .into_element();
    }
    let rows = p.pieces.iter().map(|(part, amount, cat, share)| {
        let mine = if *share < 1.0 { format!(" · {}", yours(*share)) } else { String::new() };
        let role = if *part == 0 { " (the rest)" } else { "" };
        view()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .py(px(2.0))
            .child(category::tile(cat, 18.0))
            .child(text(format!("{} · {cat}{role}{mine}", p.money(*amount))).text_size(px(ts::BODY)).tabular_nums().flex_1().min_w(px(0.0)))
            .when(*part == p.shown, |v| v.child(ui::tag("this row")))
    });
    let (change, undo) = (p.clone(), p.clone());
    let list = view()
        .gap(px(2.0))
        .children(rows)
        .child(
            view()
                .flex_row()
                .flex_wrap()
                .gap(px(8.0))
                .pt(px(6.0))
                .child(ui::button("Change", Some("pencil"), Btn::Outline, move || form.begin(&change)))
                .child(ui::button("Undo split", None, Btn::Ghost, move || {
                    let rest = undo.rest_category();
                    send(form, &undo, rest, vec![], "Split undone.");
                })),
        );
    super::transactions::field("Split", list).into_element()
}

/// The open form: a line per part, the rest, Save and Cancel.
fn editor(p: &Payment, names: &[String], form: Form) -> AnyElement {
    let intro = ui::caption_wrap(
        "Move part of this payment to another category. What you don't move stays where it is.",
    );
    let lines = {
        let names = names.to_vec();
        dynamic(move || {
            let rows = (0..form.count.get().min(MAX)).map(|i| line(i, &names, form).into_element());
            view().gap(px(6.0)).children(rows).into_element()
        })
    };
    let more = dynamic(move || {
        if form.count.get() >= MAX {
            return view().into_element();
        }
        view()
            .flex_row()
            .child(ui::button("Add a part", Some("plus"), Btn::Ghost, move || form.add()))
            .into_element()
    });
    let rest = {
        let (p, names) = (p.clone(), names.to_vec());
        dynamic(move || {
            let figure = p.money(left(p.total, &form.lines()).abs());
            let now = form.rest.get().unwrap_or_default();
            let pick = form.rest;
            view()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(text(format!("The rest, {figure}, stays in")).text_size(px(ts::BODY)).tabular_nums())
                .child(chooser_at(Align::Start, dropdown(&now, true), names.clone(), None, Rc::new(move |n| pick.set(Some(n)))))
                .into_element()
        })
    };
    let actions = {
        let p = p.clone();
        dynamic(move || {
            let checked = check(p.total, &form.lines());
            let busy = form.busy.get();
            let cancel = ui::button("Cancel", None, Btn::Ghost, move || form.reset_form());
            let (ok, why) = match &checked {
                Ok(_) => (!busy, String::new()),
                Err(why) => (false, why.clone()),
            };
            let save = {
                let p = p.clone();
                let b = ui::button("Save", None, Btn::Primary, move || {
                    if let Ok((mut parts, _)) = check(p.total, &form.lines()) {
                        // one part per line, in order
                        parts.iter_mut().zip(form.shares).for_each(|(part, share)| part.share = share.get_untracked());
                        let rest = form.rest.get_untracked().unwrap_or_else(|| p.rest_category());
                        send(form, &p, rest, parts, "Saved.");
                    }
                });
                if ok { b } else { b.opacity(0.4).cursor(Cursor::Default) }
            };
            view()
                .gap(px(6.0))
                .child(view().flex_row().flex_wrap().gap(px(8.0)).child(save).child(cancel))
                .when(!why.is_empty(), |v| v.child(ui::caption_wrap(why.clone())))
                .into_element()
        })
    };
    view()
        .gap(px(10.0))
        .p(px(12.0))
        .rounded(ui::r(10.0))
        .border_1()
        .border_color(theme().border)
        .bg(theme().secondary)
        .child(ui::title("Split payment"))
        .child(intro)
        .child(lines)
        .child(more)
        .child(rest)
        .child(actions)
        .into_element()
}

impl Form {
    /// Cancel: back to the closed sheet, what was typed forgotten.
    fn reset_form(self) {
        let note = self.note.get_untracked();
        self.reset();
        self.note.set(note);
    }
}

/// One part's line: amount, category, and a × to drop it.
fn line(i: usize, names: &[String], form: Form) -> View {
    let amount = field(form.amounts[i], "Amount", Some(112.0), || {});
    let sig = form.cats[i];
    let share = form.shares[i].get().map(|s| ui::tag(yours(s)));
    let names = names.to_vec();
    let pick = dynamic(move || {
        let label = sig.get().unwrap_or_else(|| "Category…".into());
        chooser_at(Align::Start, dropdown(&label, true), names.clone(), None, Rc::new(move |n| sig.set(Some(n)))).into_element()
    });
    view()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(amount)
        .child(view().flex_1().min_w(px(0.0)).flex_row().items_center().gap(px(6.0)).child(pick).children(share))
        .child(icon_btn("x", "Drop this part", true, move || form.drop_line(i)))
}

/// Send the split (or, with no parts, its removal) and show the answer.
fn send(form: Form, p: &Payment, rest: String, parts: Vec<Part>, said: &'static str) {
    if form.busy.get_untracked() {
        return;
    }
    form.busy.set(true);
    form.error.set(None);
    form.note.set(None);
    let fut = cats::set_split(&p.key.0, &p.key.1, &rest, p.rest_share(), &parts);
    ui::task(async move {
        let r = reply_json(fut.await);
        form.busy.set(false);
        match r {
            Ok(v) => {
                if let Ok(cs) = serde_json::from_value::<Vec<Category>>(v["categories"].clone())
                    && !cs.is_empty()
                {
                    cats::set(&cs);
                }
                form.open.set(None);
                form.note.set(Some((said, v["data_rev"].as_i64().unwrap_or(0))));
                if let Some(f) = SAVED.with(|s| s.borrow().clone()) {
                    f();
                }
            }
            Err(e) => form.error.set(Some(e)),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(v: &[(&str, Option<&str>)]) -> Vec<(String, Option<String>)> {
        v.iter().map(|(a, c)| (a.to_string(), c.map(String::from))).collect()
    }

    #[test]
    fn a_form_with_every_part_filled_in_and_something_left_can_be_saved() {
        let (parts, rest) = check(-2500.0, &lines(&[("1,200", Some("Deposit")), ("100.5", Some("Fees"))])).unwrap();
        assert_eq!(parts.iter().map(|p| (p.amount, p.category.as_str())).collect::<Vec<_>>(), [(-1200.0, "Deposit"), (-100.5, "Fees")]);
        assert_eq!(rest, -1199.5);
        // a payment coming in takes positive parts
        let (parts, rest) = check(300.0, &lines(&[("100", Some("Refunds"))])).unwrap();
        assert_eq!((parts[0].amount, rest), (100.0, 200.0));
        // a sign typed by hand is the payment's anyway
        assert_eq!(check(-50.0, &lines(&[("-10", Some("A"))])).unwrap().0[0].amount, -10.0);
    }

    #[test]
    fn what_stops_a_save_is_said_in_one_sentence() {
        let why = |l: &[(&str, Option<&str>)]| check(-100.0, &lines(l)).unwrap_err();
        assert!(why(&[]).starts_with("Add a part"));
        assert_eq!(why(&[("", Some("A"))]), "Give every part an amount.");
        assert_eq!(why(&[("abc", Some("A"))]), "\u{201c}abc\u{201d} isn't an amount.");
        assert_eq!(why(&[("0", Some("A"))]), "A part can't be nothing.");
        assert_eq!(why(&[("5", None)]), "Pick a category for every part.");
        assert_eq!(why(&[("5", Some("  "))]), "Pick a category for every part.");
        assert!(why(&[("100", Some("A"))]).contains("something has to stay"));
        assert!(why(&[("60", Some("A")), ("50", Some("B"))]).contains("something has to stay"));
        let many: Vec<(&str, Option<&str>)> = (0..10).map(|_| ("1", Some("A"))).collect();
        assert!(why(&many).contains("9 parts"));
        // the order of the problems: the first line's first
        assert_eq!(why(&[("", None), ("x", Some("A"))]), "Give every part an amount.");
    }

    #[test]
    fn the_rest_follows_the_amounts_that_can_be_read() {
        assert_eq!(left(-2500.0, &lines(&[("1200", None), ("", None), ("oops", None)])), -1300.0);
        assert_eq!(left(-2500.0, &[]), -2500.0);
        assert_eq!(left(80.0, &lines(&[("30.5", Some("A"))])), 49.5);
        assert_eq!(parse_amount("1,200.50"), Some(1200.5), "commas are thousands");
    }

    #[test]
    fn a_payment_is_its_pieces_and_the_rest_keeps_the_share() {
        let e = |part: u32, amount: f64, cat: &str, share: f64| Entry {
            kind: Kind::Bank, date: "2026-03-01".into(), source: "hsbc".into(), account: String::new(), description: "Acme Homes".into(),
            category: cat.into(), amount, currency: "HKD".into(), hkd: Some(amount), share, haystack: String::new(), raw_hash: "p".into(), part, detail: String::new(),
        };
        let l = Ledger { entries: vec![e(0, -1300.0, "Rent", 0.5), e(1, -1200.0, "Deposit", 1.0), Entry { raw_hash: "q".into(), ..e(0, -5.0, "Dining", 1.0) }], ..Default::default() };
        let p = Payment::of(&l, &l.entries[1]).unwrap();
        assert_eq!((p.total, p.is_split(), p.shown), (-2500.0, true, 1));
        assert_eq!((p.rest_category().as_str(), p.rest_share()), ("Rent", Some(0.5)));
        assert_eq!(p.parts(), vec![(-1200.0, "Deposit".to_string(), 1.0)]);
        let whole = Payment::of(&l, &l.entries[2]).unwrap();
        assert!(!whole.is_split() && whole.rest_share().is_none());
        let crypto = Entry { kind: Kind::Crypto, ..e(0, 1.0, "buy", 1.0) };
        assert!(Payment::of(&l, &crypto).is_none());
    }
}
