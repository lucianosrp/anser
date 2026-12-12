//! Settings › Sync & storage, "This computer's copy": encrypt the local copy
//! (finance_core::replica).
//!
//! * On seals finance.db, export.json and the personal config files
//!   ([`crate::unlock::extra_files`], the same list the unlock screen's Start
//!   over drops) with a key in the OS keyring; without a keyring it asks for
//!   a passphrase first (typed twice, with a strength hint). Off decrypts
//!   them back.
//! * Lost the key: the copy is a cache. "Start over" deletes the encrypted
//!   copy and the app syncs again (the unlock screen's button does the same).
//!
//! Changed from the GPUI card, and why:
//!
//! * The "switch" is the app's On / Off choice buttons (logos, mode), so it
//!   reads the same as every other setting and needs no switch widget.
//! * The passphrase pair and its strength hint are one function
//!   ([`passphrase_pair`]) that Backups' export form uses too; the strength
//!   rule is core's `backups::strength`.
//! * Nothing here in the demo: core refuses to encrypt made-up data, and
//!   there is no key to look after. The Sync tab says so for the whole tab.

use std::rc::Rc;

use finance_core::replica;
use nsh_base::theme;
use nsh_core::element::input;
use nsh_core::prelude::*;

use super::account::{Note, note};
use super::settings::choice;
use crate::ui::{self, Btn, ts};
use crate::zoom::px;

#[derive(Clone, Copy)]
pub struct Vault {
    status: Signal<replica::Status>,
    /// the OS keyring answers (None: still asking)
    keyring: Signal<Option<bool>>,
    pass1: Signal<String>,
    pass2: Signal<String>,
    /// the passphrase form is open (turning on without a keyring)
    asking: Signal<bool>,
    busy: Signal<bool>,
    confirm_reset: Signal<bool>,
    note: Signal<Note>,
    probed: Signal<bool>,
}

impl Vault {
    pub fn new() -> Self {
        Vault {
            status: signal(replica::status()),
            keyring: signal(None),
            pass1: signal(String::new()),
            pass2: signal(String::new()),
            asking: signal(false),
            busy: signal(false),
            confirm_reset: signal(false),
            note: signal(None),
            probed: signal(false),
        }
    }

    /// Ask whether the OS keyring works, once (it may wait on D-Bus: off the
    /// UI thread).
    fn probe(self) {
        self.probed.set(true);
        ui::task(async move {
            if let Ok(ok) = blocking(replica::keyring_available).await {
                self.keyring.set(Some(ok));
            }
        });
    }

    /// Run `f` off the UI thread; its words become the note, then the state
    /// is read again.
    fn run(self, f: impl FnOnce() -> Result<String, String> + Send + 'static, then: Option<Rc<dyn Fn()>>) {
        self.busy.set(true);
        self.note.set(None);
        ui::task(async move {
            let r = blocking(f).await.unwrap_or_else(|e| Err(format!("{e:?}")));
            self.busy.set(false);
            self.status.set(replica::status());
            let ok = r.is_ok();
            self.note.set(Some(match r {
                Ok(s) => (true, s),
                Err(e) => (false, e),
            }));
            if let (true, Some(then)) = (ok, then) {
                then();
            }
        });
    }

    fn turn_off(self) {
        self.run(|| replica::disable(&crate::unlock::extra_files()).map(|_| "Decrypted: the local copy is plain files again.".into()).map_err(|e| format!("{e:#}")), None);
    }

    fn turn_on(self) {
        if self.busy.get_untracked() {
            return;
        }
        if self.keyring.get_untracked() == Some(true) {
            self.run(|| replica::enable(None, &crate::unlock::extra_files())
                .map(|_| "Encrypted. The key is in the OS keyring; nothing to type at start.".into()).map_err(|e| format!("{e:#}")), None);
        } else {
            self.asking.set(true);
        }
    }

    fn enable_with_passphrase(self) {
        let (a, b) = (self.pass1.get_untracked(), self.pass2.get_untracked());
        if a != b {
            return self.note.set(Some((false, "The two passphrases differ.".into())));
        }
        if a.chars().count() < 8 {
            return self.note.set(Some((false, "8 characters at least (four random words is better).".into())));
        }
        self.asking.set(false);
        self.pass1.set(String::new());
        self.pass2.set(String::new());
        self.run(move || replica::enable(Some(&a), &crate::unlock::extra_files())
            .map(|_| "Encrypted. The app asks for this passphrase at every start.".into()).map_err(|e| format!("{e:#}")), None);
    }

