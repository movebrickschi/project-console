//! Remote system-information collector and PCM1 parser.
//!
//! The daemon feeds a POSIX or PowerShell script over an exec channel and
//! parses a small tagged text format. Keeping the wire format dumb means the
//! same parser covers Linux `/proc`, BusyBox, and Windows OpenSSH.

use std::collections::BTreeMap;

use console_proto::HostProcess;

use super::elevate::{SUDO_REJECTED_NOTICE, sudo_prelude};
use super::process_kind::{classify, display_name, program_of, same_container_id};

/// Counters from `/proc/stat` (or the Windows equivalent).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct CpuCounters {
    pub idle: u64,
    pub total: u64,
}

/// One mounted filesystem before IO rates are attached.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct RawDisk {
    pub path: String,
    pub used_bytes: u64,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub fstype: Option<String>,
    pub device: Option<String>,
}

/// Raw sample before rates are computed against the previous one.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct RawSample {
    pub hostname: Option<String>,
    pub os: Option<String>,
    pub kernel: Option<String>,
    pub timezone: Option<String>,
    pub ips: Vec<String>,
    pub uptime_secs: Option<u64>,
    pub load1_milli: Option<u32>,
    pub load5_milli: Option<u32>,
    pub load15_milli: Option<u32>,
    pub cpu: Option<CpuCounters>,
    pub cpu_cores: Option<u32>,
    pub cpu_core_counters: Vec<(u32, CpuCounters)>,
    pub cpu_core_percent: Vec<(u32, u32)>,
    pub mem_total_bytes: Option<u64>,
    pub mem_available_bytes: Option<u64>,
    pub mem_free_bytes: Option<u64>,
    pub buffers_bytes: Option<u64>,
    pub cached_bytes: Option<u64>,
    pub swap_total_bytes: Option<u64>,
    pub swap_free_bytes: Option<u64>,
    pub disks: Vec<RawDisk>,
    pub disk_io: Vec<(String, u64, u64)>,
    pub nics: Vec<(String, u64, u64)>,
    pub processes: Vec<HostProcess>,
    /// The container runtime is installed but refused to list containers;
    /// names and images in `processes` are therefore missing.
    pub runtime_notice: Option<String>,
    pub error: Option<String>,
}

impl RawSample {
    pub(crate) fn mem_used_bytes(&self) -> Option<u64> {
        let total = self.mem_total_bytes?;
        if let Some(available) = self.mem_available_bytes {
            return Some(total.saturating_sub(available));
        }
        let free = self.mem_free_bytes.unwrap_or(0);
        let buffers = self.buffers_bytes.unwrap_or(0);
        let cached = self.cached_bytes.unwrap_or(0);
        Some(total.saturating_sub(free.saturating_add(buffers).saturating_add(cached)))
    }

    pub(crate) fn mem_cached_bytes(&self) -> Option<u64> {
        match (self.buffers_bytes, self.cached_bytes) {
            (None, None) => None,
            (buffers, cached) => Some(buffers.unwrap_or(0).saturating_add(cached.unwrap_or(0))),
        }
    }

    pub(crate) fn swap_used_bytes(&self) -> Option<u64> {
        let total = self.swap_total_bytes?;
        Some(total.saturating_sub(self.swap_free_bytes.unwrap_or(0)))
    }
}

pub(crate) fn parse_pcm1(text: &str) -> RawSample {
    if !text.contains("PCM1") {
        return RawSample {
            error: Some("host did not return a system snapshot".to_owned()),
            ..RawSample::default()
        };
    }
    let mut sample = RawSample::default();
    // `(id, name, image)` from the container runtime, overlaid once every
    // process is known since the listing may arrive before or after them.
    let mut containers: Vec<(String, String, Option<String>)> = Vec::new();
    let mut runtime_failures: Vec<String> = Vec::new();
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line == "PCM1" {
            continue;
        }
        let Some((tag, rest)) = line.split_once(' ') else {
            continue;
        };
        let rest = rest.trim();
        match tag {
            "H" => sample.hostname = non_empty(rest),
            "K" => {
                let mut parts = rest.splitn(2, ' ');
                if sample.os.is_none() {
                    sample.os = parts.next().and_then(non_empty);
                } else {
                    parts.next();
                }
                sample.kernel = parts.next().and_then(non_empty);
            }
            "O" => {
                if let Some(os) = non_empty(rest) {
                    sample.os = Some(os);
                }
            }
            "TZ" => sample.timezone = non_empty(rest),
            "U" => sample.uptime_secs = parse_float_as_u64(rest),
            "L" => parse_load(rest, &mut sample),
            "C" => sample.cpu = parse_cpu(rest),
            "CC" => sample.cpu_cores = rest.parse().ok(),
            "CX" => parse_core_counters(rest, &mut sample),
            "CP" => parse_core_percent(rest, &mut sample),
            "MT" => sample.mem_total_bytes = rest.parse().ok(),
            "MA" => sample.mem_available_bytes = rest.parse().ok(),
            "MF" => sample.mem_free_bytes = rest.parse().ok(),
            "MB" => sample.buffers_bytes = rest.parse().ok(),
            "MC" => sample.cached_bytes = rest.parse().ok(),
            "ST" => sample.swap_total_bytes = rest.parse().ok(),
            "SF" => sample.swap_free_bytes = rest.parse().ok(),
            "I" => {
                if let Some(ip) = rest.split_whitespace().last().and_then(non_empty)
                    && is_usable_ip(&ip)
                    && !sample.ips.iter().any(|existing| existing == &ip)
                {
                    sample.ips.push(ip);
                }
            }
            "N" => {
                let mut parts = rest.split_whitespace();
                if let (Some(name), Some(rx), Some(tx)) = (parts.next(), parts.next(), parts.next())
                    && let (Ok(rx), Ok(tx)) = (rx.parse(), tx.parse())
                {
                    let name = name.trim_end_matches(':').to_owned();
                    if !name.is_empty() {
                        sample.nics.push((name, rx, tx));
                    }
                }
            }
            "D" => {
                let mut parts = rest.split_whitespace();
                if let (Some(path), Some(total), Some(used), Some(avail)) =
                    (parts.next(), parts.next(), parts.next(), parts.next())
                    && let (Ok(total), Ok(used), Ok(avail)) =
                        (total.parse(), used.parse(), avail.parse())
                {
                    let fstype = parts
                        .next()
                        .and_then(non_empty)
                        .filter(|value| value != "-");
                    let device = parts
                        .next()
                        .and_then(non_empty)
                        .map(|value| normalize_device(&value));
                    sample.disks.push(RawDisk {
                        path: path.to_owned(),
                        used_bytes: used,
                        total_bytes: total,
                        available_bytes: avail,
                        fstype,
                        device,
                    });
                }
            }
            "DS" => {
                let mut parts = rest.split_whitespace();
                if let (Some(name), Some(read), Some(write)) =
                    (parts.next(), parts.next(), parts.next())
                    && let (Ok(read), Ok(write)) = (read.parse(), write.parse())
                {
                    sample.disk_io.push((normalize_device(name), read, write));
                }
            }
            "P" => {
                if let Some(process) = parse_process(rest) {
                    sample.processes.push(process);
                }
            }
            "CN" => {
                let mut parts = rest.split_whitespace();
                if let (Some(id), Some(name)) = (parts.next(), parts.next())
                    && let Some(name) = non_empty(name.trim_start_matches('/'))
                {
                    containers.push((id.to_owned(), name, parts.next().and_then(non_empty)));
                }
            }
            "CNE" => {
                if let Some(failure) = describe_runtime_failure(rest) {
                    runtime_failures.push(failure);
                }
            }
            "E" if !rest.is_empty() => sample.error = Some(rest.to_owned()),
            _ => {}
        }
    }
    if !containers.is_empty() {
        for process in &mut sample.processes {
            let Some(container_id) = process.container_id.as_deref() else {
                continue;
            };
            if let Some((_, name, image)) = containers
                .iter()
                .find(|(id, _, _)| same_container_id(id, container_id))
            {
                process.name = Some(name.clone());
                process.image = image.clone();
            }
        }
    }
    // A runtime that answered makes another one's refusal moot: the names
    // are there. Only when nothing answered is the blank column worth a note.
    if containers.is_empty()
        && !runtime_failures.is_empty()
        && sample
            .processes
            .iter()
            .any(|process| process.container_id.is_some())
    {
        sample.runtime_notice = Some(runtime_failures.join("; "));
    }
    sample
}

