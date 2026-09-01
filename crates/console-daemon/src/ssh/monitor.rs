//! Periodic host monitor driven by SSH exec channels.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use console_proto::{
    DomainEvent, HostCpuCore, HostDisk, HostId, HostMonitorSnapshot, HostNic, SshSessionId,
    SshSessionInfo, SshSessionState,
};
use russh::client::Handle;
use tokio::time::sleep;

use crate::clock::utc_now;
use crate::events::DomainEventBus;

use super::collector::{
    CpuCounters, POSIX_COLLECTOR, RawSample, WINDOWS_COLLECTOR, cpu_percent_milli, nic_bps,
    normalize_device, parse_pcm1,
};
use super::connect::TrustOnFirstUse;
use super::exec::exec_command;

const SAMPLE_INTERVAL: Duration = Duration::from_secs(1);
const EXEC_TIMEOUT: Duration = Duration::from_secs(8);

struct RateState {
    cpu: Option<CpuCounters>,
    cpu_cores: HashMap<u32, CpuCounters>,
    nics: HashMap<String, (u64, u64)>,
    disks: HashMap<String, (u64, u64)>,
    at: Instant,
}

pub(crate) async fn run_monitor(
    handle: Arc<Handle<TrustOnFirstUse>>,
    info: Arc<Mutex<SshSessionInfo>>,
    events: DomainEventBus,
    snapshots: Arc<Mutex<HashMap<SshSessionId, HostMonitorSnapshot>>>,
) {
    let mut rates = RateState {
        cpu: None,
        cpu_cores: HashMap::new(),
        nics: HashMap::new(),
        disks: HashMap::new(),
        at: Instant::now(),
    };
    loop {
        let snapshot_info = lock(&info).clone();
        if snapshot_info.state != SshSessionState::Connected {
            break;
        }
        let started = Instant::now();
        let snapshot = collect_once(handle.as_ref(), &snapshot_info, &mut rates).await;
        lock(&snapshots).insert(snapshot.session_id.clone(), snapshot.clone());
        events.publish(DomainEvent::SshMonitorUpdated { snapshot });
        if let Some(remaining) = SAMPLE_INTERVAL.checked_sub(started.elapsed()) {
            sleep(remaining).await;
        }
    }
}

async fn collect_once(
    handle: &Handle<TrustOnFirstUse>,
    info: &SshSessionInfo,
    rates: &mut RateState,
) -> HostMonitorSnapshot {
    let started = Instant::now();
    let text = match exec_command(
        handle,
        "sh -s",
        Some(POSIX_COLLECTOR.as_bytes()),
        EXEC_TIMEOUT,
    )
    .await
    {
        Ok(output) if output.stdout_text().contains("PCM1") => output.stdout_text(),
        _ => exec_command(
            handle,
            "powershell -NoProfile -NonInteractive -Command -",
            Some(WINDOWS_COLLECTOR.as_bytes()),
            EXEC_TIMEOUT,
        )
        .await
        .map(|output| output.stdout_text())
        .unwrap_or_default(),
    };
    let sample_ms = u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX);
    let raw = if text.is_empty() {
        RawSample {
            error: Some("host returned an empty snapshot".to_owned()),
            ..RawSample::default()
        }
    } else {
        parse_pcm1(&text)
    };
    compose_snapshot(info.id.clone(), info.host_id.clone(), sample_ms, raw, rates)
}

