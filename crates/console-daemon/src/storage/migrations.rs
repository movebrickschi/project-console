//! Ordered, transactional SQLite schema migrations.

use std::time::Duration;

use rusqlite::{Connection, TransactionBehavior, params};

use super::{StorageError, StorageResult};

pub const LATEST_SCHEMA_VERSION: i64 = 9;

struct Migration {
    version: i64,
    sql: &'static str,
}

const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        sql: r#"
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

        CREATE TABLE commands (
            id TEXT PRIMARY KEY NOT NULL,
            project_id TEXT NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            program TEXT NOT NULL,
            args_json TEXT NOT NULL DEFAULT '[]',
            cwd TEXT,
            env_json TEXT NOT NULL DEFAULT '{}',
            execution_mode TEXT NOT NULL DEFAULT 'direct'
                CHECK (execution_mode IN ('direct', 'shell')),
            autostart INTEGER NOT NULL DEFAULT 0 CHECK (autostart IN (0, 1)),
            restart_policy TEXT NOT NULL DEFAULT 'never'
                CHECK (restart_policy IN ('never', 'on-failure', 'always')),
            stop_timeout_ms INTEGER NOT NULL DEFAULT 10000 CHECK (stop_timeout_ms > 0),
            sort_order INTEGER NOT NULL DEFAULT 0,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            UNIQUE(project_id, name)
        );

        CREATE TABLE runs (
            id TEXT PRIMARY KEY NOT NULL,
            command_id TEXT NOT NULL REFERENCES commands(id) ON DELETE RESTRICT,
            pid INTEGER,
            state TEXT NOT NULL
                CHECK (state IN ('starting', 'running', 'stopping', 'exited', 'failed', 'restarting')),
            started_at TEXT NOT NULL,
            ended_at TEXT,
            exit_code INTEGER,
            termination_reason TEXT,
            restart_attempt INTEGER NOT NULL DEFAULT 0 CHECK (restart_attempt >= 0)
        );

        CREATE TABLE settings (
            key TEXT PRIMARY KEY NOT NULL,
            value_json TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        CREATE INDEX idx_projects_archived_name
            ON projects(archived, name COLLATE NOCASE, id);
        CREATE INDEX idx_commands_project_sort
            ON commands(project_id, sort_order, id);
        CREATE INDEX idx_runs_command_started
            ON runs(command_id, started_at DESC, id);
        CREATE INDEX idx_runs_state
            ON runs(state);
    "#,
    },
    Migration {
        version: 2,
        sql: r#"
        -- Any active v1 snapshot predates this daemon instance and cannot have
        -- a live in-memory owner. Reconcile it before enforcing single-active.
        UPDATE runs
        SET pid = NULL,
            state = 'failed',
            ended_at = COALESCE(ended_at, strftime('%Y-%m-%dT%H:%M:%fZ', 'now')),
            exit_code = NULL,
            termination_reason = 'daemon restarted before the active process could be reconciled'
        WHERE state IN ('starting', 'running', 'stopping', 'restarting');

        CREATE UNIQUE INDEX idx_runs_one_active_per_command
            ON runs(command_id)
            WHERE state IN ('starting', 'running', 'stopping', 'restarting');
    "#,
    },
    Migration {
        version: 3,
        sql: r#"
        ALTER TABLE projects
            ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1));
    "#,
    },
    Migration {
        version: 4,
        sql: r#"
        -- v3 let a project be archived and pinned at once, which hid the pin in
        -- the default list and floated the project above active ones elsewhere.
        UPDATE projects SET pinned = 0 WHERE archived = 1;
    "#,
    },
    Migration {
        version: 5,
        sql: r#"
        -- Registered SSH hosts. Secrets live in the OS credential store; the
        -- row only records whether one exists.
        CREATE TABLE hosts (
            id TEXT PRIMARY KEY NOT NULL,
            name TEXT NOT NULL UNIQUE,
            address TEXT NOT NULL,
            port INTEGER NOT NULL DEFAULT 22 CHECK (port BETWEEN 1 AND 65535),
            username TEXT NOT NULL,
            auth_method TEXT NOT NULL DEFAULT 'password'
                CHECK (auth_method IN ('password', 'privateKey')),
            private_key_path TEXT,
            group_name TEXT NOT NULL DEFAULT '',
            tags_json TEXT NOT NULL DEFAULT '[]',
            has_secret INTEGER NOT NULL DEFAULT 0 CHECK (has_secret IN (0, 1)),
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            last_connected_at TEXT
        );

        CREATE INDEX idx_hosts_name
            ON hosts(name COLLATE NOCASE, id);

        -- Trust-on-first-use fingerprints for SSH server keys, one per
        -- endpoint and key algorithm.
        CREATE TABLE ssh_known_hosts (
            address TEXT NOT NULL,
            port INTEGER NOT NULL,
            key_type TEXT NOT NULL,
            fingerprint TEXT NOT NULL,
            first_seen_at TEXT NOT NULL,
            PRIMARY KEY (address, port, key_type)
        );
    "#,
    },
    Migration {
        version: 6,
        sql: r#"
        -- Per-host terminal command and path history. Unlimited by design:
        -- rows are only removed when the host is deleted or the operator
        -- clears them. Secrets never belong here; the recorder skips
        -- control sequences and empty lines.
        CREATE TABLE terminal_history (
            id TEXT PRIMARY KEY NOT NULL,
            host_id TEXT NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
            kind TEXT NOT NULL CHECK (kind IN ('command', 'path')),
            value TEXT NOT NULL,
            used_at TEXT NOT NULL,
            use_count INTEGER NOT NULL DEFAULT 1 CHECK (use_count >= 1),
            UNIQUE(host_id, kind, value)
        );

        CREATE INDEX idx_terminal_history_host_used
            ON terminal_history(host_id, kind, used_at DESC, id);
    "#,
    },
    Migration {
        version: 7,
        sql: r#"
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

        CREATE INDEX idx_process_watches_host
            ON process_watches(host_id, target_kind, target);
    "#,
    },
    Migration {
        version: 8,
        sql: r#"
        -- Alert delivery moved from one global DingTalk robot to named channels,
        -- so different processes can notify different groups.
        CREATE TABLE notify_channels (
            id TEXT PRIMARY KEY NOT NULL,
            name TEXT NOT NULL UNIQUE,
            webhook_url TEXT NOT NULL,
            secret TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL
        );

        -- Carry the previous global webhook over as the first channel.
        INSERT INTO notify_channels(id, name, webhook_url, secret, created_at, updated_at)
        SELECT
            'channel-migrated-default',
            '默认',
            json_extract(value_json, '$.dingtalkWebhookUrl'),
            json_extract(value_json, '$.dingtalkSecret'),
            strftime('%Y-%m-%dT%H:%M:%SZ', 'now'),
            strftime('%Y-%m-%dT%H:%M:%SZ', 'now')
        FROM settings
        WHERE key = 'application'
          AND json_extract(value_json, '$.dingtalkWebhookUrl') IS NOT NULL
          AND json_extract(value_json, '$.dingtalkWebhookUrl') <> '';

        UPDATE settings
        SET value_json = json_remove(value_json, '$.dingtalkWebhookUrl', '$.dingtalkSecret')
        WHERE key = 'application';

        -- Rebuild so channel_id can be NOT NULL; watches predate the column.
        CREATE TABLE process_watches_v8 (
            id TEXT PRIMARY KEY NOT NULL,
            host_id TEXT NOT NULL REFERENCES hosts(id) ON DELETE CASCADE,
            channel_id TEXT NOT NULL REFERENCES notify_channels(id),
            target_kind TEXT NOT NULL CHECK (target_kind IN ('systemd', 'container', 'exe')),
            target TEXT NOT NULL,
            label TEXT NOT NULL,
            scope TEXT,
            created_at TEXT NOT NULL,
            updated_at TEXT NOT NULL,
            last_error TEXT,
            UNIQUE(host_id, target_kind, target)
        );

        -- A watch with no channel to inherit had no webhook to fire through,
        -- so it could never have alerted; it is dropped rather than kept broken.
        INSERT INTO process_watches_v8(
            id, host_id, channel_id, target_kind, target, label, scope,
            created_at, updated_at, last_error
        )
        SELECT
            watch.id, watch.host_id, channel.id, watch.target_kind, watch.target,
            watch.label, watch.scope, watch.created_at, watch.updated_at, watch.last_error
        FROM process_watches AS watch
        JOIN notify_channels AS channel ON channel.id = 'channel-migrated-default';

        DROP TABLE process_watches;
        ALTER TABLE process_watches_v8 RENAME TO process_watches;

        CREATE INDEX idx_process_watches_host
            ON process_watches(host_id, target_kind, target);
        CREATE INDEX idx_process_watches_channel
            ON process_watches(channel_id);
    "#,
    },
    Migration {
        version: 9,
        sql: r#"
        -- An optional sudo password per host, for daemon-run scripts that need
        -- more than the login user has. Like the login secret it lives in the
        -- OS credential store; the row only records that one exists.
        ALTER TABLE hosts
            ADD COLUMN has_sudo_secret INTEGER NOT NULL DEFAULT 0
                CHECK (has_sudo_secret IN (0, 1));
    "#,
    },
];

pub(crate) fn initialize(connection: &mut Connection) -> StorageResult<()> {
    connection.busy_timeout(Duration::from_secs(5))?;
    connection.pragma_update(None, "foreign_keys", true)?;
    connection.pragma_update(None, "journal_mode", "WAL")?;
    connection.pragma_update(None, "synchronous", "NORMAL")?;
    migrate(connection)
}

fn migrate(connection: &mut Connection) -> StorageResult<()> {
    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY NOT NULL,
            applied_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        "#,
    )?;

    let current = schema_version(connection)?;
    if current > LATEST_SCHEMA_VERSION {
        return Err(StorageError::SchemaTooNew {
            found: current,
            supported: LATEST_SCHEMA_VERSION,
        });
    }

    for migration in MIGRATIONS
        .iter()
        .filter(|migration| migration.version > current)
    {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        transaction.execute_batch(migration.sql)?;
        transaction.execute(
            "INSERT INTO schema_migrations(version) VALUES (?1)",
            params![migration.version],
        )?;
        transaction.commit()?;
    }

    Ok(())
}

pub(crate) fn schema_version(connection: &Connection) -> StorageResult<i64> {
    Ok(connection.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |row| row.get(0),
    )?)
}
