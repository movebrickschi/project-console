//! Cross-platform command construction and process-tree ownership.

#[cfg(windows)]
use std::os::windows::process::CommandExt as _;
use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::{ExitStatus, Stdio},
    time::Duration,
};

use console_proto::{Command, ExecutionMode, LogStream, Project};
#[cfg(unix)]
use nix::{
    errno::Errno,
    sys::signal::{Signal, kill},
    unistd::Pid,
};
#[cfg(unix)]
use process_wrap::tokio::ProcessSession;
#[cfg(windows)]
use process_wrap::tokio::{JobObject, TokioCommandWrapper};
use process_wrap::tokio::{KillOnDrop, TokioChildWrapper, TokioCommandWrap};
#[cfg(windows)]
use tokio::time::timeout_at;
use tokio::{
    task::JoinHandle,
    time::{Instant, sleep, timeout},
};
#[cfg(windows)]
use windows::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};

use crate::logs::{LogSession, capture_pipe};
use crate::process::containment::Containment;

const EXIT_POLL_INTERVAL: Duration = Duration::from_millis(25);
const PIPE_DRAIN_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) struct SpawnedProcess {
    child: Option<Box<dyn TokioChildWrapper>>,
    /// Held for the whole run so the kernel ends the tree if this daemon dies
    /// without getting to stop it. Never taken out early: `child` can be
    /// cleared once the tree is confirmed gone, but the guarantee has to
    /// outlast that.
    _containment: Containment,
    drains: Vec<JoinHandle<io::Result<()>>>,
    logs: LogSession,
    tree_wait_failed: bool,
    #[cfg(unix)]
    process_group_id: Option<u32>,
}

pub(crate) struct TerminationOutcome {
    pub(crate) status: ExitStatus,
    pub(crate) escalation: Option<Escalation>,
}

/// Why a stop had to terminate the tree instead of letting it exit on its own.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Escalation {
    /// The caller asked for a forced stop.
    Requested,
    /// The tree was asked to stop but was still alive when the window closed.
    TimedOut,
    /// The platform reported that the request could not be delivered, so no
    /// shutdown was ever in progress to wait for.
    Undeliverable,
}

impl SpawnedProcess {
    pub(crate) fn spawn(
        command: &Command,
        project: &Project,
        logs: LogSession,
    ) -> io::Result<Self> {
        let cwd = resolve_cwd(command, project);
        let invocation = invocation(command);
        let path_overrides = compute_path_overrides(command);
        let program = resolve_program(command, invocation.program, &path_overrides, &cwd);
        let mut wrapped = TokioCommandWrap::with_new(program, |process| {
            process
                .args(invocation.args)
                .envs(&command.env)
                .envs(path_overrides)
                .current_dir(cwd)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            #[cfg(windows)]
            if let Some(script) = invocation.raw_script {
                process.as_std_mut().raw_arg(script);
            }
        });

        // Kill-on-drop is a last-resort ownership guarantee for actor cancellation
        // and lets a Windows Job terminate members when the daemon handle closes.
        // Normal lifecycle paths still stop and wait explicitly.
        wrapped.wrap(KillOnDrop);
        // The wrapper itself contains the platform-specific unsafe boundary. This
        // crate remains unsafe-free while still owning and terminating a whole tree.
        #[cfg(windows)]
        wrapped.wrap(JobObject);
        // Order matters: `NoWindow` has the last word on the creation flags and
        // must therefore be applied after the wrapper that also writes them.
        #[cfg(windows)]
        wrapped.wrap(NoWindow);
        #[cfg(unix)]
        wrapped.wrap(ProcessSession);
        // Armed before the spawn rather than claimed after it, so the whole
        // tree is covered rather than just whatever the root had not started
        // yet. See `containment`.
        let armed = Containment::arm(&mut wrapped);

        let mut child = wrapped.spawn()?;
        let containment = armed.collect();
        #[cfg(unix)]
        let process_group_id = child.id();
        let mut drains = Vec::with_capacity(2);
        if let Some(stdout) = child.stdout().take() {
            drains.push(tokio::spawn(capture_pipe(
                stdout,
                LogStream::Stdout,
                logs.clone(),
            )));
        }
        if let Some(stderr) = child.stderr().take() {
            drains.push(tokio::spawn(capture_pipe(
                stderr,
                LogStream::Stderr,
                logs.clone(),
            )));
        }
        Ok(Self {
            child: Some(child),
            _containment: containment,
            drains,
            logs,
            tree_wait_failed: false,
            #[cfg(unix)]
            process_group_id,
        })
    }

    pub(crate) fn id(&self) -> Option<u32> {
        self.child.as_ref().and_then(|child| child.id())
    }

