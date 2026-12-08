//! Running remote scripts with more rights than the login user has.
//!
//! Operators very often reach docker only via `sudo docker …`, and the
//! daemon's exec channel has no terminal to type a password into. A host may
//! therefore store the login user's sudo password: scripts hand it to
//! `sudo -S` on stdin. Without one, non-interactive `sudo -n` still covers
//! passwordless sudo.
//!
//! A password the host turns down is retired for the rest of the session.
//! Every retry would be another failed PAM authentication, and on hosts with
//! `pam_faillock` a handful of those lock the login user out of the machine
//! altogether — not just out of sudo.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use russh::client::Handle;
use tracing::warn;

use super::connect::TrustOnFirstUse;
use super::exec::{ExecOutput, exec_command, posix_single_quote};

/// Line `pc_sudo` writes to stderr when sudo turned the stored password down.
pub(crate) const SUDO_REJECTED_MARKER: &str = "PC-SUDO-REJECTED";

/// What the operator is told once the host has refused the stored password.
pub(crate) const SUDO_REJECTED_NOTICE: &str =
    "the host rejected the stored sudo password; update it in the host settings";

/// What sudo says (in the C locale) when the stored password is never going
/// to work: it is wrong, or the login user may not use sudo at all. Matched
/// case-insensitively. "a password is required" is deliberately absent — that
/// is `sudo -n` asking, not a rejection.
const REJECTION_PATTERNS: &str = "incorrect password|try again|no password was provided\
|not in the sudoers|not allowed to execute|may not run sudo|account locked|authentication failure";

/// A session's sudo password and whether the host has rejected it.
#[derive(Default)]
pub(crate) struct SudoCredential {
    state: Mutex<SudoState>,
}

#[derive(Default)]
enum SudoState {
    #[default]
    None,
    Usable(String),
    Rejected,
}

impl SudoCredential {
    pub(crate) fn new(password: Option<String>) -> Self {
        Self {
            state: Mutex::new(password.map_or(SudoState::None, SudoState::Usable)),
        }
    }

    /// The password to embed in the next script, if there is one worth sending.
    pub(crate) fn password(&self) -> Option<String> {
        match &*self.lock() {
            SudoState::Usable(password) => Some(password.clone()),
            SudoState::None | SudoState::Rejected => None,
        }
    }

    /// Whether the host refused the password earlier in this session.
    pub(crate) fn is_rejected(&self) -> bool {
        matches!(*self.lock(), SudoState::Rejected)
    }

    /// Replaces or removes the password, forgiving an earlier rejection: the
    /// operator has just typed a new one, so it deserves one attempt.
    pub(crate) fn replace(&self, password: Option<String>) {
        *self.lock() = password.map_or(SudoState::None, SudoState::Usable);
    }

    fn mark_rejected(&self) {
        let mut state = self.lock();
        if matches!(*state, SudoState::Usable(_)) {
            *state = SudoState::Rejected;
        }
    }

    fn lock(&self) -> MutexGuard<'_, SudoState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Shell prelude for every script that may need more than the login user
/// has: the stored sudo password (blank when there is none) and the helpers.
///
/// `pc_sudo CMD…` runs a command through sudo — with the password on stdin,
/// or non-interactively when there is none, so a sudo that would prompt fails
/// at once instead of hanging. `ctr CMD…` runs it as the login user first and
/// only then through `pc_sudo`. stdin is cut off from the command because the
/// script itself arrives on it: a command that read from it would swallow the
/// rest of the script. Whatever the last attempt wrote to stderr is left in
/// `$pc_err` for callers that report why something was refused, and
/// `pc_sudo_rejected` tells whether that was sudo turning the password down.
///
/// `$pc_err` comes from `mktemp` where it exists: a fixed name under a shared
/// `/tmp` could be pre-planted as a symlink by another user, and the
/// redirect would then truncate whatever it points at.
///
/// The password is a single-quoted literal and `printf` is a builtin in
/// every `sh` seen in practice (dash, bash, busybox, ksh), so it never shows
/// up in a process list; the script only travels over the encrypted channel.
pub(crate) fn sudo_prelude(password: Option<&str>) -> String {
    let quoted = posix_single_quote(password.unwrap_or(""));
    format!(
        r#"
PC_SUDO_PW={quoted}
pc_err=$(mktemp 2>/dev/null) || pc_err=${{TMPDIR:-/tmp}}/.pc-ctr-$.err
trap 'rm -f "$pc_err"' EXIT
pc_sudo_rejected() {{
  grep -qiE '{REJECTION_PATTERNS}' "$pc_err" 2>/dev/null
}}
pc_sudo() {{
  command -v sudo >/dev/null 2>&1 || return 1
  if [ -n "$PC_SUDO_PW" ]; then
    printf '%s\n' "$PC_SUDO_PW" | LC_ALL=C sudo -S -p '' "$@" 2>"$pc_err"
    pc_rc=$?
    if [ $pc_rc -ne 0 ] && pc_sudo_rejected; then
      echo '{SUDO_REJECTED_MARKER}' >&2
    fi
    return $pc_rc
  fi
  sudo -n "$@" </dev/null 2>"$pc_err"
}}
ctr() {{
  "$@" </dev/null 2>"$pc_err" && return 0
  pc_sudo "$@"
}}
"#
    )
}

/// Runs generated `sh` scripts on one session.
///
/// Scripts are built with the session's usable sudo password and watched for
/// the rejection marker, so a password the host turned down is retired after
/// its first failure rather than retried on every refresh.
#[derive(Clone)]
pub(crate) struct ScriptRunner {
    handle: Arc<Handle<TrustOnFirstUse>>,
    sudo: Arc<SudoCredential>,
}

impl ScriptRunner {
    pub(crate) fn new(handle: Arc<Handle<TrustOnFirstUse>>, sudo: Arc<SudoCredential>) -> Self {
        Self { handle, sudo }
    }

