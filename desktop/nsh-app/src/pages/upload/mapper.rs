//! "Map columns…": describe a CSV or spreadsheet no source reads, once, as a
//! format definition (engine `sources::format`). Opened from an Upload row
//! that says *unknown format*, in a sheet from the right.
//!
//! The sheet shows the file's first rows with each column's role, one
//! dropdown per role (date, amount or money out + money in, description,
//! balance, account, currency), the date pattern (detected, with an
//! override), the decimal separator, the sign convention, the kind, and a
//! live preview of the rows as the definition reads them, each unreadable
//! row in red. *Save as format* names it and writes the TOML to this
//! machine's formats folder ([`crate::formats::local_dir`]); the page then
//! sends it to the server and reads the file again, now as a known source.
//!
//! Changed from the GPUI mapper:
//! * the typed currency is its own field and joins the definition only when
//!   previewing or saving (typing in it redraws the preview, not the form)
//! * the two-way choices (numbers, amounts, sign, kind) are the app's
//!   segmented control, not hand-made toggle buttons
//! * a sheet, not a window-locking dialog: Esc or a press outside closes it

use std::path::PathBuf;
use std::rc::Rc;

use finance_engine::sources::format::{self, Draft, FormatDef, FormatKind, Names, RowOut, Sign};
use finance_engine::sources::grid::{ReadOpts, Val};
use nsh_base::{menu, sheet, theme};
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::filterbar::{POPUP, check_item, menu_line};
use crate::fmt;
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;

/// Rows of the live preview.
const PREVIEW: usize = 12;
/// Rows of the raw table.
const RAW: usize = 4;
const COL_W: f32 = 128.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Date,
    Amount,
    Debit,
    Credit,
    Description,
    Balance,
    Account,
    Currency,
}

impl Role {
    fn label(self) -> &'static str {
        match self {
            Role::Date => "Date",
            Role::Amount => "Amount",
            Role::Debit => "Money out",
            Role::Credit => "Money in",
            Role::Description => "Description",
            Role::Balance => "Balance",
            Role::Account => "Account",
            Role::Currency => "Currency",
        }
    }

    fn required(self) -> bool {
        matches!(self, Role::Date | Role::Amount | Role::Description)
    }
}

/// The file the sheet is open on.
#[derive(Clone, PartialEq)]
struct Open {
    id: usize,
    path: PathBuf,
    name: String,
}

/// The guess (never equal: every change redraws).
#[derive(Clone)]
struct Dr(Result<Draft, String>);

impl PartialEq for Dr {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

/// The definition being built (never equal, as above).
#[derive(Clone, Default)]
struct Df(FormatDef);

impl PartialEq for Df {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

/// What a saved definition tells the page: row id, file, definition.
pub struct Saved {
    pub id: usize,
    pub path: PathBuf,
    pub def: FormatDef,
}

/// The sheet's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Map {
    open: Signal<Option<Open>>,
    sheet: Signal<Option<String>>,
    draft: Signal<Dr>,
    def: Signal<Df>,
    /// money out + money in, rather than one signed amount column
    two: Signal<bool>,
    name: Signal<String>,
    currency: Signal<String>,
    error: Signal<Option<String>>,
}

impl Map {
    pub fn new() -> Self {
        Map {
            open: signal(None),
            sheet: signal(None),
            draft: signal(Dr(Err(String::new()))),
            def: signal(Df::default()),
            two: signal(false),
            name: signal(String::new()),
            currency: signal(String::new()),
            error: signal(None),
        }
    }

    /// Open the sheet on row `id`'s file.
    pub fn begin(self, id: usize, path: PathBuf, name: String) {
        let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        self.name.set(guess_name(&stem));
        self.currency.set(String::new());
        self.sheet.set(None);
        self.error.set(None);
        self.def.set(Df::default());
        self.open.set(Some(Open { id, path, name }));
        self.load();
    }

    pub fn close(self) {
        self.open.set(None);
    }

    /// (Re)read the file and guess: on open, and when the sheet changes.
    fn load(self) {
        let Some(path) = self.open.with_untracked(|o| o.as_ref().map(|o| o.path.clone())) else { return };
        let opts = ReadOpts { sheet: self.sheet.get_untracked(), ..ReadOpts::default() };
        let draft = format::guess(&path, &opts).map_err(|e| format!("{e:#}"));
        if let Ok(d) = &draft {
            let two = d.def.columns.amount.is_none() && (d.def.columns.debit.is_some() || d.def.columns.credit.is_some());
            self.def.set(Df(d.def.clone()));
            self.two.set(two);
            self.sync_detect();
        }
        self.draft.set(Dr(draft));
    }

