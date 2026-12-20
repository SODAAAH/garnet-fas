# Safety & Resource Protection Policy — Garnet FAS (`v3.2.0`)

## 1. Hard Prohibitions

Garnet FAS **never**:
- Flashes or modifies boot, recovery, dtbo, or vendor partitions.
- Disables SELinux (`Enforcing` remains untouched).
- Disables, overrides, or bypasses `mi_thermald`, QTI thermal HAL, or AZenith ThermalCore (thermal deference is non-disableable).
- Writes to `/sys/class/thermal/thermal_zone*` or `/sys/class/thermal/cooling_device*`.
- Writes to `cpufreq/policy*/scaling_governor`, `scaling_min_freq`, or `scaling_max_freq` (neither for Stage 2 thermal capping nor for Lite Mode; `stage2_supported = false`).
- Uses `SIGSTOP`, `vm.drop_caches = 3`, `iostats = 0`, `wm size`, or full-time `performance` CPU governor locks.
- Modifies real-time scheduling policies (`SCHED_FIFO`/`SCHED_RR`), RT priorities, or `uclamp.max` (`sched_setattr` uses `0x08 | 0x10 | 0x20` exclusively).

## 2. Scoped Opt-In Controls (Strict Ownership & Restoration)

- **Live Standalone `macro_orch/` Engines:** All standalone orchestration controls (allowlisted WALT presets, UFS `read_ahead_kb`, BG contention, advisory `posix_fadvise` preload, Tier 1 `SCHED_OTHER` priority, `resetprop`-verified global HWUI, per-app ANGLE/DND/coupled refresh/GameManager downscale) execute exclusively through `JournalManager` under the strict gate: `OwnershipMode::Standalone && !disable_all_tweaks && ActivationTier >= Controlled && !error_safe_mode && active_system_profile != Disabled` plus hardware/ROM probe availability.
- **Permanently Locked/Excluded:** Display Saturation Override (`enable_saturation_override = false`), Smart Charge Guard (`charge_hold_enabled = false`, locked `Unsupported / Not Device Validated`), Thermal Stage 2 (`stage2_supported = false`), and Lite Mode Max-Freq Cap (`Unsupported — Shared Thermal Control Node`).
- **Low-Boost Scheduling Mode:** Reduces FAS-owned `uclamp.min` targets (`0.5×` profile max) and disables FAS GPU-floor lifting without touching `scaling_max_freq` or vendor thermal ceilings. Maximum-frequency Lite Mode is explicitly `Unsupported — Shared Thermal Control Node`.
- **Smart Charge Guard:** Strictly locked (`charge_hold_enabled = false`) with read-only node classification (`charge_control_limit` = µA current limit, NOT pass-through; `input_suspend` never auto-tested).

## 3. Crash-Consistent Two-Phase Recovery Journal (`recovery_journal.json`)

Every controlled write uses `/data/adb/garnet-fas/run/recovery_journal.json` (legacy `overrides_backup.json` is cleaned up cleanly during recovery):
1. **Two-Phase Pending/Confirmed Writes (7-Step Protocol):** Read live value → verify ownership (else `ExternalOverride` and abort) → persist `pending_write { previous_value, intended_value, generation }` atomically (`*.tmp` → `sync_all()` → `fs::rename`) → `fsync` parent dir (`/data/adb/garnet-fas/run`) → perform write → read back & verify → promote `intended_value` to `confirmed_value` and clear `pending_write`.
2. **Exact Value Representation:** `JournalValue` distinguishes `Absent`, `Present("")`, and `Present(non_empty)`. Android `settings` support exact absence deletion (`settings delete`); standard Android `setprop` cannot delete a property once set (`android_prop_supports_exact_absence() == false`).
3. **Compare-and-Restore & Paired Transactions:** Recovery restores `original_value` only when live value matches `confirmed_value` or either side of `pending_write` (or known intermediate pair states for `PairedAndroidSetting` ANGLE updates). Unknown external edits mark `ExternalOverride` and leave the external value untouched (relinquishing the entire ANGLE pair).
4. **Cross-Boot vs Same-Boot Recovery:** When `boot_id` changes, `PersistentProp`, `PersistentAndroidSetting`, and `PairedAndroidSetting` entries are compare-and-restored while stale ephemeral entries (`EphemeralSysfs`, `EphemeralThread`, `EphemeralProp`) are discarded. On same-boot recovery, `(pid, tid, proc_start_ticks, tid_start_ticks)` is verified before touching any thread.
5. **Idempotent Recovery & `ErrorSafeMode`:** Recovery transitions are journaled (`Recovering` → `Restored`) and idempotent across repeated invocations. A malformed or ambiguous recovery journal triggers **`ErrorSafeMode`**, **preserves the diagnostic file on disk**, halts restarts/actuation, and never performs blind writes.
6. **Fresh-Install Safety:** Defaults to `ActivationTier::MonitorOnly` with `disable_all_tweaks = false` (blocking new actuation while always permitting safety-critical restoration).

## 4. Bootloop, Supervision & Atomic Config Safety

- `post-fs-data.sh` + `service.sh` enforce a `BOOTCOUNT` guard (parsed safely as an integer, never sourced as shell code) that auto-disables the module after two incomplete boots.
- `service.sh` enforces single-supervisor locking (`supervisor.lock` + `supervisor.pid`), verifies `/proc/$pid/cmdline` before killing any process, clears stale `intentional_stop` before each daemon generation, executes idempotent `--restore-backup` on boot and after unexpected exits, halts restarts in `ErrorSafeMode` if recovery fails, and applies bounded exponential backoff (`2s -> 5s -> 15s -> 30s`, halting after `5` crashes in `5 min`).
- `uninstall.sh` stops the supervisor PID first (verified via cmdline) before stopping `garnet-fasd` so it cannot respawn during uninstall.
- Config updates and `--merge-config` upgrades use atomic replacement (`<file>.tmp.<pid>.<nanos>` + `sync_all` + rename) with timestamped backups (`*.bak.<ts>`).
- Root IPC uses a 256-bit `/dev/urandom` token (fail-closed TCP disable on error), loopback-only TCP bind, symlink-safe `O_NOFOLLOW` + FD-based `fchmod`/`fchown`/`fsetxattr` provisioning, bounded line reads, max `8` concurrent workers, auth failure throttling, and `SO_PEERCRED` peer UID verification on `fas.sock`.
