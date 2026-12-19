from __future__ import annotations

import argparse
from datetime import datetime
import json
import os
import random
import subprocess
import sys
import time
from typing import Any, Dict, List, Tuple

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
sys.path.insert(0, os.path.join(ROOT, "perf-lab"))

from garnet_perf_lab.adb_bridge import AdbDeviceManager, AdbDisconnectedError
from garnet_perf_lab.analyzer import compare_conditions, summarize_condition, summarize_run
from garnet_perf_lab.ipc_client import DaemonIpcError, GarnetDaemonClient
from garnet_perf_lab.models import BenchmarkRunRecord, TelemetrySample
from garnet_perf_lab.report_generator import (
    export_comparison_html,
    export_run_csv,
    export_run_json,
)

HARD_LIMIT_S = 1800.0
RESTORE_RESERVE_S = 50.0
TICK_INTERVAL_S = 0.75

CONDITIONS: Dict[str, tuple[str, str, str]] = {
    "A_AZENITH_BALANCED": (
        "disabled",
        "gaming",
        "CPU-BOUND STRESS TEST: AZenith Balanced alone (garnet-fasd disabled; persistent ADB shell 750ms cadence)",
    ),
    "B_BALANCED_MONITORING": (
        "monitoring_only",
        "gaming",
        "CPU-BOUND STRESS TEST: AZenith Balanced + FAS monitoring_only (750ms IPC cadence)",
    ),
    "C_ADAPTIVE_GAMING": (
        "adaptive",
        "gaming",
        "CPU-BOUND STRESS TEST: AZenith Balanced + FAS Adaptive Gaming (uclamp + core_ctl; allow_gpu_min_freq=false)",
    ),
    "D_ADAPTIVE_COMPETITIVE": (
        "adaptive",
        "competitive",
        "CPU-BOUND STRESS TEST: AZenith Balanced + FAS Adaptive Competitive (uclamp + core_ctl; allow_gpu_min_freq=false)",
    ),
}


def evaluate_cpu_workload_gate(samples: List[TelemetrySample]) -> Tuple[bool, List[str], Dict[str, float]]:
    """
    Confirms workload creates genuine CPU-driven frame pressure with GPU headroom
    and zero active vendor/thermal frequency throttling before running A/B/C/D.
    """
    measured = [s for s in samples if s.confidence == "measured"]
    reasons: List[str] = []
    if len(measured) < 20:
        return False, [f"Insufficient measured samples ({len(measured)} < 20). Ensure MLBB is active in foreground."], {}

    rec = BenchmarkRunRecord(
        run_id="gate",
        condition="GATE",
        label="Pre-Check Gate",
        started_ms=measured[0].timestamp_ms,
        ended_ms=measured[-1].timestamp_ms,
        game_package="com.mobile.legends",
        azenith_profile=measured[-1].azenith_profile,
        target_fps=120,
        notes="",
        samples=measured,
    )
    rs = summarize_run(rec)
    assert rs is not None
    stats = {
        "samples": float(rs.sample_count),
        "avg_fps": rs.avg_fps,
        "missed_pct": rs.missed_deadline_pct,
        "gpu_util_pct": rs.avg_gpu_util_pct,
        "gpu_sat_pct": rs.gpu_saturated_pct,
        "cpu_big_pct": rs.avg_cpu_big_pct,
        "cpu_sat_pct": rs.cpu_saturated_pct,
        "thermal_warn_pct": rs.thermal_warning_pct,
        "hw_throt_pct": rs.hw_throttled_pct,
    }

    if rs.avg_gpu_util_pct >= 72.0 or rs.gpu_saturated_pct >= 25.0:
        reasons.append(
            f"Insufficient GPU headroom (gpu_util={rs.avg_gpu_util_pct:.1f}%, gpu_saturated={rs.gpu_saturated_pct:.1f}%); reduce MLBB graphics preset further."
        )
    if rs.missed_deadline_pct < 4.5:
        reasons.append(
            f"Workload does not create sufficient 120 FPS deadline pressure (missed={rs.missed_deadline_pct:.2f}% < 4.5%); controller would remain Stable."
        )
    if rs.thermal_warning_pct >= 10.0 or rs.hw_throttled_pct > 0.0:
        reasons.append(
            f"Thermal warning or hardware throttling active (thermal_warn={rs.thermal_warning_pct:.1f}%, hw_throt={rs.hw_throttled_pct:.1f}%); cool device first."
        )
    if rs.gpu_bound_pct > (rs.cpu_bound_pct + rs.combined_bound_pct + 10.0):
        reasons.append(
            f"Workload still GPU-bound ({rs.gpu_bound_pct:.1f}% GPU vs {rs.cpu_bound_pct:.1f}% CPU); lower rendering resolution/effects."
        )

    return len(reasons) == 0, reasons, stats


