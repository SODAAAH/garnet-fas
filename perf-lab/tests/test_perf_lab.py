import json
import os
import tempfile
from typing import List

from garnet_perf_lab.analyzer import compare_conditions, summarize_condition
from garnet_perf_lab.models import BenchmarkRunRecord, TelemetrySample
from garnet_perf_lab.perfetto_importer import import_perfetto_trace
from garnet_perf_lab.report_generator import export_comparison_html, export_run_csv, export_run_json


SAMPLE_DIR = os.path.join(os.path.dirname(os.path.dirname(__file__)), "sample_data")


def _load_fixture_runs(name: str) -> List[BenchmarkRunRecord]:
    with open(os.path.join(SAMPLE_DIR, name), "r", encoding="utf-8") as f:
        d = json.load(f)
    raw_runs = d.get("runs") or [d]
    return [
        BenchmarkRunRecord(
            run_id=r["run_id"],
            condition=r["condition"],
            label=r["label"],
            started_ms=r["started_ms"],
            ended_ms=r["ended_ms"],
            game_package=r["game_package"],
            azenith_profile=r["azenith_profile"],
            target_fps=r["target_fps"],
            notes=r["notes"],
            samples=[TelemetrySample(**s) for s in r["samples"]],
        )
        for r in raw_runs
    ]


def test_analyzer_rejects_single_run_correlated_samples():
    runs_a = _load_fixture_runs("condition_a_azenith_only.json")
    runs_c = _load_fixture_runs("condition_c_adaptive_uclamp.json")
    res_single = compare_conditions([runs_a[0]], [runs_c[0]], "A_AZENITH_ONLY", "C_ADAPTIVE_CPU")
    assert res_single.verdict == "INSUFFICIENT DATA"
    assert not res_single.comparable


def test_analyzer_improved_and_no_meaningful_change_across_5_runs():
    runs_a = _load_fixture_runs("condition_a_azenith_only.json")
    runs_b = _load_fixture_runs("condition_b_monitoring_only.json")
    runs_c = _load_fixture_runs("condition_c_adaptive_uclamp.json")

    res_b = compare_conditions(runs_a, runs_b, "A_AZENITH_ONLY", "B_MONITORING_ONLY")
    assert res_b.verdict == "NO MEANINGFUL CHANGE"
    assert res_b.comparable

    res_c = compare_conditions(runs_a, runs_c, "A_AZENITH_ONLY", "C_ADAPTIVE_CPU")
    assert res_c.verdict == "IMPROVED"
    assert res_c.comparable
    assert res_c.deltas["low_1pct_delta"] > 5.0
    assert res_c.deltas["p99_ms_delta"] < -2.0


def test_analyzer_insufficient_and_regression_detection():
    runs_a = _load_fixture_runs("condition_a_azenith_only.json")
    res_empty = compare_conditions(runs_a, [], "A", "EMPTY")
    assert res_empty.verdict == "INSUFFICIENT DATA"

    # Two-run preliminary stress test emits explicit 2-run limitation notice & bottleneck/activation checks
    zero_act_runs = []
    for idx, r in enumerate(runs_a[:2]):
        zero_samples = [
            TelemetrySample(**{**s.__dict__, "uclamp_min": 0, "big_min_cpus": 2, "controller_state": "stable", "bottleneck": "gpu_bound", "gpu_util_pct": 92.0, "avg_fps": 100.0})
            for s in r.samples
        ]
        zero_act_runs.append(
            BenchmarkRunRecord(
                f"zero_{idx}", "C_ADAPTIVE_GAMING", f"Zero {idx}", 0, 1000, "com.mobile.legends", "balanced", 120, "", zero_samples
            )
        )
    res_2 = compare_conditions(runs_a[:2], zero_act_runs, "A_AZENITH_BALANCED", "C_ADAPTIVE_GAMING")
    assert any("N=2 independent runs" in w for w in res_2.comparability_warnings)
    assert any("did not sufficiently challenge the controller" in f for f in res_2.findings)
    assert any("GPU-bound saturation dominated" in f for f in res_2.findings)

    reg_runs = []
    for idx, r in enumerate(runs_a):
        reg_samples = [
            TelemetrySample(**{**s.__dict__, "low_1pct_fps": 68.0 + idx * 0.4, "p99_ms": 22.5 + idx * 0.3, "cpu_temp_c": 81.0})
            for s in r.samples
        ]
        reg_runs.append(
            BenchmarkRunRecord(
                f"reg_{idx}", "REGRESSED", f"Regressed {idx}", 0, 1000, "com.mobile.legends", "balanced", 120, "", reg_samples
            )
        )
    res_reg = compare_conditions(runs_a, reg_runs, "A", "REGRESSED")
    assert res_reg.verdict == "REGRESSED"


