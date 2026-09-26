//! Deterministic TypeScript binding generation and drift verification.

use std::{
    collections::{BTreeMap, BTreeSet},
    env, fs, io,
    path::{Path, PathBuf},
    process,
    time::{SystemTime, UNIX_EPOCH},
};

use thiserror::Error;
use ts_rs::{Config, TS};

use crate::*;

/// Errors produced while generating or checking TypeScript bindings.
#[derive(Debug, Error)]
pub enum BindingExportError {
    #[error("failed to read or write generated bindings: {0}")]
    Io(#[from] io::Error),
    #[error("failed to export a TypeScript binding: {0}")]
    Export(#[from] ts_rs::ExportError),
    #[error("generated TypeScript bindings are out of date: {0}")]
    OutOfDate(String),
}

macro_rules! export_all_types {
    ($config:expr; $($ty:ty),+ $(,)?) => {
        $(<$ty as TS>::export_all($config)?;)+
    };
}

/// Regenerates all TypeScript declarations into `output_directory`.
pub fn export_types(output_directory: impl AsRef<Path>) -> Result<(), BindingExportError> {
    let output_directory = output_directory.as_ref();
    fs::create_dir_all(output_directory)?;
    remove_typescript_files(output_directory)?;

    let config = Config::new()
        .with_out_dir(output_directory)
        .with_large_int("number");

    export_all_types!(&config;
        ProjectId, CommandId, RunId, SessionId, SubscriptionId, HostId, SshSessionId,
        ProcessWatchId, NotifyChannelId, ShellSessionId, UtcTimestamp,
        GitInfo, Project, ProjectArchiveFilter, ProjectSort, ExecutionMode, RestartPolicy,
        Command, RunState, Run, LogStream, LogEntry, LogBatch, LogGap, EventTopic,
        SshAuthMethod, HostSecretKind, Host, SshSessionState, SshSessionInfo, SshDataChunk, SshGap,
        ShellSessionInfo, ShellDataChunk, ShellGap,
        SftpSessionId, SftpTransferId, SftpSessionInfo, SftpEntry, SftpTransferKind,
        SftpTransferState, SftpTransfer,
        HostDisk, HostCpuCore, HostNic, ProcessFamily, HostLogSource, HostProcess, HostManagedStatus, HostProcessDetails, HostContainerDetails, HostConnection, HostMonitorSnapshot, RemotePathEntry,
        ProcessWatchKind, ProcessWatch, NotifyChannel,
        TerminalHistoryKind, TerminalHistoryEntry,
        DaemonHealthState, DaemonHealth, DomainEvent, EventNotification, ThemePreference,
        LogRetentionSettings, Settings, DaemonInfo, ConnectionState, ConnectionStatus,
        RequestId, ErrorCode, RpcError, JsonRpcRequest<EmptyParams>,
        JsonRpcNotification<EventNotification>, JsonRpcSuccess<EmptyParams>, JsonRpcFailure,
        JsonRpcResponse<EmptyParams>, RpcMethod, EmptyParams, AckResult, HelloParams,
        HelloResult, PingResult, SystemInfoResult, ShutdownParams, GrantLocalPathsParams, GrantLocalPathsResult, ListProjectsParams,
        ListProjectsResult, GetProjectParams, ProjectResult, CreateProjectParams,
        UpdateProjectParams, ArchiveProjectParams, SetProjectPinnedParams, DeleteProjectParams,
        DeleteResult,
        ListCommandsParams, ListCommandsResult, GetCommandParams, CommandResult,
        CreateCommandParams, UpdateCommandParams, DeleteCommandParams, ReorderCommandsParams,
        DetectCommandsParams, DetectedCommandSource, DetectedCommand, DetectCommandsResult,
        ListRunsParams, ListRunsResult, GetRunParams, RunResult, StartRunParams, StopRunParams,
        RestartRunParams, TailLogsParams, TailLogsResult, SubscribeParams, SubscribeResult,
        UnsubscribeParams, SettingsResult, UpdateSettingsParams,
        ListHostsParams, ListHostsResult, CreateHostParams, UpdateHostParams, HostResult,
        DeleteHostParams, ForgetHostKeyParams, ForgetHostKeyResult,
        RevealHostSecretParams, RevealHostSecretResult,
        OpenSshSessionParams, SshSessionResult, WriteSshSessionParams,
        ResizeSshSessionParams, CloseSshSessionParams, ListSshSessionsResult,
        AttachSshSessionParams, AttachSshSessionResult,
        GetHostMonitorParams, HostMonitorResult, ListHostProcessesParams, ListHostProcessesResult,
        ListHostConnectionsParams, ListHostConnectionsResult, KillHostProcessParams,
        InspectHostProcessParams, HostProcessDetailsResult,
        InspectHostContainerParams, HostContainerDetailsResult,
        TailHostLogParams, TailHostLogResult,
        ListHostPathsParams, ListHostPathsResult, ListTerminalHistoryParams,
        ListTerminalHistoryResult, RecordTerminalHistoryParams, TerminalHistoryResult,
        ClearTerminalHistoryParams,
        WatchHostProcessParams, UnwatchHostProcessParams, ListProcessWatchesParams,
        ProcessWatchResult, ListProcessWatchesResult,
        ListNotifyChannelsResult, CreateNotifyChannelParams, UpdateNotifyChannelParams,
        DeleteNotifyChannelParams, NotifyChannelResult,
        OpenShellSessionParams, ShellSessionResult, WriteShellSessionParams,
        ResizeShellSessionParams, CloseShellSessionParams, ListShellSessionsResult,
        AttachShellSessionParams, AttachShellSessionResult, RenameShellSessionParams,
        OpenSftpSessionParams, SftpSessionResult, ListSftpSessionsResult,
        ListSftpDirectoryParams, ListSftpDirectoryResult, RealpathSftpParams, RealpathSftpResult,
        ReadSftpFileParams, ReadSftpFileResult, WriteSftpFileParams, WriteSftpFileResult,
        UploadSftpFileParams,
        DownloadSftpFileParams, SftpTransferResult, PackUploadSftpParams, PackDownloadSftpParams,
        DeleteSftpEntryParams, CreateSftpEntryParams, RenameSftpParams, ChmodSftpParams,
        CancelSftpTransferParams, CloseSftpSessionParams,
    );

    write_barrel(output_directory)?;
    Ok(())
}

/// Verifies that checked-in TypeScript declarations match the Rust protocol types.
pub fn verify_types(output_directory: impl AsRef<Path>) -> Result<(), BindingExportError> {
    let output_directory = output_directory.as_ref();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temporary_directory = env::temp_dir().join(format!(
        "project-console-bindings-{}-{nonce}",
        process::id()
    ));

    if temporary_directory.exists() {
        fs::remove_dir_all(&temporary_directory)?;
    }

    export_types(&temporary_directory)?;
    let expected = read_typescript_files(output_directory)?;
    let actual = read_typescript_files(&temporary_directory)?;
    let differences = binding_differences(&expected, &actual);
    fs::remove_dir_all(&temporary_directory)?;

    if differences.is_empty() {
        Ok(())
    } else {
        Err(BindingExportError::OutOfDate(differences.join(", ")))
    }
}

fn remove_typescript_files(directory: &Path) -> io::Result<()> {
    if !directory.exists() {
        return Ok(());
    }

    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            remove_typescript_files(&path)?;
        } else if path.extension().is_some_and(|extension| extension == "ts") {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

fn write_barrel(output_directory: &Path) -> io::Result<()> {
    let mut files = read_typescript_files(output_directory)?
        .into_keys()
        .filter(|path| path != Path::new("index.ts"))
        .collect::<Vec<_>>();
    files.sort();

    let mut contents = String::from("// Generated by console-proto. Do not edit manually.\n");
    for file in files {
        let without_extension = file.with_extension("");
        let import_path = without_extension.to_string_lossy().replace('\\', "/");
        contents.push_str(&format!("export * from \"./{import_path}\";\n"));
    }
    fs::write(output_directory.join("index.ts"), contents)
}

fn read_typescript_files(directory: &Path) -> io::Result<BTreeMap<PathBuf, String>> {
    let mut files = BTreeMap::new();
    collect_typescript_files(directory, directory, &mut files)?;
    Ok(files)
}

fn collect_typescript_files(
    root: &Path,
    directory: &Path,
    files: &mut BTreeMap<PathBuf, String>,
) -> io::Result<()> {
    if !directory.exists() {
        return Ok(());
    }

    for entry in fs::read_dir(directory)? {
        let path = entry?.path();
        if path.is_dir() {
            collect_typescript_files(root, &path, files)?;
        } else if path.extension().is_some_and(|extension| extension == "ts") {
            let relative = path
                .strip_prefix(root)
                .expect("collected binding must be below its root")
                .to_path_buf();
            files.insert(relative, fs::read_to_string(path)?);
        }
    }
    Ok(())
}

fn binding_differences(
    expected: &BTreeMap<PathBuf, String>,
    actual: &BTreeMap<PathBuf, String>,
) -> Vec<String> {
    expected
        .keys()
        .chain(actual.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|path| expected.get(*path) != actual.get(*path))
        .map(|path| path.to_string_lossy().into_owned())
        .collect()
}
