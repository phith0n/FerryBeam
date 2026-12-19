//! FerryBeam command line client. See `docs/reference/cli.md`.

use clap::Parser;
use ferrybeam_cli::cli::{Cli, Command};

fn main() {
    let cli = Cli::parse();
    init_logging(cli.command == Command::Run);
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            eprintln!("error: cannot start the runtime: {e}");
            std::process::exit(1);
        }
    };
    let code = rt.block_on(ferrybeam_cli::run_cli(cli));
    // Do not wait for lingering background tasks (stdin readers etc.).
    rt.shutdown_timeout(std::time::Duration::from_millis(500));
    std::process::exit(code);
}

fn init_logging(run: bool) {
    use ferrybeam_core::QUIET_LOG_DIRECTIVES as QUIET;
    use tracing_subscriber::EnvFilter;
    let filter = match std::env::var("RUST_LOG") {
        // Keep the user's own directive for those targets if they set one.
        Ok(f) if !f.is_empty() && f.contains("swarm_discovery") => EnvFilter::new(f),
        Ok(f) if !f.is_empty() => EnvFilter::new(format!("{f},{QUIET}")),
        _ if run => EnvFilter::new(format!("ferrybeam_core=warn,{QUIET}")),
        _ => return,
    };
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}
