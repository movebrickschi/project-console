use console_proto::{HostId, TerminalHistoryEntry, TerminalHistoryKind, UtcTimestamp};
use rusqlite::{OptionalExtension, params};
use uuid::Uuid;

use super::{Storage, StorageResult};

const MAX_VALUE_CHARS: usize = 8_192;
const MAX_LIMIT: u32 = 5_000;

#[derive(Clone)]
pub struct TerminalHistoryRepository {
    storage: Storage,
}

impl TerminalHistoryRepository {
    pub(crate) fn new(storage: Storage) -> Self {
        Self { storage }
    }

    /// Inserts or bumps a history row. Empty values are ignored.
    pub async fn record(
        &self,
        host_id: &HostId,
        kind: TerminalHistoryKind,
        value: &str,
        used_at: UtcTimestamp,
    ) -> StorageResult<Option<TerminalHistoryEntry>> {
        let value = value.trim();
        if value.is_empty() || value.chars().count() > MAX_VALUE_CHARS {
            return Ok(None);
        }
        let host_id = host_id.clone();
        let stored_value = value.to_owned();
        self.storage
            .execute(move |connection| {
                let existing: Option<String> = connection
                    .query_row(
                        r#"
                        SELECT id FROM terminal_history
                        WHERE host_id = ?1 AND kind = ?2 AND value = ?3
                        "#,
                        params![host_id.0, kind_str(kind), stored_value],
                        |row| row.get(0),
                    )
                    .optional()?;
                let id = existing.unwrap_or_else(|| Uuid::new_v4().to_string());
                connection.execute(
                    r#"
                    INSERT INTO terminal_history(id, host_id, kind, value, used_at, use_count)
                    VALUES (?1, ?2, ?3, ?4, ?5, 1)
                    ON CONFLICT(host_id, kind, value) DO UPDATE SET
                        used_at = excluded.used_at,
                        use_count = use_count + 1
                    "#,
                    params![id, host_id.0, kind_str(kind), stored_value, used_at.0],
                )?;
                let entry = connection.query_row(
                    &format!("{HISTORY_SELECT} WHERE id = ?1"),
                    params![id],
                    map_entry,
                )?;
                Ok(Some(entry))
            })
            .await
    }

    pub async fn list(
        &self,
        host_id: &HostId,
        kind: Option<TerminalHistoryKind>,
        query: Option<&str>,
        limit: u32,
    ) -> StorageResult<Vec<TerminalHistoryEntry>> {
        let host_id = host_id.0.clone();
        let query = query
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned);
        let limit = limit.clamp(1, MAX_LIMIT);
        self.storage
            .execute(move |connection| {
                let mut sql = format!("{HISTORY_SELECT} WHERE host_id = ?1");
                if kind.is_some() {
                    sql.push_str(" AND kind = ?2");
                }
                if query.is_some() {
                    sql.push_str(if kind.is_some() {
                        " AND instr(lower(value), lower(?3)) > 0"
                    } else {
                        " AND instr(lower(value), lower(?2)) > 0"
                    });
                }
                sql.push_str(" ORDER BY used_at DESC, id DESC LIMIT ?");
                let mut statement = connection.prepare(&sql)?;
                let limit = i64::from(limit);
                let rows = match (kind, query.as_deref()) {
                    (Some(kind), Some(query)) => statement
                        .query_map(params![host_id, kind_str(kind), query, limit], map_entry)?,
                    (Some(kind), None) => {
                        statement.query_map(params![host_id, kind_str(kind), limit], map_entry)?
                    }
                    (None, Some(query)) => {
                        statement.query_map(params![host_id, query, limit], map_entry)?
                    }
                    (None, None) => statement.query_map(params![host_id, limit], map_entry)?,
                };
                rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
            })
            .await
    }

    pub async fn clear(
        &self,
        host_id: &HostId,
        kind: Option<TerminalHistoryKind>,
    ) -> StorageResult<u32> {
        let host_id = host_id.0.clone();
        self.storage
            .execute(move |connection| {
                let changed = if let Some(kind) = kind {
                    connection.execute(
                        "DELETE FROM terminal_history WHERE host_id = ?1 AND kind = ?2",
                        params![host_id, kind_str(kind)],
                    )?
                } else {
                    connection.execute(
                        "DELETE FROM terminal_history WHERE host_id = ?1",
                        params![host_id],
                    )?
                };
                Ok(u32::try_from(changed).unwrap_or(u32::MAX))
            })
            .await
    }
}

const HISTORY_SELECT: &str = r#"
    SELECT id, host_id, kind, value, used_at, use_count
    FROM terminal_history
"#;

fn map_entry(row: &rusqlite::Row<'_>) -> rusqlite::Result<TerminalHistoryEntry> {
    Ok(TerminalHistoryEntry {
        id: row.get(0)?,
        host_id: HostId::new(row.get::<_, String>(1)?),
        kind: parse_kind(&row.get::<_, String>(2)?),
        value: row.get(3)?,
        used_at: UtcTimestamp::new(row.get::<_, String>(4)?),
        use_count: row.get::<_, i64>(5)? as u32,
    })
}

fn kind_str(kind: TerminalHistoryKind) -> &'static str {
    match kind {
        TerminalHistoryKind::Command => "command",
        TerminalHistoryKind::Path => "path",
    }
}

fn parse_kind(value: &str) -> TerminalHistoryKind {
    match value {
        "path" => TerminalHistoryKind::Path,
        _ => TerminalHistoryKind::Command,
    }
}