    /// Whether the host refused the stored password earlier in this session.
    pub(crate) fn sudo_rejected(&self) -> bool {
        self.sudo.is_rejected()
    }

    /// Builds the script with the sudo password worth sending (if any), feeds
    /// it to `sh -s` and returns what came back.
    pub(crate) async fn run(
        &self,
        build: impl FnOnce(Option<&str>) -> String,
        budget: Duration,
    ) -> Result<ExecOutput, String> {
        let password = self.sudo.password();
        let script = build(password.as_deref());
        let output = exec_command(&self.handle, "sh -s", Some(script.as_bytes()), budget).await?;
        if password.is_some() && output.sudo_rejected() {
            self.sudo.mark_rejected();
            warn!("the host rejected the stored sudo password; it is not sent again this session");
        }
        Ok(output)
    }
}

/// Test support: runs generated scripts under whatever POSIX `sh` the machine
/// has (Git's on Windows). Everything quietly passes when there is none, the
/// same way the watch-script tests do.
#[cfg(test)]
pub(crate) mod sh_check {
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::process::{Command, Output};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static NEXT: AtomicUsize = AtomicUsize::new(0);

    fn scratch_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "project-console-{label}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        dir
    }

    /// Fails the test when `sh -n` rejects the script's syntax.
    pub(crate) fn assert_parses(name: &str, body: &str) {
        let dir = scratch_dir("sh-syntax");
        let path = dir.join(name);
        std::fs::write(&path, body).expect("write script");
        let result = Command::new("sh").arg("-n").arg(&path).output();
        let _ = std::fs::remove_dir_all(&dir);
        let Ok(output) = result else {
            return;
        };
        assert!(
            output.status.success(),
            "{name} failed sh -n: {}\n{body}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    /// Stand-in for sudo: `-n` is refused for want of a password; `-S` reads
    /// one line from stdin, compares it with `$FAKE_SUDO_PASSWORD` and, when
    /// it matches, runs the command with `FAKE_ELEVATED=1` in its environment.
    const FAKE_SUDO: &str = r#"#!/bin/sh
while :; do
  case "$1" in
    -S) shift ;;
    -p) shift 2 ;;
    -n) echo "sudo: a password is required" >&2; exit 1 ;;
    *) break ;;
  esac
done
IFS= read -r given || given=""
if [ "$given" != "$FAKE_SUDO_PASSWORD" ]; then
  echo "Sorry, try again." >&2
  echo "sudo: 1 incorrect password attempt" >&2
  exit 1
fi
FAKE_ELEVATED=1
export FAKE_ELEVATED
exec "$@"
"#;

    /// Runs `script` under `sh` with the fake sudo first on PATH. `None`
    /// when the machine has no `sh` to run it with.
    pub(crate) fn run_with_fake_sudo(script: &str, accepted_password: &str) -> Option<Output> {
        let dir = scratch_dir("fake-sudo");
        let sudo = dir.join("sudo");
        std::fs::write(&sudo, FAKE_SUDO).expect("write fake sudo");
        // `set_permissions` cannot grant execute on Windows; sh's chmod can.
        let chmod = Command::new("sh")
            .arg("-c")
            .arg("chmod +x \"$0\"")
            .arg(&sudo)
            .output();
        if chmod.is_err() {
            let _ = std::fs::remove_dir_all(&dir);
            return None;
        }
        let script_path = dir.join("script.sh");
        std::fs::write(&script_path, script).expect("write script");
        let mut path = OsString::from(&dir);
        path.push(if cfg!(windows) { ";" } else { ":" });
        path.push(std::env::var_os("PATH").unwrap_or_default());
        let output = Command::new("sh")
            .arg(&script_path)
            .env("PATH", path)
            .env("FAKE_SUDO_PASSWORD", accepted_password)
            .output()
            .ok();
        let _ = std::fs::remove_dir_all(&dir);
        output
    }
}

