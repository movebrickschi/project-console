use console_proto::{NotifyChannel, NotifyChannelId, UtcTimestamp};
use rusqlite::{OptionalExtension, Row, params};
use uuid::Uuid;

use super::{Storage, StorageResult};

#[derive(Clone)]
pub struct NotifyChannelRepository {
    storage: Storage,
}

impl NotifyChannelRepository {
    pub(crate) fn new(storage: Storage) -> Self {
        Self { storage }
    }

    pub async fn list(&self) -> StorageResult<Vec<NotifyChannel>> {
        self.storage
            .execute(|connection| {
                let mut statement = connection.prepare(&format!(
                    "{CHANNEL_SELECT} ORDER BY name COLLATE NOCASE, id"
                ))?;
                let rows = statement
                    .query_map([], map_channel)?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .await
    }

    pub async fn get(&self, channel_id: &NotifyChannelId) -> StorageResult<Option<NotifyChannel>> {
        let channel_id = channel_id.0.clone();
        self.storage
            .execute(move |connection| {
                Ok(connection
                    .query_row(
                        &format!("{CHANNEL_SELECT} WHERE id = ?1"),
                        params![channel_id],
                        map_channel,
                    )
                    .optional()?)
            })
            .await
    }

    pub async fn insert(&self, channel: NotifyChannel) -> StorageResult<NotifyChannel> {
        let stored = channel.clone();
        self.storage
            .execute(move |connection| {
                connection.execute(
                    r#"
                    INSERT INTO notify_channels(
                        id, name, webhook_url, secret, created_at, updated_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                    "#,
                    params![
                        stored.id.0,
                        stored.name,
                        stored.webhook_url,
                        stored.secret,
                        stored.created_at.0,
                        stored.updated_at.0,
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(channel)
    }

    pub async fn update(&self, channel: NotifyChannel) -> StorageResult<Option<NotifyChannel>> {
        let stored = channel.clone();
        let changed = self
            .storage
            .execute(move |connection| {
                Ok(connection.execute(
                    r#"
                    UPDATE notify_channels
                    SET name = ?2, webhook_url = ?3, secret = ?4, updated_at = ?5
                    WHERE id = ?1
                    "#,
                    params![
                        stored.id.0,
                        stored.name,
                        stored.webhook_url,
                        stored.secret,
                        stored.updated_at.0,
                    ],
                )?)
            })
            .await?;
        Ok((changed == 1).then_some(channel))
    }

    pub async fn delete(&self, channel_id: &NotifyChannelId) -> StorageResult<bool> {
        let channel_id = channel_id.0.clone();
        self.storage
            .execute(move |connection| {
                let changed = connection.execute(
                    "DELETE FROM notify_channels WHERE id = ?1",
                    params![channel_id],
                )?;
                Ok(changed == 1)
            })
            .await
    }

    /// Labels of the watches pointing at this channel; deletion is refused
    /// while any remain, so the caller can name them in the error.
    pub async fn watch_labels(&self, channel_id: &NotifyChannelId) -> StorageResult<Vec<String>> {
        let channel_id = channel_id.0.clone();
        self.storage
            .execute(move |connection| {
                let mut statement = connection.prepare(
                    "SELECT label FROM process_watches WHERE channel_id = ?1 ORDER BY label",
                )?;
                let rows = statement
                    .query_map(params![channel_id], |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(rows)
            })
            .await
    }
}

pub(crate) fn new_channel_id() -> NotifyChannelId {
    NotifyChannelId::new(Uuid::new_v4().to_string())
}

const CHANNEL_SELECT: &str = r#"
    SELECT id, name, webhook_url, secret, created_at, updated_at
    FROM notify_channels
"#;

fn map_channel(row: &Row<'_>) -> rusqlite::Result<NotifyChannel> {
    Ok(NotifyChannel {
        id: NotifyChannelId::new(row.get::<_, String>(0)?),
        name: row.get(1)?,
        webhook_url: row.get(2)?,
        secret: row.get(3)?,
        created_at: UtcTimestamp::new(row.get::<_, String>(4)?),
        updated_at: UtcTimestamp::new(row.get::<_, String>(5)?),
    })
}
