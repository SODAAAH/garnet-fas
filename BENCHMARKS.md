# Benchmark Methodology & Results — Garnet FAS

**Device:** POCO X6 5G (`23122PCD1G`, `garnet`, Snapdragon 7s Gen 2, Adreno 710, Android 16 / LunarisAOSP 3.13, Linux `5.10.272-gki-gdac2fc1bc2d1`)  
**Game:** Mobile Legends: Bang Bang (`com.mobile.legends`, SurfaceFlinger `(BLAST)` layer, 120 Hz target)  
**AZenith State:** `5.3 (2049-56aa3446-Stellars-Beta)`, active profile `performance`, `thermalcore_enabled=false`  
**Harness:** `tools/run_abcd_benchmark.py` (2 repeated 25s runs per condition, 8s cool-down interval between conditions, followed by automatic restore to `monitoring_only` and a separate 5s Perfetto trace capture).

## 1. Controlled A/B/C/D Summary (`benchmarks/summary_20261212_223516.json`)

| Condition | Description | Runs (Windows) | Avg FPS | 1% Low FPS | 0.1% Low FPS | P50 / P95 / P99 (ms) | Missed Deadlines (%) | Variance ($\text{ms}^2$) | Avg / Max CPU (°C) | Avg GPU Temp (°C) | Avg Battery Drain | Daemon CPU / RSS |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **A. AZenith Alone** | `garnet-fasd` disabled; read-only ADB telemetry | 2 (54) | 119.82 | 114.49 | 114.49 | 8.33 / 8.35 / 8.52 | 0.15% | 0.102 | 63.7 / 70.9 | 57.6 | 1245 mA | 0.0% / 0 KB |
| **B. AZenith + Monitoring-Only** | `garnet-fasd` in `monitoring_only` | 2 (96) | 119.86 | 113.56 | 110.50 | 8.33 / 8.35 / 8.39 | 0.11% | 0.079 | 63.9 / 68.6 | 59.0 | 1240 mA | 5.88% / 5345 KB |
| **C. AZenith + Adaptive (Gaming)** | `uclamp` + `core_ctl` (gaming profile, no KGSL fight) | 2 (94) | 119.83 | 113.40 | 111.15 | 8.33 / 8.35 / 8.64 | 0.14% | 0.098 | 63.5 / 69.9 | 59.2 | 1216 mA | 6.01% / 5341 KB |
| **D. AZenith + Coordinated (Competitive)** | `uclamp` + `core_ctl` (competitive profile) | 2 (95) | 119.86 | 113.85 | 111.58 | 8.33 / 8.35 / 8.57 | 0.11% | 0.080 | 63.7 / 70.3 | 58.7 | 1209 mA | 6.17% / 5338 KB |

## 2. Automated Statistical Verdicts (`garnet_perf_lab/analyzer.py`)

- **B vs A (Monitoring Overhead):** **`NO MEANINGFUL CHANGE`** (`+0.04` avg FPS, `-0.93` 1% low FPS, `-0.13 ms` P99, `-0.04%` missed deadlines). Runtime memory stayed around `5.34 MB` RSS (`5345 KB`); `5.88%` single-core CPU overhead comes from spawning `dumpsys SurfaceFlinger --latency` every `250 ms` without degrading frame pacing.
- **C vs A (Adaptive Gaming):** **`NO MEANINGFUL CHANGE`** (`+0.01` avg FPS, `-1.09` 1% low FPS, `+0.12 ms` P99, `-0.01%` missed deadlines). Under AZenith Performance at `63.5–63.9 °C` CPU, baseline MLBB was already saturated near `120 FPS` (`0.11–0.15%` missed deadlines), so `FasController` kept `ControllerState::Stable` (`uclamp_min = 0`, `big_min_cpus = 2`) across all `94` windows without unnecessary boosting or power overhead (`1216 mA` vs `1245 mA`).
- **D vs A & D vs C (Coordinated Competitive):** **`NO MEANINGFUL CHANGE`**. Held `119.86 FPS`, `113.85 FPS` 1% low, `8.57 ms` P99, and `1209 mA` average draw.
- *Measurement Note:* Condition **A** (`adb_bridge.py`) reads `/sys/class/kgsl/kgsl-3d0/gpubusy` delta (`27.1%`), whereas Conditions **B–D** read `/sys/class/kgsl/kgsl-3d0/gpu_busy_percentage` (`65.8–70.2%`). Compare GPU utilization within **B–D**, not across the two sysfs interfaces.
- **Hardware Reports & Perfetto Trace:**
  - HTML Report: `benchmarks/comparison_report_20261212_223516.html`
  - Summary JSON: `benchmarks/summary_20261212_223516.json`
  - Separate 5s Perfetto `android.surfaceflinger.frametimeline` trace: `benchmarks/garnet_mlbb_ft_20261212_223516.pftrace` (`1,653,213` bytes; binary metadata indexed by `perfetto_importer.py`, exportable via `trace_processor_shell` for offline FrameTimeline slice inspection).

