//! The travel map: country outlines from the bundled Natural Earth data
//! (`finance_core::geo`), drawn on an NSH canvas in theme colors. No
//! tiles, no network.
//!
//! Miller projection, fitted to what the map shows (a trip's stops and
//! home, or every trip). Visited countries are tinted with the accent by
//! days spent there; routes are arcs bowed toward the pole, dashed when a
//! leg is inferred; stops are dots sized by spend. Labels are placed clear
//! of every dot and of each other; hovering a stop draws its readout beside
//! it. The canvas draws again when its size, the theme or the hovered stop
//! changes.

use finance_core::geo::{self, LonLat};
use nsh_core::canvas::CanvasTextBaseline;
use nsh_core::color::Hsla;
use nsh_core::element::Painter;
use nsh_core::prelude::*;
use nsh_base::theme;

use crate::ui;

pub struct Arc {
    pub from: LonLat,
    pub to: LonLat,
    pub dashed: bool,
    /// 0..1: how much it stands out (the overview draws every trip faintly)
    pub weight: f32,
}

pub struct Dot {
    pub at: LonLat,
    /// 0..1 of the biggest spend on the map
    pub size: f32,
    /// drawn next to the dot (None: only on hover)
    pub label: Option<String>,
    /// hover readout: title, then lines
    pub tip: Vec<String>,
    /// placed by neighbouring rows only: a hollow dot
    pub inferred: bool,
}

pub struct Map {
    pub home: Option<(LonLat, String)>,
    /// ISO country -> 0..1 tint
    pub tint: Vec<(String, f32)>,
    pub arcs: Vec<Arc>,
    pub dots: Vec<Dot>,
}

const FONT: f32 = 11.;

fn font() -> String {
    format!("{}px system-ui", FONT * crate::zoom::get())
}

fn text_w(s: &str) -> f32 {
    f32::from(nsh_core::element::measure_text(&font(), s))
}

/// The map, `h` points tall, as wide as its parent.
pub fn render(m: Map, h: f32) -> View {
    let size = signal((0f32, 0f32));
    let hover = signal(None::<usize>);
    let m = std::rc::Rc::new(m);
    let (m2, m3) = (m.clone(), m.clone());
    view().w_full().h(crate::zoom::px(h)).relative()
        .on_layout(move |b: &Bounds<Points>| {
            let s = (f32::from(b.size.width), f32::from(b.size.height));
            if size.get_untracked() != s {
                size.set(s);
            }
        })
        .on_mouse_move(move |e: &MouseEvent| {
            let (w, h) = size.get_untracked();
            let hit = hit(&m2, w, h, (f32::from(e.position.x), f32::from(e.position.y)));
            if hover.get_untracked() != hit {
                hover.set(hit);
            }
        })
        .on_mouse_leave(move |_: &MouseEvent| hover.set(None))
        .child(canvas(move || {
            let (w, h) = size.get();
            paint(&m3, w, h, hover.get())
        }).absolute().inset_0())
}

/// Miller cylindrical: (x, y) in radians-ish units, y up.
fn project(p: LonLat) -> (f32, f32) {
    let lat = p.lat.clamp(-80., 84.).to_radians();
    (p.lon.to_radians(), 1.25 * (std::f32::consts::FRAC_PI_4 + 0.4 * lat).tan().ln())
}

/// The visible window in projected units: the points' box, padded, grown
/// to the canvas's aspect ratio. (left, top, points per unit)
fn fit(points: &[LonLat], w: f32, h: f32) -> (f32, f32, f32) {
    let pts: Vec<(f32, f32)> = points.iter().map(|p| project(*p)).collect();
    let (mut x0, mut y0, mut x1, mut y1) = pts.iter().fold((f32::MAX, f32::MAX, f32::MIN, f32::MIN), |(a, b, c, d), (x, y)| {
        (a.min(*x), b.min(*y), c.max(*x), d.max(*y))
    });
    if pts.is_empty() {
        (x0, y0, x1, y1) = (-3.1, -1.0, 3.1, 1.9);
    }
    // never closer than about 3° across: a day in Macau still shows the coast
    let min_span = 0.035;
    let (cx, cy) = ((x0 + x1) / 2., (y0 + y1) / 2.);
    let (mut sw, mut sh) = ((x1 - x0).max(min_span) * 1.35 + 0.03, (y1 - y0).max(min_span * 0.6) * 1.35 + 0.05);
    let aspect = w / h.max(1.);
    if sw / sh > aspect { sh = sw / aspect } else { sw = sh * aspect }
    (cx - sw / 2., cy + sh / 2., w / sw)
}

/// Map coordinates to canvas points.
struct Frame {
    left: f32,
    top: f32,
    scale: f32,
}

