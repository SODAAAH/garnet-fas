# Garnet FAS v4.2.0 — Separate Controlled MLBB Benchmark Plans

All three plans share **one canonical primary frame-measurement pipeline** across all 6 conditions (`adb_bridge` Android 16 SurfaceFlinger `--latency` on the unwrapped `RequestedLayerState{...}(BLAST)#id` layer), using authenticated daemon IPC **only** for actuator state, read-back verification, thermal gates, and configuration provenance.

## Shared 6-Condition Matrix

| Code | Condition | `operating_mode` | `activation_tier` | `system_profile_mode` | `core_ctl` | `gpu_min_freq` | Optional Macros |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `A` | `A_FAS_DISABLED_RESIDENT` | `disabled` | `monitor_only` | `disabled` | `false` | `false` | N/A (daemon resident; NOT true Stock Android) |
| `B` | `B_MONITORING_ONLY` | `monitoring_only` | `monitor_only` | `gaming` | `false` | `false` | All `false` |
| `C` | `C_ADAPTIVE_CPU` | `adaptive` | `autonomous` | `gaming` | `false` | `false` | All `false` |
| `D1` | `D1_ADAPTIVE_BIG_CORE` | `adaptive` | `autonomous` | `gaming` | `true` | `false` | All `false` |
| `D2` | `D2_ADAPTIVE_GPU` | `adaptive` | `autonomous` | `gaming` | `false` | `true` | All `false` |
| `D3` | `D3_ADAPTIVE_BOTH` | `adaptive` | `autonomous` | `gaming` | `true` | `true` | All `false` |

---

## Plan A — CPU-Dominated Workload (`--workload cpu_bound`)

- **Goal:** Evaluate per-task `uclamp` (`C`) and `core_ctl` (`D1`).
- **Authoritative Workload Spec (User-Configured Second Pilot):**
  - Graphics: **LOWEST POSSIBLE SETTINGS** (every available graphics option at minimum)
  - Frame rate: **120 FPS**
  - Resolution: **Native device resolution** *(do not replace with a generic Low/Smooth preset or auto-modify graphics)*
  - Practice Mode, **1 bot**, repeatable Fanny cable-spamming auto-clicker sequence, fixed brightness, `120 Hz` refresh rate
- **Eligibility Gates:** `sensor_confidence == "measured"`, `thermal_zone == "normal"`, `gpu_util < 80%` (preferred; if higher, report actual bottleneck rather than assuming CPU-bound), `gpu_max_c < 65°C`, `gpu_thermal_pwrlevel == 0`, verified CPU pressure (`schedstat` / `psi` / critical-thread activity).
- **Thermal Qualification:** Pre-start `skin < 41°C`, `battery < 38°C`, `gpu < 55°C`, `gpu_pwrlevel == 0`, no active cooling.
- **Repeats / Cooldown:** `6` counterbalanced blocks × `90–120s` (or `2 × 60s` pilot), `20–30s` natural cooldown between runs.
- **Required Telemetry:** Canonical SF frame intervals (Avg FPS, 1% low, P50/P95/P99, missed %), CPU cluster util/freq, `schedstat`/PSI, `verified_uclamp_min`, `verified_uclamp_tids`, `actual_big_min_cpus`, temps, daemon CPU/RSS, `sf_diagnostics`.
- **Invalid-Run Rules:** `gpu_saturated` > 25% of windows, `thermal_limited`, `uclamp_readback_failed`, zero SF rows, or unverified restoration.

## Plan B — GPU-Dominated Workload (`--workload gpu_bound`)

- **Goal:** Evaluate adaptive KGSL `min_freq` (`D2`, `D3`) while keeping **all** thermal protections intact.
- **Workload:** Fanny Practice Mode cable-spamming stress scenario (high particle/overdraw load).
- **Eligibility Gates:** All 10 GPU gates (`kgsl_floor_available`, `allow_gpu_min_freq`, `autonomous`, `gaming`, `adaptive`, MLBB enabled, `thermal_pwrlevel == 0`, `thermal_zone == "normal"`, `gpu_max_c < 70.0°C`, coordinated KGSL ownership).
- **Thermal Qualification:** Start strictly cool (`gpu < 50°C`, `skin < 40°C`, `battery < 37°C`) so GPU stays `<70°C` during the run.
- **Repeats / Cooldown:** `4–6` counterbalanced blocks × `45–60s`, **`60–120s` natural cooldown** (or until `gpu < 52°C`).
- **Required Telemetry:** Canonical SF frame intervals, GPU util/freq/`thermal_pwrlevel`, `gpu_assist_status`, `gpu_applied_min_freq_hz`, `gpu_max_c` curve, thermal exclusions, `sf_diagnostics`.
- **Invalid-Run Rules:** `gpu_max_c >= 70°C`, `thermal_pwrlevel > 0`, `emergency_brake_active`, or `gpu_assist_status` in `disabled`/`unsupported`/`thermal_blocked`/`write_failed`. Distinguish GPU saturation from thermal throttling.

## Plan C — Normal Gameplay (`--workload normal`)

- **Goal:** Measure real-world MLBB player benefit without artificial stress loops.
- **Workload:** Comparable real matches or structured classic/brawl segments with fixed graphics preset, `120 Hz`, fixed brightness, and identical network.
- **Eligibility Gates:** Same `ConfigTransaction` baseline parity across `C/D1/D2/D3`, thermal nominal at start.
- **Repeats / Cooldown:** `6` counterbalanced blocks × `180s` (or `2 × 60s` pilot), `20–45s` natural cooldown between blocks.
- **Required Telemetry:** Canonical SF frame pacing, 1% low, P95/P99, CPU/GPU util & freq, thermal progression, battery SOC/status/`battery_power_dir` (wattage withheld while `inconsistent`), daemon CPU/RSS, `sf_diagnostics`.
- **Invalid-Run Rules:** Interrupted match, graphics/brightness change, USB disconnect, or failed restoration.

## Restoration Requirements (All Plans)

- `ConfigTransaction` captures exact original `general`, `hardware`, `macro_orch`, and `com.mobile.legends` game entry (`config_snapshot_hash`).
- Restores in `finally` with external-modification conflict protection and authenticated IPC read-back verification.
- Any restoration mismatch or conflict marks `benchmark_valid = false` (`exit 2`).
