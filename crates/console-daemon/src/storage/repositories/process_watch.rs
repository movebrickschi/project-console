use console_proto::{
    HostId, NotifyChannelId, ProcessWatch, ProcessWatchId, ProcessWatchKind, UtcTimestamp,
};
use rusqlite::{OptionalExtension, Row, params};
use uuid::Uuid;

use super::{Storage, StorageResult};

#[derive(Clone)]
pub struct ProcessWatchRepository {
    storage: Storage,
}

impl ProcessWatchRepository {
    pub(crate) fn new(storage: Storage) -> Self {
        Self { storage }
    }

    pub async fn upsert(&self, watch: ProcessWatch) -> StorageResult<ProcessWatch> {
        let stored = watch.clone();
        self.storage
            .execute(move |connection| {
                let existing: Option<String> = connection
                    .query_row(
                        r#"
                        SELECT id FROM process_watches
                        WHERE host_id = ?1 AND target_kind = ?2 AND target = ?3
                        "#,
                        params![stored.host_id.0, kind_str(stored.kind), stored.target],
                        |row| row.get(0),
                    )
                    .optional()?;
                let id = existing.unwrap_or_else(|| stored.id.0.clone());
                connection.execute(
                    r#"
                    INSERT INTO process_watches(
                        id, host_id, channel_id, target_kind, target, label, scope,
                        created_at, updated_at, last_error
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
                    ON CONFLICT(host_id, target_kind, target) DO UPDATE SET
                        channel_id = excluded.channel_id,
                        label = excluded.label,
                        scope = excluded.scope,
                        updated_at = excluded.updated_at,
                        last_error = excluded.last_error
                    "#,
                    params![
                        id,
                        stored.host_id.0,
                        stored.channel_id.0,
                        kind_str(stored.kind),
                        stored.target,
                        stored.label,
                        stored.scope,
                        stored.created_at.0,
                        stored.updated_at.0,
                        stored.last_error,
                    ],
                )?;
                Ok(connection.query_row(
                    &format!("{WATCH_SELECT} WHERE id = ?1"),
                    params![id],
                    map_watch,
                )?)
            })
            .await
    }

    pub async fn get(&self, watch_id: &ProcessWatchId) -> StorageResult<Option<ProcessWatch>> {
        let watch_id = watch_id.0.clone();
        self.storage
            .execute(move |connection| {
                Ok(connection
                    .query_row(
                        &format!("{WATCH_SELECT} WHERE id = ?1"),
                        params![watch_id],
                        map_watch,
                    )
                    .optional()?)
            })
            .await
    }

    pub async fn list_for_host(&self, host_id: &HostId) -> StorageResult<Vec<ProcessWatch>> {
        let host_id = host_id.0.clone();
        self.storage
            .execute(move |connection| {
                let mut statement = connection.prepare(&format!(
                    "{WATCH_SELECT} WHERE host_id = ?1 ORDER BY label COLLATE NOCASE, id"
                ))?;
                let rows = statement
                    .query_map(params![host_id], map_watch)?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .await
    }

    pub async fn delete(&self, watch_id: &ProcessWatchId) -> StorageResult<bool> {
        let watch_id = watch_id.0.clone();
        self.storage
            .execute(move |connection| {
                let changed = connection.execute(
                    "DELETE FROM process_watches WHERE id = ?1",
                    params![watch_id],
                )?;
                Ok(changed == 1)
            })
            .await
    }

    pub async fn set_last_error(
        &self,
        watch_id: &ProcessWatchId,
        error: Option<String>,
        updated_at: UtcTimestamp,
    ) -> StorageResult<()> {
        let watch_id = watch_id.0.clone();
        self.storage
            .execute(move |connection| {
                connection.execute(
                    "UPDATE process_watches SET last_error = ?2, updated_at = ?3 WHERE id = ?1",
                    params![watch_id, error, updated_at.0],
                )?;
                Ok(())
            })
            .await
    }
}

pub(crate) fn new_watch_id() -> ProcessWatchId {
    ProcessWatchId::new(Uuid::new_v4().to_string())
}

const WATCH_SELECT: &str = r#"
    SELECT id, host_id, channel_id, target_kind, target, label, scope,
           created_at, updated_at, last_error
    FROM process_watches
"#;

fn kind_str(kind: ProcessWatchKind) -> &'static str {
    match kind {
        ProcessWatchKind::Systemd => "systemd",
        ProcessWatchKind::Container => "container",
        ProcessWatchKind::Exe => "exe",
    }
}

fn parse_kind(value: &str) -> rusqlite::Result<ProcessWatchKind> {
    match value {
        "systemd" => Ok(ProcessWatchKind::Systemd),
        "container" => Ok(ProcessWatchKind::Container),
        "exe" => Ok(ProcessWatchKind::Exe),
        other => Err(rusqlite::Error::InvalidColumnType(
            0,
            format!("unknown process watch kind {other}"),
            rusqlite::types::Type::Text,
        )),
    }
}

fn map_watch(row: &Row<'_>) -> rusqlite::Result<ProcessWatch> {
    let kind: String = row.get(3)?;
    Ok(ProcessWatch {
        id: ProcessWatchId::new(row.get::<_, String>(0)?),
        host_id: HostId::new(row.get::<_, String>(1)?),
        channel_id: NotifyChannelId::new(row.get::<_, String>(2)?),
        kind: parse_kind(&kind)?,
        target: row.get(4)?,
        label: row.get(5)?,
        scope: row.get(6)?,
        created_at: UtcTimestamp::new(row.get::<_, String>(7)?),
        updated_at: UtcTimestamp::new(row.get::<_, String>(8)?),
        last_error: row.get(9)?,
    })
}
