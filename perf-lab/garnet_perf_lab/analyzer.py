from __future__ import annotations

from dataclasses import dataclass, field
from typing import Dict, List, Optional
import numpy as np
import pandas as pd

from .models import BenchmarkRunRecord, TelemetrySample


@dataclass
class RunSummary:
    run_id: str
    sample_count: int
    target_fps: int
    azenith_profile: str
    avg_fps: float
    low_1pct_fps: float
    low_0_1pct_fps: float
    p50_ms: float
    p95_ms: float
    p99_ms: float
    variance_ms2: float
    missed_deadline_pct: float
    jank_rate_per_window: float
    avg_cpu_little_pct: float
    avg_cpu_big_pct: float
    avg_cpu_little_mhz: float
    avg_cpu_big_mhz: float
    avg_big_max_mhz: float
    avg_gpu_util_pct: float
    avg_gpu_freq_mhz: float
    start_cpu_temp_c: float
    end_cpu_temp_c: float
    avg_cpu_temp_c: float
    max_cpu_temp_c: float
    start_skin_temp_c: float
    end_skin_temp_c: float
    start_battery_temp_c: float
    end_battery_temp_c: float
    avg_gpu_temp_c: float
    avg_battery_current_ma: Optional[float]
    avg_daemon_rss_kb: float
    avg_daemon_cpu_pct: float
    adaptive_active_pct: float
    uclamp_nonzero_pct: float
    big_floor_boosted_pct: float
    avg_uclamp_when_active: float
    cpu_bound_pct: float
    gpu_bound_pct: float
    combined_bound_pct: float
    thermal_limited_pct: float
    stable_pct: float
    vendor_cap_pct: float
    gpu_saturated_pct: float = 0.0
    cpu_saturated_pct: float = 0.0
    thermal_warning_pct: float = 0.0
    hw_throttled_pct: float = 0.0
    simultaneous_gpu_thermal_pct: float = 0.0
    simultaneous_cpu_thermal_pct: float = 0.0
    sample_interval_median_s: float = 0.0
    transport_type: str = "unknown"
    usb_online_pct: float = 0.0
    battery_status: str = ""
    interrupted: bool = False
    raw_interval_count: int = 0
    metrics_source: str = "rolling_window_estimate"


@dataclass
class ConditionSummary:
    condition: str
    run_count: int
    total_samples: int
    target_fps: int
    azenith_profile: str
    avg_fps: float
    low_1pct_fps: float
    low_0_1pct_fps: float
    p50_ms: float
    p95_ms: float
    p99_ms: float
    variance_ms2: float
    missed_deadline_pct: float
    jank_rate_per_window: float
    avg_cpu_little_pct: float
    avg_cpu_big_pct: float
    avg_gpu_util_pct: float
    avg_cpu_temp_c: float
    max_cpu_temp_c: float
    avg_gpu_temp_c: float
    avg_battery_current_ma: Optional[float]
    avg_daemon_rss_kb: float
    avg_daemon_cpu_pct: float
    sd_avg_fps: float = 0.0
    sd_low_1pct_fps: float = 0.0
    sd_p99_ms: float = 0.0
    avg_adaptive_active_pct: float = 0.0
    avg_gpu_freq_mhz: float = 0.0
    avg_cpu_big_mhz: float = 0.0
    avg_big_max_mhz: float = 0.0
    avg_gpu_bound_pct: float = 0.0
    avg_cpu_bound_pct: float = 0.0
    avg_combined_bound_pct: float = 0.0
    avg_thermal_limited_pct: float = 0.0
    avg_vendor_cap_pct: float = 0.0
    avg_gpu_saturated_pct: float = 0.0
    avg_cpu_saturated_pct: float = 0.0
    avg_thermal_warning_pct: float = 0.0
    avg_hw_throttled_pct: float = 0.0
    avg_simultaneous_gpu_thermal_pct: float = 0.0
    avg_sample_interval_s: float = 0.0
    transport_types: List[str] = field(default_factory=list)
    power_states: List[str] = field(default_factory=list)
    run_summaries: List[RunSummary] = field(default_factory=list)


