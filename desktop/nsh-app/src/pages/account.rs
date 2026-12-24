//! Settings › Account: who you are on the server and how this device is
//! signed in. The GPUI tab (desktop/app/src/pages/account.rs) held three
//! cards for the Account tab; all three are here.
//!
//! * **You**: the picture (a file you choose, a Gravatar the server fetches
//!   for you, or initials on a colour; each saves at once), the name, base
//!   currency and home (saved with Save).
//! * **Devices**: signed in as X, or not (a one-time pairing code and a name
//!   for this device; the code is sent once it is whole, Enter or Sign in
//!   sends it again). Signed in, one list: this device first, the others by
//!   when they were last used, then the signed-out ones that kept a code.
//!   Each can be renamed and signed out (asked first). "Pair another device"
//!   shows a code and its QR code until that device joins, the code runs out
//!   or Cancel, which ends it on the server too. Signing this device out
//!   hands back a code to jump back in, or none (a shared or lost device).
//! * **Danger zone**: "Delete my account", with its data or without (a
//!   member's; the server's owner has Delete all in Admin).
//!
//! Changed from the GPUI tab, and why:
//!
//! * Confirmations are a panel in the card, not a modal dialog: what will
//!   happen, the phrase to type for the worst, Cancel and a red button. Same
//!   words, no second layer on top of the page, and nothing to dismiss by a
//!   stray click.
//! * The sign-out code shows in the Device card (with Copy) until Done, so it
//!   is never gone before it was seen; no dialog that locks the window.
//! * The eight "code slots" are NSH's `otp_input` (crate::code_cells), with a
//!   Paste button; the sending rule (once per code,
//!   `anser_core::signin::CodeSubmit`) is the same.
//! * "Run setup again" (by Save) opens the setup wizard (crate::onboarding)
//!   over the whole window; in the demo it is "Set up for real" (a restart
//!   on your own data, into the wizard), as in the demo menu.
//! * The demo: nobody is signed in, so there is nothing to sign out of,
//!   pair or delete; the Device card says so and offers none of it.
//! * One `Acct` of signals replaces the entities, the `fill_*` flags and the
//!   `Option<(bool, String)>` notes: a reply fills the fields itself.
//! * In the browser a sign-out is the server's to do (the session cookie is
//!   HttpOnly): with no answer the page says it is still signed in.
//!
//! This tab is the only place that pairs: Doctor's "Pair this device…" button
//! opens it (Doctor used to carry a second form of its own). A successful
//! pairing also marks Doctor's checks stale so its next visit runs again.

use std::rc::Rc;

use anser_core::avatar::{Color, Kind, PRESETS, Spec};
use anser_core::client::{self, Request, WhoAmI};
use anser_core::signin::CodeSubmit;
use nsh_base::theme;
#[cfg(not(target_family = "wasm"))]
use nsh_core::element::pick_paths;
use nsh_core::element::timer;
#[cfg(not(target_family = "wasm"))]
use nsh_core::file_dialog::OpenDialog;
use nsh_core::prelude::*;
use serde_json::{Value, json};

use super::settings::{field, row};
use super::sources::{Json, json_of};
use crate::code_cells::code_cells;
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;
/// What the app calls the machine it runs on.
const HERE: &str = if ui::WEB { "this browser" } else { "this computer" };

/// The page looks for the device a pairing code was made for every so many
/// seconds.
const JOIN_POLL: u64 = 3;

/// A device not used for this long is pointed out.
const IDLE_MS: i64 = 60 * 86_400_000;

pub(super) type Note = Option<(bool, String)>;

/// What the server said about this device.
#[derive(Clone, PartialEq, Default)]
enum Who {
    #[default]
    Asking,
    Failed(String),
    Known(WhoAmI),
}

/// A sign-out or a deletion waiting for its confirmation.
#[derive(Clone, Copy, PartialEq)]
enum Ask {
    SignOut { good: bool },
    /// another of the account's devices, by id
    Device(i64),
    /// every device but this one
    Others,
    Delete { purge: bool },
}

/// Where a sign-out is.
#[derive(Clone, PartialEq, Default)]
enum Exit {
    #[default]
    Idle,
    Working,
    /// the code to jump back in, until Done
    Code(String),
    /// the server didn't answer (why, and which sign-out): try again, or
    /// sign out on this computer only
    Unreached(String, bool),
}

/// The tab's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Acct {
    who: Signal<Who>,
    loaded: Signal<bool>,
    // the device card
    code: Signal<String>,
    device_name: Signal<String>,
    submit: Signal<CodeSubmit>,
    pairing: Signal<bool>,
    pair_note: Signal<Note>,
    new_code: Signal<Option<(String, i64)>>,
    /// how many seconds that code still works
    left: Signal<i64>,
    /// the device being renamed, and the name typed
    renaming: Signal<Option<i64>>,
    new_name: Signal<String>,
    mine: Signal<Json>,
    copied: Signal<bool>,
    ask: Signal<Option<Ask>>,
    typed: Signal<String>,
    exit: Signal<Exit>,
    // you
    profile: Signal<Json>,
    p_name: Signal<String>,
    p_ccy: Signal<String>,
    p_country: Signal<String>,
    p_city: Signal<String>,
    profile_note: Signal<Note>,
    // the picture
    kind: Signal<Kind>,
    av_email: Signal<String>,
    av_initials: Signal<String>,
    av_hex: Signal<String>,
    av_color: Signal<Option<Color>>,
    av_busy: Signal<bool>,
    av_note: Signal<Note>,
    /// the picture the server keeps, saved as a file
    av_pic: Signal<Option<String>>,
    dz_note: Signal<Note>,
}

impl Acct {
    pub fn new() -> Self {
        let s = |v: &str| signal(v.to_string());
        Acct {
            who: signal(Who::Asking),
            loaded: signal(false),
            code: s(""),
            device_name: signal(default_device_name()),
            submit: signal(CodeSubmit::default()),
            pairing: signal(false),
            pair_note: signal(None),
            new_code: signal(None),
            left: signal(0),
            renaming: signal(None),
            new_name: s(""),
            mine: signal(Json::default()),
            copied: signal(false),
            ask: signal(None),
            typed: s(""),
            exit: signal(Exit::Idle),
            profile: signal(Json::default()),
            p_name: s(""),
            p_ccy: s(""),
            p_country: s(""),
            p_city: s(""),
            profile_note: signal(None),
            kind: signal(Kind::Initials),
            av_email: s(""),
            av_initials: s(""),
            av_hex: s(""),
            av_color: signal(None),
            av_busy: signal(false),
            av_note: signal(None),
            av_pic: signal(None),
            dz_note: signal(None),
        }
    }

    pub(crate) fn who(self) -> Option<WhoAmI> {
        self.who.with(|w| match w {
            Who::Known(w) => Some(w.clone()),
            _ => None,
        })
    }

    fn spec(self) -> Spec {
        self.profile.with(|p| Spec::from_profile(p.0.as_ref().unwrap_or(&Value::Null)))
    }

    pub(crate) fn profile_map(self) -> serde_json::Map<String, Value> {
        self.profile.with_untracked(|p| p.0.as_ref().and_then(|p| p.as_object().cloned())).unwrap_or_default()
    }

    /// Open the sign-out's confirmation (the browser's avatar menu).
    #[cfg(target_family = "wasm")]
    pub(crate) fn ask_sign_out(self) {
        self.ask.set(Some(Ask::SignOut { good: false }));
    }

    /// The setup wizard signed in (perhaps with the code still on this tab).
    pub(crate) fn signed_in_again(self) {
        if matches!(self.exit.get_untracked(), Exit::Code(_)) {
            self.exit.set(Exit::Idle);
        }
        self.refresh();
    }

    /// Signed in as an admin of the server (the Admin tab shows then).
    pub(super) fn admin(self) -> bool {
        self.who().is_some_and(|w| w.admin())
    }

