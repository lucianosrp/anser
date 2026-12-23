//! `anser-server fetch-crypto [--exchange binance|okx|ibkr|all] [--full]`
//! `all` is every connected source; one that fails doesn't stop the others.
//! --full re-walks Binance from 2020.
//! Takes the sync lock like `sync`, so it can't overlap the server's sync.

use anyhow::{bail, Result};

use anser_engine::fetch;
use crate::syncer;

use super::args::Args;

pub fn run(rest: &[String]) -> Result<()> {
    let a = Args::parse(rest, &["--exchange"], &["--full"])?;
    let want = a.value("--exchange").unwrap_or_else(|| "all".into());
    if want != "all" && !fetch::API_SOURCES.contains(&want.as_str()) {
        bail!("--exchange must be one of all, binance, okx, ibkr");
    }
    let _lock = syncer::try_lock()?;
    let conn = anser_engine::db::open()?;
    let sources = if want == "all" { fetch::connected() } else { vec![want.as_str()] };
    if sources.is_empty() {
        bail!("no exchange or broker is connected (Settings, Data sources)");
    }
    let mut failed = Vec::new();
    for key in sources {
        println!("Fetching {key} …");
        if let Err(e) = fetch::fetch_source(&conn, key, a.has("--full"), &|l| println!("{l}")) {
            failed.push(format!("{key}: {e:#}"));
        }
    }
    if !failed.is_empty() {
        bail!("{}", failed.join("; "));
    }
    println!("Crypto refresh complete.");
    Ok(())
}