## 3. Adaptive Actuation & Thermal Protection Verification (Phase 6 Live Tests)

Separately verified live during variable teamfight / burst-load frames (`task-846` & `task-825`):
- When missed deadlines triggered `balanced_request` (`BalancedRequest_tier1_gpu1_big3`), `garnet-fasd` raised per-task `UnityMain` (`com.mobile.legends:UnityKillsMe`, `tid=10366`) `sched_setattr` `uclamp.min` `0 -> 320`, `/dev/cpuctl/top-app/cpu.uclamp.min` `0.00 -> 15.62`, `/dev/cpuctl/top-app/cpu.uclamp.latency_sensitive` `0 -> 1`, and `/sys/devices/system/cpu/cpu4/core_ctl/min_cpus` `2 -> 3`, while `/sys/class/kgsl/kgsl-3d0/devfreq/min_freq` remained strictly at `295000000` (respecting AZenith single-writer ownership).
- When `cpu_max_c` reached `78.4 °C`, `FasController` transitioned to `thermal_limited` (`thermal_limited_release`), released overrides, held through `77.4–75.7 °C` (`thermal_hysteresis_hold`), and exited only at `75.0 °C`.
- Switching back to `monitoring_only` or exiting game restored all controls cleanly to baseline and removed `/data/adb/garnet-fas/run/overrides_backup.json`.

## 4. Dedicated Scenario: EXTREME EFFECTS STRESS TEST (30-Minute Counterbalanced Protocol)

Separate from ordinary 5 × 180s gameplay benchmarking (`tools/run_abcd_benchmark.py`), [run_extreme_effects_stress_test.py](tools/run_extreme_effects_stress_test.py) implements the dedicated **EXTREME EFFECTS STRESS TEST** for MLBB 5-bot custom/practice Fanny wall/cable spam auto-clicker workloads under a strict **30-minute (`1800 s`) total wall-clock ceiling**:

- **Schedule (`20 min` active gameplay + `~7 min` switches/cooldowns + `~3 min` setup/restoration):**
  - `A_AZENITH_BALANCED`: 2 runs × 150 s (AZenith Balanced alone, `garnet-fasd` disabled)
  - `B_BALANCED_MONITORING`: 2 runs × 150 s (AZenith Balanced + FAS `monitoring_only`)
  - `C_ADAPTIVE_GAMING`: 2 runs × 150 s (AZenith Balanced + FAS `adaptive` Gaming; `allow_gpu_min_freq = false`)
  - `D_ADAPTIVE_COMPETITIVE`: 2 runs × 150 s (AZenith Balanced + FAS `adaptive` Competitive; `allow_gpu_min_freq = false`)
- **Counterbalanced Order:** Randomized Round 1 permutation followed by its exact mirror reverse in Round 2 (e.g. `B -> D -> A -> C -> C -> A -> D -> B`), equalizing mean thermal/time position (`4.5`) across all four conditions.
- **Metrics & Checks:** Per-run start/end `cpu_max_c`, `quiet_therm`, and `battery_c`; `cpu-0/1` utilization and frequencies; `Adreno 710` `gpu_busy_percentage` and frequency; `controller_state` & `bottleneck` splits (`cpu_bound`, `gpu_bound`, `combined_cpu_gpu`, `thermal_limited`); `uclamp_min` & `core_ctl` engagement; native `mi_thermald` frequency cap visibility; and automated post-test restoration verification to `monitoring_only`.
- **Statistical Scope Note:** Two independent runs per condition are suitable for a 30-minute preliminary stress test, not a definitive statistical conclusion.

### Observed Results (`benchmarks/extreme_effects/extreme_effects_summary_20261213_020444.json`)

- **Total Duration:** `26.43 min` (`1585.6 s` <= `1800.0 s` hard limit)
- **Order Executed:** `B#r1 -> D#r1 -> A#r1 -> C#r1 -> C#r2 -> A#r2 -> D#r2 -> B#r2`
- **Post-Test Rollback Verification:** `monitoring_only` restored; all hardware nodes matched exact pre-test baselines (`uclamp_min=0.00`, `uclamp_lat=0`, `core_ctl_min=2`, `kgsl_min_freq=295000000`, `backup_exists=NO`).

