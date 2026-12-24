//! Travel: the trips anser_core::travel finds in where the money was
//! spent, newest first. A year picker, a map of every trip from home (or
//! the open trip's route), the figures, the cost per trip, then a card per
//! trip; a card opens its route, its transport and stays, and its rows (a
//! row opens the detail sheet, a button the rows in Transactions).

use std::rc::Rc;

use anser_core::travel::{self, Atlas, Mode, Route, Trip};
use nsh_base::theme;
use nsh_core::prelude::*;

use crate::map;
use crate::pages::transactions::{self, Txn};
use crate::store::Store;
use crate::ui::{self, Btn, Tile, sp, ts};
use crate::zoom::px;
use crate::{fmt, logo};

pub const EXPLAIN: &str = "Trips are found, not tagged: card purchases abroad (the statement names the country and the foreign amount) and spending from foreign-currency accounts mark the days you were away from home. Away days a few days apart are one trip. Cost is everything spent abroad plus Travel-category bookings (flights, hotels, eSIMs) paid up to 4 months before. A EUR card used from Hong Kong, online services and transfers don't count. On the map, a stop is a city a receipt names (or the country's, snapped to the trip's nearest named city); rows that name nothing go where you were that day. Legs with a ticket or an airport receipt behind them are solid, the rest dashed. The map is drawn offline from bundled Natural Earth and GeoNames data.";

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Trav {
    /// the open trip (index into the oldest-first list)
    pub open: Signal<Option<usize>>,
    /// one year's trips (None: every year)
    pub year: Signal<Option<i32>>,
}

impl Trav {
    pub fn new() -> Self {
        Trav { open: signal(None), year: signal(None) }
    }

    /// A new copy is about to show: the open trip stays open.
    pub fn carry(self, old: &[Trip], new: &[Trip]) {
        if let Some(i) = self.open.get_untracked() {
            self.open.set(find_trip(old, i, new));
        }
    }
}

impl Default for Trav {
    fn default() -> Self {
        Self::new()
    }
}

/// "2026-06-12" -> "12 Jun 2026"
fn day(d: &str) -> String {
    chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").map(|d| d.format("%-d %b %Y").to_string()).unwrap_or_else(|_| d.to_string())
}

/// "12 Jun → 22 Jul 2026", "24 → 29 May 2026", "29 Jun 2025"
fn span(t: &Trip) -> String {
    let (a, b) = (day(&t.start), day(&t.end));
    if t.start == t.end {
        return a;
    }
    let (sa, sb): (Vec<&str>, Vec<&str>) = (a.split(' ').collect(), b.split(' ').collect());
    match (sa.as_slice(), sb.as_slice()) {
        ([d1, m1, y1], [_, m2, y2]) if y1 == y2 && m1 == m2 => format!("{d1} → {b}"),
        ([d1, m1, y1], [_, _, y2]) if y1 == y2 => format!("{d1} {m1} → {b}"),
        _ => format!("{a} → {b}"),
    }
}

/// Trip `i` of `old` in `new`: a new copy can add trips before it, or move
/// one of its ends.
pub fn find_trip(old: &[Trip], i: usize, new: &[Trip]) -> Option<usize> {
    let was = old.get(i)?;
    new.iter().position(|t| t.start == was.start).or_else(|| new.iter().position(|t| t.end == was.end))
}

/// "12 Jun", "24 → 29 May": a stop's days, year left out.
fn short_span(a: &str, b: &str) -> String {
    let f = |d: &str| chrono::NaiveDate::parse_from_str(d, "%Y-%m-%d").map(|d| d.format("%-d %b").to_string()).unwrap_or_else(|_| d.to_string());
    if a == b {
        return f(a);
    }
    let (fa, fb) = (f(a), f(b));
    match (fa.split_once(' '), fb.split_once(' ')) {
        (Some((d1, m1)), Some((_, m2))) if m1 == m2 => format!("{d1} → {fb}"),
        _ => format!("{fa} → {fb}"),
    }
}

