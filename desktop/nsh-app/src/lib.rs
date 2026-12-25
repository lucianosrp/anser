//! The NSH desktop and web clients share their pages and anser-core data.
//!
//! The shell includes the sidebar, the
//! header (title, the local copy's state as a pill that syncs, privacy and
//! dark / light), the keyboard (Ctrl+1…9, Ctrl+Y, Ctrl+U, Ctrl+, for pages;
//! Ctrl+R sync; Ctrl+K the search palette, palette.rs; Ctrl+H privacy;
//! Ctrl+T dark / light), the theme from theme.toml, the unlock screen for a
//! passphrase copy (unlock.rs), and the sync of the local copy.
//!
//! The shell's chrome is in `shell` (the sidebar and its icon rail, the compact
//! phone layout's tab bar) and `accounts_menu` (switching accounts).

// the web build stubs out what only a desktop has (see web.rs)
#![cfg_attr(target_family = "wasm", allow(dead_code, unused_imports))]

#[cfg_attr(target_family = "wasm", path = "accounts_menu_web.rs")]
pub mod accounts_menu;
pub mod banklink;
pub mod code_cells;
pub mod category;
pub mod charts;
pub mod filterbar;
#[cfg(not(target_family = "wasm"))]
pub mod downloads;
#[cfg(not(target_family = "wasm"))]
pub mod formats;
pub mod fmt;
pub mod history;
pub mod icon;
pub mod logo;
pub mod map;
pub mod onboarding;
pub mod pages;
pub mod palette;
pub mod saved;
pub mod saving;
pub mod schedule;
pub mod shell;
pub mod store;
pub mod theme;
pub mod ui;
#[cfg_attr(target_family = "wasm", path = "unlock_web.rs")]
pub mod unlock;
#[cfg(target_family = "wasm")]
pub mod web;
pub mod zoom;

use crate::zoom::px;
use std::rc::Rc;

use nsh_base::theme as current_theme;
use nsh_core::{element::desktop::window as app_window, prelude::*};

use pages::{Page, projection::Growth};
use store::{Missing, Store};
use ui::{sp, ts};
#[cfg(target_family = "wasm")]
use crate::ui::blocking;

#[native_module("anser/native")]
fn native(registry: &mut Registry) {
    registry.register::<App>();
}

/// Pulling a fresh copy from the server.
#[derive(Clone, PartialEq)]
pub(crate) enum Sync {
    Idle,
    Running,
    Failed(String),
}

/// Asking the sources themselves for new data (Ctrl+Shift+K): the server
/// fetches from the exchanges and the broker, then the app syncs.
#[derive(Clone, PartialEq)]
pub(crate) enum Live {
    Idle,
    Running,
    /// it went through: said for a moment
    Done(String),
    /// (what the pill says, why): stays until it is pressed
    Failed(String, String),
}

/// How long "All sources updated" stays.
const LIVE_NOTE: std::time::Duration = std::time::Duration::from_secs(15);

/// The app's state: what a key, a click or a load changes.
#[derive(Clone, Copy)]
struct Ui {
    page: Signal<Page>,
    /// None while the copy loads
    store: Signal<Option<Result<Rc<Store>, Missing>>>,
    private: Signal<bool>,
    growth: Signal<Growth>,
    zoom: Signal<f32>,
    txn: pages::transactions::Txn,
    shared: pages::shared::Shared,
    spend: pages::spending::Spend,
    bud: pages::budgets::Bud,
    subs: pages::subscriptions::Subs,
    cf: pages::cashflow::Cf,
    inv: pages::invest::Inv,
    trav: pages::travel::Trav,
    rev: pages::review::Rev,
    lock: unlock::Lock,
    cov: pages::coverage::Cov,
    up: pages::upload::Up,
    cats: pages::categories::Cats,
    sync: Signal<Sync>,
    live: Signal<Live>,
    /// asked for while a sync ran: run when it ends
    asked: Signal<schedule::Asked>,
    /// the minute now: what says "x min ago" follows it
    clock: Signal<i64>,
    /// when a pull last worked, and last failed (ms)
    pulled: Signal<Option<i64>>,
    failed: Signal<Option<i64>>,
    doc: pages::doctor::Doc,
    set: pages::settings::Set,
    /// the first-run setup wizard, over the whole window while it is open
    wiz: onboarding::Wiz,
    dl: pages::downloads::Dl,
    /// bumps when the look changes in Settings (every page redraws)
    look: Signal<u32>,
    palette: palette::Pal,
    shell: shell::Shell,
}

impl Ui {
    fn go(self, p: Page) {
        if p != Page::Settings && self.page.get_untracked() == Page::Settings {
            // a new MCP key's secret does not outlive the page
            self.set.mcp.forget();
        }
        self.txn.close();
        self.shared.close();
        // the old Broker page: Investments with the broker picked
        let p = match p {
            Page::Broker => {
                self.inv.show(Some(anser_core::portfolio::Account::Ibkr));
                Page::Investments
            }
            Page::Investments if self.page.get_untracked() != Page::Investments => {
                self.inv.holding.set(None);
                p
            }
            p => p,
        };
        self.page.set(p);
    }

    /// Pull a fresh copy from the server, then show it (Ctrl+R, the status
    /// pill, Doctor). Never in the demo, nor while the copy is locked. While
    /// one runs, another follows it: what was just uploaded or changed may be
    /// missing from it.
    fn sync_now(self) {
        if store::demo() || anser_core::replica::locked() {
            return;
        }
        if self.sync.get_untracked() == Sync::Running {
            self.asked.update(|a| a.sync = true);
            return;
        }
        anser_core::signin::user_action();
        self.pull(false);
    }

