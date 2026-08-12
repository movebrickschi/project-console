//! Panic fixture for the diagnostics integration test.
//!
//! Wires tracing and the panic hook exactly the way the daemon's entry point
//! does, then panics. Running it as its own process is the only way to observe
//! a real unwinding panic: a test cannot install a global hook without
//! disturbing every other test in the same binary.

#![forbid(unsafe_code)]

use std::process::ExitCode;

use console_daemon::AppPaths;

/// Panic text the integration test looks for in the diagnostics log.
const PANIC_MESSAGE: &str = "panic fixture reached its panic";

fn main() -> ExitCode {
    let Ok(paths) = AppPaths::discover() else {
        eprintln!("panic fixture could not discover its data directory");
        return ExitCode::FAILURE;
    };
    if paths.prepare().is_err() {
        eprintln!("panic fixture could not prepare its data directory");
        return ExitCode::FAILURE;
    }
    console_daemon::initialize_tracing(&paths);
    console_daemon::install_panic_hook();

    panic!("{PANIC_MESSAGE}");
}
