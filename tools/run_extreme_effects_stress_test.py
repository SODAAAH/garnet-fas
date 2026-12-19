from __future__ import annotations

import argparse
from datetime import datetime
import json
import os
import random
import subprocess
import sys
import time
from typing import Any, Dict, List

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
sys.path.insert(0, os.path.join(ROOT, "perf-lab"))

from garnet_perf_lab.adb_bridge import AdbDeviceManager
from garnet_perf_lab.analyzer import compare_conditions, summarize_condition, summarize_run
from garnet_perf_lab.ipc_client import DaemonIpcError, GarnetDaemonClient
from garnet_perf_lab.models import BenchmarkRunRecord, TelemetrySample
from garnet_perf_lab.report_generator import (
    export_comparison_html,
    export_run_csv,
    export_run_json,
)

HARD_LIMIT_S = 1800.0  # Strict 30-minute total execution ceiling
RESTORE_RESERVE_S = 45.0

CONDITIONS: Dict[str, tuple[str, str, str]] = {
    "A_AZENITH_BALANCED": (
        "disabled",
        "gaming",
        "EXTREME EFFECTS STRESS TEST: AZenith Balanced alone (garnet-fasd disabled; read-only ADB telemetry)",
    ),
    "B_BALANCED_MONITORING": (
        "monitoring_only",
        "gaming",
        "EXTREME EFFECTS STRESS TEST: AZenith Balanced + FAS monitoring_only",
    ),
    "C_ADAPTIVE_GAMING": (
        "adaptive",
        "gaming",
        "EXTREME EFFECTS STRESS TEST: AZenith Balanced + FAS Adaptive Gaming (uclamp + core_ctl; GPU writes disabled)",
    ),
    "D_ADAPTIVE_COMPETITIVE": (
        "adaptive",
        "competitive",
        "EXTREME EFFECTS STRESS TEST: AZenith Balanced + FAS Adaptive Competitive (uclamp + core_ctl; GPU writes disabled)",
    ),
}


def adb_su(adb_path: str, serial: str, script: str) -> str:
    res = subprocess.run(
        [adb_path, "-s", serial, "shell", "-T"],
        input=f"su -c '\n{script}\n'\n",
        capture_output=True,
        text=True,
        timeout=20,
    )
    if res.returncode != 0:
        raise RuntimeError(f"adb shell su failed: {res.stderr.strip()}")
    return res.stdout.strip()


def snapshot_hardware_interfaces(adb_path: str, serial: str) -> Dict[str, str]:
    raw = adb_su(
        adb_path,
        serial,
        "\n".join(
            [
                "echo uclamp_min=$(cat /dev/cpuctl/top-app/cpu.uclamp.min 2>/dev/null)",
                "echo uclamp_lat=$(cat /dev/cpuctl/top-app/cpu.uclamp.latency_sensitive 2>/dev/null)",
                "echo core_ctl_min=$(cat /sys/devices/system/cpu/cpu4/core_ctl/min_cpus 2>/dev/null)",
                "echo kgsl_min_freq=$(cat /sys/class/kgsl/kgsl-3d0/devfreq/min_freq 2>/dev/null)",
                "echo backup_exists=$([ -f /data/adb/garnet-fas/run/overrides_backup.json ] && echo YES || echo NO)",
            ]
        ),
    )
    out: Dict[str, str] = {}
    for line in raw.splitlines():
        if "=" in line:
            k, v = line.split("=", 1)
            out[k.strip()] = v.strip()
    return out


def rpc(token: str, payload: dict) -> dict:
    c = GarnetDaemonClient("127.0.0.1", 47621, timeout_sec=4.0)
    c.connect(token)
    try:
        return c.request(payload)
    finally:
        c.close()


def configure_condition(token: str, op_mode: str, profile: str) -> None:
    cfg = rpc(token, {"cmd": "get_config"})["config"]
    if cfg.get("hardware", {}).get("allow_gpu_min_freq", False):
        raise RuntimeError("Safety abort: allow_gpu_min_freq MUST remain false for AZenith coexistence.")
    games = rpc(token, {"cmd": "get_games"})["games"]
    for g in games:
        if g["package"] == "com.mobile.legends":
            g2 = dict(g)
            g2["monitoring_only"] = op_mode == "monitoring_only"
            g2["profile"] = profile
            g2["target_fps"] = 120
            rpc(token, {"cmd": "upsert_game", "game": g2})
    rpc(token, {"cmd": "set_profile", "profile": profile})
    rpc(token, {"cmd": "set_operating_mode", "mode": op_mode})