    /// The pull itself. `auto`: nobody asked for it (see [`Ui::tick`]).
    fn pull(self, auto: bool) {
        self.asked.update(|a| a.sync = false);
        self.sync.set(Sync::Running);
        ui::task(async move {
            #[cfg(not(target_family = "wasm"))]
            match blocking(|| anser_core::sync::pull().map_err(|e| format!("{e:#}"))).await {
                Ok(Ok(_)) => {
                    self.sync.set(Sync::Idle);
                    if auto {
                        match read_copy().await {
                            Ok(s) => self.arrived(s),
                            Err(_) => self.failed.set(Some(now_ms())),
                        }
                    } else {
                        self.worked();
                        load(self);
                    }
                }
                Ok(Err(e)) => self.sync_failed(e, auto),
                Err(e) => self.sync_failed(format!("{e:?}"), auto),
            }
            // the browser has no copy to pull into: fetch the data again and
            // swap it in; when that fails, what is on the page stays
            #[cfg(target_family = "wasm")]
            match store::load_web().await {
                Ok(s) => {
                    self.sync.set(Sync::Idle);
                    if auto {
                        self.arrived(Rc::new(s));
                    } else {
                        self.worked();
                        show(self, Ok(Rc::new(s)));
                        // a new version was installed: the page starts it
                        // (not after an automatic pull: a reload loses the page)
                        if web::outdated().await {
                            let _ = anser_core::sync::pull();
                        }
                    }
                }
                Err(Missing::NoCopy(e)) if !e.is_empty() => self.sync_failed(e, auto),
                Err(_) => self.sync_failed(anser_core::signin::NOT_SIGNED_IN.into(), auto),
            }
            self.doc.synced();
            self.sync_next();
        });
    }

    fn worked(self) {
        self.pulled.set(Some(now_ms()));
        self.failed.set(None);
    }

    /// The copy an automatic pull brought. If something opened meanwhile it
    /// is left for a later tick, not taken from under them.
    fn arrived(self, s: Rc<Store>) {
        if self.may_show() {
            self.worked();
            show(self, Ok(s));
        }
    }

    fn may_show(self) -> bool {
        let open = self.wiz.open.get_untracked() || self.txn.is_open() || self.shared.is_open() || self.palette.is_open() || self.shell.sheet_open();
        schedule::may_show(self.page.get_untracked(), open)
    }

    /// Every few seconds: the age on the pill follows the clock, and an old
    /// copy is pulled by itself. Not a user action: a signed-out device stays
    /// quiet.
    fn tick(self) {
        let now = now_ms();
        if self.clock.get_untracked() != now / 60_000 {
            self.clock.set(now / 60_000);
        }
        if !self.may_show() {
            return;
        }
        let (loaded, locked, copy) = self.store.with_untracked(|s| match s {
            Some(Ok(s)) => (true, false, s.bundle.generated_at()),
            Some(Err(m)) => (true, *m == Missing::Locked, None),
            None => (false, false, None),
        });
        #[cfg(target_family = "wasm")]
        let hidden = web::hidden();
        #[cfg(not(target_family = "wasm"))]
        let hidden = false;
        let auto = schedule::Auto {
            loaded,
            demo: store::demo(),
            busy: self.sync.get_untracked() == Sync::Running,
            locked: locked || anser_core::replica::locked(),
            signed_out: anser_core::signin::needed(),
            setup: self.wiz.open.get_untracked(),
            hidden,
            copy,
            pulled: self.pulled.get_untracked(),
            failed: self.failed.get_untracked(),
        };
        if auto.due(now) {
            self.pull(true);
        }
    }

    /// The run asked for during the one that just ended.
    fn sync_next(self) {
        match schedule::next(self.asked.get_untracked(), anser_core::signin::needed()) {
            schedule::Next::Nothing => self.asked.set(Default::default()),
            schedule::Next::Sync => self.sync_now(),
            schedule::Next::Live => self.refresh_live(),
        }
    }

    /// Have the server fetch from the exchanges, the broker and the price
    /// feeds now, then pull the result (Ctrl+Shift+K). A plain sync only
    /// brings what the server already has.
    fn refresh_live(self) {
        if signed_out(self) {
            return self.wiz.open_sign_in_again();
        }
        if store::demo() || anser_core::replica::locked() {
            return;
        }
        if self.sync.get_untracked() == Sync::Running {
            // one asking the accounts right now answers this too
            if self.live.get_untracked() != Live::Running {
                self.asked.update(|a| a.live = true);
            }
            return;
        }
        self.asked.update(|a| a.live = false);
        anser_core::signin::user_action();
        self.sync.set(Sync::Running);
        self.live.set(Live::Running);
        ui::task(async move {
            let done = live_result(anser_core::client::refresh_live().await);
            if matches!(done, Live::Done(_)) {
                let shown = done.clone();
                set_timeout(LIVE_NOTE, move || if self.live.get_untracked() == shown { self.live.set(Live::Idle) });
            }
            self.live.set(done);
            // each source's last error, on Settings › Data sources
            self.set.src.refresh();
            self.sync.set(Sync::Idle);
            self.sync_now();
        });
    }

