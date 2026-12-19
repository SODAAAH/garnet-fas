# Installation & Setup Guide — Garnet FAS (`v3.1.2`)

## Prerequisites

- POCO X6 5G (`garnet`, `23122PCD1G`) on Android 16 (LunarisAOSP or compatible)
- KernelSU Next (`>= 3.4.2`)
- AZenith Performance Module (`5.3` or compatible) — optional, supported in coexistence mode

## Directories

- **KernelSU Module Directory (`id=garnet_fas`):** `/data/adb/modules/garnet_fas`
- **Runtime Data & Config Directory:** `/data/adb/garnet-fas` (contains `config/`, `run/`, `diagnostics/`, and optional `manager_owned` marker)

## Step 1: Single-Package KernelSU Installation

1. Copy `GarnetFAS-KernelSU-v3.1.2.zip` (from **Releases** or `releases/`) to the phone.
2. Open **KernelSU Next Manager** → **Modules** → **Install from storage**.
3. Select `GarnetFAS-KernelSU-v3.1.2.zip` and reboot.
   - During flashing, `customize.sh` preserves and merges existing `/data/adb/garnet-fas/config/*.toml` files via `garnet-fasd --merge-config` (backing up prior configs cleanly).
   - The bundled Manager APK lives at `apk/GarnetFASManager.apk` (no `system/` directory overlay) and is installed as a regular Android data application via `pm install -r`.
   - If PackageManager is unavailable during module flash, installation is marked pending and retried safely by `service.sh` after `sys.boot_completed=1` (bounded retry, never downgrades a newer version, never reinstalls the identical version, and never loops on permanent signature/parse errors).
   - Failure to install the Manager APK never aborts the KernelSU module installation. Standalone `GarnetFAS-Manager-v3.1.2.apk` remains independently installable.
   - If `com.garnet.fas.manager` did not exist before installation and this module installs it successfully, `/data/adb/garnet-fas/manager_owned` is written so uninstallation can distinguish module-installed vs pre-existing user-installed apps.

## Step 2: First Run & Conservative Defaults

1. Launch **Garnet FAS** and verify the top-right status pill turns **Live** (no root permission required by the UI app).
2. Fresh installs intentionally default to `ActivationTier::MonitorOnly` (`activation_tier = "monitor_only"`), `SystemProfileMode::Auto` (never auto-promotes tier), and `operating_mode = "monitoring_only"`, so zero scheduling writes occur until you explicitly opt in from the **Tune** tab.
3. `com.mobile.legends` also ships with per-game `monitoring_only = true` in `games.toml`. When global mode is switched to **Adaptive**, **Monitor** and **Tune** explicitly display an override banner with a quick button to disable per-game Monitor Only or edit the entry in **Games**.
