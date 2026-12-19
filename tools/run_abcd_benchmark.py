from __future__ import annotations

import argparse
from datetime import datetime
import json
import os
import subprocess
import sys
import time
from typing import Dict, List

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), ".."))
sys.path.insert(0, os.path.join(ROOT, "perf-lab"))

from garnet_perf_lab.adb_bridge import AdbDeviceManager
from garnet_perf_lab.analyzer import compare_conditions, summarize_condition, summarize_run
from garnet_perf_lab.ipc_client import DaemonIpcError, GarnetDaemonClient
from garnet_perf_lab.models import BenchmarkRunRecord, TelemetrySample
from garnet_perf_lab.perfetto_importer import import_perfetto_trace
from garnet_perf_lab.report_generator import (
    export_comparison_html,
    export_run_csv,
    export_run_json,
)

CONDITIONS = [
    ("A_AZENITH_ONLY", "disabled", "gaming", "AZenith Balanced alone (garnet-fasd disabled; normalized KGSL GPU & read-only ADB telemetry)"),
    ("B_MONITORING_ONLY", "monitoring_only", "gaming", "AZenith Balanced + Garnet FAS monitoring_only"),
    ("C_ADAPTIVE_CPU", "adaptive", "gaming", "AZenith Balanced + Garnet FAS adaptive Gaming (uclamp + core_ctl; GPU writes disabled)"),
    ("D_COORDINATED", "adaptive", "competitive", "AZenith Balanced + Garnet FAS adaptive Competitive (uclamp + core_ctl; GPU writes disabled)"),
]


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
        raise RuntimeError("Safety abort: allow_gpu_min_freq must remain false for AZenith coexistence.")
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


