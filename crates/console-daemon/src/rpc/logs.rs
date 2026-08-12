//! Log tail RPC decoding, run validation, and error mapping.

use console_proto::{ErrorCode, RpcError, RpcMethod, TailLogsParams};
use serde_json::{Value, json};

use crate::{
    logs::{LogManager, LogManagerError},
    process::{ProcessManager, ProcessManagerError},
};

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    runs: &ProcessManager,
    logs: &LogManager,
) -> Result<Value, RpcError> {
    if method != RpcMethod::LogsTail {
        return Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not a log RPC",
        ));
    }
    let params: TailLogsParams = serde_json::from_value(params).map_err(|error| {
        RpcError::new(ErrorCode::InvalidParams, "invalid method parameters")
            .with_data(json!({ "reason": error.to_string() }))
    })?;
    let run = runs.get(&params.run_id).await.map_err(map_run_error)?;
    let result = logs
        .tail(
            run.command_id,
            params.run_id,
            params.after_seq,
            params.limit,
        )
        .await
        .map_err(map_log_error)?;
    serde_json::to_value(result).map_err(|error| {
        RpcError::new(ErrorCode::InternalError, "failed to serialize RPC result")
            .with_data(json!({ "reason": error.to_string() }))
    })
}

fn map_log_error(error: LogManagerError) -> RpcError {
    match error {
        LogManagerError::Validation { field, message } => {
            RpcError::new(ErrorCode::Validation, message).with_data(json!({ "field": field }))
        }
        LogManagerError::Io(_) => {
            RpcError::new(ErrorCode::StorageFailure, "log storage operation failed")
        }
        LogManagerError::Task(message) => {
            RpcError::new(ErrorCode::InternalError, "log operation failed")
                .with_data(json!({ "reason": message }))
        }
    }
}

fn map_run_error(error: ProcessManagerError) -> RpcError {
    match error {
        ProcessManagerError::Validation { field, message } => {
            RpcError::new(ErrorCode::Validation, message).with_data(json!({ "field": field }))
        }
        ProcessManagerError::NotFound { entity, id } => {
            RpcError::new(ErrorCode::NotFound, format!("{entity} was not found"))
                .with_data(json!({ "entity": entity, "id": id }))
        }
        ProcessManagerError::Conflict(message) => RpcError::new(ErrorCode::Conflict, message),
        ProcessManagerError::Process { operation, message } => {
            RpcError::new(ErrorCode::ProcessFailure, "process operation failed")
                .with_data(json!({ "operation": operation, "reason": message }))
        }
        ProcessManagerError::Storage(_) => {
            RpcError::new(ErrorCode::StorageFailure, "run storage operation failed")
        }
        ProcessManagerError::Internal(message) => {
            RpcError::new(ErrorCode::InternalError, "run operation failed")
                .with_data(json!({ "reason": message }))
        }
    }
}
