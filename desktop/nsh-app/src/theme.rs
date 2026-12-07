//! The theme: the GPUI app's palettes (desktop/app/src/theme.rs, `warm` and
//! `named`) and its `theme.toml`, as NSH theme tokens. Every token holds its
//! light and its dark color, so dark / light is a color scheme switch
//! (`set_color_scheme`) and the page needs no rebuild.
//!
//! Read: `mode` (system | dark | light), `palette`, `accent` (a hex color or
//! the palette's own; "matugen" and the desktop themes are not ported yet:
//! they fall back to the palette), `privacy`. Ctrl+T and Ctrl+H write `mode`
//! and `privacy` back, leaving every other key as it was, so both apps share
//! them.

use std::path::PathBuf;

use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub mode: String,
    pub palette: String,
    pub accent: String,
    pub privacy: bool,
    pub logos: bool,
}

impl Default for Config {
    fn default() -> Self {
        Config { mode: "system".into(), palette: "warm".into(), accent: "warm".into(), privacy: false, logos: true }
    }
}

/// `$FINANCE_DESKTOP_THEME` (dev and screenshots), else
/// `~/.config/finance-desktop/theme.toml`.
pub fn path() -> PathBuf {
    if let Some(p) = std::env::var_os("FINANCE_DESKTOP_THEME") {
        return PathBuf::from(p);
    }
    dirs::config_dir().unwrap_or_default().join("finance-desktop").join("theme.toml")
}

impl Config {
    pub fn load() -> Self {
        let Ok(s) = std::fs::read_to_string(path()) else { return Config::default() };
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
    let p = path();
    let mut table: toml::Table = std::fs::read_to_string(&p).ok().and_then(|s| toml::from_str(&s).ok()).unwrap_or_default();
    table.insert(key.into(), value);
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(s) = toml::to_string(&table) {
        if let Err(e) = std::fs::write(&p, s) {
            log::warn!("theme: couldn't save {key} to {}: {e}", p.display());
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

/// `#rrggbb` (or `#rgb`): a hex accent from theme.toml.
fn hex_accent(s: &str) -> Option<String> {
    let h = s.strip_prefix('#')?;
    (matches!(h.len(), 3 | 6) && h.chars().all(|c| c.is_ascii_hexdigit())).then(|| s.to_ascii_lowercase())
}

/// role -> color for one mode: the palette over warm, the accent over that.
fn roles(cfg: &Config, dark: bool) -> Vec<(&'static str, String)> {
    let base = named(&cfg.palette, dark).unwrap_or_else(|| warm(dark));
    let mut out: Vec<(&'static str, String)> = ROLES.iter().copied().zip(base.iter().map(|s| s.to_string())).collect();
    if let Some(c) = hex_accent(&cfg.accent).filter(|c| c.len() == 7) {
        for (role, v) in out.iter_mut() {
            match *role {
                "primary" => *v = c.clone(),
                "selection" => *v = format!("{c}59"),
                _ => {}
            }
        }
    }
    // money in is green, out red, whatever the palette; terminal's own tones
    let terminal = cfg.palette == "terminal";
    let (money_in, money_out) = match (terminal, dark) {
        (true, true) => ("#64ce84", "#da736c"),
        (true, false) => ("#1d7c3a", "#b4362d"),
        _ => ("#64c48c", "#e3796d"),
    };
    out.push(("money_in", money_in.into()));
    out.push(("money_out", money_out.into()));
    out.push(("warning", if dark { "#e0b04f".into() } else { "#a87512".into() }));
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
    serde_json::json!({
        "name": "Anser",
        "cssVars": { "theme": { "radius": "0.625rem" }, "light": side(false), "dark": side(true) }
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
    fn a_hex_accent_replaces_primary() {
        let cfg = Config { accent: "#7aa2f7".into(), ..Config::default() };
        assert!(roles(&cfg, true).contains(&("primary", "#7aa2f7".into())));
    }
}
