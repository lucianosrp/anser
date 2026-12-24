//! European banks through Enable Banking (anser_core::banklink has the calls,
//! the stages and the words): the question, the five-stage guide and the
//! connected banks. The setup wizard's card and Settings, Data sources both
//! draw it from one [`Links`].
//!
//! Each part that changes is its own `dynamic`, so a poll or a keystroke
//! doesn't build the card (and the field being typed in) again. The polls are
//! intervals owned by the view that needs them: they stop when it goes.
//!
//! In the demo the calls are answered by anser_core::demo from made-up state,
//! and no page is ever opened.

use std::collections::BTreeSet;
use std::rc::Rc;
use std::time::Duration;

use anser_core::banklink::{self as bl, Access, Bank, Link, Stage, Status};
use anser_core::client::{self, Request};
use nsh_base::{menu, theme};
use nsh_core::element::input;
use nsh_core::prelude::*;
use serde_json::{Value, json};

use crate::filterbar::{POPUP, check_item};
use crate::pages::sources::json_of;
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;
use crate::{fmt, icon, logo, shell, store};

/// Banks shown under the search field; the rest are found by typing.
const SHOWN: usize = 6;
const POLL_APPROVAL: Duration = Duration::from_millis(2500);
const POLL_SLOW: Duration = Duration::from_secs(4);

/// Dev/screenshot aid: ANSER_DESKTOP_BANKS (in the browser's demo, `?banks=`)
/// starts the demo's banks at a stage: question, join, register, key,
/// activate, banks, chosen, waiting, connected. `none` is no key.
pub fn dev_aid() -> Option<String> {
    #[cfg(target_family = "wasm")]
    let v = store::demo().then(|| crate::web::query_value("banks"));
    #[cfg(not(target_family = "wasm"))]
    let v = std::env::var("ANSER_DESKTOP_BANKS").ok();
    v.filter(|s| !s.is_empty())
}

/// An approval the reader is off making.
#[derive(Clone, PartialEq)]
struct Wait {
    bank: String,
    /// the bank's page ("" in the demo: nothing to open)
    url: String,
    /// its address comes back to the server by itself
    returns: bool,
    /// the connections before it: a new one is the approval
    before: Vec<Link>,
}

/// What a second press confirms.
#[derive(Clone, PartialEq)]
enum Confirm {
    Disconnect(String),
    RemoveKey,
}

#[derive(Clone, Copy)]
pub struct Links {
    /// None before the server answered
    status: Signal<Option<Status>>,
    /// the server is from before all this (404)
    unsupported: Signal<bool>,
    load_error: Signal<Option<String>>,
    loaded: Signal<bool>,
    /// "Yes, connect it" (the wizard's question)
    asked: Signal<bool>,
    /// as far as the reader has walked, before there is a key
    at: Signal<Stage>,
    /// an earlier stage they went back to
    peek: Signal<Option<Stage>>,
    busy: Signal<bool>,
    /// (ok, words) of the last thing done
    note: Signal<Option<(bool, String)>>,
    /// which form value was just copied
    copied: Signal<Option<usize>>,
    /// "" until picked: then it starts on home
    country: Signal<String>,
    query: Signal<String>,
    /// (country, its banks or why not)
    banks: Signal<Option<(String, Result<Vec<Bank>, String>)>>,
    /// the country last asked for
    asked_for: Signal<String>,
    chosen: Signal<Option<Bank>>,
    /// "Add another bank": the picker over the connected ones
    adding: Signal<bool>,
    waiting: Signal<Option<Wait>>,
    paste: Signal<String>,
    paste_open: Signal<bool>,
    confirm: Signal<Option<Confirm>>,
    /// Settings: "Set it up" opened the guide
    setup: Signal<bool>,
}

/// Where the views are drawn.
#[derive(Clone)]
pub struct Place {
    /// the wizard's card has the buttons under the guide; Settings draws its own
    pub wizard: bool,
    /// the home country the bank list starts on
    pub home: String,
    /// rows arrived or left: the app syncs
    pub changed: Option<Rc<dyn Fn()>>,
}

impl Links {
    pub fn new() -> Self {
        let l = Links {
            status: signal(None),
            unsupported: signal(false),
            load_error: signal(None),
            loaded: signal(false),
            asked: signal(false),
            at: signal(Stage::Join),
            peek: signal(None),
            busy: signal(false),
            note: signal(None),
            copied: signal(None),
            country: signal(String::new()),
            query: signal(String::new()),
            banks: signal(None),
            asked_for: signal(String::new()),
            chosen: signal(None),
            adding: signal(false),
            waiting: signal(None),
            paste: signal(String::new()),
            paste_open: signal(false),
            confirm: signal(None),
            setup: signal(false),
        };
        if store::demo() {
            if let Some(aid) = dev_aid() {
                l.start_at(&aid);
            }
        }
        l
    }

    /// The demo's banks from the start, at `stage` ([`dev_aid`]; "question" is
    /// the very beginning).
    pub fn start_at(self, stage: &str) {
        anser_core::demo::bank_start(stage);
        for s in [self.unsupported, self.loaded, self.busy, self.adding, self.paste_open] {
            s.set(false);
        }
        self.status.set(None);
        self.peek.set(None);
        self.note.set(None);
        self.confirm.set(None);
        self.waiting.set(None);
        self.chosen.set(None);
        self.banks.set(None);
        self.asked_for.set(String::new());
        self.asked.set(!matches!(stage, "question" | "none"));
        self.setup.set(!matches!(stage, "question" | "none"));
        self.at.set(match stage {
            "register" => Stage::Register,
            "key" => Stage::Key,
            _ => Stage::Join,
        });
        if stage == "chosen" {
            self.chosen.set(Some(Bank { name: "N26".into(), country: "DE".into(), days: 180 }));
        }
        if stage == "waiting" {
            self.waiting.set(Some(Wait { bank: "N26".into(), url: String::new(), returns: true, before: Vec::new() }));
        }
    }