def build_counterbalanced_schedule(seed: int | None = None) -> List[tuple[str, int]]:
    """
    Round 1 uses a randomized permutation of [A, B, C, D]; Round 2 uses its exact mirror reverse.
    Every condition therefore has identical mean order position (4.5), cancelling thermal drift bias.
    """
    rng = random.Random(seed) if seed is not None else random.SystemRandom()
    round1 = list(CONDITIONS.keys())
    rng.shuffle(round1)
    round2 = list(reversed(round1))
    schedule: List[tuple[str, int]] = [(c, 1) for c in round1] + [(c, 2) for c in round2]
    return schedule


def collect_ipc_run(
    token: str,
    condition: str,
    run_idx: int,
    duration_s: int,
    notes: str,
    hard_deadline: float,
) -> BenchmarkRunRecord:
    c = GarnetDaemonClient("127.0.0.1", 47621, timeout_sec=4.0)
    c.connect(token)
    started_ms = int(time.time() * 1000)
    samples: List[TelemetrySample] = []
    raw_intervals: List[float] = []
    last_seq = 0
    az_profile = "unknown"
    run_end = min(time.monotonic() + duration_s, hard_deadline - RESTORE_RESERVE_S)
    try:
        while time.monotonic() < run_end:
            try:
                snap = c.get_snapshot()
            except DaemonIpcError:
                c.close()
                c = GarnetDaemonClient("127.0.0.1", 47621, timeout_sec=4.0)
                c.connect(token)
                snap = c.get_snapshot()
            sample = TelemetrySample.from_daemon_snapshot(snap)
            az_profile = sample.azenith_profile
            if sample.confidence == "measured":
                samples.append(sample)
                if sample.recent_frame_seq_end > last_seq and sample.recent_frame_times_ms:
                    take = min(len(sample.recent_frame_times_ms), sample.recent_frame_seq_end - last_seq)
                    if take > 0:
                        raw_intervals.extend(sample.recent_frame_times_ms[-take:])
                    last_seq = sample.recent_frame_seq_end
            time.sleep(0.75)
    finally:
        c.close()
    ended_ms = int(time.time() * 1000)
    return BenchmarkRunRecord(
        run_id=f"extreme_{condition}_r{run_idx}_{started_ms}",
        condition=condition,
        label=f"{condition} Run {run_idx}",
        started_ms=started_ms,
        ended_ms=ended_ms,
        game_package="com.mobile.legends",
        azenith_profile=az_profile,
        target_fps=120,
        notes=notes,
        samples=samples,
        raw_frame_intervals_ms=raw_intervals,
    )


