//! The sheet that adds, changes or deletes an entry of a shared group. What
//! it means and what stops a save is `anser_core::shared::Form`; led works out
//! the rate and each one's part when it is saved, the figures here are so
//! that nobody is surprised.

use std::rc::Rc;

use anser_core::Bundle;
use anser_core::client::{self, Request};
use anser_core::shared::{self, CURRENCIES, EVERY, Entry, Form, Group, Member, Mode, Pay};
use nsh_base::{CalendarEntry, CalendarItemKind, PickedDate, date_picker, menu, sheet, theme};
use nsh_core::element::input;
use nsh_core::overlay::Align;
use nsh_core::prelude::*;
use serde_json::{Value, json};

use super::{Shared, exact, short};
use crate::filterbar::{POPUP, check_item};
use crate::pages::categories::{choices_at, dropdown, field, icon_btn, reply_json};
use crate::pages::transactions;
use crate::store::{self, Store};
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;
use crate::{fmt, icon, shell};

/// How many people can have a part typed for them.
const PEOPLE: usize = 16;

/// What is picked is in `open`; what is typed has a signal of its own, so
/// that typing draws no field again. All made with the page.
#[derive(Clone, Copy)]
pub struct Fields {
    /// the group as it was when the form opened, and the choices; None: closed
    open: Signal<Option<(Rc<Group>, Form)>>,
    amount: Signal<String>,
    title: Signal<String>,
    note: Signal<String>,
    charged: Signal<String>,
    /// by the people's order in the form
    parts: [Signal<String>; PEOPLE],
    busy: Signal<bool>,
    error: Signal<Option<String>>,
    /// Delete was pressed once
    sure: Signal<bool>,
}

impl Fields {
    pub fn new() -> Self {
        let text = || signal(String::new());
        Fields {
            open: signal(None),
            amount: text(),
            title: text(),
            note: text(),
            charged: text(),
            parts: std::array::from_fn(|_| text()),
            busy: signal(false),
            error: signal(None),
            sure: signal(false),
        }
    }

    pub fn add(self, g: &Group) {
        self.begin(g, Form::new(g, new_id(g), store::today()));
    }

    pub fn pay(self, g: &Group, p: &Pay) {
        self.begin(g, Form::paying(g, new_id(g), store::today(), p));
    }

    pub fn change(self, g: &Group, e: &Entry) {
        self.begin(g, Form::of(g, e));
    }

    fn begin(self, g: &Group, f: Form) {
        self.amount.set(f.amount.clone());
        self.title.set(f.title.clone());
        self.note.set(f.note.clone());
        self.charged.set(f.charged.clone());
        self.type_parts(g, &f);
        self.busy.set(false);
        self.error.set(None);
        self.sure.set(false);
        self.open.set(Some((Rc::new(g.clone()), f)));
    }

    fn type_parts(self, g: &Group, f: &Form) {
        let people = f.people(g);
        for (i, sig) in self.parts.iter().enumerate() {
            sig.set(people.get(i).and_then(|m| f.parts.get(&m.id)).cloned().unwrap_or_default());
        }
    }

    pub fn is_open(self) -> bool {
        self.open.with_untracked(Option::is_some)
    }

    pub fn close(self) {
        if self.is_open() {
            self.open.set(None);
        }
    }

    /// Another choice: the form is drawn again with it.
    fn pick(self, f: impl FnOnce(&Group, &mut Form)) {
        self.error.set(None);
        self.sure.set(false);
        self.open.update(|o| {
            if let Some((g, form)) = o {
                f(g, form);
            }
        });
    }

    fn split_as(self, mode: Mode) {
        let Some((g, mut f)) = self.now() else { return };
        f.split_as(&g, mode);
        self.type_parts(&g, &f);
        self.pick(|_, form| *form = f);
    }

    /// The form with what is typed in it now.
    fn now(self) -> Option<(Rc<Group>, Form)> {
        let (g, mut f) = self.open.get()?;
        (f.amount, f.title, f.note, f.charged) = (self.amount.get(), self.title.get(), self.note.get(), self.charged.get());
        f.parts = f.people(&g).into_iter().zip(self.parts).map(|(m, t)| (m.id, t.get())).collect();
        Some((g, f))
    }
}

fn new_id(g: &Group) -> String {
    shared::new_id(g, chrono::Utc::now().timestamp_millis())
}

