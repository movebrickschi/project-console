//! SSH host validation, persistence orchestration and secret handling.

use console_proto::{
    CreateHostParams, DeleteHostParams, DeleteResult, Host, HostId, ListHostsParams,
    ListHostsResult, SshAuthMethod, UpdateHostParams,
};
use thiserror::Error;
use tracing::warn;
use uuid::Uuid;

use super::MutationLock;
use crate::{
    HostRepository, StorageError,
    clock::utc_now,
    ssh::{HostSecretStore, SecretError},
};

const MAX_NAME_CHARS: usize = 100;
const MAX_ADDRESS_CHARS: usize = 255;
const MAX_USERNAME_CHARS: usize = 100;
const MAX_GROUP_CHARS: usize = 50;
const MAX_TAGS: usize = 20;
const MAX_TAG_CHARS: usize = 50;
const MAX_QUERY_CHARS: usize = 200;

pub(crate) type HostServiceResult<T> = Result<T, HostServiceError>;

#[derive(Debug, Error)]
pub(crate) enum HostServiceError {
    #[error("invalid {field}: {message}")]
    Validation {
        field: &'static str,
        message: String,
    },
    #[error("host {0} was not found")]
    NotFound(HostId),
    #[error("conflict in {field}: {message}")]
    Conflict {
        field: &'static str,
        message: String,
    },
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("credential store failure: {0}")]
    Secret(#[from] SecretError),
}

#[derive(Clone)]
pub(crate) struct HostService {
    repository: HostRepository,
    secrets: HostSecretStore,
    mutations: MutationLock,
}

impl HostService {
    pub(crate) fn new(
        repository: HostRepository,
        secrets: HostSecretStore,
        mutations: MutationLock,
    ) -> Self {
        Self {
            repository,
            secrets,
            mutations,
        }
    }

    pub(crate) async fn list(&self, params: ListHostsParams) -> HostServiceResult<ListHostsResult> {
        let query = params
            .query
            .as_deref()
            .map(str::trim)
            .filter(|query| !query.is_empty())
            .map(str::to_lowercase);
        if query
            .as_ref()
            .is_some_and(|query| query.chars().count() > MAX_QUERY_CHARS)
        {
            return Err(validation(
                "query",
                format!("must contain at most {MAX_QUERY_CHARS} characters"),
            ));
        }

        let mut hosts = self.repository.list_all().await?;
        if let Some(query) = query {
            hosts.retain(|host| host_matches(host, &query));
        }
        Ok(ListHostsResult { items: hosts })
    }

    pub(crate) async fn create(&self, params: CreateHostParams) -> HostServiceResult<Host> {
        let fields = validate_fields(
            &params.name,
            &params.address,
            params.port,
            &params.username,
            params.auth_method,
            params.private_key_path.as_deref(),
            &params.group,
            &params.tags,
        )?;
        let secret = normalize_secret(params.secret);

        let _guard = self.mutations.lock().await;
        self.ensure_unique_name(&fields.name, None).await?;

        let now = utc_now();
        let host = Host {
            id: HostId::new(Uuid::new_v4().to_string()),
            name: fields.name,
            address: fields.address,
            port: params.port,
            username: fields.username,
            auth_method: params.auth_method,
            private_key_path: fields.private_key_path,
            group: fields.group,
            tags: fields.tags,
            has_secret: secret.is_some(),
            created_at: now.clone(),
            updated_at: now,
            last_connected_at: None,
        };

        if let Some(secret) = secret {
            self.secrets.set(&host.id, secret).await?;
        }
        let host = self.repository.insert(host).await?;
        Ok(host)
    }

    pub(crate) async fn update(&self, params: UpdateHostParams) -> HostServiceResult<Host> {
        let fields = validate_fields(
            &params.name,
            &params.address,
            params.port,
            &params.username,
            params.auth_method,
            params.private_key_path.as_deref(),
            &params.group,
            &params.tags,
        )?;
        let secret = normalize_secret(params.secret);

        let _guard = self.mutations.lock().await;
        let mut host = self
            .repository
            .get(&params.host_id)
            .await?
            .ok_or_else(|| HostServiceError::NotFound(params.host_id.clone()))?;
        self.ensure_unique_name(&fields.name, Some(&host.id))
            .await?;

        if params.clear_secret {
            self.secrets.delete(&host.id).await?;
            host.has_secret = false;
        } else if let Some(secret) = secret {
            self.secrets.set(&host.id, secret).await?;
            host.has_secret = true;
        }

        host.name = fields.name;
        host.address = fields.address;
        host.port = params.port;
        host.username = fields.username;
        host.auth_method = params.auth_method;
        host.private_key_path = fields.private_key_path;
        host.group = fields.group;
        host.tags = fields.tags;
        host.updated_at = utc_now();

        if !self.repository.update(host.clone()).await? {
            return Err(HostServiceError::NotFound(host.id));
        }
        Ok(host)
    }