    /// The sync status was pressed (or Ctrl+R): a sync, or the sign-in when
    /// that is what the last one was missing, or the sources when one of
    /// them couldn't be fetched.
    pub(crate) fn sync_pressed(self) {
        if signed_out(self) {
            self.wiz.open_sign_in_again();
        } else if matches!(self.live.get_untracked(), Live::Failed(..)) && self.sync.get_untracked() == Sync::Idle {
            self.live.set(Live::Idle);
            self.set.tab.set(pages::settings::Tab::Data);
            self.go(Page::Settings);
        } else {
            self.sync_now();
        }
    }

    /// A pull failed. With no copy to show, the wizard: on its sign-in step when
    /// the server turned this device away, else from the welcome. An
    /// automatic pull only says so on the pill: the wizard would cover the page.
    fn sync_failed(self, e: String, auto: bool) {
        self.sync.set(Sync::Failed(e));
        self.failed.set(Some(now_ms()));
        if auto {
            return;
        }
        if matches!(self.store.get_untracked(), Some(Err(Missing::NoCopy(w))) if w.is_empty()) && !store::demo() {
            if anser_core::signin::needed() {
                self.wiz.open_sign_in();
            } else {
                self.wiz.open_once();
            }
        }
    }

    /// What the Upload page asks of the app.
    fn upload_hooks(self) -> pages::upload::Hooks {
        pages::upload::Hooks {
            saved: std::rc::Rc::new(move || self.sync_now()),
            // Which banks are supported?: Settings, on that tab
            supported: std::rc::Rc::new(move || {
                self.set.tab.set(pages::settings::Tab::Supported);
                self.go(Page::Settings);
            }),
        }
    }

    fn toggle_private(self) {
        let on = !self.private.get_untracked();
        fmt::set_private(on);
        self.private.set(on);
        theme::save_key("privacy", on.into());
    }

    /// Ctrl +/-: a step; Ctrl 0: back to 100%. Saved to theme.toml.
    fn set_zoom(self, z: f32) {
        let z = zoom::set(z);
        theme::save_key("zoom", toml::Value::Float(z as f64));
        apply_tokens(&theme::Config::load());
        self.zoom.set(z);
    }

    /// Settings changed the look: save the key, apply it, draw again.
    fn set_look(self, key: &str, value: toml::Value) {
        theme::save_key(key, value);
        let cfg = theme::Config::load();
        match key {
            "mode" => {
                set_color_scheme(theme::appearance(&cfg.mode));
            }
            "palette" => {
                theme::set_terminal(cfg.palette == "terminal");
                if theme::terminal() {
                    for face in theme::TERMINAL_FONTS {
                        let _ = nsh_core::element::register_font(face);
                    }
                }
            }
            "logos" => logo::set_on(cfg.logos),
            _ => {}
        }
        apply_tokens(&cfg);
        self.look.update(|n| *n += 1);
    }

    fn toggle_dark(self) {
        // from what is on the screen now, also when that follows the system
        let mode = if dark() { "light" } else { "dark" };
        set_color_scheme(theme::appearance(mode));
        theme::save_key("mode", mode.into());
    }

    /// Settings, Account.
    fn open_account(self) {
        self.set.tab.set(pages::settings::Tab::Account);
        self.go(Page::Settings);
    }

    /// Visible with what the server has (every page until the copy loads).
    fn visible(self, p: Page) -> bool {
        self.store.with(|s| match s {
            Some(Ok(s)) => p.visible_with(&anser_core::capabilities::Capabilities::of(&s.bundle)),
            _ => true,
        })
    }
}

