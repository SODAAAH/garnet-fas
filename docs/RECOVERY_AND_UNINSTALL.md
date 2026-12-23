# Recovery & Uninstall Guide — Garnet FAS (`v4.1.0`)

## Directories

- **KernelSU Module Install Directory (`id=garnet_fas`):** `/data/adb/modules/garnet_fas`
- **Runtime Data, Config & Recovery Directory:** `/data/adb/garnet-fas`

## Emergency Safe Disable

1. **From Garnet FAS Manager:** Open **System** → tap **Safe Disable & Restore Controls**. `garnet-fasd` immediately restores tracked per-task `uclamp.min` (`tracked_tids`), `macro_orch/` state, and journaled sysfs/cgroup/setting baselines from `recovery_journal.json`, and switches to `DISABLED`.
2. **From KernelSU Next Manager:** Disable **Garnet FAS** (creates `/data/adb/modules/garnet_fas/disable`) and reboot.
3. **Crash / `SIGKILL` Recovery:** On boot, unexpected crash, or uninstall, `garnet-fasd --restore-backup` runs idempotent two-phase recovery for `/data/adb/garnet-fas/run/recovery_journal.json` (`schema_version = 4`, preserving `recovery_journal.v3.bak` on migration) and read-only cleanup for legacy `overrides_backup.json`. Prior-boot and prior-instance `EphemeralThread` entries are retired without writes (single-daemon-lifetime scope). A corrupt, future-version, or failed journal enters **`ErrorSafeMode`**, preserves the file on disk for diagnostics, and halts actuation without blind writes.
4. **GameManager Transaction Recovery:** Incomplete `90% → 100%` GameManager downscale restorations persist durably under `/data/adb/garnet-fas/run/gm_transactions` and re-verify safely on startup.
5. **Migration Failure Safety:** If config migration fails during boot in `service.sh`, daemon launch is blocked so an unmigrated config cannot run.
6. **Automatic Bootloop Protection:** Two consecutive failed boots before `sys.boot_completed=1` trigger `post-fs-data.sh` to create `/data/adb/modules/garnet_fas/disable`.

## Complete Uninstall

1. In **KernelSU Next Manager**, mark **Garnet FAS** for removal and reboot.
2. `uninstall.sh` executes in order:
   - Stops the `service.sh` supervisor PID first (verified via `/proc/$pid/cmdline`) so it cannot respawn, then stops `garnet-fasd` cleanly (`SIGTERM`, then `SIGKILL` after bounded wait, cmdline-verified).
   - Runs `--restore-backup` to restore captured baselines safely.
   - Checks `/data/adb/garnet-fas/manager_owned`: **only** if this module originally installed `com.garnet.fas.manager`, removes it via `pm uninstall com.garnet.fas.manager` when PackageManager is ready. User-installed Manager APKs are preserved.
   - Removes `/data/data/com.garnet.fas.manager/files/ipc.token` and `/data/adb/garnet-fas`.
3. System thermal services (`mi_thermald`, QTI thermal HAL) and SELinux remain untouched.
