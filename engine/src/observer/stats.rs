use crate::types::{FrameMetrics, FrameSample, FrameSourceKind, MetricConfidence};

const FAST_CONTROL_WINDOW: usize = 28;
pub const TARGET_LADDER_STEPS: &[u32] = &[30, 45, 60, 90, 120];

/// Display-synced dynamic target FPS ladder with hysteresis lock and 1-tick instant unlock.
#[derive(Debug, Clone)]
pub struct DynamicTargetLadder {
    candidate_cap: Option<u32>,
    candidate_since_ms: u64,
    locked_cap: Option<u32>,
}

impl Default for DynamicTargetLadder {
    fn default() -> Self {
        Self::new()
    }
}

impl DynamicTargetLadder {
    pub fn new() -> Self {
        Self {
            candidate_cap: None,
            candidate_since_ms: 0,
            locked_cap: None,
        }
    }

    pub fn reset(&mut self) {
        self.candidate_cap = None;
        self.candidate_since_ms = 0;
        self.locked_cap = None;
    }

    /// Evaluates the current frame window against `base_target_fps` (capped by validated display Hz).
    /// Returns `(effective_target_fps, cap_locked)`.
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        base_target_fps: u32,
        display_refresh_hz: f64,
        display_refresh_valid: bool,
        p50_frame_time_ms: f64,
        frame_time_variance_ms2: f64,
        sample_count: usize,
        now_ms: u64,
    ) -> (u32, bool) {
        let mut effective_base = base_target_fps.max(30);
        if display_refresh_valid && display_refresh_hz > 0.0 {
            let hz_cap = display_refresh_hz.round().max(30.0) as u32;
            effective_base = effective_base.min(hz_cap);
        }

        if sample_count < 8 || p50_frame_time_ms <= 0.1 {
            return match self.locked_cap {
                Some(cap) if cap < effective_base => (cap, true),
                _ => {
                    self.locked_cap = None;
                    (effective_base, false)
                }
            };
        }

        // If already locked, check 1-tick instant unlock first
        if let Some(cap) = self.locked_cap {
            if cap >= effective_base {
                self.reset();
                return (effective_base, false);
            }
            let cap_budget_ms = 1000.0 / cap as f64;
            if !p50_frame_time_ms.is_finite()
                || !frame_time_variance_ms2.is_finite()
                || p50_frame_time_ms < cap_budget_ms * 0.82
                || frame_time_variance_ms2 > 4.0
            {
                self.reset();
                return (effective_base, false);
            }
            return (cap, true);
        }

        // Look for a matching steady lower cap strictly < effective_base
        let matched = TARGET_LADDER_STEPS
            .iter()
            .copied()
            .filter(|&cap| cap < effective_base)
            .find(|&cap| {
                let budget = 1000.0 / cap as f64;
                (p50_frame_time_ms - budget).abs() <= 1.2 && frame_time_variance_ms2 <= 1.8
            });

        match matched {
            Some(cap) => {
                if self.candidate_cap == Some(cap) {
                    if now_ms.saturating_sub(self.candidate_since_ms) >= 2_500 {
                        self.locked_cap = Some(cap);
                        return (cap, true);
                    }
                } else {
                    self.candidate_cap = Some(cap);
                    self.candidate_since_ms = now_ms;
                }
                (effective_base, false)
            }
            None => {
                self.candidate_cap = None;
                self.candidate_since_ms = 0;
                (effective_base, false)
            }
        }
    }
}

/// Appends monotonic eBPF timestamps to a rolling `VecDeque<i64>` window capped at `window_cap`,
/// collapsing duplicate same-frame `queueBuffer` bursts within `min_gap_ns` (e.g. `1_000_000 ns`).
/// Returns the number of unique timestamps accepted.
pub fn push_ebpf_timestamps_deduped(
    window: &mut std::collections::VecDeque<i64>,
    ts_ns: &[u64],
    window_cap: usize,
    min_gap_ns: i64,
) -> usize {
    let cap = window_cap.max(2);
    let mut accepted = 0usize;
    for &ts in ts_ns {
        if ts == 0 {
            continue;
        }
        let ts_i64 = ts.min(i64::MAX as u64) as i64;
        let accept = match window.back().copied() {
            None => true,
            Some(prev) => ts_i64 > prev && (min_gap_ns <= 0 || ts_i64 - prev >= min_gap_ns),
        };
        if accept {
            while window.len() >= cap {
                window.pop_front();
            }
            window.push_back(ts_i64);
            accepted += 1;
        }
    }
    accepted
}

