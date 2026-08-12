//! Command definition validation, persistence orchestration, and ordering.

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use console_proto::{
    AckResult, Command, CommandId, CreateCommandParams, DeleteCommandParams, DeleteResult,
    DetectCommandsResult, DomainEvent, ListCommandsResult, Project, ProjectId,
    ReorderCommandsParams, UpdateCommandParams,
};
use thiserror::Error;
use tokio::task;
use uuid::Uuid;

use super::MutationLock;
use crate::{
    CommandDeleteOutcome, CommandRepository, ProjectRepository, StorageError, clock::utc_now,
    events::DomainEventBus,
};

const MAX_NAME_CHARS: usize = 100;
const MAX_PROGRAM_CHARS: usize = 2_048;
const MAX_ARGS: usize = 256;
const MAX_ARG_BYTES: usize = 8 * 1_024;
const MAX_ARGS_BYTES: usize = 64 * 1_024;
const MAX_ENV_VARS: usize = 128;
const MAX_ENV_KEY_CHARS: usize = 128;
const MAX_ENV_VALUE_BYTES: usize = 32 * 1_024;
const MAX_ENV_BYTES: usize = 256 * 1_024;
const MAX_STOP_TIMEOUT_MS: u32 = 300_000;

pub(crate) type CommandServiceResult<T> = Result<T, CommandServiceError>;

#[derive(Debug, Error)]
pub(crate) enum CommandServiceError {
    #[error("invalid {field}: {message}")]
    Validation {
        field: &'static str,
        message: String,
    },
    #[error("{entity} {id} was not found")]
    NotFound { entity: &'static str, id: String },
    #[error("conflict in {field}: {message}")]
    Conflict {
        field: &'static str,
        message: String,
    },
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("internal command operation failed: {0}")]
    Internal(String),
}

#[derive(Clone)]
pub(crate) struct CommandService {
    commands: CommandRepository,
    projects: ProjectRepository,
    events: DomainEventBus,
    mutations: MutationLock,
}

impl CommandService {
    pub(crate) fn new(
        commands: CommandRepository,
        projects: ProjectRepository,
        events: DomainEventBus,
        mutations: MutationLock,
    ) -> Self {
        Self {
            commands,
            projects,
            events,
            mutations,
        }
    }

    pub(crate) async fn list(
        &self,
        project_id: &ProjectId,
    ) -> CommandServiceResult<ListCommandsResult> {
        self.require_project(project_id).await?;
        Ok(ListCommandsResult {
            items: self.commands.list_for_project(project_id).await?,
        })
    }

    pub(crate) async fn get(&self, command_id: &CommandId) -> CommandServiceResult<Command> {
        self.require_command(command_id).await
    }

    /// Offers the commands the project's own manifests already describe.
    ///
    /// Reading them is best-effort by design: a project with no manifest, or
    /// one the console cannot parse, simply has nothing to suggest, which is
    /// the same experience as before the suggestions existed.
    pub(crate) async fn detect(
        &self,
        project_id: &ProjectId,
    ) -> CommandServiceResult<DetectCommandsResult> {
        let project = self.require_project(project_id).await?;
        let root = PathBuf::from(project.root_path);
        let items = task::spawn_blocking(move || super::detect::detect(&root))
            .await
            .map_err(|error| CommandServiceError::Internal(error.to_string()))?;
        Ok(DetectCommandsResult { items })
    }

