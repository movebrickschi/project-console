//! Project validation, persistence orchestration, filtering, and Git discovery.

use std::{
    cmp::Ordering,
    collections::HashSet,
    fs,
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command as ProcessCommand, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use console_proto::{
    CreateProjectParams, DeleteProjectParams, DeleteResult, DomainEvent, GitInfo,
    ListProjectsParams, ListProjectsResult, Project, ProjectArchiveFilter, ProjectId, ProjectSort,
    SetProjectPinnedParams, UpdateProjectParams,
};
use thiserror::Error;
use tokio::{
    sync::Semaphore,
    task::{self, JoinSet},
};
use uuid::Uuid;

use super::MutationLock;
use crate::{
    CommandRepository, ProjectRepository, StorageError, clock::utc_now, events::DomainEventBus,
};

const MAX_NAME_CHARS: usize = 100;
const MAX_DESCRIPTION_CHARS: usize = 2_000;
const MAX_TAGS: usize = 20;
const MAX_TAG_CHARS: usize = 50;
const MAX_QUERY_CHARS: usize = 200;
const MAX_LIST_LIMIT: u32 = 200;
const GIT_PROBE_CONCURRENCY: usize = 8;
const GIT_COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
const GIT_POLL_INTERVAL: Duration = Duration::from_millis(10);

pub(crate) type ProjectServiceResult<T> = Result<T, ProjectServiceError>;

#[derive(Debug, Error)]
pub(crate) enum ProjectServiceError {
    #[error("invalid {field}: {message}")]
    Validation {
        field: &'static str,
        message: String,
    },
    #[error("project {0} was not found")]
    NotFound(ProjectId),
    #[error("conflict in {field}: {message}")]
    Conflict {
        field: &'static str,
        message: String,
    },
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("internal project operation failed: {0}")]
    Internal(String),
}

#[derive(Clone)]
pub(crate) struct ProjectService {
    repository: ProjectRepository,
    commands: CommandRepository,
    events: DomainEventBus,
    git_probe: Arc<dyn GitProbe>,
    mutations: MutationLock,
}

impl ProjectService {
    pub(crate) fn new(
        repository: ProjectRepository,
        commands: CommandRepository,
        events: DomainEventBus,
        mutations: MutationLock,
    ) -> Self {
        Self {
            repository,
            commands,
            events,
            git_probe: Arc::new(ProcessGitProbe),
            mutations,
        }
    }

    #[cfg(test)]
    fn with_git_probe(
        repository: ProjectRepository,
        commands: CommandRepository,
        events: DomainEventBus,
        mutations: MutationLock,
        git_probe: Arc<dyn GitProbe>,
    ) -> Self {
        Self {
            repository,
            commands,
            events,
            git_probe,
            mutations,
        }
    }

    pub(crate) async fn list(
        &self,
        params: ListProjectsParams,
    ) -> ProjectServiceResult<ListProjectsResult> {
        if params.limit == 0 || params.limit > MAX_LIST_LIMIT {
            return Err(validation(
                "limit",
                format!("must be between 1 and {MAX_LIST_LIMIT}"),
            ));
        }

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
        let filter_tags = normalize_filter_tags(&params.tags)?;

        let mut projects = self.repository.list_all().await?;
        projects.retain(|project| {
            archive_matches(project, params.archived)
                && query
                    .as_ref()
                    .is_none_or(|query| project_matches_query(project, query))
                && tags_match(project, &filter_tags)
        });
        projects
            .sort_by(|left, right| compare_projects(left, right, params.sort, params.descending));

        let total = u32::try_from(projects.len()).unwrap_or(u32::MAX);
        let offset = usize::try_from(params.offset).unwrap_or(usize::MAX);
        let limit = usize::try_from(params.limit).unwrap_or(usize::MAX);
        let page = projects
            .into_iter()
            .skip(offset)
            .take(limit)
            .collect::<Vec<_>>();
        let items = self.with_git_info_many(page).await?;

        Ok(ListProjectsResult { items, total })
    }

    pub(crate) async fn get(&self, project_id: &ProjectId) -> ProjectServiceResult<Project> {
        let project = self.require_project(project_id).await?;
        self.with_git_info(project).await
    }

    pub(crate) async fn create(
        &self,
        params: CreateProjectParams,
    ) -> ProjectServiceResult<Project> {
        let input = validate_project_input(
            params.name,
            params.root_path,
            params.description,
            params.tags,
        )
        .await?;
        let mutation = self.mutations.lock().await;
        self.ensure_unique_path(&input.root_path, None).await?;

        let now = utc_now();
        let project = Project {
            id: ProjectId::new(Uuid::new_v4().to_string()),
            name: input.name,
            root_path: input.root_path,
            description: input.description,
            tags: input.tags,
            archived: false,
            pinned: false,
            git: None,
            created_at: now.clone(),
            updated_at: now,
        };
        let project = self
            .repository
            .insert(project)
            .await
            .map_err(map_path_write_error)?;
        self.events.publish(DomainEvent::ProjectCreated {
            project: project.clone(),
        });
        drop(mutation);
        self.with_git_info(project).await
    }

