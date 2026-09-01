//! Local shell session RPC parameter decoding, result encoding, and error mapping.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use console_proto::{
    AckResult, AttachShellSessionParams, AttachShellSessionResult, CloseShellSessionParams,
    EmptyParams, ErrorCode, ListShellSessionsResult, OpenShellSessionParams,
    RenameShellSessionParams, ResizeShellSessionParams, RpcError, RpcMethod, ShellSessionResult,
    WriteShellSessionParams,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::shell::{ShellError, ShellSessionManager};

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    manager: &ShellSessionManager,
) -> Result<Value, RpcError> {
    match method {
        RpcMethod::ShellOpen => {
            let params: OpenShellSessionParams = parse(params)?;
            if params.cols == 0 || params.rows == 0 {
                return Err(RpcError::new(
                    ErrorCode::Validation,
                    "terminal dimensions must not be zero",
                )
                .with_data(json!({ "field": "cols" })));
            }
            let session = manager
                .open(params.cols, params.rows, params.cwd)
                .map_err(map_error)?;
            serialize(ShellSessionResult { session })
        }
        RpcMethod::ShellWrite => {
            let params: WriteShellSessionParams = parse(params)?;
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
        RpcMethod::ShellResize => {
            let params: ResizeShellSessionParams = parse(params)?;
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
        RpcMethod::ShellClose => {
            let params: CloseShellSessionParams = parse(params)?;
            manager.close(&params.session_id).await.map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::ShellList => {
            let _: EmptyParams = parse(params)?;
            serialize(ListShellSessionsResult {
                items: manager.list(),
            })
        }
        RpcMethod::ShellAttach => {
            let params: AttachShellSessionParams = parse(params)?;
            let (session, chunks, first_available_seq, more) = manager
                .attach(&params.session_id, params.after_seq)
                .map_err(map_error)?;
            serialize(AttachShellSessionResult {
                session,
                chunks,
                first_available_seq,
                more,
            })
        }
        RpcMethod::ShellRename => {
            let params: RenameShellSessionParams = parse(params)?;
            let title = normalize_title(&params.title)?;
            serialize(ShellSessionResult {
                session: manager
                    .rename(&params.session_id, title)
                    .map_err(map_error)?,
            })
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not a shell RPC",
        )),
    }
}

const TITLE_MAX_CHARS: usize = 64;

fn normalize_title(title: &str) -> Result<String, RpcError> {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        return Err(
            RpcError::new(ErrorCode::Validation, "title must not be empty")
                .with_data(json!({ "field": "title" })),
        );
    }
    if trimmed.chars().count() > TITLE_MAX_CHARS {
        return Err(
            RpcError::new(ErrorCode::Validation, "title is longer than 64 characters")
                .with_data(json!({ "field": "title" })),
        );
    }
    if trimmed.chars().any(char::is_control) {
        return Err(RpcError::new(
            ErrorCode::Validation,
            "title must not contain control characters",
        )
        .with_data(json!({ "field": "title" })));
    }
    Ok(trimmed.to_owned())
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

fn map_error(error: ShellError) -> RpcError {
    match error {
        ShellError::SessionNotFound(session_id) => {
            RpcError::new(ErrorCode::NotFound, "shell session was not found")
                .with_data(json!({ "entity": "shellSession", "sessionId": session_id }))
        }
        ShellError::SessionNotActive(session_id) => RpcError::new(
            ErrorCode::ProcessFailure,
            "shell session is no longer active",
        )
        .with_data(json!({ "sessionId": session_id })),
        ShellError::InvalidCwd(path) => RpcError::new(
            ErrorCode::Validation,
            "working directory is not a usable folder",
        )
        .with_data(json!({ "field": "cwd", "path": path })),
        ShellError::Spawn(reason) => {
            RpcError::new(ErrorCode::ProcessFailure, "failed to spawn the local shell")
                .with_data(json!({ "reason": reason }))
        }
        ShellError::Busy => RpcError::new(
            ErrorCode::ProcessFailure,
            "session input queue is full; retry shortly",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_title;

    #[test]
    fn rejects_blank_and_control_titles() {
        assert!(normalize_title("   ").is_err());
        assert!(normalize_title("bad\nname").is_err());
        assert!(normalize_title(&"x".repeat(65)).is_err());
    }

    #[test]
    fn trims_a_usable_title() {
        assert_eq!(normalize_title("  构建机  ").expect("ok"), "构建机");
    }
}
