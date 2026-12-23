# Installation & Setup Guide — Garnet FAS

> **Version note:** Latest published GitHub release is **`v4.1.0`**. The current working tree targets **`v4.2.0`** (local development build, not yet published on GitHub). Replace `v4.1.0` with `v4.2.0` only when installing a verified `v4.2.0` release build.

## Prerequisites

- POCO X6 5G (`garnet`, `23122PCD1G`) on Android 16 (compatible Linux `5.10` GKI kernel)
- KernelSU Next (`>= 3.4.2`)
- No companion performance module required — Garnet FAS `v4.0.0+` is **100% standalone**

## Step 1: Install the KernelSU Module

1. Download **`GarnetFAS-KernelSU-v4.1.0.zip`** from **[Releases](https://github.com/SODAAAH/garnet-fas/releases)** and copy it to your phone.
2. Open **KernelSU Next Manager** → **Modules** → **Install from storage**.
3. Select **`GarnetFAS-KernelSU-v4.1.0.zip`**, wait for installation to finish, and tap **Reboot**.

### Updating Only the Manager App (Optional)

Install **`GarnetFAS-Manager-v4.1.0.apk`** separately to update only the app without rebooting.

## Step 2: First Run & Safe Defaults

1. Open **Garnet FAS** and confirm the top header shows `Manager 4.1.0 · Engine 4.1.0 · garnet` (or matching versions after a future release) with a green **Live** pill. The app itself does not need root permission.
2. Fresh installs start safely in **Monitor Only** mode (`operating_mode = "monitoring_only"`, `activation_tier = "monitor_only"`, `system_profile_mode = "auto"`, and `session_recording_mode = "manual_match"`).
3. In **History**, changing session recording mode (**Off**, **Manual**, or **Auto (Opt-in)**) never switches off Monitor Only or enables hardware tweaks.
4. Optional performance extras — including CPU scheduling optimization, storage optimization, big-core CPU assist, and GPU frequency assist — stay **off by default** until you enable them.
5. `com.mobile.legends` ships with per-game **Monitor Only** enabled in `games.toml`.

## Advanced Notes (Upgrade Migration & Paths)

- **KernelSU module directory (`id=garnet_fas`):** `/data/adb/modules/garnet_fas`
- **Runtime data & config directory:** `/data/adb/garnet-fas` (`config/`, `run/`, `diagnostics/`, and optional `manager_owned` marker)
- **Automatic config migration:** Existing `/data/adb/garnet-fas/config/*.toml` files are preserved during install and migrated safely on reboot before the daemon starts (with timestamped backups). If migration fails, daemon launch is blocked.
- **Upgrades from `v3.x`:** Pre-`v4` configs are safely migrated to `monitoring_only` / `monitor_only` with all optional performance tweaks disabled.
- **Upgrades from `v4.0.0`:** Schema updates to version `5` and adds `session_recording_mode = "manual_match"` while preserving existing `operating_mode` and `activation_tier`.
- **Bundled APK installation:** Stored at `apk/GarnetFASManager.apk` (no `system/` overlay) and installed via `pm install -r`. A failed APK install never aborts the module flash. `/data/adb/garnet-fas/manager_owned` is written only when this module initially installed `com.garnet.fas.manager`.
