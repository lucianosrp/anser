//! Settings › Admin (admins only: the tab is hidden for everyone else, as in
//! the GPUI app). Three parts, the GPUI tab's three cards:
//!
//! * **Admin**: Invite someone (a one-time code for one new account, 24
//!   hours), the invites still waiting (Cancel) and who used the last ones,
//!   Lock reads (every request needs a paired device,
//!   ANSER_AUTH=all; offered while reads are open and the mode isn't set
//!   by the environment) and Import keys from .env (into the server's
//!   encrypted store).
//! * **Users**: the accounts and their devices, Make admin / Remove admin
//!   and Remove for an account (not the owner, not you) and Sign out for a
//!   device (a signed-out one, which can still jump back in with its code,
//!   loses that too). Nobody's data is shown.
//! * **Danger zone, Delete all**: the server (every account, device, upload,
//!   database and key; its nightly backups and keys can stay), this
//!   computer (every account, local copy, token and setting; the backup key
//!   can stay), or both.
//!
//! Changed from the GPUI tab, and why:
//!
//! * Confirmations are panels in the card (account.rs `confirm_panel`), not
//!   modal dialogs: Remove asks under the user's row, a device's Sign out
//!   under the device, Delete all asks under
//!   its button and wants "DELETE ALL" typed.
//! * Delete all's checkboxes are the check-marked choice buttons the rest of
//!   the app uses, and it does nothing at all in the demo (the demo is not an
//!   admin, so the tab is not even shown; the guard is for the day it is).
//! * "Import keys from .env" refreshes Data sources only: the GPUI app also
//!   refreshed its investment-accounts form, which this app does not have
//!   (investment settings are the server's `invest`, else invest.toml).
//! * One `Adm` of signals instead of entity fields and `Option<(bool,
//!   String)>` notes; a reply fills the lists itself.
//! * After "Lock reads" the tab asks the server who we are again, instead of
//!   patching the cached answer by hand.

use std::rc::Rc;

use anser_core::client::{self, Request};
use nsh_base::theme;
use nsh_core::prelude::*;
use serde_json::{Value, json};

use super::account::{Acct, Note, code_row, confirm_panel, note, relaunch, when_of};
use super::settings::choice;
use super::sources::{Json, json_of};
use crate::ui::{self, Btn, sp, ts};
use crate::zoom::px;

/// Delete all's choices.
#[derive(Clone, Copy, PartialEq)]
struct DeleteAll {
    here: bool,
    server: bool,
    keep_backups: bool,
    keep_keys: bool,
    keep_backup_key: bool,
}

impl Default for DeleteAll {
    fn default() -> Self {
        // the browser has nothing of its own to delete
        DeleteAll { here: !ui::WEB, server: false, keep_backups: true, keep_keys: false, keep_backup_key: true }
    }
}

impl DeleteAll {
    /// What the confirmation says will go.
    fn warning(self) -> String {
        let what = match (self.here, self.server) {
            (true, true) => "this computer and the server",
            (false, true) => "the server",
            _ => "this computer",
        };
        let mut body = format!("Everything on {what} is deleted and the app starts over as if new.");
        if self.server {
            body += if self.keep_backups { " The server keeps its nightly backups." } else { " The server's backups go too." };
            body += if self.keep_keys { " The API keys stay." } else { " The API keys go." };
        }
        body
    }
}

/// What waits for its confirmation (one at a time).
#[derive(Clone, Copy, PartialEq)]
enum Ask {
    /// remove a user
    Remove(i64),
    /// make a user an admin (true), or a plain user again
    Role(i64, bool),
    /// sign out a device
    Device(i64),
    /// revoke an assistant's key
    Key(i64),
}

/// The tab's state, kept across page switches.
#[derive(Clone, Copy)]
pub struct Adm {
    loaded: Signal<bool>,
    users: Signal<Json>,
    devices: Signal<Json>,
    invites: Signal<Json>,
    /// (code, expires ms) of the last invite
    invite: Signal<Option<(String, i64)>>,
    copied: Signal<bool>,
    note: Signal<Note>,
    users_note: Signal<Note>,
    ask: Signal<Option<Ask>>,
    dz: Signal<DeleteAll>,
    dz_ask: Signal<bool>,
    typed: Signal<String>,
    dz_note: Signal<Note>,
}

