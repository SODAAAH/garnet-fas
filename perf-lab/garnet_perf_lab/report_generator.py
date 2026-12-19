from __future__ import annotations

from dataclasses import asdict
import html
import json
import os
from typing import Dict, List, Optional

from .analyzer import AnalysisComparison, ConditionSummary, samples_to_dataframe
from .models import BenchmarkRunRecord


def export_run_csv(run: BenchmarkRunRecord, out_path: str) -> str:
    df = samples_to_dataframe(run.samples)
    df.to_csv(out_path, index=False)
    return out_path


def export_run_json(run: BenchmarkRunRecord, out_path: str) -> str:
    payload = {
        "run_id": run.run_id,
        "condition": run.condition,
        "label": run.label,
        "started_ms": run.started_ms,
        "ended_ms": run.ended_ms,
        "game_package": run.game_package,
        "azenith_profile": run.azenith_profile,
        "target_fps": run.target_fps,
        "transport_type": run.transport_type,
        "interrupted": run.interrupted,
        "interruption_reason": run.interruption_reason,
        "power_condition": run.power_condition,
        "notes": run.notes,
        "raw_frame_intervals_ms": run.raw_frame_intervals_ms,
        "samples": [asdict(s) for s in run.samples],
    }
    with open(out_path, "w", encoding="utf-8") as f:
        json.dump(payload, f, indent=2)
    return out_path


def export_comparison_html(
    summaries: Dict[str, Optional[ConditionSummary]],
    comparisons: List[AnalysisComparison],
    perfetto_refs: List[str],
    out_path: str,
) -> str:
    rows_html = ""
    run_rows_html = ""
    for cond, s in summaries.items():
        if s is None:
            continue
        batt_str = f"{s.avg_battery_current_ma:.0f} mA" if s.avg_battery_current_ma is not None else "N/A"
        rows_html += f"""
        <tr>
          <td>{html.escape(cond)}</td>
          <td>{s.run_count} ({s.total_samples})</td>
          <td>{s.avg_fps:.2f} (+/-{s.sd_avg_fps:.2f})</td>
          <td>{s.low_1pct_fps:.2f} (+/-{s.sd_low_1pct_fps:.2f})</td>
          <td>{s.low_0_1pct_fps:.2f}</td>
          <td>{s.p95_ms:.2f} ms</td>
          <td>{s.p99_ms:.2f} (+/-{s.sd_p99_ms:.2f}) ms</td>
          <td>{s.missed_deadline_pct:.2f}%</td>
          <td>{s.avg_cpu_temp_c:.1f} / {s.max_cpu_temp_c:.1f} C</td>
          <td>{batt_str}</td>
          <td>{s.avg_daemon_cpu_pct:.2f}% / {s.avg_daemon_rss_kb:.0f} KB (Adapt {s.avg_adaptive_active_pct:.0f}% | GPU {s.avg_gpu_util_pct:.0f}% @ {s.avg_gpu_freq_mhz:.0f}MHz)</td>
        </tr>"""
        for rs in s.run_summaries:
            run_rows_html += f"""
        <tr>
          <td>{html.escape(rs.run_id)}</td>
          <td>{html.escape(cond)}</td>
          <td>{rs.avg_fps:.2f} / {rs.low_1pct_fps:.2f}</td>
          <td>{rs.p95_ms:.2f} / {rs.p99_ms:.2f} ms ({rs.missed_deadline_pct:.2f}%)</td>
          <td>{rs.avg_cpu_little_pct:.0f}% / {rs.avg_cpu_big_pct:.0f}% (cap {rs.avg_big_max_mhz:.0f}MHz)</td>
          <td>{rs.avg_gpu_util_pct:.0f}% @ {rs.avg_gpu_freq_mhz:.0f}MHz</td>
          <td>CPU {rs.start_cpu_temp_c:.1f}->{rs.end_cpu_temp_c:.1f}C | Skin {rs.start_skin_temp_c:.1f}->{rs.end_skin_temp_c:.1f}C | Batt {rs.start_battery_temp_c:.1f}->{rs.end_battery_temp_c:.1f}C</td>
          <td>Adapt {rs.adaptive_active_pct:.1f}% (Uclamp>{0}: {rs.uclamp_nonzero_pct:.1f}%, CoreCtl: {rs.big_floor_boosted_pct:.1f}%)</td>
          <td>Primary[CPU:{rs.cpu_bound_pct:.0f}% GPU:{rs.gpu_bound_pct:.0f}% Comb:{rs.combined_bound_pct:.0f}% Therm:{rs.thermal_limited_pct:.0f}%] | Signals[GpuSat:{rs.gpu_saturated_pct:.0f}% CpuSat:{rs.cpu_saturated_pct:.0f}% ThermWarn:{rs.thermal_warning_pct:.0f}% HwThrot:{rs.hw_throttled_pct:.0f}%] ({html.escape(rs.transport_type)} / {html.escape(rs.battery_status)})</td>
        </tr>"""

    comp_html = ""
    for c in comparisons:
        findings_li = "".join(f"<li>{html.escape(f)}</li>" for f in c.findings)
        warns_li = "".join(f"<li style='color:#E59A2E'>{html.escape(w)}</li>" for w in c.comparability_warnings)
        comp_html += f"""
        <div class='card'>
          <h3>{html.escape(c.candidate_condition)} vs {html.escape(c.baseline_condition)} &mdash; <span class='verdict'>{html.escape(c.verdict)}</span></h3>
          <ul>{warns_li}{findings_li}</ul>
        </div>"""

    refs_html = "".join(f"<li><code>{html.escape(r)}</code></li>" for r in perfetto_refs) or "<li>None attached</li>"

    doc = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8"/>
