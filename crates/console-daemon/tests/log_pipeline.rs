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
    JsonRpcRequest, LogRetentionSettings, LogStream, PROTOCOL_VERSION, ProjectId, RestartPolicy,
    RestartRunParams, RpcMethod, Run, RunId, Settings, ShutdownParams, StartRunParams,
    StopRunParams, TailLogsParams, TailLogsResult, ThemePreference, UtcTimestamp,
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
            "project-console-log-integration-{}-{}",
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
                client_version: "log-integration-test".to_owned(),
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
                name: "Log fixtures".to_owned(),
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
        if !run.state.is_active() {
            return run;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "run {run_id} did not exit: {run:?}"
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

async fn tail(
    client: &mut TestClient,
    run_id: RunId,
    after_seq: Option<u64>,
    limit: u32,
) -> TailLogsResult {
    let response = client
        .call(
            RpcMethod::LogsTail,
            TailLogsParams {
                run_id,
                after_seq,
                limit,
            },
        )
        .await;
    assert!(response.get("error").is_none(), "{response}");
    serde_json::from_value(response["result"].clone()).expect("tail result should deserialize")
}

async fn wait_for_finalized_logs(root: &Path) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let files = files_below(root);
        if files.iter().any(|path| path.ends_with("manifest.json"))
            && files
                .iter()
                .all(|path| path.extension().and_then(|value| value.to_str()) != Some("active"))
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "log writer did not finalize before the deadline: {files:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn files_below(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    collect_files(root, &mut files);
    files
}