    /// Whoami was asked for at least once.
    pub(super) fn asked(self) -> bool {
        self.loaded.get_untracked()
    }

    /// Whoami; false when the server didn't answer.
    async fn ask_who(self) -> bool {
        match json_of(client::send(Request::new("GET", "/api/whoami")).await) {
            Ok(v) => {
                let w: WhoAmI = serde_json::from_value(v).unwrap_or_default();
                // the sidebar and the accounts on this computer name the account
                #[cfg(not(target_family = "wasm"))]
                if !crate::store::demo() {
                    if let Some(u) = &w.user {
                        let _ = anser_core::profiles::set_identity(&u.name, Some(u.id));
                    }
                }
                self.who.set(Who::Known(w));
                true
            }
            Err(e) => {
                self.who.set(Who::Failed(e));
                false
            }
        }
    }

    /// Ask the server again: whoami always; the profile and this account's
    /// devices once signed in (a turned-away device would only hear 401).
    pub fn refresh(self) {
        self.loaded.set(true);
        ui::task(async move {
            if !self.ask_who().await || anser_core::signin::needed() {
                return;
            }
            self.refresh_mine().await;
            if let Ok(v) = json_of(client::send(Request::new("GET", "/api/profile")).await) {
                self.take_profile(v, true);
            }
        });
    }

    async fn refresh_mine(self) {
        if let Ok(v) = json_of(client::send(Request::new("GET", "/api/me/devices")).await) {
            self.mine.set(Json(Some(v)));
        }
    }

    /// A profile arrived (loaded or saved): keep it. `fill`: put it in the
    /// fields too (a load; a save leaves what is typed).
    pub(crate) fn take_profile(self, p: Value, fill: bool) {
        let spec = Spec::from_profile(&p);
        if fill {
            let s = |k: &str| p[k].as_str().unwrap_or("").to_string();
            self.p_name.set(s("name"));
            self.p_ccy.set(s("base_currency"));
            self.p_country.set(s("home_country"));
            self.p_city.set(s("home_city"));
            self.kind.set(spec.kind);
            self.av_color.set(spec.color);
            self.av_email.set(spec.email.clone());
            self.av_initials.set(spec.initials.clone());
            self.av_hex.set(match spec.color {
                Some(Color::Hex(h)) => format!("#{h:06x}"),
                _ => String::new(),
            });
        }
        self.profile.set(Json(Some(p)));
        if spec.has_picture() {
            self.fetch_picture(false);
        } else {
            self.av_pic.set(None);
        }
    }

    /// The picture the server keeps, as a file the preview can show.
    fn fetch_picture(self, refresh: bool) {
        let path = if refresh { "/api/profile/avatar?refresh=1" } else { "/api/profile/avatar" };
        ui::task(async move {
            match client::send(Request::new("GET", path)).await {
                // the browser has no files: the picture it fetched with the data
                // (anser_core::preload) is the one the avatar draws
                #[cfg(target_family = "wasm")]
                Ok(r) if r.status == 200 && r.body.starts_with(b"\x89PNG") => {
                    use base64::Engine as _;
                    let data = base64::engine::general_purpose::STANDARD.encode(&r.body);
                    self.av_pic.set(Some(format!("data:image/png;base64,{data}")));
                    anser_core::preload::set_avatar(Some(r.body));
                    self.av_busy.set(false);
                }
                #[cfg(not(target_family = "wasm"))]
                Ok(r) if r.status == 200 && r.body.starts_with(b"\x89PNG") => {
                    let stamp = self.spec().updated.unwrap_or(0);
                    let file = anser_core::cache::dir().join(format!("avatar-{stamp}.png"));
                    let out = file.clone();
                    let saved = blocking(move || {
                        let dir = out.parent().unwrap_or(std::path::Path::new("."));
                        anser_core::replica::keeping(dir, || Ok(std::fs::create_dir_all(dir).and_then(|_| std::fs::write(&out, &r.body))?))
                            .map_err(|e| e.to_string())
                    })
                    .await;
                    if matches!(saved, Ok(Ok(()))) {
                        self.av_pic.set(Some(file.display().to_string()));
                    }
                    self.av_busy.set(false);
                }
                Ok(r) if r.status == 404 => {
                    self.av_pic.set(None);
                    self.av_busy.set(false);
                }
                other => {
                    self.av_busy.set(false);
                    self.av_note.set(Some((false, json_of(other).err().unwrap_or_default())));
                }
            }
        });
    }

    // ---- sign in ----

    /// Enter or Sign in: the code goes, even one already sent and refused
    /// (they ask again knowingly); not while a request is out.
    fn pair_asked(self, signed: Rc<dyn Fn()>) {
        let code = self.code.get_untracked();
        if let Some(why) = anser_core::signin::code_problem(&code) {
            self.pair_note.set(Some((false, why.into())));
            return;
        }
        let mut s = self.submit.get_untracked();
        if s.asked(&code, false) {
            self.submit.set(s);
            self.pair(signed);
        }
    }

    /// The field changed: keep a code's own characters, and send it by itself
    /// once it is whole (once per code: a refused one waits for the owner).
    fn typed_code(self, typed: &str, signed: Rc<dyn Fn()>) {
        let code = anser_core::signin::clean_code(typed);
        self.code.set(code.clone());
        let mut s = self.submit.get_untracked();
        if s.auto(&code) {
            self.submit.set(s);
            self.pair(signed);
        }
    }

    fn paste(self, signed: Rc<dyn Fn()>) {
        ui::task(async move {
            self.pair_note.set(None);
            match anser_core::signin::pasted_code(&clipboard_text().await) {
                Ok(code) => self.typed_code(&code, signed),
                Err(why) => self.pair_note.set(Some((false, why.into()))),
            }
        });
    }

    fn pair(self, signed: Rc<dyn Fn()>) {
        let code = self.code.get_untracked();
        let name = self.device_name.get_untracked().trim().to_string();
        let server = anser_core::cache::server_url();
        self.pairing.set(true);
        self.pair_note.set(None);
        ui::task(async move {
            // the browser: a session cookie from the server it came from
            #[cfg(target_family = "wasm")]
            let r: Result<Result<WebDev, String>, String> = {
                let _ = &server;
                // no name typed: the server calls it after the browser
                let body = json!({"code": code, "device_name": name, "resume_key": anser_core::signin::resume_key()});
                Ok(match client::send(Request::new("POST", "/api/login").json(&body)).await {
                    Ok(resp) if resp.ok() => Ok(WebDev { name: resp.json()["device"]["name"].as_str().unwrap_or(HERE).to_string() }),
                    Ok(resp) => Err(anser_core::signin::refusal(resp.status, &resp.json())),
                    Err(e) => Err(e),
                })
            };
            #[cfg(not(target_family = "wasm"))]
            let r = blocking(move || anser_core::auth::pair(&server, &code, &name).map_err(|e| format!("{e:#}"))).await;
            self.pairing.set(false);
            let mut s = self.submit.get_untracked();
            s.answered();
            self.submit.set(s);
            match r {
                Ok(Ok(d)) => {
                    self.pair_note.set(Some((true, format!("Paired as {}.", d.name))));
                    self.code.set(String::new());
                    anser_core::signin::signed_in();
                    self.refresh();
                    signed();
                }
                Ok(Err(e)) => self.pair_note.set(Some((false, e))),
                Err(e) => self.pair_note.set(Some((false, format!("{e:?}")))),
            }
        });
    }

    // ---- this account's devices ----

