//! Settings: tabs, each saying what it is for. General is the look (mode,
//! palette, accent, zoom, the desktop theme it follows, logos; applied live
//! and saved to theme.toml) and the keys; Sync & storage is the server the
//! replica syncs from (saved, tested) and the local copy; Data sources is
//! pages::sources (with the Downloads watcher's card, pages::downloads); Supported sources is pages::supported; Home is pages::home_setup;
//! Assistants is pages::assistants (MCP keys); Account (profile and picture,
//! this device's pairing and sign-out, your other devices, deleting your
//! account) is pages::account, and the only place that pairs (Doctor links
//! to it). Admin (invites, locking reads, the users and their devices,
//! Delete all) is pages::admin and only an admin sees it. Sync & storage
//! also holds, on the right, the encryption of this computer's copy
//! (pages::vault) and the backups (pages::backups).

use std::rc::Rc;

use anser_core::cache;
use nsh_base::theme;
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;
use crate::Sync;

/// Settings' tabs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Tab {
    #[default]
    General,
    Account,
    Data,
    Supported,
    Home,
    Sync,
    Assistants,
    /// admins only (pages::admin)
    Admin,
}

impl Tab {
    pub const ALL: [Tab; 8] = [Tab::General, Tab::Account, Tab::Data, Tab::Supported, Tab::Home, Tab::Sync, Tab::Assistants, Tab::Admin];

    pub fn label(self) -> &'static str {
        match self {
            Tab::General => "General",
            Tab::Account => "Account",
            Tab::Data => "Data sources",
            Tab::Supported => "Supported sources",
            Tab::Home => "Home",
            Tab::Sync => "Sync & storage",
            Tab::Assistants => "Assistants",
            Tab::Admin => "Admin",
        }
    }

    /// In a browser the server is the page's origin and nothing is kept on
    /// disk, so Sync & storage and the local Assistants have nothing to do.
    pub fn on_this_build(self) -> bool {
        !(crate::ui::WEB && matches!(self, Tab::Sync | Tab::Assistants))
    }

    /// `ANSER_DESKTOP_SETTINGS_TAB=sync` (dev and screenshot aid)
    fn from_env() -> Tab {
        let v = std::env::var("ANSER_DESKTOP_SETTINGS_TAB").unwrap_or_default().to_lowercase();
        Tab::ALL.into_iter().find(|t| !v.is_empty() && t.label().to_lowercase().starts_with(&v)).unwrap_or_default()
    }
}

#[derive(Clone, PartialEq)]
enum Conn {
    Idle,
    Running,
    Ok(String),
    Failed(String),
}

/// The page's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Set {
    pub tab: Signal<Tab>,
    accent: Signal<String>,
    server: Signal<String>,
    conn: Signal<Conn>,
    note: Signal<Option<String>>,
    pub(crate) src: super::sources::Src,
    /// European banks (the setup wizard has the same one)
    pub(crate) banks: crate::banklink::Links,
    pub mcp: super::assistants::Mcp,
    home: super::home_setup::Home,
    pub(crate) acct: super::account::Acct,
    adm: super::admin::Adm,
    vault: super::vault::Vault,
    bk: super::backups::Backups,
    /// Supported sources' open cards
    open: Signal<Vec<String>>,
}

impl Set {
    pub fn new() -> Self {
        let cfg = crate::theme::Config::load();
        Set {
            tab: signal(Tab::from_env()),
            accent: signal(if crate::theme::hex_ok(&cfg.accent) { cfg.accent } else { String::new() }),
            server: signal(cache::server_url()),
            conn: signal(Conn::Idle),
            note: signal(None),
            src: super::sources::Src::new(),
            banks: crate::banklink::Links::new(),
            mcp: super::assistants::Mcp::new(),
            home: super::home_setup::Home::new(),
            acct: super::account::Acct::new(),
            adm: super::admin::Adm::new(),
            vault: super::vault::Vault::new(),
            bk: super::backups::Backups::new(),
            open: signal(Vec::new()),
        }
    }

