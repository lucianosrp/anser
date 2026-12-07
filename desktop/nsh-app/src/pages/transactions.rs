//! Transactions: every row of the ledger, searched and filtered as the GPUI
//! app does (desktop/app/src/pages/transactions.rs, filterbar.rs).
//!
//! - The search box takes the whole query language (`finance_core::filter`):
//!   free text ranks, `cat:` / `src:` / `acct:` / `merchant:` / `ccy:` /
//!   `trip:`, `-cat:rent`, `>500`, `2026-01..2026-06`, `in` / `out`.
//! - The filter bar shows the query's filters as chips (× removes one, a
//!   press flips "only" and "not") and adds them from pickers and menus. It
//!   keeps no state of its own: it reads and rewrites the query.
//! - The summary strip: rows, in, out, net, and a monthly sparkline.
//! - The table (NSH's `DataTable`: only the rows in view are made) sorts by
//!   date, amount or native amount; a double press or Enter opens the
//!   detail sheet, a right press the row menu (only / hide its merchant or
//!   category).
//!
//! Not here yet: changing a row's category ("Change category…", "Mark
//! as"), the deep dives, saved filters, the custom date and amount prompts
//! (type them in the search box), the plot, and the phone list.

use std::rc::Rc;
use std::time::Instant;

use finance_core::filter::{self, DateRange, Dim, Filter, Term};
use finance_core::{Entry, Kind, Ledger, drill};
use nsh_base::{
    DataTableAlign, DataTableCell, DataTableClasses, DataTableColumn, DataTableContextMenu, DataTableRows, DataTableSort,
    DataTableSortDirection, DataTableTarget, data_table, menu, menu_item, popover, sheet, theme,
};
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::store::Store;
use crate::ui::{self, sp, ts};
use crate::{category, fmt, logo};

/// The page's state, kept across rebuilds (a privacy toggle redraws the page).
#[derive(Clone, Copy)]
pub struct Txn {
    pub query: Signal<String>,
    sort: Signal<Option<DataTableSort>>,
    /// the ledger row the detail sheet shows
    detail: Signal<Option<usize>>,
    /// the row menu: (ledger row, where)
    menu: Signal<Option<RowMenu>>,
}

#[derive(Clone, Copy, PartialEq)]
struct RowMenu {
    ix: usize,
    x: f32,
    y: f32,
}

impl Txn {
    pub fn new() -> Self {
        Txn { query: signal(String::new()), sort: signal(None), detail: signal(None), menu: signal(None) }
    }

    /// Show the table with query `q` (a chip, a picker, "Show all").
    pub fn search(self, q: String) {
        self.menu.set(None);
        self.query.set(q);
    }
}

impl Default for Txn {
    fn default() -> Self {
        Self::new()
    }
}

/// One run of the search: the ledger rows, in the table's order.
#[derive(Clone)]
struct Results {
    rows: Rc<Vec<usize>>,
    ms: f64,
}

impl PartialEq for Results {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.rows, &other.rows)
    }
}

fn run(s: &Store, q: &str, sort: Option<&DataTableSort>) -> Results {
    let started = Instant::now();
    let mut rows: Vec<usize> = if q.trim().is_empty() {
        (0..s.ledger.entries.len()).collect()
    } else {
        s.searcher.borrow_mut().search(&s.ledger, q, usize::MAX)
    };
    if let Some(sort) = sort {
        sort_rows(&s.ledger, &mut rows, sort);
    }
    Results { rows: Rc::new(rows), ms: started.elapsed().as_secs_f64() * 1000. }
}

/// The GPUI table's sorts: date, the base-currency amount, the native amount.
fn sort_rows(l: &Ledger, rows: &mut [usize], sort: &DataTableSort) {
    let e = &l.entries;
    let asc = sort.direction == DataTableSortDirection::Ascending;
    match sort.key.as_ref() {
        "date" if asc => rows.sort_by(|a, b| e[*a].date.cmp(&e[*b].date)),
        "date" => rows.sort_by(|a, b| e[*b].date.cmp(&e[*a].date)),
        key => {
            let native = key == "native";
            let v = |i: &usize| if native { e[*i].amount } else { e[*i].hkd.unwrap_or(0.) };
            if asc {
                rows.sort_by(|a, b| v(a).total_cmp(&v(b)));
            } else {
                rows.sort_by(|a, b| v(b).total_cmp(&v(a)));
            }
        }
    }
}

