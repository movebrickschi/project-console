use console_proto::{Host, HostId, SshAuthMethod, UtcTimestamp};
use rusqlite::{OptionalExtension, Row, params};

use super::{Storage, StorageError, StorageResult, decode_json, encode_json};

#[derive(Clone)]
pub struct HostRepository {
    storage: Storage,
}

impl HostRepository {
    pub(crate) fn new(storage: Storage) -> Self {
        Self { storage }
    }

    pub async fn insert(&self, host: Host) -> StorageResult<Host> {
        let tags_json = encode_json("hosts", "tags_json", &host.tags)?;
        let stored = host.clone();
        self.storage
            .execute(move |connection| {
                connection.execute(
                    r#"
                    INSERT INTO hosts(
                        id, name, address, port, username, auth_method,
                        private_key_path, group_name, tags_json, has_secret,
                        created_at, updated_at, last_connected_at, has_sudo_secret
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
                    "#,
                    params![
                        stored.id.0,
                        stored.name,
                        stored.address,
                        stored.port,
                        stored.username,
                        auth_method_str(stored.auth_method),
                        stored.private_key_path,
                        stored.group,
                        tags_json,
                        stored.has_secret,
                        stored.created_at.0,
                        stored.updated_at.0,
                        stored
                            .last_connected_at
                            .as_ref()
                            .map(|value| value.0.clone()),
                        stored.has_sudo_secret,
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(host)
    }

    pub async fn get(&self, host_id: &HostId) -> StorageResult<Option<Host>> {
        let host_id = host_id.0.clone();
        self.storage
            .execute(move |connection| {
                let row = connection
                    .query_row(
                        &format!("{HOST_SELECT} WHERE id = ?1"),
                        params![host_id],
                        HostRow::read,
                    )
                    .optional()?;
                row.map(HostRow::into_host).transpose()
            })
            .await
    }

    pub async fn list_all(&self) -> StorageResult<Vec<Host>> {
        self.storage
            .execute(|connection| {
                let mut statement = connection.prepare(&format!(
                    "{HOST_SELECT} ORDER BY group_name COLLATE NOCASE, name COLLATE NOCASE, id"
                ))?;
                let rows = statement
                    .query_map([], HostRow::read)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows.into_iter().map(HostRow::into_host).collect()
            })
            .await
    }

    pub async fn update(&self, host: Host) -> StorageResult<bool> {
        let tags_json = encode_json("hosts", "tags_json", &host.tags)?;
        self.storage
            .execute(move |connection| {
                let changed = connection.execute(
                    r#"
                    UPDATE hosts
                    SET name = ?2,
                        address = ?3,
                        port = ?4,
                        username = ?5,
                        auth_method = ?6,
                        private_key_path = ?7,
                        group_name = ?8,
                        tags_json = ?9,
                        has_secret = ?10,
                        updated_at = ?11,
                        has_sudo_secret = ?12
                    WHERE id = ?1
                    "#,
                    params![
                        host.id.0,
                        host.name,
                        host.address,
                        host.port,
                        host.username,
                        auth_method_str(host.auth_method),
                        host.private_key_path,
                        host.group,
                        tags_json,
                        host.has_secret,
                        host.updated_at.0,
                        host.has_sudo_secret,
                    ],
                )?;
                Ok(changed == 1)
            })
            .await
    }

    pub async fn set_has_secret(&self, host_id: &HostId, has_secret: bool) -> StorageResult<bool> {
        let host_id = host_id.0.clone();
        self.storage
            .execute(move |connection| {
                let changed = connection.execute(
                    "UPDATE hosts SET has_secret = ?2 WHERE id = ?1",
                    params![host_id, has_secret],
                )?;
                Ok(changed == 1)
            })
            .await
    }

    pub async fn touch_last_connected(
        &self,
        host_id: &HostId,
        at: UtcTimestamp,
    ) -> StorageResult<bool> {
        let host_id = host_id.0.clone();
        self.storage
            .execute(move |connection| {
                let changed = connection.execute(
                    "UPDATE hosts SET last_connected_at = ?2 WHERE id = ?1",
                    params![host_id, at.0],
                )?;
                Ok(changed == 1)
            })
            .await
    }

    pub async fn delete(&self, host_id: &HostId) -> StorageResult<bool> {
        let host_id = host_id.0.clone();
        self.storage
            .execute(move |connection| {
                let changed =
                    connection.execute("DELETE FROM hosts WHERE id = ?1", params![host_id])?;
                Ok(changed == 1)
            })
            .await
    }
}

const HOST_SELECT: &str = r#"
    SELECT id, name, address, port, username, auth_method, private_key_path,
           group_name, tags_json, has_secret, created_at, updated_at,
           last_connected_at, has_sudo_secret
    FROM hosts
"#;

fn auth_method_str(method: SshAuthMethod) -> &'static str {
    match method {
        SshAuthMethod::Password => "password",
        SshAuthMethod::PrivateKey => "privateKey",
    }
}

struct HostRow {
    id: String,
    name: String,
    address: String,
    port: u16,
    username: String,
    auth_method: String,
    private_key_path: Option<String>,
    group: String,
    tags_json: String,
    has_secret: bool,
    created_at: String,
    updated_at: String,
    last_connected_at: Option<String>,
    has_sudo_secret: bool,
}

impl HostRow {
    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            name: row.get(1)?,
            address: row.get(2)?,
            port: row.get(3)?,
            username: row.get(4)?,
            auth_method: row.get(5)?,
            private_key_path: row.get(6)?,
            group: row.get(7)?,
            tags_json: row.get(8)?,
            has_secret: row.get(9)?,
            created_at: row.get(10)?,
            updated_at: row.get(11)?,
            last_connected_at: row.get(12)?,
            has_sudo_secret: row.get(13)?,
        })
    }

    fn into_host(self) -> StorageResult<Host> {
        let auth_method = match self.auth_method.as_str() {
            "password" => SshAuthMethod::Password,
            "privateKey" => SshAuthMethod::PrivateKey,
            other => {
                return Err(StorageError::InvalidEnum {
                    entity: "hosts",
                    field: "auth_method",
                    value: other.to_owned(),
                });
            }
        };
        Ok(Host {
            id: HostId::new(self.id),
            name: self.name,
            address: self.address,
            port: self.port,
            username: self.username,
            auth_method,
            private_key_path: self.private_key_path,
            group: self.group,
            tags: decode_json("hosts", "tags_json", &self.tags_json)?,
            has_secret: self.has_secret,
            has_sudo_secret: self.has_sudo_secret,
            created_at: UtcTimestamp::new(self.created_at),
            updated_at: UtcTimestamp::new(self.updated_at),
            last_connected_at: self.last_connected_at.map(UtcTimestamp::new),
        })
    }
}

/// A recorded trust-on-first-use SSH server key fingerprint.
pub struct KnownHostKey {
    pub key_type: String,
    pub fingerprint: String,
}

#[derive(Clone)]
pub struct SshKnownHostRepository {
    storage: Storage,
}

impl SshKnownHostRepository {
    pub(crate) fn new(storage: Storage) -> Self {
        Self { storage }
    }

