//! Platform-local IPC transport.

use std::process;

use crate::AppPaths;

/// Produces a per-start endpoint name that is published through `runtime.json`.
pub(crate) fn endpoint_for(paths: &AppPaths, token: &str) -> String {
    let token_prefix = token.chars().take(16).collect::<String>();

    #[cfg(windows)]
    {
        let _ = paths;
        format!(r"\\.\pipe\project-console-{}-{token_prefix}", process::id())
    }

    #[cfg(unix)]
    {
        paths
            .runtime_directory()
            .join(format!("daemon-{}-{token_prefix}.sock", process::id()))
            .to_string_lossy()
            .into_owned()
    }
}

#[cfg(windows)]
mod platform {
    use std::io;

    use tokio::net::windows::named_pipe::{NamedPipeServer, ServerOptions};
    #[cfg(test)]
    use tokio::{
        net::windows::named_pipe::{ClientOptions, NamedPipeClient},
        time::{Duration, sleep},
    };
    use tracing::warn;

    use crate::DaemonResult;

    pub(crate) type ServerStream = NamedPipeServer;
    #[cfg(test)]
    pub(crate) type ClientStream = NamedPipeClient;

    pub(crate) struct LocalListener {
        endpoint: String,
        pending: Option<NamedPipeServer>,
    }

    impl LocalListener {
        pub(crate) fn bind(endpoint: &str) -> DaemonResult<Self> {
            let pending = create_server(endpoint, true)?;
            Ok(Self {
                endpoint: endpoint.to_owned(),
                pending: Some(pending),
            })
        }

        pub(crate) async fn accept(&mut self) -> DaemonResult<ServerStream> {
            // A failed accept must leave the listener usable, so a missing
            // pending instance is recreated instead of panicking.
            let pending = match self.pending.take() {
                Some(pending) => pending,
                None => create_server(&self.endpoint, false)?,
            };
            if let Err(error) = pending.connect().await {
                self.pending = Some(pending);
                return Err(error.into());
            }
            match create_server(&self.endpoint, false) {
                Ok(next) => self.pending = Some(next),
                // The accepted client stays valid; the next accept retries the
                // instance rather than dropping a connection that already works.
                Err(error) => warn!(%error, "failed to pre-create the next pipe instance"),
            }
            Ok(pending)
        }
    }

    fn create_server(endpoint: &str, first: bool) -> io::Result<NamedPipeServer> {
        let mut options = ServerOptions::new();
        options
            .first_pipe_instance(first)
            .reject_remote_clients(true);
        options.create(endpoint)
    }

    #[cfg(test)]
    pub(crate) async fn connect(endpoint: &str) -> DaemonResult<ClientStream> {
        let mut last_error = None;
        for _ in 0..100 {
            match ClientOptions::new().open(endpoint) {
                Ok(client) => return Ok(client),
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::WouldBlock
                    ) || error.raw_os_error() == Some(231) =>
                {
                    // Windows reports ERROR_PIPE_BUSY as `Uncategorized`.
                    last_error = Some(error);
                    sleep(Duration::from_millis(10)).await;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err(last_error
            .unwrap_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "named pipe unavailable"))
            .into())
    }

    pub(crate) fn cleanup_endpoint(_endpoint: &str) {}

    #[cfg(test)]
    mod tests {
        use super::*;

        #[tokio::test]
        async fn accept_recreates_a_missing_pending_instance() {
            let endpoint = format!(
                r"\\.\pipe\project-console-transport-test-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            );
            let mut listener = LocalListener::bind(&endpoint).expect("listener should bind");
            // Stands in for an accept that failed before pre-creating the next
            // instance.
            listener.pending = None;

            let client_endpoint = endpoint.clone();
            let client = tokio::spawn(async move { connect(&client_endpoint).await });

            listener
                .accept()
                .await
                .expect("accept should recover from a missing pending instance");
            client
                .await
                .expect("client task should finish")
                .expect("client should connect to the recreated instance");
        }
    }
}

#[cfg(unix)]
mod platform {
    #[cfg(test)]
    use std::io;
    use std::{fs, os::unix::fs::PermissionsExt, path::Path};

    use tokio::net::{UnixListener, UnixStream};

    use crate::DaemonResult;

    pub(crate) type ServerStream = UnixStream;
    #[cfg(test)]
    pub(crate) type ClientStream = UnixStream;

    pub(crate) struct LocalListener {
        listener: UnixListener,
    }

    impl LocalListener {
        pub(crate) fn bind(endpoint: &str) -> DaemonResult<Self> {
            let path = Path::new(endpoint);
            if path.exists() {
                fs::remove_file(path)?;
            }
            let listener = UnixListener::bind(path)?;
            fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            Ok(Self { listener })
        }

        pub(crate) async fn accept(&mut self) -> DaemonResult<ServerStream> {
            let (stream, _) = self.listener.accept().await?;
            Ok(stream)
        }
    }

    #[cfg(test)]
    pub(crate) async fn connect(endpoint: &str) -> DaemonResult<ClientStream> {
        let mut last_error = None;
        for _ in 0..100 {
            match UnixStream::connect(endpoint).await {
                Ok(stream) => return Ok(stream),
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    last_error = Some(error);
                    tokio::time::sleep(tokio::time::Duration::from_millis(10)).await;
                }
                Err(error) => return Err(error.into()),
            }
        }
        Err(last_error
            .unwrap_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "socket unavailable"))
            .into())
    }

    pub(crate) fn cleanup_endpoint(endpoint: &str) {
        let path = Path::new(endpoint);
        if path.exists() {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(test)]
pub(crate) use platform::{ClientStream, connect};
pub(crate) use platform::{LocalListener, ServerStream, cleanup_endpoint};
