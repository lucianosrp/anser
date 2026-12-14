//! Anser on this machine's desktop backend (GTK 4 on Linux, AppKit on macOS,
//! Win32 on Windows).
//!
//! `anser-nsh --demo` opens the demo household (made-up data), built here as
//! the GPUI app's demo is.

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

fn main() -> impl std::process::Termination {
    // the names from before the rename (FINANCE_* variables, the
    // finance-desktop folders), before any thread starts or path is read
    anser_core::legacy::adopt_env();
    anser_core::legacy::migrate_desktop();
    env_logger::init();
    let demo = std::env::args().any(|a| a == "--demo");
    anser_nsh::store::set_demo(demo);
    // accounts that never signed in go before anything reads the profiles (the
    // one "Add an account…" started on stays, for this start only). Never in
    // the demo: it has nothing to do with this machine's accounts.
    if !demo {
        let adding = std::env::var(anser_nsh::accounts_menu::ADDING_ENV).ok();
        let pruned = anser_core::profiles::prune_unfinished(adding.as_deref());
        if !pruned.is_empty() {
            eprintln!("anser: removed accounts that never finished signing in: {}", pruned.join(", "));
        }
    }
    platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<anser_nsh::App>()),
        platform::AppOptions {
            title: "Anser".to_owned(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "dev.anser.Anser".to_owned(),
            size: anser_nsh::shell::first_size(),
            ..Default::default()
        },
    )
}
