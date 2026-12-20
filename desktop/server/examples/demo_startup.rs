//! Repeatable local startup measurements without a display or an account.
//! Run in a standalone process so peak RSS doesn't include the build.
use anser_core::{Bundle, Ledger};
use anyhow::Result;
use std::time::Instant;

fn main() -> Result<()> {
    let dir = std::env::temp_dir().join(format!("anser-startup-{}", std::process::id()));
    std::fs::create_dir(&dir)?;
    let result = (|| -> Result<()> {
        anser_engine::demo::write(&dir, chrono::NaiveDate::from_ymd_opt(2026, 9, 30).unwrap())?;
        for pass in 1..=6 {
            let start = Instant::now();
            let ledger = Ledger::load_shared(&dir.join("anser.db"))?;
            let bundle = Bundle::load_shared(&dir.join("export.json"))?;
            let loaded = start.elapsed();
            let trips = anser_core::travel::discover(&ledger);
            let recurring = anser_core::recurring::detect(&ledger);
            std::hint::black_box((&trips, &recurring, &bundle));
            println!(
                "pass {pass}: load {loaded:?}, including trips and recurring {:?}",
                start.elapsed()
            );
        }
        if let Ok(status) = std::fs::read_to_string("/proc/self/status") {
            if let Some(peak) = status.lines().find(|line| line.starts_with("VmHWM:")) {
                println!("Peak resident memory including demo generation: {peak}");
            }
        }
        Ok(())
    })();
    std::fs::remove_dir_all(dir)?;
    result
}
