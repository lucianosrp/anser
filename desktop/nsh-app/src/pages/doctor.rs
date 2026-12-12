//! Doctor: is everything around the app healthy, and one press to fix what
//! isn't. The server first (reachable, version, round trip, last sync,
//! replica age, this device's pairing), then the tailnet, the replica, the
//! data sources as the server reports them, phone access and the web app,
//! the theme, the logos and the config files. The verdicts live in
//! `finance_core::doctor` (with tests); this file gathers what only the app
//! knows and draws. Every check runs off the UI thread and its row fills in
//! as it lands.
//!
//! Fixes are one press when they stay inside the app's own files: sync, set
//! up the server, start a local server, pair, install the web app. Anything
//! that changes system settings is a command to copy, never run.
//!
//! Left out from the GPUI page: the desktop launcher (it would point the
//! real app's launcher at this build) and the GPU row (it is about GPUI's
//! Vulkan renderer).

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use finance_core::doctor::{self as dr, Action, Check, CheckId, Fix, InstallKind, Installer, Status};
use finance_core::local_server::{self, Ensured};
use finance_core::tools::{self, Env};
use finance_core::{cache, qr::Qr, webapp};
use nsh_base::theme;
use nsh_core::element::{Painter, input};
use nsh_core::prelude::*;

use crate::fmt;
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;

/// The rows this app has (the GPUI page's, less the launcher and the GPU).
fn ours(id: &CheckId) -> bool {
    !matches!(id, CheckId::Desktop | CheckId::Gpu)
}

#[derive(Clone, PartialEq)]
enum LocalServer {
    Starting,
    Up(String),
    Failed(String),
}

/// The checks that landed (never equal: every landing redraws).
#[derive(Clone, Default)]
struct Rows(HashMap<CheckId, Check>);

impl PartialEq for Rows {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

/// The web app's install: its log as it runs, then how it ended.
#[derive(Clone, Default)]
struct Install {
    lines: Arc<Mutex<Vec<String>>>,
    done: Option<Result<(), String>>,
}

/// Never equal: the log grows behind the same Arc, and each tick redraws it.
impl PartialEq for Install {
    fn eq(&self, _: &Self) -> bool {
        false
    }
}

/// The page's state, kept across page switches (a run isn't repeated on
/// every visit; Run again does that).
#[derive(Clone, Copy)]
pub struct Doc {
    /// bumps on every run, so a slow result from an older run is dropped
    generation: Signal<u64>,
    results: Signal<Rows>,
    /// the checks that apply to this machine and server, in page order (None while detecting)
    applicable: Signal<Option<Vec<CheckId>>>,
    checked_at: Signal<Option<String>>,
    webapp_missing: Signal<Option<webapp::Missing>>,
    url: Signal<String>,
    setup_open: Signal<bool>,
    setup_note: Signal<Option<(bool, String)>>,
    local: Signal<Option<LocalServer>>,
    pair_open: Signal<bool>,
    pair_code: Signal<String>,
    pairing: Signal<bool>,
    pair_note: Signal<Option<(bool, String)>>,
    install: Signal<Option<Install>>,
    /// a sync this page asked for: run again once the copy reloads
    sync_pending: Signal<bool>,
    copied: Signal<Option<String>>,
}

impl Doc {
    pub fn new() -> Self {
        Doc {
            generation: signal(0),
            results: signal(Rows::default()),
            applicable: signal(None),
            checked_at: signal(None),
            webapp_missing: signal(None),
            url: signal(cache::server_url()),
            setup_open: signal(false),
            setup_note: signal(None),
            local: signal(None),
            // dev and screenshot aid
            pair_open: signal(std::env::var_os("FINANCE_DESKTOP_PAIR").is_some()),
            pair_code: signal(String::new()),
            pairing: signal(false),
            pair_note: signal(None),
            install: signal(None),
            sync_pending: signal(false),
            copied: signal(None),
        }
    }

    fn running(self) -> bool {
        self.generation.get() > 0 && self.applicable.with(|a| a.as_ref().is_none_or(|a| self.results.with(|r| r.0.len() < a.len())))
    }