    pub(crate) async fn update(
        &self,
        params: UpdateProjectParams,
    ) -> ProjectServiceResult<Project> {
        let input = validate_project_input(
            params.name,
            params.root_path,
            params.description,
            params.tags,
        )
        .await?;
        let mutation = self.mutations.lock().await;
        let current = self.require_project(&params.project_id).await?;
        self.ensure_unique_path(&input.root_path, Some(&current.id))
            .await?;
        if path_key(&current.root_path) != path_key(&input.root_path) {
            self.ensure_command_cwds_valid(&current.id, &input.root_path)
                .await?;
        }

        let project = Project {
            id: current.id,
            name: input.name,
            root_path: input.root_path,
            description: input.description,
            tags: input.tags,
            archived: current.archived,
            pinned: current.pinned,
            git: None,
            created_at: current.created_at,
            updated_at: utc_now(),
        };
        let updated = self
            .repository
            .update(project.clone())
            .await
            .map_err(map_path_write_error)?;
        if !updated {
            return Err(ProjectServiceError::NotFound(project.id));
        }
        self.events.publish(DomainEvent::ProjectUpdated {
            project: project.clone(),
        });
        drop(mutation);
        self.with_git_info(project).await
    }

    pub(crate) async fn archive(&self, project_id: &ProjectId) -> ProjectServiceResult<Project> {
        let mutation = self.mutations.lock().await;
        let project = self.set_archived(project_id, true).await?;
        drop(mutation);
        self.with_git_info(project).await
    }

    pub(crate) async fn restore(&self, project_id: &ProjectId) -> ProjectServiceResult<Project> {
        let mutation = self.mutations.lock().await;
        let project = self.set_archived(project_id, false).await?;
        drop(mutation);
        self.with_git_info(project).await
    }

    pub(crate) async fn set_pinned(
        &self,
        params: SetProjectPinnedParams,
    ) -> ProjectServiceResult<Project> {
        let mutation = self.mutations.lock().await;
        let mut project = self.require_project(&params.project_id).await?;
        // Unpinning stays allowed so any pin left by an older version can go.
        if params.pinned && project.archived {
            return Err(ProjectServiceError::Conflict {
                field: "projectId",
                message: "an archived project cannot be pinned".to_owned(),
            });
        }
        if project.pinned != params.pinned {
            let updated_at = utc_now();
            if !self
                .repository
                .set_pinned(&params.project_id, params.pinned, updated_at.clone())
                .await?
            {
                return Err(ProjectServiceError::NotFound(params.project_id));
            }
            project.pinned = params.pinned;
            project.updated_at = updated_at;
            self.events.publish(DomainEvent::ProjectUpdated {
                project: project.clone(),
            });
        }
        drop(mutation);
        self.with_git_info(project).await
    }

    pub(crate) async fn delete(
        &self,
        params: DeleteProjectParams,
    ) -> ProjectServiceResult<DeleteResult> {
        let _mutation = self.mutations.lock().await;
        if !params.permanent {
            self.set_archived(&params.project_id, true).await?;
            return Ok(DeleteResult { deleted: false });
        }

        self.require_project(&params.project_id).await?;
        let deleted = self
            .repository
            .delete(&params.project_id)
            .await
            .map_err(map_delete_error)?;
        if !deleted {
            return Err(ProjectServiceError::NotFound(params.project_id));
        }
        self.events.publish(DomainEvent::ProjectDeleted {
            project_id: params.project_id,
        });
        Ok(DeleteResult { deleted: true })
    }

    async fn set_archived(
        &self,
        project_id: &ProjectId,
        archived: bool,
    ) -> ProjectServiceResult<Project> {
        let mut project = self.require_project(project_id).await?;
        if project.archived == archived {
            return Ok(project);
        }

        // An archived project is not active any more, so it must stop
        // outranking the active ones in the unfiltered list.
        let pinned = project.pinned && !archived;
        let updated_at = utc_now();
        if !self
            .repository
            .set_archived(project_id, archived, pinned, updated_at.clone())
            .await?
        {
            return Err(ProjectServiceError::NotFound(project_id.clone()));
        }
        project.archived = archived;
        project.pinned = pinned;
        project.updated_at = updated_at;
        if archived {
            self.events.publish(DomainEvent::ProjectArchived {
                project_id: project_id.clone(),
            });
        } else {
            self.events.publish(DomainEvent::ProjectRestored {
                project_id: project_id.clone(),
            });
        }
        Ok(project)
    }

    async fn require_project(&self, project_id: &ProjectId) -> ProjectServiceResult<Project> {
        self.repository
            .get(project_id)
            .await?
            .ok_or_else(|| ProjectServiceError::NotFound(project_id.clone()))
    }