    /// The header signature is every mapped column (so a file of this bank
    /// is recognized by the columns this definition reads).
    fn sync_detect(self) {
        self.def.update(|d| {
            let c = &d.0.columns;
            let mut cols: Vec<String> = Vec::new();
            for n in [Some(&c.date), c.amount.as_ref(), c.debit.as_ref(), c.credit.as_ref(), c.balance.as_ref()]
                .into_iter()
                .flatten()
                .chain(c.description.0.iter())
            {
                if !n.is_empty() && !cols.contains(n) {
                    cols.push(n.clone());
                }
            }
            d.0.detect.columns = cols;
        });
    }

    fn get(def: &FormatDef, role: Role) -> Vec<String> {
        let c = &def.columns;
        match role {
            Role::Date => (!c.date.is_empty()).then(|| c.date.clone()).into_iter().collect(),
            Role::Amount => c.amount.clone().into_iter().collect(),
            Role::Debit => c.debit.clone().into_iter().collect(),
            Role::Credit => c.credit.clone().into_iter().collect(),
            Role::Description => c.description.0.clone(),
            Role::Balance => c.balance.clone().into_iter().collect(),
            Role::Account => c.account.clone().into_iter().collect(),
            Role::Currency => c.currency.clone().into_iter().collect(),
        }
    }

    /// Assign `col` to `role` (None clears it). The description takes
    /// several columns: picking one toggles it.
    fn set(self, role: Role, col: Option<String>) {
        self.def.update(|d| {
            let c = &mut d.0.columns;
            match role {
                Role::Date => c.date = col.unwrap_or_default(),
                Role::Amount => c.amount = col,
                Role::Debit => c.debit = col,
                Role::Credit => c.credit = col,
                Role::Balance => c.balance = col,
                Role::Account => c.account = col,
                Role::Currency => c.currency = col,
                Role::Description => match col {
                    None => c.description = Names::default(),
                    Some(n) => {
                        if let Some(i) = c.description.0.iter().position(|x| *x == n) {
                            c.description.0.remove(i);
                        } else {
                            c.description.0.push(n);
                        }
                    }
                },
            }
        });
        if role == Role::Date {
            self.redetect_dates();
        }
        self.sync_detect();
        self.error.set(None);
    }

    fn redetect_dates(self) {
        let date = self.def.with_untracked(|d| d.0.columns.date.clone());
        let mut first = None;
        self.draft.update(|d| {
            let Ok(d) = &mut d.0 else { return };
            let ix = d.columns.iter().position(|c| *c == date);
            let vals: Vec<Val> = ix.map(|i| d.rows[d.header + 1..].iter().filter_map(|r| r.get(i).cloned()).collect()).unwrap_or_default();
            d.date_formats = format::detect_date_formats(&vals);
            first = d.date_formats.first().map(|f| f.to_string());
        });
        if let Some(f) = first {
            self.def.update(|d| d.0.parse.date_format = Names(vec![f]));
        }
    }

    fn set_two_columns(self, two: bool) {
        self.two.set(two);
        self.def.update(|d| {
            let c = &mut d.0.columns;
            if two && c.amount.is_some() {
                c.debit = c.amount.take();
            } else if !two && c.amount.is_none() {
                c.amount = c.debit.take().or(c.credit.take());
                c.debit = None;
                c.credit = None;
            }
        });
        self.sync_detect();
        self.error.set(None);
    }

    /// The definition as the preview and the save read it: the typed
    /// currency joins unless a column gives it per row.
    fn with_currency(self, def: &mut FormatDef) {
        if def.columns.currency.is_some() {
            def.currency = None;
        } else {
            def.currency = Some(self.currency.get_untracked().trim().to_uppercase());
        }
    }

