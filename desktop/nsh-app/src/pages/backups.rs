//! Settings › Sync & storage, Backups: the encrypted `.finance` archives
//! (finance_engine::archive, finance_core::backups).
//!
//! * **Backups** (admins): the backup key, an age key pair made here. The
//!   private half stays on this computer (the OS keyring, else a 0600 file,
//!   with a warning); the public half goes to the server, which seals its
//!   nightly archive to it. A copy of the private half can be saved anywhere:
//!   it is the only way to open those archives. Then "Fetch latest backup":
//!   the newest nightly archive into the archives folder.
//! * **Export**: the whole account under a passphrase (typed twice, a
//!   strength hint), the API keys only when asked.
//! * **Import**: an archive, opened with its passphrase or the backup key;
//!   Verify opens and checks it here (nothing sent); a dry run first, then the
//!   import in the chosen mode (merge, replace, fresh).
//!
//! Changed from the GPUI cards, and why:
//!
//! * The key and fetch cards are for admins (the server's nightly backup is
//!   the server's, and both calls are admin-only); every account can export
//!   and import its own data.
//! * One "Choose an archive…" feeds Verify and Import. The GPUI "Verify a
//!   backup…" button picked a file and verified it or, once one was chosen,
//!   verified it again, which read as two buttons in one.
//! * The passphrase pair is `vault::passphrase_pair`, shared with the
//!   encryption card, and the strength rule is core's, with no copy for the
//!   browser (this is the desktop app).
//! * A finished import syncs by itself (GPUI said "Sync to see them here").
//! * Every reply is a note under its own button; a failure never clears
//!   another card's note.
//!
//! Nothing here runs in the demo: core refuses every call to made-up data.

use std::path::PathBuf;
use std::rc::Rc;

use finance_core::backups::{self, KeptIn};
use finance_core::client::{self, Request};
use nsh_base::theme;
use nsh_core::element::{pick_paths, pick_save_path};
use nsh_core::file_dialog::{OpenDialog, SaveDialog};
use nsh_core::prelude::*;
use serde_json::{Value, json};

use super::account::{Note, note};
use super::settings::{choice, field, row};
use super::sources::json_of;
use super::vault::{passphrase_pair, secret};
use crate::ui::{self, Btn, ts};
use crate::zoom::px;

#[derive(Clone, Copy)]
pub struct Backups {
    loaded: Signal<bool>,
    /// the key the server seals to (None: no key yet)
    recipient: Signal<Option<String>>,
    public: Signal<Option<String>>,
    kept_in: Signal<Option<KeptIn>>,
    key_note: Signal<Note>,
    confirm_replace: Signal<bool>,
    dir: Signal<String>,
    fetching: Signal<bool>,
    fetch_note: Signal<Note>,
    // export
    pass1: Signal<String>,
    pass2: Signal<String>,
    with_secrets: Signal<bool>,
    exporting: Signal<bool>,
    export_note: Signal<Note>,
    // import and verify
    file: Signal<Option<PathBuf>>,
    /// the picked archive wants a passphrase (else the backup key)
    needs_pass: Signal<bool>,
    secret: Signal<String>,
    mode: Signal<&'static str>,
    prefer_archive: Signal<bool>,
    /// the dry run's report, for (file, mode)
    dry: Signal<Option<(PathBuf, &'static str, String)>>,
    importing: Signal<bool>,
    import_note: Signal<Note>,
    verifying: Signal<bool>,
    verify_note: Signal<Note>,
}

fn stamp() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

fn fail(why: impl std::fmt::Debug) -> String {
    format!("{why:?}")
}

impl Backups {
    pub fn new() -> Self {
        let s = |v: String| signal(v);
        Backups {
            loaded: signal(false),
            recipient: signal(None),
            public: signal(backups::public_key()),
            kept_in: signal(backups::identity().map(|(_, k)| k)),
            key_note: signal(None),
            confirm_replace: signal(false),
            dir: s(backups::archives_dir().display().to_string()),
            fetching: signal(false),
            fetch_note: signal(None),
            pass1: s(String::new()),
            pass2: s(String::new()),
            with_secrets: signal(false),
            exporting: signal(false),
            export_note: signal(None),
            file: signal(None),
            needs_pass: signal(true),
            secret: s(String::new()),
            mode: signal("merge"),
            prefer_archive: signal(false),
            dry: signal(None),
            importing: signal(false),
            import_note: signal(None),
            verifying: signal(false),
            verify_note: signal(None),
        }
    }