impl Adm {
    pub fn new() -> Self {
        Adm {
            loaded: signal(false),
            users: signal(Json::default()),
            devices: signal(Json::default()),
            invites: signal(Json::default()),
            invite: signal(None),
            copied: signal(false),
            note: signal(None),
            users_note: signal(None),
            ask: signal(None),
            dz: signal(DeleteAll::default()),
            dz_ask: signal(false),
            typed: signal(String::new()),
            dz_note: signal(None),
        }
    }

    /// The accounts, the devices and the invites (no one's data).
    fn refresh(self) {
        self.loaded.set(true);
        ui::task(async move {
            if let Ok(v) = json_of(client::send(Request::new("GET", "/api/admin/users")).await) {
                self.users.set(Json(Some(v)));
            }
            if let Ok(v) = json_of(client::send(Request::new("GET", "/api/admin/devices")).await) {
                self.devices.set(Json(Some(v)));
            }
            // a server from before the list says 404: nothing to show
            if let Ok(v) = json_of(client::send(Request::new("GET", "/api/admin/invites")).await) {
                self.invites.set(Json(Some(v)));
            }
        });
    }

    fn list(sig: Signal<Json>, key: &str) -> Vec<Value> {
        sig.with(|j| j.0.as_ref().and_then(|v| v[key].as_array().cloned()).unwrap_or_default())
    }

    fn remove_user(self, id: i64) {
        self.ask.set(None);
        ui::task(async move {
            match json_of(client::send(Request::new("DELETE", &format!("/api/admin/users/{id}"))).await) {
                Ok(v) => self.users_note.set(Some((true, format!(
                    "Removed, with {} device(s). Their data stays on the server's disk until someone deletes it there \
                     (anser-server user remove ID --purge on the server).", v["devices"].as_i64().unwrap_or(0))))),
                Err(e) => self.users_note.set(Some((false, e))),
            }
            self.refresh();
        });
    }

    fn revoke_device(self, id: i64, done: &'static str) {
        self.ask.set(None);
        ui::task(async move {
            match json_of(client::send(Request::new("DELETE", &format!("/api/admin/devices/{id}"))).await) {
                Ok(_) => self.users_note.set(Some((true, done.into()))),
                Err(e) => self.users_note.set(Some((false, e))),
            }
            self.refresh();
        });
    }

    fn set_role(self, id: i64, name: String, admin: bool) {
        self.ask.set(None);
        ui::task(async move {
            let role = json!({"role": if admin { "admin" } else { "user" }});
            match json_of(client::send(Request::new("PATCH", &format!("/api/admin/users/{id}")).json(&role)).await) {
                Ok(_) => self.users_note.set(Some((true, if admin { format!("{name} is an admin now.") } else { format!("{name} is no longer an admin.") }))),
                Err(e) => self.users_note.set(Some((false, e))),
            }
            self.refresh();
        });
    }

    fn cancel_invite(self, id: i64, expires: i64) {
        ui::task(async move {
            match json_of(client::send(Request::new("DELETE", &format!("/api/admin/invites/{id}"))).await) {
                Ok(_) => {
                    // the code on screen, if it was that one, is worth nothing now
                    if self.invite.get_untracked().is_some_and(|(_, e)| e == expires) {
                        self.invite.set(None);
                    }
                    self.note.set(Some((true, "Invite cancelled: its code no longer works.".into())));
                }
                Err(e) => self.note.set(Some((false, e))),
            }
            self.refresh();
        });
    }

    fn invite(self) {
        self.note.set(None);
        ui::task(async move {
            match json_of(client::send(Request::new("POST", "/api/admin/invite")).await) {
                Ok(v) => {
                    self.copied.set(false);
                    self.invite.set(Some((v["code"].as_str().unwrap_or("").to_string(), v["expires"].as_i64().unwrap_or(0))));
                    self.refresh();
                }
                Err(e) => self.note.set(Some((false, e))),
            }
        });
    }