    fn preview(self) -> Result<Vec<RowOut>, String> {
        let Dr(Ok(d)) = self.draft.get() else { return Err(String::new()) };
        let mut def = self.def.get().0;
        if def.detect.columns.is_empty() {
            return Err("Pick the date, amount and description columns.".into());
        }
        // the header row the draft found, whatever the signature picks
        def.parse.skip_rows = Some(d.header);
        self.with_currency(&mut def);
        // no currency typed yet: the rows still preview
        if def.columns.currency.is_none() && def.currency.as_deref().is_none_or(str::is_empty) {
            def.currency = Some("?".into());
        }
        def.rows(&d.rows).map_err(|e| format!("{e:#}"))
    }

    /// Validate and save locally; the definition, or what to tell the user.
    pub fn save(self) -> Option<Saved> {
        let fail = |e: String| {
            self.error.set(Some(e));
            None
        };
        let name = self.name.get_untracked().trim().to_string();
        let mut def = self.def.get_untracked().0;
        def.label = name.clone();
        def.id = format::slug(&name);
        self.with_currency(&mut def);
        if name.is_empty() {
            return fail("Give the format a name (the bank's).".into());
        }
        if let Some(f) = format::get(&def.id).filter(|f| f.builtin) {
            return fail(format!("\"{}\" is a built-in format's id: pick another name.", f.def.id));
        }
        if let Err(e) = def.validate() {
            return fail(format!("{e:#}"));
        }
        match self.preview() {
            Ok(rows) if rows.iter().any(|r| matches!(r.row, Ok(Some(_)))) => {}
            Ok(_) => return fail("No row reads yet: check the date and amount columns.".into()),
            Err(e) => return fail(e),
        }
        if let Err(e) = format::save(&crate::formats::local_dir(), &def) {
            return fail(format!("couldn't save it: {e:#}"));
        }
        let open = self.open.get_untracked()?;
        self.open.set(None);
        Some(Saved { id: open.id, path: open.path, def })
    }
}

impl Default for Map {
    fn default() -> Self {
        Self::new()
    }
}

/// "barclays-statement-2026-03" -> "Barclays"
fn guess_name(stem: &str) -> String {
    let word: String = stem.chars().take_while(|c| c.is_alphabetic()).collect();
    if word.len() < 3 || ["export", "statement", "transactions", "account", "download", "activity"].contains(&word.to_lowercase().as_str()) {
        return String::new();
    }
    let mut c = word.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase()).unwrap_or_default()
}

// ---------- rendering ----------

/// The sheet, while a file is open. `saved` takes what *Save as format* made.
pub fn render(map: Map, saved: Rc<dyn Fn(Saved)>) -> impl IntoElement {
    dynamic(move || {
        let Some(open) = map.open.get() else { return vec![] };
        let saved = saved.clone();
        vec![sheet()
            .default_open(true)
            .side(nsh_core::overlay::Placement::Right)
            .popup_class(format!("w-{} bg-background border-l border-border", crate::zoom::class_px(860.)))
            .on_close(move || map.close())
            .child(
                view()
                    .flex_1()
                    .min_h(px(0.0))
                    .gap(px(sp::M))
                    .p(px(sp::L))
                    .child(
                        view().flex_row().items_center().gap(px(8.0))
                            .child(ui::title(format!("Map columns · {}", open.name)).flex_1().min_w(px(0.0)).number_of_lines(1u32))
                            .child(
                                view().w(px(24.0)).h(px(24.0)).rounded(ui::r(6.0)).items_center().justify_center().cursor(Cursor::Pointer)
                                    .hover(|s| s.bg(theme().accent))
                                    .on_press(move |_: &PressEvent| map.close())
                                    .child(crate::icon::icon("x", 14.0).text_color(theme().muted_foreground)),
                            ),
                    )
                    .child(scroll().flex_1().child(body(map, open.name.clone())))
                    .child(footer(map, saved)),
            )
            .into_element()]
    })
}

fn footer(map: Map, saved: Rc<dyn Fn(Saved)>) -> View {
    view().flex_row().items_center().justify_end().gap(px(8.0))
        .child(dynamic(move || {
            map.error.get()
                .map(|e| vec![ui::caption_wrap(e).text_color(ui::money_out()).flex_1().min_w(px(0.0)).into_element()])
                .unwrap_or_default()
        }))
        .child(ui::button("Cancel", None, Btn::Ghost, move || map.close()))
        .child(ui::button("Save as format", Some("check"), Btn::Primary, move || {
            if let Some(s) = map.save() {
                saved(s);
            }
        }))
}

