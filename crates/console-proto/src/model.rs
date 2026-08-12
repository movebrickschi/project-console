//! Domain data transfer objects shared by the GUI and daemon.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{CommandId, ProjectId, RunId, SessionId, SubscriptionId, UtcTimestamp};

/// Git metadata discovered for a project directory.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GitInfo {
    pub is_repository: bool,
    pub branch: Option<String>,
    pub remote_url: Option<String>,
}

/// A registered local development project.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: ProjectId,
    pub name: String,
    pub root_path: String,
    pub description: String,
    pub tags: Vec<String>,
    pub archived: bool,
    /// Pinned projects lead every list regardless of the requested sort.
    pub pinned: bool,
    pub git: Option<GitInfo>,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
}

/// Controls which archived projects are returned.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ProjectArchiveFilter {
    #[default]
    Active,
    Archived,
    All,
}

/// Supported project list sort keys.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ProjectSort {
    #[default]
    Name,
    CreatedAt,
    UpdatedAt,
}

/// How a command is invoked by the daemon.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ExecutionMode {
    #[default]
    Direct,
    Shell,
}

/// Automatic restart behavior after a child process exits.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum RestartPolicy {
    #[default]
    Never,
    OnFailure,
    Always,
}

/// A command definition belonging to a project.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    pub id: CommandId,
    pub project_id: ProjectId,
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    pub execution_mode: ExecutionMode,
    pub autostart: bool,
    pub restart_policy: RestartPolicy,
    pub stop_timeout_ms: u32,
    pub sort_order: i32,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
}

/// Lifecycle state of a managed process run.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum RunState {
    Starting,
    Running,
    Stopping,
    Exited,
    Failed,
    Restarting,
}

impl RunState {
    /// Returns whether the run can still own a live OS process.
    pub fn is_active(self) -> bool {
        matches!(
            self,
            Self::Starting | Self::Running | Self::Stopping | Self::Restarting
        )
    }
}

/// One command execution and its latest authoritative state.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: RunId,
    pub command_id: CommandId,
    pub pid: Option<u32>,
    pub state: RunState,
    pub started_at: UtcTimestamp,
    pub ended_at: Option<UtcTimestamp>,
    pub exit_code: Option<i32>,
    pub termination_reason: Option<String>,
    pub restart_attempt: u32,
}

/// Origin stream for a captured log entry.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum LogStream {
    Stdout,
    Stderr,
    System,
}

/// A single ordered log record.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LogEntry {
    pub run_id: RunId,
    pub seq: u64,
    pub occurred_at: UtcTimestamp,
    pub stream: LogStream,
    pub text: String,
}

/// A contiguous batch of log records sent in an event.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LogBatch {
    pub run_id: RunId,
    pub entries: Vec<LogEntry>,
}

/// Describes a sequence range that was not delivered to a subscriber.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LogGap {
    pub run_id: RunId,
    pub first_missing_seq: u64,
    pub last_missing_seq: u64,
}

/// Event topics clients can subscribe to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum EventTopic {
    Projects,
    Commands,
    Runs,
    Logs,
    Daemon,
}

/// Current health reported by the daemon.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum DaemonHealthState {
    Starting,
    Ready,
    Degraded,
    Stopping,
}

/// Daemon health event payload.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DaemonHealth {
    pub state: DaemonHealthState,
    pub message: Option<String>,
}

/// A strongly typed domain event carried by a server notification.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(tag = "type", content = "payload", rename_all_fields = "camelCase")]
pub enum DomainEvent {
    #[serde(rename = "project.created")]
    ProjectCreated { project: Project },
    #[serde(rename = "project.updated")]
    ProjectUpdated { project: Project },
    #[serde(rename = "project.archived")]
    ProjectArchived { project_id: ProjectId },
    #[serde(rename = "project.restored")]
    ProjectRestored { project_id: ProjectId },
    #[serde(rename = "project.deleted")]
    ProjectDeleted { project_id: ProjectId },
    #[serde(rename = "command.created")]
    CommandCreated { command: Command },
    #[serde(rename = "command.updated")]
    CommandUpdated { command: Command },
    #[serde(rename = "command.deleted")]
    CommandDeleted {
        project_id: ProjectId,
        command_id: CommandId,
    },
    #[serde(rename = "command.reordered")]
    CommandReordered {
        project_id: ProjectId,
        command_ids: Vec<CommandId>,
    },
    #[serde(rename = "run.status_changed")]
    RunStatusChanged { run: Run },
    #[serde(rename = "log.appended")]
    LogAppended { batch: LogBatch },
    #[serde(rename = "log.gap")]
    LogGap { gap: LogGap },
    #[serde(rename = "daemon.health")]
    DaemonHealth { health: DaemonHealth },
    /// Emitted when a subscriber fell behind and must reload authoritative snapshots.
    #[serde(rename = "events.dropped")]
    EventsDropped { count: u32 },
}

/// Notification body delivered through the `event` JSON-RPC method.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct EventNotification {
    pub subscription_id: SubscriptionId,
    pub topic: String,
    pub occurred_at: UtcTimestamp,
    #[serde(flatten)]
    pub event: DomainEvent,
}

/// User-selectable interface theme.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ThemePreference {
    #[default]
    System,
    Light,
    Dark,
}

/// Disk retention limits for daemon-managed logs.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct LogRetentionSettings {
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
    pub max_files_per_command: u32,
}

/// Run history kept per command before old finished runs are pruned.
pub const DEFAULT_MAX_RUNS_PER_COMMAND: u32 = 200;

const fn default_max_runs_per_command() -> u32 {
    DEFAULT_MAX_RUNS_PER_COMMAND
}

/// Persisted application settings owned by the daemon.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub theme: ThemePreference,
    pub log_retention: LogRetentionSettings,
    /// Finished runs kept per command; settings saved before this field
    /// existed fall back to the default instead of failing to decode.
    #[serde(default = "default_max_runs_per_command")]
    pub max_runs_per_command: u32,
    pub default_stop_timeout_ms: u32,
    pub launch_daemon_at_login: bool,
}

/// Static and runtime daemon diagnostics safe to show in the GUI.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DaemonInfo {
    pub daemon_version: String,
    pub protocol_version: u32,
    pub pid: u32,
    pub started_at: UtcTimestamp,
    pub uptime_ms: u64,
    pub database_path: String,
    pub log_directory: String,
}

/// Lifecycle of the GUI process connection to the daemon.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ConnectionState {
    /// The first connection attempt is still running.
    #[default]
    Connecting,
    /// An authenticated session is available.
    Connected,
    /// A previously working connection is being re-established.
    Reconnecting,
    /// No daemon can be reached; the message explains why.
    Unavailable,
}

/// Connection status projected into the WebView. Never carries the session token.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ConnectionStatus {
    pub state: ConnectionState,
    pub attempt: u32,
    pub protocol_version: Option<u32>,
    pub daemon_version: Option<String>,
    pub session_id: Option<SessionId>,
    pub daemon_pid: Option<u32>,
    /// Set when the daemon speaks a protocol this build cannot use.
    pub incompatible: bool,
    pub message: Option<String>,
}

/// Private daemon discovery record read by native clients.
///
/// The bearer token must never be forwarded into the WebView or diagnostics.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub schema_version: u32,
    pub protocol_version: u32,
    pub pid: u32,
    pub endpoint: String,
    pub token: String,
    pub started_at: UtcTimestamp,
}
