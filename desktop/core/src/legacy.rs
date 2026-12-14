//! The names from before the app was called Anser, kept in this one place
//! so an older install keeps working on its first start under the new ones:
//!
//! * `FINANCE_*` environment variables are read as their `ANSER_*` names
//!   ([`adopt_env`], first thing in every binary's `main`);
//! * the desktop's folders (`~/.config/finance-desktop`,
//!   `~/.local/share/finance-desktop`, `~/Backups/finance`) and each local
//!   copy's `finance.db` move to their new names ([`migrate_desktop`]);
//! * a device token saved under the old keyring service is found and saved
//!   again under the new one (`auth`, `backups`);
//! * a local copy sealed as `finance.db.enc` still opens (`replica`);
//! * the server: each home's `finance.db` takes the new name when `serve`
//!   starts (`db_in` reads it where it is until then), old backups and
//!   `.finance` archives still list, import and prune, and the old session
//!   cookie and `X-Finance-*` headers still count.
//!
//! Nothing here writes an old name. Drop a line once no install can still
//! have it.

use std::path::Path;
#[cfg(feature = "native")]
use std::path::PathBuf;

/// The environment variables' old prefix.
pub const ENV_PREFIX: &str = "FINANCE_";
/// The desktop folders' and the keyring service's old name.
pub const DESKTOP_NAME: &str = "finance-desktop";
/// The database file's old name (and the name an old sealed copy is bound to).
pub const DB_FILE: &str = "anser.db";
pub const OLD_DB_FILE: &str = "finance.db";
/// An archive's database entry before the rename (`db/anser.sqlite` now).
pub const OLD_ARCHIVE_DB_ENTRY: &str = "db/finance.sqlite";
/// Backups' and archives' old file names: `finance-<stamp>.db`, `finance-<stamp>.finance`.
pub const OLD_FILE_PREFIX: &str = "finance-";
pub const OLD_ARCHIVE_EXT: &str = ".finance";
/// The session cookie's and the request headers' old names (an older app
/// or a browser tab opened before the update still sends them).
pub const OLD_COOKIE: &str = "finance_session";
pub const OLD_HEADER_PREFIX: &str = "X-Finance-";

/// The database in `dir`: `anser.db`, or `finance.db` while only that one
/// exists (the server renames it when `serve` starts; until then a command
/// such as `backup` reads it where it is).
pub fn db_in(dir: &Path) -> std::path::PathBuf {
    let new = dir.join(DB_FILE);
    let old = dir.join(OLD_DB_FILE);
    if !new.exists() && old.exists() { old } else { new }
}

/// Copy every `FINANCE_X` that has no `ANSER_X` to `ANSER_X`, so a shell
/// profile, a systemd unit or a script written for the old name still
/// counts. Call it first in `main`, before any thread starts.
pub fn adopt_env() {
    let old: Vec<(String, std::ffi::OsString)> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v)))
        .filter(|(k, _)| k.starts_with(ENV_PREFIX))
        .collect();
    for (k, v) in old {
        let new = format!("ANSER_{}", &k[ENV_PREFIX.len()..]);
        if std::env::var_os(&new).is_none() {
            // single-threaded at this point: main calls it before anything else
            std::env::set_var(new, v);
        }
    }
}

/// Rename `old` to `new` when `new` doesn't exist yet. Quiet when there is
/// nothing to move; an error only when a move was due and failed.
pub fn move_to(old: &Path, new: &Path) -> std::io::Result<bool> {
    if new.exists() || std::fs::symlink_metadata(old).is_err() {
        return Ok(false);
    }
    if let Some(p) = new.parent() {
        std::fs::create_dir_all(p)?;
    }
    std::fs::rename(old, new)?;
    Ok(true)
}

/// In `dir`: `finance.db` (with its `-wal`, `-shm` and sealed `.enc`) becomes
/// `anser.db`, unless an `anser.db` is there already.
pub fn migrate_db_in(dir: &Path) -> std::io::Result<()> {
    let has_new = ["", ".enc"].iter().any(|s| dir.join(format!("{DB_FILE}{s}")).exists());
    if has_new {
        return Ok(());
    }
    for s in ["-wal", "-shm", ".enc", ""] {
        move_to(&dir.join(format!("{OLD_DB_FILE}{s}")), &dir.join(format!("{DB_FILE}{s}")))?;
    }
    Ok(())
}

/// The desktop's old folders under their new names, and every local copy's
/// database renamed. Errors are reported, not fatal: the app then starts as
/// a fresh install and the old folders stay where they were.
#[cfg(feature = "native")]
pub fn migrate_desktop() {
    let mut moves: Vec<(PathBuf, PathBuf)> = Vec::new();
    if let Some(c) = dirs::config_dir() {
        moves.push((c.join(DESKTOP_NAME), c.join("anser")));
    }
    if let Some(d) = dirs::data_local_dir() {
        moves.push((d.join(DESKTOP_NAME), d.join("anser")));
    }
    if let Some(d) = dirs::data_dir() {
        // the server the app runs for itself on this computer
        moves.push((d.join("finance"), d.join("anser-server")));
    }
    if let Some(h) = dirs::home_dir() {
        moves.push((h.join("Backups").join("finance"), h.join("Backups").join("anser")));
    }
    for (old, new) in &moves {
        if let Err(e) = move_to(old, new) {
            eprintln!("anser: couldn't move {} to {}: {e}", old.display(), new.display());
        }
    }
    let profiles = crate::profiles::base_dir().join("profiles");
    for d in std::fs::read_dir(&profiles).into_iter().flatten().flatten() {
        if let Err(e) = migrate_db_in(&d.path()) {
            eprintln!("anser: couldn't rename the database in {}: {e}", d.path().display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_database_takes_the_new_name_with_its_wal() {
        let d = std::env::temp_dir().join(format!("anser-legacy-db-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("finance.db"), "db").unwrap();
        std::fs::write(d.join("finance.db-wal"), "wal").unwrap();
        migrate_db_in(&d).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("anser.db")).unwrap(), "db");
        assert_eq!(std::fs::read_to_string(d.join("anser.db-wal")).unwrap(), "wal");
        assert!(!d.join("finance.db").exists());
        // a new one already there wins: the old one stays put
        std::fs::write(d.join("finance.db"), "older").unwrap();
        migrate_db_in(&d).unwrap();
        assert_eq!(std::fs::read_to_string(d.join("anser.db")).unwrap(), "db");
        assert!(d.join("finance.db").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_move_only_when_due() {
        let d = std::env::temp_dir().join(format!("anser-legacy-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("old")).unwrap();
        assert!(!move_to(&d.join("missing"), &d.join("x")).unwrap());
        assert!(move_to(&d.join("old"), &d.join("a/new")).unwrap());
        assert!(d.join("a/new").is_dir() && !d.join("old").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
