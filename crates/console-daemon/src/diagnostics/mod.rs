//! What the daemon leaves behind when it dies.
//!
//! The GUI launches the sidecar detached with its stdio discarded, so the
//! daemon is the only witness to its own failures and has nowhere to say so.
//! Three pieces cover the ways it can disappear: a rotating [`log`] file for
//! everything it manages to say, a [`panic`] hook for the failures that used to
//! vanish with the process, and a [`session`] marker for the ones where none of
//! its own code gets to run.

mod log;
mod panic;
mod session;

use console_proto::AppPaths;
use tracing::warn;
use tracing_subscriber::{EnvFilter, fmt::writer::MakeWriterExt};

pub use log::{DIAGNOSTICS_LOG_FILE, DiagnosticsLog, open_diagnostics_log};
pub use panic::install_panic_hook;
pub use session::SESSION_RECORD_FILE;
pub(crate) use session::{HEARTBEAT_INTERVAL, SessionRecord};

/// Points tracing at both stdout and the rotating diagnostics file.
///
/// Lives here rather than in `main` so the panic fixture proves the wiring the
/// daemon actually ships, instead of a copy of it that could drift.
pub fn initialize_tracing(paths: &AppPaths) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let diagnostics = open_diagnostics_log(paths);
    let unavailable = diagnostics.as_ref().err().map(ToString::to_string);
    let builder = tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .with_ansi(false)
        .compact();
    let _ = match diagnostics {
        Ok(log) => builder.with_writer(log.and(std::io::stdout)).try_init(),
        Err(_) => builder.try_init(),
    };
    if let Some(error) = unavailable {
        warn!(%error, "diagnostics log unavailable; logging to stdout only");
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf};

    use uuid::Uuid;

    pub(super) struct TemporaryDirectory(pub(super) PathBuf);

    impl TemporaryDirectory {
        pub(super) fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "project-console-diagnostics-{}-{}",
                std::process::id(),
                Uuid::new_v4()
            ));
            fs::create_dir_all(&path).expect("temporary directory should be created");
            Self(path)
        }
    }

    impl Drop for TemporaryDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
}
