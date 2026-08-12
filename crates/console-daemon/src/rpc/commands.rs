//! Command RPC parameter decoding, result encoding, and error mapping.

use console_proto::{
    CommandResult, CreateCommandParams, DeleteCommandParams, DetectCommandsParams, ErrorCode,
    GetCommandParams, ListCommandsParams, ReorderCommandsParams, RpcError, RpcMethod,
    UpdateCommandParams,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::logs::LogManager;
use crate::services::{CommandService, CommandServiceError};

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    service: &CommandService,
    logs: &LogManager,
) -> Result<Value, RpcError> {
    match method {
        RpcMethod::CommandsList => {
            let params: ListCommandsParams = parse(params)?;
            serialize(service.list(&params.project_id).await.map_err(map_error)?)
        }
        RpcMethod::CommandsGet => {
            let params: GetCommandParams = parse(params)?;
            serialize(CommandResult {
                command: service.get(&params.command_id).await.map_err(map_error)?,
            })
        }
        RpcMethod::CommandsCreate => {
            let params: CreateCommandParams = parse(params)?;
            serialize(CommandResult {
                command: service.create(params).await.map_err(map_error)?,
            })
        }
        RpcMethod::CommandsUpdate => {
            let params: UpdateCommandParams = parse(params)?;
            serialize(CommandResult {
                command: service.update(params).await.map_err(map_error)?,
            })
        }
        RpcMethod::CommandsDelete => {
            let params: DeleteCommandParams = parse(params)?;
            let command_id = params.command_id.clone();
            let result = service.delete(params).await.map_err(map_error)?;
            if result.deleted {
                // Configuration and its stored logs are removed together.
                logs.remove_command(&command_id).await;
            }
            serialize(result)
        }
        RpcMethod::CommandsReorder => {
            let params: ReorderCommandsParams = parse(params)?;
            serialize(service.reorder(params).await.map_err(map_error)?)
        }
        RpcMethod::CommandsDetect => {
            let params: DetectCommandsParams = parse(params)?;
            serialize(
                service
                    .detect(&params.project_id)
                    .await
                    .map_err(map_error)?,
            )
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not a command RPC",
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

fn map_error(error: CommandServiceError) -> RpcError {
    match error {
        CommandServiceError::Validation { field, message } => {
            RpcError::new(ErrorCode::Validation, message).with_data(json!({ "field": field }))
        }
        CommandServiceError::NotFound { entity, id } => {
            RpcError::new(ErrorCode::NotFound, format!("{entity} was not found"))
                .with_data(json!({ "entity": entity, "id": id }))
        }
        CommandServiceError::Conflict { field, message } => {
            RpcError::new(ErrorCode::Conflict, message).with_data(json!({ "field": field }))
        }
        CommandServiceError::Storage(_) => RpcError::new(
            ErrorCode::StorageFailure,
            "command storage operation failed",
        ),
        CommandServiceError::Internal(message) => {
            RpcError::new(ErrorCode::InternalError, "command operation failed")
                .with_data(json!({ "reason": message }))
        }
    }
}
