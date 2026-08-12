use console_proto::{CommandId, ProjectId, Run, RunId, RunState, UtcTimestamp};
use rusqlite::{OptionalExtension, Row, TransactionBehavior, params};

use super::{Storage, StorageError, StorageResult};

#[derive(Clone)]
pub struct RunRepository {
    storage: Storage,
}

impl RunRepository {
    pub(crate) fn new(storage: Storage) -> Self {
        Self { storage }
    }

    /// Inserts a newly-created run without upsert semantics.
    ///
    /// The partial unique index on active states is the final guard for the
    /// one-active-run-per-command invariant.
    pub async fn insert(&self, run: Run) -> StorageResult<Run> {
        let stored = run.clone();
        self.storage
            .execute(move |connection| {
                connection.execute(
                    r#"
                    INSERT INTO runs(
                        id, command_id, pid, state, started_at, ended_at,
                        exit_code, termination_reason, restart_attempt
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                    "#,
                    params![
                        stored.id.0,
                        stored.command_id.0,
                        stored.pid.map(i64::from),
                        run_state_name(stored.state),
                        stored.started_at.0,
                        stored.ended_at.map(|value| value.0),
                        stored.exit_code,
                        stored.termination_reason,
                        i64::from(stored.restart_attempt),
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(run)
    }

    /// Stores a complete run snapshot. This remains available for migrations,
    /// reconciliation, and repository fixtures; live state transitions should
    /// use [`Self::compare_and_set`].
    pub async fn save(&self, run: Run) -> StorageResult<Run> {
        let stored = run.clone();
        self.storage
            .execute(move |connection| {
                connection.execute(
                    r#"
                    INSERT INTO runs(
                        id, command_id, pid, state, started_at, ended_at,
                        exit_code, termination_reason, restart_attempt
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
                    ON CONFLICT(id) DO UPDATE SET
                        pid = excluded.pid,
                        state = excluded.state,
                        ended_at = excluded.ended_at,
                        exit_code = excluded.exit_code,
                        termination_reason = excluded.termination_reason,
                        restart_attempt = excluded.restart_attempt
                    "#,
                    params![
                        stored.id.0,
                        stored.command_id.0,
                        stored.pid.map(i64::from),
                        run_state_name(stored.state),
                        stored.started_at.0,
                        stored.ended_at.map(|value| value.0),
                        stored.exit_code,
                        stored.termination_reason,
                        i64::from(stored.restart_attempt),
                    ],
                )?;
                Ok(())
            })
            .await?;
        Ok(run)
    }

    /// Replaces a run snapshot only when its current state matches one of the
    /// expected states. The returned boolean distinguishes a lost transition
    /// race from a successful write.
    pub async fn compare_and_set(
        &self,
        run: Run,
        expected_states: Vec<RunState>,
    ) -> StorageResult<bool> {
        if expected_states.is_empty() {
            return Err(StorageError::Invariant(
                "run compare-and-set requires at least one expected state".to_owned(),
            ));
        }
        let expected = expected_states
            .into_iter()
            .map(run_state_name)
            .map(|state| format!("'{state}'"))
            .collect::<Vec<_>>()
            .join(", ");
        self.storage
            .execute(move |connection| {
                let changed = connection.execute(
                    &format!(
                        r#"
                        UPDATE runs
                        SET pid = ?2,
                            state = ?3,
                            ended_at = ?4,
                            exit_code = ?5,
                            termination_reason = ?6,
                            restart_attempt = ?7
                        WHERE id = ?1 AND state IN ({expected})
                        "#
                    ),
                    params![
                        run.id.0,
                        run.pid.map(i64::from),
                        run_state_name(run.state),
                        run.ended_at.map(|value| value.0),
                        run.exit_code,
                        run.termination_reason,
                        i64::from(run.restart_attempt),
                    ],
                )?;
                Ok(changed == 1)
            })
            .await
    }

    pub async fn get(&self, run_id: &RunId) -> StorageResult<Option<Run>> {
        let run_id = run_id.0.clone();
        self.storage
            .execute(move |connection| {
                connection
                    .query_row(
                        &format!("{} WHERE id = ?1", RunRow::SELECT),
                        params![run_id],
                        RunRow::read,
                    )
                    .optional()?
                    .map(RunRow::into_run)
                    .transpose()
            })
            .await
    }

    pub async fn find_active_for_command(
        &self,
        command_id: &CommandId,
    ) -> StorageResult<Option<Run>> {
        let command_id = command_id.0.clone();
        self.storage
            .execute(move |connection| {
                connection
                    .query_row(
                        &format!(
                            "{} WHERE command_id = ?1 AND {} ORDER BY started_at DESC, id LIMIT 1",
                            RunRow::SELECT,
                            active_state_sql(None)
                        ),
                        params![command_id],
                        RunRow::read,
                    )
                    .optional()?
                    .map(RunRow::into_run)
                    .transpose()
            })
            .await
    }

    pub async fn list_for_command(&self, command_id: &CommandId) -> StorageResult<Vec<Run>> {
        let command_id = command_id.0.clone();
        self.storage
            .execute(move |connection| {
                let mut statement = connection.prepare(&format!(
                    "{} WHERE command_id = ?1 ORDER BY started_at DESC, id",
                    RunRow::SELECT
                ))?;
                let rows = statement
                    .query_map(params![command_id], RunRow::read)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows.into_iter().map(RunRow::into_run).collect()
            })
            .await
    }

    pub async fn list(
        &self,
        project_id: Option<&ProjectId>,
        command_id: Option<&CommandId>,
        active_only: bool,
        limit: u32,
    ) -> StorageResult<Vec<Run>> {
        let project_id = project_id.map(|value| value.0.clone());
        let command_id = command_id.map(|value| value.0.clone());
        self.storage
            .execute(move |connection| {
                let mut statement = connection.prepare(&format!(
                    r#"
                    {}
                    JOIN commands AS c ON c.id = r.command_id
                    WHERE (?1 IS NULL OR c.project_id = ?1)
                      AND (?2 IS NULL OR r.command_id = ?2)
                      AND (?3 = 0 OR {})
                    ORDER BY r.started_at DESC, r.id DESC
                    LIMIT ?4
                    "#,
                    RunRow::SELECT_JOINED,
                    active_state_sql(Some("r")),
                ))?;
                let rows = statement
                    .query_map(
                        params![project_id, command_id, active_only, i64::from(limit)],
                        RunRow::read,
                    )?
                    .collect::<Result<Vec<_>, _>>()?;
                rows.into_iter().map(RunRow::into_run).collect()
            })
            .await
    }

    pub async fn list_active(&self) -> StorageResult<Vec<Run>> {
        self.storage
            .execute(|connection| {
                let mut statement = connection.prepare(&format!(
                    "{} WHERE {} ORDER BY started_at, id",
                    RunRow::SELECT,
                    active_state_sql(None)
                ))?;
                let rows = statement
                    .query_map([], RunRow::read)?
                    .collect::<Result<Vec<_>, _>>()?;
                rows.into_iter().map(RunRow::into_run).collect()
            })
            .await
    }

    /// Marks every active snapshot as failed before accepting new process
    /// operations after a daemon restart.
    pub async fn reconcile_active(
        &self,
        ended_at: UtcTimestamp,
        reason: String,
    ) -> StorageResult<Vec<Run>> {
        self.storage
            .execute(move |connection| {
                let transaction =
                    connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let rows = {
                    let mut statement = transaction.prepare(&format!(
                        "{} WHERE {} ORDER BY started_at, id",
                        RunRow::SELECT,
                        active_state_sql(None)
                    ))?;
                    statement
                        .query_map([], RunRow::read)?
                        .collect::<Result<Vec<_>, _>>()?
                };
                let mut runs = rows
                    .into_iter()
                    .map(RunRow::into_run)
                    .collect::<StorageResult<Vec<_>>>()?;
                transaction.execute(
                    &format!(
                        r#"
                        UPDATE runs
                        SET pid = NULL,
                            state = 'failed',
                            ended_at = ?1,
                            exit_code = NULL,
                            termination_reason = ?2
                        WHERE {}
                        "#,
                        active_state_sql(None)
                    ),
                    params![ended_at.0, reason],
                )?;
                for run in &mut runs {
                    run.pid = None;
                    run.state = RunState::Failed;
                    run.ended_at = Some(ended_at.clone());
                    run.exit_code = None;
                    run.termination_reason = Some(reason.clone());
                }
                transaction.commit()?;
                Ok(runs)
            })
            .await
    }

    /// Deletes finished runs beyond the newest `keep` rows of each command.
    ///
    /// Active rows are never deleted and still occupy their recency slot, so a
    /// command's visible history never exceeds `keep`. Returns the removed
    /// pairs so the caller can reclaim the matching log directories.
    pub async fn prune_finished(&self, keep: u32) -> StorageResult<Vec<(CommandId, RunId)>> {
        self.storage
            .execute(move |connection| {
                let transaction =
                    connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let doomed = {
                    let mut statement = transaction.prepare(
                        r#"
                        SELECT command_id, id FROM (
                            SELECT command_id, id, state,
                                   ROW_NUMBER() OVER (
                                       PARTITION BY command_id
                                       ORDER BY started_at DESC, id DESC
                                   ) AS recency
                            FROM runs
                        )
                        WHERE recency > ?1 AND state IN ('exited', 'failed')
                        "#,
                    )?;
                    statement
                        .query_map(params![i64::from(keep)], |row| {
                            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                        })?
                        .collect::<Result<Vec<_>, _>>()?
                };
                for (_, run_id) in &doomed {
                    transaction.execute("DELETE FROM runs WHERE id = ?1", params![run_id])?;
                }
                transaction.commit()?;
                Ok(doomed
                    .into_iter()
                    .map(|(command_id, run_id)| (command_id.into(), run_id.into()))
                    .collect())
            })
            .await
    }
}

fn active_state_sql(alias: Option<&str>) -> String {
    let prefix = alias.map_or_else(String::new, |alias| format!("{alias}."));
    format!("{prefix}state IN ('starting', 'running', 'stopping', 'restarting')")
}

struct RunRow {
    id: String,
    command_id: String,
    pid: Option<i64>,
    state: String,
    started_at: String,
    ended_at: Option<String>,
    exit_code: Option<i32>,
    termination_reason: Option<String>,
    restart_attempt: i64,
}

impl RunRow {
    const SELECT: &'static str = r#"
        SELECT id, command_id, pid, state, started_at, ended_at,
               exit_code, termination_reason, restart_attempt
        FROM runs
    "#;
    const SELECT_JOINED: &'static str = r#"
        SELECT r.id, r.command_id, r.pid, r.state, r.started_at, r.ended_at,
               r.exit_code, r.termination_reason, r.restart_attempt
        FROM runs AS r
    "#;

    fn read(row: &Row<'_>) -> rusqlite::Result<Self> {
        Ok(Self {
            id: row.get(0)?,
            command_id: row.get(1)?,
            pid: row.get(2)?,
            state: row.get(3)?,
            started_at: row.get(4)?,
            ended_at: row.get(5)?,
            exit_code: row.get(6)?,
            termination_reason: row.get(7)?,
            restart_attempt: row.get(8)?,
        })
    }

    fn into_run(self) -> StorageResult<Run> {
        Ok(Run {
            id: self.id.into(),
            command_id: self.command_id.into(),
            pid: self
                .pid
                .map(u32::try_from)
                .transpose()
                .map_err(|_| StorageError::Invariant("runs.pid is outside u32".to_owned()))?,
            state: parse_run_state(self.state)?,
            started_at: self.started_at.into(),
            ended_at: self.ended_at.map(Into::into),
            exit_code: self.exit_code,
            termination_reason: self.termination_reason,
            restart_attempt: self.restart_attempt.try_into().map_err(|_| {
                StorageError::Invariant("runs.restart_attempt is outside u32".to_owned())
            })?,
        })
    }
}

fn run_state_name(state: RunState) -> &'static str {
    match state {
        RunState::Starting => "starting",
        RunState::Running => "running",
        RunState::Stopping => "stopping",
        RunState::Exited => "exited",
        RunState::Failed => "failed",
        RunState::Restarting => "restarting",
    }
}

fn parse_run_state(value: String) -> StorageResult<RunState> {
    match value.as_str() {
        "starting" => Ok(RunState::Starting),
        "running" => Ok(RunState::Running),
        "stopping" => Ok(RunState::Stopping),
        "exited" => Ok(RunState::Exited),
        "failed" => Ok(RunState::Failed),
        "restarting" => Ok(RunState::Restarting),
        _ => Err(StorageError::InvalidEnum {
            entity: "runs",
            field: "state",
            value,
        }),
    }
}
