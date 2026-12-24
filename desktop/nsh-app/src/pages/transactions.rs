//! Transactions: every row of the ledger, searched and filtered as the GPUI
//! app does (desktop/app/src/pages/transactions.rs, filterbar.rs).
//!
//! - The search box takes the whole query language (`anser_core::filter`):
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
//! The sheet of a bank or card payment can split it over several
//! categories (`split.rs`).
//!
//! Not here yet: changing a row's category ("Change category…", "Mark
//! as"), the deep dives, saved filters, the custom date and amount prompts
//! (type them in the search box), the plot, and the phone list.

use crate::zoom::px;
use std::rc::Rc;

use anser_core::filter::{self, Dim, Filter};
use anser_core::{Entry, Kind, Ledger, drill};
use nsh_base::{
    DataTableAlign, DataTableCell, DataTableClasses, DataTableColumn, DataTableContextMenu, DataTableRows, DataTableSort,
    DataTableSortDirection, DataTableTarget, data_table, sheet, theme,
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
    /// the app's page, for other pages' "show these in the table"
    page: Signal<super::Page>,
    /// the split form of the payment the sheet shows
    split: super::split::Form,
}

#[derive(Clone, Copy, PartialEq)]
struct RowMenu {
    ix: usize,
    x: f32,
    y: f32,
}

impl Txn {
    pub fn new(page: Signal<super::Page>) -> Self {
        Txn { query: signal(String::new()), sort: signal(None), detail: signal(None), menu: signal(None), page, split: super::split::Form::new() }
    }

    /// Show the table with query `q` (a chip, a picker, "Show all").
    pub fn search(self, q: String) {
        self.menu.set(None);
        self.query.set(q);
    }

    /// Open the table on query `q` (from another page).
    pub fn show(self, q: String) {
        self.set_detail(None);
        self.search(q);
        if self.page.get_untracked() != super::Page::Transactions {
            self.page.set(super::Page::Transactions);
        }
    }

    /// Open the detail sheet on ledger row `ix` (any page that draws
    /// [`detail`]).
    pub fn open(self, ix: usize) {
        self.set_detail(Some(ix));
    }

    /// Another row (or none) in the sheet: what was typed into the split
    /// form belongs to the one before.
    fn set_detail(self, ix: Option<usize>) {
        self.split.reset();
        self.detail.set(ix);
    }

    /// A new copy (`new`, over `old`) is about to show: the open sheet stays
    /// on its transaction, or closes when that one is gone. The row menu
    /// closes.
    pub fn carry(self, old: &Ledger, new: &Ledger) {
        if self.menu.get_untracked().is_some() {
            self.menu.set(None);
        }
        if let Some(ix) = self.detail.get_untracked() {
            self.detail.set(find_row(old, ix, new));
        }
    }

    /// Whether the sheet or the row menu is open.
    pub fn is_open(self) -> bool {
        self.detail.get_untracked().is_some() || self.menu.get_untracked().is_some()
    }

    /// Close the sheet and the menu (leaving the page).
    pub fn close(self) {
        if self.detail.get_untracked().is_some() {
            self.set_detail(None);
        }
        if self.menu.get_untracked().is_some() {
            self.menu.set(None);
        }
    }
}

/// Row `ix` of `old` in `new`, another copy of the ledger, which numbers its
/// rows anew. A bank or card row has a key of its own; any other is told by
/// what it says, and by which of several identical rows it is.
pub fn find_row(old: &Ledger, ix: usize, new: &Ledger) -> Option<usize> {
    let was = old.entries.get(ix)?;
    let keyed = matches!(was.kind, Kind::Bank | Kind::Card) && !was.raw_hash.is_empty();
    let same = |e: &Entry| {
        if keyed {
            // a split payment is several rows with one key: the part tells them apart
            e.source == was.source && e.raw_hash == was.raw_hash && e.part == was.part
        } else {
            (e.kind, &e.date, &e.source, &e.account, &e.description, &e.currency)
                == (was.kind, &was.date, &was.source, &was.account, &was.description, &was.currency)
                && e.amount == was.amount
        }
    };
    let nth = old.entries[..ix].iter().filter(|e| same(e)).count();
    let found = new.entries.iter().enumerate().filter(|(_, e)| same(e)).nth(nth).map(|(i, _)| i);
    // the part is gone (the split was changed or undone): the payment's own row
    found.or_else(|| {
        keyed.then(|| new.entries.iter().position(|e| e.source == was.source && e.raw_hash == was.raw_hash && e.part == 0)).flatten()
    })
}

