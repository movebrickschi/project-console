//! Remote system-information collector and PCM1 parser.
//!
//! The daemon feeds a POSIX or PowerShell script over an exec channel and
//! parses a small tagged text format. Keeping the wire format dumb means the
//! same parser covers Linux `/proc`, BusyBox, and Windows OpenSSH.

use std::collections::BTreeMap;

use console_proto::HostProcess;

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
                    let fstype = parts.next().and_then(non_empty).filter(|value| value != "-");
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
                    sample
                        .disk_io
                        .push((normalize_device(name), read, write));
                }
            }
            "P" => {
                if let Some(process) = parse_process(rest) {
                    sample.processes.push(process);
                }
            }
            "E" if !rest.is_empty() => sample.error = Some(rest.to_owned()),
            _ => {}
        }
    }
    sample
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

fn parse_process(rest: &str) -> Option<HostProcess> {
    let mut parts = rest.splitn(9, ' ');
    let pid = parts.next()?.parse().ok()?;
    let ppid = parts.next()?.parse().ok();
    let user = parts.next().unwrap_or("-").to_owned();
    let cpu_percent_milli = parse_milli(parts.next().unwrap_or("0")).unwrap_or(0);
    let mem_percent_milli = parse_milli(parts.next().unwrap_or("0")).unwrap_or(0);
    let rss_bytes = parts.next()?.parse().ok()?;
    let state = parts.next().unwrap_or("?").to_owned();
    let eighth = parts.next().unwrap_or("-");
    let ninth = parts.next();
    let (etime_secs, command) = if eighth.bytes().all(|byte| byte.is_ascii_digit()) {
        (
            eighth.parse().ok(),
            ninth.unwrap_or("-").trim().to_owned(),
        )
    } else {
        let command = match ninth {
            Some(rest) => format!("{eighth} {rest}"),
            None => eighth.to_owned(),
        };
        (None, command.trim().to_owned())
    };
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
    })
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
    printf "P %s %s %s %s %s %d %s %s %s\n", pid, ppid, user, cpu, mem, rss*1024, st, et, $0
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
    Write-Output ("P " + $_.Id + " 0 " + $_.StartInfo.UserName + " 0 0 " + $rss + " R " + $etime + " " + $cmd)
  }
} catch {
  Write-Output ("E " + $_.Exception.Message)
}
"#;

/// Full process listing (POSIX).
pub(crate) const POSIX_PROCESSES: &str = r#"
if command -v ps >/dev/null 2>&1; then
  ps -eo pid=,ppid=,user=,pcpu=,pmem=,rss=,stat=,etimes=,args= --sort=-pcpu 2>/dev/null | awk 'NR<=400 {
    pid=$1; ppid=$2; user=$3; cpu=$4; mem=$5; rss=$6; st=$7; et=$8;
    $1=$2=$3=$4=$5=$6=$7=$8="";
    sub(/^ +/, "", $0);
    printf "P %s %s %s %s %s %d %s %s %s\n", pid, ppid, user, cpu, mem, rss*1024, st, et, $0
  }'
fi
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
    let quoted = super::exec::posix_single_quote(path);
    format!(
        r#"
target={quoted}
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

pub(crate) fn parse_path_listing(text: &str) -> (String, Vec<console_proto::RemotePathEntry>) {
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
    (path, entries)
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
    use super::{
        CpuCounters, cpu_percent_milli, parse_connections, parse_path_listing, parse_pcm1,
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
        let (path, entries) = parse_path_listing("DIR /var\nD log\nF motd\n");
        assert_eq!(path, "/var");
        assert_eq!(entries[0].name, "log");
        assert!(entries[0].is_dir);
        assert_eq!(entries[1].path, "/var/motd");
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