pub fn render(s: &Rc<Store>, txn: Txn) -> Vec<AnyElement> {
    let st = s.clone();
    let res = computed(move || {
        let q = txn.query.get();
        txn.sort.with(|sort| run(&st, &q, sort.as_ref()))
    });
    let caps = finance_core::capabilities::Capabilities::of(&s.bundle);
    let placeholder = format!(
        "Search everything — coffee, cat:dining, -cat:rent, merchant:sushiro, {}, >500, 2026-01..2026-06, out",
        caps.search_example()
    );

    let search = view()
        .flex_row()
        .items_center()
        .h(px(36.0))
        .px(px(10.0))
        .gap(px(8.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(theme().input)
        .bg(theme().background)
        .child(crate::icon::icon("search", 15.0).text_color(theme().muted_foreground))
        .child(
            input()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(ts::BODY))
                .placeholder(placeholder)
                .value(move || txn.query.get())
                .on_change(move |v: &str| txn.query.set(v.to_owned())),
        )
        .child(dynamic(move || {
            if txn.query.with(|q| q.is_empty()) {
                return vec![];
            }
            vec![view()
                .w(px(22.0))
                .h(px(22.0))
                .rounded(px(6.0))
                .items_center()
                .justify_center()
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(theme().accent))
                .on_press(move |_: &PressEvent| txn.search(String::new()))
                .child(crate::icon::icon("x", 13.0).text_color(theme().muted_foreground))
                .into_element()]
        }));

    let bar_store = s.clone();
    let bar = dynamic(move || {
        let q = txn.query.get();
        vec![filter_bar(&bar_store, &q, txn).into_element()]
    });

    let sum_store = s.clone();
    let summary = dynamic(move || {
        let rows = res.with(|r| r.rows.clone());
        vec![summary(&filter::summarize(&sum_store.ledger, &rows)).into_element()]
    });

    let status = ui::caption(move || -> SharedString {
        res.with(|r| {
            format!(
                "{} results in {:.1} ms · Enter or double-click a row for details · right-click for its merchant or category",
                fmt::count(r.rows.len() as f64),
                r.ms
            )
        })
        .into()
    })
    .tabular_nums();

    vec![
        view()
            .flex_1()
            .min_h(px(0.0))
            .gap(px(sp::M))
            .child(search)
            .child(bar)
            .child(summary)
            .child(status)
            .child(table(s, txn, res))
            .child(row_menu(s, txn))
            .child(detail(s, txn))
            .into_element(),
    ]
}

// ---------------------------------------------------------------------------
// the table
// ---------------------------------------------------------------------------

fn column(key: &str, title: String, width: f32) -> DataTableColumn {
    let mut c = DataTableColumn::default();
    c.key = key.to_owned().into();
    c.title = Some(title.into());
    c.width = Some(px(width));
    c
}

const KEYS: [&str; 6] = ["date", "desc", "amt", "cat", "native", "src"];

fn columns() -> Vec<DataTableColumn> {
    let mut date = column("date", "Date".into(), 100.);
    date.sortable = true;
    let mut desc = column("desc", "Description".into(), 330.);
    desc.grow = Some(1.);
    let mut amt = column("amt", fmt::base_ccy(), 120.);
    amt.align = DataTableAlign::End;
    amt.sortable = true;
    let cat = column("cat", "Category".into(), 160.);
    let mut native = column("native", "Native".into(), 150.);
    native.align = DataTableAlign::End;
    native.sortable = true;
    let src = column("src", "Source".into(), 170.);
    vec![date, desc, amt, cat, native, src]
}

/// "12.50 EUR"; crypto quantities keep full precision.
fn native(e: &Entry) -> String {
    if e.currency.len() <= 3 && e.currency.chars().all(|c| c.is_ascii_uppercase()) {
        format!("{} {}", fmt::dec2(e.amount), e.currency)
    } else if fmt::private() {
        format!("{} {}", fmt::MASK, e.currency)
    } else {
        format!("{} {}", e.amount, e.currency)
    }
}

