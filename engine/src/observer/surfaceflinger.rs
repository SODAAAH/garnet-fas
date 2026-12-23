use crate::types::{FrameMetrics, FrameSample, FrameSourceKind, MetricConfidence};
use std::collections::VecDeque;
use std::process::Command;

pub struct SurfaceFlingerObserver {
    cached_package: Option<String>,
    cached_pid: u32,
    cached_layer: Option<String>,
    last_present_ns: u64,
    ring: VecDeque<FrameSample>,
    pending_new_intervals_ns: Vec<u64>,
    total_valid_intervals: u64,
    new_frame_arrival_ms: VecDeque<u64>,
    observing_started_ms: u64,
    last_new_frame_ms: u64,
    unusable_poll_streak: u32,
    last_discovery_ms: u64,
    max_samples: usize,
    pub refresh_period_ns: u64,
    pub refresh_period_valid: bool,
}

impl SurfaceFlingerObserver {
    pub fn new(max_samples: usize) -> Self {
        Self {
            cached_package: None,
            cached_pid: 0,
            cached_layer: None,
            last_present_ns: 0,
            ring: VecDeque::with_capacity(max_samples.max(64)),
            pending_new_intervals_ns: Vec::new(),
            total_valid_intervals: 0,
            new_frame_arrival_ms: VecDeque::with_capacity(64),
            observing_started_ms: 0,
            last_new_frame_ms: 0,
            unusable_poll_streak: 0,
            last_discovery_ms: 0,
            max_samples: max_samples.max(64),
            refresh_period_ns: 8_333_333,
            refresh_period_valid: false,
        }
    }

    pub fn active_layer(&self) -> Option<&str> {
        self.cached_layer.as_deref()
    }

    pub fn is_refresh_valid(&self) -> bool {
        self.refresh_period_valid
    }

    pub fn reset(&mut self) {
        self.cached_package = None;
        self.cached_pid = 0;
        self.cached_layer = None;
        self.last_present_ns = 0;
        self.ring.clear();
        self.pending_new_intervals_ns.clear();
        self.total_valid_intervals = 0;
        self.new_frame_arrival_ms.clear();
        self.observing_started_ms = 0;
        self.last_new_frame_ms = 0;
        self.unusable_poll_streak = 0;
        self.last_discovery_ms = 0;
        self.refresh_period_valid = false;
    }

    pub fn poll_package(&mut self, package: &str) -> Result<usize, String> {
        self.poll_package_with_pid(package, 0, 0)
    }

    /// Discovers the SurfaceFlinger layer belonging to `(package, pid)` using cached discovery
    /// and ingests newly presented frames.
    pub fn poll_package_with_pid(
        &mut self,
        package: &str,
        pid: u32,
        now_ms: u64,
    ) -> Result<usize, String> {
        if self.observing_started_ms == 0 && now_ms > 0 {
            self.observing_started_ms = now_ms;
        }
        let identity_changed =
            self.cached_package.as_deref() != Some(package) || (pid > 0 && self.cached_pid != pid);
        if identity_changed {
            self.cached_layer = None;
            self.cached_package = Some(package.to_string());
            self.cached_pid = pid;
            self.unusable_poll_streak = 0;
        }

        let needs_periodic_refresh = now_ms > 0
            && self.last_discovery_ms > 0
            && now_ms.saturating_sub(self.last_discovery_ms) >= 30_000;
        if self.cached_layer.is_none() || self.unusable_poll_streak >= 3 || needs_periodic_refresh {
            if let Some(new_layer) = discover_layer_for_package(package)? {
                self.cached_layer = Some(new_layer);
                self.last_discovery_ms = now_ms;
                self.unusable_poll_streak = 0;
            }
        }
        let Some(layer) = self.cached_layer.clone() else {
            return Ok(0);
        };

        let out = Command::new("dumpsys")
            .args(["SurfaceFlinger", "--latency", &layer])
            .output()
            .map_err(|e| format!("dumpsys SurfaceFlinger --latency failed: {}", e))?;

        if !out.status.success() {
            self.cached_layer = None;
            self.unusable_poll_streak = self.unusable_poll_streak.saturating_add(1);
            return Err("SurfaceFlinger --latency returned non-zero status".to_string());
        }

        let text = String::from_utf8_lossy(&out.stdout);
        let parsed = parse_sf_latency_output(&text);
        if (4_000_000..=50_000_000).contains(&parsed.refresh_period_ns) {
            self.refresh_period_ns = parsed.refresh_period_ns;
            self.refresh_period_valid = true;
        }

        // If the cached layer is stale (no lines except refresh period), increment streak & rediscover
        if parsed.samples.is_empty() && text.lines().count() <= 1 {
            self.unusable_poll_streak = self.unusable_poll_streak.saturating_add(1);
            if self.unusable_poll_streak >= 2 {
                if let Ok(Some(new_layer)) = discover_layer_for_package(package) {
                    if new_layer != layer {
                        self.cached_layer = Some(new_layer);
                        self.last_discovery_ms = now_ms;
                        self.unusable_poll_streak = 0;
                    }
                }
            }
            return Ok(0);
        }
        self.unusable_poll_streak = 0;

        let mut added = 0;
        for sample in parsed.samples {
            if sample.actual_present_ns > self.last_present_ns {
                if self.last_present_ns > 0 {
                    self.pending_new_intervals_ns
                        .push(sample.actual_present_ns - self.last_present_ns);
                }
                self.last_present_ns = sample.actual_present_ns;
                if self.ring.len() >= self.max_samples {
                    self.ring.pop_front();
                }
                self.ring.push_back(sample);
                if now_ms > 0 {
                    self.new_frame_arrival_ms.push_back(now_ms);
                    self.last_new_frame_ms = now_ms;
                }
                added += 1;
            }
        }
        Ok(added)
    }