fn field(label: &str, required: bool, control: impl IntoElement) -> View {
    view().gap(px(4.0)).min_w(px(150.0))
        .child(view().flex_row().gap(px(3.0))
            .child(ui::caption(label.to_owned()))
            .when(required, |d| d.child(text("*").text_size(px(ts::CAPTION)).text_color(theme().primary))))
        .child(control)
}

/// One entry of a dropdown.
enum Item {
    Check(String, bool, Rc<dyn Fn()>),
    Line,
}

fn dropdown(label: &str, items: Vec<Item>) -> View {
    let mut m = menu().popup_class(POPUP).trigger(ui::button(label, Some("chevron-down"), Btn::Outline, || {}));
    for item in items {
        m = match item {
            Item::Line => m.child(menu_line()),
            Item::Check(l, on, press) => m.child(check_item(&l, on, move || press())),
        };
    }
    view().child(m)
}

/// A dropdown of the file's columns for one role.
fn column_picker(map: Map, role: Role, current: &[String], columns: &[String]) -> View {
    let label = match current {
        [] => "—".to_string(),
        [one] => one.clone(),
        many => many.join(" + "),
    };
    let mut items = Vec::new();
    if role != Role::Description || !current.is_empty() {
        let none = if role == Role::Description { "Clear" } else { "— none" };
        items.push(Item::Check(none.into(), false, Rc::new(move || map.set(role, None))));
    }
    for c in columns.iter().filter(|c| !c.trim().is_empty()) {
        let name = c.clone();
        items.push(Item::Check(c.clone(), current.contains(c), Rc::new(move || map.set(role, Some(name.clone())))));
    }
    dropdown(&label, items)
}

/// The role a column is mapped to, for the raw table's caption.
fn role_of(def: &FormatDef, name: &str) -> Option<&'static str> {
    let c = &def.columns;
    let is = |o: &Option<String>| o.as_deref() == Some(name);
    if c.date == name {
        Some("date")
    } else if is(&c.amount) {
        Some("amount")
    } else if is(&c.debit) {
        Some("out")
    } else if is(&c.credit) {
        Some("in")
    } else if c.description.0.iter().any(|x| x == name) {
        Some("description")
    } else if is(&c.balance) {
        Some("balance")
    } else if is(&c.account) {
        Some("account")
    } else if is(&c.currency) {
        Some("currency")
    } else {
        None
    }
}

fn raw_table(d: &Draft, def: &FormatDef) -> View {
    let cell = |t: String, head: bool, mapped: bool| {
        let c = text(t).w(px(COL_W)).flex_shrink_0().px(px(6.0)).py(px(4.0)).text_size(px(ts::CAPTION)).number_of_lines(1u32)
            .when(head, |c| c.font_weight(FontWeight::SEMIBOLD));
        view().w(px(COL_W)).flex_shrink_0().bg(if mapped { theme().primary.opacity(0.08) } else { theme().primary.opacity(0.0) }).child(c)
    };
    let header = view().flex_row().children(d.columns.iter().map(|c| {
        let role = role_of(def, c);
        view().w(px(COL_W)).flex_shrink_0()
            .child(cell(c.clone(), true, role.is_some()))
            .child(view().h(px(16.0)).px(px(6.0))
                .bg(if role.is_some() { theme().primary.opacity(0.08) } else { theme().primary.opacity(0.0) })
                .child(text(role.unwrap_or("")).text_size(px(10.0)).text_color(theme().primary)))
    }));
    let rows = d.rows[d.header + 1..].iter().take(RAW).map(|r| {
        view().flex_row().border_t_1().border_color(theme().border).children((0..d.columns.len()).map(|i| {
            let v = r.get(i).map(Val::text).unwrap_or_default();
            cell(v, false, role_of(def, &d.columns[i]).is_some())
        }))
    });
    view().rounded(ui::r(6.0)).border_1().border_color(theme().border).overflow_hidden()
        .child(scroll().horizontal().child(view().min_w(px(COL_W * d.columns.len() as f32)).child(header).children(rows)))
}

