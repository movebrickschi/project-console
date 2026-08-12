#![forbid(unsafe_code)]

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use console_daemon::{AppPaths, RunningDaemon};
use console_proto::{
    CommandId, CreateCommandParams, CreateProjectParams, ErrorCode, EventTopic, ExecutionMode,
    GetRunParams, HelloParams, JsonRpcRequest, PROTOCOL_VERSION, ProjectId, RestartPolicy,
    RpcMethod, Run, RunId, ShutdownParams, StartRunParams, SubscribeParams, SubscriptionId,
    TailLogsParams, TailLogsResult, UnsubscribeParams,
};
use serde::Serialize;
use serde_json::Value;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf},
    time::Instant,
};
use uuid::Uuid;

#[cfg(windows)]
type ClientStream = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type ClientStream = tokio::net::UnixStream;

struct TemporaryRoot(PathBuf);

impl TemporaryRoot {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "project-console-event-integration-{}-{}",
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

/// A client that keeps notifications and responses apart on one connection.
struct TestClient {
    reader: BufReader<ReadHalf<ClientStream>>,
    writer: WriteHalf<ClientStream>,
    next_id: i64,
    notifications: Vec<Value>,
}

impl TestClient {
    async fn connect(endpoint: &str) -> Self {
        let stream = connect(endpoint)
            .await
            .expect("client should connect to daemon");
        let (reader, writer) = tokio::io::split(stream);
        Self {
            reader: BufReader::new(reader),
            writer,
            next_id: 1,
            notifications: Vec::new(),
        }
    }

    async fn read_frame(&mut self) -> Option<Value> {
        let mut frame = Vec::new();
        let read = self
            .reader
            .read_until(b'\n', &mut frame)
            .await
            .expect("frame should be read");
        if read == 0 {
            return None;
        }
        Some(serde_json::from_slice(&frame).expect("frame should be JSON"))
    }

    async fn call<P: Serialize>(&mut self, method: RpcMethod, params: P) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        let request = JsonRpcRequest::new(id, method.as_str(), params);
        let mut bytes = serde_json::to_vec(&request).expect("request should serialize");
        bytes.push(b'\n');
        self.writer
            .write_all(&bytes)
            .await
            .expect("request should be written");
        loop {
            let frame = self.read_frame().await.expect("response should arrive");
            if frame.get("id").and_then(Value::as_i64) == Some(id) {
                return frame;
            }
            self.notifications.push(frame);
        }
    }

    async fn hello(&mut self, token: &str) -> Value {
        self.call(
            RpcMethod::SystemHello,
            HelloParams {
                protocol_version: PROTOCOL_VERSION,
                client_version: "event-integration-test".to_owned(),
                token: token.to_owned(),
            },
        )
        .await
    }

    async fn subscribe(&mut self, topics: Vec<EventTopic>, run_ids: Vec<RunId>) -> SubscriptionId {
        let response = self
            .call(
                RpcMethod::EventsSubscribe,
                SubscribeParams { topics, run_ids },
            )
            .await;
        assert!(response.get("error").is_none(), "{response}");
        serde_json::from_value(response["result"]["subscriptionId"].clone())
            .expect("subscription id should deserialize")
    }

    /// Drains buffered notifications and then reads until the deadline.
    async fn collect_notifications(
        &mut self,
        quiet_for: Duration,
        deadline: Instant,
    ) -> Vec<Value> {
        let mut collected = std::mem::take(&mut self.notifications);
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return collected;
            }
            match tokio::time::timeout(quiet_for.min(remaining), self.read_frame()).await {
                Ok(Some(frame)) => collected.push(frame),
                Ok(None) | Err(_) => return collected,
            }
        }
    }

    /// Reads until a matching notification arrives or the deadline passes.
    async fn wait_for_notification(
        &mut self,
        deadline: Instant,
        matches: impl Fn(&Value) -> bool,
    ) -> Option<Value> {
        if let Some(index) = self.notifications.iter().position(&matches) {
            return Some(self.notifications.remove(index));
        }
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return None;
            }
            match tokio::time::timeout(remaining, self.read_frame()).await {
                Ok(Some(frame)) => {
                    if matches(&frame) {
                        return Some(frame);
                    }
                    self.notifications.push(frame);
                }
                Ok(None) | Err(_) => return None,
            }
        }
    }
}

