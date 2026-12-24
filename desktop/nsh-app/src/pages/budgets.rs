//! Budgets, as desktop/app/src/pages/budgets.rs: a monthly budget per
//! spending category and how the running month paces against it. Spending
//! is the Spending page's (`drill::is_spending`, your share of shared rows),
//! worked out by `anser_core::budget`.
//!
//! The budgets are the server's (`user_settings`, every device shares them)
//! or, with an older server, `budgets.toml` next to theme.toml. Editing
//! lists every category spent on in the last 12 months; "Suggest from
//! history" fills in each one's median month; Enter in a field or Save
//! keeps them.
//!
//! Better than the GPUI page: the category's history is NSH's bar chart
//! with the budget drawn across it, and editing keeps the month's numbers
//! in view above the fields.

use std::collections::BTreeMap;
use std::rc::Rc;

use anser_core::budget::{self, Line, MonthStatus, Status};
use nsh_base::theme;
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::store::Store;
use crate::ui::{self, Btn, Tile, sp, ts};
use crate::zoom::px;
use crate::{category, fmt};

/// Months the edit list looks back over for categories worth a budget.
const CANDIDATE_MONTHS: usize = 12;

/// The page's state, and the budgets every page reads (Overview's tile).
#[derive(Clone, Copy)]
pub struct Bud {
    pub budgets: Signal<BTreeMap<String, f64>>,
    /// the fields are open (the page rebuilds on this, not on each keystroke)
    editing: Signal<bool>,
    /// category -> the typed amount, while editing
    drafts: Signal<Option<BTreeMap<String, String>>>,
    /// the category the history chart shows
    selected: Signal<Option<String>>,
    /// (sent to the server, what was done)
    note: Signal<Option<(bool, String)>>,
}

impl Bud {
    pub fn new() -> Self {
        Bud {
            budgets: signal(BTreeMap::new()),
            editing: signal(false),
            drafts: signal(None),
            selected: signal(std::env::var("ANSER_DESKTOP_BUDGET_CAT").ok()),
            note: signal(None),
        }
    }

    /// Open the fields on the saved budgets.
    fn edit(self, s: &Store) {
        let saved = self.budgets.get_untracked();
        let drafts = candidates(s, &saved).into_iter()
            .map(|c| {
                let v = saved.get(&c).map(|v| format!("{v:.0}")).unwrap_or_default();
                (c, v)
            })
            .collect();
        self.note.set(None);
        self.drafts.set(Some(drafts));
        self.editing.set(true);
    }

    /// Fill every field with its suggestion (fields without one are cleared).
    fn suggest(self, s: &Store) {
        if self.drafts.get_untracked().is_none() {
            self.edit(s);
        }
        let sug = budget::suggest(&s.by_month, &month());
        let mut d = self.drafts.get_untracked().unwrap_or_default();
        for (c, v) in d.iter_mut() {
            *v = sug.get(c).map(|x| format!("{x:.0}")).unwrap_or_default();
        }
        self.drafts.set(Some(d));
        self.note.set(Some((false, format!("Suggested: the median of the last {} complete months, rounded. Save to keep them.", budget::SUGGEST_MONTHS))));
    }

    fn save(self) {
        let Some(d) = self.drafts.get_untracked() else { return };
        let monthly: BTreeMap<String, f64> = d.iter().filter_map(|(c, v)| Some((c.clone(), parse_amount(v)?))).collect();
        match save(&monthly) {
            Ok(place) => {
                self.note.set(Some(match place {
                    None => (true, format!("{} budgets.", monthly.len())),
                    Some(place) => (false, format!("Saved {} budgets to {place}.", monthly.len())),
                }));
                self.budgets.set(monthly);
                self.drafts.set(None);
                self.editing.set(false);
            }
            Err(e) => self.note.set(Some((false, format!("Could not save: {e:#}")))),
        }
    }

    fn cancel(self) {
        self.drafts.set(None);
        self.editing.set(false);
        self.note.set(None);
    }
}

impl Default for Bud {
    fn default() -> Self {
        Self::new()
    }
}

/// "2,200", "HK$ 2200", " 2200.5 " -> Some(2200.5); "" -> None (no budget).
pub fn parse_amount(s: &str) -> Option<f64> {
    let clean: String = s.chars().filter(|c| c.is_ascii_digit() || *c == '.').collect();
    clean.parse::<f64>().ok().filter(|v| *v > 0.)
}