    /// A pairing code for another of this account's own devices, on screen
    /// until that device joins or the code expires.
    fn my_code(self) {
        ui::task(async move {
            self.pair_note.set(None);
            // the devices there are now: one more is the one that joined
            self.refresh_mine().await;
            let before = self.mine.with_untracked(|m| device_ids(m.0.as_ref()));
            match json_of(client::send(Request::new("POST", "/api/me/pair-code")).await) {
                Ok(v) => {
                    self.copied.set(false);
                    let code = (v["code"].as_str().unwrap_or("").to_string(), v["expires"].as_i64().unwrap_or(0));
                    self.left.set(seconds_left(code.1));
                    self.new_code.set(Some(code.clone()));
                    self.wait_for_join(code, before).await;
                }
                Err(e) => self.pair_note.set(Some((false, e))),
            }
        });
    }

    /// Look for the device `code` was made for, while that code is the one
    /// on screen.
    async fn wait_for_join(self, code: (String, i64), mut before: Vec<i64>) {
        for tick in 1u64.. {
            timer(std::time::Duration::from_secs(1)).await;
            if self.new_code.with_untracked(|c| c.as_ref() != Some(&code)) {
                return;
            }
            self.left.set(seconds_left(code.1));
            if tick % JOIN_POLL != 0 && self.left.get_untracked() > 0 {
                continue;
            }
            self.refresh_mine().await;
            // cancelled while that was out
            if self.new_code.with_untracked(|c| c.as_ref() != Some(&code)) {
                return;
            }
            // this device is always one of them: none means the first ask failed
            if before.is_empty() {
                before = self.mine.with_untracked(|m| device_ids(m.0.as_ref()));
            }
            let joined = self.mine.with_untracked(|m| joined(m.0.as_ref(), &before));
            if let Some(name) = joined {
                self.new_code.set(None);
                self.pair_note.set(Some((true, format!("{name} is signed in."))));
                return;
            }
            if self.left.get_untracked() <= 0 {
                self.new_code.set(None);
                self.pair_note.set(Some((false, "The code expired before a device used it. Make a new one.".into())));
                return;
            }
        }
    }

    /// The code on screen goes, and stops working.
    fn cancel_code(self) {
        self.new_code.set(None);
        ui::task(async move {
            if let Err(e) = json_of(client::send(Request::new("DELETE", "/api/me/pair-code")).await) {
                self.pair_note.set(Some((false, format!("The code still works until it runs out: {e}"))));
            }
        });
    }

    fn revoke_mine(self, id: i64) {
        self.change_devices(Request::new("DELETE", &format!("/api/me/devices/{id}")), |_| "Device signed out.".into());
    }

    fn sign_out_others(self) {
        self.new_code.set(None);
        self.change_devices(Request::new("DELETE", "/api/me/devices"), |v| match v["signed_out"].as_i64() {
            Some(1) => "1 device signed out.".into(),
            n => format!("{} devices signed out.", n.unwrap_or(0)),
        });
    }

    fn rename_device(self, id: i64) {
        let name = self.new_name.get_untracked().trim().to_string();
        if name.is_empty() {
            return self.pair_note.set(Some((false, "A device needs a name.".into())));
        }
        self.renaming.set(None);
        self.change_devices(Request::new("PATCH", &format!("/api/me/devices/{id}")).json(&json!({"name": name})), move |_| format!("Renamed to {name}."));
    }

    /// Send a change to the account's devices, say how it went, list them again.
    fn change_devices(self, req: Request, done: impl FnOnce(&Value) -> String + 'static) {
        self.ask.set(None);
        self.pair_note.set(None);
        ui::task(async move {
            self.pair_note.set(Some(match json_of(client::send(req).await) {
                Ok(v) => (true, done(&v)),
                Err(e) => (false, e),
            }));
            self.refresh_mine().await;
        });
    }

    // ---- sign out ----

    /// The confirmed sign-out: the server first (the token is still good),
    /// then the code to jump back in, then this computer lets go.
    fn sign_out_now(self, good: bool) {
        self.ask.set(None);
        self.new_code.set(None);
        self.pair_note.set(None);
        self.exit.set(Exit::Working);
        let server = anser_core::cache::server_url();
        ui::task(async move {
            // the browser: only the server can end its session
            #[cfg(target_family = "wasm")]
            let r: Result<Result<Option<String>, String>, String> = {
                let _ = &server;
                let key = if good { None } else { anser_core::signin::ensure_resume_key() };
                if !good && key.is_none() {
                    self.exit.set(Exit::Idle);
                    return self.pair_note.set(Some((false, "This browser can't store what a code to jump back in needs (private browsing?). \
                        Still signed in: pair another device first, or sign out without a code.".into())));
                }
                Ok(json_of(client::send(Request::new("POST", "/api/logout").json(&json!({"resume_key": key}))).await)
                    .map(|v| v["reconnect_code"].as_str().filter(|c| !c.is_empty()).map(String::from)))
            };
            #[cfg(not(target_family = "wasm"))]
            let r = blocking(move || {
                let code = anser_core::auth::logout(&server, !good).map_err(|e| format!("{e:#}"))?;
                // the token and the copy go now: the window may close on the code
                if code.is_some() {
                    if let Err(e) = anser_core::profiles::sign_out_active() {
                        log::warn!("sign out: {e:#}");
                    }
                }
                Ok::<_, String>(code)
            })
            .await;
            match r {
                Ok(Ok(Some(code))) => {
                    // its file went with the copy
                    #[cfg(not(target_family = "wasm"))]
                    self.av_pic.set(None);
                    self.copied.set(false);
                    self.exit.set(Exit::Code(code));
                }
                // signed out, no code (for good, or a server older than codes)
                Ok(Ok(None)) => leave(),
                Ok(Err(e)) => self.exit.set(Exit::Unreached(e, good)),
                Err(e) => self.exit.set(Exit::Unreached(format!("{e:?}"), good)),
            }
        });
    }

    /// Danger zone: this account goes, with its data or not. Then this
    /// computer lets go of it too.
    fn delete_me(self, purge: bool) {
        self.ask.set(None);
        ui::task(async move {
            match json_of(client::send(Request::new("POST", "/api/me/delete").json(&json!({"purge": purge}))).await) {
                Ok(_) => {
                    #[cfg(not(target_family = "wasm"))]
                    {
                        let me = anser_core::profiles::active();
                        if anser_core::profiles::remove(&me.id).is_err() {
                            let _ = anser_core::auth::forget(&anser_core::cache::server_url());
                        }
                    }
                    relaunch();
                }
                Err(e) => self.dz_note.set(Some((false, e))),
            }
        });
    }

    // ---- you ----

    fn save_profile(self) {
        let mut p = self.profile_map();
        let val = |s: Signal<String>| s.get_untracked().trim().to_string();
        p.insert("name".into(), json!(val(self.p_name)));
        p.insert("base_currency".into(), json!(val(self.p_ccy).to_uppercase()));
        p.insert("home_country".into(), json!(val(self.p_country).to_uppercase()));
        p.insert("home_city".into(), json!(val(self.p_city)));
        ui::task(async move {
            match json_of(client::send(Request::new("PUT", "/api/profile").json(&Value::Object(p))).await) {
                Ok(v) => {
                    self.take_profile(v["profile"].clone(), false);
                    self.profile_note.set(Some((true, if v["name_taken"] == json!(true) {
                        "Saved. Another account on this server has that name, so its admins still see yours under the old one.".into()
                    } else {
                        "Saved.".to_string()
                    })));
                    // the account took the name too: the sidebar, Admin
                    self.ask_who().await;
                }
                Err(e) => self.profile_note.set(Some((false, e))),
            }
        });
    }

    /// The server answered a picture change with the profile.
    fn avatar_saved(self, v: &Value, note: &str) {
        self.av_note.set(Some((true, note.into())));
        self.take_profile(v["profile"].clone(), false);
    }