    /// Detects paused/static foreground sessions (< 3 new frames over ~2 seconds)
    /// without mistaking observer errors for static screens.
    pub fn check_static_session(&mut self, now_ms: u64) -> (bool, u64) {
        if now_ms == 0 || self.observing_started_ms == 0 {
            return (false, 0);
        }
        while let Some(&front) = self.new_frame_arrival_ms.front() {
            if now_ms.saturating_sub(front) > 2000 {
                self.new_frame_arrival_ms.pop_front();
            } else {
                break;
            }
        }
        let elapsed = now_ms.saturating_sub(self.observing_started_ms);
        if elapsed >= 2000 && self.new_frame_arrival_ms.len() < 3 {
            let stale_ms = if self.last_new_frame_ms > 0 {
                now_ms.saturating_sub(self.last_new_frame_ms)
            } else {
                elapsed
            };
            (true, stale_ms)
        } else {
            (false, 0)
        }
    }

    /// Drains newly observed deduplicated inter-frame intervals without pre-filtering gaps above
    /// `idle_gap_threshold_ms` so callers perform unified gap accounting.
    pub fn drain_raw_intervals_ms(&mut self) -> Vec<f64> {
        let mut out = Vec::with_capacity(self.pending_new_intervals_ns.len());
        for dt_ns in self.pending_new_intervals_ns.drain(..) {
            let dt_ms = dt_ns as f64 / 1_000_000.0;
            if dt_ms > 0.1 {
                out.push(dt_ms);
            }
        }
        out
    }

    /// Drains newly observed deduplicated inter-frame intervals filtered by `idle_gap_threshold_ms`
    /// and advances the monotonic frame sequence counter.
    pub fn drain_new_intervals_ms(&mut self, idle_gap_threshold_ms: f64) -> (Vec<f64>, u64) {
        let raw = self.drain_raw_intervals_ms();
        let mut out = Vec::with_capacity(raw.len());
        for dt_ms in raw {
            if dt_ms <= idle_gap_threshold_ms {
                out.push(dt_ms);
                self.total_valid_intervals += 1;
            }
        }
        (out, self.total_valid_intervals)
    }

    pub fn total_valid_intervals(&self) -> u64 {
        self.total_valid_intervals
    }

    pub fn samples(&self) -> Vec<FrameSample> {
        self.ring.iter().cloned().collect()
    }

    pub fn display_refresh_hz(&self) -> f64 {
        if self.refresh_period_ns > 0 {
            1_000_000_000.0 / self.refresh_period_ns as f64
        } else {
            120.0
        }
    }
}

pub struct ParsedSfLatency {
    pub refresh_period_ns: u64,
    pub samples: Vec<FrameSample>,
}

