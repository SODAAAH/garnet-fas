use crate::config::write_atomic;
use crate::types::{BatteryPowerDirection, DaemonSnapshot, SceneState, ThermalSupervisorState, ThermalZone};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, SyncSender};
use std::thread;
use std::time::Duration;

const MAX_SCORECARDS: usize = 20;
const ASYNC_QUEUE_CAP: usize = 128;
pub const SESSION_SCHEMA_VERSION_V410: u32 = 410;
pub const MAX_SESSION_STORAGE_BYTES: u64 = 100 * 1024 * 1024;
pub const MIN_FREE_STORAGE_BYTES: u64 = 256 * 1024 * 1024;
const CHECKPOINT_INTERVAL_MS: u64 = 30_000;

/// Strict allowlist validator for session IDs exposed across IPC.
/// Prevents path traversal (`..`, `/`, `\`, `%`, null, arbitrary filenames).
pub fn validate_session_id(id: &str) -> bool {
    if !id.starts_with("session_") || id.len() <= 8 || id.len() > 96 {
        return false;
    }
    id.bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Identifies CSV schema solely from the actual header row (never by filename or release).
pub fn parse_csv_header_schema(header: &str) -> (&'static str, usize) {
    let trimmed = header.trim();
    let cols = if trimmed.is_empty() {
        0
    } else {
        trimmed.split(',').count()
    };
    if trimmed == CSV_HEADER_V410 {
        ("v4.1.0", cols)
    } else if trimmed == CSV_HEADER_V323 {
        ("v4.0.0", cols)
    } else if trimmed == CSV_HEADER_V322 {
        ("v3.2.2", cols)
    } else if trimmed == CSV_HEADER_PREFIX_20 {
        ("legacy_20", cols)
    } else if cols >= 53 {
        ("v4.1.0_extended", cols)
    } else {
        ("unknown", cols)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RecordingStorageStatus {
    pub sessions_dir: String,
    pub session_count: usize,
    pub total_session_bytes: u64,
    pub max_storage_bytes: u64,
    pub free_bytes: Option<u64>,
    pub min_free_bytes: u64,
    pub quota_exceeded: bool,
    pub low_disk_space: bool,
    pub recording_allowed: bool,
    pub warning: Option<String>,
}

/// Queries available filesystem space via `statvfs` on Linux/Android.
pub fn query_available_bytes(path: &Path) -> Option<u64> {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        #[repr(C)]
        struct StatVfs {
            f_bsize: u64,
            f_frsize: u64,
            f_blocks: u64,
            f_bfree: u64,
            f_bavail: u64,
            f_files: u64,
            f_ffree: u64,
            f_favail: u64,
            f_fsid: u64,
            #[cfg(target_arch = "aarch64")]
            _pad: u32,
            f_flag: u64,
            f_namemax: u64,
            _spare: [i32; 6],
        }
        extern "C" {
            fn statvfs(path: *const std::os::raw::c_char, buf: *mut StatVfs) -> i32;
        }
        let c_path = CString::new(path.as_os_str().as_bytes()).ok()?;
        let mut st = unsafe { std::mem::zeroed::<StatVfs>() };
        if unsafe { statvfs(c_path.as_ptr(), &mut st) } == 0 {
            return Some(st.f_bavail.saturating_mul(st.f_frsize));
        }
    }
    let _ = path;
    None
}

/// Computes non-destructive recording storage status without modifying or deleting any file.
pub fn check_storage_status(
    sessions_dir: &Path,
    max_storage_bytes: u64,
    min_free_bytes: u64,
    free_bytes_override: Option<u64>,
) -> RecordingStorageStatus {
    let mut session_count = 0usize;
    let mut total_bytes = 0u64;
    if let Ok(entries) = fs::read_dir(sessions_dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_file() {
                if let Ok(m) = entry.metadata() {
                    total_bytes = total_bytes.saturating_add(m.len());
                }
                if p.extension().and_then(|e| e.to_str()) == Some("json") {
                    session_count += 1;
                }
            }
        }
    }
    let free_bytes = free_bytes_override.or_else(|| query_available_bytes(sessions_dir));
    let quota_exceeded = max_storage_bytes > 0 && total_bytes >= max_storage_bytes;
    let low_disk_space = free_bytes.is_some_and(|f| f < min_free_bytes);
    let recording_allowed = !quota_exceeded && !low_disk_space;
    let warning = if low_disk_space {
        Some(format!(
            "Low disk space ({} MiB free; requires {} MiB). New recordings paused.",
            free_bytes.unwrap_or(0) / (1024 * 1024),
            min_free_bytes / (1024 * 1024)
        ))
    } else if quota_exceeded {
        Some(format!(
            "Session storage quota reached ({} MiB / {} MiB). Export or remove old sessions to record more.",
            total_bytes / (1024 * 1024),
            max_storage_bytes / (1024 * 1024)
        ))
    } else {
        None
    };
    RecordingStorageStatus {
        sessions_dir: sessions_dir.to_string_lossy().to_string(),
        session_count,
        total_session_bytes: total_bytes,
        max_storage_bytes,
        free_bytes,
        min_free_bytes,
        quota_exceeded,
        low_disk_space,
        recording_allowed,
        warning,
    }
}

/// Full 53-column v4.1.0 CSV header (exact 41-column v4.0.0 prefix + 12 additive columns).
pub const CSV_HEADER_V410: &str = "timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale,elapsed_realtime_ms,sample_dt_ms,skin_c,battery_c,thermal_throttling_active,cooling_reasons,gpu_thermal_pwrlevel,cpu_max_sensor,sensor_confidence,thermal_recovery_blockers,effective_uclamp_active,bottleneck_flags,battery_watts,battery_power_dir,battery_status,battery_current_ua,battery_voltage_uv,usb_online,thermal_zone,thermal_guard_blockers,vendor_cap_reasons,dropped_events_delta,batch_incomplete,scene_state,pressure_evidence_populated,schedstat_wait_ratio,psi_some_delta_us,supervisor_state,emergency_brake_active,applied_uclamp_min,clamped_tids_count,battery_level_pct,phase";

fn scene_state_wire(s: SceneState) -> &'static str {
    match s {
        SceneState::Unknown => "unknown",
        SceneState::Transitioning => "transitioning",
        SceneState::ActiveGameplay => "active_gameplay",
    }
}