impl Frame {
    fn of(m: &Map, w: f32, h: f32) -> Frame {
        let mut pts: Vec<LonLat> = m.dots.iter().map(|d| d.at).collect();
        pts.extend(m.home.as_ref().map(|(at, _)| *at));
        let (left, top, scale) = fit(&pts, w, h);
        Frame { left, top, scale }
    }

    fn at(&self, ll: LonLat) -> (f32, f32) {
        let (x, y) = project(ll);
        ((x - self.left) * self.scale, (self.top - y) * self.scale)
    }
}

fn radius(d: &Dot) -> f32 {
    (3. + 8. * d.size.clamp(0., 1.).sqrt()) * crate::zoom::get()
}

/// The stop under the pointer, if any.
fn hit(m: &Map, w: f32, h: f32, (mx, my): (f32, f32)) -> Option<usize> {
    if w < 10. || h < 10. {
        return None;
    }
    let f = Frame::of(m, w, h);
    m.dots.iter().enumerate()
        .map(|(i, d)| {
            let (x, y) = f.at(d.at);
            (i, (x - mx).hypot(y - my) - radius(d))
        })
        .filter(|(_, dist)| *dist <= 5.)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// `a` mixed toward `b` by `t`.
fn blend(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b) = (a.to_rgb(), b.to_rgb());
    let mix = |x: f32, y: f32| x + (y - x) * t;
    nsh_core::color::Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: mix(a.a, b.a).max(a.a) }.into()
}

fn circle(p: Painter, (x, y): (f32, f32), r: f32) -> Painter {
    p.begin_path().arc(x, y, r, Radians(0.), Radians(std::f32::consts::TAU))
}

