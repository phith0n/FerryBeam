//! FerryBeam command line client. See `docs/cli.md`.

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
            eprintln!("错误：无法启动运行时：{e}");
            std::process::exit(1);
        }
    };
    let code = rt.block_on(ferrybeam_cli::run_cli(cli));
    // Do not wait for lingering background tasks (stdin readers etc.).
    rt.shutdown_timeout(std::time::Duration::from_millis(500));
    std::process::exit(code);
}

fn init_logging(run: bool) {
    use tracing_subscriber::EnvFilter;
    let filter = match std::env::var("RUST_LOG") {
        Ok(f) if !f.is_empty() => EnvFilter::new(f),
        _ if run => EnvFilter::new("ferrybeam_core=warn"),
        _ => return,
    };
    let _ = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .try_init();
}