    async fn ensure_unique_path(
        &self,
        root_path: &str,
        except: Option<&ProjectId>,
    ) -> ProjectServiceResult<()> {
        let expected = path_key(root_path);
        let conflict = self
            .repository
            .list_all()
            .await?
            .into_iter()
            .any(|project| {
                except.is_none_or(|except| project.id != *except)
                    && path_key(&project.root_path) == expected
            });
        if conflict {
            return Err(ProjectServiceError::Conflict {
                field: "rootPath",
                message: "another project already uses this directory".to_owned(),
            });
        }
        Ok(())
    }

    async fn ensure_command_cwds_valid(
        &self,
        project_id: &ProjectId,
        new_root_path: &str,
    ) -> ProjectServiceResult<()> {
        for command in self.commands.list_for_project(project_id).await? {
            let Some(cwd) = command.cwd else {
                continue;
            };
            if super::commands::normalize_cwd(new_root_path, Some(cwd))
                .await
                .is_err()
            {
                return Err(ProjectServiceError::Conflict {
                    field: "rootPath",
                    message: format!(
                        "new project root is incompatible with command {} working directory",
                        command.id
                    ),
                });
            }
        }
        Ok(())
    }

    async fn with_git_info_many(
        &self,
        projects: Vec<Project>,
    ) -> ProjectServiceResult<Vec<Project>> {
        let project_count = projects.len();
        let semaphore = Arc::new(Semaphore::new(GIT_PROBE_CONCURRENCY));
        let mut tasks = JoinSet::new();
        for (index, project) in projects.into_iter().enumerate() {
            let service = self.clone();
            let semaphore = Arc::clone(&semaphore);
            tasks.spawn(async move {
                let _permit = semaphore.acquire_owned().await.map_err(|error| {
                    ProjectServiceError::Internal(format!("Git probe semaphore closed: {error}"))
                })?;
                service
                    .with_git_info(project)
                    .await
                    .map(|project| (index, project))
            });
        }

        let mut ordered = (0..project_count).map(|_| None).collect::<Vec<_>>();
        while let Some(result) = tasks.join_next().await {
            let (index, project) =
                result.map_err(|error| ProjectServiceError::Internal(error.to_string()))??;
            ordered[index] = Some(project);
        }
        ordered
            .into_iter()
            .map(|project| {
                project.ok_or_else(|| {
                    ProjectServiceError::Internal("Git probe result was lost".to_owned())
                })
            })
            .collect()
    }

    async fn probe_git(&self, root_path: &str) -> ProjectServiceResult<Option<GitInfo>> {
        let path = PathBuf::from(root_path);
        let probe = Arc::clone(&self.git_probe);
        task::spawn_blocking(move || probe.inspect(&path))
            .await
            .map_err(|error| ProjectServiceError::Internal(error.to_string()))
    }

    async fn with_git_info(&self, mut project: Project) -> ProjectServiceResult<Project> {
        project.git = self.probe_git(&project.root_path).await?;
        Ok(project)
    }
}

struct ValidatedProjectInput {
    name: String,
    root_path: String,
    description: String,
    tags: Vec<String>,
}

async fn validate_project_input(
    name: String,
    root_path: String,
    description: String,
    tags: Vec<String>,
) -> ProjectServiceResult<ValidatedProjectInput> {
    let name = name.trim().to_owned();
    if name.is_empty() {
        return Err(validation("name", "must not be empty"));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(validation(
            "name",
            format!("must contain at most {MAX_NAME_CHARS} characters"),
        ));
    }
    if name.chars().any(char::is_control) {
        return Err(validation("name", "must not contain control characters"));
    }

    let description = description.trim().to_owned();
    if description.chars().count() > MAX_DESCRIPTION_CHARS {
        return Err(validation(
            "description",
            format!("must contain at most {MAX_DESCRIPTION_CHARS} characters"),
        ));
    }
    let tags = normalize_tags(tags)?;
    let root_path = canonicalize_directory(root_path).await?;

    Ok(ValidatedProjectInput {
        name,
        root_path,
        description,
        tags,
    })
}

fn normalize_tags(tags: Vec<String>) -> ProjectServiceResult<Vec<String>> {
    if tags.len() > MAX_TAGS {
        return Err(validation(
            "tags",
            format!("must contain at most {MAX_TAGS} entries"),
        ));
    }

    let mut seen = HashSet::new();
    let mut normalized = Vec::with_capacity(tags.len());
    for tag in tags {
        let tag = tag.trim().to_owned();
        if tag.is_empty() {
            return Err(validation("tags", "must not contain empty entries"));
        }
        if tag.chars().count() > MAX_TAG_CHARS {
            return Err(validation(
                "tags",
                format!("each entry must contain at most {MAX_TAG_CHARS} characters"),
            ));
        }
        if tag.chars().any(char::is_control) {
            return Err(validation(
                "tags",
                "entries must not contain control characters",
            ));
        }
        if seen.insert(tag.to_lowercase()) {
            normalized.push(tag);
        }
    }
    Ok(normalized)
}

