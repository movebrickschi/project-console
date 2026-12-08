//! One-shot inspect of a remote pid: cmdline, cwd, verified logs, listen ports.

use std::collections::{BTreeMap, HashSet};
use std::time::Duration;

use console_proto::{
    HostContainerDetails, HostLogSource, HostManagedStatus, HostProcess, HostProcessDetails,
};

use super::elevate::{SUDO_REJECTED_MARKER, SUDO_REJECTED_NOTICE, ScriptRunner, sudo_prelude};
use super::exec::{ExecOutput, posix_single_quote};
use super::process_kind::{classify, display_name, program_of};

const ENV_ALLOW: &[&str] = &[
    "PWD",
    "HOME",
    "USER",
    "JAVA_HOME",
    "CATALINA_HOME",
    "CATALINA_BASE",
    "LOG_PATH",
    "LOGGING_FILE_NAME",
    "SPRING_PROFILES_ACTIVE",
];

pub(crate) async fn inspect_process(
    runner: &ScriptRunner,
    process: &HostProcess,
) -> Result<HostProcessDetails, String> {
    let pid = process.pid;
    let output = runner
        .run(|sudo| inspect_script(pid, sudo), Duration::from_secs(8))
        .await?;
    if output.status != 0 {
        let stderr = output.stderr_text();
        let reason = stderr.trim();
        return Err(if reason.is_empty() {
            format!("inspect {pid} failed with status {}", output.status)
        } else {
            reason.to_owned()
        });
    }
    parse_inspect(process, &output.stdout_text())
}

pub(crate) async fn restart_process(runner: &ScriptRunner, pid: u32) -> Result<String, String> {
    run_control(runner, |sudo| restart_script(pid, sudo), pid, "restart").await
}

fn restart_script(pid: u32, sudo: Option<&str>) -> String {
    let pid_q = posix_single_quote(&pid.to_string());
    let extract = cgroup_extract_script();
    let ctr = sudo_prelude(sudo);
    format!(
        r#"
pid={pid_q}
proc=/proc/$pid
if [ ! -d "$proc" ]; then
  echo "E gone"
  exit 0
fi
{extract}
{ctr}
if [ -n "$cid" ]; then
  if command -v docker >/dev/null 2>&1 && ctr docker restart "$cid" >/dev/null; then
    echo "OK docker"
    exit 0
  fi
  if command -v podman >/dev/null 2>&1 && ctr podman restart "$cid" >/dev/null; then
    echo "OK podman"
    exit 0
  fi
  echo "E no docker/podman to restart container $cid"
  exit 1
fi
if [ -n "$unit" ]; then
  if command -v systemctl >/dev/null 2>&1 && ctr systemctl restart "$unit"; then
    echo "OK systemd"
    exit 0
  fi
  if command -v systemctl >/dev/null 2>&1 && systemctl --user restart "$unit"; then
    echo "OK systemd-user"
    exit 0
  fi
  echo "E systemctl restart $unit failed"
  exit 1
fi
echo "E none"
exit 1
"#
    )
}

pub(crate) async fn inspect_container(
    runner: &ScriptRunner,
    container_id: &str,
) -> Result<HostContainerDetails, String> {
    let output = runner
        .run(
            |sudo| container_inspect_script(container_id, sudo),
            Duration::from_secs(8),
        )
        .await?;
    Ok(parse_container_inspect(container_id, &output.stdout_text()))
}

pub(crate) async fn restart_container(
    runner: &ScriptRunner,
    container_id: &str,
) -> Result<String, String> {
    run_named_control(
        runner,
        |sudo| container_action_script("restart", container_id, sudo),
        &format!("restart container {container_id}"),
    )
    .await
}

pub(crate) async fn stop_process(runner: &ScriptRunner, pid: u32) -> Result<String, String> {
    run_control(runner, |sudo| stop_script(pid, sudo), pid, "stop").await
}

pub(crate) async fn reload_process(runner: &ScriptRunner, pid: u32) -> Result<String, String> {
    run_control(runner, |sudo| reload_script(pid, sudo), pid, "reload").await
}

pub(crate) async fn stop_container(
    runner: &ScriptRunner,
    container_id: &str,
) -> Result<String, String> {
    run_named_control(
        runner,
        |sudo| container_action_script("stop", container_id, sudo),
        &format!("stop container {container_id}"),
    )
    .await
}

/// `docker/podman <action> <id>` for a container known only by id.
fn container_action_script(action: &str, container_id: &str, sudo: Option<&str>) -> String {
    let cid = posix_single_quote(container_id);
    let ctr = sudo_prelude(sudo);
    format!(
        r#"
cid={cid}
{ctr}
if command -v docker >/dev/null 2>&1 && ctr docker {action} "$cid" >/dev/null; then
  echo "OK docker"
  exit 0
fi
if command -v podman >/dev/null 2>&1 && ctr podman {action} "$cid" >/dev/null; then
  echo "OK podman"
  exit 0
fi
echo "E no docker/podman to {action} container $cid"
exit 1
"#
    )
}

pub(crate) async fn tail_log(
    runner: &ScriptRunner,
    source: HostLogSource,
    target: &str,
    lines: u32,
) -> Result<String, String> {
    let target = validate_log_target(source, target)?;
    let lines = if lines == 0 {
        200
    } else {
        lines.clamp(20, 2_000)
    };
    let output = runner
        .run(
            |sudo| tail_script(source, &target, lines, sudo),
            Duration::from_secs(12),
        )
        .await?;
    let stdout = output.stdout_text();
    if let Some(reason) = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("E "))
    {
        return Err(describe_refusal(&output, reason.trim()));
    }
    if output.status != 0 {
        let stderr = output.stderr_text();
        let reason = stderr.trim();
        return Err(if reason.is_empty() {
            format!("tail log failed with status {}", output.status)
        } else {
            reason.to_owned()
        });
    }
    Ok(clip_log(stdout))
}

/// The error to show for a script that ended on an `E` line. When the script
/// got as far as sudo and sudo turned the stored password down, that is the
/// real reason, whatever generic excuse the script printed after it.
fn describe_refusal(output: &ExecOutput, reason: &str) -> String {
    if output.sudo_rejected() {
        SUDO_REJECTED_NOTICE.to_owned()
    } else {
        reason.to_owned()
    }
}

async fn run_control(
    runner: &ScriptRunner,
    build: impl FnOnce(Option<&str>) -> String,
    pid: u32,
    action: &str,
) -> Result<String, String> {
    let output = runner.run(build, Duration::from_secs(30)).await?;
    let stdout = output.stdout_text();
    if stdout
        .lines()
        .any(|line| line.trim() == "E gone" || line.trim().starts_with("E gone"))
    {
        return Err(format!("process {pid} is gone"));
    }
    if let Some(ok) = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("OK "))
    {
        return Ok(ok.trim().to_owned());
    }
    if let Some(reason) = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("E "))
    {
        let reason = reason.trim();
        return Err(if reason == "none" {
            format!("process {pid} has no container or systemd unit to {action}")
        } else {
            describe_refusal(&output, reason)
        });
    }
    if output.status != 0 {
        let stderr = output.stderr_text();
        let reason = stderr.trim();
        return Err(if reason.is_empty() {
            format!("{action} {pid} failed with status {}", output.status)
        } else {
            reason.to_owned()
        });
    }
    Err(format!("{action} {pid} produced no result"))
}

async fn run_named_control(
    runner: &ScriptRunner,
    build: impl FnOnce(Option<&str>) -> String,
    label: &str,
) -> Result<String, String> {
    let output = runner.run(build, Duration::from_secs(30)).await?;
    let stdout = output.stdout_text();
    if let Some(ok) = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("OK "))
    {
        return Ok(ok.trim().to_owned());
    }
    if let Some(reason) = stdout
        .lines()
        .find_map(|line| line.trim().strip_prefix("E "))
    {
        return Err(describe_refusal(&output, reason.trim()));
    }
    let stderr = output.stderr_text();
    Err(if stderr.trim().is_empty() {
        format!("{label} failed")
    } else {
        stderr.trim().to_owned()
    })
}