def build_counterbalanced_schedule(seed: int | None = None, runs_per_cond: int = 2) -> List[Tuple[str, int]]:
    rng = random.Random(seed) if seed is not None else random.SystemRandom()
    round1 = list(CONDITIONS.keys())
    rng.shuffle(round1)
    sched: List[Tuple[str, int]] = []
    for rep in range(1, runs_per_cond + 1):
        order = round1 if rep % 2 == 1 else list(reversed(round1))
        for c in order:
            sched.append((c, rep))
    return sched


def adb_su(adb_path: str, serial: str, script: str) -> str:
    res = subprocess.run(
        [adb_path, "-s", serial, "shell", "-T"],
        input=f"su -c '\n{script}\n'\n",
        capture_output=True,
        text=True,
        timeout=20,
        creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0),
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
                "echo uclamp_min=$(head -n 1 /dev/cpuctl/top-app/cpu.uclamp.min 2>/dev/null)",
                "echo uclamp_lat=$(head -n 1 /dev/cpuctl/top-app/cpu.uclamp.latency_sensitive 2>/dev/null)",
                "echo core_ctl_min=$(head -n 1 /sys/devices/system/cpu/cpu4/core_ctl/min_cpus 2>/dev/null)",
                "echo kgsl_min_freq=$(head -n 1 /sys/class/kgsl/kgsl-3d0/devfreq/min_freq 2>/dev/null)",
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


def wait_for_reconnect(adb_mgr: AdbDeviceManager, serial: str, transport_type: str, timeout_s: float = 180.0) -> None:
    print(f"[DISCONNECT] Waiting up to {timeout_s:.0f}s for {transport_type.upper()} device {serial} to reconnect...")
    deadline = time.monotonic() + timeout_s
    while time.monotonic() < deadline:
        try:
            adb_mgr.check_connection_health(serial, transport_type)
            print(f"[RECONNECTED] {transport_type.upper()} transport restored on {serial}.")
            return
        except AdbDisconnectedError:
            time.sleep(2.0)
    raise AdbDisconnectedError(f"Timed out waiting for {transport_type.upper()} reconnection on {serial}.")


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
        raise RuntimeError("Safety abort: allow_gpu_min_freq MUST remain false.")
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


