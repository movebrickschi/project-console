//! SSH host RPC parameter decoding, result encoding, and error mapping.

use console_proto::{
    CreateHostParams, DeleteHostParams, ErrorCode, ForgetHostKeyParams, HostResult,
    ListHostsParams, RevealHostSecretParams, RpcError, RpcMethod, UpdateHostParams,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::services::{HostService, HostServiceError};
use crate::ssh::{SftpSessionManager, SshSessionManager};

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    service: &HostService,
    ssh: &SshSessionManager,
    sftp: &SftpSessionManager,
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
            let sudo_changed = params.clear_sudo_secret || params.sudo_secret.is_some();
            let host = service.update(params).await.map_err(map_error)?;
            // Live sessions keep their own copy of the sudo password; a new
            // one should work on the next refresh, not the next connection.
            if sudo_changed && let Err(error) = ssh.refresh_sudo_secret(&host.id).await {
                tracing::warn!(%error, "failed to hand the new sudo password to live sessions");
            }
            serialize(HostResult { host })
        }
        RpcMethod::HostsDelete => {
            let params: DeleteHostParams = parse(params)?;
            // The remote cron jobs and the live sessions outlive the database
            // row, so they are torn down first. A failure here aborts the
            // delete rather than leaving alerts firing for a host nobody owns.
            ssh.release_host(&params.host_id)
                .await
                .map_err(super::ssh::map_error)?;
            sftp.close_host_sessions(&params.host_id).await;
            serialize(service.delete(params).await.map_err(map_error)?)
        }
        RpcMethod::HostsForgetKey => {
            let params: ForgetHostKeyParams = parse(params)?;
            serialize(service.forget_key(params).await.map_err(map_error)?)
        }
        RpcMethod::HostsRevealSecret => {
            let params: RevealHostSecretParams = parse(params)?;
            serialize(service.reveal_secret(params).await.map_err(map_error)?)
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