@dataclass
class AnalysisComparison:
    baseline_condition: str
    candidate_condition: str
    verdict: str  # "IMPROVED" | "NO MEANINGFUL CHANGE" | "REGRESSED" | "INSUFFICIENT DATA"
    comparable: bool
    comparability_warnings: List[str]
    findings: List[str]
    deltas: Dict[str, float]


def samples_to_dataframe(samples: List[TelemetrySample]) -> pd.DataFrame:
    rows = []
    for s in samples:
        if s.confidence == "unavailable":
            continue
        raw = s.raw_snapshot or {}
        big_max_khz = int((raw.get("cpu") or {}).get("big_max_khz", 0))
        vendor_caps = (raw.get("thermal") or {}).get("vendor_cap_reasons") or []
        bn = str(s.bottleneck or "unknown").lower()
        st = str(s.controller_state or "idle").lower()
        is_adaptive_state = st in ("cpu_request", "gpu_request", "balanced_request", "recovery")
        rows.append(
            {
                "timestamp_ms": s.timestamp_ms,
                "avg_fps": s.avg_fps,
                "current_fps": s.current_fps,
                "low_1pct_fps": s.low_1pct_fps,
                "low_0_1pct_fps": s.low_0_1pct_fps,
                "p50_ms": s.p50_ms,
                "p95_ms": s.p95_ms,
                "p99_ms": s.p99_ms,
                "variance_ms2": s.variance_ms2,
                "missed_ratio": s.missed_ratio,
                "jank_events": s.jank_events,
                "cpu_little_pct": s.cpu_little_pct,
                "cpu_big_pct": s.cpu_big_pct,
                "cpu_little_mhz": float(s.cpu_little_mhz),
                "cpu_big_mhz": float(s.cpu_big_mhz),
                "big_max_mhz": (big_max_khz / 1000.0) if big_max_khz > 0 else 2400.0,
                "gpu_util_pct": s.gpu_util_pct,
                "gpu_freq_mhz": float(s.gpu_freq_mhz),
                "cpu_temp_c": s.cpu_temp_c,
                "gpu_temp_c": s.gpu_temp_c,
                "skin_temp_c": s.skin_temp_c,
                "battery_temp_c": s.battery_temp_c,
                "battery_current_ma": s.battery_current_ma if s.battery_current_ma is not None else np.nan,
                "daemon_rss_kb": s.daemon_rss_kb,
                "daemon_cpu_pct": s.daemon_cpu_pct,
                "uclamp_min": float(s.uclamp_min),
                "big_floor_boosted": 1.0 if s.big_min_cpus > 2 else 0.0,
                "adaptive_active": 1.0 if (is_adaptive_state or s.uclamp_min > 0 or s.big_min_cpus > 2) else 0.0,
                "is_cpu_bound": 1.0 if bn == "cpu_bound" else 0.0,
                "is_gpu_bound": 1.0 if bn == "gpu_bound" else 0.0,
                "is_combined": 1.0 if bn == "combined_cpu_gpu" else 0.0,
                "is_thermal_limited": 1.0 if (bn == "thermal_limited" or st == "thermal_limited" or s.thermal_throttling) else 0.0,
                "is_stable": 1.0 if bn == "stable" else 0.0,
                "vendor_capped": 1.0 if (len(vendor_caps) > 0 or (0 < big_max_khz < 2400000)) else 0.0,
                "gpu_saturated": 1.0 if (s.gpu_saturated or s.gpu_util_pct >= 76.0) else 0.0,
                "cpu_saturated": 1.0 if (s.cpu_saturated or s.cpu_big_pct >= 72.0) else 0.0,
                "thermal_warning": 1.0 if (s.thermal_warning or s.cpu_temp_c >= 78.0 or s.gpu_temp_c >= 74.0 or s.skin_temp_c >= 46.5 or s.battery_temp_c >= 44.5) else 0.0,
                "hw_throttled": 1.0 if (s.hw_thermal_throttled or s.thermal_throttling or len(vendor_caps) > 0 or (0 < big_max_khz < 2400000)) else 0.0,
                "usb_online": 1.0 if s.usb_online is True else 0.0,
            }
        )
    return pd.DataFrame(rows)