/// Computes frame metrics from monotonic nanosecond eBPF submission timestamps (`VecDeque<i64>` slices).
pub fn compute_frame_metrics_from_timestamps(
    timestamps_ns: &[i64],
    target_fps: u32,
    display_refresh_hz: f64,
    idle_gap_threshold_ms: f64,
    missed_tolerance_pct: f64,
    source: FrameSourceKind,
    timestamp_ms: u64,
) -> FrameMetrics {
    let samples: Vec<FrameSample> = timestamps_ns
        .iter()
        .copied()
        .filter(|&ts| ts > 0)
        .map(|ts| FrameSample {
            desired_present_ns: 0,
            actual_present_ns: ts as u64,
            frame_ready_ns: 0,
        })
        .collect();
    compute_frame_metrics(
        &samples,
        target_fps,
        display_refresh_hz,
        idle_gap_threshold_ms,
        missed_tolerance_pct,
        source,
        timestamp_ms,
    )
}

/// Computes accurate frame-rate and frame-time statistics from monotonic nanosecond samples.
pub fn compute_frame_metrics(
    samples: &[FrameSample],
    target_fps: u32,
    display_refresh_hz: f64,
    idle_gap_threshold_ms: f64,
    missed_tolerance_pct: f64,
    source: FrameSourceKind,
    timestamp_ms: u64,
) -> FrameMetrics {
    if samples.len() < 2 {
        return FrameMetrics {
            timestamp_ms,
            source: if samples.is_empty() {
                FrameSourceKind::Unavailable
            } else {
                source
            },
            confidence: if samples.is_empty() {
                MetricConfidence::Unavailable
            } else {
                MetricConfidence::Measured
            },
            target_fps,
            display_refresh_hz,
            ..Default::default()
        };
    }

    let safe_target = target_fps.max(1) as f64;
    let target_budget_ms = 1000.0 / safe_target;
    let deadline_limit_ms = target_budget_ms * (1.0 + missed_tolerance_pct / 100.0);
    let tolerance_ns = ((deadline_limit_ms - target_budget_ms).max(1.0) * 1_000_000.0) as i128;

    let mut intervals_ms: Vec<f64> = Vec::with_capacity(samples.len() - 1);
    let mut missed_deadlines: u32 = 0;
    let mut jank_events: u32 = 0;
    let mut render_to_present_sum_ms = 0.0_f64;
    let mut render_to_present_count: usize = 0;
    let mut fence_offsets_ns: Vec<i128> = Vec::with_capacity(samples.len());

    for pair in samples.windows(2) {
        let prev = &pair[0];
        let curr = &pair[1];
        if curr.actual_present_ns <= prev.actual_present_ns {
            continue;
        }
        let dt_ms = (curr.actual_present_ns - prev.actual_present_ns) as f64 / 1_000_000.0;
        if dt_ms > idle_gap_threshold_ms || dt_ms <= 0.1 {
            continue;
        }
        intervals_ms.push(dt_ms);

        // Missed deadline check: actual presentation interval exceeded target budget + tolerance.
        // Note: on Android 16 BLAST SurfaceView, column 1 (desired_present_ns) leads
        // actual_present_ns by a constant 2-3 vsync swapchain queue depth (~20-29 ms),
        // so inter-frame actual_present_ns deltas are the reliable deadline signal.
        if dt_ms > deadline_limit_ms {
            missed_deadlines += 1;
        }
        if dt_ms > target_budget_ms * 1.5 {
            jank_events += 1;
        }

        if curr.frame_ready_ns > 1_000_000
            && curr.desired_present_ns > 1_000_000
            && curr.actual_present_ns >= curr.frame_ready_ns
        {
            let rtp_ms = (curr.actual_present_ns - curr.frame_ready_ns) as f64 / 1_000_000.0;
            if rtp_ms <= idle_gap_threshold_ms {
                render_to_present_sum_ms += rtp_ms;
                render_to_present_count += 1;
            }
        }
        if curr.frame_ready_ns > 1_000_000 && curr.desired_present_ns > 1_000_000 {
            fence_offsets_ns.push(curr.frame_ready_ns as i128 - curr.desired_present_ns as i128);
        }
    }

    if intervals_ms.is_empty() {
        return FrameMetrics {
            timestamp_ms,
            source: FrameSourceKind::Unavailable,
            confidence: MetricConfidence::Unavailable,
            target_fps,
            display_refresh_hz,
            ..Default::default()
        };
    }

    // Calibrate swapchain queue depth offset from the 15th percentile of (frame_ready - desired)
    // so constant Android 16 BLAST swapchain offsets never trigger false late-fence flags.
    let late_fence_ratio = if !fence_offsets_ns.is_empty() {
        let mut sorted_off = fence_offsets_ns.clone();
        sorted_off.sort_unstable();
        let p15_idx = ((sorted_off.len() as f64 - 1.0) * 0.15).round() as usize;
        let baseline_offset = sorted_off[p15_idx.min(sorted_off.len() - 1)];
        let late_fences = fence_offsets_ns
            .iter()
            .filter(|&&off| (off - baseline_offset) > tolerance_ns)
            .count();
        late_fences as f64 / fence_offsets_ns.len() as f64
    } else {
        0.0
    };
    let avg_render_to_present_ms = if render_to_present_count > 0 {
        render_to_present_sum_ms / render_to_present_count as f64
    } else {
        0.0
    };

    let n = intervals_ms.len();
    let sum_ms: f64 = intervals_ms.iter().sum();
    let avg_ft = sum_ms / n as f64;
    let avg_fps = if avg_ft > 0.0 { 1000.0 / avg_ft } else { 0.0 };

    let variance = intervals_ms
        .iter()
        .map(|x| {
            let d = x - avg_ft;
            d * d
        })
        .sum::<f64>()
        / n as f64;

    let mut sorted = intervals_ms.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));

    let tail_n = intervals_ms.len().min(6);
    let cur_avg_ft = intervals_ms[intervals_ms.len() - tail_n..]
        .iter()
        .sum::<f64>()
        / tail_n as f64;
    let current_fps = if cur_avg_ft > 0.0 {
        1000.0 / cur_avg_ft
    } else {
        0.0
    };

    let p50 = percentile(&sorted, 0.50);
    let p95 = percentile(&sorted, 0.95);
    let p99 = percentile(&sorted, 0.99);

    // 1% low = average FPS of the slowest 1% frame intervals; same for 0.1% low.
    let low_1pct_fps = tail_low_fps(&sorted, 0.01);
    let low_0_1pct_fps = tail_low_fps(&sorted, 0.001);

    // Fast control window (latest ~28 intervals = ~233 ms at 120 Hz) for rapid controller escalation
    let fast_start = n.saturating_sub(FAST_CONTROL_WINDOW);
    let fast_slice = &intervals_ms[fast_start..];
    let fast_n = fast_slice.len();
    let fast_missed = fast_slice
        .iter()
        .filter(|&&dt| dt > deadline_limit_ms)
        .count();
    let fast_missed_deadline_ratio = if fast_n > 0 {
        fast_missed as f64 / fast_n as f64
    } else {
        0.0
    };
    let mut fast_sorted = fast_slice.to_vec();
    fast_sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let fast_p95_frame_time_ms = percentile(&fast_sorted, 0.95);
    let fast_p99_frame_time_ms = percentile(&fast_sorted, 0.99);

    let recent_len = intervals_ms.len().min(90);
    let recent_frame_times_ms = intervals_ms[intervals_ms.len() - recent_len..].to_vec();

    FrameMetrics {
        timestamp_ms,
        source,
        confidence: MetricConfidence::Measured,
        target_fps,
        display_refresh_hz,
        sample_count: n,
        current_fps,
        avg_fps,
        low_1pct_fps,
        low_0_1pct_fps,
        avg_frame_time_ms: avg_ft,
        p50_frame_time_ms: p50,
        p95_frame_time_ms: p95,
        p99_frame_time_ms: p99,
        frame_time_variance_ms2: variance,
        missed_deadlines,
        missed_deadline_ratio: missed_deadlines as f64 / n as f64,
        jank_events,
        recent_frame_times_ms,
        recent_frame_seq_end: 0,
        fast_sample_count: fast_n,
        fast_missed_deadline_ratio,
        fast_p95_frame_time_ms,
        fast_p99_frame_time_ms,
        avg_render_to_present_ms,
        late_fence_ratio,
        display_refresh_valid: false,
        static_session: false,
        stale_duration_ms: 0,
        effective_target_fps: target_fps,
        cap_locked: false,
        static_screen: false,
        observer_backend: String::new(),
        ebpf_fallback_reason: None,
        ..Default::default()
    }
}

