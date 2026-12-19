# Recovery & Uninstall Guide — Garnet FAS (`v3.1.2`)

## Directories

- **KernelSU Module Install Directory (`id=garnet_fas`):** `/data/adb/modules/garnet_fas`
- **Runtime Data, Config & Recovery Directory:** `/data/adb/garnet-fas`

## Emergency Safe Disable

1. **From Garnet FAS Manager:** Open **System** tab → tap **Safe Disable & Restore Controls**. `garnet-fasd` immediately restores all tracked per-task `uclamp.min`, `core_ctl/min_cpus`, and optional sysfs/cgroup baselines from `SysfsSnapshotGuard`, removes `overrides_backup.json`, and switches to `DISABLED`.
2. **From KernelSU Next Manager:** Disable **Garnet FAS** (creates `/data/adb/modules/garnet_fas/disable`) and reboot.
3. **Crash / `SIGKILL` Recovery:** On boot, unexpected crash, or uninstall, `garnet-fasd --restore-backup` runs allowlist-validated recovery for legacy `/data/adb/garnet-fas/run/overrides_backup.json` (preserving the backup file on error) and idempotent two-phase recovery for `/data/adb/garnet-fas/run/recovery_journal.json`. A corrupt or failed recovery journal triggers **`ErrorSafeMode`**, **preserves the diagnostic file on disk**, and halts actuation without blind writes.
4. **Automatic Bootloop Protection:** Two consecutive failed boots before `sys.boot_completed=1` trigger `post-fs-data.sh` to create `/data/adb/modules/garnet_fas/disable`.

## Complete Uninstall

1. In **KernelSU Next Manager**, mark **Garnet FAS** for removal and reboot.
2. `uninstall.sh` executes in order:
   - Stops the `service.sh` supervisor PID first (verified via `/proc/$pid/cmdline`) so it cannot respawn during uninstall, then stops `garnet-fasd` cleanly (`SIGTERM`, falling back to `SIGKILL` after bounded wait, cmdline-verified).
   - Restores exact captured sysfs/task baselines from `/data/adb/garnet-fas/run/overrides_backup.json` (via `--restore-backup`, with an `awk` fallback parser if the binary is missing).
   - Checks `/data/adb/garnet-fas/manager_owned`: **only** if this module originally installed `com.garnet.fas.manager`, waits briefly for PackageManager (bounded retry) and runs `pm uninstall com.garnet.fas.manager`. Pre-existing user-installed Manager apps are preserved untouched. If PackageManager is unavailable, the APK/data remain safely preserved and runtime cleanup still finishes.
   - Removes `/data/data/com.garnet.fas.manager/files/ipc.token` and `/data/adb/garnet-fas`.
3. AZenith and system thermal services remain completely untouched.
