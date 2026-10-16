//! RPC method names and typed parameter/result DTOs.

use std::{collections::BTreeMap, fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    Command, CommandId, DaemonInfo, EventTopic, ExecutionMode, Host, HostConnection,
    HostContainerDetails, HostId, HostLogSource, HostMonitorSnapshot, HostProcess,
    HostProcessDetails, HostSecretKind, LogEntry, LogGap, NotifyChannel, NotifyChannelId,
    ProcessWatch, ProcessWatchId, Project, ProjectArchiveFilter, ProjectId, ProjectSort,
    RemotePathEntry, RestartPolicy, Run, RunId, SessionId, Settings, SftpEntry, SftpSessionId,
    SftpSessionInfo, SftpTransfer, SftpTransferId, ShellDataChunk, ShellSessionId, ShellSessionInfo, SshAuthMethod,
    SshDataChunk, SshSessionId, SshSessionInfo, SubscriptionId, TerminalHistoryEntry,
    TerminalHistoryKind, UtcTimestamp,
};

/// Every RPC method supported by protocol version 1.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
pub enum RpcMethod {
    #[serde(rename = "system.hello")]
    SystemHello,
    #[serde(rename = "system.ping")]
    SystemPing,
    #[serde(rename = "system.info")]
    SystemInfo,
    #[serde(rename = "system.shutdown")]
    SystemShutdown,
    /// Host-only: push dialog-approved local paths into the daemon allowlist.
    #[serde(rename = "system.grantLocalPaths")]
    SystemGrantLocalPaths,
    #[serde(rename = "projects.list")]
    ProjectsList,
    #[serde(rename = "projects.get")]
    ProjectsGet,
    #[serde(rename = "projects.create")]
    ProjectsCreate,
    #[serde(rename = "projects.update")]
    ProjectsUpdate,
    #[serde(rename = "projects.archive")]
    ProjectsArchive,
    #[serde(rename = "projects.restore")]
    ProjectsRestore,
    #[serde(rename = "projects.setPinned")]
    ProjectsSetPinned,
    #[serde(rename = "projects.delete")]
    ProjectsDelete,
    #[serde(rename = "commands.list")]
    CommandsList,
    #[serde(rename = "commands.get")]
    CommandsGet,
    #[serde(rename = "commands.create")]
    CommandsCreate,
    #[serde(rename = "commands.update")]
    CommandsUpdate,
    #[serde(rename = "commands.delete")]
    CommandsDelete,
    #[serde(rename = "commands.reorder")]
    CommandsReorder,
    #[serde(rename = "commands.detect")]
    CommandsDetect,
    #[serde(rename = "runs.list")]
    RunsList,
    #[serde(rename = "runs.get")]
    RunsGet,
    #[serde(rename = "runs.start")]
    RunsStart,
    #[serde(rename = "runs.stop")]
    RunsStop,
    #[serde(rename = "runs.restart")]
    RunsRestart,
    #[serde(rename = "logs.tail")]
    LogsTail,
    #[serde(rename = "hosts.list")]
    HostsList,
    #[serde(rename = "hosts.create")]
    HostsCreate,
    #[serde(rename = "hosts.update")]
    HostsUpdate,
    #[serde(rename = "hosts.delete")]
    HostsDelete,
    #[serde(rename = "hosts.forgetKey")]
    HostsForgetKey,
    #[serde(rename = "hosts.revealSecret")]
    HostsRevealSecret,
    #[serde(rename = "ssh.open")]
    SshOpen,
    #[serde(rename = "ssh.write")]
    SshWrite,
    #[serde(rename = "ssh.resize")]
    SshResize,
    #[serde(rename = "ssh.close")]
    SshClose,
    #[serde(rename = "ssh.list")]
    SshList,
    #[serde(rename = "ssh.attach")]
    SshAttach,
    #[serde(rename = "ssh.monitor")]
    SshMonitor,
    #[serde(rename = "ssh.processes")]
    SshProcesses,
    #[serde(rename = "ssh.connections")]
    SshConnections,
    #[serde(rename = "ssh.killProcess")]
    SshKillProcess,
    #[serde(rename = "ssh.processInspect")]
    SshProcessInspect,
    #[serde(rename = "ssh.processRestart")]
    SshProcessRestart,
    #[serde(rename = "ssh.containerInspect")]
    SshContainerInspect,
    #[serde(rename = "ssh.containerRestart")]
    SshContainerRestart,
    #[serde(rename = "ssh.processStop")]
    SshProcessStop,
    #[serde(rename = "ssh.processReload")]
    SshProcessReload,
    #[serde(rename = "ssh.containerStop")]
    SshContainerStop,
    #[serde(rename = "ssh.tailLog")]
    SshTailLog,
    #[serde(rename = "ssh.listPaths")]
    SshListPaths,
    #[serde(rename = "ssh.historyList")]
    SshHistoryList,
    #[serde(rename = "ssh.historyRecord")]
    SshHistoryRecord,
    #[serde(rename = "ssh.historyClear")]
    SshHistoryClear,
    #[serde(rename = "ssh.watchProcess")]
    SshWatchProcess,
    #[serde(rename = "ssh.unwatchProcess")]
    SshUnwatchProcess,
    #[serde(rename = "ssh.listProcessWatches")]
    SshListProcessWatches,
    #[serde(rename = "notify.listChannels")]
    NotifyListChannels,
    #[serde(rename = "notify.createChannel")]
    NotifyCreateChannel,
    #[serde(rename = "notify.updateChannel")]
    NotifyUpdateChannel,
    #[serde(rename = "notify.deleteChannel")]
    NotifyDeleteChannel,
    #[serde(rename = "shell.open")]
    ShellOpen,
    #[serde(rename = "shell.write")]
    ShellWrite,
    #[serde(rename = "shell.resize")]
    ShellResize,
    #[serde(rename = "shell.close")]
    ShellClose,
    #[serde(rename = "shell.list")]
    ShellList,
    #[serde(rename = "shell.attach")]
    ShellAttach,
    #[serde(rename = "shell.rename")]
    ShellRename,
    #[serde(rename = "sftp.open")]
    SftpOpen,
    #[serde(rename = "sftp.sessions")]
    SftpSessions,
    #[serde(rename = "sftp.list")]
    SftpList,
    #[serde(rename = "sftp.realpath")]
    SftpRealpath,
    #[serde(rename = "sftp.read")]
    SftpRead,
    #[serde(rename = "sftp.write")]
    SftpWrite,
    #[serde(rename = "sftp.upload")]
    SftpUpload,
    #[serde(rename = "sftp.download")]
    SftpDownload,
    #[serde(rename = "sftp.packUpload")]
    SftpPackUpload,
    #[serde(rename = "sftp.packDownload")]
    SftpPackDownload,
    #[serde(rename = "sftp.delete")]
    SftpDelete,
    #[serde(rename = "sftp.create")]
    SftpCreate,
    #[serde(rename = "sftp.rename")]
    SftpRename,
    #[serde(rename = "sftp.chmod")]
    SftpChmod,
    #[serde(rename = "sftp.quickDelete")]
    SftpQuickDelete,
    #[serde(rename = "sftp.cancelTransfer")]
    SftpCancelTransfer,
    #[serde(rename = "sftp.close")]
    SftpClose,
    #[serde(rename = "events.subscribe")]
    EventsSubscribe,
    #[serde(rename = "events.unsubscribe")]
    EventsUnsubscribe,
    #[serde(rename = "settings.get")]
    SettingsGet,
    #[serde(rename = "settings.update")]
    SettingsUpdate,
}

