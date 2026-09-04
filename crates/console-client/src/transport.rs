//! Client half of the platform-local IPC transport.

use std::{io, time::Duration};

const RETRY_DELAY: Duration = Duration::from_millis(20);
/// How long a connect keeps retrying an endpoint that is not there at all.
///
/// The daemon re-arms its listener right after each accept, so a healthy daemon
/// can still be missed for the width of that gap — but only for that long. A
/// record left behind by a daemon that is gone looks exactly the same, and
/// naming the endpoint after the daemon's pid means it will never come back, so
/// spending the whole timeout on it would add seconds to every cold start.
const ABSENT_TIMEOUT: Duration = Duration::from_millis(400);

#[cfg(windows)]
mod platform {
    use std::io;

    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};

    pub type ClientStream = NamedPipeClient;

    /// Windows reports `ERROR_PIPE_BUSY` as an uncategorized error.
    const ERROR_PIPE_BUSY: i32 = 231;

    pub(super) fn try_connect(endpoint: &str) -> io::Result<ClientStream> {
        ClientOptions::new().open(endpoint)
    }

    pub(super) fn is_retryable(error: &io::Error) -> bool {
        is_absent(error)
            || error.kind() == io::ErrorKind::WouldBlock
            || error.raw_os_error() == Some(ERROR_PIPE_BUSY)
    }

    /// No pipe instance exists, as opposed to one existing but being busy.
    pub(super) fn is_absent(error: &io::Error) -> bool {
        error.kind() == io::ErrorKind::NotFound
    }
}

#[cfg(unix)]
mod platform {
    use std::io;

    use tokio::net::UnixStream;

    pub type ClientStream = UnixStream;

    pub(super) fn try_connect(endpoint: &str) -> io::Result<ClientStream> {
        // `UnixStream::connect` is async only to await writability; a local
        // socket connect either succeeds or fails immediately.
        std::os::unix::net::UnixStream::connect(endpoint)
            .and_then(|stream| {
                stream.set_nonblocking(true)?;
                Ok(stream)
            })
            .and_then(UnixStream::from_std)
    }

    pub(super) fn is_retryable(error: &io::Error) -> bool {
        is_absent(error)
    }

    /// The socket file is gone, or nothing is accepting on it any more.
    pub(super) fn is_absent(error: &io::Error) -> bool {
        matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
        )
    }
}

pub use platform::ClientStream;

/// Connects to the daemon endpoint, retrying transient unavailability.
pub(crate) async fn connect(endpoint: &str, timeout: Duration) -> io::Result<ClientStream> {
    let started = tokio::time::Instant::now();
    let deadline = started + timeout;
    let absent_deadline = started + ABSENT_TIMEOUT.min(timeout);
    loop {
        match platform::try_connect(endpoint) {
            Ok(stream) => return Ok(stream),
            Err(error) => {
                let now = tokio::time::Instant::now();
                let give_up = if platform::is_absent(&error) {
                    now >= absent_deadline
                } else {
                    now >= deadline
                };
                if !platform::is_retryable(&error) || give_up {
                    return Err(error);
                }
                tokio::time::sleep(RETRY_DELAY).await;
            }
        }
    }
}