    /// Every check again, each off the UI thread; rows fill in as they land.
    /// The machine is taken stock of first, so only the checks that apply run.
    pub fn run(self) {
        let generation = self.generation.get_untracked() + 1;
        self.generation.set(generation);
        self.results.set(Rows::default());
        self.checked_at.set(None);
        self.applicable.set(None);
        ui::task(async move {
            let Ok(env) = blocking(tools::detect).await else { return };
            if self.generation.get_untracked() == generation {
                self.start(generation, Arc::new(env));
            }
        });
    }

    fn start(self, generation: u64, env: Arc<Env>) {
        let url = cache::server_url();
        let mut applicable = CheckId::applicable(&env, &url);
        applicable.retain(ours);
        self.applicable.set(Some(applicable));
        // the server, phone, web-app and source rows share one probe
        let probe_url = url.clone();
        self.land(generation, move || {
            let probe = dr::probe(&probe_url);
            let local = dr::local_bundle();
            let missing = webapp::toolchain();
            let sources = match &probe {
                Ok(_) => dr::sources_probe(&probe_url),
                Err(_) => Err("the server doesn't answer".to_string()),
            };
            // what the server thinks of this device: paired as X, or not
            let who = probe.as_ref().ok().map(|_| finance_core::auth::whoami(&probe_url).map_err(|e| format!("{e:#}")));
            let now = chrono::Utc::now().timestamp_millis();
            let unused = dr::unused_api_checks(&sources);
            let checks = vec![
                dr::with_pairing(dr::server_check(&probe_url, dr::url_source(), &probe, local.as_ref(), now), who.as_ref()),
                dr::phone_check(&probe_url, &probe),
                dr::webapp_check(&probe_url, &probe, missing.as_ref()),
                dr::ibkr_check(&sources, fmt::money),
                dr::exchange_check(CheckId::Binance, "binance", &sources),
                dr::exchange_check(CheckId::Okx, "okx", &sources),
                dr::exports_check(&sources),
            ];
            (checks, missing, unused)
        }, move |(checks, missing, unused)| {
            self.webapp_missing.set(missing);
            // a source this user doesn't use: no row
            self.applicable.update(|a| if let Some(a) = a { a.retain(|id| !unused.contains(id)) });
            checks
        });
        if self.applicable.with_untracked(|a| a.as_ref().is_some_and(|a| a.contains(&CheckId::Tailnet))) {
            let e = env.clone();
            self.land(generation, move || dr::tailnet(&url, &e), |c| vec![c]);
        }
        for id in [CheckId::Replica, CheckId::Sources, CheckId::Theme, CheckId::Logos, CheckId::Config] {
            if self.applicable.with_untracked(|a| a.as_ref().is_some_and(|a| a.contains(&id))) {
                let e = env.clone();
                self.land(generation, move || local_check(id, &e), |c| vec![c]);
            }
        }
    }

    /// Run `work` off the UI thread; `then` turns its result into rows.
    fn land<T: Send + 'static>(self, generation: u64, work: impl FnOnce() -> T + Send + 'static, then: impl FnOnce(T) -> Vec<Check> + 'static) {
        ui::task(async move {
            let Ok(r) = blocking(work).await else { return };
            if self.generation.get_untracked() == generation {
                let checks = then(r);
                self.accept(checks);
            }
        });
    }

    fn accept(self, checks: Vec<Check>) {
        let applicable = self.applicable.get_untracked().unwrap_or_default();
        // the remote batch carries every row; keep the ones that apply
        for c in checks.into_iter().filter(|c| applicable.contains(&c.id)) {
            if c.id == CheckId::Server && matches!(c.status, Status::Fail | Status::Missing) {
                self.setup_open.set(true);
            }
            self.results.update(|r| {
                r.0.insert(c.id, c);
            });
        }
        if self.results.with_untracked(|r| r.0.len()) >= applicable.len() {
            self.checked_at.set(Some(chrono::Local::now().format("%H:%M:%S").to_string()));
        }
    }

    /// The copy reloaded: if this page asked for the sync, check again.
    pub fn synced(self) {
        if self.sync_pending.get_untracked() {
            self.sync_pending.set(false);
            self.run();
        }
    }

