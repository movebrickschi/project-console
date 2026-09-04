//! SSH console end-to-end smoke test against a local russh echo server.
//!
//! Covers what unit tests cannot: a real daemon process registers a host,
//! opens an interactive session, streams sequenced terminal chunks over the
//! event pipeline, replays them through `ssh.attach`, and tears the session
//! down on `ssh.close`.

#![forbid(unsafe_code)]

use std::{
    fs,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use console_client::{ClientConfig, ConnectionState, DaemonClient};
use console_proto::{
    AckResult, AppPaths, AttachSshSessionParams, AttachSshSessionResult, CloseSshSessionParams,
    CreateHostParams, DomainEvent, EventNotification, EventTopic, HostResult,
    ListSshSessionsResult, OpenSshSessionParams, RpcMethod, ShutdownParams, SshAuthMethod,
    SshSessionId, SshSessionResult, SshSessionState, SubscribeParams, SubscribeResult,
};
use russh::keys::ssh_key;
use russh::server::{self, Auth, ChannelOpenHandle, Msg, Session};
use russh::{Channel, ChannelId};
use tokio::{net::TcpListener, sync::broadcast, time::Instant};
use uuid::Uuid;

struct TemporaryRoot(PathBuf);

impl TemporaryRoot {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "project-console-ssh-e2e-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("temporary root should be created");
        Self(path)
    }

    fn paths(&self) -> AppPaths {
        AppPaths::from_root(&self.0)
    }
}

impl Drop for TemporaryRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn workspace_binary(name: &str) -> PathBuf {
    let mut directory = std::env::current_exe().expect("test executable path should be available");
    directory.pop();
    directory.pop();
    let file = if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_owned()
    };
    let candidate = directory.join(file);
    assert!(
        candidate.is_file(),
        "{} is missing at {}; run `cargo test --workspace` or `cargo build -p console-daemon`",
        name,
        candidate.display()
    );
    candidate
}

