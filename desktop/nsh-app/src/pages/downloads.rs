//! The Downloads watcher (opt-in, Settings › Data sources): on start and
//! every half minute, look in the downloads folder for bank exports the
//! server doesn't have yet (the model is the GPUI app's own,
//! desktop/app/src/downloads.rs, shared as it is), and say so in a small
//! banner at the bottom right of the window, over any page: *Import all*
//! (the Upload page's normal flow), *Review* (the Upload page with the files
//! parsed and held until you press *Upload*) or *Dismiss* (remembered: those
//! files aren't suggested again).
//!
//! Its settings live in `downloads.toml`; `FINANCE_DESKTOP_DOWNLOADS_FILE`
//! uses another file and `FINANCE_DESKTOP_DOWNLOADS=/dir` scans that folder
//! (a dev and screenshot aid, as in the GPUI app).
//!
//! Changed from the GPUI app: no rescan on window focus (NSH has no such
//! event yet), a timer instead; the scan caches what each file is, so a
//! rescan reads only new or changed files.

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

use nsh_base::theme;
use nsh_core::element::timer;
use nsh_core::prelude::*;

use super::upload::model;
use crate::downloads::{self, Config, Found, Scanner};
use crate::fmt;
use crate::store;
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;

/// A rescan within this long of the last one is skipped.
const RESCAN: Duration = Duration::from_secs(30);
const LISTED: usize = 3;

/// What each file is, kept across scans.
static SCANNER: LazyLock<Mutex<Scanner>> = LazyLock::new(Default::default);

/// The watcher's state.
#[derive(Clone, Copy)]
pub struct Dl {
    cfg: Signal<Config>,
    found: Signal<Vec<Found>>,
    scanning: Signal<bool>,
    last: Signal<Option<Instant>>,
    /// imported or reviewed this session: not suggested again while the
    /// server catches up
    handled: Signal<Vec<String>>,
}

impl Dl {
    pub fn new() -> Self {
        Dl {
            cfg: signal(Config::load()),
            found: signal(Vec::new()),
            scanning: signal(false),
            last: signal(None),
            handled: signal(Vec::new()),
        }
    }

    /// Scan now, then every [`RESCAN`].
    pub fn start(self) {
        self.scan(true);
        ui::task(async move {
            loop {
                timer(RESCAN).await;
                self.scan(false);
            }
        });
    }

    fn scan(self, force: bool) {
        let cfg = Config::load();
        self.cfg.set(cfg.clone());
        if !cfg.enabled() {
            self.found.set(Vec::new());
            return;
        }
        if self.scanning.get_untracked() || (!force && self.last.get_untracked().is_some_and(|t| t.elapsed() < RESCAN)) {
            return;
        }
        let Some(dir) = cfg.dir() else { return };
        self.scanning.set(true);
        self.last.set(Some(Instant::now()));
        let demo = store::demo();
        super::upload::prepare_formats(demo);
        let (days, dismissed) = (cfg.days(), cfg.dismissed.clone());
        ui::task(async move {
            let r = blocking(move || {
                let known = model::known_hashes(&model::server(demo), &model::replica(demo));
                let mut s = SCANNER.lock().unwrap_or_else(|p| p.into_inner());
                s.scan(&dir, days, SystemTime::now(), &known, &dismissed)
            })
            .await;
            self.scanning.set(false);
            let handled = self.handled.get_untracked();
            self.found.set(r.unwrap_or_default().into_iter().filter(|f| !handled.contains(&f.md5)).collect());
        });
    }

    /// The found files, handed over: not suggested again this session.
    fn take(self) -> Vec<PathBuf> {
        let found = self.found.get_untracked();
        self.found.set(Vec::new());
        self.handled.update(|h| h.extend(found.iter().map(|f| f.md5.clone())));
        found.into_iter().map(|f| f.path).collect()
    }

    fn dismiss(self) {
        let mut cfg = Config::load();
        for f in self.found.get_untracked() {
            if !cfg.dismissed.contains(&f.md5) {
                cfg.dismissed.push(f.md5);
            }
        }
        let _ = cfg.save();
        self.cfg.set(cfg);
        self.found.set(Vec::new());
    }

    fn update_cfg(self, f: impl FnOnce(&mut Config)) {
        let mut cfg = Config::load();
        f(&mut cfg);
        let _ = cfg.save();
        self.cfg.set(cfg);
        self.last.set(None);
        self.scan(true);
    }

