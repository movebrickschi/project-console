//! Project RPC parameter decoding, result encoding, and error mapping.

use console_proto::{
    ArchiveProjectParams, CreateProjectParams, DeleteProjectParams, ErrorCode, GetProjectParams,
    ListProjectsParams, ProjectResult, RpcError, RpcMethod, SetProjectPinnedParams,
    UpdateProjectParams,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

use crate::services::{ProjectService, ProjectServiceError};

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    service: &ProjectService,
) -> Result<Value, RpcError> {
    match method {
        RpcMethod::ProjectsList => {
            let params: ListProjectsParams = parse(params)?;
            serialize(service.list(params).await.map_err(map_error)?)
        }
        RpcMethod::ProjectsGet => {
            let params: GetProjectParams = parse(params)?;
            serialize(ProjectResult {
                project: service.get(&params.project_id).await.map_err(map_error)?,
            })
        }
        RpcMethod::ProjectsCreate => {
            let params: CreateProjectParams = parse(params)?;
            serialize(ProjectResult {
                project: service.create(params).await.map_err(map_error)?,
            })
        }
        RpcMethod::ProjectsUpdate => {
            let params: UpdateProjectParams = parse(params)?;
            serialize(ProjectResult {
                project: service.update(params).await.map_err(map_error)?,
            })
        }
        RpcMethod::ProjectsArchive => {
            let params: ArchiveProjectParams = parse(params)?;
            serialize(ProjectResult {
                project: service
                    .archive(&params.project_id)
                    .await
                    .map_err(map_error)?,
            })
        }
        RpcMethod::ProjectsRestore => {
            let params: ArchiveProjectParams = parse(params)?;
            serialize(ProjectResult {
                project: service
                    .restore(&params.project_id)
                    .await
                    .map_err(map_error)?,
            })
        }
        RpcMethod::ProjectsSetPinned => {
            let params: SetProjectPinnedParams = parse(params)?;
            serialize(ProjectResult {
                project: service.set_pinned(params).await.map_err(map_error)?,
            })
        }
        RpcMethod::ProjectsDelete => {
            let params: DeleteProjectParams = parse(params)?;
            serialize(service.delete(params).await.map_err(map_error)?)
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not a project RPC",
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

fn map_error(error: ProjectServiceError) -> RpcError {
    match error {
        ProjectServiceError::Validation { field, message } => {
            RpcError::new(ErrorCode::Validation, message).with_data(json!({ "field": field }))
        }
        ProjectServiceError::NotFound(project_id) => {
            RpcError::new(ErrorCode::NotFound, "project was not found")
                .with_data(json!({ "entity": "project", "projectId": project_id }))
        }
        ProjectServiceError::Conflict { field, message } => {
            RpcError::new(ErrorCode::Conflict, message).with_data(json!({ "field": field }))
        }
        ProjectServiceError::Storage(_) => RpcError::new(
            ErrorCode::StorageFailure,
            "project storage operation failed",
        ),
        ProjectServiceError::Internal(message) => {
            RpcError::new(ErrorCode::InternalError, "project operation failed")
                .with_data(json!({ "reason": message }))
        }
    }
}
