use console_proto::{Settings, UtcTimestamp};
use rusqlite::{OptionalExtension, params};

use super::{Storage, StorageResult, decode_json, encode_json};

const APPLICATION_SETTINGS_KEY: &str = "application";

#[derive(Clone)]
pub struct SettingsRepository {
    storage: Storage,
}

impl SettingsRepository {
    pub(crate) fn new(storage: Storage) -> Self {
        Self { storage }
    }

    pub async fn get(&self) -> StorageResult<Option<Settings>> {
        self.storage
            .execute(|connection| {
                let value = connection
                    .query_row(
                        "SELECT value_json FROM settings WHERE key = ?1",
                        params![APPLICATION_SETTINGS_KEY],
                        |row| row.get::<_, String>(0),
                    )
                    .optional()?;
                value
                    .map(|value| decode_json("settings", "value_json", &value))
                    .transpose()
            })
            .await
    }

    pub async fn set(
        &self,
        settings: Settings,
        updated_at: UtcTimestamp,
    ) -> StorageResult<Settings> {
        let value_json = encode_json("settings", "value_json", &settings)?;
        self.storage
            .execute(move |connection| {
                connection.execute(
                    r#"
                    INSERT INTO settings(key, value_json, updated_at)
                    VALUES (?1, ?2, ?3)
                    ON CONFLICT(key) DO UPDATE SET
                        value_json = excluded.value_json,
                        updated_at = excluded.updated_at
                    "#,
                    params![APPLICATION_SETTINGS_KEY, value_json, updated_at.0],
                )?;
                Ok(())
            })
            .await?;
        Ok(settings)
    }
}
