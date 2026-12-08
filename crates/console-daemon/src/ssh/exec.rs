//! One-shot SSH exec channels, separate from the interactive PTY.

use std::time::Duration;

use russh::{ChannelMsg, client::Handle};
use tokio::time::timeout;

use super::connect::TrustOnFirstUse;
use super::elevate::SUDO_REJECTED_MARKER;

pub(crate) struct ExecOutput {
    pub status: u32,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl ExecOutput {
    pub(crate) fn stdout_text(&self) -> String {
        String::from_utf8_lossy(&self.stdout).into_owned()
    }

    /// Everything the script wrote to stderr except the sudo-rejection
    /// marker, which is for the daemon rather than the operator.
    pub(crate) fn stderr_text(&self) -> String {
        let text = String::from_utf8_lossy(&self.stderr);
        if !text.contains(SUDO_REJECTED_MARKER) {
            return text.into_owned();
        }
        text.lines()
            .filter(|line| line.trim() != SUDO_REJECTED_MARKER)
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Whether the script reported that sudo turned the stored password down.
    pub(crate) fn sudo_rejected(&self) -> bool {
        String::from_utf8_lossy(&self.stderr)
            .lines()
            .any(|line| line.trim() == SUDO_REJECTED_MARKER)
    }
}

/// Most output one exec may return; anything larger is reported as an error.
const MAX_EXEC_OUTPUT_BYTES: usize = 2 * 1024 * 1024;

/// Quotes a value for POSIX `sh` single quotes.
pub(crate) fn posix_single_quote(value: &str) -> String {
    let mut quoted = String::from("'");
    for (index, part) in value.split('\'').enumerate() {
        if index > 0 {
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
    // A command killed by a signal (or a server that never reports a status)
    // sends no ExitStatus. Defaulting to 0 read that as success; 255 is what
    // OpenSSH's own client reports in the same situation.
    let mut status = 255_u32;
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Data { data }) => stdout.extend_from_slice(&data),
            Some(ChannelMsg::ExtendedData { data, .. }) => stderr.extend_from_slice(&data),
            Some(ChannelMsg::ExitStatus { exit_status }) => status = exit_status,
            Some(ChannelMsg::Eof) => {}
            Some(ChannelMsg::Close) | None => break,
            Some(_) => {}
        }
        if stdout.len() + stderr.len() > MAX_EXEC_OUTPUT_BYTES {
            // Handing back a cut-off result would let callers parse half a
            // listing (or treat a truncated file as whole) without knowing.
            let _ = channel.close().await;
            return Err(format!(
                "remote command output exceeded {} MiB",
                MAX_EXEC_OUTPUT_BYTES / (1024 * 1024)
            ));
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
    use super::{ExecOutput, SUDO_REJECTED_MARKER, posix_single_quote};

    #[test]
    fn the_rejection_marker_is_seen_by_the_daemon_and_hidden_from_the_operator() {
        let output = ExecOutput {
            status: 1,
            stdout: Vec::new(),
            stderr: format!(
                "Sorry, try again.\n{SUDO_REJECTED_MARKER}\nsudo: 1 incorrect password attempt\n"
            )
            .into_bytes(),
        };
        assert!(output.sudo_rejected());
        assert_eq!(
            output.stderr_text(),
            "Sorry, try again.\nsudo: 1 incorrect password attempt"
        );

        let plain = ExecOutput {
            status: 1,
            stdout: Vec::new(),
            stderr: b"kill: permission denied\n".to_vec(),
        };
        assert!(!plain.sudo_rejected());
        assert_eq!(plain.stderr_text(), "kill: permission denied\n");
    }

    #[test]
    fn quotes_values_that_contain_spaces_and_quotes() {
        assert_eq!(posix_single_quote("abc"), "'abc'");
        assert_eq!(posix_single_quote("a b"), "'a b'");
        assert_eq!(posix_single_quote("a'b"), "'a'\\''b'");
    }

    #[test]
    fn keeps_leading_and_lone_quotes() {
        assert_eq!(posix_single_quote("'abc"), "''\\''abc'");
        assert_eq!(posix_single_quote("'"), "''\\'''");
        assert_eq!(posix_single_quote("''"), "''\\'''\\'''");
        assert_eq!(posix_single_quote(""), "''");
    }
}