def test_extreme_stress_schedule_counterbalanced():
    import sys
    tools_dir = os.path.abspath(os.path.join(os.path.dirname(os.path.dirname(__file__)), "..", "tools"))
    sys.path.insert(0, tools_dir)
    from run_extreme_effects_stress_test import build_counterbalanced_schedule

    sched = build_counterbalanced_schedule(seed=42)
    assert len(sched) == 8
    pos_sums = {}
    for pos, (cond, _r) in enumerate(sched, 1):
        pos_sums[cond] = pos_sums.get(cond, 0) + pos
    assert len(pos_sums) == 4
    assert all(v == 9 for v in pos_sums.values())  # Mean rank = 4.5 for every condition


def test_perfetto_json_import_and_exports():
    p_path = os.path.join(SAMPLE_DIR, "sample_perfetto_frametimeline.json")
    summary = import_perfetto_trace(p_path)
    assert summary.total_frames == 3
    assert summary.missed_frames == 1
    assert summary.jank_breakdown.get("AppDeadlineMissed") == 1

    runs_a = _load_fixture_runs("condition_a_azenith_only.json")
    runs_c = _load_fixture_runs("condition_c_adaptive_uclamp.json")
    with tempfile.TemporaryDirectory() as td:
        csv_p = export_run_csv(runs_c[0], os.path.join(td, "c.csv"))
        json_p = export_run_json(runs_c[0], os.path.join(td, "c.json"))
        comp = compare_conditions(runs_a, runs_c, "A_AZENITH_ONLY", "C_ADAPTIVE_CPU")
        html_p = export_comparison_html(
            {"A_AZENITH_ONLY": summarize_condition("A", runs_a), "C_ADAPTIVE_CPU": summarize_condition("C", runs_c)},
            [comp],
            [p_path],
            os.path.join(td, "report.html"),
        )
        assert os.path.getsize(csv_p) > 200
        assert os.path.getsize(json_p) > 500
        assert "IMPROVED" in open(html_p, encoding="utf-8").read()


def test_pyside6_main_window_offscreen_smoke(monkeypatch):
    monkeypatch.setenv("QT_QPA_PLATFORM", "offscreen")
    from PySide6.QtWidgets import QApplication
    from garnet_perf_lab.main_window import PerfLabMainWindow

    app = QApplication.instance() or QApplication([])
    win = PerfLabMainWindow()
    assert win.tabs.count() == 7
    win.load_bundled_sample_data()
    assert win.bench_table.rowCount() == 4
    assert "IMPROVED" in win.analyzer_out.toPlainText()
    win.close()
    app.processEvents()


def test_usb_first_device_selection_and_transport_pinning(monkeypatch):
    import pytest
    from garnet_perf_lab.adb_bridge import (
        AdbDeviceManager,
        AdbDisconnectedError,
        AdbTransportError,
        classify_transport,
    )

    assert classify_transport("16f876e8", "16f876e8 device product:garnetp_global model:23122PCD1G device:garnet transport_id:7") == "usb"
    assert classify_transport("adb-16f876e8-PBJhyT._adb-tls-connect._tcp", "adb-16f876e8-PBJhyT._adb-tls-connect._tcp device") == "wireless"
    assert classify_transport("192.168.1.40:40399", "192.168.1.40:40399 device") == "wireless"

    mgr = AdbDeviceManager("adb")
    mixed = (
        "List of devices attached\n"
        "adb-16f876e8-PBJhyT._adb-tls-connect._tcp device product:garnetp_global model:23122PCD1G device:garnet transport_id:4\n"
        "16f876e8 device product:garnetp_global model:23122PCD1G device:garnet transport_id:7\n"
    )
    monkeypatch.setattr(mgr, "_run_adb", lambda _args, timeout=6.0: mixed)
    sel = mgr.select_device()
    assert sel["serial"] == "16f876e8"
    assert sel["transport_type"] == "usb"

    # Wireless-only must fail unless fallback explicitly requested
    wl_only = (
        "List of devices attached\n"
        "adb-16f876e8-PBJhyT._adb-tls-connect._tcp device product:garnetp_global model:23122PCD1G device:garnet transport_id:4\n"
    )
    monkeypatch.setattr(mgr, "_run_adb", lambda _args, timeout=6.0: wl_only)
    with pytest.raises(AdbTransportError):
        mgr.select_device(allow_wireless_fallback=False)
    sel_wl = mgr.select_device(allow_wireless_fallback=True)
    assert sel_wl["transport_type"] == "wireless"

    # Health check blocks USB disconnect / silent fallback to wireless
    with pytest.raises(AdbDisconnectedError):
        mgr.check_connection_health("16f876e8", "usb")


