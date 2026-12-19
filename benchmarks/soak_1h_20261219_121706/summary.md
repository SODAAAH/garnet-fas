# Garnet FAS v3.0.3 — 1-Hour Live Gaming Soak Test

- **Completed:** 2026-12-19T12:54:59+08:00
- **Duration:** 2259.7 s (37.66 min) / target 3600 s
- **Samples:** 2260 total, 2253 active gameplay
- **Daemon PIDs:** [4603] (restarts: 0)
- **Reconnects / Poll Errors:** 0 / 0
- **Daemon RSS:** start=4892 KB, avg=4888 KB, max=5092 KB, 30s-avg drift=-26.1 KB
- **Daemon CPU:** avg=5.96%, max=15.90%
- **Journal Error-Safe Mode Seen:** False

## Active Games
- `com.mobile.legends`: 100.0% of samples | 146892 frames | avg 100.47 FPS | 1% low 12.68 | 0.1% low 4.33 | P50/P95/P99 8.34/16.68/25.01 ms

## Controller States & Bottlenecks
- **Controller:** {'thermal_limited': 98.63, 'cpu_request': 0.44, 'balanced_request': 0.35, 'observing': 0.22, 'recovery': 0.18, 'stable': 0.09, 'gpu_request': 0.09}
- **Bottleneck:** {'thermal_limited': 98.63, 'stable': 0.49, 'cpu_bound': 0.44, 'combined_cpu_gpu': 0.35, 'gpu_bound': 0.09}
- **Simultaneous Flags:** {'hw_thermal_throttled': 85.8, 'gpu_saturated': 59.78, 'cpu_saturated': 42.21, 'single_core_saturated': 18.19, 'little_saturated': 4.34, 'thermal_warning': 3.72}
- **Observer Backend:** {'surfaceflinger_latency': 99.82, 'surfaceflinger_timestats': 0.18}
- **Actuation (% of active):** {'applied_uclamp_gt_0': 1.07, 'clamped_tids_gt_0': 1.07, 'actual_big_min_cpus_gt_2': 0.84, 'predictive_taper_active': 0.67, 'tdp_conservation_active': 0.09, 'anti_bounce_hold_active': 0.0, 'power_budget_heuristic_active': 0.09, 'gpu_min_freq_set_any_sample': 0.0}

## Thermals, Power & Caps
- **CPU Max (°C):** {'count': 2260, 'min': 51.2, 'avg': 64.379, 'max': 80.8}
- **GPU Max (°C):** {'count': 2260, 'min': 50.9, 'avg': 63.201, 'max': 77.7}
- **Skin (°C):** {'count': 2260, 'min': 44.06, 'avg': 44.937, 'max': 45.867}
- **Battery (°C):** {'count': 2260, 'min': 39.9, 'avg': 40.415, 'max': 40.9} | 38% → 23% | statuses={'Charging': 2260}
- **Vendor Caps:** {'big_max_capped=1497MHz/2400MHz': 71.95, 'big_max_capped=1651MHz/2400MHz': 2.96, 'big_max_capped=2054MHz/2400MHz': 2.35, 'big_max_capped=1900MHz/2400MHz': 2.3, 'big_max_capped=2112MHz/2400MHz': 1.86, 'big_max_capped=2208MHz/2400MHz': 1.55, 'big_max_capped=2304MHz/2400MHz': 1.42, 'big_max_capped=1344MHz/2400MHz': 0.62, 'big_max_capped=1190MHz/2400MHz': 0.44, 'big_max_capped=960MHz/2400MHz': 0.35}

## Errors & Log Anomalies
- **Daemon `last_error` values:** None
- **Anomalous log lines:** 1
  - `[1797653262][WARN][ebpf] eBPF watchdog triggered (ebpf_watchdog_zero_events_1500ms); promoting SurfaceFlinger`