    /// The browser's picker, then the picked file as it is.
    #[cfg(target_family = "wasm")]
    fn upload(self) {
        self.av_note.set(None);
        // asked for in the press itself: a browser opens it for nothing less
        let pick = client::pick_image();
        ui::task(async move {
            match pick.await {
                Ok(names) if !names.is_empty() => {}
                Ok(_) => return,
                Err(e) => return self.av_note.set(Some((false, format!("The file picker didn't open ({e}).")))),
            }
            self.av_busy.set(true);
            match json_of(client::send_picked("/api/profile/avatar").await) {
                Ok(v) => self.avatar_saved(&v, "Saved: the server keeps a 256×256 copy."),
                Err(e) => self.av_note.set(Some((false, e))),
            }
            self.av_busy.set(false);
        });
    }

    #[cfg(not(target_family = "wasm"))]
    fn upload(self) {
        self.av_note.set(None);
        ui::task(async move {
            let picked = match pick_paths(OpenDialog::files().title("Choose a picture").button_label("Use as picture")).await {
                Ok(Some(p)) => p,
                Ok(None) => return,
                Err(e) => return self.av_note.set(Some((false, format!("The file picker didn't open ({e}).")))),
            };
            let Some(path) = picked.into_iter().next() else { return };
            self.av_busy.set(true);
            let bytes = match blocking(move || std::fs::read(&path)).await {
                Ok(Ok(b)) => b,
                other => {
                    self.av_busy.set(false);
                    let why = match other {
                        Ok(Err(e)) => e.to_string(),
                        Err(e) => format!("{e:?}"),
                        Ok(Ok(_)) => unreachable!(),
                    };
                    return self.av_note.set(Some((false, format!("Couldn't read the file: {why}"))));
                }
            };
            let mut req = Request::new("PUT", "/api/profile/avatar");
            req.body = Some(bytes);
            req.content_type = Some("application/octet-stream".into());
            match json_of(client::send(req).await) {
                Ok(v) => self.avatar_saved(&v, "Saved: the server keeps a 256×256 copy."),
                Err(e) => self.av_note.set(Some((false, e))),
            }
            self.av_busy.set(false);
        });
    }

    fn use_gravatar(self) {
        let email = self.av_email.get_untracked().trim().to_string();
        if !email.contains('@') {
            self.av_note.set(Some((false, "Enter the email your Gravatar is under.".into())));
            return;
        }
        self.av_busy.set(true);
        self.av_note.set(None);
        ui::task(async move {
            let r = client::send(Request::new("POST", "/api/profile/avatar/gravatar").json(&json!({"email": email}))).await;
            self.av_busy.set(false);
            match r {
                Ok(resp) if resp.status == 404 => self.av_note.set(Some((false, "No Gravatar for this email.".into()))),
                other => match json_of(other) {
                    Ok(v) => self.avatar_saved(&v, "Using your Gravatar. The server fetches it again daily."),
                    Err(e) => self.av_note.set(Some((false, e))),
                },
            }
        });
    }

    fn save_initials(self) {
        let letters = self.av_initials.get_untracked().trim().to_string();
        if letters.chars().count() > 2 || !letters.chars().all(char::is_alphanumeric) {
            self.av_note.set(Some((false, "Initials are one or two letters (empty: from your name).".into())));
            return;
        }
        let typed = self.av_hex.get_untracked().trim().to_string();
        let color = if typed.is_empty() {
            self.av_color.get_untracked()
        } else {
            let hex = if typed.starts_with('#') { typed } else { format!("#{typed}") };
            match Color::parse(&hex) {
                Some(c) => Some(c),
                None => return self.av_note.set(Some((false, "A colour is #rrggbb, like #7aa2f7.".into()))),
            }
        };
        let mut p = self.profile_map();
        p.entry("base_currency").or_insert(json!(anser_core::locale::detect().0));
        p.insert("avatar_kind".into(), json!("initials"));
        p.insert("avatar_initials".into(), json!(letters));
        p.insert("avatar_color".into(), json!(color.map(Color::key).unwrap_or_default()));
        self.av_busy.set(true);
        self.av_note.set(None);
        ui::task(async move {
            let r = json_of(client::send(Request::new("PUT", "/api/profile").json(&Value::Object(p))).await);
            self.av_busy.set(false);
            match r {
                Ok(v) => self.avatar_saved(&v, "Saved."),
                Err(e) => self.av_note.set(Some((false, e))),
            }
        });
    }

    /// The spec as it would look with what is typed now (the preview).
    fn pending(self) -> Spec {
        let mut s = self.spec();
        if self.kind.get() == Kind::Initials {
            s.kind = Kind::Initials;
            s.initials = self.av_initials.get().trim().to_uppercase();
            let typed = self.av_hex.get().trim().to_string();
            let hex = if typed.starts_with('#') { typed } else { format!("#{typed}") };
            s.color = Color::parse(&hex).or(self.av_color.get());
        }
        s
    }
}

impl Default for Acct {
    fn default() -> Self {
        Self::new()
    }
}

/// This computer lets go of the account: the token goes, and the account (or
/// its local copy, when it is the only one), then the app starts again.
#[cfg(target_family = "wasm")]
pub(super) fn leave() {
    // the session is the server's to end: the page again, on the sign-in screen
    anser_core::signin::user_action();
    relaunch()
}

#[cfg(not(target_family = "wasm"))]
pub(super) fn leave() -> ! {
    let p = anser_core::profiles::active();
    let _ = anser_core::auth::forget_key(&p.token_key);
    if anser_core::profiles::list().len() > 1 {
        let _ = anser_core::profiles::remove(&p.id);
    } else {
        let _ = std::fs::remove_dir_all(anser_core::profiles::dir_of(&p.id));
    }
    relaunch()
}

/// Start this program again with the same arguments: the account in use
/// changed, so every page and cache starts clean.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn relaunch() -> ! {
    restart(&Restart::default())
}

/// The web: the page again (a navigation: the app that runs on is the old one
/// until the browser swaps the document).
#[cfg(target_family = "wasm")]
pub(crate) fn relaunch() {
    restart(&Restart::default())
}

/// How [`restart`] differs from the last start.
#[derive(Default)]
pub(crate) struct Restart<'a> {
    /// the account *Add an account…* just made: this start keeps it though it
    /// has not signed in yet (`ANSER_DESKTOP_ADDING`, as the GPUI app's)
    pub adding: Option<&'a str>,
    /// `--demo` goes (leaving the demo) or comes (trying it)
    pub demo: Option<bool>,
    /// open the setup wizard at the next start (`ANSER_DESKTOP_SETUP`)
    pub setup: bool,
}

/// [`relaunch`], with changes (the accounts menu).
#[cfg(target_family = "wasm")]
pub(crate) fn restart(how: &Restart) {
    // the page again: with `?demo=1` to try the demo, without to leave it
    let _ = match how.demo {
        Some(true) => anser_core::demo::enter_web(),
        Some(false) => anser_core::demo::leave_web(),
        None => anser_core::sync::pull().is_ok(),
    };
}

#[cfg(not(target_family = "wasm"))]
pub(crate) fn restart(how: &Restart) -> ! {
    // exec doesn't run Drop: stop the local server this app owns first
    anser_core::local_server::stop_owned();
    // exe_path: after an update replaced the file, current_exe ends in " (deleted)"
    if let Ok(exe) = anser_core::selfupdate::exe_path() {
        let mut cmd = std::process::Command::new(&exe);
        let mut args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).filter(|a| !(how.demo.is_some() && a == "--demo")).collect();
        if how.demo == Some(true) {
            args.push("--demo".into());
        }
        cmd.args(args);
        if how.setup {
            cmd.env(crate::accounts_menu::SETUP_ENV, "1");
        } else {
            cmd.env_remove(crate::accounts_menu::SETUP_ENV);
        }
        match how.adding {
            Some(id) => cmd.env(crate::accounts_menu::ADDING_ENV, id),
            None => cmd.env_remove(crate::accounts_menu::ADDING_ENV),
        };
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            let e = cmd.exec();
            eprintln!("restarting failed: {e}");
        }
        #[cfg(not(unix))]
        {
            let _ = cmd.spawn();
        }
    }
    std::process::exit(0)
}

