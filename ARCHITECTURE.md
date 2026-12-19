# Garnet FAS — System Architecture (`v3.1.0`)

## 1. Design Philosophy

`v3.1.0` runs the closed-loop Universal ADPF micro-scheduler with a real eBPF fast-plane submission window, hardened root IPC security, fail-closed `OwnershipMode` enforcement, and locked single-supervisor lifecycle. `macro_orch/` actuation helpers and `journal.rs` runtime hooks are implemented as tested library modules and scheduled for live runtime wiring in `v3.2.0`; live CPU/GPU/`core_ctl` overrides currently use `SysfsSnapshotGuard` + `overrides_backup.json` (with allowlist-validated recovery) while `--restore-backup` recovers both `recovery_journal.json` and legacy backups.

## 2. System Diagram

```
+-------------------------------------------------------------------------+
|         Garnet FAS Manager (4-Tab Swiss UI) + Non-Active QS Tile        |
|        Monitor  /  Tune  /  Games  /  System  |  FasQuickTileService    |
+------------------------------------+------------------------------------+
                                     | Foreground-Only Auth IPC (TCP/Unix)
+------------------------------------v------------------------------------+
|                    garnet-fasd v3.1.0 (Rust Daemon)                     |
|           Supervised by service.sh (2->5->15->30s, ErrorSafeMode)       |
|                                                                         |
|  +-----------------+  +--------------------+  +----------------------+  |
|  | Discovery       |  | Two-Axis Control   |  | 3-Tier Frame Sense   |  |
|  | - mountinfo CG  |  | - ActivationTier   |  | - dual_plane_ebpf    |  |
|  | - policy*/KGSL  |  | - SystemProfileMode|  | - sf --latency       |  |
|  | - ScreenState   |  | - AutoProfileFsm   |  | - sf --timestats     |  |
|  | - OwnershipMode |  | - ADPF PID + OPP   |  | - 30..120 Ladder     |  |
|  +--------+--------+  +---------+----------+  +----------+-----------+  |
|           |                     |                        |              |
|           +---------------------+------------------------+              |
|                                 |                                       |
|  +------------------------------v------------------------------------+  |
|  |      Two-Phase Write-Ahead Recovery Journal (7-Step Protocol)     |  |
|  |  read -> verify -> pending_write -> fsync dir -> write ->         |  |
|  |  readback -> confirm  |  PairedAndroidSetting  |  Cross-boot      |  |
|  +------------------------------+------------------------------------+  |
|                                 |                                       |
|  +------------------------------v------------------------------------+  |
|  |  Thermal Stage 0/1/3 (Zero scaling_max_freq Writes) + Macro Orch  |  |
|  |  ANGLE | Global HWUI | GameManager | Saturation(lock) | WALT/UFS  |  |
|  |  ChargeGuard(lock) | Preload(advisory) | BG Contention | Priority |  |
|  +-------------------------------------------------------------------+  |
+-------------------------------------------------------------------------+
```

## 3. Non-Negotiable Boundaries
- **Zero `scaling_max_freq` writes** anywhere (neither thermal Stage 2 nor Lite Mode).
- **Thermal protection permanently enforced** (`Stage 0 Nominal`, `Stage 1 PredictiveSoftTaper`, `Stage 3 HardThermalLimited`; `stage2_supported = false`).
- **Two-axis independence**: `SystemProfileMode::Auto` never promotes `ActivationTier`.
- **Fail-closed ownership**: `OwnershipMode::UnknownOwnership` blocks conflicting KGSL writes inside `HardwareArbiter::apply_v3` identically to `Coexistence`.
- **Hardened scheduling**: `sched_setattr 0x38` only; `allow_cgroup_uclamp = false` on `top-app`.
- **Fresh-install safety & error handling**: defaults to `ActivationTier::MonitorOnly` with `disable_all_tweaks = false`; malformed/failed journal recovery preserves diagnostic evidence on disk and enters `ErrorSafeMode`.
- **Non-active Quick Settings Tile**: `FasQuickTileService` (no `ACTIVE_TILE` meta-data) cycles `SystemProfileMode` without promoting `ActivationTier`.