    fn act(self, from: CheckId, action: Action, links: &Links) {
        match action {
            Action::SyncNow => {
                self.sync_pending.set(true);
                (links.sync)();
            }
            // the Server row toggles its form; any other row opens it
            Action::SetupServer => self.setup_open.set(from != CheckId::Server || !self.setup_open.get_untracked()),
            Action::StartLocalServer => self.start_local(),
            Action::OpenUpload => (links.upload)(),
            Action::Install(InstallKind::WebApp) => self.install_webapp(),
            // the launcher isn't this build's to install
            Action::Install(InstallKind::Desktop) => {}
            Action::Pair => self.pair_open.set(!self.pair_open.get_untracked()),
            Action::LockReads => self.lock_reads(),
        }
    }

    fn installer(self) -> Box<dyn Installer> {
        Box::new(dr::WebAppInstaller { server: cache::server_url(), missing: self.webapp_missing.get_untracked() })
    }

    fn install_webapp(self) {
        if self.install.with_untracked(|i| i.as_ref().is_some_and(|i| i.done.is_none())) {
            return;
        }
        let inst = self.installer();
        if inst.unavailable().is_some() {
            return;
        }
        let run = Install::default();
        let log = run.lines.clone();
        self.install.set(Some(run));
        ui::task(async move {
            // the log ticks while it runs
            let ticking = signal(true);
            ui::task(async move {
                while ticking.get_untracked() {
                    timer(std::time::Duration::from_millis(150)).await;
                    self.install.update(|_| {});
                }
            });
            let r = blocking(move || inst.run(&|l| log.lock().unwrap_or_else(|e| e.into_inner()).push(l)).map_err(|e| format!("{e:#}"))).await;
            ticking.set(false);
            self.install.update(|i| if let Some(i) = i { i.done = Some(r.unwrap_or_else(|e| Err(format!("{e:?}")))) });
            self.run();
        });
    }

    fn start_local(self) {
        if self.local.get_untracked() == Some(LocalServer::Starting) {
            return;
        }
        self.local.set(Some(LocalServer::Starting));
        ui::task(async move {
            let log = cache::dir().join("anser-server.log");
            let r = blocking(move || local_server::ensure(dr::LOCAL_SERVER, &log).map(|e| match e {
                Ensured::Started(pid) => format!("The local server (pid {pid}) answers on {}. It stops when the app quits; log: {}.",
                    dr::LOCAL_SERVER, log.display()),
                _ => format!("A server already answers on {}.", dr::LOCAL_SERVER),
            })).await;
            self.local.set(Some(match r {
                Ok(Ok(s)) => LocalServer::Up(s),
                Ok(Err(e)) => LocalServer::Failed(e),
                Err(e) => LocalServer::Failed(format!("{e:?}")),
            }));
        });
    }

    /// Save the URL in the field, then test it (and everything that hangs on it).
    fn save_and_test(self) {
        let url = self.url.get_untracked().trim().trim_end_matches('/').to_string();
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            self.setup_note.set(Some((false, "Enter a URL starting with http:// or https://.".into())));
            return;
        }
        match cache::save_server_url(&url) {
            Err(e) => self.setup_note.set(Some((false, format!("Couldn't save: {e:#}")))),
            Ok(()) => {
                let env = std::env::var("FINANCE_SERVER").ok().map(|e| format!(" $FINANCE_SERVER ({e}) still wins for this session.")).unwrap_or_default();
                self.setup_note.set(Some((true, format!("Saved to {}. Testing…{env}", cache::server_file().display()))));
                self.run();
            }
        }
    }

    fn pair(self) {
        let code = self.pair_code.get_untracked().trim().to_string();
        let server = cache::server_url();
        self.pairing.set(true);
        ui::task(async move {
            let r = blocking(move || finance_core::auth::pair(&server, &code, &finance_core::auth::default_device_name()).map_err(|e| format!("{e:#}"))).await;
            self.pairing.set(false);
            match r {
                Ok(Ok(d)) => {
                    self.pair_note.set(Some((true, format!("Paired as {}.", d.name))));
                    self.pair_open.set(false);
                    self.run();
                }
                Ok(Err(e)) => self.pair_note.set(Some((false, e))),
                Err(e) => self.pair_note.set(Some((false, format!("{e:?}")))),
            }
        });
    }

    fn lock_reads(self) {
        let req = finance_core::client::Request::new("POST", "/api/admin/auth-mode").json(&serde_json::json!({"mode": "all"}));
        ui::task(async move {
            if let Ok(resp) = finance_core::client::send(req).await {
                if !resp.ok() {
                    self.pair_note.set(Some((false, resp.error())));
                }
            }
            self.run();
        });
    }
}

