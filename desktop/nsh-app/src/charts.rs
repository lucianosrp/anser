//! Charts the pages share, drawn with NSH's plot.

use nsh_base::{
    plot::{AxisLabelPlacement, AxisPlacement, BandScale, BarCornerRadii, Curve, Scale, TickFormat, bar, grid, line, plot, plot_axis},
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
    let rows = Rows::from_columns(n, series.iter().map(|(k, v, _)| ((*k).into(), v.clone())).collect::<Vec<_>>());
    let mut band = BandScale::default();
    band.padding_inner = Percentage(0.3);
    band.padding_outer = Percentage(0.15);
    band.max_band_width = Some(px(36.0));
    let mut top = BarCornerRadii::default();
    top.top_left = px(3.0);
    top.top_right = px(3.0);
    // every band labelled, or only the ends when there are too many
    let shown: Vec<f64> = if n <= 24 { (0..n).map(|i| i as f64).collect() } else { vec![0., (n - 1) as f64] };
    let label_class = format!("text-{} text-muted-foreground", crate::zoom::class_px(11.));
    let hovered = signal(None::<u32>);
    let mut chart = plot()
        .data(rows)
        .x_scale(Scale::Band(band))
        .y_scale(Scale::Linear { domain: Some([ticks[0], *ticks.last().unwrap_or(&1.)]), reverse: false })
        .accessibility_label(accessibility.to_owned())
        .w_full()
        .h(px(h))
        .on_hover_change(move |i: &Option<u32>| hovered.set(*i))
        .child(grid().y(ticks.clone()).stroke_color(theme().border).stroke_width(px(1.0)))
        .when_some(line, |p, v| p.child(grid().y(vec![v]).stroke_color(theme().foreground.opacity(0.6)).stroke_width(px(1.5))))
        // the labels sit outside the plot (the wrapper's padding): they never cover a bar
        .child(plot_axis().placement(AxisPlacement::Left).label_placement(AxisLabelPlacement::Outside)
            .tick_values(ticks).format(TickFormat::from_fn(|v, _| fmt::compact(v).into())).label_class(label_class.clone()))
        .child(plot_axis().placement(AxisPlacement::Bottom).label_placement(AxisLabelPlacement::Outside)
            .tick_values(shown).format(TickFormat::from_fn(move |v, _| labels.get(v as usize).cloned().unwrap_or_default().into()))
            .label_class(label_class));
    let last = series.len() - 1;
    for (k, (key, _, color)) in series.iter().enumerate() {
        let mut b = bar().value(RowAccessor::key(*key)).stack("s").fill_color(*color);
        if k == last {
            b = b.corner_radii(top);
        }
        chart = chart.child(b);
    }
    view()
        .gap(px(6.0))
        .child(ui::caption(move || -> SharedString { readout(hovered.get().map(|i| i as usize)).into() }).tabular_nums())
        .child(view().pl(px(40.0)).pb(px(22.0)).child(chart))
}


/// One line over time: `labels` under it (the ends and a few between),
/// the value axis on the left, `readout(i)` above for the hovered point (the
/// last when none). `zero` keeps 0 on the axis.
pub fn line_chart(labels: Vec<String>, values: Vec<f64>, h: f32, zero: bool, color: AdaptiveColor, accessibility: &str,
                  readout: impl Fn(usize) -> String + 'static) -> View {
    let n = values.len();
    if n == 0 {
        return view().child(ui::caption("Nothing to draw yet."));
    }
    let (lo, hi) = values.iter().fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    let ticks = if zero { nice_ticks(lo.min(0.), hi.max(1.)) } else { nice_ticks(lo, hi) };
    // the ends and three between
    let shown: Vec<f64> = if n < 2 { vec![0.] } else {
        let m = n - 1;
        let mut v: Vec<usize> = vec![0, m / 4, m / 2, 3 * m / 4, m];
        v.dedup();
        v.into_iter().map(|i| i as f64).collect()
    };
    let label_class = format!("text-{} text-muted-foreground", crate::zoom::class_px(11.));
    let hovered = signal(None::<u32>);
    let chart = plot()
        .data(Rows::from_columns(n, [("v".into(), values)]))
        .y(RowAccessor::key("v"))
        .y_scale(Scale::Linear { domain: Some([ticks[0], *ticks.last().unwrap_or(&1.)]), reverse: false })
        .accessibility_label(accessibility.to_owned())
        .w_full()
        .h(px(h))
        .stroke_width(px(2.0))
        .cross_line_class("w-px bg-primary/40")
        .dot_class("size-2 rounded-full bg-primary border-2 border-card")
        .on_hover_change(move |i: &Option<u32>| hovered.set(*i))
        .child(grid().y(ticks.clone()).stroke_color(theme().border).stroke_width(px(1.0)))
        .child(plot_axis().placement(AxisPlacement::Left).label_placement(AxisLabelPlacement::Outside)
            .tick_values(ticks).format(TickFormat::from_fn(|v, _| fmt::compact(v).into())).label_class(label_class.clone()))
        .child(plot_axis().placement(AxisPlacement::Bottom).label_placement(AxisLabelPlacement::Outside)
            .tick_values(shown).format(TickFormat::from_fn(move |v, _| labels.get(v.round() as usize).cloned().unwrap_or_default().into()))
            .label_class(label_class))
        .child(line().curve(Curve::Natural).stroke_color(color));
    view()
        .gap(px(6.0))
        .child(ui::caption(move || -> SharedString { readout(hovered.get().map(|i| i as usize).unwrap_or(n - 1)).into() }).tabular_nums())
        .child(view().pl(px(40.0)).pb(px(22.0)).child(chart))
}