impl RpcMethod {
    pub const ALL: [Self; 89] = [
        Self::SystemHello,
        Self::SystemPing,
        Self::SystemInfo,
        Self::SystemShutdown,
        Self::SystemGrantLocalPaths,
        Self::ProjectsList,
        Self::ProjectsGet,
        Self::ProjectsCreate,
        Self::ProjectsUpdate,
        Self::ProjectsArchive,
        Self::ProjectsRestore,
        Self::ProjectsSetPinned,
        Self::ProjectsDelete,
        Self::CommandsList,
        Self::CommandsGet,
        Self::CommandsCreate,
        Self::CommandsUpdate,
        Self::CommandsDelete,
        Self::CommandsReorder,
        Self::CommandsDetect,
        Self::RunsList,
        Self::RunsGet,
        Self::RunsStart,
        Self::RunsStop,
        Self::RunsRestart,
        Self::LogsTail,
        Self::HostsList,
        Self::HostsCreate,
        Self::HostsUpdate,
        Self::HostsDelete,
        Self::HostsForgetKey,
        Self::HostsRevealSecret,
        Self::SshOpen,
        Self::SshWrite,
        Self::SshResize,
        Self::SshClose,
        Self::SshList,
        Self::SshAttach,
        Self::SshMonitor,
        Self::SshProcesses,
        Self::SshConnections,
        Self::SshKillProcess,
        Self::SshProcessInspect,
        Self::SshProcessRestart,
        Self::SshContainerInspect,
        Self::SshContainerRestart,
        Self::SshProcessStop,
        Self::SshProcessReload,
        Self::SshContainerStop,
        Self::SshTailLog,
        Self::SshListPaths,
        Self::SshHistoryList,
        Self::SshHistoryRecord,
        Self::SshHistoryClear,
        Self::SshWatchProcess,
        Self::SshUnwatchProcess,
        Self::SshListProcessWatches,
        Self::NotifyListChannels,
        Self::NotifyCreateChannel,
        Self::NotifyUpdateChannel,
        Self::NotifyDeleteChannel,
        Self::ShellOpen,
        Self::ShellWrite,
        Self::ShellResize,
        Self::ShellClose,
        Self::ShellList,
        Self::ShellAttach,
        Self::ShellRename,
        Self::SftpOpen,
        Self::SftpSessions,
        Self::SftpList,
        Self::SftpRealpath,
        Self::SftpRead,
        Self::SftpWrite,
        Self::SftpUpload,
        Self::SftpDownload,
        Self::SftpPackUpload,
        Self::SftpPackDownload,
        Self::SftpDelete,
        Self::SftpCreate,
        Self::SftpRename,
        Self::SftpChmod,
        Self::SftpQuickDelete,
        Self::SftpCancelTransfer,
        Self::SftpClose,
        Self::EventsSubscribe,
        Self::EventsUnsubscribe,
        Self::SettingsGet,
        Self::SettingsUpdate,
    ];