    fn lock_reads(self, acct: Acct) {
        ui::task(async move {
            match json_of(client::send(Request::new("POST", "/api/admin/auth-mode").json(&json!({"mode": "all"}))).await) {
                Ok(_) => {
                    self.note.set(Some((true, "Reads now need a paired device too (ANSER_AUTH=all).".into())));
                    acct.refresh();
                }
                Err(e) => self.note.set(Some((false, e))),
            }
        });
    }

    fn import_env(self, sources: Rc<dyn Fn()>) {
        ui::task(async move {
            match json_of(client::send(Request::new("POST", "/api/secrets/import-env")).await) {
                Ok(v) => {
                    let keys: Vec<&str> = v["imported"].as_array().map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
                    self.note.set(Some((true, if keys.is_empty() { "Nothing to import: .env has no source keys.".into() } else {
                        format!("Imported {} into the encrypted store. The server kept .env.bak and commented the lines out of .env.", keys.join(", "))
                    })));
                    sources();
                }
                Err(e) => self.note.set(Some((false, e))),
            }
        });
    }

    /// Delete all: the server (it restarts empty), this computer, or both;
    /// then this app starts again, as if new.
    fn delete_all(self) {
        let dz = self.dz.get_untracked();
        self.dz_ask.set(false);
        self.typed.set(String::new());
        if crate::store::demo() {
            self.dz_note.set(Some((false, "Demo data, nothing to delete.".into())));
            return;
        }
        ui::task(async move {
            if dz.server {
                let body = json!({"confirm": "DELETE ALL", "keep_backups": dz.keep_backups, "keep_keys": dz.keep_keys});
                if let Err(e) = json_of(client::send(Request::new("POST", "/api/admin/wipe").json(&body)).await) {
                    // the server refused: nothing here goes either
                    return self.dz_note.set(Some((false, e)));
                }
            }
            #[cfg(not(target_family = "wasm"))]
            if dz.here {
                let keep = dz.keep_backup_key;
                if let Ok(Err(e)) = blocking(move || anser_core::profiles::wipe_local(keep).map_err(|e| format!("{e:#}"))).await {
                    return self.dz_note.set(Some((false, e)));
                }
            }
            relaunch()
        });
    }
}

impl Default for Adm {
    fn default() -> Self {
        Self::new()
    }
}

/// An invite's line: (id, expires, what it says, still waiting). One that
/// ran out unused says nothing.
fn invite_lines(list: &[Value], now: i64) -> Vec<(i64, i64, String, bool)> {
    list.iter().filter_map(|i| {
        let (id, expires) = (i["id"].as_i64()?, i["expires"].as_i64()?);
        let by = i["created_by"].as_str().map(|n| format!(" · from {n}")).unwrap_or_default();
        if i["used"].as_bool().unwrap_or(false) {
            let who = i["used_by"].as_str().unwrap_or("an account since removed");
            return Some((id, expires, format!("Used by {who}{by}"), false));
        }
        (expires > now).then(|| (id, expires, format!("Not used yet, works until {}{by}", when_of(Some(expires), "%a %H:%M").unwrap_or_default()), true))
    }).collect()
}

fn invites(a: Adm) -> Option<View> {
    let lines = invite_lines(&Adm::list(a.invites, "invites"), chrono::Utc::now().timestamp_millis());
    if lines.is_empty() {
        return None;
    }
    Some(view().gap(px(2.0)).child(ui::eyebrow("Invites")).children(lines.into_iter().map(|(id, expires, line, waiting)| {
        view().flex_row().items_center().gap(px(8.0)).min_h(px(30.0))
            .child(view().flex_1().min_w(px(0.0)).child(ui::caption_wrap(line)))
            .when(waiting, |d| d.child(ui::button("Cancel", None, Btn::Ghost, move || a.cancel_invite(id, expires))))
    })))
}