fn normalize_filter_tags(tags: &[String]) -> ProjectServiceResult<Vec<String>> {
    normalize_tags(tags.to_vec())
        .map(|tags| tags.into_iter().map(|tag| tag.to_lowercase()).collect())
}

async fn canonicalize_directory(root_path: String) -> ProjectServiceResult<String> {
    let root_path = root_path.trim().to_owned();
    if root_path.is_empty() {
        return Err(validation("rootPath", "must not be empty"));
    }

    let path = PathBuf::from(root_path);
    let canonical = task::spawn_blocking(move || -> io::Result<PathBuf> {
        let canonical = fs::canonicalize(path)?;
        if !fs::metadata(&canonical)?.is_dir() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "path is not a directory",
            ));
        }
        Ok(canonical)
    })
    .await
    .map_err(|error| ProjectServiceError::Internal(error.to_string()))?
    .map_err(|error| {
        let message = if error.kind() == io::ErrorKind::InvalidInput {
            "must identify a directory".to_owned()
        } else {
            "directory does not exist or is not accessible".to_owned()
        };
        ProjectServiceError::Validation {
            field: "rootPath",
            message,
        }
    })?;

    let canonical = display_path(canonical);
    canonical
        .into_os_string()
        .into_string()
        .map_err(|_| validation("rootPath", "must be valid Unicode"))
}

#[cfg(windows)]
fn display_path(path: PathBuf) -> PathBuf {
    let value = path.to_string_lossy();
    if let Some(value) = value.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{value}"));
    }
    if let Some(value) = value.strip_prefix(r"\\?\") {
        return PathBuf::from(value);
    }
    path
}

#[cfg(not(windows))]
fn display_path(path: PathBuf) -> PathBuf {
    path
}

#[cfg(windows)]
fn path_key(path: &str) -> String {
    path.replace('/', "\\")
        .trim_end_matches('\\')
        .to_lowercase()
}

#[cfg(not(windows))]
fn path_key(path: &str) -> String {
    path.to_owned()
}

fn archive_matches(project: &Project, filter: ProjectArchiveFilter) -> bool {
    match filter {
        ProjectArchiveFilter::Active => !project.archived,
        ProjectArchiveFilter::Archived => project.archived,
        ProjectArchiveFilter::All => true,
    }
}

fn project_matches_query(project: &Project, query: &str) -> bool {
    project.name.to_lowercase().contains(query)
        || project.root_path.to_lowercase().contains(query)
        || project.description.to_lowercase().contains(query)
        || project
            .tags
            .iter()
            .any(|tag| tag.to_lowercase().contains(query))
}

fn tags_match(project: &Project, filter_tags: &[String]) -> bool {
    if filter_tags.is_empty() {
        return true;
    }
    let project_tags = project
        .tags
        .iter()
        .map(|tag| tag.to_lowercase())
        .collect::<HashSet<_>>();
    filter_tags.iter().all(|tag| project_tags.contains(tag))
}

fn compare_projects(
    left: &Project,
    right: &Project,
    sort: ProjectSort,
    descending: bool,
) -> Ordering {
    let primary = match sort {
        ProjectSort::Name => left.name.to_lowercase().cmp(&right.name.to_lowercase()),
        ProjectSort::CreatedAt => left.created_at.cmp(&right.created_at),
        ProjectSort::UpdatedAt => left.updated_at.cmp(&right.updated_at),
    };
    let primary = if descending {
        primary.reverse()
    } else {
        primary
    };
    // Pinning is a user override of the chosen order, so it outranks both the
    // sort key and the direction toggle.
    right
        .pinned
        .cmp(&left.pinned)
        .then(primary)
        .then_with(|| left.id.cmp(&right.id))
}

fn map_path_write_error(error: StorageError) -> ProjectServiceError {
    if is_constraint_violation(&error) {
        ProjectServiceError::Conflict {
            field: "rootPath",
            message: "another project already uses this directory".to_owned(),
        }
    } else {
        ProjectServiceError::Storage(error)
    }
}

fn map_delete_error(error: StorageError) -> ProjectServiceError {
    if is_constraint_violation(&error) {
        ProjectServiceError::Conflict {
            field: "projectId",
            message: "project has run history and cannot be permanently deleted".to_owned(),
        }
    } else {
        ProjectServiceError::Storage(error)
    }
}

fn is_constraint_violation(error: &StorageError) -> bool {
    matches!(
        error,
        StorageError::Sqlite(rusqlite::Error::SqliteFailure(error, _))
            if error.code == rusqlite::ErrorCode::ConstraintViolation
    )
}

