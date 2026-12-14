//! The theme: the GPUI app's palettes (desktop/app/src/theme.rs, `warm` and
//! `named`) and its `theme.toml`, as NSH theme tokens. Every token holds its
//! light and its dark color, so dark / light is a color scheme switch
//! (`set_color_scheme`) and the page needs no rebuild.
//!
//! Read: `mode` (system | dark | light), `palette`, `accent` (a hex color,
//! the palette's own, or "matugen" / "matugen-accent": the desktop theme,
//! Omarchy's colors.toml or matugen's JSON, as `desktop_theme` picks),
//! `privacy`,
//! `zoom`. Ctrl+T, Ctrl+H and Ctrl +/-/0 write `mode`, `privacy` and `zoom`
//! back, leaving every other key as it was, so both apps share them.
//!
//! The terminal palette has a look of its own, as in the GPUI app: the
//! bundled JetBrains Mono NL everywhere, square corners, and the headings,
//! title and chips ui.rs draws for it ([`terminal`]).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub mode: String,
    pub palette: String,
    pub accent: String,
    pub privacy: bool,
    pub logos: bool,
    pub zoom: f32,
    /// the sidebar is an icon rail (Ctrl+B)
    pub sidebar_collapsed: bool,
    pub matugen_file: String,
    /// who "matugen" follows: "auto" (Omarchy when present, else matugen) | "omarchy" | "matugen"
    pub desktop_theme: String,
    /// Omarchy's colors.toml ("": its usual places)
    pub omarchy_file: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            mode: "system".into(), palette: "warm".into(), accent: "warm".into(), privacy: false, logos: true, zoom: 1., sidebar_collapsed: false,
            matugen_file: "~/.local/state/quickshell/user/generated/colors.json".into(), desktop_theme: "auto".into(), omarchy_file: String::new(),
        }
    }
}

static TERMINAL: AtomicBool = AtomicBool::new(false);

/// The terminal palette's look is on (set once, at start).
pub fn terminal() -> bool {
    TERMINAL.load(Ordering::Relaxed)
}

pub fn set_terminal(on: bool) {
    TERMINAL.store(on, Ordering::Relaxed);
}

/// The terminal palette's font, bundled (JetBrains Mono NL, OFL:
/// desktop/web/fonts), and its faces.
pub const TERMINAL_FONT: &str = "JetBrains Mono NL";
pub const TERMINAL_FONTS: [&[u8]; 3] = [
    include_bytes!("../../web/fonts/JetBrainsMonoNL-Regular.ttf"),
    include_bytes!("../../web/fonts/JetBrainsMonoNL-Medium.ttf"),
    include_bytes!("../../web/fonts/JetBrainsMonoNL-Bold.ttf"),
];

fn expand(p: &str) -> PathBuf {
    match p.strip_prefix("~/") {
        Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
        None => PathBuf::from(p),
    }
}