def _compute_runwide_frame_stats(
    intervals_ms: List[float],
    target_fps: int,
    missed_tolerance_pct: float = 12.0,
) -> Optional[Dict[str, float]]:
    valid = [float(x) for x in intervals_ms if 0.1 < float(x) <= 250.0]
    if len(valid) < 2:
        return None
    arr = np.array(valid, dtype=float)
    srt = np.sort(arr)
    n = len(srt)
    avg_ft = float(np.mean(arr))
    avg_fps = 1000.0 / avg_ft if avg_ft > 0.0 else 0.0
    variance = float(np.mean((arr - avg_ft) ** 2))

    def _pct(p: float) -> float:
        idx = min(n - 1, int(round((n - 1) * p)))
        return float(srt[idx])

    n1 = max(1, min(n, int(np.ceil(n * 0.01))))
    n01 = max(1, min(n, int(np.ceil(n * 0.001))))
    low1 = 1000.0 / float(np.mean(srt[-n1:]))
    low01 = 1000.0 / float(np.mean(srt[-n01:]))

    budget = 1000.0 / max(1, target_fps)
    deadline_limit = budget * (1.0 + missed_tolerance_pct / 100.0)
    missed_pct = float(np.mean(arr > deadline_limit) * 100.0)
    jank_total = float(np.sum(arr > budget * 1.5))
    return {
        "raw_interval_count": float(n),
        "avg_fps": avg_fps,
        "low_1pct_fps": low1,
        "low_0_1pct_fps": low01,
        "p50_ms": _pct(0.50),
        "p95_ms": _pct(0.95),
        "p99_ms": _pct(0.99),
        "variance_ms2": variance,
        "missed_deadline_pct": missed_pct,
        "jank_rate_per_window": jank_total / max(1.0, n / 120.0),
    }


def _collect_deduplicated_intervals(run: BenchmarkRunRecord) -> List[float]:
    if run.raw_frame_intervals_ms:
        return [float(x) for x in run.raw_frame_intervals_ms if 0.1 < float(x) <= 250.0]

    pooled: List[float] = []
    has_seq = any(s.recent_frame_seq_end > 0 for s in run.samples)
    if has_seq:
        last_seq = 0
        for s in run.samples:
            if s.recent_frame_seq_end > last_seq and s.recent_frame_times_ms:
                delta = s.recent_frame_seq_end - last_seq
                take = min(len(s.recent_frame_times_ms), delta)
                if take > 0:
                    pooled.extend(s.recent_frame_times_ms[-take:])
                last_seq = s.recent_frame_seq_end
            elif s.new_frame_intervals_ms:
                pooled.extend(s.new_frame_intervals_ms)
        return [float(x) for x in pooled if 0.1 < float(x) <= 250.0]

    for s in run.samples:
        if s.new_frame_intervals_ms:
            pooled.extend(s.new_frame_intervals_ms)
    return [float(x) for x in pooled if 0.1 < float(x) <= 250.0]


