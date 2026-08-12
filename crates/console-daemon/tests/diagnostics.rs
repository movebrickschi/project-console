#![forbid(unsafe_code)]

//! A panic must survive the launch mode that throws stdio away.

use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
};

use console_daemon::DIAGNOSTICS_LOG_FILE;
use uuid::Uuid;

struct TemporaryRoot(PathBuf);

impl TemporaryRoot {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "project-console-panic-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("temporary root should be created");
        Self(path)
    }
}

impl Drop for TemporaryRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_panic_reaches_the_log_even_with_stdio_discarded() {
    let root = TemporaryRoot::new();

    // Null stdio reproduces how the GUI launches the sidecar: before the hook
    // existed, this is precisely where a panic left no trace whatsoever.
    let status = Command::new(env!("CARGO_BIN_EXE_panic-fixture"))
        .env("PROJECT_CONSOLE_DATA_DIR", &root.0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .expect("the panic fixture should start");
    assert!(
        !status.success(),
        "a panicking process must not report success"
    );

    let log = fs::read_to_string(root.0.join("logs").join(DIAGNOSTICS_LOG_FILE))
        .expect("the diagnostics log should exist");
    assert!(
        log.contains("panic fixture reached its panic"),
        "the panic payload was lost: {log}"
    );
    assert!(
        log.contains("panic_fixture.rs"),
        "the panic location must name the source file: {log}"
    );
    assert!(
        log.contains("the daemon panicked at"),
        "the report must be recognisable as a panic: {log}"
    );
}
