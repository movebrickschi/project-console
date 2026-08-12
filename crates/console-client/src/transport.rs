//! Client half of the platform-local IPC transport.

use std::{io, time::Duration};

const RETRY_DELAY: Duration = Duration::from_millis(20);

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
        matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::WouldBlock
        ) || error.raw_os_error() == Some(ERROR_PIPE_BUSY)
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
        matches!(
            error.kind(),
            io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused
        )
    }
}

pub use platform::ClientStream;

/// Connects to the daemon endpoint, retrying transient unavailability.
pub(crate) async fn connect(endpoint: &str, timeout: Duration) -> io::Result<ClientStream> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        match platform::try_connect(endpoint) {
            Ok(stream) => return Ok(stream),
            Err(error) => {
                if !platform::is_retryable(&error) || tokio::time::Instant::now() >= deadline {
                    return Err(error);
                }
                tokio::time::sleep(RETRY_DELAY).await;
            }
        }
    }
}
