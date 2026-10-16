//! SSH session RPC parameter decoding, result encoding, and error mapping.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use console_proto::{
    AckResult, AttachSshSessionParams, AttachSshSessionResult, ClearTerminalHistoryParams,
    CloseSshSessionParams, EmptyParams, ErrorCode, GetHostMonitorParams,
    HostContainerDetailsResult, HostMonitorResult, HostProcessDetailsResult,
    InspectHostContainerParams, InspectHostProcessParams, KillHostProcessParams,
    ListHostConnectionsParams, ListHostConnectionsResult, ListHostPathsParams, ListHostPathsResult,
    ListHostProcessesParams, ListHostProcessesResult, ListProcessWatchesParams,
    ListProcessWatchesResult, ListSshSessionsResult, ListTerminalHistoryParams,
    ListTerminalHistoryResult, OpenSshSessionParams, ProcessWatchResult,
    RecordTerminalHistoryParams, ResizeSshSessionParams, RpcError, RpcMethod, SshSessionResult,
    TailHostLogParams, TailHostLogResult, TerminalHistoryResult, UnwatchHostProcessParams,
    WatchHostProcessParams, WriteSshSessionParams,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::ssh::{SshError, SshSessionManager};

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    manager: &SshSessionManager,
) -> Result<Value, RpcError> {
    match method {
        RpcMethod::SshOpen => {
            let params: OpenSshSessionParams = parse(params)?;
            if params.cols == 0 || params.rows == 0 {
                return Err(RpcError::new(
                    ErrorCode::Validation,
                    "terminal dimensions must not be zero",
                )
                .with_data(json!({ "field": "cols" })));
            }
            let session = manager
                .open(&params.host_id, params.cols, params.rows)
                .await
                .map_err(map_error)?;
            serialize(SshSessionResult { session })
        }
        RpcMethod::SshWrite => {
            let params: WriteSshSessionParams = parse(params)?;
            let data = STANDARD.decode(&params.data_base64).map_err(|error| {
                RpcError::new(ErrorCode::Validation, "terminal input is not valid base64")
                    .with_data(json!({ "field": "dataBase64", "reason": error.to_string() }))
            })?;
            manager
                .write(&params.session_id, data)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshResize => {
            let params: ResizeSshSessionParams = parse(params)?;
            if params.cols == 0 || params.rows == 0 {
                return Err(RpcError::new(
                    ErrorCode::Validation,
                    "terminal dimensions must not be zero",
                )
                .with_data(json!({ "field": "cols" })));
            }
            manager
                .resize(&params.session_id, params.cols, params.rows)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshClose => {
            let params: CloseSshSessionParams = parse(params)?;
            manager.close(&params.session_id).await.map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshList => {
            let _: EmptyParams = parse(params)?;
            serialize(ListSshSessionsResult {
                items: manager.list(),
            })
        }
        RpcMethod::SshAttach => {
            let params: AttachSshSessionParams = parse(params)?;
            let (session, chunks, first_available_seq, more) = manager
                .attach(&params.session_id, params.after_seq)
                .map_err(map_error)?;
            serialize(AttachSshSessionResult {
                session,
                chunks,
                first_available_seq,
                more,
            })
        }
        RpcMethod::SshMonitor => {
            let params: GetHostMonitorParams = parse(params)?;
            let snapshot = manager.monitor(&params.session_id).map_err(map_error)?;
            serialize(HostMonitorResult { snapshot })
        }
        RpcMethod::SshProcesses => {
            let params: ListHostProcessesParams = parse(params)?;
            let (items, runtime_notice) = manager
                .processes(&params.session_id)
                .await
                .map_err(map_error)?;
            serialize(ListHostProcessesResult {
                items,
                runtime_notice,
            })
        }
        RpcMethod::SshConnections => {
            let params: ListHostConnectionsParams = parse(params)?;
            let items = manager
                .connections(&params.session_id)
                .await
                .map_err(map_error)?;
            serialize(ListHostConnectionsResult { items })
        }
        RpcMethod::SshKillProcess => {
            let params: KillHostProcessParams = parse(params)?;
            if params.pid == 0 {
                return Err(RpcError::new(ErrorCode::Validation, "pid must not be zero")
                    .with_data(json!({ "field": "pid" })));
            }
            manager
                .kill_process(&params.session_id, params.pid, params.signal.as_deref())
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshProcessInspect => {
            let params: InspectHostProcessParams = parse(params)?;
            if params.pid == 0 {
                return Err(RpcError::new(ErrorCode::Validation, "pid must not be zero")
                    .with_data(json!({ "field": "pid" })));
            }
            let details = manager
                .inspect_process(&params.session_id, params.pid)
                .await
                .map_err(map_error)?;
            serialize(HostProcessDetailsResult { details })
        }
        RpcMethod::SshProcessRestart => {
            let params: InspectHostProcessParams = parse(params)?;
            if params.pid == 0 {
                return Err(RpcError::new(ErrorCode::Validation, "pid must not be zero")
                    .with_data(json!({ "field": "pid" })));
            }
            manager
                .restart_process(&params.session_id, params.pid)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshContainerInspect => {
            let params: InspectHostContainerParams = parse(params)?;
            if params.container_id.trim().is_empty() {
                return Err(
                    RpcError::new(ErrorCode::Validation, "container id must not be empty")
                        .with_data(json!({ "field": "containerId" })),
                );
            }
            let details = manager
                .inspect_container(&params.session_id, &params.container_id)
                .await
                .map_err(map_error)?;
            serialize(HostContainerDetailsResult { details })
        }
        RpcMethod::SshContainerRestart => {
            let params: InspectHostContainerParams = parse(params)?;
            if params.container_id.trim().is_empty() {
                return Err(
                    RpcError::new(ErrorCode::Validation, "container id must not be empty")
                        .with_data(json!({ "field": "containerId" })),
                );
            }
            manager
                .restart_container(&params.session_id, &params.container_id)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshProcessStop => {
            let params: InspectHostProcessParams = parse(params)?;
            if params.pid == 0 {
                return Err(RpcError::new(ErrorCode::Validation, "pid must not be zero")
                    .with_data(json!({ "field": "pid" })));
            }
            manager
                .stop_process(&params.session_id, params.pid)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshProcessReload => {
            let params: InspectHostProcessParams = parse(params)?;
            if params.pid == 0 {
                return Err(RpcError::new(ErrorCode::Validation, "pid must not be zero")
                    .with_data(json!({ "field": "pid" })));
            }
            manager
                .reload_process(&params.session_id, params.pid)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshContainerStop => {
            let params: InspectHostContainerParams = parse(params)?;
            if params.container_id.trim().is_empty() {
                return Err(
                    RpcError::new(ErrorCode::Validation, "container id must not be empty")
                        .with_data(json!({ "field": "containerId" })),
                );
            }
            manager
                .stop_container(&params.session_id, &params.container_id)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshTailLog => {
            let params: TailHostLogParams = parse(params)?;
            if params.target.trim().is_empty() {
                return Err(
                    RpcError::new(ErrorCode::Validation, "log target must not be empty")
                        .with_data(json!({ "field": "target" })),
                );
            }
            let text = manager
                .tail_log(
                    &params.session_id,
                    params.source,
                    &params.target,
                    params.lines,
                )
                .await
                .map_err(map_error)?;
            serialize(TailHostLogResult {
                text,
                source: params.source,
                target: params.target,
            })
        }
        RpcMethod::SshListPaths => {
            let params: ListHostPathsParams = parse(params)?;
            if params.path.trim().is_empty() {
                return Err(
                    RpcError::new(ErrorCode::Validation, "path must not be empty")
                        .with_data(json!({ "field": "path" })),
                );
            }
            let (path, entries) = manager
                .list_paths(&params.session_id, &params.path)
                .await
                .map_err(map_error)?;
            serialize(ListHostPathsResult { path, entries })
        }
        RpcMethod::SshHistoryList => {
            let params: ListTerminalHistoryParams = parse(params)?;
            let mut items = manager
                .history_list(
                    &params.host_id,
                    params.kind,
                    params.query.as_deref(),
                    params.limit,
                )
                .await
                .map_err(map_error)?;
            fit_history(&mut items, HISTORY_REPLY_BYTE_LIMIT);
            serialize(ListTerminalHistoryResult { items })
        }
        RpcMethod::SshHistoryRecord => {
            let params: RecordTerminalHistoryParams = parse(params)?;
            let entry = manager
                .history_record(&params.host_id, params.kind, &params.value)
                .await
                .map_err(map_error)?;
            serialize(TerminalHistoryResult {
                entry: entry.ok_or_else(|| {
                    RpcError::new(ErrorCode::Validation, "history value is empty or too long")
                        .with_data(json!({ "field": "value" }))
                })?,
            })
        }
        RpcMethod::SshHistoryClear => {
            let params: ClearTerminalHistoryParams = parse(params)?;
            manager
                .history_clear(&params.host_id, params.kind)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshWatchProcess => {
            let params: WatchHostProcessParams = parse(params)?;
            if params.pid == 0 {
                return Err(RpcError::new(ErrorCode::Validation, "pid must not be zero")
                    .with_data(json!({ "field": "pid" })));
            }
            let watch = manager
                .watch_process(&params.session_id, params.pid, &params.channel_id)
                .await
                .map_err(map_error)?;
            serialize(ProcessWatchResult { watch })
        }
        RpcMethod::SshUnwatchProcess => {
            let params: UnwatchHostProcessParams = parse(params)?;
            manager
                .unwatch_process(&params.session_id, &params.watch_id)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SshListProcessWatches => {
            let params: ListProcessWatchesParams = parse(params)?;
            let items = manager
                .list_process_watches(params.session_id.as_ref(), params.host_id.as_ref())
                .await
                .map_err(map_error)?;
            serialize(ListProcessWatchesResult { items })
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not an SSH RPC",
        )),
    }
}

fn parse<T>(params: Value) -> Result<T, RpcError>
where
    T: DeserializeOwned,
{
    serde_json::from_value(params).map_err(|error| {
        RpcError::new(ErrorCode::InvalidParams, "invalid method parameters")
            .with_data(json!({ "reason": error.to_string() }))
    })
}

fn serialize<T>(result: T) -> Result<Value, RpcError>
where
    T: Serialize,
{
    serde_json::to_value(result).map_err(|error| {
        RpcError::new(ErrorCode::InternalError, "failed to serialize RPC result")
            .with_data(json!({ "reason": error.to_string() }))
    })
}

pub(crate) fn map_error(error: SshError) -> RpcError {
    match error {
        SshError::HostNotFound(host_id) => RpcError::new(ErrorCode::NotFound, "host was not found")
            .with_data(json!({ "entity": "host", "hostId": host_id })),
        SshError::SessionNotFound(session_id) => {
            RpcError::new(ErrorCode::NotFound, "SSH session was not found")
                .with_data(json!({ "entity": "sshSession", "sessionId": session_id }))
        }
        SshError::SessionNotActive(session_id) => {
            RpcError::new(ErrorCode::SshFailure, "SSH session is no longer active")
                .with_data(json!({ "sessionId": session_id }))
        }
        SshError::MissingSecret => RpcError::new(
            ErrorCode::Validation,
            "no password is stored for this host; edit the host to add one",
        )
        .with_data(json!({ "field": "secret" })),
        SshError::InvalidKey(reason) => {
            RpcError::new(ErrorCode::Validation, "private key is unusable")
                .with_data(json!({ "field": "privateKeyPath", "reason": reason }))
        }
        SshError::AuthenticationFailed => {
            RpcError::new(ErrorCode::SshFailure, "SSH authentication failed")
        }
        SshError::Connect(reason) => RpcError::new(ErrorCode::SshFailure, "SSH connection failed")
            .with_data(json!({ "reason": reason })),
        SshError::Busy => RpcError::new(
            ErrorCode::SshFailure,
            "session input queue is full; retry shortly",
        ),
        SshError::Validation(message) => RpcError::new(ErrorCode::Validation, message),
        SshError::Remote(reason) => {
            let code = if reason.contains("is gone") {
                ErrorCode::NotFound
            } else {
                ErrorCode::SshFailure
            };
            RpcError::new(code, reason.clone()).with_data(json!({ "reason": reason }))
        }
        SshError::Storage(_) => {
            RpcError::new(ErrorCode::StorageFailure, "SSH storage operation failed")
        }
        SshError::Secret(error) => {
            RpcError::new(ErrorCode::SshFailure, "credential store operation failed")
                .with_data(json!({ "reason": error.to_string() }))
        }
    }
}

/// Serialized budget for one `ssh.historyList` reply. Entries may each hold
/// up to 8 KiB of pasted command, so a 400-row page could otherwise exceed the
/// IPC frame. Rows arrive newest first; the oldest are dropped.
const HISTORY_REPLY_BYTE_LIMIT: usize = console_proto::MAX_FRAME_BYTES / 2;

fn fit_history(items: &mut Vec<console_proto::TerminalHistoryEntry>, budget: usize) {
    let mut used = 0_usize;
    let keep = items
        .iter()
        .take_while(|item| {
            used += serde_json::to_vec(item).map_or(budget, |encoded| encoded.len()) + 1;
            used <= budget
        })
        .count();
    items.truncate(keep);
}

#[cfg(test)]
mod history_budget_tests {
    use console_proto::{HostId, TerminalHistoryEntry, TerminalHistoryKind, UtcTimestamp};

    use super::*;

    #[test]
    fn history_pages_of_long_commands_fit_the_frame() {
        let mut items: Vec<TerminalHistoryEntry> = (0..400)
            .map(|index| TerminalHistoryEntry {
                id: format!("entry-{index}"),
                host_id: HostId::new("host"),
                kind: TerminalHistoryKind::Command,
                value: format!("echo {index} {}", "x".repeat(8_000)),
                used_at: UtcTimestamp::new("2026-10-16T07:00:00Z"),
                use_count: 1,
            })
            .collect();
        fit_history(&mut items, HISTORY_REPLY_BYTE_LIMIT);
        assert!(!items.is_empty() && items.len() < 400);
        assert_eq!(items[0].id, "entry-0", "newest rows are kept");
        assert!(serde_json::to_vec(&items).unwrap().len() <= HISTORY_REPLY_BYTE_LIMIT);
    }
}
