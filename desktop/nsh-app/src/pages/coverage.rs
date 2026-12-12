//! Source tracking: a timeline of every data source, one bar per source
//! from its first row to its last (finance_core::coverage). A hole in a bar
//! is a statement gap; a bank behind the broker or an exchange is called
//! out above the chart, since its missing transfers count twice in net
//! worth until the statement is uploaded.
//!
//! Changed from the GPUI page: a source's details (its span, gaps, how far
//! behind it is) were in a tooltip over a thin bar; here a press opens them
//! under the row.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::{Datelike, Duration, NaiveDate};
use finance_core::capabilities::Capabilities;
use finance_core::coverage::{self, Lag, Track};
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::fmt;
use crate::store::Store;
use crate::ui::{self, Btn, ts};
use crate::zoom::px;

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Cov {
    /// all time (else the last 12 months)
    pub all: Signal<bool>,
    /// the source whose details are open
    pub open: Signal<Option<String>>,
}

impl Cov {
    pub fn new() -> Self {
        // dev and screenshot aid
        Cov { all: signal(std::env::var("FINANCE_DESKTOP_COVERAGE").is_ok_and(|v| v == "all")), open: signal(None) }
    }
}

impl Default for Cov {
    fn default() -> Self {
        Self::new()
    }
}

thread_local! {
    /// The tracks of the copy last shown, built once per load.
    static CACHE: RefCell<Option<(usize, Rc<Vec<Track>>)>> = const { RefCell::new(None) };
}

fn tracks(s: &Store) -> Rc<Vec<Track>> {
    let key = s as *const Store as usize;
    CACHE.with(|c| {
        if let Some((k, t)) = &*c.borrow() {
            if *k == key {
                return t.clone();
            }
        }
        let t = Rc::new(coverage::tracks(&Capabilities::of(&s.bundle), &s.ledger));
        *c.borrow_mut() = Some((key, t.clone()));
        t
    })
}

fn day(d: NaiveDate) -> String {
    d.format("%-d %b %Y").to_string()
}

fn short(d: NaiveDate, today: NaiveDate) -> String {
    if d.year() == today.year() { d.format("%-d %b").to_string() } else { d.format("%b %Y").to_string() }
}

fn ago(days: i64) -> String {
    match days {
        0 => "today".into(),
        1 => "yesterday".into(),
        n => format!("{n} days ago"),
    }
}

fn group_color(group: &str) -> AdaptiveColor {
    ui::tok(match group {
        "banks" => "chart-1",
        "cards" => "chart-2",
        "funds" => "chart-3",
        "crypto" => "chart-4",
        _ => "chart-5",
    })
}

pub fn render(s: &Rc<Store>, cov: Cov, go_upload: Rc<dyn Fn()>) -> Vec<AnyElement> {
    let today = crate::store::today();
    let tracks = tracks(s);
    if tracks.is_empty() {
        return vec![ui::card().gap(px(4.0)).child(ui::title("No sources with data yet"))
            .child(ui::caption_wrap("Upload a bank export or connect an exchange: each source then gets a bar here.")).into_element()];
    }
    let lags = Rc::new(coverage::lags(&tracks, today));
    let mut out = Vec::new();
    if !lags.is_empty() {
        out.push(lag_card(&lags, go_upload).into_element());
    }
    out.push(dynamic(move || timeline(&tracks, &lags, today, cov, cov.all.get(), cov.open.get())).into_element());
    out
}

fn lag_card(lags: &[Lag], go_upload: Rc<dyn Fn()>) -> View {
    let first = &lags[0];
    let names = lags.iter().map(|l| l.bank.as_str()).collect::<Vec<_>>().join(", ");
    ui::card().gap(px(8.0))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::chip(if lags.len() == 1 { "1 bank behind".to_string() } else { format!("{} banks behind", lags.len()) }, ui::tok("warning")))
            .child(text("Net worth may count some money twice").text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM)))
        .children(lags.iter().map(|l| ui::caption_wrap(format!(
            "{} stops on {}, {} runs to {}: {} days.", l.bank, day(l.bank_last), l.ahead, day(l.ahead_last), l.days())).text_color(theme().foreground)))
        .child(ui::caption_wrap(format!(
            "A transfer from {names} to {} after {} is already in the investments but not yet out of the cash. Upload the newer statement and both sides line up.",
            first.ahead, day(first.bank_last))))
        .child(view().flex_row().child(ui::button("Open Upload", Some("arrow-up"), Btn::Ghost, move || go_upload())))
}

