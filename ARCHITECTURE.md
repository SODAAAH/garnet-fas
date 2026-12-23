# Garnet FAS — System Architecture (`v4.2.0` dev)

> **Version note:** Matches the current `v4.2.0` working tree (latest published GitHub release: `v4.1.0`). Full documentation index: [docs/README.md](docs/README.md).

## 1. Design Philosophy

`v4.2.0` runs the **100% standalone** closed-loop ADPF micro-scheduler with a dual-plane eBPF fast-plane submission window, runtime CPU-pressure gating (`/proc/<pid>/task/<tid>/schedstat` + `/proc/pressure/cpu`), multi-PID game-family tracking, decoupled `ThermalSupervisor` + undebounced Emergency Brake, live `JournalManager` (`recovery_journal.json` v4), fail-closed GameManager restoration, and full **Session History, Identification & Export** inside the 5-tab Android Manager.

## 2. System Diagram

```text
+-------------------------------------------------------------------------+
|        Garnet FAS Manager (5-Tab Compose UI) + Fail-Closed QS Tile      |
|   Monitor / Tune / Games / History / System  |  FasQuickTileService     |
+------------------------------------+------------------------------------+
                                     | Authenticated IPC (Unix / Loopback TCP)
+------------------------------------v------------------------------------+
|                    garnet-fasd v4.2.0 (Rust Daemon)                     |
|      Supervised by service.sh (fail-closed migration + ErrorSafeMode)   |
|                                                                         |
|  +-----------------+  +--------------------+  +----------------------+  |
|  | Discovery       |  | Control & Safety   |  | 3-Tier Frame Sense   |  |
|  | - multi-PID fam |  | - ActivationTier   |  | - dual_plane_ebpf    |  |
|  | - policy*/KGSL  |  | - SystemProfileMode|  | - sf --latency       |  |
|  | - schedstat/PSI |  | - ThermalSupervisor|  | - sf --timestats     |  |
|  | - Screen/UA obs |  | - Emergency Brake  |  | - Producer Lock      |  |
|  +--------+--------+  +---------+----------+  +----------+-----------+  |
|           |                     |                        |              |
|           +---------------------+------------------------+              |
|                                 |                                       |
|  +------------------------------v------------------------------------+  |
|  |  Session Recorder & History (53-col CSV, Cursor Pagination,       |  |
|  |  1-byte Header Schema Probe, Chunked Export & Log Redaction)      |  |
|  +------------------------------+------------------------------------+  |
|                                 |                                       |
|  +------------------------------v------------------------------------+  |
|  |  Two-Phase Recovery Journal (v4) + Durable GameManager Tx         |  |
|  |  Thermal Zones (zero scaling_max_freq) + Opt-In Macro Orch (off)  |  |
|  +-------------------------------------------------------------------+  |
+-------------------------------------------------------------------------+
```

## 3. Non-Negotiable Boundaries
- **100% Standalone:** Runs independently with zero companion-module runtime integration, coexistence modes, or external adapters.
- **Zero `scaling_max_freq` writes** anywhere (`stage2_supported = false`).
- **Fail-closed CPU-bound gate:** No `CpuBound` escalation when verified pressure evidence is missing, stale, or incomplete.
- **Distinct Emergency Brake:** Immediate undebounced brake on verified cooling throttling, `gpu.thermal_pwrlevel > 0`, critical temps, or unavailable mandatory sensors.
- **Bounded interaction observer:** Private Unix process-group cleanup on timeout/normal exit, checked `fcntl` nonblocking stdout, `2 s` timeout / `256 KiB` cap / `3 s` join limit, Bionic AArch64 `SigInfo` `#[repr(C, align(8))]`.
- **Fail-closed Quick Settings Tile:** Never reports `STATE_ACTIVE` when disabled, monitoring-only, paused, Emergency Brake, `ErrorSafeMode`, or snapshot unavailable.
- **Safety-neutral recording modes:** Changing between `Off`, `Manual`, and `Auto (Opt-in)` never alters `operating_mode` or `activation_tier`.