    pub(crate) fn is_reaped(&self) -> bool {
        self.child.is_none()
    }

    pub(crate) async fn try_reap(&mut self) -> io::Result<Option<ExitStatus>> {
        let Some(status) = self.observe_root_status()? else {
            return Ok(None);
        };

        // A command can leave descendants behind after its root exits. End the
        // remaining Job/process group before declaring the Run terminal or
        // applying a restart policy.
        self.kill_and_confirm(Some(status)).await.map(Some)
    }

    pub(crate) async fn terminate(
        &mut self,
        graceful_timeout: Duration,
        force: bool,
    ) -> io::Result<TerminationOutcome> {
        if force {
            return self.kill_tree().await.map(|status| TerminationOutcome {
                status,
                escalation: Some(Escalation::Requested),
            });
        }

        // The window covers asking as well as waiting, so a slow request eats
        // into the stop timeout instead of being added on top of it.
        let deadline = Instant::now() + graceful_timeout;
        let requested = self.request_graceful(deadline).await;
        let mut observed_root_status = self.observe_root_status()?;
        // A request the platform refused never reached the tree, so the whole
        // graceful window would elapse with no shutdown in progress. A root
        // that already exited still gets that window to drain its descendants.
        if !requested && observed_root_status.is_none() {
            return self
                .kill_and_confirm(None)
                .await
                .map(|status| TerminationOutcome {
                    status,
                    escalation: Some(Escalation::Undeliverable),
                });
        }
        loop {
            if observed_root_status.is_none() {
                observed_root_status = self.observe_root_status()?;
            }
            if let Some(status) = observed_root_status {
                #[cfg(unix)]
                if self.process_group_is_empty()? {
                    let status = self.wait_and_confirm(Some(status)).await?;
                    return Ok(TerminationOutcome {
                        status,
                        escalation: None,
                    });
                }
                #[cfg(windows)]
                {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    match timeout(remaining, self.wait_and_confirm(Some(status))).await {
                        Ok(Ok(status)) => {
                            return Ok(TerminationOutcome {
                                status,
                                escalation: None,
                            });
                        }
                        Ok(Err(_)) => break,
                        Err(_) if self.is_reaped() => {
                            self.finish_drains().await;
                            return Ok(TerminationOutcome {
                                status,
                                escalation: None,
                            });
                        }
                        Err(_) => {
                            // Cancelling JobObjectChild::wait may leave its root
                            // status cache populated before Job completion.
                            self.tree_wait_failed = true;
                            break;
                        }
                    }
                }
                #[cfg(not(any(unix, windows)))]
                {
                    let status = self.wait_and_confirm(Some(status)).await?;
                    return Ok(TerminationOutcome {
                        status,
                        escalation: None,
                    });
                }
            }
            if Instant::now() >= deadline {
                break;
            }
            sleep(EXIT_POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now()))).await;
        }

        self.kill_and_confirm(observed_root_status)
            .await
            .map(|status| TerminationOutcome {
                status,
                escalation: Some(Escalation::TimedOut),
            })
    }

    fn observe_root_status(&mut self) -> io::Result<Option<ExitStatus>> {
        match self.child.as_mut() {
            // Inspect the root child directly. Calling the wrapper's `try_wait`
            // can cache the root status before its Job/process-group wait has
            // confirmed that every descendant is gone.
            Some(child) => child.inner_mut().try_wait(),
            None => Err(io::Error::other("managed process was already reaped")),
        }
    }

    async fn kill_tree(&mut self) -> io::Result<ExitStatus> {
        let observed = self.observe_root_status()?;
        self.kill_and_confirm(observed).await
    }

    async fn kill_and_confirm(
        &mut self,
        observed_root_status: Option<ExitStatus>,
    ) -> io::Result<ExitStatus> {
        let Some(child) = self.child.as_mut() else {
            return Err(io::Error::other("managed process was already reaped"));
        };
        match child.start_kill() {
            Ok(()) => {}
            Err(error) => {
                // ESRCH means a Unix process group no longer has members. On
                // other platforms, and for every other error, tree cleanup has
                // not been established and must not be reported as complete.
                #[cfg(unix)]
                if error.kind() != io::ErrorKind::NotFound {
                    return Err(error);
                }
                #[cfg(not(unix))]
                return Err(error);
            }
        }
        #[cfg(windows)]
        if self.tree_wait_failed {
            return self
                .finish_windows_kill_after_cancelled_wait(observed_root_status)
                .await;
        }
        self.wait_and_confirm(observed_root_status).await
    }

    #[cfg(windows)]
    async fn finish_windows_kill_after_cancelled_wait(
        &mut self,
        observed_root_status: Option<ExitStatus>,
    ) -> io::Result<ExitStatus> {
        let status = match observed_root_status {
            Some(status) => status,
            None => {
                let Some(child) = self.child.as_mut() else {
                    return Err(io::Error::other("managed process was already reaped"));
                };
                child.inner_mut().wait().await?
            }
        };
        // `start_kill` above successfully called TerminateJobObject. Dropping
        // the kill-on-close Job handle is the final kernel-level containment;
        // pipe closure is then drained with its own bound.
        self.child = None;
        self.finish_drains().await;
        Ok(status)
    }

    async fn wait_and_confirm(
        &mut self,
        observed_root_status: Option<ExitStatus>,
    ) -> io::Result<ExitStatus> {
        if self.tree_wait_failed {
            // A wrapper wait may cache the root status before reporting an
            // error while waiting for descendants. Retrying that wait would
            // return the cache and falsely claim that the tree was reaped.
            return Err(io::Error::other(
                "a previous process-tree wait failed; completion cannot be confirmed",
            ));
        }
        let Some(child) = self.child.as_mut() else {
            return Err(io::Error::other("managed process was already reaped"));
        };

        // Do not timeout and cancel this wrapper wait. Both JobObjectChild and
        // ProcessGroupChild cache the root status before waiting for descendants;
        // cancelling at that point would make a retry appear complete too early.
        // The process-manager shutdown deadline aborts the owning actor instead.
        let waited = match Box::into_pin(child.wait()).await {
            Ok(status) => status,
            Err(error) => {
                self.tree_wait_failed = true;
                return Err(error);
            }
        };
        #[cfg(unix)]
        if let Err(error) = self.confirm_process_group_exit().await {
            self.tree_wait_failed = true;
            return Err(error);
        }
        let status = observed_root_status.unwrap_or(waited);
        self.child = None;
        #[cfg(unix)]
        {
            self.process_group_id = None;
        }
        self.finish_drains().await;
        Ok(status)
    }

    #[cfg(unix)]
    fn process_group_is_empty(&self) -> io::Result<bool> {
        let Some(group_id) = self.process_group_id else {
            return Ok(true);
        };
        let group_id = i32::try_from(group_id).map_err(io::Error::other)?;
        let group = Pid::from_raw(-group_id);
        match kill(group, None::<Signal>) {
            Err(Errno::ESRCH) => Ok(true),
            Ok(()) | Err(Errno::EPERM) => Ok(false),
            Err(error) => Err(io::Error::from(error)),
        }
    }

    #[cfg(unix)]
    async fn confirm_process_group_exit(&self) -> io::Result<()> {
        loop {
            if self.process_group_is_empty()? {
                return Ok(());
            }
            sleep(EXIT_POLL_INTERVAL).await;
        }
    }

    /// Asks the process tree to stop on its own, within the same window the
    /// caller is prepared to wait out.
    ///
    /// Returns `false` when the request could not be delivered. Waiting for a
    /// shutdown that was never started just burns the configured window, so
    /// callers escalate instead.
    #[cfg(unix)]
    async fn request_graceful(&self, _deadline: Instant) -> bool {
        const SIGTERM: i32 = 15;
        if let Some(child) = self.child.as_ref() {
            let _ = child.signal(SIGTERM);
        }
        true
    }

    /// Windows has no signal to send, so the request goes through `taskkill`.
    ///
    /// Bounding it by the caller's whole window rather than a budget of its own
    /// is what keeps a slow answer from costing anything: `taskkill` walks the
    /// process tree and takes seconds when the machine is busy, and a separate
    /// budget made exceeding it indistinguishable from a delivered request — so
    /// a stop that should have escalated at once sat out the entire window
    /// waiting on a tree that had never been asked to do anything.
    #[cfg(windows)]
    async fn request_graceful(&self, deadline: Instant) -> bool {
        let Some(pid) = self.id() else {
            return true;
        };
        let taskkill = resolve_system_executable("taskkill.exe")
            .unwrap_or_else(|| PathBuf::from("taskkill.exe"));
        let mut request = tokio::process::Command::new(taskkill);
        request
            .args(["/PID", &pid.to_string(), "/T"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        // Windows delivers the request as `WM_CLOSE` to top-level windows. A
        // non-zero status means nothing could receive it: the tree owns no
        // window, or a surviving descendant made Windows refuse the root as
        // well. An answer that does not arrive before the window closes leaves
        // nothing left to wait for, so that escalates the same way.
        matches!(timeout_at(deadline, request.status()).await, Ok(Ok(status)) if status.success())
    }

    #[cfg(not(any(unix, windows)))]
    async fn request_graceful(&self, _deadline: Instant) -> bool {
        true
    }

    async fn finish_drains(&mut self) {
        for mut drain in self.drains.drain(..) {
            if timeout(PIPE_DRAIN_TIMEOUT, &mut drain).await.is_err() {
                drain.abort();
            }
        }
        match timeout(PIPE_DRAIN_TIMEOUT, self.logs.flush()).await {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::warn!(%error, "failed to flush captured process logs");
            }
            Err(_) => tracing::warn!("captured process log flush exceeded its timeout"),
        }
    }
}

