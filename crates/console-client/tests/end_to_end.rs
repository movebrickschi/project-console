//! End-to-end smoke test over the real sidecar binary.
//!
//! Covers the completion criteria that cannot be checked by unit tests:
//! persistence across daemon restarts, managed processes surviving a GUI exit,
//! state recovery when the GUI reopens, whole-process-tree termination and log
//! readability after a reconnect.

#![forbid(unsafe_code)]

use std::{collections::BTreeMap, fs, path::PathBuf, time::Duration};

use console_client::{ClientConfig, ConnectionState, DaemonClient};
use console_proto::{
    AckResult, AppPaths, CommandId, CommandResult, CreateCommandParams, CreateProjectParams,
    ExecutionMode, GetRunParams, ListProjectsParams, ListProjectsResult, ListRunsParams,
    ListRunsResult, ProjectArchiveFilter, ProjectId, ProjectResult, ProjectSort, RestartPolicy,
    RpcMethod, Run, RunResult, ShutdownParams, StartRunParams, StopRunParams, TailLogsParams,
    TailLogsResult,
};
use tokio::time::Instant;
use uuid::Uuid;

struct TemporaryRoot(PathBuf);

impl TemporaryRoot {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "project-console-e2e-{}-{}",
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

/// Starts a GUI-equivalent client that may launch the sidecar itself.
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

async fn wait_for_state(client: &DaemonClient, run_id: &str, active: bool) -> Run {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let result: RunResult = client
            .call_typed(
                RpcMethod::RunsGet,
                &GetRunParams {
                    run_id: run_id.into(),
                },
            )
            .await
            .expect("runs.get should succeed");
        if result.run.state.is_active() == active {
            return result.run;
        }
        assert!(
            Instant::now() < deadline,
            "run {run_id} never reached active={active}: {:?}",
            result.run
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn survives_gui_restarts_stops_process_trees_and_keeps_logs() {
    let root = TemporaryRoot::new();
    let paths = root.paths();
    let fixture = workspace_binary("process-fixture");
    let marker = root.0.join("descendant.txt");

    // 1. First GUI session registers a project and a long-lived command.
    let first = connect(&paths, "e2e-first").await;
    let project: ProjectResult = first
        .call_typed(
            RpcMethod::ProjectsCreate,
            &CreateProjectParams {
                name: "End to end".to_owned(),
                root_path: root.project().to_string_lossy().into_owned(),
                description: "smoke".to_owned(),
                tags: vec!["e2e".to_owned()],
            },
        )
        .await
        .expect("projects.create should succeed");
    let project_id: ProjectId = project.project.id.clone();

    let command: CommandResult = first
        .call_typed(
            RpcMethod::CommandsCreate,
            &CreateCommandParams {
                project_id: project_id.clone(),
                name: "tree".to_owned(),
                program: fixture.to_string_lossy().into_owned(),
                // The descendant only writes its marker after a delay that is
                // long enough for the stop below to preempt it.
                args: vec![
                    "tree".to_owned(),
                    marker.to_string_lossy().into_owned(),
                    "4000".to_owned(),
                ],
                cwd: None,
                env: BTreeMap::from([("RUST_LOG".to_owned(), "info".to_owned())]),
                execution_mode: ExecutionMode::Direct,
                autostart: false,
                restart_policy: RestartPolicy::Never,
                stop_timeout_ms: 500,
            },
        )
        .await
        .expect("commands.create should succeed");
    let command_id: CommandId = command.command.id.clone();

    let started: RunResult = first
        .call_typed(
            RpcMethod::RunsStart,
            &StartRunParams {
                command_id: command_id.clone(),
            },
        )
        .await
        .expect("runs.start should succeed");
    let run_id = started.run.id.clone();
    let running = wait_for_state(&first, run_id.as_str(), true).await;
    assert!(running.pid.is_some());

    // 2. Closing the GUI must not disturb the daemon or its managed process.
    first.stop();
    tokio::time::sleep(Duration::from_millis(300)).await;

    // 3. Reopening the GUI recovers authoritative state from snapshots.
    let second = connect(&paths, "e2e-second").await;
    let projects: ListProjectsResult = second
        .call_typed(
            RpcMethod::ProjectsList,
            &ListProjectsParams {
                query: None,
                tags: Vec::new(),
                archived: ProjectArchiveFilter::All,
                sort: ProjectSort::Name,
                descending: false,
                offset: 0,
                limit: 50,
            },
        )
        .await
        .expect("projects.list should succeed");
    assert_eq!(projects.items.len(), 1);
    assert_eq!(projects.items[0].id, project_id);

    let runs: ListRunsResult = second
        .call_typed(
            RpcMethod::RunsList,
            &ListRunsParams {
                project_id: Some(project_id.clone()),
                command_id: None,
                active_only: true,
                limit: 20,
            },
        )
        .await
        .expect("runs.list should succeed");
    assert_eq!(runs.items.len(), 1, "the managed run survived the GUI exit");
    assert_eq!(runs.items[0].id, run_id);

    // 4. Stopping the run terminates the whole process tree, so the descendant
    //    never gets the chance to write its marker file.
    let stopped: RunResult = second
        .call_typed(
            RpcMethod::RunsStop,
            &StopRunParams {
                run_id: run_id.clone(),
                force: false,
            },
        )
        .await
        .expect("runs.stop should succeed");
    assert!(!stopped.run.state.is_active());
    let _ = wait_for_state(&second, run_id.as_str(), false).await;
    // Wait past the descendant's write deadline so a survivor would be visible.
    tokio::time::sleep(Duration::from_millis(6_000)).await;
    assert!(
        !marker.exists(),
        "a descendant survived the stop and wrote {}",
        marker.display()
    );

    // 5. Logs captured before the GUI restart stay readable by sequence.
    let logs: TailLogsResult = second
        .call_typed(
            RpcMethod::LogsTail,
            &TailLogsParams {
                run_id: run_id.clone(),
                after_seq: Some(0),
                limit: 100,
            },
        )
        .await
        .expect("logs.tail should succeed");
    assert!(logs.gap.is_none());
    assert!(
        logs.entries
            .iter()
            .any(|entry| entry.text == "tree-root-started"),
        "logs recorded before the GUI restart must remain readable: {:?}",
        logs.entries
    );

    // 6. An explicit shutdown stops the daemon and cleans up discovery data.
    let acknowledged: AckResult = second
        .call_typed(RpcMethod::SystemShutdown, &ShutdownParams { force: false })
        .await
        .expect("system.shutdown should be acknowledged");
    assert!(acknowledged.accepted);
    second.stop();

    let deadline = Instant::now() + Duration::from_secs(20);
    while paths.runtime_file().exists() {
        assert!(
            Instant::now() < deadline,
            "the daemon did not clean up its runtime record"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    // 7. Restarting proves the data was persisted, and reconciliation clears
    //    the run that lost its owner when the daemon stopped.
    let third = connect(&paths, "e2e-third").await;
    let persisted: ListProjectsResult = third
        .call_typed(
            RpcMethod::ProjectsList,
            &ListProjectsParams {
                query: Some("end".to_owned()),
                tags: vec!["e2e".to_owned()],
                archived: ProjectArchiveFilter::All,
                sort: ProjectSort::Name,
                descending: false,
                offset: 0,
                limit: 50,
            },
        )
        .await
        .expect("projects.list should succeed after restart");
    assert_eq!(persisted.items.len(), 1);
    assert_eq!(persisted.items[0].name, "End to end");
    assert_eq!(persisted.items[0].tags, vec!["e2e".to_owned()]);

    let orphaned: ListRunsResult = third
        .call_typed(
            RpcMethod::RunsList,
            &ListRunsParams {
                project_id: Some(project_id),
                command_id: Some(command_id.clone()),
                active_only: true,
                limit: 20,
            },
        )
        .await
        .expect("runs.list should succeed after restart");
    assert!(
        orphaned.items.is_empty(),
        "startup reconciliation must not leave active runs without a process: {:?}",
        orphaned.items
    );

    // 8. Deleting a command reclaims its log directory from disk.
    let logs_root = paths.log_directory().to_path_buf();
    let before = fs::read_dir(&logs_root)
        .map(|entries| entries.count())
        .unwrap_or(0);
    assert!(before > 0, "the run should have produced a log directory");
    let deleted: console_proto::DeleteResult = third
        .call_typed(
            RpcMethod::CommandsDelete,
            &console_proto::DeleteCommandParams {
                command_id: command_id.clone(),
            },
        )
        .await
        .expect("commands.delete should succeed");
    assert!(deleted.deleted);
    assert!(
        !logs_root.join(command_id.as_str()).exists(),
        "deleting a command must remove its stored logs"
    );

    let final_shutdown: AckResult = third
        .call_typed(RpcMethod::SystemShutdown, &ShutdownParams { force: true })
        .await
        .expect("final shutdown should be acknowledged");
    assert!(final_shutdown.accepted);
    third.stop();

    let deadline = Instant::now() + Duration::from_secs(20);
    while paths.runtime_file().exists() {
        assert!(Instant::now() < deadline, "final shutdown did not clean up");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}