    pub(crate) async fn delete(&self, params: DeleteHostParams) -> HostServiceResult<DeleteResult> {
        let _guard = self.mutations.lock().await;
        // The stored secret goes first: a row without a secret is safe, a
        // secret without a row would leak.
        if let Err(error) = self.secrets.delete(&params.host_id).await {
            warn!(%error, "failed to remove the host secret from the credential store");
        }
        let deleted = self.repository.delete(&params.host_id).await?;
        if !deleted {
            return Err(HostServiceError::NotFound(params.host_id));
        }
        Ok(DeleteResult { deleted })
    }

    async fn ensure_unique_name(
        &self,
        name: &str,
        except: Option<&HostId>,
    ) -> HostServiceResult<()> {
        let hosts = self.repository.list_all().await?;
        let lowered = name.to_lowercase();
        let clash = hosts
            .iter()
            .any(|host| host.name.to_lowercase() == lowered && Some(&host.id) != except);
        if clash {
            return Err(HostServiceError::Conflict {
                field: "name",
                message: "a host with this name already exists".to_owned(),
            });
        }
        Ok(())
    }
}

struct ValidatedFields {
    name: String,
    address: String,
    username: String,
    private_key_path: Option<String>,
    group: String,
    tags: Vec<String>,
}

#[expect(clippy::too_many_arguments, reason = "one-shot field validation")]
fn validate_fields(
    name: &str,
    address: &str,
    port: u16,
    username: &str,
    auth_method: SshAuthMethod,
    private_key_path: Option<&str>,
    group: &str,
    tags: &[String],
) -> HostServiceResult<ValidatedFields> {
    let name = name.trim();
    if name.is_empty() {
        return Err(validation("name", "must not be empty".to_owned()));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(validation(
            "name",
            format!("must contain at most {MAX_NAME_CHARS} characters"),
        ));
    }

    let address = address.trim();
    if address.is_empty() {
        return Err(validation("address", "must not be empty".to_owned()));
    }
    if address.chars().count() > MAX_ADDRESS_CHARS {
        return Err(validation(
            "address",
            format!("must contain at most {MAX_ADDRESS_CHARS} characters"),
        ));
    }

    if port == 0 {
        return Err(validation("port", "must be between 1 and 65535".to_owned()));
    }

    let username = username.trim();
    if username.is_empty() {
        return Err(validation("username", "must not be empty".to_owned()));
    }
    if username.chars().count() > MAX_USERNAME_CHARS {
        return Err(validation(
            "username",
            format!("must contain at most {MAX_USERNAME_CHARS} characters"),
        ));
    }

    let private_key_path = private_key_path
        .map(str::trim)
        .filter(|path| !path.is_empty())
        .map(str::to_owned);
    if auth_method == SshAuthMethod::PrivateKey && private_key_path.is_none() {
        return Err(validation(
            "privateKeyPath",
            "a private key file is required for key authentication".to_owned(),
        ));
    }

    let group = group.trim();
    if group.chars().count() > MAX_GROUP_CHARS {
        return Err(validation(
            "group",
            format!("must contain at most {MAX_GROUP_CHARS} characters"),
        ));
    }

    if tags.len() > MAX_TAGS {
        return Err(validation(
            "tags",
            format!("must contain at most {MAX_TAGS} tags"),
        ));
    }
    let mut normalized_tags: Vec<String> = Vec::with_capacity(tags.len());
    for tag in tags {
        let tag = tag.trim();
        if tag.is_empty() {
            continue;
        }
        if tag.chars().count() > MAX_TAG_CHARS {
            return Err(validation(
                "tags",
                format!("each tag must contain at most {MAX_TAG_CHARS} characters"),
            ));
        }
        if !normalized_tags
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(tag))
        {
            normalized_tags.push(tag.to_owned());
        }
    }

    Ok(ValidatedFields {
        name: name.to_owned(),
        address: address.to_owned(),
        username: username.to_owned(),
        private_key_path,
        group: group.to_owned(),
        tags: normalized_tags,
    })
}

fn normalize_secret(secret: Option<String>) -> Option<String> {
    secret.filter(|secret| !secret.is_empty())
}

fn host_matches(host: &Host, query: &str) -> bool {
    host.name.to_lowercase().contains(query)
        || host.address.to_lowercase().contains(query)
        || host.username.to_lowercase().contains(query)
        || host.group.to_lowercase().contains(query)
        || host
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(query))
}

fn validation(field: &'static str, message: String) -> HostServiceError {
    HostServiceError::Validation { field, message }
}

#[cfg(test)]
mod tests {
    use console_proto::HostId;