/// Parses `dumpsys SurfaceFlinger --latency <layer>` output cleanly.
/// Line 0: refresh period in nanoseconds.
/// Following lines: `<desiredPresentTime>\t<actualPresentTime>\t<frameReadyTime>`
pub fn parse_sf_latency_output(text: &str) -> ParsedSfLatency {
    let mut lines = text.lines();
    let refresh_period_ns = lines
        .next()
        .and_then(|l| l.trim().parse::<u64>().ok())
        .unwrap_or(0);

    let mut samples = Vec::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let (Some(d), Some(a), Some(r)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        let (Ok(desired), Ok(actual), Ok(ready)) =
            (d.parse::<u64>(), a.parse::<u64>(), r.parse::<u64>())
        else {
            continue;
        };
        // SurfaceFlinger encodes pending/unlatched frames as i64::MAX (9223372036854775807) or 0.
        if actual == 0 || actual >= i64::MAX as u64 {
            continue;
        }
        samples.push(FrameSample {
            desired_present_ns: desired,
            actual_present_ns: actual,
            frame_ready_ns: ready,
        });
    }

    ParsedSfLatency {
        refresh_period_ns,
        samples,
    }
}

fn discover_layer_for_package(package: &str) -> Result<Option<String>, String> {
    let out = Command::new("dumpsys")
        .args(["SurfaceFlinger", "--list"])
        .output()
        .map_err(|e| format!("dumpsys SurfaceFlinger --list failed: {}", e))?;

    if !out.status.success() {
        return Err("SurfaceFlinger --list failed".to_string());
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Ok(select_best_layer(&text, package))
}

/// Extracts the SurfaceFlinger layer name from an Android 14-16 `dumpsys SurfaceFlinger --list` line.
/// Handles both plain layer lines and `RequestedLayerState{<layer_name> parentId=...}` wrappers.
pub fn extract_layer_name(raw_line: &str) -> &str {
    let mut s = raw_line.trim();
    if let Some(rest) = s.strip_prefix("RequestedLayerState{") {
        s = rest.trim_end_matches('}');
        for marker in [" parentId=", " relativeParentId=", " z="] {
            if let Some(idx) = s.find(marker) {
                s = &s[..idx];
            }
        }
    }
    s.trim()
}

/// Selects the highest-priority SurfaceFlinger layer for a game package.
/// On Android 12-16, `SurfaceView[pkg/...](BLAST)#id` holds the active BufferQueue latency ring.
pub fn select_best_layer(list_output: &str, package: &str) -> Option<String> {
    let mut blast_surface_view: Option<String> = None;
    let mut plain_surface_view: Option<String> = None;
    let mut fallback_candidate: Option<String> = None;

    for line in list_output.lines() {
        let layer = extract_layer_name(line);
        if !layer.contains(package) {
            continue;
        }
        if layer.starts_with("ActivityRecord")
            || layer.contains("ActivityRecordInputSink")
            || layer.starts_with("Background for ")
            || layer.starts_with("Bounds for ")
        {
            continue;
        }
        if layer.contains("SurfaceView[") {
            if layer.contains("(BLAST)") {
                blast_surface_view = Some(layer.to_string());
                break;
            }
            if plain_surface_view.is_none() {
                plain_surface_view = Some(layer.to_string());
            }
        } else if fallback_candidate.is_none() {
            fallback_candidate = Some(layer.to_string());
        }
    }

    blast_surface_view
        .or(plain_surface_view)
        .or(fallback_candidate)
}

/// Parses `dumpsys SurfaceFlinger --timestats -dump -clear` output for Android 15/16 BLAST layers.
/// Prioritizes `SurfaceView[...](BLAST)` and highest `totalFrames`, expanding the `presentToPresent`
/// histogram (ms -> count) into `FrameMetrics`.
pub fn parse_sf_timestats_output(
    text: &str,
    package: &str,
    target_fps: u32,
    missed_tolerance_pct: f64,
    timestamp_ms: u64,
) -> Option<FrameMetrics> {
    struct LayerBlock {
        name: String,
        is_blast: bool,
        total_frames: u64,
        avg_fps: f64,
        bins: Vec<(f64, u64)>, // (ms, count)
    }

    let mut blocks: Vec<LayerBlock> = Vec::new();
    let mut cur: Option<LayerBlock> = None;
    let mut in_p2p = false;

    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(rest) = line.strip_prefix("layerName = ") {
            if let Some(b) = cur.take() {
                blocks.push(b);
            }
            let name = rest.trim().to_string();
            let is_blast = name.contains("SurfaceView[") && name.contains("(BLAST)");
            cur = Some(LayerBlock {
                name,
                is_blast,
                total_frames: 0,
                avg_fps: 0.0,
                bins: Vec::new(),
            });
            in_p2p = false;
            continue;
        }
        let Some(ref mut b) = cur else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("totalFrames = ") {
            b.total_frames = rest.trim().parse::<u64>().unwrap_or(0);
            in_p2p = false;
        } else if let Some(rest) = line.strip_prefix("averageFPS = ") {
            b.avg_fps = rest.trim().parse::<f64>().unwrap_or(0.0);
            in_p2p = false;
        } else if line.starts_with("presentToPresent") {
            in_p2p = true;
            // Support inline histogram after colon/brace if present
            if let Some(after) = line.split_once(':').map(|(_, r)| r) {
                parse_histogram_tokens(after, &mut b.bins);
            }
        } else if in_p2p {
            if line.contains('=') && !line.contains("ms") {
                in_p2p = false;
                continue;
            }
            if !parse_histogram_tokens(line, &mut b.bins) {
                in_p2p = false;
            }
        }
    }
    if let Some(b) = cur.take() {
        blocks.push(b);
    }

    let best = blocks
        .into_iter()
        .filter(|b| b.name.contains(package) && b.total_frames > 0)
        .max_by_key(|b| (b.is_blast as u8, b.total_frames))?;

    let mut intervals_ms: Vec<f64> = Vec::new();
    for (ms, count) in &best.bins {
        let cap = (*count).min(240) as usize;
        if *ms > 0.1 && *ms <= 250.0 {
            for _ in 0..cap {
                intervals_ms.push(*ms);
            }
        }
    }

    let safe_target = target_fps.max(1) as f64;
    let budget_ms = 1000.0 / safe_target;
    let deadline_ms = budget_ms * (1.0 + missed_tolerance_pct / 100.0);

    if intervals_ms.is_empty() {
        let avg_fps = best.avg_fps.max(0.0);
        let avg_ft = if avg_fps > 0.0 { 1000.0 / avg_fps } else { 0.0 };
        return Some(FrameMetrics {
            timestamp_ms,
            source: FrameSourceKind::SurfaceFlingerPresentation,
            confidence: if avg_fps > 0.0 {
                MetricConfidence::Estimated
            } else {
                MetricConfidence::Unavailable
            },
            target_fps,
            effective_target_fps: target_fps,
            sample_count: best.total_frames as usize,
            current_fps: avg_fps,
            avg_fps,
            avg_frame_time_ms: avg_ft,
            p50_frame_time_ms: avg_ft,
            p95_frame_time_ms: avg_ft,
            p99_frame_time_ms: avg_ft,
            observer_backend: "surfaceflinger_timestats".to_string(),
            ..Default::default()
        });
    }

    intervals_ms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = intervals_ms.len();
    let sum: f64 = intervals_ms.iter().sum();
    let avg_ft = sum / n as f64;
    let avg_fps = if best.avg_fps > 0.0 {
        best.avg_fps
    } else if avg_ft > 0.0 {
        1000.0 / avg_ft
    } else {
        0.0
    };
    let variance = intervals_ms
        .iter()
        .map(|x| {
            let d = x - avg_ft;
            d * d
        })
        .sum::<f64>()
        / n as f64;
    let pct = |p: f64| -> f64 {
        let idx = ((n as f64 - 1.0) * p).round() as usize;
        intervals_ms[idx.min(n - 1)]
    };
    let p50 = pct(0.50);
    let p95 = pct(0.95);
    let p99 = pct(0.99);
    let low1_take = ((n as f64) * 0.01).ceil().max(1.0) as usize;
    let low1_avg =
        intervals_ms[n - low1_take.min(n)..].iter().sum::<f64>() / low1_take.min(n) as f64;
    let low_1pct_fps = if low1_avg > 0.0 {
        1000.0 / low1_avg
    } else {
        0.0
    };
    let missed = intervals_ms.iter().filter(|&&v| v > deadline_ms).count() as u32;
    let missed_ratio = missed as f64 / n as f64;

    Some(FrameMetrics {
        timestamp_ms,
        source: FrameSourceKind::SurfaceFlingerPresentation,
        confidence: MetricConfidence::Measured,
        target_fps,
        effective_target_fps: target_fps,
        sample_count: best.total_frames.max(n as u64) as usize,
        current_fps: avg_fps,
        avg_fps,
        low_1pct_fps,
        low_0_1pct_fps: low_1pct_fps,
        avg_frame_time_ms: avg_ft,
        p50_frame_time_ms: p50,
        p95_frame_time_ms: p95,
        p99_frame_time_ms: p99,
        frame_time_variance_ms2: variance,
        missed_deadlines: missed,
        missed_deadline_ratio: missed_ratio,
        fast_sample_count: n.min(28),
        fast_missed_deadline_ratio: missed_ratio,
        fast_p95_frame_time_ms: p95,
        fast_p99_frame_time_ms: p99,
        observer_backend: "surfaceflinger_timestats".to_string(),
        ..Default::default()
    })
}

