# AZenith Integration & Standalone Ownership (`v3.2.0` — Historical Archive)

> **HISTORICAL / ARCHIVED — Original version: `v3.2.0` (2026-12-20). Removed in `v4.0.0`.** All AZenith runtime integration, `OwnershipMode`, adapters, shell probes, config sections, and Manager UI cards were completely removed in Garnet FAS `v4.0.0`. Garnet FAS runs **100% standalone**. Do **not** use this document as current setup or operating instructions.

**Target AZenith Release (Coexistence Reference):** `5.3 (2049-56aa3446-Stellars-Beta)` (`zx.azenith`, `/data/adb/modules/AZenith`)

## 1. Standalone vs Coexistence Ownership

- **Standalone (`OwnershipMode::Standalone`):** Garnet FAS `v3.0.0` operates independently **without** requiring AZenith. Zero positive AZenith signals and zero probe errors allow opt-in standalone controls under `ActivationTier >= Controlled`.
- **Coexistence (`OwnershipMode::Coexistence`):** When AZenith is detected (module dir without `disable`, `persist.sys.azenith.state=running`, active `sys.azenith-service` / `sys.azenith-appmonitoring` process, or recent API timestamps), conflicting macro and KGSL writers are blocked automatically.
- **Ambiguous (`OwnershipMode::UnknownOwnership`):** Probe errors fail closed, blocking conflicting macro and KGSL writers identically to `Coexistence`.

## 2. Resource Ownership Matrix (`v3.0.0`)

| Hardware Control | `v3.2.0` Standalone Behavior | Coexistence / UnknownOwnership |
|---|---|---|
| CPUFreq Governor | **Untouched** (read-only telemetry) | Untouched |
| `scaling_min_freq` | **Untouched** | Untouched |
| `scaling_max_freq` | **Untouched** (zero writes; Stage 2 & Lite freq cap unsupported) | Untouched |
| Probed WALT Tunables | **Live opt-in** (allowlisted keys only, `MacroOrchestrator` + `JournalManager`, released on `ThermalLimited`) | Blocked |
| Kernel Scheduler & VM Sysctls | **Untouched** | Untouched |
| Per-task `uclamp.min` (`sched_setattr 0x38`) | **FAS-owned**, verified TIDs only (`uclamp.max` untouched) | FAS-owned, verified TIDs only |
| `core_ctl/min_cpus` | **Probed & gated** FAS control (big cluster `2..4`) | Probed & gated FAS control |
| KGSL `devfreq/min_freq` | **Opt-in** (`allow_gpu_min_freq = false`), strict `Autonomous + Standalone + Nominal + <70°C + verified OPPs` gates | Blocked |
| Thermal Zones & Cooling Devices | **Never modified** (Stage 0/1/3 thermal control; non-disableable) | Never modified |
| Smart Charge Bypass | **Unsupported until hardware validation** (locked read-only) | Locked read-only |
| Broad `top-app` Cgroup `uclamp` | **Disabled by default** (`allow_cgroup_uclamp = false`) | Disabled by default |

## 3. Legacy AZenith Read-Only Telemetry (Compatibility Only)

Legacy AZenith profile/API polling is **read-only compatibility behavior** and is **not** required for standalone operation:

| File / Property | Meaning | Usage in Garnet FAS |
|---|---|---|
| `/data/adb/.config/AZenith/API/current_profile` | `1`=Performance, `2`=Balanced, `3`=Eco | Exposed in UI; `Eco` halves boost ceilings when `respect_azenith_profile = true` |
| `/data/adb/.config/AZenith/API/current_modes` | `1`=Auto/AI, `0`=Manual | Internal telemetry (AZenith UI removed in `v3.0.1`) |
| `/data/adb/.config/AZenith/API/gameinfo` | `<pkg> <pid> <uid>` | Fast foreground game hint |
| `/data/adb/.config/AZenith/app_status` | `focused_app`, `refresh_rate`, `battery_level`, `is_charging` | Display/power context |
| `persist.sys.azenith.state` | `running` / `stopped` | Multi-signal ownership probe |
| `persist.sys.azenithconf.thermalcore` | `0` / `1` | ThermalCore awareness (always respected) |
