# Installation & Setup Guide — Garnet FAS (`v4.1.0`)

## Prerequisites

- POCO X6 5G (`garnet`, `23122PCD1G`) on Android 16 (compatible Linux `5.10` GKI kernel)
- KernelSU Next (`>= 3.4.2`)
- No companion module required — Garnet FAS `v4.0.0+` is **100% standalone**

## Directories

- **KernelSU Module Directory (`id=garnet_fas`):** `/data/adb/modules/garnet_fas`
- **Runtime Data & Config Directory:** `/data/adb/garnet-fas` (`config/`, `run/`, `diagnostics/`, and optional `manager_owned` marker)

## Step 1: Single-Package KernelSU Installation

1. Copy `GarnetFAS-KernelSU-v4.1.0.zip` (from **Releases**) to the phone.
2. Open **KernelSU Next Manager** → **Modules** → **Install from storage**.
3. Select `GarnetFAS-KernelSU-v4.1.0.zip` and reboot.
   - `customize.sh` preserves and merges existing `/data/adb/garnet-fas/config/*.toml` files using `garnet-fasd --merge-config` (creating timestamped backups first).
   - **Legacy `v3.x` upgrades:** Any pre-`v4` configuration is safely migrated to `operating_mode = "monitoring_only"` and `activation_tier = "monitor_only"` with all optional performance/D+ flags turned off.
   - **`v4.0.0 → v4.1.0` upgrades:** Migrates `config_schema_version` to `5` and adds `session_recording_mode = "manual_match"` while preserving existing `operating_mode` and `activation_tier`.
   - The bundled Manager APK lives at `apk/GarnetFASManager.apk` (no `system/` overlay) and installs via `pm install -r`. Failure to install the APK never aborts the module flash.
   - Standalone `GarnetFAS-Manager-v4.1.0.apk` can be installed separately with `adb install -r` to update only the app without rebooting.
   - `/data/adb/garnet-fas/manager_owned` is written only when this module initially installed `com.garnet.fas.manager`.

## Step 2: First Run & Safe Defaults

1. Open **Garnet FAS** and verify the header reads `Manager 4.1.0 · Engine 4.1.0 · garnet` with a green **Live** pill (no root permission needed for the UI app).
2. Fresh installs default to `operating_mode = "monitoring_only"`, `activation_tier = "monitor_only"`, `system_profile_mode = "auto"`, and `session_recording_mode = "manual_match"`.
3. In the **History** tab, session recording mode (**Off**, **Manual**, **Auto (Opt-in)**) never changes `operating_mode` or enables performance actuation.
4. `com.mobile.legends` ships with per-game `monitoring_only = true` in `games.toml`.