/// One run of the search: the ledger rows, in the table's order.
#[derive(Clone)]
struct Results {
    rows: Rc<Vec<usize>>,
}

impl PartialEq for Results {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.rows, &other.rows)
    }
}

fn run(s: &Store, q: &str, sort: Option<&DataTableSort>) -> Results {
    let mut rows: Vec<usize> = if q.trim().is_empty() {
        (0..s.ledger.entries.len()).collect()
    } else {
        s.searcher.borrow_mut().search(&s.ledger, q, usize::MAX)
    };
    if let Some(sort) = sort {
        sort_rows(&s.ledger, &mut rows, sort);
    }
    Results { rows: Rc::new(rows) }
}

/// The GPUI table's sorts: date, the base-currency amount, the native amount.
/// By the base amount, rows that couldn't be converted come last either way.
fn sort_rows(l: &Ledger, rows: &mut [usize], sort: &DataTableSort) {
    let e = &l.entries;
    let asc = sort.direction == DataTableSortDirection::Ascending;
    match sort.key.as_ref() {
        "date" if asc => rows.sort_by(|a, b| e[*a].date.cmp(&e[*b].date)),
        "date" => rows.sort_by(|a, b| e[*b].date.cmp(&e[*a].date)),
        key => {
            let native = key == "native";
            let v = |i: &usize| if native { e[*i].amount } else { e[*i].hkd.unwrap_or(0.) };
            let unconverted = |i: &usize| !native && e[*i].hkd.is_none();
            rows.sort_by(|a, b| unconverted(a).cmp(&unconverted(b))
                .then_with(|| if asc { v(a).total_cmp(&v(b)) } else { v(b).total_cmp(&v(a)) }));
        }
    }
}

pub fn render(s: &Rc<Store>, txn: Txn) -> Vec<AnyElement> {
    let st = s.clone();
    let res = computed(move || {
        let q = txn.query.get();
        txn.sort.with(|sort| run(&st, &q, sort.as_ref()))
    });
    let caps = anser_core::capabilities::Capabilities::of(&s.bundle);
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
        .rounded(crate::ui::r(8.0))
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
                .rounded(crate::ui::r(6.0))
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
        vec![crate::filterbar::bar(&bar_store, &q, crate::filterbar::TRANSACTIONS, Rc::new(move |q| txn.search(q))).into_element()]
    });

    let sum_store = s.clone();
    let summary = dynamic(move || {
        let rows = res.with(|r| r.rows.clone());
        vec![summary(&filter::summarize(&sum_store.ledger, &rows)).into_element()]
    });

    let status = ui::caption(move || -> SharedString {
        res.with(|r| {
            format!(
                "{} results{}",
                fmt::count(r.rows.len() as f64),
                if ui::show_shortcuts() { " · Enter or double-click a row for details · right-click for its merchant or category" } else { "" }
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
    // the phone layout: the description with the date under it, and the amount
    if crate::shell::compact() {
        let mut desc = column("desc", "Description".into(), 200.);
        desc.grow = Some(1.);
        let mut amt = column("amt", fmt::base_ccy(), 96.);
        amt.align = DataTableAlign::End;
        amt.sortable = true;
        return vec![desc, amt];
    }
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
            txn.set_detail(Some(ix));
        }
    };
    let mut classes = DataTableClasses::default();
    classes.root = Some("rounded-lg border border-border".into());
    classes.header = Some("bg-muted/40 border-b border-border".into());
    classes.header_cell = Some(format!("px-2 text-{} font-medium text-muted-foreground", crate::zoom::class_px(12.)).into());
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
                // Numeric cells keep row IDs without allocating a string
                // for every row in every column. Visible cells get text.
                KEYS.iter().fold(DataTableRows::new(r.rows.len()), |d, k|
                    d.numbers(k, r.rows.iter().map(|&i| i as f64)))
            }))
            .sort(move || txn.sort.get())
            .row_height(px(if crate::shell::compact() { 44.0 } else { 30.0 }))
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
        "desc" if crate::shell::compact() => base.child(logo::tile(logo::for_entry(e), 22.0)).child(
            view().flex_1().min_w(px(0.0))
                .child(body(fmt::description(e)))
                .child(ui::caption(e.date.clone()).tabular_nums())),
        "desc" => base.child(logo::tile(logo::for_entry(e), 18.0)).child(body(fmt::description(e)).flex_1().min_w(px(0.0))),
        "amt" => {
            let mine = if e.share < 1. { format!(" · {:.0}%", e.share * 100.) } else { String::new() };
            let (h, shown) = fmt::entry_amount(e, 1., true, |h| if h > 0.5 { format!("+{}", fmt::int(h)) } else { fmt::int(h) });
            base.justify_end().child(body(format!("{shown}{mine}")).tabular_nums().text_color(ui::signed_color(h)))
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
            txn.set_detail(Some(m.ix));
        })
        .into_element()];
        items.push(crate::filterbar::menu_line().into_element());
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
        .rounded(crate::ui::r(8.0))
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
        .rounded(crate::ui::r(6.0))
        .cursor(Cursor::Pointer)
        .hover(|s| s.bg(theme().accent))
        .on_press(move |_: &PressEvent| press())
        .child(match icon {
            Some(i) => crate::icon::icon(i, 14.0).text_color(theme().muted_foreground),
            None => crate::icon::icon("", 14.0),
        })
        .child(text(label.to_owned()).text_size(px(ts::BODY)).number_of_lines(1u32))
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
        .rounded(crate::ui::r(10.0))
        .border_1()
        .border_color(theme().border)
        .bg(theme().secondary)
        .child(stat("Rows", fmt::count(s.count as f64), None))
        .child(stat("In", fmt::inflow(s.inflow), Some(ui::money_in())))
        .child(stat("Out", fmt::outflow(s.outflow), Some(ui::money_out())))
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

