//! Persistent Project Console daemon entry point.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use console_daemon::{AppPaths, DaemonError, RunningDaemon};
use tracing::{error, info};

#[tokio::main]
async fn main() -> ExitCode {
    // Paths come first: the diagnostics log lives under them, and the GUI
    // launches this process with its stdio discarded.
    let paths = match AppPaths::discover() {
        Ok(paths) => paths,
        Err(error) => {
            eprintln!("failed to discover daemon paths: {error}");
            return ExitCode::FAILURE;
        }
    };
    console_daemon::initialize_tracing(&paths);
    console_daemon::install_panic_hook();
    info!(
        version = env!("CARGO_PKG_VERSION"),
        pid = std::process::id(),
        "daemon process starting"
    );

    let daemon = match RunningDaemon::start(paths).await {
        Ok(daemon) => daemon,
        Err(DaemonError::AlreadyRunning(path)) => {
            info!(lock_file = %path.display(), "daemon is already running");
            return ExitCode::SUCCESS;
        }
        Err(error) => {
            error!(%error, "failed to start daemon");
            return ExitCode::FAILURE;
        }
    };

    let shutdown = daemon.shutdown_handle();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            info!("received shutdown signal");
            shutdown.request();
        }
    });

    // Every exit runs through here: an unexplained disappearance is then one
    // the daemon truly never saw coming, rather than one it forgot to mention.
    match daemon.wait().await {
        Ok(()) => {
            info!("daemon process exiting after an orderly shutdown");
            ExitCode::SUCCESS
        }
        Err(error) => {
            error!(%error, "daemon stopped with an error");
            ExitCode::FAILURE
        }
    }
}
