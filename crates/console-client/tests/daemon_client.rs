#![forbid(unsafe_code)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::{Duration, SystemTime},
};

use console_client::{ClientConfig, ClientError, ConnectionState, DaemonClient};
use console_daemon::RunningDaemon;
use console_proto::{
    AppPaths, ConnectionStatus, CreateProjectParams, EmptyParams, ErrorCode, EventTopic,
    GetProjectParams, HelloParams, PROTOCOL_VERSION, ProjectArchiveFilter, ProjectId, ProjectSort,
    RpcMethod, ShutdownParams, SubscribeParams, SubscribeResult, SystemInfoResult,
};
use serde_json::json;
use tokio::time::Instant;
use uuid::Uuid;

struct TemporaryRoot(PathBuf);

impl TemporaryRoot {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "project-console-client-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        fs::create_dir_all(&path).expect("temporary root should be created");
        Self(path)
    }

    fn paths(&self) -> AppPaths {
        AppPaths::from_root(&self.0)
    }

    fn project(&self) -> PathBuf {
        let path = self.0.join("project");
        fs::create_dir_all(&path).expect("project directory should be created");
        path
    }
}

impl Drop for TemporaryRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Locates the daemon binary produced by the workspace build.
fn daemon_binary() -> PathBuf {
    let mut directory = std::env::current_exe().expect("test executable path should be available");
    directory.pop(); // deps
    directory.pop(); // debug | release
    let name = if cfg!(windows) {
        "project-console-daemon.exe"
    } else {
        "project-console-daemon"
    };
    let candidate = directory.join(name);
    assert!(
        candidate.is_file(),
        "daemon binary is missing at {}; run `cargo build -p console-daemon` or `cargo test --workspace`",
        candidate.display()
    );
    assert_fixture_is_current(&candidate);
    candidate
}

/// Fails loudly when the daemon binary predates the daemon sources.
///
/// `cargo test -p console-client` only builds console-daemon as a library, so a
/// stale binary from an earlier build silently becomes the fixture and every
/// assertion about new daemon behaviour reads as a product bug.
fn assert_fixture_is_current(binary: &Path) {
    let Ok(built_at) = fs::metadata(binary).and_then(|metadata| metadata.modified()) else {
        return;
    };
    let sources = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates directory")
        .join("console-daemon/src");
    let Some(changed_at) = newest_modification(&sources) else {
        return;
    };
    assert!(
        built_at >= changed_at,
        "the daemon binary at {} is older than crates/console-daemon/src; \
         run `cargo build -p console-daemon` or `cargo test --workspace`",
        binary.display()
    );
}

fn newest_modification(directory: &Path) -> Option<SystemTime> {
    let mut newest = None;
    let mut pending = vec![directory.to_path_buf()];
    while let Some(current) = pending.pop() {
        for entry in fs::read_dir(current).ok()?.filter_map(Result::ok) {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
                continue;
            }
            let modified = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok();
            newest = newest.max(modified);
        }
    }
    newest
}

/// An endpoint of the right shape for the platform that nothing is bound to.
fn dead_endpoint() -> String {
    let unique = Uuid::new_v4();
    if cfg!(windows) {
        format!(r"\\.\pipe\project-console-nonexistent-{unique}")
    } else {
        std::env::temp_dir()
            .join(format!("project-console-nonexistent-{unique}.sock"))
            .to_string_lossy()
            .into_owned()
    }
}