impl Default for Doc {
    fn default() -> Self {
        Self::new()
    }
}

/// What the page's buttons reach outside it.
pub struct Links {
    pub sync: Rc<dyn Fn()>,
    pub upload: Rc<dyn Fn()>,
}

fn parse<T: serde::de::DeserializeOwned>(s: &str) -> Result<(), String> {
    toml::from_str::<T>(s).map(|_| ()).map_err(|e| e.to_string().lines().next().unwrap_or("").to_string())
}

/// The checks that need nothing from the network.
fn local_check(id: CheckId, env: &Env) -> Check {
    match id {
        CheckId::Replica => dr::replica(&cache::db_path(), &cache::bundle_path()),
        CheckId::Sources => match finance_core::Bundle::load(&cache::bundle_path()) {
            Ok(b) => dr::sources_check(&finance_core::capabilities::Capabilities::of(&b), chrono::Utc::now().timestamp_millis()),
            Err(_) => Check::new(CheckId::Sources, Status::Missing, "No local copy yet: sync once to see what the server has.")
                .fix(Fix::Action(Action::SyncNow)),
        },
        CheckId::Theme => {
            let cfg = crate::theme::Config::load();
            let desktop = crate::theme::desktop_report(&cfg);
            let _ = env;
            dr::theme_check(&cfg.palette, desktop.as_ref().map(|(s, p, r)| (*s, p.as_path(), r.clone())), false, None)
        }
        CheckId::Logos => dr::logos_check(crate::logo::LOGOS.len(), crate::theme::Config::load().logos),
        _ => {
            let files = vec![
                dr::ConfigFile { name: "theme", path: crate::theme::path(), read: dr::read_with(&crate::theme::path(), parse::<toml::Table>) },
                dr::ConfigFile { name: "server", path: cache::server_file(), read: dr::read_server_file(&cache::server_file()) },
                dr::ConfigFile { name: "budgets", path: crate::store::budgets_path(), read: dr::read_with(&crate::store::budgets_path(), parse::<toml::Table>) },
                dr::ConfigFile { name: "calendar", path: crate::store::calendar_path(),
                    read: dr::read_with(&crate::store::calendar_path(), parse::<crate::store::Calendar>) },
            ];
            dr::config_check(&files)
        }
    }
}

// ---------- drawing ----------

fn status_color(s: Status) -> AdaptiveColor {
    match s {
        Status::Ok => ui::money_in(),
        Status::Warn => ui::tok("warning"),
        Status::Missing => theme().primary,
        Status::Fail => ui::money_out(),
    }
}

/// The QR code, module by module: dark on white whatever the theme
/// (scanners want that contrast), with the standard 4-module quiet zone.
fn qr_view(qr: Rc<Qr>, side: f32) -> View {
    let s = side * crate::zoom::get();
    view().w(px(side)).h(px(side)).flex_shrink_0().child(canvas(move || {
        let n = qr.size + 8;
        let m = (s / n as f32).floor().max(1.);
        let off = ((s - m * n as f32) / 2.).floor();
        let white = nsh_core::color::Hsla { h: 0., s: 0., l: 1., a: 1. };
        let black = nsh_core::color::Hsla { h: 0., s: 0., l: 0., a: 1. };
        let mut p = Painter::new().begin_path().rect(Bounds::new(point(nsh_core::prelude::px(0.), nsh_core::prelude::px(0.)),
            size(nsh_core::prelude::px(s), nsh_core::prelude::px(s)))).fill_color(white).fill().begin_path();
        for y in 0..qr.size {
            for x in 0..qr.size {
                if qr.dark(x, y) {
                    p = p.rect(Bounds::new(point(nsh_core::prelude::px(off + m * (x + 4) as f32), nsh_core::prelude::px(off + m * (y + 4) as f32)),
                        size(nsh_core::prelude::px(m), nsh_core::prelude::px(m))));
                }
            }
        }
        p.fill_color(black).fill()
    }).absolute().inset_0())
}