    fn test(self) {
        if self.conn.get_untracked() == Conn::Running {
            return;
        }
        let url = self.server.get_untracked().trim().to_string();
        self.conn.set(Conn::Running);
        ui::task(async move {
            // a bare host, or http:// to an https-only server: the address that answers
            #[cfg(target_family = "wasm")]
            let r: Result<Result<(String, std::time::Duration), String>, String> = {
                // the browser's server is the page's own
                let _ = &url;
                Ok(anser_core::sync::healthz(&url).map(|d| (url.clone(), d)).map_err(|e| format!("{e:#}")))
            };
            #[cfg(not(target_family = "wasm"))]
            let r = blocking(move || {
                let found = || -> anyhow::Result<_> {
                    let url = anser_core::sync::find_server(&url)?;
                    Ok((url.clone(), anser_core::sync::healthz(&url)?))
                };
                found().map_err(|e| format!("{e:#}"))
            }).await;
            self.conn.set(match r {
                Ok(Ok((url, d))) => {
                    let typed = self.server.get_untracked().trim().trim_end_matches('/').to_string();
                    if url != typed {
                        self.server.set(url.clone());
                        Conn::Ok(format!("{url} answered in {} ms (not {typed}: Save to keep it)", d.as_millis()))
                    } else {
                        Conn::Ok(format!("{url} answered in {} ms", d.as_millis()))
                    }
                }
                Ok(Err(e)) => Conn::Failed(e),
                Err(e) => Conn::Failed(format!("{e:?}")),
            });
        });
    }

    fn save(self) {
        let url = self.server.get_untracked().trim().to_string();
        self.note.set(Some(if url.is_empty() {
            "Enter a URL first.".into()
        } else {
            match cache::save_server_url(&url) {
                Ok(()) => format!("Saved. The next sync uses {url}."),
                Err(e) => format!("Could not save: {e:#}"),
            }
        }));
    }
}

impl Default for Set {
    fn default() -> Self {
        Self::new()
    }
}

/// What Settings reaches in the shell.
pub struct Hooks {
    /// save one theme.toml key and apply it
    pub look: Rc<dyn Fn(&str, toml::Value)>,
    pub zoom: Rc<dyn Fn(f32)>,
    pub sync_now: Rc<dyn Fn()>,
    /// the server fetches from the sources first, then a sync
    pub refresh_live: Rc<dyn Fn()>,
    /// this device paired (Doctor's checks are stale)
    pub paired: Rc<dyn Fn()>,
    pub doctor: Rc<dyn Fn()>,
    pub upload: Rc<dyn Fn()>,
    /// "Run setup again": the wizard
    pub setup: Rc<dyn Fn()>,
    /// none when the local copy can't be read: Settings still opens
    pub store: Option<Rc<crate::store::Store>>,
    pub dl: super::downloads::Dl,
    pub(crate) sync: Signal<Sync>,
}

/// Accent presets offered as swatches next to the hex field.
const SWATCHES: [&str; 6] = ["#7aa2f7", "#7dcfff", "#9ece6a", "#e0af68", "#f7768e", "#bb9af7"];

const KEYS: [(&str, &str); 13] = [
    ("Ctrl+1 … Ctrl+9", "Overview, Spending, Budgets, Travel, Transactions, Investments, Banks, Crypto, Investments › Broker"),
    ("Ctrl+K", "search and jump (command palette)"),
    ("Ctrl+B", "show or hide the sidebar"),
    ("Ctrl+Y", "Year in review"),
    ("Ctrl+U", "Upload"),
    ("Ctrl+,", "Settings"),
    ("Ctrl+R", "sync now"),
    ("Ctrl+H", "privacy: hide every amount"),
    ("Ctrl+T", "toggle dark / light"),
    ("Ctrl + / − / 0", "zoom in, out, back to 100%"),
    ("← →  or  [ ]", "Spending: previous / next month"),
    ("Enter", "a field: apply it (the accent, the server)"),
    ("Esc", "close the detail sheet"),
];

fn bytes(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1_048_575 => format!("{:.0} KB", n as f64 / 1024.),
        _ => format!("{:.1} MB", n as f64 / 1_048_576.),
    }
}

fn dir_size(p: &std::path::Path) -> u64 {
    std::fs::read_dir(p).map(|rd| rd.flatten().map(|e| match e.metadata() {
        Ok(m) if m.is_dir() => dir_size(&e.path()),
        Ok(m) => m.len(),
        Err(_) => 0,
    }).sum()).unwrap_or(0)
}

