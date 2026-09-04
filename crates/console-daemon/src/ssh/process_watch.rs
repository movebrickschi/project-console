//! Remote process watches: identity, deploy/undeploy scripts, and output parse.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use console_proto::{HostProcessDetails, ProcessWatchKind};

use super::exec::posix_single_quote;

const INTERPRETERS: &[&str] = &[
    "java", "python", "python3", "node", "nodejs", "php", "ruby", "perl", "bash", "sh", "dash",
    "dotnet",
];

const WATCH_SH: &str = include_str!("watch.sh");

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct ResolvedWatch {
    pub kind: ProcessWatchKind,
    pub target: String,
    pub label: String,
}

#[derive(Clone, Debug)]
pub(crate) struct DeploySpec {
    pub resolved: ResolvedWatch,
    pub scope: Option<String>,
    pub host_name: String,
    pub host_address: String,
    pub channel_name: String,
    pub webhook: String,
    pub secret: Option<String>,
    pub send_test: bool,
}

/// One watch config to (re)write on the host during a credential sync.
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct SyncEntry {
    pub hash: String,
    pub body: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct DeployOk {
    pub hash: String,
    pub scope: Option<String>,
    /// Non-fatal remarks from the remote install (`linger-failed`, `cron-inactive`).
    pub notes: Vec<String>,
}

impl DeployOk {
    /// Human-readable warning to persist as the watch's `last_error`, if any.
    pub(crate) fn warning(&self) -> Option<String> {
        let messages: Vec<&str> = self
            .notes
            .iter()
            .filter_map(|note| match note.as_str() {
                "linger-failed" => {
                    Some("timer installed, but linger is off so a reboot may not resume the watch")
                }
                "cron-inactive" => {
                    Some("cron does not appear to be running on the host; the watch may never fire")
                }
                _ => None,
            })
            .collect();
        if messages.is_empty() {
            None
        } else {
            Some(messages.join("; "))
        }
    }
}

pub(crate) fn is_windows_os(os: Option<&str>) -> bool {
    os.is_some_and(|value| value.to_ascii_lowercase().contains("windows"))
}

pub(crate) fn resolve_watch_target(details: &HostProcessDetails) -> Result<ResolvedWatch, String> {
    if let Some(target) = container_target(details) {
        let label = details
            .managed
            .as_ref()
            .filter(|managed| managed.kind == "container")
            .map(|managed| managed.name.clone())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| target.clone());
        return Ok(ResolvedWatch {
            kind: ProcessWatchKind::Container,
            target,
            label,
        });
    }
    if let Some(unit) = systemd_unit(details) {
        let label = details.process.label.clone();
        return Ok(ResolvedWatch {
            kind: ProcessWatchKind::Systemd,
            target: unit,
            label: if label.is_empty() {
                details.process.command.clone()
            } else {
                label
            },
        });
    }
    exe_target(details)
}

