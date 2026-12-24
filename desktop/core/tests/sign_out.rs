//! A sign-out with a code to jump back in (profiles::sign_out_active): the
//! token and the copy go at once, the profile stays active until Done, and
//! nothing writes the copy back. Quitting without Done, the next start is
//! that account's sign-in.

use anser_core::{auth, cache, profiles, replica};

#[test]
fn a_sign_out_leaves_no_token_and_no_copy() {
    let root = std::env::temp_dir().join(format!("anser-signout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (data, cfg) = (root.join("data"), root.join("config"));
    std::fs::create_dir_all(&data).unwrap();
    std::fs::create_dir_all(&cfg).unwrap();
    std::env::set_var("ANSER_DESKTOP_DATA", &data);
    std::env::set_var("ANSER_DESKTOP_SERVER_FILE", cfg.join("server"));
    std::env::remove_var("ANSER_SERVER");
    std::env::remove_var("ANSER_TOKEN");
    let url = "https://server.tail1234.ts.net";
    std::fs::write(cfg.join("server"), format!("{url}\n")).unwrap();

    // two accounts, each signed in with a copy; the second one is in use
    let me = profiles::active();
    auth::save_token(url, "fin_owner").unwrap();
    profiles::set_identity("Alex", Some(1)).unwrap();
    replica::write(cache::BUNDLE_FILE, b"owner").unwrap();
    let other = profiles::add(url, "Sam").unwrap();
    profiles::set_active(&other.id).unwrap();
    auth::save_token(url, "fin_other").unwrap();
    replica::write(cache::BUNDLE_FILE, b"other").unwrap();
    let resume = auth::ensure_resume_key(url).unwrap();

    profiles::sign_out_active().unwrap();
    let dir = profiles::dir_of(&other.id);
    assert!(!dir.exists() && !auth::has_token_key(&other.token_key));
    assert_eq!(profiles::active().id, other.id, "still this account until Done");
    assert_eq!(auth::bearer(url), None, "not the other account's token either");
    // a sync that was out, the picture: nothing comes back
    assert!(replica::write(cache::BUNDLE_FILE, b"late").is_err());
    assert!(cache::set_avatar(Some(b"png")).is_err());
    assert!(!dir.exists());
    // the other account and the way back in are untouched
    assert!(auth::has_token_key(&me.token_key) && profiles::has_copy(&me.id));
    assert_eq!(auth::resume_key(url), Some(resume));

    // quit without Done: the next start is this account's sign-in, once
    assert!(profiles::prune_unfinished(None).is_empty());
    assert_eq!(profiles::active().id, other.id);
    assert!(profiles::cancellable(), "the wizard's X leaves it");
    assert_eq!(profiles::prune_unfinished(None), [other.id.clone()]);
    assert_eq!(profiles::active().id, me.id);

    // the only account: the same, and Done's folder removal has nothing left
    profiles::sign_out_active().unwrap();
    assert!(!profiles::dir_of(&me.id).exists() && !auth::has_token_key(&me.token_key));
    assert!(profiles::prune_unfinished(None).is_empty());
    assert!(profiles::prune_unfinished(None).is_empty(), "the last one never goes");
    // signed in again: copies are kept again
    replica::take_back();
    replica::write(cache::BUNDLE_FILE, b"back").unwrap();
    let _ = std::fs::remove_dir_all(root);
}