/// Axis ticks: (date, label) inside the window.
fn ticks(start: NaiveDate, end: NaiveDate) -> Vec<(NaiveDate, String)> {
    let months = (end.year() - start.year()) * 12 + end.month() as i32 - start.month() as i32;
    let mut out = Vec::new();
    if months > 36 {
        // yearly: 1 January of each year after the start
        for y in start.year() + 1..=end.year() {
            if let Some(d) = NaiveDate::from_ymd_opt(y, 1, 1) {
                out.push((d, y.to_string()));
            }
        }
        return out;
    }
    // monthly, or quarterly over a longer span (January, with its year, is always one)
    let step = if months > 18 { 3 } else { 1 };
    let mut d = start;
    while d <= end {
        if (d.month() - 1) % step == 0 && d > start {
            out.push((d, if d.month() == 1 { d.year().to_string() } else { d.format("%b").to_string() }));
        }
        d = d.checked_add_months(chrono::Months::new(1)).unwrap_or(end + Duration::days(1));
    }
    out
}

const LABEL_W: f32 = 180.;
const RIGHT_W: f32 = 116.;

/// The label column's width, and the right column's (none on the phone
/// layout: the age goes under the name there).
fn label_w() -> f32 {
    if crate::shell::compact() { 96. } else { LABEL_W }
}

fn right_w() -> f32 {
    if crate::shell::compact() { 0. } else { RIGHT_W }
}

fn timeline(tracks: &[Track], lags: &[Lag], today: NaiveDate, cov: Cov, all: bool, open: Option<String>) -> View {
    let from = (!all).then(|| today - Duration::days(365));
    let (start, end) = coverage::window(tracks, today, from);
    let span = (end - start).num_days().max(1) as f32;
    let frac = move |d: NaiveDate| ((d - start).num_days() as f32 / span).clamp(0., 1.);
    let ticks = ticks(start, end);
    // the month names that fit the bar: those that would touch the one before go (DESIGN §4)
    let bar_w = (if crate::shell::compact() { 390. - 24. - 32. - 96. } else { 640. }) * crate::zoom::get();
    let room = 30. * crate::zoom::get();
    let mut last_x = f32::MIN;
    let labelled: Vec<(NaiveDate, String)> = ticks.iter().filter(|(d, _)| {
        let x = frac(*d) * bar_w;
        let ok = x - last_x >= room;
        if ok { last_x = x; }
        ok
    }).cloned().collect();

    let switch = ui::segmented(&[("12 months", false), ("All time", true)], all, move |a| cov.all.set(a));
    let gaps: usize = tracks.iter().map(|t| t.gaps().len()).sum();
    let note = if gaps > 0 {
        format!("Each bar runs from a source's first row to its last. A break is more than {} days without a statement row. Press a source for its details.", coverage::GAP_DAYS)
    } else {
        "Each bar runs from a source's first row to its last; an exchange or the broker runs to its last sync. Press a source for its details.".into()
    };

    let axis = view().flex_row()
        .child(view().w(px(label_w())).flex_shrink_0())
        .child(view().flex_1().h(px(16.0))
            // a fixed width: the last label may run into the right column, not shrink to "…"
            .children(labelled.iter().map(|(d, l)| view().absolute().top(px(0.0)).left(relative(frac(*d))).pl(px(3.0)).w(px(44.0))
                .child(ui::caption(l.clone()).tabular_nums()))))
        .child(view().w(px(right_w())).flex_shrink_0());

    let mut rows = view().gap(px(6.0)).child(axis);
    for (key, title) in coverage::GROUPS.iter().copied().chain([("", "Other")]) {
        let mine: Vec<&Track> = tracks.iter().filter(|t| if key.is_empty() { coverage::GROUPS.iter().all(|(k, _)| *k != t.group) } else { t.group == key }).collect();
        if mine.is_empty() {
            continue;
        }
        rows = rows.child(view().pt(px(8.0)).child(ui::eyebrow(title)));
        for tr in mine {
            let is_open = open.as_deref() == Some(tr.key.as_str());
            rows = rows.child(track_row(tr, lags, today, start, &frac, &ticks, cov, is_open));
        }
    }

    ui::card().gap(px(8.0))
        .child(view().flex_row().flex_wrap().items_center().justify_between().gap(px(8.0))
            .child(ui::caption(format!("{} to {}", day(start), day(end))))
            .child(switch))
        .child(rows)
        .child(ui::caption_wrap(note).pt(px(8.0)))
}

