//! anser-server: the Anser server and its CLI, the headless build (no GUI
//! libraries). The desktop app runs the same CLI as `anser server`.
//! Each subcommand lives in its own cli/ module (one owner per file).

fn main() -> anyhow::Result<()> {
    anser_core::legacy::adopt_env();
    let args: Vec<String> = std::env::args().skip(1).collect();
    anser_server::cli::run_main("anser-server", &args)
}