/// A labelled row of a settings card.
pub(super) fn row(label: &str, value: impl IntoElement) -> View {
    view().flex_row().flex_wrap().items_start().gap(px(12.0)).py(px(4.0))
        .child(ui::caption(label.to_owned()).w(px(150.0)).flex_shrink_0().pt(px(6.0)))
        .child(view().flex_1().min_w(px(220.0)).child(value))
}

pub(super) fn field(sig: Signal<String>, placeholder: &str, submit: impl Fn() + 'static) -> View {
    view().h(px(30.0)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(theme().input)
        .child(input().w_full().text_size(px(ts::BODY)).placeholder(placeholder.to_owned())
            .value(move || sig.get())
            .on_change(move |v: &str| sig.set(v.to_owned()))
            .on_submit(move |_: &str| submit()))
}

/// A choice button: checked when on.
pub(super) fn choice(label: &str, on: bool, press: impl Fn() + 'static) -> View {
    ui::button(label, on.then_some("check"), if on { Btn::Outline } else { Btn::Ghost }, press)
}

fn swatch(color: &str, on: bool, press: impl Fn() + 'static) -> View {
    let c = crate::ui::hex_color(color);
    view().w(px(22.0)).h(px(22.0)).rounded_full().bg(c).border_2()
        .border_color(if on { theme().foreground } else { theme().border })
        .cursor(Cursor::Pointer).on_press(move |_: &PressEvent| press())
}

pub fn render(set: Set, hooks: Hooks, dark: bool, synced: Option<i64>, caps: anser_core::capabilities::Capabilities) -> Vec<AnyElement> {
    let version = caps.server_version().map(String::from);
    let hooks = Rc::new(hooks);
    // who we are decides if Admin is a tab: ask once, whatever tab is open
    if !set.acct.asked() {
        set.acct.refresh();
    }
    let bar = dynamic(move || {
        let admin = set.acct.admin();
        let opts: Vec<(&str, Tab)> = Tab::ALL.iter().filter(|t| t.on_this_build() && (**t != Tab::Admin || admin)).map(|t| (t.label(), *t)).collect();
        // Admin is for admins: anyone else on it lands on General
        let on = if set.tab.get() == Tab::Admin && !admin { Tab::General } else { set.tab.get() };
        ui::segmented(&opts, on, move |t| {
            // the one-time key goes with its tab
            set.mcp.forget();
            set.tab.set(t)
        })
    });
    let body = dynamic(move || match set.tab.get() {
        Tab::General => general(set, &hooks, dark),
        Tab::Account => {
            // signing in: sync, and Doctor's checks are stale
            let h = hooks.clone();
            let setup = hooks.setup.clone();
            super::account::render(set.acct, Rc::new(move || {
                (h.paired)();
                (h.sync_now)();
            }), setup)
        }
        Tab::Data => view().gap(px(sp::M))
            .child(view().max_w(px(820.0)).child(crate::banklink::settings(set.banks, anser_core::base::get().country.clone().unwrap_or_default(), hooks.sync_now.clone())))
            .child(super::sources::render(set.src, hooks.sync_now.clone(), hooks.refresh_live.clone(), hooks.sync.get() == Sync::Running))
            .child(ui::section("Downloads", "new bank exports, suggested"))
            .child(hooks.dl.settings_card()),
        Tab::Supported => super::supported::render(set.src, set.open, &caps, super::supported::Go {
            set_up: Rc::new(move |k| {
                set.tab.set(Tab::Data);
                set.src.set_up(&k);
            }),
            upload: hooks.upload.clone(),
        }),
        t if !t.on_this_build() => general(set, &hooks, dark),
        Tab::Assistants => super::assistants::render(set.mcp),
        Tab::Home => match &hooks.store {
            Some(s) => super::home_setup::render(set.home, s, hooks.sync_now.clone()),
            None => ui::card().child(ui::caption_wrap("Your home's rows are read from your data: sync first.")),
        },
        Tab::Sync => sync_tab(set, &hooks, synced, version.clone()),
        Tab::Admin if set.acct.admin() => super::admin::render(set.adm, set.acct, Rc::new(move || set.src.refresh())),
        Tab::Admin => general(set, &hooks, dark),
    });
    vec![bar.into_element(), body.into_element()]
}

fn general(set: Set, hooks: &Rc<Hooks>, dark: bool) -> View {
    let cfg = crate::theme::Config::load();
    let look = |k: &'static str, v: toml::Value| {
        let h = hooks.clone();
        move || (h.look)(k, v.clone())
    };

    // mode: anything but dark or light is "system"
    let mode = cfg.mode.as_str();
    let system = !matches!(mode, "dark" | "light");
    let modes = view().flex_row().flex_wrap().items_center().gap(px(8.0))
        .child(choice("Dark", mode == "dark", look("mode", "dark".into())))
        .child(choice("Light", mode == "light", look("mode", "light".into())))
        .child(choice("System", system, look("mode", "system".into())))
        .when(system, |d| d.child(ui::caption(format!("follows the system: now {}", if dark { "dark" } else { "light" }))));

    // palettes: a mini card each, in the current mode, then the desktop's
    // (accent "matugen" in theme.toml: the desktop paints every color, so no
    // palette is on, and picking one hands the colors back to it)
    let whole_desktop = cfg.accent == "matugen";
    let desktop = crate::theme::desktop_accent(&cfg, dark);
    let palettes = view().flex_row().flex_wrap().gap(px(8.0)).children(crate::theme::PALETTES.iter().map(|&(id, label)| {
        let [bg, card, accent, chart] = crate::theme::preview(id, dark);
        let on = cfg.palette == id && !whole_desktop;
        let sw = view().flex_row().h(px(26.0)).w(px(64.0)).rounded(ui::r(6.0)).overflow_hidden().border_1().border_color(theme().border)
            .bg(ui::hex_color(&bg)).p(px(4.0)).gap(px(3.0))
            .child(view().flex_1().h_full().rounded(ui::r(3.0)).bg(ui::hex_color(&card)))
            .child(view().w(px(8.0)).h_full().rounded(ui::r(3.0)).bg(ui::hex_color(&accent)))
            .child(view().w(px(8.0)).h_full().rounded(ui::r(3.0)).bg(ui::hex_color(&chart)));
        let (pick, own) = (look("palette", id.into()), look("accent", "warm".into()));
        let press = move || {
            if whole_desktop {
                own();
            }
            pick();
        };
        view().gap(px(4.0)).p(px(5.0)).rounded(ui::r(8.0)).border_1()
            .border_color(if on { theme().primary } else { theme().primary.opacity(0.0) })
            .cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent)).on_press(move |_: &PressEvent| press())
            .child(sw)
            .child(ui::caption(label).text_center().text_color(if on { theme().foreground } else { theme().muted_foreground }))
    }));
    // the desktop's own: its background, its accent
    let palettes = palettes.when_some(crate::theme::desktop_preview(&cfg, dark), |d, [bg, card, c]| {
        let press = look("accent", "matugen".into());
        let sw = view().flex_row().h(px(26.0)).w(px(64.0)).rounded(ui::r(6.0)).overflow_hidden().border_1().border_color(theme().border)
            .bg(ui::hex_color(&bg)).p(px(4.0)).gap(px(3.0))
            .child(view().flex_1().h_full().rounded(ui::r(3.0)).bg(ui::hex_color(&card)))
            .child(view().w(px(8.0)).h_full().rounded(ui::r(3.0)).bg(ui::hex_color(&c)))
            .child(view().w(px(8.0)).h_full().rounded(ui::r(3.0)).bg(ui::hex_color(&c).opacity(0.5)));
        d.child(view().gap(px(4.0)).p(px(5.0)).rounded(ui::r(8.0)).border_1()
            .border_color(if whole_desktop { theme().primary } else { theme().primary.opacity(0.0) })
            .cursor(Cursor::Pointer).hover(|s| s.bg(theme().accent)).on_press(move |_: &PressEvent| press())
            .child(sw)
            .child(ui::caption("Desktop").text_center().text_color(if whole_desktop { theme().foreground } else { theme().muted_foreground })))
    });
    let palette_note = match cfg.palette.as_str() {
        _ if whole_desktop => Some("Every color comes from your desktop theme. Pick a palette to use its colors instead."),
        "glass" => Some("Glass's see-through window isn't in this app yet: its colors are."),
        "terminal" => Some("The terminal look's font and brackets take a restart to switch fully."),
        _ => None,
    };

    // accent: the theme's own, the desktop's, or a hex
    let accent = cfg.accent.as_str();
    let custom = crate::theme::hex_ok(accent);
    let apply_hex = {
        let h = hooks.clone();
        move || {
            let v = set.accent.get_untracked().trim().to_lowercase();
            if crate::theme::hex_ok(&v) {
                (h.look)("accent", v.into());
            }
        }
    };
    let swatches = view().flex_row().items_center().gap(px(8.0))
        .children(SWATCHES.iter().map(|hex| {
            let h = hooks.clone();
            swatch(hex, accent.eq_ignore_ascii_case(hex), move || {
                set.accent.set(hex.to_string());
                (h.look)("accent", (*hex).into());
            })
        }));
    let accents = view().gap(px(8.0))
        .child(view().flex_row().flex_wrap().gap(px(8.0))
            .child(choice("Theme's own", accent == "warm", look("accent", "warm".into())))
            .when(desktop.is_some(), |d| d.child(choice("Desktop accent", accent == "matugen-accent", look("accent", "matugen-accent".into()))))
            .child(choice("Custom", custom, apply_hex.clone())))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(view().w(px(130.0)).child(field(set.accent, "#rrggbb", apply_hex.clone())))
            .child(ui::button("Apply", None, Btn::Outline, apply_hex))
            .child(swatches));

    // zoom
    let z = |d: f32| {
        let h = hooks.clone();
        move || (h.zoom)(d)
    };
    let zoom = view().flex_row().items_center().gap(px(8.0))
        .child(ui::button("−", None, Btn::Outline, z(crate::zoom::get() - crate::zoom::STEP)))
        .child(text(format!("{:.0}%", crate::zoom::get() * 100.)).w(px(48.0)).text_center().text_size(px(ts::BODY)).tabular_nums())
        .child(ui::button("+", None, Btn::Outline, z(crate::zoom::get() + crate::zoom::STEP)))
        .child(ui::button("Reset", None, Btn::Ghost, z(1.0)))
        .child(ui::caption("Ctrl + / − / 0"));

    let (found, source) = crate::theme::desktop_source(&cfg);
    let source_line = view().flex_row().items_start().gap(px(8.0)).pt(px(6.0))
        .child(ui::dot(if found { ui::money_in() } else { theme().muted_foreground }, 8.0))
        .child(ui::caption_wrap(source).flex_1().min_w(px(0.0)));
    let logos = cfg.logos;
    let logos_row = view().flex_row().items_center().gap(px(8.0))
        .child(choice("On", logos, look("logos", true.into())))
        .child(choice("Off", !logos, look("logos", false.into())))
        .child(ui::caption(if logos { "single-colour, they follow the theme" } else { "initials instead" }));

    let appearance = ui::card().gap(px(4.0))
        .child(row("Mode", modes))
        .child(row("Theme", view().gap(px(6.0)).child(palettes).when_some(palette_note, |d, n| d.child(ui::caption_wrap(n)))))
        .child(row("Accent", accents))
        .child(row("Zoom", zoom))
        // a browser can't read the desktop's colors.toml or matugen's JSON
        .when(!ui::WEB, |d| d.child(row("Desktop theme source", source_line)))
        .child(row("Logos", logos_row))
        .child(ui::caption_wrap(if ui::WEB { "Applied live and kept in this browser. Money in and out stay green and red whatever the accent." } else { "Applied live and saved to theme.toml. Money in and out stay green and red whatever the accent." }).pt(px(6.0)));

    let keys = ui::card().gap(px(2.0)).children(KEYS.iter().map(|(k, what)| {
        view().flex_row().items_start().gap(px(12.0)).py(px(3.0))
            .child(view().flex_row().w(px(130.0)).flex_shrink_0().child(ui::kbd(k)))
            .child(ui::caption_wrap(*what).flex_1().min_w(px(0.0)))
    }));

    view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
        .child(view().flex_1().min_w(crate::shell::fit(420.)).gap(px(sp::M)).child(ui::section("Appearance", if ui::WEB { "this browser" } else { "theme.toml" })).child(appearance))
        .when(ui::show_shortcuts(), |d| d.child(view().flex_1().min_w(px(320.0)).gap(px(sp::M)).child(ui::section("Keys", "everything is reachable from the keyboard")).child(keys)))
}

