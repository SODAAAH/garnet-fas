# AZenith Audit Report

> **HISTORICAL DOCUMENT (2026-12-12) — Pre-`v4.0.0` research only.** AZenith integration was completely removed in Garnet FAS `v4.0.0`. Garnet FAS runs 100% standalone. Do **not** use as current setup instructions.

**Classification:** VERIFIED

## 1. Installed Release & Processes

- **Manager App:** `zx.azenith` (`versionName=5.3 (2049-56aa3446-Stellars-Beta)`, `versionCode=2049`)
- **KernelSU Module:** `/data/adb/modules/AZenith` (`id=AZenith`)
- **Running Daemons:**
  - `sys.azenith-service --run` (Rust native service, PID observed `25719`)
  - `sys.azenith-appmonitoring` (`app_process` Java companion `zx.azenith.AppMonitor`, PID observed `25690`)
- **Auxiliary Binaries (`/data/adb/modules/AZenith/system/bin/`):**
  - `sys.azenith-profilesettings` (Rust binary applying profile CPU/GPU/kernel/renderer tweaks)
  - `sys.azenith-rianixiathermalcore` (Rust binary for ThermalCore)
  - `sys.azenith-preferencedtweaks`
  - `sys.azenith-preloadbin`
  - `sys.azenith-utilityconf`

## 2. Configuration, Telemetry & IPC Files (`/data/adb/.config/AZenith/`)

- `API/current_profile`: `1` = Performance, `2` = Balanced, `3` = Eco Mode (currently `2`)
- `API/current_modes`: `1` = Auto/AI mode active
- `API/gameinfo`: `<pkg> <pid> <uid>\nTime: HH:MM:SS` when game active, else `NULL 0 0`
- `app_status`: `focused_app <pkg> <pid> <uid>`, `screen_awake`, `battery_saver`, `zen_mode`, `battery_level`, `is_charging`, `app_name`, `refresh_rate`, `max_refresh_rate`
- `gamelist/azenithApplist.json`: JSON map of managed games and per-game overrides (`com.mobile.legends` present with `"renderer": "skiavkthreaded"`, `"resolution_fps": "60"`)
- `debug/AZenith.log`: Structured event log showing game detection, profile transitions (`~50-126 ms` per transition), and screen power events.

## 3. Properties Observed

- `persist.sys.azenith.state = running`
- `persist.sys.azenithconf.AIenabled = 1`
- `persist.sys.azenithconf.SFL = 1`
- `persist.sys.azenithconf.thermalcore = 0` (currently disabled by user/default)
- `persist.sys.azenithconf.walttunes = 1`
- `persist.sys.azenithconf.renderer = skiavkthreaded`

## 4. Exact Hardware Nodes Touched by AZenith

Inspection of `sys.azenith-profilesettings` strings and live sysfs state confirms AZenith writes **on profile transitions**:
- `scaling_governor`, `scaling_min_freq`, `scaling_max_freq` under `/sys/devices/system/cpu/cpufreq/policy*/`
- `/sys/class/kgsl/kgsl-3d0/devfreq` (on Qualcomm)
- `/proc/sys/kernel/sched_*`, `/proc/sys/vm/*`, `/proc/sys/net/ipv4/tcp_*`, `/sys/kernel/debug/sched_features`
- `sys.azenith-rianixiathermalcore` writes `thermal-cpufreq-*`, `thermal-devfreq-*`, `cur_state` if `thermalcore=1`.

**Crucial Coexistence Finding:** AZenith does **not** continuously overwrite CPU/GPU nodes in a high-frequency loop (it applies profiles on state change), and it does **not** touch `/dev/cpuctl/top-app/cpu.uclamp.*`, per-task `sched_setattr` uclamp, or `cpu4/core_ctl/min_cpus`.
