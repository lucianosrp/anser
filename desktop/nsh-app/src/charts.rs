//! Charts the pages share, drawn with NSH's plot.

use nsh_base::{
    plot::{AxisLabelPlacement, AxisPlacement, BandScale, BarCornerRadii, Curve, DotRadius, Scale, TickFormat, area, bar, dot, grid, line, plot, plot_axis},
    theme,
};
use nsh_core::{
    element::{RowAccessor, Rows},
    geometry::Percentage,
    prelude::*,
};

use crate::fmt;
use crate::pages::projection::nice_ticks;
use crate::ui;
use crate::zoom::px;

/// The width a chart is first drawn for, before it is measured: the phone
/// layout's narrow column, or a roomy desktop one.
fn first_width() -> f32 {
    (if crate::shell::compact() { 290. } else { 700. }) * crate::zoom::get()
}

/// The room one axis label takes: the longest of them at the 11 px size and a gap.
pub fn label_room(labels: &[String]) -> f32 {
    let chars = labels.iter().map(|l| l.chars().count()).max().unwrap_or(0) as f32;
    (chars * 6.4 + 12.) * crate::zoom::get()
}

/// Which of the wanted `rows` get their label on an axis `w` wide over `n`
/// rows (`bands`: each row has a band, its label at the middle; else the
/// first row is at the left edge and the last at the right). A label that
/// would touch the one before it is dropped (DESIGN §4); the last row's
/// label wins over the one before it.
pub fn fit(rows: &[usize], n: usize, w: f32, room: f32, bands: bool) -> Vec<usize> {
    let at = |i: usize| if bands { (i as f32 + 0.5) / n as f32 * w } else if n < 2 { 0. } else { i as f32 / (n - 1) as f32 * w };
    let mut out: Vec<usize> = Vec::new();
    for &i in rows {
        if out.last().is_none_or(|&p| at(i) - at(p) >= room) {
            out.push(i);
        } else if i + 1 == n && out.len() > 1 {
            out.pop();
            if out.last().is_none_or(|&p| at(i) - at(p) >= room) {
                out.push(i);
            }
        }
    }
    out
}

/// `draw` for the width the plot area has: first for a guess, again when
/// it is laid out and the width differs (a chart drops the labels that do
/// not fit, so it needs to know).
pub fn measured(draw: impl Fn(f32) -> AnyElement + 'static) -> View {
    let w = signal(first_width());
    let bucket = computed(move || (w.get() / 8.).round() * 8.);
    view().on_layout(move |b: &Bounds<Points>| {
        let x = b.size.width.0;
        if x > 0. && (x - w.get_untracked()).abs() >= 4. {
            w.set(x);
        }
    }).child(dynamic(move || vec![draw(bucket.get())]))
}

