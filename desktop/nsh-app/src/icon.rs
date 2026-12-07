//! Icons: Lucide's line icons (ISC, assets/icons/LICENSE-LUCIDE), only the
//! ones the ported pages use, drawn with the element's text color
//! (`stroke="currentColor"`).

use nsh_core::{element::ImageSrc, prelude::*};

const ICONS: &[(&str, &str)] = &[
    ("arrow-up", include_str!("../assets/icons/arrow-up.svg")),
    ("banknote", include_str!("../assets/icons/banknote.svg")),
    ("building-2", include_str!("../assets/icons/building-2.svg")),
    ("calendar-range", include_str!("../assets/icons/calendar-range.svg")),
    ("calendar", include_str!("../assets/icons/calendar.svg")),
    ("chart-candlestick", include_str!("../assets/icons/chart-candlestick.svg")),
    ("chart-gantt", include_str!("../assets/icons/chart-gantt.svg")),
    ("chart-pie", include_str!("../assets/icons/chart-pie.svg")),
    ("chevron-right", include_str!("../assets/icons/chevron-right.svg")),
    ("coins", include_str!("../assets/icons/coins.svg")),
    ("eye-off", include_str!("../assets/icons/eye-off.svg")),
    ("eye", include_str!("../assets/icons/eye.svg")),
    ("folder", include_str!("../assets/icons/folder.svg")),
    ("gem", include_str!("../assets/icons/gem.svg")),
    ("globe", include_str!("../assets/icons/globe.svg")),
    ("inbox", include_str!("../assets/icons/inbox.svg")),
    ("info", include_str!("../assets/icons/info.svg")),
    ("landmark", include_str!("../assets/icons/landmark.svg")),
    ("layers", include_str!("../assets/icons/layers.svg")),
    ("layout-dashboard", include_str!("../assets/icons/layout-dashboard.svg")),
    ("map", include_str!("../assets/icons/map.svg")),
    ("moon", include_str!("../assets/icons/moon.svg")),
    ("network", include_str!("../assets/icons/network.svg")),
    ("rotate-cw", include_str!("../assets/icons/rotate-cw.svg")),
    ("scroll-text", include_str!("../assets/icons/scroll-text.svg")),
    ("search", include_str!("../assets/icons/search.svg")),
    ("settings", include_str!("../assets/icons/settings.svg")),
    ("stethoscope", include_str!("../assets/icons/stethoscope.svg")),
    ("sun", include_str!("../assets/icons/sun.svg")),
    ("tags", include_str!("../assets/icons/tags.svg")),
    ("target", include_str!("../assets/icons/target.svg")),
];

/// The icon `name` (a Lucide file name), `size` px square. An unknown name
/// draws nothing (and is logged).
pub fn icon(name: &str, size: f32) -> Svg {
    let markup = ICONS.iter().find(|(n, _)| *n == name).map(|(_, m)| *m).unwrap_or_else(|| {
        log::warn!("icon: no {name}");
        "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 24 24\"/>"
    });
    svg(ImageSrc::svg_markup(markup)).w(px(size)).h(px(size)).flex_shrink_0()
}
