use std::collections::{BTreeMap, HashSet};

use console_proto::{Command, CommandId, ExecutionMode, ProjectId, RestartPolicy, UtcTimestamp};
use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};

use super::{Storage, StorageError, StorageResult, decode_json, encode_json};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CommandDeleteOutcome {
    Deleted,
    NotFound,
    ActiveRun,
}

#[derive(Clone)]
pub struct CommandRepository {
    storage: Storage,
}

impl CommandRepository {
    pub(crate) fn new(storage: Storage) -> Self {
        Self { storage }
    }

    pub async fn insert(&self, command: Command) -> StorageResult<Command> {
        let args_json = encode_json("commands", "args_json", &command.args)?;
        let env_json = encode_json("commands", "env_json", &command.env)?;
        let stored = command.clone();
        self.storage
            .execute(move |connection| {
                connection.execute(
                    r#"
                    INSERT INTO commands(
                        id, project_id, name, program, args_json, cwd, env_json,
                        execution_mode, autostart, restart_policy, stop_timeout_ms,
                        sort_order, created_at, updated_at
                    ) VALUES (
                        ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14
                    )
                    "#,
                    params![
                        stored.id.0,
                        stored.project_id.0,
                        stored.name,
                        stored.program,
                        args_json,
                        stored.cwd,
                        env_json,
                        execution_mode_name(stored.execution_mode),
                        stored.autostart,
                        restart_policy_name(stored.restart_policy),
                        i64::from(stored.stop_timeout_ms),
                        stored.sort_order,
                        stored.created_at.0,
                        stored.updated_at.0,
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(command)
    }

    pub async fn get(&self, command_id: &CommandId) -> StorageResult<Option<Command>> {
        let command_id = command_id.0.clone();
        self.storage
            .execute(move |connection| {
                let row = connection
                    .query_row(
                        &format!("{} WHERE id = ?1", CommandRow::SELECT),
                        params![command_id],
                        CommandRow::read,
                    )
                    .optional()?;
                row.map(CommandRow::into_command).transpose()
            })
            .await
    }

    pub async fn list_for_project(&self, project_id: &ProjectId) -> StorageResult<Vec<Command>> {
        let project_id = project_id.0.clone();
        self.storage
            .execute(move |connection| {
                let mut statement = connection.prepare(&format!(
                    "{} WHERE project_id = ?1 ORDER BY sort_order, id",
                    CommandRow::SELECT
                ))?;
                let rows = statement
                    .query_map(params![project_id], CommandRow::read)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows.into_iter().map(CommandRow::into_command).collect()
            })
            .await
    }

    pub async fn list_autostart(&self) -> StorageResult<Vec<Command>> {
        self.storage
            .execute(|connection| {
                let mut statement = connection.prepare(&format!(
                    "{} WHERE autostart = 1 AND project_id IN (\
                     SELECT id FROM projects WHERE archived = 0\
                     ) ORDER BY project_id, sort_order, id",
                    CommandRow::SELECT
                ))?;
                let rows = statement
                    .query_map([], CommandRow::read)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows.into_iter().map(CommandRow::into_command).collect()
            })
            .await
    }

    pub async fn update(&self, command: Command) -> StorageResult<bool> {
        let args_json = encode_json("commands", "args_json", &command.args)?;
        let env_json = encode_json("commands", "env_json", &command.env)?;
        self.storage
            .execute(move |connection| {
                let changed = connection.execute(
                    r#"
                    UPDATE commands
                    SET name = ?2,
                        program = ?3,
                        args_json = ?4,
                        cwd = ?5,
                        env_json = ?6,
                        execution_mode = ?7,
                        autostart = ?8,
                        restart_policy = ?9,
                        stop_timeout_ms = ?10,
                        sort_order = ?11,
                        updated_at = ?12
                    WHERE id = ?1
                    "#,
                    params![
                        command.id.0,
                        command.name,
                        command.program,
                        args_json,
                        command.cwd,
                        env_json,
                        execution_mode_name(command.execution_mode),
                        command.autostart,
                        restart_policy_name(command.restart_policy),
                        i64::from(command.stop_timeout_ms),
                        command.sort_order,
                        command.updated_at.0,
                    ],
                )?;
                Ok(changed == 1)
            })
            .await
    }

    pub async fn reorder(
        &self,
        project_id: &ProjectId,
        command_ids: Vec<CommandId>,
        updated_at: UtcTimestamp,
    ) -> StorageResult<()> {
        let project_id = project_id.0.clone();
        self.storage
            .execute(move |connection| {
                let transaction =
                    connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let existing_ids = {
                    let mut statement = transaction.prepare(
                        "SELECT id FROM commands WHERE project_id = ?1 ORDER BY sort_order, id",
                    )?;
                    statement
                        .query_map(params![project_id], |row| row.get::<_, String>(0))?
                        .collect::<Result<Vec<_>, _>>()?
                };
                let complete_permutation = {
                    let requested = command_ids
                        .iter()
                        .map(|command_id| command_id.as_str())
                        .collect::<HashSet<_>>();
                    let existing = existing_ids
                        .iter()
                        .map(String::as_str)
                        .collect::<HashSet<_>>();
                    requested.len() == command_ids.len()
                        && command_ids.len() == existing_ids.len()
                        && requested == existing
                };
                if !complete_permutation {
                    return Err(StorageError::Invariant(
                        "command reorder must contain every project command exactly once"
                            .to_owned(),
                    ));
                }

                for (sort_order, command_id) in command_ids.into_iter().enumerate() {
                    let changed = transaction.execute(
                        r#"
                        UPDATE commands
                        SET sort_order = ?3, updated_at = ?4
                        WHERE id = ?1 AND project_id = ?2
                        "#,
                        params![
                            command_id.0,
                            project_id,
                            i64::try_from(sort_order).map_err(|_| {
                                StorageError::Invariant("command sort order overflow".to_owned())
                            })?,
                            updated_at.0,
                        ],
                    )?;
                    if changed != 1 {
                        return Err(StorageError::Invariant(format!(
                            "command {command_id} does not belong to project {project_id}"
                        )));
                    }
                }
                transaction.commit()?;
                Ok(())
            })
            .await
    }

    pub async fn delete_if_inactive(
        &self,
        command_id: &CommandId,
    ) -> StorageResult<CommandDeleteOutcome> {
        let command_id = command_id.0.clone();
        self.storage
            .execute(move |connection| {
                let transaction =
                    connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let exists: bool = transaction.query_row(
                    "SELECT EXISTS(SELECT 1 FROM commands WHERE id = ?1)",
                    params![command_id],
                    |row| row.get(0),
                )?;
                if !exists {
                    return Ok(CommandDeleteOutcome::NotFound);
                }

                let active: bool = transaction.query_row(
                    r#"
                    SELECT EXISTS(
                        SELECT 1 FROM runs
                        WHERE command_id = ?1
                          AND state IN ('starting', 'running', 'stopping', 'restarting')
                    )
                    "#,
                    params![command_id],
                    |row| row.get(0),
                )?;
                if active {
                    return Ok(CommandDeleteOutcome::ActiveRun);
                }

                // Historical runs cannot outlive their command in protocol v1 because Run.commandId
                // is required. Remove them in the same transaction as the explicit command delete.
                transaction.execute(
                    "DELETE FROM runs WHERE command_id = ?1",
                    params![command_id],
                )?;
                let changed = transaction
                    .execute("DELETE FROM commands WHERE id = ?1", params![command_id])?;
                if changed != 1 {
                    return Err(StorageError::Invariant(
                        "command disappeared during transactional delete".to_owned(),
                    ));
                }
                transaction.commit()?;
                Ok(CommandDeleteOutcome::Deleted)
            })
            .await
    }
}

struct CommandRow {
    id: String,
    project_id: String,
    name: String,
    program: String,
    args_json: String,
    cwd: Option<String>,
    env_json: String,
    execution_mode: String,
    autostart: bool,
    restart_policy: String,
    stop_timeout_ms: i64,
    sort_order: i32,
    created_at: String,
    updated_at: String,
}

impl CommandRow {
    const SELECT: &'static str = r#"
        SELECT id, project_id, name, program, args_json, cwd, env_json,
               execution_mode, autostart, restart_policy, stop_timeout_ms,
               sort_order, created_at, updated_at
        FROM commands
    "#;

    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            project_id: row.get(1)?,
            name: row.get(2)?,
            program: row.get(3)?,
            args_json: row.get(4)?,
            cwd: row.get(5)?,
            env_json: row.get(6)?,
            execution_mode: row.get(7)?,
            autostart: row.get(8)?,
            restart_policy: row.get(9)?,
            stop_timeout_ms: row.get(10)?,
            sort_order: row.get(11)?,
            created_at: row.get(12)?,
            updated_at: row.get(13)?,
        })
    }

    fn into_command(self) -> StorageResult<Command> {
        Ok(Command {
            id: self.id.into(),
            project_id: self.project_id.into(),
            name: self.name,
            program: self.program,
            args: decode_json("commands", "args_json", &self.args_json)?,
            cwd: self.cwd,
            env: decode_json::<BTreeMap<String, String>>("commands", "env_json", &self.env_json)?,
            execution_mode: parse_execution_mode(self.execution_mode)?,
            autostart: self.autostart,
            restart_policy: parse_restart_policy(self.restart_policy)?,
            stop_timeout_ms: self.stop_timeout_ms.try_into().map_err(|_| {
                StorageError::Invariant("commands.stop_timeout_ms is outside u32".to_owned())
            })?,
            sort_order: self.sort_order,
            created_at: self.created_at.into(),
            updated_at: self.updated_at.into(),
        })
    }
}

fn execution_mode_name(mode: ExecutionMode) -> &'static str {
    match mode {
        ExecutionMode::Direct => "direct",
        ExecutionMode::Shell => "shell",
    }
}

fn parse_execution_mode(value: String) -> StorageResult<ExecutionMode> {
    match value.as_str() {
        "direct" => Ok(ExecutionMode::Direct),
        "shell" => Ok(ExecutionMode::Shell),
        _ => Err(StorageError::InvalidEnum {
            entity: "commands",
            field: "execution_mode",
            value,
        }),
    }
}

fn restart_policy_name(policy: RestartPolicy) -> &'static str {
    match policy {
        RestartPolicy::Never => "never",
        RestartPolicy::OnFailure => "on-failure",
        RestartPolicy::Always => "always",
    }
}

fn parse_restart_policy(value: String) -> StorageResult<RestartPolicy> {
    match value.as_str() {
        "never" => Ok(RestartPolicy::Never),
        "on-failure" => Ok(RestartPolicy::OnFailure),
        "always" => Ok(RestartPolicy::Always),
        _ => Err(StorageError::InvalidEnum {
            entity: "commands",
            field: "restart_policy",
            value,
        }),
    }
}