#[component]
pub fn App() -> impl IntoElement {
    // the web build: fetch hooks and the origin as the server, before anything asks
    #[cfg(target_family = "wasm")]
    web::install();
    let cfg = theme::Config::load();
    zoom::set(cfg.zoom);
    theme::set_terminal(cfg.palette == "terminal");
    if theme::terminal() {
        // the terminal look's font: text naming it lays out with it once it lands
        for face in theme::TERMINAL_FONTS {
            let _ = nsh_core::element::register_font(face);
        }
    }
    apply_tokens(&cfg);
    set_color_scheme(theme::appearance(&cfg.mode));
    fmt::set_private(cfg.privacy);
    logo::set_on(cfg.logos);
    let page = signal(Page::first());
    let zoom_signal = signal(zoom::get());
    let set = pages::settings::Set::new();
    let ui = Ui {
        page,
        store: signal(None),
        private: signal(cfg.privacy),
        growth: signal(Growth::default()),
        zoom: zoom_signal,
        txn: pages::transactions::Txn::new(page),
        shared: pages::shared::Shared::new(),
        spend: pages::spending::Spend::new(),
        bud: pages::budgets::Bud::new(),
        subs: pages::subscriptions::Subs::new(),
        cf: pages::cashflow::Cf::new(),
        inv: pages::invest::Inv::new(),
        trav: pages::travel::Trav::new(),
        rev: pages::review::Rev::new(),
        lock: unlock::Lock::new(),
        cov: pages::coverage::Cov::new(),
        up: pages::upload::Up::new(),
        cats: pages::categories::Cats::new(),
        sync: signal(Sync::Idle),
        live: signal(Live::Idle),
        asked: signal(Default::default()),
        clock: signal(now_ms() / 60_000),
        pulled: signal(None),
        failed: signal(None),
        doc: pages::doctor::Doc::new(),
        set,
        wiz: onboarding::Wiz::new(set.acct, set.banks),
        dl: pages::downloads::Dl::new(),
        look: signal(0),
        palette: palette::Pal::new(),
        shell: shell::Shell::new(zoom_signal, cfg.sidebar_collapsed),
    };
    onboarding::install(onboarding::Hooks {
        synced: Rc::new(move || ui.sync_now()),
        signed_in: Rc::new(move || {
            ui.set.acct.signed_in_again();
            ui.sync_now();
        }),
        upload: Rc::new(move || ui.go(Page::Upload)),
        closed: Rc::new(move || {
            ui.set.acct.refresh();
            // a copy the wizard's sync or sign-in brought: read it
            if !matches!(ui.store.get_untracked(), Some(Ok(_))) {
                load(ui);
            }
        }),
    });
    pages::split::on_saved(Rc::new(move || ui.sync_now()));
    accounts_menu::adding_at_start(ui);
    // dev/screenshot aid: ANSER_DESKTOP_ONBOARDING=1 (or a step key) opens the wizard;
    // so does leaving the demo with "Set up for real"
    if onboarding::dev_aid().is_some() || (std::env::var_os(accounts_menu::SETUP_ENV).is_some() && !store::demo()) {
        ui.wiz.open_fresh(true);
    }
    keys(ui);
    load(ui);
    // short, so a tab shown again (or a computer woken) is soon up to date
    set_interval(std::time::Duration::from_secs(5), move || ui.tick());
    // the profile, for the avatar in the sidebar (Settings › Account reuses it)
    ui.set.acct.refresh();
    ui.dl.start();
    // the browser's Back and Forward walk the pages
    #[cfg(target_family = "wasm")]
    history::install(ui);
    app_window()
        .id("main")
        .title("Anser")
        .default_size(nsh_core::geometry::Size::new(px(shell::first_size().0 as f32), px(shell::first_size().1 as f32)))
        // in a `dynamic` that reads the theme: `set_tokens` lands after the
        // first build, and the colors read while building must follow it
        .content(move || {
            dynamic(move || {
                // every length is built at the zoom: a change builds again
                let _ = ui.zoom.get();
                let t = current_theme();
                // the phone layout: a tab bar in place of the sidebar
                let compact = ui.shell.compact.get();
                // the setup wizard owns the whole window: no sidebar, tab bar or banners
                if ui.wiz.is_open() {
                    let _ = ui.look.get();
                    ui::set_dark(dark());
                    return vec![view().flex_1().w_full().h_full().bg(t.background).text_color(t.foreground)
                        .child(onboarding::render(ui.wiz)).into_element()];
                }
                vec![view()
                    .flex_1()
                    .w_full()
                    .h_full()
                    .when(!compact, |v| v.flex_row())
                    .bg(t.background)
                    .text_color(t.foreground)
                    .when(!compact, |v| v.child(shell::sidebar(ui)))
                    .child(main(ui))
                    .when(compact, |v| v.child(shell::tab_bar(ui)))
                    .child(accounts_menu::add_sheet(ui))
                    .child(pages::shared::detail(ui.shared, move || {
                        // tracked: privacy masks what the sheet says too
                        let _ = ui.private.get();
                        ui.store.get_untracked().and_then(Result::ok)
                    }, Rc::new(move || ui.sync_now())))
                    .child(pages::upload::drag_overlay(ui.up.over))
                    // last, so it paints over the page
                    .child(ui.dl.banner(
                        std::rc::Rc::new(move |paths| {
                            ui.go(Page::Upload);
                            ui.up.add(paths, ui.upload_hooks());
                        }),
                        std::rc::Rc::new(move |paths| {
                            ui.go(Page::Upload);
                            ui.up.add_held(paths, ui.upload_hooks());
                        }),
                    ))
                    .child(ui.palette.view(ui))
                    // files dropped anywhere: the Upload page takes them
                    .on_file_drag_enter(move |_: &FileDragEvent| ui.up.over.set(true))
                    .on_file_drag_leave(move || ui.up.over.set(false))
                    .on_file_drop(move |e: &FileDropEvent| {
                        ui.up.over.set(false);
                        let paths: Vec<_> = e.uris.iter().filter_map(|u| pages::upload::model::path_of_uri(u)).collect();
                        if !paths.is_empty() {
                            ui.go(Page::Upload);
                            ui.up.add(paths, ui.upload_hooks());
                        }
                    })
                    .into_element()]
            })
        })
}

/// The theme's tokens (their rem follows the zoom).
fn apply_tokens(cfg: &theme::Config) {
    match nsh_base::tokens_of(Some(&theme::tokens_json(cfg))) {
        Ok(tokens) => nsh_core::element::set_tokens(tokens),
        Err(e) => log::warn!("theme: {e}"),
    }
}

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// The local copy, read off the UI thread.
async fn read_copy() -> Result<Rc<Store>, Missing> {
    #[cfg(not(target_family = "wasm"))]
    let loaded = blocking(store::load).await;
    // the page fetches its data in the browser (no threads, no SQLite)
    #[cfg(target_family = "wasm")]
    let loaded: Result<Result<Store, Missing>, String> = Ok(store::load_web().await);
    match loaded {
        Ok(Ok(s)) => Ok(Rc::new(s)),
        Ok(Err(m)) => Err(m),
        Err(e) => Err(Missing::NoCopy(format!("{e:?}"))),
    }
}

/// Reads the local copy, then shows it.
fn load(ui: Ui) {
    ui::task(async move {
        let s = read_copy().await;
        // the web build's data is as fetched: that was a pull
        if cfg!(target_family = "wasm") && s.is_ok() {
            ui.worked();
        }
        // a copy over an hour old (or none): pull a fresh one, once
        // (the web build fetched it just now)
        let stale = !cfg!(target_family = "wasm") && match &s {
            Ok(st) => schedule::stale(st.bundle.generated_at(), now_ms()),
            Err(_) => true,
        };
        show(ui, s);
        if stale && !STARTED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            ui.sync_now();
        }
    });
}