    /// Returns the stable method string used on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SystemHello => "system.hello",
            Self::SystemPing => "system.ping",
            Self::SystemInfo => "system.info",
            Self::SystemShutdown => "system.shutdown",
            Self::SystemGrantLocalPaths => "system.grantLocalPaths",
            Self::ProjectsList => "projects.list",
            Self::ProjectsGet => "projects.get",
            Self::ProjectsCreate => "projects.create",
            Self::ProjectsUpdate => "projects.update",
            Self::ProjectsArchive => "projects.archive",
            Self::ProjectsRestore => "projects.restore",
            Self::ProjectsSetPinned => "projects.setPinned",
            Self::ProjectsDelete => "projects.delete",
            Self::CommandsList => "commands.list",
            Self::CommandsGet => "commands.get",
            Self::CommandsCreate => "commands.create",
            Self::CommandsUpdate => "commands.update",
            Self::CommandsDelete => "commands.delete",
            Self::CommandsReorder => "commands.reorder",
            Self::CommandsDetect => "commands.detect",
            Self::RunsList => "runs.list",
            Self::RunsGet => "runs.get",
            Self::RunsStart => "runs.start",
            Self::RunsStop => "runs.stop",
            Self::RunsRestart => "runs.restart",
            Self::LogsTail => "logs.tail",
            Self::HostsList => "hosts.list",
            Self::HostsCreate => "hosts.create",
            Self::HostsUpdate => "hosts.update",
            Self::HostsDelete => "hosts.delete",
            Self::HostsForgetKey => "hosts.forgetKey",
            Self::HostsRevealSecret => "hosts.revealSecret",
            Self::SshOpen => "ssh.open",
            Self::SshWrite => "ssh.write",
            Self::SshResize => "ssh.resize",
            Self::SshClose => "ssh.close",
            Self::SshList => "ssh.list",
            Self::SshAttach => "ssh.attach",
            Self::SshMonitor => "ssh.monitor",
            Self::SshProcesses => "ssh.processes",
            Self::SshConnections => "ssh.connections",
            Self::SshKillProcess => "ssh.killProcess",
            Self::SshProcessInspect => "ssh.processInspect",
            Self::SshProcessRestart => "ssh.processRestart",
            Self::SshContainerInspect => "ssh.containerInspect",
            Self::SshContainerRestart => "ssh.containerRestart",
            Self::SshProcessStop => "ssh.processStop",
            Self::SshProcessReload => "ssh.processReload",
            Self::SshContainerStop => "ssh.containerStop",
            Self::SshTailLog => "ssh.tailLog",
            Self::SshListPaths => "ssh.listPaths",
            Self::SshHistoryList => "ssh.historyList",
            Self::SshHistoryRecord => "ssh.historyRecord",
            Self::SshHistoryClear => "ssh.historyClear",
            Self::SshWatchProcess => "ssh.watchProcess",
            Self::SshUnwatchProcess => "ssh.unwatchProcess",
            Self::SshListProcessWatches => "ssh.listProcessWatches",
            Self::NotifyListChannels => "notify.listChannels",
            Self::NotifyCreateChannel => "notify.createChannel",
            Self::NotifyUpdateChannel => "notify.updateChannel",
            Self::NotifyDeleteChannel => "notify.deleteChannel",
            Self::ShellOpen => "shell.open",
            Self::ShellWrite => "shell.write",
            Self::ShellResize => "shell.resize",
            Self::ShellClose => "shell.close",
            Self::ShellList => "shell.list",
            Self::ShellAttach => "shell.attach",
            Self::ShellRename => "shell.rename",
            Self::SftpOpen => "sftp.open",
            Self::SftpSessions => "sftp.sessions",
            Self::SftpList => "sftp.list",
            Self::SftpRealpath => "sftp.realpath",
            Self::SftpRead => "sftp.read",
            Self::SftpWrite => "sftp.write",
            Self::SftpUpload => "sftp.upload",
            Self::SftpDownload => "sftp.download",
            Self::SftpPackUpload => "sftp.packUpload",
            Self::SftpPackDownload => "sftp.packDownload",
            Self::SftpDelete => "sftp.delete",
            Self::SftpCreate => "sftp.create",
            Self::SftpRename => "sftp.rename",
            Self::SftpChmod => "sftp.chmod",
            Self::SftpQuickDelete => "sftp.quickDelete",
            Self::SftpCancelTransfer => "sftp.cancelTransfer",
            Self::SftpClose => "sftp.close",
            Self::EventsSubscribe => "events.subscribe",
            Self::EventsUnsubscribe => "events.unsubscribe",
            Self::SettingsGet => "settings.get",
            Self::SettingsUpdate => "settings.update",
        }
    }
}