impl Drop for SpawnedProcess {
    fn drop(&mut self) {
        // Safety net for actor cancellation or an unexpected persistence error.
        // Normal lifecycle paths always wait and reap before this runs.
        if let Some(child) = self.child.as_mut() {
            let _ = child.start_kill();
        }
        for drain in &self.drains {
            drain.abort();
        }
    }
}

/// Keeps Windows from giving a managed process a console window of its own.
///
/// A managed process is a background service and its output is captured into
/// the run's log, so that window only ever flashes up empty and takes the
/// focus with it. Hiding it costs nothing that was working: Windows refuses to
/// deliver a graceful stop to these trees either way, see `request_graceful`.
///
/// `process_wrap` ships a `CreationFlags` shim for exactly this and it does not
/// work. `JobObject::pre_spawn` writes its own `CREATE_SUSPENDED` over whatever
/// the command already carries and merges the shim's value back in by asking
/// the command wrap for it — but `spawn()` moves the wrapper registry out of
/// the wrap before running any hook, so that lookup always answers "not
/// present" (process-wrap 8.2.1, the same upstream bug `containment` works
/// around). Writing the flags from a wrapper applied *after* `JobObject` is
/// what makes them survive. `CREATE_SUSPENDED` has to be repeated here because
/// it is no longer set by the time this runs, and the containment claim depends
/// on the process still being suspended when it lands.
#[cfg(windows)]
#[derive(Debug)]
pub(crate) struct NoWindow;