fn plural(n: usize, one: &str) -> String {
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

fn start_year(t: &Trip) -> Option<i32> {
    t.start.get(..4)?.parse().ok()
}

pub fn mode_icon(m: Mode) -> &'static str {
    match m {
        Mode::Flight => "plane",
        Mode::Train => "train-front",
        Mode::Bus => "bus-front",
        Mode::Boat => "ship",
        Mode::Ride => "car-taxi-front",
        Mode::Metro => "tram-front",
        Mode::Stay => "bed-double",
        Mode::Booking => "ticket",
    }
}

/// "Bari, Italy"
fn place_line(p: &travel::Place) -> String {
    if p.cc == "EU" || travel::place_name(&p.cc) == p.name { p.name.clone() } else { format!("{}, {}", p.name, travel::place_name(&p.cc)) }
}

pub fn render(s: &Rc<Store>, tr: Trav, txn: Txn) -> Vec<AnyElement> {
    let st = s.clone();
    vec![dynamic(move || {
        let (year, open) = (tr.year.get(), tr.open.get());
        page(&st, tr, txn, year, open)
    }).into_element(), transactions::detail(s, txn).into_element()]
}

fn page(s: &Store, tr: Trav, txn: Txn, year: Option<i32>, open: Option<usize>) -> View {
    let trips = &s.trip_list;
    if trips.is_empty() {
        return view().child(ui::card().gap(px(4.0)).child(ui::title("No trips found yet"))
            .child(ui::caption_wrap("Trips appear once card or account data shows spending abroad.")));
    }
    let keep = |i: usize| year.is_none() || trips.get(i).and_then(start_year) == year;
    let open = open.filter(|&i| keep(i));

    // the year picked, or every trip
    let recent: Vec<&Trip> = match year {
        Some(_) => trips.iter().enumerate().filter(|(i, _)| keep(*i)).map(|(_, t)| t).collect(),
        None => trips.iter().collect(),
    };
    let period = year.map(|y| format!("in {y}")).unwrap_or_else(|| "all years".into());
    let days: i64 = recent.iter().map(|t| t.days()).sum();
    let away: f64 = recent.iter().map(|t| t.away_hkd).sum();
    let booked: f64 = recent.iter().map(|t| t.booked_hkd).sum();
    let biggest = trips.iter().enumerate().filter(|(i, _)| keep(*i)).map(|(_, t)| t).max_by(|a, b| a.total_hkd().total_cmp(&b.total_hkd()));
    let tiles = view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(Tile::new("Trips", recent.len().to_string()).sub(format!("{} away · {period}", plural(days as usize, "day"))).min_w(200.).render())
        .child(Tile::new("Spent travelling", fmt::outflow(away + booked)).tone(ui::money_out())
            .sub(format!("on the ground {} · booked {}", fmt::compact(away), fmt::compact(booked))).min_w(200.).render())
        .child(Tile::new("Per day away", if days > 0 { fmt::money(away / days as f64) } else { "—".into() }).sub("on the ground, bookings excluded").min_w(200.).render())
        .child(Tile::new("Biggest trip", biggest.map(|b| fmt::money(b.total_hkd())).unwrap_or_default())
            .sub(biggest.map(|b| format!("{} · {}", b.label(), span(b))).unwrap_or_default()).min_w(200.).render());

    // the year picker
    let mut years: Vec<i32> = trips.iter().filter_map(start_year).collect();
    years.sort_unstable_by(|a, b| b.cmp(a));
    years.dedup();
    let labels: Vec<(String, Option<i32>)> = std::iter::once(("All years".to_string(), None))
        .chain(years.iter().map(|y| (format!("{y} · {}", trips.iter().filter(|t| start_year(t) == Some(*y)).count()), Some(*y)))).collect();
    let opts: Vec<(&str, Option<i32>)> = labels.iter().map(|(l, y)| (l.as_str(), *y)).collect();
    let picker = ui::segmented(&opts, year, move |y| {
        tr.year.set(y);
        tr.open.set(None);
    });

    let head = view().flex_row().flex_wrap().items_center().justify_between().gap(px(12.0))
        .child(view().flex_row().items_center().gap(px(6.0))
            .child(ui::caption(format!("{} found since {}", plural(trips.len(), "trip"), day(&trips[0].start))))
            .child(ui::info(EXPLAIN, 13.0)))
        .child(picker);

    view().gap(px(sp::SECTION))
        .child(head)
        .child(map_card(trips, &s.atlas, open, &keep, &year.map(|y| format!("Where you went in {y}")).unwrap_or_else(|| "Where you went".into())))
        .child(tiles)
        .child(cost_chart(trips, open, &keep, year))
        .child(view().gap(px(8.0))
            .child(ui::section("Trips", "newest first · open one to see what was spent"))
            .children(trips.iter().enumerate().rev().filter(|(i, _)| keep(*i)).map(|(i, t)| card(s, tr, txn, i, t, open == Some(i)))))
}

