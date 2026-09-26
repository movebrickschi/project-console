//! Domain data transfer objects shared by the GUI and daemon.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    CommandId, HostId, NotifyChannelId, ProcessWatchId, ProjectId, RunId, SessionId, SftpSessionId,
    SftpTransferId, ShellSessionId, SshSessionId, SubscriptionId, UtcTimestamp,
};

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
    /// Join `program` and `args` into a script for `cmd.exe /S /C` or `/bin/sh
    /// -c`. Standalone tokens that are shell operators stay unquoted so
    /// chaining works; every other argument is quoted.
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

/// How the daemon authenticates an SSH connection to a remote host.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum SshAuthMethod {
    /// Password kept in the operating system credential store.
    #[default]
    Password,
    /// Private key file on disk; its passphrase lives in the credential store.
    PrivateKey,
}

/// Which of a host's stored secrets a request is about.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum HostSecretKind {
    /// The SSH password or private-key passphrase.
    Login,
    /// The login user's sudo password.
    Sudo,
}

/// A registered remote SSH host. Secrets leave the daemon only when the
/// operator asks for one by name; the listing itself only says one is stored.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct Host {
    pub id: HostId,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth_method: SshAuthMethod,
    pub private_key_path: Option<String>,
    pub group: String,
    pub tags: Vec<String>,
    /// Whether a password or key passphrase is stored for this host.
    pub has_secret: bool,
    /// Whether a sudo password is stored. The daemon feeds it to `sudo -S`
    /// when the login user's own rights fall short — reading container names
    /// and images, restarting a container — so the operator need not be in
    /// the docker group or hold passwordless sudo.
    pub has_sudo_secret: bool,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
    pub last_connected_at: Option<UtcTimestamp>,
}

/// Lifecycle state of an interactive SSH session owned by the daemon.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum SshSessionState {
    Connecting,
    Connected,
    /// The channel ended normally (remote exit, or a requested close).
    Closed,
    /// Connecting or the established channel failed; `error` explains why.
    Failed,
}

impl SshSessionState {
    /// Returns whether the session can still carry terminal traffic.
    pub fn is_active(self) -> bool {
        matches!(self, Self::Connecting | Self::Connected)
    }
}

/// Snapshot of one daemon-owned SSH session.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SshSessionInfo {
    pub id: SshSessionId,
    pub host_id: HostId,
    pub host_name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub state: SshSessionState,
    pub started_at: UtcTimestamp,
    pub ended_at: Option<UtcTimestamp>,
    pub error: Option<String>,
    /// Sequence number of the newest terminal chunk produced so far.
    pub last_seq: u64,
}

/// One ordered slice of terminal output, base64-encoded raw bytes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SshDataChunk {
    pub session_id: SshSessionId,
    pub seq: u64,
    pub data_base64: String,
}

/// Snapshot of one daemon-owned local shell (PTY) session.
///
/// Local consoles share the SSH session lifecycle vocabulary
/// ([`SshSessionState`]): they spawn asynchronously, stay alive across GUI
/// restarts, and end through `shell.close` or a process exit.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShellSessionInfo {
    pub id: ShellSessionId,
    /// Short label for the tab, e.g. `PowerShell` or `bash`.
    /// Updated through `shell.rename` so multiple consoles can be told apart.
    pub title: String,
    /// Executable that was spawned.
    pub shell: String,
    /// Working directory of the PTY process.
    pub cwd: String,
    pub state: SshSessionState,
    pub started_at: UtcTimestamp,
    pub ended_at: Option<UtcTimestamp>,
    pub error: Option<String>,
    /// Sequence number of the newest terminal chunk produced so far.
    pub last_seq: u64,
}

/// One ordered slice of local-console output, base64-encoded raw bytes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShellDataChunk {
    pub session_id: ShellSessionId,
    pub seq: u64,
    pub data_base64: String,
}