// ---------------------------------------------------------------------------
// the view
// ---------------------------------------------------------------------------

pub(super) fn note(n: Note) -> Option<View> {
    n.map(|(ok, n)| view().child(ui::caption_wrap(n).text_color(if ok { theme().muted_foreground } else { ui::money_out() })))
}

pub(super) fn when_of(ms: Option<i64>, fmt: &str) -> Option<String> {
    ms.and_then(chrono::DateTime::from_timestamp_millis).map(|d| d.with_timezone(&chrono::Local).format(fmt).to_string())
}

/// One of this account's devices, as a row says it.
#[derive(Clone, Debug, PartialEq)]
struct Dev {
    id: i64,
    name: String,
    /// "active 2 h ago · added 3 Dec 2026", "signed out 3 Dec 2026"
    line: String,
    kind: DevKind,
    /// signed in, and not used for [`IDLE_MS`]
    idle: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum DevKind {
    This,
    Other,
    /// signed out, with a code to jump back in
    Out,
}

impl Dev {
    /// Its icon, from what it is called (a browser is named after itself and
    /// its system, a computer after its host).
    fn icon(&self) -> &'static str {
        let n = self.name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
        if has(&["phone", "android", "pixel", "galaxy", "ipad", "tablet"]) {
            "smartphone"
        } else if has(&["firefox", "chrome", "safari", "edge", "browser"]) {
            "globe"
        } else {
            "laptop"
        }
    }
}

/// Whole seconds until `expires`.
fn seconds_left(expires: i64) -> i64 {
    (expires - chrono::Utc::now().timestamp_millis()).max(0) / 1000
}