/// The map: every trip from home, or the open trip's route.
fn map_card(trips: &[Trip], atlas: &Atlas, open: Option<usize>, keep: &dyn Fn(usize) -> bool, title: &str) -> View {
    let mut tint: std::collections::BTreeMap<String, usize> = Default::default();
    let mut arcs = Vec::new();
    let mut dots = Vec::new();
    let (home, title, caption) = match open.and_then(|i| Some((trips.get(i)?, atlas.routes.get(i)?))) {
        Some((t, r)) => {
            for (cc, d) in &r.country_days {
                *tint.entry(cc.clone()).or_default() += d;
            }
            for l in &r.legs {
                arcs.push(map::Arc { from: l.from.at, to: l.to.at, dashed: l.inferred, weight: 1. });
            }
            let max = r.stops.iter().map(|s| s.hkd).fold(1., f64::max);
            for s in &r.stops {
                dots.push(map::Dot {
                    at: s.place.at,
                    size: (s.hkd / max) as f32,
                    label: Some(s.place.name.clone()),
                    tip: vec![
                        place_line(&s.place),
                        format!("{} · {}", short_span(&s.first, &s.last), plural(s.rows.len(), "purchase")),
                        format!("{} spent{}", fmt::money(s.hkd), if s.inferred { " · place inferred" } else { "" }),
                    ],
                    inferred: s.inferred,
                });
            }
            (r.home.clone(), format!("{} · {}", t.label(), span(t)), "the route in date order · dashed legs are inferred · close the trip for all trips")
        }
        None => {
            // one dot per place, however many trips went there
            let mut places: Vec<(travel::Place, f64, Vec<String>, bool)> = Vec::new();
            let mut seen: Vec<((i32, i32), (i32, i32))> = Vec::new();
            let key = |p: &travel::Place| ((p.at.lon * 10.) as i32, (p.at.lat * 10.) as i32);
            for (_, r) in atlas.routes.iter().enumerate().filter(|(i, _)| keep(*i)) {
                for (cc, d) in &r.country_days {
                    *tint.entry(cc.clone()).or_default() += d;
                }
                for l in &r.legs {
                    let k = (key(&l.from), key(&l.to));
                    if !seen.contains(&k) && !seen.contains(&(k.1, k.0)) {
                        seen.push(k);
                        arcs.push(map::Arc { from: l.from.at, to: l.to.at, dashed: l.inferred, weight: 0.25 });
                    }
                }
                for s in &r.stops {
                    let visit = format!("{} · {}", short_span(&s.first, &s.last), fmt::compact(s.hkd));
                    match places.iter_mut().find(|p| p.0 == s.place) {
                        Some(p) => {
                            p.1 += s.hkd;
                            p.2.push(visit);
                            p.3 &= s.inferred;
                        }
                        None => places.push((s.place.clone(), s.hkd, vec![visit], s.inferred)),
                    }
                }
            }
            let max = places.iter().map(|p| p.1).fold(1., f64::max);
            let mut by_spend: Vec<usize> = (0..places.len()).collect();
            by_spend.sort_by(|a, b| places[*b].1.total_cmp(&places[*a].1));
            for (rank, &i) in by_spend.iter().enumerate() {
                let (p, spent, visits, inferred) = &places[i];
                let mut tip = vec![place_line(p), format!("{} · {}", plural(visits.len(), "visit"), fmt::money(*spent))];
                tip.extend(visits.iter().rev().take(4).cloned());
                dots.push(map::Dot { at: p.at, size: (*spent / max) as f32, label: (rank < 8).then(|| p.name.clone()), tip, inferred: *inferred });
            }
            let home = atlas.routes.iter().enumerate().rev().find(|(i, _)| keep(*i)).or(atlas.routes.iter().enumerate().last()).map(|(_, r)| r.home.clone());
            match home {
                Some(h) => (h, title.to_string(), "every trip from home · dot size = spend · hover a stop"),
                None => return view(),
            }
        }
    };
    let max_days = tint.values().copied().max().unwrap_or(1).max(1) as f32;
    let m = map::Map {
        home: Some((home.at, if home.cc == "EU" { "Home (Europe)".into() } else { format!("Home · {}", home.name) })),
        tint: tint.into_iter().map(|(cc, d)| (cc, d as f32 / max_days)).collect(),
        arcs,
        dots,
    };
    ui::card().gap(px(8.0))
        .child(ui::section(&title, caption))
        .child(view().flex_row().flex_wrap().gap(px(sp::M))
            .child(ui::legend(theme().primary, "stop"))
            .child(ui::legend(theme().primary.opacity(0.45), "more days, deeper tint")))
        .child(map::render(m, 340.))
}

