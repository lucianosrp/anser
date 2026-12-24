//! The first-run setup wizard (anser_core::onboarding has the steps and
//! their rules; this file is its state and what each step does, `view.rs`
//! draws it). Ported from the GPUI app's pages/onboarding.rs.
//!
//! It opens by itself when there is no local copy and the server can't be
//! reached or doesn't know this device, on an empty server (no data, no
//! configured source, onboarding not done: `anser_core::onboarding::should_run`),
//! from Settings ("Run setup again", with an X to leave), and on its
//! sign-in step whenever the server turns this device away (a 401). While it
//! is open it owns the whole window: no sidebar, tab bar or banners.
//!
//! The steps: a welcome ("Get started" or "Just try it") → where (this
//! machine's server, or one elsewhere; on Android only the second) → sign in
//! (a pairing code, or a new account) → your name → currency and home → your
//! picture → European banks (connect them, or go on: crate::banklink) → your
//! money (logo chips) → one card per API source (its key) →
//! "do you have bank exports?" (and how to get them) → protect this computer's copy (encrypt
//! it; the key in the OS keyring or a passphrase; on Android always a
//! passphrase) → first sync → you're all set. Each step is saved in the
//! profile's `onboarding_step`, so it resumes where it was left.
//!
//! Changed from the GPUI wizard, and why:
//!
//! * One `Wiz` of signals replaces the entity, its subscriptions, the
//!   `fill` / `fill_name` flags and the polling loop that watched the key
//!   save: the key form is `pages::sources::Src`'s (one form, one save), and
//!   a refused key simply stays on the card.
//! * Back, Skip and the primary button are the same on every card, but on
//!   the phone layout they stack full width in a bar under the card, so they
//!   stay under the thumb whatever the card's height; the card scrolls.
//! * "Just try it" relaunches on `--demo` (this app's demo is a flag, not a
//!   profile): there is no runtime switch to port.
//! * The dotted watermark is still, not animated (loaded data and a card
//!   that is only waiting for you draw at once).
//! * The picture step is Settings, Account's own editor (`account::avatar_editor`).

mod view;

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use anser_core::client::{self, Request, WhoAmI};
use anser_core::onboarding::{self, Choice, Place, Protect, Step, Wizard};
use anser_core::signin::{self, CodeSubmit, Signup};
use anser_core::supported::Source;
use nsh_core::prelude::*;
use serde_json::{Value, json};

use crate::banklink::{self, Links};
use crate::pages::account::{Restart, Acct, restart};
use crate::pages::sources::{Src, json_of};
use crate::ui;

pub use view::render;

/// What the wizard asks of the app around it.
pub struct Hooks {
    /// the first sync was asked for and the wizard is done: pull the data
    pub synced: Rc<dyn Fn()>,
    /// this device signed in (a code or a new account): fetch the data
    pub signed_in: Rc<dyn Fn()>,
    /// "Open Upload now"
    pub upload: Rc<dyn Fn()>,
    /// the wizard closed: read the copy again if it wasn't there
    pub closed: Rc<dyn Fn()>,
}

thread_local! {
    static HOOKS: RefCell<Option<Rc<Hooks>>> = const { RefCell::new(None) };
}

/// The app's side, once, at start (the wizard's buttons are plain closures
/// over `Copy` signals, so what they reach in the app waits here).
pub fn install(h: Hooks) {
    HOOKS.with(|c| *c.borrow_mut() = Some(Rc::new(h)));
}

fn hooks() -> Option<Rc<Hooks>> {
    HOOKS.with(|c| c.borrow().clone())
}

pub(crate) type Note = Option<(bool, String)>;

/// There is no server on this computer, and no OS keyring.
pub(crate) fn android() -> bool {
    cfg!(target_os = "android")
}

/// The browser: its server is the page's own origin (no "where" card, no
/// local copy to protect), and it signs in with a session cookie.
pub(crate) fn web() -> bool {
    cfg!(target_family = "wasm")
}

/// Dev/screenshot aid: ANSER_DESKTOP_ONBOARDING (in the browser's demo,
/// `?onboarding=`) opens the wizard at start; a step key (`money`, `protect`,
/// ...) starts it there.
pub fn dev_aid() -> Option<String> {
    #[cfg(target_family = "wasm")]
    let v = crate::store::demo().then(|| crate::web::query_value("onboarding"));
    #[cfg(not(target_family = "wasm"))]
    let v = std::env::var("ANSER_DESKTOP_ONBOARDING").ok();
    v.filter(|s| !s.is_empty())
}

