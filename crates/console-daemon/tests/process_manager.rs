#![forbid(unsafe_code)]

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::Duration,
};

use console_daemon::{AppPaths, Repositories, RunningDaemon, Storage};
use console_proto::{
    CommandId, CreateCommandParams, CreateProjectParams, ExecutionMode, GetRunParams, HelloParams,
    JsonRpcRequest, ListRunsParams, PROTOCOL_VERSION, ProjectId, RestartPolicy, RpcMethod, Run,
    RunId, RunState, ShutdownParams, StartRunParams, StopRunParams, UtcTimestamp,
};
use serde::Serialize;
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, ReadHalf, WriteHalf};
use uuid::Uuid;

#[cfg(windows)]
type ClientStream = tokio::net::windows::named_pipe::NamedPipeClient;
#[cfg(unix)]
type ClientStream = tokio::net::UnixStream;

struct TemporaryRoot(PathBuf);

impl TemporaryRoot {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "project-console-process-integration-{}-{}",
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

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for TemporaryRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct TestClient {
    reader: BufReader<ReadHalf<ClientStream>>,
    writer: WriteHalf<ClientStream>,
    next_id: i64,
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
        }
    }

    async fn call<P: Serialize>(&mut self, method: RpcMethod, params: P) -> Value {
        let request = JsonRpcRequest::new(self.next_id, method.as_str(), params);
        self.next_id += 1;
        let mut bytes = serde_json::to_vec(&request).expect("request should serialize");
        bytes.push(b'\n');
        self.writer
            .write_all(&bytes)
            .await
            .expect("request should be written");
        let mut response = Vec::new();
        self.reader
            .read_until(b'\n', &mut response)
            .await
            .expect("response should be read");
        serde_json::from_slice(&response).expect("response should be JSON")
    }

    async fn hello(&mut self, token: &str) -> Value {
        self.call(
            RpcMethod::SystemHello,
            HelloParams {
                protocol_version: PROTOCOL_VERSION,
                client_version: "process-integration-test".to_owned(),
                token: token.to_owned(),
            },
        )
        .await
    }
}

