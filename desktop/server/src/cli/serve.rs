//! `anser-server serve [--bind HOST:PORT] [--push-to URL] [--push-every SECS]`
//! With --push-to, a background thread pushes the
//! local data tree to that remote whenever it is reachable (every 5 minutes
//! by default), so a laptop server catches the remote server up on its own.

use std::time::Duration;

use anyhow::Result;

use crate::log::log;
use crate::{push, server};

use super::args::Args;

/// Everything this process creates is private to its user: the secrets,
/// server.db, backups, uploads.
pub fn private_umask() {
    #[cfg(unix)]
    unsafe {
        libc::umask(0o077);
    }
}

pub fn run(rest: &[String]) -> Result<()> {
    let a = Args::parse(rest, &["--bind", "--push-to", "--push-every"], &[])?;
    private_umask();
    migrate_legacy_names();
    // users, devices and the owner's profile (a backup of anser.db first)
    let boot = crate::auth::bootstrap()?;
    if let Some(b) = &boot.backup {
        log(&format!("[auth] before a migration: anser.db backed up to {}", b.display()));
    }
    if boot.categories_migrated {
        log("[categories] anser.db gained the categories table; every existing rule is a user rule (same order)");
    }
    match crate::auth::rebase_homes() {
        Ok(moved) => {
            for (uid, old, new) in moved {
                log(&format!("[users] user {uid}'s home {old} moved to {new}"));
            }
        }
        Err(e) => log(&format!("[users] couldn't check the users' homes: {e:#}")),
    }
    for uid in &boot.homes_made {
        log(&format!("[users] user {uid} got a data tree (users/{uid}/)"));
    }
    if let Some(m) = boot.default_mode {
        log(&format!("[auth] default auth mode: {}", m.as_str()));
    }
    log(&format!("[auth] mode {} (ANSER_AUTH overrides){}", crate::auth::mode().as_str(),
        if crate::auth::household() { "; a household server: reads need a device too (all)" } else { "" }));
    if let Some(remote) = a.value("--push-to") {
        let remote = remote.trim_end_matches('/').to_string();
        let every = a.value("--push-every").and_then(|s| s.parse().ok()).unwrap_or(300u64).max(10);
        std::thread::Builder::new().name("push".into()).spawn(move || loop {
            // a laptop server pushes the owner's tree (its only one)
            match anser_engine::tenant::Tenant::owner().enter(|| push::push_if_reachable(&remote, &log)) {
                Ok(Some(rep)) => log(&format!("[push] {remote}: {}", rep.summary())),
                Ok(None) => {}
                Err(e) => log(&format!("[push] {remote} failed: {e}")),
            }
            std::thread::sleep(Duration::from_secs(every));
        })?;
    }
    server::serve(&server::bind_addr(a.value("--bind").as_deref()))
}

/// The names from before the rename, moved while nothing has the files
/// open: a standalone install's default home (`~/.local/share/finance`)
/// and every tree's `finance.db` (the owner's and each user's).
fn migrate_legacy_names() {
    use anser_core::legacy;
    use anser_engine::config;
    if std::env::var_os("ANSER_HOME").is_none() {
        if let Some(share) = std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share")) {
            if config::root_home() == share.join("anser-server") {
                match legacy::move_to(&share.join("finance"), &share.join("anser-server")) {
                    Ok(true) => log(&format!("[rename] {} is now {}", share.join("finance").display(), share.join("anser-server").display())),
                    Ok(false) => {}
                    Err(e) => log(&format!("[rename] couldn't move the old home: {e}")),
                }
            }
        }
    }
    if std::env::var_os("ANSER_DB").is_some() {
        return; // a database named on purpose stays as named
    }
    let users = config::root_home().join("users");
    let homes = std::fs::read_dir(&users).into_iter().flatten().flatten().map(|e| e.path().join("data"));
    for dir in std::iter::once(config::root_data_dir()).chain(homes) {
        let had_old = dir.join(legacy::OLD_DB_FILE).exists() && !dir.join(legacy::DB_FILE).exists();
        match legacy::migrate_db_in(&dir) {
            Ok(()) if had_old => log(&format!("[rename] {}: finance.db is now anser.db", dir.display())),
            Ok(()) => {}
            Err(e) => log(&format!("[rename] {}: couldn't rename finance.db: {e}", dir.display())),
        }
    }
}
