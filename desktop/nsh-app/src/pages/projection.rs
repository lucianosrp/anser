//! Net worth projection, as desktop/app/src/pages/projection.rs: where
//! today's money and today's habits lead in five years, with a choice of how
//! investments grow. Shown on the Overview.
//!
//! Model, monthly: savings = average income - spending of the last 6
//! completed months; of that, the average monthly investing moves into the
//! invested pool (funds, broker, crypto), which grows at the chosen rate; the
//! rest stays as cash at 0%. Every assumption is printed under the chart.

use crate::zoom::px;
use finance_core::Bundle;
use nsh_base::{
    plot::{AxisLabelPlacement, AxisPlacement, Curve, Scale, TickFormat, area, grid, line, plot, plot_axis},
    theme,
};
use nsh_core::{
    element::{RowAccessor, Rows},
    prelude::*,
};

use crate::fmt;
use crate::ui::{self, Tile, sp};

const MONTHS: usize = 60;
/// A long-run equity assumption, below the historical ~7-9%.
const CONSERVATIVE_PCT: f64 = 6.;
/// Your own annualized return is clamped to this band before projecting.
const HISTORY_CLAMP: (f64, f64) = (-5., 12.);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Growth {
    None,
    #[default]
    Conservative,
    History,
}

/// (projected totals, savings-only totals), month 0 = today.
fn simulate(cash: f64, pool: f64, save: f64, invest: f64, annual_pct: f64) -> (Vec<f64>, Vec<f64>) {
    let pools = finance_core::jkb::grow(pool, invest, annual_pct, MONTHS);
    let projected = pools.iter().enumerate().map(|(m, p)| cash + (save - invest) * m as f64 + p).collect();
    let flat = (0..=MONTHS).map(|m| cash + pool + save * m as f64).collect();
    (projected, flat)
}

/// Today's cash and invested pool, and the last 6 completed months'
/// average saving and investing.
pub struct Pace {
    pub cash: f64,
    pub pool: f64,
    pub save: f64,
    pub invest: f64,
    /// the average month's spending (the buffer a cash reserve is sized in)
    pub spend: f64,
}

pub fn pace(b: &Bundle) -> Pace {
    let nw = |k: &str| b.f64(&["net_worth", k]).unwrap_or(0.);
    let (cash, pool) = (nw("banks_hkd") + nw("receivables_hkd"), nw("investments_hkd") + nw("crypto_hkd"));
    let done = super::overview::completed_trend(b);
    let last6: Vec<_> = done.iter().rev().take(6).collect();
    let k = last6.len().max(1) as f64;
    let g = |m: &serde_json::Value, key: &str| m.get(key).and_then(|v| v.as_f64()).unwrap_or(0.);
    let avg = |f: &dyn Fn(&serde_json::Value) -> f64| last6.iter().map(|m| f(m)).sum::<f64>() / k;
    Pace {
        cash,
        pool,
        save: avg(&|m| g(m, "income") - g(m, "spend")),
        invest: avg(&|m| g(m, "invested") + g(m, "invested_crypto")).max(0.),
        spend: avg(&|m| g(m, "spend")),
    }
}

/// Round ticks (1, 2 or 5 × 10ⁿ apart) covering `lo..hi`.
pub fn nice_ticks(lo: f64, hi: f64) -> Vec<f64> {
    if !(hi > lo) {
        return vec![lo.min(0.), hi.max(lo + 1.)];
    }
    let raw = (hi - lo) / 3.;
    let mag = 10f64.powf(raw.log10().floor());
    let step = [1., 2., 5., 10.].into_iter().map(|m| m * mag).find(|s| *s >= raw).unwrap_or(10. * mag);
    let mut out = vec![];
    let mut t = (lo / step).floor() * step;
    while t < hi + step * 0.999 {
        out.push(t);
        t += step;
    }
    out
}