def collect_ipc_run_paced(
    adb_mgr: AdbDeviceManager,
    serial: str,
    transport_type: str,
    token: str,
    condition: str,
    run_idx: int,
    duration_s: int,
    notes: str,
    hard_deadline: float,
) -> BenchmarkRunRecord:
    adb_mgr.setup_forward(serial, 47621, 47621)
    c = GarnetDaemonClient("127.0.0.1", 47621, timeout_sec=4.0)
    c.connect(token)
    started_ms = int(time.time() * 1000)
    samples: List[TelemetrySample] = []
    raw_intervals: List[float] = []
    last_seq = 0
    az_profile = "unknown"
    interrupted = False
    reason = ""
    run_end = min(time.monotonic() + duration_s, hard_deadline - RESTORE_RESERVE_S)
    next_tick = time.monotonic()

    try:
        while time.monotonic() < run_end:
            adb_mgr.check_connection_health(serial, transport_type)
            snap = c.get_snapshot()
            sample = TelemetrySample.from_daemon_snapshot(
                snap, source="daemon_ipc", transport_type=transport_type
            )
            az_profile = sample.azenith_profile
            if sample.confidence == "measured":
                samples.append(sample)
                if sample.recent_frame_seq_end > last_seq and sample.recent_frame_times_ms:
                    take = min(len(sample.recent_frame_times_ms), sample.recent_frame_seq_end - last_seq)
                    if take > 0:
                        raw_intervals.extend(sample.recent_frame_times_ms[-take:])
                    last_seq = sample.recent_frame_seq_end
            next_tick += TICK_INTERVAL_S
            sleep_s = next_tick - time.monotonic()
            if sleep_s > 0:
                time.sleep(sleep_s)
            else:
                next_tick = time.monotonic()
    except (AdbDisconnectedError, DaemonIpcError, OSError) as exc:
        interrupted = True
        reason = str(exc)
    finally:
        c.close()

    ended_ms = int(time.time() * 1000)
    last_usb = samples[-1].usb_online if samples else None
    last_batt = samples[-1].battery_status if samples else ""
    return BenchmarkRunRecord(
        run_id=f"cpu_{condition}_r{run_idx}_{started_ms}",
        condition=condition,
        label=f"{condition} Run {run_idx}",
        started_ms=started_ms,
        ended_ms=ended_ms,
        game_package="com.mobile.legends",
        azenith_profile=az_profile,
        target_fps=120,
        notes=notes,
        samples=samples,
        transport_type=transport_type,
        interrupted=interrupted,
        interruption_reason=reason,
        power_condition=f"usb_online={last_usb}, battery_status={last_batt}",
        raw_frame_intervals_ms=raw_intervals,
    )