#[cfg(windows)]
impl TokioCommandWrapper for NoWindow {
    fn pre_spawn(
        &mut self,
        command: &mut tokio::process::Command,
        _core: &TokioCommandWrap,
    ) -> io::Result<()> {
        command.creation_flags((CREATE_SUSPENDED | CREATE_NO_WINDOW).0);
        Ok(())
    }
}

fn resolve_cwd(command: &Command, project: &Project) -> PathBuf {
    match command.cwd.as_deref() {
        None => PathBuf::from(&project.root_path),
        Some(cwd) if Path::new(cwd).is_absolute() => PathBuf::from(cwd),
        Some(cwd) => Path::new(&project.root_path).join(cwd),
    }
}

/// A program to launch together with the arguments it is spawned with.
struct Invocation {
    program: OsString,
    args: Vec<OsString>,
    /// The shell script, already carrying the outer pair of quotes that
    /// `cmd.exe /S` consumes.
    ///
    /// It cannot travel as an ordinary argument: `Command::arg` escapes the
    /// quotes inside it as `\"` for `CreateProcessW`, and `cmd.exe` has no
    /// notion of that escape, so it passes the backslashes and quotes on to the
    /// child as literal text.
    #[cfg(windows)]
    raw_script: Option<OsString>,
}

fn invocation(command: &Command) -> Invocation {
    match command.execution_mode {
        ExecutionMode::Direct => Invocation {
            program: OsString::from(&command.program),
            args: command.args.iter().map(OsString::from).collect(),
            #[cfg(windows)]
            raw_script: None,
        },
        ExecutionMode::Shell => shell_invocation(command),
    }
}

#[cfg(unix)]
fn shell_invocation(command: &Command) -> Invocation {
    Invocation {
        program: OsString::from("/bin/sh"),
        args: vec!["-c".into(), compose_shell_script(command).into()],
    }
}

#[cfg(unix)]
fn quote_posix(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(windows)]
fn shell_invocation(command: &Command) -> Invocation {
    let script = compose_shell_script(command);
    let shell = std::env::var_os("COMSPEC")
        .or_else(|| resolve_system_executable("cmd.exe").map(PathBuf::into_os_string))
        .unwrap_or_else(|| OsString::from("cmd.exe"));
    Invocation {
        program: shell,
        args: vec!["/D".into(), "/S".into(), "/C".into()],
        // `/S` removes the leading quote and the last quote, so the pair added
        // here is what keeps the composed script intact.
        raw_script: Some(OsString::from(format!("\"{script}\""))),
    }
}