    fn refresh(self) {
        self.loaded.set(true);
        ui::task(async move {
            if let Ok(v) = json_of(client::send(Request::new("GET", "/api/admin/backup-recipient")).await) {
                self.recipient.set(v["recipient"].as_str().map(String::from));
            }
        });
    }

    fn archives_dir(self) -> PathBuf {
        let d = self.dir.get_untracked().trim().to_string();
        if d.is_empty() {
            return backups::archives_dir();
        }
        match d.strip_prefix("~/") {
            Some(rest) => dirs::home_dir().unwrap_or_default().join(rest),
            None => PathBuf::from(d),
        }
    }

    // ---- the backup key ----

    /// Give the server `public` (a new key, or the one already here).
    fn tell_server(self, public: String, kept: &'static str) {
        ui::task(async move {
            match json_of(client::send(Request::new("PUT", "/api/admin/backup-recipient").json(&json!({"recipient": public}))).await) {
                Ok(v) => {
                    self.recipient.set(v["recipient"].as_str().map(String::from));
                    self.key_note.set(Some((true, kept.into())));
                }
                Err(e) => self.key_note.set(Some((false, format!("the key is kept here, but the server didn't take it: {e}")))),
            }
        });
    }

    fn generate_key(self) {
        self.confirm_replace.set(false);
        let (text, public) = finance_engine::archive::generate_identity();
        match backups::store_identity(&text) {
            Ok(kept) => {
                self.kept_in.set(Some(kept));
                self.public.set(Some(public.clone()));
            }
            Err(e) => return self.key_note.set(Some((false, format!("couldn't keep the key: {e:#}")))),
        }
        self.tell_server(public, "The server seals its nightly backup to this key from now on. Save a copy of the key somewhere safe: it's the only way to open those backups.");
    }

    fn send_key(self) {
        if let Some(public) = self.public.get_untracked() {
            self.tell_server(public, "The server has this computer's backup key.");
        }
    }

    fn save_key_copy(self) {
        ui::task(async move {
            let home = dirs::home_dir().unwrap_or_default();
            let dialog = SaveDialog::new().file_name("finance-backup-key.txt").directory(home).title("Save a copy of the backup key").button_label("Save");
            let path = match pick_save_path(dialog).await {
                Ok(Some(p)) => p,
                Ok(None) => return,
                Err(e) => return self.key_note.set(Some((false, format!("The file picker didn't open ({e}).")))),
            };
            let p = path.clone();
            let r = blocking(move || backups::save_copy(&p).map_err(|e| format!("{e:#}"))).await;
            self.key_note.set(Some(match r {
                Ok(Ok(())) => (true, format!("Saved to {} (readable by you only). Keep it off this computer too: a password manager, a USB stick.", path.display())),
                Ok(Err(e)) => (false, e),
                Err(e) => (false, fail(e)),
            }));
        });
    }

    fn fetch_latest(self) {
        if self.fetching.get_untracked() {
            return;
        }
        let dir = self.archives_dir();
        let typed = self.dir.get_untracked().trim().to_string();
        if !typed.is_empty() {
            let _ = backups::set_archives_dir(&typed);
        }
        self.fetching.set(true);
        self.fetch_note.set(None);
        ui::task(async move {
            let r = blocking(move || backups::fetch_latest(&dir).map_err(|e| format!("{e:#}"))).await;
            self.fetching.set(false);
            self.fetch_note.set(Some(match r {
                Ok(Ok((p, n))) => (true, format!("Saved {} ({:.1} MB).", p.display(), n as f64 / 1e6)),
                Ok(Err(e)) => (false, e),
                Err(e) => (false, fail(e)),
            }));
        });
    }

    // ---- export ----

    /// The export passphrase, checked: Err(why) when it can't be used.
    fn passphrase(self) -> Result<String, String> {
        let (a, b) = (self.pass1.get_untracked(), self.pass2.get_untracked());
        if a.chars().count() < 8 {
            return Err("8 characters at least (four random words is better)".into());
        }
        if a != b {
            return Err("the two passphrases differ".into());
        }
        Ok(a)
    }