fn command_box(doc: Doc, cmd: &str) -> View {
    let c = cmd.to_string();
    let copied = doc.copied.get().as_deref() == Some(cmd);
    view().flex_row().flex_wrap().items_center().gap(px(8.0))
        .child(view().px(px(8.0)).py(px(3.0)).rounded(ui::r(5.0)).border_1().border_color(theme().border).bg(theme().muted)
            .child(text(cmd.to_string()).text_size(px(ts::CAPTION)).font_family("monospace")))
        .child(ui::button(if copied { "Copied" } else { "Copy" }, None, Btn::Ghost, move || {
            let _ = set_clipboard_text(c.clone());
            doc.copied.set(Some(c.clone()));
        }))
}

fn note(n: Option<(bool, String)>) -> Option<View> {
    n.map(|(ok, n)| view().child(ui::caption_wrap(n).text_color(if ok { theme().muted_foreground } else { ui::money_out() })))
}

fn fix_row(doc: Doc, check: &Check, links: &Rc<Links>) -> View {
    let mut buttons = view().flex_row().flex_wrap().items_center().gap(px(8.0));
    let mut commands = view().gap(px(4.0));
    for fix in &check.fixes {
        match fix {
            Fix::Command(cmd) => commands = commands.child(command_box(doc, cmd)),
            // the open setup form has its own start button
            Fix::Action(Action::StartLocalServer) if doc.setup_open.get() && check.id == CheckId::Server => {}
            Fix::Action(Action::Install(InstallKind::Desktop)) => {}
            Fix::Action(action) => {
                let (action, from) = (*action, check.id);
                let busy = |b: bool, l: &'static str, idle: &'static str| if b { l } else { idle };
                let (label, primary, why) = match action {
                    Action::SyncNow => (busy(doc.sync_pending.get(), "Syncing…", "Sync now"), true, None),
                    Action::SetupServer if from != CheckId::Server => ("Set up server", false, None),
                    Action::SetupServer => (if doc.setup_open.get() { "Hide setup" } else { "Set up server" }, !doc.setup_open.get(), None),
                    Action::StartLocalServer => (busy(doc.local.get() == Some(LocalServer::Starting), "Starting…", "Start a local server"), false, None),
                    Action::OpenUpload => ("Open Upload", true, None),
                    Action::Pair => (if doc.pair_open.get() { "Hide pairing" } else { "Pair this device" }, !doc.pair_open.get(), None),
                    Action::LockReads => ("Lock reads (FINANCE_AUTH=all)", false, None),
                    Action::Install(_) => {
                        let running = doc.install.with(|i| i.as_ref().is_some_and(|i| i.done.is_none()));
                        let label = match (running, check.status) {
                            (true, _) => "Installing…",
                            (_, Status::Ok) => "Update web app on the server",
                            _ => "Install web app on the server",
                        };
                        let why = doc.installer().unavailable();
                        (label, why.is_none(), why)
                    }
                };
                let l = links.clone();
                let b = ui::button(label, None, if primary { Btn::Primary } else { Btn::Outline }, move || doc.act(from, action, &l));
                buttons = buttons.child(if why.is_some() { b.opacity(0.5) } else { b });
                if let Some(w) = why {
                    buttons = buttons.child(ui::chip(w, theme().muted_foreground));
                }
            }
        }
    }
    // the web app's install log: its last lines
    let log = check.fixes.iter().any(|f| matches!(f, Fix::Action(Action::Install(InstallKind::WebApp))))
        .then(|| doc.install.get()).flatten().map(|run| {
            const TAIL: usize = 14;
            let lines = run.lines.lock().map(|l| l.clone()).unwrap_or_default();
            let earlier = lines.len().saturating_sub(TAIL);
            let tail = match &run.done {
                None => None,
                Some(Ok(())) => Some(("finished".to_string(), ui::money_in())),
                Some(Err(e)) => Some((format!("failed: {e}"), ui::money_out())),
            };
            view().gap(px(2.0)).p(px(8.0)).rounded(ui::r(6.0)).bg(theme().muted)
                .when(earlier > 0, |d| d.child(ui::caption(format!("… {earlier} earlier lines")).font_family("monospace")))
                .children(lines.into_iter().skip(earlier).map(|l| ui::caption(l).font_family("monospace")))
                .when_some(tail, |d, (s, c)| d.child(ui::caption(s).text_color(c)))
        });
    view().gap(px(8.0)).child(buttons).child(commands).when_some(log, |d, l| d.child(l))
}