fn paint(m: &Map, w: f32, h: f32, hover: Option<usize>) -> Painter {
    let mut p = Painter::new();
    if w < 10. || h < 10. {
        return p;
    }
    let t = theme();
    let (fg, muted, accent, bg, pop, pop_border) = (ui::hsla(t.foreground), ui::hsla(t.muted_foreground), ui::hsla(t.primary),
        ui::hsla(t.secondary), ui::hsla(t.popover), ui::hsla(t.border));
    let dark = ui::is_dark();
    let land = blend(bg, fg, if dark { 0.09 } else { 0.08 });
    let border = blend(bg, fg, if dark { 0.22 } else { 0.25 });
    let f = Frame::of(m, w, h);
    let (right, bottom) = (f.left + w / f.scale, f.top - h / f.scale);
    let z = crate::zoom::get();

    // land, tinted where you went, then the borders over both
    p = p.save().begin_path().rect(Bounds::new(point(px(0.), px(0.)), size(px(w), px(h)))).clip();
    let mut outlines = Vec::new();
    for c in geo::countries() {
        let (bx0, by0) = project(LonLat { lon: c.bbox.0, lat: c.bbox.1 });
        let (bx1, by1) = project(LonLat { lon: c.bbox.2, lat: c.bbox.3 });
        if bx1 < f.left || bx0 > right || by1 < bottom || by0 > f.top {
            continue;
        }
        p = p.begin_path();
        for ring in &c.rings {
            for (i, ll) in ring.iter().enumerate() {
                let (x, y) = f.at(*ll);
                p = if i == 0 { p.move_to(x, y) } else { p.line_to(x, y) };
            }
            p = p.close_path();
        }
        let tint = m.tint.iter().find(|(cc, _)| *cc == c.iso).map(|(_, v)| *v);
        p = p.fill_color(match tint {
            Some(v) => blend(land, accent, 0.25 + 0.6 * v.clamp(0., 1.)),
            None => land,
        }).fill();
        outlines.push(c);
    }
    p = p.begin_path();
    for c in outlines {
        for ring in &c.rings {
            for (i, ll) in ring.iter().enumerate() {
                let (x, y) = f.at(*ll);
                p = if i == 0 { p.move_to(x, y) } else { p.line_to(x, y) };
            }
            p = p.close_path();
        }
    }
    p = p.stroke_color(border).line_width(0.6 * z).stroke();

    // routes: arcs bowed toward the pole, like great circles on a flat map
    for a in &m.arcs {
        let (s, e) = (f.at(a.from), f.at(a.to));
        let (dx, dy) = (e.0 - s.0, e.1 - s.1);
        let len = dx.hypot(dy);
        if len < 2. {
            continue;
        }
        let (mut nx, mut ny) = (-dy / len, dx / len);
        if ny > 0. {
            (nx, ny) = (-nx, -ny);
        }
        let bow = len * 0.2;
        let ctrl = (s.0 + dx / 2. + nx * bow, s.1 + dy / 2. + ny * bow);
        let dash = [px(4. * z), px(3. * z)];
        p = p.line_dash(if a.dashed { &dash } else { &[] })
            .begin_path().move_to(s.0, s.1)
            .quadratic_curve_to(point(px(ctrl.0), px(ctrl.1)), point(px(e.0), px(e.1)))
            .stroke_color(accent.opacity(0.35 + 0.6 * a.weight)).line_width((1.0 + 0.8 * a.weight) * z).stroke();
    }
    p = p.line_dash(&[]);

    // stops, biggest under smallest
    let mut order: Vec<usize> = (0..m.dots.len()).collect();
    order.sort_by(|a, b| m.dots[*b].size.total_cmp(&m.dots[*a].size));
    for &i in &order {
        let d = &m.dots[i];
        let c = f.at(d.at);
        p = if d.inferred {
            circle(p, c, radius(d)).fill_color(bg).fill().stroke_color(accent).line_width(1.5 * z).stroke()
        } else {
            circle(p, c, radius(d)).fill_color(accent.opacity(0.9)).fill().stroke_color(bg).line_width(z).stroke()
        };
    }
    // home: a ring with a dot, in the text color
    if let Some((at, _)) = &m.home {
        let c = f.at(*at);
        p = circle(p, c, 5. * z).fill_color(bg).fill().stroke_color(fg).line_width(2. * z).stroke();
        p = circle(p, c, 2. * z).fill_color(fg).fill();
    }

    // labels: home first, then the biggest stops, wherever they fit
    let lh = (FONT + 3.) * z;
    let gap = 4. * z;
    let mut dots: Vec<Rect> = m.dots.iter().map(|d| { let (x, y) = f.at(d.at); Rect::around(x, y, radius(d) + 2. * z) }).collect();
    let mut texts: Vec<(Option<usize>, &str)> = Vec::new();
    let mut wants: Vec<Want> = Vec::new();
    if let Some((at, name)) = &m.home {
        let (x, y) = f.at(*at);
        dots.push(Rect::around(x, y, 8. * z));
        texts.push((None, name.as_str()));
        wants.push(Want { x, y, r: 7. * z, w: text_w(name), h: lh });
    }
    for &i in &order {
        let Some(l) = &m.dots[i].label else { continue };
        if texts.iter().any(|(_, s)| *s == l.as_str()) {
            continue;
        }
        let (x, y) = f.at(m.dots[i].at);
        texts.push((Some(i), l.as_str()));
        wants.push(Want { x, y, r: radius(&m.dots[i]), w: text_w(l), h: lh });
    }
    let spots = place_labels(&wants, &dots, (w, h), gap);
    let mut of_dot = vec![None; m.dots.len()];
    p = p.font(&font()).text_baseline(CanvasTextBaseline::Top);
    for ((dot, s), spot) in texts.into_iter().zip(spots) {
        let Some(spot) = spot else { continue };
        if let Some(i) = dot {
            of_dot[i] = Some(spot);
        }
        p = p.fill_color(if dot.is_none() { fg } else { muted }).fill_text(s, spot.x, spot.y + 1.5 * z);
    }

    // the hovered stop: a ring, and its readout beside it and its label
    if let Some(d) = hover.and_then(|i| m.dots.get(i).map(|d| (i, d))) {
        let (i, d) = d;
        let c = f.at(d.at);
        let ring = radius(d) + 2. * z;
        p = circle(p, c, ring).stroke_color(fg).line_width(1.5 * z).stroke();
        let row = (FONT + 5.) * z;
        let bw = d.tip.iter().map(|l| text_w(l)).fold(0., f32::max) + 16. * z;
        let bh = d.tip.len() as f32 * row + 10. * z;
        let mut clear = Rect::around(c.0, c.1, ring + 1.5 * z);
        if let Some(l) = of_dot[i] {
            clear = clear.union(&l);
        }
        let tip = place_tip(clear, (bw, bh), (w, h), 8. * z, 2. * z);
        p = p.begin_path().round_rect(Bounds::new(point(px(tip.x), px(tip.y)), size(px(bw), px(bh))), px(6. * z))
            .fill_color(pop).fill().stroke_color(pop_border).line_width(z).stroke();
        for (k, l) in d.tip.iter().enumerate() {
            p = p.fill_color(if k == 0 { fg } else { muted }).fill_text(l, tip.x + 8. * z, tip.y + 5. * z + k as f32 * row);
        }
    }
    p.restore()
}

/// A box in points from the map's top left corner.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Rect {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
}

impl Rect {
    fn around(x: f32, y: f32, r: f32) -> Rect {
        Rect { x: x - r, y: y - r, w: 2. * r, h: 2. * r }
    }

    /// Touching edges don't count.
    fn overlaps(&self, o: &Rect) -> bool {
        self.x < o.x + o.w && o.x < self.x + self.w && self.y < o.y + o.h && o.y < self.y + self.h
    }

    fn inside(&self, (w, h): (f32, f32)) -> bool {
        self.x >= 0. && self.y >= 0. && self.x + self.w <= w && self.y + self.h <= h
    }