fn preview_list(rows: &Result<Vec<RowOut>, String>) -> View {
    let list = match rows {
        Err(e) if e.is_empty() => return view(),
        Err(e) => return view().child(ui::caption_wrap(e.clone()).text_color(ui::tok("warning"))),
        Ok(r) => r,
    };
    let read = list.iter().filter(|r| matches!(r.row, Ok(Some(_)))).count();
    let bad = list.iter().filter(|r| r.row.is_err()).count();
    let skipped = list.iter().filter(|r| matches!(r.row, Ok(None))).count();
    let mut bits = vec![format!("{} read", fmt::count(read as f64))];
    if bad > 0 {
        bits.push(format!("{} unreadable", fmt::count(bad as f64)));
    }
    if skipped > 0 {
        bits.push(format!("{} skipped (blank or no date)", fmt::count(skipped as f64)));
    }
    let line = |n: usize| ui::caption(format!("#{n}")).w(px(44.0)).flex_shrink_0();
    view()
        .child(ui::caption(format!("{} of the first rows", bits.join(" · "))).tabular_nums().pb(px(4.0)))
        .children(list.iter().filter(|r| !matches!(r.row, Ok(None))).take(PREVIEW).map(|r| match &r.row {
            Ok(b) => {
                let Some(b) = b else { return view() };
                let amount = b.amount.map(|a| if b.currency == "?" { fmt::dec2(a) } else { format!("{} {}", fmt::dec2(a), b.currency) }).unwrap_or_else(|| "—".into());
                view().flex_row().items_center().gap(px(sp::XS * 2.0)).py(px(3.0)).border_t_1().border_color(theme().border)
                    .child(line(r.line))
                    .child(text(b.txn_date.clone()).w(px(92.0)).flex_shrink_0().text_size(px(ts::CAPTION)).tabular_nums())
                    .child(text(amount).w(px(120.0)).flex_shrink_0().text_right().text_size(px(ts::CAPTION)).tabular_nums()
                        .text_color(b.amount.map(ui::signed_color).unwrap_or(theme().muted_foreground)))
                    .child(text(b.description.clone()).flex_1().min_w(px(0.0)).text_size(px(ts::CAPTION)).number_of_lines(1u32))
            }
            Err(e) => view().flex_row().items_center().gap(px(sp::XS * 2.0)).py(px(3.0)).border_t_1().border_color(theme().border)
                .bg(ui::money_out().opacity(0.07))
                .child(line(r.line))
                .child(text(e.clone()).flex_1().min_w(px(0.0)).text_size(px(ts::CAPTION)).text_color(ui::money_out()).number_of_lines(1u32)),
        }))
}