/// How many `to` one `from` is, by the copy's rates (each currency in the base).
pub(super) fn rate(b: &Bundle, from: &str, to: &str) -> Option<f64> {
    let base = b.str(&["fx", "base"]);
    let one = |c: &str| if Some(c) == base { Some(1.) } else { b.f64(&["fx", c]).filter(|r| *r > 0.) };
    Some(one(from)? / one(to)?)
}

/// Send `op`; what led made of it is on the page at once.
fn send(sh: Shared, op: Value, sync: Rc<dyn Fn()>) {
    let form = sh.form;
    if form.busy.get_untracked() {
        return;
    }
    form.busy.set(true);
    form.error.set(None);
    let sent = client::send(Request::new("POST", "/api/shared").json(&json!({"ops": [op]})));
    ui::task(async move {
        let r = reply_json(sent.await);
        form.busy.set(false);
        match r {
            Ok(v) => {
                sh.saved(&v["changed"]);
                form.close();
                sync();
            }
            Err(e) => form.error.set(Some(e)),
        }
    });
}

fn save(sh: Shared, sync: &Rc<dyn Fn()>) {
    let Some((g, f)) = untracked(|| sh.form.now()) else { return };
    match f.op(&g, store::today()) {
        Ok(op) => send(sh, op, sync.clone()),
        Err(why) => sh.form.error.set(Some(why)),
    }
}

/// The sheet, while the form is open: over the page, drawn again when
/// something is picked.
pub fn detail(sh: Shared, store: impl Fn() -> Option<Rc<Store>> + Clone + 'static, sync: Rc<dyn Fn()>) -> impl IntoElement {
    let open = computed(move || sh.form.open.with(Option::is_some));
    dynamic(move || {
        if !open.get() {
            return vec![];
        }
        // a phone has no room beside it: the sheet takes the screen
        let width = if shell::compact() { "w-full".to_owned() } else { format!("w-{}", crate::zoom::class_px(460.)) };
        let (store, sync) = (store.clone(), sync.clone());
        let body = dynamic(move || {
            let Some((g, f)) = sh.form.open.get() else { return vec![] };
            vec![body(sh, &g, &f, store(), &sync).into_element()]
        });
        vec![sheet()
            .default_open(true)
            .side(nsh_core::overlay::Placement::Right)
            .popup_class(format!("{width} bg-background border-l border-border"))
            .on_close(move || sh.form.close())
            .child(scroll().flex_1().child(view().child(body)))
            .into_element()]
    })
}

/// One of these people: side by side when they are few.
fn person(all: &[Member], g: &Rc<Group>, chosen: &str, pick: impl Fn(&str) + Clone + 'static) -> View {
    if all.len() <= 4 {
        let names: Vec<(&str, usize)> = all.iter().enumerate().map(|(i, m)| (g.you(&m.id), i)).collect();
        let at = all.iter().position(|m| m.id == chosen).unwrap_or(usize::MAX);
        let ids: Vec<String> = all.iter().map(|m| m.id.clone()).collect();
        return ui::segmented(&names, at, move |i| pick(&ids[i]));
    }
    let choices = all.iter().map(|m| (m.id.clone(), g.you(&m.id).to_owned())).collect();
    view().flex_row().child(choices_at(Align::Start, dropdown(g.you(chosen), true), "Search people…", false, choices, Rc::new(move |m| pick(&m))))
}