pub fn render(b: &Bundle, growth: Signal<Growth>) -> View {
    let mode = growth.get();
    let Pace { cash, pool, save, invest, .. } = pace(b);
    let history = b.f64(&["investments", "totals", "irr_pct"]);
    let rate = match mode {
        Growth::None => 0.,
        Growth::Conservative => CONSERVATIVE_PCT,
        Growth::History => history.unwrap_or(0.).clamp(HISTORY_CLAMP.0, HISTORY_CLAMP.1),
    };
    let (proj, flat) = simulate(cash, pool, save, invest, rate);

    let now = crate::store::today();
    let label_at = |m: usize| {
        use chrono::Datelike;
        let total = now.year() * 12 + now.month0() as i32 + m as i32;
        fmt::month_label(&format!("{:04}-{:02}", total / 12, total % 12 + 1))
    };

    // milestones
    let growth_part = |m: usize| proj[m] - flat[m];
    let next_million = ((proj[0] / 1e6).floor() + 1.) * 1e6;
    let cross = proj.iter().position(|v| *v >= next_million);
    let tile = |label: &str, m: usize| {
        let sub = if rate != 0. { format!("{} from growth", fmt::signed_money(growth_part(m))) } else { "savings only".into() };
        Tile::new(label.to_owned(), fmt::money(proj[m])).sub(sub).render()
    };
    let tiles = view().flex_row().flex_wrap().gap(px(sp::GRID))
        .child(tile("In 1 year", 12))
        .child(tile("In 3 years", 36))
        .child(tile("In 5 years", 60))
        .child(Tile::new(format!("Next {}", fmt::compact(next_million)), cross.map(|m| label_at(m)).unwrap_or("beyond 5 years".into()))
            .sub(cross.map(|m| format!("in {m} months")).unwrap_or_default())
            .render());

    // the growth choice
    let seg = |label: String, g: Growth| {
        let on = mode == g;
        view()
            .px(px(9.0))
            .py(px(3.0))
            .rounded(crate::ui::r(5.0))
            .cursor(Cursor::Pointer)
            .bg(if on { theme().card } else { theme().card.opacity(0.0) })
            .on_press(move |_: &PressEvent| growth.set(g))
            .child(text(label).text_size(px(ui::ts::CAPTION)).number_of_lines(1u32)
                .text_color(if on { theme().foreground } else { theme().muted_foreground }))
    };
    let hist_label = match history {
        Some(h) if h.clamp(HISTORY_CLAMP.0, HISTORY_CLAMP.1) != h => format!("Your history {:.0}% → {:.0}%", h, h.clamp(HISTORY_CLAMP.0, HISTORY_CLAMP.1)),
        Some(h) => format!("Your history {h:.1}%"),
        None => "Your history —".into(),
    };
    let toggle = view().flex_row().flex_wrap().p(px(2.0)).gap(px(2.0)).rounded(crate::ui::r(7.0)).border_1().border_color(theme().border)
        .child(seg("Savings only".into(), Growth::None))
        .child(seg(format!("{CONSERVATIVE_PCT:.0}% a year"), Growth::Conservative))
        .child(seg(hist_label, Growth::History));

    // the chart: every third month, projected over savings only
    let picks: Vec<usize> = (0..=MONTHS).step_by(3).collect();
    let labels: Vec<String> = picks.iter().map(|m| label_at(*m)).collect();
    let rows = Rows::from_columns(picks.len(), [
        ("p".into(), picks.iter().map(|m| proj[*m]).collect()),
        ("f".into(), picks.iter().map(|m| flat[*m]).collect()),
    ]);
    let (lo, hi) = proj.iter().chain(&flat).fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    let ticks = nice_ticks(lo.min(0.), hi);
    let hovered = signal(None::<u32>);
    let readout = {
        let labels = labels.clone();
        let (pv, fv): (Vec<f64>, Vec<f64>) = picks.iter().map(|m| (proj[*m], flat[*m])).unzip();
        move || match hovered.get() {
            Some(i) => {
                let i = i as usize;
                format!("{} · projected {} · savings only {}", labels.get(i).cloned().unwrap_or_default(),
                    fmt::money(pv.get(i).copied().unwrap_or(0.)), fmt::money(fv.get(i).copied().unwrap_or(0.)))
            }
            None => String::new(),
        }
    };
    let x_ticks: Vec<String> = { let n = labels.len() - 1; [0, n / 4, n / 2, 3 * n / 4, n].iter().map(|i| labels[*i].clone()).collect() };
    let chart = plot()
        .data(rows)
        .y_scale(Scale::Linear { domain: Some([ticks[0], *ticks.last().unwrap_or(&1.)]), reverse: false })
        .accessibility_label("Projected net worth, next five years")
        .w_full()
        .h(px(180.0))
        .stroke_width(px(2.0))
        .cross_line_class("w-px bg-primary/40")
        .dot_class("size-2 rounded-full bg-primary border-2 border-card")
        .on_hover_change(move |i: &Option<u32>| hovered.set(*i))
        .child(grid().y(ticks.clone()).stroke_color(theme().border).stroke_width(px(1.0)))
        .child(plot_axis().placement(AxisPlacement::Left).label_placement(AxisLabelPlacement::Inside)
            .tick_values(ticks).format(TickFormat::from_fn(|v, _| fmt::compact(v).into())).label_class(format!("text-{} text-muted-foreground", crate::zoom::class_px(11.))))
        .child(area().y1(RowAccessor::key("p")).curve(Curve::Natural).background_class("bg-linear-to-b from-primary/25 to-primary/0"))
        .child(line().y(RowAccessor::key("f")).curve(Curve::Natural).stroke_color(theme().muted_foreground.opacity(0.8)))
        .child(line().y(RowAccessor::key("p")).curve(Curve::Natural).stroke_color(theme().primary));

    let assumptions = format!(
        "Starts from {} today ({} cash, {} invested). Each month: saves {} and invests {} of it (6-month averages); cash earns 0%; invested grows {}.",
        fmt::money(proj[0]), fmt::compact(cash), fmt::compact(pool), fmt::money(save), fmt::money(invest),
        if rate == 0. { "0%".to_string() } else { format!("{rate:.1}% a year") },
    );

    view()
        .gap(px(sp::GRID))
        .child(
            view().flex_row().flex_wrap().justify_between().items_center().gap(px(8.0))
                .child(ui::section_info("Projection", "net worth over the next five years",
                    "A simple model, not a forecast: today's balances plus your recent average saving and investing, with the invested part growing at the rate you pick. It ignores new costs (like rent that has not started yet), pay changes and market swings. 'Your history' is your annualized money-weighted return, clamped to −5…12% so a short, lucky stretch does not compound for five years."))
                .child(toggle),
        )
        .child(tiles)
        .child(
            ui::card().gap(px(8.0))
                .child(view().flex_row().justify_between().items_center().gap(px(12.0))
                    .child(view().flex_row().gap(px(sp::M))
                        .child(ui::legend(theme().primary, "Projected"))
                        .child(ui::legend(theme().muted_foreground, "Savings only")))
                    .child(ui::caption(readout).tabular_nums()))
                .child(chart)
                .child(view().flex_row().justify_between().pl(px(32.0)).children(x_ticks.into_iter().map(|t| ui::caption(t))))
                .child(ui::caption_wrap(assumptions).tabular_nums()),
        )
}

#[cfg(test)]
mod tests {
    use super::{nice_ticks, simulate};

    #[test]
    fn zero_growth_is_savings_only() {
        let (p, f) = simulate(100., 50., 10., 4., 0.);
        assert!((p[60] - f[60]).abs() < 1e-6);
        assert!((p[60] - (150. + 600.)).abs() < 1e-6);
    }

    #[test]
    fn growth_adds_on_top() {
        let (p, f) = simulate(0., 1000., 0., 0., 12.);
        assert!((p[12] - 1120.).abs() < 1e-6);
        assert!((f[12] - 1000.).abs() < 1e-9);
    }

    #[test]
    fn ticks_are_round_and_cover_the_range() {
        assert_eq!(nice_ticks(16_000., 42_000.), vec![10_000., 20_000., 30_000., 40_000., 50_000.]);
        assert_eq!(nice_ticks(0., 1.0), vec![0.0, 0.5, 1.0]);
    }
}