def summarize_run(run: BenchmarkRunRecord) -> Optional[RunSummary]:
    """Reduces one independent gameplay run to a single experimental unit (RunSummary)."""
    df = samples_to_dataframe(run.samples)
    if df.empty:
        return None
    pooled_intervals = _collect_deduplicated_intervals(run)
    runwide = _compute_runwide_frame_stats(pooled_intervals, run.target_fps)
    batt_mean = float(df["battery_current_ma"].mean()) if df["battery_current_ma"].notna().any() else None
    u_active = df.loc[df["uclamp_min"] > 0, "uclamp_min"]
    ts_vals = df["timestamp_ms"].to_numpy(dtype=float)
    interval_med_s = 0.0
    if len(ts_vals) >= 2:
        diffs = np.diff(ts_vals) / 1000.0
        pos = diffs[diffs > 0]
        if len(pos) > 0:
            interval_med_s = float(np.median(pos))
    transports = [s.transport_type for s in run.samples if s.transport_type and s.transport_type != "unknown"]
    run_transport = run.transport_type if run.transport_type != "unknown" else (transports[-1] if transports else "unknown")
    batt_statuses = [s.battery_status for s in run.samples if s.battery_status]
    run_batt_status = batt_statuses[-1] if batt_statuses else (run.power_condition or "Unknown")
    sim_gpu_therm = float(((df["gpu_saturated"] > 0.5) & (df["thermal_warning"] > 0.5)).mean() * 100.0)
    sim_cpu_therm = float(((df["cpu_saturated"] > 0.5) & (df["thermal_warning"] > 0.5)).mean() * 100.0)
    return RunSummary(
        run_id=run.run_id,
        sample_count=len(df),
        target_fps=run.target_fps,
        azenith_profile=run.azenith_profile,
        avg_fps=runwide["avg_fps"] if runwide else float(df["avg_fps"].mean()),
        low_1pct_fps=runwide["low_1pct_fps"] if runwide else float(df["low_1pct_fps"].mean()),
        low_0_1pct_fps=runwide["low_0_1pct_fps"] if runwide else float(df["low_0_1pct_fps"].mean()),
        p50_ms=runwide["p50_ms"] if runwide else float(df["p50_ms"].mean()),
        p95_ms=runwide["p95_ms"] if runwide else float(df["p95_ms"].mean()),
        p99_ms=runwide["p99_ms"] if runwide else float(df["p99_ms"].mean()),
        variance_ms2=runwide["variance_ms2"] if runwide else float(df["variance_ms2"].mean()),
        missed_deadline_pct=runwide["missed_deadline_pct"] if runwide else float(df["missed_ratio"].mean() * 100.0),
        jank_rate_per_window=runwide["jank_rate_per_window"] if runwide else float(df["jank_events"].mean()),
        avg_cpu_little_pct=float(df["cpu_little_pct"].mean()),
        avg_cpu_big_pct=float(df["cpu_big_pct"].mean()),
        avg_cpu_little_mhz=float(df["cpu_little_mhz"].mean()),
        avg_cpu_big_mhz=float(df["cpu_big_mhz"].mean()),
        avg_big_max_mhz=float(df["big_max_mhz"].mean()),
        avg_gpu_util_pct=float(df["gpu_util_pct"].mean()),
        avg_gpu_freq_mhz=float(df["gpu_freq_mhz"].mean()),
        start_cpu_temp_c=float(df["cpu_temp_c"].iloc[0]),
        end_cpu_temp_c=float(df["cpu_temp_c"].iloc[-1]),
        avg_cpu_temp_c=float(df["cpu_temp_c"].mean()),
        max_cpu_temp_c=float(df["cpu_temp_c"].max()),
        start_skin_temp_c=float(df["skin_temp_c"].iloc[0]),
        end_skin_temp_c=float(df["skin_temp_c"].iloc[-1]),
        start_battery_temp_c=float(df["battery_temp_c"].iloc[0]),
        end_battery_temp_c=float(df["battery_temp_c"].iloc[-1]),
        avg_gpu_temp_c=float(df["gpu_temp_c"].mean()),
        avg_battery_current_ma=batt_mean,
        avg_daemon_rss_kb=float(df["daemon_rss_kb"].mean()),
        avg_daemon_cpu_pct=float(df["daemon_cpu_pct"].mean()),
        adaptive_active_pct=float(df["adaptive_active"].mean() * 100.0),
        uclamp_nonzero_pct=float((df["uclamp_min"] > 0).mean() * 100.0),
        big_floor_boosted_pct=float(df["big_floor_boosted"].mean() * 100.0),
        avg_uclamp_when_active=float(u_active.mean()) if not u_active.empty else 0.0,
        cpu_bound_pct=float(df["is_cpu_bound"].mean() * 100.0),
        gpu_bound_pct=float(df["is_gpu_bound"].mean() * 100.0),
        combined_bound_pct=float(df["is_combined"].mean() * 100.0),
        thermal_limited_pct=float(df["is_thermal_limited"].mean() * 100.0),
        stable_pct=float(df["is_stable"].mean() * 100.0),
        vendor_cap_pct=float(df["vendor_capped"].mean() * 100.0),
        gpu_saturated_pct=float(df["gpu_saturated"].mean() * 100.0),
        cpu_saturated_pct=float(df["cpu_saturated"].mean() * 100.0),
        thermal_warning_pct=float(df["thermal_warning"].mean() * 100.0),
        hw_throttled_pct=float(df["hw_throttled"].mean() * 100.0),
        simultaneous_gpu_thermal_pct=sim_gpu_therm,
        simultaneous_cpu_thermal_pct=sim_cpu_therm,
        sample_interval_median_s=interval_med_s,
        transport_type=run_transport,
        usb_online_pct=float(df["usb_online"].mean() * 100.0),
        battery_status=run_batt_status,
        interrupted=bool(run.interrupted),
        raw_interval_count=int(runwide["raw_interval_count"]) if runwide else 0,
        metrics_source="pooled_intervals" if runwide else "rolling_window_estimate",
    )


