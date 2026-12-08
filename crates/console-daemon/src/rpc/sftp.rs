//! SFTP RPC parameter decoding, result encoding, and error mapping.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use console_proto::{
    AckResult, CancelSftpTransferParams, ChmodSftpParams, CloseSftpSessionParams,
    CreateSftpEntryParams, DeleteSftpEntryParams, DownloadSftpFileParams, EmptyParams, ErrorCode,
    ListSftpDirectoryParams, ListSftpDirectoryResult, ListSftpSessionsResult,
    OpenSftpSessionParams, PackDownloadSftpParams, PackUploadSftpParams, ReadSftpFileParams,
    ReadSftpFileResult, RealpathSftpParams, RealpathSftpResult, RenameSftpParams, RpcError,
    RpcMethod, SftpSessionResult, SftpTransferResult, UploadSftpFileParams, WriteSftpFileParams,
    WriteSftpFileResult,
};
use std::path::Path;

use crate::local_path::LocalPathAllowlist;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::ssh::{SftpError, SftpSessionManager};

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    manager: &SftpSessionManager,
    local_paths: &LocalPathAllowlist,
) -> Result<Value, RpcError> {
    match method {
        RpcMethod::SftpOpen => {
            let params: OpenSftpSessionParams = parse(params)?;
            let session = manager.open(&params.host_id).await.map_err(map_error)?;
            serialize(SftpSessionResult { session })
        }
        RpcMethod::SftpSessions => {
            let _: EmptyParams = parse(params)?;
            serialize(ListSftpSessionsResult {
                items: manager.list(),
            })
        }
        RpcMethod::SftpList => {
            let params: ListSftpDirectoryParams = parse(params)?;
            let (path, entries, omitted) = manager
                .list_directory(&params.session_id, &params.path)
                .await
                .map_err(map_error)?;
            serialize(ListSftpDirectoryResult {
                path,
                entries,
                omitted: (omitted > 0).then_some(omitted),
            })
        }
        RpcMethod::SftpRealpath => {
            let params: RealpathSftpParams = parse(params)?;
            let path = manager
                .realpath(&params.session_id, &params.path)
                .await
                .map_err(map_error)?;
            serialize(RealpathSftpResult { path })
        }
        RpcMethod::SftpRead => {
            let params: ReadSftpFileParams = parse(params)?;
            let (bytes, size, modified_at) = manager
                .read_file(&params.session_id, &params.path)
                .await
                .map_err(map_error)?;
            serialize(ReadSftpFileResult {
                content_base64: STANDARD.encode(&bytes),
                size,
                modified_at,
            })
        }
        RpcMethod::SftpWrite => {
            let params: WriteSftpFileParams = parse(params)?;
            let bytes = STANDARD.decode(&params.content_base64).map_err(|error| {
                RpcError::new(ErrorCode::Validation, "file content is not valid base64")
                    .with_data(json!({ "field": "contentBase64", "reason": error.to_string() }))
            })?;
            let (size, modified_at) = manager
                .write_file(
                    &params.session_id,
                    &params.path,
                    &bytes,
                    params.expected_modified_at.as_ref(),
                )
                .await
                .map_err(map_error)?;
            serialize(WriteSftpFileResult { size, modified_at })
        }
        RpcMethod::SftpUpload => {
            let params: UploadSftpFileParams = parse(params)?;
            require_local_path(local_paths, &params.local_path, "localPath")?;
            let transfer = manager
                .upload(&params.session_id, &params.local_path, &params.remote_path)
                .await
                .map_err(map_error)?;
            serialize(SftpTransferResult { transfer })
        }
        RpcMethod::SftpDownload => {
            let params: DownloadSftpFileParams = parse(params)?;
            // The download truncates its target, so it needs a write grant.
            local_paths
                .require_writable(Path::new(&params.local_path))
                .map_err(|message| {
                    RpcError::new(ErrorCode::Validation, message)
                        .with_data(json!({ "field": "localPath" }))
                })?;
            let transfer = manager
                .download(&params.session_id, &params.remote_path, &params.local_path)
                .await
                .map_err(map_error)?;
            serialize(SftpTransferResult { transfer })
        }
        RpcMethod::SftpPackUpload => {
            let params: PackUploadSftpParams = parse(params)?;
            if params.local_path.trim().is_empty() {
                return Err(
                    RpcError::new(ErrorCode::Validation, "local path must not be empty")
                        .with_data(json!({ "field": "localPath" })),
                );
            }
            require_local_path(local_paths, &params.local_path, "localPath")?;
            let transfer = manager
                .pack_upload(&params.session_id, &params.local_path, &params.remote_dir)
                .await
                .map_err(map_error)?;
            serialize(SftpTransferResult { transfer })
        }
        RpcMethod::SftpPackDownload => {
            let params: PackDownloadSftpParams = parse(params)?;
            if params.local_dir.trim().is_empty() {
                return Err(RpcError::new(
                    ErrorCode::Validation,
                    "local directory must not be empty",
                )
                .with_data(json!({ "field": "localDir" })));
            }
            require_local_path(local_paths, &params.local_dir, "localDir")?;
            let transfer = manager
                .pack_download(&params.session_id, &params.remote_path, &params.local_dir)
                .await
                .map_err(map_error)?;
            serialize(SftpTransferResult { transfer })
        }
        RpcMethod::SftpDelete => {
            let params: DeleteSftpEntryParams = parse(params)?;
            manager
                .delete(&params.session_id, &params.path)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SftpCreate => {
            let params: CreateSftpEntryParams = parse(params)?;
            manager
                .create_entry(
                    &params.session_id,
                    &params.directory,
                    &params.name,
                    params.is_dir,
                )
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SftpRename => {
            let params: RenameSftpParams = parse(params)?;
            manager
                .rename(&params.session_id, &params.path, &params.new_name)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SftpChmod => {
            let params: ChmodSftpParams = parse(params)?;
            manager
                .chmod(&params.session_id, &params.path, params.mode)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SftpQuickDelete => {
            let params: DeleteSftpEntryParams = parse(params)?;
            manager
                .quick_delete(&params.session_id, &params.path)
                .await
                .map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        RpcMethod::SftpCancelTransfer => {
            let params: CancelSftpTransferParams = parse(params)?;
            let transfer = manager
                .cancel_transfer(&params.transfer_id)
                .map_err(map_error)?;
            serialize(SftpTransferResult { transfer })
        }
        RpcMethod::SftpClose => {
            let params: CloseSftpSessionParams = parse(params)?;
            manager.close(&params.session_id).await.map_err(map_error)?;
            serialize(AckResult { accepted: true })
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not an SFTP RPC",
        )),
    }
}

fn require_local_path(
    allowlist: &LocalPathAllowlist,
    path: &str,
    field: &str,
) -> Result<(), RpcError> {
    allowlist
        .require_allowed(Path::new(path))
        .map(|_| ())
        .map_err(|message| {
            RpcError::new(ErrorCode::Validation, message).with_data(json!({ "field": field }))
        })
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

fn map_error(error: SftpError) -> RpcError {
    match error {
        SftpError::HostNotFound(host_id) => {
            RpcError::new(ErrorCode::NotFound, "host was not found")
                .with_data(json!({ "entity": "host", "hostId": host_id }))
        }
        SftpError::SessionNotFound(session_id) => {
            RpcError::new(ErrorCode::NotFound, "SFTP session was not found")
                .with_data(json!({ "entity": "sftpSession", "sessionId": session_id }))
        }
        SftpError::TransferNotFound(transfer_id) => {
            RpcError::new(ErrorCode::NotFound, "SFTP transfer was not found")
                .with_data(json!({ "entity": "sftpTransfer", "transferId": transfer_id }))
        }
        SftpError::TransferNotRunning(transfer_id) => {
            RpcError::new(ErrorCode::Validation, "SFTP transfer is no longer running")
                .with_data(json!({ "entity": "sftpTransfer", "transferId": transfer_id }))
        }
        SftpError::SessionNotReady(session_id) => {
            RpcError::new(ErrorCode::SftpFailure, "SFTP session is not connected")
                .with_data(json!({ "sessionId": session_id }))
        }
        SftpError::MissingSecret => RpcError::new(
            ErrorCode::Validation,
            "no password is stored for this host; edit the host to add one",
        )
        .with_data(json!({ "field": "secret" })),
        SftpError::InvalidKey(reason) => {
            RpcError::new(ErrorCode::Validation, "private key is unusable")
                .with_data(json!({ "field": "privateKeyPath", "reason": reason }))
        }
        SftpError::AuthenticationFailed => {
            RpcError::new(ErrorCode::SftpFailure, "SSH authentication failed")
        }
        SftpError::Connect(reason) => {
            RpcError::new(ErrorCode::SftpFailure, "SFTP connection failed")
                .with_data(json!({ "reason": reason }))
        }
        SftpError::Remote(reason) => {
            RpcError::new(ErrorCode::SftpFailure, "remote file operation failed")
                .with_data(json!({ "reason": reason }))
        }
        SftpError::Validation { field, message } => {
            RpcError::new(ErrorCode::Validation, message).with_data(json!({ "field": field }))
        }
        SftpError::Local(reason) => {
            RpcError::new(ErrorCode::SftpFailure, "local file operation failed")
                .with_data(json!({ "reason": reason }))
        }
        SftpError::FileTooLarge { size, limit } => RpcError::new(
            ErrorCode::FileTooLarge,
            "the file exceeds the in-app edit limit; download it instead",
        )
        .with_data(json!({ "size": size, "limit": limit })),
        SftpError::Conflict { modified_at } => RpcError::new(
            ErrorCode::Conflict,
            "the file changed on the host since it was opened; it was not overwritten",
        )
        .with_data(json!({ "modifiedAt": modified_at })),
        SftpError::Storage(_) => {
            RpcError::new(ErrorCode::StorageFailure, "SFTP storage operation failed")
        }
        SftpError::Secret(error) => {
            RpcError::new(ErrorCode::SftpFailure, "credential store operation failed")
                .with_data(json!({ "reason": error.to_string() }))
        }
    }
}