/// The cost per trip, oldest first; the open trip stands out.
fn cost_chart(trips: &[Trip], open: Option<usize>, keep: &dyn Fn(usize) -> bool, year: Option<i32>) -> View {
    let mut seen = std::collections::HashMap::<String, usize>::new();
    let shown: Vec<(usize, String, f64)> = trips.iter().enumerate().map(|(i, t)| {
        let mut label = chrono::NaiveDate::parse_from_str(&t.start, "%Y-%m-%d").map(|d| d.format("%b %y").to_string()).unwrap_or_default();
        let n = seen.entry(label.clone()).or_default();
        *n += 1;
        if *n > 1 {
            label = format!("{label} ({n})");
        }
        (i, label, t.total_hkd())
    }).filter(|(i, _, _)| keep(*i)).collect();
    let rest: Vec<f64> = shown.iter().map(|(i, _, v)| if Some(*i) == open { 0. } else { *v }).collect();
    let this: Vec<f64> = shown.iter().map(|(i, _, v)| if Some(*i) == open { *v } else { 0. }).collect();
    let names: Vec<(String, f64)> = shown.iter().map(|(i, l, v)| (format!("{l} · {}", trips[*i].label()), *v)).collect();
    let rest_color = if open.is_some() { theme().primary.opacity(0.35) } else { theme().primary.opacity(0.8) };
    let chart = crate::charts::stacked_bars(shown.iter().map(|x| x.1.clone()).collect(),
        vec![("rest", rest, rest_color), ("open", this, theme().primary)], 200., "Cost per trip",
        move |i| match i.and_then(|i| names.get(i)) {
            Some((l, v)) => format!("{l} · {}", fmt::money(*v)),
            None => "hover a bar for its trip".into(),
        });
    ui::card().gap(px(8.0))
        .child(ui::section("Cost per trip", &format!("on the ground + booked ahead{}", year.map(|y| format!(" · {y}")).unwrap_or_default())))
        .child(chart)
}