/// Turns a `CNE <runtime> <exit status> <stderr>` report into a sentence the
/// operator can act on. The stderr is the last attempt's: sudo's complaint
/// when the login user was refused and sudo was tried, the runtime's own when
/// there was no sudo to try.
fn describe_runtime_failure(rest: &str) -> Option<String> {
    let mut parts = rest.splitn(3, ' ');
    let runtime = parts.next().filter(|value| !value.is_empty())?;
    let status = parts.next().unwrap_or("");
    let stderr = parts.next().map(str::trim).unwrap_or("");
    let lowered = stderr.to_ascii_lowercase();
    let reason = if lowered.contains("incorrect password")
        || lowered.contains("try again")
        || lowered.contains("no password was provided")
    {
        format!("{runtime} refused the login user and {SUDO_REJECTED_NOTICE}")
    } else if lowered.contains("not in the sudoers") || lowered.contains("not allowed to execute") {
        format!("{runtime} refused the login user, who is not allowed to run it through sudo")
    } else if lowered.contains("a password is required") {
        format!(
            "{runtime} refused the login user (not in the docker group) and sudo wants a password: store the sudo password in the host settings, or allow passwordless sudo"
        )
    } else if lowered.contains("must have a tty") || lowered.contains("requiretty") {
        format!(
            "{runtime} refused the login user (not in the docker group) and sudo insists on a terminal (requiretty), so the daemon cannot elevate"
        )
    } else if lowered.contains("permission denied") {
        format!(
            "the login user may not talk to {runtime} (not in the docker group, and there is no sudo to fall back on)"
        )
    } else if status == "124" {
        format!("{runtime} ps did not answer within 5s")
    } else if lowered.contains("cannot connect") || lowered.contains("is the docker daemon running")
    {
        format!("{runtime} is installed but its daemon is not running")
    } else if !stderr.is_empty() {
        format!("{runtime} ps failed: {stderr}")
    } else {
        format!("{runtime} ps failed with exit status {status}")
    };
    Some(reason)
}

pub(crate) fn cpu_percent_milli(previous: CpuCounters, current: CpuCounters) -> Option<u32> {
    let total = current.total.saturating_sub(previous.total);
    if total == 0 {
        return None;
    }
    let idle = current.idle.saturating_sub(previous.idle);
    let busy = total.saturating_sub(idle);
    Some(u32::try_from(busy.saturating_mul(100_000) / total).unwrap_or(u32::MAX))
}

pub(crate) fn nic_bps(previous: u64, current: u64, elapsed_ms: u64) -> u64 {
    if elapsed_ms == 0 || current < previous {
        return 0;
    }
    current.saturating_sub(previous).saturating_mul(1_000) / elapsed_ms
}

fn parse_load(rest: &str, sample: &mut RawSample) {
    let mut parts = rest.split_whitespace();
    sample.load1_milli = parts.next().and_then(parse_milli);
    sample.load5_milli = parts.next().and_then(parse_milli);
    sample.load15_milli = parts.next().and_then(parse_milli);
}

fn parse_core_counters(rest: &str, sample: &mut RawSample) {
    let mut parts = rest.splitn(2, ' ');
    let Some(index) = parts.next().and_then(|value| value.parse().ok()) else {
        return;
    };
    if let Some(counters) = parts.next().and_then(parse_cpu) {
        sample.cpu_core_counters.push((index, counters));
    }
}

fn parse_core_percent(rest: &str, sample: &mut RawSample) {
    let mut parts = rest.split_whitespace();
    let Some(index) = parts.next().and_then(|value| value.parse().ok()) else {
        return;
    };
    if let Some(milli) = parts.next().and_then(parse_milli) {
        sample.cpu_core_percent.push((index, milli));
    }
}