fn validation(field: &'static str, message: impl Into<String>) -> ProjectServiceError {
    ProjectServiceError::Validation {
        field,
        message: message.into(),
    }
}

trait GitProbe: Send + Sync {
    fn inspect(&self, root: &Path) -> Option<GitInfo>;
}

struct ProcessGitProbe;

impl GitProbe for ProcessGitProbe {
    fn inspect(&self, root: &Path) -> Option<GitInfo> {
        let repository = match git_value(root, &["rev-parse", "--is-inside-work-tree"]) {
            Ok(Some(value)) => value == "true",
            Ok(None) => false,
            Err(_) => return None,
        };
        if !repository {
            return Some(GitInfo {
                is_repository: false,
                branch: None,
                remote_url: None,
            });
        }

        let branch = git_value(root, &["symbolic-ref", "--short", "-q", "HEAD"])
            .ok()
            .flatten();
        let remote_url = git_value(root, &["config", "--get", "remote.origin.url"])
            .ok()
            .flatten()
            .or_else(|| first_remote_url(root));
        Some(GitInfo {
            is_repository: true,
            branch,
            remote_url,
        })
    }
}

fn first_remote_url(root: &Path) -> Option<String> {
    let remote = git_value(root, &["remote"])
        .ok()
        .flatten()?
        .lines()
        .next()?
        .to_owned();
    git_value(root, &["remote", "get-url", &remote])
        .ok()
        .flatten()
}