    // ---- what the server says ----

    pub fn unsupported(self) -> bool {
        self.unsupported.get_untracked()
    }

    /// The ledger sources connected banks fill.
    pub fn sources(self) -> BTreeSet<String> {
        self.status.with_untracked(|s| s.iter().flat_map(|s| s.links.iter().map(|l| l.source.clone())).collect())
    }

    /// Read it once.
    fn ensure(self) {
        if !self.loaded.get_untracked() {
            ui::task(self.refresh(None));
        }
    }

    /// GET /api/bank; `changed` when rows have arrived since the last read.
    pub async fn refresh(self, changed: Option<Rc<dyn Fn()>>) {
        self.loaded.set(true);
        match client::send(Request::new("GET", "/api/bank")).await {
            Ok(r) if r.status == 404 => self.unsupported.set(true),
            r => match json_of(r) {
                Ok(v) => {
                    self.unsupported.set(false);
                    self.take(v, changed)
                }
                Err(e) => self.load_error.set(Some(e)),
            },
        }
    }

    /// A [`Status`] the server answered with.
    fn take(self, v: Value, changed: Option<Rc<dyn Fn()>>) {
        let Ok(new) = serde_json::from_value::<Status>(v) else {
            return self.load_error.set(Some("The server's answer couldn't be read.".into()));
        };
        self.load_error.set(None);
        // a refusal from before this run (the bank's page came back to a reloaded app)
        if self.status.with_untracked(Option::is_none) {
            if let Some(w) = &new.waiting {
                if let Some(e) = &w.error {
                    self.note.set(Some((false, format!("{}: {e}", w.bank))));
                }
            }
        }
        let mut moved = self.status.with_untracked(|old| {
            old.as_ref().is_some_and(|old| old.links.iter().any(|l| l.importing && new.links.iter().any(|n| n.id == l.id && !n.importing)))
        });
        if let Some(w) = self.waiting.get_untracked() {
            if bl::arrived(&w.before, &new, &w.bank) {
                self.waiting.set(None);
                self.chosen.set(None);
                self.adding.set(false);
                self.note.set(None);
                moved = true;
            } else if let Some(e) = new.waiting.as_ref().and_then(|x| x.error.clone()) {
                self.waiting.set(None);
                self.note.set(Some((false, e)));
            }
        }
        self.status.set(Some(new));
        if moved {
            if let Some(f) = changed {
                f();
            }
        }
    }

    /// A call that answers with the new [`Status`].
    fn call(self, req: Request, changed: Option<Rc<dyn Fn()>>, done: impl FnOnce() + 'static) {
        if self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.note.set(None);
        ui::task(async move {
            let r = json_of(client::send(req).await);
            self.busy.set(false);
            match r {
                Ok(v) => {
                    done();
                    self.take(v, changed);
                }
                Err(e) => self.note.set(Some((false, e))),
            }
        });
    }

    // ---- where the guide is ----

    fn with<R>(self, f: impl FnOnce(&Status) -> R) -> Option<R> {
        self.status.with(|s| s.as_ref().map(f))
    }

    /// The wizard's question still stands: nothing was answered or set up.
    pub fn asking(self) -> bool {
        !self.asked.get() && self.with(|s| s.key.is_none() && s.links.is_empty()).unwrap_or(false)
    }

    pub fn connected(self) -> bool {
        self.with(|s| !s.links.is_empty()).unwrap_or(false)
    }

    fn stage(self) -> Option<Stage> {
        let (at, peek) = (self.at.get(), self.peek.get());
        self.with(|s| bl::shown(s, at, peek))
    }

    /// The label of the stage's main button; None: it has none.
    pub fn primary_label(self, place: &Place) -> Option<String> {
        if place.wizard && self.asking() {
            return None;
        }
        let s = |l: &str| Some(l.to_string());
        match self.stage()? {
            Stage::Join => s("I have an account"),
            Stage::Register => s("I've registered it"),
            Stage::Key => s("Choose the key file"),
            Stage::Activate => s("Check again"),
            Stage::Banks => match self.waiting.get() {
                Some(w) => (ui::WEB && !w.url.is_empty()).then(|| format!("Open {}'s page", w.bank)),
                None => match self.chosen.get() {
                    Some(b) if self.picking() => Some(format!("Connect {}", b.name)),
                    _ => (place.wizard && self.connected()).then(|| "Continue".to_string()),
                },
            },
        }
    }

    pub fn busy(self) -> bool {
        self.busy.get()
    }

    /// The bank list is on screen.
    fn picking(self) -> bool {
        self.adding.get() || !self.connected()
    }

    /// The main button (or Enter); `go_on` leaves the wizard's card.
    pub fn press(self, place: &Place, go_on: impl FnOnce()) {
        if self.busy.get_untracked() {
            return;
        }
        if place.wizard && untracked(|| self.asking()) {
            return self.asked.set(true);
        }
        let Some(stage) = untracked(|| self.stage()) else {
            // nothing read (the server is out of reach): on
            return go_on();
        };
        self.note.set(None);
        match stage {
            Stage::Join => self.walk(Stage::Register),
            Stage::Register => self.walk(Stage::Key),
            Stage::Key => self.choose_key(),
            Stage::Activate => self.check(),
            Stage::Banks => match self.waiting.get_untracked() {
                Some(w) => {
                    if !w.url.is_empty() {
                        self.open(w.url);
                    }
                }
                None => match self.chosen.get_untracked() {
                    Some(b) if untracked(|| self.picking()) => self.connect(b.name, b.country, place),
                    _ => go_on(),
                },
            },
        }
    }