async fn connect(paths: &AppPaths, label: &str) -> DaemonClient {
    let client = DaemonClient::spawn(
        ClientConfig::new(paths.clone(), label)
            .with_daemon_program(workspace_binary("project-console-daemon"))
            .with_request_timeout(Duration::from_secs(30)),
    );
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let status = client.status();
        if status.state == ConnectionState::Connected {
            return client;
        }
        assert!(
            Instant::now() < deadline,
            "{label} never connected: {status:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn generated_ed25519_key(comment: &str) -> ssh_key::PrivateKey {
    let mut seed = [0_u8; 32];
    getrandom::fill(&mut seed).expect("random seed should be available");
    let keypair = ssh_key::private::Ed25519Keypair::from_seed(&seed);
    ssh_key::PrivateKey::new(ssh_key::private::KeypairData::Ed25519(keypair), comment)
        .expect("generated key should be valid")
}

/// Writes an OpenSSH-format client key the daemon will authenticate with.
fn write_client_key(directory: &Path) -> PathBuf {
    let key = generated_ed25519_key("ssh-e2e-client");
    let encoded = key
        .to_openssh(ssh_key::LineEnding::LF)
        .expect("key should encode as OpenSSH");
    let path = directory.join("id_ed25519");
    fs::write(&path, encoded.as_bytes()).expect("client key should be written");
    path
}

/// Accepts any public key, greets on shell start, and echoes all input.
struct EchoHandler;

impl server::Handler for EchoHandler {
    type Error = russh::Error;

    async fn auth_publickey(
        &mut self,
        _user: &str,
        _public_key: &ssh_key::PublicKey,
    ) -> Result<Auth, Self::Error> {
        Ok(Auth::Accept)
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    async fn pty_request(
        &mut self,
        channel: ChannelId,
        _term: &str,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        _modes: &[(russh::Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        _col_width: u32,
        _row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        Ok(())
    }

    async fn shell_request(
        &mut self,
        channel: ChannelId,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.channel_success(channel)?;
        session.data(channel, b"welcome\r\n".to_vec())?;
        Ok(())
    }

    async fn data(
        &mut self,
        channel: ChannelId,
        data: &[u8],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(channel, data.to_vec())?;
        Ok(())
    }
}

/// Starts the echo server; the first `drop_first` connections are closed
/// before the version exchange, imitating an sshd shedding load under
/// `MaxStartups` pressure.
async fn start_echo_server(drop_first: usize) -> (SocketAddr, tokio::task::JoinHandle<()>) {
    let config = Arc::new(server::Config {
        keys: vec![generated_ed25519_key("ssh-e2e-host")],
        ..server::Config::default()
    });
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("test SSH server should bind");
    let address = listener.local_addr().expect("listener address");
    let task = tokio::spawn(async move {
        let mut dropped = 0_usize;
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            if dropped < drop_first {
                dropped += 1;
                drop(stream);
                continue;
            }
            let config = Arc::clone(&config);
            tokio::spawn(async move {
                if let Ok(session) = server::run_stream(config, stream, EchoHandler).await {
                    let _ = session.await;
                }
            });
        }
    });
    (address, task)
}

async fn wait_for_session_state(
    client: &DaemonClient,
    session_id: &SshSessionId,
    expected: SshSessionState,
) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let listed: ListSshSessionsResult = client
            .call_typed(RpcMethod::SshList, &serde_json::json!({}))
            .await
            .expect("ssh.list should succeed");
        let session = listed
            .items
            .iter()
            .find(|candidate| &candidate.id == session_id);
        if let Some(session) = session {
            assert_ne!(
                session.state,
                SshSessionState::Failed,
                "session failed: {:?}",
                session.error
            );
            if session.state == expected {
                return;
            }
        }
        assert!(
            Instant::now() < deadline,
            "session {session_id} never reached {expected:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

/// Accumulates `ssh.data` chunks for one session until `needle` shows up.
async fn wait_for_output(
    events: &mut broadcast::Receiver<EventNotification>,
    session_id: &SshSessionId,
    needle: &[u8],
) -> Vec<u8> {
    let deadline = Instant::now() + Duration::from_secs(15);
    let mut collected: Vec<u8> = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "terminal output never contained {:?}; collected so far: {:?}",
            String::from_utf8_lossy(needle),
            String::from_utf8_lossy(&collected)
        );
        let notification = tokio::time::timeout(remaining, events.recv())
            .await
            .expect("waiting for a daemon event timed out")
            .expect("the event stream should stay open");
        if let DomainEvent::SshData { chunk } = notification.event
            && &chunk.session_id == session_id
        {
            collected.extend(
                STANDARD
                    .decode(&chunk.data_base64)
                    .expect("chunk payload should be valid base64"),
            );
            if collected
                .windows(needle.len())
                .any(|window| window == needle)
            {
                return collected;
            }
        }
    }
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack
        .windows(needle.len())
        .any(|window| window == needle)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn ssh_sessions_stream_replay_and_close_end_to_end() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    let (server_address, server_task) = start_echo_server(0).await;
    let key_path = write_client_key(&root.0);

    let client = connect(&paths, "ssh-e2e").await;
    let mut events = client.subscribe_events();
    let _: SubscribeResult = client
        .call_typed(
            RpcMethod::EventsSubscribe,
            &SubscribeParams {
                topics: vec![EventTopic::Ssh],
                run_ids: Vec::new(),
            },
        )
        .await
        .expect("events.subscribe should succeed");

    // Key-file authentication keeps the OS credential store out of the test.
    let host: HostResult = client
        .call_typed(
            RpcMethod::HostsCreate,
            &CreateHostParams {
                name: "echo server".to_owned(),
                address: "127.0.0.1".to_owned(),
                port: server_address.port(),
                username: "tester".to_owned(),
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: Some(key_path.to_string_lossy().into_owned()),
                group: "e2e".to_owned(),
                tags: vec!["test".to_owned()],
                secret: None,
                sudo_secret: None,
            },
        )
        .await
        .expect("hosts.create should succeed");
    assert!(!host.host.has_secret);
    assert!(!host.host.has_sudo_secret);

    let opened: SshSessionResult = client
        .call_typed(
            RpcMethod::SshOpen,
            &OpenSshSessionParams {
                host_id: host.host.id.clone(),
                cols: 100,
                rows: 30,
            },
        )
        .await
        .expect("ssh.open should succeed");
    let session_id = opened.session.id.clone();
    assert_eq!(opened.session.state, SshSessionState::Connecting);

    // 1. The session connects and the shell greeting arrives as sequenced chunks.
    wait_for_session_state(&client, &session_id, SshSessionState::Connected).await;
    wait_for_output(&mut events, &session_id, b"welcome\r\n").await;

    // 2. Input reaches the remote side and its echo streams back.
    let payload = b"ping-e2e-42\n";
    let _: AckResult = client
        .call_typed(
            RpcMethod::SshWrite,
            &console_proto::WriteSshSessionParams {
                session_id: session_id.clone(),
                data_base64: STANDARD.encode(payload),
            },
        )
        .await
        .expect("ssh.write should succeed");
    wait_for_output(&mut events, &session_id, payload).await;

    // 3. Attach replays the whole scrollback in order from the beginning.
    let attach: AttachSshSessionResult = client
        .call_typed(
            RpcMethod::SshAttach,
            &AttachSshSessionParams {
                session_id: session_id.clone(),
                after_seq: None,
            },
        )
        .await
        .expect("ssh.attach should succeed");
    assert!(!attach.more);
    assert_eq!(attach.first_available_seq, Some(1));
    let mut previous_seq = 0;
    let mut replayed: Vec<u8> = Vec::new();
    for chunk in &attach.chunks {
        assert!(chunk.seq > previous_seq, "replay must be ordered");
        previous_seq = chunk.seq;
        replayed.extend(
            STANDARD
                .decode(&chunk.data_base64)
                .expect("replayed chunk should be valid base64"),
        );
    }
    assert!(contains(&replayed, b"welcome\r\n"));
    assert!(contains(&replayed, payload));

    // 4. Close removes the session from the daemon's list.
    let _: AckResult = client
        .call_typed(
            RpcMethod::SshClose,
            &CloseSshSessionParams {
                session_id: session_id.clone(),
            },
        )
        .await
        .expect("ssh.close should succeed");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let listed: ListSshSessionsResult = client
            .call_typed(RpcMethod::SshList, &serde_json::json!({}))
            .await
            .expect("ssh.list should succeed");
        if !listed.items.iter().any(|session| session.id == session_id) {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "closed session should leave the list"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let _: AckResult = client
        .call_typed(RpcMethod::SystemShutdown, &ShutdownParams { force: false })
        .await
        .expect("system.shutdown should succeed");
    client.stop();
    server_task.abort();
}

/// A busy sshd sheds connections at the version exchange; the daemon must
/// retry the handshake instead of failing the session on the first drop.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn handshake_retries_survive_transient_connection_drops() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    // Two dropped attempts followed by a healthy one: exactly the daemon's
    // retry budget of three attempts.
    let (server_address, server_task) = start_echo_server(2).await;
    let key_path = write_client_key(&root.0);

    let client = connect(&paths, "ssh-retry-e2e").await;
    let mut events = client.subscribe_events();
    let _: SubscribeResult = client
        .call_typed(
            RpcMethod::EventsSubscribe,
            &SubscribeParams {
                topics: vec![EventTopic::Ssh],
                run_ids: Vec::new(),
            },
        )
        .await
        .expect("events.subscribe should succeed");

    let host: HostResult = client
        .call_typed(
            RpcMethod::HostsCreate,
            &CreateHostParams {
                name: "flaky echo server".to_owned(),
                address: "127.0.0.1".to_owned(),
                port: server_address.port(),
                username: "tester".to_owned(),
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: Some(key_path.to_string_lossy().into_owned()),
                group: String::new(),
                tags: Vec::new(),
                secret: None,
                sudo_secret: None,
            },
        )
        .await
        .expect("hosts.create should succeed");

    let opened: SshSessionResult = client
        .call_typed(
            RpcMethod::SshOpen,
            &OpenSshSessionParams {
                host_id: host.host.id.clone(),
                cols: 80,
                rows: 24,
            },
        )
        .await
        .expect("ssh.open should succeed");
    let session_id = opened.session.id.clone();

    // The two dropped attempts cost one retry delay each; the session must
    // still come up and stream the greeting.
    wait_for_session_state(&client, &session_id, SshSessionState::Connected).await;
    wait_for_output(&mut events, &session_id, b"welcome\r\n").await;

    let _: AckResult = client
        .call_typed(
            RpcMethod::SshClose,
            &CloseSshSessionParams {
                session_id: session_id.clone(),
            },
        )
        .await
        .expect("ssh.close should succeed");
    let _: AckResult = client
        .call_typed(RpcMethod::SystemShutdown, &ShutdownParams { force: false })
        .await
        .expect("system.shutdown should succeed");
    client.stop();
    server_task.abort();
}
