import json
import math
import os

SAMPLE_DIR = r"c:\Users\jahnm\Downloads\Compressed\Fast_Charging_v1\garnet-fas\perf-lab\sample_data"
os.makedirs(SAMPLE_DIR, exist_ok=True)


def make_single_run(
    cond: str,
    label: str,
    run_idx: int,
    avg_base: float,
    low1_base: float,
    p99_base: float,
    miss_base: float,
    rss_kb: int,
    cpu_pct: float,
    mode: str,
    state: str,
):
    samples = []
    t0 = 1797078000000 + run_idx * 60000
    run_offset = (run_idx - 2) * 0.25
    for i in range(25):
        wobble = math.sin(i * 0.4 + run_idx * 0.3) * 0.45 + run_offset * 0.4
        p99 = round(p99_base + run_offset * 0.35 + max(0.0, math.cos(i * 0.5)) * 0.9, 2)
        p95 = round(p99 * 0.72, 2)
        p50 = round(8.34 + (0.2 if cond == "A_AZENITH_ONLY" else 0.05), 2)
        recent = [round(8.33 + (0.6 if j % 8 == 0 else 0.0), 2) for j in range(40)]
        samples.append({
            "timestamp_ms": t0 + i * 1000,
            "source": "offline_replay",
            "confidence": "measured",
            "device_codename": "garnet",
            "operating_mode": mode,
            "profile": "gaming",
            "controller_state": state,
            "bottleneck": "stable" if low1_base > 102 else "cpu_bound",
            "active_game": "Mobile Legends: Bang Bang (SYNTHETIC FIXTURE)",
            "target_fps": 120,
            "current_fps": round(avg_base + wobble, 2),
            "avg_fps": round(avg_base + wobble * 0.5, 2),
            "low_1pct_fps": round(low1_base + wobble, 2),
            "low_0_1pct_fps": round(low1_base - 8.5 + wobble, 2),
            "p50_ms": p50,
            "p95_ms": p95,
            "p99_ms": p99,
            "variance_ms2": round((p99 - p50) * 0.45, 2),
            "missed_deadlines": int(miss_base * 120),
            "missed_ratio": round(miss_base, 4),
            "jank_events": 1 if miss_base > 0.04 else 0,
            "recent_frame_times_ms": recent,
            "cpu_little_pct": 42.0 + (i % 5),
            "cpu_big_pct": 58.0 + (i % 7),
            "cpu_little_mhz": 1651,
            "cpu_big_mhz": 2112,
            "per_core_mhz": [1651, 1651, 1651, 1651, 2112, 2112, 1900, 1900],
            "big_active_cpus": 3 if cond in ("C_ADAPTIVE_CPU", "D_COORDINATED") else 2,
            "gpu_util_pct": 61.0 + (i % 4),
            "gpu_freq_mhz": 600,
            "cpu_temp_c": 61.0 + i * 0.08,
            "gpu_temp_c": 54.5 + i * 0.06,
            "skin_temp_c": 38.4 + i * 0.03,
            "battery_temp_c": 36.1 + i * 0.02,
            "battery_level_pct": 88,
            "battery_current_ma": -780.0,
            "thermal_throttling": False,
            "daemon_rss_kb": rss_kb,
            "daemon_cpu_pct": cpu_pct,
            "azenith_running": True,
            "azenith_profile": "balanced",
            "azenith_thermalcore": False,
            "uclamp_min": 320 if cond in ("C_ADAPTIVE_CPU", "D_COORDINATED") else 0,
            "big_min_cpus": 3 if cond in ("C_ADAPTIVE_CPU", "D_COORDINATED") else 2,
            "gpu_floor_mhz": None,
            "raw_snapshot": {},
        })
    return {
        "run_id": f"fixture_{cond.lower()}_r{run_idx + 1}",
        "condition": cond,
        "label": f"{label} Run {run_idx + 1}",
        "started_ms": t0,
        "ended_ms": t0 + 25000,
        "game_package": "com.mobile.legends",
        "azenith_profile": "balanced",
        "target_fps": 120,
        "notes": "Synthetic offline test fixture (NOT real device benchmark data)",
        "samples": samples,
    }


def make_condition_bundle(cond: str, label: str, avg_base: float, low1_base: float, p99_base: float, miss_base: float, rss_kb: int, cpu_pct: float, mode: str, state: str):
    runs = [
        make_single_run(cond, label, r, avg_base, low1_base, p99_base, miss_base, rss_kb, cpu_pct, mode, state)
        for r in range(5)
    ]
    bundle = dict(runs[0])
    bundle["runs"] = runs
    return bundle


fixtures = {
    "condition_a_azenith_only.json": make_condition_bundle("A_AZENITH_ONLY", "Condition A (Synthetic Fixture)", 114.2, 92.4, 15.8, 0.062, 0, 0.0, "azenith_only", "azenith_only"),
    "condition_b_monitoring_only.json": make_condition_bundle("B_MONITORING_ONLY", "Condition B (Synthetic Fixture)", 114.0, 92.1, 15.9, 0.064, 2820, 0.55, "monitoring_only", "observing"),
    "condition_c_adaptive_uclamp.json": make_condition_bundle("C_ADAPTIVE_CPU", "Condition C (Synthetic Fixture)", 117.6, 103.5, 11.4, 0.024, 2910, 0.68, "adaptive", "cpu_request"),
    "condition_d_coordinated.json": make_condition_bundle("D_COORDINATED", "Condition D (Synthetic Fixture)", 117.8, 104.0, 11.2, 0.022, 2940, 0.70, "adaptive", "balanced_request"),
}

for fname, payload in fixtures.items():
    with open(os.path.join(SAMPLE_DIR, fname), "w", encoding="utf-8") as f:
        json.dump(payload, f, indent=2)

perfetto_sample = {
    "note": "Synthetic Perfetto FrameTimeline test fixture",
    "frame_timeline": [
        {"token": 1001, "layer": "SurfaceView[com.mobile.legends]", "expected_start_ns": 1000000000, "expected_end_ns": 1008333333, "actual_start_ns": 1000100000, "actual_end_ns": 1007900000, "present_type": "On time", "jank_type": "None"},
        {"token": 1002, "layer": "SurfaceView[com.mobile.legends]", "expected_start_ns": 1008333333, "expected_end_ns": 1016666666, "actual_start_ns": 1008500000, "actual_end_ns": 1020200000, "present_type": "Late", "jank_type": "AppDeadlineMissed"},
        {"token": 1003, "layer": "SurfaceView[com.mobile.legends]", "expected_start_ns": 1016666666, "expected_end_ns": 1025000000, "actual_start_ns": 1016700000, "actual_end_ns": 1024800000, "present_type": "On time", "jank_type": "None"},
    ],
}
with open(os.path.join(SAMPLE_DIR, "sample_perfetto_frametimeline.json"), "w", encoding="utf-8") as f:
    json.dump(perfetto_sample, f, indent=2)