/// To the server when it keeps settings (every device shares them), else
/// budgets.toml (`store::keep_setting`). Says where; None: the server.
fn save(monthly: &BTreeMap<String, f64>) -> anyhow::Result<Option<String>> {
    #[derive(serde::Serialize)]
    struct File<'a> {
        monthly: &'a BTreeMap<String, f64>,
    }
    let file = crate::store::setting_file("ANSER_DESKTOP_BUDGETS", crate::store::budgets_path());
    crate::store::keep_setting("budgets", serde_json::json!({ "monthly": monthly }), file, || Ok(toml::to_string(&File { monthly })?))
}

fn month() -> String {
    crate::store::today().format("%Y-%m").to_string()
}

/// Categories worth a field: every budgeted one, plus any spent on in the
/// last CANDIDATE_MONTHS months.
fn candidates(s: &Store, saved: &BTreeMap<String, f64>) -> Vec<String> {
    let mut cats: Vec<String> = saved.keys().cloned().collect();
    let mut window = budget::months_before(&month(), CANDIDATE_MONTHS);
    window.push(month());
    cats.extend(window.iter().filter_map(|m| s.by_month.get(m)).flat_map(|c| c.keys().cloned()));
    cats.sort();
    cats.dedup();
    cats
}

/// The color a line's status carries.
pub fn status_color(s: Status) -> AdaptiveColor {
    match s {
        Status::Over => ui::money_out(),
        Status::Near => ui::tok("warning"),
        Status::OnTrack => theme().primary,
        Status::Unbudgeted => theme().muted_foreground,
    }
}

fn status_label(s: Status) -> &'static str {
    match s {
        Status::Over => "over",
        Status::Near => "ahead of pace",
        Status::OnTrack => "on track",
        Status::Unbudgeted => "no budget",
    }
}

pub fn render(s: &Rc<Store>, bud: Bud) -> Vec<AnyElement> {
    let s = s.clone();
    vec![dynamic(move || {
        let budgets = bud.budgets.get();
        // the fields' text is read untracked: typing doesn't rebuild the page
        let drafts = if bud.editing.get() { bud.drafts.get_untracked() } else { None };
        let note = bud.note.get();
        let st = budget::month_status(&s.ledger, &budgets, crate::store::today());
        page(&s, bud, &budgets, drafts, note, &st)
    })
    .into_element()]
}