def summarize_condition(condition: str, runs: List[BenchmarkRunRecord]) -> Optional[ConditionSummary]:
    if not runs:
        return None
    run_sums = [rs for rs in (summarize_run(r) for r in runs) if rs is not None]
    if not run_sums:
        return None

    def _mean(vals: List[float]) -> float:
        return float(np.mean(vals))

    def _sd(vals: List[float]) -> float:
        return float(np.std(vals, ddof=1)) if len(vals) >= 2 else 0.0

    batt_vals = [r.avg_battery_current_ma for r in run_sums if r.avg_battery_current_ma is not None]
    batt_mean = float(np.mean(batt_vals)) if batt_vals else None

    avg_fps_v = [r.avg_fps for r in run_sums]
    low1_v = [r.low_1pct_fps for r in run_sums]
    p99_v = [r.p99_ms for r in run_sums]

    return ConditionSummary(
        condition=condition,
        run_count=len(run_sums),
        total_samples=sum(r.sample_count for r in run_sums),
        target_fps=run_sums[0].target_fps,
        azenith_profile=run_sums[0].azenith_profile,
        avg_fps=_mean(avg_fps_v),
        low_1pct_fps=_mean(low1_v),
        low_0_1pct_fps=_mean([r.low_0_1pct_fps for r in run_sums]),
        p50_ms=_mean([r.p50_ms for r in run_sums]),
        p95_ms=_mean([r.p95_ms for r in run_sums]),
        p99_ms=_mean(p99_v),
        variance_ms2=_mean([r.variance_ms2 for r in run_sums]),
        missed_deadline_pct=_mean([r.missed_deadline_pct for r in run_sums]),
        jank_rate_per_window=_mean([r.jank_rate_per_window for r in run_sums]),
        avg_cpu_little_pct=_mean([r.avg_cpu_little_pct for r in run_sums]),
        avg_cpu_big_pct=_mean([r.avg_cpu_big_pct for r in run_sums]),
        avg_gpu_util_pct=_mean([r.avg_gpu_util_pct for r in run_sums]),
        avg_cpu_temp_c=_mean([r.avg_cpu_temp_c for r in run_sums]),
        max_cpu_temp_c=float(np.max([r.max_cpu_temp_c for r in run_sums])),
        avg_gpu_temp_c=_mean([r.avg_gpu_temp_c for r in run_sums]),
        avg_battery_current_ma=batt_mean,
        avg_daemon_rss_kb=_mean([r.avg_daemon_rss_kb for r in run_sums]),
        avg_daemon_cpu_pct=_mean([r.avg_daemon_cpu_pct for r in run_sums]),
        sd_avg_fps=_sd(avg_fps_v),
        sd_low_1pct_fps=_sd(low1_v),
        sd_p99_ms=_sd(p99_v),
        avg_adaptive_active_pct=_mean([r.adaptive_active_pct for r in run_sums]),
        avg_gpu_freq_mhz=_mean([r.avg_gpu_freq_mhz for r in run_sums]),
        avg_cpu_big_mhz=_mean([r.avg_cpu_big_mhz for r in run_sums]),
        avg_big_max_mhz=_mean([r.avg_big_max_mhz for r in run_sums]),
        avg_gpu_bound_pct=_mean([r.gpu_bound_pct for r in run_sums]),
        avg_cpu_bound_pct=_mean([r.cpu_bound_pct for r in run_sums]),
        avg_combined_bound_pct=_mean([r.combined_bound_pct for r in run_sums]),
        avg_thermal_limited_pct=_mean([r.thermal_limited_pct for r in run_sums]),
        avg_vendor_cap_pct=_mean([r.vendor_cap_pct for r in run_sums]),
        avg_gpu_saturated_pct=_mean([r.gpu_saturated_pct for r in run_sums]),
        avg_cpu_saturated_pct=_mean([r.cpu_saturated_pct for r in run_sums]),
        avg_thermal_warning_pct=_mean([r.thermal_warning_pct for r in run_sums]),
        avg_hw_throttled_pct=_mean([r.hw_throttled_pct for r in run_sums]),
        avg_simultaneous_gpu_thermal_pct=_mean([r.simultaneous_gpu_thermal_pct for r in run_sums]),
        avg_sample_interval_s=_mean([r.sample_interval_median_s for r in run_sums]),
        transport_types=sorted({r.transport_type for r in run_sums if r.transport_type and r.transport_type != "unknown"}),
        power_states=sorted({r.battery_status for r in run_sums if r.battery_status}),
        run_summaries=run_sums,
    )


