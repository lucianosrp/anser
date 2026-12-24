//! The unlock screen: a passphrase-encrypted local copy asks for its
//! passphrase before any page (a keyring-kept key opens by itself, and
//! `ANSER_DESKTOP_PASSPHRASE` still works for scripts). When the key is
//! lost (a passphrase forgotten, a reset keyring), Start over drops the
//! encrypted copy and syncs again: it is only a cache of the server.

use std::path::PathBuf;
use std::rc::Rc;

use anser_core::replica::{self, KeySource};
use nsh_base::theme;
use nsh_core::element::input;
use nsh_core::prelude::*;

use crate::ui::{self, Btn, ts};
use crate::zoom::px;

#[derive(Clone, Copy)]
pub struct Lock {
    pass: Signal<String>,
    busy: Signal<bool>,
    note: Signal<Option<String>>,
    confirm: Signal<bool>,
}

impl Lock {
    pub fn new() -> Self {
        Lock { pass: signal(String::new()), busy: signal(false), note: signal(None), confirm: signal(false) }
    }

    /// Argon2id takes about half a second: off the UI thread.
    fn unlock(self, opened: Rc<dyn Fn()>) {
        let p = self.pass.get_untracked();
        if p.is_empty() || self.busy.get_untracked() {
            return;
        }
        self.busy.set(true);
        self.note.set(None);
        ui::task(async move {
            let r = blocking(move || replica::unlock(&p).map_err(|e| format!("{e:#}"))).await;
            self.busy.set(false);
            match r {
                Ok(Ok(())) => {
                    self.pass.set(String::new());
                    opened();
                }
                Ok(Err(e)) => self.note.set(Some(e)),
                Err(e) => self.note.set(Some(format!("{e:?}"))),
            }
        });
    }

    fn start_over(self, resync: Rc<dyn Fn()>) {
        self.confirm.set(false);
        self.busy.set(true);
        ui::task(async move {
            let r = blocking(|| replica::forget(&extra_files()).map_err(|e| format!("{e:#}"))).await;
            self.busy.set(false);
            match r {
                Ok(Ok(())) => resync(),
                Ok(Err(e)) => self.note.set(Some(e)),
                Err(e) => self.note.set(Some(format!("{e:?}"))),
            }
        });
    }
}

impl Default for Lock {
    fn default() -> Self {
        Self::new()
    }
}

/// The files the vault encrypts besides the replica (the GPUI app's list:
/// the investment plan, the targets, the held downloads). Settings' encrypt
/// card (pages::vault) seals, opens and drops the same list.
pub(crate) fn extra_files() -> Vec<PathBuf> {
    let dir = dirs::config_dir().unwrap_or_default().join("anser");
    let env = |k: &str, f: &str| std::env::var_os(k).map(PathBuf::from).unwrap_or_else(|| dir.join(f));
    vec![crate::pages::invest::config_path(), env("ANSER_DESKTOP_TARGETS", "targets.toml"), env("ANSER_DESKTOP_DOWNLOADS_FILE", "downloads.toml")]
}

/// `opened`: the copy is unlocked, load it. `resync`: it was dropped, sync.
pub fn render(lock: Lock, opened: Rc<dyn Fn()>, resync: Rc<dyn Fn()>) -> View {
    let keyring_lost = replica::status().via == Some(KeySource::Keyring);
    let busy = lock.busy.get();
    let o2 = opened.clone();
    let mut card = ui::card().w(px(420.0)).p(px(24.0)).gap(px(12.0))
        .child(ui::title("This computer's copy is encrypted"))
        .child(ui::caption_wrap(if keyring_lost {
            "Its key was kept in the OS keyring, and the keyring doesn't have it now (another login, a reset keyring)."
        } else {
            "Enter the passphrase you chose in Settings to open it."
        }));
    if !keyring_lost {
        card = card
            .child(view().h(px(32.0)).px(px(8.0)).justify_center().rounded(ui::r(6.0)).border_1().border_color(theme().input)
                .child(input().w_full().text_size(px(ts::BODY)).placeholder("Passphrase").masked(true)
                    .value(move || lock.pass.get())
                    .on_change(move |v: &str| lock.pass.set(v.to_owned()))
                    .on_submit(move |_: &str| lock.unlock(o2.clone()))))
            .child(view().flex_row().child(ui::button(if busy { "Unlocking…" } else { "Unlock" }, None, Btn::Primary, move || lock.unlock(opened.clone()))));
    }
    if let Some(n) = lock.note.get() {
        card = card.child(ui::caption_wrap(n).text_color(ui::money_out()));
    }
    let reset = if lock.confirm.get() {
        view().flex_row().gap(px(8.0))
            .child(ui::button("Delete the encrypted copy", None, Btn::Danger, move || lock.start_over(resync.clone())))
            .child(ui::button("Cancel", None, Btn::Ghost, move || lock.confirm.set(false)))
    } else {
        view().flex_row().child(ui::button("Start over…", None, Btn::Ghost, move || lock.confirm.set(true)))
    };
    card = card.child(view().gap(px(6.0)).pt(px(4.0))
        .child(ui::caption_wrap("Lost the passphrase or the key? Start over deletes what was sealed with it: this copy, which the next sync fetches again, and this computer's download settings and investment file. Targets that never reached the server are lost."))
        .child(reset));
    view().flex_1().items_center().justify_center().p(px(16.0)).child(card)
}
