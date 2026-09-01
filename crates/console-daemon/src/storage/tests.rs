use std::{collections::BTreeMap, fs, path::PathBuf};

use console_proto::{
    Command, ExecutionMode, LogRetentionSettings, Project, RestartPolicy, Run, RunState, Settings,
    ThemePreference, UtcTimestamp,
};
use rusqlite::{Connection, params};
use uuid::Uuid;

use super::{migrations::LATEST_SCHEMA_VERSION, *};

struct TemporaryDatabase {
    root: PathBuf,
    path: PathBuf,
}

impl TemporaryDatabase {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "project-console-storage-test-{}-{}",
            std::process::id(),
            Uuid::new_v4()
        ));
        fs::create_dir_all(&root).expect("temporary database directory should be created");
        let path = root.join("test.db");
        Self { root, path }
    }
}

impl Drop for TemporaryDatabase {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn timestamp(value: &str) -> UtcTimestamp {
    format!("2026-07-29T00:00:{value}Z").into()
}

fn project(id: &str, root_path: &str) -> Project {
    Project {
        id: id.into(),
        name: format!("Project {id}"),
        root_path: root_path.to_owned(),
        description: "A test project".to_owned(),
        tags: vec!["rust".to_owned(), "desktop".to_owned()],
        archived: false,
        pinned: false,
        git: None,
        created_at: timestamp("00"),
        updated_at: timestamp("00"),
    }
}

fn command(id: &str, project_id: &str, sort_order: i32) -> Command {
    Command {
        id: id.into(),
        project_id: project_id.into(),
        name: format!("Command {id}"),
        program: "cargo".to_owned(),
        args: vec!["run".to_owned()],
        cwd: Some(".".to_owned()),
        env: BTreeMap::from([("RUST_LOG".to_owned(), "info".to_owned())]),
        execution_mode: ExecutionMode::Direct,
        autostart: false,
        restart_policy: RestartPolicy::OnFailure,
        stop_timeout_ms: 5_000,
        sort_order,
        created_at: timestamp("01"),
        updated_at: timestamp("01"),
    }
}

#[tokio::test]
async fn migrations_are_idempotent_and_connection_pragmas_are_enabled() {
    let database = TemporaryDatabase::new();
    let storage = Storage::open(&database.path).expect("database should open");
    assert_eq!(
        storage.schema_version().await.expect("schema version"),
        LATEST_SCHEMA_VERSION
    );

    let (foreign_keys, journal_mode, busy_timeout): (i64, String, i64) = storage
        .execute(|connection| {
            Ok((
                connection.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?,
                connection.query_row("PRAGMA journal_mode", [], |row| row.get(0))?,
                connection.query_row("PRAGMA busy_timeout", [], |row| row.get(0))?,
            ))
        })
        .await
        .expect("pragmas should be readable");
    assert_eq!(foreign_keys, 1);
    assert_eq!(journal_mode.to_ascii_lowercase(), "wal");
    assert_eq!(busy_timeout, 5_000);
    drop(storage);

    let reopened = Storage::open(&database.path).expect("migrations should be idempotent");
    let migration_count: i64 = reopened
        .execute(|connection| {
            Ok(
                connection.query_row("SELECT COUNT(*) FROM schema_migrations", [], |row| {
                    row.get(0)
                })?,
            )
        })
        .await
        .expect("migration count should be readable");
    assert_eq!(migration_count, LATEST_SCHEMA_VERSION);
}

#[tokio::test]
async fn repositories_round_trip_entities_and_enforce_foreign_keys() {
    let storage = Storage::open_in_memory().expect("database should open");
    let repositories = Repositories::new(storage);
    let project = repositories
        .projects
        .insert(project("project-1", "C:/work/project-1"))
        .await
        .expect("project should be inserted");
    assert_eq!(
        repositories.projects.get(&project.id).await.expect("get"),
        Some(project.clone())
    );

    let stored_command = repositories
        .commands
        .insert(command("command-1", project.id.as_str(), 0))
        .await
        .expect("command should be inserted");
    assert_eq!(
        repositories
            .commands
            .get(&stored_command.id)
            .await
            .expect("get"),
        Some(stored_command.clone())
    );

    let run = Run {
        id: "run-1".into(),
        command_id: stored_command.id.clone(),
        pid: Some(42),
        state: RunState::Running,
        started_at: timestamp("02"),
        ended_at: None,
        exit_code: None,
        termination_reason: None,
        restart_attempt: 0,
    };
    repositories
        .runs
        .save(run.clone())
        .await
        .expect("run should be stored");
    assert_eq!(
        repositories.runs.get(&run.id).await.expect("get"),
        Some(run)
    );
    assert_eq!(
        repositories.runs.list_active().await.expect("active").len(),
        1
    );

    let settings = Settings {
        theme: ThemePreference::Dark,
        log_retention: LogRetentionSettings {
            max_file_bytes: 10_000_000,
            max_total_bytes: 100_000_000,
            max_files_per_command: 10,
        },
        max_runs_per_command: 50,
        default_stop_timeout_ms: 8_000,
        launch_daemon_at_login: true,
        terminal_background_path: None,
        terminal_background_opacity: 22,
    };
    repositories
        .settings
        .set(settings.clone(), timestamp("03"))
        .await
        .expect("settings should be stored");
    assert_eq!(
        repositories.settings.get().await.expect("get"),
        Some(settings)
    );

    let orphan = repositories
        .commands
        .insert(command("orphan", "missing-project", 0))
        .await;
    assert!(matches!(orphan, Err(StorageError::Sqlite(_))));

    let delete_with_history = repositories.projects.delete(&project.id).await;
    assert!(matches!(delete_with_history, Err(StorageError::Sqlite(_))));
}

#[tokio::test]
async fn failed_reorder_rolls_back_the_whole_transaction() {
    let storage = Storage::open_in_memory().expect("database should open");
    let repositories = Repositories::new(storage.clone());
    let project = repositories
        .projects
        .insert(project("project-1", "C:/work/project-1"))
        .await
        .expect("project should be inserted");
    let first = repositories
        .commands
        .insert(command("first", project.id.as_str(), 0))
        .await
        .expect("first command should be inserted");
    let second = repositories
        .commands
        .insert(command("second", project.id.as_str(), 1))
        .await
        .expect("second command should be inserted");

    storage
        .execute(|connection| {
            connection.execute_batch(
                r#"
                CREATE TRIGGER fail_first_sort_update
                BEFORE UPDATE OF sort_order ON commands
                WHEN OLD.id = 'first'
                BEGIN
                    SELECT RAISE(ABORT, 'injected reorder failure');
                END;
                "#,
            )?;
            Ok(())
        })
        .await
        .expect("failure trigger should be installed");

    let result = repositories
        .commands
        .reorder(
            &project.id,
            vec![second.id.clone(), first.id.clone()],
            timestamp("04"),
        )
        .await;
    assert!(matches!(result, Err(StorageError::Sqlite(_))));

    let commands = repositories
        .commands
        .list_for_project(&project.id)
        .await
        .expect("commands should list");
    assert_eq!(
        commands
            .into_iter()
            .map(|command| command.id)
            .collect::<Vec<_>>(),
        vec![first.id, second.id]
    );
}

#[tokio::test]
async fn pruning_keeps_the_newest_runs_per_command_and_spares_active_ones() {
    let storage = Storage::open_in_memory().expect("database should open");
    let repositories = Repositories::new(storage);
    let project = repositories
        .projects
        .insert(project("project-1", "C:/work/project-1"))
        .await
        .expect("project should be inserted");
    for index in 0..2 {
        repositories
            .commands
            .insert(command(
                &format!("command-{index}"),
                project.id.as_str(),
                index,
            ))
            .await
            .expect("command should be inserted");
    }

    // Five finished runs per command, oldest first, plus one active run that
    // the budget must never delete.
    for command_index in 0..2 {
        for run_index in 0..5 {
            repositories
                .runs
                .save(Run {
                    id: format!("command-{command_index}-run-{run_index}").into(),
                    command_id: format!("command-{command_index}").into(),
                    pid: None,
                    state: RunState::Exited,
                    started_at: timestamp(&format!("1{run_index}")),
                    ended_at: Some(timestamp(&format!("2{run_index}"))),
                    exit_code: Some(0),
                    termination_reason: None,
                    restart_attempt: 0,
                })
                .await
                .expect("finished run should be stored");
        }
    }
    repositories
        .runs
        .save(Run {
            id: "command-0-active".into(),
            command_id: "command-0".into(),
            pid: Some(7),
            state: RunState::Running,
            started_at: timestamp("30"),
            ended_at: None,
            exit_code: None,
            termination_reason: None,
            restart_attempt: 0,
        })
        .await
        .expect("active run should be stored");

    let removed = repositories
        .runs
        .prune_finished(2)
        .await
        .expect("pruning should succeed");
    // Four from the command whose active run took a slot, three from the other.
    assert_eq!(removed.len(), 7, "{removed:?}");

    let first = repositories
        .runs
        .list_for_command(&"command-0".into())
        .await
        .expect("history should be readable")
        .into_iter()
        .map(|run| run.id.0)
        .collect::<Vec<_>>();
    // The active run occupies the newest slot, so only one finished run stays.
    assert_eq!(first, vec!["command-0-active", "command-0-run-4"]);

    let second = repositories
        .runs
        .list_for_command(&"command-1".into())
        .await
        .expect("history should be readable")
        .into_iter()
        .map(|run| run.id.0)
        .collect::<Vec<_>>();
    assert_eq!(second, vec!["command-1-run-4", "command-1-run-3"]);

    let again = repositories
        .runs
        .prune_finished(2)
        .await
        .expect("pruning should be idempotent");
    assert!(again.is_empty(), "{again:?}");
}

#[tokio::test]
async fn failed_command_delete_restores_historical_runs() {
    let storage = Storage::open_in_memory().expect("database should open");
    let repositories = Repositories::new(storage.clone());
    let project = repositories
        .projects
        .insert(project("project-1", "C:/work/project-1"))
        .await
        .expect("project should be inserted");
    let command = repositories
        .commands
        .insert(command("command-1", project.id.as_str(), 0))
        .await
        .expect("command should be inserted");
    let run = Run {
        id: "run-history".into(),
        command_id: command.id.clone(),
        pid: None,
        state: RunState::Exited,
        started_at: timestamp("02"),
        ended_at: Some(timestamp("03")),
        exit_code: Some(0),
        termination_reason: None,
        restart_attempt: 0,
    };
    repositories
        .runs
        .save(run.clone())
        .await
        .expect("historical run should be stored");
    storage
        .execute(|connection| {
            connection.execute_batch(
                r#"
                CREATE TRIGGER fail_command_delete
                BEFORE DELETE ON commands
                WHEN OLD.id = 'command-1'
                BEGIN
                    SELECT RAISE(ABORT, 'injected command delete failure');
                END;
                "#,
            )?;
            Ok(())
        })
        .await
        .expect("failure trigger should be installed");

    let result = repositories.commands.delete_if_inactive(&command.id).await;
    assert!(matches!(result, Err(StorageError::Sqlite(_))));
    assert_eq!(
        repositories.commands.get(&command.id).await.expect("get"),
        Some(command)
    );
    assert_eq!(
        repositories.runs.get(&run.id).await.expect("get"),
        Some(run)
    );
}

#[tokio::test]
async fn corrupted_json_is_reported_with_field_context() {
    let storage = Storage::open_in_memory().expect("database should open");
    let repositories = Repositories::new(storage.clone());
    let project = repositories
        .projects
        .insert(project("project-1", "C:/work/project-1"))
        .await
        .expect("project should be inserted");

    storage
        .execute(move |connection| {
            connection.execute(
                "UPDATE projects SET tags_json = ?2 WHERE id = ?1",
                params![project.id.0, "{not-json}"],
            )?;
            Ok(())
        })
        .await
        .expect("corruption fixture should be written");

    let result = repositories.projects.get(&"project-1".into()).await;
    assert!(matches!(
        result,
        Err(StorageError::InvalidJson {
            entity: "projects",
            field: "tags_json",
            ..
        })
    ));
}

#[tokio::test]
async fn migration_two_reconciles_legacy_active_runs_before_enforcing_single_active() {
    let database = TemporaryDatabase::new();
    let connection = Connection::open(&database.path).expect("legacy database should open");
    connection
        .execute_batch(
            r#"
            CREATE TABLE schema_migrations (
                version INTEGER PRIMARY KEY NOT NULL,
                applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );
            INSERT INTO schema_migrations(version) VALUES (1);

            CREATE TABLE projects (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                root_path TEXT NOT NULL UNIQUE,
                description TEXT NOT NULL DEFAULT '',
                tags_json TEXT NOT NULL DEFAULT '[]',
                archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE runs (
                id TEXT PRIMARY KEY NOT NULL,
                command_id TEXT NOT NULL,
                pid INTEGER,
                state TEXT NOT NULL,
                started_at TEXT NOT NULL,
                ended_at TEXT,
                exit_code INTEGER,
                termination_reason TEXT,
                restart_attempt INTEGER NOT NULL DEFAULT 0
            );
            INSERT INTO runs(id, command_id, pid, state, started_at)
                VALUES ('legacy-1', 'command-1', 10, 'running', '2026-07-29T00:00:00Z');
            INSERT INTO runs(id, command_id, pid, state, started_at)
                VALUES ('legacy-2', 'command-1', 11, 'restarting', '2026-07-29T00:00:01Z');
            "#,
        )
        .expect("legacy schema should be created");
    drop(connection);

    let storage = Storage::open(&database.path).expect("legacy database should migrate");
    let reconciled: (i64, i64) = storage
        .execute(|connection| {
            Ok((
                connection.query_row(
                    "SELECT COUNT(*) FROM runs WHERE state = 'failed' AND pid IS NULL AND ended_at IS NOT NULL",
                    [],
                    |row| row.get(0),
                )?,
                connection.query_row(
                    "SELECT COUNT(*) FROM schema_migrations",
                    [],
                    |row| row.get(0),
                )?,
            ))
        })
        .await
        .expect("reconciled runs should be queryable");
    assert_eq!(reconciled, (2, LATEST_SCHEMA_VERSION));

    storage
        .execute(|connection| {
            connection.execute(
                "INSERT INTO runs(id, command_id, state, started_at) VALUES ('active-1', 'command-1', 'running', '2026-07-29T00:00:02Z')",
                [],
            )?;
            Ok(())
        })
        .await
        .expect("first active run should be accepted");
    let duplicate = storage
        .execute(|connection| {
            connection.execute(
                "INSERT INTO runs(id, command_id, state, started_at) VALUES ('active-2', 'command-1', 'starting', '2026-07-29T00:00:03Z')",
                [],
            )?;
            Ok(())
        })
        .await;
    assert!(matches!(duplicate, Err(StorageError::Sqlite(_))));
}

#[tokio::test]
async fn migration_four_retires_pins_left_on_archived_projects() {
    let database = TemporaryDatabase::new();
    let connection = Connection::open(&database.path).expect("legacy database should open");
    connection
        .execute_batch(
            r#"
            CREATE TABLE schema_migrations (
                version INTEGER PRIMARY KEY NOT NULL,
                applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );
            INSERT INTO schema_migrations(version) VALUES (1), (2), (3);

            CREATE TABLE projects (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL,
                root_path TEXT NOT NULL UNIQUE,
                description TEXT NOT NULL DEFAULT '',
                tags_json TEXT NOT NULL DEFAULT '[]',
                archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1))
            );
            INSERT INTO projects(id, name, root_path, archived, pinned, created_at, updated_at)
                VALUES ('archived', 'Archived', 'C:/archived', 1, 1,
                        '2026-07-29T00:00:00Z', '2026-07-29T00:00:00Z');
            INSERT INTO projects(id, name, root_path, archived, pinned, created_at, updated_at)
                VALUES ('active', 'Active', 'C:/active', 0, 1,
                        '2026-07-29T00:00:00Z', '2026-07-29T00:00:00Z');
            "#,
        )
        .expect("legacy schema should be created");
    drop(connection);

    let storage = Storage::open(&database.path).expect("legacy database should migrate");
    let pins: (i64, i64) = storage
        .execute(|connection| {
            Ok((
                connection.query_row(
                    "SELECT pinned FROM projects WHERE id = 'archived'",
                    [],
                    |row| row.get(0),
                )?,
                connection.query_row(
                    "SELECT pinned FROM projects WHERE id = 'active'",
                    [],
                    |row| row.get(0),
                )?,
            ))
        })
        .await
        .expect("pins should be readable");
    assert_eq!(pins, (0, 1), "only the archived pin may be retired");
}
