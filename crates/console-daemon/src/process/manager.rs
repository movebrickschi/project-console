//! Run state machine, keyed command serialization, and process actors.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    io,
    process::ExitStatus,
    sync::{
        Arc, Mutex as StdMutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use console_proto::{
    Command, CommandId, DEFAULT_MAX_RUNS_PER_COMMAND, DomainEvent, LogStream, Project, ProjectId,
    RestartPolicy, Run, RunId, RunState,
};
use thiserror::Error;
use tokio::{
    sync::{Mutex, mpsc, oneshot},
    task::{JoinHandle, JoinSet},
    time::{Instant, sleep, timeout},
};
use tracing::{error, warn};
use uuid::Uuid;

use super::spawn::{Escalation, SpawnedProcess, TerminationOutcome};
use crate::{
    CommandRepository, ProjectRepository, RunRepository, SettingsRepository, StorageError,
    clock::utc_now,
    events::DomainEventBus,
    logs::{LogManager, LogSession},
    services::MutationLock,
};

const MAX_LIST_LIMIT: u32 = 1_000;
const ACTOR_CHANNEL_CAPACITY: usize = 8;
/// How often an actor asks whether its process has exited.
///
/// This is a wakeup per running service for as long as it runs, on a daemon
/// meant to stay up all day: at 25ms it cost measurable idle CPU per service
/// while buying nothing a person can perceive. The only thing it delays is how
/// soon a finished run is reported, and 100ms is below the threshold where a
/// badge update reads as anything but immediate.
const ACTOR_POLL_INTERVAL: Duration = Duration::from_millis(100);
const CONTROL_REPLY_MARGIN: Duration = Duration::from_secs(15);
const SHUTDOWN_PROCESS_GRACE: Duration = Duration::from_secs(5);
const SHUTDOWN_TOTAL_TIMEOUT: Duration = Duration::from_secs(30);
const SHUTDOWN_RECONCILE_RESERVE: Duration = Duration::from_secs(2);
const LOG_SESSION_CLOSE_TIMEOUT: Duration = Duration::from_secs(2);
const RESTART_BACKOFF_MAX: Duration = Duration::from_secs(30);

const RESTART_BACKOFF_BASE: Duration = Duration::from_millis(250);
const RESTART_STABLE_WINDOW: Duration = Duration::from_secs(30);
const RESTART_RATE_WINDOW: Duration = Duration::from_secs(60);
const MAX_RESTARTS_IN_WINDOW: usize = 5;

pub(crate) type ProcessManagerResult<T> = Result<T, ProcessManagerError>;

#[derive(Debug, Error)]
pub(crate) enum ProcessManagerError {
    #[error("invalid {field}: {message}")]
    Validation {
        field: &'static str,
        message: String,
    },
    #[error("{entity} {id} was not found")]
    NotFound { entity: &'static str, id: String },
    #[error("process lifecycle conflict: {0}")]
    Conflict(String),
    #[error("process {operation} failed: {message}")]
    Process {
        operation: &'static str,
        message: String,
    },
    #[error(transparent)]
    Storage(#[from] StorageError),
    #[error("internal process operation failed: {0}")]
    Internal(String),
}

#[derive(Clone)]
pub(crate) struct ProcessManager {
    inner: Arc<ProcessManagerInner>,
}

struct ProcessManagerInner {
    runs: RunRepository,
    commands: CommandRepository,
    projects: ProjectRepository,
    settings: SettingsRepository,
    events: DomainEventBus,
    logs: LogManager,
    mutations: MutationLock,
    actors: Mutex<HashMap<CommandId, ActorHandle>>,
    command_locks: Mutex<HashMap<CommandId, Weak<Mutex<()>>>>,
    shutting_down: AtomicBool,
}

#[derive(Clone)]
struct ActorHandle {
    run_id: RunId,
    sender: mpsc::Sender<ActorControl>,
    task: Arc<StdMutex<Option<JoinHandle<()>>>>,
}

type ActorReply = oneshot::Sender<ProcessManagerResult<Run>>;

enum ActorControl {
    Stop {
        force: bool,
        shutdown: bool,
        graceful_timeout: Duration,
        reply: ActorReply,
    },
    Restart {
        graceful_timeout: Duration,
        reply: ActorReply,
    },
}

#[derive(Clone, Copy)]
enum RespawnFailureMode {
    Terminal,
    Retry,
}

struct RestartTracker {
    spawned_at: Instant,
    restart_times: VecDeque<Instant>,
}

impl RestartTracker {
    fn new() -> Self {
        Self {
            spawned_at: Instant::now(),
            restart_times: VecDeque::new(),
        }
    }

    fn reset_spawned_at(&mut self) {
        self.spawned_at = Instant::now();
    }
}

impl ProcessManager {
    pub(crate) fn new(
        runs: RunRepository,
        commands: CommandRepository,
        projects: ProjectRepository,
        settings: SettingsRepository,
        events: DomainEventBus,
        logs: LogManager,
        mutations: MutationLock,
    ) -> Self {
        Self {
            inner: Arc::new(ProcessManagerInner {
                runs,
                commands,
                projects,
                settings,
                events,
                logs,
                mutations,
                actors: Mutex::new(HashMap::new()),
                command_locks: Mutex::new(HashMap::new()),
                shutting_down: AtomicBool::new(false),
            }),
        }
    }

    /// Reconciles snapshots that cannot still be owned by this daemon instance.
    /// Runs before IPC is published so no client ever sees a stale active row.
    pub(crate) async fn initialize(&self) -> ProcessManagerResult<()> {
        let reconciled = self
            .inner
            .runs
            .reconcile_active(
                utc_now(),
                "daemon restarted before the active process could be reconciled".to_owned(),
            )
            .await?;
        for run in reconciled {
            self.publish(run);
        }

        self.prune_run_history().await;
        Ok(())
    }

    /// Starts every autostart command on a background task.
    ///
    /// Called once IPC is published: a command whose binary is missing retries
    /// its spawn with backoff for close to eight seconds, and the GUI's
    /// discovery of the daemon must not wait behind that.
    pub(crate) fn spawn_autostarts(&self) -> JoinHandle<()> {
        let manager = self.clone();
        tokio::spawn(async move {
            let commands = match manager.inner.commands.list_autostart().await {
                Ok(commands) => commands,
                Err(error) => {
                    warn!(%error, "listing autostart commands failed");
                    return;
                }
            };
            let mut autostarts = JoinSet::new();
            for command in commands {
                let manager = manager.clone();
                autostarts.spawn(async move {
                    manager.start_autostart(command).await;
                });
            }
            while let Some(result) = autostarts.join_next().await {
                if let Err(error) = result {
                    warn!(%error, "autostart supervisor task failed");
                }
            }
        })
    }

    async fn start_autostart(&self, command: Command) {
        let retry_spawn = command.restart_policy != RestartPolicy::Never;
        let mut retry_attempt = 0_u32;
        loop {
            match self.start(command.id.clone()).await {
                Ok(_) => return,
                Err(error) => {
                    let spawn_failed = matches!(
                        &error,
                        ProcessManagerError::Process {
                            operation: "spawn",
                            ..
                        }
                    );
                    if !retry_spawn
                        || !spawn_failed
                        || usize::try_from(retry_attempt).unwrap_or(usize::MAX)
                            >= MAX_RESTARTS_IN_WINDOW
                    {
                        warn!(command_id = %command.id, %error, "autostart command failed");
                        return;
                    }
                    retry_attempt += 1;
                    warn!(
                        command_id = %command.id,
                        retry_attempt,
                        %error,
                        "autostart spawn failed; retrying with backoff"
                    );
                    sleep(restart_delay(retry_attempt)).await;
                }
            }
        }
    }

    pub(crate) async fn list(
        &self,
        project_id: Option<&ProjectId>,
        command_id: Option<&CommandId>,
        active_only: bool,
        limit: u32,
    ) -> ProcessManagerResult<Vec<Run>> {
        if limit == 0 || limit > MAX_LIST_LIMIT {
            return Err(ProcessManagerError::Validation {
                field: "limit",
                message: format!("must be between 1 and {MAX_LIST_LIMIT}"),
            });
        }
        if let Some(project_id) = project_id {
            self.require_project(project_id).await?;
        }
        if let Some(command_id) = command_id {
            let command = self.require_command(command_id).await?;
            if project_id.is_some_and(|project_id| command.project_id != *project_id) {
                return Err(ProcessManagerError::Validation {
                    field: "commandId",
                    message: "command does not belong to the selected project".to_owned(),
                });
            }
        }
        Ok(self
            .inner
            .runs
            .list(project_id, command_id, active_only, limit)
            .await?)
    }

    pub(crate) async fn get(&self, run_id: &RunId) -> ProcessManagerResult<Run> {
        self.inner
            .runs
            .get(run_id)
            .await?
            .ok_or_else(|| run_not_found(run_id.clone()))
    }

    pub(crate) async fn start(&self, command_id: CommandId) -> ProcessManagerResult<Run> {
        let command_lock = self.command_lock(&command_id).await;
        let _operation = command_lock.lock().await;
        self.start_locked(command_id).await
    }

    pub(crate) async fn stop(&self, run_id: RunId, force: bool) -> ProcessManagerResult<Run> {
        let snapshot = self.get(&run_id).await?;
        let command_lock = self.command_lock(&snapshot.command_id).await;
        let _operation = command_lock.lock().await;
        let current = self.get(&run_id).await?;
        if !current.state.is_active() {
            return Ok(current);
        }
        let command = self.require_command(&current.command_id).await?;
        let graceful_timeout = Duration::from_millis(u64::from(command.stop_timeout_ms));
        let handle = self.actor_for_run(&current).await?;
        let (reply, receiver) = oneshot::channel();
        if handle
            .sender
            .send(ActorControl::Stop {
                force,
                shutdown: false,
                graceful_timeout,
                reply,
            })
            .await
            .is_err()
        {
            let current = self.get(&run_id).await?;
            return if current.state.is_active() {
                Err(ProcessManagerError::Internal(
                    "run actor stopped unexpectedly".to_owned(),
                ))
            } else {
                Ok(current)
            };
        }
        self.await_actor_reply(
            receiver,
            &run_id,
            if force {
                CONTROL_REPLY_MARGIN
            } else {
                graceful_timeout + CONTROL_REPLY_MARGIN
            },
        )
        .await
    }

    pub(crate) async fn restart(&self, command_id: CommandId) -> ProcessManagerResult<Run> {
        let command_lock = self.command_lock(&command_id).await;
        let _operation = command_lock.lock().await;
        if self.inner.shutting_down.load(Ordering::Acquire) {
            return Err(ProcessManagerError::Conflict(
                "daemon is shutting down and cannot restart processes".to_owned(),
            ));
        }
        let Some(handle) = self.inner.actors.lock().await.get(&command_id).cloned() else {
            return self.start_locked(command_id).await;
        };

        let run_id = handle.run_id.clone();
        let command = self.require_command(&command_id).await?;
        let graceful_timeout = Duration::from_millis(u64::from(command.stop_timeout_ms));
        let (reply, receiver) = oneshot::channel();
        if handle
            .sender
            .send(ActorControl::Restart {
                graceful_timeout,
                reply,
            })
            .await
            .is_err()
        {
            self.remove_actor(&command_id, &run_id).await;
            return self.restart_after_actor_exit(command_id, &run_id).await;
        }

        let wait = graceful_timeout + CONTROL_REPLY_MARGIN;
        match timeout(wait, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => {
                self.remove_actor(&command_id, &run_id).await;
                self.restart_after_actor_exit(command_id, &run_id).await
            }
            Err(_) => Err(ProcessManagerError::Process {
                operation: "restart",
                message: "run actor did not respond before the operation timeout".to_owned(),
            }),
        }
    }

    pub(crate) fn begin_shutdown(&self) {
        self.inner.shutting_down.store(true, Ordering::Release);
    }

    /// Reconciles active rows that are not backed by an actor. Calling
    /// `list_active` also acts as a storage-worker barrier after cancelled RPCs.
    pub(crate) async fn reconcile_ownerless(&self) -> ProcessManagerResult<()> {
        let owned = self
            .inner
            .actors
            .lock()
            .await
            .values()
            .map(|handle| handle.run_id.clone())
            .collect::<HashSet<_>>();
        let active = self.inner.runs.list_active().await?;
        for mut run in active {
            if owned.contains(&run.id) {
                continue;
            }
            let expected = run.state;
            run.pid = None;
            run.state = RunState::Failed;
            run.ended_at = Some(utc_now());
            run.exit_code = None;
            run.termination_reason =
                Some("run lost its process actor during daemon shutdown".to_owned());
            if self
                .inner
                .runs
                .compare_and_set(run.clone(), vec![expected])
                .await?
            {
                self.publish(run);
            }
        }
        Ok(())
    }

    /// Stops every actor concurrently. Shutdown uses a bounded grace period even
    /// when a command has a much larger interactive stop timeout.
    pub(crate) async fn shutdown(&self, force: bool) {
        self.begin_shutdown();
        let started = Instant::now();
        let deadline = started + SHUTDOWN_TOTAL_TIMEOUT;
        let actor_deadline =
            started + SHUTDOWN_TOTAL_TIMEOUT.saturating_sub(SHUTDOWN_RECONCILE_RESERVE);
        let handles = match tokio::time::timeout_at(actor_deadline, self.inner.actors.lock()).await
        {
            Ok(mut actors) => actors.drain().collect::<Vec<_>>(),
            Err(_) => {
                error!(
                    "managed process shutdown could not acquire the actor registry before the deadline"
                );
                return;
            }
        };
        let mut receivers = Vec::with_capacity(handles.len());
        let mut tasks = Vec::with_capacity(handles.len());
        let mut timed_out = false;
        for (command_id, handle) in handles {
            tasks.push(handle.task.clone());
            let configured_grace =
                match tokio::time::timeout_at(actor_deadline, self.inner.commands.get(&command_id))
                    .await
                {
                    Ok(Ok(Some(command))) => {
                        Duration::from_millis(u64::from(command.stop_timeout_ms))
                    }
                    Ok(Ok(None) | Err(_)) => SHUTDOWN_PROCESS_GRACE,
                    Err(_) => {
                        timed_out = true;
                        SHUTDOWN_PROCESS_GRACE
                    }
                };
            let graceful_timeout = configured_grace.min(SHUTDOWN_PROCESS_GRACE);
            let (reply, receiver) = oneshot::channel();
            let control = ActorControl::Stop {
                force,
                shutdown: true,
                graceful_timeout,
                reply,
            };
            match tokio::time::timeout_at(actor_deadline, handle.sender.send(control)).await {
                Ok(Ok(())) => receivers.push(receiver),
                Ok(Err(_)) => {}
                Err(_) => timed_out = true,
            }
        }

        for receiver in receivers {
            match tokio::time::timeout_at(actor_deadline, receiver).await {
                Ok(Ok(_) | Err(_)) => {}
                Err(_) => {
                    timed_out = true;
                    break;
                }
            }
        }

        let mut joins = tasks.into_iter().filter_map(|task| {
            task.lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
        });
        let mut unfinished = Vec::new();
        while let Some(mut join) = joins.next() {
            match tokio::time::timeout_at(actor_deadline, &mut join).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => warn!(%error, "managed process actor failed during shutdown"),
                Err(_) => {
                    timed_out = true;
                    unfinished.push(join);
                    unfinished.extend(joins);
                    break;
                }
            }
        }

        if !unfinished.is_empty() {
            for join in &unfinished {
                join.abort();
            }
            if tokio::time::timeout_at(deadline, async {
                for join in unfinished {
                    let _ = join.await;
                }
            })
            .await
            .is_err()
            {
                timed_out = true;
            }
        }

        match tokio::time::timeout_at(deadline, self.reconcile_ownerless()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                error!(%error, "failed to reconcile runs after process shutdown");
            }
            Err(_) => {
                timed_out = true;
                error!("ownerless run reconciliation exceeded the shutdown deadline");
            }
        }
        if timed_out {
            error!(
                "managed process shutdown reached the global timeout; unfinished actors were aborted"
            );
        }
    }

    async fn restart_after_actor_exit(
        &self,
        command_id: CommandId,
        previous_run_id: &RunId,
    ) -> ProcessManagerResult<Run> {
        let previous = self.get(previous_run_id).await?;
        if previous.state.is_active() {
            return Err(ProcessManagerError::Conflict(
                "active run is no longer owned by its process actor".to_owned(),
            ));
        }
        self.start_locked(command_id).await
    }

    async fn start_locked(&self, command_id: CommandId) -> ProcessManagerResult<Run> {
        if self.inner.shutting_down.load(Ordering::Acquire) {
            return Err(ProcessManagerError::Conflict(
                "daemon is shutting down and cannot start new processes".to_owned(),
            ));
        }

        let (command, project, run) = {
            let _mutation = self.inner.mutations.lock().await;
            if self.inner.shutting_down.load(Ordering::Acquire) {
                return Err(ProcessManagerError::Conflict(
                    "daemon is shutting down and cannot start new processes".to_owned(),
                ));
            }
            let command = self.require_command(&command_id).await?;
            let project = self.require_project(&command.project_id).await?;
            if project.archived {
                return Err(ProcessManagerError::Conflict(
                    "commands in archived projects cannot be started".to_owned(),
                ));
            }
            if self
                .inner
                .runs
                .find_active_for_command(&command_id)
                .await?
                .is_some()
            {
                return Err(ProcessManagerError::Conflict(
                    "command already has an active run".to_owned(),
                ));
            }
            let run = Run {
                id: RunId::new(Uuid::new_v4().to_string()),
                command_id: command_id.clone(),
                pid: None,
                state: RunState::Starting,
                started_at: utc_now(),
                ended_at: None,
                exit_code: None,
                termination_reason: None,
                restart_attempt: 0,
            };
            let run = self
                .inner
                .runs
                .insert(run)
                .await
                .map_err(map_start_insert_error)?;
            self.publish(run.clone());
            (command, project, run)
        };

        let run_id = run.id.clone();
        let log_session = self
            .inner
            .logs
            .open_run(run.command_id.clone(), run_id.clone());
        let (sender, receiver) = mpsc::channel(ACTOR_CHANNEL_CAPACITY);
        let (start_reply, start_receiver) = oneshot::channel();
        let task = Arc::new(StdMutex::new(None));
        self.inner.actors.lock().await.insert(
            command_id,
            ActorHandle {
                run_id: run_id.clone(),
                sender,
                task: task.clone(),
            },
        );
        let manager = self.clone();
        let join = tokio::spawn(async move {
            manager
                .run_starting_actor(command, project, run, log_session, receiver, start_reply)
                .await;
        });
        *task
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(join);

        match start_receiver.await {
            Ok(result) => result,
            Err(_) => {
                let current = self.get(&run_id).await?;
                Err(if current.state.is_active() {
                    ProcessManagerError::Internal(
                        "run actor ended before reporting process startup".to_owned(),
                    )
                } else {
                    ProcessManagerError::Process {
                        operation: "spawn",
                        message: current
                            .termination_reason
                            .unwrap_or_else(|| "process startup failed".to_owned()),
                    }
                })
            }
        }
    }

    async fn run_starting_actor(
        &self,
        command: Command,
        project: Project,
        run: Run,
        log_session: LogSession,
        receiver: mpsc::Receiver<ActorControl>,
        start_reply: oneshot::Sender<ProcessManagerResult<Run>>,
    ) {
        self.run_starting_actor_inner(command, project, run, receiver, start_reply)
            .await;
        match timeout(LOG_SESSION_CLOSE_TIMEOUT, log_session.close()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                warn!(run_id = %log_session.run_id(), %error, "failed to close run log session");
            }
            Err(_) => {
                warn!(run_id = %log_session.run_id(), "run log session close exceeded its timeout");
            }
        }
    }

    async fn run_starting_actor_inner(
        &self,
        command: Command,
        project: Project,
        mut run: Run,
        receiver: mpsc::Receiver<ActorControl>,
        start_reply: oneshot::Sender<ProcessManagerResult<Run>>,
    ) {
        let run_id = run.id.clone();
        let command_id = run.command_id.clone();
        let mut process = match self.spawn_guarded(&command, &project, &run.id) {
            Ok(Some(process)) => process,
            Ok(None) => {
                let result = self
                    .finish_shutdown_suppression(&mut run, true, None, "process start")
                    .await;
                match result {
                    Ok(()) => {
                        let _ = start_reply.send(Err(ProcessManagerError::Conflict(
                            "daemon is shutting down and cannot start new processes".to_owned(),
                        )));
                    }
                    Err(error) => {
                        let message = error.to_string();
                        let _ = start_reply.send(Err(error));
                        self.persist_actor_failure(&mut run, message, None).await;
                    }
                }
                self.remove_actor(&command_id, &run_id).await;
                return;
            }
            Err(source) => {
                match self.finish_spawn_failure(&mut run, &source).await {
                    Ok(()) => {
                        let _ = start_reply.send(Err(process_error("spawn", source)));
                    }
                    Err(error) => {
                        let message = error.to_string();
                        let _ = start_reply.send(Err(error));
                        self.persist_actor_failure(&mut run, message, None).await;
                    }
                }
                self.remove_actor(&command_id, &run_id).await;
                return;
            }
        };
        if self.inner.shutting_down.load(Ordering::Acquire) {
            match process.terminate(Duration::ZERO, true).await {
                Ok(outcome) => {
                    run.exit_code = outcome.status.code();
                    match self
                        .finish_shutdown_suppression(
                            &mut run,
                            true,
                            outcome.status.code(),
                            "process start",
                        )
                        .await
                    {
                        Ok(()) => {
                            let _ = start_reply.send(Err(ProcessManagerError::Conflict(
                                "daemon is shutting down and cannot start new processes".to_owned(),
                            )));
                        }
                        Err(error) => {
                            let message = error.to_string();
                            let _ = start_reply.send(Err(error));
                            self.persist_actor_failure(&mut run, message, None).await;
                        }
                    }
                }
                Err(error) => {
                    let message = error.to_string();
                    let _ = start_reply.send(Err(ProcessManagerError::Process {
                        operation: "shutdown cleanup",
                        message: message.clone(),
                    }));
                    self.contain_actor_failure(
                        &mut run,
                        &mut process,
                        ProcessManagerError::Process {
                            operation: "shutdown cleanup",
                            message,
                        },
                    )
                    .await;
                }
            }
            self.remove_actor(&command_id, &run_id).await;
            return;
        }
        let Some(pid) = process.id() else {
            let message = "spawned process did not expose a process id".to_owned();
            let _ = start_reply.send(Err(ProcessManagerError::Process {
                operation: "spawn",
                message: message.clone(),
            }));
            self.contain_actor_failure(
                &mut run,
                &mut process,
                ProcessManagerError::Process {
                    operation: "spawn",
                    message,
                },
            )
            .await;
            self.remove_actor(&command_id, &run_id).await;
            return;
        };
        if let Err(error) = self
            .transition(&mut run, |next| {
                next.pid = Some(pid);
                next.state = RunState::Running;
                next.exit_code = None;
                next.termination_reason = None;
            })
            .await
        {
            let message = error.to_string();
            let _ = start_reply.send(Err(ProcessManagerError::Internal(message)));
            self.contain_actor_failure(&mut run, &mut process, error)
                .await;
            self.remove_actor(&command_id, &run_id).await;
            return;
        }

        let _ = start_reply.send(Ok(run.clone()));
        self.run_actor(command, run, &mut process, receiver).await;
    }

    async fn run_actor(
        &self,
        mut command: Command,
        mut run: Run,
        process: &mut SpawnedProcess,
        mut receiver: mpsc::Receiver<ActorControl>,
    ) {
        let run_id = run.id.clone();
        let command_id = run.command_id.clone();
        let result = self
            .actor_loop(&mut command, &mut run, process, &mut receiver)
            .await;
        if let Err(error) = result {
            error!(%run_id, %command_id, %error, "run actor failed");
            self.contain_actor_failure(&mut run, process, error).await;
        }
        self.remove_actor(&command_id, &run_id).await;
    }

    async fn contain_actor_failure(
        &self,
        run: &mut Run,
        process: &mut SpawnedProcess,
        actor_error: ProcessManagerError,
    ) {
        if !run.state.is_active() {
            return;
        }
        let actor_message = actor_error.to_string();
        let exit_code = if process.is_reaped() {
            // The wrapper only clears its child after the Job/process-group wait
            // confirms completion, so no additional containment is needed.
            run.exit_code
        } else {
            let mut termination_reported = false;
            let outcome = loop {
                match process.terminate(Duration::ZERO, true).await {
                    Ok(outcome) => break outcome,
                    Err(termination_error) => {
                        if !termination_reported {
                            let message = termination_error.to_string();
                            if let Err(persist_error) = self
                                .transition(run, |next| {
                                    next.termination_reason = Some(format!(
                                        "process manager failed ({actor_message}); process-tree termination is pending: {message}"
                                    ));
                                })
                                .await
                            {
                                error!(run_id = %run.id, %persist_error, "failed to persist pending actor cleanup");
                            }
                            termination_reported = true;
                        }
                        sleep(Duration::from_millis(250)).await;
                    }
                }
            };
            outcome.status.code()
        };

        self.persist_actor_failure(run, actor_message, exit_code)
            .await;
    }

    async fn persist_actor_failure(
        &self,
        run: &mut Run,
        actor_message: String,
        exit_code: Option<i32>,
    ) {
        let reason = format!("process manager failed after process-tree cleanup: {actor_message}");
        loop {
            if !run.state.is_active() {
                return;
            }
            match self
                .transition(run, |next| {
                    next.pid = None;
                    next.state = RunState::Failed;
                    next.ended_at = Some(utc_now());
                    next.exit_code = exit_code;
                    next.termination_reason = Some(reason.clone());
                })
                .await
            {
                Ok(()) => return,
                Err(persist_error) => {
                    error!(run_id = %run.id, %persist_error, "failed to persist contained actor failure");
                    if let Ok(Some(current)) = self.inner.runs.get(&run.id).await {
                        *run = current;
                        if !run.state.is_active() {
                            return;
                        }
                    }
                    sleep(Duration::from_millis(250)).await;
                }
            }
        }
    }

    async fn actor_loop(
        &self,
        command: &mut Command,
        run: &mut Run,
        process: &mut SpawnedProcess,
        receiver: &mut mpsc::Receiver<ActorControl>,
    ) -> ProcessManagerResult<()> {
        let mut restart_tracker = RestartTracker::new();
        loop {
            tokio::select! {
                control = receiver.recv() => {
                    let Some(control) = control else {
                        let _ = self
                            .stop_actor(
                                run,
                                process,
                                true,
                                true,
                                Duration::ZERO,
                                None,
                            )
                            .await?;
                        return Ok(());
                    };
                    match control {
                        ActorControl::Stop {
                            force,
                            shutdown,
                            graceful_timeout,
                            reply,
                        } => {
                            if self
                                .stop_actor(
                                    run,
                                    process,
                                    force,
                                    shutdown,
                                    graceful_timeout,
                                    Some(reply),
                                )
                                .await?
                            {
                                return Ok(());
                            }
                        }
                        ActorControl::Restart {
                            graceful_timeout,
                            reply,
                        } => {
                            restart_tracker.restart_times.clear();
                            if !self
                                .explicit_restart(command, run, process, graceful_timeout, reply)
                                .await?
                            {
                                return Ok(());
                            }
                            restart_tracker.reset_spawned_at();
                        }
                    }
                }
                () = sleep(ACTOR_POLL_INTERVAL) => {
                    if run.state == RunState::Stopping {
                        match process.terminate(Duration::ZERO, true).await {
                            Ok(outcome) => {
                                run.exit_code = outcome.status.code();
                                self.finish_delayed_stop(run, outcome.status).await?;
                                return Ok(());
                            }
                            Err(_) => {
                                sleep(Duration::from_millis(250)).await;
                                continue;
                            }
                        }
                    }
                    if run.state == RunState::Restarting {
                        match process.terminate(Duration::ZERO, true).await {
                            Ok(outcome) => {
                                run.exit_code = outcome.status.code();
                                run.restart_attempt = run.restart_attempt.checked_add(1).ok_or_else(|| {
                                    ProcessManagerError::Internal("run restart attempt overflow".to_owned())
                                })?;
                                if !self
                                    .respawn(
                                        command,
                                        run,
                                        process,
                                        RespawnFailureMode::Terminal,
                                        false,
                                    )
                                    .await?
                                {
                                    return Ok(());
                                }
                                restart_tracker.reset_spawned_at();
                                continue;
                            }
                            Err(_) => {
                                sleep(Duration::from_millis(250)).await;
                                continue;
                            }
                        }
                    }

                    let Some(status) = process.try_reap().await.map_err(|error| process_error("wait", error))? else {
                        continue;
                    };
                    // Preserve the confirmed root status in memory before any
                    // subsequent repository lookup can fail and enter containment.
                    run.exit_code = status.code();
                    if !self
                        .handle_natural_exit(
                            command,
                            run,
                            process,
                            status,
                            &mut restart_tracker,
                            receiver,
                        )
                        .await?
                    {
                        return Ok(());
                    }
                    restart_tracker.reset_spawned_at();
                }
            }
        }
    }

    async fn stop_actor(
        &self,
        run: &mut Run,
        process: &mut SpawnedProcess,
        force: bool,
        shutdown: bool,
        graceful_timeout: Duration,
        reply: Option<ActorReply>,
    ) -> ProcessManagerResult<bool> {
        self.transition(run, |next| {
            next.state = RunState::Stopping;
            next.termination_reason = Some(if shutdown {
                "daemon shutdown requested".to_owned()
            } else {
                "stop requested".to_owned()
            });
        })
        .await?;
        let mut control_error = None;
        let finished = match process.terminate(graceful_timeout, force).await {
            Ok(outcome) => {
                run.exit_code = outcome.status.code();
                self.finish_manual_stop(run, outcome, shutdown).await?;
                true
            }
            Err(error) => {
                let message = error.to_string();
                let persisted_message = message.clone();
                self.transition(run, |next| {
                    next.state = RunState::Stopping;
                    next.termination_reason = Some(format!(
                        "process-tree termination is still pending after an error: {persisted_message}"
                    ));
                })
                .await?;
                control_error = Some(message);
                false
            }
        };
        if let Some(reply) = reply {
            let result = match control_error {
                Some(message) => Err(ProcessManagerError::Process {
                    operation: "stop",
                    message,
                }),
                None => Ok(run.clone()),
            };
            let _ = reply.send(result);
        }
        Ok(finished)
    }

    async fn finish_manual_stop(
        &self,
        run: &mut Run,
        outcome: TerminationOutcome,
        shutdown: bool,
    ) -> ProcessManagerResult<()> {
        self.transition(run, |next| {
            next.pid = None;
            next.state = RunState::Exited;
            next.ended_at = Some(utc_now());
            next.exit_code = outcome.status.code();
            next.termination_reason = Some(
                match (outcome.escalation, shutdown) {
                    (Some(Escalation::Requested), true) => {
                        "process tree force-stopped during daemon shutdown"
                    }
                    (Some(Escalation::Requested), false) => "process tree force-stopped by request",
                    (Some(Escalation::TimedOut), _) => {
                        "graceful stop timed out; process tree was force-stopped"
                    }
                    (Some(Escalation::Undeliverable), _) => {
                        "this process cannot be asked to stop on its own; \
                         the process tree was force-stopped"
                    }
                    (None, true) => "process stopped during daemon shutdown",
                    (None, false) => "process stopped by request",
                }
                .to_owned(),
            );
        })
        .await
    }

    async fn finish_delayed_stop(
        &self,
        run: &mut Run,
        status: ExitStatus,
    ) -> ProcessManagerResult<()> {
        self.transition(run, |next| {
            next.pid = None;
            next.state = RunState::Exited;
            next.ended_at = Some(utc_now());
            next.exit_code = status.code();
            next.termination_reason =
                Some("process-tree termination was confirmed after a retry".to_owned());
        })
        .await
    }

    async fn explicit_restart(
        &self,
        command: &mut Command,
        run: &mut Run,
        process: &mut SpawnedProcess,
        graceful_timeout: Duration,
        reply: ActorReply,
    ) -> ProcessManagerResult<bool> {
        self.transition(run, |next| {
            next.state = RunState::Restarting;
            next.termination_reason = Some("explicit restart requested".to_owned());
        })
        .await?;
        let outcome = match process.terminate(graceful_timeout, false).await {
            Ok(outcome) => outcome,
            Err(error) => {
                let message = error.to_string();
                let persisted_message = message.clone();
                self.transition(run, |next| {
                    next.state = RunState::Restarting;
                    next.termination_reason = Some(format!(
                        "restart is waiting for process-tree termination after an error: {persisted_message}"
                    ));
                })
                .await?;
                let _ = reply.send(Err(ProcessManagerError::Process {
                    operation: "restart",
                    message,
                }));
                return Ok(true);
            }
        };
        run.exit_code = outcome.status.code();
        run.restart_attempt = run.restart_attempt.checked_add(1).ok_or_else(|| {
            ProcessManagerError::Internal("run restart attempt overflow".to_owned())
        })?;
        let result = self
            .respawn(command, run, process, RespawnFailureMode::Terminal, false)
            .await;
        let response = restart_control_result(&result, run);
        let _ = reply.send(response);
        result
    }

    async fn handle_natural_exit(
        &self,
        command: &mut Command,
        run: &mut Run,
        process: &mut SpawnedProcess,
        status: ExitStatus,
        tracker: &mut RestartTracker,
        receiver: &mut mpsc::Receiver<ActorControl>,
    ) -> ProcessManagerResult<bool> {
        *command = self.require_command(&run.command_id).await?;
        let restart_requested = match command.restart_policy {
            RestartPolicy::Never => false,
            RestartPolicy::OnFailure => !status.success(),
            RestartPolicy::Always => true,
        };
        if !restart_requested {
            self.finish_natural_exit(run, status, None).await?;
            return Ok(false);
        }
        if self.inner.shutting_down.load(Ordering::Acquire) {
            self.finish_natural_exit(
                run,
                status,
                Some(
                    "automatic restart was suppressed because the daemon is shutting down"
                        .to_owned(),
                ),
            )
            .await?;
            return Ok(false);
        }

        if tracker.spawned_at.elapsed() >= RESTART_STABLE_WINDOW {
            tracker.restart_times.clear();
            run.restart_attempt = 0;
        }
        let previous_exit = describe_exit(status);
        let previous_exit_code = status.code();
        let previous_exit_failed = !status.success();
        let mut first_attempt = true;

        loop {
            if self.inner.shutting_down.load(Ordering::Acquire) {
                if first_attempt {
                    self.finish_natural_exit(
                        run,
                        status,
                        Some(
                            "automatic restart was suppressed because the daemon is shutting down"
                                .to_owned(),
                        ),
                    )
                    .await?;
                } else {
                    self.finish_shutdown_suppression(
                        run,
                        previous_exit_failed,
                        previous_exit_code,
                        "automatic restart",
                    )
                    .await?;
                }
                return Ok(false);
            }

            let now = Instant::now();
            while tracker
                .restart_times
                .front()
                .is_some_and(|instant| now.duration_since(*instant) > RESTART_RATE_WINDOW)
            {
                tracker.restart_times.pop_front();
            }
            if tracker.restart_times.len() >= MAX_RESTARTS_IN_WINDOW {
                self.finish_supervisor_failure(
                    run,
                    status,
                    format!(
                        "crash-loop limit reached: at most {MAX_RESTARTS_IN_WINDOW} restarts per {} seconds",
                        RESTART_RATE_WINDOW.as_secs_f32()
                    ),
                )
                .await?;
                return Ok(false);
            }
            tracker.restart_times.push_back(now);
            run.restart_attempt = run.restart_attempt.checked_add(1).ok_or_else(|| {
                ProcessManagerError::Internal("run restart attempt overflow".to_owned())
            })?;
            if first_attempt {
                self.transition(run, |next| {
                    next.pid = None;
                    next.state = RunState::Restarting;
                    next.exit_code = previous_exit_code;
                    next.termination_reason =
                        Some(format!("{previous_exit}; automatic restart scheduled"));
                })
                .await?;
                first_attempt = false;
            }

            let delay = restart_delay(run.restart_attempt);
            let mut explicit_reply = None;
            tokio::select! {
                () = sleep(delay) => {}
                control = receiver.recv() => {
                    match control {
                        Some(ActorControl::Stop { shutdown, reply, .. }) => {
                            if shutdown {
                                self.finish_shutdown_suppression(
                                    run,
                                    previous_exit_failed,
                                    previous_exit_code,
                                    "automatic restart",
                                )
                                .await?;
                            } else {
                                self.finish_restart_backoff_stop(run).await?;
                            }
                            let _ = reply.send(Ok(run.clone()));
                            return Ok(false);
                        }
                        Some(ActorControl::Restart { reply, .. }) => {
                            tracker.restart_times.clear();
                            explicit_reply = Some(reply);
                        }
                        None => {
                            self.finish_restart_backoff_stop(run).await?;
                            return Ok(false);
                        }
                    }
                }
            }

            let failure_mode = if explicit_reply.is_some() {
                RespawnFailureMode::Terminal
            } else {
                RespawnFailureMode::Retry
            };
            let result = self
                .respawn(command, run, process, failure_mode, previous_exit_failed)
                .await;
            if let Some(reply) = explicit_reply {
                let response = restart_control_result(&result, run);
                let _ = reply.send(response);
            }
            if result? {
                return Ok(true);
            }
            if run.state != RunState::Restarting {
                return Ok(false);
            }
        }
    }

    async fn finish_restart_backoff_stop(&self, run: &mut Run) -> ProcessManagerResult<()> {
        self.transition(run, |next| {
            next.pid = None;
            next.state = RunState::Exited;
            next.ended_at = Some(utc_now());
            next.termination_reason = Some("stopped during automatic restart backoff".to_owned());
        })
        .await
    }

    async fn respawn(
        &self,
        command: &mut Command,
        run: &mut Run,
        process: &mut SpawnedProcess,
        failure_mode: RespawnFailureMode,
        previous_exit_failed: bool,
    ) -> ProcessManagerResult<bool> {
        let previous_exit_code = run.exit_code;
        if self.inner.shutting_down.load(Ordering::Acquire) {
            self.finish_shutdown_suppression(
                run,
                previous_exit_failed,
                previous_exit_code,
                "restart",
            )
            .await?;
            return Ok(false);
        }

        *command = self.require_command(&run.command_id).await?;
        let project = self.require_project(&command.project_id).await?;
        if self.inner.shutting_down.load(Ordering::Acquire) {
            self.finish_shutdown_suppression(
                run,
                previous_exit_failed,
                previous_exit_code,
                "restart",
            )
            .await?;
            return Ok(false);
        }

        self.transition(run, |next| {
            next.pid = None;
            next.state = RunState::Starting;
            next.ended_at = None;
            next.exit_code = None;
            next.termination_reason = None;
        })
        .await?;
        let spawned = match self.spawn_guarded(command, &project, &run.id) {
            Ok(Some(spawned)) => spawned,
            Ok(None) => {
                self.finish_shutdown_suppression(
                    run,
                    previous_exit_failed,
                    previous_exit_code,
                    "restart",
                )
                .await?;
                return Ok(false);
            }
            Err(source) => {
                self.finish_respawn_failure(run, &source, failure_mode, previous_exit_code)
                    .await?;
                return Ok(false);
            }
        };
        *process = spawned;
        if self.inner.shutting_down.load(Ordering::Acquire) {
            let outcome = process
                .terminate(Duration::ZERO, true)
                .await
                .map_err(|error| process_error("shutdown respawn cleanup", error))?;
            run.exit_code = outcome.status.code();
            self.finish_shutdown_suppression(
                run,
                previous_exit_failed,
                previous_exit_code,
                "restart",
            )
            .await?;
            return Ok(false);
        }
        let Some(pid) = process.id() else {
            let source = io::Error::other("respawned process did not expose a process id");
            let outcome = process
                .terminate(Duration::ZERO, true)
                .await
                .map_err(|error| process_error("invalid respawn cleanup", error))?;
            run.exit_code = outcome.status.code();
            self.finish_respawn_failure(run, &source, failure_mode, previous_exit_code)
                .await?;
            return Ok(false);
        };
        self.transition(run, |next| {
            next.pid = Some(pid);
            next.state = RunState::Running;
            next.ended_at = None;
            next.exit_code = None;
            next.termination_reason = None;
        })
        .await?;
        Ok(true)
    }

    async fn finish_respawn_failure(
        &self,
        run: &mut Run,
        source: &io::Error,
        failure_mode: RespawnFailureMode,
        previous_exit_code: Option<i32>,
    ) -> ProcessManagerResult<()> {
        match failure_mode {
            RespawnFailureMode::Terminal => self.finish_spawn_failure(run, source).await,
            RespawnFailureMode::Retry => {
                let message = source.to_string();
                self.transition(run, |next| {
                    next.pid = None;
                    next.state = RunState::Restarting;
                    next.ended_at = None;
                    next.exit_code = previous_exit_code;
                    next.termination_reason = Some(format!(
                        "process respawn failed: {message}; automatic retry scheduled"
                    ));
                })
                .await
            }
        }
    }

    async fn finish_shutdown_suppression(
        &self,
        run: &mut Run,
        failed: bool,
        exit_code: Option<i32>,
        operation: &'static str,
    ) -> ProcessManagerResult<()> {
        self.transition(run, |next| {
            next.pid = None;
            next.state = if failed {
                RunState::Failed
            } else {
                RunState::Exited
            };
            next.ended_at = Some(utc_now());
            next.exit_code = exit_code;
            next.termination_reason = Some(format!(
                "{operation} was suppressed because the daemon is shutting down"
            ));
        })
        .await
    }

    async fn finish_spawn_failure(
        &self,
        run: &mut Run,
        source: &io::Error,
    ) -> ProcessManagerResult<()> {
        let message = source.to_string();
        self.transition(run, |next| {
            next.pid = None;
            next.state = RunState::Failed;
            next.ended_at = Some(utc_now());
            next.exit_code = None;
            next.termination_reason = Some(format!("process spawn failed: {message}"));
        })
        .await
    }

    async fn finish_supervisor_failure(
        &self,
        run: &mut Run,
        status: ExitStatus,
        reason: String,
    ) -> ProcessManagerResult<()> {
        self.transition(run, |next| {
            next.pid = None;
            next.state = RunState::Failed;
            next.ended_at = Some(utc_now());
            next.exit_code = status.code();
            next.termination_reason = Some(reason);
        })
        .await
    }

    async fn finish_natural_exit(
        &self,
        run: &mut Run,
        status: ExitStatus,
        override_reason: Option<String>,
    ) -> ProcessManagerResult<()> {
        let success = status.success();
        self.transition(run, |next| {
            next.pid = None;
            next.state = if success {
                RunState::Exited
            } else {
                RunState::Failed
            };
            next.ended_at = Some(utc_now());
            next.exit_code = status.code();
            next.termination_reason = override_reason.or_else(|| Some(describe_exit(status)));
        })
        .await
    }

    async fn transition(
        &self,
        run: &mut Run,
        update: impl FnOnce(&mut Run),
    ) -> ProcessManagerResult<()> {
        let expected = run.state;
        let mut next = run.clone();
        update(&mut next);
        let updated = self
            .inner
            .runs
            .compare_and_set(next.clone(), vec![expected])
            .await?;
        if !updated {
            return Err(ProcessManagerError::Conflict(format!(
                "run {} no longer has expected state {:?}",
                run.id, expected
            )));
        }
        if expected.is_active() && !next.state.is_active() {
            self.log_terminal_state(&next);
            // Enforced off the actor path: pruning must never delay the
            // terminal-state publish or the actor shutdown.
            let manager = self.clone();
            tokio::spawn(async move { manager.prune_run_history().await });
        }
        *run = next;
        self.publish(run.clone());
        Ok(())
    }

    /// Applies the configured run-history budget and reclaims the log
    /// directories of every run it drops. Failures only warn: retention is
    /// best-effort maintenance and must not break lifecycle operations.
    pub(crate) async fn prune_run_history(&self) {
        let keep = match self.inner.settings.get().await {
            Ok(settings) => settings.map_or(DEFAULT_MAX_RUNS_PER_COMMAND, |settings| {
                settings.max_runs_per_command
            }),
            Err(error) => {
                warn!(%error, "run history pruning skipped: settings unavailable");
                return;
            }
        };
        let removed = match self.inner.runs.prune_finished(keep).await {
            Ok(removed) => removed,
            Err(error) => {
                warn!(%error, "run history pruning failed");
                return;
            }
        };
        for (command_id, run_id) in removed {
            self.inner.logs.remove_run(&command_id, &run_id).await;
        }
    }

    /// Writes the verdict into the run's own log.
    ///
    /// Build tools report their whole progress on stderr, so output alone never
    /// says whether a run succeeded. Until this line, the outcome lived only on
    /// the Run row, away from where it is read.
    fn log_terminal_state(&self, run: &Run) {
        let Some(session) = self.inner.logs.session(&run.id) else {
            return;
        };
        session.append(LogStream::System, terminal_summary(run));
    }

    fn publish(&self, run: Run) {
        self.inner
            .events
            .publish(DomainEvent::RunStatusChanged { run });
    }

    fn spawn_guarded(
        &self,
        command: &Command,
        project: &Project,
        run_id: &RunId,
    ) -> io::Result<Option<SpawnedProcess>> {
        if self.inner.shutting_down.load(Ordering::Acquire) {
            return Ok(None);
        }
        let logs = self.inner.logs.session(run_id).ok_or_else(|| {
            io::Error::other(format!("log session for run {run_id} is unavailable"))
        })?;
        SpawnedProcess::spawn(command, project, logs).map(Some)
    }

    async fn require_command(&self, command_id: &CommandId) -> ProcessManagerResult<Command> {
        self.inner
            .commands
            .get(command_id)
            .await?
            .ok_or_else(|| ProcessManagerError::NotFound {
                entity: "command",
                id: command_id.to_string(),
            })
    }

    async fn require_project(&self, project_id: &ProjectId) -> ProcessManagerResult<Project> {
        self.inner
            .projects
            .get(project_id)
            .await?
            .ok_or_else(|| ProcessManagerError::NotFound {
                entity: "project",
                id: project_id.to_string(),
            })
    }

    async fn command_lock(&self, command_id: &CommandId) -> Arc<Mutex<()>> {
        let mut locks = self.inner.command_locks.lock().await;
        locks.retain(|_, lock| lock.strong_count() > 0);
        if let Some(lock) = locks.get(command_id).and_then(Weak::upgrade) {
            return lock;
        }
        let lock = Arc::new(Mutex::new(()));
        locks.insert(command_id.clone(), Arc::downgrade(&lock));
        lock
    }

    async fn actor_for_run(&self, run: &Run) -> ProcessManagerResult<ActorHandle> {
        self.inner
            .actors
            .lock()
            .await
            .get(&run.command_id)
            .filter(|handle| handle.run_id == run.id)
            .cloned()
            .ok_or_else(|| {
                ProcessManagerError::Conflict(
                    "active run is not owned by this daemon instance".to_owned(),
                )
            })
    }

    async fn await_actor_reply(
        &self,
        receiver: oneshot::Receiver<ProcessManagerResult<Run>>,
        run_id: &RunId,
        wait: Duration,
    ) -> ProcessManagerResult<Run> {
        match timeout(wait, receiver).await {
            Ok(Ok(result)) => result,
            Ok(Err(_)) => {
                let current = self.get(run_id).await?;
                if current.state.is_active() {
                    Err(ProcessManagerError::Internal(
                        "run actor ended without completing the operation".to_owned(),
                    ))
                } else {
                    Ok(current)
                }
            }
            Err(_) => Err(ProcessManagerError::Process {
                operation: "control",
                message: "run actor did not respond before the operation timeout".to_owned(),
            }),
        }
    }

    async fn remove_actor(&self, command_id: &CommandId, run_id: &RunId) {
        let mut actors = self.inner.actors.lock().await;
        if actors
            .get(command_id)
            .is_some_and(|handle| handle.run_id == *run_id)
        {
            actors.remove(command_id);
        }
    }
}