fn admin_card(a: Adm, acct: Acct, sources: Rc<dyn Fn()>) -> View {
    let who = acct.who();
    let reads_open = who.as_ref().is_some_and(|w| w.reads_open());
    let from_env = who.as_ref().is_some_and(|w| w.auth_mode_from_env);
    ui::card().gap(px(8.0))
        .child(view().flex_row().flex_wrap().gap(px(8.0))
            .child(ui::button("Invite someone", Some("plus"), Btn::Outline, move || a.invite()))
            .when(reads_open && !from_env, |d| d.child(ui::button("Lock reads (ANSER_AUTH=all)", None, Btn::Outline, move || a.lock_reads(acct))))
            .child(ui::button("Import keys from .env", None, Btn::Ghost, move || a.import_env(sources.clone()))))
        .when_some(a.invite.get(), |d, (code, exp)| {
            let until = when_of(Some(exp), "%a %H:%M").unwrap_or_default();
            d.child(code_row(a.copied, &code, format!("an invite for one new account, until {until}: on the sign-in screen, No, Create a new account. \
                The account gets data of its own: it never sees yours, nor you its.")))
        })
        .when_some(invites(a), |d, v| d.child(v))
        .when(reads_open, |d| d.child(ui::caption_wrap("Reads are open to every tailnet device: lock them once your devices are paired.").text_color(ui::tok("warning"))))
        .when_some(note(a.note.get()), |d, n| d.child(n))
}

/// The confirmation's Cancel.
fn never_mind(a: Adm) -> Rc<dyn Fn()> {
    Rc::new(move || a.ask.set(None))
}

/// One device line under its user: its name, when, a tag, Sign out.
fn device_row(a: Adm, id: i64, name: String, when: String, tag: Option<&'static str>) -> View {
    let asking = a.ask.get() == Some(Ask::Device(id));
    view().gap(px(4.0))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0)).pl(px(12.0))
            .child(text(name.clone()).text_size(px(ts::CAPTION)).text_color(theme().muted_foreground))
            .child(ui::caption(when))
            .when_some(tag, |d, t| d.child(ui::tag(t)))
            .child(view().flex_1())
            .when(tag != Some("this device") && !asking, |d| d.child(ui::button("Sign out…", None, Btn::Ghost, move || a.ask.set(Some(Ask::Device(id)))))))
        .when(asking, |d| d.child(confirm_panel(a.typed,
            format!("Sign out {name}? It needs a new pairing code to come back. If it is a computer, what it already downloaded stays on it."),
            "Sign out", None, Rc::new(move || a.revoke_device(id, "Device signed out.")), never_mind(a))))
}

/// An assistant's (MCP) key under its user: not a device anyone holds.
/// Revoking it stops whatever uses it, so it asks first.
fn key_row(a: Adm, id: i64, name: String, when: String) -> View {
    let asking = a.ask.get() == Some(Ask::Key(id));
    view().gap(px(4.0))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0)).pl(px(12.0))
            .child(text(name.clone()).text_size(px(ts::CAPTION)).text_color(theme().muted_foreground))
            .child(ui::caption(when))
            .child(ui::tag("assistant key"))
            .child(view().flex_1())
            .when(!asking, |d| d.child(ui::button("Revoke…", None, Btn::Ghost, move || a.ask.set(Some(Ask::Key(id)))))))
        .when(asking, |d| d.child(confirm_panel(a.typed,
            format!("Revoke the key {name}? The assistant that uses it can't read this account's data any more, until it gets a new key (Settings, Assistants)."),
            "Revoke", None, Rc::new(move || a.revoke_device(id, "Assistant key revoked.")), never_mind(a))))
}

/// `scopes` is a comma-separated list; an assistant's key has `mcp` alone.
fn assistant_key(d: &Value) -> bool {
    d["scopes"].as_str() == Some("mcp")
}