impl fmt::Display for RpcMethod {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Returned when an unknown method string is parsed.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("unknown RPC method: {0}")]
pub struct UnknownRpcMethod(pub String);

impl FromStr for RpcMethod {
    type Err = UnknownRpcMethod;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::ALL
            .into_iter()
            .find(|method| method.as_str() == value)
            .ok_or_else(|| UnknownRpcMethod(value.to_owned()))
    }
}

/// Parameters for methods that accept an empty object.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
pub struct EmptyParams {}

/// Generic acknowledgement result.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AckResult {
    pub accepted: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HelloParams {
    pub protocol_version: u32,
    pub client_version: String,
    pub token: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HelloResult {
    pub protocol_version: u32,
    pub daemon_version: String,
    pub session_id: SessionId,
    pub capabilities: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PingResult {
    pub server_time: UtcTimestamp,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfoResult {
    pub info: DaemonInfo,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShutdownParams {
    pub force: bool,
}


#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GrantLocalPathsParams {
    /// Exact file paths the desktop host approved for local transfer.
    #[serde(default)]
    pub files: Vec<String>,
    /// Directory prefixes; any path under these is allowed for transfer.
    #[serde(default)]
    pub dirs: Vec<String>,
    /// Exact files the host approved as a download target. A download
    /// overwrites its local path, so a read grant (a file inside a picked
    /// folder) is not enough for it. Older hosts omit this field.
    #[serde(default)]
    pub writable_files: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GrantLocalPathsResult {
    /// Normalized file paths retained by the daemon for this process.
    pub files: Vec<String>,
    /// Normalized directory prefixes retained by the daemon for this process.
    pub dirs: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListProjectsParams {
    pub query: Option<String>,
    pub tags: Vec<String>,
    pub archived: ProjectArchiveFilter,
    pub sort: ProjectSort,
    pub descending: bool,
    pub offset: u32,
    pub limit: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListProjectsResult {
    pub items: Vec<Project>,
    pub total: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GetProjectParams {
    pub project_id: ProjectId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProjectResult {
    pub project: Project,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CreateProjectParams {
    pub name: String,
    pub root_path: String,
    pub description: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProjectParams {
    pub project_id: ProjectId,
    pub name: String,
    pub root_path: String,
    pub description: String,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveProjectParams {
    pub project_id: ProjectId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SetProjectPinnedParams {
    pub project_id: ProjectId,
    pub pinned: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeleteProjectParams {
    pub project_id: ProjectId,
    pub permanent: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeleteResult {
    pub deleted: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListCommandsParams {
    pub project_id: ProjectId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListCommandsResult {
    pub items: Vec<Command>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GetCommandParams {
    pub command_id: CommandId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CommandResult {
    pub command: Command,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CreateCommandParams {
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
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UpdateCommandParams {
    pub command_id: CommandId,
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: Option<String>,
    pub env: BTreeMap<String, String>,
    pub execution_mode: ExecutionMode,
    pub autostart: bool,
    pub restart_policy: RestartPolicy,
    pub stop_timeout_ms: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeleteCommandParams {
    pub command_id: CommandId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ReorderCommandsParams {
    pub project_id: ProjectId,
    pub command_ids: Vec<CommandId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DetectCommandsParams {
    pub project_id: ProjectId,
}

/// Which of the project's own manifests a suggestion was read out of.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "kebab-case")]
pub enum DetectedCommandSource {
    PackageJson,
    CargoToml,
}

/// A command the project already describes, offered as a starting point.
///
/// It is a draft rather than a command: nothing is stored until the operator
/// saves it, so the fields mirror what the form would have been filled with.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DetectedCommand {
    pub name: String,
    pub program: String,
    pub args: Vec<String>,
    pub source: DetectedCommandSource,
    /// What the manifest actually says, so the operator can tell two
    /// similarly named scripts apart before picking one.
    pub detail: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DetectCommandsResult {
    pub items: Vec<DetectedCommand>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListRunsParams {
    pub project_id: Option<ProjectId>,
    pub command_id: Option<CommandId>,
    pub active_only: bool,
    pub limit: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListRunsResult {
    pub items: Vec<Run>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GetRunParams {
    pub run_id: RunId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RunResult {
    pub run: Run,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StartRunParams {
    pub command_id: CommandId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct StopRunParams {
    pub run_id: RunId,
    pub force: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RestartRunParams {
    pub command_id: CommandId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TailLogsParams {
    pub run_id: RunId,
    pub after_seq: Option<u64>,
    pub limit: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TailLogsResult {
    pub entries: Vec<LogEntry>,
    pub first_seq: Option<u64>,
    pub last_seq: Option<u64>,
    pub gap: Option<LogGap>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeParams {
    pub topics: Vec<EventTopic>,
    pub run_ids: Vec<RunId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SubscribeResult {
    pub subscription_id: SubscriptionId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UnsubscribeParams {
    pub subscription_id: SubscriptionId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SettingsResult {
    pub settings: Settings,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSettingsParams {
    pub settings: Settings,
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListHostsParams {
    pub query: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListHostsResult {
    pub items: Vec<Host>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CreateHostParams {
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth_method: SshAuthMethod,
    pub private_key_path: Option<String>,
    pub group: String,
    pub tags: Vec<String>,
    /// Password or key passphrase, stored in the OS credential store and
    /// never readable back through the protocol.
    pub secret: Option<String>,
    /// The login user's sudo password, kept the same way. Optional: hosts
    /// where the login user is root or already holds the needed rights have
    /// no use for it.
    #[serde(default)]
    pub sudo_secret: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UpdateHostParams {
    pub host_id: HostId,
    pub name: String,
    pub address: String,
    pub port: u16,
    pub username: String,
    pub auth_method: SshAuthMethod,
    pub private_key_path: Option<String>,
    pub group: String,
    pub tags: Vec<String>,
    /// `None` keeps the stored secret; `Some` replaces it.
    pub secret: Option<String>,
    /// Removes the stored secret. Wins over `secret`.
    pub clear_secret: bool,
    /// `None` keeps the stored sudo password; `Some` replaces it.
    #[serde(default)]
    pub sudo_secret: Option<String>,
    /// Removes the stored sudo password. Wins over `sudo_secret`.
    #[serde(default)]
    pub clear_sudo_secret: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostResult {
    pub host: Host,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeleteHostParams {
    pub host_id: HostId,
}

/// Drops the trust-on-first-use key recorded for a host's endpoint.
///
/// Needed after a server is rebuilt or its host key is rotated: the connection
/// is refused until the recorded fingerprint is retired, and doing that by hand
/// would mean editing the daemon's database.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ForgetHostKeyParams {
    pub host_id: HostId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ForgetHostKeyResult {
    /// False when nothing was recorded for the endpoint in the first place.
    pub forgotten: bool,
}

/// Reads back one stored host secret in the clear.
///
/// The operator typed the password into this machine in the first place and
/// can read it out of the OS credential store by hand; refusing to show it
/// only costs them the password when they need it to log in some other way.
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RevealHostSecretParams {
    pub host_id: HostId,
    pub kind: HostSecretKind,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RevealHostSecretResult {
    /// `None` when nothing is stored for that host and kind.
    pub secret: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OpenSshSessionParams {
    pub host_id: HostId,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SshSessionResult {
    pub session: SshSessionInfo,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WriteSshSessionParams {
    pub session_id: SshSessionId,
    pub data_base64: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ResizeSshSessionParams {
    pub session_id: SshSessionId,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CloseSshSessionParams {
    pub session_id: SshSessionId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListSshSessionsResult {
    pub items: Vec<SshSessionInfo>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AttachSshSessionParams {
    pub session_id: SshSessionId,
    /// Replay starts after this sequence number; `None` replays from the
    /// oldest retained chunk.
    pub after_seq: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AttachSshSessionResult {
    pub session: SshSessionInfo,
    pub chunks: Vec<SshDataChunk>,
    /// Oldest sequence number still retained in the scrollback buffer.
    pub first_available_seq: Option<u64>,
    /// True when the reply was size-limited; call again with the last
    /// returned sequence number to continue.
    pub more: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OpenShellSessionParams {
    pub cols: u16,
    pub rows: u16,
    /// Working directory for the PTY process; `None` uses the user profile.
    pub cwd: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ShellSessionResult {
    pub session: ShellSessionInfo,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WriteShellSessionParams {
    pub session_id: ShellSessionId,
    pub data_base64: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ResizeShellSessionParams {
    pub session_id: ShellSessionId,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CloseShellSessionParams {
    pub session_id: ShellSessionId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListShellSessionsResult {
    pub items: Vec<ShellSessionInfo>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AttachShellSessionParams {
    pub session_id: ShellSessionId,
    /// Replay starts after this sequence number; `None` replays from the
    /// oldest retained chunk.
    pub after_seq: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct AttachShellSessionResult {
    pub session: ShellSessionInfo,
    pub chunks: Vec<ShellDataChunk>,
    /// Oldest sequence number still retained in the scrollback buffer.
    pub first_available_seq: Option<u64>,
    /// True when the reply was size-limited; call again with the last
    /// returned sequence number to continue.
    pub more: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RenameShellSessionParams {
    pub session_id: ShellSessionId,
    /// Display title for the tab. Trimmed; must be 1..=64 characters.
    pub title: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct OpenSftpSessionParams {
    pub host_id: HostId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SftpSessionResult {
    pub session: SftpSessionInfo,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListSftpSessionsResult {
    pub items: Vec<SftpSessionInfo>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListSftpDirectoryParams {
    pub session_id: SftpSessionId,
    /// Absolute, `~`-prefixed or relative POSIX path; the daemon resolves it
    /// before listing and echoes the canonical form back.
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListSftpDirectoryResult {
    /// Canonical absolute path that was actually listed.
    pub path: String,
    pub entries: Vec<SftpEntry>,
    /// Entries left out so the reply fits one IPC frame. Directories sort
    /// first, so the omitted ones are the last files by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub omitted: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RealpathSftpParams {
    pub session_id: SftpSessionId,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RealpathSftpResult {
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ReadSftpFileParams {
    pub session_id: SftpSessionId,
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ReadSftpFileResult {
    /// Raw file bytes; the edit size cap keeps this within the frame limit.
    pub content_base64: String,
    pub size: u64,
    pub modified_at: Option<UtcTimestamp>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WriteSftpFileParams {
    pub session_id: SftpSessionId,
    pub path: String,
    pub content_base64: String,
    /// The mtime the editor saw when it last read or wrote the file. When set,
    /// the daemon refuses the write with `Conflict` if the file on the host has
    /// changed since, instead of silently overwriting someone else's edit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub expected_modified_at: Option<UtcTimestamp>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WriteSftpFileResult {
    pub size: u64,
    /// The mtime after the write, to hand back as `expected_modified_at` next time.
    pub modified_at: Option<UtcTimestamp>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UploadSftpFileParams {
    pub session_id: SftpSessionId,
    /// Local file path in the daemon host's native form (Windows or POSIX).
    pub local_path: String,
    /// Remote POSIX path the file is written to.
    pub remote_path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DownloadSftpFileParams {
    pub session_id: SftpSessionId,
    /// Remote POSIX path of the file to fetch.
    pub remote_path: String,
    /// Local destination path in the daemon host's native form.
    pub local_path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct SftpTransferResult {
    pub transfer: SftpTransfer,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeleteSftpEntryParams {
    pub session_id: SftpSessionId,
    /// File or directory to remove; directories are removed recursively.
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CreateSftpEntryParams {
    pub session_id: SftpSessionId,
    /// Directory the new entry is created in (absolute, `~`, or relative).
    pub directory: String,
    /// Single path segment; `/` and `..` are rejected.
    pub name: String,
    pub is_dir: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RenameSftpParams {
    pub session_id: SftpSessionId,
    /// Existing file or directory to rename.
    pub path: String,
    /// New name in the same directory; `/` and `..` are rejected.
    pub new_name: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ChmodSftpParams {
    pub session_id: SftpSessionId,
    pub path: String,
    /// Unix permission bits (`0o644`, `0o755`, …). Type bits are not included.
    pub mode: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CancelSftpTransferParams {
    pub transfer_id: SftpTransferId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CloseSftpSessionParams {
    pub session_id: SftpSessionId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct GetHostMonitorParams {
    pub session_id: SshSessionId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostMonitorResult {
    pub snapshot: Option<HostMonitorSnapshot>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListHostProcessesParams {
    pub session_id: SshSessionId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListHostProcessesResult {
    pub items: Vec<HostProcess>,
    /// Why container names and images are missing from `items`, when a
    /// container runtime is installed but would not answer the login user.
    /// Without this the blank column looks like a bug rather than a
    /// permission to grant.
    pub runtime_notice: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListHostConnectionsParams {
    pub session_id: SshSessionId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListHostConnectionsResult {
    pub items: Vec<HostConnection>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct KillHostProcessParams {
    pub session_id: SshSessionId,
    pub pid: u32,
    /// `TERM` or `KILL`. `None` sends `TERM`.
    pub signal: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InspectHostProcessParams {
    pub session_id: SshSessionId,
    pub pid: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostProcessDetailsResult {
    pub details: HostProcessDetails,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct InspectHostContainerParams {
    pub session_id: SshSessionId,
    pub container_id: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct HostContainerDetailsResult {
    pub details: HostContainerDetails,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TailHostLogParams {
    pub session_id: SshSessionId,
    pub source: HostLogSource,
    /// File path, systemd unit, or container id depending on `source`.
    pub target: String,
    /// Last N lines to return. `0` uses the daemon default.
    pub lines: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TailHostLogResult {
    pub text: String,
    pub source: HostLogSource,
    pub target: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListHostPathsParams {
    pub session_id: SshSessionId,
    /// Absolute, `~`-prefixed or relative POSIX path.
    pub path: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListHostPathsResult {
    pub path: String,
    pub entries: Vec<RemotePathEntry>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListTerminalHistoryParams {
    pub host_id: HostId,
    pub kind: Option<TerminalHistoryKind>,
    pub query: Option<String>,
    pub limit: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListTerminalHistoryResult {
    pub items: Vec<TerminalHistoryEntry>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct RecordTerminalHistoryParams {
    pub host_id: HostId,
    pub kind: TerminalHistoryKind,
    pub value: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct TerminalHistoryResult {
    pub entry: TerminalHistoryEntry,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ClearTerminalHistoryParams {
    pub host_id: HostId,
    pub kind: Option<TerminalHistoryKind>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackUploadSftpParams {
    pub session_id: SftpSessionId,
    /// Local file or directory in the daemon host's native form.
    pub local_path: String,
    /// Remote directory the archive is extracted into.
    pub remote_dir: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct PackDownloadSftpParams {
    pub session_id: SftpSessionId,
    /// Remote file or directory to archive.
    pub remote_path: String,
    /// Local directory the archive is extracted into.
    pub local_dir: String,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct WatchHostProcessParams {
    pub session_id: SshSessionId,
    pub pid: u32,
    /// Which notification channel the alert goes to. Required: a watch that
    /// silently picked a default would notify the wrong group.
    pub channel_id: NotifyChannelId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UnwatchHostProcessParams {
    pub session_id: SshSessionId,
    pub watch_id: ProcessWatchId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListProcessWatchesParams {
    pub session_id: Option<SshSessionId>,
    pub host_id: Option<HostId>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ProcessWatchResult {
    pub watch: ProcessWatch,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListProcessWatchesResult {
    pub items: Vec<ProcessWatch>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct ListNotifyChannelsResult {
    pub items: Vec<NotifyChannel>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct CreateNotifyChannelParams {
    pub name: String,
    pub webhook_url: String,
    pub secret: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct UpdateNotifyChannelParams {
    pub channel_id: NotifyChannelId,
    pub name: String,
    pub webhook_url: String,
    pub secret: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct DeleteNotifyChannelParams {
    pub channel_id: NotifyChannelId,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize, TS)]
#[serde(rename_all = "camelCase")]
pub struct NotifyChannelResult {
    pub channel: NotifyChannel,
}