    pub(crate) async fn create(
        &self,
        params: CreateCommandParams,
    ) -> CommandServiceResult<Command> {
        let project_snapshot = self.require_project(&params.project_id).await?;
        let mut input = validate_command_input(
            &project_snapshot,
            params.name,
            params.program,
            params.args,
            params.cwd,
            params.env,
            params.stop_timeout_ms,
        )
        .await?;

        let _mutation = self.mutations.lock().await;
        let project = self.require_project(&params.project_id).await?;
        if project.root_path != project_snapshot.root_path {
            input.cwd = normalize_cwd(&project.root_path, input.cwd).await?;
        }
        let existing = self.commands.list_for_project(&project.id).await?;
        ensure_unique_name(&existing, &input.name, None)?;
        let sort_order = next_sort_order(&existing)?;
        let now = utc_now();
        let command = Command {
            id: CommandId::new(Uuid::new_v4().to_string()),
            project_id: project.id,
            name: input.name,
            program: input.program,
            args: input.args,
            cwd: input.cwd,
            env: input.env,
            execution_mode: params.execution_mode,
            autostart: params.autostart,
            restart_policy: params.restart_policy,
            stop_timeout_ms: params.stop_timeout_ms,
            sort_order,
            created_at: now.clone(),
            updated_at: now,
        };
        let command = self
            .commands
            .insert(command)
            .await
            .map_err(map_name_write_error)?;
        self.events.publish(DomainEvent::CommandCreated {
            command: command.clone(),
        });
        Ok(command)
    }

    pub(crate) async fn update(
        &self,
        params: UpdateCommandParams,
    ) -> CommandServiceResult<Command> {
        let command_snapshot = self.require_command(&params.command_id).await?;
        let project_snapshot = self.require_project(&command_snapshot.project_id).await?;
        let mut input = validate_command_input(
            &project_snapshot,
            params.name,
            params.program,
            params.args,
            params.cwd,
            params.env,
            params.stop_timeout_ms,
        )
        .await?;

        let _mutation = self.mutations.lock().await;
        let current = self.require_command(&params.command_id).await?;
        let project = self.require_project(&current.project_id).await?;
        if project.root_path != project_snapshot.root_path {
            input.cwd = normalize_cwd(&project.root_path, input.cwd).await?;
        }
        let existing = self.commands.list_for_project(&project.id).await?;
        ensure_unique_name(&existing, &input.name, Some(&current.id))?;
        let command = Command {
            id: current.id,
            project_id: current.project_id,
            name: input.name,
            program: input.program,
            args: input.args,
            cwd: input.cwd,
            env: input.env,
            execution_mode: params.execution_mode,
            autostart: params.autostart,
            restart_policy: params.restart_policy,
            stop_timeout_ms: params.stop_timeout_ms,
            sort_order: current.sort_order,
            created_at: current.created_at,
            updated_at: utc_now(),
        };
        let updated = self
            .commands
            .update(command.clone())
            .await
            .map_err(map_name_write_error)?;
        if !updated {
            return Err(command_not_found(command.id));
        }
        self.events.publish(DomainEvent::CommandUpdated {
            command: command.clone(),
        });
        Ok(command)
    }

    pub(crate) async fn delete(
        &self,
        params: DeleteCommandParams,
    ) -> CommandServiceResult<DeleteResult> {
        let _mutation = self.mutations.lock().await;
        let command = self.require_command(&params.command_id).await?;
        match self.commands.delete_if_inactive(&params.command_id).await? {
            CommandDeleteOutcome::Deleted => {
                self.events.publish(DomainEvent::CommandDeleted {
                    project_id: command.project_id,
                    command_id: command.id,
                });
                Ok(DeleteResult { deleted: true })
            }
            CommandDeleteOutcome::NotFound => Err(command_not_found(params.command_id)),
            CommandDeleteOutcome::ActiveRun => Err(CommandServiceError::Conflict {
                field: "commandId",
                message: "command has an active run that must be stopped before deletion"
                    .to_owned(),
            }),
        }
    }

    pub(crate) async fn reorder(
        &self,
        params: ReorderCommandsParams,
    ) -> CommandServiceResult<AckResult> {
        let _mutation = self.mutations.lock().await;
        self.require_project(&params.project_id).await?;
        let existing = self.commands.list_for_project(&params.project_id).await?;
        validate_complete_order(&existing, &params.command_ids)?;
        self.commands
            .reorder(&params.project_id, params.command_ids.clone(), utc_now())
            .await
            .map_err(map_reorder_error)?;
        self.events.publish(DomainEvent::CommandReordered {
            project_id: params.project_id,
            command_ids: params.command_ids,
        });
        Ok(AckResult { accepted: true })
    }