/// The wizard's state: what a press, a reply or a key changes.
#[derive(Clone, Copy)]
pub struct Wiz {
    pub open: Signal<bool>,
    w: Signal<Wizard>,
    /// opened from the app (Settings): the X leaves
    closable: Signal<bool>,
    /// opened because the server turned us away, or signed in during this
    /// setup (a pairing code, or a server that knows this device): once the
    /// profile says the setup is done, close instead of walking it again
    close_when_set_up: Signal<bool>,
    /// an added account that hasn't signed in, with another to go back to
    cancel: Signal<bool>,
    /// it opened by itself once this session (closing it sticks)
    auto_done: Signal<bool>,
    // fields (read inside the inputs' closures only: typing must not redraw the card)
    url: Signal<String>,
    name: Signal<String>,
    ccy: Signal<String>,
    country: Signal<String>,
    city: Signal<String>,
    code: Signal<String>,
    acct_name: Signal<String>,
    acct_email: Signal<String>,
    invite: Signal<String>,
    pass1: Signal<String>,
    pass2: Signal<String>,
    // the sign-in step
    /// None: asking "Do you have a pairing code?"; Some(true) the code; Some(false) a new account
    have_code: Signal<Option<bool>>,
    submit: Signal<CodeSubmit>,
    who: Signal<Option<WhoAmI>>,
    /// signed in to an account that sees no data yet (an invite)
    no_data: Signal<Option<String>>,
    // the catalog
    files: Signal<Vec<Source>>,
    how_toggled: Signal<BTreeSet<String>>,
    /// "Yes, add them" on the exports card: Upload opens once the setup is done
    add_files: Signal<bool>,
    catalog_note: Signal<Option<String>>,
    /// the money step asked for the list itself (once per opening)
    pub(crate) catalog_asked: Signal<bool>,
    /// the API keys' form (the same one Settings, Data sources has)
    src: Src,
    /// European banks (the same one Settings, Data sources has)
    links: Links,
    /// the picture editor and the profile it keeps
    acct: Acct,
    // disclosures
    more: Signal<bool>,
    why: Signal<bool>,
    qr: Signal<bool>,
    // the Protect card
    protect_on: Signal<bool>,
    passphrase: Signal<bool>,
    keyring: Signal<Option<bool>>,
    seal_backups: Signal<bool>,
    protected: Signal<bool>,
    sealed: Signal<bool>,
    key_missing: Signal<bool>,
    server_recipient: Signal<Option<bool>>,
    busy: Signal<bool>,
    note: Signal<Note>,
    /// bumps when the profile filled the fields: the card is built again with the values in
    filled: Signal<u32>,
}

impl Wiz {
    pub fn new(acct: Acct, links: Links) -> Self {
        let s = |v: &str| signal(v.to_string());
        Wiz {
            open: signal(false),
            w: signal(Wizard::new(web())),
            closable: signal(false),
            close_when_set_up: signal(false),
            cancel: signal(false),
            auto_done: signal(false),
            url: s(""),
            name: s(""),
            ccy: s(""),
            country: s(""),
            city: s(""),
            code: s(""),
            acct_name: s(""),
            acct_email: s(""),
            invite: s(""),
            pass1: s(""),
            pass2: s(""),
            have_code: signal(None),
            submit: signal(CodeSubmit::default()),
            who: signal(None),
            no_data: signal(None),
            files: signal(Vec::new()),
            how_toggled: signal(BTreeSet::new()),
            add_files: signal(false),
            catalog_note: signal(None),
            catalog_asked: signal(false),
            src: Src::new(),
            links,
            acct,
            more: signal(false),
            why: signal(false),
            qr: signal(false),
            protect_on: signal(true),
            passphrase: signal(false),
            keyring: signal(None),
            seal_backups: signal(true),
            protected: signal(false),
            sealed: signal(false),
            key_missing: signal(false),
            server_recipient: signal(None),
            busy: signal(false),
            note: signal(None),
            filled: signal(0),
        }
    }

    pub fn is_open(self) -> bool {
        self.open.get()
    }