/// Puts loaded data (or why there is none) on the pages.
fn show(ui: Ui, s: Result<Rc<Store>, Missing>) {
    if let Ok(st) = &s {
        ui.bud.budgets.set(st.budgets.clone());
        ui.cf.load(st.calendar.clone());
        ui.inv.load(&st.bundle);
        ui.shared.load(&st.bundle);
    }
    // an empty server (no data, no configured source, onboarding not done): the wizard, once
    if let Ok(st) = &s {
        if !store::demo() && wizard_due(&st.bundle) {
            ui.wiz.open_once();
        }
    }
    // the browser turned away (401): the sign-in screen, first
    #[cfg(target_family = "wasm")]
    if matches!(&s, Err(Missing::NoCopy(w)) if w.is_empty()) && !store::demo() && anser_core::signin::needed() {
        ui.wiz.open_sign_in();
    }
    // the new copy numbers its rows and trips anew: what is open follows
    let old = ui.store.get_untracked().and_then(Result::ok);
    match (&old, &s) {
        (Some(old), Ok(new)) => {
            ui.txn.carry(&old.ledger, &new.ledger);
            ui.trav.carry(&old.trip_list, &new.trip_list);
        }
        _ => {
            ui.txn.close();
            ui.trav.open.set(None);
        }
    }
    let new = s.as_ref().ok().cloned();
    ui.store.set(Some(s));
    if let (Some(old), Some(new)) = (old, new) {
        ui.palette.carry(ui, &old, &new);
    }
}

/// Is the server empty, so the wizard opens by itself? (`should_run`: no
/// data, nothing configured, onboarding not finished.)
fn wizard_due(bundle: &anser_core::Bundle) -> bool {
    let caps = anser_core::capabilities::Capabilities::of(bundle);
    let has_data = caps.sources.iter().any(|s| s.has_data);
    let configured = caps.sources.iter().any(|s| s.configured && s.kind != "bank" && s.kind != "card" && s.group != "funds" && s.kind != "crypto_wallet");
    let step = bundle.str(&["profile", "onboarding_step"]);
    caps.known && anser_core::onboarding::should_run(has_data, configured, step)
}

/// The start-up sync ran (a failed sync's reload must not start another).
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn keys(ui: Ui) {
    for (i, p) in Page::NUMBERED.iter().copied().enumerate() {
        on_key(&format!("ctrl+{}", i + 1), move |_| ui.go(p));
    }
    on_key("ctrl+y", move |_| ui.go(Page::Review));
    on_key("ctrl+r", move |_| ui.sync_pressed());
    on_key("ctrl+shift+k", move |_| ui.refresh_live());
    on_key("ctrl+u", move |_| ui.go(Page::Upload));
    on_key("ctrl+,", move |_| ui.go(Page::Settings));
    on_key("ctrl+k", move |_| if !ui.wiz.open.get_untracked() { ui.palette.toggle(ui) });
    // the setup wizard's Enter (its primary button) and Esc (Back)
    on_key("enter", move |_| if ui.wiz.open.get_untracked() { ui.wiz.primary() });
    on_key("escape", move |_| if ui.wiz.open.get_untracked() { ui.wiz.go_back() });
    on_key("ctrl+h", move |_| ui.toggle_private());
    on_key("ctrl+t", move |_| ui.toggle_dark());
    on_key("ctrl+b", move |_| ui.shell.toggle_rail());
    on_key("ctrl+plus", move |_| ui.set_zoom(zoom::get() + zoom::STEP));
    on_key("ctrl+shift+plus", move |_| ui.set_zoom(zoom::get() + zoom::STEP));
    on_key("ctrl+minus", move |_| ui.set_zoom(zoom::get() - zoom::STEP));
    on_key("ctrl+0", move |_| ui.set_zoom(1.));
    // Spending: the month before / after
    for (k, step) in [("left", -1), ("[", -1), ("right", 1), ("]", 1)] {
        on_key(k, move |_| {
            if ui.page.get_untracked() == Page::Spending
                && let Some(Ok(s)) = ui.store.get_untracked()
            {
                ui.spend.step(&s, step);
            }
        });
    }
}

// ---------------------------------------------------------------------------
// the header and the page
// ---------------------------------------------------------------------------

/// What the server's answer to a live refresh says on the pill.
fn live_result(r: Result<anser_core::client::RefreshReport, String>) -> Live {
    match r {
        Err(e) => Live::Failed("Refresh failed".into(), e),
        Ok(r) if r.sources.iter().all(|s| s.ok) => Live::Done(r.summary()),
        Ok(r) => {
            let failed: Vec<&str> = r.sources.iter().filter(|s| !s.ok).map(|s| s.name()).collect();
            let label = if let [one] = failed[..] { format!("{one} not updated") } else { format!("{} sources not updated", failed.len()) };
            Live::Failed(label, r.problems())
        }
    }
}

/// The sync pill's state: its dot's color, what it says, and its tooltip.
/// The last sync was turned away: the server doesn't know this device (it
/// was signed out from another one, say).
fn signed_out(ui: Ui) -> bool {
    matches!(ui.sync.get(), Sync::Failed(_)) && anser_core::signin::needed() && !store::demo()
}