    async fn require_project(&self, project_id: &ProjectId) -> CommandServiceResult<Project> {
        self.projects
            .get(project_id)
            .await?
            .ok_or_else(|| CommandServiceError::NotFound {
                entity: "project",
                id: project_id.to_string(),
            })
    }

    async fn require_command(&self, command_id: &CommandId) -> CommandServiceResult<Command> {
        self.commands
            .get(command_id)
            .await?
            .ok_or_else(|| command_not_found(command_id.clone()))
    }
}

struct ValidatedCommandInput {
    name: String,
    program: String,
    args: Vec<String>,
    cwd: Option<String>,
    env: BTreeMap<String, String>,
}

async fn validate_command_input(
    project: &Project,
    name: String,
    program: String,
    args: Vec<String>,
    cwd: Option<String>,
    env: BTreeMap<String, String>,
    stop_timeout_ms: u32,
) -> CommandServiceResult<ValidatedCommandInput> {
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

    let program = program.trim().to_owned();
    if program.is_empty() {
        return Err(validation("program", "must not be empty"));
    }
    if program.chars().count() > MAX_PROGRAM_CHARS {
        return Err(validation(
            "program",
            format!("must contain at most {MAX_PROGRAM_CHARS} characters"),
        ));
    }
    if program.contains('\0') {
        return Err(validation("program", "must not contain NUL characters"));
    }

    validate_args(&args)?;
    validate_env(&env)?;
    if stop_timeout_ms == 0 || stop_timeout_ms > MAX_STOP_TIMEOUT_MS {
        return Err(validation(
            "stopTimeoutMs",
            format!("must be between 1 and {MAX_STOP_TIMEOUT_MS}"),
        ));
    }
    let cwd = normalize_cwd(&project.root_path, cwd).await?;

    Ok(ValidatedCommandInput {
        name,
        program,
        args,
        cwd,
        env,
    })
}

fn validate_args(args: &[String]) -> CommandServiceResult<()> {
    if args.len() > MAX_ARGS {
        return Err(validation(
            "args",
            format!("must contain at most {MAX_ARGS} entries"),
        ));
    }
    let mut total = 0_usize;
    for argument in args {
        if argument.contains('\0') {
            return Err(validation(
                "args",
                "entries must not contain NUL characters",
            ));
        }
        if argument.len() > MAX_ARG_BYTES {
            return Err(validation(
                "args",
                format!("each entry must contain at most {MAX_ARG_BYTES} bytes"),
            ));
        }
        total = total.saturating_add(argument.len());
    }
    if total > MAX_ARGS_BYTES {
        return Err(validation(
            "args",
            format!("combined entries must contain at most {MAX_ARGS_BYTES} bytes"),
        ));
    }
    Ok(())
}

fn validate_env(env: &BTreeMap<String, String>) -> CommandServiceResult<()> {
    if env.len() > MAX_ENV_VARS {
        return Err(validation(
            "env",
            format!("must contain at most {MAX_ENV_VARS} entries"),
        ));
    }
    let mut keys = HashSet::new();
    let mut total = 0_usize;
    for (key, value) in env {
        if key.is_empty()
            || key.chars().count() > MAX_ENV_KEY_CHARS
            || key.contains('=')
            || key.chars().any(char::is_control)
        {
            return Err(validation(
                "env",
                "keys must be non-empty, bounded, and contain neither '=' nor control characters",
            ));
        }
        if !keys.insert(key.to_lowercase()) {
            return Err(validation("env", "keys must be unique ignoring case"));
        }
        if value.contains('\0') {
            return Err(validation("env", "values must not contain NUL characters"));
        }
        if value.len() > MAX_ENV_VALUE_BYTES {
            return Err(validation(
                "env",
                format!("each value must contain at most {MAX_ENV_VALUE_BYTES} bytes"),
            ));
        }
        total = total.saturating_add(key.len()).saturating_add(value.len());
    }
    if total > MAX_ENV_BYTES {
        return Err(validation(
            "env",
            format!("combined entries must contain at most {MAX_ENV_BYTES} bytes"),
        ));
    }
    Ok(())
}