pub(crate) fn normalize_device(name: &str) -> String {
    name.rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(name)
        .to_owned()
}

fn parse_cpu(rest: &str) -> Option<CpuCounters> {
    let mut values = rest
        .split_whitespace()
        .filter_map(|part| part.parse::<u64>().ok());
    let user = values.next()?;
    let nice = values.next().unwrap_or(0);
    let system = values.next().unwrap_or(0);
    let idle = values.next()?;
    let iowait = values.next().unwrap_or(0);
    let irq = values.next().unwrap_or(0);
    let softirq = values.next().unwrap_or(0);
    let steal = values.next().unwrap_or(0);
    let rest: u64 = values.sum();
    let idle_all = idle.saturating_add(iowait);
    let total = user
        .saturating_add(nice)
        .saturating_add(system)
        .saturating_add(idle)
        .saturating_add(iowait)
        .saturating_add(irq)
        .saturating_add(softirq)
        .saturating_add(steal)
        .saturating_add(rest);
    Some(CpuCounters {
        idle: idle_all,
        total,
    })
}

/// Longest command line kept for display. A JVM classpath or a node bundle can
/// run to tens of kilobytes per process, and 400 of them would push the
/// `ssh.processes` reply past the IPC frame limit. Inspect reads the full
/// `/proc/<pid>/cmdline` separately.
const MAX_COMMAND_CHARS: usize = 1_024;

fn clip_command(command: String) -> String {
    match command.char_indices().nth(MAX_COMMAND_CHARS) {
        Some((cut, _)) => format!("{}…", &command[..cut]),
        None => command,
    }
}

fn parse_process(rest: &str) -> Option<HostProcess> {
    let mut parts = rest.splitn(10, ' ');
    let pid = parts.next()?.parse().ok()?;
    let ppid = parts.next()?.parse().ok();
    let user = parts.next().unwrap_or("-").to_owned();
    let cpu_percent_milli = parse_milli(parts.next().unwrap_or("0")).unwrap_or(0);
    let mem_percent_milli = parse_milli(parts.next().unwrap_or("0")).unwrap_or(0);
    let rss_bytes = parts.next()?.parse().ok()?;
    let state = parts.next().unwrap_or("?").to_owned();
    let eighth = parts.next().unwrap_or("-");
    let ninth = parts.next();
    let tenth = parts.next();
    let (etime_secs, cgroup, command) = if eighth.bytes().all(|byte| byte.is_ascii_digit()) {
        match (ninth, tenth) {
            (Some(marker), Some(command)) if looks_like_cgroup(marker) => (
                eighth.parse().ok(),
                non_dash(marker),
                command.trim().to_owned(),
            ),
            (Some(first), Some(rest)) => (
                eighth.parse().ok(),
                None,
                format!("{first} {rest}").trim().to_owned(),
            ),
            (Some(command), None) => (eighth.parse().ok(), None, command.trim().to_owned()),
            (None, _) => (eighth.parse().ok(), None, "-".to_owned()),
        }
    } else {
        let command = match (ninth, tenth) {
            (Some(mid), Some(rest)) => format!("{eighth} {mid} {rest}"),
            (Some(rest), None) => format!("{eighth} {rest}"),
            (None, _) => eighth.to_owned(),
        };
        (None, None, command.trim().to_owned())
    };
    let (info, container_id, unit) = classify(&command, cgroup.as_deref());
    let name = display_name(&command, &info, unit.as_deref());
    let program = program_of(&command, &info);
    let command = clip_command(command);
    Some(HostProcess {
        pid,
        ppid,
        user,
        cpu_percent_milli,
        mem_percent_milli,
        rss_bytes,
        state,
        etime_secs,
        command,
        kind: info.kind.to_owned(),
        family: info.family,
        label: info.label.to_owned(),
        name,
        program,
        image: None,
        container_id,
        unit,
    })
}

