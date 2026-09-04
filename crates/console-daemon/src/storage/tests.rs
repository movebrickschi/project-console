use std::{collections::BTreeMap, fs, path::PathBuf};

use console_proto::{
    Command, ExecutionMode, Host, LogRetentionSettings, NotifyChannel, ProcessWatch,
    ProcessWatchKind, Project, RestartPolicy, Run, RunState, Settings, SshAuthMethod,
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

            CREATE TABLE settings (
                key TEXT PRIMARY KEY NOT NULL,
                value_json TEXT NOT NULL,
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

            CREATE TABLE settings (
                key TEXT PRIMARY KEY NOT NULL,
                value_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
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

/// The v7 shape: one global DingTalk webhook inside the settings blob and
/// watches that inherit it implicitly.
fn seed_v7_database(path: &std::path::Path, webhook: Option<&str>) {
    let connection = Connection::open(path).expect("legacy database should open");
    connection
        .execute_batch(
            r#"
            CREATE TABLE schema_migrations (
                version INTEGER PRIMARY KEY NOT NULL,
                applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
            );
            INSERT INTO schema_migrations(version) VALUES (1), (2), (3), (4), (5), (6), (7);

            CREATE TABLE settings (
                key TEXT PRIMARY KEY NOT NULL,
                value_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE hosts (
                id TEXT PRIMARY KEY NOT NULL,
                name TEXT NOT NULL UNIQUE,
                address TEXT NOT NULL,
                port INTEGER NOT NULL DEFAULT 22,
                username TEXT NOT NULL,
                auth_method TEXT NOT NULL DEFAULT 'password',
                private_key_path TEXT,
                group_name TEXT NOT NULL DEFAULT '',
                tags_json TEXT NOT NULL DEFAULT '[]',
                has_secret INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                last_connected_at TEXT
            );
            INSERT INTO hosts(id, name, address, username, created_at, updated_at)
                VALUES ('host-1', 'box', '10.0.0.1', 'root',
                        '2026-07-29T00:00:00Z', '2026-07-29T00:00:00Z');

            CREATE TABLE process_watches (
                id TEXT PRIMARY KEY NOT NULL,
                host_id TEXT NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
                target_kind TEXT NOT NULL CHECK (target_kind IN ('systemd', 'container', 'exe')),
                target TEXT NOT NULL,
                label TEXT NOT NULL,
                scope TEXT,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL,
                last_error TEXT,
                UNIQUE(host_id, target_kind, target)
            );
            INSERT INTO process_watches(id, host_id, target_kind, target, label, scope,
                                        created_at, updated_at, last_error)
                VALUES ('watch-1', 'host-1', 'systemd', 'nginx.service', 'Nginx', 'system',
                        '2026-07-29T00:00:01Z', '2026-07-29T00:00:01Z', 'linger warning');
            "#,
        )
        .expect("legacy schema should be created");
    let mut value = serde_json::json!({
        "theme": "dark",
        "logRetention": { "maxFileBytes": 8388608, "maxTotalBytes": 536870912, "maxFilesPerCommand": 64 },
        "maxRunsPerCommand": 200,
        "defaultStopTimeoutMs": 10000,
        "launchDaemonAtLogin": false,
        "terminalBackgroundPath": null,
        "terminalBackgroundOpacity": 22,
    });
    if let Some(webhook) = webhook {
        value["dingtalkWebhookUrl"] = serde_json::json!(webhook);
        value["dingtalkSecret"] = serde_json::json!("SEC123");
    }
    connection
        .execute(
            "INSERT INTO settings(key, value_json, updated_at) VALUES ('application', ?1, '2026-07-29T00:00:00Z')",
            params![value.to_string()],
        )
        .expect("legacy settings should be stored");
}

#[tokio::test]
async fn migration_eight_turns_the_global_webhook_into_a_channel_the_watches_keep() {
    let database = TemporaryDatabase::new();
    seed_v7_database(
        &database.path,
        Some("https://oapi.dingtalk.com/robot/send?access_token=legacy"),
    );

    let storage = Storage::open(&database.path).expect("legacy database should migrate");
    let channels = NotifyChannelRepository::new(storage.clone());
    let watches = ProcessWatchRepository::new(storage.clone());
    let settings = SettingsRepository::new(storage.clone());

    let listed = channels.list().await.expect("channels");
    assert_eq!(listed.len(), 1, "the one webhook becomes the one channel");
    assert_eq!(
        listed[0].webhook_url,
        "https://oapi.dingtalk.com/robot/send?access_token=legacy"
    );
    assert_eq!(listed[0].secret.as_deref(), Some("SEC123"));

    let kept = watches
        .list_for_host(&"host-1".into())
        .await
        .expect("watches");
    assert_eq!(kept.len(), 1, "an existing watch survives the rebuild");
    assert_eq!(kept[0].id.as_str(), "watch-1");
    assert_eq!(kept[0].channel_id, listed[0].id);
    assert_eq!(kept[0].scope.as_deref(), Some("system"));
    assert_eq!(kept[0].last_error.as_deref(), Some("linger warning"));

    // The secret must not linger in the settings blob once it has a home.
    let raw: String = storage
        .execute(|connection| {
            Ok(connection.query_row(
                "SELECT value_json FROM settings WHERE key = 'application'",
                [],
                |row| row.get(0),
            )?)
        })
        .await
        .expect("settings row");
    assert!(!raw.contains("dingtalk"), "{raw}");
    let decoded = settings
        .get()
        .await
        .expect("settings decode")
        .expect("settings present");
    assert_eq!(decoded.theme, ThemePreference::Dark);

    // The channel is still referenced, so the cascade rules hold after the rebuild.
    assert_eq!(
        channels.watch_labels(&listed[0].id).await.expect("labels"),
        vec!["Nginx".to_owned()]
    );
}

#[tokio::test]
async fn migration_eight_drops_watches_that_never_had_a_webhook_to_fire() {
    let database = TemporaryDatabase::new();
    seed_v7_database(&database.path, None);

    let storage = Storage::open(&database.path).expect("legacy database should migrate");
    let channels = NotifyChannelRepository::new(storage.clone());
    let watches = ProcessWatchRepository::new(storage);

    assert!(channels.list().await.expect("channels").is_empty());
    assert!(
        watches
            .list_for_host(&"host-1".into())
            .await
            .expect("watches")
            .is_empty(),
        "a watch with no channel to inherit could never alert and is not kept broken"
    );
}

#[tokio::test]
async fn process_watches_round_trip_and_cascade_when_host_is_deleted() {
    let storage = Storage::open_in_memory().expect("database should open");
    let hosts = HostRepository::new(storage.clone());
    let channels = NotifyChannelRepository::new(storage.clone());
    let watches = ProcessWatchRepository::new(storage);
    let channel = channels
        .insert(NotifyChannel {
            id: "channel-1".into(),
            name: "运维群".to_owned(),
            webhook_url: "https://oapi.dingtalk.com/robot/send?access_token=a".to_owned(),
            secret: None,
            created_at: timestamp("00"),
            updated_at: timestamp("00"),
        })
        .await
        .expect("channel should be inserted");
    let host = Host {
        id: "host-1".into(),
        name: "box".to_owned(),
        address: "192.168.1.10".to_owned(),
        port: 22,
        username: "root".to_owned(),
        auth_method: SshAuthMethod::Password,
        private_key_path: None,
        group: String::new(),
        tags: Vec::new(),
        has_secret: false,
        has_sudo_secret: false,
        created_at: timestamp("00"),
        updated_at: timestamp("00"),
        last_connected_at: None,
    };
    hosts
        .insert(host.clone())
        .await
        .expect("host should be inserted");
    let watch = ProcessWatch {
        id: "watch-1".into(),
        host_id: host.id.clone(),
        channel_id: channel.id.clone(),
        kind: ProcessWatchKind::Systemd,
        target: "nginx.service".to_owned(),
        label: "Nginx".to_owned(),
        scope: Some("system".to_owned()),
        created_at: timestamp("01"),
        updated_at: timestamp("01"),
        last_error: None,
    };
    let stored = watches
        .upsert(watch.clone())
        .await
        .expect("watch should be stored");
    assert_eq!(stored.id.as_str(), "watch-1");
    assert_eq!(
        watches.list_for_host(&host.id).await.expect("list"),
        vec![stored.clone()]
    );

    let again = watches
        .upsert(ProcessWatch {
            label: "Web".to_owned(),
            updated_at: timestamp("02"),
            ..watch
        })
        .await
        .expect("same target should keep the id");
    assert_eq!(again.id.as_str(), "watch-1");
    assert_eq!(again.label, "Web");

    // A channel still in use names the watches blocking its removal.
    assert_eq!(
        channels.watch_labels(&channel.id).await.expect("labels"),
        vec!["Web".to_owned()]
    );

    assert!(hosts.delete(&host.id).await.expect("host should delete"));
    assert!(
        watches
            .list_for_host(&host.id)
            .await
            .expect("cascaded list")
            .is_empty()
    );
    // Deleting the host frees the channel, which outlives it.
    assert!(
        channels
            .watch_labels(&channel.id)
            .await
            .expect("labels")
            .is_empty()
    );
    assert!(channels.delete(&channel.id).await.expect("channel delete"));
}