fn sync_tab(set: Set, hooks: &Rc<Hooks>, synced: Option<i64>, version: Option<String>) -> View {
    if crate::store::demo() {
        return ui::card().gap(px(4.0)).max_w(px(760.0)).child(ui::title("The demo has no server"))
            .child(ui::caption_wrap("The demo household is made up and built in: nothing syncs. Leave the demo for your own copy, its server and its sync."))
            .child(view().flex_row().child(ui::button("Leave the demo", None, Btn::Outline, crate::accounts_menu::leave_demo)));
    }
    let conn = match set.conn.get() {
        Conn::Idle => None,
        Conn::Running => Some(ui::caption("testing…")),
        Conn::Ok(s) => Some(ui::caption_wrap(s).text_color(ui::money_in())),
        Conn::Failed(s) => Some(ui::caption_wrap(s).text_color(ui::money_out())),
    };
    let env = std::env::var("ANSER_SERVER").ok();
    let doctor = hooks.doctor.clone();
    let server = ui::card().gap(px(4.0))
        .child(row("URL", field(set.server, "https://your-server.tailXXXX.ts.net:8787", move || set.save())))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(ui::button("Save", None, Btn::Outline, move || set.save()))
            .child(ui::button(if set.conn.get() == Conn::Running { "Testing…" } else { "Test connection" }, Some("globe"), Btn::Outline, move || set.test()))
            .child(ui::button("Doctor…", None, Btn::Ghost, move || doctor()))
            .when_some(conn, |d, c| d.child(c)))
        .when_some(set.note.get(), |d, n| d.child(ui::caption_wrap(n)))
        .child(row("In use", ui::caption(cache::server_url()).text_color(theme().foreground)))
        .child(row("App", ui::caption(anser_core::VERSION)))
        .when_some(version, |d, v| d.child(row("Server", ui::caption(v))))
        .child(row("Saved in", ui::caption_wrap(cache::server_file().display().to_string())))
        .when_some(env, |d, e| d.child(ui::caption_wrap(format!("$ANSER_SERVER is set ({e}) and wins over the file for this session."))
            .text_color(ui::tok("warning"))))
        .child(ui::caption_wrap("Not affiliated with the banks, brokers or brands shown: logos only mark where your data comes from. Not financial advice. Never places trades or moves money.").pt(px(6.0)));

    let last = match hooks.sync.get() {
        Sync::Running => ui::caption("syncing…"),
        Sync::Failed(e) => ui::caption_wrap(format!("failed: {}", e.chars().take(160).collect::<String>())).text_color(ui::money_out()),
        Sync::Idle => match synced {
            Some(ms) => {
                let at = chrono::DateTime::from_timestamp_millis(ms).map(|d| d.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
                ui::caption(format!("{} · {at}", crate::ago(ms))).text_color(theme().foreground)
            }
            None => ui::caption("never"),
        },
    };
    let dir = cache::dir();
    let sync_now = hooks.sync_now.clone();
    let running = hooks.sync.get() == Sync::Running;
    let sync = ui::card().gap(px(4.0))
        .child(row("Last sync", last))
        .child(row("Cache", ui::caption_wrap(dir.display().to_string())))
        .child(row("Size", ui::caption(bytes(dir_size(&dir))).text_color(theme().foreground)))
        .child(view().flex_row().pt(px(4.0)).child(ui::button(if running { "Syncing…" } else { "Sync now" }, Some("rotate-cw"), Btn::Outline, move || sync_now())))
        .child(ui::caption_wrap("Syncs by itself when the copy is over an hour old, and with Ctrl+R. The cache is a full replica; delete it to start over.").pt(px(4.0)));

    let (resync, synced_hook) = (hooks.sync_now.clone(), hooks.sync_now.clone());
    let column = |w: f32| view().flex_1().min_w(px(w)).gap(px(sp::M));
    view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
        .child(column(420.0)
            .child(ui::section("Server", "where the replica syncs from")).child(server)
            .child(ui::section("Sync", "this computer's copy")).child(sync))
        .child(column(420.0)
            .child(ui::section("This computer's copy", "encryption at rest")).child(super::vault::card(set.vault, resync))
            .child(super::backups::render(set.bk, set.acct.admin(), synced_hook)))
}

#[cfg(test)]
mod tests {
    use super::{SWATCHES, bytes};

    #[test]
    fn sizes_and_swatches() {
        assert_eq!(bytes(512), "512 B");
        assert_eq!(bytes(2048), "2 KB");
        assert_eq!(bytes(3 * 1_048_576), "3.0 MB");
        assert!(SWATCHES.iter().all(|h| crate::theme::hex_ok(h)));
    }
}