fn parse_histogram_tokens(line: &str, out: &mut Vec<(f64, u64)>) -> bool {
    let mut parsed_any = false;
    for tok in line.split([',', ';']) {
        let t = tok.trim();
        if t.is_empty() {
            continue;
        }
        let kv = if let Some(pair) = t.split_once('=') {
            Some(pair)
        } else if let Some(pair) = t.split_once(':') {
            Some(pair)
        } else {
            t.split_once(' ')
        };
        if let Some((k, v)) = kv {
            let k_clean = k
                .trim()
                .trim_start_matches('[')
                .trim_end_matches(']')
                .trim_end_matches("ms")
                .trim();
            let v_clean = v.trim();
            if let (Ok(ms), Ok(cnt)) = (k_clean.parse::<f64>(), v_clean.parse::<u64>()) {
                if ms >= 0.0 && cnt > 0 {
                    out.push((ms, cnt));
                    parsed_any = true;
                }
            }
        }
    }
    parsed_any
}

/// Tertiary Android 15/16 BLAST `--timestats` fallback state controller.
#[derive(Debug, Default)]
pub struct TimeStatsFallback {
    pub enabled: bool,
    pub latency_fail_streak: u32,
    pub last_reprobe_ms: u64,
}

impl TimeStatsFallback {
    pub fn ensure_enabled(&mut self) -> Result<(), String> {
        if self.enabled {
            return Ok(());
        }
        let out = Command::new("dumpsys")
            .args(["SurfaceFlinger", "--timestats", "-clear", "-enable"])
            .output()
            .map_err(|e| format!("timestats -enable failed: {}", e))?;
        if out.status.success() {
            self.enabled = true;
            Ok(())
        } else {
            Err("SurfaceFlinger --timestats -enable returned non-zero".to_string())
        }
    }

