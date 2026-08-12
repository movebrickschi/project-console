//! Session markers that turn an unexplained disappearance into a logged fact.
//!
//! A daemon killed by the OS, terminated by another process or lost to a power
//! cut runs none of its own shutdown code, so no amount of logging inside the
//! process can record the event. The only thing that survives is a marker left
//! on disk while running: if the next start finds one that was never closed,
//! the previous session died without an orderly shutdown, and the marker says
//! which process it was and when it was last known to be alive.

use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process,
    time::Duration,
};

use console_proto::AppPaths;
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::clock::utc_now;

/// Name of the marker file inside the runtime directory.
pub const SESSION_RECORD_FILE: &str = "session.json";
const SCHEMA_VERSION: u32 = 1;

/// How often the marker is refreshed, and therefore how precisely a crash can
/// be placed in time afterwards.
pub(crate) const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(60);

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct SessionSnapshot {
    schema_version: u32,
    pid: u32,
    daemon_version: String,
    started_at: String,
    last_seen_at: String,
    /// Absent while the session is alive; only the shutdown path fills it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    end_reason: Option<String>,
}

/// Owns this daemon's marker for the lifetime of the process.
pub(crate) struct SessionRecord {
    path: PathBuf,
    snapshot: SessionSnapshot,
    /// Keeps a broken runtime directory from filling the log once a minute.
    write_failure_reported: bool,
}

impl SessionRecord {
    /// Reports how the previous session ended, then claims the marker.
    ///
    /// Callers must already hold the single-instance lock; otherwise a losing
    /// second instance would overwrite the marker of the daemon still running.
    pub(crate) fn begin(paths: &AppPaths) -> Self {
        let path = paths.runtime_directory().join(SESSION_RECORD_FILE);
        match read_snapshot(&path) {
            Some(previous) => match unclean_exit_report(&previous) {
                Some(report) => warn!("{report}"),
                None => debug!(
                    pid = previous.pid,
                    reason = previous.end_reason.as_deref().unwrap_or("unspecified"),
                    "the previous daemon session ended cleanly"
                ),
            },
            None => debug!("no previous daemon session marker was found"),
        }

        let now = utc_now().0;
        let mut record = Self {
            path,
            snapshot: SessionSnapshot {
                schema_version: SCHEMA_VERSION,
                pid: process::id(),
                daemon_version: env!("CARGO_PKG_VERSION").to_owned(),
                started_at: now.clone(),
                last_seen_at: now,
                ended_at: None,
                end_reason: None,
            },
            write_failure_reported: false,
        };
        record.persist();
        record
    }

    /// Advances the last-known-alive time.
    pub(crate) fn heartbeat(&mut self) {
        self.snapshot.last_seen_at = utc_now().0;
        self.persist();
    }

    /// Closes the marker so the next start knows this session ended on purpose.
    pub(crate) fn end(&mut self, reason: impl Into<String>) {
        let now = utc_now().0;
        self.snapshot.last_seen_at = now.clone();
        self.snapshot.ended_at = Some(now);
        self.snapshot.end_reason = Some(reason.into());
        self.persist();
    }

    fn persist(&mut self) {
        match write_snapshot(&self.path, &self.snapshot) {
            Ok(()) => self.write_failure_reported = false,
            Err(error) if !self.write_failure_reported => {
                self.write_failure_reported = true;
                warn!(
                    %error,
                    path = %self.path.display(),
                    "the daemon session marker could not be written; an unclean exit will go unreported"
                );
            }
            Err(_) => {}
        }
    }
}

/// Describes a session that never closed its marker, or `None` when it did.
fn unclean_exit_report(previous: &SessionSnapshot) -> Option<String> {
    if previous.ended_at.is_some() {
        return None;
    }
    Some(format!(
        "the previous daemon session did not shut down cleanly: pid {}, version {}, started at {}, last seen at {}",
        previous.pid, previous.daemon_version, previous.started_at, previous.last_seen_at
    ))
}