fn supervisor_state_wire(s: ThermalSupervisorState) -> &'static str {
    match s {
        ThermalSupervisorState::Observing => "observing",
        ThermalSupervisorState::Normal => "normal",
        ThermalSupervisorState::Warning => "warning",
        ThermalSupervisorState::StaleHold => "stale_hold",
        ThermalSupervisorState::EmergencyBrake => "emergency_brake",
    }
}

enum WriterMsg {
    CsvLine(String),
    Intervals(Vec<f64>),
    Flush,
    Stop(SyncSender<()>),
}

struct AsyncSessionWriter {
    tx: SyncSender<WriterMsg>,
    handle: Option<thread::JoinHandle<()>>,
}

impl AsyncSessionWriter {
    fn spawn(csv_path: PathBuf, intervals_path: PathBuf, header: &'static str) -> Result<Self, String> {
        let mut csv_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&csv_path)
            .map_err(|e| format!("Failed creating session CSV: {}", e))?;
        writeln!(csv_file, "{}", header)
            .map_err(|e| format!("Failed writing CSV header: {}", e))?;
        let raw_int = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&intervals_path)
            .map_err(|e| format!("Failed creating intervals CSV: {}", e))?;
        let mut int_file = BufWriter::new(raw_int);
        writeln!(int_file, "dt_ms")
            .map_err(|e| format!("Failed writing intervals header: {}", e))?;

        let (tx, rx) = mpsc::sync_channel::<WriterMsg>(ASYNC_QUEUE_CAP);
        let handle = thread::Builder::new()
            .name("garnet-session-io".to_string())
            .spawn(move || {
                let mut csv_w = BufWriter::new(csv_file);
                while let Ok(msg) = rx.recv() {
                    match msg {
                        WriterMsg::CsvLine(line) => {
                            let _ = writeln!(csv_w, "{}", line);
                        }
                        WriterMsg::Intervals(dts) => {
                            for dt in dts {
                                let _ = writeln!(int_file, "{:.3}", dt);
                            }
                        }
                        WriterMsg::Flush => {
                            let _ = csv_w.flush();
                            let _ = int_file.flush();
                        }
                        WriterMsg::Stop(ack) => {
                            let _ = csv_w.flush();
                            let _ = int_file.flush();
                            let _ = ack.send(());
                            break;
                        }
                    }
                }
            })
            .map_err(|e| format!("Failed spawning session writer: {}", e))?;
        Ok(Self {
            tx,
            handle: Some(handle),
        })
    }

    fn send_csv(&self, line: String) -> bool {
        self.tx.try_send(WriterMsg::CsvLine(line)).is_ok()
    }

    fn send_intervals(&self, dts: Vec<f64>) -> bool {
        self.tx.try_send(WriterMsg::Intervals(dts)).is_ok()
    }

    fn flush_nonblocking(&self) {
        let _ = self.tx.try_send(WriterMsg::Flush);
    }

    fn shutdown(mut self) {
        let (ack_tx, ack_rx) = mpsc::sync_channel(1);
        let _ = self.tx.send(WriterMsg::Stop(ack_tx));
        let _ = ack_rx.recv_timeout(Duration::from_secs(3));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct SessionMetaContext {
    pub recording_mode: String,
    pub qualification_source: String,
    pub engine_version: String,
    pub android_version: String,
    pub kernel_version: String,
    pub config_schema_version: u32,
    pub activation_tier: String,
    pub effective_mode: String,
}

/// Maximum duration attributed to a single sample under zero-order hold (`CLOCK_BOOTTIME`).
/// Set to `3_000 ms` (`20%` headroom above the `2_500 ms` `Idle` polling ceiling); any excess
/// interval (suspend/stall) is accumulated separately into `unobserved_s`.
pub const MAX_SAMPLE_DT_MS: u64 = 3_000;

/// Exact 20 leading legacy CSV columns (preserved verbatim for reader compatibility).
pub const CSV_HEADER_PREFIX_20: &str = "timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale";

/// Full 38-column CSV header (20 legacy columns + 18 additive `v3.2.2` telemetry columns).
pub const CSV_HEADER_V322: &str = "timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale,elapsed_realtime_ms,sample_dt_ms,skin_c,battery_c,thermal_throttling_active,cooling_reasons,gpu_thermal_pwrlevel,cpu_max_sensor,sensor_confidence,thermal_recovery_blockers,effective_uclamp_active,bottleneck_flags,battery_watts,battery_power_dir,battery_status,battery_current_ua,battery_voltage_uv,usb_online";

/// Full 41-column CSV header (exact 38-column `v3.2.2` prefix + 3 additive `v3.2.3` columns).
pub const CSV_HEADER_V323: &str = "timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale,elapsed_realtime_ms,sample_dt_ms,skin_c,battery_c,thermal_throttling_active,cooling_reasons,gpu_thermal_pwrlevel,cpu_max_sensor,sensor_confidence,thermal_recovery_blockers,effective_uclamp_active,bottleneck_flags,battery_watts,battery_power_dir,battery_status,battery_current_ua,battery_voltage_uv,usb_online,thermal_zone,thermal_guard_blockers,vendor_cap_reasons";

fn thermal_zone_wire(zone: ThermalZone) -> &'static str {
    match zone {
        ThermalZone::Normal => "normal",
        ThermalZone::ThermalGuard => "thermal_guard",
        ThermalZone::ThermalLimited => "thermal_limited",
    }
}

fn csv_escape_field(val: &str) -> String {
    if val.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", val.replace('"', "\"\""))
    } else {
        val.to_string()
    }
}