def test_readonly_parser_simultaneous_signals_usb_and_ring_dedup():
    from garnet_perf_lab.adb_bridge import AdbDeviceManager

    mgr = AdbDeviceManager("adb")
    sf_rows = [
        "===SF===",
        "8333333",
    ]
    t_ns = 10_000_000_000
    for i in range(25):
        # 12ms frames (> 8.33 * 1.12 missed deadline)
        sf_rows.append(f"{t_ns - 16000000}\t{t_ns}\t{t_ns}")
        t_ns += 12_000_000

    base_block = sf_rows + [
        "===STAT===",
    ] + [f"cpu{c} 100 0 100 800 0 0 0" for c in range(8)] + [
        "===CPUFREQ===",
    ] + ["1800000"] * 8 + [
        "===CPUCAP===",
        "1958400", "1958400", "2400000", "2400000", "4", "2",
        "===GPU===",
        "98 %",
        "980 1000",
        "940000000",
        "940000000",
        "0",
        "===THERM===",
        "cpuss-0=69000",
        "gpuss-0=77500",
        "quiet_therm=41000",
        "===BATT===",
        "360",
        "82",
        "-1350000",
        "Charging",
        "1",
        "===AZ===",
        "2",
        "running",
    ]
    sample = mgr._parse_readonly_lines(base_block, 1000, "com.mobile.legends", 120, transport_type="usb")
    assert sample.confidence == "measured"
    assert sample.bottleneck == "thermal_limited"
    # Simultaneous GPU saturation signal must remain visible alongside ThermalLimited
    assert sample.gpu_saturated is True
    assert sample.thermal_warning is True
    assert "gpu_saturated" in sample.simultaneous_flags
    assert "thermal_warning" in sample.simultaneous_flags
    assert sample.usb_online is True
    assert sample.battery_status == "Charging"
    assert sample.transport_type == "usb"