def collect_ipc_run(
    token: str,
    condition: str,
    run_idx: int,
    duration_s: int,
    notes: str,
) -> BenchmarkRunRecord:
    c = GarnetDaemonClient("127.0.0.1", 47621, timeout_sec=4.0)
    c.connect(token)
    started_ms = int(time.time() * 1000)
    samples: List[TelemetrySample] = []
    raw_intervals: List[float] = []
    last_seq = 0
    az_profile = "unknown"
    deadline = time.monotonic() + duration_s
    try:
        while time.monotonic() < deadline:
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
        run_id=f"{condition}_r{run_idx}_{started_ms}",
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
) -> BenchmarkRunRecord:
    adb_mgr.reset_observer_state()
    started_ms = int(time.time() * 1000)
    samples: List[TelemetrySample] = []
    raw_intervals: List[float] = []
    az_profile = "unknown"
    _ = adb_mgr.collect_readonly_baseline_sample(serial, "com.mobile.legends", 120, sensitivity=0.70)
    time.sleep(0.75)
    deadline = time.monotonic() + duration_s
    while time.monotonic() < deadline:
        sample = adb_mgr.collect_readonly_baseline_sample(serial, "com.mobile.legends", 120, sensitivity=0.70)
        az_profile = sample.azenith_profile
        if sample.confidence == "measured":
            samples.append(sample)
            if sample.new_frame_intervals_ms:
                raw_intervals.extend(sample.new_frame_intervals_ms)
        time.sleep(0.75)
    ended_ms = int(time.time() * 1000)
    return BenchmarkRunRecord(
        run_id=f"{condition}_r{run_idx}_{started_ms}",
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


def capture_perfetto_frametimeline(adb_path: str, serial: str, out_path: str, seconds: int = 5) -> str:
    cfg = f"""buffers: {{ size_kb: 16384 fill_policy: RING_BUFFER }}
duration_ms: {seconds * 1000}
data_sources: {{
  config {{
    name: "android.surfaceflinger.frametimeline"
  }}
}}
data_sources: {{
  config {{
    name: "linux.ftrace"
    ftrace_config {{
      ftrace_events: "sched/sched_switch"
      ftrace_events: "power/cpu_frequency"
    }}
  }}
}}
"""
    remote_cfg = "/data/local/tmp/garnet_ft_cfg.pbtxt"
    remote_trace = "/data/misc/perfetto-traces/garnet_mlbb_ft.pftrace"
    subprocess.run(
        [adb_path, "-s", serial, "shell", f"cat > {remote_cfg}"],
        input=cfg,
        text=True,
        check=True,
    )
    subprocess.run(
        [adb_path, "-s", serial, "shell", "su", "-c", f"perfetto --txt -c {remote_cfg} -o {remote_trace}"],
        check=True,
        timeout=seconds + 20,
    )
    subprocess.run(
        [adb_path, "-s", serial, "shell", "su", "-c", f"chmod 0644 {remote_trace}"],
        check=True,
    )
    subprocess.run([adb_path, "-s", serial, "pull", remote_trace, out_path], check=True)
    subprocess.run(
        [adb_path, "-s", serial, "shell", "su", "-c", f"rm -f {remote_cfg} {remote_trace}"],
        check=True,
    )
    return out_path


def main() -> None:
    parser = argparse.ArgumentParser(description="Run controlled A/B/C/D Garnet FAS MLBB benchmark against AZenith Balanced.")
    parser.add_argument("--serial", default=None, help="Optional explicit ADB device serial (defaults to USB-first POCO X6 5G)")
    parser.add_argument("--allow-wireless", action="store_true", help="Allow optional Wireless ADB fallback if USB is unavailable")
    parser.add_argument("--duration", type=int, default=180, help="Seconds per run (default 180s = 3 min)")
    parser.add_argument("--repeats", type=int, default=5, help="Repeated independent runs per condition (default 5)")
    parser.add_argument("--cooldown", type=int, default=20, help="Cooldown seconds between conditions")
    parser.add_argument("--expected-azenith-profile", default="balanced", help="Expected AZenith baseline profile (default balanced)")
    parser.add_argument("--out-dir", default=os.path.join(ROOT, "benchmarks"), help="Output directory")
    args = parser.parse_args()

    os.makedirs(args.out_dir, exist_ok=True)
    ts = datetime.now().strftime("%Y%m%d_%H%M%S")
    adb_mgr = AdbDeviceManager()
    dev = adb_mgr.select_device(preferred_serial=args.serial, allow_wireless_fallback=args.allow_wireless)
    serial = str(dev["serial"])
    adb_mgr.setup_forward(serial, 47621, 47621)
    token = adb_mgr.read_daemon_token(serial)
    if not token:
        raise RuntimeError("Could not read /data/adb/garnet-fas/run/ipc.token via ADB")

    init_snap = rpc(token, {"cmd": "get_snapshot"})["snapshot"]
    cur_az_prof = (init_snap.get("azenith") or {}).get("profile", "unknown")
    if args.expected_azenith_profile and cur_az_prof != args.expected_azenith_profile:
        print(
            f"[WARNING] AZenith active profile is '{cur_az_prof}', expected '{args.expected_azenith_profile}'. "
            "Set AZenith to Balanced (manual or game override) before concluding comparisons."
        )

    runs_by_cond: Dict[str, List[BenchmarkRunRecord]] = {}
    try:
        for idx, (cond, op_mode, profile, notes) in enumerate(CONDITIONS):
            if idx > 0 and args.cooldown > 0:
                print(f"[cooldown] Waiting {args.cooldown}s before {cond}...")
                time.sleep(args.cooldown)
            print(f"=== Starting Condition {cond} (mode={op_mode}, profile={profile}) ===")
            configure_condition(token, op_mode, profile)
            time.sleep(1.5)
            cond_runs: List[BenchmarkRunRecord] = []
            for r in range(1, args.repeats + 1):
                print(f"  -> {cond} Run {r}/{args.repeats} ({args.duration}s)...")
                if op_mode == "disabled":
                    rec = collect_adb_readonly_run(adb_mgr, serial, cond, r, args.duration, notes)
                else:
                    rec = collect_ipc_run(token, cond, r, args.duration, notes)
                cond_runs.append(rec)
                rs = summarize_run(rec)
                export_run_csv(rec, os.path.join(args.out_dir, f"{cond}_run{r}_{ts}.csv"))
                export_run_json(rec, os.path.join(args.out_dir, f"{cond}_run{r}_{ts}.json"))
                if rs:
                    print(
                        f"     n={rs.sample_count} avg_fps={rs.avg_fps:.2f} 1%_low={rs.low_1pct_fps:.2f} "
                        f"p99={rs.p99_ms:.2f}ms adaptive_active={rs.adaptive_active_pct:.1f}% "
                        f"daemon_cpu={rs.avg_daemon_cpu_pct:.2f}%"
                    )
                else:
                    print("     Collected 0 measured windows.")
                if r < args.repeats:
                    time.sleep(5.0)
            runs_by_cond[cond] = cond_runs
    finally:
        print("=== Restoring daemon safely to monitoring_only (gaming) ===")
        try:
            configure_condition(token, "monitoring_only", "gaming")
        except Exception as exc:
            print(f"Warning restoring monitoring_only: {exc}")

    perfetto_refs: List[str] = []
    pf_path = os.path.join(args.out_dir, f"garnet_mlbb_ft_{ts}.pftrace")
    try:
        print("=== Capturing separate 5s Perfetto FrameTimeline trace ===")
        capture_perfetto_frametimeline(adb_mgr.adb_path, serial, pf_path, seconds=5)
        pf_summary = import_perfetto_trace(pf_path)
        perfetto_refs.append(f"{pf_path} ({pf_summary.note})")
    except Exception as exc:
        perfetto_refs.append(f"Perfetto capture warning: {exc}")
    finally:
        adb_mgr.close()
        adb_mgr.cleanup_forward(serial, 47621)

    summaries = {cond: summarize_condition(cond, runs) for cond, runs in runs_by_cond.items()}
    comparisons = [
        compare_conditions(runs_by_cond["A_AZENITH_ONLY"], runs_by_cond["B_MONITORING_ONLY"], "A_AZENITH_ONLY", "B_MONITORING_ONLY"),
        compare_conditions(runs_by_cond["A_AZENITH_ONLY"], runs_by_cond["C_ADAPTIVE_CPU"], "A_AZENITH_ONLY", "C_ADAPTIVE_CPU"),
        compare_conditions(runs_by_cond["A_AZENITH_ONLY"], runs_by_cond["D_COORDINATED"], "A_AZENITH_ONLY", "D_COORDINATED"),
        compare_conditions(runs_by_cond["C_ADAPTIVE_CPU"], runs_by_cond["D_COORDINATED"], "C_ADAPTIVE_CPU", "D_COORDINATED"),
    ]
    html_path = os.path.join(args.out_dir, f"comparison_report_{ts}.html")
    export_comparison_html(summaries, comparisons, perfetto_refs, html_path)

    summary_json_path = os.path.join(args.out_dir, f"summary_{ts}.json")
    with open(summary_json_path, "w", encoding="utf-8") as f:
        json.dump(
            {
                "summaries": {
                    k: ({**v.__dict__, "run_summaries": [rs.__dict__ for rs in v.run_summaries]} if v else None)
                    for k, v in summaries.items()
                },
                "comparisons": [c.__dict__ for c in comparisons],
                "perfetto_refs": perfetto_refs,
                "html_report": html_path,
            },
            f,
            indent=2,
        )
    print("=== BENCHMARK COMPLETE ===")
    print("HTML Report:", html_path)
    print("Summary JSON:", summary_json_path)


if __name__ == "__main__":
    main()