/// A trip's card: the headline, the category bar; open, the route, the
/// transport and every row.
fn card(s: &Store, tr: Trav, txn: Txn, i: usize, t: &Trip, expanded: bool) -> View {
    let palette = ["chart-1", "chart-2", "chart-3", "chart-4", "chart-5"];
    let total = t.total_hkd().max(1.);
    let bar = view().flex_row().h(px(6.0)).w_full().rounded_full().overflow_hidden().bg(theme().muted)
        .children(t.by_category.iter().take(5).enumerate().map(|(k, (_, v))| view().h_full().w(relative((v / total).clamp(0., 1.) as f32)).bg(ui::tok(palette[k]))));
    let legend = view().flex_row().flex_wrap().gap(px(sp::M)).children(t.by_category.iter().take(4).enumerate().map(|(k, (c, v))| {
        ui::legend(ui::tok(palette[k]), &format!("{} {}", c, fmt::compact(*v)))
    }));
    let head = view().flex_row().items_start().gap(px(16.0))
        .child(view().flex_1().min_w(px(0.0)).gap(px(2.0))
            .child(text(t.label()).text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).number_of_lines(1u32))
            .child(ui::caption(format!("{} · {} · {}", span(t), plural(t.days() as usize, "day"), plural(t.away_rows.len(), "purchase")))))
        .child(view().items_end().gap(px(2.0)).flex_shrink_0()
            .child(text(fmt::outflow(t.total_hkd())).text_size(px(17.0)).font_weight(FontWeight::SEMIBOLD).tabular_nums().text_color(ui::money_out()))
            .child(ui::caption(format!("{}/day · booked {}", fmt::compact(t.per_day_hkd()), fmt::compact(t.booked_hkd)))));
    let mut c = ui::card_interactive(move || tr.open.set(if expanded { None } else { Some(i) }))
        .gap(px(12.0)).child(head).child(bar).child(legend);
    if expanded {
        if let Some(r) = s.atlas.routes.get(i) {
            c = c.child(view().pt(px(12.0)).border_t_1().border_color(theme().border).child(transport(s, r, txn)));
        }
        let q = format!("trip:{}", t.start);
        c = c.child(view().pt(px(8.0)).border_t_1().border_color(theme().border).child(rows(s, t, txn)))
            .child(view().flex_row().child(ui::button("Show these rows in Transactions", Some("search"), Btn::Outline, move || txn.show(q.clone()))));
    }
    c
}

/// A row of a trip: date, mark, what, amount; a press opens the detail.
fn row(date: String, mark: View, title: String, sub: String, amount: String, txn: Txn, ix: usize) -> View {
    view().flex_row().items_center().gap(px(12.0)).py(px(5.0)).px(px(4.0)).rounded(ui::r(5.0))
        .cursor(Cursor::Pointer).hover(|s| s.bg(theme().muted)).on_press(move |_: &PressEvent| txn.open(ix))
        .child(ui::caption(date).w(px(84.0)).flex_shrink_0())
        .child(mark)
        .child(view().flex_1().min_w(px(0.0))
            .child(text(title).text_size(px(ts::BODY)).number_of_lines(1u32))
            .child(ui::caption(sub).number_of_lines(1u32)))
        .child(text(amount).w(px(104.0)).flex_shrink_0().text_right().text_size(px(ts::BODY)).tabular_nums().text_color(ui::money_out()))
}