pub(super) async fn normalize_cwd(
    project_root: &str,
    cwd: Option<String>,
) -> CommandServiceResult<Option<String>> {
    let Some(cwd) = cwd else {
        return Ok(None);
    };
    let cwd = cwd.trim().to_owned();
    if cwd.is_empty() {
        return Ok(None);
    }
    let project_root = PathBuf::from(project_root);
    task::spawn_blocking(move || normalize_cwd_blocking(&project_root, &cwd))
        .await
        .map_err(|error| CommandServiceError::Internal(error.to_string()))?
        .map_err(|issue| validation("cwd", issue.message()))
}

fn normalize_cwd_blocking(project_root: &Path, cwd: &str) -> Result<Option<String>, CwdIssue> {
    let project_root = canonical_directory(project_root)?;
    let configured = PathBuf::from(cwd);
    let absolute = configured.is_absolute();
    let resolved = if absolute {
        configured
    } else {
        project_root.join(configured)
    };
    let resolved = canonical_directory(&resolved)?;

    let normalized = if absolute {
        display_path(resolved)
    } else {
        let relative = resolved
            .strip_prefix(&project_root)
            .map_err(|_| CwdIssue::OutsideProject)?;
        if relative.as_os_str().is_empty() {
            return Ok(None);
        }
        relative.to_path_buf()
    };
    normalized
        .into_os_string()
        .into_string()
        .map(Some)
        .map_err(|_| CwdIssue::NotUnicode)
}

fn canonical_directory(path: &Path) -> Result<PathBuf, CwdIssue> {
    let path = fs::canonicalize(path).map_err(|_| CwdIssue::Unavailable)?;
    if !fs::metadata(&path)
        .map_err(|_| CwdIssue::Unavailable)?
        .is_dir()
    {
        return Err(CwdIssue::NotDirectory);
    }
    Ok(path)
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

#[derive(Clone, Copy, Debug)]
enum CwdIssue {
    Unavailable,
    NotDirectory,
    OutsideProject,
    NotUnicode,
}

impl CwdIssue {
    const fn message(self) -> &'static str {
        match self {
            Self::Unavailable => "directory does not exist or is not accessible",
            Self::NotDirectory => "must identify a directory",
            Self::OutsideProject => "relative directory must remain inside the project root",
            Self::NotUnicode => "must be valid Unicode",
        }
    }
}

fn ensure_unique_name(
    commands: &[Command],
    name: &str,
    except: Option<&CommandId>,
) -> CommandServiceResult<()> {
    let expected = name.to_lowercase();
    let duplicate = commands.iter().any(|command| {
        except.is_none_or(|except| command.id != *except) && command.name.to_lowercase() == expected
    });
    if duplicate {
        return Err(CommandServiceError::Conflict {
            field: "name",
            message: "another command in this project already uses this name".to_owned(),
        });
    }
    Ok(())
}

fn next_sort_order(commands: &[Command]) -> CommandServiceResult<i32> {
    commands
        .iter()
        .map(|command| command.sort_order)
        .max()
        .map_or(Ok(0), |sort_order| {
            sort_order.checked_add(1).ok_or_else(|| {
                CommandServiceError::Internal("command sort order overflow".to_owned())
            })
        })
}

fn validate_complete_order(
    commands: &[Command],
    command_ids: &[CommandId],
) -> CommandServiceResult<()> {
    let requested = command_ids
        .iter()
        .map(CommandId::as_str)
        .collect::<HashSet<_>>();
    let existing = commands
        .iter()
        .map(|command| command.id.as_str())
        .collect::<HashSet<_>>();
    if requested.len() != command_ids.len()
        || command_ids.len() != commands.len()
        || requested != existing
    {
        return Err(validation(
            "commandIds",
            "must contain every project command exactly once",
        ));
    }
    Ok(())
}

