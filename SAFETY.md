# Safety & Resource Protection Policy — Garnet FAS (`v4.2.0` dev)

> **Version note:** Matches the current `v4.2.0` working tree (latest published GitHub release: `v4.1.0`). All hard prohibitions below also apply to `v4.0.0` and `v4.1.0`.

## 1. Hard Prohibitions

Garnet FAS **never**:
- Flashes or modifies boot, recovery, dtbo, or vendor partitions.
- Disables SELinux (`Enforcing` remains untouched).
- Disables, overrides, or bypasses `mi_thermald` or QTI thermal HAL.
- Writes to `/sys/class/thermal/thermal_zone*` or `/sys/class/thermal/cooling_device*`.
- Writes to `cpufreq/policy*/scaling_governor`, `scaling_min_freq`, or `scaling_max_freq` (`stage2_supported = false`).
- Uses `SIGSTOP`, `vm.drop_caches = 3`, `iostats = 0`, `wm size`, `wm density`, or `am force-stop`.
- Modifies real-time scheduling policies (`SCHED_FIFO`/`SCHED_RR`), RT priorities, or `uclamp.max` (`sched_setattr` uses `0x08 | 0x10 | 0x20` exclusively).

## 2. Standalone Architecture & Scoped Opt-In Controls

- **100% Standalone (`v4.0.0+`):** Runs completely independently with no companion-module coexistence hooks or external control adapters.
- **Safe Defaults & Legacy Migration:** Fresh installs and upgrades from pre-`v4` configs enforce `operating_mode = "monitoring_only"`, `activation_tier = "monitor_only"`, and disable all optional performance/D+ flags before daemon launch.
- **Emergency Brake (Undebounced):** Immediately halts boost escalation and restores baseline `uclamp.min` on verified CPU/GPU cooling throttling, `gpu.thermal_pwrlevel > 0`, critical temperatures, or unavailable mandatory safety sensors. Warning thresholds never trigger `ThermalLimited`.
- **Fail-Closed CPU Pressure Gate:** Coarse utilization heuristics cannot produce CPU-bound escalation; verified `schedstat` and `/proc/pressure/cpu` delta evidence is required.
- **GameManager Fail-Closed Restoration:** Full outer AOSP bracket validation, flat `Current mode` parsing, explicit `Use Angle: false` preservation, unknown-active-mode broad-reset blocking, and crash-durable transaction directory sync.
- **Permanently Locked/Excluded:** Display Saturation Override (`enable_saturation_override = false`), Smart Charge Guard (`charge_hold_enabled = false`), Thermal Stage 2 (`stage2_supported = false`), and Lite Mode Max-Freq Cap.
- **Promotion-Only Thread Priority (`v4.2.0` dev):** Optional Tier 1 thread-priority tuning raises only `SCHED_OTHER` threads worse than `nice -6` and leaves threads already at higher priority (such as `-10`, `-8`, `-7`, `-6`) untouched.
- **Capability-Gated Opt-In Assists (`v4.2.0` dev):** Big-core CPU assist (`allow_core_ctl_min_cpus`) and GPU frequency assist (`allow_gpu_min_freq`) stay `false` by default and refuse to enable when hardware support is missing.

## 3. Crash-Consistent Two-Phase Recovery Journal (`recovery_journal.json`)

- Uses `/data/adb/garnet-fas/run/recovery_journal.json` (`schema_version = 4`, atomic `v3` backup preserved at `recovery_journal.v3.bak`).
- **7-Step Protocol:** Read live → verify ownership (else `ExternalOverride`) → persist `pending_write` atomically → `fsync` parent dir → write → read back & verify → confirm.
- **Idempotent Recovery & `ErrorSafeMode`:** Malformed, future-version, or failed journals preserve diagnostics on disk and enter `ErrorSafeMode` without blind writes.

## 4. Bootloop, Supervision, Observer & Export Safety

- `post-fs-data.sh` + `service.sh` enforce a `BOOTCOUNT` guard (auto-disables after 2 incomplete boots), single-supervisor locking, cmdline-verified kills, fail-closed config migration before launch, and bounded crash-loop backoff.
- Interaction observer enforces `2 s` subprocess timeout, `256 KiB` output cap, checked `fcntl` nonblocking stdout, private process-group descendant cleanup on timeout and normal exit, `3 s` join limit, and NDK-verified Bionic AArch64 `SigInfo` `#[repr(C, align(8))]`.
- Root IPC uses a 256-bit `/dev/urandom` token, loopback-only TCP bind, `O_NOFOLLOW` provisioning, bounded reads, max `8` concurrent workers, auth throttling, and `SO_PEERCRED` verification on `fas.sock`.
- Single-session **Share ZIP** validates ZIP integrity, grants read permissions via `ClipData` + `FLAG_GRANT_READ_URI_PERMISSION` on both send and chooser intents over `FileProvider` (`cache/exports/`), and **Share Log** applies defensive token redaction with explicit global-log disclosure.