fn non_dash(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() || trimmed == "-" {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn looks_like_cgroup(value: &str) -> bool {
    if value == "-" || value.ends_with(".service") {
        return true;
    }
    for prefix in ["docker-", "libpod-", "crio-", "cri-containerd-"] {
        if let Some(rest) = value.strip_prefix(prefix) {
            let hex_len = rest.chars().take_while(|ch| ch.is_ascii_hexdigit()).count();
            if hex_len >= 12 {
                return true;
            }
        }
    }
    value.len() >= 12 && value.chars().all(|ch| ch.is_ascii_hexdigit())
}

fn parse_milli(value: &str) -> Option<u32> {
    if let Some((whole, frac)) = value.split_once('.') {
        let whole: u32 = whole.parse().ok()?;
        let mut frac_digits: u32 = 0;
        for (index, ch) in frac.chars().take(3).enumerate() {
            frac_digits += ch.to_digit(10)? * 10u32.pow(2 - index as u32);
        }
        Some(whole.saturating_mul(1_000).saturating_add(frac_digits))
    } else {
        value.parse::<u32>().ok().map(|n| n.saturating_mul(1_000))
    }
}

fn parse_float_as_u64(value: &str) -> Option<u64> {
    if let Some((whole, _)) = value.split_once('.') {
        whole.parse().ok()
    } else {
        value.parse().ok()
    }
}

fn non_empty(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn is_usable_ip(ip: &str) -> bool {
    ip != "127.0.0.1" && ip != "::1" && ip != "0.0.0.0"
}

/// POSIX collector printed as PCM1. Fed to `sh -s` on stdin.
pub(crate) const POSIX_COLLECTOR: &str = r#"
echo PCM1
echo "H $(hostname 2>/dev/null || uname -n 2>/dev/null || echo -)"
echo "K $(uname -s 2>/dev/null) $(uname -r 2>/dev/null)"
echo "TZ $(date +%z 2>/dev/null) $(date +%Z 2>/dev/null)"
if [ -r /etc/os-release ]; then
  NAME=
  PRETTY_NAME=
  # shellcheck disable=SC1091
  . /etc/os-release 2>/dev/null
  if [ -n "$NAME" ]; then
    echo "O $NAME"
  elif [ -n "$PRETTY_NAME" ]; then
    echo "O $PRETTY_NAME"
  fi
fi
if [ -r /proc/uptime ]; then
  read u _ < /proc/uptime
  echo "U $u"
fi
if [ -r /proc/loadavg ]; then
  read l1 l5 l15 _ < /proc/loadavg
  echo "L $l1 $l5 $l15"
fi
if [ -r /proc/stat ]; then
  read _ user nice system idle iowait irq softirq steal _ < /proc/stat
  echo "C $user $nice $system $idle ${iowait:-0} ${irq:-0} ${softirq:-0} ${steal:-0}"
  cores=$(grep -c '^processor' /proc/cpuinfo 2>/dev/null || echo 0)
  echo "CC $cores"
  awk '/^cpu[0-9]/ {
    idx=$1; sub(/^cpu/, "", idx);
    printf "CX %s", idx;
    for (i=2; i<=9 && i<=NF; i++) printf " %s", $i;
    print ""
  }' /proc/stat
fi
if [ -r /proc/meminfo ]; then
  awk '
    /^MemTotal:/{printf "MT %s\n",$2*1024}
    /^MemAvailable:/{printf "MA %s\n",$2*1024}
    /^MemFree:/{printf "MF %s\n",$2*1024}
    /^Buffers:/{printf "MB %s\n",$2*1024}
    /^Cached:/{printf "MC %s\n",$2*1024}
    /^SwapTotal:/{printf "ST %s\n",$2*1024}
    /^SwapFree:/{printf "SF %s\n",$2*1024}
  ' /proc/meminfo
fi
if command -v ip >/dev/null 2>&1; then
  ip -o -4 addr show 2>/dev/null | awk '{gsub(/\/.*/, "", $4); print "I",$2,$4}'
elif command -v hostname >/dev/null 2>&1; then
  hostname -I 2>/dev/null | tr ' ' '\n' | awk 'NF{print "I -",$1}'
fi
if [ -r /proc/net/dev ]; then
  awk -F: 'NR>2 {
    gsub(/ /, "", $1);
    n=split($2, a, " ");
    if (n>=9) print "N",$1,a[1],a[9];
  }' /proc/net/dev
fi
dfout=$(df -PT -k 2>/dev/null)
if [ -z "$dfout" ]; then
  dfout=$(df -P -k 2>/dev/null)
fi
printf '%s\n' "$dfout" | awk '
NR==1 { has_type = ($2=="Type" || $2=="type"); next }
{
  if (has_type) {
    fs=$1; typ=$2; total=$3; used=$4; avail=$5; mount=$7;
    for (i=8; i<=NF; i++) mount=mount" "$i
  } else {
    fs=$1; typ="-"; total=$2; used=$3; avail=$4; mount=$6;
    for (i=7; i<=NF; i++) mount=mount" "$i
  }
  if (fs ~ /^(tmpfs|devtmpfs|overlay|squashfs|udev|none|cgroup)$/) next
  if (mount ~ /^\/(dev|proc|sys|run|snap)/) next
  print "D", mount, total*1024, used*1024, avail*1024, typ, fs
}'
if [ -r /proc/diskstats ]; then
  awk '{ print "DS", $3, $6*512, $10*512 }' /proc/diskstats
fi
if command -v ps >/dev/null 2>&1; then
  ps -eo pid=,ppid=,user=,pcpu=,pmem=,rss=,stat=,etimes=,args= --sort=-pcpu 2>/dev/null | awk 'NR<=20 {
    pid=$1; ppid=$2; user=$3; cpu=$4; mem=$5; rss=$6; st=$7; et=$8;
    $1=$2=$3=$4=$5=$6=$7=$8="";
    sub(/^ +/, "", $0);
    printf "P %s %s %s %s %s %d %s %s - %s\n", pid, ppid, user, cpu, mem, rss*1024, st, et, $0
  }'
fi
"#;

/// PowerShell collector for Windows OpenSSH hosts.
pub(crate) const WINDOWS_COLLECTOR: &str = r#"
Write-Output 'PCM1'
try {
  Write-Output ("H " + $env:COMPUTERNAME)
  Write-Output ("K Windows " + [Environment]::OSVersion.Version.ToString())
  $os = Get-CimInstance Win32_OperatingSystem
  if ($os.Caption) { Write-Output ("O " + $os.Caption.Trim()) }
  $tz = [TimeZoneInfo]::Local
  $offset = $tz.GetUtcOffset((Get-Date))
  $sign = if ($offset.Ticks -ge 0) { '+' } else { '-' }
  $abs = [TimeSpan]::FromTicks([Math]::Abs($offset.Ticks))
  Write-Output ("TZ " + $sign + $abs.ToString('hhmm') + " " + $tz.Id)
  $uptime = [int]((Get-Date) - $os.LastBootUpTime).TotalSeconds
  Write-Output ("U " + $uptime)
  Write-Output ("MT " + ($os.TotalVisibleMemorySize * 1024))
  Write-Output ("MA " + ($os.FreePhysicalMemory * 1024))
  Write-Output ("MF " + ($os.FreePhysicalMemory * 1024))
  Write-Output ("ST " + ($os.TotalVirtualMemorySize * 1024))
  Write-Output ("SF " + ($os.FreeVirtualMemory * 1024))
  Write-Output ("CC " + [Environment]::ProcessorCount)
  Get-CimInstance Win32_PerfFormattedData_PerfOS_Processor -ErrorAction SilentlyContinue |
    Where-Object { $_.Name -ne '_Total' } |
    ForEach-Object { Write-Output ("CP " + $_.Name + " " + $_.PercentProcessorTime) }
  Get-NetIPAddress -AddressFamily IPv4 -ErrorAction SilentlyContinue | ForEach-Object {
    Write-Output ("I " + $_.InterfaceAlias + " " + $_.IPAddress)
  }
  Get-NetAdapterStatistics -ErrorAction SilentlyContinue | ForEach-Object {
    Write-Output ("N " + $_.Name + " " + $_.ReceivedBytes + " " + $_.SentBytes)
  }
  Get-CimInstance Win32_LogicalDisk -Filter "DriveType=3" | ForEach-Object {
    $fs = if ($_.FileSystem) { $_.FileSystem } else { '-' }
    Write-Output ("D " + $_.DeviceID + " " + $_.Size + " " + ($_.Size - $_.FreeSpace) + " " + $_.FreeSpace + " " + $fs + " " + $_.DeviceID)
  }
  Get-Process | Sort-Object CPU -Descending | Select-Object -First 20 | ForEach-Object {
    $rss = [int64]($_.WorkingSet64)
    $cmd = $_.ProcessName
    $etime = 0
    if ($_.StartTime) { $etime = [int]((Get-Date) - $_.StartTime).TotalSeconds }
    Write-Output ("P " + $_.Id + " 0 " + $_.StartInfo.UserName + " 0 0 " + $rss + " R " + $etime + " - " + $cmd)
  }
} catch {
  Write-Output ("E " + $_.Exception.Message)
}
"#;