fn map_name_write_error(error: StorageError) -> CommandServiceError {
    if is_constraint_violation(&error) {
        CommandServiceError::Conflict {
            field: "name",
            message: "another command in this project already uses this name".to_owned(),
        }
    } else {
        CommandServiceError::Storage(error)
    }
}

fn map_reorder_error(error: StorageError) -> CommandServiceError {
    match error {
        StorageError::Invariant(_) => validation(
            "commandIds",
            "must contain every project command exactly once",
        ),
        error => CommandServiceError::Storage(error),
    }
}

fn is_constraint_violation(error: &StorageError) -> bool {
    matches!(
        error,
        StorageError::Sqlite(rusqlite::Error::SqliteFailure(error, _))
            if error.code == rusqlite::ErrorCode::ConstraintViolation
    )
}

fn command_not_found(command_id: CommandId) -> CommandServiceError {
    CommandServiceError::NotFound {
        entity: "command",
        id: command_id.to_string(),
    }
}

fn validation(field: &'static str, message: impl Into<String>) -> CommandServiceError {
    CommandServiceError::Validation {
        field,
        message: message.into(),
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, fs, path::PathBuf};

    use console_proto::{ExecutionMode, Project, RestartPolicy, Run, RunState, UtcTimestamp};
    use tokio::sync::broadcast::error::TryRecvError;

    use super::*;
    use crate::{Repositories, Storage};

    struct TemporaryRoot(PathBuf);

    impl TemporaryRoot {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "project-console-command-service-test-{}-{}",
                std::process::id(),
                Uuid::new_v4()
            ));
            fs::create_dir_all(&path).expect("temporary root should be created");
            Self(path)
        }

        fn directory(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(&path).expect("directory should be created");
            path
        }
    }

    impl Drop for TemporaryRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    async fn fixture(
        root_path: &Path,
    ) -> (
        CommandService,
        Repositories,
        Project,
        tokio::sync::broadcast::Receiver<DomainEvent>,
    ) {
        let storage = Storage::open_in_memory().expect("database should open");
        let repositories = Repositories::new(storage);
        let timestamp = UtcTimestamp::new("2026-07-29T00:00:00Z");
        let project = repositories
            .projects
            .insert(Project {
                id: "project-1".into(),
                name: "Project".to_owned(),
                root_path: root_path.to_string_lossy().into_owned(),
                description: String::new(),
                tags: Vec::new(),
                archived: false,
                pinned: false,
                git: None,
                created_at: timestamp.clone(),
                updated_at: timestamp,
            })
            .await
            .expect("project should be inserted");
        let events = DomainEventBus::with_capacity(32);
        let receiver = events.subscribe();
        let service = CommandService::new(
            repositories.commands.clone(),
            repositories.projects.clone(),
            events,
            super::super::mutation_lock(),
        );
        (service, repositories, project, receiver)
    }

    fn create_params(project_id: &ProjectId, name: &str, cwd: Option<&str>) -> CreateCommandParams {
        CreateCommandParams {
            project_id: project_id.clone(),
            name: name.to_owned(),
            program: "cargo".to_owned(),
            args: vec!["run".to_owned()],
            cwd: cwd.map(str::to_owned),
            env: BTreeMap::from([("RUST_LOG".to_owned(), "info".to_owned())]),
            execution_mode: ExecutionMode::Direct,
            autostart: false,
            restart_policy: RestartPolicy::OnFailure,
            stop_timeout_ms: 5_000,
        }
    }

    #[tokio::test]
    async fn validates_fields_cwd_and_project_scoped_unique_names() {
        let root = TemporaryRoot::new();
        let project_root = root.directory("project");
        root.directory("project/src");
        let outside_directory = root.directory("outside");
        let (service, _, project, mut events) = fixture(&project_root).await;

        let command = service
            .create(create_params(&project.id, "  Dev  ", Some("src")))
            .await
            .expect("valid command should be created");
        assert_eq!(command.name, "Dev");
        assert_eq!(command.cwd.as_deref(), Some("src"));
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::CommandCreated { .. })
        ));

        let duplicate = service
            .create(create_params(&project.id, "dev", None))
            .await;
        assert!(matches!(
            duplicate,
            Err(CommandServiceError::Conflict { field: "name", .. })
        ));
        let outside = service
            .create(create_params(&project.id, "Outside", Some("../outside")))
            .await;
        assert!(matches!(
            outside,
            Err(CommandServiceError::Validation { field: "cwd", .. })
        ));
        let absolute = service
            .create(create_params(
                &project.id,
                "Absolute",
                Some(&outside_directory.to_string_lossy()),
            ))
            .await
            .expect("an explicit absolute cwd outside the project should be accepted");
        assert!(Path::new(absolute.cwd.as_deref().expect("cwd should exist")).is_absolute());
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::CommandCreated { .. })
        ));

        let mut invalid_timeout = create_params(&project.id, "Timeout", None);
        invalid_timeout.stop_timeout_ms = 0;
        assert!(matches!(
            service.create(invalid_timeout).await,
            Err(CommandServiceError::Validation {
                field: "stopTimeoutMs",
                ..
            })
        ));

        let first = service.create(create_params(&project.id, "Race", None));
        let second = service.create(create_params(&project.id, "race", None));
        let (first, second) = tokio::join!(first, second);
        assert!(matches!(
            (&first, &second),
            (
                Ok(_),
                Err(CommandServiceError::Conflict { field: "name", .. })
            ) | (
                Err(CommandServiceError::Conflict { field: "name", .. }),
                Ok(_)
            )
        ));
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::CommandCreated { .. })
        ));
        assert!(matches!(events.try_recv(), Err(TryRecvError::Empty)));
    }

    #[tokio::test]
    async fn validates_structural_limits_without_exposing_environment_values() {
        let root = TemporaryRoot::new();
        let project_root = root.directory("project");
        let (service, _, project, _) = fixture(&project_root).await;

        let mut empty_program = create_params(&project.id, "Program", None);
        empty_program.program = "  ".to_owned();
        assert!(matches!(
            service.create(empty_program).await,
            Err(CommandServiceError::Validation {
                field: "program",
                ..
            })
        ));

        let mut too_many_args = create_params(&project.id, "Args", None);
        too_many_args.args = vec!["value".to_owned(); MAX_ARGS + 1];
        assert!(matches!(
            service.create(too_many_args).await,
            Err(CommandServiceError::Validation { field: "args", .. })
        ));

        let mut too_many_env = create_params(&project.id, "Env Count", None);
        too_many_env.env = (0..=MAX_ENV_VARS)
            .map(|index| (format!("KEY_{index}"), "value".to_owned()))
            .collect();
        assert!(matches!(
            service.create(too_many_env).await,
            Err(CommandServiceError::Validation { field: "env", .. })
        ));

        let mut excessive_timeout = create_params(&project.id, "Timeout Max", None);
        excessive_timeout.stop_timeout_ms = MAX_STOP_TIMEOUT_MS + 1;
        assert!(matches!(
            service.create(excessive_timeout).await,
            Err(CommandServiceError::Validation {
                field: "stopTimeoutMs",
                ..
            })
        ));

        let secret = "do-not-leak-this-secret";
        let mut invalid_env = create_params(&project.id, "Secret", None);
        invalid_env
            .env
            .insert("SECRET".to_owned(), format!("{secret}\0"));
        let error = service
            .create(invalid_env)
            .await
            .expect_err("NUL environment value should be rejected");
        assert!(!error.to_string().contains(secret));
    }

    #[tokio::test]
    async fn supports_crud_complete_reorder_and_events() {
        let root = TemporaryRoot::new();
        let project_root = root.directory("project");
        let (service, _, project, mut events) = fixture(&project_root).await;
        let first = service
            .create(create_params(&project.id, "First", None))
            .await
            .expect("first command should be created");
        let second = service
            .create(create_params(&project.id, "Second", None))
            .await
            .expect("second command should be created");
        let _ = events.try_recv();
        let _ = events.try_recv();

        let updated = service
            .update(UpdateCommandParams {
                command_id: first.id.clone(),
                name: "First Updated".to_owned(),
                program: "cargo".to_owned(),
                args: vec!["test".to_owned()],
                cwd: None,
                env: BTreeMap::new(),
                execution_mode: ExecutionMode::Direct,
                autostart: true,
                restart_policy: RestartPolicy::Always,
                stop_timeout_ms: 10_000,
            })
            .await
            .expect("command should update");
        assert_eq!(updated.sort_order, first.sort_order);
        assert!(updated.autostart);
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::CommandUpdated { .. })
        ));

        let order = vec![second.id.clone(), first.id.clone()];
        service
            .reorder(ReorderCommandsParams {
                project_id: project.id.clone(),
                command_ids: order.clone(),
            })
            .await
            .expect("commands should reorder");
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::CommandReordered { .. })
        ));
        let listed = service
            .list(&project.id)
            .await
            .expect("commands should list");
        assert_eq!(
            listed
                .items
                .iter()
                .map(|command| command.id.clone())
                .collect::<Vec<_>>(),
            order
        );

        let invalid = service
            .reorder(ReorderCommandsParams {
                project_id: project.id.clone(),
                command_ids: vec![second.id.clone(), second.id.clone()],
            })
            .await;
        assert!(matches!(
            invalid,
            Err(CommandServiceError::Validation {
                field: "commandIds",
                ..
            })
        ));
        let unchanged = service
            .list(&project.id)
            .await
            .expect("commands should remain ordered");
        assert_eq!(unchanged.items[0].id, second.id);

        let deleted = service
            .delete(DeleteCommandParams {
                command_id: first.id.clone(),
            })
            .await
            .expect("command should delete");
        assert!(deleted.deleted);
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::CommandDeleted { .. })
        ));
        assert!(matches!(
            service.get(&first.id).await,
            Err(CommandServiceError::NotFound {
                entity: "command",
                ..
            })
        ));
    }

    #[tokio::test]
    async fn active_run_blocks_delete_but_historical_runs_are_removed_atomically() {
        let root = TemporaryRoot::new();
        let project_root = root.directory("project");
        let (service, repositories, project, mut events) = fixture(&project_root).await;
        let command = service
            .create(create_params(&project.id, "Server", None))
            .await
            .expect("command should be created");
        let _ = events.try_recv();
        let now = utc_now();
        let run = repositories
            .runs
            .save(Run {
                id: "run-1".into(),
                command_id: command.id.clone(),
                pid: Some(42),
                state: RunState::Running,
                started_at: now.clone(),
                ended_at: None,
                exit_code: None,
                termination_reason: None,
                restart_attempt: 0,
            })
            .await
            .expect("active run should be stored");

        let active_delete = service
            .delete(DeleteCommandParams {
                command_id: command.id.clone(),
            })
            .await;
        assert!(matches!(
            active_delete,
            Err(CommandServiceError::Conflict {
                field: "commandId",
                ..
            })
        ));
        repositories
            .runs
            .save(Run {
                state: RunState::Exited,
                pid: None,
                ended_at: Some(utc_now()),
                exit_code: Some(0),
                ..run.clone()
            })
            .await
            .expect("run should become historical");

        service
            .delete(DeleteCommandParams {
                command_id: command.id.clone(),
            })
            .await
            .expect("historical command should delete");
        assert_eq!(
            repositories
                .runs
                .get(&run.id)
                .await
                .expect("run lookup should work"),
            None
        );
        assert!(matches!(
            events.try_recv(),
            Ok(DomainEvent::CommandDeleted { .. })
        ));
    }
}