#[cfg(windows)]
async fn connect(endpoint: &str) -> std::io::Result<ClientStream> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(endpoint) {
            Ok(stream) => return Ok(stream),
            Err(error) if tokio::time::Instant::now() < deadline => {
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

async fn create_project(client: &mut TestClient, root: &Path) -> ProjectId {
    let response = client
        .call(
            RpcMethod::ProjectsCreate,
            CreateProjectParams {
                name: "Process fixtures".to_owned(),
                root_path: root.to_string_lossy().into_owned(),
                description: String::new(),
                tags: vec!["test".to_owned()],
            },
        )
        .await;
    assert!(response.get("error").is_none(), "{response}");
    serde_json::from_value(response["result"]["project"]["id"].clone())
        .expect("project id should deserialize")
}

async fn create_command(
    client: &mut TestClient,
    project_id: &ProjectId,
    name: &str,
    args: Vec<String>,
    autostart: bool,
    restart_policy: RestartPolicy,
) -> CommandId {
    let response = client
        .call(
            RpcMethod::CommandsCreate,
            CreateCommandParams {
                project_id: project_id.clone(),
                name: name.to_owned(),
                program: fixture(),
                args,
                cwd: None,
                env: BTreeMap::new(),
                execution_mode: ExecutionMode::Direct,
                autostart,
                restart_policy,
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

async fn wait_for_run(
    client: &mut TestClient,
    run_id: &RunId,
    expected: impl Fn(&Run) -> bool,
) -> Run {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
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
        if expected(&run) {
            return run;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "run {run_id} did not reach the expected state: {run:?}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

async fn wait_for_counter(path: &Path, expected: u32) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let value = fs::read_to_string(path)
            .ok()
            .and_then(|value| value.trim().parse::<u32>().ok())
            .unwrap_or(0);
        if value >= expected {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "counter did not reach {expected}; current value is {value}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rpc_serializes_start_restart_stop_drains_pipes_and_kills_descendants() {
    let root = TemporaryRoot::new();
    let daemon = RunningDaemon::start(root.paths())
        .await
        .expect("daemon should start");
    let runtime = daemon.runtime_info().clone();
    let mut client = TestClient::connect(&runtime.endpoint).await;
    let hello = client.hello(&runtime.token).await;
    assert!(
        hello["result"]["capabilities"]
            .as_array()
            .expect("capabilities should be an array")
            .iter()
            .any(|value| value == RpcMethod::RunsStart.as_str())
    );
    let project_id = create_project(&mut client, &root.project()).await;

    let concurrent_id = create_command(
        &mut client,
        &project_id,
        "concurrent-start",
        vec!["sleep".to_owned(), "60000".to_owned()],
        false,
        RestartPolicy::Never,
    )
    .await;
    let mut starts = Vec::new();
    for _ in 0..2 {
        let endpoint = runtime.endpoint.clone();
        let token = runtime.token.clone();
        let command_id = concurrent_id.clone();
        starts.push(tokio::spawn(async move {
            let mut client = TestClient::connect(&endpoint).await;
            let _ = client.hello(&token).await;
            client
                .call(RpcMethod::RunsStart, StartRunParams { command_id })
                .await
        }));
    }
    let mut concurrent_run = None;
    let mut conflicts = 0;
    for start in starts {
        let response = start.await.expect("concurrent start task should complete");
        if response.get("result").is_some() {
            concurrent_run = Some(run_from(&response));
        } else if response["error"]["code"] == console_proto::ErrorCode::Conflict.value() {
            conflicts += 1;
        }
    }
    assert_eq!(conflicts, 1);
    let concurrent_run = concurrent_run.expect("exactly one concurrent start should succeed");
    let concurrent_stop = run_from(
        &client
            .call(
                RpcMethod::RunsStop,
                StopRunParams {
                    run_id: concurrent_run.id,
                    force: true,
                },
            )
            .await,
    );
    assert_eq!(concurrent_stop.state, RunState::Exited);

    let counter = root.file("starts.txt");
    let command_id = create_command(
        &mut client,
        &project_id,
        "long-running",
        vec![
            "counted-sleep".to_owned(),
            counter.to_string_lossy().into_owned(),
        ],
        false,
        RestartPolicy::Never,
    )
    .await;
    let started = run_from(
        &client
            .call(
                RpcMethod::RunsStart,
                StartRunParams {
                    command_id: command_id.clone(),
                },
            )
            .await,
    );
    assert_eq!(started.state, RunState::Running);
    assert!(started.pid.is_some());
    wait_for_counter(&counter, 1).await;

    let duplicate = client
        .call(
            RpcMethod::RunsStart,
            StartRunParams {
                command_id: command_id.clone(),
            },
        )
        .await;
    assert_eq!(
        duplicate["error"]["code"],
        console_proto::ErrorCode::Conflict.value()
    );

    let restarted = run_from(
        &client
            .call(
                RpcMethod::RunsRestart,
                console_proto::RestartRunParams {
                    command_id: command_id.clone(),
                },
            )
            .await,
    );
    assert_eq!(restarted.id, started.id);
    assert_eq!(restarted.state, RunState::Running);
    assert_eq!(restarted.restart_attempt, 1);
    wait_for_counter(&counter, 2).await;

    let stopped = run_from(
        &client
            .call(
                RpcMethod::RunsStop,
                StopRunParams {
                    run_id: started.id.clone(),
                    force: true,
                },
            )
            .await,
    );
    assert_eq!(stopped.state, RunState::Exited);
    assert!(stopped.ended_at.is_some());

    let listed = client
        .call(
            RpcMethod::RunsList,
            ListRunsParams {
                project_id: Some(project_id.clone()),
                command_id: Some(command_id),
                active_only: false,
                limit: 10,
            },
        )
        .await;
    assert_eq!(listed["result"]["items"].as_array().map(Vec::len), Some(1));

    let flood_id = create_command(
        &mut client,
        &project_id,
        "flood",
        vec!["flood".to_owned(), (4 * 1024 * 1024).to_string()],
        false,
        RestartPolicy::Never,
    )
    .await;
    let flood = run_from(
        &client
            .call(
                RpcMethod::RunsStart,
                StartRunParams {
                    command_id: flood_id,
                },
            )
            .await,
    );
    let flood = wait_for_run(&mut client, &flood.id, |run| !run.state.is_active()).await;
    assert_eq!(flood.state, RunState::Exited);

    let marker = root.file("descendant-survived.txt");
    let tree_id = create_command(
        &mut client,
        &project_id,
        "tree",
        vec![
            "tree".to_owned(),
            marker.to_string_lossy().into_owned(),
            "750".to_owned(),
        ],
        false,
        RestartPolicy::Never,
    )
    .await;
    let tree = run_from(
        &client
            .call(
                RpcMethod::RunsStart,
                StartRunParams {
                    command_id: tree_id,
                },
            )
            .await,
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    let tree = run_from(
        &client
            .call(
                RpcMethod::RunsStop,
                StopRunParams {
                    run_id: tree.id,
                    force: true,
                },
            )
            .await,
    );
    assert_eq!(tree.state, RunState::Exited);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(
        !marker.exists(),
        "descendant escaped the managed process tree"
    );

    let root_exit_marker = root.file("root-exit-descendant-survived.txt");
    let root_exit_id = create_command(
        &mut client,
        &project_id,
        "root-exits-first",
        vec![
            "root-exit-with-child".to_owned(),
            root_exit_marker.to_string_lossy().into_owned(),
            "750".to_owned(),
        ],
        false,
        RestartPolicy::Never,
    )
    .await;
    let root_exit = run_from(
        &client
            .call(
                RpcMethod::RunsStart,
                StartRunParams {
                    command_id: root_exit_id,
                },
            )
            .await,
    );
    let root_exit = wait_for_run(&mut client, &root_exit.id, |run| !run.state.is_active()).await;
    assert_eq!(root_exit.state, RunState::Exited);
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(
        !root_exit_marker.exists(),
        "a descendant survived after the root process exited"
    );

    let ignore_id = create_command(
        &mut client,
        &project_id,
        "ignore-graceful-stop",
        vec!["ignore-term".to_owned()],
        false,
        RestartPolicy::Never,
    )
    .await;
    let ignore = run_from(
        &client
            .call(
                RpcMethod::RunsStart,
                StartRunParams {
                    command_id: ignore_id.clone(),
                },
            )
            .await,
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    // Unix waits the window out because the fixture ignores SIGTERM. Windows
    // cannot hand a console process a graceful request at all, so a generous
    // window must not delay the stop by even a fraction of it.
    let ignore_stop_timeout_ms = if cfg!(windows) { 30_000 } else { 300 };
    let updated_ignore = client
        .call(
            RpcMethod::CommandsUpdate,
            console_proto::UpdateCommandParams {
                command_id: ignore_id,
                name: "ignore-graceful-stop".to_owned(),
                program: fixture(),
                args: vec!["ignore-term".to_owned()],
                cwd: None,
                env: BTreeMap::new(),
                execution_mode: ExecutionMode::Direct,
                autostart: false,
                restart_policy: RestartPolicy::Never,
                stop_timeout_ms: ignore_stop_timeout_ms,
            },
        )
        .await;
    assert!(updated_ignore.get("error").is_none(), "{updated_ignore}");
    #[cfg(any(unix, windows))]
    let stopping_at = tokio::time::Instant::now();
    let ignore = run_from(
        &client
            .call(
                RpcMethod::RunsStop,
                StopRunParams {
                    run_id: ignore.id,
                    force: false,
                },
            )
            .await,
    );
    #[cfg(any(unix, windows))]
    let stopping_elapsed = stopping_at.elapsed();
    assert_eq!(ignore.state, RunState::Exited);
    #[cfg(unix)]
    {
        assert!(stopping_elapsed >= Duration::from_millis(250));
        assert!(
            ignore
                .termination_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("graceful stop timed out"))
        );
    }
    #[cfg(windows)]
    {
        assert!(
            // Only the refused request itself costs anything, well under a
            // second; waiting out the window would take the full 30.
            stopping_elapsed < Duration::from_millis(u64::from(ignore_stop_timeout_ms) / 6),
            "a refused graceful request must not wait out the stop timeout, took {stopping_elapsed:?}"
        );
        assert!(
            ignore
                .termination_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("cannot be asked to stop on its own")),
            "{:?}",
            ignore.termination_reason
        );
    }

    let shutdown = client
        .call(RpcMethod::SystemShutdown, ShutdownParams { force: true })
        .await;
    assert_eq!(shutdown["result"]["accepted"], true);
    daemon.wait().await.expect("daemon should stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_command_hands_its_arguments_to_the_child_unchanged() {
    let root = TemporaryRoot::new();
    let daemon = RunningDaemon::start(root.paths())
        .await
        .expect("daemon should start");
    let runtime = daemon.runtime_info().clone();
    let mut client = TestClient::connect(&runtime.endpoint).await;
    let _ = client.hello(&runtime.token).await;
    let project_id = create_project(&mut client, &root.project()).await;

    // Arguments are stored structured, so interposing a shell must not re-split
    // them, and none of the quoting that carries them through it may survive
    // into what the child reads.
    let payload = [
        "plain",
        "with space",
        "a&b|c>d",
        "100^2",
        "say \"hi\"",
        "C:\\project\\",
        "",
    ];
    let dump = root.file("arguments.txt");
    let mut args = vec!["write-args".to_owned(), dump.to_string_lossy().into_owned()];
    args.extend(payload.iter().map(|argument| (*argument).to_owned()));

    let created = client
        .call(
            RpcMethod::CommandsCreate,
            CreateCommandParams {
                project_id,
                name: "shell arguments".to_owned(),
                // Only the arguments are structured: a shell-mode program is
                // whatever the shell should read, so its path is quoted here.
                program: format!("\"{}\"", fixture()),
                args,
                cwd: None,
                env: BTreeMap::new(),
                execution_mode: ExecutionMode::Shell,
                autostart: false,
                restart_policy: RestartPolicy::Never,
                stop_timeout_ms: 100,
            },
        )
        .await;
    assert!(created.get("error").is_none(), "{created}");
    let command_id: CommandId = serde_json::from_value(created["result"]["command"]["id"].clone())
        .expect("command id should deserialize");

    let started = run_from(
        &client
            .call(RpcMethod::RunsStart, StartRunParams { command_id })
            .await,
    );
    let finished = wait_for_run(&mut client, &started.id, |run| !run.state.is_active()).await;
    assert_eq!(finished.state, RunState::Exited, "{finished:?}");
    assert_eq!(finished.exit_code, Some(0), "{finished:?}");

    let received = fs::read_to_string(&dump).expect("the fixture should record its arguments");
    assert_eq!(received.split('\n').collect::<Vec<_>>(), payload);

    let shutdown = client
        .call(RpcMethod::SystemShutdown, ShutdownParams { force: true })
        .await;
    assert_eq!(shutdown["result"]["accepted"], true);
    daemon.wait().await.expect("daemon should stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_command_chains_when_the_form_splits_operators_into_args() {
    let root = TemporaryRoot::new();
    let daemon = RunningDaemon::start(root.paths())
        .await
        .expect("daemon should start");
    let runtime = daemon.runtime_info().clone();
    let mut client = TestClient::connect(&runtime.endpoint).await;
    let _ = client.hello(&runtime.token).await;
    let project_id = create_project(&mut client, &root.project()).await;

    // Same shape the command-line field produces for `exe && exe write-args`.
    let dump = root.file("chained.txt");
    let created = client
        .call(
            RpcMethod::CommandsCreate,
            CreateCommandParams {
                project_id,
                name: "shell chain".to_owned(),
                program: format!("\"{}\"", fixture()),
                args: vec![
                    "exit".to_owned(),
                    "0".to_owned(),
                    "&&".to_owned(),
                    fixture(),
                    "write-args".to_owned(),
                    dump.to_string_lossy().into_owned(),
                    "chained".to_owned(),
                ],
                cwd: None,
                env: BTreeMap::new(),
                execution_mode: ExecutionMode::Shell,
                autostart: false,
                restart_policy: RestartPolicy::Never,
                stop_timeout_ms: 100,
            },
        )
        .await;
    assert!(created.get("error").is_none(), "{created}");
    let command_id: CommandId = serde_json::from_value(created["result"]["command"]["id"].clone())
        .expect("command id should deserialize");

    let started = run_from(
        &client
            .call(RpcMethod::RunsStart, StartRunParams { command_id })
            .await,
    );
    let finished = wait_for_run(&mut client, &started.id, |run| !run.state.is_active()).await;
    assert_eq!(finished.state, RunState::Exited, "{finished:?}");
    assert_eq!(finished.exit_code, Some(0), "{finished:?}");

    let received = fs::read_to_string(&dump).expect("the second command should have run");
    assert_eq!(received, "chained");

    let shutdown = client
        .call(RpcMethod::SystemShutdown, ShutdownParams { force: true })
        .await;
    assert_eq!(shutdown["result"]["accepted"], true);
    daemon.wait().await.expect("daemon should stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn crash_loop_autostart_and_startup_reconciliation_are_bounded_and_authoritative() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    let daemon = RunningDaemon::start(paths.clone())
        .await
        .expect("daemon should start");
    let runtime = daemon.runtime_info().clone();
    let mut client = TestClient::connect(&runtime.endpoint).await;
    let _ = client.hello(&runtime.token).await;
    let project_id = create_project(&mut client, &root.project()).await;

    let crash_counter = root.file("crashes.txt");
    let crash_id = create_command(
        &mut client,
        &project_id,
        "crash-loop",
        vec![
            "counted-crash".to_owned(),
            crash_counter.to_string_lossy().into_owned(),
        ],
        false,
        RestartPolicy::OnFailure,
    )
    .await;
    let crash = run_from(
        &client
            .call(
                RpcMethod::RunsStart,
                StartRunParams {
                    command_id: crash_id.clone(),
                },
            )
            .await,
    );
    let crash = wait_for_run(&mut client, &crash.id, |run| {
        !run.state.is_active()
            && run
                .termination_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("crash-loop"))
    })
    .await;
    assert_eq!(crash.state, RunState::Failed);
    assert_eq!(crash.exit_code, Some(23));
    assert_eq!(crash.restart_attempt, 5);
    assert_eq!(
        fs::read_to_string(&crash_counter).expect("crash counter should be readable"),
        "6"
    );

    let always_id = create_command(
        &mut client,
        &project_id,
        "always-restart",
        vec!["exit".to_owned(), "0".to_owned()],
        false,
        RestartPolicy::Always,
    )
    .await;
    let always = run_from(
        &client
            .call(
                RpcMethod::RunsStart,
                StartRunParams {
                    command_id: always_id,
                },
            )
            .await,
    );
    let always = wait_for_run(&mut client, &always.id, |run| {
        !run.state.is_active()
            && run
                .termination_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("crash-loop"))
    })
    .await;
    assert_eq!(always.state, RunState::Failed);
    assert_eq!(always.exit_code, Some(0));
    assert_eq!(always.restart_attempt, 5);

    let autostart_counter = root.file("autostarts.txt");
    let autostart_id = create_command(
        &mut client,
        &project_id,
        "autostart",
        vec![
            "counted-sleep".to_owned(),
            autostart_counter.to_string_lossy().into_owned(),
        ],
        true,
        RestartPolicy::Never,
    )
    .await;
    daemon.shutdown().await.expect("first daemon should stop");

    let storage = Storage::open(paths.database_file()).expect("database should open");
    let repositories = Repositories::new(storage.clone());
    let stale = Run {
        id: RunId::new(Uuid::new_v4().to_string()),
        command_id: crash_id,
        pid: Some(4_294),
        state: RunState::Running,
        started_at: UtcTimestamp::new("2026-07-29T00:00:00Z"),
        ended_at: None,
        exit_code: None,
        termination_reason: None,
        restart_attempt: 0,
    };
    repositories
        .runs
        .insert(stale.clone())
        .await
        .expect("stale active snapshot should be inserted");
    drop(repositories);
    drop(storage);

    let daemon = RunningDaemon::start(paths.clone())
        .await
        .expect("restarted daemon should reconcile and autostart");
    let runtime = daemon.runtime_info().clone();
    let mut client = TestClient::connect(&runtime.endpoint).await;
    let _ = client.hello(&runtime.token).await;
    let reconciled = run_from(
        &client
            .call(
                RpcMethod::RunsGet,
                GetRunParams {
                    run_id: stale.id.clone(),
                },
            )
            .await,
    );
    assert_eq!(reconciled.state, RunState::Failed);
    assert!(
        reconciled
            .termination_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("daemon restarted"))
    );

    wait_for_counter(&autostart_counter, 1).await;
    let active = client
        .call(
            RpcMethod::RunsList,
            ListRunsParams {
                project_id: Some(project_id),
                command_id: Some(autostart_id),
                active_only: true,
                limit: 10,
            },
        )
        .await;
    assert_eq!(active["result"]["items"].as_array().map(Vec::len), Some(1));
    let active_run: Run = serde_json::from_value(active["result"]["items"][0].clone())
        .expect("active autostart run should deserialize");

    let _ = client
        .call(RpcMethod::SystemShutdown, ShutdownParams { force: true })
        .await;
    daemon.wait().await.expect("restarted daemon should stop");

    let storage = Storage::open(paths.database_file()).expect("database should reopen");
    let repositories = Repositories::new(storage);
    let shutdown_run = repositories
        .runs
        .get(&active_run.id)
        .await
        .expect("shutdown run should be readable")
        .expect("shutdown run should still exist");
    assert!(!shutdown_run.state.is_active());
    assert!(
        shutdown_run
            .termination_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("daemon shutdown"))
    );
}
