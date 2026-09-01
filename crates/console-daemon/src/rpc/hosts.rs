//! SSH host RPC parameter decoding, result encoding, and error mapping.

use console_proto::{
    CreateHostParams, DeleteHostParams, ErrorCode, HostResult, ListHostsParams, RpcError,
    RpcMethod, UpdateHostParams,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::services::{HostService, HostServiceError};

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    service: &HostService,
) -> Result<Value, RpcError> {
    match method {
        RpcMethod::HostsList => {
            let params: ListHostsParams = parse(params)?;
            serialize(service.list(params).await.map_err(map_error)?)
        }
        RpcMethod::HostsCreate => {
            let params: CreateHostParams = parse(params)?;
            serialize(HostResult {
                host: service.create(params).await.map_err(map_error)?,
            })
        }
        RpcMethod::HostsUpdate => {
            let params: UpdateHostParams = parse(params)?;
            serialize(HostResult {
                host: service.update(params).await.map_err(map_error)?,
            })
        }
        RpcMethod::HostsDelete => {
            let params: DeleteHostParams = parse(params)?;
            serialize(service.delete(params).await.map_err(map_error)?)
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not a host RPC",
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

fn map_error(error: HostServiceError) -> RpcError {
    match error {
        HostServiceError::Validation { field, message } => {
            RpcError::new(ErrorCode::Validation, message).with_data(json!({ "field": field }))
        }
        HostServiceError::NotFound(host_id) => {
            RpcError::new(ErrorCode::NotFound, "host was not found")
                .with_data(json!({ "entity": "host", "hostId": host_id }))
        }
        HostServiceError::Conflict { field, message } => {
            RpcError::new(ErrorCode::Conflict, message).with_data(json!({ "field": field }))
        }
        HostServiceError::Storage(_) => {
            RpcError::new(ErrorCode::StorageFailure, "host storage operation failed")
        }
        HostServiceError::Secret(error) => {
            RpcError::new(ErrorCode::SshFailure, "credential store operation failed")
                .with_data(json!({ "reason": error.to_string() }))
        }
    }
}