fn users_card(a: Adm, acct: Acct) -> View {
    let (me, this_device) = acct.who().map(|w| (w.user.map(|u| u.id).unwrap_or(0), w.device.map(|d| d.id).unwrap_or(0))).unwrap_or((0, 0));
    let (users, devices, signed_out) = (Adm::list(a.users, "users"), Adm::list(a.devices, "devices"), Adm::list(a.devices, "signed_out"));
    let confirming = a.ask.get();
    let mut card = ui::card().gap(px(6.0));
    if users.is_empty() {
        card = card.child(ui::caption("loading the accounts…"));
    }
    for u in users {
        let id = u["id"].as_i64().unwrap_or(0);
        let name = u["name"].as_str().unwrap_or("").to_string();
        let owner = u["owner"].as_bool().unwrap_or(false);
        let admin = u["role"] == "admin";
        let asking = matches!(confirming, Some(Ask::Remove(i) | Ask::Role(i, _)) if i == id);
        let mut block = view().gap(px(4.0)).py(px(4.0))
            .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                .child(text(name.clone()).text_size(px(ts::BODY)).font_weight(FontWeight::SEMIBOLD))
                .child(ui::tag(if admin { "admin" } else { "user" }))
                .when(owner, |d| d.child(ui::tag("owner of this server")))
                .when(id == me, |d| d.child(ui::tag("you")))
                .when_some(u["email"].as_str().filter(|e| !e.is_empty()).map(String::from), |d, e| d.child(ui::caption(e)))
                .child(view().flex_1())
                .when(!owner && id != me && !asking, |d| d
                    .child(ui::button(if admin { "Remove admin…" } else { "Make admin…" }, None, Btn::Ghost, move || a.ask.set(Some(Ask::Role(id, !admin)))))
                    .child(ui::button("Remove…", None, Btn::Ghost, move || a.ask.set(Some(Ask::Remove(id)))))));
        for d in devices.iter().filter(|d| d["user_id"].as_i64() == Some(id) && !assistant_key(d)) {
            let did = d["id"].as_i64().unwrap_or(0);
            let seen = when_of(d["last_seen"].as_i64(), "last seen %d %b %H:%M").unwrap_or_else(|| "never seen".into());
            block = block.child(device_row(a, did, d["name"].as_str().unwrap_or("").to_string(), seen, (did == this_device).then_some("this device")));
        }
        for d in signed_out.iter().filter(|d| d["user_id"].as_i64() == Some(id)) {
            let did = d["id"].as_i64().unwrap_or(0);
            let when = when_of(d["signed_out"].as_i64(), "signed out %d %b %H:%M").unwrap_or_default();
            block = block.child(device_row(a, did, d["name"].as_str().unwrap_or("").to_string(), when, Some("can jump back in")));
        }
        for d in devices.iter().filter(|d| d["user_id"].as_i64() == Some(id) && assistant_key(d)) {
            let used = when_of(d["last_seen"].as_i64(), "last used %d %b %H:%M").unwrap_or_else(|| "never used".into());
            block = block.child(key_row(a, d["id"].as_i64().unwrap_or(0), d["name"].as_str().unwrap_or("").to_string(), used));
        }
        block = match confirming {
            Some(Ask::Remove(i)) if i == id => block.child(confirm_panel(a.typed,
                format!("Remove {name}? Their devices are signed out and the account goes. Their data stays on the server's disk."),
                "Remove", None, Rc::new(move || a.remove_user(id)), never_mind(a))),
            Some(Ask::Role(i, make)) if i == id => {
                let body = if make {
                    format!("Make {name} an admin? They can then invite and remove accounts, sign out anyone's devices and delete everything on this \
                        server. They still can't open anyone else's data in the app.")
                } else {
                    format!("{name} keeps the account and its data, and can no longer manage this server.")
                };
                let action = if make { "Make admin" } else { "Remove admin" };
                block.child(confirm_panel(a.typed, body, action, None, Rc::new(move || a.set_role(id, name.clone(), make)), never_mind(a)))
            }
            _ => block,
        };
        card = card.child(block);
    }
    card.child(view().h(px(1.0)).bg(theme().border))
        .child(ui::caption_wrap("Each account has its own data on the server, its own sources and keys. An admin manages accounts and \
            devices here, but can't open anyone else's data through the app. (On the server's disk, whoever runs it can read every account's files.)"))
        .when_some(note(a.users_note.get()), |d, n| d.child(n))
}