    /// On to `next`: further, or forward again after going back.
    fn walk(self, next: Stage) {
        if self.peek.get_untracked().is_none() {
            return self.at.set(next);
        }
        let at = self.at.get_untracked();
        let reached = self.status.with_untracked(|s| s.as_ref().map(|s| Stage::of(s, at)));
        self.peek.set(reached.filter(|r| next < *r).map(|_| next));
    }

    // ---- what the reader does ----

    /// Open a page outside the app (from the press itself, or a browser blocks it).
    fn open(self, url: String) {
        if store::demo() {
            return self.note.set(Some((true, "The demo opens nothing.".into())));
        }
        let fallback = url.clone();
        let opened = open_url(url);
        ui::task(async move {
            if !matches!(opened.await, true) {
                self.note.set(Some((false, format!("The browser didn't open. The address: {fallback}"))));
            }
        });
    }

    fn check(self) {
        self.busy.set(true);
        ui::task(async move {
            self.refresh(None).await;
            self.busy.set(false);
            if self.status.with_untracked(|s| s.as_ref().is_some_and(|s| s.key.as_ref().is_some_and(|k| !k.active))) {
                self.note.set(Some((true, "Not active yet.".into())));
            }
        });
    }

    fn send_key(self, app_id: String, key: String) {
        let req = Request::new("PUT", "/api/bank/key").json(&json!({"app_id": app_id, "key": key}));
        self.call(req, None, move || self.peek.set(None));
    }

    /// The demo's stand-in for a downloaded key.
    fn made_up_key(self) {
        self.send_key("00000000-0000-0000-0000-000000000000".into(), "made up".into());
    }

    /// A read key file: checked here, then sent (the text goes no further).
    fn key_read(self, name: &str, bytes: &[u8]) {
        match bl::key_file(name, bytes) {
            Ok((id, key)) => self.send_key(id, key),
            Err(e) => self.note.set(Some((false, e.into()))),
        }
    }

    #[cfg(not(target_family = "wasm"))]
    fn choose_key(self) {
        use nsh_core::element::pick_paths;
        use nsh_core::file_dialog::OpenDialog;
        ui::task(async move {
            let picked = match pick_paths(OpenDialog::files().title("Choose the key file").button_label("Use this file")).await {
                Ok(p) => p.unwrap_or_default(),
                Err(e) => return self.note.set(Some((false, format!("The file picker didn't open ({e}).")))),
            };
            let Some(path) = picked.into_iter().next() else { return };
            let name = path.to_string_lossy().into_owned();
            // a key is a few KB: anything large is the wrong file
            let read = blocking(move || match std::fs::metadata(&path) {
                Ok(m) if m.len() > 64 * 1024 => Ok(Vec::new()),
                _ => std::fs::read(&path),
            })
            .await;
            match read {
                Ok(Ok(bytes)) => self.key_read(&name, &bytes),
                Ok(Err(e)) => self.note.set(Some((false, format!("Couldn't read the file: {e}")))),
                Err(e) => self.note.set(Some((false, format!("Couldn't read the file: {e:?}")))),
            }
        });
    }

    #[cfg(target_family = "wasm")]
    fn choose_key(self) {
        let pick = client::pick_key();
        ui::task(async move {
            match pick.await {
                Ok(n) if !n.is_empty() => {}
                Ok(_) => return,
                Err(e) => return self.note.set(Some((false, format!("The file picker didn't open ({e}).")))),
            }
            match crate::web::take_picked().await {
                Ok((name, bytes)) => self.key_read(&name, &bytes),
                Err(e) => self.note.set(Some((false, format!("Couldn't read the file: {e}")))),
            }
        });
    }

    /// The banks of country `c`.
    fn load_banks(self, c: String) {
        self.asked_for.set(c.clone());
        ui::task(async move {
            let r = json_of(client::send(Request::new("GET", &format!("/api/bank/banks?country={c}"))).await)
                .and_then(|v| serde_json::from_value::<Vec<Bank>>(v["banks"].clone()).map_err(|_| "The server's answer couldn't be read.".to_string()));
            // a slower answer for a country since left is dropped
            if self.asked_for.get_untracked() == c {
                self.banks.set(Some((c, r)));
            }
        });
    }

    /// Ask for `bank`'s approval page. On the desktop it opens in the browser;
    /// a browser only lets a press open a page, so there it gets a button.
    fn connect(self, bank: String, country: String, place: &Place) {
        if self.busy.get_untracked() {
            return;
        }
        let registered = self.status.with_untracked(|s| s.as_ref().and_then(|s| s.key.as_ref()).map(|k| k.redirects.clone()).unwrap_or_default());
        let redirect = bl::redirect_for(&anser_core::cache::server_url(), &registered);
        let before = self.status.with_untracked(|s| s.as_ref().map(|s| s.links.clone()).unwrap_or_default());
        let req = Request::new("POST", "/api/bank/connect").json(&json!({"bank": bank, "country": country, "redirect": redirect.url}));
        let changed = place.changed.clone();
        self.busy.set(true);
        self.note.set(None);
        ui::task(async move {
            let r = json_of(client::send(req).await);
            self.busy.set(false);
            match r {
                Ok(v) => {
                    let url = v["url"].as_str().unwrap_or("").to_string();
                    self.paste.set(String::new());
                    self.paste_open.set(!redirect.returns);
                    self.waiting.set(Some(Wait { bank, url: url.clone(), returns: redirect.returns, before }));
                    if !ui::WEB && !url.is_empty() {
                        self.open(url);
                    }
                    self.refresh(changed).await;
                }
                Err(e) => self.note.set(Some((false, e))),
            }
        });
    }