type Painted = Vec<(&'static str, String)>;

/// The desktop theme's roles (the GPUI app's `desktop`): Omarchy's, else
/// matugen's, as `desktop_theme` says.
fn desktop(cfg: &Config, dark: bool) -> Option<Painted> {
    let omarchy = || omarchy_file(cfg);
    let matugen_file = || Some(expand(&cfg.matugen_file)).filter(|p| p.is_file());
    match cfg.desktop_theme.as_str() {
        "matugen" => matugen(cfg, dark),
        "omarchy" => omarchy().and_then(|f| omarchy_roles(&f, dark)),
        _ => match omarchy() {
            Some(f) => omarchy_roles(&f, dark),
            None => matugen_file().and_then(|_| matugen(cfg, dark)),
        },
    }
}

/// Omarchy's colors.toml: the one set, or the first of its usual places.
fn omarchy_file(cfg: &Config) -> Option<PathBuf> {
    if cfg.omarchy_file.trim().is_empty() {
        let home = dirs::home_dir().unwrap_or_default();
        [home.join(".local/state/omarchy/current/theme/colors.toml"), home.join(".config/omarchy/current/theme/colors.toml")]
            .into_iter().find(|p| p.is_file())
    } else {
        Some(expand(&cfg.omarchy_file)).filter(|p| p.is_file())
    }
}

/// Doctor's Theme row: when the accent follows the desktop, where its
/// colors come from (source, file) and whether they read.
pub fn desktop_report(cfg: &Config) -> Option<(&'static str, PathBuf, Result<(), String>)> {
    if !cfg.accent.starts_with("matugen") {
        return None;
    }
    let matugen = expand(&cfg.matugen_file);
    let (source, path) = match cfg.desktop_theme.as_str() {
        "matugen" => ("matugen", matugen),
        "omarchy" => ("Omarchy", omarchy_file(cfg).unwrap_or_else(|| expand(&cfg.omarchy_file))),
        _ => omarchy_file(cfg).map(|f| ("Omarchy", f)).unwrap_or(("Omarchy or matugen", matugen)),
    };
    let read = if !path.is_file() {
        Err("not found".to_string())
    } else if desktop(cfg, true).is_some() {
        Ok(())
    } else {
        Err("doesn't have a background, foreground and accent".to_string())
    };
    Some((source, path, read))
}

/// An sRGB color, 0..1 per channel.
#[derive(Clone, Copy)]
struct Rgb([f32; 4]);

impl Rgb {
    fn parse(s: &str) -> Option<Rgb> {
        let h = s.trim().strip_prefix('#')?;
        let n = |i: usize| u8::from_str_radix(h.get(i..i + 2)?, 16).ok().map(|v| v as f32 / 255.);
        match h.len() {
            6 => Some(Rgb([n(0)?, n(2)?, n(4)?, 1.])),
            8 => Some(Rgb([n(0)?, n(2)?, n(4)?, n(6)?])),
            _ => None,
        }
    }

    fn hex(self) -> String {
        let c = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
        let [r, g, b, a] = self.0;
        if a >= 0.999 { format!("#{:02x}{:02x}{:02x}", c(r), c(g), c(b)) } else { format!("#{:02x}{:02x}{:02x}{:02x}", c(r), c(g), c(b), c(a)) }
    }

    /// Moved `t` of the way toward `b` (alpha kept).
    fn mix(self, b: Rgb, t: f32) -> Rgb {
        let (x, y) = (self.0, b.0);
        Rgb([x[0] + (y[0] - x[0]) * t, x[1] + (y[1] - x[1]) * t, x[2] + (y[2] - x[2]) * t, x[3]])
    }

    fn luma(self) -> f32 {
        0.2126 * self.0[0] + 0.7152 * self.0[1] + 0.0722 * self.0[2]
    }

    /// WCAG relative luminance.
    fn relative(self) -> f32 {
        let l = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        0.2126 * l(self.0[0]) + 0.7152 * l(self.0[1]) + 0.0722 * l(self.0[2])
    }

    /// WCAG contrast ratio against `b`.
    fn contrast(self, b: Rgb) -> f32 {
        let (x, y) = (self.relative(), b.relative());
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    fn opacity(self, a: f32) -> Rgb {
        Rgb([self.0[0], self.0[1], self.0[2], a])
    }
}

/// An Omarchy colors.toml as roles (the GPUI app's `omarchy_roles`):
/// surfaces mixed from the background and the foreground, the accent,
/// selection, muted ink and chart hues from the keys that read on the
/// background. A theme of the other mode lends only its accent.
fn omarchy_roles(file: &std::path::Path, dark: bool) -> Option<Painted> {
    let t: toml::Table = toml::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
    let colors: HashMap<String, Rgb> = t.iter().filter_map(|(k, v)| Some((k.clone(), Rgb::parse(v.as_str()?)?))).collect();
    let get = |keys: &[&str]| keys.iter().find_map(|k| colors.get(*k).copied());
    let light_marker = file.with_file_name("light.mode").exists();
    let theme_dark = match t.get("mode").and_then(|m| m.as_str()) {
        Some("light") => false,
        Some("dark") => true,
        _ => !light_marker,
    };
    let (bg, fg, accent) = (get(&["background"])?, get(&["foreground"])?, get(&["accent", "color4"])?);
    let (black, white) = (Rgb([0., 0., 0., 1.]), Rgb([1., 1., 1., 1.]));
    if theme_dark != dark {
        let on = if accent.luma() > 0.5 { Rgb([0.063, 0.063, 0.063, 1.]) } else { white };
        return Some(vec![("primary", accent.hex()), ("primary_foreground", on.hex()), ("selection", accent.opacity(0.35).hex())]);
    }
    let toward = |t: f32| bg.mix(fg, t);
    let (card, muted, hover, border, popover, sidebar) = if dark {
        (toward(0.04), toward(0.08), toward(0.12), toward(0.16), toward(0.09), bg.mix(black, 0.25))
    } else {
        (bg.mix(white, 0.55), toward(0.07), toward(0.10), toward(0.15), bg.mix(white, 0.7), toward(0.04))
    };
    let reads = |c: &Rgb| (c.luma() - bg.luma()).abs() >= 0.2;
    let ink = |keys: &[&str]| keys.iter().filter_map(|k| colors.get(*k)).copied().find(reads);
    let on_accent = if (bg.luma() - accent.luma()).abs() > (fg.luma() - accent.luma()).abs() { bg } else { fg };
    let mut m: Painted = vec![
        ("background", bg.hex()), ("foreground", fg.hex()), ("card", card.hex()), ("muted", muted.hex()), ("border", border.hex()),
        ("accent", hover.hex()), ("accent_foreground", fg.hex()), ("primary", accent.hex()), ("primary_foreground", on_accent.hex()),
        ("sidebar", sidebar.hex()), ("sidebar_accent", bg.mix(accent, 0.2).hex()), ("popover", popover.hex()),
        ("muted_foreground", ink(&["muted", "color8"]).unwrap_or_else(|| fg.mix(bg, 0.4)).hex()),
        ("selection", get(&["selection_background", "selection"]).unwrap_or_else(|| accent.opacity(0.35)).hex()),
    ];
    for (role, keys) in [
        ("chart_2", ["cyan", "color6", "blue", "color4"]), ("chart_3", ["magenta", "color5", "red", "color1"]),
        ("chart_4", ["yellow", "color3", "green", "color2"]), ("chart_5", ["orange", "green", "color2", "color11"]),
    ] {
        if let Some(c) = ink(&keys) {
            m.push((role, c.hex()));
        }
    }
    Some(m)
}

/// matugen's generated palette (Material 3 roles, hex), as the GPUI app
/// maps it: the whole palette in dark mode; in light mode only the
/// accents (the file is one, dark, scheme).
fn matugen(cfg: &Config, dark: bool) -> Option<Painted> {
    let raw = std::fs::read_to_string(expand(&cfg.matugen_file)).ok()?;
    let m: HashMap<String, String> = serde_json::from_str(&raw).ok()?;
    let g = |k: &str| m.get(k).filter(|v| hex_color(v)).cloned();
    let pairs: &[(&'static str, &str)] = if dark {
        &[("background", "surface"), ("foreground", "on_surface"), ("card", "surface_container"), ("muted", "surface_container_high"),
          ("muted_foreground", "on_surface_variant"), ("border", "outline_variant"), ("accent", "surface_container_highest"),
          ("accent_foreground", "on_surface"), ("primary", "primary"), ("primary_foreground", "on_primary"),
          ("sidebar", "surface_container_low"), ("sidebar_accent", "secondary_container"), ("popover", "surface_container_high"),
          ("selection", "primary_container"), ("chart_2", "tertiary"), ("chart_3", "secondary"), ("chart_4", "primary_fixed_dim"),
          ("chart_5", "tertiary_fixed_dim")]
    } else {
        &[("primary", "primary_container"), ("chart_2", "tertiary_container")]
    };
    Some(pairs.iter().filter_map(|(role, key)| Some((*role, g(key)?))).collect())
}

fn hex_color(s: &str) -> bool {
    s.strip_prefix('#').is_some_and(|h| matches!(h.len(), 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit()))
}

/// `$FINANCE_DESKTOP_THEME` (dev and screenshots), else
/// `~/.config/finance-desktop/theme.toml`.
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("FINANCE_DESKTOP_THEME") {
        return PathBuf::from(p);
    }
    dirs::config_dir().unwrap_or_default().join("finance-desktop").join("theme.toml")
}

/// theme.toml's text: the file on the desktop, localStorage in a browser
/// (same TOML, under one key, so each browser keeps its own look).
#[cfg(not(target_family = "wasm"))]
fn read_text() -> Option<String> {
    std::fs::read_to_string(path()).ok()
}

#[cfg(not(target_family = "wasm"))]
fn write_text(s: String) -> Result<(), String> {
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(&p, s).map_err(|e| format!("{}: {e}", p.display()))
}

#[cfg(target_family = "wasm")]
const WEB_KEY: &str = "finance-theme";

#[cfg(target_family = "wasm")]
fn read_text() -> Option<String> {
    crate::web::local_get(WEB_KEY)
}

#[cfg(target_family = "wasm")]
fn write_text(s: String) -> Result<(), String> {
    crate::web::local_set(WEB_KEY, &s);
    Ok(())
}

impl Config {
    pub fn load() -> Self {
        let Some(s) = read_text() else { return Config::default() };
        // a file without `mode` predates "system": it meant dark (as the GPUI app reads it)
        let mut c: Config = toml::from_str(&s).unwrap_or_default();
        if toml::from_str::<toml::Table>(&s).is_ok_and(|t| !t.contains_key("mode")) {
            c.mode = "dark".into();
        }
        c
    }
}

/// Write one key of theme.toml, keeping the rest of the file's keys.
pub fn save_key(key: &str, value: toml::Value) {
    let mut table: toml::Table = read_text().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default();
    // a file without `mode` reads as the old dark default: a new one keeps "system"
    if !table.contains_key("mode") && key != "mode" {
        table.insert("mode".into(), Config::load().mode.into());
    }
    table.insert(key.into(), value);
    if let Ok(s) = toml::to_string(&table) {
        if let Err(e) = write_text(s) {
            log::warn!("theme: couldn't save {key}: {e}");
        }
    }
}

/// The roles every palette fills, in this order (as the GPUI app's `ROLES`).
const ROLES: [&str; 18] = [
    "background", "foreground", "card", "muted", "muted_foreground", "border", "accent",
    "accent_foreground", "primary", "primary_foreground", "sidebar", "sidebar_accent",
    "popover", "selection", "chart_2", "chart_3", "chart_4", "chart_5",
];

type Roles = [&'static str; 18];

/// Ely-inspired: warm, quiet surfaces; color only where it means something.
fn warm(dark: bool) -> Roles {
    if dark {
        ["#14120f", "#ece6da", "#1c1915", "#24201a", "#a39b8c", "#2e2921", "#2b261e", "#ece6da", "#d9a35f",
         "#1a1308", "#100e0b", "#26211a", "#1f1b16", "#5a4426", "#8fb3a6", "#c98b7a", "#a59bd0", "#d6c27a"]
    } else {
        ["#f7f3ec", "#2a2620", "#fffdf9", "#ebe5d8", "#7b7262", "#e0d8c8", "#ebe4d6", "#2a2620", "#b7791f",
         "#fffaf1", "#f3eee4", "#e8e0cf", "#fffdf9", "#f0d9b5", "#4f8a78", "#b4644f", "#6f63a8", "#a8902d"]
    }
}

/// The built-in palettes beyond warm (the GPUI app's `named`).
fn named(id: &str, dark: bool) -> Option<Roles> {
    Some(match (id, dark) {
        ("nord", true) => ["#2e3440", "#eceff4", "#3b4252", "#434c5e", "#a3acbb", "#4c566a", "#434c5e",
            "#eceff4", "#88c0d0", "#2e3440", "#292e39", "#3b4252", "#3b4252", "#4c566a",
            "#a3be8c", "#b48ead", "#ebcb8b", "#d08770"],
        ("nord", false) => ["#eceff4", "#2e3440", "#f8f9fb", "#e5e9f0", "#4c566a", "#d8dee9", "#e5e9f0",
            "#2e3440", "#5e81ac", "#eceff4", "#e5e9f0", "#d8dee9", "#f8f9fb", "#c9d6e8",
            "#6f8f57", "#9a6d93", "#b8962e", "#b9694a"],
        ("catppuccin", true) => ["#1e1e2e", "#cdd6f4", "#252536", "#313244", "#a6adc8", "#3b3d52", "#313244",
            "#cdd6f4", "#cba6f7", "#1e1e2e", "#181825", "#313244", "#262637", "#45475a",
            "#89dceb", "#fab387", "#f5c2e7", "#f9e2af"],
        ("catppuccin", false) => ["#eff1f5", "#4c4f69", "#f7f8fa", "#e6e9ef", "#6c6f85", "#ccd0da", "#e6e9ef",
            "#4c4f69", "#8839ef", "#eff1f5", "#e6e9ef", "#dce0e8", "#f7f8fa", "#d4c4f5",
            "#04a5e5", "#fe640b", "#ea76cb", "#df8e1d"],
        ("gruvbox", true) => ["#282828", "#ebdbb2", "#32302f", "#3c3836", "#a89984", "#504945", "#3c3836",
            "#ebdbb2", "#fabd2f", "#282828", "#1d2021", "#3c3836", "#32302f", "#665c54",
            "#83a598", "#d3869b", "#8ec07c", "#fe8019"],
        ("gruvbox", false) => ["#fbf1c7", "#3c3836", "#f9f5d7", "#ebdbb2", "#7c6f64", "#d5c4a1", "#f2e5bc",
            "#3c3836", "#b57614", "#fbf1c7", "#f2e5bc", "#ebdbb2", "#f9f5d7", "#d5c4a1",
            "#076678", "#8f3f71", "#427b58", "#af3a03"],
        ("tokyo-night", true) => ["#1a1b26", "#c0caf5", "#1f2335", "#24283b", "#737aa2", "#292e42", "#292e42",
            "#c0caf5", "#7aa2f7", "#1a1b26", "#16161e", "#292e42", "#1f2335", "#33467c",
            "#bb9af7", "#7dcfff", "#e0af68", "#ff9e64"],
        ("tokyo-night", false) => ["#e1e2e7", "#3760bf", "#e9e9ed", "#d5d6db", "#6172b0", "#c4c8da", "#d5d6db",
            "#3760bf", "#2e7de9", "#e1e2e7", "#d0d5e3", "#c4c8da", "#e9e9ed", "#b7c1e3",
            "#9854f1", "#007197", "#8c6c3e", "#b15c00"],
        ("rose-pine", true) => ["#191724", "#e0def4", "#1f1d2e", "#26233a", "#908caa", "#2e2b44", "#26233a",
            "#e0def4", "#ebbcba", "#191724", "#16141f", "#26233a", "#1f1d2e", "#403d52",
            "#9ccfd8", "#c4a7e7", "#f6c177", "#31748f"],
        ("rose-pine", false) => ["#faf4ed", "#575279", "#fffaf3", "#f2e9e1", "#797593", "#dfdad9", "#f2e9e1",
            "#575279", "#d7827e", "#fffaf3", "#f4ede8", "#f2e9e1", "#fffaf3", "#dfdad9",
            "#56949f", "#907aa9", "#ea9d34", "#286983"],
        // glass: the GPUI app draws these over a transparent window the
        // compositor frosts; here the window is opaque (not ported yet)
        ("glass", true) => ["#11141cbc", "#f2f4f8", "#ffffff14", "#ffffff18", "#b8bfcc", "#ffffff26", "#ffffff1e",
            "#f2f4f8", "#8ab4ff", "#0b1020", "#0a0c1294", "#ffffff24", "#1c202aee", "#8ab4ff59",
            "#7dd3c0", "#f0a6ca", "#c3b1ff", "#f5d48a"],
        ("glass", false) => ["#f4f6fabd", "#1a1d24", "#ffffff8c", "#ffffff66", "#4b5263", "#00000017", "#ffffff73",
            "#1a1d24", "#2f6fed", "#ffffff", "#ffffff6b", "#ffffff80", "#f8f9fcf2", "#2f6fed40",
            "#1f8a78", "#b4507e", "#6a52c4", "#a77b12"],
        ("terminal", true) => ["#0b0b0c", "#e9e6df", "#121214", "#1a1a1d", "#8e8a83", "#26262a", "#1c1c1f",
            "#e9e6df", "#f0a43a", "#0b0b0c", "#080809", "#1f1b15", "#151517", "#6a4a1c",
            "#6fa3c8", "#c9837a", "#9d94c9", "#7fb3ad"],
        ("terminal", false) => ["#f6f1e7", "#1c1a16", "#fbf8f1", "#ece5d6", "#6b655b", "#d8cfbe", "#eee7d9",
            "#1c1a16", "#a65e00", "#fffaf0", "#f0e9dc", "#e7dcc6", "#fbf8f1", "#efd2a2",
            "#3f6f93", "#a5584c", "#6a5fa3", "#3d7c75"],
        _ => return None,
    })
}

/// The palettes Settings offers: (id, label).
pub const PALETTES: [(&str, &str); 8] = [
    ("warm", "Warm"), ("nord", "Nord"), ("catppuccin", "Catppuccin"), ("gruvbox", "Gruvbox"),
    ("tokyo-night", "Tokyo Night"), ("rose-pine", "Rosé Pine"), ("glass", "Glass"), ("terminal", "Terminal"),
];

/// A palette's swatch in Settings: background, card, accent, a chart color.
pub fn preview(id: &str, dark: bool) -> [String; 4] {
    let cfg = Config { palette: id.into(), accent: "warm".into(), ..Config::default() };
    let r = roles(&cfg, dark);
    let get = |role: &str| r.iter().find(|(k, _)| *k == role).map(|(_, v)| v[..7.min(v.len())].to_string()).unwrap_or_default();
    [get("background"), get("card"), get("primary"), get("chart_2")]
}

/// A hex accent Settings can apply.
pub fn hex_ok(s: &str) -> bool {
    hex_accent(s.trim()).is_some()
}

/// The desktop theme's accent (Omarchy's or matugen's primary), if one is found.
/// The desktop theme's background, card and accent, for its Settings tile.
pub fn desktop_preview(cfg: &Config, dark: bool) -> Option<[String; 3]> {
    let r = desktop(cfg, dark)?;
    let get = |k: &str| r.iter().find(|(n, _)| *n == k).map(|(_, v)| v[..7.min(v.len())].to_string());
    Some([get("background")?, get("card").or_else(|| get("background"))?, get("primary")?])
}

pub fn desktop_accent(cfg: &Config, dark: bool) -> Option<String> {
    desktop(cfg, dark)?.into_iter().find(|(r, _)| *r == "primary").map(|(_, c)| c[..7.min(c.len())].to_string())
}

/// Settings' "Desktop theme source" line: (found, what it reads).
pub fn desktop_source(cfg: &Config) -> (bool, String) {
    let matugen = expand(&cfg.matugen_file);
    let found = |name: &str, p: &std::path::Path| (true, format!("{name}: {}", p.display()));
    match cfg.desktop_theme.as_str() {
        "matugen" if matugen.is_file() => found("matugen", &matugen),
        "omarchy" => match omarchy_file(cfg) {
            Some(f) => found("Omarchy", &f),
            None => (false, "Omarchy: no colors.toml found".into()),
        },
        "matugen" => (false, format!("matugen: {} not found", matugen.display())),
        _ => match omarchy_file(cfg) {
            Some(f) => found("Omarchy", &f),
            None if matugen.is_file() => found("matugen", &matugen),
            None => (false, "none found (Omarchy's colors.toml or matugen's colors.json)".into()),
        },
    }
}

/// `#rrggbb` (or `#rgb`): a hex accent from theme.toml.
fn hex_accent(s: &str) -> Option<String> {
    let h = s.strip_prefix('#')?;
    (matches!(h.len(), 3 | 6) && h.chars().all(|c| c.is_ascii_hexdigit())).then(|| s.to_ascii_lowercase())
}

/// role -> color for one mode: the palette over warm, the accent over that.
fn roles(cfg: &Config, dark: bool) -> Vec<(&'static str, String)> {
    let base = named(&cfg.palette, dark).unwrap_or_else(|| warm(dark));
    let mut out: Vec<(&'static str, String)> = ROLES.iter().copied().zip(base.iter().map(|s| s.to_string())).collect();
    let set = |out: &mut Vec<(&'static str, String)>, role: &str, v: String| {
        if let Some(slot) = out.iter_mut().find(|(r, _)| *r == role) {
            slot.1 = v;
        }
    };
    match cfg.accent.as_str() {
        "matugen" => {
            for (role, v) in desktop(cfg, dark).unwrap_or_default() {
                set(&mut out, role, v);
            }
        }
        "matugen-accent" => {
            if let Some((_, c)) = desktop(cfg, dark).unwrap_or_default().into_iter().find(|(r, _)| *r == "primary") {
                set(&mut out, "selection", format!("{}59", &c[..7]));
                set(&mut out, "primary", c);
            }
        }
        _ => {}
    }
    if let Some(c) = hex_accent(&cfg.accent).filter(|c| c.len() == 7) {
        for (role, v) in out.iter_mut() {
            match *role {
                "primary" => *v = c.clone(),
                "selection" => *v = format!("{c}59"),
                _ => {}
            }
        }
    }
    // money in is green, out red, whatever the palette; terminal's own tones.
    // Light palettes get darker tones, then each is nudged until it reads
    // (4.5:1) on this palette's card.
    let terminal = cfg.palette == "terminal";
    let (money_in, money_out, warning) = match (terminal, dark) {
        (true, true) => ("#64ce84", "#da736c", "#e0b04f"),
        (true, false) => ("#1d7c3a", "#b4362d", "#a87512"),
        (false, true) => ("#64c48c", "#e3796d", "#e0b04f"),
        (false, false) => ("#1f8a4c", "#c0392b", "#a87512"),
    };
    // (a translucent card, as glass has, is judged on the background behind it)
    let solid = |role: &str| out.iter().find(|(r, _)| *r == role).and_then(|(_, v)| Rgb::parse(v)).filter(|c| c.0[3] >= 0.999);
    let card = solid("card").or_else(|| out.iter().find(|(r, _)| *r == "background").and_then(|(_, v)| Rgb::parse(v)));
    let legible = |hex: &str| match (Rgb::parse(hex), card) {
        (Some(c), Some(card)) => {
            let toward = if dark { Rgb([1., 1., 1., 1.]) } else { Rgb([0., 0., 0., 1.]) };
            (0..=20).map(|i| c.mix(toward, i as f32 * 0.05)).find(|c| c.contrast(card) >= 4.5).unwrap_or(c).hex()
        }
        _ => hex.to_string(),
    };
    out.push(("money_in", legible(money_in)));
    out.push(("money_out", legible(money_out)));
    out.push(("warning", legible(warning)));
    out
}

/// shadcn/ui's names for the roles (the app's own keep theirs, kebab-cased).
fn token_name(role: &str) -> String {
    match role {
        "muted_foreground" => "muted-foreground".into(),
        "accent_foreground" => "accent-foreground".into(),
        "primary_foreground" => "primary-foreground".into(),
        other => other.replace('_', "-"),
    }
}

/// The theme file NSH reads (`nsh_base::tokens_of`): both modes.
pub fn tokens_json(cfg: &Config) -> String {
    let side = |dark: bool| {
        let r = roles(cfg, dark);
        let get = |k: &str| r.iter().find(|(n, _)| *n == k).map(|(_, v)| v.clone()).unwrap_or_default();
        let mut m = serde_json::Map::new();
        for (role, v) in &r {
            m.insert(token_name(role), v.clone().into());
        }
        // shadcn's that the palette derives
        for (k, from) in [("card-foreground", "foreground"), ("popover-foreground", "foreground"), ("secondary", "muted"),
                          ("secondary-foreground", "foreground"), ("input", "border"), ("ring", "primary"),
                          ("chart-1", "primary"), ("destructive", "money_out")] {
            m.insert(k.into(), get(from).into());
        }
        serde_json::Value::Object(m)
    };
    let terminal = cfg.palette == "terminal";
    let z = crate::zoom::get();
    let mut theme = serde_json::json!({
        "radius": if terminal { "0px".to_string() } else { format!("{}px", 10. * z) },
        // rem: Tailwind's lengths follow the zoom
        "font-size": format!("{}px", 16. * z),
    });
    if terminal {
        theme["font-sans"] = TERMINAL_FONT.into();
        theme["font-mono"] = TERMINAL_FONT.into();
    }
    serde_json::json!({
        "name": "Anser",
        "cssVars": { "theme": theme, "light": side(false), "dark": side(true) }
    })
    .to_string()
}

/// theme.toml's mode as NSH's color scheme.
pub fn appearance(mode: &str) -> nsh_core::platform::Appearance {
    use nsh_core::platform::Appearance;
    match mode {
        "dark" => Appearance::Dark,
        "light" => Appearance::Light,
        _ => Appearance::System,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_palette_reads_as_a_theme() {
        for p in ["warm", "nord", "catppuccin", "gruvbox", "tokyo-night", "rose-pine", "glass", "terminal"] {
            let cfg = Config { palette: p.into(), ..Config::default() };
            assert!(nsh_base::tokens_of(Some(&tokens_json(&cfg))).is_ok(), "{p}");
        }
    }

    #[test]
    fn matugen_paints_the_dark_palette_and_only_the_accents_in_light() {
        let dir = std::env::temp_dir().join(format!("anser-nsh-matugen-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("colors.json");
        std::fs::write(&f, r##"{"surface":"#101010","primary":"#aabbcc","primary_container":"#334455","on_surface":"#eeeeee"}"##).unwrap();
        let cfg = Config { accent: "matugen".into(), desktop_theme: "matugen".into(), matugen_file: f.display().to_string(), ..Config::default() };
        let dark = roles(&cfg, true);
        assert!(dark.contains(&("background", "#101010".into())) && dark.contains(&("primary", "#aabbcc".into())));
        let light = roles(&cfg, false);
        assert!(light.contains(&("primary", "#334455".into())) && !light.contains(&("background", "#101010".into())));
        assert!(nsh_base::tokens_of(Some(&tokens_json(&Config { palette: "terminal".into(), ..cfg }))).is_ok());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn omarchy_mixes_its_surfaces_as_the_gpui_app() {
        let dir = std::env::temp_dir().join(format!("anser-nsh-omarchy-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("colors.toml");
        std::fs::write(&f, "mode = \"dark\"\naccent = \"#b5d17d\"\nbackground = \"#10131a\"\nforeground = \"#e0e2ec\"\n").unwrap();
        let cfg = Config { accent: "matugen".into(), desktop_theme: "omarchy".into(), omarchy_file: f.display().to_string(), ..Config::default() };
        let dark = roles(&cfg, true);
        assert!(dark.contains(&("primary", "#b5d17d".into())));
        // the sidebar's active row: the background a fifth of the way to the accent
        assert!(dark.contains(&("sidebar_accent", "#31392e".into())), "{dark:?}");
        // light mode borrows only the accent
        let light = roles(&cfg, false);
        assert!(light.contains(&("primary", "#b5d17d".into())) && !light.contains(&("background", "#10131a".into())));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn money_and_warning_tones_read_on_every_card() {
        for (id, _) in PALETTES {
            for dark in [true, false] {
                let r = roles(&Config { palette: id.into(), accent: "warm".into(), ..Config::default() }, dark);
                let get = |k: &str| Rgb::parse(&r.iter().find(|(n, _)| *n == k).unwrap().1).unwrap();
                let card = if get("card").0[3] >= 0.999 { get("card") } else { get("background") };
                for tone in ["money_in", "money_out", "warning"] {
                    let c = get(tone).contrast(card);
                    assert!(c >= 4.5, "{id} dark={dark}: {tone} is {c:.2}:1 on the card");
                }
            }
        }
    }

    #[test]
    fn a_hex_accent_replaces_primary() {
        let cfg = Config { accent: "#7aa2f7".into(), ..Config::default() };
        assert!(roles(&cfg, true).contains(&("primary", "#7aa2f7".into())));
    }
}