/// Describes local-console chunks that were not delivered to a subscriber.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShellGap {
    pub session_id: ShellSessionId,
    pub first_missing_seq: u64,
    pub last_missing_seq: u64,
}

/// Describes terminal chunks that were not delivered to a subscriber.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SshGap {
    pub session_id: SshSessionId,
    pub first_missing_seq: u64,
    pub last_missing_seq: u64,
}

/// Snapshot of one daemon-owned SFTP file-manager session.
///
/// SFTP sessions share the terminal session lifecycle vocabulary
/// ([`SshSessionState`]): they connect asynchronously, stay alive across GUI
/// restarts, and end through `sftp.close` or a transport failure.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SftpSessionInfo {
    pub id: SftpSessionId,
    pub host_id: HostId,
    pub host_name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub state: SshSessionState,
    /// Absolute home directory resolved right after the connection came up;
    /// `None` until the session reaches `Connected`.
    pub home_directory: Option<String>,
    pub started_at: UtcTimestamp,
    pub ended_at: Option<UtcTimestamp>,
    pub error: Option<String>,
}

/// One remote directory entry returned by `sftp.list`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SftpEntry {
    pub name: String,
    /// Absolute POSIX path of the entry.
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified_at: Option<UtcTimestamp>,
    /// `ls -l` style permission string, e.g. `drwxr-xr-x`.
    pub permissions: String,
    /// Owner name when the server reports one, otherwise the numeric uid.
    pub owner: String,
    /// Group name when the server reports one, otherwise the numeric gid.
    pub group: String,
}

/// Direction of an SFTP file transfer.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum SftpTransferKind {
    Upload,
    Download,
    /// Local path is tar.gz'd, uploaded, then extracted on the host.
    PackUpload,
    /// Remote path is tar.gz'd, downloaded, then extracted locally.
    PackDownload,
}

/// Lifecycle state of an SFTP file transfer.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum SftpTransferState {
    Running,
    Done,
    Failed,
    Cancelled,
}

/// Progress snapshot of one daemon-side SFTP transfer. The daemon streams the
/// bytes itself; the GUI only observes progress through
/// `sftp.transfer_changed` events.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SftpTransfer {
    pub id: SftpTransferId,
    pub session_id: SftpSessionId,
    pub kind: SftpTransferKind,
    pub file_name: String,
    pub remote_path: String,
    pub local_path: String,
    pub transferred_bytes: u64,
    /// Total size when known ahead of time; `None` when the source could not
    /// be sized before the transfer started.
    pub total_bytes: Option<u64>,
    pub state: SftpTransferState,
    pub error: Option<String>,
    pub started_at: UtcTimestamp,
}

/// One filesystem on a monitored SSH host.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostDisk {
    pub path: String,
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub fstype: Option<String>,
    pub read_bytes: u64,
    pub write_bytes: u64,
    pub read_bps: u64,
    pub write_bps: u64,
}

/// One logical CPU core sampled from a monitored SSH host.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostCpuCore {
    pub index: u32,
    /// Thousandths of a percent (1234 = 1.234%).
    pub percent_milli: u32,
}

/// One network interface on a monitored SSH host, with rates computed
/// from the previous sample.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostNic {
    pub name: String,
    pub rx_bytes: u64,
    pub tx_bytes: u64,
    pub rx_bps: u64,
    pub tx_bps: u64,
}

/// Coarse family used to pick process actions and log sources.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ProcessFamily {
    Runtime,
    Container,
    Engine,
    Web,
    Data,
    Queue,
    App,
    Os,
    #[default]
    Process,
}

/// Where live logs for a remote process or container are read from.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum HostLogSource {
    File,
    Journal,
    Container,
}