pub(crate) fn watch_hash(kind: ProcessWatchKind, target: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in kind_key(kind)
        .bytes()
        .chain(std::iter::once(0))
        .chain(target.bytes())
    {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

pub(crate) fn parse_deploy_output(stdout: &str) -> Result<DeployOk, String> {
    let mut last_ok = None;
    let mut last_err = None;
    for line in stdout.lines() {
        let line = line.trim();
        if let Some(rest) = line.strip_prefix("OK ") {
            let mut parts = rest.split_whitespace();
            let hash = parts.next().unwrap_or_default().to_owned();
            let scope = parts.next().and_then(|value| {
                if value == "-" {
                    None
                } else {
                    Some(value.to_owned())
                }
            });
            let notes = parts.map(ToOwned::to_owned).collect();
            if !hash.is_empty() {
                last_ok = Some(DeployOk { hash, scope, notes });
            }
        } else if let Some(reason) = line.strip_prefix("E ") {
            last_err = Some(reason.trim().to_owned());
        }
    }
    if let Some(reason) = last_err {
        return Err(if reason.is_empty() {
            "remote watch deploy failed".to_owned()
        } else {
            reason
        });
    }
    last_ok.ok_or_else(|| "remote watch deploy produced no result".to_owned())
}

pub(crate) fn parse_action_output(stdout: &str, verb: &str) -> Result<(), String> {
    if stdout.lines().any(|line| line.trim() == "OK") {
        return Ok(());
    }
    if let Some(reason) = stdout
        .lines()
        .rev()
        .find_map(|line| line.trim().strip_prefix("E ").map(str::trim))
    {
        return Err(if reason.is_empty() {
            format!("remote watch {verb} failed")
        } else {
            reason.to_owned()
        });
    }
    Err(format!("remote watch {verb} produced no result"))
}

pub(crate) fn deploy_script(spec: &DeploySpec) -> String {
    let hash = watch_hash(spec.resolved.kind, &spec.resolved.target);
    let watch_b64 = STANDARD.encode(WATCH_SH.replace('\r', "").as_bytes());
    let webhook_q = posix_single_quote(&spec.webhook);
    let secret_q = posix_single_quote(spec.secret.as_deref().unwrap_or(""));
    let channel_q = posix_single_quote(&spec.channel_name);
    let kind = kind_key(spec.resolved.kind);
    let target_q = posix_single_quote(&spec.resolved.target);
    let label_q = posix_single_quote(&spec.resolved.label);
    let scope_q = posix_single_quote(spec.scope.as_deref().unwrap_or(""));
    let host_name_q = posix_single_quote(&spec.host_name);
    let host_addr_q = posix_single_quote(&spec.host_address);
    let test_flag = if spec.send_test { "1" } else { "0" };
    // The whole body lives in `main` so `sh -s` has consumed the entire script
    // before anything runs; child processes then inherit an exhausted stdin
    // instead of eating the remaining lines.
    format!(
        r##"
main() {{
hash={hash}
kind={kind}
target={target_q}
label={label_q}
scope={scope_q}
host_name={host_name_q}
host_addr={host_addr_q}
webhook={webhook_q}
secret={secret_q}
channel={channel_q}
send_test={test_flag}
dir="$HOME/.project-console/watch"
fail() {{
  echo "E $1"
  rm -f "$dir/$hash.conf.next" "$dir/watch.sh.next"
  if ! ls "$dir"/*.conf >/dev/null 2>&1; then
    rm -f "$dir/watch.sh" "$dir/.lockfile"
    rmdir "$dir/.lock" 2>/dev/null
    rmdir "$dir" 2>/dev/null
  fi
  exit 0
}}
mkdir -p "$dir" || {{ echo "E cannot create $dir"; exit 0; }}
chmod 700 "$dir"
umask 077
decode() {{ base64 -d 2>/dev/null || openssl base64 -d -A; }}
printf '%s' '{watch_b64}' | decode > "$dir/watch.sh.next" || fail "cannot write watch.sh"
[ -s "$dir/watch.sh.next" ] || fail "cannot decode watch.sh"
chmod 700 "$dir/watch.sh.next"
mv -f "$dir/watch.sh.next" "$dir/watch.sh" || fail "cannot install watch.sh"
if ! command -v curl >/dev/null 2>&1 && ! command -v wget >/dev/null 2>&1; then
  fail "curl or wget is required on the host"
fi
if [ "$kind" = "systemd" ] && [ -z "$scope" ]; then
  if [ "$(systemctl show "$target" --value -p LoadState 2>/dev/null)" = loaded ]; then
    scope=system
  elif [ "$(systemctl --user show "$target" --value -p LoadState 2>/dev/null)" = loaded ]; then
    scope=user
  else
    fail "systemd unit $target is not loaded in the system or user manager"
  fi
fi
shell_quote() {{
  printf "'%s'" "$(printf '%s' "$1" | sed "s/'/'\\\\''/g")"
}}
{{
  printf 'KIND=%s\n' "$(shell_quote "$kind")"
  printf 'TARGET=%s\n' "$(shell_quote "$target")"
  printf 'SCOPE=%s\n' "$(shell_quote "$scope")"
  printf 'LABEL=%s\n' "$(shell_quote "$label")"
  printf 'HOST_NAME=%s\n' "$(shell_quote "$host_name")"
  printf 'HOST_ADDR=%s\n' "$(shell_quote "$host_addr")"
  printf 'CHANNEL=%s\n' "$(shell_quote "$channel")"
  printf 'WEBHOOK=%s\n' "$(shell_quote "$webhook")"
  printf 'SECRET=%s\n' "$(shell_quote "$secret")"
}} > "$dir/$hash.conf.next" || fail "cannot write watch config"
absdir=$(cd "$dir" && pwd) || fail "cannot resolve watch dir"
probe=$(PC_WATCH_DIR="$absdir" PC_WATCH_PROBE="$absdir/$hash.conf.next" /bin/sh "$absdir/watch.sh" 2>/dev/null)
if [ "$probe" != up ]; then
  fail "the watch probe reports '${{probe:-nothing}}' for a running target; $(id -un 2>/dev/null) may lack access to systemctl, docker or /proc on this host"
fi
if [ "$send_test" = 1 ]; then
  if ! PC_WATCH_DIR="$absdir" PC_WATCH_TEST="$absdir/$hash.conf.next" /bin/sh "$absdir/watch.sh" >/dev/null 2>&1; then
    fail "DingTalk rejected the test message; check the webhook, the 'Project Console' keyword or the IP allow-list"
  fi
fi
mv -f "$dir/$hash.conf.next" "$dir/$hash.conf" || fail "cannot install watch config"
notes=""
install_cron() {{
  command -v crontab >/dev/null 2>&1 || return 1
  current=$(crontab -l 2>/dev/null || true)
  filtered=$(printf '%s\n' "$current" | awk 'BEGIN{{skip=0}} $0=="# project-console-watch"{{skip=1; next}} skip{{skip=0; next}} {{print}}')
  absdir_q=$(shell_quote "$absdir")
  printf '%s\n%s\n%s\n' "$filtered" "# project-console-watch" "* * * * * PC_WATCH_DIR=$absdir_q /bin/sh $absdir_q/watch.sh >/dev/null 2>&1" | crontab - || return 1
  if command -v pgrep >/dev/null 2>&1 && ! pgrep -x 'cron|crond|fcron' >/dev/null 2>&1; then
    notes="$notes cron-inactive"
  fi
  return 0
}}
install_timer() {{
  command -v systemctl >/dev/null 2>&1 || return 1
  mkdir -p "$HOME/.config/systemd/user" || return 1
  printf '%s\n' "[Unit]
Description=Project Console process watch
[Service]
Type=oneshot
Environment=\"PC_WATCH_DIR=$absdir\"
ExecStart=/bin/sh \"$absdir/watch.sh\"
" > "$HOME/.config/systemd/user/project-console-watch.service" || return 1
  printf '%s\n' "[Unit]
Description=Project Console process watch
[Timer]
OnCalendar=*:*:00
Persistent=true
[Install]
WantedBy=timers.target
" > "$HOME/.config/systemd/user/project-console-watch.timer" || return 1
  systemctl --user daemon-reload >/dev/null 2>&1 || true
  systemctl --user enable --now project-console-watch.timer >/dev/null 2>&1 || return 1
  if command -v loginctl >/dev/null 2>&1; then
    loginctl enable-linger "$(id -un)" >/dev/null 2>&1 || notes="$notes linger-failed"
  else
    notes="$notes linger-failed"
  fi
  return 0
}}
if ! install_cron && ! install_timer; then
  rm -f "$dir/$hash.conf" "$dir/$hash.state"
  fail "neither crontab nor systemd --user could schedule the watch"
fi
scope_out="-"
[ -n "$scope" ] && scope_out="$scope"
echo "OK $hash $scope_out$notes"
}}
main
"##
    )
}

/// Everything one `<hash>.conf` on the host records about a watch.
#[derive(Clone, Copy, Debug)]
pub(crate) struct WatchConf<'a> {
    pub kind: ProcessWatchKind,
    pub target: &'a str,
    pub scope: Option<&'a str>,
    pub label: &'a str,
    pub host_name: &'a str,
    pub host_address: &'a str,
    pub channel_name: &'a str,
    pub webhook: &'a str,
    pub secret: Option<&'a str>,
}

/// Renders one `<hash>.conf`. Used by the credential sync, where the scope is
/// already known; the deploy script builds its own because it may still have to
/// discover whether a unit is a system or user one.
pub(crate) fn watch_conf_body(conf: &WatchConf<'_>) -> String {
    let fields = [
        ("KIND", kind_key(conf.kind)),
        ("TARGET", conf.target),
        ("SCOPE", conf.scope.unwrap_or("")),
        ("LABEL", conf.label),
        ("HOST_NAME", conf.host_name),
        ("HOST_ADDR", conf.host_address),
        ("CHANNEL", conf.channel_name),
        ("WEBHOOK", conf.webhook),
        ("SECRET", conf.secret.unwrap_or("")),
    ];
    fields
        .iter()
        .map(|(key, value)| format!("{key}={}\n", posix_single_quote(value)))
        .collect()
}

pub(crate) fn undeploy_script(hash: &str) -> String {
    let hash_q = posix_single_quote(hash);
    format!(
        r##"
main() {{
hash={hash_q}
dir="$HOME/.project-console/watch"
rm -f "$dir/$hash.conf" "$dir/$hash.conf.next" "$dir/$hash.state"
if ls "$dir"/*.conf >/dev/null 2>&1; then
  echo OK
  exit 0
fi
if command -v crontab >/dev/null 2>&1; then
  current=$(crontab -l 2>/dev/null || true)
  filtered=$(printf '%s\n' "$current" | awk 'BEGIN{{skip=0}} $0=="# project-console-watch"{{skip=1; next}} skip{{skip=0; next}} {{print}}')
  if [ -n "$(printf '%s' "$filtered" | tr -d '[:space:]')" ]; then
    printf '%s\n' "$filtered" | crontab - || true
  else
    crontab -r >/dev/null 2>&1 || true
  fi
fi
if command -v systemctl >/dev/null 2>&1; then
  systemctl --user disable --now project-console-watch.timer >/dev/null 2>&1 || true
  rm -f "$HOME/.config/systemd/user/project-console-watch.timer" "$HOME/.config/systemd/user/project-console-watch.service"
  systemctl --user daemon-reload >/dev/null 2>&1 || true
fi
rm -f "$dir/common.env" "$dir/watch.sh" "$dir/watch.sh.next" "$dir/.lockfile"
rmdir "$dir/.lock" 2>/dev/null || true
rmdir "$dir" 2>/dev/null || true
echo OK
}}
main
"##
    )
}

/// Rewrites every known watch config so channel edits made while the host was
/// offline reach it. Configs the daemon does not know about are left alone.
pub(crate) fn sync_confs_script(entries: &[SyncEntry]) -> String {
    let writes: String = entries
        .iter()
        .map(|entry| {
            let body_b64 = STANDARD.encode(entry.body.as_bytes());
            let hash = &entry.hash;
            format!("write_conf {hash} '{body_b64}'\n",)
        })
        .collect();
    format!(
        r##"
main() {{
dir="$HOME/.project-console/watch"
if [ ! -d "$dir" ]; then
  echo OK
  exit 0
fi
umask 077
failed=0
write_conf() {{
  hash=$1
  printf '%s' "$2" | {{ base64 -d 2>/dev/null || openssl base64 -d -A; }} > "$dir/$hash.conf.next" || {{ failed=1; return; }}
  [ -s "$dir/$hash.conf.next" ] || {{ rm -f "$dir/$hash.conf.next"; failed=1; return; }}
  mv -f "$dir/$hash.conf.next" "$dir/$hash.conf" || failed=1
}}
{writes}if [ "$failed" = 1 ]; then
  echo "E could not refresh every watch config"
  exit 0
fi
echo OK
}}
main
"##
    )
}

fn kind_key(kind: ProcessWatchKind) -> &'static str {
    match kind {
        ProcessWatchKind::Systemd => "systemd",
        ProcessWatchKind::Container => "container",
        ProcessWatchKind::Exe => "exe",
    }
}

fn container_target(details: &HostProcessDetails) -> Option<String> {
    let id = details
        .process
        .container_id
        .as_deref()
        .filter(|value| !value.is_empty())?;
    let name = details
        .managed
        .as_ref()
        .filter(|managed| managed.kind == "container")
        .map(|managed| managed.name.as_str())
        .filter(|name| !name.is_empty());
    match name {
        Some(name) if name != id && !is_hex_id(name) => Some(name.to_owned()),
        _ => Some(id.to_owned()),
    }
}

fn systemd_unit(details: &HostProcessDetails) -> Option<String> {
    if details
        .process
        .container_id
        .as_deref()
        .is_some_and(|id| !id.is_empty())
    {
        return None;
    }
    let from_managed = details
        .managed
        .as_ref()
        .filter(|managed| managed.kind == "systemd")
        .map(|managed| managed.name.as_str());
    let from_process = details.process.unit.as_deref();
    [from_managed, from_process]
        .into_iter()
        .flatten()
        .find(|name| is_watchable_unit(name))
        .map(ToOwned::to_owned)
}

/// `user@UID.service` is the per-user manager every user unit lives under; it
/// stays active for as long as the user has a session, so it never says
/// anything about the process itself.
fn is_watchable_unit(name: &str) -> bool {
    name.ends_with(".service") && name != ".service" && !name.starts_with("user@")
}

fn exe_target(details: &HostProcessDetails) -> Result<ResolvedWatch, String> {
    let exe = details
        .exe
        .as_deref()
        .map(str::trim)
        .filter(|value| value.starts_with('/'));
    let Some(exe) = exe else {
        return Err(
            "this process has no stable systemd unit, container, or absolute exe to watch"
                .to_owned(),
        );
    };
    let cwd = details
        .cwd
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    // "/" is where most daemons sit, so it cannot tell two of them apart; it is
    // only good enough for a non-interpreter that has nothing better.
    let strong_cwd = cwd.filter(|value| *value != "/");
    let disc = first_discriminator(&details.full_command, exe);
    let comm = comm_of(exe);
    let interpreter = INTERPRETERS.contains(&comm);
    let extra = strong_cwd.map(ToOwned::to_owned).or(disc).or_else(|| {
        if interpreter {
            None
        } else {
            cwd.map(ToOwned::to_owned)
        }
    });
    let Some(extra) = extra else {
        return Err(if interpreter {
            "interpreter processes need a working directory or extra argument so the watch does not match every similar process".to_owned()
        } else {
            "this executable has no working directory or extra argument to tell it apart after a restart".to_owned()
        });
    };
    let target = format!("{exe}\n{extra}");
    let label = if details.process.label.is_empty() {
        comm.to_owned()
    } else {
        details.process.label.clone()
    };
    Ok(ResolvedWatch {
        kind: ProcessWatchKind::Exe,
        target,
        label,
    })
}

fn first_discriminator(full_command: &str, exe: &str) -> Option<String> {
    let mut parts = full_command.split_whitespace();
    let _ = parts.next();
    for part in parts {
        if part.starts_with('-') {
            continue;
        }
        let base = comm_of(part);
        if INTERPRETERS.contains(&base) {
            continue;
        }
        if part == exe {
            continue;
        }
        return Some(part.to_owned());
    }
    None
}

fn comm_of(path: &str) -> &str {
    path.rsplit('/')
        .next()
        .filter(|part| !part.is_empty())
        .unwrap_or(path)
}

fn is_hex_id(value: &str) -> bool {
    let len = value.len();
    (len == 12 || len >= 64) && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use console_proto::{
        HostManagedStatus, HostProcess, HostProcessDetails, ProcessFamily, ProcessWatchKind,
    };

    use super::{
        DeployOk, DeploySpec, ResolvedWatch, SyncEntry, WatchConf, deploy_script, is_windows_os,
        parse_deploy_output, resolve_watch_target, sync_confs_script, undeploy_script,
        watch_conf_body, watch_hash,
    };

    fn process(overrides: impl FnOnce(&mut HostProcess)) -> HostProcess {
        let mut process = HostProcess {
            pid: 42,
            ppid: Some(1),
            user: "root".to_owned(),
            cpu_percent_milli: 0,
            mem_percent_milli: 0,
            rss_bytes: 0,
            state: "S".to_owned(),
            etime_secs: Some(10),
            command: "nginx".to_owned(),
            kind: "nginx".to_owned(),
            family: ProcessFamily::Web,
            label: "Nginx".to_owned(),
            name: None,
            program: None,
            image: None,
            container_id: None,
            unit: None,
        };
        overrides(&mut process);
        process
    }

    fn details(
        process: HostProcess,
        exe: Option<&str>,
        cwd: Option<&str>,
        full_command: &str,
        managed: Option<HostManagedStatus>,
    ) -> HostProcessDetails {
        HostProcessDetails {
            process,
            full_command: full_command.to_owned(),
            cwd: cwd.map(ToOwned::to_owned),
            exe: exe.map(ToOwned::to_owned),
            env: BTreeMap::new(),
            log_paths: Vec::new(),
            listen_addresses: Vec::new(),
            image: None,
            threads: None,
            connection_count: None,
            config_paths: Vec::new(),
            mounts: Vec::new(),
            managed,
        }
    }

    #[test]
    fn prefers_stable_container_name_over_unit() {
        let process = process(|item| {
            item.container_id = Some("0123456789ab".to_owned());
            item.unit = Some("docker.service".to_owned());
        });
        let resolved = resolve_watch_target(&details(
            process,
            Some("/usr/sbin/nginx"),
            Some("/"),
            "/usr/sbin/nginx",
            Some(HostManagedStatus {
                kind: "container".to_owned(),
                name: "web".to_owned(),
                state: Some("running".to_owned()),
                sub_state: None,
                restarts: None,
                exit_status: None,
                enabled: None,
                fragment_path: None,
                started_at: None,
                health: None,
            }),
        ))
        .expect("container watch");
        assert_eq!(resolved.kind, ProcessWatchKind::Container);
        assert_eq!(resolved.target, "web");
    }

    #[test]
    fn treats_hex_managed_name_as_container_id() {
        let process = process(|item| item.container_id = Some("0123456789ab".to_owned()));
        let resolved = resolve_watch_target(&details(
            process,
            None,
            None,
            "nginx",
            Some(HostManagedStatus {
                kind: "container".to_owned(),
                name: "0123456789ab".to_owned(),
                state: None,
                sub_state: None,
                restarts: None,
                exit_status: None,
                enabled: None,
                fragment_path: None,
                started_at: None,
                health: None,
            }),
        ))
        .expect("id watch");
        assert_eq!(resolved.target, "0123456789ab");
    }

    #[test]
    fn watches_systemd_unit() {
        let process = process(|item| item.unit = Some("nginx.service".to_owned()));
        let resolved = resolve_watch_target(&details(
            process,
            Some("/usr/sbin/nginx"),
            Some("/"),
            "/usr/sbin/nginx",
            Some(HostManagedStatus {
                kind: "systemd".to_owned(),
                name: "nginx.service".to_owned(),
                state: Some("active".to_owned()),
                sub_state: None,
                restarts: None,
                exit_status: None,
                enabled: None,
                fragment_path: None,
                started_at: None,
                health: None,
            }),
        ))
        .expect("unit watch");
        assert_eq!(resolved.kind, ProcessWatchKind::Systemd);
        assert_eq!(resolved.target, "nginx.service");
    }

    #[test]
    fn rejects_bare_interpreters() {
        let process = process(|_| {});
        let error = resolve_watch_target(&details(
            process,
            Some("/usr/bin/java"),
            None,
            "/usr/bin/java",
            None,
        ))
        .expect_err("bare java");
        assert!(error.contains("interpreter"));
    }

    #[test]
    fn root_cwd_does_not_count_as_a_discriminator_for_interpreters() {
        let error = resolve_watch_target(&details(
            process(|_| {}),
            Some("/usr/bin/java"),
            Some("/"),
            "/usr/bin/java",
            None,
        ))
        .expect_err("java at /");
        assert!(error.contains("interpreter"));

        let resolved = resolve_watch_target(&details(
            process(|_| {}),
            Some("/usr/bin/java"),
            Some("/"),
            "/usr/bin/java -jar /opt/app/app.jar",
            None,
        ))
        .expect("jar beats /");
        assert_eq!(resolved.target, "/usr/bin/java\n/opt/app/app.jar");

        let daemon = resolve_watch_target(&details(
            process(|_| {}),
            Some("/usr/sbin/nginx"),
            Some("/"),
            "/usr/sbin/nginx",
            None,
        ))
        .expect("single-instance daemon at /");
        assert_eq!(daemon.target, "/usr/sbin/nginx\n/");
    }

    #[test]
    fn skips_the_per_user_manager_unit() {
        let process = process(|item| item.unit = Some("user@1000.service".to_owned()));
        let resolved = resolve_watch_target(&details(
            process,
            Some("/usr/bin/java"),
            Some("/opt/app"),
            "/usr/bin/java -jar app.jar",
            Some(HostManagedStatus {
                kind: "systemd".to_owned(),
                name: "user@1000.service".to_owned(),
                state: Some("active".to_owned()),
                sub_state: None,
                restarts: None,
                exit_status: None,
                enabled: None,
                fragment_path: None,
                started_at: None,
                health: None,
            }),
        ))
        .expect("falls back to exe");
        assert_eq!(resolved.kind, ProcessWatchKind::Exe);
        assert_eq!(resolved.target, "/usr/bin/java\n/opt/app");
    }

    #[test]
    fn accepts_java_with_jar_argument() {
        let process = process(|_| {});
        let resolved = resolve_watch_target(&details(
            process,
            Some("/usr/bin/java"),
            None,
            "/usr/bin/java -jar /opt/app/app.jar",
            None,
        ))
        .expect("jar watch");
        assert_eq!(resolved.kind, ProcessWatchKind::Exe);
        assert_eq!(resolved.target, "/usr/bin/java\n/opt/app/app.jar");
    }

    #[test]
    fn hashes_are_stable_and_distinct() {
        assert_eq!(
            watch_hash(ProcessWatchKind::Systemd, "nginx.service"),
            watch_hash(ProcessWatchKind::Systemd, "nginx.service")
        );
        assert_ne!(
            watch_hash(ProcessWatchKind::Systemd, "nginx.service"),
            watch_hash(ProcessWatchKind::Container, "nginx.service")
        );
    }

    #[test]
    fn detects_windows_os() {
        assert!(is_windows_os(Some("Windows 10.0.19045")));
        assert!(!is_windows_os(Some("Ubuntu 22.04")));
        assert!(!is_windows_os(None));
    }

    #[test]
    fn parses_deploy_ok_and_errors() {
        let ok =
            parse_deploy_output("noise\nOK deadbeefcafebabe system linger-failed\n").expect("ok");
        assert_eq!(
            ok,
            DeployOk {
                hash: "deadbeefcafebabe".to_owned(),
                scope: Some("system".to_owned()),
                notes: vec!["linger-failed".to_owned()],
            }
        );
        assert!(ok.warning().expect("warning").contains("linger"));
        let plain = parse_deploy_output("OK abc -\n").expect("ok");
        assert_eq!(plain.scope, None);
        assert_eq!(plain.warning(), None);
        assert_eq!(
            parse_deploy_output("OK abc -\nE crontab install failed\n").unwrap_err(),
            "crontab install failed"
        );
    }

    #[test]
    fn scripts_run_from_a_function_so_stdin_is_drained_first() {
        let deploy = deploy_script(&DeploySpec {
            resolved: ResolvedWatch {
                kind: ProcessWatchKind::Systemd,
                target: "nginx.service".to_owned(),
                label: "Nginx".to_owned(),
            },
            scope: None,
            host_name: "box".to_owned(),
            host_address: "10.0.0.1:22".to_owned(),
            channel_name: "运维群".to_owned(),
            webhook: "https://oapi.dingtalk.com/robot/send?access_token=a&b".to_owned(),
            secret: Some("it's".to_owned()),
            send_test: true,
        });
        assert!(deploy.trim_start().starts_with("main() {"), "{deploy}");
        assert!(deploy.trim_end().ends_with("\nmain"), "{deploy}");
        assert!(deploy.contains("PC_WATCH_PROBE="), "{deploy}");
        assert!(deploy.contains("PC_WATCH_TEST="), "{deploy}");
        assert!(!deploy.contains('\r'), "{deploy}");
        assert!(undeploy_script("abc").trim_end().ends_with("\nmain"));
        let sync = sync_confs_script(&[SyncEntry {
            hash: "abc".to_owned(),
            body: "KIND='exe'\n".to_owned(),
        }]);
        assert!(sync.trim_end().ends_with("\nmain"), "{sync}");
        assert!(sync.contains("write_conf abc "), "{sync}");
    }

    #[test]
    fn watch_conf_carries_its_own_webhook_and_quotes_every_value() {
        let body = watch_conf_body(&WatchConf {
            kind: ProcessWatchKind::Systemd,
            target: "nginx.service",
            scope: Some("system"),
            label: "Nginx",
            host_name: "it's a box",
            host_address: "10.0.0.1:22",
            channel_name: "运维群",
            webhook: "https://oapi.dingtalk.com/robot/send?access_token=a&b",
            secret: Some("s'q"),
        });
        assert!(body.contains("KIND='systemd'\n"), "{body}");
        assert!(body.contains("HOST_NAME='it'\\''s a box'\n"), "{body}");
        assert!(
            body.contains("WEBHOOK='https://oapi.dingtalk.com/robot/send?access_token=a&b'\n"),
            "{body}"
        );
        assert!(body.contains("SECRET='s'\\''q'\n"), "{body}");
        // An absent secret still emits the key so a stale value cannot survive.
        let bare = watch_conf_body(&WatchConf {
            kind: ProcessWatchKind::Exe,
            target: "/usr/bin/x\n/opt",
            scope: None,
            label: "X",
            host_name: "box",
            host_address: "h:22",
            channel_name: "群",
            webhook: "https://x.dingtalk.com/robot/send",
            secret: None,
        });
        assert!(bare.contains("SECRET=''\n"), "{bare}");
        assert!(bare.contains("SCOPE=''\n"), "{bare}");
    }

    /// Parses every generated script with a real `sh -n`; skipped where no
    /// POSIX shell is on PATH.
    #[test]
    fn generated_scripts_parse_under_posix_sh() {
        let deploy = deploy_script(&DeploySpec {
            resolved: ResolvedWatch {
                kind: ProcessWatchKind::Exe,
                target: "/usr/bin/java\n/opt/app/app.jar".to_owned(),
                label: "Java".to_owned(),
            },
            scope: None,
            host_name: "it's a box".to_owned(),
            host_address: "10.0.0.1:22".to_owned(),
            channel_name: "运维群 'A'".to_owned(),
            webhook: "https://oapi.dingtalk.com/robot/send?access_token=a&b".to_owned(),
            secret: Some("s'q".to_owned()),
            send_test: true,
        });
        let sync = sync_confs_script(&[
            SyncEntry {
                hash: "aaaa".to_owned(),
                body: watch_conf_body(&WatchConf {
                    kind: ProcessWatchKind::Systemd,
                    target: "nginx.service",
                    scope: Some("system"),
                    label: "Nginx",
                    host_name: "box",
                    host_address: "h:22",
                    channel_name: "群",
                    webhook: "https://x.dingtalk.com/robot/send",
                    secret: Some("s'q"),
                }),
            },
            SyncEntry {
                hash: "bbbb".to_owned(),
                body: watch_conf_body(&WatchConf {
                    kind: ProcessWatchKind::Exe,
                    target: "/usr/bin/java\n/opt/app",
                    scope: None,
                    label: "Java",
                    host_name: "box",
                    host_address: "h:22",
                    channel_name: "群",
                    webhook: "https://x.dingtalk.com/robot/send",
                    secret: None,
                }),
            },
        ]);
        let scripts = [
            ("watch.sh", super::WATCH_SH.replace('\r', "")),
            ("deploy.sh", deploy),
            ("undeploy.sh", undeploy_script("deadbeef")),
            ("sync.sh", sync),
        ];
        let dir = std::env::temp_dir().join(format!(
            "project-console-watch-scripts-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        for (name, body) in &scripts {
            let path = dir.join(name);
            std::fs::write(&path, body).expect("write script");
            let result = std::process::Command::new("sh")
                .arg("-n")
                .arg(&path)
                .output();
            let output = match result {
                Ok(output) => output,
                Err(_) => {
                    let _ = std::fs::remove_dir_all(&dir);
                    return;
                }
            };
            assert!(
                output.status.success(),
                "{name} failed sh -n: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