/// Reads a marker, treating a missing or unreadable one as absent: a corrupt
/// file must never keep the daemon from starting.
fn read_snapshot(path: &Path) -> Option<SessionSnapshot> {
    let bytes = fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Writes through a temporary file so a crash mid-write cannot leave a torn
/// marker behind — the very situation the marker exists to explain.
fn write_snapshot(path: &Path, snapshot: &SessionSnapshot) -> io::Result<()> {
    let temporary_path = path.with_file_name(format!("session.{}.tmp", snapshot.pid));
    let bytes = serde_json::to_vec_pretty(snapshot).map_err(io::Error::other)?;

    let mut temporary = fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .open(&temporary_path)?;
    temporary.write_all(&bytes)?;
    temporary.write_all(b"\n")?;
    temporary.sync_all()?;
    drop(temporary);

    fs::rename(&temporary_path, path)
}

#[cfg(test)]
mod tests {
    use std::{fs, thread::sleep};

    use super::{super::tests::TemporaryDirectory, *};

    fn paths_for(directory: &TemporaryDirectory) -> AppPaths {
        let paths = AppPaths::from_root(&directory.0);
        paths.prepare().expect("directories should be created");
        paths
    }

    fn marker_of(paths: &AppPaths) -> SessionSnapshot {
        let bytes =
            fs::read(paths.runtime_directory().join(SESSION_RECORD_FILE)).expect("marker exists");
        serde_json::from_slice(&bytes).expect("marker should be valid JSON")
    }

    #[test]
    fn beginning_a_session_leaves_an_open_marker() {
        let directory = TemporaryDirectory::new();
        let paths = paths_for(&directory);

        let _record = SessionRecord::begin(&paths);

        let snapshot = marker_of(&paths);
        assert_eq!(snapshot.pid, process::id());
        assert_eq!(snapshot.schema_version, SCHEMA_VERSION);
        assert!(
            snapshot.ended_at.is_none(),
            "a live session must not look finished"
        );
    }

    #[test]
    fn ending_a_session_closes_the_marker_with_its_reason() {
        let directory = TemporaryDirectory::new();
        let paths = paths_for(&directory);

        let mut record = SessionRecord::begin(&paths);
        record.end("orderly shutdown");

        let snapshot = marker_of(&paths);
        assert!(snapshot.ended_at.is_some());
        assert_eq!(snapshot.end_reason.as_deref(), Some("orderly shutdown"));
        assert!(
            unclean_exit_report(&snapshot).is_none(),
            "a closed marker must not be reported as a crash"
        );
    }

    #[test]
    fn an_open_marker_is_reported_with_the_details_needed_to_investigate() {
        let snapshot = SessionSnapshot {
            schema_version: SCHEMA_VERSION,
            pid: 4242,
            daemon_version: "9.9.9".to_owned(),
            started_at: "2026-08-01T01:00:00Z".to_owned(),
            last_seen_at: "2026-08-01T02:34:56Z".to_owned(),
            ended_at: None,
            end_reason: None,
        };

        let report = unclean_exit_report(&snapshot).expect("an open marker must be reported");

        assert!(report.contains("4242"), "{report}");
        assert!(report.contains("9.9.9"), "{report}");
        assert!(report.contains("2026-08-01T01:00:00Z"), "{report}");
        assert!(
            report.contains("2026-08-01T02:34:56Z"),
            "the last heartbeat bounds the time of death: {report}"
        );
    }

    #[test]
    fn a_heartbeat_moves_the_last_seen_time_forward() {
        let directory = TemporaryDirectory::new();
        let paths = paths_for(&directory);

        let mut record = SessionRecord::begin(&paths);
        let started = marker_of(&paths).last_seen_at;
        sleep(Duration::from_millis(20));
        record.heartbeat();

        let beating = marker_of(&paths);
        assert!(
            beating.last_seen_at > started,
            "expected a later timestamp than {started}, got {}",
            beating.last_seen_at
        );
        assert!(
            beating.ended_at.is_none(),
            "a heartbeat must not close the session"
        );
    }

    #[test]
    fn a_corrupt_marker_is_replaced_instead_of_stopping_the_daemon() {
        let directory = TemporaryDirectory::new();
        let paths = paths_for(&directory);
        let marker = paths.runtime_directory().join(SESSION_RECORD_FILE);
        fs::write(&marker, b"{ this is not json").expect("the marker should be writable");

        let _record = SessionRecord::begin(&paths);

        assert_eq!(marker_of(&paths).pid, process::id());
    }

    #[test]
    fn the_marker_is_json_the_next_start_can_read_back() {
        let directory = TemporaryDirectory::new();
        let paths = paths_for(&directory);

        let mut record = SessionRecord::begin(&paths);
        record.heartbeat();

        let text = fs::read_to_string(paths.runtime_directory().join(SESSION_RECORD_FILE))
            .expect("marker exists");
        assert!(text.contains("\"schemaVersion\""), "{text}");
        assert!(text.contains("\"lastSeenAt\""), "{text}");
        assert!(
            !text.contains("\"endedAt\""),
            "an open session must omit the field rather than write null: {text}"
        );
        assert!(
            read_snapshot(&paths.runtime_directory().join(SESSION_RECORD_FILE)).is_some(),
            "the marker must round-trip"
        );
    }

    #[test]
    fn no_temporary_file_is_left_behind() {
        let directory = TemporaryDirectory::new();
        let paths = paths_for(&directory);

        let mut record = SessionRecord::begin(&paths);
        record.end("orderly shutdown");

        let leftovers = fs::read_dir(paths.runtime_directory())
            .expect("runtime directory should be readable")
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(".tmp"))
            .collect::<Vec<_>>();
        assert!(leftovers.is_empty(), "found {leftovers:?}");
    }
}
