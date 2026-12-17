use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use serde::Serialize;
use sysinfo::{Networks, Pid, ProcessRefreshKind, ProcessesToUpdate, System};

use crate::router::ApiState;

const MIN_SAMPLE_INTERVAL: Duration = Duration::from_millis(250);

struct ProcessSampler {
    system: Option<System>,
    networks: Option<Networks>,
    init_error: Option<String>,
    pid: Pid,
    last_sample: Instant,
    rx_bps: f64,
    tx_bps: f64,
}

fn sum_non_loopback(net: &Networks) -> (u64, u64) {
    net.iter().fold((0_u64, 0_u64), |(rx, tx), (name, data)| {
        let n = name.to_string_lossy();
        if n == "lo" || n == "lo0" {
            (rx, tx)
        } else {
            (rx.saturating_add(data.received()), tx.saturating_add(data.transmitted()))
        }
    })
}

/// Process-wide sampler for the current gateway/apiserver process and host NIC throughput.
static SAMPLER: LazyLock<Mutex<ProcessSampler>> = LazyLock::new(|| {
    let pid = Pid::from_u32(std::process::id());
    let (system, init_error) = match System::new() {
        Ok(mut sys) => {
            sys.refresh_memory();
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing().with_memory().with_cpu().with_tasks(),
            );
            (Some(sys), None)
        }
        Err(err) => (None, Some(err.to_string())),
    };
    let networks = Networks::new_with_refreshed_list().ok();
    Mutex::new(ProcessSampler {
        system,
        networks,
        init_error,
        pid,
        last_sample: Instant::now() - Duration::from_secs(1),
        rx_bps: 0.0,
        tx_bps: 0.0,
    })
});

static CORE_COUNT: LazyLock<usize> = LazyLock::new(|| {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
});

#[derive(Debug, Clone, Copy)]
struct RawStats {
    cpu_percent: f32,
    memory_bytes: u64,
    system_total_memory_bytes: u64,
    rx_bytes_per_sec: f64,
    tx_bytes_per_sec: f64,
    uptime_secs: u64,
}

fn sample_process() -> Result<RawStats, String> {
    let mut guard = SAMPLER
        .lock()
        .map_err(|_| "process sampler lock poisoned".to_string())?;
    if let Some(err) = &guard.init_error {
        return Err(format!("sysinfo init failed: {err}"));
    }
    let elapsed = guard.last_sample.elapsed();
    if elapsed >= MIN_SAMPLE_INTERVAL {
        let pid = guard.pid;
        if let Some(sys) = guard.system.as_mut() {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing().with_memory().with_cpu().with_tasks(),
            );
        }
        if let Some(net) = guard.networks.as_mut() {
            net.refresh(false);
            let (rx, tx) = sum_non_loopback(net);
            let secs = elapsed.as_secs_f64().max(0.001);
            guard.rx_bps = rx as f64 / secs;
            guard.tx_bps = tx as f64 / secs;
        }
        guard.last_sample = Instant::now();
    }
    let cores = *CORE_COUNT as f32;
    let sys = guard
        .system
        .as_ref()
        .ok_or_else(|| "system sampler unavailable".to_string())?;
    let proc = sys
        .process(guard.pid)
        .ok_or_else(|| "current process not found in sysinfo".to_string())?;
    Ok(RawStats {
        cpu_percent: (proc.cpu_usage() / cores).clamp(0.0, 100.0),
        memory_bytes: proc.memory(),
        system_total_memory_bytes: sys.total_memory(),
        rx_bytes_per_sec: guard.rx_bps,
        tx_bytes_per_sec: guard.tx_bps,
        uptime_secs: proc.run_time(),
    })
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemStatsResponse {
    pub pid: u32,
    pub cpu_percent: f32,
    pub memory_bytes: u64,
    pub memory_mb: f64,
    pub system_total_memory_bytes: u64,
    pub rx_bytes_per_sec: f64,
    pub tx_bytes_per_sec: f64,
    pub uptime_secs: u64,
}

pub async fn get_system_stats(State(_st): State<ApiState>) -> impl IntoResponse {
    match tokio::task::spawn_blocking(sample_process).await {
        Ok(Ok(stats)) => {
            let memory_mb = stats.memory_bytes as f64 / (1024.0 * 1024.0);
            Json(serde_json::json!({
                "data": SystemStatsResponse {
                    pid: std::process::id(),
                    cpu_percent: stats.cpu_percent,
                    memory_bytes: stats.memory_bytes,
                    memory_mb,
                    system_total_memory_bytes: stats.system_total_memory_bytes,
                    rx_bytes_per_sec: stats.rx_bytes_per_sec,
                    tx_bytes_per_sec: stats.tx_bytes_per_sec,
                    uptime_secs: stats.uptime_secs,
                }
            }))
            .into_response()
        }
        Ok(Err(err)) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": err })),
        )
            .into_response(),
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(serde_json::json!({ "error": format!("stats task failed: {err}") })),
        )
            .into_response(),
    }
}