/// Inside an open trip: the route, and the transport and stays by mode.
fn transport(s: &Store, r: &Route, txn: Txn) -> View {
    let mut path = view().flex_row().flex_wrap().items_center().gap(px(8.0));
    if let Some(first) = r.legs.first() {
        path = path.child(text(first.from.name.clone()).text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD));
    }
    for l in &r.legs {
        let (icon, c) = match l.mode {
            Some(m) => (mode_icon(m), if l.inferred { theme().muted_foreground.opacity(0.6) } else { theme().primary }),
            None => ("ellipsis", theme().muted_foreground.opacity(0.6)),
        };
        path = path.child(crate::icon::icon(icon, 13.0).text_color(c)).child(text(l.to.name.clone()).text_size(px(ts::BODY)));
    }
    let mut out = view().gap(px(8.0)).child(path);
    if r.by_mode.is_empty() {
        return out.child(ui::caption_wrap("No transport or stays among the rows: the legs are inferred from where the money was spent."));
    }
    out = out.child(view().flex_row().flex_wrap().gap(px(8.0)).children(r.by_mode.iter().map(|(m, n, v)| {
        view().flex_row().items_center().gap(px(5.0)).px(px(8.0)).py(px(3.0)).rounded(ui::r(6.0)).bg(theme().muted)
            .child(crate::icon::icon(mode_icon(*m), 12.0).text_color(theme().muted_foreground))
            .child(ui::caption(format!("{} · {}", m.count(*n), fmt::compact(*v))))
    })));
    out.children(r.transit.iter().filter_map(|x| {
        let e = s.ledger.entries.get(x.row)?;
        Some(row(e.date.get(..10).unwrap_or(&e.date).to_string(),
            view().w(px(22.0)).items_center().child(crate::icon::icon(mode_icon(x.mode), 14.0).text_color(theme().muted_foreground)),
            fmt::description(e), x.mode.label().to_string(), fmt::entry_amount(e, e.share, true, |_| fmt::outflow(x.hkd)).1, txn, x.row))
    }))
}

/// The trip's rows, oldest first; bookings tagged.
fn rows(s: &Store, t: &Trip, txn: Txn) -> View {
    let ledger = &s.ledger;
    let mut idx = t.rows();
    idx.sort_by(|a, b| ledger.entries[*a].date.cmp(&ledger.entries[*b].date).then(b.cmp(a)));
    view().children(idx.into_iter().filter_map(|i| {
        let e = ledger.entries.get(i)?;
        let booked = t.booked_rows.contains(&i);
        let (_, amount) = fmt::entry_amount(e, e.share, true, fmt::outflow);
        Some(row(e.date.clone(), logo::tile(logo::for_entry(e), 22.0), fmt::description(e),
            format!("{} · {}{}", e.category, e.currency, if booked { " · booked ahead" } else { "" }), amount, txn, i))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trip(start: &str, end: &str) -> Trip {
        Trip { start: start.into(), end: end.into(), places: vec![], home: "HK".into(), away_rows: vec![], booked_rows: vec![],
            away_hkd: 0., booked_hkd: 0., by_category: vec![] }
    }

    #[test]
    fn spans_read_naturally() {
        assert_eq!(span(&trip("2026-05-24", "2026-05-29")), "24 → 29 May 2026");
        assert_eq!(span(&trip("2026-06-12", "2026-07-22")), "12 Jun → 22 Jul 2026");
        assert_eq!(span(&trip("2025-12-23", "2026-01-04")), "23 Dec 2025 → 4 Jan 2026");
        assert_eq!(span(&trip("2025-06-29", "2025-06-29")), "29 Jun 2025");
        assert_eq!(short_span("2026-06-28", "2026-07-01"), "28 Jun → 1 Jul");
    }

    #[test]
    fn a_trip_is_found_again_by_an_end() {
        let old = [trip("2025-06-01", "2025-06-12")];
        let new = [trip("2024-03-01", "2024-03-09"), trip("2025-06-01", "2025-06-14")];
        assert_eq!(find_trip(&old, 0, &new), Some(1));
        assert_eq!(find_trip(&old, 0, &[trip("2025-05-30", "2025-06-12")]), Some(0));
        assert_eq!(find_trip(&old, 0, &new[..1]), None);
    }
}
