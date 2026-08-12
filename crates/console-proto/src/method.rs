//! RPC method names and typed parameter/result DTOs.

use std::{collections::BTreeMap, fmt, str::FromStr};

use serde::{Deserialize, Serialize};
use ts_rs::TS;

use crate::{
    Command, CommandId, DaemonInfo, EventTopic, ExecutionMode, LogEntry, LogGap, Project,
    ProjectArchiveFilter, ProjectId, ProjectSort, RestartPolicy, Run, RunId, SessionId, Settings,
    SubscriptionId, UtcTimestamp,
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
    pub const ALL: [Self; 29] = [
        Self::SystemHello,
        Self::SystemPing,
        Self::SystemInfo,
        Self::SystemShutdown,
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