fn body(sh: Shared, g: &Rc<Group>, f: &Form, store: Option<Rc<Store>>, sync: &Rc<dyn Fn()>) -> View {
    let form = sh.form;
    let people = f.people(g);
    let payment = f.kind == "payment";
    let heading = match (&f.was, payment) {
        (Some(e), _) => e.title().to_owned(),
        (None, true) => "Add a payment".into(),
        (None, false) => format!("Add to {}", g.name),
    };
    let kinds = [("Expense", "expense"), ("Payment", "payment"), ("Money in", "income")];
    let by = f.by.clone();
    let paid_by = match f.kind.as_str() { "payment" => "From", "income" => "Received by", _ => "Paid by" };
    let submit = { let sync = sync.clone(); move || save(sh, &sync) };

    view().p(px(sp::XL)).gap(px(sp::L))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::title(heading).number_of_lines(1u32).flex_1().min_w(px(0.0)))
            .child(icon_btn("x", "Close", true, move || form.close())))
        .child(ui::segmented(&kinds, kinds.iter().map(|k| k.1).find(|k| *k == f.kind).unwrap_or("expense"),
            move |k| form.pick(|g, f| f.choose(g, k, &by.clone()))))
        .child(amount(sh, g, f, submit.clone()))
        .when(f.currency != g.currency, |d| d.child(charged(sh, g, f, store, submit.clone())))
        .child(view()
            .child(transactions::field(if payment { "Note" } else { "For" }, view().flex_row()
                .child(field(form.title, if payment { "Optional" } else { "What was it?" }, None, submit.clone()).min_w(px(0.0)))))
            .child(transactions::field("Date", date(sh, &f.date)))
            .child(transactions::field(paid_by, {
                let kind = f.kind.clone();
                person(&people, g, &f.by, move |m| form.pick(|g, f| f.choose(g, &kind, m)))
            }))
            .when(payment, |d| {
                let others: Vec<Member> = people.iter().filter(|m| m.id != f.by).cloned().collect();
                d.child(transactions::field("To", person(&others, g, &f.to, move |m| form.pick(|_, f| f.to = m.to_owned()))))
            })
            .when(!payment, |d| d.child(transactions::field("Split", split(sh, g, f, &people))))
            .child(transactions::field("Repeats", repeats(sh, f)))
            // a payment has one line for words; what its details say already stays
            .when(!payment || !f.note.is_empty(), |d| {
                d.child(transactions::field("Details", view().flex_row().child(field(form.note, "Optional", None, submit.clone()).min_w(px(0.0)))))
            }))
        .when_some(f.was.as_ref().map(|e| origin(g, e)), |d, o| d.child(ui::caption_wrap(o)))
        .child(actions(sh, g, f, sync))
}