/// The detail sheet, while a row is open.
pub fn detail(s: &Rc<Store>, txn: Txn) -> impl IntoElement {
    let s = s.clone();
    dynamic(move || {
        let Some(ix) = txn.detail.get() else { return vec![] };
        let Some(e) = s.ledger.entries.get(ix) else { return vec![] };
        // a phone has no room beside it: the sheet takes the screen
        let width = if crate::shell::compact() { "w-full".to_owned() } else { format!("w-{}", crate::zoom::class_px(460.)) };
        vec![sheet()
            .default_open(true)
            .side(nsh_core::overlay::Placement::Right)
            .popup_class(format!("{width} bg-background border-l border-border"))
            .on_close(move || txn.set_detail(None))
            .child(scroll().flex_1().child(detail_body(&s, ix, e, txn)))
            .into_element()]
    })
}

pub(super) fn field(label: &str, value: impl IntoElement) -> View {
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

pub(super) fn value(s: impl Into<SharedString>) -> Text {
    text(s.into()).text_size(px(ts::BODY))
}

fn detail_body(s: &Rc<Store>, ix: usize, e: &Entry, txn: Txn) -> View {
    let l = &s.ledger;
    let (headline, headline_text) = fmt::entry_amount(e, e.share, true, fmt::signed_money);
    let key = drill::merchant_key(&e.description);
    let same = drill::same_merchant(l, ix);
    let stats = drill::merchant_stats(l, &same);

    let mut fields = view()
        .child(field("Date", value(e.date.clone()).tabular_nums()))
        .child(field("Description", value(fmt::description(e))))
        // the bank's own list of transfers names them in full; the description
        // stays as it is, because the rules match on it
        .when(!e.detail.is_empty(), |d| d.child(field("Details", value(e.detail.clone()))))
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
            fmt::entry_amount(e, e.share, false, |v| fmt::money(v.abs())).1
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
            let (v, amount) = fmt::entry_amount(x, x.share, true, fmt::signed_money);
            let me = i == ix;
            Some(
                view()
                    .flex_row()
                    .items_center()
                    .gap(px(12.0))
                    .py(px(3.0))
                    .child(ui::caption(x.date.clone()).w(px(84.0)).tabular_nums())
                    .child(ui::caption(fmt::description(x)).flex_1().min_w(px(0.0)))
                    .child(text(amount).text_size(px(ts::BODY)).tabular_nums().number_of_lines(1u32)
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
                    .rounded(crate::ui::r(7.0))
                    .border_1()
                    .border_color(theme().border)
                    .cursor(Cursor::Pointer)
                    .hover(|s| s.bg(theme().accent))
                    .on_press(move |_: &PressEvent| txn.show(q.clone()))
                    .child(crate::icon::icon("search", 14.0).text_color(theme().muted_foreground))
                    .child(text(format!("Show all {count} in table")).text_size(px(ts::BODY))),
            ))
    };

    view()
        .p(px(sp::XL))
        .gap(px(sp::L))
        .child(view().flex_row().items_start().gap(px(8.0))
            .child(ui::title(fmt::description(e)).number_of_lines(2u32).flex_1().min_w(px(0.0)))
            .child(super::categories::icon_btn("x", "Close", true, move || txn.set_detail(None))))
        .child(view().gap(px(4.0))
            .child(text(headline_text).text_size(px(30.0)).font_weight(FontWeight::BOLD).tabular_nums()
                .text_color(ui::signed_color(headline)))
            .child(view().flex_row().items_center().gap(px(8.0))
                .child(ui::caption(e.date.clone()))
                .child(ui::caption("·"))
                .child(category::label(&e.category))))
        .child(fields)
        .children(super::split::section(s, e, txn.split))
        .child(ui::title("Same merchant"))
        .child(same_el)
        .when(!crate::shell::compact(), |d| d.child(ui::caption("Esc closes")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: Kind, description: &str, amount: f64, raw_hash: &str) -> Entry {
        Entry {
            kind, date: "2026-03-01".into(), source: "s".into(), account: String::new(), description: description.into(),
            category: String::new(), amount, currency: "HKD".into(), hkd: Some(amount), share: 1., haystack: String::new(),
            raw_hash: raw_hash.into(), part: 0, detail: String::new(),
        }
    }

    fn ledger(entries: Vec<Entry>) -> Ledger {
        let mut l = Ledger::default();
        l.entries = entries;
        l
    }

    #[test]
    fn a_bank_row_is_found_by_its_key_in_a_new_copy() {
        let old = ledger(vec![entry(Kind::Card, "coffee", -5., "a"), entry(Kind::Card, "coffee", -5., "b")]);
        // a newer row on top, and b's description and category tidied
        let new = ledger(vec![entry(Kind::Card, "rent", -900., "c"), entry(Kind::Card, "Coffee Co", -5., "b"), entry(Kind::Card, "coffee", -5., "a")]);
        assert_eq!(find_row(&old, 0, &new), Some(2));
        assert_eq!(find_row(&old, 1, &new), Some(1));
        assert_eq!(find_row(&old, 1, &ledger(vec![entry(Kind::Card, "coffee", -5., "a")])), None);
        assert_eq!(find_row(&old, 9, &new), None);
    }

    #[test]
    fn the_parts_of_a_split_payment_are_told_apart() {
        let piece = |hash: &str, part: u32, amount: f64| Entry { part, ..entry(Kind::Bank, "Acme Homes", amount, hash) };
        let old = ledger(vec![piece("p", 0, -1300.), piece("p", 1, -1200.), piece("q", 0, -5.)]);
        let new = ledger(vec![piece("q", 0, -5.), piece("p", 0, -1000.), piece("p", 1, -1000.), piece("p", 2, -500.)]);
        assert_eq!(find_row(&old, 0, &new), Some(1), "the rest");
        assert_eq!(find_row(&old, 1, &new), Some(2), "the first part, not the rest of the same key");
        assert_eq!(find_row(&old, 2, &new), Some(0));
        // the split was undone: a part that is gone falls back to the payment itself
        let whole = ledger(vec![piece("q", 0, -5.), piece("p", 0, -2500.)]);
        assert_eq!(find_row(&old, 1, &whole), Some(1));
        assert_eq!(find_row(&old, 0, &whole), Some(1));
        // the payment is gone: so is the row
        assert_eq!(find_row(&old, 1, &ledger(vec![piece("q", 0, -5.)])), None);
    }

    #[test]
    fn another_row_is_found_by_what_it_says_and_which_of_the_same_it_is() {
        let buy = || entry(Kind::Crypto, "auto-invest", 0.001, "");
        let old = ledger(vec![buy(), buy()]);
        let new = ledger(vec![entry(Kind::Crypto, "auto-invest", 0.002, ""), buy(), buy()]);
        assert_eq!(find_row(&old, 0, &new), Some(1));
        assert_eq!(find_row(&old, 1, &new), Some(2));
        assert_eq!(find_row(&old, 1, &ledger(vec![buy()])), None);
    }

    #[test]
    fn sorts_like_the_gpui_table() {
        let mut l = Ledger::default();
        for (d, h) in [("2026-03-01", -5.), ("2026-01-01", 20.), ("2026-02-01", -50.)] {
            l.entries.push(Entry {
                kind: Kind::Card, date: d.into(), source: String::new(), account: String::new(), description: String::new(),
                category: String::new(), amount: h, currency: "HKD".into(), hkd: Some(h), share: 1., haystack: String::new(),
                raw_hash: String::new(), part: 0, detail: String::new(),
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

        // an unconverted row sits at the end both ways, not among the small ones
        l.entries[0].hkd = None;
        sort_rows(&l, &mut rows, &by);
        assert_eq!(rows, [1, 2, 0]);
        by.direction = DataTableSortDirection::Ascending;
        sort_rows(&l, &mut rows, &by);
        assert_eq!(rows, [2, 1, 0]);
    }
}