fn table(s: &Rc<Store>, txn: Txn, res: Memo<Results>) -> View {
    let cells = s.clone();
    // every column's text is the row's ledger index: a cell's value (what
    // decides whether it is drawn again) changes with the row it shows
    let render = move |c: &DataTableCell| {
        let e = c.text.parse::<usize>().ok().and_then(|i| cells.ledger.entries.get(i));
        let Some(e) = e else { return view() };
        cell(e, c.key.as_ref())
    };
    let open = move |row: u32| {
        if let Some(ix) = res.with_untracked(|r| r.rows.get(row as usize).copied()) {
            txn.menu.set(None);
            txn.detail.set(Some(ix));
        }
    };
    let mut classes = DataTableClasses::default();
    classes.root = Some("rounded-lg border border-border".into());
    classes.header = Some("bg-muted/40 border-b border-border".into());
    classes.header_cell = Some("px-2 text-[12px] font-medium text-muted-foreground".into());
    classes.cell = Some("px-2".into());
    // the chevron of the sort in force stands out; the other fades
    classes.sort_ascending = Some("text-muted-foreground/35 selected:text-primary".into());
    classes.sort_descending = Some("text-muted-foreground/35 selected:text-primary".into());
    classes.row_odd = Some("bg-muted/30".into());
    classes.row_hover = Some("bg-accent/60".into());
    classes.row_selected = Some("bg-accent".into());
    view().flex_1().min_h(px(240.0)).child(
        data_table()
            .flex_1()
            .columns(columns())
            // the cells are drawn from the ledger (`render_cell`); the data
            // only says which rows
            .data(move || res.with(|r| {
                let ix: Vec<String> = r.rows.iter().map(|i| i.to_string()).collect();
                KEYS.iter().fold(DataTableRows::new(r.rows.len()), |d, k| d.texts(k, &ix))
            }))
            .sort(move || txn.sort.get())
            .row_height(px(30.0))
            .font_size(px(ts::BODY))
            .stripe(true)
            .column_selectable(false)
            .movable_columns(false)
            .classes(classes)
            .render_cell(render)
            .on_sort_change(move |sort: &Option<DataTableSort>| txn.sort.set(sort.clone()))
            .on_double_press(move |t: &DataTableTarget| {
                if let Some(row) = t.row {
                    open(row)
                }
            })
            .on_row_activate(move |row: &u32| open(*row))
            .on_context_menu(move |m: &DataTableContextMenu| {
                let Some(row) = m.row else { return };
                if let Some(ix) = res.with_untracked(|r| r.rows.get(row as usize).copied()) {
                    txn.menu.set(Some(RowMenu { ix, x: m.x.0, y: m.y.0 }));
                }
            }),
    )
}

fn cell(e: &Entry, key: &str) -> View {
    let base = view().flex_1().h_full().flex_row().items_center().gap(px(8.0)).min_w(px(0.0));
    let body = |s: String| text(s).text_size(px(ts::BODY)).number_of_lines(1u32);
    match key {
        "date" => base.child(body(e.date.clone()).tabular_nums().text_color(theme().muted_foreground)),
        "desc" => base.child(logo::tile(logo::for_entry(e), 18.0)).child(body(e.description.clone()).flex_1().min_w(px(0.0))),
        "amt" => {
            let h = e.hkd.unwrap_or(0.);
            let mine = if e.share < 1. { format!(" · {:.0}%", e.share * 100.) } else { String::new() };
            base.justify_end().child(body(format!("{}{mine}", fmt::int(h))).tabular_nums().text_color(ui::signed_color(h)))
        }
        "cat" => base.child(category::label(&e.category)),
        "native" => base.justify_end().child(body(native(e)).tabular_nums().text_color(theme().muted_foreground)),
        "src" => base
            .child(logo::tile(logo::for_source(&e.source), 16.0))
            .child(body(format!("{} · {}", e.kind.label(), e.source)).flex_1().min_w(px(0.0)).text_color(theme().muted_foreground)),
        _ => base,
    }
}

// ---------------------------------------------------------------------------
// the row menu (right press)
// ---------------------------------------------------------------------------

fn row_menu(s: &Rc<Store>, txn: Txn) -> impl IntoElement {
    let s = s.clone();
    dynamic(move || {
        let Some(m) = txn.menu.get() else { return vec![] };
        let Some(e) = s.ledger.entries.get(m.ix) else { return vec![] };
        let close = move || txn.menu.set(None);
        let edit = move |f: Box<dyn Fn(&mut Filter)>| {
            let mut g = Filter::parse(&txn.query.get_untracked());
            f(&mut g);
            txn.search(g.query());
        };
        let key = drill::merchant_key(&e.description);
        let name = filter::title(&key);
        let cat = e.category.clone();
        let mut items: Vec<AnyElement> = vec![menu_row("Details…", None, move || {
            txn.menu.set(None);
            txn.detail.set(Some(m.ix));
        })
        .into_element()];
        items.push(menu_line().into_element());
        if !key.is_empty() && matches!(e.kind, Kind::Bank | Kind::Card) {
            let k = key.clone();
            items.push(menu_row(&format!("Only {name}"), Some("store"), move || edit(Box::new({
                let k = k.clone();
                move |g: &mut Filter| g.toggle(Dim::Merchant, false, &k)
            })))
            .into_element());
            let k = key.clone();
            items.push(menu_row(&format!("Hide {name}"), Some("eye-off"), move || edit(Box::new({
                let k = k.clone();
                move |g: &mut Filter| g.toggle(Dim::Merchant, true, &k)
            })))
            .into_element());
        }
        let c = cat.to_lowercase();
        items.push(menu_row(&format!("Only {cat}"), Some(&category::icon(&cat)), {
            let c = c.clone();
            move || edit(Box::new({
                let c = c.clone();
                move |g: &mut Filter| g.toggle(Dim::Category, false, &c)
            }))
        })
        .into_element());
        items.push(menu_row(&format!("Hide {cat}"), Some("eye-off"), move || edit(Box::new({
            let c = c.clone();
            move |g: &mut Filter| g.toggle(Dim::Category, true, &c)
        })))
        .into_element());
        vec![overlay()
            .anchor_point(move || nsh_core::geometry::Point::new(px(m.x), px(m.y)))
            .placement(nsh_core::overlay::Placement::Bottom)
            .align(nsh_core::overlay::Align::Start)
            .on_press_outside(move |_: &nsh_core::geometry::Point<Points>| close())
            .on_cancel(move || close())
            .child(popup_card().min_w(px(220.0)).max_w(px(320.0)).children(items))
            .into_element()]
    })
}

