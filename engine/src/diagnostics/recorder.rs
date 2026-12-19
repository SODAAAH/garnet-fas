use crate::config::write_atomic;
use crate::types::DaemonSnapshot;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

const MAX_SCORECARDS: usize = 20;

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
}

pub struct SessionRecorder {
    base_dir: PathBuf,
    scorecards_path: PathBuf,
    active: Option<ActiveSession>,
}

struct ActiveSession {
    summary: SessionSummary,
    file: File,
    intervals_file: BufWriter<File>,
    intervals_path: PathBuf,
    intervals_count: usize,
    fps_sum: f64,
    low_1pct_sum: f64,
    p95_sum: f64,
    p99_sum: f64,
    target_fps: u32,
    watts_sum: f64,
    watts_samples: usize,
    peak_skin_c: f64,
    taper_ticks: usize,
    tdp_conserve_ticks: usize,
    last_observer_backend: String,
    last_control_mode: String,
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
        if self.active.is_some() {
            let _ = self.stop(now_ms);
        }
        let session_id = format!("session_{}_{}", pkg.replace('.', "_"), now_ms);
        let csv_path = self.base_dir.join(format!("{}.csv", session_id));
        let intervals_path = self.base_dir.join(format!("{}_intervals.csv", session_id));
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&csv_path)
            .map_err(|e| format!("Failed creating session CSV: {}", e))?;

        let raw_file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&intervals_path)
            .map_err(|e| format!("Failed creating intervals CSV: {}", e))?;
        let mut intervals_file = BufWriter::new(raw_file);
        let _ = writeln!(intervals_file, "dt_ms");

        writeln!(
            file,
            "timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale"
        )
        .map_err(|e| format!("Failed writing CSV header: {}", e))?;

        self.active = Some(ActiveSession {
            summary: SessionSummary {
                session_id,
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
            },
            file,
            intervals_file,
            intervals_path,
            intervals_count: 0,
            fps_sum: 0.0,
            low_1pct_sum: 0.0,
            p95_sum: 0.0,
            p99_sum: 0.0,
            target_fps: 120,
            watts_sum: 0.0,
            watts_samples: 0,
            peak_skin_c: 0.0,
            taper_ticks: 0,
            tdp_conserve_ticks: 0,
            last_observer_backend: "surfaceflinger_latency".to_string(),
            last_control_mode: "adpf_pid".to_string(),
        });
        Ok(())
    }

    pub fn record_tick(&mut self, snap: &DaemonSnapshot) {
        self.record_tick_with_intervals(snap, &[]);
    }

    pub fn record_tick_with_intervals(&mut self, snap: &DaemonSnapshot, new_intervals_ms: &[f64]) {
        let Some(ref mut act) = self.active else {
            return;
        };
        for &dt in new_intervals_ms {
            if dt > 0.1 && dt <= 250.0 && writeln!(act.intervals_file, "{:.3}", dt).is_ok() {
                act.intervals_count += 1;
            }
        }
        if snap.frame.sample_count == 0 {
            return;
        }
        let _ = writeln!(
            act.file,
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
        if snap.thermal.battery_watts > 0.0 {
            act.watts_sum += snap.thermal.battery_watts as f64;
            act.watts_samples += 1;
        }
        if snap.actuation.thermal_taper_scale < 0.99 || snap.actuation.predictive_taper_active {
            act.taper_ticks += 1;
        }
        if snap.actuation.tdp_conservation_active {
            act.tdp_conserve_ticks += 1;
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
    }

    pub fn stop(&mut self, now_ms: u64) -> Option<SessionSummary> {
        self.stop_with_scorecard(now_ms).map(|(s, _)| s)
    }

    pub fn stop_with_scorecard(
        &mut self,
        now_ms: u64,
    ) -> Option<(SessionSummary, SessionScorecard)> {
        let mut act = self.active.take()?;
        let _ = act.intervals_file.flush();
        act.summary.ended_ms = now_ms;
        if act.summary.samples > 0 {
            if act.intervals_count >= 2 {
                if let Some((avg_fps, low_1pct, p95, p99)) =
                    compute_runwide_summary_from_file(&act.intervals_path)
                {
                    act.summary.avg_fps = avg_fps;
                    act.summary.low_1pct_fps = low_1pct;
                    act.summary.p95_frame_time_ms = p95;
                    act.summary.p99_frame_time_ms = p99;
                }
            } else {
                act.summary.intervals_path = None;
                let _ = fs::remove_file(&act.intervals_path);
            }
            let meta_path = Path::new(&act.summary.csv_path).with_extension("json");
            if let Ok(json) = serde_json::to_string_pretty(&act.summary) {
                let _ = write_atomic(&meta_path, json.as_bytes());
            }

            let duration_s = now_ms.saturating_sub(act.summary.started_ms) / 1000;
            let avg_watts = if act.watts_samples > 0 {
                (act.watts_sum / act.watts_samples as f64) as f32
            } else {
                0.0
            };
            let fps_per_watt = if avg_watts > 0.05 {
                (act.summary.avg_fps as f32) / avg_watts
            } else {
                0.0
            };
            let denom = act.summary.samples.max(1) as f32;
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
                taper_active_pct: (act.taper_ticks as f32 / denom) * 100.0,
                tdp_conserve_pct: (act.tdp_conserve_ticks as f32 / denom) * 100.0,
                observer_backend: act.last_observer_backend,
                control_mode: act.last_control_mode,
            };
            let _ = self.persist_scorecard(scorecard.clone());
            Some((act.summary, scorecard))
        } else {
            let _ = fs::remove_file(&act.summary.csv_path);
            let _ = fs::remove_file(&act.intervals_path);
            None
        }
    }

    pub fn list_sessions(&self, limit: usize) -> Vec<SessionSummary> {
        let mut out = Vec::new();
        let Ok(entries) = fs::read_dir(&self.base_dir) else {
            return out;
        };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.extension().and_then(|e| e.to_str()) == Some("json") {
                if let Ok(raw) = fs::read_to_string(&p) {
                    if let Ok(sum) = serde_json::from_str::<SessionSummary>(&raw) {
                        out.push(sum);
                    }
                }
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.started_ms));
        out.truncate(limit);
        out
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