#[cfg(test)]
mod tests {
    use super::sh_check::{assert_parses, run_with_fake_sudo};
    use super::{SUDO_REJECTED_MARKER, SudoCredential, sudo_prelude};

    /// A command that only succeeds once the fake sudo has run it.
    const NEEDS_ROOT: &str = r#"
if ctr sh -c '[ "$FAKE_ELEVATED" = 1 ]'; then echo ELEVATED; else echo REFUSED; fi
"#;

    #[test]
    fn the_prelude_parses_and_elevates_through_a_real_sh() {
        let script = format!("{}{NEEDS_ROOT}", sudo_prelude(Some("it's a $ecret `x`")));
        assert_parses("prelude.sh", &script);
        let Some(output) = run_with_fake_sudo(&script, "it's a $ecret `x`") else {
            return;
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        // The awkward password arrived at sudo intact, so the command ran.
        assert!(
            stdout.contains("ELEVATED"),
            "stdout: {stdout}\nstderr: {stderr}"
        );
        assert!(!stderr.contains(SUDO_REJECTED_MARKER), "{stderr}");
    }

    #[test]
    fn a_wrong_password_is_reported_with_the_marker_and_nothing_else_runs() {
        let script = format!("{}{NEEDS_ROOT}", sudo_prelude(Some("wrong")));
        let Some(output) = run_with_fake_sudo(&script, "right") else {
            return;
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stdout.contains("REFUSED"),
            "stdout: {stdout}\nstderr: {stderr}"
        );
        assert!(stderr.contains(SUDO_REJECTED_MARKER), "{stderr}");
    }

    #[test]
    fn without_a_password_sudo_is_asked_non_interactively_and_no_rejection_is_claimed() {
        let script = format!("{}{NEEDS_ROOT}", sudo_prelude(None));
        let Some(output) = run_with_fake_sudo(&script, "anything") else {
            return;
        };
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            stdout.contains("REFUSED"),
            "stdout: {stdout}\nstderr: {stderr}"
        );
        // "a password is required" is sudo asking, not sudo refusing.
        assert!(!stderr.contains(SUDO_REJECTED_MARKER), "{stderr}");
    }

    #[test]
    fn prelude_without_a_password_keeps_the_non_interactive_fallback() {
        let script = sudo_prelude(None);
        assert!(script.contains("PC_SUDO_PW=''"), "{script}");
        assert!(script.contains("sudo -n \"$@\" </dev/null"), "{script}");
        assert!(script.contains("sudo -S -p '' \"$@\""), "{script}");
        assert!(script.contains("ctr() {"), "{script}");
        assert!(script.contains("trap 'rm -f \"$pc_err\"' EXIT"), "{script}");
    }

    #[test]
    fn prelude_quotes_the_password_for_sh() {
        // A quote in the password must not end the literal early.
        let script = sudo_prelude(Some("it's $HOME `x`"));
        assert!(
            script.contains("PC_SUDO_PW='it'\\''s $HOME `x`'"),
            "{script}"
        );
        // The password only ever reaches sudo on stdin, not as an argument.
        assert!(
            script.contains("printf '%s\\n' \"$PC_SUDO_PW\" | LC_ALL=C sudo -S"),
            "{script}"
        );
        assert!(
            script.contains(&format!("echo '{SUDO_REJECTED_MARKER}' >&2")),
            "{script}"
        );
    }

    #[test]
    fn a_rejected_password_is_withheld_until_replaced() {
        let credential = SudoCredential::new(Some("pw".to_owned()));
        assert_eq!(credential.password().as_deref(), Some("pw"));
        assert!(!credential.is_rejected());

        credential.mark_rejected();
        assert_eq!(credential.password(), None);
        assert!(credential.is_rejected());
        // Still rejected: nothing new to try.
        credential.mark_rejected();
        assert!(credential.is_rejected());

        credential.replace(Some("new".to_owned()));
        assert_eq!(credential.password().as_deref(), Some("new"));
        assert!(!credential.is_rejected());

        credential.replace(None);
        assert_eq!(credential.password(), None);
        assert!(!credential.is_rejected());
        // Marking a missing password rejected is a no-op.
        credential.mark_rejected();
        assert!(!credential.is_rejected());
    }
}
