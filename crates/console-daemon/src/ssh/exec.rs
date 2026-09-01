//! One-shot SSH exec channels, separate from the interactive PTY.

use std::time::Duration;

use russh::{ChannelMsg, client::Handle};
use tokio::time::timeout;

use super::connect::TrustOnFirstUse;

pub(crate) struct ExecOutput {
    pub status: u32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl ExecOutput {
    pub(crate) fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }
}

/// Quotes a value for POSIX `sh` single quotes.
pub(crate) fn posix_single_quote(value: &str) -> String {
    let mut quoted = String::from("'");
    for part in value.split('\'') {
        if quoted.len() > 1 {
            quoted.push_str("'\\''");
        }
        quoted.push_str(part);
    }
    quoted.push('\'');
    quoted
}

/// Runs `command` and optionally writes `stdin` before sending EOF.
pub(crate) async fn exec_command(
    handle: &Handle<TrustOnFirstUse>,
    command: &str,
    stdin: Option<&[u8]>,
    budget: Duration,
) -> Result<ExecOutput, String> {
    timeout(budget, exec_inner(handle, command, stdin))
        .await
        .map_err(|_| format!("remote command timed out after {}s", budget.as_secs()))?
}

async fn exec_inner(
    handle: &Handle<TrustOnFirstUse>,
    command: &str,
    stdin: Option<&[u8]>,
) -> Result<ExecOutput, String> {
    let mut channel = handle
        .channel_open_session()
        .await
        .map_err(|error| format!("opening an exec channel failed: {error}"))?;
    channel
        .exec(true, command)
        .await
        .map_err(|error| format!("starting the remote command failed: {error}"))?;
    if let Some(bytes) = stdin {
        channel
            .data(bytes)
            .await
            .map_err(|error| format!("writing command input failed: {error}"))?;
    }
    let _ = channel.eof().await;

    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut status = 0_u32;
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Data { data }) => stdout.extend_from_slice(&data),
            Some(ChannelMsg::ExtendedData { data, .. }) => stderr.extend_from_slice(&data),
            Some(ChannelMsg::ExitStatus { exit_status }) => status = exit_status,
            Some(ChannelMsg::Eof) => {}
            Some(ChannelMsg::Close) | None => break,
            Some(_) => {}
        }
        if stdout.len() + stderr.len() > 2 * 1024 * 1024 {
            break;
        }
    }
    Ok(ExecOutput {
        status,
        stdout,
        stderr,
    })
}

#[cfg(test)]
mod tests {
    use super::posix_single_quote;

    #[test]
    fn quotes_values_that_contain_spaces_and_quotes() {
        assert_eq!(posix_single_quote("abc"), "'abc'");
        assert_eq!(posix_single_quote("a b"), "'a b'");
        assert_eq!(posix_single_quote("a'b"), "'a'\\''b'");
    }
}