/// Joins `program` and `args` into the script the system shell will read.
///
/// The form stores a typed line as structured tokens, so `npm install && npm
/// run dev` arrives as `["install", "&&", "npm", "run", "dev"]`. Quoting every
/// token would turn `&&` into `"&&"` and hand it to `npm` as a package name.
/// Standalone operators stay raw so chaining, pipes and redirects work;
/// everything else is quoted so spaces and metacharacters still reach the child
/// unchanged.
fn compose_shell_script(command: &Command) -> String {
    // With arguments the program is a single token the form split out of the
    // line, so a path such as `C:\Program Files\node\node.exe` needs the same
    // quoting as any other token. Without arguments the program *is* the whole
    // line that was typed, and quoting it would hand the shell one long name.
    let split_risk = !command.args.is_empty() && command.program.chars().any(char::is_whitespace);
    let mut script = if split_risk {
        quote_shell_argument(&command.program)
    } else {
        command.program.clone()
    };
    for argument in &command.args {
        script.push(' ');
        if is_shell_operator(argument) {
            script.push_str(argument);
        } else {
            script.push_str(&quote_shell_argument(argument));
        }
    }
    script
}

fn is_shell_operator(token: &str) -> bool {
    matches!(
        token,
        "&&" | "||"
            | "|"
            | "|&"
            | ";"
            | "&"
            | "<"
            | ">"
            | ">>"
            | ">&"
            | "2>"
            | "2>>"
            | "2>&1"
            | "1>"
            | "1>>"
            | "1>&2"
            | "("
            | ")"
    )
}

#[cfg(unix)]
fn quote_shell_argument(value: &str) -> String {
    quote_posix(value)
}

#[cfg(windows)]
fn quote_shell_argument(value: &str) -> String {
    quote_cmd(value)
}

#[cfg(not(any(unix, windows)))]
fn quote_shell_argument(value: &str) -> String {
    value.to_owned()
}

/// Quotes a shell-mode argument so the child recovers it verbatim.
///
/// `cmd.exe` reads a quoted region literally, which is what protects `&`, `|`
/// and the other metacharacters; escaping them with `^` as well would leave the
/// carets in the argument the child receives. What remains is the quoting the
/// child's own command-line parsing expects.
#[cfg(windows)]
fn quote_cmd(value: &str) -> String {
    let mut quoted = String::with_capacity(value.len() + 2);
    quoted.push('"');
    let mut backslashes = 0_usize;
    for character in value.chars() {
        match character {
            // Only a backslash run that reaches a quote is an escape, so it
            // stays as written until one turns up.
            '\\' => backslashes += 1,
            '"' => {
                push_backslashes(&mut quoted, backslashes * 2 + 1);
                backslashes = 0;
                quoted.push('"');
            }
            _ => {
                push_backslashes(&mut quoted, backslashes);
                backslashes = 0;
                quoted.push(character);
            }
        }
    }
    // The closing quote is a quote like any other: a run in front of it would
    // escape it and swallow the end of the argument.
    push_backslashes(&mut quoted, backslashes * 2);
    quoted.push('"');
    quoted
}

#[cfg(windows)]
fn push_backslashes(target: &mut String, count: usize) {
    target.extend(std::iter::repeat_n('\\', count));
}

#[cfg(not(any(unix, windows)))]
fn shell_invocation(command: &Command) -> Invocation {
    Invocation {
        program: OsString::from(&command.program),
        args: command.args.iter().map(OsString::from).collect(),
    }
}

/// Returns environment overrides that ensure standard system directories are
/// reachable even when the daemon's own PATH is incomplete.
///
/// On Windows the daemon may inherit a PATH that omits System32 or the
/// PowerShell directory (for example, when launched from a minimal
/// environment). Child processes then cannot locate `powershell.exe`,
/// `cmd.exe`, `taskkill.exe`, or other essential tools.
#[cfg(windows)]
fn compute_path_overrides(command: &Command) -> Vec<(String, String)> {
    match ensure_system_path(&inherited_path(command)) {
        Some(path) => vec![("PATH".to_owned(), path)],
        None => Vec::new(),
    }
}

#[cfg(not(windows))]
fn compute_path_overrides(_command: &Command) -> Vec<(String, String)> {
    Vec::new()
}

/// The PATH a child inherits before overrides are applied. Windows compares
/// environment names case-insensitively, so a command that defines `Path` must
/// win over the daemon's own `PATH`.
#[cfg(windows)]
fn inherited_path(command: &Command) -> String {
    command
        .env
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))
        .map(|(_, value)| value.clone())
        .or_else(|| std::env::var("PATH").ok())
        .unwrap_or_default()
}