fn compose_snapshot(
    session_id: SshSessionId,
    host_id: HostId,
    sample_ms: u32,
    raw: RawSample,
    rates: &mut RateState,
) -> HostMonitorSnapshot {
    let elapsed_ms = u64::try_from(rates.at.elapsed().as_millis())
        .unwrap_or(1)
        .max(1);
    let cpu_percent_milli = match (rates.cpu, raw.cpu) {
        (Some(previous), Some(current)) => cpu_percent_milli(previous, current),
        _ => None,
    };
    let cpu_core_usage = compose_cores(&raw, rates);
    let mem_used_bytes = raw.mem_used_bytes();
    let mem_cached_bytes = raw.mem_cached_bytes();
    let swap_used_bytes = raw.swap_used_bytes();
    let nics = raw
        .nics
        .iter()
        .map(|(name, rx, tx)| {
            let (prev_rx, prev_tx) = rates.nics.get(name).copied().unwrap_or((*rx, *tx));
            HostNic {
                name: name.clone(),
                rx_bytes: *rx,
                tx_bytes: *tx,
                rx_bps: nic_bps(prev_rx, *rx, elapsed_ms),
                tx_bps: nic_bps(prev_tx, *tx, elapsed_ms),
            }
        })
        .collect();
    let disk_io: HashMap<String, (u64, u64)> = raw
        .disk_io
        .iter()
        .cloned()
        .map(|(name, read, write)| (normalize_device(&name), (read, write)))
        .collect();
    let disks = raw
        .disks
        .iter()
        .map(|disk| {
            let key = disk
                .device
                .as_deref()
                .map(normalize_device)
                .unwrap_or_default();
            let (read, write) = disk_io.get(&key).copied().unwrap_or((0, 0));
            let (prev_read, prev_write) = rates.disks.get(&key).copied().unwrap_or((read, write));
            HostDisk {
                path: disk.path.clone(),
                used_bytes: disk.used_bytes,
                total_bytes: disk.total_bytes,
                available_bytes: disk.available_bytes,
                fstype: disk.fstype.clone(),
                read_bytes: read,
                write_bytes: write,
                read_bps: nic_bps(prev_read, read, elapsed_ms),
                write_bps: nic_bps(prev_write, write, elapsed_ms),
            }
        })
        .collect();
    rates.cpu = raw.cpu;
    rates.cpu_cores = raw.cpu_core_counters.iter().copied().collect();
    rates.nics = raw
        .nics
        .iter()
        .cloned()
        .map(|(name, rx, tx)| (name, (rx, tx)))
        .collect();
    rates.disks = disk_io;
    rates.at = Instant::now();

    HostMonitorSnapshot {
        session_id,
        host_id,
        collected_at: utc_now(),
        sample_ms,
        hostname: raw.hostname,
        os: raw.os,
        kernel: raw.kernel,
        timezone: raw.timezone,
        ips: raw.ips,
        uptime_secs: raw.uptime_secs,
        load1_milli: raw.load1_milli,
        load5_milli: raw.load5_milli,
        load15_milli: raw.load15_milli,
        cpu_percent_milli,
        cpu_cores: raw.cpu_cores,
        cpu_core_usage,
        mem_used_bytes,
        mem_total_bytes: raw.mem_total_bytes,
        mem_free_bytes: raw.mem_free_bytes,
        mem_cached_bytes,
        swap_used_bytes,
        swap_total_bytes: raw.swap_total_bytes,
        disks,
        nics,
        top_processes: raw.processes,
        error: raw.error,
    }
}

fn compose_cores(raw: &RawSample, rates: &RateState) -> Vec<HostCpuCore> {
    if !raw.cpu_core_counters.is_empty() {
        let mut cores: Vec<HostCpuCore> = raw
            .cpu_core_counters
            .iter()
            .map(|(index, current)| {
                let percent_milli = rates
                    .cpu_cores
                    .get(index)
                    .and_then(|previous| cpu_percent_milli(*previous, *current))
                    .unwrap_or(0);
                HostCpuCore {
                    index: *index,
                    percent_milli,
                }
            })
            .collect();
        cores.sort_by_key(|core| core.index);
        return cores;
    }
    let mut cores: Vec<HostCpuCore> = raw
        .cpu_core_percent
        .iter()
        .map(|(index, percent_milli)| HostCpuCore {
            index: *index,
            percent_milli: *percent_milli,
        })
        .collect();
    cores.sort_by_key(|core| core.index);
    cores
}

pub(crate) fn latest_snapshot(
    snapshots: &Mutex<HashMap<SshSessionId, HostMonitorSnapshot>>,
    session_id: &SshSessionId,
) -> Option<HostMonitorSnapshot> {
    lock(snapshots).get(session_id).cloned()
}

pub(crate) fn drop_snapshot(
    snapshots: &Mutex<HashMap<SshSessionId, HostMonitorSnapshot>>,
    session_id: &SshSessionId,
) {
    lock(snapshots).remove(session_id);
}

fn lock<T>(value: &Mutex<T>) -> MutexGuard<'_, T> {
    value.lock().unwrap_or_else(PoisonError::into_inner)
}