/// The look of the app's popups: the popover color, a hairline, a shadow.
fn popup_card() -> View {
    view()
        .p(px(4.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(theme().border)
        .bg(theme().popover)
        .shadow_lg()
}

fn menu_row(label: &str, icon: Option<&str>, press: impl Fn() + 'static) -> View {
    view()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .h(px(30.0))
        .px(px(8.0))
        .rounded(px(6.0))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(theme().accent))
        .on_press(move |_: &PressEvent| press())
        .child(match icon {
            Some(i) => crate::icon::icon(i, 14.0).text_color(theme().muted_foreground),
            None => crate::icon::icon("", 14.0),
        })
        .child(text(label.to_owned()).text_size(px(ts::BODY)).number_of_lines(1u32))
}

fn menu_line() -> View {
    view().h(px(1.0)).my(px(4.0)).bg(theme().border)
}

// ---------------------------------------------------------------------------
// the filter bar
// ---------------------------------------------------------------------------

/// An add button.
#[derive(Clone, Copy, PartialEq)]
enum Add {
    Only(Dim),
    Date,
    Amount,
    Direction,
}

/// The Transactions page's: everything.
const ADDS: &[Add] = &[
    Add::Only(Dim::Account), Add::Only(Dim::Category), Add::Only(Dim::Merchant), Add::Date, Add::Amount,
    Add::Direction, Add::Only(Dim::Currency), Add::Only(Dim::Trip),
];

fn amount_label(t: &Term) -> Option<String> {
    Some(match t {
        Term::Above(v) => format!("Amount > {}", fmt::count(*v)),
        Term::Below(v) => format!("Amount < {}", fmt::count(*v)),
        Term::Between(Some(a), Some(b)) if a == b => format!("Amount = {}", fmt::count(*a)),
        Term::Between(Some(a), Some(b)) => format!("Amount {} – {}", fmt::count(*a), fmt::count(*b)),
        Term::Between(Some(a), None) => format!("Amount ≥ {}", fmt::count(*a)),
        Term::Between(None, Some(b)) => format!("Amount ≤ {}", fmt::count(*b)),
        _ => return None,
    })
}

/// What a chip says for term `t`, and whether it excludes.
fn chip_label(s: &Store, t: &Term) -> Option<(String, bool)> {
    Some(match t {
        Term::Text(_) => return None,
        Term::Clause(c) if c.values.is_empty() => return None,
        Term::Clause(c) => {
            let names: Vec<String> = c.values.iter().map(|v| filter::display(&s.ledger, &s.trips, c.dim, v)).collect();
            let shown = if names.len() > 2 { format!("{}, {} +{}", names[0], names[1], names.len() - 2) } else { names.join(", ") };
            let dim = if c.negate { c.dim.label().to_lowercase() } else { c.dim.label().to_owned() };
            (format!("{}{dim}: {shown}", if c.negate { "Not " } else { "" }), c.negate)
        }
        Term::Date(r) => (format!("Date: {}", filter::date_label(r, crate::store::today())), false),
        Term::Direction(true) => ("Money in".into(), false),
        Term::Direction(false) => ("Money out".into(), false),
        t => (amount_label(t)?, false),
    })
}

fn filter_bar(s: &Rc<Store>, q: &str, txn: Txn) -> View {
    let f = Filter::parse(q);
    let mut chips: Vec<AnyElement> = Vec::new();
    for (i, term) in f.terms.iter().enumerate() {
        let Some((label, exclude)) = chip_label(s, term) else { continue };
        let remove = {
            let f = f.clone();
            move || {
                let mut g = f.clone();
                g.remove(i);
                txn.search(g.query());
            }
        };
        let flips = matches!(term, Term::Clause(c) if c.dim != Dim::Merchant && c.dim != Dim::Trip);
        let flip = {
            let f = f.clone();
            move || {
                let mut g = f.clone();
                if let Some(Term::Clause(c)) = g.terms.get_mut(i) {
                    c.negate = !c.negate;
                }
                txn.search(g.query());
            }
        };
        chips.push(chip(label, exclude, flips.then_some(flip), remove).into_element());
    }
    let any = !chips.is_empty();
    let mut bar = view()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(8.0))
        .child(crate::icon::icon("list-filter", 15.0).text_color(if any { theme().primary } else { theme().muted_foreground }))
        .children(chips);
    if any {
        let text_only = Filter::parse(&f.text()).query();
        bar = bar
            .child(ghost_button("Clear all", None).on_press(move |_: &PressEvent| txn.search(text_only.clone())))
            .child(view().w(px(1.0)).h(px(16.0)).bg(theme().border));
    }
    for &a in ADDS {
        bar = bar.child(add_button(s, a, &f, txn));
    }
    bar
}