fn page(s: &Rc<Store>, bud: Bud, budgets: &BTreeMap<String, f64>, drafts: Option<BTreeMap<String, String>>, note: Option<(bool, String)>,
        st: &MonthStatus) -> Vec<AnyElement> {
    let today = crate::store::today();
    let editing = drafts.is_some();
    let (s1, s2) = (s.clone(), s.clone());
    let actions = if editing {
        view().flex_row().gap(px(8.0))
            .child(ui::button("Suggest from history", Some("sparkles"), Btn::Outline, move || bud.suggest(&s1)))
            .child(ui::button("Cancel", None, Btn::Ghost, move || bud.cancel()))
            .child(ui::button("Save", None, Btn::Primary, move || bud.save()))
    } else {
        view().flex_row().gap(px(8.0))
            .child(ui::button(if budgets.is_empty() { "Set budgets" } else { "Edit budgets" }, None, Btn::Outline, move || bud.edit(&s2)))
    };
    let head = view().flex_row().flex_wrap().justify_between().items_center().gap(px(8.0))
        .child(view().flex_row().items_baseline().gap(px(12.0))
            .child(text(today.format("%B %Y").to_string()).text_size(px(18.0)).font_weight(FontWeight::SEMIBOLD))
            .child(ui::caption(format!("day {} of {} · the tick on each bar is today", st.day, st.days))))
        .child(actions);
    let mut out: Vec<AnyElement> = vec![head.into_element()];
    let (sent, said) = match note {
        Some((true, t)) => (Some(t), None),
        Some((false, t)) => (None, Some(t)),
        None => (None, None),
    };
    if let Some(n) = said {
        out.push(ui::caption_wrap(n).into_element());
    }
    out.push(crate::saving::line("budgets", sent, None));

    if budgets.is_empty() && !editing {
        let (s1, s2) = (s.clone(), s.clone());
        out.push(ui::card().p(px(28.0)).items_center().gap(px(10.0))
            .child(view().w(px(44.0)).h(px(44.0)).rounded(ui::r(12.0)).bg(theme().primary.opacity(0.14)).items_center().justify_center()
                .child(crate::icon::icon("chart-pie", 20.0).text_color(theme().primary)))
            .child(ui::title("No budgets yet"))
            .child(ui::caption_wrap("Set a monthly budget per category, or let “Suggest from history” start from your median month. Every device shares them."))
            .child(view().flex_row().gap(px(8.0)).mt(px(4.0))
                .child(ui::button("Suggest from history", Some("sparkles"), Btn::Primary, move || bud.suggest(&s1)))
                .child(ui::button("Set by hand", None, Btn::Outline, move || bud.edit(&s2))))
            .into_element());
        return out;
    }

    if !budgets.is_empty() {
        out.push(totals(st).into_element());
    }
    if let Some(d) = drafts {
        out.push(edit_list(s, bud, st, &d).into_element());
        return out;
    }

    // ---- the categories ----
    let picked = bud.selected.get();
    let selected = picked.filter(|c| st.lines.iter().any(|l| &l.category == c)).or_else(|| st.budgeted().next().map(|l| l.category.clone()));
    let rows = view().gap(px(2.0)).children(st.budgeted().map(|l| line_row(l, st.elapsed(), selected.as_deref() == Some(l.category.as_str()), bud)));
    let extra = st.unbudgeted_total();
    let extra_rows = view().children(st.unbudgeted().map(|l| {
        let cat = l.category.clone();
        view().flex_row().items_center().gap(px(12.0)).py(px(5.0)).px(px(6.0)).rounded(ui::r(6.0)).cursor(Cursor::Pointer)
            .hover(|s| s.bg(theme().accent))
            .on_press(move |_: &PressEvent| bud.selected.set(Some(cat.clone())))
            .child(category::tile(&l.category, 22.0))
            .child(text(l.category.clone()).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(text(fmt::money(l.spent)).text_size(px(ts::BODY)).tabular_nums())
    }));
    out.push(view().flex_row().flex_wrap().items_start().gap(px(sp::L))
        .child(view().flex_grow(1.6).basis(crate::shell::fit(420.)).min_w(px(340.0)).gap(px(8.0))
            .child(ui::section_info("By category", "press one for its last 12 months", "Each budgeted category: spent against its budget, the tick where the month is, and where it is headed by month-end."))
            .child(ui::card().p(px(8.0)).child(rows)))
        .child(view().flex_1().basis(px(260.0)).min_w(px(260.0)).gap(px(8.0))
            .child(ui::section_info("Without a budget", &fmt::money(extra), "Spending this month in categories with no budget. It isn't in the totals above."))
            .child(ui::card().p(px(8.0))
                .when(st.unbudgeted().next().is_none(), |d| d.child(ui::caption("Nothing spent outside the budgets this month.")))
                .child(extra_rows)))
        .into_element());
    if let Some(c) = selected {
        out.push(history(s, &c, budgets.get(&c).copied().filter(|b| *b > 0.), &st.month).into_element());
    }
    out
}

/// The four numbers and the bar of all the budgets together.
fn totals(st: &MonthStatus) -> View {
    let (bt, spent, proj, extra) = (st.budget_total(), st.spent_total(), st.projected_total(), st.unbudgeted_total());
    let total_status = if spent > bt { Status::Over } else if proj > bt * (1. + budget::NEAR_TOLERANCE) { Status::Near } else { Status::OnTrack };
    let tc = status_color(total_status);
    let pace = st.pace().unwrap_or(0.);
    let pace_txt = if (pace - 1.).abs() < 0.05 {
        "right on pace".to_string()
    } else if pace > 1. {
        format!("{:.0}% ahead of pace", (pace - 1.) * 100.)
    } else {
        format!("{:.0}% under pace", (1. - pace) * 100.)
    };
    let tiles = view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::explained("Spent", "Spending this month in the categories with a budget: bank and card outflows that are spending (no transfers, investing or card bills), your share of shared rows.", fmt::money(spent))
            .sub(format!("of {} · {:.0}% used, {:.0}% of the month gone", fmt::money(bt), if bt > 0. { spent / bt * 100. } else { 0. }, st.elapsed() * 100.))
            .tone(tc).min_w(220.).render())
        .child(Tile::explained("Month-end, projected", "What's spent so far plus, per category, the median of what the last 6 complete months spent after today's day of the month. Rent paid on the 1st doesn't count thirty times.", fmt::money(proj))
            .sub(pace_txt).tone(status_color(if proj > bt * (1. + budget::NEAR_TOLERANCE) { Status::Near } else { Status::OnTrack })).min_w(220.).render())
        .child(Tile::new("Remaining", fmt::signed_money(bt - spent))
            .sub(format!("{} over · {} ahead of pace · {} on track", st.count(Status::Over), st.count(Status::Near), st.count(Status::OnTrack)))
            .tone(ui::signed_color(bt - spent)).min_w(220.).render())
        .child(Tile::explained("Unbudgeted", "Spending this month in categories without a budget. It isn't in the totals to the left.", fmt::money(extra))
            .sub(format!("{} categories", st.unbudgeted().count())).min_w(220.).render());
    let overall = ui::card().gap(px(8.0))
        .child(view().flex_row().justify_between()
            .child(ui::title("All budgets"))
            .child(ui::caption(format!("{} / {}", fmt::int(spent), fmt::money(bt))).tabular_nums()))
        .child(ui::pace_bar(spent, bt, st.elapsed(), tc, 10.0));
    view().gap(px(sp::GRID)).child(tiles).child(overall)
}