/// Prepends every required system directory that `path` is missing. Returns
/// `None` when all of them are already reachable.
#[cfg(windows)]
fn ensure_system_path(path: &str) -> Option<String> {
    let system_root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR"))?;
    let system32 = PathBuf::from(system_root).join("System32");
    // `powershell.exe` lives in a subdirectory, so a PATH that carries System32
    // alone still cannot resolve it.
    let required = [
        system32.clone(),
        system32.join("WindowsPowerShell").join("v1.0"),
    ];
    let missing = required
        .iter()
        .map(|directory| directory.to_string_lossy().into_owned())
        .filter(|directory| {
            let directory = normalize_path_entry(directory);
            !path
                .split(';')
                .any(|entry| normalize_path_entry(entry) == directory)
        })
        .collect::<Vec<_>>();
    if missing.is_empty() {
        return None;
    }
    let mut parts = missing;
    if !path.is_empty() {
        parts.push(path.to_owned());
    }
    Some(parts.join(";"))
}

/// Normalizes a PATH entry for comparison: Windows paths are case-insensitive
/// and a trailing separator carries no meaning.
#[cfg(windows)]
fn normalize_path_entry(entry: &str) -> String {
    entry
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/'])
        .to_uppercase()
}

/// Extensions `CreateProcessW` can launch, in the order `PATHEXT` lists them.
/// Interpreted scripts such as `.ps1` are excluded because Windows cannot
/// execute them without their interpreter.
#[cfg(windows)]
const WINDOWS_PROGRAM_EXTENSIONS: [&str; 4] = ["com", "exe", "bat", "cmd"];

/// Resolves a direct-mode program the way a shell would.
///
/// Windows only appends `.exe` to a bare program name, so launchers shipped as
/// `.cmd` or `.bat` (`pnpm`, `npm`, `yarn`, …) are reported as missing even
/// though they are on PATH. A program that carries a directory is additionally
/// resolved against the command's working directory rather than the daemon's.
/// Unresolvable programs are handed to the spawn call unchanged so that the
/// operating system reports its own error.
#[cfg(windows)]
fn resolve_program(
    command: &Command,
    program: OsString,
    path_overrides: &[(String, String)],
    cwd: &Path,
) -> OsString {
    if command.execution_mode != ExecutionMode::Direct {
        return program;
    }
    let search_path = path_overrides
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case("PATH"))
        .map_or_else(|| inherited_path(command), |(_, value)| value.clone());
    search_program(&command.program, &search_path, cwd).map_or(program, PathBuf::into_os_string)
}

#[cfg(not(windows))]
fn resolve_program(
    _command: &Command,
    program: OsString,
    _path_overrides: &[(String, String)],
    _cwd: &Path,
) -> OsString {
    program
}

#[cfg(windows)]
fn search_program(program: &str, search_path: &str, cwd: &Path) -> Option<PathBuf> {
    if program.contains('\\') || program.contains('/') {
        let configured = Path::new(program);
        let candidate = if configured.is_absolute() {
            configured.to_path_buf()
        } else {
            cwd.join(configured)
        };
        return launchable_file(&candidate);
    }
    search_path
        .split(';')
        .map(|directory| directory.trim().trim_matches('"'))
        .filter(|directory| !directory.is_empty())
        .find_map(|directory| launchable_file(&Path::new(directory).join(program)))
}

/// Returns `candidate` when it is already launchable, otherwise the first
/// candidate that gains a launchable extension.
#[cfg(windows)]
fn launchable_file(candidate: &Path) -> Option<PathBuf> {
    let extension = candidate
        .extension()
        .map(|extension| extension.to_string_lossy().to_ascii_lowercase());
    if extension.is_some_and(|extension| WINDOWS_PROGRAM_EXTENSIONS.contains(&extension.as_str()))
        && candidate.is_file()
    {
        return Some(candidate.to_path_buf());
    }
    WINDOWS_PROGRAM_EXTENSIONS.iter().find_map(|extension| {
        let mut name = candidate.as_os_str().to_owned();
        name.push(".");
        name.push(extension);
        let candidate = PathBuf::from(name);
        candidate.is_file().then_some(candidate)
    })
}

/// Resolves an executable name (e.g. `"taskkill.exe"`) to its absolute path in
/// System32. Returns `None` if System32 cannot be located or the file does not
/// exist.
#[cfg(windows)]
fn resolve_system_executable(name: &str) -> Option<PathBuf> {
    let system_root = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR"))?;
    let candidate = PathBuf::from(system_root).join("System32").join(name);
    if candidate.is_file() {
        Some(candidate)
    } else {
        None
    }
}

#[cfg(all(test, windows))]
mod tests {
    use std::fs;

    use uuid::Uuid;

    use super::*;

    struct TemporaryRoot(PathBuf);