#[cfg(windows)]
async fn connect(endpoint: &str) -> std::io::Result<ClientStream> {
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(endpoint) {
            Ok(stream) => return Ok(stream),
            Err(error) if Instant::now() < deadline => {
                let _ = error;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(unix)]
async fn connect(endpoint: &str) -> std::io::Result<ClientStream> {
    tokio::net::UnixStream::connect(endpoint).await
}

fn fixture() -> String {
    env!("CARGO_BIN_EXE_process-fixture").to_owned()
}

fn event_type(notification: &Value) -> Option<&str> {
    notification
        .get("params")
        .and_then(|params| params.get("type"))
        .and_then(Value::as_str)
}

fn is_event(notification: &Value, expected: &str) -> bool {
    notification.get("method").and_then(Value::as_str) == Some("event")
        && event_type(notification) == Some(expected)
}

async fn create_project(client: &mut TestClient, root: &Path, name: &str) -> ProjectId {
    let response = client
        .call(
            RpcMethod::ProjectsCreate,
            CreateProjectParams {
                name: name.to_owned(),
                root_path: root.to_string_lossy().into_owned(),
                description: String::new(),
                tags: Vec::new(),
            },
        )
        .await;
    assert!(response.get("error").is_none(), "{response}");
    serde_json::from_value(response["result"]["project"]["id"].clone())
        .expect("project id should deserialize")
}

async fn create_command(
    client: &mut TestClient,
    project_id: ProjectId,
    name: &str,
    args: Vec<String>,
) -> CommandId {
    let response = client
        .call(
            RpcMethod::CommandsCreate,
            CreateCommandParams {
                project_id,
                name: name.to_owned(),
                program: fixture(),
                args,
                cwd: None,
                env: BTreeMap::new(),
                execution_mode: ExecutionMode::Direct,
                autostart: false,
                restart_policy: RestartPolicy::Never,
                stop_timeout_ms: 100,
            },
        )
        .await;
    assert!(response.get("error").is_none(), "{response}");
    serde_json::from_value(response["result"]["command"]["id"].clone())
        .expect("command id should deserialize")
}

fn run_from(response: &Value) -> Run {
    assert!(response.get("error").is_none(), "{response}");
    serde_json::from_value(response["result"]["run"].clone()).expect("run should deserialize")
}

async fn wait_for_exit(client: &mut TestClient, run_id: &RunId) -> Run {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let run = run_from(
            &client
                .call(
                    RpcMethod::RunsGet,
                    GetRunParams {
                        run_id: run_id.clone(),
                    },
                )
                .await,
        );
        if !run.state.is_active() {
            return run;
        }
        assert!(
            Instant::now() < deadline,
            "run {run_id} did not exit: {run:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn subscriptions_fan_out_validate_and_stop_after_unsubscribe() {
    let root = TemporaryRoot::new();
    let daemon = RunningDaemon::start(root.paths())
        .await
        .expect("daemon should start");
    let runtime = daemon.runtime_info().clone();

    let mut first = TestClient::connect(&runtime.endpoint).await;
    let hello = first.hello(&runtime.token).await;
    assert!(
        hello["result"]["capabilities"]
            .as_array()
            .expect("capabilities should be an array")
            .iter()
            .any(|method| method == RpcMethod::EventsSubscribe.as_str())
    );
    let mut second = TestClient::connect(&runtime.endpoint).await;
    let _ = second.hello(&runtime.token).await;
    let mut author = TestClient::connect(&runtime.endpoint).await;
    let _ = author.hello(&runtime.token).await;

    let empty_topics = first
        .call(
            RpcMethod::EventsSubscribe,
            SubscribeParams {
                topics: Vec::new(),
                run_ids: Vec::new(),
            },
        )
        .await;
    assert_eq!(
        empty_topics["error"]["code"],
        ErrorCode::Validation.value(),
        "{empty_topics}"
    );
    assert_eq!(empty_topics["error"]["data"]["field"], "topics");

    let unscoped_runs = first
        .call(
            RpcMethod::EventsSubscribe,
            SubscribeParams {
                topics: vec![EventTopic::Projects],
                run_ids: vec![RunId::new("run-1")],
            },
        )
        .await;
    assert_eq!(
        unscoped_runs["error"]["code"],
        ErrorCode::Validation.value()
    );
    assert_eq!(unscoped_runs["error"]["data"]["field"], "runIds");

    // Subscribing to daemon health immediately reports the current state.
    let first_subscription = first
        .subscribe(vec![EventTopic::Projects, EventTopic::Daemon], Vec::new())
        .await;
    let health = first
        .wait_for_notification(Instant::now() + Duration::from_secs(5), |notification| {
            is_event(notification, "daemon.health")
        })
        .await
        .expect("a fresh daemon subscription should report health");
    assert_eq!(health["params"]["payload"]["health"]["state"], "ready");
    assert_eq!(
        health["params"]["subscriptionId"],
        first_subscription.as_str()
    );
    assert_eq!(health["params"]["topic"], "daemon");

    let second_subscription = second
        .subscribe(vec![EventTopic::Projects], Vec::new())
        .await;
    let project_id = create_project(&mut author, &root.project(), "Fan out").await;

    for (client, subscription) in [
        (&mut first, &first_subscription),
        (&mut second, &second_subscription),
    ] {
        let created = client
            .wait_for_notification(Instant::now() + Duration::from_secs(5), |notification| {
                is_event(notification, "project.created")
            })
            .await
            .expect("every projects subscriber should observe the creation");
        assert_eq!(created["params"]["subscriptionId"], subscription.as_str());
        assert_eq!(created["params"]["topic"], "projects");
        assert_eq!(
            created["params"]["payload"]["project"]["id"],
            project_id.as_str()
        );
        assert!(created.get("id").is_none(), "notifications carry no id");
        assert_eq!(created["jsonrpc"], "2.0");
    }

    let unknown = second
        .call(
            RpcMethod::EventsUnsubscribe,
            UnsubscribeParams {
                subscription_id: SubscriptionId::new("missing"),
            },
        )
        .await;
    assert_eq!(unknown["error"]["code"], ErrorCode::NotFound.value());

    let removed = second
        .call(
            RpcMethod::EventsUnsubscribe,
            UnsubscribeParams {
                subscription_id: second_subscription,
            },
        )
        .await;
    assert_eq!(removed["result"]["accepted"], true);

    let second_directory = root.0.join("second");
    fs::create_dir_all(&second_directory).expect("second project directory should be created");
    let second_project = create_project(&mut author, &second_directory, "Still watching").await;
    let still_delivered = first
        .wait_for_notification(Instant::now() + Duration::from_secs(5), |notification| {
            is_event(notification, "project.created")
        })
        .await
        .expect("remaining subscriptions keep receiving events");
    assert_eq!(
        still_delivered["params"]["payload"]["project"]["id"],
        second_project.as_str()
    );

    let quiet = second
        .collect_notifications(
            Duration::from_millis(400),
            Instant::now() + Duration::from_secs(1),
        )
        .await;
    assert!(
        quiet
            .iter()
            .all(|notification| !is_event(notification, "project.created")),
        "unsubscribed sessions must not receive further events: {quiet:?}"
    );

    let shutdown = author
        .call(RpcMethod::SystemShutdown, ShutdownParams { force: true })
        .await;
    assert_eq!(shutdown["result"]["accepted"], true);
    daemon.wait().await.expect("daemon should stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn log_events_batch_and_backpressure_stays_local_to_one_client() {
    let root = TemporaryRoot::new();
    let daemon = RunningDaemon::start(root.paths())
        .await
        .expect("daemon should start");
    let runtime = daemon.runtime_info().clone();

    let mut control = TestClient::connect(&runtime.endpoint).await;
    let _ = control.hello(&runtime.token).await;
    let mut reader = TestClient::connect(&runtime.endpoint).await;
    let _ = reader.hello(&runtime.token).await;
    let mut stalled = TestClient::connect(&runtime.endpoint).await;
    let _ = stalled.hello(&runtime.token).await;

    let project_id = create_project(&mut control, &root.project(), "Log events").await;
    let command_id = create_command(
        &mut control,
        project_id,
        "line-flood",
        vec!["line-flood".to_owned(), "4000".to_owned(), "160".to_owned()],
    )
    .await;

    let reader_subscription = reader
        .subscribe(vec![EventTopic::Logs, EventTopic::Runs], Vec::new())
        .await;
    // This session subscribes and then never reads, so its queue must overflow.
    let _stalled_subscription = stalled.subscribe(vec![EventTopic::Logs], Vec::new()).await;

    let run = run_from(
        &control
            .call(RpcMethod::RunsStart, StartRunParams { command_id })
            .await,
    );

    let mut highest_seq = 0_u64;
    let mut delivered = 0_usize;
    let mut largest_batch = 0_usize;
    let mut batches = 0_usize;
    let mut saw_run_event = false;
    let deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < deadline {
        let Some(notification) = reader
            .wait_for_notification(Instant::now() + Duration::from_secs(5), |notification| {
                is_event(notification, "log.appended")
                    || is_event(notification, "log.gap")
                    || is_event(notification, "run.status_changed")
                    || is_event(notification, "events.dropped")
            })
            .await
        else {
            break;
        };
        assert_eq!(
            notification["params"]["subscriptionId"],
            reader_subscription.as_str()
        );
        match event_type(&notification).unwrap_or_default() {
            "log.appended" => {
                let batch = &notification["params"]["payload"]["batch"];
                assert_eq!(batch["runId"], run.id.as_str());
                assert_eq!(notification["params"]["topic"], format!("logs:{}", run.id));
                let entries = batch["entries"]
                    .as_array()
                    .expect("entries should be an array");
                assert!(!entries.is_empty());
                assert!(
                    entries.len() <= console_proto::MAX_LOG_BATCH_ENTRIES,
                    "batches must stay bounded: {}",
                    entries.len()
                );
                batches += 1;
                largest_batch = largest_batch.max(entries.len());
                delivered += entries.len();
                for entry in entries {
                    let seq = entry["seq"].as_u64().expect("seq should be a number");
                    assert!(seq > highest_seq, "log sequences must increase");
                    highest_seq = seq;
                }
            }
            "log.gap" => {
                let gap = &notification["params"]["payload"]["gap"];
                let first = gap["firstMissingSeq"].as_u64().expect("gap start");
                let last = gap["lastMissingSeq"].as_u64().expect("gap end");
                assert!(first <= last);
                highest_seq = highest_seq.max(last);
            }
            "run.status_changed" => {
                saw_run_event = true;
                let state = notification["params"]["payload"]["run"]["state"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                if matches!(state.as_str(), "exited" | "failed") {
                    break;
                }
            }
            _ => {}
        }
    }
    assert!(saw_run_event, "run status events must reach subscribers");
    assert!(delivered > 0, "log notifications must reach subscribers");
    assert!(
        batches > 0 && largest_batch > 1,
        "high-frequency logs must be batched (batches: {batches}, largest: {largest_batch})"
    );

    // The daemon core and other sessions stay responsive while one client stalls.
    let exited = wait_for_exit(&mut control, &run.id).await;
    assert_eq!(exited.exit_code, Some(0));

    // Snapshot recovery: whatever the stream missed is still readable by sequence.
    let tail = control
        .call(
            RpcMethod::LogsTail,
            TailLogsParams {
                run_id: run.id.clone(),
                after_seq: Some(highest_seq),
                limit: 10_000,
            },
        )
        .await;
    assert!(tail.get("error").is_none(), "{tail}");
    let tail: TailLogsResult =
        serde_json::from_value(tail["result"].clone()).expect("tail should deserialize");
    assert!(
        tail.entries
            .iter()
            .all(|entry| entry.seq > highest_seq || tail.gap.is_some())
    );

    // The stalled client is the only one that loses notifications, and it is
    // told how many so it can reload snapshots.
    let mut stalled_reads = 0_usize;
    let drop_deadline = Instant::now() + Duration::from_secs(20);
    let dropped = loop {
        let Some(frame) = stalled
            .wait_for_notification(drop_deadline, |notification| {
                is_event(notification, "events.dropped") || is_event(notification, "log.gap")
            })
            .await
        else {
            break None;
        };
        stalled_reads += 1;
        if is_event(&frame, "events.dropped") {
            break Some(frame["params"]["payload"]["count"].as_u64().unwrap_or(0));
        }
        if is_event(&frame, "log.gap") {
            break Some(1);
        }
        assert!(stalled_reads < 100_000);
    };
    assert!(
        dropped.is_some_and(|count| count > 0),
        "a stalled subscriber must be told that notifications were lost"
    );

    // Disconnecting the stalled client must not disturb the daemon.
    drop(stalled);
    let ping = control
        .call(RpcMethod::SystemPing, console_proto::EmptyParams {})
        .await;
    assert!(ping["result"]["serverTime"].is_string(), "{ping}");

    let shutdown = control
        .call(RpcMethod::SystemShutdown, ShutdownParams { force: true })
        .await;
    assert_eq!(shutdown["result"]["accepted"], true);
    daemon.wait().await.expect("daemon should stop");
}