fn field(sig: Signal<String>, placeholder: &str, w: Option<f32>, submit: impl Fn() + 'static) -> View {
    let f = view().h(px(30.0)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(theme().input)
        .child(input().w_full().text_size(px(ts::BODY)).placeholder(placeholder.to_owned())
            .value(move || sig.get())
            .on_change(move |v: &str| sig.set(v.to_owned()))
            .on_submit(move |_: &str| submit()));
    match w {
        Some(w) => f.w(px(w)),
        None => f.flex_1().min_w(px(220.0)),
    }
}

fn panel(title: &str) -> View {
    view().gap(px(8.0)).p(px(12.0)).rounded(ui::r(8.0)).border_1().border_color(theme().border)
        .child(text(title.to_owned()).text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD))
}

/// Pair with the server: a code from `anser-server pair` (or Settings,
/// Account, Pair another device on a signed-in device), traded for this
/// machine's token.
fn pair_form(doc: Doc) -> View {
    panel("Pair this device")
        .child(ui::caption_wrap("Run anser-server pair on the server (or Settings, Account, Pair another device on a signed-in device), then enter the code."))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(field(doc.pair_code, "Pairing code, ABCD-EFGH", Some(180.0), move || doc.pair()))
            .child(ui::button(if doc.pairing.get() { "Pairing…" } else { "Pair" }, None, Btn::Primary, move || doc.pair())))
        .when_some(note(doc.pair_note.get()), |d, n| d.child(n))
}

fn setup_form(doc: Doc) -> View {
    let local = match doc.local.get() {
        None => None,
        Some(LocalServer::Starting) => Some(view().child(ui::caption("starting the local server…"))),
        Some(LocalServer::Failed(e)) => Some(view().child(ui::caption_wrap(e).text_color(ui::money_out()))),
        Some(LocalServer::Up(s)) => Some(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(ui::caption_wrap(s).text_color(ui::money_in()))
            .child(ui::button("Use it", None, Btn::Outline, move || {
                doc.url.set(dr::LOCAL_SERVER.to_string());
                doc.save_and_test();
            }))),
    };
    panel("Server setup")
        .child(ui::caption("1. The URL of the finance server: your server's tailnet address, or a local one."))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(field(doc.url, "https://your-server.tailXXXX.ts.net:8787", None, move || doc.save_and_test()))
            .child(ui::button("Save and test", None, Btn::Primary, move || doc.save_and_test())))
        .when_some(note(doc.setup_note.get()), |d, n| d.child(n))
        .child(ui::caption_wrap(format!("2. Or run a server on this machine, built into the app (anser server serve on {}).", dr::LOCAL_SERVER)))
        .child(view().flex_row().child(ui::button(if doc.local.get() == Some(LocalServer::Starting) { "Starting…" } else { "Start a local server" },
            None, Btn::Outline, move || doc.start_local())))
        .when_some(local, |d, l| d.child(l))
}