/// "9:05"
fn clock(secs: i64) -> String {
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn device_ids(mine: Option<&Value>) -> Vec<i64> {
    mine.and_then(|m| m["devices"].as_array()).map(|a| a.iter().filter_map(|d| d["id"].as_i64()).collect()).unwrap_or_default()
}

/// The name of a device that wasn't there `before`.
fn joined(mine: Option<&Value>, before: &[i64]) -> Option<String> {
    let d = mine?["devices"].as_array()?.iter().find(|d| d["id"].as_i64().is_some_and(|id| !before.contains(&id)))?;
    Some(d["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("The new device").to_string())
}

/// The account's devices: this one, the others signed in (last used first),
/// then the signed-out ones.
fn devices_of(mine: &Value, this: i64, now: i64) -> Vec<Dev> {
    let list = |k: &str| mine[k].as_array().cloned().unwrap_or_default();
    let name = |d: &Value| d["name"].as_str().filter(|n| !n.is_empty()).unwrap_or("A device").to_string();
    let mut signed_in = list("devices");
    signed_in.sort_by_key(|d| (d["id"].as_i64() != Some(this), std::cmp::Reverse(d["last_seen"].as_i64())));
    let signed_in = signed_in.into_iter().map(|d| {
        let id = d["id"].as_i64().unwrap_or(0);
        let seen = d["last_seen"].as_i64();
        let kind = if id == this { DevKind::This } else { DevKind::Other };
        let active = match (kind, seen) {
            (DevKind::This, _) => None,
            (_, Some(ms)) => Some(format!("active {}", crate::ago(ms))),
            (_, None) => Some("never used".into()),
        };
        let added = when_of(d["created"].as_i64(), "added %-d %b %Y");
        Dev {
            id,
            name: name(&d),
            line: active.into_iter().chain(added).collect::<Vec<_>>().join(" · "),
            kind,
            idle: kind == DevKind::Other && now - seen.or(d["created"].as_i64()).unwrap_or(now) > IDLE_MS,
        }
    });
    let signed_out = list("signed_out").into_iter().map(|d| Dev {
        id: d["id"].as_i64().unwrap_or(0),
        name: name(&d),
        line: when_of(d["signed_out"].as_i64(), "signed out %-d %b %Y").unwrap_or_default(),
        kind: DevKind::Out,
        idle: false,
    });
    signed_in.chain(signed_out).collect()
}

/// A one-time code, big, with Copy and what it is for.
pub(super) fn code_row(copied: Signal<bool>, code: &str, what: String) -> View {
    let shown = anser_core::signin::format_code(code);
    let copy = shown.clone();
    let is_copied = copied.get();
    view().flex_row().flex_wrap().items_center().gap(px(12.0))
        .child(text(shown).text_size(px(20.0)).font_weight(FontWeight::SEMIBOLD).font_family("monospace"))
        .child(ui::button(if is_copied { "Copied" } else { "Copy" }, Some(if is_copied { "check" } else { "copy" }), Btn::Outline, move || {
            let _ = set_clipboard_text(copy.clone());
            copied.set(true);
        }))
        .when(!what.is_empty(), |d| d.child(ui::caption_wrap(what).flex_1().min_w(px(200.0))))
}

/// One device: what it is, when it was used, Rename and Sign out.
fn device_row(a: Acct, d: Dev) -> View {
    let (id, kind) = (d.id, d.kind);
    let editing = a.renaming.get() == Some(id) && kind != DevKind::Out;
    let icon = crate::icon::icon(d.icon(), 18.0).text_color(theme().muted_foreground);
    let line = view().flex_row().flex_wrap().items_center().gap(px(8.0)).child(icon);
    let line = if editing {
        line.child(field(a.new_name, "This device's name", move || a.rename_device(id)).w(px(200.0)))
            .child(ui::button("Save", None, Btn::Outline, move || a.rename_device(id)))
            .child(ui::button("Cancel", None, Btn::Ghost, move || a.renaming.set(None)))
    } else {
        let name = d.name.clone();
        line.child(view().flex_1().min_w(px(150.0)).gap(px(1.0))
                .child(view().flex_row().flex_wrap().items_center().gap(px(6.0))
                    .child(text(d.name.clone()).text_size(px(ts::BODY)))
                    .when(kind == DevKind::This, |r| r.child(ui::tag("this device")))
                    .when(kind == DevKind::Out, |r| r.child(ui::tag("can jump back in")))
                    .when(d.idle, |r| r.child(ui::chip("not used lately", ui::tok("warning")))))
                .when(!d.line.is_empty(), |r| r.child(ui::caption_wrap(d.line.clone()))))
            .when(kind != DevKind::Out, |r| r.child(ui::button("Rename", None, Btn::Ghost, move || {
                a.new_name.set(name.clone());
                a.renaming.set(Some(id));
            })))
            .child(ui::button(if kind == DevKind::Out { "Forget…" } else { "Sign out…" }, None, Btn::Ghost, move || {
                a.ask.set(Some(if kind == DevKind::This { Ask::SignOut { good: false } } else { Ask::Device(id) }));
            }))
    };
    let (body, action) = if kind == DevKind::Out {
        (format!("The code {} got when it signed out stops working. It then needs a new pairing code.", d.name), "Forget it")
    } else {
        (format!("{} is signed out and needs a new pairing code to come back. If it is a computer, what it already downloaded stays on it.", d.name), "Sign out")
    };
    view().gap(px(8.0)).child(line)
        .when(kind != DevKind::This && a.ask.get() == Some(Ask::Device(id)), |v| {
            v.child(confirm_panel(a.typed, body, action, None, Rc::new(move || a.revoke_mine(id)), cancel_ask(a)))
        })
}

/// The code for another device, with its QR code when a phone can reach the
/// server, until that device joins.
fn pairing_panel(a: Acct, code: &str) -> View {
    let link = anser_core::signin::pairing_link(&anser_core::cache::server_url(), code);
    let qr = link.as_deref().and_then(anser_core::qr::Qr::encode).map(|q| ui::qr_view(Rc::new(q), 164.0));
    let how = if qr.is_some() {
        "Scan it with the phone's camera, or enter the code on the other device's sign-in screen."
    } else {
        "Enter the code on the other device's sign-in screen."
    };
    view().flex_row().flex_wrap().items_center().gap(px(16.0)).p(px(12.0)).rounded(ui::r(8.0)).border_1().border_color(theme().border)
        .children(qr)
        .child(view().flex_1().min_w(px(200.0)).gap(px(8.0))
            .child(code_row(a.copied, code, String::new()))
            .child(ui::caption_wrap(how))
            .child(ui::caption(move || format!("Waiting for the device: {} left", clock(a.left.get()))))
            .child(view().flex_row().child(ui::button("Cancel", None, Btn::Ghost, move || a.cancel_code()))))
}

/// The pairing code's cells; a whole code sends itself.
fn code_field(a: Acct, signed: Rc<dyn Fn()>) -> View {
    let (s1, s2) = (signed.clone(), signed);
    view().max_w(relative(1.0)).child(code_cells().label("Pairing code").cell(32.0)
        // the card is drawn again when a code was refused: type the next one
        .auto_focus(a.pair_note.with_untracked(|n| matches!(n, Some((false, _)))))
        .value(move || a.code.get())
        .on_change(move |v: &SharedString| a.typed_code(v, s1.clone()))
        .on_submit(move || a.pair_asked(s2.clone())))
}

/// A confirmation in the card: what will happen, a phrase to type for the
/// worst, Cancel and the red button.
pub(super) fn confirm_panel(typed: Signal<String>, body: String, action: &str, phrase: Option<&'static str>, go: Rc<dyn Fn()>, cancel: Rc<dyn Fn()>) -> View {
    let ready = phrase.is_none_or(|p| typed.get().trim() == p);
    let go_label = action.to_string();
    view().gap(px(8.0)).p(px(12.0)).rounded(ui::r(8.0)).border_1().border_color(ui::money_out().opacity(0.5))
        .child(ui::caption_wrap(body).text_color(theme().foreground))
        .when_some(phrase, |d, p| d
            .child(ui::caption_wrap(format!("Type {p} to confirm.")))
            .child(field(typed, p, move || {}).w(px(200.0))))
        .child(view().flex_row().flex_wrap().gap(px(8.0))
            .child(view().h(px(30.0)).px(px(11.0)).rounded(ui::r(7.0)).items_center().justify_center()
                .bg(if ready { ui::money_out() } else { ui::money_out().opacity(0.35) })
                .cursor(if ready { Cursor::Pointer } else { Cursor::Default })
                .on_press(move |_: &PressEvent| {
                    if phrase.is_none_or(|p| typed.get_untracked().trim() == p) {
                        // the next confirmation starts unarmed
                        typed.set(String::new());
                        go()
                    }
                })
                .child(text(go_label).text_size(px(ts::BODY)).font_weight(FontWeight::MEDIUM).text_color(theme().primary_foreground)))
            .child(ui::button("Cancel", None, Btn::Ghost, move || {
                typed.set(String::new());
                cancel();
            })))
}

fn cancel_ask(a: Acct) -> Rc<dyn Fn()> {
    Rc::new(move || a.ask.set(None))
}

fn avatar_preview(a: Acct) -> View {
    let spec = a.pending();
    let kind = a.kind.get();
    let pic = (kind != Kind::Initials && a.spec().kind == kind).then(|| a.av_pic.get()).flatten();
    let side = 56.0;
    let frame = view().w(px(side)).h(px(side)).flex_shrink_0().rounded(ui::r(12.0)).overflow_hidden().items_center().justify_center();
    if let Some(path) = pic {
        return frame.child(image(path).w(px(side)).h(px(side)));
    }
    let bg = match spec.background() {
        Color::Chart(n) => ui::tok(&format!("chart-{n}")),
        Color::Hex(h) => ui::hex_color(&format!("#{h:06x}")),
    };
    let ink = if ui::hsla(bg).l > 0.62 { ui::hex_color("#1a1a1a") } else { ui::hex_color("#ffffff") };
    frame.bg(bg).child(text(spec.letters()).text_size(px(side * 0.38)).font_weight(FontWeight::BOLD).text_color(ink))
}

/// The saved avatar (the sidebar's and the phone header's): the picture the
/// server keeps, else the chosen letters on the chosen color. None until
/// the profile has loaded.
pub(crate) fn avatar(a: Acct, side: f32) -> Option<View> {
    if !a.profile.with(|p| p.0.is_some()) {
        return None;
    }
    let spec = a.spec();
    let frame = view().w(px(side)).h(px(side)).flex_shrink_0().rounded(ui::r(side * 0.23)).overflow_hidden().items_center().justify_center();
    if spec.has_picture() {
        if let Some(path) = a.av_pic.get() {
            return Some(frame.child(image(path).w(px(side)).h(px(side))));
        }
    }
    let bg = match spec.background() {
        Color::Chart(n) => ui::tok(&format!("chart-{n}")),
        Color::Hex(h) => ui::hex_color(&format!("#{h:06x}")),
    };
    let ink = if ui::hsla(bg).l > 0.62 { ui::hex_color("#1a1a1a") } else { ui::hex_color("#ffffff") };
    Some(frame.bg(bg).child(text(spec.letters()).text_size(px(side * 0.38)).font_weight(FontWeight::BOLD).text_color(ink)))
}

pub(crate) fn avatar_editor(a: Acct) -> View {
    let kind = a.kind.get();
    let busy = a.av_busy.get();
    let caption = |s: &str| ui::caption_wrap(s.to_string());
    let body = match kind {
        Kind::Upload => view().gap(px(8.0))
            .child(caption("A PNG, JPEG or WebP picture, 5 MB at most. The server crops it to a square."))
            .child(view().flex_row().child(ui::button(if busy { "Working…" } else { "Choose a picture…" }, Some("arrow-up"), Btn::Outline, move || a.upload()))),
        Kind::Gravatar => view().gap(px(8.0))
            .child(caption("The server fetches your Gravatar; this device never contacts Gravatar."))
            .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                .child(field(a.av_email, "you@example.com", move || a.use_gravatar()).w(px(240.0)))
                .child(ui::button(if busy { "Working…" } else { "Use Gravatar" }, None, Btn::Outline, move || a.use_gravatar()))
                .when(a.spec().kind == Kind::Gravatar, |d| d.child(ui::button("Fetch again", Some("rotate-cw"), Btn::Ghost, move || {
                    a.av_busy.set(true);
                    a.fetch_picture(true);
                })))),
        Kind::Initials => {
            let chosen = a.av_color.get();
            view().gap(px(8.0))
                .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                    .child(field(a.av_initials, "JD", move || a.save_initials()).w(px(64.0)))
                    .children(PRESETS.iter().map(|&c| {
                        let n = if let Color::Chart(n) = c { n } else { 1 };
                        view().w(px(22.0)).h(px(22.0)).rounded_full().bg(ui::tok(&format!("chart-{n}"))).border_2()
                            .border_color(if chosen == Some(c) { theme().foreground } else { theme().border })
                            .cursor(Cursor::Pointer)
                            .on_press(move |_: &PressEvent| {
                                a.av_color.set(Some(c));
                                a.av_hex.set(String::new());
                            })
                    }))
                    .child(field(a.av_hex, "#7aa2f7", move || a.save_initials()).w(px(96.0)))
                    .child(ui::button(if busy { "Saving…" } else { "Save" }, None, Btn::Outline, move || a.save_initials())))
                .child(caption("One or two letters (empty: from your name) on a theme colour, or your own #rrggbb."))
        }
    };
    let tabs = ui::segmented(&[("Picture", Kind::Upload), ("Gravatar", Kind::Gravatar), ("Initials", Kind::Initials)], kind, move |k| {
        a.kind.set(k);
        a.av_note.set(None);
    });
    view().flex_row().flex_wrap().items_start().gap(px(16.0))
        .child(avatar_preview(a))
        .child(view().flex_1().min_w(px(260.0)).gap(px(8.0)).child(tabs).child(body).when_some(note(a.av_note.get()), |d, n| d.child(n)))
}

fn labelled(label: &str, f: View, w: f32) -> View {
    view().gap(px(3.0)).child(ui::caption(label.to_string())).child(f.w(px(w)))
}

fn you(a: Acct, setup: Rc<dyn Fn()>) -> View {
    let locale = anser_core::locale::detect();
    ui::card().gap(px(10.0))
        .child(avatar_editor(a))
        .child(view().h(px(1.0)).bg(theme().border))
        .child(view().flex_row().flex_wrap().items_end().gap(px(12.0))
            .child(labelled("Name", field(a.p_name, "Your name", move || a.save_profile()), 200.0))
            .child(labelled("Base currency", field(a.p_ccy, &locale.0, move || a.save_profile()), 90.0))
            .child(labelled("Home country", field(a.p_country, &locale.1, move || a.save_profile()), 90.0))
            .child(labelled("Home city", field(a.p_city, "City (optional)", move || a.save_profile()), 160.0)))
        .child(view().flex_row().gap(px(8.0))
            .child(ui::button("Save", None, Btn::Outline, move || a.save_profile()))
            // the demo's setup is "for real": a restart on your own data, into the wizard
            .child(if crate::store::demo() {
                ui::button("Set up for real", None, Btn::Ghost, crate::accounts_menu::set_up_for_real)
            } else {
                ui::button("Run setup again", None, Btn::Ghost, move || setup())
            }))
        .child(ui::caption_wrap("The name helps recognise transfers between your own accounts, and is what this server's admins see your account as. \
            Amounts are shown in the base currency."))
        .when_some(note(a.profile_note.get()), |d, n| d.child(n))
}

fn status_line(who: &Who) -> AnyElement {
    match who {
        Who::Asking => ui::caption("asking the server…").into_element(),
        Who::Failed(e) => ui::caption_wrap(format!("the server didn't answer: {}", e.chars().take(120).collect::<String>())).text_color(ui::money_out()).into_element(),
        Who::Known(w) => view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(ui::dot(if w.paired { ui::money_in() } else { ui::tok("warning") }, 7.0))
            .child(text(match &w.user {
                Some(u) if w.paired => format!("Signed in as {}", u.name),
                _ if w.paired => "Signed in".into(),
                _ => "Not signed in".to_string(),
            }).text_size(px(ts::BODY)))
            // the usual (every request needs a sign-in) goes without saying
            .when(w.auth_mode == "writes", |d| d.child(ui::tag("sign-in only to change data")))
            .into_element(),
    }
}

fn sign_out_flow(a: Acct, card: View) -> View {
    match (a.ask.get(), a.exit.get()) {
        (Some(Ask::SignOut { good }), _) => {
            let gone = if ui::WEB {
                "This browser is signed out of the account. The server keeps everything."
            } else {
                "This computer forgets its device token for the account and its local copy of the data. The server keeps everything."
            };
            let body = if good {
                format!("{gone} Signing in again on {HERE} takes a new pairing code. For a shared or lost device.")
            } else {
                format!("{gone} You get a code to jump back in on {HERE}: it works only here, once, and doesn't expire.")
            };
            card.child(view().gap(px(8.0))
                .child(ui::segmented(&[("Give me a code", false), ("No code", true)], good, move |g| a.ask.set(Some(Ask::SignOut { good: g }))))
                .child(confirm_panel(a.typed, body, "Sign out", None, Rc::new(move || a.sign_out_now(good)), cancel_ask(a))))
        }
        (_, Exit::Working) => card.child(ui::caption("Signing out…")),
        (_, Exit::Code(code)) => card.child(view().gap(px(8.0)).p(px(12.0)).rounded(ui::r(8.0)).border_1().border_color(theme().border)
            .child(ui::title("Here's the code to jump back in"))
            .child(ui::caption_wrap(format!("You are signed out. To sign in again on {HERE}, enter it where a pairing code goes. It works only here, once, \
                and doesn't expire. Keep it somewhere safe (a password manager); anywhere else it is useless.")))
            .child(code_row(a.copied, &code, String::new()))
            .child(view().flex_row().child(ui::button("Done", None, Btn::Primary, || leave())))),
        (_, Exit::Unreached(e, good)) => card.child(view().gap(px(8.0)).p(px(12.0)).rounded(ui::r(8.0)).border_1().border_color(ui::money_out().opacity(0.5))
            .child(ui::title("Still signed in"))
            .child(ui::caption_wrap(if ui::WEB {
                format!("The server didn't sign this browser out: {e}")
            } else {
                format!("The server didn't sign this device out: {e}. You can sign out on this computer only: the server then keeps this device's \
                    token valid until you sign it out from another device.")
            }))
            .child(view().flex_row().flex_wrap().gap(px(8.0))
                .child(ui::button("Try again", None, Btn::Outline, move || a.sign_out_now(good)))
                .when(!ui::WEB, |d| d.child(ui::button("Sign out here", None, Btn::Ghost, || leave())))
                .child(ui::button("Cancel", None, Btn::Ghost, move || a.exit.set(Exit::Idle))))),
        _ => card,
    }
}

fn device(a: Acct, signed: Rc<dyn Fn()>) -> View {
    // signed out already: the code, and nothing that needs the sign-in
    if matches!(a.exit.get(), Exit::Code(_)) {
        return sign_out_flow(a, ui::card().gap(px(8.0)));
    }
    let who = a.who.get();
    let mut card = ui::card().gap(px(12.0)).child(status_line(&who));
    if a.who().is_some_and(|w| w.no_data_yet()) {
        card = card.child(ui::caption_wrap("Your account has no data on this server yet: the admin restarts the server to make it.").text_color(ui::tok("warning")));
    }
    if crate::store::demo() {
        return card.child(ui::caption_wrap("The demo is its own account on this computer: nobody is signed in, so there is nothing to pair or sign out of."))
            .child(view().flex_row().child(ui::button("Leave the demo", None, Btn::Outline, crate::accounts_menu::leave_demo)));
    }
    card = match &who {
        Who::Known(w) if !w.paired => {
            let (s1, s2) = (signed.clone(), signed.clone());
            card.child(ui::caption_wrap("Pair once with a one-time code: run anser-server pair on the server, or Pair another device on one that is signed in. \
                    The code you got when this device signed out works here too."))
                .child(row("Device name", field(a.device_name, if ui::WEB { "Kitchen tablet (optional)" } else { "This device's name" }, move || {}).w(px(220.0))))
                .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                    .child(code_field(a, signed))
                    .child(ui::button("Paste", Some("copy"), Btn::Ghost, move || a.paste(s1.clone()))))
                .child(view().flex_row().child(ui::button(if a.pairing.get() { "Signing in…" } else { "Sign in" }, None, Btn::Primary, move || a.pair_asked(s2.clone()))))
        }
        Who::Known(w) => {
            let this = w.device.as_ref().map(|d| d.id).unwrap_or(0);
            let devices = a.mine.with(|m| m.0.as_ref().map(|m| devices_of(m, this, chrono::Utc::now().timestamp_millis())).unwrap_or_default());
            let others = devices.iter().filter(|d| d.kind == DevKind::Other).count();
            // this device can always be signed out, listed yet or not
            let mine = devices.iter().find(|d| d.kind == DevKind::This).cloned().unwrap_or_else(|| Dev {
                id: this,
                name: w.device.as_ref().map(|d| d.name.clone()).unwrap_or_default(),
                line: String::new(),
                kind: DevKind::This,
                idle: false,
            });
            let list = sign_out_flow(a, view().gap(px(8.0)).child(device_row(a, mine)));
            let list = list.children(devices.into_iter().filter(|d| d.kind != DevKind::This).map(|d| device_row(a, d)));
            return card.child(list)
                .child(match a.new_code.get() {
                    Some((code, _)) => pairing_panel(a, &code),
                    None => view().flex_row().flex_wrap().gap(px(8.0))
                        .child(ui::button("Pair another device", Some("plus"), Btn::Outline, move || a.my_code()))
                        .when(others > 1, |d| d.child(ui::button("Sign out all others…", None, Btn::Ghost, move || a.ask.set(Some(Ask::Others))))),
                })
                .when(a.ask.get() == Some(Ask::Others), |d| d.child(confirm_panel(a.typed, format!("Every device but {HERE} is signed out, and codes to jump \
                    back in stop working. What a computer already downloaded stays on it. Assistant keys aren't touched: revoke those under Assistants."),
                    "Sign out all others", None, Rc::new(move || a.sign_out_others()), cancel_ask(a))))
                .child(kept_in())
                .when_some(note(a.pair_note.get()), |d, n| d.child(n));
        }
        Who::Asking => card,
        // no answer: ask again; this computer can still let go of the account
        Who::Failed(_) => card.child(view().flex_row().flex_wrap().gap(px(8.0))
            .child(ui::button("Try again", Some("rotate-cw"), Btn::Outline, move || {
                a.who.set(Who::Asking);
                a.refresh();
            }))
            .when(!ui::WEB, |d| d
                .child(ui::button("Sign out…", None, Btn::Ghost, move || a.ask.set(Some(Ask::SignOut { good: false })))))),
    };
    sign_out_flow(a, card)
        .child(kept_in())
        .when_some(note(a.pair_note.get()), |d, n| d.child(n))
}