    impl TemporaryRoot {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!(
                "project-console-spawn-test-{}-{}",
                std::process::id(),
                Uuid::new_v4()
            ));
            fs::create_dir_all(&path).expect("temporary root should be created");
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::write(&path, b"").expect("fixture file should be written");
            path
        }
    }

    impl Drop for TemporaryRoot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn system_directories() -> (String, String) {
        let system_root = std::env::var("SystemRoot").expect("SystemRoot should be set");
        let system32 = PathBuf::from(system_root).join("System32");
        let powershell = system32.join("WindowsPowerShell").join("v1.0");
        (
            system32.to_string_lossy().into_owned(),
            powershell.to_string_lossy().into_owned(),
        )
    }

    #[test]
    fn only_missing_system_directories_are_prepended() {
        let (system32, powershell) = system_directories();
        let complete = format!("{system32}\\;C:\\tools;{}", powershell.to_lowercase());
        assert_eq!(ensure_system_path(&complete), None);

        let without_powershell = format!("{system32};C:\\tools");
        let repaired =
            ensure_system_path(&without_powershell).expect("PowerShell directory should be added");
        assert_eq!(repaired, format!("{powershell};{without_powershell}"));

        let repaired = ensure_system_path("C:\\tools").expect("both directories should be added");
        assert_eq!(repaired, format!("{system32};{powershell};C:\\tools"));
    }

    #[test]
    fn bare_programs_resolve_through_launchable_extensions() {
        let root = TemporaryRoot::new();
        let launcher = root.file("launcher.cmd");
        root.file("launcher");
        let binary = root.file("tool.exe");
        root.file("script.ps1");
        let search_path = format!("C:\\does-not-exist;\"{}\"", root.0.display());

        // A shell script without an extension cannot be launched by Windows, so
        // the `.cmd` launcher next to it must win.
        assert_eq!(
            search_program("launcher", &search_path, &root.0),
            Some(launcher)
        );
        assert_eq!(
            search_program("tool", &search_path, &root.0),
            Some(binary.clone())
        );
        assert_eq!(
            search_program("tool.exe", &search_path, &root.0),
            Some(binary)
        );
        // Interpreted scripts stay unresolved so the spawn call reports why.
        assert_eq!(search_program("script.ps1", &search_path, &root.0), None);
        assert_eq!(search_program("missing", &search_path, &root.0), None);
    }

    #[test]
    fn programs_with_a_directory_resolve_against_the_working_directory() {
        let root = TemporaryRoot::new();
        let script = root.file("build.bat");

        assert_eq!(
            search_program(".\\build", "", &root.0),
            Some(root.0.join(".").join("build.bat"))
        );
        assert_eq!(
            search_program(&script.to_string_lossy(), "", Path::new("C:\\")),
            Some(script)
        );
        assert_eq!(search_program(".\\missing", "", &root.0), None);
    }

    #[test]
    fn shell_mode_and_unknown_programs_are_left_untouched() {
        let root = TemporaryRoot::new();
        root.file("launcher.cmd");
        let mut command = command_fixture("launcher");
        command.execution_mode = ExecutionMode::Shell;
        let overrides = vec![("PATH".to_owned(), root.0.to_string_lossy().into_owned())];
        assert_eq!(
            resolve_program(
                &command,
                OsString::from("launcher"),
                &overrides,
                Path::new("C:\\")
            ),
            OsString::from("launcher")
        );

        command.execution_mode = ExecutionMode::Direct;
        assert_eq!(
            resolve_program(
                &command,
                OsString::from("launcher"),
                &overrides,
                Path::new("C:\\")
            ),
            root.0.join("launcher.cmd").into_os_string()
        );
    }

    #[test]
    fn shell_arguments_reach_the_child_unchanged() {
        // `cmd.exe` reads a quoted region literally, so metacharacters need no
        // escape of their own and a `^` would arrive as part of the argument.
        assert_eq!(quote_cmd("build"), "\"build\"");
        assert_eq!(quote_cmd(""), "\"\"");
        assert_eq!(quote_cmd("a & b | c > d"), "\"a & b | c > d\"");
        assert_eq!(quote_cmd("100^2"), "\"100^2\"");
        assert_eq!(quote_cmd("C:\\project\\src"), "\"C:\\project\\src\"");
        // A backslash run in front of a quote would escape it, so it is doubled.
        assert_eq!(quote_cmd("C:\\project\\"), "\"C:\\project\\\\\"");
        assert_eq!(quote_cmd("say \"hi\""), "\"say \\\"hi\\\"\"");
        assert_eq!(quote_cmd("a\\\"b"), "\"a\\\\\\\"b\"");
    }

    #[test]
    fn the_shell_script_is_kept_out_of_argument_escaping() {
        let mut command = command_fixture("cargo");
        command.execution_mode = ExecutionMode::Shell;
        command.args = vec!["tauri".to_owned(), "build".to_owned()];
        let shell = invocation(&command);

        // Handing the script to `Command::arg` would escape these quotes as
        // `\"`, which `cmd.exe` passes on verbatim: the child then sees
        // `"tauri"` rather than `tauri`.
        assert_eq!(
            shell.args,
            vec![
                OsString::from("/D"),
                OsString::from("/S"),
                OsString::from("/C")
            ]
        );
        assert_eq!(
            shell.raw_script,
            // The outer pair is what `/S` strips back off.
            Some(OsString::from("\"cargo \"tauri\" \"build\"\""))
        );

        command.execution_mode = ExecutionMode::Direct;
        let direct = invocation(&command);
        assert_eq!(direct.raw_script, None);
        assert_eq!(
            direct.args,
            vec![OsString::from("tauri"), OsString::from("build")]
        );
    }

    #[test]
    fn shell_operators_stay_unquoted_so_chaining_survives_the_form_split() {
        let mut command = command_fixture("npm");
        command.execution_mode = ExecutionMode::Shell;
        command.args = vec![
            "install".to_owned(),
            "&&".to_owned(),
            "npm".to_owned(),
            "run".to_owned(),
            "dev:sit".to_owned(),
        ];
        let shell = invocation(&command);

        assert_eq!(
            shell.raw_script,
            Some(OsString::from(
                "\"npm \"install\" && \"npm\" \"run\" \"dev:sit\"\""
            ))
        );
        // A token that merely contains metacharacters is still an argument.
        command.args = vec!["a&b|c>d".to_owned()];
        let quoted = invocation(&command);
        assert_eq!(
            quoted.raw_script,
            Some(OsString::from("\"npm \"a&b|c>d\"\""))
        );
    }

    fn command_fixture(program: &str) -> Command {
        Command {
            id: "command-1".into(),
            project_id: "project-1".into(),
            name: "Fixture".to_owned(),
            program: program.to_owned(),
            args: Vec::new(),
            cwd: None,
            env: std::collections::BTreeMap::new(),
            execution_mode: ExecutionMode::Direct,
            autostart: false,
            restart_policy: console_proto::RestartPolicy::Never,
            stop_timeout_ms: 5_000,
            sort_order: 0,
            created_at: console_proto::UtcTimestamp::new("2026-07-31T00:00:00Z"),
            updated_at: console_proto::UtcTimestamp::new("2026-07-31T00:00:00Z"),
        }
    }
}