/// Full process listing (POSIX). The container runtime is asked through the
/// `ctr` helper, with the host's sudo password when one is stored.
pub(crate) fn posix_processes_script(sudo_password: Option<&str>) -> String {
    let prelude = sudo_prelude(sudo_password);
    format!("{POSIX_PROCESSES}{prelude}{CONTAINER_LISTING}")
}

const POSIX_PROCESSES: &str = r#"
if command -v ps >/dev/null 2>&1; then
  ps -eo pid=,ppid=,user=,pcpu=,pmem=,rss=,stat=,etimes=,args= --sort=-pcpu 2>/dev/null | awk 'NR<=400 {
    pid=$1; ppid=$2; user=$3; cpu=$4; mem=$5; rss=$6; st=$7; et=$8;
    $1=$2=$3=$4=$5=$6=$7=$8="";
    sub(/^ +/, "", $0);
    printf "P %s %s %s %s %s %d %s %s ", pid, ppid, user, cpu, mem, rss*1024, st, et
    cg="-"; svc=""
    cgfile="/proc/" pid "/cgroup"
    while ((getline cgline < cgfile) > 0) {
      if (cg == "-") {
        if (match(cgline, /docker-[0-9a-f]+/)) {
          tok=substr(cgline, RSTART, RLENGTH)
          if (length(tok) >= 19) cg=tok
        }
        if (cg == "-" && match(cgline, /\/docker\/[0-9a-f]+/)) {
          tok=substr(cgline, RSTART + 8, RLENGTH - 8)
          if (length(tok) >= 12) cg="docker-" tok
        }
        if (cg == "-" && match(cgline, /libpod-[0-9a-f]+/)) {
          tok=substr(cgline, RSTART, RLENGTH)
          if (length(tok) >= 19) cg=tok
        }
        if (cg == "-" && match(cgline, /\/libpod\/[0-9a-f]+/)) {
          tok=substr(cgline, RSTART + 8, RLENGTH - 8)
          if (length(tok) >= 12) cg="libpod-" tok
        }
        if (cg == "-" && match(cgline, /crio-[0-9a-f]+/)) {
          tok=substr(cgline, RSTART, RLENGTH)
          if (length(tok) >= 17) cg=tok
        }
        if (cg == "-" && match(cgline, /\/crio\/[0-9a-f]+/)) {
          tok=substr(cgline, RSTART + 6, RLENGTH - 6)
          if (length(tok) >= 12) cg="crio-" tok
        }
        if (cg == "-" && match(cgline, /cri-containerd-[0-9a-f]+/)) {
          tok=substr(cgline, RSTART, RLENGTH)
          if (length(tok) >= 27) cg=tok
        }
      }
      if (svc == "") {
        nseg = split(cgline, segs, "/")
        for (si = nseg; si >= 1; si--) {
          if (segs[si] ~ /\.service$/ && segs[si] !~ /^user@/) { svc = segs[si]; break }
        }
      }
    }
    close(cgfile)
    if (cg == "-" && svc != "") cg=svc
    printf "%s %s\n", cg, $0
  }'
fi
"#;

/// Container names and images cannot be read from /proc; only the runtime
/// knows them. One listing per runtime present, so every process of a
/// container can be labelled with what an operator called it rather than a
/// hex id. A runtime that refuses reports why on a `CNE` line, quoting what
/// the last attempt — sudo's, when it got that far — said on stderr.
const CONTAINER_LISTING: &str = r#"
if command -v timeout >/dev/null 2>&1; then
  wrap="timeout 5"
else
  wrap=""
fi
for bin in docker podman; do
  command -v "$bin" >/dev/null 2>&1 || continue
  out=$(ctr $wrap "$bin" ps --no-trunc --format '{{.ID}} {{.Names}} {{.Image}}')
  rc=$?
  if [ $rc -eq 0 ]; then
    printf '%s\n' "$out" | awk 'NF>=2 { print "CN", $1, $2, $3 }'
  else
    printf 'CNE %s %s %s\n' "$bin" "$rc" "$(head -c 400 "$pc_err" 2>/dev/null | tr '\n\r' '  ')"
  fi
done
"#;