<title>Garnet FAS Benchmark Report</title>
<style>
  body {{ font-family: Segoe UI, sans-serif; background:#0B0D11; color:#ECEFF4; margin:24px; }}
  h1,h2,h3 {{ color:#ECEFF4; }}
  table {{ width:100%; border-collapse:collapse; margin:16px 0; font-size:13px; }}
  th,td {{ border:1px solid #242936; padding:8px 10px; text-align:left; }}
  th {{ background:#13161D; color:#9BA5B5; }}
  .card {{ background:#13161D; border:1px solid #242936; padding:14px; margin:12px 0; border-radius:8px; }}
  .verdict {{ color:#E03E4E; }}
</style>
</head>
<body>
  <h1>Garnet FAS Performance Lab &mdash; Benchmark Report</h1>
  <p>Target: POCO X6 5G (garnet) | Game: Mobile Legends: Bang Bang</p>
  <p style='color:#9BA5B5; font-size:12px;'>Statistical methodology: each independent gameplay run is treated as one experimental unit (mean +/- SD and Welch t across runs, not correlated within-run frames).</p>
  <h2>Condition Summary</h2>
  <table>
    <thead>
      <tr>
        <th>Condition</th><th>Runs (Windows)</th><th>Avg FPS</th><th>1% Low</th><th>0.1% Low</th>
        <th>P95</th><th>P99</th><th>Missed %</th><th>CPU Avg/Max</th><th>Battery Current</th><th>Daemon CPU / RSS</th>
      </tr>
    </thead>
    <tbody>{rows_html}</tbody>
  </table>
  <h2>Per-Run Breakdown &amp; Thermal Progression</h2>
  <table>
    <thead>
      <tr>
        <th>Run ID</th><th>Condition</th><th>Avg / 1% Low FPS</th><th>P95 / P99 (Missed %)</th>
        <th>CPU A55 / A78</th><th>GPU Util @ Freq</th><th>Start &rarr; End Temps</th>
        <th>Controller &amp; Actuation</th><th>Bottleneck Split</th>
      </tr>
    </thead>
    <tbody>{run_rows_html}</tbody>
  </table>
  <h2>Statistical Comparisons &amp; Verdicts</h2>
  {comp_html}
  <h2>Perfetto Trace References</h2>
  <ul>{refs_html}</ul>
</body>
</html>"""
    os.makedirs(os.path.dirname(os.path.abspath(out_path)), exist_ok=True)
    with open(out_path, "w", encoding="utf-8") as f:
        f.write(doc)
    return out_path