    fn reset(self, resync: Rc<dyn Fn()>) {
        self.confirm_reset.set(false);
        self.run(|| replica::forget(&crate::unlock::extra_files())
            .map(|_| "The encrypted copy is gone; syncing again from the server.".into()).map_err(|e| format!("{e:#}")), Some(resync));
    }
}

impl Default for Vault {
    fn default() -> Self {
        Self::new()
    }
}

/// A masked one-line field.
pub(super) fn secret(sig: Signal<String>, placeholder: &str, submit: impl Fn() + 'static) -> View {
    view().h(px(30.0)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(theme().input)
        .child(input().w_full().text_size(px(ts::BODY)).placeholder(placeholder.to_owned()).masked(true)
            .value(move || sig.get())
            .on_change(move |v: &str| sig.set(v.to_owned()))
            .on_submit(move |_: &str| submit()))
}

/// Two masked fields (the passphrase and once more) and the line under
/// them: how strong it is, or that the two differ. Empty until typed.
pub(super) fn passphrase_pair(p1: Signal<String>, p2: Signal<String>, submit: impl Fn() + Clone + 'static) -> View {
    let (a, b) = (p1.get(), p2.get());
    let (level, hint) = finance_core::backups::strength(&a);
    let differ = !b.is_empty() && a != b;
    let color = if differ { ui::money_out() } else {
        match level {
            0 => ui::money_out(),
            1 => ui::tok("warning"),
            _ => ui::money_in(),
        }
    };
    view().gap(px(6.0))
        .child(view().flex_row().flex_wrap().gap(px(8.0))
            .child(secret(p1, "Passphrase", || {}).w(px(200.0)))
            .child(secret(p2, "Once more", submit).w(px(200.0))))
        .when(!a.is_empty(), |d| d.child(ui::caption_wrap(if differ { "the two differ" } else { hint }).text_color(color)))
}

/// The card. `resync` runs after "Start over" dropped the encrypted copy.
pub fn card(v: Vault, resync: Rc<dyn Fn()>) -> View {
    if !v.probed.get_untracked() {
        v.probe();
    }
    let status = v.status.get();
    let on = status.encrypted;
    let busy = v.busy.get();
    let asking = v.asking.get();
    let probing = v.keyring.get().is_none();
    let state = if on { status.label() } else { "off: the replica, the investment plan and the targets are plain files".into() };
    let mut card = ui::card().gap(px(8.0))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(ui::caption("Encrypt this computer's copy").text_color(theme().foreground))
            .child(choice("On", on || asking, move || if !on && !asking && !busy && !probing { v.turn_on() }))
            .child(choice("Off", !on && !asking, move || if (on || asking) && !busy {
                if asking { v.asking.set(false) } else { v.turn_off() }
            }))
            .when(busy, |d| d.child(ui::caption("working…"))))
        .child(ui::caption_wrap(state).text_color(if on { ui::money_in() } else { theme().muted_foreground }));
    if asking {
        let submit = move || v.enable_with_passphrase();
        card = card
            .child(ui::caption_wrap("There's no OS keyring here, so the key comes from a passphrase you type at every start. Forget it and the copy is unreadable (it can always be synced again).")
                .text_color(ui::tok("warning")))
            .child(passphrase_pair(v.pass1, v.pass2, submit))
            .child(view().flex_row().gap(px(8.0))
                .child(ui::button("Encrypt", None, Btn::Primary, submit))
                .child(ui::button("Cancel", None, Btn::Ghost, move || v.asking.set(false))));
    }
    card = card.when_some(note(v.note.get()), |d, n| d.child(n))
        .child(ui::caption_wrap("This computer's disk isn't encrypted, so this seals the local copy: finance.db, export.json, invest.toml, targets.toml and downloads.toml. \
            Not covered: theme.toml, the formats folder, and the files you upload from your own folders. The key stays in the OS keyring (or comes from your passphrase), never next to the data."));
    if on {
        let r = resync.clone();
        card = card.child(view().gap(px(6.0))
            .child(ui::caption_wrap("Lost the passphrase or the key? This copy is only a cache of the server: start over and the next sync fetches everything again."))
            .child(if v.confirm_reset.get() {
                view().flex_row().gap(px(8.0))
                    .child(ui::button(if busy { "Deleting…" } else { "Delete the encrypted copy" }, None, Btn::Danger, move || v.reset(r.clone())))
                    .child(ui::button("Cancel", None, Btn::Ghost, move || v.confirm_reset.set(false)))
            } else {
                view().flex_row().child(ui::button("Start over…", None, Btn::Ghost, move || v.confirm_reset.set(true)))
            }));
    }
    card
}