pub(crate) fn sync_status(ui: Ui) -> (AdaptiveColor, String, String) {
    let live = ui.live.get();
    // drawn again each minute: the copy's age
    let _ = ui.clock.get();
    match ui.sync.get() {
            _ if store::demo() => (ui::tok("warning"), anser_core::demo::LABEL.to_owned(),
                "Demo data: the demo household, made up. Leave the demo for your own copy (the account menu).".to_owned()),
            Sync::Running if live == Live::Running => (current_theme().muted_foreground, "Asking your accounts…".to_owned(),
                "The server is fetching from the exchanges, the broker and the price feeds. This can take a minute.".to_owned()),
            Sync::Running => (current_theme().muted_foreground, "Syncing…".to_owned(), "Pulling a fresh copy from the server.".to_owned()),
            Sync::Failed(_) if signed_out(ui) => (ui::tok("warning"), "Signed out: sign in".to_owned(),
                "The server doesn't know this device any more, so the copy here no longer updates. Press to sign in again.".to_owned()),
            Sync::Failed(e) => (ui::money_out(), "Sync failed".to_owned(), format!("{e}. Press to try again, or open Doctor.")),
            Sync::Idle if matches!(live, Live::Done(_) | Live::Failed(..)) => match live {
                Live::Failed(label, why) => (ui::tok("warning"), label, format!("{why}. Press to open Data sources.")),
                Live::Done(took) => (ui::money_in(), "All sources updated".to_owned(), took),
                Live::Idle | Live::Running => unreachable!("matched above"),
            },
            Sync::Idle => ui.store.with_untracked(|s| match s {
                Some(Ok(s)) => match s.bundle.generated_at() {
                    // a fresh copy of old figures: one of the accounts stopped
                    Some(ms) if !failing(s).is_empty() => {
                        let f = failing(s);
                        let label = if let [one] = &f[..] { format!("{} not updating", one.label) } else { format!("{} sources not updating", f.len()) };
                        let why: Vec<String> = f.iter().filter_map(|s| s.trouble()).collect();
                        (ui::tok("warning"), label, format!("{} {} from {}. Press to sync (Ctrl+R).", why.join(" "), if ui::WEB { "Data" } else { "Copy" }, ago(ms)))
                    }
                    Some(ms) => {
                        let hours = (chrono::Utc::now().timestamp_millis() - ms).max(0) / 3_600_000;
                        let c = if hours <= 24 { ui::money_in() } else { ui::tok("warning") };
                        (c, format!("{} from {}", if ui::WEB { "Data" } else { "Copy" }, ago(ms)), "Press to sync (Ctrl+R). Ctrl+Shift+K asks your accounts for new data first.".to_owned())
                    }
                    None => (current_theme().muted_foreground, "Never synced".into(), "Press to sync (Ctrl+R).".into()),
                },
                Some(Err(Missing::Locked)) => (current_theme().muted_foreground, "Locked".into(), "Unlock the local copy first.".into()),
                _ => (current_theme().muted_foreground, if ui::WEB { "No data yet" } else { "No local copy" }.into(), "Press to sync (Ctrl+R).".into()),
            }),
    }
}

/// The sources that stopped sending data, as the server sees them.
fn failing(s: &store::Store) -> Vec<anser_core::capabilities::CapSource> {
    anser_core::capabilities::Capabilities::of(&s.bundle).failing().into_iter().cloned().collect()
}

/// On the pages whose figures come from the accounts: which one stopped, since
/// when, why, and the way to its keys; or which bank's access ends soon.
fn trouble_card(ui: Ui, s: &store::Store, p: Page) -> Option<AnyElement> {
    let on_page = |group: &str| match p {
        Page::Overview => true,
        Page::Shared => group == "shared",
        Page::Investments => !matches!(group, "banks" | "shared"),
        Page::Banks => matches!(group, "banks" | "shared"),
        Page::Broker => group == "broker",
        Page::Crypto => group == "crypto",
        _ => false,
    };
    let mut chip = "Not updating";
    let mut lines: Vec<String> = failing(s).iter().filter(|f| on_page(&f.group)).filter_map(|f| f.trouble()).collect();
    if lines.is_empty() {
        let now = chrono::Utc::now().timestamp_millis();
        chip = "Renew soon";
        lines = anser_core::capabilities::Capabilities::of(&s.bundle).sources.iter().filter(|f| on_page(&f.group)).filter_map(|f| f.renew_soon(now)).collect();
    }
    if lines.is_empty() {
        return None;
    }
    let open = move || {
        ui.set.tab.set(pages::settings::Tab::Data);
        ui.go(Page::Settings);
    };
    Some(ui::card().border_color(ui::tok("warning").opacity(0.6)).child(view().flex_row().flex_wrap().items_center().gap(px(12.0))
        .child(ui::chip(chip, ui::tok("warning")))
        .child(view().flex_1().min_w(px(200.0)).gap(px(2.0)).children(lines.into_iter().map(|l| ui::caption_wrap(l).text_color(current_theme().foreground))))
        .child(ui::button("Data sources", None, ui::Btn::Outline, open)))
        .into_element())
}

