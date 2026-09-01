//! Settings RPC decoding, validation and error mapping.

use console_proto::{
    ErrorCode, RpcError, RpcMethod, Settings, SettingsResult, UpdateSettingsParams,
};
use serde_json::{Value, json};

use tracing::warn;

use crate::{
    SettingsRepository, StorageError,
    clock::utc_now,
    logs::{LogManager, default_retention},
    process::ProcessManager,
};

const MIN_STOP_TIMEOUT_MS: u32 = 100;
const MAX_STOP_TIMEOUT_MS: u32 = 600_000;
const MIN_LOG_FILE_BYTES: u64 = 64 * 1024;
const MAX_LOG_FILE_BYTES: u64 = 512 * 1024 * 1024;
const MAX_LOG_TOTAL_BYTES: u64 = 64 * 1024 * 1024 * 1024;
const MAX_LOG_FILES: u32 = 4_096;
const MAX_RUNS_PER_COMMAND_LIMIT: u32 = 10_000;

/// Returns the persisted settings or the built-in defaults.
pub(crate) async fn current(repository: &SettingsRepository) -> Result<Settings, RpcError> {
    Ok(repository
        .get()
        .await
        .map_err(map_storage_error)?
        .unwrap_or_else(default_settings))
}

/// Built-in settings used until the user saves their own.
pub(crate) fn default_settings() -> Settings {
    Settings {
        theme: console_proto::ThemePreference::System,
        log_retention: default_retention(),
        max_runs_per_command: console_proto::DEFAULT_MAX_RUNS_PER_COMMAND,
        default_stop_timeout_ms: 10_000,
        launch_daemon_at_login: false,
        terminal_background_path: None,
        terminal_background_opacity: console_proto::DEFAULT_TERMINAL_BACKGROUND_OPACITY,
    }
}

pub(crate) async fn dispatch(
    method: RpcMethod,
    params: Value,
    repository: &SettingsRepository,
    logs: &LogManager,
    runs: &ProcessManager,
) -> Result<Value, RpcError> {
    match method {
        RpcMethod::SettingsGet => {
            let settings = current(repository).await?;
            encode(SettingsResult { settings })
        }
        RpcMethod::SettingsUpdate => {
            let params: UpdateSettingsParams = decode(params)?;
            let settings = validate(params.settings)?;
            let stored = repository
                .set(settings, utc_now())
                .await
                .map_err(map_storage_error)?;
            // Saved settings are authoritative even if the sweeps fail, so a
            // full disk or a locked file must not fail the whole update.
            if let Err(error) = logs.set_retention(stored.log_retention.clone()).await {
                warn!(%error, "log retention was saved but the cleanup sweep failed");
            }
            runs.prune_run_history().await;
            encode(SettingsResult { settings: stored })
        }
        _ => Err(RpcError::new(
            ErrorCode::MethodNotFound,
            "method is not a settings RPC",
        )),
    }
}

/// Revalidates every numeric bound coming from the GUI.
fn validate(settings: Settings) -> Result<Settings, RpcError> {
    if !(MIN_STOP_TIMEOUT_MS..=MAX_STOP_TIMEOUT_MS).contains(&settings.default_stop_timeout_ms) {
        return Err(validation(
            "defaultStopTimeoutMs",
            format!("must be between {MIN_STOP_TIMEOUT_MS} and {MAX_STOP_TIMEOUT_MS} milliseconds"),
        ));
    }
    let retention = &settings.log_retention;
    if !(MIN_LOG_FILE_BYTES..=MAX_LOG_FILE_BYTES).contains(&retention.max_file_bytes) {
        return Err(validation(
            "logRetention.maxFileBytes",
            format!("must be between {MIN_LOG_FILE_BYTES} and {MAX_LOG_FILE_BYTES} bytes"),
        ));
    }
    if retention.max_total_bytes < retention.max_file_bytes
        || retention.max_total_bytes > MAX_LOG_TOTAL_BYTES
    {
        return Err(validation(
            "logRetention.maxTotalBytes",
            format!("must be between maxFileBytes and {MAX_LOG_TOTAL_BYTES} bytes"),
        ));
    }
    if retention.max_files_per_command == 0 || retention.max_files_per_command > MAX_LOG_FILES {
        return Err(validation(
            "logRetention.maxFilesPerCommand",
            format!("must be between 1 and {MAX_LOG_FILES}"),
        ));
    }
    if settings.max_runs_per_command == 0
        || settings.max_runs_per_command > MAX_RUNS_PER_COMMAND_LIMIT
    {
        return Err(validation(
            "maxRunsPerCommand",
            format!("must be between 1 and {MAX_RUNS_PER_COMMAND_LIMIT}"),
        ));
    }
    if settings.terminal_background_opacity > 100 {
        return Err(validation(
            "terminalBackgroundOpacity",
            "must be between 0 and 100".to_owned(),
        ));
    }
    if let Some(path) = &settings.terminal_background_path
        && path.chars().count() > 4_096
    {
        return Err(validation(
            "terminalBackgroundPath",
            "must be at most 4096 characters".to_owned(),
        ));
    }
    Ok(settings)
}

fn validation(field: &'static str, message: String) -> RpcError {
    RpcError::new(ErrorCode::Validation, message).with_data(json!({ "field": field }))
}

fn map_storage_error(error: StorageError) -> RpcError {
    match error {
        StorageError::InvalidJson { entity, field, .. }
        | StorageError::InvalidEnum { entity, field, .. } => RpcError::new(
            ErrorCode::StorageFailure,
            "stored settings could not be decoded",
        )
        .with_data(json!({ "entity": entity, "field": field })),
        _ => RpcError::new(ErrorCode::StorageFailure, "settings storage failed"),
    }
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