/// Upright bars, one stack per row: `series` are (key, values, color), drawn
/// bottom to top. Labels go under the bands; hovering a band shows
/// `readout(i)`.
pub fn stacked_bars(labels: Vec<String>, series: Vec<(&'static str, Vec<f64>, AdaptiveColor)>, h: f32, accessibility: &str,
                    readout: impl Fn(Option<usize>) -> String + 'static) -> View {
    bars_with_line(labels, series, None, h, accessibility, readout)
}

/// [`stacked_bars`] with a level drawn across (a budget), in the ink.
pub fn bars_with_line(labels: Vec<String>, series: Vec<(&'static str, Vec<f64>, AdaptiveColor)>, line: Option<f64>, h: f32, accessibility: &str,
                      readout: impl Fn(Option<usize>) -> String + 'static) -> View {
    let n = labels.len();
    // stacks go up from zero, and negative parts down from it
    let tops: Vec<f64> = (0..n).map(|i| series.iter().map(|s| s.1[i].max(0.)).sum()).collect();
    let bottoms: Vec<f64> = (0..n).map(|i| series.iter().map(|s| s.1[i].min(0.)).sum()).collect();
    let max = tops.iter().copied().fold(line.unwrap_or(0.), f64::max);
    let min = bottoms.iter().copied().fold(line.unwrap_or(0.).min(0.), f64::min);
    let mut ticks = nice_ticks(min, max.max(1.));
    // a short chart: only zero and the top
    if h < 140. && ticks.len() > 2 && min >= 0. {
        ticks = vec![0., *ticks.last().unwrap_or(&1.)];
    }
    let room = label_room(&labels);
    let hovered = signal(None::<u32>);
    let accessibility = accessibility.to_owned();
    let draw = move |w: f32| -> AnyElement {
    let rows = Rows::from_columns(n, series.iter().map(|(k, v, _)| ((*k).into(), v.clone())).collect::<Vec<_>>());
    let labels = labels.clone();
    let mut band = BandScale::default();
    band.padding_inner = Percentage(0.3);
    band.padding_outer = Percentage(0.15);
    band.max_band_width = Some(px(36.0));
    let mut top = BarCornerRadii::default();
    top.top_left = px(3.0);
    top.top_right = px(3.0);
    // every band labelled, or every k-th so about eight fit
    // and those that would touch the one before dropped
    let every: Vec<usize> = (0..n).step_by(if n <= 12 { 1 } else { n.div_ceil(8) }).collect();
    let shown: Vec<f64> = fit(&every, n, w, room, true).into_iter().map(|i| i as f64).collect();
    let label_class = format!("text-{} text-muted-foreground", crate::zoom::class_px(11.));
    let mut chart = plot()
        .data(rows)
        .x_scale(Scale::Band(band))
        .y_scale(Scale::Linear { domain: Some([ticks[0], *ticks.last().unwrap_or(&1.)]), reverse: false })
        .accessibility_label(accessibility.clone())
        .w_full()
        .h(px(h))
        .on_hover_change(move |i: &Option<u32>| hovered.set(*i))
        .child(grid().y(ticks.clone()).stroke_color(theme().border).stroke_width(px(1.0)))
        .when_some(line, |p, v| p.child(grid().y(vec![v]).stroke_color(theme().foreground.opacity(0.6)).stroke_width(px(1.5))))
        // the labels sit outside the plot (the wrapper's padding): they never cover a bar
        .child(plot_axis().placement(AxisPlacement::Left).label_placement(AxisLabelPlacement::Outside)
            .tick_values(ticks.clone()).format(TickFormat::from_fn(|v, _| fmt::compact(v).into())).label_class(label_class.clone()))
        .child(plot_axis().placement(AxisPlacement::Bottom).label_placement(AxisLabelPlacement::Outside)
            .tick_values(shown).format(TickFormat::from_fn(move |v, _| labels.get(v as usize).cloned().unwrap_or_default().into()))
            .label_class(label_class));
    // NSH stacks a series on the ones before it whatever its sign, so a
    // series that goes down where others went up (money in and out the
    // same month) gets its own stack, hanging from zero beside them
    let down = |v: &[f64]| v.iter().all(|x| *x <= 0.) && (0..n).any(|i| v[i] < 0. && tops[i] > 0.);
    let last = series.iter().rposition(|s| !down(&s.1));
    for (k, (key, vals, color)) in series.iter().enumerate() {
        let neg = down(vals);
        let mut b = bar().value(RowAccessor::key(*key)).stack(if neg { "down" } else { "s" }).fill_color(*color);
        if neg {
            let mut bottom = BarCornerRadii::default();
            bottom.bottom_left = px(3.0);
            bottom.bottom_right = px(3.0);
            b = b.corner_radii(bottom);
        } else if Some(k) == last {
            b = b.corner_radii(top);
        }
        chart = chart.child(b);
    }
    chart.into_element()
    };
    view()
        .gap(px(6.0))
        .child(ui::caption(move || -> SharedString { readout(hovered.get().map(|i| i as usize)).into() }).tabular_nums()
            // the phone wraps a long one rather than cut it
            .when(crate::shell::compact(), |t| t.number_of_lines(3u32)))
        .child(view().pl(px(40.0)).pb(px(22.0)).child(measured(draw)))
}


/// A line of [`lines`]: its values (NaN: none that row), color, width,
/// and a fill under it.
pub struct Line {
    pub values: Vec<f64>,
    pub color: AdaptiveColor,
    pub width: f32,
    pub fill: bool,
}

impl Line {
    pub fn new(values: Vec<f64>, color: AdaptiveColor) -> Self {
        Line { values, color, width: 2.0, fill: false }
    }
    pub fn width(mut self, w: f32) -> Self {
        self.width = w;
        self
    }
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }
}

/// How [`lines`] reads its axis.
pub struct Axis {
    /// keep 0 on the value axis
    pub zero: bool,
    /// a log value axis (values must be > 0): prices over years
    pub log: bool,
    pub format: fn(f64) -> String,
    /// rows labelled under the plot; empty: the ends and three between
    pub ticks: Vec<usize>,
    /// straight from point to point: a smooth curve swings past the points,
    /// which on a balance draws a debt nobody had
    pub straight: bool,
}

impl Default for Axis {
    fn default() -> Self {
        Axis { zero: true, log: false, format: fmt::compact, ticks: Vec::new(), straight: false }
    }
}

/// Lines over the same rows, `labels` under them; `dots` (value, radius per
/// row, NaN for none) on top; `readout(i)` above for the hovered row (the
/// last when none).
pub fn lines(labels: Vec<String>, lines: Vec<Line>, dots: Option<(Vec<f64>, Vec<f64>, AdaptiveColor)>, h: f32, axis: Axis,
             accessibility: &str, readout: impl Fn(usize) -> String + 'static) -> View {
    let n = labels.len();
    if n == 0 || lines.is_empty() {
        return view().child(ui::caption("Nothing to draw yet."));
    }
    // a log axis draws ln(v) and labels the ticks with v
    let tf = move |v: f64| if axis.log { if v > 0. { v.ln() } else { f64::NAN } } else { v };
    let all = lines.iter().flat_map(|l| l.values.iter()).chain(dots.iter().flat_map(|d| d.0.iter())).copied().filter(|v| v.is_finite() && (!axis.log || *v > 0.));
    let (lo, hi) = all.fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
    if lo > hi {
        return view().child(ui::caption("Nothing to draw yet."));
    }
    let ticks: Vec<f64> = if axis.log { log_ticks(lo, hi) } else if axis.zero { nice_ticks(lo.min(0.), hi.max(1.)) } else { nice_ticks(lo, hi) };
    let (d0, d1) = if axis.log { (lo.min(ticks[0]).ln(), hi.max(*ticks.last().unwrap_or(&hi)).ln()) } else { (ticks[0], *ticks.last().unwrap_or(&1.)) };
    let wanted: Vec<usize> = if !axis.ticks.is_empty() { axis.ticks.clone() } else if n < 2 { vec![0] } else {
        let m = n - 1;
        let mut v: Vec<usize> = vec![0, m / 4, m / 2, 3 * m / 4, m];
        v.dedup();
        v
    };
    let room = label_room(&labels);
    let dots_color = dots.as_ref().map(|d| d.2);
    let specs: Vec<(AdaptiveColor, f32, bool)> = lines.iter().map(|l| (l.color, l.width, l.fill)).collect();
    let mut cols: Vec<(SharedString, Vec<f64>)> = lines.iter().enumerate()
        .map(|(k, l)| (format!("l{k}").into(), l.values.iter().map(|v| tf(*v)).collect())).collect();
    if let Some((v, r, _)) = &dots {
        cols.push(("dv".into(), v.iter().map(|v| tf(*v)).collect()));
        cols.push(("dr".into(), r.clone()));
    }
    let label_class = format!("text-{} text-muted-foreground", crate::zoom::class_px(11.));
    let format = axis.format;
    let log = axis.log;
    let curve = if axis.straight { Curve::Linear } else { Curve::Natural };
    let hovered = signal(None::<u32>);
    let accessibility = accessibility.to_owned();
    let draw = move |w: f32| -> AnyElement {
    let shown: Vec<f64> = fit(&wanted, n, w, room, false).into_iter().map(|i| i as f64).collect();
    let labels = labels.clone();
    let mut chart = plot()
        .data(Rows::from_columns(n, cols.clone()))
        .y(RowAccessor::key("l0"))
        .y_scale(Scale::Linear { domain: Some([d0, d1]), reverse: false })
        .accessibility_label(accessibility.clone())
        .w_full()
        .h(px(h))
        .stroke_width(px(2.0))
        .cross_line_class("w-px bg-primary/40")
        .dot_class("size-2 rounded-full bg-primary border-2 border-card")
        .on_hover_change(move |i: &Option<u32>| hovered.set(*i))
        .child(grid().y(ticks.iter().map(|t| tf(*t)).collect::<Vec<_>>()).stroke_color(theme().border).stroke_width(px(1.0)))
        .child(plot_axis().placement(AxisPlacement::Left).label_placement(AxisLabelPlacement::Outside)
            .tick_values(ticks.iter().map(|t| tf(*t)).collect::<Vec<_>>())
            .format(TickFormat::from_fn(move |v, _| format(if log { v.exp() } else { v }).into())).label_class(label_class.clone()))
        .child(plot_axis().placement(AxisPlacement::Bottom).label_placement(AxisLabelPlacement::Outside)
            .tick_values(shown).format(TickFormat::from_fn(move |v, _| labels.get(v.round() as usize).cloned().unwrap_or_default().into()))
            .label_class(label_class.clone()));
    for (k, (color, width, fill)) in specs.iter().enumerate() {
        let key = format!("l{k}");
        if *fill {
            chart = chart.child(area().y1(RowAccessor::key(key.clone())).curve(curve).fill_color(color.opacity(0.14)));
        }
        chart = chart.child(line().y(RowAccessor::key(key)).curve(curve).stroke_color(*color).stroke_width(px(*width)));
    }
    if let Some(c) = dots_color {
        chart = chart.child(dot().value(RowAccessor::key("dv")).r(DotRadius::Row(RowAccessor::key("dr"))).fill_color(c.opacity(0.75)));
    }
    chart.into_element()
    };
    view()
        .gap(px(6.0))
        .child(ui::caption(move || -> SharedString { readout(hovered.get().map(|i| i as usize).unwrap_or(n - 1)).into() }).tabular_nums()
            // the phone wraps a long one rather than cut it
            .when(crate::shell::compact(), |t| t.number_of_lines(3u32)))
        .child(view().pl(px(44.0)).pb(px(22.0)).child(measured(draw)))
}

/// Ticks for a log axis: 1, 2, 5 × 10^k inside [lo, hi], at most ~6.
fn log_ticks(lo: f64, hi: f64) -> Vec<f64> {
    let mut out = Vec::new();
    let mut k = lo.log10().floor() as i32;
    while 10f64.powi(k) <= hi * 1.0001 {
        for m in [1., 2., 5.] {
            let v = m * 10f64.powi(k);
            if v >= lo * 0.9999 && v <= hi * 1.0001 {
                out.push(v);
            }
        }
        k += 1;
    }
    // a narrow range: every step of the decade, so the axis has a scale
    if out.len() < 3 {
        out = (lo.log10().floor() as i32..=hi.log10().ceil() as i32)
            .flat_map(|k| (1..10).map(move |m| m as f64 * 10f64.powi(k)))
            .filter(|v| *v >= lo * 0.9999 && *v <= hi * 1.0001)
            .collect();
        while out.len() > 6 {
            out = out.iter().step_by(2).copied().collect();
        }
    }
    if out.len() > 6 {
        out.retain(|v| (v.log10().fract().abs() < 1e-9) || (1. - v.log10().fract()).abs() < 1e-9);
    }
    if out.is_empty() {
        out = vec![lo, hi];
    }
    out
}

/// One line over time: `labels` under it (the ends and three between),
/// `readout(i)` above for the hovered point (the last when none). `zero`
/// keeps 0 on the axis.
pub fn line_chart(labels: Vec<String>, values: Vec<f64>, h: f32, zero: bool, color: AdaptiveColor, accessibility: &str,
                  readout: impl Fn(usize) -> String + 'static) -> View {
    lines(labels, vec![Line::new(values, color)], None, h, Axis { zero, ..Axis::default() }, accessibility, readout)
}