fn line_row(l: &Line, elapsed: f64, selected: bool, bud: Bud) -> View {
    let s = l.status();
    let c = status_color(s);
    let budget = l.budget.unwrap_or(0.);
    let rem = l.remaining();
    let cat = l.category.clone();
    view()
        .gap(px(6.0))
        .p(px(8.0))
        .rounded(ui::r(7.0))
        .cursor(Cursor::Pointer)
        .bg(if selected { theme().accent } else { theme().accent.opacity(0.0) })
        .hover(|st| st.bg(theme().accent))
        .on_press(move |_: &PressEvent| bud.selected.set(Some(cat.clone())))
        .child(view().flex_row().items_center().gap(px(12.0))
            .child(category::tile(&l.category, 26.0))
            .child(view().flex_1().min_w(px(0.0))
                .child(text(l.category.clone()).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).number_of_lines(1u32))
                .child(ui::caption(format!("projected {} · {}", fmt::compact(l.projected),
                    if s == Status::OnTrack && l.projected > budget + 0.5 { "just over" } else { status_label(s) }))))
            .child(view().items_end().flex_shrink_0()
                .child(text(format!("{} / {}", fmt::int(l.spent), fmt::int(budget))).text_size(px(ts::BODY)).tabular_nums())
                .child(text(if rem >= 0. { format!("{} left", fmt::int(rem)) } else { format!("{} over", fmt::int(-rem)) })
                    .text_size(px(ts::CAPTION)).tabular_nums().text_color(if rem >= 0. { theme().muted_foreground } else { ui::money_out() }))))
        .child(view().pl(px(38.0)).child(ui::pace_bar(l.spent, budget, elapsed, c, 6.0)))
}