    pub fn disable(&mut self) {
        if self.enabled {
            let _ = Command::new("dumpsys")
                .args(["SurfaceFlinger", "--timestats", "-disable"])
                .output();
            self.enabled = false;
        }
        self.latency_fail_streak = 0;
        self.last_reprobe_ms = 0;
    }

    pub fn poll(
        &mut self,
        package: &str,
        target_fps: u32,
        missed_tolerance_pct: f64,
        timestamp_ms: u64,
    ) -> Result<Option<FrameMetrics>, String> {
        self.ensure_enabled()?;
        let out = Command::new("dumpsys")
            .args(["SurfaceFlinger", "--timestats", "-dump", "-clear"])
            .output()
            .map_err(|e| format!("timestats -dump failed: {}", e))?;
        if !out.status.success() {
            return Err("SurfaceFlinger --timestats -dump returned non-zero".to_string());
        }
        let text = String::from_utf8_lossy(&out.stdout);
        Ok(parse_sf_timestats_output(
            &text,
            package,
            target_fps,
            missed_tolerance_pct,
            timestamp_ms,
        ))
    }

    pub fn should_reprobe_latency(&mut self, now_ms: u64) -> bool {
        if self.last_reprobe_ms == 0 || now_ms.saturating_sub(self.last_reprobe_ms) >= 15_000 {
            self.last_reprobe_ms = now_ms;
            true
        } else {
            false
        }
    }
}

impl Drop for TimeStatsFallback {
    fn drop(&mut self) {
        self.disable();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_static_session_detection_over_two_seconds() {
        let mut obs = SurfaceFlingerObserver::new(120);
        obs.observing_started_ms = 1_000;
        obs.new_frame_arrival_ms.push_back(1_500);
        obs.new_frame_arrival_ms.push_back(2_000);
        obs.last_new_frame_ms = 2_000;

        let (is_static, stale_ms) = obs.check_static_session(3_200);
        assert!(is_static);
        assert_eq!(stale_ms, 1_200);

        obs.new_frame_arrival_ms.push_back(3_100);
        assert!(!obs.check_static_session(3_250).0);
    }
}
