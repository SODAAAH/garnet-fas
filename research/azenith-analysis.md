# AZenith Technical Analysis & Integration Strategy

> **HISTORICAL DOCUMENT (Pre-`v4.0.0`).** AZenith integration was completely removed in Garnet FAS `v4.0.0`. Garnet FAS runs 100% standalone. Preserved for engineering history only.

**Reference:** `https://github.com/Liliya2727/AZenith` + On-device `AZenith 5.3 (2049-56aa3446-Stellars-Beta)`

## 1. Architecture Observed on Device

AZenith consists of two persistent processes and modular helper binaries:
1. **`sys.azenith-appmonitoring`** (`app_process` executing `zx.azenith.AppMonitor`):
   - Writes focused app, PID, UID, screen awake, battery saver, battery level, charging state, and display refresh rate to `/data/adb/.config/AZenith/app_status` and `background_apps`.
2. **`sys.azenith-service --run`** (native Rust daemon):
   - Watches `app_status`, `API/`, and `azenithApplist.json` using inotify / event polling.
   - Invokes `sys.azenith-profilesettings` on profile transitions (`1`=Performance, `2`=Balanced, `3`=Eco).
   - Writes current state to:
     - `/data/adb/.config/AZenith/API/current_profile`
     - `/data/adb/.config/AZenith/API/current_modes`
     - `/data/adb/.config/AZenith/API/gameinfo`
     - Android properties `persist.sys.azenith.*` and `persist.sys.azenithconf.*`.

## 2. Responsibility Boundary

| Capability | Owner | Notes |
|---|---|---|
| Baseline Profile (Performance/Balanced/Eco) | AZenith | Garnet FAS reads `API/current_profile` & `API/current_modes`; never overrides AZenith's profile choice |
| ThermalCore (`sys.azenith-rianixiathermalcore`) | AZenith / Vendor | Garnet FAS defers completely; enters `THERMAL_LIMITED` if thermal zones or cooling devices throttle |
| Game List & Renderer (`azenithApplist.json`) | AZenith + Garnet FAS | Garnet FAS reads AZenith's game detection (`API/gameinfo` + `app_status`) to avoid duplicate foreground polling |
| Frame Timing & Bottleneck Analysis | **Garnet FAS** | AZenith has no live SurfaceFlinger/uprobe frame-time loop on `garnet` |
| Per-Task Uclamp & `core_ctl` / Coordinated GPU Floor | **Garnet FAS** | Zero writer overlap with AZenith (`profilesettings` only applies once per transition and does not touch `uclamp` or `core_ctl/min_cpus`) |

## 3. Graceful Degradation

- If AZenith is stopped, disabled, or uninstalled, Garnet FAS falls back to its own `dumpsys window` / `/proc` foreground check and remains fully functional.
- If Garnet FAS is stopped or uninstalled, all Uclamp / `core_ctl` / KGSL overrides are restored to pre-session values, leaving AZenith completely undisturbed.