    fn export(self) {
        if self.exporting.get_untracked() {
            return;
        }
        let pass = match self.passphrase() {
            Ok(p) => p,
            Err(e) => return self.export_note.set(Some((false, e))),
        };
        let with = self.with_secrets.get_untracked();
        self.export_note.set(None);
        let dir = self.archives_dir();
        ui::task(async move {
            let _ = blocking({
                let d = dir.clone();
                move || std::fs::create_dir_all(d)
            }).await;
            let dialog = SaveDialog::new().file_name(format!("finance-{}.finance", stamp())).directory(dir).title("Export everything").button_label("Export");
            let path = match pick_save_path(dialog).await {
                Ok(Some(p)) => p,
                Ok(None) => return,
                Err(e) => return self.export_note.set(Some((false, format!("The file picker didn't open ({e}).")))),
            };
            self.exporting.set(true);
            let p = path.clone();
            let r = blocking(move || backups::export_to(&p, &pass, with).map_err(|e| format!("{e:#}"))).await;
            self.exporting.set(false);
            self.export_note.set(Some(match r {
                Ok(Ok(n)) => (true, format!("Saved {} ({:.1} MB). Keep the passphrase: nothing else opens it.", path.display(), n as f64 / 1e6)),
                Ok(Err(e)) => (false, e),
                Err(e) => (false, fail(e)),
            }));
        });
    }

    // ---- import and verify ----

    fn pick_archive(self) {
        ui::task(async move {
            let picked = match pick_paths(OpenDialog::files().title("Choose an archive").button_label("Open").directory(self.archives_dir())).await {
                Ok(Some(p)) => p,
                Ok(None) => return,
                Err(e) => return self.import_note.set(Some((false, format!("The file picker didn't open ({e}).")))),
            };
            let Some(path) = picked.into_iter().next() else { return };
            let p = path.clone();
            let kind = blocking(move || std::fs::File::open(&p).map_err(anyhow::Error::from).and_then(finance_engine::archive::is_passphrase).map_err(|e| format!("{e:#}"))).await;
            match kind {
                Ok(Ok(pass)) => {
                    self.needs_pass.set(pass);
                    self.file.set(Some(path));
                    self.dry.set(None);
                    self.import_note.set(None);
                    self.verify_note.set(None);
                }
                Ok(Err(e)) => self.import_note.set(Some((false, format!("{}: {e}", path.display())))),
                Err(e) => self.import_note.set(Some((false, fail(e)))),
            }
        });
    }

    fn unseal(self) -> Result<finance_engine::archive::Unseal, String> {
        use finance_engine::archive::Unseal;
        if self.needs_pass.get_untracked() {
            let p = self.secret.get_untracked();
            if p.is_empty() {
                return Err("enter the archive's passphrase".into());
            }
            Ok(Unseal::Passphrase(p))
        } else {
            backups::identity().map(|(t, _)| Unseal::Identity(t)).ok_or_else(|| "this archive is sealed to a backup key, and this computer has none".into())
        }
    }

    fn verify(self) {
        let Some(file) = self.file.get_untracked() else { return };
        let unseal = match self.unseal() {
            Ok(u) => u,
            Err(e) => return self.verify_note.set(Some((false, e))),
        };
        self.verifying.set(true);
        self.verify_note.set(None);
        ui::task(async move {
            let r = blocking(move || std::fs::File::open(&file).map_err(anyhow::Error::from)
                .and_then(|f| finance_engine::archive::verify(f, &unseal)).map(|r| r.summary()).map_err(|e| format!("{e:#}"))).await;
            self.verifying.set(false);
            self.verify_note.set(Some(match r {
                Ok(Ok(s)) => (true, s),
                Ok(Err(e)) => (false, format!("Not a good backup: {e}")),
                Err(e) => (false, fail(e)),
            }));
        });
    }