def compare_conditions(
    baseline_runs: List[BenchmarkRunRecord],
    candidate_runs: List[BenchmarkRunRecord],
    baseline_name: str,
    candidate_name: str,
) -> AnalysisComparison:
    base_sum = summarize_condition(baseline_name, baseline_runs)
    cand_sum = summarize_condition(candidate_name, candidate_runs)

    if base_sum is None or cand_sum is None or base_sum.run_count < 2 or cand_sum.run_count < 2:
        return AnalysisComparison(
            baseline_condition=baseline_name,
            candidate_condition=candidate_name,
            verdict="INSUFFICIENT DATA",
            comparable=False,
            comparability_warnings=[
                "Need >= 2 independent runs per condition (5 recommended); frames within a single run are correlated."
            ],
            findings=[
                "Repeated independent gameplay runs are used as the experimental units before computing inferential comparisons."
            ],
            deltas={},
        )

    warnings: List[str] = []
    min_runs = min(base_sum.run_count, cand_sum.run_count)
    if min_runs == 2:
        warnings.append(
            "Preliminary stress test notice: N=2 independent runs per condition are suitable for a 30-minute stress test, not a definitive statistical conclusion."
        )
    elif min_runs < 5:
        warnings.append(
            f"Fewer than 5 independent runs per condition (N_base={base_sum.run_count}, N_cand={cand_sum.run_count}); statistical power is limited."
        )
    if base_sum.target_fps != cand_sum.target_fps:
        warnings.append(f"Target FPS mismatch ({base_sum.target_fps} vs {cand_sum.target_fps} Hz).")
    if base_sum.azenith_profile != cand_sum.azenith_profile:
        warnings.append(f"AZenith profile mismatch ({base_sum.azenith_profile} vs {cand_sum.azenith_profile}).")
    if abs(base_sum.avg_cpu_temp_c - cand_sum.avg_cpu_temp_c) >= 6.0:
        warnings.append(
            f"Large thermal regime difference ({base_sum.avg_cpu_temp_c:.1f}C vs {cand_sum.avg_cpu_temp_c:.1f}C); thermal throttling may confound comparison."
        )
    if (
        base_sum.transport_types
        and cand_sum.transport_types
        and set(base_sum.transport_types) != set(cand_sum.transport_types)
    ):
        warnings.append(
            f"Transport mismatch across conditions ({base_sum.transport_types} vs {cand_sum.transport_types}); power/charging/latency may differ."
        )
    if (
        base_sum.power_states
        and cand_sum.power_states
        and set(base_sum.power_states) != set(cand_sum.power_states)
    ):
        warnings.append(
            f"Battery/charging state mismatch ({base_sum.power_states} vs {cand_sum.power_states}); do not compare plugged-in runs directly against unplugged runs."
        )
    if base_sum.total_samples > 0 and abs(cand_sum.total_samples - base_sum.total_samples) / base_sum.total_samples > 0.15:
        warnings.append(
            f"Sampling coverage asymmetry ({base_sum.total_samples} vs {cand_sum.total_samples} windows; interval {base_sum.avg_sample_interval_s:.2f}s vs {cand_sum.avg_sample_interval_s:.2f}s)."
        )
    if any(r.interrupted for r in base_sum.run_summaries + cand_sum.run_summaries):
        warnings.append("Interrupted run(s) included; interrupted runs must be repeated after USB reconnection.")

    base_p99 = np.array([r.p99_ms for r in base_sum.run_summaries], dtype=float)
    cand_p99 = np.array([r.p99_ms for r in cand_sum.run_summaries], dtype=float)
    base_low1 = np.array([r.low_1pct_fps for r in base_sum.run_summaries], dtype=float)
    cand_low1 = np.array([r.low_1pct_fps for r in cand_sum.run_summaries], dtype=float)

    d_avg_fps = cand_sum.avg_fps - base_sum.avg_fps
    d_low1 = cand_sum.low_1pct_fps - base_sum.low_1pct_fps
    d_p99 = cand_sum.p99_ms - base_sum.p99_ms
    d_p95 = cand_sum.p95_ms - base_sum.p95_ms
    d_miss = cand_sum.missed_deadline_pct - base_sum.missed_deadline_pct
    d_temp = cand_sum.avg_cpu_temp_c - base_sum.avg_cpu_temp_c
    d_gpu = cand_sum.avg_gpu_util_pct - base_sum.avg_gpu_util_pct

    # Run-level Welch t-test across independent run means (n = number of runs, never frame windows)
    p99_t = _welch_t(base_p99, cand_p99)
    low1_t = _welch_t(base_low1, cand_low1)

    findings: List[str] = []

    if d_p99 <= -0.8 and abs(p99_t) >= 2.0:
        findings.append(
            f"FAS reduced run-mean P99 frame time by {-d_p99:.2f} ms "
            f"({base_sum.p99_ms:.2f}+/-{base_sum.sd_p99_ms:.2f} -> {cand_sum.p99_ms:.2f}+/-{cand_sum.sd_p99_ms:.2f} ms, run-level |t|={abs(p99_t):.2f})."
        )
    elif d_p99 >= 0.8 and abs(p99_t) >= 2.0:
        findings.append(
            f"Run-mean P99 frame time regressed by +{d_p99:.2f} ms "
            f"({base_sum.p99_ms:.2f} -> {cand_sum.p99_ms:.2f} ms, run-level |t|={abs(p99_t):.2f})."
        )

    if d_low1 >= 2.0 and abs(low1_t) >= 2.0:
        findings.append(
            f"FAS improved run-mean 1% low FPS by +{d_low1:.1f} FPS "
            f"({base_sum.low_1pct_fps:.1f}+/-{base_sum.sd_low_1pct_fps:.1f} -> {cand_sum.low_1pct_fps:.1f}+/-{cand_sum.sd_low_1pct_fps:.1f} FPS, run-level |t|={abs(low1_t):.2f})."
        )
    elif d_low1 <= -2.0 and abs(low1_t) >= 2.0:
        findings.append(
            f"Run-mean 1% low FPS regressed by {d_low1:.1f} FPS "
            f"({base_sum.low_1pct_fps:.1f} -> {cand_sum.low_1pct_fps:.1f} FPS, run-level |t|={abs(low1_t):.2f})."
        )

    if cand_sum.avg_daemon_cpu_pct >= 2.5 or (candidate_name.startswith("B") and d_low1 <= -1.5):
        findings.append(
            f"Monitoring introduced measurable overhead (daemon CPU {cand_sum.avg_daemon_cpu_pct:.2f}%, RSS {cand_sum.avg_daemon_rss_kb:.0f} KB)."
        )
    elif cand_sum.avg_daemon_rss_kb > 0:
        findings.append(
            f"Daemon overhead remained low ({cand_sum.avg_daemon_cpu_pct:.2f}% CPU, {cand_sum.avg_daemon_rss_kb:.0f} KB RSS)."
        )
    if any(r.metrics_source == "rolling_window_estimate" for r in base_sum.run_summaries + cand_sum.run_summaries):
        findings.append(
            "Legacy session format without raw interval stream: 1% low/P99 values are rolling-window estimates."
        )

    if candidate_name.startswith(("C", "D")):
        if cand_sum.avg_adaptive_active_pct <= 0.0:
            findings.append(
                "Adaptive controller never engaged (0.0% activation): the stress test did not sufficiently challenge the controller."
            )
        else:
            findings.append(
                f"Adaptive controller engaged on {cand_sum.avg_adaptive_active_pct:.1f}% of windows "
                f"(CPU-bound {cand_sum.avg_cpu_bound_pct:.1f}%, GPU-bound {cand_sum.avg_gpu_bound_pct:.1f}%, "
                f"Combined {cand_sum.avg_combined_bound_pct:.1f}%, Thermal {cand_sum.avg_thermal_limited_pct:.1f}%)."
            )

    if cand_sum.avg_simultaneous_gpu_thermal_pct >= 25.0:
        findings.append(
            f"Simultaneous GPU saturation + thermal warning observed on {cand_sum.avg_simultaneous_gpu_thermal_pct:.1f}% of windows "
            f"(GPU sat {cand_sum.avg_gpu_saturated_pct:.1f}%, Thermal warn {cand_sum.avg_thermal_warning_pct:.1f}%, HW throttled {cand_sum.avg_hw_throttled_pct:.1f}%)."
        )

    if cand_sum.avg_gpu_bound_pct >= 50.0 and d_avg_fps < -1.0:
        findings.append(
            f"GPU-bound saturation dominated ({cand_sum.avg_gpu_bound_pct:.1f}% GPU-bound, {cand_sum.avg_gpu_util_pct:.1f}% util @ {cand_sum.avg_gpu_freq_mhz:.0f} MHz); "
            "FPS drops under GPU saturation are hardware GPU limits rather than CPU controller failure."
        )
    elif d_gpu >= 6.0 and d_p99 >= -0.3 and d_low1 <= 1.0:
        findings.append("GPU utilization increased without improving frame pacing.")

    if cand_sum.max_cpu_temp_c >= 78.0 and (d_low1 < 0 or d_p99 > 0.5):
        findings.append(f"Thermal limit region (peak {cand_sum.max_cpu_temp_c:.1f}C) coincided with performance regression.")

    tail_improved = (d_low1 >= 2.0 and abs(low1_t) >= 2.0) or (d_p99 <= -0.8 and abs(p99_t) >= 2.0)
    tail_regressed = (d_low1 <= -2.0 and abs(low1_t) >= 2.0) or (d_p99 >= 0.8 and abs(p99_t) >= 2.0)

    if tail_regressed and not tail_improved:
        verdict = "REGRESSED"
    elif tail_improved and not tail_regressed and abs(base_sum.avg_cpu_temp_c - cand_sum.avg_cpu_temp_c) < 6.0:
        verdict = "IMPROVED"
    elif tail_improved and tail_regressed:
        verdict = "NO MEANINGFUL CHANGE"
        findings.append("Mixed trade-off between 1% low and P99 across independent runs.")
    else:
        verdict = "NO MEANINGFUL CHANGE"
        if not findings:
            findings.append("No statistically convincing run-level difference detected across 1% lows or P99.")

    hard_comparability_issues = [
        w
        for w in warnings
        if not w.startswith("Preliminary stress test notice:") and not w.startswith("Fewer than 5 independent runs")
    ]
    return AnalysisComparison(
        baseline_condition=baseline_name,
        candidate_condition=candidate_name,
        verdict=verdict,
        comparable=len(hard_comparability_issues) == 0,
        comparability_warnings=warnings,
        findings=findings,
        deltas={
            "avg_fps_delta": d_avg_fps,
            "low_1pct_delta": d_low1,
            "p95_ms_delta": d_p95,
            "p99_ms_delta": d_p99,
            "missed_pct_delta": d_miss,
            "cpu_temp_c_delta": d_temp,
            "run_level_low1_t": low1_t,
            "run_level_p99_t": p99_t,
        },
    )


def _welch_t(a: np.ndarray, b: np.ndarray) -> float:
    if len(a) < 2 or len(b) < 2:
        return 0.0
    va = float(np.var(a, ddof=1))
    vb = float(np.var(b, ddof=1))
    denom = np.sqrt(va / len(a) + vb / len(b))
    if denom <= 1e-9:
        return 0.0
    return float((np.mean(b) - np.mean(a)) / denom)