/// Listening sockets plus established connections (POSIX).
pub(crate) const POSIX_CONNECTIONS: &str = r#"
dump() {
  awk '{
    proto=$1; state=$2; local=$5; remote=$6;
    listen=(state=="LISTEN" || state=="UNCONN" || state=="UDP") ? 1 : 0;
    pid="-"; proc="-";
    if (match($0, /pid=[0-9]+/)) { pid=substr($0, RSTART+4, RLENGTH-4) }
    if (match($0, /\(\("[^"]+"/)) {
      s=substr($0, RSTART+3, RLENGTH-3);
      gsub(/"/, "", s);
      proc=s;
    }
    printf "X %s %s %s %s %s %s %s\n", proto, local, remote, state, pid, proc, listen
  }'
}
if command -v ss >/dev/null 2>&1; then
  ss -H -tulnp 2>/dev/null | dump
  ss -H -tunp 2>/dev/null | dump
elif command -v netstat >/dev/null 2>&1; then
  netstat -tulnp 2>/dev/null | awk 'NR>2 {
    proto=$1; local=$4; remote=$5; state=$6;
    listen=(state=="LISTEN" || proto ~ /udp/) ? 1 : 0;
    pid="-"; proc="-";
    extra=$NF;
    if (split(extra, a, "/") == 2) { pid=a[1]; proc=a[2] }
    printf "X %s %s %s %s %s %s %s\n", proto, local, remote, state, pid, proc, listen
  }'
fi
"#;

/// Directory listing used by the terminal path picker.
pub(crate) fn posix_list_paths_command(path: &str) -> String {
    let target = posix_target_expression(path);
    format!(
        r#"
target={target}
if [ ! -e "$target" ]; then
  echo "E missing"
  exit 0
fi
if [ -d "$target" ]; then
  printf 'DIR %s\n' "$(cd "$target" && pwd)"
  for f in "$target"/.* "$target"/*; do
    [ -e "$f" ] || continue
    base=$(basename "$f")
    [ "$base" = . ] && continue
    [ "$base" = .. ] && continue
    if [ -d "$f" ]; then
      echo "D $base"
    else
      echo "F $base"
    fi
  done
else
  printf 'DIR %s\n' "$(dirname "$target")"
  echo "F $(basename "$target")"
fi
"#
    )
}

/// Shell expression for `path`. The picker asks for `~` whenever the prompt has
/// not revealed a working directory yet, so `~` and `~/…` expand against the
/// host's `$HOME`; anything else is single-quoted verbatim.
fn posix_target_expression(path: &str) -> String {
    let path = path.trim();
    if path.is_empty() || path == "~" {
        return "\"$HOME\"".to_owned();
    }
    if let Some(rest) = path.strip_prefix("~/") {
        return format!("\"$HOME\"/{}", super::exec::posix_single_quote(rest));
    }
    super::exec::posix_single_quote(path)
}

/// Parses the picker script's output. An `E <reason>` line is the script
/// reporting that it could not list anything, which callers must surface
/// rather than show as an empty `/`.
pub(crate) fn parse_path_listing(
    text: &str,
) -> Result<(String, Vec<console_proto::RemotePathEntry>), String> {
    if let Some(reason) = text
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("E "))
    {
        return Err(reason.trim().to_owned());
    }
    let mut path = "/".to_owned();
    let mut entries = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("DIR ") {
            if !rest.trim().is_empty() {
                path = rest.trim().to_owned();
            }
        } else if let Some(name) = line.strip_prefix("D ") {
            let name = name.trim();
            if !name.is_empty() {
                entries.push(console_proto::RemotePathEntry {
                    path: join_posix(&path, name),
                    name: name.to_owned(),
                    is_dir: true,
                });
            }
        } else if let Some(name) = line.strip_prefix("F ") {
            let name = name.trim();
            if !name.is_empty() {
                entries.push(console_proto::RemotePathEntry {
                    path: join_posix(&path, name),
                    name: name.to_owned(),
                    is_dir: false,
                });
            }
        }
    }
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.cmp(&b.name)));
    Ok((path, entries))
}

pub(crate) fn parse_connections(text: &str) -> Vec<console_proto::HostConnection> {
    let mut items = Vec::new();
    let mut seen = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        let Some(rest) = line.strip_prefix("X ") else {
            continue;
        };
        let mut parts = rest.splitn(7, ' ');
        let protocol = parts.next().unwrap_or("tcp").to_owned();
        let local_address = parts.next().unwrap_or("-").to_owned();
        let remote_address = parts.next().unwrap_or("-").to_owned();
        let state = parts.next().unwrap_or("-").to_owned();
        let pid = parts.next().and_then(|value| value.parse().ok());
        let process = parts
            .next()
            .map(str::trim)
            .filter(|value| !value.is_empty() && *value != "-")
            .map(ToOwned::to_owned);
        let listen = parts.next() == Some("1");
        let key = (
            protocol.clone(),
            local_address.clone(),
            remote_address.clone(),
            state.clone(),
        );
        if seen.contains_key(&key) {
            continue;
        }
        seen.insert(key, ());
        items.push(console_proto::HostConnection {
            protocol,
            local_address,
            remote_address,
            state,
            pid,
            process,
            listen,
        });
    }
    items
}

fn join_posix(base: &str, name: &str) -> String {
    if base == "/" {
        format!("/{name}")
    } else if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

#[cfg(test)]
mod tests {
    use super::super::elevate::sh_check::assert_parses;
    use super::{
        CpuCounters, POSIX_COLLECTOR, cpu_percent_milli, parse_connections, parse_path_listing,
        parse_pcm1, posix_list_paths_command, posix_processes_script,
    };

    #[test]
    fn parses_a_linux_style_snapshot() {
        let text = r#"
PCM1
H web-1
K Linux 5.15.0
U 3661.42
L 0.15 0.10 0.05
C 100 0 50 850 0 0 0 0
CC 4
MT 2147483648
MA 1073741824
ST 1073741824
SF 536870912
I eth0 10.0.0.8
N eth0 1000 2000
N lo 10 10
D / 1000000 400000 600000
P 1 0 root 1.5 0.2 4096 Ss systemd
"#;
        let sample = parse_pcm1(text);
        assert_eq!(sample.hostname.as_deref(), Some("web-1"));
        assert_eq!(sample.os.as_deref(), Some("Linux"));
        assert_eq!(sample.uptime_secs, Some(3661));
        assert_eq!(sample.load1_milli, Some(150));
        assert_eq!(sample.cpu_cores, Some(4));
        assert_eq!(sample.mem_used_bytes(), Some(1_073_741_824));
        assert_eq!(sample.ips, vec!["10.0.0.8".to_owned()]);
        assert_eq!(sample.nics.len(), 2);
        assert_eq!(sample.disks[0].path, "/");
        assert_eq!(sample.processes[0].pid, 1);
        assert_eq!(sample.processes[0].cpu_percent_milli, 1_500);
        assert_eq!(sample.processes[0].etime_secs, None);
        assert_eq!(sample.processes[0].command, "systemd");
    }

    #[test]
    fn parses_elapsed_process_start() {
        let text = "PCM1\nP 42 1 root 0.4 1.2 10240 S 123 systemd --user\n";
        let sample = parse_pcm1(text);
        assert_eq!(sample.processes[0].pid, 42);
        assert_eq!(sample.processes[0].etime_secs, Some(123));
        assert_eq!(sample.processes[0].command, "systemd --user");
    }

    #[test]
    fn docker_compose_command_is_not_a_cgroup() {
        let text = "PCM1\nP 42 1 root 0.0 0.1 1024 S 10 docker-compose up\n";
        let sample = parse_pcm1(text);
        assert_eq!(sample.processes[0].command, "docker-compose up");
        assert_eq!(sample.processes[0].container_id, None);
        assert_eq!(sample.processes[0].kind, "process");
    }

    #[test]
    fn ten_field_cgroup_and_command() {
        let text = "PCM1\nP 42 1 root 0.0 0.1 1024 S 10 - docker-compose up -d\n";
        let sample = parse_pcm1(text);
        assert_eq!(sample.processes[0].command, "docker-compose up -d");
        assert_eq!(sample.processes[0].etime_secs, Some(10));
        assert_eq!(sample.processes[0].container_id, None);
    }

    #[test]
    fn ten_field_docker_v2_cgroup_keeps_nginx_kind() {
        let text =
            "PCM1\nP 9 1 root 0.1 0.1 1024 S 5 docker-0123456789abcdef nginx: worker process\n";
        let sample = parse_pcm1(text);
        assert_eq!(sample.processes[0].command, "nginx: worker process");
        assert_eq!(sample.processes[0].kind, "nginx");
        assert_eq!(
            sample.processes[0].container_id.as_deref(),
            Some("0123456789ab")
        );
    }

    #[test]
    fn ten_field_docker_v1_token_parses_container_id() {
        let text =
            "PCM1\nP 9 1 root 0.1 0.1 1024 S 5 docker-abcdef0123456789 nginx: worker process\n";
        let sample = parse_pcm1(text);
        assert_eq!(
            sample.processes[0].container_id.as_deref(),
            Some("abcdef012345")
        );
        assert_eq!(sample.processes[0].kind, "nginx");
    }

    #[test]
    fn container_names_overlay_processes_by_id_whatever_the_order() {
        let text = "PCM1\n\
            P 9 1 root 0.1 0.1 1024 S 5 docker-0123456789abcdef nginx: worker process\n\
            P 10 1 root 0.1 0.1 1024 S 5 docker-fedcba9876543210 java -jar /opt/app.jar\n\
            P 11 1 root 0.1 0.1 1024 S 5 - /usr/local/bin/myapp --port 80\n\
            CN 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef /shop-nginx nginx:1.25-alpine\n\
            CN fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210 billing\n";
        let sample = parse_pcm1(text);
        // The runtime's name replaces whatever the command line suggested; the
        // image sits beside the program rather than replacing it.
        assert_eq!(sample.processes[0].name.as_deref(), Some("shop-nginx"));
        assert_eq!(
            sample.processes[0].image.as_deref(),
            Some("nginx:1.25-alpine")
        );
        assert_eq!(sample.processes[0].program.as_deref(), Some("nginx"));
        assert_eq!(sample.processes[1].name.as_deref(), Some("billing"));
        assert_eq!(sample.processes[1].image, None);
        assert_eq!(sample.processes[1].program.as_deref(), Some("app.jar"));
        // Outside a container the command line is all there is.
        assert_eq!(sample.processes[2].name.as_deref(), Some("myapp"));
        assert_eq!(sample.processes[2].program.as_deref(), Some("myapp"));
        assert_eq!(sample.runtime_notice, None);
    }

    #[test]
    fn a_refusing_runtime_is_explained_only_when_it_left_containers_unnamed() {
        let denied = "PCM1\n\
            P 9 1 root 0.1 0.1 1024 S 5 docker-0123456789abcdef nginx: worker process\n\
            CNE docker 1 permission denied while trying to connect to the Docker daemon socket at unix:///var/run/docker.sock\n";
        let sample = parse_pcm1(denied);
        assert_eq!(sample.processes[0].name.as_deref(), Some("worker"));
        assert!(
            sample
                .runtime_notice
                .as_deref()
                .is_some_and(|notice| notice.contains("docker group")),
            "{:?}",
            sample.runtime_notice
        );

        let timed_out = "PCM1\n\
            P 9 1 root 0.1 0.1 1024 S 5 docker-0123456789abcdef nginx: worker process\n\
            CNE docker 124 \n";
        assert!(
            parse_pcm1(timed_out)
                .runtime_notice
                .as_deref()
                .is_some_and(|notice| notice.contains("within 5s"))
        );

        // No container processes on the host: nothing was missing, no note.
        let irrelevant = "PCM1\n\
            P 11 1 root 0.1 0.1 1024 S 5 - /usr/local/bin/myapp\n\
            CNE docker 1 permission denied\n";
        assert_eq!(parse_pcm1(irrelevant).runtime_notice, None);

        // podman answered, so docker's refusal changes nothing.
        let covered = "PCM1\n\
            P 9 1 root 0.1 0.1 1024 S 5 docker-0123456789abcdef nginx: worker process\n\
            CNE docker 1 permission denied\n\
            CN 0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef web nginx:1\n";
        let sample = parse_pcm1(covered);
        assert_eq!(sample.processes[0].name.as_deref(), Some("web"));
        assert_eq!(sample.runtime_notice, None);
    }

    #[test]
    fn sudo_outcomes_are_told_apart_in_the_notice() {
        let notice = |stderr: &str| {
            parse_pcm1(&format!(
                "PCM1\nP 9 1 root 0.1 0.1 1024 S 5 docker-0123456789abcdef nginx: worker process\nCNE docker 1 {stderr}\n"
            ))
            .runtime_notice
            .expect("a refused runtime leaves a notice")
        };
        // sudo -n asked for a password: the operator can store one.
        assert!(
            notice("sudo: a password is required").contains("store the sudo password"),
            "{}",
            notice("sudo: a password is required")
        );
        // The stored one was wrong.
        let rejected = notice(
            "Sorry, try again.  sudo: no password was provided  sudo: 1 incorrect password attempt",
        );
        assert!(
            rejected.contains("rejected the stored sudo password"),
            "{rejected}"
        );
        // The login user may not sudo at all.
        let barred = notice("deploy is not in the sudoers file.  This incident will be reported.");
        assert!(
            barred.contains("not allowed to run it through sudo"),
            "{barred}"
        );
        // sudo wants a terminal the exec channel does not have.
        let tty = notice("sudo: sorry, you must have a tty to run sudo");
        assert!(tty.contains("requiretty"), "{tty}");
    }

    #[test]
    fn the_listing_script_asks_the_runtime_through_the_sudo_helper() {
        let script = posix_processes_script(None);
        assert!(script.contains("ps -eo pid=,ppid="), "{script}");
        assert!(script.contains("{{.ID}} {{.Names}} {{.Image}}"), "{script}");
        assert!(script.contains("out=$(ctr $wrap \"$bin\" ps"), "{script}");
        assert!(script.contains("sudo -n \"$@\" </dev/null"), "{script}");
        assert!(script.contains("printf 'CNE %s %s %s\\n'"), "{script}");
        assert!(script.contains("PC_SUDO_PW=''"), "{script}");
        // The helper must be defined before the listing that calls it.
        let helper = script.find("ctr() {").expect("helper");
        let listing = script.find("out=$(ctr").expect("listing");
        assert!(helper < listing, "{script}");

        let with_password = posix_processes_script(Some("s3cret"));
        assert!(
            with_password.contains("PC_SUDO_PW='s3cret'"),
            "{with_password}"
        );
        assert!(with_password.contains("sudo -S -p ''"), "{with_password}");
        assert_parses(
            "processes.sh",
            &posix_processes_script(Some("it's a $ecret `x`")),
        );
        assert_parses("collector.sh", POSIX_COLLECTOR);
    }

    #[test]
    fn parses_per_core_memory_and_disk_detail() {
        let text = r#"
PCM1
H web-1
K Linux 5.15.0
O CentOS Linux
TZ +0800 CST
C 100 0 50 850 0 0 0 0
CC 2
CX 0 50 0 10 940 0 0 0 0
CX 1 80 0 20 900 0 0 0 0
CP 0 4.2
MT 2147483648
MA 1073741824
MF 268435456
MB 134217728
MC 536870912
D / 1000000 400000 600000 ext4 /dev/vda1
DS vda1 2048 4096
"#;
        let sample = parse_pcm1(text);
        assert_eq!(sample.os.as_deref(), Some("CentOS Linux"));
        assert_eq!(sample.timezone.as_deref(), Some("+0800 CST"));
        assert_eq!(sample.cpu_core_counters.len(), 2);
        assert_eq!(sample.cpu_core_percent, vec![(0, 4_200)]);
        assert_eq!(sample.mem_free_bytes, Some(268_435_456));
        assert_eq!(sample.mem_cached_bytes(), Some(671_088_640));
        assert_eq!(sample.disks[0].fstype.as_deref(), Some("ext4"));
        assert_eq!(sample.disks[0].device.as_deref(), Some("vda1"));
        assert_eq!(sample.disk_io, vec![("vda1".to_owned(), 2048, 4096)]);
    }

    #[test]
    fn cpu_percent_is_computed_from_idle_delta() {
        let previous = CpuCounters {
            idle: 80,
            total: 100,
        };
        let current = CpuCounters {
            idle: 90,
            total: 200,
        };
        // busy 90 / total 100 = 90%
        assert_eq!(cpu_percent_milli(previous, current), Some(90_000));
    }

    #[test]
    fn path_listing_splits_dirs_and_files() {
        let (path, entries) = parse_path_listing("DIR /var\nD log\nF motd\n").unwrap();
        assert_eq!(path, "/var");
        assert_eq!(entries[0].name, "log");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].path, "/var/motd");
    }

    #[test]
    fn path_listing_reports_script_errors() {
        assert_eq!(parse_path_listing("E missing\n"), Err("missing".to_owned()));
        // A file that happens to start with "E " is still a file.
        let (_, entries) = parse_path_listing("DIR /tmp\nF E note\n").unwrap();
        assert_eq!(entries[0].name, "E note");
    }

    #[test]
    fn path_picker_expands_tilde_against_home() {
        assert!(posix_list_paths_command("~").contains("target=\"$HOME\"\n"));
        assert!(posix_list_paths_command("").contains("target=\"$HOME\"\n"));
        assert!(posix_list_paths_command("~/srv/app").contains("target=\"$HOME\"/'srv/app'\n"));
        // Only a leading `~` is special; a literal path stays quoted.
        assert!(posix_list_paths_command("/opt/~x").contains("target='/opt/~x'\n"));
        assert!(posix_list_paths_command("~user").contains("target='~user'\n"));
    }

    #[test]
    fn connection_lines_are_deduplicated() {
        let items = parse_connections(
            "X tcp 0.0.0.0:22 0.0.0.0:* LISTEN 100 sshd 1\nX tcp 0.0.0.0:22 0.0.0.0:* LISTEN 100 sshd 1\n",
        );
        assert_eq!(items.len(), 1);
        assert!(items[0].listen);
        assert_eq!(items[0].pid, Some(100));
    }
}

#[cfg(test)]
mod clip_tests {
    use super::*;

    #[test]
    fn very_long_command_lines_are_clipped_for_display() {
        let classpath = "/opt/app/lib/dependency.jar:".repeat(2_000);
        let line = format!("4242 1 app 1.5 2.0 1024 S 99 - java -cp {classpath} com.example.Main");
        let process = parse_process(&line).expect("parses");
        assert_eq!(process.command.chars().count(), MAX_COMMAND_CHARS + 1);
        assert!(process.command.ends_with('…'));
        assert!(process.command.starts_with("java -cp "));
    }
}