fn chip(label: String, exclude: bool, flip: Option<impl Fn() + 'static>, remove: impl Fn() + 'static) -> View {
    let (fg, bg, border) = if exclude {
        (ui::money_out(), ui::money_out().opacity(0.1), ui::money_out().opacity(0.35))
    } else {
        (theme().foreground, theme().primary.opacity(0.12), theme().primary.opacity(0.4))
    };
    let tip = if exclude { "Press to keep only these instead" } else { "Press to exclude these instead" };
    let mut label = view()
        .flex_row()
        .items_center()
        .h_full()
        .child(text(label).text_size(px(ts::CAPTION)).text_color(fg).tabular_nums().number_of_lines(1u32).max_w(px(300.0)));
    if let Some(flip) = flip {
        label = label
            .cursor(Cursor::Pointer)
            .on_press(move |_: &PressEvent| flip())
            .tooltip(nsh_base::tooltip().px(px(8.0)).py(px(5.0)).rounded(px(6.0)).bg(theme().popover).border_1()
                .border_color(theme().border).child(text(tip).text_size(px(ts::CAPTION))));
    }
    view()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .h(px(24.0))
        .pl(px(8.0))
        .pr(px(2.0))
        .gap(px(2.0))
        .rounded(px(6.0))
        .border_1()
        .border_color(border)
        .bg(bg)
        .child(label)
        .child(
            view()
                .w(px(20.0))
                .h(px(20.0))
                .rounded(px(4.0))
                .items_center()
                .justify_center()
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(theme().foreground.opacity(0.08)))
                .on_press(move |_: &PressEvent| remove())
                .child(crate::icon::icon("x", 12.0).text_color(fg)),
        )
}

fn ghost_button(label: &str, icon: Option<&str>) -> View {
    let mut b = view()
        .flex_row()
        .flex_shrink_0()
        .items_center()
        .gap(px(5.0))
        .h(px(24.0))
        .px(px(7.0))
        .rounded(px(6.0))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(theme().accent));
    if let Some(i) = icon {
        b = b.child(crate::icon::icon(i, 13.0).text_color(theme().muted_foreground));
    }
    b.child(text(label.to_owned()).text_size(px(ts::CAPTION)).text_color(theme().muted_foreground))
}

const POPUP: &str = "rounded-lg border border-border bg-popover p-1 shadow-lg";

fn check_item(label: &str, checked: bool, press: impl Fn() + 'static) -> impl IntoElement {
    menu_item()
        .checked(Some(checked))
        .on_select(move || press())
        .child(
            view()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .h(px(30.0))
                .min_w(px(180.0))
                .pl(px(6.0))
                .pr(px(12.0))
                .rounded(px(6.0))
                .cursor(Cursor::Pointer)
                .hover(|s| s.bg(theme().accent))
                .child(view().w(px(16.0)).items_center().child(if checked {
                    text("✓").text_size(px(ts::BODY)).text_color(theme().primary)
                } else {
                    text("")
                }))
                .child(text(label.to_owned()).text_size(px(ts::BODY)).number_of_lines(1u32)),
        )
}