/// One process sampled from a monitored SSH host.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostProcess {
    pub pid: u32,
    pub ppid: Option<u32>,
    pub user: String,
    /// Thousandths of a percent (1234 = 1.234%).
    pub cpu_percent_milli: u32,
    /// Thousandths of a percent of physical memory.
    pub mem_percent_milli: u32,
    pub rss_bytes: u64,
    pub state: String,
    /// Seconds since the process started; `None` when the host did not report it.
    pub etime_secs: Option<u64>,
    pub command: String,
    /// Stable matcher id (`java`, `nginx`, `docker`, …).
    pub kind: String,
    pub family: ProcessFamily,
    /// Short label for the type column.
    pub label: String,
    /// What an operator would call this particular process: the container's
    /// name, the systemd unit, the jar or script it runs, the pool or worker
    /// role it announces. `None` when nothing more specific than `label` is
    /// known.
    pub name: Option<String>,
    /// What actually runs, as distinct from what it is called: the jar /
    /// script / dll / module handed to a runtime, the executable itself for
    /// anything else.
    pub program: Option<String>,
    /// The container's image, as the runtime reports it. Only the runtime
    /// knows this, so it is `None` whenever `docker ps` could not be asked.
    pub image: Option<String>,
    pub container_id: Option<String>,
    pub unit: Option<String>,
}

/// systemd or container runtime facts for one inspected process.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostManagedStatus {
    /// `systemd` or `container`.
    pub kind: String,
    pub name: String,
    pub state: Option<String>,
    pub sub_state: Option<String>,
    pub restarts: Option<u32>,
    pub exit_status: Option<i32>,
    pub enabled: Option<String>,
    pub fragment_path: Option<String>,
    pub started_at: Option<String>,
    pub health: Option<String>,
}

/// Details gathered when the user opens a single process.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostProcessDetails {
    pub process: HostProcess,
    pub full_command: String,
    pub cwd: Option<String>,
    pub exe: Option<String>,
    pub env: BTreeMap<String, String>,
    pub log_paths: Vec<String>,
    pub listen_addresses: Vec<String>,
    pub image: Option<String>,
    pub threads: Option<u32>,
    pub connection_count: Option<u32>,
    pub config_paths: Vec<String>,
    pub mounts: Vec<String>,
    pub managed: Option<HostManagedStatus>,
}

/// One DingTalk robot an alert can be delivered to.
///
/// Channels are named and reusable: several watches, on any number of hosts,
/// can point at the same one, and changing its URL reaches all of them.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NotifyChannel {
    pub id: NotifyChannelId,
    pub name: String,
    pub webhook_url: String,
    /// Optional custom-robot signing secret.
    pub secret: Option<String>,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
}

/// How a persisted remote process watch identifies its target.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum ProcessWatchKind {
    Systemd,
    Container,
    Exe,
}

/// One process or service watched on a registered SSH host.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProcessWatch {
    pub id: ProcessWatchId,
    pub host_id: HostId,
    /// Where this watch's alerts go. Every watch names one explicitly.
    pub channel_id: NotifyChannelId,
    pub kind: ProcessWatchKind,
    /// Unit name, stable container name/id, or `exe` plus a discriminator.
    pub target: String,
    pub label: String,
    /// `system` or `user` when `kind` is systemd; otherwise `None`.
    pub scope: Option<String>,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
    pub last_error: Option<String>,
}

/// Details for a container that hosts one or more sampled processes.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostContainerDetails {
    pub id: String,
    pub name: Option<String>,
    /// `docker`, `podman`, or `container` when the runtime is unknown.
    pub runtime: String,
    pub image: Option<String>,
    pub status: Option<String>,
    pub created: Option<String>,
    pub cwd: Option<String>,
    pub log_path: Option<String>,
    pub listen_addresses: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub restart_count: Option<u32>,
    pub health: Option<String>,
    pub started_at: Option<String>,
    pub mounts: Vec<String>,
    /// Processes on this host whose cgroup maps to the same container id.
    pub members: Vec<HostProcess>,
}

/// A TCP/UDP socket observed on a monitored SSH host.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostConnection {
    pub protocol: String,
    pub local_address: String,
    pub remote_address: String,
    pub state: String,
    pub pid: Option<u32>,
    pub process: Option<String>,
    pub listen: bool,
}