    fn finish(self, changed: Option<Rc<dyn Fn()>>) {
        let address = self.paste.get_untracked().trim().to_string();
        if address.is_empty() {
            return self.note.set(Some((false, "Paste the address first.".into())));
        }
        let req = Request::new("POST", "/api/bank/finish").json(&json!({"address": address}));
        self.call(req, changed, move || self.paste.set(String::new()));
    }

    fn disconnect(self, id: &str, changed: Option<Rc<dyn Fn()>>) {
        let req = Request::new("DELETE", &format!("/api/bank/links/{id}"));
        self.call(req, None, move || {
            self.confirm.set(None);
            if let Some(f) = changed {
                f();
            }
        });
    }

    fn remove_key(self) {
        self.call(Request::new("DELETE", "/api/bank/key"), None, move || {
            self.confirm.set(None);
            self.asked.set(false);
            self.setup.set(false);
            self.adding.set(false);
            self.chosen.set(None);
            self.waiting.set(None);
            self.peek.set(None);
            self.at.set(Stage::Join);
        });
    }
}

impl Default for Links {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// the pieces
// ---------------------------------------------------------------------------

/// A button, thumb sized on the phone layout.
fn btn(label: &str, icon_name: Option<&str>, kind: Btn, press: impl Fn() + 'static) -> View {
    let b = ui::button(label, icon_name, kind, press);
    if shell::compact() { b.h(px(shell::TOUCH)).justify_center() } else { b }
}

/// A button on a row of its own, as wide as its words.
fn alone(b: View) -> View {
    view().flex_row().flex_wrap().gap(px(8.0)).child(b)
}

fn say(s: impl Into<SharedString>) -> Text {
    text(s.into()).text_size(px(ts::BODY))
}

fn muted(s: impl Into<SharedString>) -> Text {
    ui::caption_wrap(s).text_size(px(ts::BODY))
}

fn red(s: impl Into<SharedString>) -> Text {
    muted(s).text_color(ui::money_out())
}

/// Something to know, that is not an error.
fn info(s: impl Into<SharedString>) -> View {
    view().flex_row().items_start().gap(px(8.0))
        .child(icon::icon("info", 14.0).text_color(ui::tok("warning")))
        .child(muted(s).flex_1().min_w(px(0.0)).text_color(theme().foreground))
}

fn note(l: Links) -> impl IntoElement {
    dynamic(move || {
        l.note.get().map(|(ok, s)| (if ok { muted(s) } else { red(s) }).into_element()).into_iter().collect::<Vec<_>>()
    })
}

/// The mark of a bank: its logo, else its initials.
fn mark(bank: &str, source: &str, size: f32) -> View {
    let slug = logo::source_slug(source).or_else(|| logo::source_slug(&bank.to_lowercase()));
    logo::tile(slug.map(logo::Mark::Logo).unwrap_or_else(|| logo::Mark::Monogram(logo::monogram(bank))), size)
}

fn country_name(code: &str) -> &str {
    bl::COUNTRIES.iter().find(|c| c.0 == code).map_or(code, |c| c.1)
}

/// The stage's main button, where the card around doesn't have one.
fn primary_button(l: Links, place: &Place) -> impl IntoElement {
    let place = place.clone();
    dynamic(move || {
        if place.wizard {
            return Vec::new();
        }
        let busy = l.busy();
        let p = place.clone();
        l.primary_label(&place)
            .map(|label| {
                let label = if busy { format!("{label}…") } else { label };
                alone(btn(&label, None, Btn::Primary, move || l.press(&p, || {}))).into_element()
            })
            .into_iter()
            .collect()
    })
}

// ---------------------------------------------------------------------------
// the question (the wizard's)
// ---------------------------------------------------------------------------

fn choice(icon_name: &str, label: &str, sub: &str, press: impl Fn() + 'static) -> View {
    let t = theme();
    view().flex_row().items_center().gap(px(12.0)).w_full().min_h(px(56.0)).px(px(14.0)).py(px(9.0))
        .rounded(ui::r(10.0)).border_1().border_color(t.border).cursor(Cursor::Pointer).hover(|s| s.bg(t.accent))
        .on_press(move |_: &PressEvent| press())
        .child(icon::icon(icon_name, 20.0).text_color(t.muted_foreground))
        .child(view().flex_1().min_w(px(0.0)).gap(px(1.0))
            .child(say(label.to_string()).font_weight(FontWeight::MEDIUM))
            .child(ui::caption_wrap(sub.to_string())))
}

fn question(l: Links, skip: Rc<dyn Fn()>) -> View {
    view().gap(px(14.0))
        .child(muted("Your transactions and balances arrive by themselves. It can only read. You approve at your bank, and renew every six months at most."))
        .child(muted("It is free for your own accounts, with an account at Enable Banking."))
        .child(view().gap(px(8.0))
            .child(choice("landmark", "Yes, connect it", "A guide in five steps", move || l.asked.set(true)))
            .child(choice("arrow-right", "Not now", "You can do it later in Settings, Data sources", move || skip())))
}

/// The wizard's card body: the question, then the guide. `skip` goes on to the
/// next card.
pub fn card(l: Links, place: Place, skip: Rc<dyn Fn()>) -> impl IntoElement {
    l.ensure();
    dynamic(move || {
        if let Some(e) = l.load_error.get().filter(|_| l.status.with(|s| s.is_none())) {
            return vec![view().gap(px(8.0))
                .child(red(format!("Couldn't ask the server: {e}")))
                .child(alone(btn("Try again", Some("rotate-cw"), Btn::Outline, move || ui::task(l.refresh(None)))))
                .into_element()];
        }
        if l.status.with(|s| s.is_none()) {
            return vec![muted("Loading…").into_element()];
        }
        if l.asking() {
            return vec![question(l, skip.clone()).into_element()];
        }
        vec![guide(l, &place).into_element()]
    })
}

// ---------------------------------------------------------------------------
// the guide
// ---------------------------------------------------------------------------

/// The five stages: the current one open, the done ones ticked (a press goes
/// back), the later ones quiet.
fn guide(l: Links, place: &Place) -> View {
    let t = theme();
    let (at, peek) = (l.at.get(), l.peek.get());
    let Some((shown, reached, error)) = l.with(|s| (bl::shown(s, at, peek), Stage::of(s, at), s.key.as_ref().and_then(|k| k.error.clone()))) else {
        return view();
    };
    let compact = shell::compact();
    let rows = Stage::ALL.into_iter().enumerate().map(|(i, stage)| {
        let (open, done) = (stage == shown, stage < reached);
        let may = !open && stage <= reached;
        let number = view().w(px(22.0)).h(px(22.0)).flex_shrink_0().items_center().justify_center().rounded_full().border_1()
            .border_color(if open { t.primary } else { t.border })
            .bg(if open { t.primary } else { t.primary.opacity(0.0) })
            .child(if done && !open {
                view().child(icon::icon("check", 13.0).text_color(t.primary))
            } else {
                view().child(text(format!("{}", i + 1)).text_size(px(ts::EYEBROW)).font_weight(FontWeight::SEMIBOLD).tabular_nums()
                    .text_color(if open { t.primary_foreground } else { t.muted_foreground }))
            });
        let head = view().flex_row().items_center().gap(px(10.0)).min_h(px(if compact && may { shell::TOUCH } else { 28.0 }))
            .when(may, |d| d.cursor(Cursor::Pointer).hover(|s| s.bg(t.accent)).rounded(ui::r(8.0))
                .on_press(move |_: &PressEvent| {
                    l.note.set(None);
                    l.peek.set((stage < reached).then_some(stage));
                }))
            .child(number)
            .child(say(stage.title()).flex_1().min_w(px(0.0))
                .font_weight(if open { FontWeight::SEMIBOLD } else { FontWeight::NORMAL })
                .text_color(if open || done { t.foreground } else { t.muted_foreground }));
        view().gap(px(8.0)).child(head).when(open, |d| {
            d.child(view().gap(px(12.0)).pl(px(if compact { 0.0 } else { 32.0 })).pb(px(8.0)).child(content(l, place, stage)).child(note(l)).child(primary_button(l, place)))
        })
    });
    view().gap(px(4.0)).when_some(error, |d, e| d.child(red(e))).children(rows)
}

/// What the open stage says and does, without its main button.
fn content(l: Links, place: &Place, stage: Stage) -> View {
    let col = view().gap(px(10.0));
    let site = move || alone(btn("Open Enable Banking", Some("external-link"), Btn::Outline, move || l.open(bl::SITE.to_string())));
    match stage {
        Stage::Join => col
            .child(muted("Enable Banking is a licensed European service that reads your bank once you approve it there. It is free for your own accounts."))
            .child(site()),
        Stage::Register => register(l),
        Stage::Key => col
            .child(muted("Choose the .pem file you just downloaded. Anser checks it with Enable Banking and keeps it encrypted on your server."))
            .when(store::demo(), |d| d.child(alone(btn("Use a made-up key", Some("key-round"), Btn::Outline, move || l.made_up_key())))),
        Stage::Activate => {
            set_interval(POLL_SLOW, move || {
                if !l.busy.get_untracked() {
                    ui::task(l.refresh(None));
                }
            });
            col.child(muted("The application starts inactive. On its page there, press “Activate by linking accounts” and approve at your bank."))
                .child(muted("This page notices by itself."))
                .child(site())
        }
        Stage::Banks => banks(l, place),
    }
}

/// The registration form's values, in its order.
fn register(l: Links) -> View {
    let redirect = bl::redirect(&anser_core::cache::server_url());
    let rows = bl::form(&redirect).into_iter().enumerate().map(move |(i, field)| form_row(l, i, field));
    view().gap(px(10.0))
        .child(muted("Add a new application there, with these values."))
        .child(view().children(rows))
        .child(muted("The page then downloads a .pem file. That file is your key: don't share it."))
        .when(!redirect.returns, |d| d.child(muted("This server has no https address, so the last step asks you to paste one.")))
        .child(alone(btn("Open Enable Banking", Some("external-link"), Btn::Outline, move || l.open(bl::SITE.to_string()))))
}

/// One field of the form: its label, the value, a copy button where it is copied.
fn form_row(l: Links, i: usize, (label, value, copy): (&'static str, String, bool)) -> View {
    let t = theme();
    let compact = shell::compact();
    let side = if compact { shell::TOUCH } else { 28.0 };
    let shown = say(value.clone()).when(!copy, |d| d.text_color(t.muted_foreground));
    let value_row = view().flex_row().items_center().gap(px(8.0)).min_w(px(0.0))
        .child(view().flex_1().min_w(px(0.0)).child(shown))
        .when(copy, |d| {
            d.child(view().w(px(side)).h(px(side)).flex_shrink_0().items_center().justify_center().rounded(ui::r(6.0)).border_1().border_color(t.border)
                .cursor(Cursor::Pointer).hover(|s| s.bg(t.accent))
                .on_press(move |_: &PressEvent| {
                    let _ = set_clipboard_text(value.clone());
                    l.copied.set(Some(i));
                    set_timeout(Duration::from_secs(2), move || {
                        if l.copied.get_untracked() == Some(i) {
                            l.copied.set(None);
                        }
                    });
                })
                .child(dynamic(move || {
                    let done = l.copied.get() == Some(i);
                    vec![icon::icon(if done { "check" } else { "copy" }, 14.0)
                        .text_color(if done { ui::money_in() } else { theme().muted_foreground }).into_element()]
                })))
        });
    let row = view().py(px(if compact { 5.0 } else { 2.0 })).border_b_1().border_color(t.border);
    if compact {
        row.child(ui::caption(label)).child(value_row)
    } else {
        row.flex_row().items_center().gap(px(10.0)).min_h(px(32.0))
            .child(ui::caption_wrap(label).w(px(132.0)).flex_shrink_0())
            .child(value_row.flex_1())
    }
}

// ---------------------------------------------------------------------------
// the last stage: connecting banks
// ---------------------------------------------------------------------------

/// The approval under way, else the connected banks and the picker.
fn banks(l: Links, place: &Place) -> View {
    let col = view().gap(px(12.0));
    if let Some(w) = l.waiting.get() {
        return col.child(waiting(l, place, w));
    }
    let links = l.with(|s| s.links.clone()).unwrap_or_default();
    if links.is_empty() {
        return col.child(picker(l, place));
    }
    poll_history(l, &links, place);
    col.children(links.iter().map(|link| summary(link)))
        .child(if l.adding.get() {
            view().gap(px(10.0)).child(picker(l, place)).child(alone(btn("Cancel", None, Btn::Ghost, move || {
                l.adding.set(false);
                l.chosen.set(None);
            })))
        } else {
            alone(btn("Add another bank", Some("plus"), Btn::Outline, move || {
                l.note.set(None);
                l.query.set(String::new());
                l.adding.set(true);
            }))
        })
}

/// While a new connection's history is read, look again.
fn poll_history(l: Links, links: &[Link], place: &Place) {
    if links.iter().any(|x| x.importing) {
        let changed = place.changed.clone();
        set_interval(POLL_SLOW, move || ui::task(l.refresh(changed.clone())));
    }
}

/// A bank just connected: its accounts.
fn summary(link: &Link) -> View {
    view().flex_row().items_start().gap(px(10.0)).p(px(10.0)).rounded(ui::r(8.0)).border_1().border_color(theme().border)
        .child(mark(&link.bank, &link.source, 24.0))
        .child(view().flex_1().min_w(px(0.0)).gap(px(4.0))
            .child(view().flex_row().items_center().gap(px(8.0))
                .child(say(link.bank.clone()).font_weight(FontWeight::SEMIBOLD))
                .child(icon::icon("check", 14.0).text_color(ui::money_in())))
            .children(account_lines(link))
            .when_some(link.notice.clone(), |d, n| d.child(info(n))))
}

/// A bank's accounts: name and balance, and under them the rows, once the
/// first read is through ("no rows yet" would be wrong until then).
fn account_lines(link: &Link) -> Vec<View> {
    let mut lines: Vec<View> = link.accounts.iter().map(|a| account_line(a, !link.importing || a.rows > 0)).collect();
    if link.importing {
        lines.push(view().child(ui::caption("Reading its history…")));
    }
    lines
}

fn account_line(a: &bl::Account, with_rows: bool) -> View {
    view()
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(say(a.name.clone()).flex_1().min_w(px(0.0)).number_of_lines(1u32))
            .when_some(a.balance, |d, b| {
                let sign = if b < 0. && !fmt::private() { "−" } else { "" };
                d.child(say(format!("{sign}{} {}", fmt::symbol_of(&a.currency), fmt::dec2(b.abs()))).tabular_nums().flex_shrink_0())
            }))
        .when(with_rows, |d| d.child(ui::caption(bl::rows_words(a))))
}

/// Country, search, the banks, and what to know about the chosen one.
fn picker(l: Links, place: &Place) -> View {
    let t = theme();
    let home = place.home.clone();
    let now = match l.country.get() {
        c if c.is_empty() => bl::first_country(&home).to_string(),
        c => c,
    };
    if l.asked_for.get_untracked() != now {
        l.load_banks(now.clone());
    }
    let h = if shell::compact() { shell::TOUCH } else { 30.0 };
    let mut countries = menu().popup_class(POPUP).trigger(btn(country_name(&now), Some("chevron-down"), Btn::Outline, || {}));
    for (code, name) in bl::COUNTRIES {
        let on = code == now;
        countries = countries.child(check_item(name, on, move || {
            l.chosen.set(None);
            l.country.set(code.to_string());
        }));
    }
    let search = view().h(px(h)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(t.input)
        .child(input().w_full().text_size(px(ts::BODY)).placeholder("Search your bank")
            .value(move || l.query.get())
            .on_change(move |v: &str| {
                l.chosen.set(None);
                l.query.set(v.to_owned());
            })
            // Enter stays in the field (the wizard's would press the button)
            .on_submit(|_: &str| {}));
    let list = dynamic(move || vec![bank_rows(l, &now).into_element()]);
    view().gap(px(8.0))
        .child(view().flex_row().items_center().gap(px(8.0))
            .child(ui::caption("Country"))
            .child(countries))
        .child(search)
        .child(list)
}

fn bank_rows(l: Links, country: &str) -> View {
    let t = theme();
    let all = match l.banks.get() {
        Some((c, Ok(all))) if c == country => all,
        Some((c, Err(e))) if c == country => {
            return view().gap(px(8.0))
                .child(red(format!("Couldn't load the banks: {e}")))
                .child(alone(btn("Try again", Some("rotate-cw"), Btn::Outline, move || {
                    l.banks.set(None);
                    l.load_banks(c.clone());
                })));
        }
        _ => return view().child(muted("Loading the banks…")),
    };
    let hits = bl::find(&all, &l.query.get());
    let chosen = l.chosen.get();
    let more = hits.len().saturating_sub(SHOWN);
    let none = hits.is_empty();
    let rows = hits.into_iter().take(SHOWN).map(|b| {
        let on = chosen.as_ref().is_some_and(|c| c.name == b.name);
        let bank = b.clone();
        view().flex_row().items_center().gap(px(10.0)).min_h(px(if shell::compact() { shell::TOUCH } else { 32.0 })).px(px(8.0))
            .rounded(ui::r(8.0)).border_1().border_color(if on { t.primary } else { t.primary.opacity(0.0) })
            .bg(if on { t.primary.opacity(0.08) } else { t.primary.opacity(0.0) })
            .cursor(Cursor::Pointer).hover(|s| s.bg(t.accent))
            .on_press(move |_: &PressEvent| {
                l.note.set(None);
                l.chosen.set(Some(bank.clone()));
            })
            .child(mark(&b.name, "", 20.0))
            .child(say(b.name.clone()).flex_1().min_w(px(0.0)).number_of_lines(1u32))
            .when(on, |d| d.child(icon::icon("check", 14.0).text_color(t.primary)))
    });
    let advice = chosen.as_ref().and_then(|c| bl::advice(&c.name, &c.country));
    view().gap(px(2.0))
        .children(rows)
        .when(none, |d| d.child(muted("No bank by that name here.")))
        .when(more > 0, |d| d.child(ui::caption(format!("{more} more: type to find yours"))))
        .when_some(advice, |d, a| d.child(info(a).pt(px(6.0))))
}

/// The reader is at their bank: look until it is connected.
fn waiting(l: Links, place: &Place, w: Wait) -> View {
    let changed = place.changed.clone();
    set_interval(POLL_APPROVAL, move || ui::task(l.refresh(changed.clone())));
    let (finish, entered) = (place.changed.clone(), place.changed.clone());
    let open = l.paste_open.get();
    let h = if shell::compact() { shell::TOUCH } else { 30.0 };
    let url = w.url.clone();
    let paste = view().gap(px(8.0))
        .child(muted(if w.returns {
            "Paste the address your browser ended on."
        } else {
            "Your browser ends on a page that doesn't load. Copy its address and paste it here."
        }))
        .child(view().h(px(h)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(theme().input)
            .child(input().w_full().text_size(px(ts::BODY)).placeholder("https://…")
                .value(move || l.paste.get())
                .on_change(move |v: &str| l.paste.set(v.to_owned()))
                .on_submit(move |_: &str| l.finish(entered.clone()))))
        .child(alone(btn("Finish", None, Btn::Outline, move || l.finish(finish.clone()))));
    view().gap(px(10.0))
        .child(say(format!("Approve at {}, then come back here.", w.bank)).font_weight(FontWeight::MEDIUM))
        .child(muted("Waiting for the bank…"))
        // the desktop opened it already; a browser's button is the main one
        .when(!ui::WEB && !url.is_empty(), |d| {
            d.child(alone(btn(&format!("Open {}'s page again", w.bank), Some("external-link"), Btn::Outline, move || l.open(url.clone()))))
        })
        .when(w.returns, |d| d.child(alone(btn("It didn't come back?", Some(if open { "chevron-down" } else { "chevron-right" }), Btn::Ghost,
            move || l.paste_open.update(|o| *o = !*o)))))
        .when(open, |d| d.child(paste))
        .child(alone(btn("Cancel", None, Btn::Ghost, move || {
            l.waiting.set(None);
            l.note.set(None);
        })))
}

// ---------------------------------------------------------------------------
// Settings, Data sources
// ---------------------------------------------------------------------------

/// The "European banks" section; nothing for a server without it.
pub fn settings(l: Links, home: String, changed: Rc<dyn Fn()>) -> impl IntoElement {
    // each visit reads it again: access runs out, reads fail and approvals
    // arrive while away
    ui::task(l.refresh(Some(changed.clone())));
    let place = Place { wizard: false, home, changed: Some(changed) };
    dynamic(move || {
        if l.unsupported.get() {
            return Vec::new();
        }
        let body = match l.with(|s| s.clone()) {
            None => ui::card().child(match l.load_error.get() {
                Some(e) => red(format!("Couldn't ask the server: {e}")),
                None => muted("Loading…"),
            }),
            Some(s) => match &s.key {
                None if l.setup.get() => ui::card().gap(px(10.0))
                    .child(guide(l, &place))
                    .child(alone(btn("Close", None, Btn::Ghost, move || l.setup.set(false)))),
                None => pitch(l),
                Some(k) if !k.active => ui::card().gap(px(10.0)).child(guide(l, &place)).child(key_line(l, &k.hint)),
                Some(k) => connected(l, &place, &s.links, k),
            },
        };
        vec![view().gap(px(sp::M))
            .child(ui::section("European banks", "read by themselves, read-only"))
            .child(body)
            .into_element()]
    })
}

fn pitch(l: Links) -> View {
    ui::card().gap(px(10.0))
        .child(muted("Transactions and balances from your bank arrive by themselves, through Enable Banking, a licensed service. It can only read. You approve at your bank, and renew every six months at most. Free for your own accounts."))
        .child(alone(btn("Set it up", Some("landmark"), Btn::Primary, move || {
            l.note.set(None);
            l.setup.set(true);
        })))
}

fn connected(l: Links, place: &Place, links: &[Link], key: &bl::Key) -> View {
    let t = theme();
    let rule = move || view().h(px(1.0)).bg(t.border);
    let now = chrono::Utc::now().timestamp_millis();
    let mut card = ui::card().gap(px(12.0)).when_some(key.error.clone(), |d, e| d.child(red(e)));
    let under_way = l.waiting.get();
    if let Some(w) = under_way.clone() {
        card = card.child(waiting(l, place, w)).child(primary_button(l, place)).child(rule());
    } else {
        poll_history(l, links, place);
    }
    for link in links {
        card = card.child(row(l, place, link, now)).child(rule());
    }
    if under_way.is_none() {
        let adding = l.adding.get() || links.is_empty();
        card = card.child(if adding {
            view().gap(px(10.0))
                .child(picker(l, place))
                .child(primary_button(l, place))
                .when(!links.is_empty(), |d| d.child(alone(btn("Cancel", None, Btn::Ghost, move || {
                    l.adding.set(false);
                    l.chosen.set(None);
                }))))
        } else {
            alone(btn("Add a bank", Some("plus"), Btn::Outline, move || {
                l.note.set(None);
                l.chosen.set(None);
                l.query.set(String::new());
                l.adding.set(true);
            }))
        });
    }
    card.child(note(l)).child(key_line(l, &key.hint))
}

/// A connected bank: what it brings, how long for, and what can be done.
fn row(l: Links, place: &Place, link: &Link, now: i64) -> View {
    let access = link.access(now);
    let color = match access {
        Access::Good => theme().muted_foreground,
        Access::Soon(_) => ui::tok("warning"),
        Access::Ended => ui::money_out(),
    };
    let read = link.last_ok_ms.map(|ms| format!("Read {}", crate::ago(ms)));
    let accounts = match link.accounts.len() {
        1 => "1 account".to_string(),
        n => format!("{n} accounts"),
    };
    let asking = l.confirm.get() == Some(Confirm::Disconnect(link.id.clone()));
    let (bank, country, id, changed, p) = (link.bank.clone(), link.country.clone(), link.id.clone(), place.changed.clone(), place.clone());
    let actions = if asking {
        let id2 = id.clone();
        view().gap(px(8.0))
            .child(muted(format!("Disconnect {}? Anser stops reading it. Its rows stay.", link.bank)))
            .child(view().flex_row().flex_wrap().gap(px(8.0))
                .child(btn("Disconnect", None, Btn::Danger, move || l.disconnect(&id2, changed.clone())))
                .child(btn("Keep", None, Btn::Ghost, move || l.confirm.set(None))))
    } else {
        view().flex_row().flex_wrap().gap(px(8.0))
            .child(btn("Renew", Some("rotate-cw"), if access == Access::Good { Btn::Ghost } else { Btn::Outline }, move || {
                l.adding.set(false);
                l.connect(bank.clone(), country.clone(), &p);
            }))
            .child(btn("Disconnect", None, Btn::Ghost, move || l.confirm.set(Some(Confirm::Disconnect(id.clone())))))
    };
    view().flex_row().items_start().gap(px(12.0))
        .child(mark(&link.bank, &link.source, 28.0))
        .child(view().flex_1().min_w(px(0.0)).gap(px(6.0))
            .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                .child(ui::title(link.bank.clone()))
                .child(ui::caption(format!("{} · {accounts}", country_name(&link.country)))))
            .child(view().gap(px(4.0)).max_w(px(420.0)).children(account_lines(link)))
            .child(view().flex_row().flex_wrap().gap(px(8.0))
                .when_some(read, |d, r| d.child(ui::caption(r)))
                .child(ui::caption_wrap(bl::access_words(link, now)).text_color(color)))
            .when_some(link.error.clone(), |d, e| d.child(red(format!("Last read failed: {e}"))))
            .when_some(link.notice.clone(), |d, n| d.child(info(n)))
            .child(actions))
}

fn key_line(l: Links, hint: &str) -> View {
    if l.confirm.get() == Some(Confirm::RemoveKey) {
        return view().gap(px(8.0))
            .child(muted("Remove the key? Every bank disconnects. The rows stay."))
            .child(view().flex_row().flex_wrap().gap(px(8.0))
                .child(btn("Remove the key", None, Btn::Danger, move || l.remove_key()))
                .child(btn("Keep", None, Btn::Ghost, move || l.confirm.set(None))));
    }
    view().flex_row().flex_wrap().items_center().gap(px(8.0))
        .child(ui::caption(format!("Enable Banking key {hint}")).flex_1().min_w(px(150.0)))
        .child(btn("Remove the key", None, Btn::Ghost, move || l.confirm.set(Some(Confirm::RemoveKey))))
}