/// Shell prelude that sets `cid` and `unit` from `$proc/cgroup`.
///
/// The unit is the deepest `.service` segment of the first cgroup line that
/// has one, skipping the `user@UID.service` manager — the same rule as
/// [`super::process_kind::parse_unit`], so the daemon and the remote script
/// agree on what "restart" will touch. It also points `systemctl --user` at
/// the login's bus, which an SSH exec channel does not inherit.
fn cgroup_extract_script() -> &'static str {
    r#"
cid=$(awk '
  function take(s, i, c, hex) {
    hex=""
    for (i=1; i<=length(s); i++) {
      c=tolower(substr(s,i,1))
      if (index("0123456789abcdef", c)==0) break
      hex=hex c
    }
    if (length(hex)>=12) { print substr(hex,1,12); return 1 }
    return 0
  }
  {
    if (match($0, /docker-[0-9a-f]+/) && take(substr($0, RSTART+7))) exit
    if (match($0, /\/docker\/[0-9a-f]+/) && take(substr($0, RSTART+8))) exit
    if (match($0, /libpod-[0-9a-f]+/) && take(substr($0, RSTART+7))) exit
    if (match($0, /\/libpod\/[0-9a-f]+/) && take(substr($0, RSTART+8))) exit
    if (match($0, /crio-[0-9a-f]+/) && take(substr($0, RSTART+5))) exit
    if (match($0, /\/crio\/[0-9a-f]+/) && take(substr($0, RSTART+6))) exit
    if (match($0, /cri-containerd-[0-9a-f]+/) && take(substr($0, RSTART+15))) exit
  }
' "$proc/cgroup" 2>/dev/null)
unit=$(awk '{
  n = split($0, segs, "/")
  for (i = n; i >= 1; i--) {
    if (segs[i] ~ /\.service$/ && segs[i] !~ /^user@/) { print segs[i]; exit }
  }
}' "$proc/cgroup" 2>/dev/null)
if [ -z "$XDG_RUNTIME_DIR" ]; then
  uid=$(id -u 2>/dev/null)
  if [ -n "$uid" ] && [ -d "/run/user/$uid" ]; then
    export XDG_RUNTIME_DIR="/run/user/$uid"
  fi
fi
"#
}

fn stop_script(pid: u32, sudo: Option<&str>) -> String {
    let pid_q = posix_single_quote(&pid.to_string());
    let extract = cgroup_extract_script();
    let ctr = sudo_prelude(sudo);
    format!(
        r#"
pid={pid_q}
proc=/proc/$pid
if [ ! -d "$proc" ]; then
  echo "E gone"
  exit 0
fi
{extract}
{ctr}
if [ -n "$cid" ]; then
  if command -v docker >/dev/null 2>&1 && ctr docker stop "$cid" >/dev/null; then
    echo "OK docker"
    exit 0
  fi
  if command -v podman >/dev/null 2>&1 && ctr podman stop "$cid" >/dev/null; then
    echo "OK podman"
    exit 0
  fi
  echo "E no docker/podman to stop container $cid"
  exit 1
fi
if [ -n "$unit" ]; then
  if command -v systemctl >/dev/null 2>&1 && ctr systemctl stop "$unit"; then
    echo "OK systemd"
    exit 0
  fi
  if command -v systemctl >/dev/null 2>&1 && systemctl --user stop "$unit"; then
    echo "OK systemd-user"
    exit 0
  fi
  echo "E systemctl stop $unit failed"
  exit 1
fi
echo "E none"
exit 1
"#
    )
}

fn reload_script(pid: u32, sudo: Option<&str>) -> String {
    let pid_q = posix_single_quote(&pid.to_string());
    let extract = cgroup_extract_script();
    let ctr = sudo_prelude(sudo);
    format!(
        r#"
pid={pid_q}
proc=/proc/$pid
if [ ! -d "$proc" ]; then
  echo "E gone"
  exit 0
fi
{extract}
{ctr}
comm=$(tr -d '\n' < "$proc/comm" 2>/dev/null | tr '[:upper:]' '[:lower:]')
if [ -n "$unit" ] && command -v systemctl >/dev/null 2>&1; then
  if ctr systemctl reload "$unit"; then
    echo "OK systemd"
    exit 0
  fi
  if systemctl --user reload "$unit"; then
    echo "OK systemd-user"
    exit 0
  fi
fi
case "$comm" in
  nginx|openresty)
    ctr kill -s HUP "$pid" && echo "OK hup" && exit 0
    ;;
  httpd|apache2|lighttpd)
    ctr kill -s HUP "$pid" && echo "OK hup" && exit 0
    ;;
  caddy)
    ctr kill -s USR1 "$pid" && echo "OK usr1" && exit 0
    ;;
esac
if [ -n "$unit" ]; then
  echo "E systemctl reload $unit failed"
  exit 1
fi
echo "E none"
exit 1
"#
    )
}

fn tail_script(source: HostLogSource, target: &str, lines: u32, sudo: Option<&str>) -> String {
    let target_q = posix_single_quote(target);
    let ctr = sudo_prelude(sudo);
    match source {
        // A log the login user may not read (nginx's, a container's json
        // file) is read through sudo; only when that fails too is the
        // refusal reported.
        HostLogSource::File => format!(
            r#"
path={target_q}
{ctr}
if [ ! -e "$path" ]; then
  echo "E missing"
  exit 1
fi
if [ -d "$path" ]; then
  echo "E directory"
  exit 1
fi
if [ -r "$path" ]; then
  tail -n {lines} -- "$path"
  exit $?
fi
pc_sudo tail -n {lines} -- "$path" && exit 0
echo "E permission"
exit 1
"#
        ),
        HostLogSource::Journal => format!(
            r#"
unit={target_q}
if ! command -v journalctl >/dev/null 2>&1; then
  echo "E no journalctl"
  exit 1
fi
journalctl -u "$unit" -n {lines} --no-pager -o short-iso
"#
        ),
        // The container's own stderr stream comes out of `logs` on stderr, so
        // the two are merged — but only shown once an attempt succeeded, or a
        // refusal would sit at the top of the log.
        HostLogSource::Container => format!(
            r#"
cid={target_q}
{ctr}
ctr_logs() {{
  out=$("$@" </dev/null 2>&1) && {{ printf '%s\n' "$out"; return 0; }}
  command -v sudo >/dev/null 2>&1 || return 1
  if [ -n "$PC_SUDO_PW" ]; then
    out=$(printf '%s\n' "$PC_SUDO_PW" | LC_ALL=C sudo -S -p '' "$@" 2>&1) && {{ printf '%s\n' "$out"; return 0; }}
    printf '%s\n' "$out" >"$pc_err"
    pc_sudo_rejected && echo '{SUDO_REJECTED_MARKER}' >&2
    return 1
  fi
  out=$(sudo -n "$@" </dev/null 2>&1) && {{ printf '%s\n' "$out"; return 0; }}
  return 1
}}
if command -v docker >/dev/null 2>&1; then
  ctr_logs docker logs --tail {lines} "$cid" && exit 0
fi
if command -v podman >/dev/null 2>&1; then
  ctr_logs podman logs --tail {lines} "$cid" && exit 0
fi
echo "E no docker/podman logs for $cid"
exit 1
"#
        ),
    }
}

pub(crate) fn validate_log_target(source: HostLogSource, target: &str) -> Result<String, String> {
    let value = target.trim();
    if value.is_empty() || value.len() > 512 {
        return Err("log target is empty or too long".to_owned());
    }
    if value.contains('\0') || value.contains('\n') || value.contains('\r') {
        return Err("log target is invalid".to_owned());
    }
    match source {
        HostLogSource::File => {
            if !value.starts_with('/') {
                return Err("log path must be absolute".to_owned());
            }
            if value.split('/').any(|part| part == "..") {
                return Err("log path is invalid".to_owned());
            }
        }
        HostLogSource::Journal => {
            if !value
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '@' | '.' | '_' | '-' | '\\'))
            {
                return Err("unit name is invalid".to_owned());
            }
        }
        HostLogSource::Container => {
            let first = value.chars().next().unwrap_or('\0');
            if !first.is_ascii_alphanumeric()
                || !value
                    .chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.'))
            {
                return Err("container id is invalid".to_owned());
            }
        }
    }
    Ok(value.to_owned())
}