fn percentile(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let idx = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[idx.min(sorted.len() - 1)]
}

fn tail_low_fps(sorted_asc: &[f64], fraction: f64) -> f64 {
    if sorted_asc.is_empty() {
        return 0.0;
    }
    let count = ((sorted_asc.len() as f64) * fraction).ceil() as usize;
    let take_n = count.max(1).min(sorted_asc.len());
    let start = sorted_asc.len() - take_n;
    let tail_avg_ms: f64 = sorted_asc[start..].iter().sum::<f64>() / take_n as f64;
    if tail_avg_ms > 0.0 {
        1000.0 / tail_avg_ms
    } else {
        0.0
    }
}

/// Cross-batch unified frame-gap accountant.
///
/// Tracks accepted intervals separately from excluded/idle gaps across batch boundaries without
/// silently interpolating missing events. Handles empty batches, ringbuf drop spikes, delayed
/// consumption, PID changes, scene transitions, observer restarts, and timestamp discontinuities.
#[derive(Debug, Clone, Default)]
pub struct CrossBatchGapAccountant {
    pub last_ts_ns: Option<u64>,
    pub accepted_count: u64,
    pub accepted_total_ms: f64,
    pub excluded_gap_count: u64,
    pub excluded_gap_total_ms: f64,
    pub discontinuity_count: u64,
    pub empty_batch_count: u64,
    pub dropped_cumulative: u64,
    pub dropped_interval_delta: u64,
    pub batch_incomplete: bool,
}

