//! Alert notification channel RPC: named DingTalk robots watches point at.

use console_proto::{
    CreateNotifyChannelParams, DeleteNotifyChannelParams, DeleteResult, ErrorCode,
    ListNotifyChannelsResult, NotifyChannel, NotifyChannelResult, RpcError, RpcMethod,
    UpdateNotifyChannelParams,
};
use serde_json::{Value, json};

use crate::{
    NotifyChannelRepository, StorageError, clock::utc_now,
    rpc::settings::validate_dingtalk_webhook, storage::new_channel_id,
};

const MAX_NAME_CHARS: usize = 64;
const MAX_SECRET_CHARS: usize = 512;

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    channels: &NotifyChannelRepository,
) -> Result<Value, RpcError> {
    match method {
        RpcMethod::NotifyListChannels => {
            let items = channels.list().await.map_err(map_storage_error)?;
            encode(ListNotifyChannelsResult { items })
        }
        RpcMethod::NotifyCreateChannel => {
            let params: CreateNotifyChannelParams = decode(params)?;
            let (name, webhook_url, secret) =
                normalize(params.name, params.webhook_url, params.secret)?;
            let now = utc_now();
            let channel = NotifyChannel {
                id: new_channel_id(),
                name,
                webhook_url,
                secret,
                created_at: now.clone(),
                updated_at: now,
            };
            let channel = channels
                .insert(channel)
                .await
                .map_err(|error| map_write_error(error, "name"))?;
            encode(NotifyChannelResult { channel })
        }
        RpcMethod::NotifyUpdateChannel => {
            let params: UpdateNotifyChannelParams = decode(params)?;
            let (name, webhook_url, secret) =
                normalize(params.name, params.webhook_url, params.secret)?;
            let existing = channels
                .get(&params.channel_id)
                .await
                .map_err(map_storage_error)?
                .ok_or_else(not_found)?;
            let channel = NotifyChannel {
                name,
                webhook_url,
                secret,
                updated_at: utc_now(),
                ..existing
            };
            let channel = channels
                .update(channel)
                .await
                .map_err(|error| map_write_error(error, "name"))?
                .ok_or_else(not_found)?;
            encode(NotifyChannelResult { channel })
        }
        RpcMethod::NotifyDeleteChannel => {
            let params: DeleteNotifyChannelParams = decode(params)?;
            let in_use_error = |in_use: Vec<String>| {
                // Deleting would leave those watches unable to reach anyone,
                // and the remote cron would keep running against a dead config.
                RpcError::new(
                    ErrorCode::Validation,
                    format!(
                        "still used by {} process alert(s): {}",
                        in_use.len(),
                        in_use.join("、")
                    ),
                )
                .with_data(json!({ "field": "channelId", "watches": in_use }))
            };
            let in_use = channels
                .watch_labels(&params.channel_id)
                .await
                .map_err(map_storage_error)?;
            if !in_use.is_empty() {
                return Err(in_use_error(in_use));
            }
            let deleted = match channels.delete(&params.channel_id).await {
                Ok(deleted) => deleted,
                Err(error) => {
                    // A watch created after the check above makes the foreign
                    // key refuse the delete; report it as in use, not a fault.
                    let in_use = channels
                        .watch_labels(&params.channel_id)
                        .await
                        .unwrap_or_default();
                    if !in_use.is_empty() {
                        return Err(in_use_error(in_use));
                    }
                    return Err(map_storage_error(error));
                }
            };
            encode(DeleteResult { deleted })
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not a notification RPC",
        )),
    }
}

fn normalize(
    name: String,
    webhook_url: String,
    secret: Option<String>,
) -> Result<(String, String, Option<String>), RpcError> {
    let name = name.trim().to_owned();
    if name.is_empty() {
        return Err(validation("name", "give the channel a name".to_owned()));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(validation(
            "name",
            format!("must be at most {MAX_NAME_CHARS} characters"),
        ));
    }
    let webhook_url = webhook_url.trim().to_owned();
    validate_dingtalk_webhook(&webhook_url).map_err(|message| validation("webhookUrl", message))?;
    let secret = secret
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if secret
        .as_ref()
        .is_some_and(|value| value.chars().count() > MAX_SECRET_CHARS)
    {
        return Err(validation(
            "secret",
            format!("must be at most {MAX_SECRET_CHARS} characters"),
        ));
    }
    Ok((name, webhook_url, secret))
}

fn not_found() -> RpcError {
    RpcError::new(ErrorCode::NotFound, "notification channel was not found")
        .with_data(json!({ "entity": "notifyChannel" }))
}

fn validation(field: &'static str, message: String) -> RpcError {
    RpcError::new(ErrorCode::Validation, message).with_data(json!({ "field": field }))
}

/// A unique-name collision is the only write conflict this table can raise.
fn map_write_error(error: StorageError, field: &'static str) -> RpcError {
    match &error {
        StorageError::Sqlite(inner) if inner.to_string().contains("UNIQUE") => {
            validation(field, "another channel already uses this name".to_owned())
        }
        _ => map_storage_error(error),
    }
}

fn map_storage_error(_: StorageError) -> RpcError {
    RpcError::new(
        ErrorCode::StorageFailure,
        "notification channel storage failed",
    )
}

fn decode<T>(params: Value) -> Result<T, RpcError>
where
    T: serde::de::DeserializeOwned,
{
    serde_json::from_value(params).map_err(|error| {
        RpcError::new(ErrorCode::InvalidParams, "invalid method parameters")
            .with_data(json!({ "reason": error.to_string() }))
    })
}

fn encode<T>(result: T) -> Result<Value, RpcError>
where
    T: serde::Serialize,
{
    serde_json::to_value(result).map_err(|error| {
        RpcError::new(ErrorCode::InternalError, "failed to serialize RPC result")
            .with_data(json!({ "reason": error.to_string() }))
    })
}