const MAX_LOG_CHARS: usize = 256 * 1024;

fn clip_log(text: String) -> String {
    if text.len() <= MAX_LOG_CHARS {
        return text;
    }
    let skip = text.len() - MAX_LOG_CHARS;
    let start = text
        .char_indices()
        .find(|(index, _)| *index >= skip)
        .map(|(index, _)| index)
        .unwrap_or(skip);
    let cut = text[start..]
        .find('\n')
        .map(|index| start + index + 1)
        .unwrap_or(start);
    format!("…\n{}", &text[cut..])
}

fn container_inspect_script(container_id: &str, sudo: Option<&str>) -> String {
    let cid = posix_single_quote(container_id);
    let ctr = sudo_prelude(sudo);
    format!(
        r#"
cid={cid}
if command -v timeout >/dev/null 2>&1; then
  wrap="timeout 5"
else
  wrap=""
fi
{ctr}
inspect_fmt='{{{{printf "ID %s\nNAME %s\nSTATUS %s\nCREATED %s\nDSTART %s\nDRESTART %v\nDHEALTH %s\nIMG %s\nDCWD %s\nDLOG %s\n" .Id .Name .State.Status .Created .State.StartedAt .RestartCount .State.Health.Status .Config.Image .Config.WorkingDir .LogPath}}}}{{{{range $p, $c := .NetworkSettings.Ports}}}}{{{{range $c}}}}{{{{printf "LISTEN %s:%s\n" .HostIp .HostPort}}}}{{{{end}}}}{{{{end}}}}{{{{range .Mounts}}}}{{{{printf "MOUNT %s -> %s\n" .Source .Destination}}}}{{{{end}}}}{{{{range .Config.Env}}}}{{{{printf "ENV %s\n" .}}}}{{{{end}}}}'
run_inspect() {{
  bin=$1
  command -v "$bin" >/dev/null 2>&1 || return 1
  out=$(ctr $wrap "$bin" inspect --format "$inspect_fmt" "$cid") || return 1
  [ -n "$out" ] || return 1
  printf '%s\n' "$out"
  echo "RUNTIME $bin"
}}
run_inspect docker && exit 0
run_inspect podman && exit 0
echo "E missing"
"#
    )
}