    /// The banner over the page, while the scan found files.
    pub fn banner(self, import: Rc<dyn Fn(Vec<PathBuf>)>, review: Rc<dyn Fn(Vec<PathBuf>)>) -> impl IntoElement {
        dynamic(move || {
            let found = self.found.get();
            let cfg = self.cfg.get();
            if found.is_empty() || !cfg.enabled() {
                return vec![];
            }
            let dir = cfg.dir().unwrap_or_default();
            let n = found.len();
            let names = found.iter().take(LISTED).map(|f| {
                view().flex_row().items_center().gap(px(6.0)).min_w(px(0.0))
                    .child(crate::icon::icon("file-text", 13.0).text_color(theme().muted_foreground))
                    .child(text(f.name.clone()).flex_1().min_w(px(0.0)).text_size(px(ts::CAPTION)).number_of_lines(1u32))
                    .child(text(f.label.clone()).flex_shrink_0().text_size(px(11.0)).text_color(theme().muted_foreground))
            });
            let (import, review) = (import.clone(), review.clone());
            vec![view().absolute().bottom(px(16.0)).right(px(16.0)).w(px(360.0)).gap(px(sp::XS * 2.0)).p(px(sp::M))
                .rounded(ui::r(10.0)).border_1().border_color(theme().border).bg(theme().popover).shadow_lg()
                .child(view().flex_row().items_center().gap(px(sp::XS * 2.0))
                    .child(view().w(px(26.0)).h(px(26.0)).flex_shrink_0().rounded_full().bg(theme().primary.opacity(0.14)).items_center().justify_center()
                        .child(crate::icon::icon("arrow-down", 14.0).text_color(theme().primary)))
                    .child(text(downloads::headline(n, &dir)).flex_1().min_w(px(0.0)).text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD)))
                .child(view().gap(px(3.0)).children(names)
                    .when(n > LISTED, |d| d.child(ui::caption(format!("and {} more", fmt::count((n - LISTED) as f64))))))
                .child(view().flex_row().justify_end().gap(px(8.0))
                    .child(ui::button("Dismiss", None, Btn::Ghost, move || self.dismiss()))
                    .child(ui::button("Review", None, Btn::Outline, move || review(self.take())))
                    .child(ui::button("Import all", Some("arrow-up"), Btn::Primary, move || import(self.take()))))
                .into_element()]
        })
    }

    /// Settings › Data sources › Downloads: the opt-in, the folder, the
    /// window, what it found.
    pub fn settings_card(self) -> impl IntoElement {
        dynamic(move || {
            let cfg = self.cfg.get();
            let on = cfg.enabled();
            let days = cfg.days();
            let dir = cfg.dir().map(|p| p.display().to_string()).unwrap_or_else(|| "no downloads folder on this system".into());
            let dismissed = cfg.dismissed.len();
            let found = self.found.get();
            let status = if !on {
                "Off. Nothing is scanned.".to_string()
            } else if self.scanning.get() {
                "Scanning…".to_string()
            } else if found.is_empty() {
                "Nothing new there.".to_string()
            } else {
                format!("{} new: see the banner.", fmt::count(found.len() as f64))
            };
            let switch = view().flex_row().flex_wrap().items_center().gap(px(8.0))
                .child(super::settings::choice("On", on, move || self.update_cfg(|c| c.enabled = true)))
                .child(super::settings::choice("Off", !on, move || self.update_cfg(|c| c.enabled = false)))
                .child(ui::caption("Suggest new bank exports from Downloads"));
            let window = ui::segmented(&[("7 days", 7u32), ("30 days", 30), ("90 days", 90)], days, move |n| self.update_cfg(|c| c.days = Some(n)));
            vec![ui::card().gap(px(4.0)).max_w(px(760.0))
                .child(super::settings::row("Suggest", switch))
                .child(super::settings::row("Folder", ui::caption_wrap(dir)))
                .child(super::settings::row("Modified in", window))
                .child(super::settings::row("Status", ui::caption_wrap(status).text_color(theme().foreground)))
                .child(view().flex_row().flex_wrap().items_center().gap(px(8.0)).pt(px(4.0))
                    .child(ui::button("Scan now", Some("rotate-cw"), Btn::Outline, move || if on { self.scan(true) }))
                    .when(dismissed > 0, |d| d.child(ui::button(&format!("Forget {} dismissed", fmt::count(dismissed as f64)), None, Btn::Ghost,
                        move || self.update_cfg(|c| c.dismissed.clear())))))
                .child(ui::caption_wrap("On start and every half minute: files a known bank or format reads, that the server doesn't have yet. \
                    Read here only; nothing is sent until you import. Saved in downloads.toml.").pt(px(4.0)))
                .into_element()]
        })
    }
}

impl Default for Dl {
    fn default() -> Self {
        Self::new()
    }
}