/// Periodic system snapshot collected over a non-PTY SSH exec channel.
///
/// Percentages and load averages are stored as milli-units so the event
/// type can stay `Eq` (1234 = 1.234%, 1500 = load 1.500).
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostMonitorSnapshot {
    pub session_id: SshSessionId,
    pub host_id: HostId,
    pub collected_at: UtcTimestamp,
    /// Round-trip time of the collector exec, used as a latency proxy.
    pub sample_ms: u32,
    pub hostname: Option<String>,
    pub os: Option<String>,
    pub kernel: Option<String>,
    pub ips: Vec<String>,
    pub uptime_secs: Option<u64>,
    pub load1_milli: Option<u32>,
    pub load5_milli: Option<u32>,
    pub load15_milli: Option<u32>,
    pub timezone: Option<String>,
    pub cpu_percent_milli: Option<u32>,
    pub cpu_cores: Option<u32>,
    pub cpu_core_usage: Vec<HostCpuCore>,
    pub mem_used_bytes: Option<u64>,
    pub mem_total_bytes: Option<u64>,
    pub mem_free_bytes: Option<u64>,
    pub mem_cached_bytes: Option<u64>,
    pub swap_used_bytes: Option<u64>,
    pub swap_total_bytes: Option<u64>,
    pub disks: Vec<HostDisk>,
    pub nics: Vec<HostNic>,
    pub top_processes: Vec<HostProcess>,
    pub error: Option<String>,
}

/// A directory or file name returned by `ssh.listPaths`.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RemotePathEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
}

/// Kind of terminal history entry stored per host.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum TerminalHistoryKind {
    Command,
    Path,
}

/// One command or path the operator has used on a host.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TerminalHistoryEntry {
    pub id: String,
    pub host_id: HostId,
    pub kind: TerminalHistoryKind,
    pub value: String,
    pub used_at: UtcTimestamp,
    pub use_count: u32,
}

/// Event topics clients can subscribe to.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub enum EventTopic {
    Projects,
    Commands,
    Runs,
    Logs,
    Ssh,
    Shell,
    Sftp,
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
    #[serde(rename = "ssh.data")]
    SshData { chunk: SshDataChunk },
    #[serde(rename = "ssh.gap")]
    SshGap { gap: SshGap },
    #[serde(rename = "ssh.session_changed")]
    SshSessionChanged { session: SshSessionInfo },
    /// Boxed: the snapshot is several times the size of any other payload
    /// and would otherwise set the size of every event on the bus.
    #[serde(rename = "ssh.monitor_updated")]
    SshMonitorUpdated { snapshot: Box<HostMonitorSnapshot> },
    #[serde(rename = "shell.data")]
    ShellData { chunk: ShellDataChunk },
    #[serde(rename = "shell.gap")]
    ShellGap { gap: ShellGap },
    #[serde(rename = "shell.session_changed")]
    ShellSessionChanged { session: ShellSessionInfo },
    #[serde(rename = "sftp.session_changed")]
    SftpSessionChanged { session: SftpSessionInfo },
    #[serde(rename = "sftp.transfer_changed")]
    SftpTransferChanged { transfer: SftpTransfer },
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
    /// Local image used as the SSH terminal backdrop. `None` keeps the
    /// theme background. Older saved settings decode as `None`.
    #[serde(default)]
    pub terminal_background_path: Option<String>,
    /// 0–100 overlay strength of the backdrop image. Older saved settings
    /// decode as the built-in default rather than failing.
    #[serde(default = "default_terminal_background_opacity")]
    pub terminal_background_opacity: u8,
}

pub const DEFAULT_TERMINAL_BACKGROUND_OPACITY: u8 = 22;

const fn default_terminal_background_opacity() -> u8 {
    DEFAULT_TERMINAL_BACKGROUND_OPACITY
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
