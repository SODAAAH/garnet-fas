# Recovery & Uninstall Guide — Garnet FAS

> **Applies to:** `v4.1.0` (latest published release) and `v4.2.0` (current working tree).

## Emergency Safe Disable (Recommended First Step)

1. **From the Manager app:** Open **System** → tap **Safe Disable & Restore Controls**. Garnet FAS restores all tracked settings to their original values and turns itself off (`DISABLED`).
2. **From KernelSU Next Manager:** Disable **Garnet FAS** and reboot.

## Complete Uninstall

1. Open **KernelSU Next Manager**.
2. Mark **Garnet FAS** for removal and **Reboot**.
3. On reboot, the uninstaller stops the service cleanly, restores any captured original settings, removes the Manager app **only** if the module originally installed it, and cleans up runtime files.
4. Built-in thermal protection (`mi_thermald`, QTI thermal HAL) and SELinux (`Enforcing`) are never disabled or altered.

## Advanced Recovery Mechanics

- **KernelSU module directory (`id=garnet_fas`):** `/data/adb/modules/garnet_fas`
- **Runtime data, config & recovery directory:** `/data/adb/garnet-fas`
- **Crash / `SIGKILL` recovery:** On boot, unexpected crash, or uninstall, `garnet-fasd --restore-backup` runs idempotent two-phase recovery on `/data/adb/garnet-fas/run/recovery_journal.json` (`schema_version = 4`, keeping `recovery_journal.v3.bak` on migration) and read-only cleanup for legacy `overrides_backup.json`. Stale prior-boot / prior-instance `EphemeralThread` entries are retired without writes. A corrupt, future-version, or failed journal enters **Safe mode — recovery needs attention** (`ErrorSafeMode`), preserves the file for diagnostics, and halts boosting without blind writes.
- **GameManager transaction recovery:** Incomplete `90% → 100%` resolution-scale restorations persist under `/data/adb/garnet-fas/run/gm_transactions` and re-verify on startup.
- **Migration failure safety:** If config migration fails during boot in `service.sh`, daemon launch is blocked so an unmigrated config cannot run.
- **Automatic bootloop protection:** Two consecutive incomplete boots before `sys.boot_completed=1` cause `post-fs-data.sh` to create `/data/adb/modules/garnet_fas/disable`.
- **Uninstall order:** `uninstall.sh` stops the `service.sh` supervisor PID first (verified via `/proc/$pid/cmdline`), then stops `garnet-fasd` (`SIGTERM`, then `SIGKILL` after bounded wait), runs `--restore-backup`, removes `com.garnet.fas.manager` only when `/data/adb/garnet-fas/manager_owned` exists, and deletes `/data/data/com.garnet.fas.manager/files/ipc.token` and `/data/adb/garnet-fas`.