fn collect_files(root: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, files);
        } else {
            files.push(path);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rpc_captures_mixed_streams_lossy_utf8_long_lines_and_eof_fragments() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    let daemon = RunningDaemon::start(paths.clone())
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
            .any(|method| method == RpcMethod::LogsTail.as_str())
    );

    let project_id = create_project(&mut client, &root.project()).await;
    let command_id = create_command(
        &mut client,
        project_id.clone(),
        "mixed-logs",
        vec!["mixed-logs".to_owned()],
    )
    .await;
    let run = run_from(
        &client
            .call(RpcMethod::RunsStart, StartRunParams { command_id })
            .await,
    );
    let exited = wait_for_exit(&mut client, &run.id).await;
    assert!(exited.exit_code == Some(0));
    wait_for_finalized_logs(paths.log_directory()).await;

    let result = tail(&mut client, run.id.clone(), Some(0), 100).await;
    assert_eq!(result.first_seq, Some(1));
    // Six lines from the fixture, then the outcome the daemon appends itself.
    assert_eq!(result.last_seq, Some(7));
    assert!(result.gap.is_none());
    assert!(
        result
            .entries
            .windows(2)
            .all(|entries| entries[1].seq == entries[0].seq + 1)
    );
    assert!(
        result
            .entries
            .iter()
            .any(|entry| { entry.stream == LogStream::Stdout && entry.text == "stdout-one" })
    );
    assert!(
        result
            .entries
            .iter()
            .any(|entry| { entry.stream == LogStream::Stderr && entry.text == "stderr-one" })
    );
    assert!(
        result
            .entries
            .iter()
            .any(|entry| entry.text == "invalid-utf8:�")
    );
    assert!(result.entries.iter().any(|entry| {
        entry.stream == LogStream::Stdout
            && entry.text.starts_with(&"L".repeat(64 * 1024))
            && entry
                .text
                .ends_with("[truncated: line exceeded 65536 bytes]")
    }));
    assert!(
        result
            .entries
            .iter()
            .any(|entry| entry.stream == LogStream::Stdout && entry.text == "stdout-eof")
    );
    assert!(
        result
            .entries
            .iter()
            .any(|entry| entry.stream == LogStream::Stderr && entry.text == "stderr-eof")
    );
    // Build tools report their whole progress on stderr, so the log has to say
    // how the run ended rather than leaving that to the colour of the output.
    let verdict = result
        .entries
        .last()
        .expect("the run should close its own log");
    assert_eq!(verdict.stream, LogStream::System);
    assert_eq!(
        verdict.text,
        "运行结束 · 已完成 · 退出码 0 · process exited with code 0"
    );

    let resumed = tail(&mut client, run.id, Some(2), 100).await;
    assert_eq!(resumed.first_seq, Some(3));
    assert_eq!(resumed.last_seq, Some(7));
    assert!(resumed.entries.iter().all(|entry| entry.seq > 2));

    // A run that produced no output at all still ends with its outcome, and a
    // failing exit code is named as such.
    let failing_command = create_command(
        &mut client,
        project_id.clone(),
        "failing",
        vec!["exit".to_owned(), "3".to_owned()],
    )
    .await;
    let failing = run_from(
        &client
            .call(
                RpcMethod::RunsStart,
                StartRunParams {
                    command_id: failing_command,
                },
            )
            .await,
    );
    let failed = wait_for_exit(&mut client, &failing.id).await;
    assert_eq!(failed.exit_code, Some(3));
    wait_for_finalized_logs(paths.log_directory()).await;
    let failing_logs = tail(&mut client, failing.id, Some(0), 100).await;
    assert_eq!(
        failing_logs
            .entries
            .iter()
            .map(|entry| (entry.stream, entry.text.as_str()))
            .collect::<Vec<_>>(),
        vec![(
            LogStream::System,
            "运行结束 · 失败 · 退出码 3 · process exited with code 3"
        )]
    );

    let restart_counter = root.0.join("logged-starts.txt");
    let logged_command = create_command(
        &mut client,
        project_id,
        "logged-restart",
        vec![
            "logged-sleep".to_owned(),
            restart_counter.to_string_lossy().into_owned(),
        ],
    )
    .await;
    let logged_run = run_from(
        &client
            .call(
                RpcMethod::RunsStart,
                StartRunParams {
                    command_id: logged_command.clone(),
                },
            )
            .await,
    );
    wait_for_counter(&restart_counter, 1).await;
    let restarted = run_from(
        &client
            .call(
                RpcMethod::RunsRestart,
                RestartRunParams {
                    command_id: logged_command,
                },
            )
            .await,
    );
    assert_eq!(restarted.id, logged_run.id);
    wait_for_counter(&restart_counter, 2).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let restart_logs = loop {
        let result = tail(&mut client, logged_run.id.clone(), Some(0), 100).await;
        if result.entries.len() >= 4 {
            break result;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "restarted process logs did not arrive: {:?}",
            result.entries
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert_eq!(
        restart_logs
            .entries
            .iter()
            .map(|entry| entry.seq)
            .collect::<Vec<_>>(),
        vec![1, 2, 3, 4]
    );
    for expected in [
        "stdout-start-1",
        "stderr-start-1",
        "stdout-start-2",
        "stderr-start-2",
    ] {
        assert!(
            restart_logs
                .entries
                .iter()
                .any(|entry| entry.text == expected)
        );
    }
    let stopped = run_from(
        &client
            .call(
                RpcMethod::RunsStop,
                StopRunParams {
                    run_id: logged_run.id,
                    force: true,
                },
            )
            .await,
    );
    assert!(!stopped.state.is_active());

    let shutdown = client
        .call(RpcMethod::SystemShutdown, ShutdownParams { force: true })
        .await;
    assert_eq!(shutdown["result"]["accepted"], true);
    daemon.wait().await.expect("daemon should stop");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn high_volume_capture_rotates_retains_and_reports_unavailable_sequences() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    paths
        .prepare()
        .expect("application paths should be prepared");
    let storage = Storage::open(paths.database_file()).expect("storage should open");
    let repositories = Repositories::new(storage.clone());
    repositories
        .settings
        .set(
            Settings {
                theme: ThemePreference::System,
                log_retention: LogRetentionSettings {
                    max_file_bytes: 1_024,
                    max_total_bytes: 4_096,
                    max_files_per_command: 2,
                },
                max_runs_per_command: 200,
                default_stop_timeout_ms: 10_000,
                launch_daemon_at_login: false,
                terminal_background_path: None,
                terminal_background_opacity: 14,
            },
            UtcTimestamp::new("2026-07-30T00:00:00Z"),
        )
        .await
        .expect("log retention settings should be stored");
    drop(repositories);
    drop(storage);

    let daemon = RunningDaemon::start(paths.clone())
        .await
        .expect("daemon should start");
    let runtime = daemon.runtime_info().clone();
    let mut client = TestClient::connect(&runtime.endpoint).await;
    let _ = client.hello(&runtime.token).await;
    let project_id = create_project(&mut client, &root.project()).await;
    let command_id = create_command(
        &mut client,
        project_id,
        "line-flood",
        vec!["line-flood".to_owned(), "5000".to_owned(), "128".to_owned()],
    )
    .await;
    let run = run_from(
        &client
            .call(RpcMethod::RunsStart, StartRunParams { command_id })
            .await,
    );
    let exited = wait_for_exit(&mut client, &run.id).await;
    assert_eq!(exited.exit_code, Some(0));
    wait_for_finalized_logs(paths.log_directory()).await;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let result = loop {
        let result = tail(&mut client, run.id.clone(), Some(0), 10_000).await;
        if result.gap.is_some() {
            break result;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "retention did not become visible through logs.tail"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(!result.entries.is_empty());
    assert!(
        result
            .entries
            .windows(2)
            .all(|entries| entries[1].seq > entries[0].seq)
    );
    let gap = result.gap.expect("bounded persistence should expose a gap");
    assert!(gap.first_missing_seq <= gap.last_missing_seq);

    let files = files_below(paths.log_directory());
    let segments = files
        .iter()
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("ndjson"))
        .count();
    assert!((1..=2).contains(&segments));
    assert!(
        files
            .iter()
            .all(|path| path.extension().and_then(|value| value.to_str()) != Some("active"))
    );

    let shutdown = client
        .call(RpcMethod::SystemShutdown, ShutdownParams { force: true })
        .await;
    assert_eq!(shutdown["result"]["accepted"], true);
    daemon.wait().await.expect("daemon should stop");
}
