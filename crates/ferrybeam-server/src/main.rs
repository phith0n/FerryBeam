//! The `ferrybeam-server` executable: loads configuration, sets up logging,
//! runs the server until SIGINT / SIGTERM, then shuts down gracefully. With a
//! subcommand it runs that operator command instead (see `admin.rs`).

mod admin;

use std::{io::Write, path::PathBuf, process::ExitCode};

use clap::Parser;
use ferrybeam_server::{
    config::{Config, LogFormat},
    Deps,
};
use tracing::{error, info};
use tracing_subscriber::EnvFilter;

/// FerryBeam server: push gateway, text mailbox, wake, relay auth callback.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Cli {
    /// Path to the TOML configuration file. Without it, defaults plus
    /// FERRYBEAM__* environment overrides are used.
    #[arg(long, short, env = "FERRYBEAM_CONFIG", global = true)]
    config: Option<PathBuf>,

    /// Load and validate the configuration, print it (secrets redacted) and exit.
    #[arg(long)]
    check: bool,

    /// Probe a running server's /healthz and exit 0 (healthy) or 1. Without a
    /// URL the configured listen address is probed. Used as the container
    /// health check, so the image needs no curl.
    #[arg(long, value_name = "URL", num_args = 0..=1, default_missing_value = "")]
    healthcheck: Option<String>,

    /// Without a command the server runs.
    #[command(subcommand)]
    command: Option<admin::Command>,
}

/// `http://<loopback or configured address>:<port>/healthz` for the public listener.
fn default_health_url(config: &Config) -> String {
    let listen = config.server.listen;
    let ip = if listen.ip().is_unspecified() {
        std::net::IpAddr::from([127, 0, 0, 1])
    } else {
        listen.ip()
    };
    format!(
        "http://{}/healthz",
        std::net::SocketAddr::new(ip, listen.port())
    )
}

async fn healthcheck(url: &str) -> ExitCode {
    let healthy = match ferrybeam_server::http_client(std::time::Duration::from_secs(3)) {
        Ok(http) => match http.get(url).send().await {
            Ok(response) => response.status().is_success(),
            Err(_) => false,
        },
        Err(_) => false,
    };
    if healthy {
        println!("healthy");
        ExitCode::SUCCESS
    } else {
        eprintln!("unhealthy: {url}");
        ExitCode::FAILURE
    }
}

fn init_logging(config: &Config) {
    // RUST_LOG wins over the configured level.
    let filter = EnvFilter::try_from_default_env()
        .or_else(|_| EnvFilter::try_new(&config.log.level))
        .unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr);
    match config.log.format {
        LogFormat::Text => builder.init(),
        LogFormat::Json => builder.json().init(),
    }
}

async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut signal) => {
                signal.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {}
        _ = terminate => {}
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = Cli::parse();
    let config = match Config::load(cli.config.as_deref()) {
        Ok(config) => config,
        Err(e) => {
            eprintln!("ferrybeam-server: {e}");
            return ExitCode::from(2);
        }
    };
    if cli.check {
        println!("{config:#?}");
        return ExitCode::SUCCESS;
    }
    if let Some(url) = &cli.healthcheck {
        let url = if url.is_empty() {
            default_health_url(&config)
        } else {
            url.clone()
        };
        return healthcheck(&url).await;
    }
    if let Some(command) = cli.command {
        return match admin::run(command, &config.server.database).await {
            Ok(text) => {
                // A closed pipe (`| head`) is not an error.
                let _ = std::io::stdout().write_all(text.as_bytes());
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("ferrybeam-server: {e}");
                ExitCode::FAILURE
            }
        };
    }
    init_logging(&config);
    info!(
        version = env!("CARGO_PKG_VERSION"),
        config = ?cli.config,
        database = %config.server.database.display(),
        "starting ferrybeam-server"
    );

    let server = match ferrybeam_server::start(config, Deps::default()).await {
        Ok(server) => server,
        Err(e) => {
            error!(error = %e, "failed to start");
            return ExitCode::FAILURE;
        }
    };

    shutdown_signal().await;
    info!("shutdown signal received");
    server.shutdown().await;
    ExitCode::SUCCESS
}
