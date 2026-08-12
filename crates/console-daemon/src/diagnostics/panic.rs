//! Panic capture.
//!
//! The default panic hook writes to stderr, which the GUI throws away when it
//! launches the sidecar. A panic is therefore the one failure mode that used to
//! leave no trace at all — the process was simply gone. Routing panics through
//! tracing puts them in the diagnostics log alongside everything else.

use std::{backtrace::Backtrace, panic, thread};

use tracing::error;

/// Mirrors every panic into tracing, then defers to the previous hook.
///
/// Calling this more than once chains the hooks, so the daemon installs it
/// exactly once during startup.
pub fn install_panic_hook() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        let thread = thread::current();
        let report = describe_panic(
            payload_of(info),
            info.location().map(ToString::to_string).as_deref(),
            thread.name().unwrap_or("<unnamed>"),
            // Forced rather than env-gated: a crash that only reproduces once
            // is not worth losing because RUST_BACKTRACE was unset.
            &Backtrace::force_capture().to_string(),
        );
        error!("{report}");
        previous(info);
    }));
}

fn payload_of<'a>(info: &'a panic::PanicHookInfo<'_>) -> &'a str {
    let payload = info.payload();
    if let Some(message) = payload.downcast_ref::<&str>() {
        message
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message
    } else {
        "<non-string panic payload>"
    }
}

fn describe_panic(payload: &str, location: Option<&str>, thread: &str, backtrace: &str) -> String {
    let location = location.unwrap_or("an unknown location");
    format!("the daemon panicked at {location} on thread {thread}: {payload}\n{backtrace}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_report_carries_every_field_needed_to_locate_the_panic() {
        let report = describe_panic(
            "storage lock poisoned",
            Some("src/storage/mod.rs:42:9"),
            "tokio-runtime-worker",
            "0: console_daemon::storage::open",
        );

        assert!(report.contains("storage lock poisoned"), "{report}");
        assert!(report.contains("src/storage/mod.rs:42:9"), "{report}");
        assert!(report.contains("tokio-runtime-worker"), "{report}");
        assert!(
            report.contains("console_daemon::storage::open"),
            "the backtrace must survive into the report: {report}"
        );
    }

    #[test]
    fn a_panic_without_a_location_still_produces_a_report() {
        let report = describe_panic("boom", None, "main", "");

        assert!(report.contains("boom"), "{report}");
        assert!(
            report.contains("unknown location"),
            "a missing location must be stated rather than dropped: {report}"
        );
    }
}