/// The amount, as large as it matters, and its currency.
fn amount(sh: Shared, g: &Rc<Group>, f: &Form, submit: impl Fn() + 'static) -> View {
    let form = sh.form;
    // the group's, then those it was spent in, then the others
    let mut codes = vec![g.currency.clone()];
    for c in g.entries.iter().map(|e| e.currency.as_str()).chain([fmt::base_ccy().as_str()]).chain(CURRENCIES) {
        if !codes.iter().any(|x| x == c) {
            codes.push(c.to_owned());
        }
    }
    let choices = codes.into_iter().map(|c| (c.clone(), c)).collect();
    let pick = choices_at(Align::Start, dropdown(&f.currency, true).h(px(34.0)), "Search currencies…", false, choices, Rc::new(move |c: String| {
        form.charged.set(String::new());
        form.pick(|_, f| f.currency = c);
    }));
    let blank = f.amount.is_empty() && f.was.is_none();
    view().flex_row().items_center().gap(px(10.0)).pb(px(6.0)).border_b_1().border_color(theme().input)
        .child(pick)
        .child(input().flex_1().min_w(px(0.0)).text_size(px(28.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums().placeholder("0").auto_focus(blank)
            .label("Amount")
            .value(move || form.amount.get())
            .on_change(move |v: &str| form.amount.set(v.to_owned()))
            .on_submit(move |_: &str| submit()))
}

/// In another currency: what the bank charged, or about what it will be.
fn charged(sh: Shared, g: &Rc<Group>, f: &Form, store: Option<Rc<Store>>, submit: impl Fn() + 'static) -> View {
    let form = sh.form;
    let r = store.and_then(|s| rate(&s.bundle, &f.currency, &g.currency));
    let (ccy, own) = (f.currency.clone(), g.currency.clone());
    let about = move || -> SharedString {
        let sum = shared::typed(&form.amount.get(), &ccy).zip(r).map(|(a, r)| exact(shared::convert(a, r, &ccy, &own), &own));
        match (form.charged.with(|c| c.trim().is_empty()), sum) {
            (false, _) => "At your bank's rate.".into(),
            (true, Some(sum)) => format!("About {sum}. Left empty, led takes the day's rate.").into(),
            (true, None) => "Left empty, led takes the day's rate.".into(),
        }
    };
    view().gap(px(6.0))
        .child(view().flex_row().items_center().gap(px(10.0))
            .child(ui::caption(format!("Charged in {}", g.currency)))
            .child(field(form.charged, "If you know it", Some(130.0), submit)))
        .child(ui::caption(about).number_of_lines(2u32))
}

fn date(sh: Shared, at: &str) -> impl IntoElement + use<> {
    let on = shared::day(at).unwrap_or_else(store::today);
    let shown = view().flex_row().items_center().gap(px(6.0)).h(px(28.0)).px(px(8.0)).rounded(ui::r(6.0)).border_1().border_color(theme().input).cursor(Cursor::Pointer)
        .hover(|s| s.bg(theme().accent))
        .child(icon::icon("calendar", 14.0).text_color(theme().muted_foreground))
        .child(text(on.format("%a %-d %b %Y").to_string()).text_size(px(ts::BODY)).tabular_nums());
    let item = format!("h-{0} min-w-{0} px-1 items-center justify-center rounded-md text-{1} hover:bg-accent selected:bg-primary selected:hover:bg-primary selected:text-primary-foreground \
        data-today:font-semibold data-outside:opacity-40", crate::zoom::class_px(32.), crate::zoom::class_px(13.));
    view().flex_row().child(date_picker()
        .value(on)
        .first_day_of_week(1u32)
        .accessibility_label("Date")
        .popup_class(format!("{POPUP} p-2"))
        .header_class("pb-1")
        .item_class(item)
        .render_item(|e: &CalendarEntry| match e.kind {
            CalendarItemKind::Previous => icon::icon("chevron-left", 14.0).into_element(),
            CalendarItemKind::Next => icon::icon("chevron-right", 14.0).into_element(),
            CalendarItemKind::Weekday => ui::caption(["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"][e.value.rem_euclid(7) as usize]).into_element(),
            CalendarItemKind::Month | CalendarItemKind::MonthToggle => text(fmt::month_label(&format!("2000-{:02}", e.value))[..3].to_owned()).into_element(),
            _ => text(e.value.to_string()).into_element(),
        })
        .trigger(shown)
        .on_change(move |p: &PickedDate| {
            if let Some(d) = p.value.start() {
                sh.form.pick(|_, f| f.date = d.date().to_string());
            }
        }))
}

/// How it is split: the way, and each one's part of it.
fn split(sh: Shared, g: &Rc<Group>, f: &Form, people: &[Member]) -> View {
    let form = sh.form;
    let mut modes = vec![("Equally", Mode::Equal)];
    if g.usual.is_some() {
        modes.insert(0, ("Usual", Mode::Usual));
    }
    if people.len() <= PEOPLE {
        modes.extend([("Shares", Mode::Shares), ("Amounts", Mode::Exact)]);
    }
    let preview = computed(move || form.now().map(|(g, f)| f.preview(&g)).unwrap_or_default());
    let usual = f.mode == Mode::Usual;
    let rows = people.iter().enumerate().filter(|(_, m)| !usual || f.on.contains(&m.id)).map(|(i, m)| {
        let on = f.on.contains(&m.id);
        let (id, flip, ccy) = (m.id.clone(), m.id.clone(), f.currency.clone());
        let part = move || -> SharedString { preview.with(|p| p.get(&id).map(|v| exact(*v, &ccy))).unwrap_or_default().into() };
        let tick = view().w(px(16.0)).h(px(16.0)).flex_shrink_0().items_center().justify_center().rounded(ui::r(4.0)).border_1()
            .border_color(if on { theme().primary } else { theme().input }).bg(if on { theme().primary } else { theme().primary.opacity(0.) })
            .when(on, |d| d.child(icon::icon("check", 11.0).text_color(theme().primary_foreground)));
        view().flex_row().items_center().gap(px(8.0)).min_h(px(if shell::compact() { 40.0 } else { 32.0 }))
            .child(view().flex_row().items_center().gap(px(8.0)).flex_1().min_w(px(0.0)).py(px(4.0))
                .when(!usual, |d| d.cursor(Cursor::Pointer).on_press(move |_: &PressEvent| form.pick(|_, f| {
                    if !f.on.remove(&flip) {
                        f.on.insert(flip.clone());
                    }
                })).child(tick))
                .child(text(g.you(&m.id).to_owned()).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32)
                    .when(!on, |t| t.text_color(theme().muted_foreground)))
                .child(ui::caption(part).tabular_nums()))
            .when(on && matches!(f.mode, Mode::Shares | Mode::Exact), |d| {
                d.child(field(form.parts[i], if f.mode == Mode::Shares { "1" } else { "0" }, Some(86.0), || {}))
            })
    });
    let ccy = f.currency.clone();
    let left = move || -> SharedString {
        match form.now().and_then(|(_, f)| f.left()) {
            Some(0) | None => "".into(),
            Some(v) => format!("{} {}", exact(v.abs(), &ccy), if v > 0 { "left" } else { "too much" }).into(),
        }
    };
    view().gap(px(6.0))
        .child(ui::segmented(&modes, f.mode, move |m| untracked(|| form.split_as(m))))
        .child(view().children(rows))
        .when(f.mode == Mode::Exact, |d| d.child(ui::caption(left).text_color(ui::tok("warning")).tabular_nums()))
}

/// Whether it comes back by itself, and when next.
fn repeats(sh: Shared, f: &Form) -> View {
    let form = sh.form;
    let now = f.every.as_deref().and_then(shared::every);
    let every = |label: &'static str, key: Option<&'static str>| check_item(label, f.every.as_deref() == key, move || form.pick(|_, f| f.every = key.map(str::to_owned)));
    let list = menu().popup_class(POPUP).trigger(dropdown(now.unwrap_or("never"), true).h(px(28.0))).child(every("never", None))
        .children(EVERY.map(|(key, label)| every(label, Some(key))));
    let next = shared::day(&f.date).and_then(|d| f.repeat(d, store::today())).and_then(|r| shared::day(&r.next));
    view().flex_row().flex_wrap().items_center().gap(px(10.0)).child(list)
        .when_some(next, |d, n| d.child(ui::caption(format!("next on {}, by itself", short(n)))))
}

/// "Added by Sam, changed by you."
fn origin(g: &Group, e: &Entry) -> String {
    let you = |m: &str| if m == g.me { "you".to_owned() } else { g.name_of(m).to_owned() };
    let from = if e.auto { "Added by itself".into() } else { format!("Added by {}", you(&e.added_by)) };
    let changed = e.changed_by.as_deref().map(|m| format!(", changed by {}", you(m))).unwrap_or_default();
    format!("{from}{changed}. A change here shows for everyone in {}.", g.name)
}

fn actions(sh: Shared, g: &Rc<Group>, f: &Form, sync: &Rc<dyn Fn()>) -> View {
    let form = sh.form;
    let label = if f.was.is_some() { "Save" } else { "Add" };
    let gone = f.was.as_ref().map(|e| json!({"op": "del_entry", "group": g.id, "entry": e.id}));
    let (sync, sync2) = (sync.clone(), sync.clone());
    let buttons = dynamic(move || {
        let busy = form.busy.get();
        let sync = sync.clone();
        let save = ui::button(if busy { "Saving…" } else { label }, None, Btn::Primary, move || save(sh, &sync));
        let mut row = view().flex_row().flex_wrap().gap(px(8.0))
            .child(if busy { save.opacity(0.5) } else { save })
            .child(ui::button("Cancel", None, Btn::Ghost, move || form.close()));
        if let Some(op) = gone.clone() {
            let (sure, sync) = (form.sure.get(), sync2.clone());
            row = row.child(view().flex_1()).child(ui::button(if sure { "Delete for everyone" } else { "Delete" }, Some("trash"), if sure { Btn::Danger } else { Btn::Ghost }, move || {
                if sure { send(sh, op.clone(), sync.clone()) } else { form.sure.set(true) }
            }));
        }
        vec![row.into_element()]
    });
    let error = dynamic(move || form.error.get().map(|e| vec![ui::caption_wrap(e).text_color(ui::money_out()).into_element()]).unwrap_or_default());
    view().gap(px(8.0)).child(error).child(buttons)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rate_goes_through_the_base() {
        let b = Bundle(json!({"fx": {"base": "HKD", "GBP": 10.0, "JPY": 0.05}}));
        assert_eq!((rate(&b, "GBP", "JPY"), rate(&b, "GBP", "HKD"), rate(&b, "GBP", "XXX")), (Some(200.), Some(10.), None));
    }

    #[test]
    fn an_entry_says_whose_it_is() {
        let m = |id: &str, name: &str| Member { id: id.into(), name: name.into(), gone: false };
        let g = Group { name: "Flat".into(), me: "ann".into(), members: vec![m("ann", "Ann"), m("bo", "Bo")], ..Group::default() };
        let e = Entry { added_by: "bo".into(), changed_by: Some("ann".into()), ..Entry::default() };
        assert!(origin(&g, &e).starts_with("Added by Bo, changed by you. "));
        assert!(origin(&g, &Entry { auto: true, ..Entry::default() }).starts_with("Added by itself. "));
    }
}