pub(crate) fn parse_container_inspect(container_id: &str, text: &str) -> HostContainerDetails {
    let mut id = container_id.to_owned();
    let mut name = None;
    let mut runtime = "container".to_owned();
    let mut image = None;
    let mut status = None;
    let mut created = None;
    let mut cwd = None;
    let mut log_path = None;
    let mut listen_addresses = Vec::new();
    let mut env = BTreeMap::new();
    let mut restart_count = None;
    let mut health = None;
    let mut started_at = None;
    let mut mounts = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("RUNTIME ") {
            if let Some(value) = non_empty(rest) {
                runtime = value;
            }
        } else if let Some(rest) = line.strip_prefix("ID ") {
            if let Some(value) = non_empty(rest) {
                id = if value.len() >= 12 {
                    value.chars().take(12).collect()
                } else {
                    value
                };
            }
        } else if let Some(rest) = line.strip_prefix("NAME ") {
            name = non_empty(rest).map(|value| value.trim_start_matches('/').to_owned());
        } else if let Some(rest) = line.strip_prefix("STATUS ") {
            status = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("CREATED ") {
            created = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("DSTART ") {
            started_at = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("DRESTART ") {
            restart_count = parse_u32(rest);
        } else if let Some(rest) = line.strip_prefix("DHEALTH ") {
            health = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("MOUNT ") {
            if let Some(value) = non_empty(rest) {
                push_unique(&mut mounts, &value);
            }
        } else if let Some(rest) = line.strip_prefix("IMG ") {
            image = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("DCWD ") {
            cwd = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("DLOG ") {
            log_path = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("LISTEN ") {
            if let Some(addr) = normalize_listen(rest) {
                push_unique(&mut listen_addresses, &addr);
            }
        } else if let Some(rest) = line.strip_prefix("ENV ") {
            if let Some((key, value)) = rest.split_once('=')
                && ENV_ALLOW.contains(&key)
            {
                env.insert(key.to_owned(), value.to_owned());
            }
        } else if let Some(ok) = line.strip_prefix("OK ") {
            if let Some(value) = non_empty(ok) {
                runtime = value;
            }
        }
    }
    HostContainerDetails {
        id,
        name,
        runtime,
        image,
        status,
        created,
        cwd,
        log_path,
        listen_addresses,
        env,
        restart_count,
        health,
        started_at,
        mounts,
        members: Vec::new(),
    }
}

fn inspect_script(pid: u32, sudo: Option<&str>) -> String {
    let pid_q = posix_single_quote(&pid.to_string());
    let extract = cgroup_extract_script();
    let ctr = sudo_prelude(sudo);
    format!(
        r#"
pid={pid_q}
proc=/proc/$pid
if [ ! -d "$proc" ]; then
  echo "E gone"
  exit 0
fi
cmd=""
if [ -r "$proc/cmdline" ]; then
  # Newlines in an argument would otherwise start fake `LOG`/`E gone`
  # records in this line-oriented reply.
  cmd=$(tr '\0\n\r' '   ' < "$proc/cmdline")
  printf 'CMD %s\n' "$cmd"
fi
if [ -r "$proc/comm" ]; then
  printf 'COMM %s\n' "$(tr -d '\n' < "$proc/comm")"
fi
cwd=""
if [ -L "$proc/cwd" ]; then
  cwd=$(readlink "$proc/cwd" 2>/dev/null)
fi
if [ -z "$cwd" ] && command -v pwdx >/dev/null 2>&1; then
  cwd=$(pwdx "$pid" 2>/dev/null | awk '{{print $2}}')
  [ "$cwd" = "Permission" ] && cwd=""
fi
if [ -n "$cwd" ]; then
  printf 'CWD %s\n' "$cwd"
fi
exe=$(readlink "$proc/exe" 2>/dev/null)
if [ -n "$exe" ]; then
  printf 'EXE %s\n' "$exe"
fi
if [ -r "$proc/status" ]; then
  awk '
    $1=="State:" {{ print "STATE", $2 }}
    $1=="PPid:" {{ print "PPID", $2 }}
    $1=="Threads:" {{ print "THREADS", $2 }}
    $1=="VmRSS:" {{ print "RSSKB", $2 }}
  ' "$proc/status"
fi
user=$(stat -c %U "$proc" 2>/dev/null)
if [ -n "$user" ] && [ "$user" != "?" ]; then
  printf 'USER %s\n' "$user"
fi
maybe_cfg() {{
  [ -n "$1" ] || return 0
  [ -e "$1" ] || return 0
  printf 'CFG %s\n' "$1"
}}
prev=""
set -f
for tok in $cmd; do
  case "$prev" in
    -c|--config|--conf|--spring.config.location)
      maybe_cfg "$tok"
      ;;
  esac
  case "$tok" in
    --config=*|--conf=*|--spring.config.location=*)
      maybe_cfg "${{tok#*=}}"
      ;;
  esac
  prev="$tok"
done
set +f
maybe_cfg "$cwd/application.yml"
maybe_cfg "$cwd/application.yaml"
maybe_cfg "$cwd/application.properties"
maybe_cfg "$cwd/config/application.yml"
case " $cmd " in
  *" nginx"*|*"nginx:"*)
    maybe_cfg /etc/nginx/nginx.conf
    ;;
esac
case " $cmd " in
  *"redis-server"*)
    maybe_cfg /etc/redis/redis.conf
    maybe_cfg /etc/redis.conf
    ;;
esac
case " $cmd " in
  *"mysqld"*|*"mariadbd"*)
    maybe_cfg /etc/my.cnf
    maybe_cfg /etc/mysql/my.cnf
    ;;
esac
case " $cmd " in
  *"postgres"*|*"postmaster"*)
    maybe_cfg "$cwd/postgresql.conf"
    ;;
esac
own_ns=$(readlink /proc/self/ns/net 2>/dev/null)
pid_ns=$(readlink "$proc/ns/net" 2>/dev/null)
if [ -n "$pid_ns" ] && [ -n "$own_ns" ] && [ "$pid_ns" != "$own_ns" ]; then
  echo "NETNS isolated"
fi
log_path=""
logging_file=""
catalina_home=""
catalina_base=""
if [ -r "$proc/environ" ]; then
  tr '\0' '\n' < "$proc/environ" | awk -F= '
    $1=="PWD"||$1=="HOME"||$1=="USER"||$1=="JAVA_HOME"||$1=="CATALINA_HOME"||$1=="CATALINA_BASE"||$1=="LOG_PATH"||$1=="LOGGING_FILE_NAME"||$1=="SPRING_PROFILES_ACTIVE" {{
      print "ENV",$0
    }}'
  log_path=$(tr '\0' '\n' < "$proc/environ" | awk -F= '$1=="LOG_PATH"{{print substr($0,index($0,"=")+1); exit}}')
  logging_file=$(tr '\0' '\n' < "$proc/environ" | awk -F= '$1=="LOGGING_FILE_NAME"{{print substr($0,index($0,"=")+1); exit}}')
  catalina_home=$(tr '\0' '\n' < "$proc/environ" | awk -F= '$1=="CATALINA_HOME"{{print substr($0,index($0,"=")+1); exit}}')
  catalina_base=$(tr '\0' '\n' < "$proc/environ" | awk -F= '$1=="CATALINA_BASE"{{print substr($0,index($0,"=")+1); exit}}')
fi
if [ -d "$proc/fd" ]; then
  for fd in "$proc/fd"/*; do
    [ -L "$fd" ] || continue
    target=$(readlink "$fd" 2>/dev/null) || continue
    case "$target" in
      socket:*)
        ino=$(printf '%s' "$target" | tr -d '[]')
        ino=${{ino#socket:}}
        printf 'SOCK %s\n' "$ino"
        ;;
      *.log|*.out|*.err) printf 'LOG %s\n' "$target" ;;
    esac
  done
fi
maybe_log() {{
  [ -n "$1" ] || return 0
  [ -e "$1" ] || return 0
  printf 'LOG %s\n' "$1"
}}
maybe_log "$log_path"
if [ -n "$logging_file" ]; then
  maybe_log "$cwd/$logging_file"
  maybe_log "$catalina_base/logs/$logging_file"
  maybe_log "$catalina_home/logs/$logging_file"
fi
maybe_log "$catalina_base/logs/catalina.out"
maybe_log "$catalina_home/logs/catalina.out"
maybe_log "$cwd/logs/catalina.out"
maybe_log "$cwd/logs/error.log"
maybe_log "$cwd/logs/app.log"
case " $cmd " in
  *" nginx"*|*"nginx:"*)
    maybe_log /var/log/nginx/error.log
    maybe_log /var/log/nginx/access.log
    ;;
esac
case " $cmd " in
  *"mysqld"*|*"mariadbd"*)
    maybe_log /var/log/mysql/error.log
    maybe_log /var/log/mysqld.log
    ;;
esac
case " $cmd " in
  *"postgres"*|*"postmaster"*)
    maybe_log /var/log/postgresql/postgresql.log
    ;;
esac
case " $cmd " in
  *"redis-server"*)
    maybe_log /var/log/redis/redis-server.log
    ;;
esac
if [ -r "$proc/cgroup" ]; then
  printf 'CG %s\n' "$(tr '\n' ' ' < "$proc/cgroup")"
fi
{extract}
if [ -n "$cid" ]; then
  if command -v timeout >/dev/null 2>&1; then
    wrap="timeout 5"
  else
    wrap=""
  fi
{ctr}
  inspect_fmt='{{{{printf "IMG %s\nDCWD %s\nDLOG %s\nDEXE %s\nDNAME %s\nDSTAT %s\nDSTART %s\nDRESTART %v\nDHEALTH %s\n" .Config.Image .Config.WorkingDir .LogPath .Path .Name .State.Status .State.StartedAt .RestartCount .State.Health.Status}}}}{{{{range $p, $c := .NetworkSettings.Ports}}}}{{{{range $c}}}}{{{{printf "LISTEN %s:%s\n" .HostIp .HostPort}}}}{{{{end}}}}{{{{end}}}}{{{{range .Mounts}}}}{{{{printf "MOUNT %s -> %s\n" .Source .Destination}}}}{{{{end}}}}{{{{range .Config.Env}}}}{{{{printf "ENV %s\n" .}}}}{{{{end}}}}'
  inspect_ctr() {{
    bin=$1
    command -v "$bin" >/dev/null 2>&1 || return 1
    ctr $wrap "$bin" inspect --format "$inspect_fmt" "$cid"
  }}
  inspect_ctr docker || inspect_ctr podman
fi
if [ -n "$unit" ] && command -v systemctl >/dev/null 2>&1; then
  props="-p LoadState -p ActiveState -p SubState -p NRestarts -p ExecMainStatus -p UnitFileState -p FragmentPath"
  show=$(systemctl show "$unit" --no-page $props 2>/dev/null)
  case "$show" in
    *"LoadState=not-found"*) show=$(systemctl --user show "$unit" --no-page $props 2>/dev/null) ;;
  esac
  printf '%s\n' "$show" | awk -F= '
    $1=="ActiveState" && $2!="" {{ print "USTATE", $2 }}
    $1=="SubState" && $2!="" {{ print "USUB", $2 }}
    $1=="NRestarts" && $2!="" {{ print "URESTARTS", $2 }}
    $1=="ExecMainStatus" && $2!="" {{ print "UEXIT", $2 }}
    $1=="UnitFileState" && $2!="" {{ print "UFILE", $2 }}
    $1=="FragmentPath" && $2!="" {{ print "UFRAG", $2; print "CFG", $2 }}
  '
fi
if command -v ss >/dev/null 2>&1; then
  ss -H -tulnp 2>/dev/null | awk -v want="$pid" '
    {{
      if (!match($0, /pid=[0-9]+/)) next
      p=substr($0, RSTART+4, RLENGTH-4)
      if (p != want) next
      if ($2!="LISTEN" && $2!="UNCONN" && $1 !~ /udp/) next
      printf "LISTEN %s\n", $5
    }}'
  ss -H -tanp 2>/dev/null | awk -v want="$pid" '
    {{
      if (!match($0, /pid=[0-9]+/)) next
      p=substr($0, RSTART+4, RLENGTH-4)
      if (p != want) next
      if ($2=="ESTAB" || $2=="ESTABLISHED") n++
    }}
    END {{ print "ESTAB", n+0 }}'
fi
if [ -r "$proc/net/tcp" ]; then
  awk 'NR>1 {{ print "TCP", $2, $4, $10 }}' "$proc/net/tcp"
fi
if [ -r "$proc/net/tcp6" ]; then
  awk 'NR>1 {{ print "TCP6", $2, $4, $10 }}' "$proc/net/tcp6"
fi
"#
    )
}

pub(crate) fn parse_inspect(
    process: &HostProcess,
    text: &str,
) -> Result<HostProcessDetails, String> {
    if text.lines().any(|line| {
        let trimmed = line.trim();
        trimmed == "E gone" || trimmed.starts_with("E gone")
    }) {
        return Err(format!("process {} is gone", process.pid));
    }
    let mut full_command = process.command.clone();
    let mut cwd = None;
    let mut exe = None;
    let mut env = BTreeMap::new();
    let mut log_paths = Vec::new();
    let mut listen_from_ss = Vec::new();
    let mut sock_inodes = HashSet::new();
    let mut tcp_rows = Vec::new();
    let mut image = None;
    let mut cgroup = None;
    let mut isolated_netns = false;
    let mut docker_cwd = None;
    let mut docker_exe = None;
    let mut docker_name = None;
    let mut docker_status = None;
    let mut docker_started = None;
    let mut docker_restarts = None;
    let mut docker_health = None;
    let mut process_state = None;
    let mut process_ppid = None;
    let mut process_rss = None;
    let mut process_user = None;
    let mut threads = None;
    let mut estab = None;
    let mut config_paths = Vec::new();
    let mut mounts = Vec::new();
    let mut unit_state = None;
    let mut unit_sub = None;
    let mut unit_restarts = None;
    let mut unit_exit = None;
    let mut unit_file = None;
    let mut unit_frag = None;
    let mut saw_proc = false;
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("CMD ") {
            saw_proc = true;
            let cmd = rest.trim();
            if !cmd.is_empty() {
                full_command = cmd.to_owned();
            }
        } else if let Some(rest) = line.strip_prefix("COMM ") {
            saw_proc = true;
            if full_command.is_empty() {
                if let Some(comm) = non_empty(rest) {
                    full_command = comm;
                }
            }
        } else if let Some(rest) = line.strip_prefix("CWD ") {
            saw_proc = true;
            cwd = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("EXE ") {
            saw_proc = true;
            exe = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("ENV ") {
            saw_proc = true;
            if let Some((key, value)) = rest.split_once('=')
                && ENV_ALLOW.contains(&key)
            {
                env.insert(key.to_owned(), value.to_owned());
            }
        } else if let Some(rest) = line.strip_prefix("LOG ") {
            saw_proc = true;
            if let Some(path) = non_empty(rest) {
                push_unique(&mut log_paths, &path);
            }
        } else if let Some(rest) = line.strip_prefix("LISTEN ") {
            saw_proc = true;
            if let Some(addr) = normalize_listen(rest) {
                push_unique(&mut listen_from_ss, &addr);
            }
        } else if line == "NETNS isolated" {
            saw_proc = true;
            isolated_netns = true;
        } else if let Some(rest) = line.strip_prefix("DCWD ") {
            saw_proc = true;
            docker_cwd = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("DEXE ") {
            saw_proc = true;
            docker_exe = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("DLOG ") {
            saw_proc = true;
            if let Some(path) = non_empty(rest) {
                push_unique(&mut log_paths, &path);
            }
        } else if let Some(rest) = line.strip_prefix("SOCK ") {
            saw_proc = true;
            if let Some(inode) = non_empty(rest) {
                sock_inodes.insert(inode);
            }
        } else if let Some(rest) = line.strip_prefix("TCP6 ") {
            saw_proc = true;
            if let Some(row) = parse_tcp_row(rest, true) {
                tcp_rows.push(row);
            }
        } else if let Some(rest) = line.strip_prefix("TCP ") {
            saw_proc = true;
            if let Some(row) = parse_tcp_row(rest, false) {
                tcp_rows.push(row);
            }
        } else if let Some(rest) = line.strip_prefix("IMG ") {
            saw_proc = true;
            image = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("CG ") {
            saw_proc = true;
            cgroup = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("STATE ") {
            saw_proc = true;
            if let Some(value) = non_empty(rest) {
                process_state = Some(value);
            }
        } else if let Some(rest) = line.strip_prefix("PPID ") {
            saw_proc = true;
            process_ppid = parse_u32(rest);
        } else if let Some(rest) = line.strip_prefix("THREADS ") {
            saw_proc = true;
            threads = parse_u32(rest);
        } else if let Some(rest) = line.strip_prefix("RSSKB ") {
            saw_proc = true;
            process_rss = parse_u32(rest).map(|kb| u64::from(kb) * 1024);
        } else if let Some(rest) = line.strip_prefix("USER ") {
            saw_proc = true;
            if let Some(value) = non_empty(rest) {
                process_user = Some(value);
            }
        } else if let Some(rest) = line.strip_prefix("CFG ") {
            saw_proc = true;
            if let Some(path) = non_empty(rest) {
                push_unique(&mut config_paths, &path);
            }
        } else if let Some(rest) = line.strip_prefix("MOUNT ") {
            saw_proc = true;
            if let Some(value) = non_empty(rest) {
                push_unique(&mut mounts, &value);
            }
        } else if let Some(rest) = line.strip_prefix("ESTAB ") {
            saw_proc = true;
            estab = parse_u32(rest);
        } else if let Some(rest) = line.strip_prefix("USTATE ") {
            saw_proc = true;
            unit_state = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("USUB ") {
            saw_proc = true;
            unit_sub = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("URESTARTS ") {
            saw_proc = true;
            unit_restarts = parse_u32(rest);
        } else if let Some(rest) = line.strip_prefix("UEXIT ") {
            saw_proc = true;
            unit_exit = parse_i32(rest);
        } else if let Some(rest) = line.strip_prefix("UFILE ") {
            saw_proc = true;
            unit_file = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("UFRAG ") {
            saw_proc = true;
            unit_frag = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("DNAME ") {
            saw_proc = true;
            docker_name = non_empty(rest).map(|value| value.trim_start_matches('/').to_owned());
        } else if let Some(rest) = line.strip_prefix("DSTAT ") {
            saw_proc = true;
            docker_status = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("DSTART ") {
            saw_proc = true;
            docker_started = non_empty(rest);
        } else if let Some(rest) = line.strip_prefix("DRESTART ") {
            saw_proc = true;
            docker_restarts = parse_u32(rest);
        } else if let Some(rest) = line.strip_prefix("DHEALTH ") {
            saw_proc = true;
            docker_health = non_empty(rest);
        }
    }
    if !saw_proc {
        return Err(format!("process {} is gone", process.pid));
    }
    if cwd.is_none() {
        cwd = docker_cwd.or_else(|| env.get("PWD").cloned());
    }
    if exe.is_none() {
        exe = docker_exe;
    }
    let mut listen_addresses = listen_from_ss;
    if !sock_inodes.is_empty() {
        for addr in listen_from_inodes(&tcp_rows, &sock_inodes) {
            push_unique(&mut listen_addresses, &addr);
        }
    } else if isolated_netns {
        for addr in listen_from_all_tcp(&tcp_rows) {
            push_unique(&mut listen_addresses, &addr);
        }
    }
    let (info, container_id, unit) = classify(&full_command, cgroup.as_deref());
    let mut process = process.clone();
    process.kind = info.kind.to_owned();
    process.family = info.family;
    process.label = info.label.to_owned();
    if process.container_id.is_none() {
        process.container_id = container_id;
    }
    if process.unit.is_none() {
        process.unit = unit;
    }
    // The container's own name and image are the things the runtime knows and
    // /proc does not; everything else comes from the same command-line
    // reading the process list uses, so the two never disagree.
    process.name = docker_name
        .clone()
        .or_else(|| display_name(&full_command, &info, process.unit.as_deref()));
    process.program = program_of(&full_command, &info);
    process.image = image.clone().filter(|_| process.container_id.is_some());
    if let Some(user) = process_user {
        process.user = user;
    }
    if let Some(state) = process_state {
        process.state = state;
    }
    if process.ppid.is_none() {
        process.ppid = process_ppid;
    }
    if let Some(rss) = process_rss {
        process.rss_bytes = rss;
    }
    let connection_count = estab.or_else(|| {
        if sock_inodes.is_empty() && !isolated_netns {
            return None;
        }
        let count = tcp_rows
            .iter()
            .filter(|row| {
                row.state == "01"
                    && (sock_inodes.contains(&row.inode)
                        || (isolated_netns && sock_inodes.is_empty()))
            })
            .count();
        Some(count as u32)
    });
    if let Some(path) = unit_frag.as_ref() {
        push_unique(&mut config_paths, path);
    }
    let managed = if let Some(id) = process.container_id.clone() {
        Some(HostManagedStatus {
            kind: "container".to_owned(),
            name: docker_name.unwrap_or(id),
            state: docker_status,
            sub_state: None,
            restarts: docker_restarts,
            exit_status: None,
            enabled: None,
            fragment_path: None,
            started_at: docker_started,
            health: docker_health,
        })
    } else {
        process.unit.clone().map(|name| HostManagedStatus {
            kind: "systemd".to_owned(),
            name,
            state: unit_state,
            sub_state: unit_sub,
            restarts: unit_restarts,
            exit_status: unit_exit,
            enabled: unit_file,
            fragment_path: unit_frag,
            started_at: None,
            health: None,
        })
    };
    Ok(HostProcessDetails {
        process,
        full_command,
        cwd,
        exe,
        env,
        log_paths,
        listen_addresses,
        image,
        threads,
        connection_count,
        config_paths,
        mounts,
        managed,
    })
}

struct TcpRow {
    ipv6: bool,
    local: String,
    state: String,
    inode: String,
}

fn parse_tcp_row(rest: &str, ipv6: bool) -> Option<TcpRow> {
    let mut parts = rest.split_whitespace();
    let local = parts.next()?.to_owned();
    let state = parts.next()?.to_owned();
    let inode = parts.next()?.to_owned();
    if inode.is_empty() || inode == "0" {
        return None;
    }
    Some(TcpRow {
        ipv6,
        local,
        state,
        inode,
    })
}

fn listen_from_inodes(rows: &[TcpRow], socks: &HashSet<String>) -> Vec<String> {
    let mut addresses = Vec::new();
    for row in rows {
        if row.state != "0A" || !socks.contains(&row.inode) {
            continue;
        }
        if let Some(addr) = decode_proc_local(&row.local, row.ipv6) {
            push_unique(&mut addresses, &addr);
        }
    }
    addresses
}

fn listen_from_all_tcp(rows: &[TcpRow]) -> Vec<String> {
    let mut addresses = Vec::new();
    for row in rows {
        if row.state != "0A" {
            continue;
        }
        if let Some(addr) = decode_proc_local(&row.local, row.ipv6) {
            push_unique(&mut addresses, &addr);
        }
    }
    addresses
}

fn normalize_listen(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "-" || trimmed == ":" || trimmed == "<no value>" {
        return None;
    }
    if let Some(port) = trimmed.strip_prefix(':') {
        if port.is_empty() {
            return None;
        }
        return Some(format!("0.0.0.0:{port}"));
    }
    Some(trimmed.to_owned())
}

fn decode_proc_local(local: &str, ipv6: bool) -> Option<String> {
    let (ip_hex, port_hex) = local.split_once(':')?;
    let port = u16::from_str_radix(port_hex, 16).ok()?;
    if ipv6 {
        let ip = decode_ipv6_proc(ip_hex)?;
        Some(format!("[{ip}]:{port}"))
    } else {
        let ip = decode_ipv4_proc(ip_hex)?;
        Some(format!("{ip}:{port}"))
    }
}

fn decode_ipv4_proc(hex: &str) -> Option<String> {
    if hex.len() != 8 {
        return None;
    }
    let bytes = u32::from_str_radix(hex, 16).ok()?.to_le_bytes();
    Some(format!(
        "{}.{}.{}.{}",
        bytes[0], bytes[1], bytes[2], bytes[3]
    ))
}

fn decode_ipv6_proc(hex: &str) -> Option<String> {
    if hex.len() != 32 {
        return None;
    }
    let mut bytes = [0u8; 16];
    for index in 0..4 {
        let chunk = &hex[index * 8..index * 8 + 8];
        let word = u32::from_str_radix(chunk, 16).ok()?.to_le_bytes();
        bytes[index * 4..index * 4 + 4].copy_from_slice(&word);
    }
    if bytes[0..10] == [0; 10] && bytes[10] == 0xff && bytes[11] == 0xff {
        return Some(format!(
            "::ffff:{}.{}.{}.{}",
            bytes[12], bytes[13], bytes[14], bytes[15]
        ));
    }
    let mut groups = [0u16; 8];
    for index in 0..8 {
        groups[index] = u16::from_be_bytes([bytes[index * 2], bytes[index * 2 + 1]]);
    }
    Some(compress_ipv6(groups))
}

fn compress_ipv6(groups: [u16; 8]) -> String {
    let mut best_start = 0usize;
    let mut best_len = 0usize;
    let mut index = 0usize;
    while index < 8 {
        if groups[index] == 0 {
            let start = index;
            while index < 8 && groups[index] == 0 {
                index += 1;
            }
            let len = index - start;
            if len > best_len {
                best_start = start;
                best_len = len;
            }
        } else {
            index += 1;
        }
    }
    if best_len < 2 {
        return groups
            .iter()
            .map(|group| format!("{group:x}"))
            .collect::<Vec<_>>()
            .join(":");
    }
    let head = groups[..best_start]
        .iter()
        .map(|group| format!("{group:x}"))
        .collect::<Vec<_>>()
        .join(":");
    let tail = groups[best_start + best_len..]
        .iter()
        .map(|group| format!("{group:x}"))
        .collect::<Vec<_>>()
        .join(":");
    format!("{head}::{tail}")
}

fn push_unique(items: &mut Vec<String>, value: &str) {
    if !items.iter().any(|existing| existing == value) {
        items.push(value.to_owned());
    }
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "-" || trimmed == "<no value>" {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn parse_u32(value: &str) -> Option<u32> {
    non_empty(value)?.parse().ok()
}

fn parse_i32(value: &str) -> Option<i32> {
    non_empty(value)?.parse().ok()
}

#[cfg(test)]
mod tests {
    use console_proto::{HostProcess, ProcessFamily};

    use super::super::elevate::sh_check::assert_parses;
    use super::{
        SUDO_REJECTED_MARKER, container_action_script, container_inspect_script, decode_proc_local,
        inspect_script, parse_container_inspect, parse_inspect, reload_script, restart_script,
        stop_script, tail_script, validate_log_target,
    };
    use console_proto::HostLogSource;

    fn base() -> HostProcess {
        HostProcess {
            pid: 12,
            ppid: Some(1),
            user: "app".into(),
            cpu_percent_milli: 0,
            mem_percent_milli: 0,
            rss_bytes: 1,
            state: "S".into(),
            etime_secs: None,
            command: "java -jar app.jar".into(),
            kind: "java".into(),
            family: ProcessFamily::Runtime,
            label: "Java".into(),
            name: None,
            program: None,
            image: None,
            container_id: None,
            unit: None,
        }
    }

    #[test]
    fn reads_cmd_cwd_and_log_fd() {
        let details = parse_inspect(
            &base(),
            "CMD java -jar /opt/app/app.jar\nCWD /opt/app\nEXE /usr/bin/java\nLOG /opt/app/logs/error.log\nENV JAVA_HOME=/usr/lib/jvm/jre\n",
        )
        .unwrap();
        assert_eq!(details.full_command, "java -jar /opt/app/app.jar");
        assert_eq!(details.cwd.as_deref(), Some("/opt/app"));
        assert_eq!(
            details.log_paths,
            vec!["/opt/app/logs/error.log".to_owned()]
        );
        assert_eq!(
            details.env.get("JAVA_HOME").map(String::as_str),
            Some("/usr/lib/jvm/jre")
        );
        assert_eq!(details.process.kind, "java");
    }

    #[test]
    fn inspect_script_keeps_docker_format_and_gone_marker() {
        let script = inspect_script(42, None);
        assert!(script.contains("E gone"), "{script}");
        assert!(script.contains("'42'"), "{script}");
        assert!(script.contains(".Config.Image"), "{script}");
        assert!(
            script.contains("inspect_ctr docker || inspect_ctr podman"),
            "{script}"
        );
        assert!(script.contains("NETNS isolated"), "{script}");
        assert!(script.contains("DCWD"), "{script}");
        assert!(script.contains("print \"TCP\""), "{script}");
        assert!(script.contains("SOCK"), "{script}");
        assert!(script.contains("THREADS"), "{script}");
        assert!(script.contains("ESTAB"), "{script}");
        assert!(script.contains("maybe_cfg"), "{script}");
        assert!(script.contains("USTATE"), "{script}");
        assert!(script.contains(".service"), "{script}");
        assert!(script.contains("set -f\nfor tok in $cmd"), "{script}");
    }

    #[test]
    fn every_script_extracts_the_deepest_non_user_unit() {
        // One awk snippet feeds `$unit` in all scripts; a stray extra backslash
        // there once made the match impossible and silently dropped the whole
        // systemd status block.
        let unit_awk =
            r#"if (segs[i] ~ /\.service$/ && segs[i] !~ /^user@/) { print segs[i]; exit }"#;
        for script in [
            inspect_script(7, None),
            restart_script(7, None),
            stop_script(7, None),
            reload_script(7, None),
        ] {
            assert!(script.contains(unit_awk), "{script}");
            assert!(!script.contains(r"\\.service"), "{script}");
            assert!(
                script.contains("export XDG_RUNTIME_DIR=\"/run/user/$uid\""),
                "{script}"
            );
        }
        let inspect = inspect_script(7, None);
        assert!(inspect.contains("LoadState=not-found"), "{inspect}");
        assert!(inspect.contains("systemctl --user show"), "{inspect}");
    }

    #[test]
    fn user_service_is_managed_by_its_own_unit() {
        let details = parse_inspect(
            &base(),
            "CMD /usr/bin/syncthing serve\nCWD /home/deploy\nUSTATE active\nCG 0::/user.slice/user-1000.slice/user@1000.service/app.slice/syncthing.service\n",
        )
        .unwrap();
        assert_eq!(details.process.unit.as_deref(), Some("syncthing.service"));
        let managed = details.managed.expect("unit");
        assert_eq!(managed.name, "syncthing.service");

        // A plain process under the user manager has nothing to restart.
        let details = parse_inspect(
            &base(),
            "CMD /usr/bin/foo\nCG 0::/user.slice/user-1000.slice/user@1000.service/init.scope\n",
        )
        .unwrap();
        assert_eq!(details.process.unit, None);
        assert!(details.managed.is_none());
    }

    #[test]
    fn container_inspect_parses_name_members_placeholder_and_ports() {
        let details = parse_container_inspect(
            "eb802232440d",
            "ID eb802232440def012345\nNAME /api\nSTATUS running\nDSTART 2026-09-01T00:00:00Z\nDRESTART 3\nDHEALTH healthy\nIMG repo/app:1\nDCWD /app\nDLOG /var/lib/docker/containers/abc/abc-json.log\nLISTEN 0.0.0.0:8080\nMOUNT /data -> /var/lib/app\nRUNTIME docker\nENV PWD=/app\n",
        );
        assert_eq!(details.id, "eb802232440d");
        assert_eq!(details.name.as_deref(), Some("api"));
        assert_eq!(details.runtime, "docker");
        assert_eq!(details.image.as_deref(), Some("repo/app:1"));
        assert_eq!(details.cwd.as_deref(), Some("/app"));
        assert_eq!(details.listen_addresses, vec!["0.0.0.0:8080".to_owned()]);
        assert_eq!(details.env.get("PWD").map(String::as_str), Some("/app"));
        assert!(details.members.is_empty());
        assert_eq!(details.mounts, vec!["/data -> /var/lib/app".to_owned()]);
        assert_eq!(details.restart_count, Some(3));
        assert_eq!(details.health.as_deref(), Some("healthy"));
        assert_eq!(details.started_at.as_deref(), Some("2026-09-01T00:00:00Z"));
    }

    #[test]
    fn reads_ops_fields_and_managed_unit() {
        let details = parse_inspect(
            &base(),
            "CMD java -jar /opt/app/app.jar\nCWD /opt/app\nUSER app\nSTATE S\nPPID 1\nTHREADS 12\nRSSKB 2048\nESTAB 7\nCFG /opt/app/application.yml\nUSTATE active\nUSUB running\nURESTARTS 2\nUEXIT 0\nUFILE enabled\nUFRAG /usr/lib/systemd/system/app.service\nCG 0::/system.slice/app.service\n",
        )
        .unwrap();
        assert_eq!(details.process.user, "app");
        assert_eq!(details.process.state, "S");
        assert_eq!(details.process.ppid, Some(1));
        assert_eq!(details.process.rss_bytes, 2_048 * 1024);
        assert_eq!(details.threads, Some(12));
        assert_eq!(details.connection_count, Some(7));
        assert_eq!(
            details.config_paths,
            vec![
                "/opt/app/application.yml".to_owned(),
                "/usr/lib/systemd/system/app.service".to_owned()
            ]
        );
        let managed = details.managed.expect("unit");
        assert_eq!(managed.kind, "systemd");
        assert_eq!(managed.name, "app.service");
        assert_eq!(managed.state.as_deref(), Some("active"));
        assert_eq!(managed.sub_state.as_deref(), Some("running"));
        assert_eq!(managed.restarts, Some(2));
        assert_eq!(managed.enabled.as_deref(), Some("enabled"));
        // The unit is what the operator installed it as.
        assert_eq!(details.process.name.as_deref(), Some("app"));
    }

    #[test]
    fn name_prefers_the_container_then_the_command_line() {
        let details = parse_inspect(
            &base(),
            "CMD nginx: worker process\nCG 0::/system.slice/docker-0123456789abcdef0123456789abcdef.scope\nDNAME /shop-nginx\nDSTAT running\nIMG nginx:1.25-alpine\n",
        )
        .unwrap();
        assert_eq!(details.process.name.as_deref(), Some("shop-nginx"));
        assert_eq!(details.process.image.as_deref(), Some("nginx:1.25-alpine"));
        assert_eq!(details.process.program.as_deref(), Some("nginx"));
        assert_eq!(
            details
                .managed
                .as_ref()
                .map(|managed| managed.name.as_str()),
            Some("shop-nginx")
        );

        // Same process without a runtime answer: the title role is all there
        // is to call it, the program is the binary itself, and no image is
        // invented.
        let details = parse_inspect(
            &base(),
            "CMD nginx: worker process\nCG 0::/system.slice/docker-0123456789abcdef0123456789abcdef.scope\n",
        )
        .unwrap();
        assert_eq!(details.process.name.as_deref(), Some("worker"));
        assert_eq!(details.process.program.as_deref(), Some("nginx"));
        assert_eq!(details.process.image, None);

        let details = parse_inspect(
            &base(),
            "CMD java -jar /opt/app/billing.jar\nCG 0::/system.slice/billing.service\n",
        )
        .unwrap();
        // Named by its unit, but the program is still the jar.
        assert_eq!(details.process.name.as_deref(), Some("billing"));
        assert_eq!(details.process.program.as_deref(), Some("billing.jar"));
    }

    #[test]
    fn restart_script_prefers_container_then_unit() {
        let script = restart_script(12, None);
        assert!(script.contains("ctr docker restart"), "{script}");
        assert!(script.contains("ctr podman restart"), "{script}");
        assert!(script.contains("ctr systemctl restart"), "{script}");
        assert!(script.contains("systemctl --user restart"), "{script}");
        assert!(script.contains("E none"), "{script}");
    }

    #[test]
    fn stop_script_uses_container_or_unit() {
        let script = stop_script(12, None);
        assert!(script.contains("ctr docker stop"), "{script}");
        assert!(script.contains("ctr podman stop"), "{script}");
        assert!(script.contains("ctr systemctl stop"), "{script}");
        assert!(script.contains("E none"), "{script}");
    }

    #[test]
    fn every_runtime_call_falls_back_to_sudo() {
        // A login user who only ever runs `sudo docker …` must still get
        // names, images and the container buttons: passwordless sudo is
        // tried on its own, and the stored password rides along when the
        // host has one.
        for script in [
            inspect_script(7, None),
            restart_script(7, None),
            stop_script(7, None),
            reload_script(7, None),
            container_inspect_script("0123456789ab", None),
            container_action_script("restart", "0123456789ab", None),
            tail_script(HostLogSource::Container, "0123456789ab", 20, None),
            tail_script(HostLogSource::File, "/var/log/nginx/error.log", 20, None),
        ] {
            assert!(script.contains("sudo -n \"$@\" </dev/null"), "{script}");
            assert!(script.contains("PC_SUDO_PW=''"), "{script}");
        }
        let inspect = inspect_script(7, None);
        assert!(
            inspect.contains("ctr $wrap \"$bin\" inspect --format"),
            "{inspect}"
        );

        let with_password = container_action_script("stop", "0123456789ab", Some("pw d"));
        assert!(
            with_password.contains("PC_SUDO_PW='pw d'"),
            "{with_password}"
        );
        assert!(
            with_password.contains("printf '%s\\n' \"$PC_SUDO_PW\" | LC_ALL=C sudo -S -p ''"),
            "{with_password}"
        );
        // The helper is defined before the first call in every script.
        for script in [
            inspect_script(7, Some("pw")),
            restart_script(7, Some("pw")),
            stop_script(7, Some("pw")),
            reload_script(7, Some("pw")),
        ] {
            let helper = script.find("ctr() {").expect("helper");
            let first_call = script
                .find("ctr docker")
                .or_else(|| script.find("ctr systemctl"))
                .expect("call");
            assert!(helper < first_call, "{script}");
        }
    }

    #[test]
    fn every_generated_script_parses_under_posix_sh() {
        // The prelude splices a quoted password into scripts full of awk and
        // Go templates; one stray quote would break every remote action.
        let sudo = Some("it's a $ecret `x`");
        for (name, script) in [
            ("inspect.sh", inspect_script(7, sudo)),
            ("restart.sh", restart_script(7, sudo)),
            ("stop.sh", stop_script(7, sudo)),
            ("reload.sh", reload_script(7, sudo)),
            (
                "container-inspect.sh",
                container_inspect_script("0123456789ab", sudo),
            ),
            (
                "container-restart.sh",
                container_action_script("restart", "0123456789ab", sudo),
            ),
            (
                "tail-file.sh",
                tail_script(HostLogSource::File, "/var/log/it's.log", 50, sudo),
            ),
            (
                "tail-journal.sh",
                tail_script(HostLogSource::Journal, "nginx.service", 50, sudo),
            ),
            (
                "tail-container.sh",
                tail_script(HostLogSource::Container, "0123456789ab", 50, sudo),
            ),
            ("inspect-plain.sh", inspect_script(7, None)),
        ] {
            assert_parses(name, &script);
        }
    }

    #[test]
    fn reload_script_prefers_unit_then_web_signals() {
        let script = reload_script(12, None);
        assert!(script.contains("ctr systemctl reload"), "{script}");
        assert!(script.contains("ctr kill -s HUP"), "{script}");
        assert!(script.contains("ctr kill -s USR1"), "{script}");
        assert!(script.contains("nginx|openresty"), "{script}");
    }

    #[test]
    fn tail_script_uses_quoted_target() {
        let file = tail_script(HostLogSource::File, "/var/log/app.log", 80, None);
        assert!(file.contains("tail -n 80 --"), "{file}");
        assert!(file.contains("'/var/log/app.log'"), "{file}");
        // Unreadable for the login user means one more try through sudo,
        // and only then the refusal.
        assert!(file.contains("pc_sudo tail -n 80 -- \"$path\""), "{file}");
        assert!(file.contains("E permission"), "{file}");
        let journal = tail_script(HostLogSource::Journal, "tuned.service", 40, None);
        assert!(journal.contains("journalctl -u"), "{journal}");
        assert!(journal.contains("'tuned.service'"), "{journal}");
        let container = tail_script(HostLogSource::Container, "eb802232440d", 20, None);
        assert!(
            container.contains("ctr_logs docker logs --tail 20"),
            "{container}"
        );
        assert!(
            container.contains("ctr_logs podman logs --tail 20"),
            "{container}"
        );
        // The container's stderr stream is part of its log, so both attempts
        // merge the streams; a refusal is never shown as if it were a log line.
        assert!(
            container.contains("out=$(\"$@\" </dev/null 2>&1)"),
            "{container}"
        );
        assert!(container.contains(SUDO_REJECTED_MARKER), "{container}");
    }

    #[test]
    fn log_target_rejects_relative_and_parent_paths() {
        assert!(validate_log_target(HostLogSource::File, "app.log").is_err());
        assert!(validate_log_target(HostLogSource::File, "/var/log/../etc/shadow").is_err());
        assert!(validate_log_target(HostLogSource::File, "/var/log/app.log").is_ok());
        assert!(validate_log_target(HostLogSource::Journal, "tuned.service").is_ok());
        assert!(validate_log_target(HostLogSource::Journal, "bad unit").is_err());
        assert!(validate_log_target(HostLogSource::Container, "eb802232440d").is_ok());
        assert!(validate_log_target(HostLogSource::Container, "../x").is_err());
    }

    #[test]
    fn gone_marker_is_an_error() {
        let err = parse_inspect(&base(), "E gone\n").unwrap_err();
        assert!(err.contains("gone"), "{err}");
    }

    #[test]
    fn empty_stdout_is_an_error() {
        assert!(parse_inspect(&base(), "").is_err());
    }

    #[test]
    fn does_not_invent_log_paths() {
        let details =
            parse_inspect(&base(), "CMD java -jar /opt/app/app.jar\nCWD /opt/app\n").unwrap();
        assert!(details.log_paths.is_empty());
    }

    #[test]
    fn reads_listen_and_image() {
        let details = parse_inspect(
            &base(),
            "CMD nginx: master process\nLISTEN 0.0.0.0:80\nLISTEN 0.0.0.0:80\nIMG nginx:1.25\nCG 0::/system.slice/docker-0123456789abcdef.scope\n",
        )
        .unwrap();
        assert_eq!(details.listen_addresses, vec!["0.0.0.0:80".to_owned()]);
        assert_eq!(details.image.as_deref(), Some("nginx:1.25"));
        assert_eq!(details.process.kind, "nginx");
        assert_eq!(
            details.process.container_id.as_deref(),
            Some("0123456789ab")
        );
    }

    #[test]
    fn ss_listen_is_kept_without_host_netns_dump() {
        let details = parse_inspect(
            &base(),
            "CMD nginx\nLISTEN 127.0.0.1:22\nTCP 00000000:0050 0A 111\n",
        )
        .unwrap();
        assert_eq!(details.listen_addresses, vec!["127.0.0.1:22".to_owned()]);
    }

    #[test]
    fn tcp_fallback_keeps_only_this_pid_inodes() {
        let details = parse_inspect(
            &base(),
            "CMD nginx\nTCP 00000000:0050 0A 111\nTCP 00000000:01BB 0A 222\nSOCK 111\n",
        )
        .unwrap();
        assert_eq!(details.listen_addresses, vec!["0.0.0.0:80".to_owned()]);
    }

    #[test]
    fn isolated_netns_lists_listen_without_fd_inodes() {
        let details = parse_inspect(
            &base(),
            "CMD java -jar app.jar\nNETNS isolated\nTCP 00000000:1F90 0A 111\nTCP 00000000:01BB 0A 222\n",
        )
        .unwrap();
        assert_eq!(
            details.listen_addresses,
            vec!["0.0.0.0:8080".to_owned(), "0.0.0.0:443".to_owned()]
        );
    }

    #[test]
    fn docker_inspect_fills_cwd_exe_log_when_proc_is_unreadable() {
        let details = parse_inspect(
            &base(),
            "CMD java -jar app.jar\nDCWD /app\nDEXE /usr/bin/java\nDLOG /var/lib/docker/containers/abc/abc-json.log\nENV PWD=/app\nIMG repo/app:1\nCG 0::/docker/eb802232440def\nLISTEN :8080\n",
        )
        .unwrap();
        assert_eq!(details.cwd.as_deref(), Some("/app"));
        assert_eq!(details.exe.as_deref(), Some("/usr/bin/java"));
        assert_eq!(
            details.log_paths,
            vec!["/var/lib/docker/containers/abc/abc-json.log".to_owned()]
        );
        assert_eq!(details.listen_addresses, vec!["0.0.0.0:8080".to_owned()]);
        assert_eq!(details.image.as_deref(), Some("repo/app:1"));
        assert_eq!(
            details.process.container_id.as_deref(),
            Some("eb802232440d")
        );
    }

    #[test]
    fn tcp6_loopback_decodes() {
        assert_eq!(
            decode_proc_local("00000000000000000000000001000000:1F90", true).as_deref(),
            Some("[::1]:8080")
        );
        let details = parse_inspect(
            &base(),
            "CMD nginx\nTCP6 00000000000000000000000001000000:1F90 0A 9\nSOCK 9\n",
        )
        .unwrap();
        assert_eq!(details.listen_addresses, vec!["[::1]:8080".to_owned()]);
    }
}