impl CrossBatchGapAccountant {
    pub fn on_pid_change(&mut self) {
        self.last_ts_ns = None;
    }

    pub fn on_scene_transition(&mut self) {
        self.last_ts_ns = None;
    }

    pub fn on_observer_restart(&mut self) {
        self.last_ts_ns = None;
        self.batch_incomplete = true;
    }

    /// Processes a batch of raw monotonic nanosecond timestamps and returns accepted intervals (ms)
    /// while accounting every gap above `idle_gap_threshold_ms` explicitly.
    pub fn ingest_batch(
        &mut self,
        timestamps_ns: &[u64],
        idle_gap_threshold_ms: f64,
        latest_dropped_cumulative: u64,
    ) -> Vec<f64> {
        let delta_drop = latest_dropped_cumulative.saturating_sub(self.dropped_cumulative);
        self.dropped_cumulative = latest_dropped_cumulative.max(self.dropped_cumulative);
        self.dropped_interval_delta = delta_drop;
        self.batch_incomplete = delta_drop > 0;

        if timestamps_ns.is_empty() {
            self.empty_batch_count = self.empty_batch_count.saturating_add(1);
            return Vec::new();
        }

        let max_gap = idle_gap_threshold_ms.max(1.0);
        let mut accepted = Vec::with_capacity(timestamps_ns.len());
        for &ts in timestamps_ns {
            if ts == 0 {
                continue;
            }
            if let Some(prev) = self.last_ts_ns {
                if ts < prev {
                    self.discontinuity_count = self.discontinuity_count.saturating_add(1);
                    self.last_ts_ns = Some(ts);
                    continue;
                }
                if ts == prev {
                    continue;
                }
                let dt_ms = (ts - prev) as f64 / 1_000_000.0;
                if dt_ms > 0.1 {
                    if dt_ms <= max_gap {
                        accepted.push(dt_ms);
                        self.accepted_count = self.accepted_count.saturating_add(1);
                        self.accepted_total_ms += dt_ms;
                    } else {
                        self.excluded_gap_count = self.excluded_gap_count.saturating_add(1);
                        self.excluded_gap_total_ms += dt_ms;
                    }
                }
            }
            self.last_ts_ns = Some(ts);
        }
        accepted
    }
}