    /// Open with its X showing (tracked): the browser's Back presses it.
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))] // Back: history.rs
    pub(crate) fn dismissable(self) -> bool {
        let w = self.w.get();
        let gate = w.step == Step::SignIn && !w.paired;
        self.open.get() && ((self.closable.get() && !gate) || (self.cancel.get() && gate))
    }

    /// The X, when it shows.
    #[cfg_attr(not(target_family = "wasm"), allow(dead_code))] // Back: history.rs
    pub(crate) fn dismiss(self) {
        if !untracked(|| self.dismissable()) {
            return;
        }
        let w = self.w.get_untracked();
        if w.step == Step::SignIn && !w.paired { self.cancel_sign_in() } else { self.close() }
    }

    /// The wizard from the start (the welcome card). `closable`: opened from
    /// the app, so its X leaves.
    pub fn open_fresh(self, closable: bool) {
        self.begin(Wizard::new(web()), false, closable);
    }

    /// The server turned this device away: the sign-in step, first.
    pub fn open_sign_in(self) {
        if self.open.get_untracked() {
            return;
        }
        self.begin(Wizard::signing_in(web()), true, false);
        // opened from a pairing code's QR: the code is in the field, and
        // Sign in sends it (never by itself: anyone can make a link)
        #[cfg(target_family = "wasm")]
        if let Some(code) = crate::web::take_link_code() {
            self.have_code.set(Some(true));
            self.code.set(code);
        }
    }

    /// The same, asked for with a copy on screen: it closes back to that.
    pub fn open_sign_in_again(self) {
        if !self.open.get_untracked() {
            self.begin(Wizard::signing_in(web()), true, true);
            // the sign-in card's X
            self.cancel.set(true);
        }
    }

    /// Open by itself, once per session: the empty-server case.
    pub fn open_once(self) {
        if !self.open.get_untracked() && !self.auto_done.get_untracked() {
            self.auto_done.set(true);
            self.open_fresh(false);
        }
    }

    fn begin(self, mut w: Wizard, close_when_set_up: bool, closable: bool) {
        // dev/screenshot aid: ANSER_DESKTOP_ONBOARDING=money starts on that step
        if let Some(s) = dev_aid().as_deref().and_then(Step::from_key) {
            w.step = s;
            // the first cards run for real, so the server's answer decides
            // whether there is a sign-in (a later step pretends it's done)
            if !matches!(s, Step::Welcome | Step::Where) {
                w.paired = s != Step::SignIn;
                w.connected = true;
                w.sign_in = s == Step::SignIn;
                w.place = Some(Place::Remote);
            }
        }
        // there is no server on this computer on Android: only "elsewhere"
        if android() && w.place.is_none() {
            w.place = Some(Place::Remote);
        }
        self.w.set(w);
        self.closable.set(closable);
        self.close_when_set_up.set(close_when_set_up);
        #[cfg(not(target_family = "wasm"))]
        self.cancel.set(anser_core::profiles::cancellable());
        let locale = anser_core::locale::detect();
        self.url.set(anser_core::cache::server_url());
        for (s, v) in [(self.name, String::new()), (self.ccy, locale.0), (self.country, locale.1), (self.city, String::new()),
            (self.code, String::new()), (self.acct_name, String::new()), (self.acct_email, String::new()), (self.invite, String::new()),
            (self.pass1, String::new()), (self.pass2, String::new())] {
            s.set(v);
        }
        self.have_code.set(None);
        self.submit.set(CodeSubmit::default());
        self.who.set(None);
        self.no_data.set(None);
        self.files.set(Vec::new());
        self.how_toggled.set(BTreeSet::new());
        self.add_files.set(false);
        self.catalog_note.set(None);
        self.catalog_asked.set(false);
        for s in [self.more, self.why, self.qr, self.passphrase, self.protected, self.busy] {
            s.set(false);
        }
        self.protect_on.set(true);
        self.seal_backups.set(true);
        self.sealed.set(anser_core::replica::status().encrypted);
        self.key_missing.set(false);
        self.server_recipient.set(None);
        self.note.set(None);
        // the demo's banks start over, so the guide can be walked from the question
        if crate::store::demo() {
            self.links.start_at(crate::banklink::dev_aid().as_deref().unwrap_or("question"));
        }
        // no OS keyring on Android: the passphrase is the only way, never probed
        self.keyring.set(if android() { Some(false) } else { None });
        self.open.set(true);
        self.load();
        // (no keyring in the browser: nothing to probe)
        if !android() && !web() {
            // the keyring probe may wait on D-Bus: off the UI thread
            ui::task(async move {
                #[cfg(not(target_family = "wasm"))]
                if let Ok((ok, missing)) = blocking(|| (anser_core::replica::keyring_available(), anser_core::backups::identity().is_none())).await {
                    self.keyring.set(Some(ok));
                    self.key_missing.set(missing);
                }
            });
        }
    }

    // ---- what the server says ----

    /// Who this device is to the server; once signed in, the catalog (the
    /// checklist) and the profile (where it was left).
    fn load(self) {
        ui::task(async move {
            if let Ok(v) = json_of(client::send(Request::new("GET", "/api/whoami")).await) {
                let who: WhoAmI = serde_json::from_value(v).unwrap_or_default();
                self.w.update(|w| {
                    // a server that wants nothing for writes needs no sign-in either
                    if !w.paired {
                        w.server_answered(who.known() && !who.no_data_yet());
                    }
                    // already talking to a server that knows this device: "where" is answered
                    if w.paired && w.place.is_none() {
                        w.place = Some(Place::Remote);
                    }
                });
                self.who.set(Some(who));
            }
            if signin::needed() {
                return;
            }
            self.load_catalog().await;
            self.links.refresh(None).await;
            let mut w = self.w.get_untracked();
            self.take_links(&mut w);
            // a server from before it: on past the card
            if w.step == Step::Banks && !w.banks {
                let _ = w.next();
            }
            self.w.set(w);
            // the backup key is made only where the server has none yet
            if !android() {
                if let Ok(v) = json_of(client::send(Request::new("GET", "/api/admin/backup-recipient")).await) {
                    self.server_recipient.set(Some(v["recipient"].as_str().is_some_and(|s| !s.is_empty())));
                }
            }
            if let Ok(v) = json_of(client::send(Request::new("GET", "/api/profile")).await) {
                let step = v["onboarding_step"].as_str().and_then(Step::from_key);
                if self.close_when_set_up.get_untracked() && step == Some(Step::Done) {
                    // signed in to a server that's set up: straight to the data
                    return self.leave();
                }
                let pinned = dev_aid().as_deref().and_then(Step::from_key).is_some();
                self.w.update(|w| {
                    if let Some(s) = step {
                        if s != Step::Done && w.applies(s) && !pinned && w.step != Step::SignIn {
                            w.step = s;
                        }
                    }
                });
                let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
                for (sig, val) in [(self.name, s("name")), (self.country, s("home_country")), (self.city, s("home_city")), (self.ccy, s("base_currency"))] {
                    if !val.is_empty() {
                        sig.set(val);
                    }
                }
                self.acct.take_profile(v, true);
                self.filled.update(|n| *n += 1);
                self.show_api_card();
            }
        });
    }

    async fn load_catalog(self) {
        self.src.refresh_async().await;
        match self.src.catalog_now() {
            Some(v) => {
                self.catalog_note.set(None);
                self.catalog_in(&v);
            }
            None => self.catalog_note.set(Some(self.src.load_error().unwrap_or_else(|| "no answer".into()))),
        }
    }

    /// The checklist from a catalog answer.
    fn catalog_in(self, v: &Value) {
        let files = anser_core::supported::parse(v);
        let list: Vec<Choice> = files.iter().filter(|e| e.api).chain(files.iter().filter(|e| !e.api))
            .map(|e| Choice { key: e.key.clone(), label: e.label.clone(), api: e.api, group: e.group })
            .collect();
        self.w.update(|w| {
            // jumping straight to the keys (dev aid): a card for each
            if w.step == Step::ApiSources && w.chosen.is_empty() {
                w.chosen = list.iter().filter(|c| c.api).map(|c| c.key.clone()).collect();
            }
            // jumping straight to the bank exports (dev aid): N26's, or the keys in ANSER_DESKTOP_SOURCES_OPEN
            if w.step == Step::FileSources && w.chosen.is_empty() {
                let want = std::env::var("ANSER_DESKTOP_SOURCES_OPEN").unwrap_or_else(|_| "n26".into());
                w.chosen = want.split(',').map(String::from).filter(|k| list.iter().any(|c| &c.key == k)).collect();
            }
            w.catalog = list;
        });
        self.files.set(files);
        self.show_api_card();
    }

    /// On an API source's card: its form.
    fn show_api_card(self) {
        let w = self.w.get_untracked();
        if w.step != Step::ApiSources {
            return;
        }
        if let Some(key) = w.current_api().map(|c| c.key.clone()) {
            if self.src.editing_now().as_deref() != Some(key.as_str()) {
                self.src.set_up(&key);
            }
        }
    }

    fn signup_mode(self) -> Signup {
        Signup::parse(self.who.with(|w| w.as_ref().map(|w| w.signup.clone()).unwrap_or_default()).as_str())
    }

    fn admin(self) -> bool {
        self.who.with(|w| w.as_ref().is_some_and(|w| w.admin()))
    }

    // ---- moving ----

    fn val(s: Signal<String>) -> String {
        s.get_untracked().trim().to_string()
    }

    /// What the banks say of the steps: whether there is a card, and which
    /// sources need no export.
    fn take_links(self, w: &mut Wizard) {
        w.banks = !self.links.unsupported();
        w.linked = self.links.sources();
    }

    /// How the banks' card is drawn here.
    fn bank_place(self) -> banklink::Place {
        let home = self.w.with_untracked(|w| w.profile.home_country.clone());
        let home = if home.is_empty() { Self::val(self.country) } else { home };
        banklink::Place { wizard: true, home, changed: None }
    }

    /// Save the profile (with the step) on the server. A PUT replaces every
    /// field, so it starts from the server's own profile, read just before,
    /// and lays only what the wizard has (non-empty) over it: a card shown
    /// before the profile arrived must never blank a set-up account. No read,
    /// no write.
    fn save_profile(self, step: Step) {
        // nothing to save to before the server answered and knows this device
        if signin::needed() || crate::store::demo() || !self.w.with_untracked(|w| w.connected && w.paired) {
            return;
        }
        let pr = self.w.with_untracked(|w| w.profile.clone());
        ui::task(async move {
            let mut p = match json_of(client::send(Request::new("GET", "/api/profile")).await) {
                Ok(Value::Object(m)) => m,
                // a new server has no profile yet (null): start from nothing
                Ok(Value::Null) => serde_json::Map::new(),
                Ok(_) | Err(_) => return,
            };
            if !pr.base_currency.is_empty() {
                p.insert("base_currency".into(), json!(pr.base_currency.to_uppercase()));
            }
            if p.get("base_currency").and_then(Value::as_str).is_none_or(str::is_empty) {
                p.insert("base_currency".into(), json!(anser_core::locale::detect().0));
            }
            for (k, v) in [("name", &pr.name), ("home_country", &pr.home_country), ("home_city", &pr.home_city)] {
                if !v.is_empty() {
                    p.insert(k.into(), json!(v));
                }
            }
            // a finished setup stays finished: running it again only moves the step
            // forward to Done
            let was_done = p.get("onboarding_step").and_then(Value::as_str) == Some(Step::Done.key());
            if !was_done || step == Step::Done {
                p.insert("onboarding_step".into(), json!(step.key()));
            }
            match json_of(client::send(Request::new("PUT", "/api/profile").json(&Value::Object(p))).await) {
                Ok(v) => self.acct.take_profile(v["profile"].clone(), false),
                Err(e) => self.note.set(Some((false, format!("Couldn't save the profile: {e}")))),
            }
        });
    }

    /// The next card (if the step allows), saving where the wizard is.
    fn advance(self) {
        let (n, c, h, city) = (Self::val(self.name), Self::val(self.ccy).to_uppercase(), Self::val(self.country).to_uppercase(), Self::val(self.city));
        let mut w = self.w.get_untracked();
        w.profile.name = n;
        w.profile.base_currency = c;
        w.profile.home_country = h;
        w.profile.home_city = city;
        self.take_links(&mut w);
        let r = w.next();
        let step = w.step;
        self.w.set(w);
        match r {
            Ok(_) => {
                self.note.set(None);
                self.more.set(false);
                self.why.set(false);
                self.save_profile(step);
                self.show_api_card();
            }
            Err(why) => self.note.set(Some((false, why.into()))),
        }
    }

    /// Can Back go anywhere? (The sign-in's question first, then the wizard.)
    fn can_go_back(self) -> bool {
        let w = self.w.get();
        (w.step == Step::SignIn && self.have_code.get().is_some() && !w.paired && self.no_data.get().is_none())
            || (w.step != Step::Done && w.back_possible())
    }

    /// Back one card (Esc).
    pub fn go_back(self) {
        let mut w = self.w.get_untracked();
        if w.step == Step::SignIn && self.have_code.get_untracked().is_some() && !w.paired {
            self.have_code.set(None);
        } else if w.step != Step::Done && w.back_possible() {
            w.back();
            self.w.set(w);
            self.show_api_card();
        } else {
            return;
        }
        self.note.set(None);
        self.more.set(false);
        self.why.set(false);
    }

    /// The wizard is over: an added account that never signed in goes (and
    /// the app starts again on the one in use before); the rest closes.
    fn leave(self) {
        #[cfg(not(target_family = "wasm"))]
        if anser_core::profiles::cancel_unfinished().unwrap_or(false) {
            crate::pages::account::relaunch();
        }
        self.open.set(false);
        if let Some(h) = hooks() {
            (h.closed)();
        }
    }

    /// Done, or the X: keep where it was, pull what the first sync fetched.
    pub fn close(self) {
        self.save_profile(Step::Done);
        if self.w.with_untracked(|w| w.synced) {
            if let Some(h) = hooks() {
                (h.synced)();
            }
        }
        self.leave();
    }

    /// The X of a sign-in nobody finished: nothing to save.
    fn cancel_sign_in(self) {
        self.leave();
    }

    // ---- the primary button (and Enter) ----

    pub fn primary(self) {
        if self.busy.get_untracked() || self.src.busy() {
            return;
        }
        let w = self.w.get_untracked();
        match w.step {
            Step::Banks => self.links.press(&self.bank_place(), move || self.advance()),
            Step::Where if w.place.is_some() && !w.connected => self.connect(),
            Step::SignIn if !w.paired => match self.have_code.get_untracked() {
                Some(true) => self.sign_in_with_code(),
                Some(false) if self.no_data.get_untracked().is_none() => self.create_account(),
                _ => {}
            },
            Step::ApiSources => {
                let key = w.current_api().map(|c| c.key.clone()).unwrap_or_default();
                if self.src.typed() {
                    self.note.set(None);
                    // a refused key stays on the card with the server's words
                    self.src.save(Rc::new(move || {
                        self.w.update(|w| {
                            w.saved.insert(key.clone());
                        });
                        self.advance();
                    }));
                } else if self.src.configured(&key) {
                    self.advance();
                } else {
                    self.note.set(Some((false, "Paste the key, or skip this one.".into())));
                }
            }
            Step::Protect if !w.web && !self.protected.get_untracked() => self.protect(),
            Step::FirstSync if !w.synced => self.first_sync(),
            Step::Done => {
                self.close();
                if let Some(h) = hooks().filter(|_| self.add_files.get_untracked()) {
                    (h.upload)();
                }
            }
            _ => self.advance(),
        }
    }

    pub fn skip(self) {
        self.advance();
    }

    /// Desktop "where": does the server answer, and does it know this
    /// machine? Answered: on to the next card.
    #[cfg(target_family = "wasm")]
    fn connect(self) {
        // the browser has no "where" card: its server is the page's own
    }

    #[cfg(not(target_family = "wasm"))]
    fn connect(self) {
        let typed = Self::val(self.url);
        // the likeliest address, to tell whether this computer's own server is meant
        let url = anser_core::sync::server_candidates(&typed).into_iter().next().unwrap_or_default();
        if url.is_empty() {
            self.note.set(Some((false, "Enter the server's address.".into())));
            return;
        }
        self.busy.set(true);
        // this machine's server: reused when it answers, else started (the app owns it)
        let local = anser_core::local_server::is_loopback(&url) && !android();
        self.note.set(local.then(|| (true, "Starting the local server…".to_string())));
        ui::task(async move {
            let r = blocking(move || {
                if local {
                    anser_core::local_server::ensure(&url, &anser_core::cache::dir().join("anser-server.log"))?;
                }
                // any scheme, port or tailnet short name: the address that answers
                let url = anser_core::sync::find_server(if local { &url } else { &typed }).map_err(|e| format!("{e:#}"))?;
                anser_core::cache::save_server_url(&url).map_err(|e| e.to_string())?;
                anser_core::auth::whoami(&url).map(|who| (who, url)).map_err(|e| format!("{e:#}"))
            })
            .await
            .unwrap_or_else(|e| Err(format!("{e:?}")));
            self.busy.set(false);
            match r {
                Ok((who, url)) => {
                    // show the address it settled on (https:// added, say)
                    self.url.set(url);
                    let known = who.known() && !who.no_data_yet();
                    self.w.update(|w| w.server_answered(known));
                    self.who.set(Some(who));
                    if known {
                        // this device is already signed in there: a set-up account
                        // closes the wizard (load reads the profile)
                        self.close_when_set_up.set(true);
                        signin::signed_in();
                        self.load();
                    }
                    self.advance();
                }
                Err(e) => self.note.set(Some((false, e))),
            }
        });
    }

    // ---- signing in ----

    /// The field changed: keep a code's own characters, and send it by itself
    /// once it is whole (once per code: a refused one waits for the owner).
    fn typed_code(self, typed: &str) {
        let code = signin::clean_code(typed);
        self.code.set(code.clone());
        let mut s = self.submit.get_untracked();
        if s.auto(&code) {
            self.submit.set(s);
            self.send_code(code);
        }
    }

    /// The Paste button by the code: the code goes in (and signs in once
    /// whole), or a note says why not.
    fn paste_code(self) {
        ui::task(async move {
            self.note.set(None);
            match signin::pasted_code(&clipboard_text().await) {
                Ok(code) => self.typed_code(&code),
                Err(why) => self.note.set(Some((false, why.into()))),
            }
        });
    }

    /// Enter or Sign in: the code goes, unless a request for a code is out
    /// (a refused code goes again: they asked).
    fn sign_in_with_code(self) {
        let code = Self::val(self.code);
        if let Some(why) = signin::code_problem(&code) {
            self.note.set(Some((false, why.into())));
            return;
        }
        let mut s = self.submit.get_untracked();
        if s.asked(&code, false) {
            self.submit.set(s);
            self.send_code(code);
        }
    }

    fn send_code(self, code: String) {
        self.busy.set(true);
        self.note.set(None);
        let server = anser_core::cache::server_url();
        ui::task(async move {
            // the browser: a session cookie from the server it came from
            #[cfg(target_family = "wasm")]
            let r = {
                let _ = &server;
                match client::send(Request::new("POST", "/api/login").json(&json!({"code": code, "resume_key": signin::resume_key()}))).await {
                    Ok(resp) if resp.ok() => Ok(()),
                    Ok(resp) => Err(signin::refusal(resp.status, &resp.json())),
                    Err(e) => Err(format!("The server didn't answer: {e}")),
                }
            };
            #[cfg(not(target_family = "wasm"))]
            let r = blocking(move || anser_core::auth::pair(&server, &code, &anser_core::auth::default_device_name()).map_err(|e| format!("{e:#}")))
                .await
                .unwrap_or_else(|e| Err(format!("{e:?}")));
            self.busy.set(false);
            let mut s = self.submit.get_untracked();
            s.answered();
            self.submit.set(s);
            match r {
                Ok(_) => {
                    // a pairing code joins an account that exists: if its setup is
                    // done, the data, not the setup again
                    self.close_when_set_up.set(true);
                    self.signed_in()
                }
                Err(e) => self.note.set(Some((false, e))),
            }
        });
    }

    /// "No: create a new account".
    fn create_account(self) {
        let (name, email, invite) = (Self::val(self.acct_name), Self::val(self.acct_email), Self::val(self.invite));
        let mode = self.signup_mode();
        if name.is_empty() {
            self.note.set(Some((false, "Enter your name.".into())));
            return;
        }
        if mode == Signup::Invite {
            if let Some(why) = signin::code_problem(&invite) {
                self.note.set(Some((false, format!("The invite: {why}"))));
                return;
            }
        }
        self.busy.set(true);
        self.note.set(None);
        let server = anser_core::cache::server_url();
        ui::task(async move {
            // the browser: the account and its session cookie in one call
            #[cfg(target_family = "wasm")]
            let r = {
                let _ = &server;
                match client::send(Request::new("POST", "/api/signup/session").json(&json!({"name": name, "email": email, "invite": invite}))).await {
                    Ok(resp) if resp.ok() => {
                        let v = resp.json();
                        Ok((v["data"].as_bool().unwrap_or(true), v["note"].as_str().map(String::from)))
                    }
                    Ok(resp) => Err(signin::refusal(resp.status, &resp.json())),
                    Err(e) => Err(format!("The server didn't answer: {e}")),
                }
            };
            #[cfg(not(target_family = "wasm"))]
            let r = blocking(move || anser_core::auth::signup(&server, &name, &email, &invite, &anser_core::auth::default_device_name()).map(|a| (a.data, a.note)).map_err(|e| format!("{e:#}")))
                .await
                .unwrap_or_else(|e| Err(format!("{e:?}")));
            self.busy.set(false);
            match r {
                Ok((data, note)) => self.account_made(data, note),
                Err(e) => self.note.set(Some((false, e))),
            }
        });
    }

    fn account_made(self, data: bool, note: Option<String>) {
        if data {
            // an account with its data (the first one, the admin; or a
            // household member with a tree of their own): set it up
            self.close_when_set_up.set(false);
            // the name it was made with is the profile's too
            let name = Self::val(self.acct_name);
            self.name.set(name.clone());
            self.w.update(|w| w.profile.name = name);
            self.signed_in();
        } else {
            self.no_data.set(Some(note.unwrap_or_else(|| {
                "Your account is made, but it has no data on this server yet: the admin restarts the server to make it.".into()
            })));
        }
    }

    fn signed_in(self) {
        signin::signed_in();
        self.w.update(|w| w.server_answered(true));
        self.note.set(None);
        if let Some(h) = hooks() {
            (h.signed_in)();
        }
        // the profile decides: a set-up server closes the wizard, else on to the name
        let mut w = self.w.get_untracked();
        let _ = w.next();
        self.w.set(w);
        self.load();
    }

    // ---- the first sync, protecting the copy, the demo ----

    /// Ask the server to fetch everything, then on to the last card (the
    /// server goes on fetching; the app pulls when the wizard closes).
    fn first_sync(self) {
        self.busy.set(true);
        ui::task(async move {
            let r = client::send(Request::new("POST", "/sync")).await;
            self.busy.set(false);
            match r {
                Ok(resp) if resp.status < 400 => {
                    self.w.update(|w| w.synced = true);
                    self.advance();
                }
                other => self.note.set(Some((false, json_of(other).err().unwrap_or_default()))),
            }
        });
    }

    /// The backup-key switch is offered (see onboarding::offer_backup_key).
    fn offer_key(self) -> bool {
        onboarding::offer_backup_key(self.admin(), self.key_missing.get(), self.server_recipient.get())
    }

    fn plan(self) -> Protect {
        onboarding::protect_plan(self.protect_on.get(), self.passphrase.get(), self.keyring.get())
    }

    /// The Protect card's Continue: encrypt this computer's copy (while it
    /// is still empty, so it's instant; a passphrase takes ~0.5 s of Argon2),
    /// and for the admin make the nightly-backup key and hand it to the
    /// server. A key already there is kept: a new one would orphan the
    /// backups sealed to the old.
    #[cfg(target_family = "wasm")]
    fn protect(self) {
        // the browser keeps no copy on disk (the card never shows)
        self.protected.set(true);
        self.advance();
    }

    #[cfg(not(target_family = "wasm"))]
    fn protect(self) {
        use anser_core::{backups, replica};
        let want_enc = self.protect_on.get_untracked() && !self.sealed.get_untracked();
        let want_key = self.seal_backups.get_untracked() && self.offer_key();
        let plan = onboarding::protect_plan(self.protect_on.get_untracked(), self.passphrase.get_untracked(), self.keyring.get_untracked());
        let pass = (plan == Protect::Passphrase).then(|| (self.pass1.get_untracked(), self.pass2.get_untracked()));
        if want_enc {
            match (&plan, &pass) {
                (Protect::Checking, _) => return self.note.set(Some((true, "Checking the OS keyring…".into()))),
                (_, Some((a, b))) if a != b => return self.note.set(Some((false, "The two passphrases differ.".into()))),
                (_, Some((a, _))) if a.chars().count() < 8 => {
                    return self.note.set(Some((false, "8 characters at least (four random words is better).".into())));
                }
                _ => {}
            }
        }
        if !want_enc && !want_key {
            self.protected.set(true);
            return self.advance();
        }
        self.busy.set(true);
        self.note.set(None);
        let pass = pass.map(|(a, _)| a);
        ui::task(async move {
            let r = blocking(move || {
                if want_enc {
                    replica::enable(pass.as_deref(), &crate::unlock::extra_files()).map_err(|e| format!("{e:#}"))?;
                }
                let mut public = None;
                if want_key {
                    let (text, p) = anser_engine::archive::generate_identity();
                    backups::store_identity(&text).map_err(|e| format!("couldn't keep the backup key: {e:#}"))?;
                    public = Some(p);
                }
                Ok::<_, String>(public)
            })
            .await
            .unwrap_or_else(|e| Err(format!("{e:?}")));
            self.busy.set(false);
            match r {
                Ok(public) => {
                    self.protected.set(true);
                    self.sealed.set(self.sealed.get_untracked() || self.protect_on.get_untracked());
                    let mut refused = false;
                    if let Some(public) = public {
                        self.busy.set(true);
                        // the key is kept here either way; a refusal can be sent again from Settings
                        refused = json_of(client::send(Request::new("PUT", "/api/admin/backup-recipient").json(&json!({"recipient": public}))).await).is_err();
                        self.busy.set(false);
                    }
                    self.advance();
                    if refused {
                        self.note.set(Some((false, "The server didn't take the backup key: Settings, Sync & storage, Backups sends it again.".into())));
                    }
                }
                Err(e) => {
                    // the copy may be encrypted already: a retry does only what's left
                    self.sealed.set(replica::status().encrypted);
                    self.note.set(Some((false, e)));
                }
            }
        });
    }

    /// "Just try it": the app starts again on the demo household (made-up
    /// data, nothing sent anywhere).
    pub fn try_demo(self) {
        if self.busy.get_untracked() {
            return;
        }
        self.note.set(Some((true, "Making up a household…".into())));
        restart(&Restart { demo: Some(true), ..Default::default() })
    }
}