#[allow(clippy::too_many_arguments)]
fn track_row(tr: &Track, lags: &[Lag], today: NaiveDate, start: NaiveDate, frac: &dyn Fn(NaiveDate) -> f32, ticks: &[(NaiveDate, String)],
             cov: Cov, is_open: bool) -> View {
    let color = group_color(&tr.group);
    let lag = lags.iter().find(|l| l.bank == tr.label);
    let age = tr.age(today);
    let warn = ui::tok("warning");
    let (right, right_c) = match () {
        _ if !tr.active(today) => (format!("ended {}", short(tr.last, today)), theme().muted_foreground),
        _ if lag.is_some() => (format!("{age} days old"), warn),
        _ if age > 31 => (ago(age), warn),
        _ => (ago(age), theme().muted_foreground),
    };
    const H: f32 = 14.;
    let mut bar = view().flex_1().h(px(H))
        .children(ticks.iter().map(|(d, _)| view().absolute().top(px(0.0)).h(px(H)).w(px(1.0)).left(relative(frac(*d))).bg(theme().border)));
    if tr.last < start {
        bar = bar.child(view().absolute().top(px(0.0)).left(px(0.0))
            .child(ui::caption(format!("no data since {}", short(tr.last, today))).number_of_lines(1u32)));
    }
    let faded = !tr.active(today);
    for (a, b) in tr.runs.iter().copied().filter(|(_, b)| *b >= start) {
        let (x0, x1) = (frac(a), frac(b));
        bar = bar.child(view().absolute().top(px(2.0)).h(px(H - 4.0)).rounded(ui::r(3.0)).bg(if faded { color.opacity(0.45) } else { color })
            .left(relative(x0)).w(relative((x1 - x0).max(0.004))));
    }
    // the stretch it is behind: where the double counting lives
    if let Some(l) = lag {
        let (x0, x1) = (frac(l.bank_last), frac(l.ahead_last));
        bar = bar.child(view().absolute().top(px(2.0)).h(px(H - 4.0)).rounded(ui::r(3.0)).border_1().border_color(warn)
            .bg(warn.opacity(0.18)).left(relative(x0)).w(relative((x1 - x0).max(0.004))));
    }
    let key = tr.key.clone();
    let line = view().flex_row().items_center().py(px(2.0)).rounded(ui::r(5.0))
        .cursor(Cursor::Pointer).hover(|s| s.bg(theme().muted))
        .on_press(move |_: &PressEvent| cov.open.set(if cov.open.get_untracked().as_deref() == Some(key.as_str()) { None } else { Some(key.clone()) }))
        .child(view().w(px(label_w())).flex_shrink_0().pr(px(8.0)).pl(px(4.0))
            .child(text(tr.label.clone()).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(ui::caption(if crate::shell::compact() { right.clone() } else { format!("since {}", short(tr.first, today)) })
                .text_color(if crate::shell::compact() { right_c } else { theme().muted_foreground })))
        .child(bar)
        .when(!crate::shell::compact(), |d| d.child(ui::caption(right).w(px(RIGHT_W)).flex_shrink_0().text_right().pr(px(4.0)).tabular_nums().number_of_lines(1u32).text_color(right_c)));
    if !is_open {
        return line;
    }
    // the details the GPUI page kept in a tooltip
    let mut facts = vec![format!("{} → {} · {} rows", day(tr.first), day(tr.last), fmt::count(tr.rows as f64))];
    if tr.api && tr.last > tr.last_row {
        facts.push(format!("last row {}, synced since", day(tr.last_row)));
    }
    for (a, b) in tr.gaps() {
        facts.push(format!("no rows {} → {}", day(a), day(b)));
    }
    if let Some(l) = lag {
        facts.push(format!("{} has data to {}: {} days ahead", l.ahead, day(l.ahead_last), l.days()));
    }
    view().gap(px(4.0)).child(line)
        .child(view().ml(px(label_w())).mb(px(4.0)).p(px(10.0)).gap(px(3.0)).rounded(ui::r(6.0)).bg(theme().muted)
            .children(facts.into_iter().map(|f| ui::caption(f).text_color(theme().foreground))))
}

#[cfg(test)]
mod tests {
    use super::{NaiveDate, ticks};

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn ticks_are_years_over_a_long_span_and_months_over_a_short_one() {
        let y = ticks(d("2020-02-01"), d("2026-10-29"));
        assert_eq!(y.first().map(|t| t.1.as_str()), Some("2021"));
        assert_eq!(y.len(), 6);
        let m = ticks(d("2025-10-01"), d("2026-10-29"));
        assert_eq!(m.iter().map(|t| t.1.as_str()).collect::<Vec<_>>(),
                   ["Nov", "Dec", "2026", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct"]);
        let q = ticks(d("2024-10-01"), d("2026-10-29"));
        assert_eq!(q.first().map(|t| t.1.as_str()), Some("2025"));
    }
}