fn header(ui: Ui, p: Page) -> View {
    let subtitle = match p {
        Page::Investments => format!("Measured against the {}", anser_core::base::get().benchmark_label()),
        p => p.subtitle().to_owned(),
    };
    let pill = dynamic(move || {
        let status = sync_status(ui);
        view()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .h(px(32.0))
            .px(px(10.0))
            .rounded(crate::ui::r(8.0))
            .border_1()
            .border_color(current_theme().border)
            .when(!store::demo(), |d| d.cursor(Cursor::Pointer).hover(|s| s.bg(current_theme().accent)).on_press(move |_: &PressEvent| ui.sync_pressed()))
            .child(ui::dot(status.0, 7.0))
            .child(ui::caption(status.1).text_color(current_theme().foreground))
            .tooltip(nsh_base::tooltip().max_w(px(280.0)).px(px(10.0)).py(px(8.0)).rounded(crate::ui::r(8.0)).bg(current_theme().popover)
                .border_1().border_color(current_theme().border).child(text(status.2).text_size(px(ts::CAPTION))))
    });
    let button = |name: &'static str, tip: &'static str, press: Rc<dyn Fn()>| {
        view()
            .w(px(32.0))
            .h(px(32.0))
            .rounded(crate::ui::r(8.0))
            .items_center()
            .justify_center()
            .cursor(Cursor::Pointer)
            .hover(|s| s.bg(current_theme().accent))
            .on_press(move |_: &PressEvent| press())
            .child(crate::icon::icon(name, 16.0).text_color(current_theme().muted_foreground))
            .tooltip(nsh_base::tooltip().px(px(8.0)).py(px(5.0)).rounded(crate::ui::r(6.0)).bg(current_theme().popover).border_1()
                .border_color(current_theme().border).child(text(tip).text_size(px(ts::CAPTION))))
    };
    let private = ui.private.get_untracked();
    view()
        .flex_row()
        .flex_wrap()
        .justify_between()
        .items_center()
        .gap(px(16.0))
        .child(view().flex_1().min_w(px(160.0)).gap(px(2.0))
            .child(ui::page_title(p.label()))
            .when(!shell::compact(), |d| d.child(ui::caption(subtitle))))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(pill)
            .child(button(if private { "eye-off" } else { "eye" }, if private { "Show amounts · Ctrl+H" } else { "Hide amounts · Ctrl+H" },
                Rc::new(move || ui.toggle_private())))
            .child(button(if dark() { "sun" } else { "moon" }, "Dark / light · Ctrl+T", Rc::new(move || ui.toggle_dark())))
            // the phone layout has no sidebar to hold the accounts menu
            .when(shell::compact(), |d| d.child(shell::header_avatar(ui))))
}

/// "3 min ago"
pub(crate) fn ago(ms: i64) -> String {
    let secs = (chrono::Utc::now().timestamp_millis() - ms).max(0) / 1000;
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86_399 => format!("{} h ago", secs / 3600),
        _ => format!("{} d ago", secs / 86_400),
    }
}

fn main(ui: Ui) -> View {
    view().flex_1().min_w(px(0.0)).min_h(px(0.0)).child(dynamic(move || {
        // tracked: the page, the copy, privacy (every amount is drawn again)
        let p = ui.page.get();
        // and the window's width class (the gutter, the header)
        let compact = ui.shell.compact.get();
        let _ = ui.private.get();
        let _ = ui.look.get();
        ui::set_dark(dark());
        let mut fills = false;
        let body: Vec<AnyElement> = ui.store.with(|s| match s {
            None => vec![ui::caption(if ui::WEB { "Loading…" } else { "Loading the local copy…" }).into_element()],
            // a passphrase copy: its unlock screen in place of every page
            Some(Err(Missing::Locked)) => vec![unlock::render(ui.lock, Rc::new(move || load(ui)), Rc::new(move || { load(ui); ui.sync_now() })).into_element()],
            // what fixes a copy that can't be read must open without one
            Some(Err(_)) if p == Page::Settings => settings_page(ui, None),
            Some(Err(_)) if p == Page::Doctor => doctor_page(ui),
            Some(Err(m)) => vec![missing(m, ui).into_element()],
            Some(Ok(s)) => match p {
                Page::Overview => pages::overview::render(s, &ui.bud.budgets.get_untracked(), &ui.cf.cal.get_untracked(), move |p| ui.go(p), std::rc::Rc::new(move || {
                    ui.inv.tab.set(pages::invest::Tab::Habits);
                    ui.inv.show(None);
                    ui.go(Page::Investments);
                }), ui.growth, open_group(ui, s)),
                Page::Spending => pages::spending::render(s, ui.spend, ui.txn),
                Page::Budgets => pages::budgets::render(s, ui.bud),
                Page::Subscriptions => pages::subscriptions::render(s, ui.subs, ui.txn),
                Page::CashFlow => pages::cashflow::render(s, ui.cf, ui.txn),
                Page::Banks => pages::banks::render(&s.bundle, std::rc::Rc::new(move || ui.go(Page::Upload)), std::rc::Rc::new(move || ui.sync_now()), open_group(ui, s)),
                Page::Shared => pages::shared::render(s, ui.shared, std::rc::Rc::new(move || ui.sync_now())),
                Page::Travel => pages::travel::render(s, ui.trav, ui.txn),
                Page::Settings => settings_page(ui, Some(s)),
                Page::Doctor => doctor_page(ui),
                Page::Upload => pages::upload::render(s, ui.up, ui.upload_hooks()),
                Page::Categories => pages::categories::render(s, ui.cats, std::rc::Rc::new(move || ui.sync_now())),
                Page::Coverage => pages::coverage::render(s, ui.cov, std::rc::Rc::new(move || ui.go(Page::Upload))),
                Page::Review => pages::review::render(s, ui.rev, ui.txn, std::rc::Rc::new(move |y| {
                    ui.trav.year.set(Some(y));
                    ui.trav.open.set(None);
                    ui.go(Page::Travel);
                })),
                Page::Crypto => pages::crypto::render(s, std::rc::Rc::new(move || {
                    ui.go(Page::Investments);
                    ui.inv.show(None);
                    ui.inv.open("Crypto:BTC");
                })),
                Page::Investments | Page::Broker => pages::invest::render(s, ui.inv, std::rc::Rc::new(move |p| ui.go(p))),
                Page::Transactions => {
                    // the table scrolls itself and fills the window
                    fills = true;
                    pages::transactions::render(s, ui.txn)
                }
            },
        });
        let trouble = ui.store.with(|s| s.as_ref()?.as_ref().ok().and_then(|s| trouble_card(ui, s, p)));
        let page = view().p(px(if compact { shell::GUTTER.0 } else { sp::XL })).pt(px(if compact { 12.0 } else { 20.0 })).gap(px(sp::SECTION)).child(header(ui, p)).children(trouble).children(body);
        if fills {
            vec![page.flex_1().min_h(px(0.0)).into_element()]
        } else {
            // keyed by page: a new page is a new scroll view, at its top
            vec![scroll().key(p.label()).flex_1().min_w(px(0.0)).child(page.w_full().min_w(px(0.0))).into_element()]
        }
    }))
}