fn danger(a: Acct) -> Option<View> {
    let w = a.who()?;
    // the demo has no account to delete; the server's owner has Delete all (Admin)
    if crate::store::demo() || !w.paired {
        return None;
    }
    let owner = w.user.as_ref().is_some_and(|u| u.id == 1);
    let mut card = ui::card().gap(px(8.0)).border_color(ui::money_out().opacity(0.5));
    if owner {
        card = card.child(ui::caption_wrap("You own this server, so your account can't be deleted on its own: Delete all (Settings, Admin) removes the server's data instead."));
    } else {
        card = card
            .child(view().flex_row().flex_wrap().items_center().gap(px(12.0))
                .child(ui::button("Delete my account…", None, Btn::Outline, move || a.ask.set(Some(Ask::Delete { purge: false }))))
                .child(ui::caption("keeps your data on the server")))
            .child(view().flex_row().flex_wrap().items_center().gap(px(12.0))
                .child(ui::button("Delete my account and data…", None, Btn::Outline, move || a.ask.set(Some(Ask::Delete { purge: true }))))
                .child(ui::caption("nothing of yours is kept")));
        card = match a.ask.get() {
            Some(Ask::Delete { purge: false }) => card.child(confirm_panel(a.typed, "Your account and every device signed in with it are removed. \
                Your data stays on the server, so an admin can still restore it for you.".into(), "Delete my account", None, Rc::new(move || a.delete_me(false)), cancel_ask(a))),
            Some(Ask::Delete { purge: true }) => card.child(confirm_panel(a.typed, "Your account, your devices, your transactions, uploads, keys and settings \
                on the server are deleted for good.".into(), "Delete everything of mine", Some("DELETE"), Rc::new(move || a.delete_me(true)), cancel_ask(a))),
            _ => card,
        };
    }
    Some(card.when_some(note(a.dz_note.get()), |d, n| d.child(n)))
}