#[cfg(test)]
mod shell_script_tests {
    use super::*;
    use console_proto::{Command, ExecutionMode, RestartPolicy, UtcTimestamp};

    fn command(program: &str, args: &[&str]) -> Command {
        Command {
            id: "command-1".into(),
            project_id: "project-1".into(),
            name: "Fixture".to_owned(),
            program: program.to_owned(),
            args: args.iter().map(|argument| (*argument).to_owned()).collect(),
            cwd: None,
            env: std::collections::BTreeMap::new(),
            execution_mode: ExecutionMode::Shell,
            autostart: false,
            restart_policy: RestartPolicy::Never,
            stop_timeout_ms: 5_000,
            sort_order: 0,
            created_at: UtcTimestamp::new("2026-07-31T00:00:00Z"),
            updated_at: UtcTimestamp::new("2026-07-31T00:00:00Z"),
        }
    }

    #[test]
    fn compose_leaves_chaining_operators_raw() {
        let script =
            compose_shell_script(&command("npm", &["install", "&&", "npm", "run", "dev:sit"]));
        assert_eq!(
            script,
            format!(
                "npm {} && {} {} {}",
                quote_shell_argument("install"),
                quote_shell_argument("npm"),
                quote_shell_argument("run"),
                quote_shell_argument("dev:sit"),
            )
        );
    }

    #[test]
    fn compose_quotes_a_program_path_that_would_otherwise_split() {
        let script = compose_shell_script(&command("C:\\Program Files\\node\\node.exe", &["-v"]));
        assert_eq!(
            script,
            format!(
                "{} {}",
                quote_shell_argument("C:\\Program Files\\node\\node.exe"),
                quote_shell_argument("-v"),
            )
        );

        // Without arguments the program is the whole typed line; quoting it
        // would look for a command named after the entire script.
        let whole_line = compose_shell_script(&command("npm install && npm run dev", &[]));
        assert_eq!(whole_line, "npm install && npm run dev");
    }

    #[test]
    fn compose_still_quotes_metacharacters_inside_an_argument() {
        let script = compose_shell_script(&command("echo", &["a&b|c>d"]));
        assert_eq!(script, format!("echo {}", quote_shell_argument("a&b|c>d")));
        assert!(!is_shell_operator("a&b|c>d"));
        assert!(is_shell_operator("&&"));
        assert!(is_shell_operator("2>&1"));
    }
}