/// A text field in the sheet.
fn typed(sig: Signal<String>, placeholder: &str, w: f32, on_change: impl Fn() + 'static) -> View {
    view().w(px(w)).h(px(30.0)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(theme().input)
        .child(input().w_full().text_size(px(ts::BODY)).placeholder(placeholder.to_owned())
            .value(move || sig.get())
            .on_change(move |v: &str| {
                sig.set(v.to_owned());
                on_change();
            }))
}

fn body(map: Map, file: String) -> View {
    view().gap(px(sp::M)).pr(px(6.0)).child(dynamic(move || {
        let Dr(draft) = map.draft.get();
        let def = map.def.get().0;
        let two = map.two.get();
        let d = match draft {
            Ok(d) => d,
            Err(e) => {
                return vec![view().gap(px(6.0)).p(px(20.0)).items_center()
                    .child(crate::icon::icon("triangle-alert", 22.0).text_color(ui::tok("warning")))
                    .child(ui::title("Can't read this file as a table"))
                    .child(ui::caption_wrap(e))
                    .into_element()];
            }
        };
        let roles: Vec<Role> = if two {
            vec![Role::Date, Role::Debit, Role::Credit, Role::Description, Role::Balance, Role::Account, Role::Currency]
        } else {
            vec![Role::Date, Role::Amount, Role::Description, Role::Balance, Role::Account, Role::Currency]
        };
        let none_out_in = def.columns.debit.is_none() && def.columns.credit.is_none();
        let pickers = view().flex_row().flex_wrap().gap(px(sp::M)).items_start().children(roles.into_iter().map(|r| {
            let required = r.required() || (two && matches!(r, Role::Debit | Role::Credit) && none_out_in);
            field(r.label(), required, column_picker(map, r, &Map::get(&def, r), &d.columns))
        }));

        // the date pattern: the detected ones first
        let cur_fmt = def.parse.date_format.0.first().cloned().unwrap_or_default();
        let fits = d.date_formats.clone();
        let date_label = if cur_fmt.is_empty() {
            "ISO (2026-03-31)".to_string()
        } else {
            format!("{}{}", format::date_format_example(&cur_fmt), if fits.contains(&cur_fmt.as_str()) { "  · detected" } else { "" })
        };
        let mut items = Vec::new();
        let ordered: Vec<&str> = fits.iter().copied().chain(format::DATE_FORMATS.iter().copied().filter(|f| !fits.contains(f))).collect();
        for (i, f) in ordered.into_iter().enumerate() {
            if i == fits.len() && i > 0 {
                items.push(Item::Line);
            }
            let label = format!("{}  ({f}){}", format::date_format_example(f), if fits.contains(&f) { " · detected" } else { "" });
            items.push(Item::Check(label, cur_fmt == f, Rc::new(move || map.def.update(|d| d.0.parse.date_format = Names(vec![f.to_string()])))));
        }
        let date_menu = dropdown(&date_label, items);

        let comma = def.parse.decimal == ",";
        let inverted = def.parse.sign == Sign::Inverted;
        let options = view().flex_row().flex_wrap().items_start().gap(px(sp::L))
            .child(field("Date format", true, date_menu))
            .child(field("Numbers", false, ui::segmented(&[("1,234.56", false), ("1.234,56", true)], comma,
                move |c| map.def.update(|d| d.0.parse.decimal = if c { ",".into() } else { ".".into() }))))
            .child(field("Amounts", false, ui::segmented(&[("One column", false), ("Out + in", true)], two, move |t| map.set_two_columns(t))))
            .child(field("Sign", false, ui::segmented(&[("− is money out", false), ("+ is money out", true)], inverted,
                move |i| map.def.update(|d| d.0.parse.sign = if i { Sign::Inverted } else { Sign::Signed }))))
            .child(field("Kind", false, ui::segmented(
                &[("Bank", FormatKind::Bank), ("Card", FormatKind::Card), ("Wallet", FormatKind::Wallet)], def.kind,
                move |k| map.def.update(|d| d.0.kind = k))));

        let sheets = (d.sheets.len() > 1).then(|| {
            let cur = map.sheet.get_untracked().or_else(|| d.sheets.first().cloned());
            let items = d.sheets.iter().map(|s| {
                let name = s.clone();
                Item::Check(s.clone(), cur.as_ref() == Some(s), Rc::new(move || {
                    map.sheet.set(Some(name.clone()));
                    map.load();
                }) as Rc<dyn Fn()>)
            }).collect();
            field("Sheet", false, dropdown(&cur.clone().unwrap_or_default(), items))
        });

        let needs_currency = def.columns.currency.is_none();
        let naming = view().flex_row().flex_wrap().items_start().gap(px(sp::M))
            .child(field("Name", true, typed(map.name, "Bank name, e.g. Barclays", 220.0, move || map.error.set(None))))
            .when(needs_currency, |n| n.child(field("Currency", true, typed(map.currency, "EUR", 90.0, move || map.error.set(None)))))
            .child(view().pt(px(20.0)).child(ui::caption(move || {
                let id = format::slug(&map.name.get());
                if id.is_empty() {
                    "saved as a format file in this machine's formats folder, then sent to the server".to_string()
                } else {
                    format!("saved as {id}.toml here, then sent to the server")
                }
            })));

        vec![view().gap(px(sp::M))
            .child(ui::caption_wrap(format!(
                "{file} · {} columns · header on row {}. Assign the columns once; every export of this bank reads the same way afterwards.",
                d.columns.len(), d.header + 1)))
            .child(naming)
            .children(sheets)
            .child(raw_table(&d, &def))
            .child(pickers)
            .child(options)
            .child(ui::title("Preview").pt(px(4.0)))
            // its own region: the typed currency redraws only this
            .child(dynamic(move || {
                let _ = map.currency.get();
                vec![preview_list(&map.preview()).into_element()]
            }))
            .into_element()]
    }))
}

#[cfg(test)]
mod tests {
    use super::guess_name;

    #[test]
    fn names_from_files() {
        assert_eq!(guess_name("barclays-2026-03"), "Barclays");
        assert_eq!(guess_name("statement_2026"), "");
        assert_eq!(guess_name("ab"), "");
    }
}