fn danger_card(a: Adm) -> View {
    let dz = a.dz.get();
    let set = move |f: fn(&mut DeleteAll, bool), on: bool| move || a.dz.update(|d| f(d, on));
    let flag = |label: &str, on: bool, f: fn(&mut DeleteAll, bool)| view().flex_row().child(choice(label, on, set(f, !on)));
    let mut card = ui::card().gap(px(8.0)).border_color(ui::money_out().opacity(0.5))
        .child(ui::title("Delete all"))
        .when(!ui::WEB, |d| d.child(flag("This computer: every account, local copy, token and setting", dz.here, |d, v| d.here = v)))
        .when(dz.here, |d| d.child(view().pl(px(20.0)).child(flag("Keep this computer's backup key (it alone opens the server's backups)", dz.keep_backup_key, |d, v| d.keep_backup_key = v))))
        .child(flag("The server: every account, device, upload, database and key", dz.server, |d, v| d.server = v))
        .when(dz.server, |d| d.child(view().pl(px(20.0)).gap(px(6.0))
            .child(flag("Keep the nightly backups (restore later with Import)", dz.keep_backups, |d, v| d.keep_backups = v))
            .child(flag("Keep the API keys", dz.keep_keys, |d, v| d.keep_keys = v))));
    card = if a.dz_ask.get() && (dz.here || dz.server) {
        card.child(confirm_panel(a.typed, dz.warning(), "Delete all", Some("DELETE ALL"), Rc::new(move || a.delete_all()),
            Rc::new(move || a.dz_ask.set(false))))
    } else {
        let off = !dz.here && !dz.server;
        card.child(view().flex_row().pt(px(4.0)).child(ui::button("Delete all…", None, Btn::Danger, move || if !off { a.dz_ask.set(true) })
            .opacity(if off { 0.5 } else { 1.0 })))
    };
    card.when_some(note(a.dz_note.get()), |d, n| d.child(n))
}

/// The tab (the app only offers it to admins; this checks again).
pub fn render(a: Adm, acct: Acct, sources: Rc<dyn Fn()>) -> View {
    if !acct.admin() {
        return ui::card().child(ui::caption("Admin is for the server's admins."));
    }
    if !a.loaded.get_untracked() {
        a.refresh();
    }
    // on a phone each column takes the width there is
    let compact = crate::shell::compact();
    let col = |w: f32| {
        let v = view().gap(px(sp::M));
        if compact { v.w_full().min_w(px(0.0)) } else { v.flex_1().min_w(px(w)) }
    };
    view().gap(px(sp::M))
        .child(view().flex_row().flex_wrap().items_start().gap(px(sp::GRID))
            .child(col(360.0).child(ui::section("Admin", "devices, access, keys")).child(admin_card(a, acct, sources)))
            .child(col(420.0).child(ui::section("Users", "the accounts on this server")).child(users_card(a, acct))))
        .child(view().gap(px(sp::M)).child(ui::section("Danger zone", "can't be undone")).child(danger_card(a)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invites_say_who_and_until_when_and_one_that_ran_out_nothing() {
        let list = json!([
            {"id": 3, "created_by": "Ana", "expires": 2_000, "used": false, "used_by": null},
            {"id": 2, "created_by": "Ana", "expires": 900, "used": true, "used_by": "Sam"},
            {"id": 4, "created_by": null, "expires": 900, "used": true, "used_by": null},
            {"id": 1, "created_by": "Ana", "expires": 900, "used": false, "used_by": null}]);
        let l = invite_lines(list.as_array().unwrap(), 1_000);
        assert_eq!(l.iter().map(|l| (l.0, l.3)).collect::<Vec<_>>(), [(3, true), (2, false), (4, false)]);
        assert!(l[0].2.starts_with("Not used yet, works until ") && l[0].2.ends_with(" · from Ana"), "{}", l[0].2);
        assert_eq!((l[1].2.as_str(), l[2].2.as_str()), ("Used by Sam · from Ana", "Used by an account since removed"));
    }

    #[test]
    fn delete_all_says_what_goes() {
        let mut d = DeleteAll::default();
        assert!(d.warning().starts_with("Everything on this computer is deleted"));
        d.server = true;
        d.here = false;
        let w = d.warning();
        assert!(w.contains("the server is deleted") || w.contains("on the server is deleted"), "{w}");
        assert!(w.contains("keeps its nightly backups") && w.contains("API keys go"));
        d.here = true;
        d.keep_backups = false;
        d.keep_keys = true;
        let w = d.warning();
        assert!(w.contains("this computer and the server") && w.contains("backups go too") && w.contains("API keys stay"));
    }
}
