# Recovery & Uninstall Guide — Garnet FAS (`v3.2.2`)

## Directories

- **KernelSU Module Install Directory (`id=garnet_fas`):** `/data/adb/modules/garnet_fas`
- **Runtime Data, Config & Recovery Directory:** `/data/adb/garnet-fas`

## Emergency Safe Disable

1. **From Garnet FAS Manager:** Open **System** tab → tap **Turn Off & Restore Defaults**. `garnet-fasd` immediately restores all tracked per-task `uclamp.min` (`tracked_tids`), `macro_orch/` state, and journaled sysfs/cgroup/setting baselines from `recovery_journal.json`, and switches to `DISABLED`.
2. **From KernelSU Next Manager:** Disable **Garnet FAS** (creates `/data/adb/modules/garnet_fas/disable`) and reboot.
3. **Crash / `SIGKILL` Recovery:** On boot, unexpected crash, or uninstall, `garnet-fasd --restore-backup` runs idempotent two-phase recovery for `/data/adb/garnet-fas/run/recovery_journal.json` (`schema_version = 4`, preserving `recovery_journal.v3.bak` on migration) and read-only legacy cleanup for `overrides_backup.json` (retired for new writes in `v3.2.0`). Prior-boot and prior-instance `EphemeralThread` entries are retired without writes (single-daemon-lifetime scope). A corrupt, future-version, or failed recovery journal triggers **`ErrorSafeMode`**, **preserves the diagnostic file on disk**, and halts actuation without blind writes.
4. **Supported Downgrade (`v3.2.2` → `<= v3.2.1`):** Restore all owned settings cleanly under `v3.2.2` (or run `garnet-fasd --restore-backup`) before downgrading. Older binaries do not understand `schema_version = 4` and must not rewrite it.
5. **Automatic Bootloop Protection:** Two consecutive failed boots before `sys.boot_completed=1` trigger `post-fs-data.sh` to create `/data/adb/modules/garnet_fas/disable`.

## Complete Uninstall

1. In **KernelSU Next Manager**, mark **Garnet FAS** for removal and reboot.
2. `uninstall.sh` executes in order:
   - Stops the `service.sh` supervisor PID first (verified via `/proc/$pid/cmdline`) so it cannot respawn during uninstall, then stops `garnet-fasd` cleanly (`SIGTERM`, falling back to `SIGKILL` after bounded wait, cmdline-verified).
   - Restores exact captured sysfs/task baselines from `/data/adb/garnet-fas/run/overrides_backup.json` (via `--restore-backup`, with an `awk` fallback parser if the binary is missing).
   - Checks `/data/adb/garnet-fas/manager_owned`: **only** if this module originally installed `com.garnet.fas.manager`, waits briefly for PackageManager (bounded retry) and runs `pm uninstall com.garnet.fas.manager`. Pre-existing user-installed Manager apps are preserved untouched. If PackageManager is unavailable, the APK/data remain safely preserved and runtime cleanup still finishes.
   - Removes `/data/data/com.garnet.fas.manager/files/ipc.token` and `/data/adb/garnet-fas`.
3. AZenith and system thermal services remain completely untouched.