/// Runs `git` without giving it a console.
///
/// The daemon is launched detached, so it has no console of its own. Windows
/// would then allocate a fresh one for every console child, which costs well
/// over a second each — enough for these probes to hit their timeout and for
/// the GUI to show no Git information at all.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn git_value(root: &Path, args: &[&str]) -> io::Result<Option<String>> {
    let mut command = ProcessCommand::new("git");
    command
        .arg("-C")
        .arg(root)
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = command.spawn()?;
    let started = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if started.elapsed() >= GIT_COMMAND_TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Git metadata probe timed out",
            ));
        }
        thread::sleep(GIT_POLL_INTERVAL);
    };
    if !status.success() {
        return Ok(None);
    }

    let mut output = Vec::new();
    if let Some(mut stdout) = child.stdout.take() {
        stdout.read_to_end(&mut output)?;
    }
    let value = String::from_utf8_lossy(&output).trim().to_owned();
    Ok((!value.is_empty()).then_some(value))
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, fs, path::PathBuf};

    use console_proto::{
        Command, CreateCommandParams, ExecutionMode, RestartPolicy, Run, RunState,
    };
    use tokio::sync::broadcast::error::TryRecvError;

    use super::*;
    use crate::{Repositories, Storage, services::CommandService};

    struct TemporaryRoot(PathBuf);

    impl TemporaryRoot {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "project-console-project-service-test-{}-{}",
                std::process::id(),
                Uuid::new_v4()
            ));
            fs::create_dir_all(&path).expect("temporary root should be created");
            Self(path)
        }

        fn directory(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(&path).expect("project directory should be created");
            path
        }
    }

    impl Drop for TemporaryRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct FixedGitProbe;

    impl GitProbe for FixedGitProbe {
        fn inspect(&self, _root: &Path) -> Option<GitInfo> {
            Some(GitInfo {
                is_repository: true,
                branch: Some("main".to_owned()),
                remote_url: Some("https://example.invalid/repository.git".to_owned()),
            })
        }
    }

    fn service() -> (
        ProjectService,
        tokio::sync::broadcast::Receiver<DomainEvent>,
    ) {
        let storage = Storage::open_in_memory().expect("database should open");
        let events = DomainEventBus::with_capacity(32);
        let receiver = events.subscribe();
        let service = ProjectService::with_git_probe(
            ProjectRepository::new(storage.clone()),
            CommandRepository::new(storage),
            events,
            super::super::mutation_lock(),
            Arc::new(FixedGitProbe),
        );
        (service, receiver)
    }

    fn create_params(name: &str, root_path: &Path, tags: &[&str]) -> CreateProjectParams {
        CreateProjectParams {
            name: name.to_owned(),
            root_path: root_path.to_string_lossy().into_owned(),
            description: format!("Description for {name}"),
            tags: tags.iter().map(|tag| (*tag).to_owned()).collect(),
        }
    }

    #[tokio::test]
    async fn validates_paths_normalizes_fields_and_rejects_duplicates() {
        let root = TemporaryRoot::new();
        let (service, mut events) = service();

        let missing = service
            .create(create_params("Missing", &root.0.join("missing"), &[]))
            .await;
        assert!(matches!(
            missing,
            Err(ProjectServiceError::Validation {
                field: "rootPath",
                ..
            })
        ));

        let directory = root.directory("alpha");
        let project = service
            .create(create_params(
                "  Alpha  ",
                &directory,
                &[" Rust ", "rust", "Desktop"],
            ))
            .await
            .expect("valid project should be created");
        assert_eq!(project.name, "Alpha");
        assert_eq!(project.tags, vec!["Rust", "Desktop"]);
        assert!(project.git.as_ref().is_some_and(|git| git.is_repository));
        assert!(Path::new(&project.root_path).is_absolute());
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::ProjectCreated { .. })
        ));

        let duplicate = service
            .create(create_params("Duplicate", &directory, &[]))
            .await;
        assert!(matches!(
            duplicate,
            Err(ProjectServiceError::Conflict {
                field: "rootPath",
                ..
            })
        ));
        assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    }

    #[tokio::test]
    async fn supports_filter_sort_update_archive_restore_and_delete() {
        let root = TemporaryRoot::new();
        let (service, mut events) = service();
        let alpha_directory = root.directory("alpha");
        let beta_directory = root.directory("beta");

        let alpha = service
            .create(create_params(
                "Alpha",
                &alpha_directory,
                &["rust", "desktop"],
            ))
            .await
            .expect("alpha should be created");
        let beta = service
            .create(create_params("Beta", &beta_directory, &["rust", "service"]))
            .await
            .expect("beta should be created");
        let _ = events.try_recv();
        let _ = events.try_recv();

        let listed = service
            .list(ListProjectsParams {
                query: Some("description".to_owned()),
                tags: vec!["RUST".to_owned()],
                archived: ProjectArchiveFilter::Active,
                sort: ProjectSort::Name,
                descending: true,
                offset: 0,
                limit: 20,
            })
            .await
            .expect("projects should list");
        assert_eq!(listed.total, 2);
        assert_eq!(listed.items[0].id, beta.id);
        assert_eq!(listed.items[1].id, alpha.id);

        let updated = service
            .update(UpdateProjectParams {
                project_id: alpha.id.clone(),
                name: "Alpha Updated".to_owned(),
                root_path: alpha_directory.to_string_lossy().into_owned(),
                description: "Updated".to_owned(),
                tags: vec!["desktop".to_owned()],
            })
            .await
            .expect("project should update");
        assert_eq!(updated.name, "Alpha Updated");
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::ProjectUpdated { .. })
        ));

        let archived = service
            .archive(&beta.id)
            .await
            .expect("project should archive");
        assert!(archived.archived);
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::ProjectArchived { .. })
        ));
        let archived_list = service
            .list(ListProjectsParams {
                query: None,
                tags: Vec::new(),
                archived: ProjectArchiveFilter::Archived,
                sort: ProjectSort::Name,
                descending: false,
                offset: 0,
                limit: 20,
            })
            .await
            .expect("archived projects should list");
        assert_eq!(archived_list.items.len(), 1);
        assert_eq!(archived_list.items[0].id, beta.id);

        service
            .restore(&beta.id)
            .await
            .expect("project should restore");
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::ProjectRestored { .. })
        ));

        let soft_deleted = service
            .delete(DeleteProjectParams {
                project_id: beta.id.clone(),
                permanent: false,
            })
            .await
            .expect("soft delete should archive");
        assert!(!soft_deleted.deleted);
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::ProjectArchived { .. })
        ));

        let deleted = service
            .delete(DeleteProjectParams {
                project_id: beta.id.clone(),
                permanent: true,
            })
            .await
            .expect("permanent delete should remove project");
        assert!(deleted.deleted);
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::ProjectDeleted { .. })
        ));
        assert!(matches!(
            service.get(&beta.id).await,
            Err(ProjectServiceError::NotFound(_))
        ));
    }

    #[tokio::test]
    async fn pinned_projects_lead_the_list_in_both_sort_directions() {
        let root = TemporaryRoot::new();
        let (service, mut events) = service();
        let alpha = service
            .create(create_params("Alpha", &root.directory("alpha"), &[]))
            .await
            .expect("alpha should be created");
        let beta = service
            .create(create_params("Beta", &root.directory("beta"), &[]))
            .await
            .expect("beta should be created");
        let _ = events.try_recv();
        let _ = events.try_recv();

        let names_ascending = |descending: bool| {
            let service = service.clone();
            async move {
                service
                    .list(ListProjectsParams {
                        query: None,
                        tags: Vec::new(),
                        archived: ProjectArchiveFilter::Active,
                        sort: ProjectSort::Name,
                        descending,
                        offset: 0,
                        limit: 20,
                    })
                    .await
                    .expect("projects should list")
                    .items
                    .into_iter()
                    .map(|project| project.id)
                    .collect::<Vec<_>>()
            }
        };

        assert_eq!(
            names_ascending(false).await,
            vec![alpha.id.clone(), beta.id.clone()]
        );

        let pinned = service
            .set_pinned(SetProjectPinnedParams {
                project_id: beta.id.clone(),
                pinned: true,
            })
            .await
            .expect("project should pin");
        assert!(pinned.pinned);
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::ProjectUpdated { .. })
        ));

        assert_eq!(
            names_ascending(false).await,
            vec![beta.id.clone(), alpha.id.clone()]
        );
        // Reversing the sort must not drag the pinned project back down.
        assert_eq!(
            names_ascending(true).await,
            vec![beta.id.clone(), alpha.id.clone()]
        );

        // Re-pinning changes nothing, so it must stay silent.
        service
            .set_pinned(SetProjectPinnedParams {
                project_id: beta.id.clone(),
                pinned: true,
            })
            .await
            .expect("re-pinning should succeed");
        assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));

        // Editing a project must not silently drop its pin.
        let updated = service
            .update(UpdateProjectParams {
                project_id: beta.id.clone(),
                name: "Beta Updated".to_owned(),
                root_path: beta.root_path.clone(),
                description: String::new(),
                tags: Vec::new(),
            })
            .await
            .expect("project should update");
        assert!(updated.pinned);
        let _ = events.try_recv();

        let unpinned = service
            .set_pinned(SetProjectPinnedParams {
                project_id: beta.id.clone(),
                pinned: false,
            })
            .await
            .expect("project should unpin");
        assert!(!unpinned.pinned);
        assert_eq!(names_ascending(false).await, vec![alpha.id, beta.id]);
    }

    #[tokio::test]
    async fn archiving_retires_the_pin_and_archived_projects_cannot_be_pinned() {
        let root = TemporaryRoot::new();
        let (service, mut events) = service();
        let project = service
            .create(create_params("Alpha", &root.directory("alpha"), &[]))
            .await
            .expect("alpha should be created");
        let _ = events.try_recv();
        service
            .set_pinned(SetProjectPinnedParams {
                project_id: project.id.clone(),
                pinned: true,
            })
            .await
            .expect("project should pin");
        let _ = events.try_recv();

        let archived = service
            .archive(&project.id)
            .await
            .expect("project should archive");
        assert!(archived.archived);
        assert!(!archived.pinned);
        let stored = service
            .get(&project.id)
            .await
            .expect("project should remain readable");
        assert!(!stored.pinned, "the retired pin must reach the database");

        let blocked = service
            .set_pinned(SetProjectPinnedParams {
                project_id: project.id.clone(),
                pinned: true,
            })
            .await;
        assert!(matches!(
            blocked,
            Err(ProjectServiceError::Conflict {
                field: "projectId",
                ..
            })
        ));

        // Restoring returns the project to the list, not to the top of it.
        let restored = service
            .restore(&project.id)
            .await
            .expect("project should restore");
        assert!(!restored.pinned);
    }

    #[tokio::test]
    async fn an_archived_project_can_still_be_unpinned() {
        let root = TemporaryRoot::new();
        let (service, _events) = service();
        let project = service
            .create(create_params("Alpha", &root.directory("alpha"), &[]))
            .await
            .expect("alpha should be created");

        // Reproduces a row written before archiving retired the pin.
        service
            .repository
            .set_archived(&project.id, true, true, utc_now())
            .await
            .expect("legacy state should be storable");

        let unpinned = service
            .set_pinned(SetProjectPinnedParams {
                project_id: project.id,
                pinned: false,
            })
            .await
            .expect("clearing a legacy pin must stay possible");
        assert!(!unpinned.pinned);
        assert!(unpinned.archived);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn serializes_concurrent_duplicate_creates_and_state_changes() {
        let root = TemporaryRoot::new();
        let (service, mut events) = service();
        let shared_directory = root.directory("shared");

        let first = service.create(create_params("First", &shared_directory, &[]));
        let second = service.create(create_params("Second", &shared_directory, &[]));
        let (first, second) = tokio::join!(first, second);
        assert!(matches!(
            (&first, &second),
            (Ok(_), Err(ProjectServiceError::Conflict { .. }))
                | (Err(ProjectServiceError::Conflict { .. }), Ok(_))
        ));
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::ProjectCreated { .. })
        ));
        assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));

        let project = first.or(second).expect("one create should succeed");
        let _ = events.try_recv();
        let update = service.update(UpdateProjectParams {
            project_id: project.id.clone(),
            name: "Updated concurrently".to_owned(),
            root_path: shared_directory.to_string_lossy().into_owned(),
            description: "Updated".to_owned(),
            tags: vec!["concurrent".to_owned()],
        });
        let archive = service.archive(&project.id);
        let (updated, archived) = tokio::join!(update, archive);
        updated.expect("update should succeed");
        archived.expect("archive should succeed");

        let current = service
            .get(&project.id)
            .await
            .expect("project should remain readable");
        assert_eq!(current.name, "Updated concurrently");
        assert!(current.archived);

        let first_event = events.try_recv().expect("first event should be published");
        let second_event = events.try_recv().expect("second event should be published");
        match (first_event, second_event) {
            (DomainEvent::ProjectUpdated { .. }, DomainEvent::ProjectArchived { .. }) => {}
            (DomainEvent::ProjectArchived { .. }, DomainEvent::ProjectUpdated { project }) => {
                assert!(project.archived)
            }
            events => panic!("unexpected concurrent event order: {events:?}"),
        }
    }

    #[tokio::test]
    async fn project_root_update_revalidates_relative_command_working_directories() {
        let root = TemporaryRoot::new();
        let original_root = root.directory("original");
        root.directory("original/src");
        let replacement_root = root.directory("replacement");
        let storage = Storage::open_in_memory().expect("database should open");
        let repositories = Repositories::new(storage);
        let events = DomainEventBus::with_capacity(16);
        let mutations = super::super::mutation_lock();
        let projects = ProjectService::with_git_probe(
            repositories.projects.clone(),
            repositories.commands.clone(),
            events.clone(),
            mutations.clone(),
            Arc::new(FixedGitProbe),
        );
        let commands = CommandService::new(
            repositories.commands.clone(),
            repositories.projects.clone(),
            events,
            mutations,
        );
        let project = projects
            .create(CreateProjectParams {
                name: "Movable".to_owned(),
                root_path: original_root.to_string_lossy().into_owned(),
                description: String::new(),
                tags: Vec::new(),
            })
            .await
            .expect("project should be created");
        commands
            .create(CreateCommandParams {
                project_id: project.id.clone(),
                name: "Build".to_owned(),
                program: "cargo".to_owned(),
                args: vec!["build".to_owned()],
                cwd: Some("src".to_owned()),
                env: BTreeMap::new(),
                execution_mode: ExecutionMode::Direct,
                autostart: false,
                restart_policy: RestartPolicy::Never,
                stop_timeout_ms: 5_000,
            })
            .await
            .expect("command should be created");

        let invalid_move = projects
            .update(UpdateProjectParams {
                project_id: project.id.clone(),
                name: project.name.clone(),
                root_path: replacement_root.to_string_lossy().into_owned(),
                description: project.description.clone(),
                tags: project.tags.clone(),
            })
            .await;
        assert!(matches!(
            invalid_move,
            Err(ProjectServiceError::Conflict {
                field: "rootPath",
                ..
            })
        ));
        let unchanged = projects
            .get(&project.id)
            .await
            .expect("project should remain readable");
        assert_eq!(path_key(&unchanged.root_path), path_key(&project.root_path));

        root.directory("replacement/src");
        let moved = projects
            .update(UpdateProjectParams {
                project_id: project.id,
                name: project.name,
                root_path: replacement_root.to_string_lossy().into_owned(),
                description: project.description,
                tags: project.tags,
            })
            .await
            .expect("move should succeed once every relative cwd is valid");
        assert_eq!(
            fs::canonicalize(&moved.root_path).expect("stored root should canonicalize"),
            fs::canonicalize(&replacement_root).expect("replacement root should canonicalize")
        );
    }

    #[tokio::test]
    async fn permanent_delete_with_run_history_is_a_conflict() {
        let root = TemporaryRoot::new();
        let project_directory = root.directory("history");
        let storage = Storage::open_in_memory().expect("database should open");
        let repositories = Repositories::new(storage);
        let events = DomainEventBus::with_capacity(8);
        let mut receiver = events.subscribe();
        let service = ProjectService::with_git_probe(
            repositories.projects.clone(),
            repositories.commands.clone(),
            events,
            super::super::mutation_lock(),
            Arc::new(FixedGitProbe),
        );
        let project = service
            .create(create_params("History", &project_directory, &[]))
            .await
            .expect("project should be created");
        let _ = receiver.try_recv();

        let now = utc_now();
        let command = repositories
            .commands
            .insert(Command {
                id: "command-with-history".into(),
                project_id: project.id.clone(),
                name: "Historical command".to_owned(),
                program: "program".to_owned(),
                args: Vec::new(),
                cwd: None,
                env: BTreeMap::new(),
                execution_mode: ExecutionMode::Direct,
                autostart: false,
                restart_policy: RestartPolicy::Never,
                stop_timeout_ms: 5_000,
                sort_order: 0,
                created_at: now.clone(),
                updated_at: now.clone(),
            })
            .await
            .expect("command should be stored");
        repositories
            .runs
            .save(Run {
                id: "historical-run".into(),
                command_id: command.id,
                pid: None,
                state: RunState::Exited,
                started_at: now.clone(),
                ended_at: Some(now),
                exit_code: Some(0),
                termination_reason: None,
                restart_attempt: 0,
            })
            .await
            .expect("run should be stored");

        let deletion = service
            .delete(DeleteProjectParams {
                project_id: project.id,
                permanent: true,
            })
            .await;
        assert!(matches!(
            deletion,
            Err(ProjectServiceError::Conflict {
                field: "projectId",
                ..
            })
        ));
        assert!(matches!(receiver.try_recv(), Err(TryRecvError::Empty)));
    }
}