/// The last 12 months of one category against its budget.
fn history(s: &Store, cat: &str, budget: Option<f64>, month: &str) -> View {
    let hist = budget::history(&s.by_month, cat, month);
    let over = hist.iter().filter(|(m, v)| m != month && budget.is_some_and(|b| *v > b)).count();
    // over budget red, under green (no budget: the accent); the running month lighter
    let pick = |want: Option<bool>, running: bool| -> Vec<f64> {
        hist.iter().map(|(m, v)| {
            let is_over = budget.map(|b| *v > b);
            if (*m == month) == running && (budget.is_none() || is_over == want) { *v } else { 0. }
        }).collect()
    };
    let (o, u, n) = (ui::money_out(), ui::money_in(), theme().primary);
    let series = match budget {
        Some(_) => vec![
            ("over", pick(Some(true), false), o.opacity(0.85)), ("under", pick(Some(false), false), u.opacity(0.85)),
            ("over_now", pick(Some(true), true), o.opacity(0.45)), ("under_now", pick(Some(false), true), u.opacity(0.45)),
        ],
        None => vec![("spent", pick(None, false), n.opacity(0.85)), ("now", pick(None, true), n.opacity(0.45))],
    };
    let labels: Vec<String> = hist.iter().map(|(m, _)| fmt::month_label(m).split_whitespace().next().unwrap_or("").to_string()).collect();
    let names: Vec<(String, f64)> = hist.iter().map(|(m, v)| (fmt::month_label(m), *v)).collect();
    let running = month.to_string();
    let months: Vec<String> = hist.iter().map(|(m, _)| m.clone()).collect();
    let chart = crate::charts::bars_with_line(labels, series, budget, 170., &format!("{cat}, the last 12 months"), move |i| {
        let i = i.unwrap_or(names.len().saturating_sub(1));
        let (name, v) = names.get(i).cloned().unwrap_or_default();
        let so_far = if months.get(i) == Some(&running) { " so far" } else { "" };
        format!("{name} · {}{so_far}", fmt::money(v))
    });
    let caption = match budget {
        Some(b) => format!("budget {} a month (the line) · over in {over} of the last 11 months · this month so far, lighter", fmt::int(b)),
        None => "no budget: the bars are what was spent".into(),
    };
    view().gap(px(8.0))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(category::tile(cat, 22.0))
            .child(ui::section_info(cat, "last 12 months, budget vs actual", "What this category spent each month, against its budget.")))
        .child(ui::card().gap(px(6.0)).child(ui::caption_wrap(caption)).child(chart))
}

/// Every candidate category with its field, the typical month beside it.
fn edit_list(s: &Store, bud: Bud, st: &MonthStatus, drafts: &BTreeMap<String, String>) -> View {
    let suggestions = budget::suggest(&s.by_month, &st.month);
    let window = budget::months_before(&st.month, budget::SUGGEST_MONTHS);
    let median = |c: &str| budget::median(&window.iter().map(|m| s.by_month.get(m).and_then(|x| x.get(c)).copied().unwrap_or(0.)).collect::<Vec<_>>());
    let total = move || -> SharedString {
        let t: f64 = bud.drafts.with(|d| d.as_ref().map(|d| d.values().filter_map(|v| parse_amount(v)).sum()).unwrap_or(0.));
        format!("total {}", fmt::money(t)).into()
    };
    let rows = view().children(drafts.keys().map(|c| {
        let spent = st.lines.iter().find(|l| &l.category == c).map(|l| l.spent).unwrap_or(0.);
        let key = c.clone();
        let key2 = c.clone();
        view().flex_row().items_center().gap(px(12.0)).py(px(6.0)).border_b_1().border_color(theme().border)
            .child(category::tile(c, 24.0))
            .child(view().flex_1().min_w(px(0.0))
                .child(text(c.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
                .child(ui::caption(format!("median month {} · this month {}{}", fmt::int(median(c)), fmt::int(spent),
                    if suggestions.contains_key(c) { "" } else { " · not suggested" }))))
            .child(view().flex_row().items_center().gap(px(6.0)).w(px(140.0)).h(px(32.0)).px(px(8.0)).flex_shrink_0()
                .rounded(ui::r(6.0)).border_1().border_color(theme().input)
                .child(ui::caption(fmt::sym()))
                .child(input().flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).placeholder("—").masked(fmt::private())
                    .value(move || bud.drafts.with(|d| d.as_ref().and_then(|d| d.get(&key).cloned()).unwrap_or_default()))
                    .on_change(move |v: &str| bud.drafts.update(|d| {
                        if let Some(d) = d.as_mut() {
                            d.insert(key2.clone(), v.to_owned());
                        }
                    }))
                    .on_submit(move |_: &str| bud.save())))
    }));
    ui::card().gap(px(8.0))
        .child(view().flex_row().justify_between()
            .child(ui::title("Monthly budget per category"))
            .child(ui::caption(total).tabular_nums()))
        .child(ui::caption_wrap("Empty means no budget. Enter in any field saves. Categories spent on in the last 12 months are listed."))
        .child(rows)
}

#[cfg(test)]
mod tests {
    use super::parse_amount;

    #[test]
    fn amounts() {
        assert_eq!(parse_amount("2,200"), Some(2200.));
        assert_eq!(parse_amount("HK$ 2200.5"), Some(2200.5));
        assert_eq!(parse_amount(""), None);
        assert_eq!(parse_amount("0"), None);
    }
}