/// 3-state scene classification requiring stable corroborated activity before `ActiveGameplay`.
/// Irregular `queueBuffer` intervals alone never establish `ActiveGameplay`.
#[derive(Debug, Clone)]
pub struct SceneStateTracker {
    state: crate::types::SceneState,
    active_corroborated_streak: u32,
    required_streak: u32,
}

impl Default for SceneStateTracker {
    fn default() -> Self {
        Self::new(3)
    }
}

impl SceneStateTracker {
    pub fn new(required_streak: u32) -> Self {
        Self {
            state: crate::types::SceneState::Unknown,
            active_corroborated_streak: 0,
            required_streak: required_streak.max(2),
        }
    }

    pub fn state(&self) -> crate::types::SceneState {
        self.state
    }

    pub fn reset(&mut self) {
        self.state = crate::types::SceneState::Unknown;
        self.active_corroborated_streak = 0;
    }

    pub fn update(
        &mut self,
        game_foreground: bool,
        observer_measured: bool,
        static_session: bool,
        sample_count: usize,
        has_game_thread_activity: bool,
        batch_incomplete: bool,
    ) -> crate::types::SceneState {
        use crate::types::SceneState;
        if !game_foreground || !observer_measured || batch_incomplete {
            self.active_corroborated_streak = 0;
            self.state = SceneState::Unknown;
            return self.state;
        }
        if static_session || sample_count < 8 || !has_game_thread_activity {
            self.active_corroborated_streak = 0;
            self.state = SceneState::Transitioning;
            return self.state;
        }
        self.active_corroborated_streak = self.active_corroborated_streak.saturating_add(1);
        if self.active_corroborated_streak >= self.required_streak {
            self.state = SceneState::ActiveGameplay;
        } else {
            self.state = SceneState::Transitioning;
        }
        self.state
    }
}

/// Rate limiter for SurfaceFlinger `dumpsys --latency` validation anchor queries.
/// Healthy eBPF anchor: `5_000..=10_000 ms`; on-demand verification cooldown: `>= 5_000 ms`
/// (prevents tight-loop `dumpsys` forks on observer failure).
#[derive(Debug, Clone)]
pub struct SfAnchorRateLimiter {
    pub healthy_interval_ms: u64,
    pub failure_cooldown_ms: u64,
    last_query_ms: Option<u64>,
}

impl Default for SfAnchorRateLimiter {
    fn default() -> Self {
        Self {
            healthy_interval_ms: 7_500,
            failure_cooldown_ms: 5_000,
            last_query_ms: None,
        }
    }
}

impl SfAnchorRateLimiter {
    pub fn should_query(&self, now_ms: u64, ebpf_healthy: bool) -> bool {
        let interval = if ebpf_healthy {
            self.healthy_interval_ms.clamp(5_000, 10_000)
        } else {
            self.failure_cooldown_ms.max(5_000)
        };
        match self.last_query_ms {
            None => true,
            Some(prev) => now_ms.saturating_sub(prev) >= interval,
        }
    }

    pub fn record_query(&mut self, now_ms: u64) {
        self.last_query_ms = Some(now_ms);
    }

    pub fn reset(&mut self) {
        self.last_query_ms = None;
    }
}