/// The tab. `signed` runs once this device signed in (the app syncs).
pub fn render(a: Acct, signed: Rc<dyn Fn()>, setup: Rc<dyn Fn()>) -> View {
    if !a.loaded.get_untracked() {
        a.refresh();
    }
    let compact = crate::shell::compact();
    let col = |w: f32| {
        let v = view().gap(px(sp::M));
        if compact { v.w_full().min_w(px(0.0)) } else { v.flex_1().min_w(px(w)) }
    };
    view().gap(px(sp::M))
        .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
            .child(col(420.0).child(ui::section("You", "profile, on the server")).child(you(a, setup)))
            .child(col(360.0).child(ui::section("Devices", "where this account is signed in")).child(device(a, signed))))
        .when_some(danger(a), |d, z| d.child(view().gap(px(sp::M)).child(ui::section("Danger zone", "can't be undone")).child(z)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_in_one_list_this_one_first() {
        let day = 86_400_000;
        let now = chrono::Utc::now().timestamp_millis();
        let mine = json!({
            "devices": [
                {"id": 1, "name": "old laptop", "created": now - 200 * day, "last_seen": now - 90 * day},
                {"id": 2, "name": "Chrome on Android", "created": now - 9 * day, "last_seen": now - 2 * 3_600_000},
                {"id": 3, "name": "laptop", "created": now - 9 * day, "last_seen": now},
                {"id": 4, "name": "", "created": now, "last_seen": null}],
            "signed_out": [{"id": 5, "name": "Firefox on Linux", "signed_out": now}]
        });
        let d = devices_of(&mine, 3, now);
        assert_eq!(d.iter().map(|d| d.id).collect::<Vec<_>>(), [3, 2, 1, 4, 5]);
        assert_eq!(d.iter().map(|d| d.idle).collect::<Vec<_>>(), [false, false, true, false, false]);
        assert_eq!((d[0].kind, d[4].kind), (DevKind::This, DevKind::Out));
        assert!(d[0].line.starts_with("added "), "{}", d[0].line);
        assert!(d[1].line.starts_with("active 2 h ago · added "), "{}", d[1].line);
        assert!(d[3].line.starts_with("never used · added "), "{}", d[3].line);
        assert_eq!(d.iter().map(Dev::icon).collect::<Vec<_>>(), ["laptop", "smartphone", "laptop", "laptop", "globe"]);
        assert!(devices_of(&Value::Null, 1, now).is_empty());
    }

    #[test]
    fn the_countdown_reads_as_a_clock() {
        assert_eq!([clock(600), clock(65), clock(9), clock(0)], ["10:00", "1:05", "0:09", "0:00"]);
        assert_eq!(seconds_left(0), 0);
    }

    #[test]
    fn a_new_device_is_the_one_that_joined() {
        let mine = json!({"devices": [{"id": 1, "name": "laptop"}, {"id": 4, "name": "phone"}]});
        assert_eq!(device_ids(Some(&mine)), [1, 4]);
        assert_eq!(joined(Some(&mine), &[1]).as_deref(), Some("phone"));
        assert_eq!(joined(Some(&mine), &[1, 4]), None);
        assert_eq!(joined(None, &[]), None);
        assert!(device_ids(None).is_empty());
    }

    #[test]
    fn dates_read_in_words() {
        assert_eq!(when_of(None, "%H:%M"), None);
        assert!(when_of(Some(1_700_000_000_000), "last seen %d %b %H:%M").unwrap().starts_with("last seen "));
    }
}

/// What this device is called to the server.
fn default_device_name() -> String {
    #[cfg(target_family = "wasm")]
    return String::new();
    #[cfg(not(target_family = "wasm"))]
    anser_core::auth::default_device_name()
}

fn kept_in() -> Text {
    ui::caption_wrap(format!("The sign-in is kept in {}.", token_label()))
}

/// Where this device keeps its sign-in.
fn token_label() -> String {
    #[cfg(target_family = "wasm")]
    return "this browser's session cookie".into();
    #[cfg(not(target_family = "wasm"))]
    anser_core::auth::store_label()
}

/// What the browser's sign-in answers with (the desktop's is the device the
/// server made).
#[cfg(target_family = "wasm")]
struct WebDev {
    name: String,
}