def collect_adb_readonly_run_paced(
    adb_mgr: AdbDeviceManager,
    serial: str,
    transport_type: str,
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
    interrupted = False
    reason = ""

    try:
        # Warm /proc/stat delta + SF ring buffer before timed window begins
        for _ in range(2):
            adb_mgr.check_connection_health(serial, transport_type)
            _ = adb_mgr.collect_readonly_baseline_sample(
                serial, "com.mobile.legends", 120, transport_type=transport_type, sensitivity=0.70
            )
            time.sleep(TICK_INTERVAL_S)

        run_end = min(time.monotonic() + duration_s, hard_deadline - RESTORE_RESERVE_S)
        next_tick = time.monotonic()
        while time.monotonic() < run_end:
            adb_mgr.check_connection_health(serial, transport_type)
            sample = adb_mgr.collect_readonly_baseline_sample(
                serial, "com.mobile.legends", 120, transport_type=transport_type, sensitivity=0.70
            )
            az_profile = sample.azenith_profile
            if sample.confidence == "measured":
                samples.append(sample)
                if sample.new_frame_intervals_ms:
                    raw_intervals.extend(sample.new_frame_intervals_ms)
            next_tick += TICK_INTERVAL_S
            sleep_s = next_tick - time.monotonic()
            if sleep_s > 0:
                time.sleep(sleep_s)
            else:
                next_tick = time.monotonic()
    except (AdbDisconnectedError, RuntimeError) as exc:
        interrupted = True
        reason = str(exc)

    ended_ms = int(time.time() * 1000)
    last_usb = samples[-1].usb_online if samples else None
    last_batt = samples[-1].battery_status if samples else ""
    return BenchmarkRunRecord(
        run_id=f"cpu_{condition}_r{run_idx}_{started_ms}",
        condition=condition,
        label=f"{condition} Run {run_idx}",
        started_ms=started_ms,
        ended_ms=ended_ms,
        game_package="com.mobile.legends",
        azenith_profile=az_profile,
        target_fps=120,
        notes=notes,
        samples=samples,
        transport_type=transport_type,
        interrupted=interrupted,
        interruption_reason=reason,
        power_condition=f"usb_online={last_usb}, battery_status={last_batt}",
        raw_frame_intervals_ms=raw_intervals,
    )


def cool_to_target(adb_mgr: AdbDeviceManager, serial: str, transport_type: str, token: str, max_wait_s: float) -> None:
    deadline = time.monotonic() + max_wait_s
    while time.monotonic() < deadline:
        adb_mgr.check_connection_health(serial, transport_type)
        snap = rpc(token, {"cmd": "get_snapshot"})["snapshot"]
        th = snap.get("thermal", {})
        if th.get("cpu_max_c", 99.0) <= 58.0 and th.get("gpu_max_c", 99.0) <= 58.0:
            return
        time.sleep(4.0)


def main() -> None:
    parser = argparse.ArgumentParser(
        description="Garnet FAS CPU-BOUND STRESS TEST (USB-C Primary, 750ms Normalized Cadence)"
    )
    parser.add_argument("--serial", default=None, help="Explicit ADB device serial")
    parser.add_argument("--allow-wireless", action="store_true", help="Allow optional Wireless ADB fallback if USB is unavailable")
    parser.add_argument("--validate-only", action="store_true", help="Only run the 60-90s CPU-bound workload validation gate")
    parser.add_argument("--gate-duration", type=int, default=65)
    parser.add_argument("--run-duration", type=int, default=150)
    parser.add_argument("--runs-per-cond", type=int, default=2)
    parser.add_argument("--cooldown", type=int, default=55)
    parser.add_argument("--seed", type=int, default=None)
    args = parser.parse_args()

    out_dir = os.path.join(ROOT, "benchmarks", "cpu_bound")
    os.makedirs(out_dir, exist_ok=True)
    adb_mgr = AdbDeviceManager()

    dev = adb_mgr.select_device(
        preferred_serial=args.serial,
        allow_wireless_fallback=args.allow_wireless,
    )
    serial = str(dev["serial"])
    transport = str(dev["transport_type"])
    print(f"Selected Device: {serial} (model={dev.get('model')}, transport={transport.upper()}, garnet={dev.get('is_garnet')})")

    suite_start = time.monotonic()
    hard_deadline = suite_start + HARD_LIMIT_S
    adb_mgr.setup_forward(serial, 47621, 47621)
    token = adb_mgr.read_daemon_token(serial)
    if not token:
        raise RuntimeError("garnet-fasd IPC token missing; ensure KernelSU module daemon is running.")

    hw_before = snapshot_hardware_interfaces(adb_mgr.adb_path, serial)
    print("Initial hardware baseline:", hw_before)

    try:
        configure_condition(token, "monitoring_only", "gaming")
        print(f"\n=== STEP 1: CPU-BOUND WORKLOAD VALIDATION GATE ({args.gate_duration}s) ===")
        gate_rec = collect_ipc_run_paced(
            adb_mgr, serial, transport, token, "GATE_CHECK", 1, args.gate_duration, "Pre-test CPU-bound gate", hard_deadline
        )
        if gate_rec.interrupted:
            raise RuntimeError(f"Validation gate interrupted: {gate_rec.interruption_reason}")
        passed, reasons, stats = evaluate_cpu_workload_gate(gate_rec.samples)
        print("Gate stats:", json.dumps(stats))
        if not passed:
            print("GATE FAILED — refusing to run Adaptive A/B/C/D on non-CPU-bound workload:")
            for r in reasons:
                print(f"  - {r}")
            sys.exit(2)
        print("GATE PASSED — workload confirmed CPU-pressured with GPU & thermal headroom.")
        if args.validate_only:
            return

        schedule = build_counterbalanced_schedule(seed=args.seed, runs_per_cond=args.runs_per_cond)
        print("\n=== STEP 2: COUNTERBALANCED SCHEDULE ===")
        for idx, (c, rep) in enumerate(schedule, 1):
            print(f"  Slot {idx}/{len(schedule)}: {c} (Run {rep})")

        runs_by_cond: Dict[str, List[BenchmarkRunRecord]] = {k: [] for k in CONDITIONS}
        interrupted_runs: List[BenchmarkRunRecord] = []

        for idx, (cond, rep) in enumerate(schedule, 1):
            remaining = (hard_deadline - RESTORE_RESERVE_S) - time.monotonic()
            if remaining < 25:
                print("[CAP] Approaching strict 30-min reserve; stopping before new run.")
                break

            op_mode, prof, notes = CONDITIONS[cond]
            if idx > 1 and args.cooldown > 0:
                configure_condition(token, "monitoring_only", "gaming")
                wait_s = min(float(args.cooldown), max(10.0, remaining - args.run_duration))
                print(f"[COOLDOWN] Waiting up to {wait_s:.0f}s (target <=58C)...")
                cool_to_target(adb_mgr, serial, transport, token, wait_s)

            rem_run = (hard_deadline - RESTORE_RESERVE_S) - time.monotonic()
            dur_s = min(args.run_duration, max(20, int(rem_run)))
            print(f"\n=== [{idx}/{len(schedule)}] {cond} Run {rep} ({dur_s}s) ===")

            if cond == "A_AZENITH_BALANCED":
                configure_condition(token, "disabled", "gaming")
                rec = collect_adb_readonly_run_paced(
                    adb_mgr, serial, transport, cond, rep, dur_s, notes, hard_deadline
                )
            else:
                configure_condition(token, op_mode, prof)
                rec = collect_ipc_run_paced(
                    adb_mgr, serial, transport, token, cond, rep, dur_s, notes, hard_deadline
                )

            if rec.interrupted:
                print(f"[INTERRUPTED] {cond} Run {rep}: {rec.interruption_reason} (preserving {len(rec.samples)} partial samples)")
                interrupted_runs.append(rec)
                export_run_json(rec, os.path.join(out_dir, f"{rec.run_id}_INTERRUPTED.json"))
                wait_for_reconnect(adb_mgr, serial, transport, timeout_s=min(180.0, max(10.0, hard_deadline - RESTORE_RESERVE_S - time.monotonic())))
                adb_mgr.setup_forward(serial, 47621, 47621)
                continue

            runs_by_cond[cond].append(rec)
            export_run_csv(rec, os.path.join(out_dir, f"{rec.run_id}.csv"))
            export_run_json(rec, os.path.join(out_dir, f"{rec.run_id}.json"))
            rs = summarize_run(rec)
            if rs:
                print(
                    f"  Result: n={rs.sample_count} (dt={rs.sample_interval_median_s:.2f}s) | FPS={rs.avg_fps:.2f} | 1%Low={rs.low_1pct_fps:.2f} | "
                    f"P99={rs.p99_ms:.2f}ms | Miss={rs.missed_deadline_pct:.1f}% | Adapt={rs.adaptive_active_pct:.1f}% | GPU={rs.avg_gpu_util_pct:.0f}% | "
                    f"CPU={rs.start_cpu_temp_c:.1f}->{rs.end_cpu_temp_c:.1f}C | Power={rec.power_condition}"
                )

    finally:
        print("\n=== RESTORATION TO MONITORING_ONLY ===")
        try:
            adb_mgr.check_connection_health(serial, transport)
            adb_mgr.setup_forward(serial, 47621, 47621)
            configure_condition(token, "monitoring_only", "gaming")
            time.sleep(1.0)
            hw_after = snapshot_hardware_interfaces(adb_mgr.adb_path, serial)
            print("Post-test hardware interfaces:", hw_after)
        except Exception as exc:
            print(f"[RESTORE WARN] {exc}")
        finally:
            adb_mgr.close()
            adb_mgr.cleanup_forward(serial, 47621)

    summaries = {k: summarize_condition(k, v) for k, v in runs_by_cond.items()}
    comps = [
        compare_conditions(runs_by_cond["A_AZENITH_BALANCED"], runs_by_cond[c], "A_AZENITH_BALANCED", c)
        for c in ["B_BALANCED_MONITORING", "C_ADAPTIVE_GAMING", "D_ADAPTIVE_COMPETITIVE"]
    ]
    ts = datetime.now().strftime("%Y%m%d_%H%M%S")
    html_path = export_comparison_html(summaries, comps, [], os.path.join(out_dir, f"cpu_bound_report_{ts}.html"))
    summary_path = os.path.join(out_dir, f"cpu_bound_summary_{ts}.json")
    with open(summary_path, "w", encoding="utf-8") as f:
        json.dump(
            {
                "scenario": "CPU_BOUND_STRESS_TEST",
                "transport_pinned": transport,
                "serial_redacted": True,
                "total_elapsed_s": round(time.monotonic() - suite_start, 2),
                "summaries": {k: (v.__dict__ if v else None) for k, v in summaries.items()},
                "comparisons": [c.__dict__ for c in comps],
            },
            f,
            indent=2,
            default=str,
        )
    print(f"Saved report: {html_path}")
    print(f"Saved summary: {summary_path}")


if __name__ == "__main__":
    main()