    /// Returns the recorded fingerprint for an endpoint and key algorithm.
    pub async fn get(
        &self,
        address: &str,
        port: u16,
        key_type: &str,
    ) -> StorageResult<Option<KnownHostKey>> {
        let address = address.to_owned();
        let key_type = key_type.to_owned();
        self.storage
            .execute(move |connection| {
                let row = connection
                    .query_row(
                        r#"
                        SELECT key_type, fingerprint
                        FROM ssh_known_hosts
                        WHERE address = ?1 AND port = ?2 AND key_type = ?3
                        "#,
                        params![address, port, key_type],
                        |row| {
                            Ok(KnownHostKey {
                                key_type: row.get(0)?,
                                fingerprint: row.get(1)?,
                            })
                        },
                    )
                    .optional()?;
                Ok(row)
            })
            .await
    }

    /// Drops every recorded key for an endpoint, whatever the algorithm.
    ///
    /// A rebuilt server usually presents a new key of the same type, but it may
    /// also switch algorithms, so retiring one row would leave the next attempt
    /// failing on a different one.
    pub async fn forget(&self, address: &str, port: u16) -> StorageResult<bool> {
        let address = address.to_owned();
        self.storage
            .execute(move |connection| {
                let removed = connection.execute(
                    "DELETE FROM ssh_known_hosts WHERE address = ?1 AND port = ?2",
                    params![address, port],
                )?;
                Ok(removed > 0)
            })
            .await
    }

    /// Records a fingerprint on first contact with an endpoint.
    pub async fn insert(
        &self,
        address: &str,
        port: u16,
        key: KnownHostKey,
        first_seen_at: UtcTimestamp,
    ) -> StorageResult<()> {
        let address = address.to_owned();
        self.storage
            .execute(move |connection| {
                connection.execute(
                    r#"
                    INSERT OR IGNORE INTO ssh_known_hosts(
                        address, port, key_type, fingerprint, first_seen_at
                    ) VALUES (?1, ?2, ?3, ?4, ?5)
                    "#,
                    params![
                        address,
                        port,
                        key.key_type,
                        key.fingerprint,
                        first_seen_at.0
                    ],
                )?;
                Ok(())
            })
            .await
    }
}