fn add_button(s: &Rc<Store>, a: Add, f: &Filter, txn: Txn) -> AnyElement {
    let edit = {
        let f = f.clone();
        move |change: &dyn Fn(&mut Filter)| {
            let mut g = f.clone();
            change(&mut g);
            txn.search(g.query());
        }
    };
    match a {
        Add::Only(dim) => picker(s, dim, f, txn).into_element(),
        Add::Date => {
            let cur = f.date().cloned();
            let mut m = menu().popup_class(POPUP).trigger(ghost_button("Date", Some("calendar")));
            for (name, r) in filter::date_presets(crate::store::today()) {
                let checked = cur.as_ref() == Some(&r);
                let edit = edit.clone();
                m = m.child(check_item(name, checked, move || edit(&|g| g.set_date((!checked).then(|| r.clone())))));
            }
            if cur.is_some() {
                let edit = edit.clone();
                m = m.child(menu_line()).child(check_item("Any time", false, move || edit(&|g| g.set_date(None::<DateRange>))));
            }
            m.into_element()
        }
        Add::Amount => {
            let cur: Vec<Term> = f.terms.iter().filter(|t| matches!(t, Term::Above(_) | Term::Below(_) | Term::Between(..))).cloned().collect();
            let presets: [(&str, Term); 6] = [
                ("Over 100", Term::Above(100.)), ("Over 500", Term::Above(500.)), ("Over 1,000", Term::Above(1000.)),
                ("Over 5,000", Term::Above(5000.)), ("Under 50", Term::Below(50.)), ("100 to 500", Term::Between(Some(100.), Some(500.))),
            ];
            let mut m = menu().popup_class(POPUP).trigger(ghost_button("Amount", Some("asterisk")))
                .child(view().px(px(8.0)).py(px(4.0)).child(ui::caption(format!("{}, either direction", fmt::sym()))));
            for (name, term) in presets {
                let checked = cur.len() == 1 && cur[0] == term;
                let edit = edit.clone();
                m = m.child(check_item(name, checked, move || edit(&|g| g.set_amount((!checked).then(|| term.clone())))));
            }
            if !cur.is_empty() {
                let edit = edit.clone();
                m = m.child(menu_line()).child(check_item("Any amount", false, move || edit(&|g| g.set_amount(None))));
            }
            m.into_element()
        }
        Add::Direction => {
            let cur = f.direction();
            let mut m = menu().popup_class(POPUP).trigger(ghost_button("In / out", Some("chevrons-up-down")));
            for (name, d) in [("Money in", Some(true)), ("Money out", Some(false)), ("Both", None)] {
                let edit = edit.clone();
                m = m.child(check_item(name, cur == d, move || edit(&|g| g.set_direction(d))));
            }
            m.into_element()
        }
    }
}