async fn wait_for_status(
    client: &DaemonClient,
    label: &str,
    predicate: impl Fn(&ConnectionStatus) -> bool,
) -> ConnectionStatus {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let status = client.status();
        if predicate(&status) {
            return status;
        }
        assert!(
            Instant::now() < deadline,
            "connection status never satisfied {label}: {status:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn connects_correlates_requests_and_forwards_notifications() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    let daemon = RunningDaemon::start(paths.clone())
        .await
        .expect("daemon should start");

    let client = DaemonClient::spawn(ClientConfig::new(paths.clone(), "client-test"));
    let mut events = client.subscribe_events();
    let mut statuses = client.subscribe_status();
    let connected = wait_for_status(&client, "connected", |status| {
        status.state == ConnectionState::Connected
    })
    .await;
    assert_eq!(connected.protocol_version, Some(PROTOCOL_VERSION));
    assert_eq!(connected.daemon_pid, Some(daemon.runtime_info().pid));
    assert!(connected.session_id.is_some());
    assert!(!connected.incompatible);
    assert!(
        !serde_json::to_string(&connected)
            .expect("status should serialize")
            .contains(&daemon.runtime_info().token),
        "the session token must never reach the WebView status payload"
    );

    // The handshake is owned by the client; the GUI can never replay it.
    let replay = client
        .call(
            RpcMethod::SystemHello,
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "clientVersion": "replay",
                "token": "stolen",
            }),
        )
        .await;
    assert!(
        matches!(replay, Err(ClientError::Protocol(_))),
        "{replay:?}"
    );

    let info: SystemInfoResult = client
        .call_typed(RpcMethod::SystemInfo, &EmptyParams {})
        .await
        .expect("system.info should succeed");
    assert_eq!(info.info.protocol_version, PROTOCOL_VERSION);
    assert_eq!(info.info.pid, daemon.runtime_info().pid);

    // Concurrent requests must never cross-correlate.
    let mut tasks = Vec::new();
    for index in 0..16 {
        let client = client.clone();
        tasks.push(tokio::spawn(async move {
            if index % 2 == 0 {
                let value = client
                    .call(RpcMethod::SystemPing, json!({}))
                    .await
                    .expect("ping should succeed");
                assert!(value["serverTime"].is_string(), "{value}");
            } else {
                let value = client
                    .call(
                        RpcMethod::ProjectsList,
                        serde_json::to_value(console_proto::ListProjectsParams {
                            query: None,
                            tags: Vec::new(),
                            archived: ProjectArchiveFilter::All,
                            sort: ProjectSort::Name,
                            descending: false,
                            offset: 0,
                            limit: 50,
                        })
                        .expect("params should serialize"),
                    )
                    .await
                    .expect("projects.list should succeed");
                assert!(value["items"].is_array(), "{value}");
            }
        }));
    }
    for task in tasks {
        task.await.expect("concurrent request should finish");
    }

    let subscription: SubscribeResult = client
        .call_typed(
            RpcMethod::EventsSubscribe,
            &SubscribeParams {
                topics: vec![EventTopic::Projects, EventTopic::Daemon],
                run_ids: Vec::new(),
            },
        )
        .await
        .expect("events.subscribe should succeed");

    let health = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("a daemon health notification should arrive")
        .expect("event channel should stay open");
    assert_eq!(health.subscription_id, subscription.subscription_id);
    assert!(matches!(
        health.event,
        console_proto::DomainEvent::DaemonHealth { .. }
    ));

    let created: console_proto::ProjectResult = client
        .call_typed(
            RpcMethod::ProjectsCreate,
            &CreateProjectParams {
                name: "Client project".to_owned(),
                root_path: root.project().to_string_lossy().into_owned(),
                description: String::new(),
                tags: Vec::new(),
            },
        )
        .await
        .expect("projects.create should succeed");

    let notification = tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("a project notification should arrive")
        .expect("event channel should stay open");
    assert_eq!(notification.topic, "projects");
    match notification.event {
        console_proto::DomainEvent::ProjectCreated { project } => {
            assert_eq!(project.id, created.project.id);
        }
        other => panic!("unexpected event: {other:?}"),
    }

    // Daemon errors keep their stable code on the way to the caller.
    let missing = client
        .call_typed::<_, console_proto::ProjectResult>(
            RpcMethod::ProjectsGet,
            &GetProjectParams {
                project_id: ProjectId::new("does-not-exist"),
            },
        )
        .await;
    match missing {
        Err(ClientError::Rpc(error)) => assert_eq!(error.code, ErrorCode::NotFound.value()),
        other => panic!("expected a not-found error: {other:?}"),
    }

    // A status stream reaches the GUI for every transition.
    let mut saw_connected = false;
    while let Ok(status) = statuses.try_recv() {
        saw_connected |= status.state == ConnectionState::Connected;
    }
    assert!(saw_connected, "status transitions must be observable");

    daemon.shutdown().await.expect("daemon should stop");
    let reconnecting = wait_for_status(&client, "reconnecting", |status| {
        status.state != ConnectionState::Connected
    })
    .await;
    assert!(matches!(
        reconnecting.state,
        ConnectionState::Reconnecting | ConnectionState::Unavailable
    ));

    let disconnected = client.call(RpcMethod::SystemPing, json!({})).await;
    assert!(
        matches!(
            disconnected,
            Err(ClientError::Disconnected | ClientError::Timeout(_) | ClientError::Rpc(_))
        ),
        "{disconnected:?}"
    );
    client.stop();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn launches_the_sidecar_and_leaves_it_running_after_the_client_stops() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    let client = DaemonClient::spawn(
        ClientConfig::new(paths.clone(), "launch-test")
            .with_daemon_program(daemon_binary())
            .with_request_timeout(Duration::from_secs(20)),
    );

    let connected = wait_for_status(&client, "connected", |status| {
        status.state == ConnectionState::Connected
    })
    .await;
    let daemon_pid = connected
        .daemon_pid
        .expect("the sidecar pid should be known");
    assert_ne!(
        daemon_pid,
        std::process::id(),
        "the daemon must be its own process"
    );
    assert!(paths.runtime_file().is_file());

    // Stopping the GUI client must never stop the daemon.
    client.stop();
    tokio::time::sleep(Duration::from_millis(200)).await;

    let observer = DaemonClient::spawn(ClientConfig::new(paths.clone(), "observer"));
    let observed = wait_for_status(&observer, "connected", |status| {
        status.state == ConnectionState::Connected
    })
    .await;
    assert_eq!(observed.daemon_pid, Some(daemon_pid));

    let acknowledged = observer
        .call_typed::<_, console_proto::AckResult>(
            RpcMethod::SystemShutdown,
            &ShutdownParams { force: true },
        )
        .await
        .expect("shutdown should be acknowledged");
    assert!(acknowledged.accepted);
    observer.stop();

    let deadline = Instant::now() + Duration::from_secs(15);
    while paths.runtime_file().exists() {
        assert!(
            Instant::now() < deadline,
            "the sidecar did not clean up its runtime record"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_detached_sidecar_records_its_own_diagnostics() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    // The launcher gives the sidecar null stdio, so a file is the only place
    // its startup and shutdown can be observed after the fact.
    let client = DaemonClient::spawn(
        ClientConfig::new(paths.clone(), "diagnostics-test")
            .with_daemon_program(daemon_binary())
            .with_request_timeout(Duration::from_secs(20)),
    );
    wait_for_status(&client, "connected", |status| {
        status.state == ConnectionState::Connected
    })
    .await;

    let log_file = paths
        .log_directory()
        .join(console_daemon::DIAGNOSTICS_LOG_FILE);
    let started = fs::read_to_string(&log_file).expect("the diagnostics log should exist");
    assert!(
        started.contains("daemon IPC server is ready"),
        "startup was not recorded: {started}"
    );

    client
        .call_typed::<_, console_proto::AckResult>(
            RpcMethod::SystemShutdown,
            &ShutdownParams { force: true },
        )
        .await
        .expect("shutdown should be acknowledged");
    client.stop();

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let stopped = fs::read_to_string(&log_file).unwrap_or_default();
        if stopped.contains("daemon IPC server stopped") {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "shutdown was never recorded: {stopped}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_daemon_killed_outright_is_reported_on_the_next_start() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    paths.prepare().expect("paths should be prepared");

    // Started here rather than through the client so the test keeps a handle it
    // can terminate; the sidecar still gets the null stdio the GUI gives it.
    let mut doomed = Command::new(daemon_binary())
        .env("PROJECT_CONSOLE_DATA_DIR", paths.data_directory())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the daemon binary should start");
    let doomed_pid = doomed.id();

    // The marker is claimed just after the runtime record is published, so
    // waiting only for the latter would aim the kill at the gap between them
    // and leave nothing behind for the next start to find.
    let marker = paths
        .runtime_directory()
        .join(console_daemon::SESSION_RECORD_FILE);
    let deadline = Instant::now() + Duration::from_secs(20);
    while !paths.runtime_file().is_file() || !marker.is_file() {
        assert!(
            Instant::now() < deadline,
            "the daemon never finished announcing itself"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // TerminateProcess runs none of the daemon's own shutdown code, which is
    // exactly why the marker on disk has to be what notices.
    doomed.kill().expect("the daemon should be killable");
    doomed.wait().expect("the daemon should be reaped");

    let client = DaemonClient::spawn(
        ClientConfig::new(paths.clone(), "unclean-exit-test")
            .with_daemon_program(daemon_binary())
            .with_request_timeout(Duration::from_secs(20)),
    );
    wait_for_status(&client, "connected", |status| {
        status.state == ConnectionState::Connected
    })
    .await;

    let log = fs::read_to_string(
        paths
            .log_directory()
            .join(console_daemon::DIAGNOSTICS_LOG_FILE),
    )
    .expect("the diagnostics log should exist");
    assert!(
        log.contains("did not shut down cleanly"),
        "the killed session went unreported: {log}"
    );
    assert!(
        log.contains(&doomed_pid.to_string()),
        "the report must name the process that vanished: {log}"
    );

    client
        .call_typed::<_, console_proto::AckResult>(
            RpcMethod::SystemShutdown,
            &ShutdownParams { force: true },
        )
        .await
        .expect("shutdown should be acknowledged");
    client.stop();

    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let closed = fs::read_to_string(&marker).unwrap_or_default();
        if closed.contains("\"endedAt\"") {
            assert!(
                closed.contains("orderly shutdown"),
                "a clean stop must record why: {closed}"
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the orderly shutdown never closed the session marker: {closed}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reports_incompatible_protocol_and_missing_daemons() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    paths.prepare().expect("paths should be prepared");

    let unavailable = DaemonClient::spawn(ClientConfig::new(paths.clone(), "missing-test"));
    let status = wait_for_status(&unavailable, "reconnecting", |status| {
        status.attempt > 0 && status.message.is_some()
    })
    .await;
    assert_eq!(status.state, ConnectionState::Reconnecting);
    assert!(!status.incompatible);
    let call = unavailable.call(RpcMethod::SystemPing, json!({})).await;
    assert!(matches!(call, Err(ClientError::Disconnected)), "{call:?}");
    assert_eq!(
        call.expect_err("call must fail").to_rpc_error().code,
        ErrorCode::ServerUnavailable.value()
    );
    unavailable.stop();

    // A record left behind by a daemon that is gone names an endpoint nobody
    // answers, so the protocol version it claims means nothing. Reporting it as
    // an incompatibility would wedge the GUI until someone deleted the file by
    // hand; the client has to look straight past it instead.
    fs::write(
        paths.runtime_file(),
        serde_json::to_vec(&json!({
            "schemaVersion": 1,
            "protocolVersion": PROTOCOL_VERSION + 7,
            "pid": std::process::id(),
            "endpoint": dead_endpoint(),
            "token": "unused",
            "startedAt": "2026-07-30T00:00:00Z",
        }))
        .expect("runtime record should serialize"),
    )
    .expect("runtime record should be written");

    let stale = DaemonClient::spawn(ClientConfig::new(paths.clone(), "stale-record-test"));
    let status = wait_for_status(&stale, "past the stale record", |status| {
        status.attempt > 0 && status.message.is_some()
    })
    .await;
    assert!(!status.incompatible, "{status:?}");
    stale.stop();

    // A daemon that answers is authoritative, and a version it cannot share is
    // a real incompatibility.
    let daemon = RunningDaemon::start(paths.clone())
        .await
        .expect("daemon should start");
    let mut published: serde_json::Value =
        serde_json::to_value(daemon.runtime_info()).expect("the published record should serialize");
    published["protocolVersion"] = json!(PROTOCOL_VERSION + 7);
    fs::write(
        paths.runtime_file(),
        serde_json::to_vec(&published).expect("runtime record should serialize"),
    )
    .expect("runtime record should be written");

    let incompatible = DaemonClient::spawn(ClientConfig::new(paths, "incompatible-test"));
    let status = wait_for_status(&incompatible, "incompatible", |status| status.incompatible).await;
    assert_eq!(status.state, ConnectionState::Unavailable);
    assert_eq!(status.protocol_version, Some(PROTOCOL_VERSION + 7));
    assert!(
        status
            .message
            .as_deref()
            .is_some_and(|message| message.contains("incompatible")),
        "{status:?}"
    );
    incompatible.stop();
    daemon.shutdown().await.expect("daemon should stop cleanly");

    // The typed handshake parameters stay part of the contract used above.
    let _ = HelloParams {
        protocol_version: PROTOCOL_VERSION,
        client_version: "unused".to_owned(),
        token: String::new(),
    };
}