    fn import(self, dry_run: bool, synced: Rc<dyn Fn()>) {
        let Some(file) = self.file.get_untracked() else { return };
        if self.importing.get_untracked() {
            return;
        }
        let key = if self.needs_pass.get_untracked() {
            let p = self.secret.get_untracked();
            if p.is_empty() {
                return self.import_note.set(Some((false, "enter the archive's passphrase".into())));
            }
            backups::Key::Passphrase(p)
        } else {
            backups::Key::Identity
        };
        let (mode, prefer) = (self.mode.get_untracked(), self.prefer_archive.get_untracked());
        self.importing.set(true);
        self.import_note.set(None);
        ui::task(async move {
            let f = file.clone();
            let r = blocking(move || backups::import(&f, &key, mode, dry_run, prefer).map_err(|e| format!("{e:#}"))).await;
            self.importing.set(false);
            match r {
                Ok(Ok(v)) if dry_run => self.dry.set(Some((file, mode, v["text"].as_str().unwrap_or("").to_string()))),
                Ok(Ok(v)) => {
                    self.dry.set(None);
                    self.import_note.set(Some((true, format!("Imported. {}", summary(&v)))));
                    synced();
                }
                Ok(Err(e)) => self.import_note.set(Some((false, e))),
                Err(e) => self.import_note.set(Some((false, fail(e)))),
            }
        });
    }
}

impl Default for Backups {
    fn default() -> Self {
        Self::new()
    }
}

fn summary(v: &Value) -> String {
    let tables = v["report"]["tables"].as_array().cloned().unwrap_or_default();
    let added: i64 = tables.iter().filter_map(|t| t["added"].as_i64()).sum();
    let conflicts: usize = tables.iter().map(|t| t["conflicts"].as_array().map(|c| c.len()).unwrap_or(0)).sum();
    format!("{} rows added, {conflicts} conflicts.", crate::fmt::count(added as f64))
}

fn key_card(b: Backups) -> View {
    let (public, recipient, kept) = (b.public.get(), b.recipient.get(), b.kept_in.get());
    let on_server = public.is_some() && public == recipient;
    let mut card = ui::card().gap(px(8.0))
        .child(ui::caption_wrap("The server seals a backup every night to this computer's backup key, and only that key opens it. Off until you make one."))
        .child(row("Backup key", match &public {
            Some(p) => ui::caption_wrap(p.clone()).font_family("monospace").text_color(theme().foreground),
            None => ui::caption("none yet"),
        }));
    if let Some(k) = kept {
        card = card.child(row("Kept in", match k {
            KeptIn::Keyring => ui::caption("the OS keyring").text_color(theme().foreground),
            KeptIn::File(p) => ui::caption_wrap(format!("{} (readable by you only; there's no keyring here, so anyone with your login can read it)", p.display()))
                .text_color(ui::tok("warning")),
        }));
    }
    let server = match (&recipient, on_server) {
        (None, _) => "no backup key: no nightly archive".to_string(),
        (Some(_), true) => "seals its nightly backup to this key".to_string(),
        (Some(r), false) => format!("seals to another key ({}…)", r.chars().take(16).collect::<String>()),
    };
    card = card.child(row("Server", ui::caption_wrap(server).text_color(theme().foreground)));
    let mut buttons = view().flex_row().flex_wrap().gap(px(8.0));
    if public.is_none() {
        buttons = buttons.child(ui::button("Generate backup key", Some("plus"), Btn::Primary, move || b.generate_key()));
    } else {
        buttons = buttons.child(ui::button("Save a copy of the key…", None, Btn::Outline, move || b.save_key_copy()))
            .when(!on_server, |d| d.child(ui::button("Give the server this key", None, Btn::Outline, move || b.send_key())))
            .child(if b.confirm_replace.get() {
                ui::button("Replace it (old backups need the old key)", None, Btn::Danger, move || b.generate_key())
            } else {
                ui::button("New key…", None, Btn::Ghost, move || b.confirm_replace.set(true))
            });
    }
    card.child(buttons).when_some(note(b.key_note.get()), |d, n| d.child(n))
}

fn fetch_card(b: Backups) -> View {
    let busy = b.fetching.get();
    let ready = b.recipient.get().is_some();
    ui::card().gap(px(8.0))
        .child(row("Folder", field(b.dir, "~/Backups/finance/archives", move || {})))
        .child(view().flex_row().gap(px(8.0))
            .child(ui::button(if busy { "Fetching…" } else { "Fetch latest backup" }, Some("arrow-down"), Btn::Outline, move || if ready { b.fetch_latest() })
                .opacity(if ready { 1.0 } else { 0.5 })))
        .child(ui::caption_wrap(if ready { "The newest nightly archive, saved into that folder." } else { "There is no nightly archive until the server has a backup key." }))
        .when_some(note(b.fetch_note.get()), |d, n| d.child(n))
}

fn export_card(b: Backups) -> View {
    let with = b.with_secrets.get();
    ui::card().gap(px(8.0))
        .child(ui::caption_wrap("One encrypted .finance file with everything on the server: the database, your bank exports, the profile and settings. Opens with this passphrase only."))
        .child(passphrase_pair(b.pass1, b.pass2, move || b.export()))
        .child(view().flex_row().child(choice("Include the API keys", with, move || b.with_secrets.set(!with))))
        .when(with, |d| d.child(ui::caption_wrap("The file then holds your exchange and broker keys (read-only ones, but still keys). Keep it somewhere private.")
            .text_color(ui::tok("warning"))))
        .child(view().flex_row().child(ui::button(if b.exporting.get() { "Exporting…" } else { "Export…" }, Some("arrow-down"), Btn::Primary, move || b.export())))
        .when_some(note(b.export_note.get()), |d, n| d.child(n))
}

fn import_card(b: Backups, synced: Rc<dyn Fn()>) -> View {
    let file = b.file.get();
    let mode = b.mode.get();
    let explain = match mode {
        "merge" => "Merge: adds what this server lacks; rows it has are skipped, its own overrides, rules and settings win.",
        "replace" => "Replace: the archive becomes this server's data. A backup of the current database is taken first.",
        _ => "Fresh: only into an empty server (a new install).",
    };
    let dry_ok = b.dry.with(|d| d.as_ref().is_some_and(|(f, m, _)| Some(f) == file.as_ref() && *m == mode));
    let mut card = ui::card().gap(px(8.0))
        .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
            .child(ui::button(if file.is_some() { "Choose another archive…" } else { "Choose an archive…" }, None, Btn::Outline, move || b.pick_archive()))
            .when_some(file.clone(), |d, f| d.child(ui::caption_wrap(f.display().to_string()).flex_1().min_w(px(200.0)))));
    if file.is_some() {
        let busy = b.importing.get();
        let sync = synced.clone();
        let mode_btn = |label: &str, m: &'static str| choice(label, mode == m, move || {
            b.mode.set(m);
            b.dry.set(None);
        });
        card = card
            .child(if b.needs_pass.get() {
                row("Passphrase", secret(b.secret, "The archive's passphrase", move || b.verify()).w(px(260.0)))
            } else {
                row("Opens with", ui::caption(if b.public.get().is_some() { "this computer's backup key" } else { "a backup key (this computer has none)" }).text_color(theme().foreground))
            })
            .child(view().flex_row().flex_wrap().items_center().gap(px(8.0))
                .child(ui::button(if b.verifying.get() { "Verifying…" } else { "Verify" }, None, Btn::Ghost, move || b.verify())))
            .child(row("Mode", view().flex_row().flex_wrap().gap(px(8.0))
                .child(mode_btn("Merge", "merge")).child(mode_btn("Replace", "replace")).child(mode_btn("Fresh", "fresh"))))
            .child(ui::caption_wrap(explain))
            .when(mode == "merge", |d| {
                let on = b.prefer_archive.get();
                d.child(view().flex_row().child(choice("The archive wins conflicts", on, move || {
                    b.prefer_archive.set(!on);
                    b.dry.set(None);
                })))
            })
            .child(view().flex_row().flex_wrap().gap(px(8.0))
                .child(ui::button(if busy && !dry_ok { "Checking…" } else { "Check first (dry run)" }, None, Btn::Outline, {
                    let sync = sync.clone();
                    move || b.import(true, sync.clone())
                })))
            .when(dry_ok, |d| d.child(ui::button(&if busy { "Importing…".to_string() } else { format!("Import ({mode})") }, None,
                if mode == "merge" { Btn::Primary } else { Btn::Danger }, move || b.import(false, sync.clone()))));
        if dry_ok {
            let report = b.dry.with(|d| d.as_ref().map(|(_, _, t)| t.clone()).unwrap_or_default());
            card = card.child(view().gap(px(2.0)).p(px(8.0)).rounded(ui::r(6.0)).bg(theme().muted)
                .children(report.lines().map(|l| text(l.to_string()).text_size(px(ts::CAPTION)).font_family("monospace"))));
        }
    }
    card.when_some(note(b.import_note.get()), |d, n| d.child(n)).when_some(note(b.verify_note.get()), |d, n| d.child(n))
}

/// The cards. `admin` adds the backup key and Fetch; `synced` runs after an
/// import (the app syncs).
pub fn render(b: Backups, admin: bool, synced: Rc<dyn Fn()>) -> View {
    if admin && !b.loaded.get_untracked() {
        b.refresh();
    }
    view().gap(px(crate::ui::sp::M))
        .when(admin, |d| d.child(ui::section("Backups", "nightly, encrypted to this computer's key")).child(key_card(b)).child(fetch_card(b)))
        .child(ui::section("Export", "everything, in one encrypted file")).child(export_card(b))
        .child(ui::section("Import", "an archive into the server, checked first")).child(import_card(b, synced))
}
