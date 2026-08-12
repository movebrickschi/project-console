//! Run RPC parameter decoding, lifecycle dispatch, and error mapping.

use console_proto::{
    ErrorCode, GetRunParams, ListRunsParams, ListRunsResult, RestartRunParams, RpcError, RpcMethod,
    RunResult, StartRunParams, StopRunParams,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::process::{ProcessManager, ProcessManagerError};

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    manager: &ProcessManager,
) -> Result<Value, RpcError> {
    match method {
        RpcMethod::RunsList => {
            let params: ListRunsParams = parse(params)?;
            serialize(ListRunsResult {
                items: manager
                    .list(
                        params.project_id.as_ref(),
                        params.command_id.as_ref(),
                        params.active_only,
                        params.limit,
                    )
                    .await
                    .map_err(map_error)?,
            })
        }
        RpcMethod::RunsGet => {
            let params: GetRunParams = parse(params)?;
            serialize(RunResult {
                run: manager.get(&params.run_id).await.map_err(map_error)?,
            })
        }
        RpcMethod::RunsStart => {
            let params: StartRunParams = parse(params)?;
            serialize(RunResult {
                run: manager.start(params.command_id).await.map_err(map_error)?,
            })
        }
        RpcMethod::RunsStop => {
            let params: StopRunParams = parse(params)?;
            serialize(RunResult {
                run: manager
                    .stop(params.run_id, params.force)
                    .await
                    .map_err(map_error)?,
            })
        }
        RpcMethod::RunsRestart => {
            let params: RestartRunParams = parse(params)?;
            serialize(RunResult {
                run: manager
                    .restart(params.command_id)
                    .await
                    .map_err(map_error)?,
            })
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not a run RPC",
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

fn map_error(error: ProcessManagerError) -> RpcError {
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