def collect_adb_readonly_run(
    adb_mgr: AdbDeviceManager,
    serial: str,
    condition: str,
    run_idx: int,
    duration_s: int,
    notes: str,
    hard_deadline: float,
) -> BenchmarkRunRecord:
    adb_mgr.reset_observer_state()
    started_ms = int(time.time() * 1000)
    samples: List[TelemetrySample] = []
    raw_intervals: List[float] = []
    az_profile = "unknown"
    _ = adb_mgr.collect_readonly_baseline_sample(serial, "com.mobile.legends", 120, sensitivity=0.70)
    time.sleep(0.75)
    run_end = min(time.monotonic() + duration_s, hard_deadline - RESTORE_RESERVE_S)
    while time.monotonic() < run_end:
        sample = adb_mgr.collect_readonly_baseline_sample(serial, "com.mobile.legends", 120, sensitivity=0.70)
        az_profile = sample.azenith_profile
        if sample.confidence == "measured":
            samples.append(sample)
            if sample.new_frame_intervals_ms:
                raw_intervals.extend(sample.new_frame_intervals_ms)
        time.sleep(0.75)
    ended_ms = int(time.time() * 1000)
    return BenchmarkRunRecord(
        run_id=f"extreme_{condition}_r{run_idx}_{started_ms}",
        condition=condition,
        label=f"{condition} Run {run_idx}",
        started_ms=started_ms,
        ended_ms=ended_ms,
        game_package="com.mobile.legends",
        azenith_profile=az_profile,
        target_fps=120,
        notes=notes,
        samples=samples,
        raw_frame_intervals_ms=raw_intervals,
    )


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Garnet FAS EXTREME EFFECTS STRESS TEST (Strict 30-Minute A/B/C/D Protocol)"
    )
    parser.add_argument("--serial", default=None, help="Optional explicit ADB device serial (defaults to USB-first POCO X6 5G)")
    parser.add_argument("--allow-wireless", action="store_true", help="Allow optional Wireless ADB fallback if USB is unavailable")
    parser.add_argument("--duration", type=int, default=150, help="Seconds per run (strictly 150s default)")
    parser.add_argument("--cooldown", type=int, default=50, help="Cooldown seconds between runs (~7m total across 7 gaps)")
    parser.add_argument("--seed", type=int, default=None, help="Optional RNG seed for Round 1 ordering")
    parser.add_argument("--expected-azenith-profile", default="balanced", help="Required AZenith baseline (default balanced)")
    parser.add_argument("--out-dir", default=os.path.join(ROOT, "benchmarks", "extreme_effects"), help="Output directory")
    parser.add_argument("--dry-run", action="store_true", help="Print counterbalanced schedule & time budget without running")
    args = parser.parse_args()

    schedule = build_counterbalanced_schedule(args.seed)
    est_total_s = 8 * args.duration + 7 * args.cooldown + 60
    if est_total_s > HARD_LIMIT_S:
        raise ValueError(
            f"Requested timing ({est_total_s}s) exceeds strict 30-minute (1800s) hard ceiling. Reduce cooldown."
        )

    if args.dry_run:
        print("=== EXTREME EFFECTS STRESS TEST DRY RUN ===")
        print(f"Estimated duration: {est_total_s}s ({est_total_s / 60.0:.1f} min <= 30.0 min)")
        for idx, (cond, r_num) in enumerate(schedule, 1):
            print(f"  Slot {idx}/8: {cond} Run {r_num}/2 ({args.duration}s)")
        return

    t_start = time.monotonic()
    hard_deadline = t_start + HARD_LIMIT_S
    os.makedirs(args.out_dir, exist_ok=True)
    ts = datetime.now().strftime("%Y%m%d_%H%M%S")

    adb_mgr = AdbDeviceManager()
    dev = adb_mgr.select_device(preferred_serial=args.serial, allow_wireless_fallback=args.allow_wireless)
    serial = str(dev["serial"])
    adb_mgr.setup_forward(serial, 47621, 47621)
    token = adb_mgr.read_daemon_token(serial)
    if not token:
        raise RuntimeError("Could not read /data/adb/garnet-fas/run/ipc.token via ADB")

    baseline_hw = snapshot_hardware_interfaces(adb_mgr.adb_path, serial)
    init_snap = rpc(token, {"cmd": "get_snapshot"})["snapshot"]
    az_prof = (init_snap.get("azenith") or {}).get("profile", "unknown")
    if args.expected_azenith_profile and az_prof != args.expected_azenith_profile:
        print(
            f"[WARNING] AZenith profile is '{az_prof}', expected '{args.expected_azenith_profile}'. "
            "Set AZenith to Balanced before starting for valid comparability."
        )

    print(f"=== EXTREME EFFECTS STRESS TEST START (Strict Limit: 30 min) ===")
    print("Baseline hardware nodes:", json.dumps(baseline_hw))
    print("Counterbalanced 8-run order:", " -> ".join(f"{c}#r{r}" for c, r in schedule))

    runs_by_cond: Dict[str, List[BenchmarkRunRecord]] = {k: [] for k in CONDITIONS}
    run_timeline: List[Dict[str, Any]] = []

    try:
        for slot_idx, (cond, run_idx) in enumerate(schedule, 1):
            now = time.monotonic()
            if now >= hard_deadline - RESTORE_RESERVE_S - 15:
                print(f"[TIME BUDGET] Reached strict 30-min reserve before slot {slot_idx}; ending runs safely.")
                break

            op_mode, profile, notes = CONDITIONS[cond]
            if slot_idx > 1 and args.cooldown > 0:
                avail_cool = max(0.0, (hard_deadline - RESTORE_RESERVE_S - args.duration - 10) - time.monotonic())
                cool_s = min(float(args.cooldown), avail_cool)
                if cool_s > 2.0:
                    print(f"[cooldown] Waiting {cool_s:.0f}s before slot {slot_idx}/8 ({cond} Run {run_idx})...")
                    time.sleep(cool_s)

            print(f"=== Slot {slot_idx}/8: {cond} Run {run_idx}/2 (mode={op_mode}, profile={profile}, {args.duration}s) ===")
            configure_condition(token, op_mode, profile)
            time.sleep(1.5)

            if op_mode == "disabled":
                rec = collect_adb_readonly_run(adb_mgr, serial, cond, run_idx, args.duration, notes, hard_deadline)
            else:
                rec = collect_ipc_run(token, cond, run_idx, args.duration, notes, hard_deadline)

            runs_by_cond[cond].append(rec)
            rs = summarize_run(rec)
            export_run_csv(rec, os.path.join(args.out_dir, f"extreme_{cond}_run{run_idx}_{ts}.csv"))
            export_run_json(rec, os.path.join(args.out_dir, f"extreme_{cond}_run{run_idx}_{ts}.json"))

            if rs:
                print(
                    f"  -> n={rs.sample_count} avg_fps={rs.avg_fps:.2f} 1%_low={rs.low_1pct_fps:.2f} "
                    f"p95={rs.p95_ms:.2f}ms p99={rs.p99_ms:.2f}ms adapt={rs.adaptive_active_pct:.1f}% "
                    f"CPU {rs.start_cpu_temp_c:.1f}->{rs.end_cpu_temp_c:.1f}C Skin {rs.start_skin_temp_c:.1f}->{rs.end_skin_temp_c:.1f}C "
                    f"GPU={rs.avg_gpu_util_pct:.0f}%@{rs.avg_gpu_freq_mhz:.0f}MHz"
                )
                run_timeline.append(rs.__dict__)
            else:
                print("  -> Collected 0 measured windows (ensure MLBB in-match BLAST layer is active).")
    finally:
        print("=== Final Restoration: Returning daemon to monitoring_only (gaming) ===")
        try:
            configure_condition(token, "monitoring_only", "gaming")
        except Exception as exc:
            print(f"[ERROR] Failed IPC restore to monitoring_only: {exc}")
        time.sleep(1.5)
        post_hw = snapshot_hardware_interfaces(adb_mgr.adb_path, serial)
        adb_mgr.close()
        adb_mgr.cleanup_forward(serial, 47621)
        print("Post-test hardware nodes:", json.dumps(post_hw))
        diffs = {
            k: (baseline_hw.get(k), post_hw.get(k))
            for k in ("uclamp_min", "uclamp_lat", "core_ctl_min", "kgsl_min_freq", "backup_exists")
            if baseline_hw.get(k) != post_hw.get(k)
        }
        if diffs:
            print("[WARNING] Hardware interface mismatch after restoration:", json.dumps(diffs))
        else:
            print("[VERIFIED] All hardware interfaces restored to exact pre-test baseline.")

    summaries = {cond: summarize_condition(cond, runs) for cond, runs in runs_by_cond.items()}
    comparisons = [
        compare_conditions(runs_by_cond["A_AZENITH_BALANCED"], runs_by_cond["B_BALANCED_MONITORING"], "A_AZENITH_BALANCED", "B_BALANCED_MONITORING"),
        compare_conditions(runs_by_cond["A_AZENITH_BALANCED"], runs_by_cond["C_ADAPTIVE_GAMING"], "A_AZENITH_BALANCED", "C_ADAPTIVE_GAMING"),
        compare_conditions(runs_by_cond["A_AZENITH_BALANCED"], runs_by_cond["D_ADAPTIVE_COMPETITIVE"], "A_AZENITH_BALANCED", "D_ADAPTIVE_COMPETITIVE"),
        compare_conditions(runs_by_cond["C_ADAPTIVE_GAMING"], runs_by_cond["D_ADAPTIVE_COMPETITIVE"], "C_ADAPTIVE_GAMING", "D_ADAPTIVE_COMPETITIVE"),
    ]
    note_banner = (
        "EXTREME EFFECTS STRESS TEST (30-min cap, counterbalanced 2x150s): "
        "Two independent runs per condition are suitable for a 30-minute preliminary stress test, "
        "not a definitive statistical conclusion."
    )
    html_path = os.path.join(args.out_dir, f"extreme_effects_report_{ts}.html")
    export_comparison_html(summaries, comparisons, [note_banner], html_path)

    elapsed_s = time.monotonic() - t_start
    summary_json_path = os.path.join(args.out_dir, f"extreme_effects_summary_{ts}.json")
    with open(summary_json_path, "w", encoding="utf-8") as f:
        json.dump(
            {
                "scenario": "EXTREME EFFECTS STRESS TEST",
                "elapsed_seconds": round(elapsed_s, 1),
                "strict_limit_seconds": HARD_LIMIT_S,
                "preliminary_limitation": "Two independent runs per condition are suitable for a 30-minute preliminary stress test, not a definitive statistical conclusion.",
                "schedule": [{"condition": c, "run": r} for c, r in schedule],
                "baseline_hw": baseline_hw,
                "post_hw": post_hw,
                "run_timeline": run_timeline,
                "summaries": {
                    k: ({**v.__dict__, "run_summaries": [rs.__dict__ for rs in v.run_summaries]} if v else None)
                    for k, v in summaries.items()
                },
                "comparisons": [c.__dict__ for c in comparisons],
                "html_report": html_path,
            },
            f,
            indent=2,
        )

    print(f"=== EXTREME EFFECTS STRESS TEST COMPLETE ({elapsed_s / 60.0:.2f} min) ===")
    print("HTML Report:", html_path)
    print("Summary JSON:", summary_json_path)


if __name__ == "__main__":
    main()