fn row(doc: Doc, id: CheckId, links: &Rc<Links>) -> View {
    let Some(check) = doc.results.with(|r| r.0.get(&id).cloned()) else {
        return ui::card().child(view().flex_row().items_center().gap(px(12.0))
            .child(ui::dot(theme().muted_foreground.opacity(0.5), 9.0))
            .child(ui::title(id.title()))
            .child(ui::caption("checking…")));
    };
    let color = status_color(check.status);
    let facts = view().gap(px(2.0)).children(check.facts.iter().map(|(k, v)| {
        view().flex_row().items_start().gap(px(12.0))
            .child(ui::caption(k.clone()).w(px(96.0)).flex_shrink_0())
            .child(text(v.clone()).flex_1().min_w(px(0.0)).text_size(px(ts::CAPTION)))
    }));
    let qr = (id == CheckId::Phone)
        .then(|| check.facts.iter().find(|(k, _)| k == "open").and_then(|(_, url)| Qr::encode(url)))
        .flatten()
        .map(|q| qr_view(Rc::new(q), 132.0));
    let body = view().flex_1().min_w(px(240.0)).gap(px(8.0))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::title(id.title()))
            .child(ui::chip(check.status.label(), color)))
        .child(ui::caption_wrap(check.summary.clone()).text_color(theme().foreground).text_size(px(ts::BODY)))
        .child(facts)
        .when(!check.fixes.is_empty(), |d| d.child(fix_row(doc, &check, links)))
        .when(id == CheckId::Server && doc.setup_open.get(), |d| d.child(setup_form(doc)))
        .when(id == CheckId::Server && doc.pair_open.get(), |d| d.child(pair_form(doc)));
    ui::card().child(view().flex_row().flex_wrap().items_start().gap(px(12.0))
        .child(view().pt(px(6.0)).child(ui::dot(color, 9.0)))
        .child(body)
        .when_some(qr, |d, q| d.child(q)))
}

pub fn render(doc: Doc, links: Links) -> Vec<AnyElement> {
    // the demo has no server: its checks would probe the real one
    if crate::store::demo() {
        return vec![ui::card().gap(px(4.0)).child(ui::title("The demo has no server to check"))
            .child(ui::caption_wrap("Doctor checks your own setup: the server, its pairing, this computer's copy. Run without --demo to see it.")).into_element()];
    }
    // the first visit runs every check; later visits show the last run
    if doc.generation.get_untracked() == 0 {
        doc.run();
    }
    let links = Rc::new(links);
    let summary = dynamic(move || {
        let running = doc.running();
        let (counts, worst) = doc.results.with(|r| {
            let mut counts: HashMap<Status, usize> = HashMap::new();
            for c in r.0.values() {
                *counts.entry(c.status).or_default() += 1;
            }
            (counts, r.0.values().map(|c| c.status).max())
        });
        let headline = match (running, worst) {
            (true, _) => "Checking…",
            (false, Some(Status::Ok)) => "Everything is healthy.",
            (false, Some(Status::Warn)) => "Working, with something to look at.",
            (false, Some(Status::Missing)) => "Working; some optional parts aren't installed.",
            (false, Some(Status::Fail)) => "Something is broken.",
            (false, None) => "",
        };
        ui::card().child(view().flex_row().flex_wrap().items_center().gap(px(12.0))
            .child(view().flex_1().min_w(px(200.0)).gap(px(6.0))
                .child(ui::title(headline))
                .child(view().flex_row().flex_wrap().gap(px(8.0)).children([Status::Ok, Status::Warn, Status::Missing, Status::Fail].into_iter()
                    .filter_map(|s| counts.get(&s).map(|n| ui::chip(format!("{n} {}", s.label()), status_color(s)))))))
            .child(view().items_end().gap(px(4.0))
                .child(ui::button(if running { "Checking…" } else { "Run again" }, Some("rotate-cw"), Btn::Outline, move || doc.run()))
                .child(ui::caption(match doc.checked_at.get() {
                    Some(at) => format!("checked at {at}"),
                    None => "running every check…".into(),
                }))))
    });
    let rows = dynamic(move || {
        let ids = doc.applicable.get().unwrap_or_default();
        let links = links.clone();
        view().gap(px(sp::GRID)).children(ids.into_iter().map(move |id| row(doc, id, &links)))
    });
    vec![
        summary.into_element(),
        rows.into_element(),
        ui::caption_wrap("Buttons only touch the app's own files. Commands that change system settings are shown for you to run.").into_element(),
    ]
}