    use super::*;
    use crate::{services::mutation_lock, storage::Storage};

    fn service() -> HostService {
        let storage = Storage::open_in_memory().expect("in-memory storage should open");
        HostService::new(
            HostRepository::new(storage),
            HostSecretStore::new(),
            mutation_lock(),
        )
    }

    /// No secret is supplied anywhere in these tests, so the OS credential
    /// store is never touched.
    fn create_params(name: &str) -> CreateHostParams {
        CreateHostParams {
            name: name.to_owned(),
            address: "203.0.113.10".to_owned(),
            port: 22,
            username: "deploy".to_owned(),
            auth_method: SshAuthMethod::Password,
            private_key_path: None,
            group: String::new(),
            tags: Vec::new(),
            secret: None,
        }
    }

    #[tokio::test]
    async fn creates_normalizes_and_lists_hosts() {
        let service = service();
        let host = service
            .create(CreateHostParams {
                name: "  Web 服务器  ".to_owned(),
                group: " 生产 ".to_owned(),
                tags: vec![" centos ".to_owned(), "CentOS".to_owned(), String::new()],
                ..create_params("ignored")
            })
            .await
            .expect("create should succeed");
        assert_eq!(host.name, "Web 服务器");
        assert_eq!(host.group, "生产");
        assert_eq!(host.tags, vec!["centos".to_owned()]);
        assert!(!host.has_secret);

        let listed = service
            .list(ListHostsParams {
                query: Some("web".to_owned()),
            })
            .await
            .expect("list should succeed");
        assert_eq!(listed.items.len(), 1);

        let missed = service
            .list(ListHostsParams {
                query: Some("does-not-exist".to_owned()),
            })
            .await
            .expect("list should succeed");
        assert!(missed.items.is_empty());
    }

    #[tokio::test]
    async fn rejects_invalid_fields() {
        let service = service();

        let blank_name = service
            .create(CreateHostParams {
                name: "   ".to_owned(),
                ..create_params("x")
            })
            .await;
        assert!(matches!(
            blank_name,
            Err(HostServiceError::Validation { field: "name", .. })
        ));

        let zero_port = service
            .create(CreateHostParams {
                port: 0,
                ..create_params("端口无效")
            })
            .await;
        assert!(matches!(
            zero_port,
            Err(HostServiceError::Validation { field: "port", .. })
        ));

        let key_without_path = service
            .create(CreateHostParams {
                auth_method: SshAuthMethod::PrivateKey,
                private_key_path: Some("   ".to_owned()),
                ..create_params("缺私钥")
            })
            .await;
        assert!(matches!(
            key_without_path,
            Err(HostServiceError::Validation {
                field: "privateKeyPath",
                ..
            })
        ));
    }

    #[tokio::test]
    async fn rejects_duplicate_names_case_insensitively() {
        let service = service();
        service
            .create(create_params("Alpha"))
            .await
            .expect("first create should succeed");
        let duplicate = service.create(create_params("alpha")).await;
        assert!(matches!(
            duplicate,
            Err(HostServiceError::Conflict { field: "name", .. })
        ));
    }

    #[tokio::test]
    async fn updates_and_deletes_hosts() {
        let service = service();
        let host = service
            .create(create_params("原名"))
            .await
            .expect("create should succeed");

        let updated = service
            .update(UpdateHostParams {
                host_id: host.id.clone(),
                name: "新名".to_owned(),
                address: "198.51.100.7".to_owned(),
                port: 2222,
                username: "root".to_owned(),
                auth_method: SshAuthMethod::Password,
                private_key_path: None,
                group: "测试".to_owned(),
                tags: vec!["debian".to_owned()],
                secret: None,
                clear_secret: false,
            })
            .await
            .expect("update should succeed");
        assert_eq!(updated.name, "新名");
        assert_eq!(updated.port, 2222);
        assert_eq!(updated.group, "测试");

        let deleted = service
            .delete(DeleteHostParams {
                host_id: host.id.clone(),
            })
            .await
            .expect("delete should succeed");
        assert!(deleted.deleted);

        let missing = service
            .delete(DeleteHostParams {
                host_id: host.id.clone(),
            })
            .await;
        assert!(matches!(missing, Err(HostServiceError::NotFound(_))));

        let unknown = service
            .update(UpdateHostParams {
                host_id: HostId::new("missing"),
                name: "任意".to_owned(),
                address: "192.0.2.1".to_owned(),
                port: 22,
                username: "root".to_owned(),
                auth_method: SshAuthMethod::Password,
                private_key_path: None,
                group: String::new(),
                tags: Vec::new(),
                secret: None,
                clear_secret: false,
            })
            .await;
        assert!(matches!(unknown, Err(HostServiceError::NotFound(_))));
    }
}