/// Opens a shared group on its page, when the server has that.
fn open_group(ui: Ui, s: &Store) -> pages::owed::Open {
    Page::Shared.visible_with(&anser_core::capabilities::Capabilities::of(&s.bundle)).then(|| -> Rc<dyn Fn(String)> {
        Rc::new(move |group| {
            ui.shared.show(group);
            ui.go(Page::Shared);
        })
    })
}

fn settings_page(ui: Ui, s: Option<&Rc<store::Store>>) -> Vec<AnyElement> {
    pages::settings::render(ui.set, pages::settings::Hooks {
        look: Rc::new(move |k, v| ui.set_look(k, v)),
        zoom: Rc::new(move |z| ui.set_zoom(z)),
        sync_now: Rc::new(move || ui.sync_now()),
        refresh_live: Rc::new(move || ui.refresh_live()),
        paired: Rc::new(move || ui.doc.stale()),
        doctor: Rc::new(move || ui.go(Page::Doctor)),
        upload: Rc::new(move || ui.go(Page::Upload)),
        setup: Rc::new(move || ui.wiz.open_fresh(true)),
        store: s.cloned(),
        dl: ui.dl,
        sync: ui.sync,
    }, dark(), s.and_then(|s| s.bundle.generated_at()),
        s.map(|s| anser_core::capabilities::Capabilities::of(&s.bundle)).unwrap_or_default())
}

fn doctor_page(ui: Ui) -> Vec<AnyElement> {
    pages::doctor::render(ui.doc, pages::doctor::Links {
        sync: Rc::new(move || ui.sync_now()),
        upload: Rc::new(move || ui.go(Page::Upload)),
        account: Rc::new(move || ui.open_account()),
    })
}

fn missing(m: &Missing, ui: Ui) -> View {
    let (title, body) = match m {
        Missing::Locked => ("The local copy is locked".to_owned(), String::new()),
        Missing::NoCopy(why) if why.is_empty() => ("No local copy yet".to_owned(),
            format!("Sync once from {} and everything works offline afterwards.", anser_core::cache::server_url())),
        Missing::NoCopy(why) => ("The local copy couldn't be read".to_owned(),
            format!("Sync again to replace it (Ctrl+R), or open Doctor. ({why})")),
    };
    let first = matches!(m, Missing::NoCopy(w) if w.is_empty()) && !store::demo();
    let broken = matches!(m, Missing::NoCopy(w) if !w.is_empty());
    ui::card().p(px(28.0)).gap(px(8.0)).child(ui::title(title)).child(ui::caption_wrap(body))
        .when(broken, |d| d.child(view().flex_row().flex_wrap().gap(px(8.0)).pt(px(4.0))
            .child(ui::button("Sync now", Some("rotate-cw"), ui::Btn::Primary, move || ui.sync_pressed()))
            .child(ui::button("Open Doctor", None, ui::Btn::Outline, move || ui.go(Page::Doctor)))))
        .when(first, |d| d.child(view().flex_row().flex_wrap().gap(px(8.0)).pt(px(4.0))
            .child(ui::button("Sync now", Some("rotate-cw"), ui::Btn::Primary, move || ui.sync_now()))
            .child(ui::button("Set up a server", None, ui::Btn::Outline, move || ui.wiz.open_fresh(true)))
            // look around first: made-up data, nothing sent anywhere
            .child(ui::button("Just try it", None, ui::Btn::Ghost, move || ui.wiz.try_demo()))))
}

#[cfg(test)]
mod tests {
    use anser_core::client::{RefreshReport, RefreshSource};

    use super::{Live, live_result};

    fn source(name: &str, error: Option<&str>) -> RefreshSource {
        RefreshSource { source: name.into(), ok: error.is_none(), ms: 1200, error: error.map(String::from) }
    }

    #[test]
    fn a_live_refresh_names_the_source_that_failed() {
        let of = |sources: Vec<RefreshSource>| live_result(Ok(RefreshReport { ok: false, ms: 0, sources }));
        assert!(of(vec![source("okx", None), source("ibkr", None)]) == Live::Done("Live: OKX 1.2s, IBKR 1.2s".into()));
        assert!(of(vec![source("okx", None), source("ibkr", Some("Token has expired."))])
            == Live::Failed("IBKR not updated".into(), "IBKR: Token has expired".into()));
        assert!(matches!(of(vec![source("okx", Some("a")), source("ibkr", Some("b"))]), Live::Failed(l, _) if l == "2 sources not updated"));
        assert!(live_result(Err("offline".into())) == Live::Failed("Refresh failed".into(), "offline".into()));
    }
}