fn restart_delay(attempt: u32) -> Duration {
    let exponent = attempt.saturating_sub(1).min(16);
    RESTART_BACKOFF_BASE
        .saturating_mul(1_u32 << exponent)
        .min(RESTART_BACKOFF_MAX)
}

fn describe_exit(status: ExitStatus) -> String {
    if let Some(code) = status.code() {
        return format!("process exited with code {code}");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return format!("process terminated by signal {signal}");
        }
    }
    "process exited without an exit code".to_owned()
}

/// The closing log line of a run, in the wording the run badge uses.
fn terminal_summary(run: &Run) -> String {
    let state = match (run.state, run.exit_code) {
        (RunState::Failed, _) => "失败",
        // Same reason the badge names the outcome: a zero exit is the run that
        // worked, and "已退出" reads as if it had quit part-way instead.
        (_, Some(0)) => "已完成",
        _ => "已退出",
    };
    let exit = match run.exit_code {
        Some(code) => format!("退出码 {code}"),
        None => "无退出码".to_owned(),
    };
    let mut summary = format!("运行结束 · {state} · {exit}");
    if let Some(reason) = &run.termination_reason {
        summary.push_str(" · ");
        summary.push_str(reason);
    }
    summary
}

fn restart_control_result(
    result: &ProcessManagerResult<bool>,
    run: &Run,
) -> ProcessManagerResult<Run> {
    match result {
        Ok(true) => Ok(run.clone()),
        Ok(false) => Err(ProcessManagerError::Process {
            operation: "restart",
            message: run
                .termination_reason
                .clone()
                .unwrap_or_else(|| "replacement process did not start".to_owned()),
        }),
        Err(ProcessManagerError::Process { message, .. }) => Err(ProcessManagerError::Process {
            operation: "restart",
            message: message.clone(),
        }),
        Err(error) => Err(ProcessManagerError::Internal(error.to_string())),
    }
}

fn process_error(operation: &'static str, source: io::Error) -> ProcessManagerError {
    ProcessManagerError::Process {
        operation,
        message: source.to_string(),
    }
}

fn run_not_found(run_id: RunId) -> ProcessManagerError {
    ProcessManagerError::NotFound {
        entity: "run",
        id: run_id.to_string(),
    }
}

fn map_start_insert_error(error: StorageError) -> ProcessManagerError {
    if matches!(
        &error,
        StorageError::Sqlite(rusqlite::Error::SqliteFailure(error, _))
            if error.code == rusqlite::ErrorCode::ConstraintViolation
    ) {
        ProcessManagerError::Conflict("command already has an active run".to_owned())
    } else {
        ProcessManagerError::Storage(error)
    }
}
