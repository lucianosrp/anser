//! Anser on this machine's desktop backend (GTK 4 on Linux, AppKit on macOS,
//! Win32 on Windows).
//!
//! `anser-nsh --demo` opens the demo household (made-up data).

#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[cfg(target_os = "linux")]
use nsh_platform_linux as platform;
#[cfg(target_os = "macos")]
use nsh_platform_macos as platform;
#[cfg(target_os = "windows")]
use nsh_platform_windows as platform;

mod mcp_local;

fn main() -> std::process::ExitCode {
    use std::process::{ExitCode, Termination};
    if matches!(std::env::args().nth(1).as_deref(), Some("--version" | "-V")) {
        println!("anser {}", anser_core::VERSION);
        return ExitCode::SUCCESS;
    }
    // the names from before the rename (FINANCE_* variables, the
    // finance-desktop folders), before any thread starts or path is read
    anser_core::legacy::adopt_env();
    anser_core::legacy::migrate_desktop();
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("server") => return anser_server::cli::run_main("anser server", &args[1..]).report(),
        Some("mcp") => return mcp_local::run(&args[1..]).report(),
        Some("--icon") => {
            let Some(path) = args.get(1) else { eprintln!("usage: anser --icon PATH"); return ExitCode::FAILURE };
            return std::fs::write(path, include_bytes!("../assets/anser.svg")).report();
        }
        _ => {}
    }
    env_logger::init();
    anser_nsh::formats::init();
    let demo = std::env::args().any(|a| a == "--demo");
    anser_nsh::store::set_demo(demo);
    // accounts that never signed in go before anything reads the profiles (the
    // one "Add an account…" started on stays, for this start only). Never in
    // the demo: it has nothing to do with this machine's accounts.
    if !demo {
        if let Some(url) = anser_core::cache::saved_server_url().filter(|u| anser_core::local_server::is_loopback(u)) {
            let log = anser_core::cache::dir().join("anser-server.log");
            if let Err(e) = anser_core::local_server::ensure(&url, &log) {
                eprintln!("anser: local server: {e}");
            }
        }
        let adding = std::env::var(anser_nsh::accounts_menu::ADDING_ENV).ok();
        let pruned = anser_core::profiles::prune_unfinished(adding.as_deref());
        if !pruned.is_empty() {
            eprintln!("anser: removed accounts that never finished signing in: {}", pruned.join(", "));
        }
    }
    let status = platform::run_app(
        platform::AppSource::Rust(platform::Root::of::<anser_nsh::App>()),
        platform::AppOptions {
            title: "Anser".to_owned(),
            #[cfg(any(target_os = "linux", target_os = "windows"))]
            app_id: "dev.anser.Anser".to_owned(),
            size: anser_nsh::shell::first_size(),
            ..Default::default()
        },
    ).report();
    anser_core::local_server::stop_owned();
    status
}