def test_cpu_workload_gate_and_comparability_checks():
    import sys
    tools_dir = os.path.abspath(os.path.join(os.path.dirname(os.path.dirname(__file__)), "..", "tools"))
    sys.path.insert(0, tools_dir)
    from run_cpu_bound_stress_test import evaluate_cpu_workload_gate

    runs_a = _load_fixture_runs("condition_a_azenith_only.json")
    # Convert fixture into GPU-saturated workload -> gate must fail
    gpu_heavy = [
        TelemetrySample(**{**s.__dict__, "gpu_util_pct": 94.0, "gpu_saturated": True, "missed_ratio": 0.45})
        for s in runs_a[0].samples
    ]
    ok_gpu, reasons_gpu, _ = evaluate_cpu_workload_gate(gpu_heavy)
    assert not ok_gpu
    assert any("GPU headroom" in r for r in reasons_gpu)

    # Genuine CPU-pressured workload with GPU headroom & no thermal lock -> gate must pass
    cpu_heavy = [
        TelemetrySample(
            **{
                **s.__dict__,
                "gpu_util_pct": 48.0,
                "gpu_saturated": False,
                "cpu_big_pct": 81.0,
                "cpu_saturated": True,
                "missed_ratio": 0.22,
                "bottleneck": "cpu_bound",
                "thermal_warning": False,
                "hw_thermal_throttled": False,
                "cpu_temp_c": 63.0,
                "gpu_temp_c": 58.0,
                "skin_temp_c": 38.0,
                "battery_temp_c": 35.0,
            }
        )
        for s in runs_a[0].samples
    ]
    ok_cpu, reasons_cpu, _ = evaluate_cpu_workload_gate(cpu_heavy)
    assert ok_cpu, f"Expected CPU workload gate to pass, got: {reasons_cpu}"

    # Transport & power comparability checks in analyzer
    usb_runs = [
        BenchmarkRunRecord(
            r.run_id, "A_AZENITH_BALANCED", r.label, r.started_ms, r.ended_ms, r.game_package, r.azenith_profile, 120, "",
            [TelemetrySample(**{**s.__dict__, "transport_type": "usb", "battery_status": "Charging"}) for s in r.samples],
            transport_type="usb",
        )
        for r in runs_a[:2]
    ]
    wl_runs = [
        BenchmarkRunRecord(
            r.run_id, "C_ADAPTIVE_GAMING", r.label, r.started_ms, r.ended_ms, r.game_package, r.azenith_profile, 120, "",
            [TelemetrySample(**{**s.__dict__, "transport_type": "wireless", "battery_status": "Discharging"}) for s in r.samples[:max(5, len(r.samples)//2)]],
            transport_type="wireless",
        )
        for r in runs_a[:2]
    ]
    comp = compare_conditions(usb_runs, wl_runs, "A_AZENITH_BALANCED", "C_ADAPTIVE_GAMING")
    assert not comp.comparable
    assert any("Transport mismatch" in w for w in comp.comparability_warnings)
    assert any("Battery/charging state mismatch" in w for w in comp.comparability_warnings)
    assert any("Sampling coverage asymmetry" in w for w in comp.comparability_warnings)


def test_condition_a_sensitivity_alignment_and_runwide_pooled_metrics():
    from garnet_perf_lab.adb_bridge import AdbDeviceManager
    from garnet_perf_lab.analyzer import summarize_run

    # Sensitivity 0.70 -> miss_threshold=0.045, p95_limit=8.333 * 1.182 = 9.85ms.
    # Build 20 intervals: 19 steady 8.33ms + 1 missed 11.0ms (missed_ratio = 5.0% > 4.5%, <= 8.0%).
    mgr = AdbDeviceManager("adb")
    sf_rows = ["===SF===", "8333333"]
    t_ns = 20_000_000_000
    for i in range(21):
        sf_rows.append(f"{t_ns - 16000000}\t{t_ns}\t{t_ns}")
        t_ns += 11_000_000 if i == 19 else 8_333_333

    block = sf_rows + [
        "===STAT===",
    ] + [f"cpu{c} 100 0 100 800 0 0 0" for c in range(8)] + [
        "===CPUFREQ===",
    ] + ["1800000"] * 8 + [
        "===CPUCAP===",
        "1958400", "1958400", "2400000", "2400000", "4", "2",
        "===GPU===",
        "45 %", "450 1000", "500000000", "940000000", "0",
        "===THERM===",
        "cpuss-0=60000", "gpuss-0=55000", "quiet_therm=37000",
        "===BATT===",
        "350", "85", "-1000000", "Discharging", "0",
        "===AZ===",
        "2", "running",
    ]
    s_gaming = mgr._parse_readonly_lines(block, 1000, "com.mobile.legends", 120, sensitivity=0.70)
    assert s_gaming.bottleneck != "stable"
    assert len(s_gaming.new_frame_intervals_ms) == 20

    # Reset and verify sensitivity=0.0 keeps 5.0% <= 8.0% stable
    mgr.reset_observer_state()
    s_zero = mgr._parse_readonly_lines(block, 1000, "com.mobile.legends", 120, sensitivity=0.0)
    assert s_zero.bottleneck == "stable"

    # Run-wide pooled intervals avoid overlapping-window dilution: 197x 8.33ms + 3x 25.0ms -> exact 1% low = 40.0 FPS and P99 = 25.0 ms
    runs_a = _load_fixture_runs("condition_a_azenith_only.json")
    raw_intervals = [8.333333] * 197 + [25.0, 25.0, 25.0]
    pooled_rec = BenchmarkRunRecord(
        run_id="pooled_test",
        condition="A_TEST",
        label="Pooled",
        started_ms=0,
        ended_ms=2000,
        game_package="com.mobile.legends",
        azenith_profile="balanced",
        target_fps=120,
        notes="",
        samples=runs_a[0].samples[:4],
        raw_frame_intervals_ms=raw_intervals,
    )
    rs = summarize_run(pooled_rec)
    assert rs is not None
    assert rs.raw_interval_count == 200
    assert abs(rs.low_1pct_fps - 40.0) < 0.2
    assert abs(rs.p99_ms - 25.0) < 0.1

    # Legacy record without raw intervals falls back cleanly
    legacy_rs = summarize_run(runs_a[0])
    assert legacy_rs is not None
    assert legacy_rs.raw_interval_count == 0
    assert legacy_rs.low_1pct_fps > 0.0