/// A searchable list of `dim`'s values with their row counts (accounts also
/// offer whole kinds and sources); a press toggles one and the list stays
/// open for more. The counts are made when it opens.
fn picker(s: &Rc<Store>, dim: Dim, f: &Filter, txn: Txn) -> impl IntoElement {
    let label = if dim == Dim::Account { "Account".to_owned() } else { dim.label().to_owned() };
    let dims = if dim == Dim::Account { vec![Dim::Account, Dim::Source] } else { vec![dim] };
    let opened = signal(false);
    let needle = signal(String::new());
    let s = s.clone();
    let f = f.clone();
    let content = dynamic(move || {
        if !opened.get() {
            return vec![];
        }
        let n = needle.get().to_lowercase();
        let groups: Vec<(Dim, Vec<filter::Choice>)> = dims
            .iter()
            .map(|&d| (d, filter::choices(&s.ledger, &f, &s.trips, d)))
            .filter(|(_, c)| !c.is_empty())
            .collect();
        let several = groups.len() > 1;
        let mut out: Vec<AnyElement> = Vec::new();
        for (d, choices) in groups {
            let on = f.values(d, false);
            let off = f.values(d, true);
            let heading = match (d, several) {
                (Dim::Source, _) => "Kinds and sources".to_owned(),
                (Dim::Account, true) => "Accounts".to_owned(),
                _ => format!("{} · rows", d.label()),
            };
            out.push(ui::eyebrow(heading).px(px(8.0)).pt(px(8.0)).pb(px(4.0)).into_element());
            for c in choices.into_iter().filter(|c| n.is_empty() || c.label.to_lowercase().contains(&n)) {
                let checked = on.contains(&c.value);
                let note = if off.contains(&c.value) { " · excluded" } else { "" };
                let f = f.clone();
                out.push(
                    view()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .h(px(28.0))
                        .px(px(8.0))
                        .rounded(px(6.0))
                        .cursor(Cursor::Pointer)
                        .hover(|s| s.bg(theme().accent))
                        .on_press(move |_: &PressEvent| {
                            let mut g = f.clone();
                            g.toggle(d, false, &c.value);
                            txn.search(g.query());
                        })
                        .child(view().w(px(14.0)).child(if checked {
                            text("✓").text_size(px(ts::BODY)).text_color(theme().primary)
                        } else {
                            text("")
                        }))
                        .child(text(format!("{}{note}", c.label)).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
                        .child(ui::caption(fmt::count(c.count as f64)).tabular_nums())
                        .into_element(),
                );
            }
        }
        if out.is_empty() {
            out.push(ui::caption("Nothing matches").px(px(8.0)).py(px(6.0)).into_element());
        }
        out
    });
    popover()
        .placement(nsh_core::overlay::Placement::Bottom)
        .align(nsh_core::overlay::Align::Start)
        .popup_class(POPUP)
        .on_open(move || opened.set(true))
        .on_close(move || {
            opened.set(false);
            needle.set(String::new());
        })
        .trigger(ghost_button(&label, Some("plus")))
        .child(
            view()
                .w(px(340.0))
                .child(
                    input()
                        .h(px(32.0))
                        .px(px(8.0))
                        .mb(px(4.0))
                        .rounded(px(6.0))
                        .border_1()
                        .border_color(theme().input)
                        .text_size(px(ts::BODY))
                        .placeholder(format!("Search {}…", label.to_lowercase()))
                        .auto_focus(true)
                        .value(move || needle.get())
                        .on_change(move |v: &str| needle.set(v.to_owned())),
                )
                .child(scroll().max_h(px(380.0)).child(view().child(content))),
        )
}

// ---------------------------------------------------------------------------
// the summary strip
// ---------------------------------------------------------------------------

fn summary(s: &filter::Summary) -> View {
    let stat = |label: &str, value: String, color: Option<AdaptiveColor>| {
        view()
            .gap(px(1.0))
            .min_w(px(72.0))
            .child(ui::eyebrow(label.to_owned()))
            .child(text(value).text_size(px(ts::TITLE)).font_weight(FontWeight::SEMIBOLD).tabular_nums()
                .number_of_lines(1u32).text_color(color.unwrap_or(theme().foreground)))
    };
    // the side of the money the set is about: out for spending, in for pay
    let outgoing = s.outflow >= s.inflow;
    let vals: Vec<f64> = s.months.iter().rev().take(24).rev().map(|(_, i, o)| if outgoing { *o } else { *i }).collect();
    let token = if outgoing { "money-out" } else { "money-in" };
    let mut strip = view()
        .flex_row()
        .flex_wrap()
        .items_start()
        .gap(px(16.0))
        .px(px(12.0))
        .py(px(8.0))
        .rounded(px(10.0))
        .border_1()
        .border_color(theme().border)
        .bg(theme().secondary)
        .child(stat("Rows", fmt::count(s.count as f64), None))
        .child(stat("In", fmt::money(s.inflow), Some(ui::money_in())))
        .child(stat("Out", fmt::money(s.outflow), Some(ui::money_out())))
        .child(stat("Net", fmt::signed_money(s.net()), Some(ui::signed_color(s.net()))));
    if vals.len() >= 2 {
        let label = format!("{} per month · last {} mo", if outgoing { "out" } else { "in" }, vals.len());
        strip = strip.child(view().gap(px(1.0)).flex_1().min_w(px(140.0)).max_w(px(320.0))
            .child(ui::eyebrow(label))
            .child(view().h(px(26.0)).child(ui::sparkline(&vals, token, 26.0))));
    }
    strip
}

// ---------------------------------------------------------------------------
// the detail sheet
// ---------------------------------------------------------------------------

const SAME_SHOWN: usize = 10;

fn detail(s: &Rc<Store>, txn: Txn) -> impl IntoElement {
    let s = s.clone();
    dynamic(move || {
        let Some(ix) = txn.detail.get() else { return vec![] };
        let Some(e) = s.ledger.entries.get(ix) else { return vec![] };
        vec![sheet()
            .default_open(true)
            .side(nsh_core::overlay::Placement::Right)
            .popup_class("w-[460px] bg-background border-l border-border")
            .on_close(move || txn.detail.set(None))
            .child(scroll().flex_1().child(detail_body(&s.ledger, ix, e, txn)))
            .into_element()]
    })
}

fn field(label: &str, value: impl IntoElement) -> View {
    view()
        .flex_row()
        .items_start()
        .gap(px(12.0))
        .py(px(6.0))
        .border_b_1()
        .border_color(theme().border)
        .child(ui::eyebrow(label.to_owned()).w(px(92.0)).pt(px(2.0)))
        .child(view().flex_1().min_w(px(0.0)).child(value))
}

fn value(s: impl Into<SharedString>) -> Text {
    text(s.into()).text_size(px(ts::BODY))
}

fn detail_body(l: &Ledger, ix: usize, e: &Entry, txn: Txn) -> View {
    let mine = drill::my_hkd(e);
    let headline = mine.unwrap_or(e.amount);
    let key = drill::merchant_key(&e.description);
    let same = drill::same_merchant(l, ix);
    let stats = drill::merchant_stats(l, &same);

    let mut fields = view()
        .child(field("Date", value(e.date.clone()).tabular_nums()))
        .child(field("Description", value(e.description.clone())))
        .child(field("Category", category::label(&e.category)))
        .child(field("Source", value(format!("{} · {}", e.kind.label(), e.source))));
    if !e.account.is_empty() {
        fields = fields.child(field("Account", value(e.account.clone())));
    }
    fields = fields.child(field("Native", value(native(e)).tabular_nums())).child(field(
        &fmt::base_ccy(),
        value(e.hkd.map(|h| format!("{} at the month's rate", fmt::dec2(h))).unwrap_or("no rate for this month".into())).tabular_nums(),
    ));
    if e.share < 1. {
        fields = fields.child(field("Your share", value(format!(
            "{:.0}% = {}. A shared row: only your part counts in spending and savings.",
            e.share * 100.,
            mine.map(|m| fmt::money(m.abs())).unwrap_or_default()
        ))));
    }
    if e.amount < 0. && matches!(e.kind, Kind::Bank | Kind::Card) && !drill::is_spending(e) {
        fields = fields.child(field("Counted", value("not as spending (a transfer, investment or settlement)")));
    }

    let same_el = if key.is_empty() || stats.count <= 1 {
        view().child(ui::caption_wrap("No other rows from this merchant."))
    } else {
        let mini = |label: String, v: String| {
            view().child(ui::eyebrow(label)).child(text(v).text_size(px(15.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums())
        };
        let shown = same.len().min(SAME_SHOWN);
        let rows = same.iter().take(SAME_SHOWN).filter_map(|&i| {
            let x = l.entries.get(i)?;
            let v = drill::my_hkd(x).unwrap_or(x.amount);
            let me = i == ix;
            Some(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .py(px(3.0))
                    .child(ui::caption(x.date.clone()).w(px(84.0)).tabular_nums())
                    .child(ui::caption(x.description.clone()).flex_1().min_w(px(0.0)))
                    .child(text(fmt::signed_money(v)).text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32)
                        .font_weight(if me { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                        .text_color(ui::signed_color(v))),
            )
        });
        let q = {
            let mut f = Filter::default();
            f.set_values(Dim::Merchant, false, std::slice::from_ref(&key));
            f.query()
        };
        let count = stats.count;
        view()
            .gap(px(8.0))
            .child(view().flex_row().flex_wrap().gap(px(24.0))
                .child(mini("Rows".into(), fmt::count(stats.count as f64)))
                .child(mini("Total".into(), fmt::signed_money(stats.total_hkd)))
                .child(mini(format!("Per month · {} mo", stats.months), fmt::signed_money(stats.monthly_avg))))
            .child(ui::caption_wrap(format!("{} to {} · matched on \u{201c}{}\u{201d} · latest {shown}", stats.first, stats.last, key)))
            .child(view().children(rows))
            .child(view().flex_row().child(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .h(px(30.0))
                    .px(px(10.0))
                    .rounded(px(7.0))
                    .border_1()
                    .border_color(theme().border)
                    .cursor(Cursor::Pointer)
                    .hover(|s| s.bg(theme().accent))
                    .on_press(move |_: &PressEvent| {
                        txn.detail.set(None);
                        txn.search(q.clone());
                    })
                    .child(crate::icon::icon("search", 14.0).text_color(theme().muted_foreground))
                    .child(text(format!("Show all {count} in table")).text_size(px(ts::BODY))),
            ))
    };

    view()
        .p(px(sp::XL))
        .gap(px(sp::L))
        .child(ui::title(e.description.clone()).number_of_lines(2u32))
        .child(view().gap(px(4.0))
            .child(text(fmt::signed_money(headline)).text_size(px(30.0)).font_weight(FontWeight::BOLD).tabular_nums()
                .text_color(ui::signed_color(headline)))
            .child(view().flex_row().items_center().gap(px(8.0))
                .child(ui::caption(e.date.clone()))
                .child(ui::caption("·"))
                .child(category::label(&e.category))))
        .child(fields)
        .child(ui::title("Same merchant"))
        .child(same_el)
        .child(ui::caption("Esc closes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_like_the_gpui_table() {
        let mut l = Ledger::default();
        for (d, h) in [("2026-03-01", -5.), ("2026-01-01", 20.), ("2026-02-01", -50.)] {
            l.entries.push(Entry {
                kind: Kind::Card, date: d.into(), source: String::new(), account: String::new(), description: String::new(),
                category: String::new(), amount: h, currency: "HKD".into(), hkd: Some(h), share: 1., haystack: String::new(),
                raw_hash: String::new(),
            });
        }
        let mut rows = vec![0, 1, 2];
        let mut by = DataTableSort::default();
        by.key = "date".into();
        sort_rows(&l, &mut rows, &by);
        assert_eq!(rows, [1, 2, 0]);
        by.key = "amt".into();
        by.direction = DataTableSortDirection::Descending;
        sort_rows(&l, &mut rows, &by);
        assert_eq!(rows, [1, 0, 2]);
    }
}
