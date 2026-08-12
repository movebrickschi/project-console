//! Registers the desktop app to start when the user logs in.
//!
//! The GUI is the entry that gets registered rather than the daemon: it starts
//! the sidecar itself, and unlike the console-subsystem daemon it opens no
//! console window at login.

use std::{env, path::PathBuf};

use serde::Serialize;
use tracing::debug;

/// Value name under the per-user `Run` key.
#[cfg(windows)]
const ENTRY_NAME: &str = "ProjectConsole";
#[cfg(windows)]
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Why a login entry could not be written, in terms the GUI can show.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AutostartError {
    pub message: String,
    /// True when this platform has no implementation at all, so the GUI can
    /// explain the setting rather than report a transient failure.
    pub unsupported: bool,
}

impl AutostartError {
    fn failed(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            unsupported: false,
        }
    }

    #[cfg(not(windows))]
    fn unsupported() -> Self {
        Self {
            message: "登录自启动目前只在 Windows 上实现".to_owned(),
            unsupported: true,
        }
    }
}

fn executable() -> Result<PathBuf, AutostartError> {
    env::current_exe()
        .map_err(|error| AutostartError::failed(format!("无法定位当前程序路径：{error}")))
}

/// Adds or removes the login entry so it matches `enabled`.
#[cfg(windows)]
pub fn apply(enabled: bool) -> Result<(), AutostartError> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    let current_user = RegKey::predef(HKEY_CURRENT_USER);
    let (run, _) = current_user
        .create_subkey(RUN_KEY)
        .map_err(|error| AutostartError::failed(format!("无法打开登录启动项注册表：{error}")))?;

    if !enabled {
        return match run.delete_value(ENTRY_NAME) {
            Ok(()) => {
                debug!("removed the login entry");
                Ok(())
            }
            // Already absent, which is the state that was asked for.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(AutostartError::failed(format!(
                "无法删除登录启动项：{error}"
            ))),
        };
    }

    // Quoted so a path containing spaces is not split into program plus args.
    let command = format!("\"{}\"", executable()?.display());
    run.set_value(ENTRY_NAME, &command)
        .map_err(|error| AutostartError::failed(format!("无法写入登录启动项：{error}")))?;
    debug!(%command, "registered the login entry");
    Ok(())
}

#[cfg(not(windows))]
pub fn apply(enabled: bool) -> Result<(), AutostartError> {
    if !enabled {
        // Nothing was ever registered, so there is nothing to undo.
        return Ok(());
    }
    Err(AutostartError::unsupported())
}

/// Reports whether a login entry pointing at this executable exists.
#[cfg(windows)]
pub fn is_enabled() -> Result<bool, AutostartError> {
    use winreg::{RegKey, enums::HKEY_CURRENT_USER};

    let current_user = RegKey::predef(HKEY_CURRENT_USER);
    let Ok(run) = current_user.open_subkey(RUN_KEY) else {
        return Ok(false);
    };
    let stored: String = match run.get_value(ENTRY_NAME) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => {
            return Err(AutostartError::failed(format!(
                "无法读取登录启动项：{error}"
            )));
        }
    };
    let expected = format!("\"{}\"", executable()?.display());
    Ok(stored.trim() == expected)
}

#[cfg(not(windows))]
pub fn is_enabled() -> Result<bool, AutostartError> {
    Ok(false)
}