    fn union(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect { x, y, w: (self.x + self.w).max(o.x + o.w) - x, h: (self.y + self.h).max(o.y + o.h) - y }
    }
}

/// A label to place: its dot (centre, radius) and the text's size.
struct Want {
    x: f32,
    y: f32,
    r: f32,
    w: f32,
    h: f32,
}

/// Each label's box, first come first served: right of its dot, else left,
/// above, below, the first inside the map that touches no dot and no label
/// placed before it. None: nowhere fits (the name is still in the hover).
fn place_labels(wants: &[Want], dots: &[Rect], area: (f32, f32), gap: f32) -> Vec<Option<Rect>> {
    let mut taken: Vec<Rect> = Vec::new();
    wants.iter().map(|l| {
        let mid_y = l.y - l.h / 2.;
        let spots = [
            Rect { x: l.x + l.r + gap, y: mid_y, w: l.w, h: l.h },
            Rect { x: l.x - l.r - gap - l.w, y: mid_y, w: l.w, h: l.h },
            Rect { x: l.x - l.w / 2., y: l.y - l.r - gap / 2. - l.h, w: l.w, h: l.h },
            Rect { x: l.x - l.w / 2., y: l.y + l.r + gap / 2., w: l.w, h: l.h },
        ];
        let spot = spots.into_iter().find(|s| s.inside(area) && !dots.iter().any(|d| d.overlaps(s)) && !taken.iter().any(|t| t.overlaps(s)))?;
        taken.push(spot);
        Some(spot)
    }).collect()
}

/// Where the readout (width, height) goes: right of `clear`, else left,
/// below, above, the first that fits once slid along that side; nothing
/// fits (a tiny map): the right side, clamped in.
fn place_tip(clear: Rect, (tw, th): (f32, f32), (w, h): (f32, f32), gap: f32, margin: f32) -> Rect {
    let slide = |v: f32, size: f32, room: f32| v.clamp(margin, (room - size - margin).max(margin));
    let (mid_x, mid_y) = (clear.x + clear.w / 2., clear.y + clear.h / 2.);
    let beside = slide(mid_y - th / 2., th, h);
    let over = slide(mid_x - tw / 2., tw, w);
    let spots = [
        Rect { x: clear.x + clear.w + gap, y: beside, w: tw, h: th },
        Rect { x: clear.x - gap - tw, y: beside, w: tw, h: th },
        Rect { x: over, y: clear.y + clear.h + gap, w: tw, h: th },
        Rect { x: over, y: clear.y - gap - th, w: tw, h: th },
    ];
    let inner = (w - margin, h - margin);
    spots.into_iter()
        .find(|s| s.x >= margin && s.y >= margin && s.inside(inner))
        .unwrap_or(Rect { x: slide(spots[0].x, tw, w), ..spots[0] })
}

#[cfg(test)]
mod tests {
    use super::{place_labels, place_tip, Rect, Want};

    const AREA: (f32, f32) = (400., 300.);

    fn want(x: f32, y: f32, w: f32) -> Want {
        Want { x, y, r: 5., w, h: 14. }
    }

    fn dots(ws: &[Want]) -> Vec<Rect> {
        ws.iter().map(|l| Rect::around(l.x, l.y, l.r)).collect()
    }

    #[test]
    fn labels_sit_beside_and_never_collide() {
        let ws = [want(100., 100., 40.)];
        assert_eq!(place_labels(&ws, &dots(&ws), AREA, 4.), vec![Some(Rect { x: 109., y: 93., w: 40., h: 14. })]);
        let ws = [want(390., 100., 40.)];
        let got = place_labels(&ws, &dots(&ws), AREA, 4.)[0].unwrap();
        assert_eq!(got.x + got.w, 381.);
        let ws = [want(220., 140., 40.), want(190., 150., 40.)];
        let got = place_labels(&ws, &dots(&ws), AREA, 4.);
        assert_eq!(got[1], Some(Rect { x: 141., y: 143., w: 40., h: 14. }));
        let wide = [want(30., 30., 80.)];
        assert_eq!(place_labels(&wide, &dots(&wide), (60., 60.), 4.), vec![None]);
    }

    #[test]
    fn the_readout_never_covers_its_stop() {
        let tip = (120., 60.);
        for (x, y) in [(100., 100.), (380., 150.), (340., 290.), (10., 10.), (390., 295.)] {
            let c = Rect::around(x, y, 8.).union(&Rect { x: x + 12., y: y - 7., w: 50., h: 14. });
            let t = place_tip(c, tip, AREA, 8., 2.);
            assert!(!t.overlaps(&c) && t.inside(AREA), "at ({x}, {y}): {t:?}");
        }
        let t = place_tip(Rect::around(50., 50., 8.), (120., 60.), (100., 80.), 8., 2.);
        assert_eq!((t.x, t.y), (2., 18.));
    }
}