| Condition | Runs (Windows) | Avg FPS | 1% Low FPS | P95 / P99 (ms) | Missed % | CPU A55 / A78 (Big Cap) | GPU Util @ Freq | Avg CPU / GPU Temp (°C) | Avg Battery | Daemon CPU / RSS | Adaptive Active |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| **A. AZenith Balanced** | 2 (97) | 52.43 ± 0.99 | 39.00 ± 1.17 | 25.26 / 25.45 | 99.96% | 31.3% / 55.3% (1821 MHz) | 98.6% @ 940 MHz | 70.8 / 78.9 | 1461 mA | 0.0% / 0 KB | 0.0% |
| **B. Balanced + Monitoring** | 2 (369) | 52.50 ± 0.91 | 38.78 ± 0.63 | 25.08 / 25.28 | 100.00% | 10.8% / 54.6% | 98.8% @ 940 MHz | 68.1 / 77.7 | 1396 mA | 1.30% / 4384 KB | 0.0% |
| **C. Balanced + Adaptive Gaming** | 2 (370) | 52.82 ± 0.41 | 39.03 ± 0.03 | 25.08 / 25.10 | 99.99% | 16.7% / 44.1% (1783 MHz) | 98.9% @ 940 MHz | 67.5 / 77.6 | 1347 mA | 1.29% / 4314 KB | 0.0% |
| **D. Balanced + Adaptive Competitive** | 2 (366) | 52.60 ± 0.71 | 38.93 ± 0.10 | 25.08 / 25.14 | 99.99% | 9.9% / 54.3% (1902 MHz) | 98.9% @ 940 MHz | 68.0 / 77.7 | 1385 mA | 1.28% / 4380 KB | 0.0% |

- **Verdict (`B vs A`, `C vs A`, `D vs A`, `C vs D`):** **`NO MEANINGFUL CHANGE`** (comparable conditions, run-level `|t| <= 1.53`).
- **Bottleneck & Activation Findings:** Adreno 710 remained `98.6–98.9%` saturated at `940 MHz` max OPP with `gpuss` averaging `77.6–78.9 °C` (`> 74.0 °C` `gpu_warn_temp_c`), so Garnet FAS held `THERMAL_LIMITED` (`0.0%` adaptive CPU boost) across C and D. Under full GPU shader saturation at elevated GPU thermal load, avoiding unnecessary CPU boosting preserved thermal limits and avoided extra battery draw (`1347–1385 mA` vs `1461 mA`) without degrading frame pacing; because adaptive CPU states were not triggered (`0.0%`), this GPU-saturated test did not exercise CPU-bound adaptive escalation.
- **Reports:** [extreme_effects_report_20261213_020444.html](benchmarks/extreme_effects/extreme_effects_report_20261213_020444.html), [extreme_effects_summary_20261213_020444.json](benchmarks/extreme_effects/extreme_effects_summary_20261213_020444.json).

## 5. Dedicated Scenario: CPU-BOUND STRESS TEST (USB-C Primary, Normalized 750 ms Protocol)

To isolate and test **CPU-bound adaptive scheduling** without Adreno 710 GPU saturation or thermal warning lock:

- **Connection & Power Standard:** Physical USB-C ADB is mandatory primary (`allow_wireless_fallback = false`, never switching transport mid-benchmark), with identical cable/port power and explicit logging of `usb_online`, `battery_status`, battery current, and temperatures across A/B/C/D.
- **Normalized 750 ms Measurement Cadence:** Condition A uses a persistent `adb shell` stream with cached thermal zones and an `actual_present_ns`-deduplicated 120-frame rolling buffer matching `garnet-fasd` at fixed `750 ms` deadline ticks (`~195–200` samples per `150 s` run across all A/B/C/D conditions).
- **Simultaneous Bottleneck Signals:** `BottleneckSignals` (`gpu_saturated`, `cpu_saturated`, `little_saturated`, `thermal_warning`, `hw_thermal_throttled`) are logged independently alongside `ControllerState::ThermalLimited` safety priority so GPU/CPU saturation is never masked by thermal classification.
- **Pre-Benchmark Workload Gate (`tools/run_cpu_bound_stress_test.py --validate-only`):** Runs a `65 s` `monitoring_only` dry pass under reduced-graphics MLBB (`Smooth`/low shaders, shadows off, 120 Hz, 5 bots, Fanny wall/cable macro) confirming median GPU util `< 72%`, missed deadlines `>= 4.5%`, and `hw_throttled_pct == 0%` before starting A/B/C/D.
- **Strict Invariants:** `allow_gpu_min_freq = false`, unchanged thermal thresholds (`78.0 / 74.0 / 46.5 / 44.5 °C`), mandatory C/D adaptive activation check (`> 0%`), `<= 30 min` counterbalanced 2 × 150 s default schedule (with N=2 preliminary caveat), and automated restoration to `monitoring_only`.