fn battery_dir_wire(dir: BatteryPowerDirection) -> &'static str {
    match dir {
        BatteryPowerDirection::Charging => "charging",
        BatteryPowerDirection::Discharging => "discharging",
        BatteryPowerDirection::Zero => "zero",
        BatteryPowerDirection::Unavailable => "unavailable",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionScorecard {
    pub package: String,
    pub started_at_ms: u64,
    pub duration_s: u64,
    pub target_fps: u32,
    pub avg_fps: f64,
    pub low_1pct_fps: f64,
    pub p99_ms: f64,
    pub avg_watts: f32,
    pub fps_per_watt: f32,
    pub peak_cpu_c: f64,
    pub peak_skin_c: f64,
    pub taper_active_pct: f32,
    pub tdp_conserve_pct: f32,
    pub observer_backend: String,
    pub control_mode: String,
    // Additive v3.2.2 duration & FPS truthfulness fields (existing JSON keys preserved intact).
    #[serde(default)]
    pub wall_duration_s: f64,
    #[serde(default)]
    pub observed_frame_duration_s: f64,
    #[serde(default)]
    pub excluded_frame_interval_s: f64,
    #[serde(default)]
    pub unobserved_s: f64,
    #[serde(default)]
    pub avg_fps_observed: f64,
    #[serde(default)]
    pub avg_fps_wall: f64,
    #[serde(default)]
    pub session_wide_low_1pct_fps: f64,
    #[serde(default)]
    pub per_window_low_1pct_fps: f64,
    // Additive v3.2.3 time-weighted Zone 1 percentage.
    #[serde(default)]
    pub thermal_guard_pct: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSummary {
    pub session_id: String,
    pub package: String,
    pub display_name: String,
    pub started_ms: u64,
    pub ended_ms: u64,
    pub samples: usize,
    pub avg_fps: f64,
    pub low_1pct_fps: f64,
    pub p95_frame_time_ms: f64,
    pub p99_frame_time_ms: f64,
    pub max_cpu_c: f64,
    pub max_gpu_c: f64,
    pub mode: String,
    pub profile: String,
    pub csv_path: String,
    #[serde(default)]
    pub intervals_path: Option<String>,
    // Additive v4.1.0 metadata (old v3.x/v4.0 JSONs deserialize cleanly with defaults).
    #[serde(default)]
    pub schema_version: u32,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub completion_reason: String,
    #[serde(default)]
    pub recording_mode: String,
    #[serde(default)]
    pub qualification_source: String,
    #[serde(default)]
    pub active_duration_s: f64,
    #[serde(default)]
    pub inactive_duration_s: f64,
    #[serde(default)]
    pub unobserved_duration_s: f64,
    #[serde(default)]
    pub wall_duration_s: f64,
    #[serde(default)]
    pub dropped_rows: u64,
    #[serde(default)]
    pub engine_version: String,
    #[serde(default)]
    pub android_version: String,
    #[serde(default)]
    pub kernel_version: String,
    #[serde(default)]
    pub config_schema_version: u32,
    #[serde(default)]
    pub activation_tier: String,
    #[serde(default)]
    pub effective_mode: String,
    #[serde(default)]
    pub observer_backend: String,
}

pub struct SessionRecorder {
    base_dir: PathBuf,
    scorecards_path: PathBuf,
    active: Option<ActiveSession>,
}

struct PendingCsvRow {
    boottime_ms: u64,
    prefix_20: String,
    suffix_after_dt: String,
    battery_watts: f32,
    battery_power_dir: BatteryPowerDirection,
    taper_active: bool,
    tdp_conserve_active: bool,
    thermal_guard_active: bool,
}

struct ActiveSession {
    summary: SessionSummary,
    writer: AsyncSessionWriter,
    intervals_path: PathBuf,
    intervals_count: usize,
    observed_frame_ms: f64,
    excluded_frame_interval_ms: f64,
    session_start_boottime_ms: u64,
    pending_row: Option<PendingCsvRow>,
    attributed_ms: u64,
    unobserved_ms: u64,
    inactive_ms: u64,
    paused_since_boottime_ms: Option<u64>,
    last_checkpoint_ms: u64,
    taper_ms: u64,
    tdp_conserve_ms: u64,
    thermal_guard_ms: u64,
    watts_weighted_sum: f64,
    watts_weight_ms: u64,
    fps_sum: f64,
    low_1pct_sum: f64,
    p95_sum: f64,
    p99_sum: f64,
    target_fps: u32,
    peak_skin_c: f64,
    last_observer_backend: String,
    last_control_mode: String,
    dropped_rows: u64,
}

fn flush_pending_row(act: &mut ActiveSession, end_boottime_ms: u64) {
    let Some(row) = act.pending_row.take() else {
        return;
    };
    let raw_dt = end_boottime_ms.saturating_sub(row.boottime_ms);
    let dt_ms = raw_dt.min(MAX_SAMPLE_DT_MS);
    let excess_ms = raw_dt.saturating_sub(MAX_SAMPLE_DT_MS);
    act.attributed_ms = act.attributed_ms.saturating_add(dt_ms);
    act.unobserved_ms = act.unobserved_ms.saturating_add(excess_ms);
    if row.taper_active {
        act.taper_ms = act.taper_ms.saturating_add(dt_ms);
    }
    if row.tdp_conserve_active {
        act.tdp_conserve_ms = act.tdp_conserve_ms.saturating_add(dt_ms);
    }
    if row.thermal_guard_active {
        act.thermal_guard_ms = act.thermal_guard_ms.saturating_add(dt_ms);
    }
    if row.battery_power_dir != BatteryPowerDirection::Unavailable && dt_ms > 0 {
        act.watts_weighted_sum += (row.battery_watts as f64) * (dt_ms as f64);
        act.watts_weight_ms = act.watts_weight_ms.saturating_add(dt_ms);
    }
    let line = format!(
        "{},{},{},{}",
        row.prefix_20, row.boottime_ms, dt_ms, row.suffix_after_dt
    );
    if !act.writer.send_csv(line) {
        act.dropped_rows = act.dropped_rows.saturating_add(1);
    }
}

impl SessionRecorder {
    pub fn new(base_dir: PathBuf) -> Self {
        let _ = fs::create_dir_all(&base_dir);
        let scorecards_path = base_dir
            .parent()
            .unwrap_or(&base_dir)
            .join("scorecards.json");
        Self {
            base_dir,
            scorecards_path,
            active: None,
        }
    }

    pub fn scorecards_path(&self) -> &Path {
        &self.scorecards_path
    }

    pub fn load_scorecards(&self) -> Vec<SessionScorecard> {
        let Ok(raw) = fs::read_to_string(&self.scorecards_path) else {
            return Vec::new();
        };
        serde_json::from_str::<Vec<SessionScorecard>>(&raw).unwrap_or_default()
    }

    pub fn persist_scorecard(
        &self,
        card: SessionScorecard,
    ) -> Result<Vec<SessionScorecard>, String> {
        let mut cards = self.load_scorecards();
        cards.insert(0, card);
        cards.truncate(MAX_SCORECARDS);
        let json = serde_json::to_string_pretty(&cards)
            .map_err(|e| format!("Failed serializing scorecards: {}", e))?;
        write_atomic(&self.scorecards_path, json.as_bytes())?;
        Ok(cards)
    }

    pub fn is_recording(&self) -> bool {
        self.active.is_some()
    }

    pub fn start(
        &mut self,
        pkg: &str,
        display_name: &str,
        now_ms: u64,
        mode: &str,
        profile: &str,
    ) -> Result<(), String> {
        self.start_at_boottime(pkg, display_name, now_ms, now_ms, mode, profile)
    }

    pub fn base_dir(&self) -> &Path {
        &self.base_dir
    }

    pub fn active_summary(&self) -> Option<SessionSummary> {
        self.active.as_ref().map(|a| {
            let mut s = a.summary.clone();
            s.dropped_rows = a.dropped_rows;
            s.active_duration_s = a.attributed_ms as f64 / 1000.0;
            s.inactive_duration_s = a.inactive_ms as f64 / 1000.0;
            s.unobserved_duration_s = a.unobserved_ms as f64 / 1000.0;
            s
        })
    }

    pub fn is_paused(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| a.paused_since_boottime_ms.is_some())
    }

    pub fn pause(&mut self, boottime_ms: u64) {
        if let Some(ref mut act) = self.active {
            if act.paused_since_boottime_ms.is_none() {
                flush_pending_row(act, boottime_ms);
                act.paused_since_boottime_ms = Some(boottime_ms);
                act.writer.flush_nonblocking();
                Self::write_metadata_checkpoint(act, boottime_ms);
            }
        }
    }

    pub fn resume(&mut self, boottime_ms: u64) {
        if let Some(ref mut act) = self.active {
            if let Some(since) = act.paused_since_boottime_ms.take() {
                act.inactive_ms = act
                    .inactive_ms
                    .saturating_add(boottime_ms.saturating_sub(since));
                Self::write_metadata_checkpoint(act, boottime_ms);
            }
        }
    }

    fn write_metadata_checkpoint(act: &mut ActiveSession, end_boottime_ms: u64) {
        act.summary.dropped_rows = act.dropped_rows;
        act.summary.active_duration_s = act.attributed_ms as f64 / 1000.0;
        act.summary.inactive_duration_s = act.inactive_ms as f64 / 1000.0;
        act.summary.unobserved_duration_s = act.unobserved_ms as f64 / 1000.0;
        act.summary.wall_duration_s =
            end_boottime_ms.saturating_sub(act.session_start_boottime_ms) as f64 / 1000.0;
        act.summary.observer_backend = act.last_observer_backend.clone();
        let meta_path = Path::new(&act.summary.csv_path).with_extension("json");
        if let Ok(json) = serde_json::to_string_pretty(&act.summary) {
            let _ = write_atomic(&meta_path, json.as_bytes());
        }
        act.last_checkpoint_ms = end_boottime_ms;
    }

    pub fn storage_status(&self) -> RecordingStorageStatus {
        check_storage_status(
            &self.base_dir,
            MAX_SESSION_STORAGE_BYTES,
            MIN_FREE_STORAGE_BYTES,
            None,
        )
    }

    pub fn start_with_meta(
        &mut self,
        pkg: &str,
        display_name: &str,
        now_ms: u64,
        start_boottime_ms: u64,
        mode: &str,
        profile: &str,
        meta: SessionMetaContext,
    ) -> Result<String, String> {
        if self.active.is_some() {
            let _ = self.stop_with_reason_at_boottime(now_ms, start_boottime_ms, "replaced");
        }
        let session_id = format!("session_{}_{}", pkg.replace('.', "_"), now_ms);
        let csv_path = self.base_dir.join(format!("{}.csv", session_id));
        let intervals_path = self.base_dir.join(format!("{}_intervals.csv", session_id));
        let writer = AsyncSessionWriter::spawn(
            csv_path.clone(),
            intervals_path.clone(),
            CSV_HEADER_V410,
        )?;
        let summary = SessionSummary {
            session_id: session_id.clone(),
            package: pkg.to_string(),
            display_name: display_name.to_string(),
            started_ms: now_ms,
            ended_ms: now_ms,
            samples: 0,
            avg_fps: 0.0,
            low_1pct_fps: 0.0,
            p95_frame_time_ms: 0.0,
            p99_frame_time_ms: 0.0,
            max_cpu_c: 0.0,
            max_gpu_c: 0.0,
            mode: mode.to_string(),
            profile: profile.to_string(),
            csv_path: csv_path.to_string_lossy().to_string(),
            intervals_path: Some(intervals_path.to_string_lossy().to_string()),
            schema_version: SESSION_SCHEMA_VERSION_V410,
            status: "in_progress".to_string(),
            completion_reason: String::new(),
            recording_mode: meta.recording_mode,
            qualification_source: meta.qualification_source,
            active_duration_s: 0.0,
            inactive_duration_s: 0.0,
            unobserved_duration_s: 0.0,
            wall_duration_s: 0.0,
            dropped_rows: 0,
            engine_version: meta.engine_version,
            android_version: meta.android_version,
            kernel_version: meta.kernel_version,
            config_schema_version: meta.config_schema_version,
            activation_tier: meta.activation_tier,
            effective_mode: meta.effective_mode,
            observer_backend: String::new(),
        };
        let meta_path = csv_path.with_extension("json");
        if let Ok(json) = serde_json::to_string_pretty(&summary) {
            let _ = write_atomic(&meta_path, json.as_bytes());
        }
        self.active = Some(ActiveSession {
            summary,
            writer,
            intervals_path,
            intervals_count: 0,
            observed_frame_ms: 0.0,
            excluded_frame_interval_ms: 0.0,
            session_start_boottime_ms: start_boottime_ms,
            pending_row: None,
            attributed_ms: 0,
            unobserved_ms: 0,
            inactive_ms: 0,
            paused_since_boottime_ms: None,
            last_checkpoint_ms: start_boottime_ms,
            taper_ms: 0,
            tdp_conserve_ms: 0,
            thermal_guard_ms: 0,
            watts_weighted_sum: 0.0,
            watts_weight_ms: 0,
            fps_sum: 0.0,
            low_1pct_sum: 0.0,
            p95_sum: 0.0,
            p99_sum: 0.0,
            target_fps: 120,
            peak_skin_c: 0.0,
            last_observer_backend: "surfaceflinger_latency".to_string(),
            last_control_mode: "adpf_pid".to_string(),
            dropped_rows: 0,
        });
        Ok(session_id)
    }

    pub fn start_at_boottime(
        &mut self,
        pkg: &str,
        display_name: &str,
        now_ms: u64,
        start_boottime_ms: u64,
        mode: &str,
        profile: &str,
    ) -> Result<(), String> {
        let meta = SessionMetaContext {
            recording_mode: "legacy_foreground".to_string(),
            qualification_source: "legacy_unverified".to_string(),
            ..Default::default()
        };
        self.start_with_meta(pkg, display_name, now_ms, start_boottime_ms, mode, profile, meta)
            .map(|_| ())
    }

    pub fn record_tick(&mut self, snap: &DaemonSnapshot) {
        self.record_tick_with_intervals(snap, &[]);
    }

    pub fn record_tick_with_intervals(&mut self, snap: &DaemonSnapshot, new_intervals_ms: &[f64]) {
        self.record_tick_with_raw_intervals(snap, new_intervals_ms, 250.0);
    }

    /// Unified gap-accounting entry point using the configured `idle_gap_threshold_ms`
    /// (eliminating mismatch with hardcoded 250.0 ms exclusion).
    pub fn record_tick_with_raw_intervals(
        &mut self,
        snap: &DaemonSnapshot,
        new_intervals_ms: &[f64],
        idle_gap_threshold_ms: f64,
    ) {
        self.record_tick_with_phase(snap, new_intervals_ms, idle_gap_threshold_ms, "active");
    }

    pub fn record_tick_with_phase(
        &mut self,
        snap: &DaemonSnapshot,
        new_intervals_ms: &[f64],
        idle_gap_threshold_ms: f64,
        phase: &str,
    ) {
        let Some(ref mut act) = self.active else {
            return;
        };
        if act.paused_since_boottime_ms.is_some() {
            return;
        }
        let max_gap = idle_gap_threshold_ms.max(1.0);
        let mut accepted_dts = Vec::new();
        for &dt in new_intervals_ms {
            if dt > 0.1 && dt <= max_gap {
                accepted_dts.push(dt);
                act.intervals_count += 1;
                act.observed_frame_ms += dt;
            } else if dt > max_gap && dt.is_finite() {
                act.excluded_frame_interval_ms += dt;
            }
        }
        if !accepted_dts.is_empty() && !act.writer.send_intervals(accepted_dts) {
            act.dropped_rows = act.dropped_rows.saturating_add(1);
        }
        if snap.frame.sample_count == 0 {
            return;
        }
        let sample_boot_ms = if snap.elapsed_realtime_ms > 0 {
            snap.elapsed_realtime_ms
        } else {
            snap.timestamp_ms
        };
        if act.pending_row.is_none() && act.summary.samples == 0 {
            // Leading gap between session start and first recorded sample belongs in unobserved_s.
            if sample_boot_ms > act.session_start_boottime_ms {
                act.unobserved_ms = act
                    .unobserved_ms
                    .saturating_add(sample_boot_ms - act.session_start_boottime_ms);
            }
        } else {
            flush_pending_row(act, sample_boot_ms);
        }

        let prefix_20 = format!(
            "{},{:?},{:?},{:.2},{:.2},{:.2},{:.2},{:.2},{:.4},{:.1},{:.1},{:.1},{:.0},{:.1},{:.1},{},{},{},{:.1},{:.2}",
            snap.timestamp_ms,
            snap.controller_state,
            snap.bottleneck,
            snap.frame.avg_fps,
            snap.frame.low_1pct_fps,
            snap.frame.low_0_1pct_fps,
            snap.frame.p95_frame_time_ms,
            snap.frame.p99_frame_time_ms,
            snap.frame.missed_deadline_ratio,
            snap.cpu.little_util_pct,
            snap.cpu.big_util_pct,
            snap.gpu.util_pct,
            snap.gpu.cur_freq_hz as f64 / 1_000_000.0,
            snap.thermal.cpu_max_c,
            snap.thermal.gpu_max_c,
            snap.actuation.target_uclamp_min,
            snap.actuation.big_min_cpus,
            snap.daemon_rss_kb,
            snap.cpu.max_big_core_util_pct,
            snap.thermal.thermal_taper_scale
        );
        let cooling_joined = csv_escape_field(&snap.thermal.active_cooling_reasons.join("|"));
        let cpu_sensor = csv_escape_field(&snap.thermal.cpu_max_sensor);
        let blockers_joined = csv_escape_field(&snap.actuation.thermal_recovery_blockers.join("|"));
        let effective_uclamp = if snap.actuation.effective_uclamp_active() {
            1
        } else {
            0
        };
        let flags_joined = csv_escape_field(&snap.bottleneck_signals.simultaneous_flags.join("|"));
        let watts_field = if snap.thermal.battery_power_dir == BatteryPowerDirection::Unavailable {
            String::new()
        } else {
            format!("{:.3}", snap.thermal.battery_watts)
        };
        let dir_str = battery_dir_wire(snap.thermal.battery_power_dir);
        let status_field = csv_escape_field(&snap.thermal.battery_status);
        let curr_field = snap
            .thermal
            .battery_current_ua
            .map(|v| v.to_string())
            .unwrap_or_default();
        let volt_field = snap
            .thermal
            .battery_voltage_uv
            .map(|v| v.to_string())
            .unwrap_or_default();
        let usb_field = snap
            .thermal
            .usb_online
            .map(|b| if b { "1" } else { "0" })
            .unwrap_or("");
        let zone_wire = thermal_zone_wire(snap.thermal_zone);
        let guard_blockers_joined =
            csv_escape_field(&snap.actuation.thermal_guard_blockers.join("|"));
        let vendor_caps_joined = csv_escape_field(&snap.thermal.vendor_cap_reasons.join("|"));
        let wait_ratio = {
            let denom = snap.cpu.schedstat_run_delta_ns.saturating_add(snap.cpu.schedstat_wait_delta_ns);
            if snap.cpu.schedstat_available && denom > 0 {
                format!("{:.4}", snap.cpu.schedstat_wait_delta_ns as f64 / denom as f64)
            } else {
                String::new()
            }
        };
        let psi_field = if snap.cpu.psi_available {
            snap.cpu.psi_cpu_some_delta_us.to_string()
        } else {
            String::new()
        };
        let batt_pct = snap
            .thermal
            .battery_level_pct
            .map(|p| p.to_string())
            .unwrap_or_default();
        let suffix_after_dt = format!(
            "{:.2},{:.2},{},{},{},{},{:?},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}",
            snap.thermal.skin_c,
            snap.thermal.battery_c,
            if snap.thermal.thermal_throttling_active {
                1
            } else {
                0
            },
            cooling_joined,
            snap.gpu.thermal_pwrlevel,
            cpu_sensor,
            snap.thermal.sensor_confidence,
            blockers_joined,
            effective_uclamp,
            flags_joined,
            watts_field,
            dir_str,
            status_field,
            curr_field,
            volt_field,
            usb_field,
            zone_wire,
            guard_blockers_joined,
            vendor_caps_joined,
            snap.frame.dropped_events_interval_delta,
            if snap.frame.batch_incomplete { 1 } else { 0 },
            scene_state_wire(snap.frame.scene_state),
            if snap.cpu.pressure_evidence_populated { 1 } else { 0 },
            wait_ratio,
            psi_field,
            supervisor_state_wire(snap.thermal.supervisor_state),
            if snap.thermal.emergency_brake_active || snap.actuation.emergency_brake_active { 1 } else { 0 },
            snap.actuation.applied_uclamp_min,
            snap.actuation.clamped_tids_count,
            batt_pct,
            phase
        );
        act.pending_row = Some(PendingCsvRow {
            boottime_ms: sample_boot_ms,
            prefix_20,
            suffix_after_dt,
            battery_watts: snap.thermal.battery_watts,
            battery_power_dir: snap.thermal.battery_power_dir,
            taper_active: snap.actuation.thermal_taper_scale < 0.99
                || snap.actuation.predictive_taper_active,
            tdp_conserve_active: snap.actuation.tdp_conservation_active,
            thermal_guard_active: snap.thermal_zone == ThermalZone::ThermalGuard,
        });

        act.summary.samples += 1;
        act.summary.ended_ms = snap.timestamp_ms;
        act.fps_sum += snap.frame.avg_fps;
        act.low_1pct_sum += snap.frame.low_1pct_fps;
        act.p95_sum += snap.frame.p95_frame_time_ms;
        act.p99_sum += snap.frame.p99_frame_time_ms;
        act.summary.max_cpu_c = act.summary.max_cpu_c.max(snap.thermal.cpu_max_c);
        act.summary.max_gpu_c = act.summary.max_gpu_c.max(snap.thermal.gpu_max_c);
        act.peak_skin_c = act.peak_skin_c.max(snap.thermal.skin_c);
        if snap.frame.target_fps > 0 {
            act.target_fps = snap.frame.target_fps;
        }
        if !snap.observer_backend.is_empty() {
            act.last_observer_backend = snap.observer_backend.clone();
        }
        act.last_control_mode = format!("{:?}", snap.actuation.control_mode).to_ascii_lowercase();
        let n = act.summary.samples as f64;
        act.summary.avg_fps = act.fps_sum / n;
        act.summary.low_1pct_fps = act.low_1pct_sum / n;
        act.summary.p95_frame_time_ms = act.p95_sum / n;
        act.summary.p99_frame_time_ms = act.p99_sum / n;

        if sample_boot_ms.saturating_sub(act.last_checkpoint_ms) >= CHECKPOINT_INTERVAL_MS {
            act.writer.flush_nonblocking();
            Self::write_metadata_checkpoint(act, sample_boot_ms);
        }
    }

    pub fn stop(&mut self, now_ms: u64) -> Option<SessionSummary> {
        self.stop_with_scorecard(now_ms).map(|(s, _)| s)
    }

    pub fn stop_with_scorecard(
        &mut self,
        now_ms: u64,
    ) -> Option<(SessionSummary, SessionScorecard)> {
        self.stop_with_reason_at_boottime(now_ms, now_ms, "completed")
    }

    pub fn stop_with_scorecard_at_boottime(
        &mut self,
        now_ms: u64,
        end_boottime_ms: u64,
    ) -> Option<(SessionSummary, SessionScorecard)> {
        self.stop_with_reason_at_boottime(now_ms, end_boottime_ms, "completed")
    }

    pub fn stop_with_reason_at_boottime(
        &mut self,
        now_ms: u64,
        end_boottime_ms: u64,
        completion_reason: &str,
    ) -> Option<(SessionSummary, SessionScorecard)> {
        let mut act = self.active.take()?;
        if let Some(since) = act.paused_since_boottime_ms.take() {
            act.inactive_ms = act
                .inactive_ms
                .saturating_add(end_boottime_ms.saturating_sub(since));
        }
        act.summary.ended_ms = now_ms;
        if act.summary.samples > 0 {
            let per_window_low_1pct_fps = act.summary.low_1pct_fps;
            let mut session_wide_low_1pct_fps = per_window_low_1pct_fps;
            flush_pending_row(&mut act, end_boottime_ms);
            act.writer.shutdown();

            if act.intervals_count >= 2 {
                if let Some((avg_fps, low_1pct, p95, p99)) =
                    compute_runwide_summary_from_file(&act.intervals_path)
                {
                    act.summary.avg_fps = avg_fps;
                    act.summary.low_1pct_fps = low_1pct;
                    session_wide_low_1pct_fps = low_1pct;
                    act.summary.p95_frame_time_ms = p95;
                    act.summary.p99_frame_time_ms = p99;
                }
            } else {
                act.summary.intervals_path = None;
                let _ = fs::remove_file(&act.intervals_path);
            }

            let wall_ms = end_boottime_ms.saturating_sub(act.session_start_boottime_ms);
            let wall_duration_s = wall_ms as f64 / 1000.0;
            let duration_s = wall_ms / 1000;
            let is_interrupted = matches!(
                completion_reason,
                "game_exited" | "unclean_exit" | "storage_limit" | "daemon_restarted"
            );
            act.summary.status = if is_interrupted {
                "interrupted".to_string()
            } else {
                "completed".to_string()
            };
            act.summary.completion_reason = completion_reason.to_string();
            act.summary.active_duration_s = act.attributed_ms as f64 / 1000.0;
            act.summary.inactive_duration_s = act.inactive_ms as f64 / 1000.0;
            act.summary.unobserved_duration_s = act.unobserved_ms as f64 / 1000.0;
            act.summary.wall_duration_s = wall_duration_s;
            act.summary.dropped_rows = act.dropped_rows;
            act.summary.observer_backend = act.last_observer_backend.clone();

            let meta_path = Path::new(&act.summary.csv_path).with_extension("json");
            if let Ok(json) = serde_json::to_string_pretty(&act.summary) {
                let _ = write_atomic(&meta_path, json.as_bytes());
            }

            let avg_watts = if act.watts_weight_ms > 0 {
                (act.watts_weighted_sum / act.watts_weight_ms as f64) as f32
            } else {
                0.0
            };
            let fps_per_watt = if avg_watts > 0.05 {
                (act.summary.avg_fps as f32) / avg_watts
            } else {
                0.0
            };
            let attr_denom = act.attributed_ms.max(1) as f64;
            let observed_frame_duration_s = act.observed_frame_ms / 1000.0;
            let excluded_frame_interval_s = act.excluded_frame_interval_ms / 1000.0;
            let unobserved_s = act.unobserved_ms as f64 / 1000.0;
            let avg_fps_observed = if observed_frame_duration_s > 0.0 {
                act.intervals_count as f64 / observed_frame_duration_s
            } else {
                act.summary.avg_fps
            };
            let avg_fps_wall = if wall_duration_s > 0.0 && act.intervals_count > 0 {
                act.intervals_count as f64 / wall_duration_s
            } else {
                0.0
            };
            let scorecard = SessionScorecard {
                package: act.summary.package.clone(),
                started_at_ms: act.summary.started_ms,
                duration_s,
                target_fps: act.target_fps,
                avg_fps: act.summary.avg_fps,
                low_1pct_fps: act.summary.low_1pct_fps,
                p99_ms: act.summary.p99_frame_time_ms,
                avg_watts,
                fps_per_watt,
                peak_cpu_c: act.summary.max_cpu_c,
                peak_skin_c: act.peak_skin_c,
                taper_active_pct: ((act.taper_ms as f64 / attr_denom) * 100.0) as f32,
                tdp_conserve_pct: ((act.tdp_conserve_ms as f64 / attr_denom) * 100.0) as f32,
                observer_backend: act.last_observer_backend,
                control_mode: act.last_control_mode,
                wall_duration_s,
                observed_frame_duration_s,
                excluded_frame_interval_s,
                unobserved_s,
                avg_fps_observed,
                avg_fps_wall,
                session_wide_low_1pct_fps,
                per_window_low_1pct_fps,
                thermal_guard_pct: ((act.thermal_guard_ms as f64 / attr_denom) * 100.0) as f32,
            };
            let _ = self.persist_scorecard(scorecard.clone());
            Some((act.summary, scorecard))
        } else {
            act.writer.shutdown();
            let meta_path = Path::new(&act.summary.csv_path).with_extension("json");
            let _ = fs::remove_file(&act.summary.csv_path);
            let _ = fs::remove_file(&act.intervals_path);
            let _ = fs::remove_file(&meta_path);
            None
        }
    }

    /// Scans `sessions/` on startup to recover any `in_progress` JSON metadata or orphaned
    /// `session_*.csv` without fabricating missing stats or touching finalized/corrupt files.
    pub fn recover_unfinished_sessions(&self) -> usize {
        let mut recovered = 0usize;
        let Ok(entries) = fs::read_dir(&self.base_dir) else {
            return 0;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            let fname = entry.file_name().to_string_lossy().to_string();
            if p.extension().and_then(|e| e.to_str()) == Some("json")
                && validate_session_id(fname.trim_end_matches(".json"))
            {
                if let Ok(raw) = fs::read_to_string(&p) {
                    if let Ok(mut sum) = serde_json::from_str::<SessionSummary>(&raw) {
                        if sum.status == "in_progress" {
                            sum.status = "recovered".to_string();
                            sum.completion_reason = "daemon_restarted_or_crashed".to_string();
                            if let Ok(json) = serde_json::to_string_pretty(&sum) {
                                if write_atomic(&p, json.as_bytes()).is_ok() {
                                    recovered += 1;
                                }
                            }
                        }
                    }
                }
            } else if fname.starts_with("session_")
                && fname.ends_with(".csv")
                && !fname.ends_with("_intervals.csv")
            {
                let sid = fname.trim_end_matches(".csv");
                if !validate_session_id(sid) {
                    continue;
                }
                let json_path = p.with_extension("json");
                if json_path.exists() {
                    continue;
                }
                // Count actual CSV rows only (never fabricate FPS/temps).
                let Ok(raw_csv) = fs::read_to_string(&p) else {
                    continue;
                };
                let mut lines = raw_csv.lines();
                let header = lines.next().unwrap_or("");
                let (schema_label, _) = parse_csv_header_schema(header);
                if schema_label == "unknown" {
                    continue;
                }
                let rows: Vec<&str> = lines.filter(|l| !l.trim().is_empty()).collect();
                let started_ms = sid
                    .rsplit('_')
                    .next()
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(0);
                let ended_ms = rows
                    .last()
                    .and_then(|r| r.split(',').next())
                    .and_then(|s| s.parse::<u64>().ok())
                    .unwrap_or(started_ms);
                let int_path = self.base_dir.join(format!("{}_intervals.csv", sid));
                let sum = SessionSummary {
                    session_id: sid.to_string(),
                    package: sid
                        .strip_prefix("session_")
                        .and_then(|r| r.rsplit_once('_'))
                        .map(|(pkg, _)| pkg.replace('_', "."))
                        .unwrap_or_else(|| "unknown".to_string()),
                    display_name: "Recovered Session".to_string(),
                    started_ms,
                    ended_ms,
                    samples: rows.len(),
                    avg_fps: 0.0,
                    low_1pct_fps: 0.0,
                    p95_frame_time_ms: 0.0,
                    p99_frame_time_ms: 0.0,
                    max_cpu_c: 0.0,
                    max_gpu_c: 0.0,
                    mode: "unknown".to_string(),
                    profile: "unknown".to_string(),
                    csv_path: p.to_string_lossy().to_string(),
                    intervals_path: int_path.exists().then(|| int_path.to_string_lossy().to_string()),
                    schema_version: 0,
                    status: "recovered".to_string(),
                    completion_reason: "orphan_csv_recovered".to_string(),
                    recording_mode: "unknown".to_string(),
                    qualification_source: "legacy_unverified".to_string(),
                    active_duration_s: 0.0,
                    inactive_duration_s: 0.0,
                    unobserved_duration_s: 0.0,
                    wall_duration_s: ended_ms.saturating_sub(started_ms) as f64 / 1000.0,
                    dropped_rows: 0,
                    engine_version: String::new(),
                    android_version: String::new(),
                    kernel_version: String::new(),
                    config_schema_version: 0,
                    activation_tier: String::new(),
                    effective_mode: String::new(),
                    observer_backend: String::new(),
                };
                if let Ok(json) = serde_json::to_string_pretty(&sum) {
                    if write_atomic(&json_path, json.as_bytes()).is_ok() {
                        recovered += 1;
                    }
                }
            }
        }
        recovered
    }

    pub fn list_sessions(&self, limit: usize) -> Vec<SessionSummary> {
        self.list_sessions_paged(0, limit).0
    }

    fn load_sorted_sessions(&self) -> Vec<SessionSummary> {
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(&self.base_dir) else {
            return out;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Ok(raw) = fs::read_to_string(&p) {
                    if let Ok(mut sum) = serde_json::from_str::<SessionSummary>(&raw) {
                        if sum.status.is_empty() {
                            sum.status = "legacy".to_string();
                        }
                        if sum.recording_mode.is_empty() {
                            sum.recording_mode = "legacy_foreground".to_string();
                        }
                        if sum.qualification_source.is_empty() {
                            sum.qualification_source = "legacy_unverified".to_string();
                        }
                        out.push(sum);
                    }
                }
            }
        }
        // Strict deterministic total order: started_ms DESC, session_id DESC.
        out.sort_by(|a, b| {
            b.started_ms
                .cmp(&a.started_ms)
                .then_with(|| b.session_id.cmp(&a.session_id))
        });
        out
    }

    pub fn list_sessions_paged(&self, offset: usize, limit: usize) -> (Vec<SessionSummary>, usize) {
        let out = self.load_sorted_sessions();
        let total = out.len();
        let page = out.into_iter().skip(offset).take(limit).collect();
        (page, total)
    }

    /// Stable snapshot-bounded keyset cursor pagination (`started_ms DESC, session_id DESC`).
    /// Returns `(page, snapshot_total, has_more, boundary_started_ms, boundary_session_id)`.
    pub fn list_sessions_cursor(
        &self,
        offset: usize,
        limit: usize,
        snapshot_max: Option<(u64, &str)>,
        before: Option<(u64, &str)>,
    ) -> (Vec<SessionSummary>, usize, bool, Option<u64>, Option<String>) {
        let all = self.load_sorted_sessions();
        let boundary = match snapshot_max {
            Some((ts, sid)) => Some((ts, sid.to_string())),
            None => all.first().map(|s| (s.started_ms, s.session_id.clone())),
        };
        let in_snapshot: Vec<SessionSummary> = match boundary {
            Some((max_ts, ref max_sid)) => all
                .into_iter()
                .filter(|s| {
                    s.started_ms < max_ts
                        || (s.started_ms == max_ts && s.session_id.as_str() <= max_sid.as_str())
                })
                .collect(),
            None => Vec::new(),
        };
        let snapshot_total = in_snapshot.len();
        let filtered: Vec<SessionSummary> = match before {
            Some((b_ts, b_sid)) => in_snapshot
                .into_iter()
                .filter(|s| {
                    s.started_ms < b_ts || (s.started_ms == b_ts && s.session_id.as_str() < b_sid)
                })
                .collect(),
            None => in_snapshot.into_iter().skip(offset).collect(),
        };
        let has_more = filtered.len() > limit;
        let page = filtered.into_iter().take(limit).collect();
        let (b_ts, b_sid) = match boundary {
            Some((ts, sid)) => (Some(ts), Some(sid)),
            None => (None, None),
        };
        (page, snapshot_total, has_more, b_ts, b_sid)
    }

    pub fn get_session_detail(&self, session_id: &str) -> Option<SessionSummary> {
        if !validate_session_id(session_id) {
            return None;
        }
        let json_path = self.base_dir.join(format!("{}.json", session_id));
        let raw = fs::read_to_string(json_path).ok()?;
        let mut sum = serde_json::from_str::<SessionSummary>(&raw).ok()?;
        if sum.status.is_empty() {
            sum.status = "legacy".to_string();
        }
        if sum.recording_mode.is_empty() {
            sum.recording_mode = "legacy_foreground".to_string();
        }
        if sum.qualification_source.is_empty() {
            sum.qualification_source = "legacy_unverified".to_string();
        }
        Some(sum)
    }
}

fn compute_runwide_summary_from_file(path: &Path) -> Option<(f64, f64, f64, f64)> {
    let raw = fs::read_to_string(path).ok()?;
    let mut vals: Vec<f64> = raw
        .lines()
        .skip(1)
        .filter_map(|l| l.trim().parse::<f64>().ok())
        .filter(|&v| v > 0.1 && v <= 250.0)
        .collect();
    if vals.len() < 2 {
        return None;
    }
    let n = vals.len();
    let avg_ft = vals.iter().sum::<f64>() / n as f64;
    let avg_fps = if avg_ft > 0.0 { 1000.0 / avg_ft } else { 0.0 };
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let p95 = vals[((n as f64 - 1.0) * 0.95).round() as usize];
    let p99 = vals[((n as f64 - 1.0) * 0.99).round() as usize];
    let low1_count = ((n as f64) * 0.01).ceil().max(1.0) as usize;
    let take_n = low1_count.min(n);
    let tail_avg = vals[n - take_n..].iter().sum::<f64>() / take_n as f64;
    let low_1pct = if tail_avg > 0.0 {
        1000.0 / tail_avg
    } else {
        0.0
    };
    Some((avg_fps, low_1pct, p95, p99))
}
