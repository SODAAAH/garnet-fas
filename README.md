<p align="center">
  <img src="design/final-icon/garnet_fas_icon_1024.png" width="112" alt="Garnet FAS icon" />
</p>

<h1 align="center">Garnet FAS</h1>

<p align="center">
  <strong>Standalone, smooth, crash-safe Frame-Aware Scheduling for POCO X6 5G (<code>garnet</code>)</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-v4.1.0-blue" alt="Version v4.1.0" />
  <img src="https://img.shields.io/badge/device-POCO%20X6%205G%20(garnet)-2ea44f" alt="POCO X6 5G" />
  <img src="https://img.shields.io/badge/root-KernelSU%20Next-orange" alt="KernelSU Next" />
  <img src="https://img.shields.io/badge/mode-100%25%20Standalone-6f42c1" alt="Standalone" />
  <img src="https://img.shields.io/badge/license-Apache--2.0-lightgrey" alt="Apache-2.0" />
</p>

---

## What Is Garnet FAS?

Most Android "gaming boosters" blindly lock CPU and GPU clocks to maximum. That heats up the phone, drains battery faster, and triggers harsh thermal throttling that hurts frame pacing.

**Garnet FAS** takes a safer, smarter approach:

1. **Watches real frames directly:** A lightweight eBPF probe inside Linux `5.10` tracks game frame submissions with very low CPU overhead and falls back to SurfaceFlinger automatically if needed.
2. **Boosts only when needed:** Raises per-thread scheduling (`uclamp.min`) when frames slow down and verified CPU pressure supports it — never on idle menus or coarse guesses.
3. **Keeps built-in safety intact:** Respects `mi_thermald` and SELinux (`Enforcing`), eases off early when temps rise, uses an immediate Emergency Brake on real thermal throttling or missing safety sensors, and automatically restores settings on exit, crash, or reboot.
4. **Starts safe by default:** Fresh installs and upgrades from `v3.x` start in **Monitor Only** mode with optional tweaks off until you turn them on yourself.

> **Compatible Device:** POCO X6 5G (`23122PCD1G`, codename `garnet`, Snapdragon 7s Gen 2, Adreno 710, Linux `5.10`, Android 16) with **KernelSU Next**. **100% standalone** — all AZenith integration was removed in `v4.0.0`.

---

## Features at a Glance (`v4.1.0`)

| Area | Status | What It Does |
| :--- | :---: | :--- |
| **100% Standalone Engine** | Device-verified | Runs independently with zero AZenith dependencies, adapters, or config fields. |
| **Live Frame Tracking (eBPF)** | Device-verified | Dual-plane eBPF uprobe with producer isolation and automatic SurfaceFlinger fallback. |
| **Thermal Supervisor & Emergency Brake** | Implemented & tested | Separates warning telemetry from real throttling; undebounced brake on verified cooling, GPU thermal throttling, critical temps, or unavailable safety sensors. |
| **CPU-Bound Pressure Gate** | Implemented & tested | Uses real `/proc/<pid>/task/<tid>/schedstat` and `/proc/pressure/cpu` deltas; fails closed when pressure data is missing or stale. |
| **Safe GameManager Restore** | Implemented & tested | Fail-closed `dumpsys game` parsing with crash-durable transactions when reverting `90% → 100%` downscale. |
| **5-Tab Manager App (`v4.1.0`)** | Device-verified | **Monitor**, **Tune**, **Games**, **History**, and **System** (no root needed for UI), plus a fail-closed Quick Settings tile. |
| **Session History & Identification** | Device-verified | Browsable cursor-paginated list with short ID suffix, header-based format label (`20`/`38`/`41`/`53` cols or `Unknown`), full ID + **Copy Session ID** in Detail, and honest `Legacy` badges. |
| **Match Recording Modes** | Idle-verified | Choose **Off**, **Manual** (`Start Match Recording`), or **Auto (Opt-in)** (`Active Game Use`). Recording mode is strictly safety-neutral and never enables performance actuation. |
| **On-Phone Export & Share ZIP** | Device-verified | Single-session **Share ZIP** (Android 16 / HyperOS `FileProvider` + `ClipData` grants), **Save All** (stable cursor snapshot), SAF picker, and token-redacted **Share Log**. |
| **Optional Gaming Controls (D+)** | Off by default | WALT, UFS read-ahead, BG limits, preload, thread priority, DND, refresh rate, ANGLE, GameManager downscale, and HWUI remain off by default after install or legacy upgrade. |

---

## Verified on POCO X6 5G (`garnet`, Android 16)

`v4.1.0` was installed cleanly over `v4.0.0` (single KernelSU module update + Manager-only APK updates) and validated in **Monitor Only** mode across **69 real historical sessions** (`38.6 MB`):

| Validation Check | Result | Notes |
| :--- | :---: | :--- |
| **Upgrade, First Boot & Safe Migration** | **PASS** | Single `garnet-fasd` v4.1.0 running, eBPF attached, `config_schema_version = 5`, `monitoring_only` / `monitor_only`, `mi_thermald` running, SELinux `Enforcing`. |
| **History & Legacy Badges** | **PASS** | `69/69` unique sessions via stable cursor pagination (`50 + 19`); legacy records labeled honestly (`Legacy — foreground-triggered; gameplay not verified`). |
| **History ID & Format Identification UX** | **PASS** | Visually verified on device: cards display `ID: …<last10>` and actual header-derived format (`v4.0.0 · 41 data fields`, `Legacy (v3.2.2) · 38 data fields`, `Legacy · 20 data fields`); Detail header shows full ID + **Copy Session ID** button. |
| **Session Detail & Gap Handling** | **PASS** | Checked 20-col legacy and 38-col v3.2.2 sessions: missing fields show `Unavailable` (never `0.0`), and FPS timeline visibly breaks on gaps `> 3.5 s`. |
| **Single-Session Share ZIP (HyperOS)** | **PASS** | Android 16 share sheet opens with no error; receiving app reads valid ZIP (`6/6` manifest SHA-256 checks, `0` token hits, `0` missing files). |
| **Save All & Share Log** | **PASS** | Exported all `69/69` sessions (`346` manifest files, `0` bad SHAs, `0` token hits); standalone log export carries global-log disclosure. |
| **Recording Mode Safety Neutrality** | **PASS** | Toggling `Manual` ↔ `Auto (Opt-in)` never changed `monitoring_only` / `monitor_only`, `applied_uclamp_min = 0`, `journal_owned = 0`, or `active_macros = []`. |
| **Storage Banner** | **PASS** | Reports `69 sessions · 36.9 / 100 MiB used · 126314 MiB free` without deleting historical sessions. |
| **Live Match Recording (`#4–#8`, `#12`)** | **Pending** | Manual start/quiet-touch/lock-pause/stop, 53-col live match detail, and Auto notification-shade/lock tests are not yet run on-device. |

> Historical `v1.0.0` A/B/C/D benchmarks remain unchanged in [BENCHMARKS.md](BENCHMARKS.md).

---

## Quick Start

### Requirements
- **POCO X6 5G (`garnet`, `23122PCD1G`)** on Android 16 (compatible Linux `5.10` GKI kernel)
- **KernelSU Next** (`>= 3.4.2`)

### Step 1: Download
From **[Releases](https://github.com/SODAAAH/garnet-fas/releases)**, download:
- **`GarnetFAS-KernelSU-v4.1.0.zip`** *(includes the `v4.1.0` daemon, eBPF probe, default config, and Manager app)*

*(Or install `GarnetFAS-Manager-v4.1.0.apk` alone to update only the app.)*

### Step 2: Flash & Reboot
1. Open **KernelSU Next Manager** → **Modules** → **Install from storage**.
2. Select **`GarnetFAS-KernelSU-v4.1.0.zip`** and wait for installation to finish.
3. Tap **Reboot**.

### Step 3: Open Manager
1. Open **Garnet FAS** — confirm top-left shows `Manager 4.1.0 · Engine 4.1.0 · garnet` and the pill shows **Live**.
2. Installs and `v3.x` upgrades start safely in **Monitor Only** mode with optional tweaks disabled.
3. Use **History** to browse, identify, copy IDs, and export/share session ZIPs without USB or Wireless ADB.

Full setup details: [docs/INSTALLATION.md](docs/INSTALLATION.md).

---

## Safety First

Garnet FAS **never**:
- Writes to `cpufreq/policy*/scaling_max_freq`, `scaling_min_freq`, or `scaling_governor`
- Touches `/sys/class/thermal/thermal_zone*` or `cooling_device*`
- Disables or bypasses `mi_thermald`, QTI thermal HAL, or SELinux (`Enforcing` stays on)
- Uses `SIGSTOP`, `vm.drop_caches`, `iostats = 0`, `wm size`, `wm density`, or `am force-stop`
- Modifies real-time threads (`SCHED_FIFO`/`SCHED_RR`) or `uclamp.max`

Emergency recovery: **System** → **Safe Disable & Restore Controls**, or disable/remove the module in KernelSU Next Manager and reboot. See [SAFETY.md](SAFETY.md) and [docs/RECOVERY_AND_UNINSTALL.md](docs/RECOVERY_AND_UNINSTALL.md).

---

## FAQ

<details>
<summary><strong>Do I need AZenith installed?</strong></summary>
No. As of <code>v4.0.0</code>, Garnet FAS is 100% standalone. All AZenith coexistence code, config sections, and UI cards have been removed.
</details>

<details>
<summary><strong>Does the Manager app need root permission?</strong></summary>
No. It talks to the root daemon over authenticated loopback/Unix IPC protected by a random 256-bit token.
</details>

<details>
<summary><strong>Does changing Recording Mode turn on performance boosts?</strong></summary>
No. Switching between <strong>Off</strong>, <strong>Manual</strong>, and <strong>Auto (Opt-in)</strong> only controls session logging and never changes <strong>Monitor Only</strong> or enables hardware actuation.
</details>

<details>
<summary><strong>How does Auto (Opt-in) know I am using a game?</strong></summary>
It checks Android wakefulness, screen lock, focused app, and user-activity updates (no touch hooks or overlays). Because it cannot tell active menu browsing from live matches, auto sessions are labeled <em>Active Game Use (Auto-Qualified)</em>, never <em>Confirmed Match</em>.
</details>

<details>
<summary><strong>Why do older sessions show “Unavailable” for some metrics?</strong></summary>
Older 20-col legacy and 38-col <code>v3.2.2</code> files did not record newer battery, pressure, or supervisor columns. Garnet FAS displays <code>Unavailable</code> instead of making up <code>0.0</code> values.
</details>

<details>
<summary><strong>Why can't I export my sessions on older versions without ADB?</strong></summary>
Starting in <code>v4.1.0</code>, you can tap <strong>Share ZIP</strong> on any session, <strong>Save All</strong> for a full snapshot, or <strong>Share Log</strong> directly from the phone — no USB or Wireless ADB needed.
</details>

<details>
<summary><strong>Why are Color Boost and Bypass Charging still locked?</strong></summary>
They remain locked until proven safe on real hardware. System thermal protections and battery charge limits stay untouched.
</details>

<details>
<summary><strong>How do I completely uninstall Garnet FAS?</strong></summary>
Remove <strong>Garnet FAS</strong> in KernelSU Next Manager and reboot. The uninstaller stops the supervisor, restores owned baselines, removes the Manager APK only if the module originally installed it, and cleans up runtime files.
</details>

---

## Documentation Hub

### For Users
- [Installation & Setup Guide](docs/INSTALLATION.md) — install, safe `v3.x → v4.1.0` migration, and defaults
- [Recovery & Uninstall Guide](docs/RECOVERY_AND_UNINSTALL.md) — Safe Disable, crash recovery, and uninstall
- [Known Limitations](docs/KNOWN_LIMITATIONS.md) — honest parity notes and pending live checks
- [v4.1.0 Human Validation Checklist](docs/STAGE_V410_HUMAN_VALIDATION.md) — 14-item validation checklist
- [Safety & Resource Protection](SAFETY.md) — prohibitions, journal safety, and IPC hardening
- [Changelog](CHANGELOG.md) — complete version history

### For Developers
- [Architecture Overview](ARCHITECTURE.md) — standalone engine, eBPF observer, IPC, and 5-tab Manager
- [Development & Build Guide](DEVELOPMENT.md) — build, test, and offline packaging commands
- [Benchmarks](BENCHMARKS.md) — historical `v1.0.0` baselines (unchanged)
- [Historical AZenith Notes](AZENITH_INTEGRATION.md) — archived pre-`v4.0.0` coexistence reference

---

## Project Layout

```text
garnet-fas/
├── android/      # Garnet FAS Manager (Kotlin + Jetpack Compose, 5 tabs + QS tile)
├── config/       # Default TOML configs (schema v5, safe Monitor Only defaults)
├── docs/         # User guides, validation checklists & technical references
├── ebpf/         # Non-CO-RE eBPF uprobe (frame_uprobe.c + compiled frame_uprobe.o)
├── engine/       # Standalone Rust daemon & library (garnet-fasd v4.1.0)
├── module/       # KernelSU Next module scripts (service, post-fs-data, customize, uninstall)
├── perf-lab/     # Optional Windows Python telemetry & benchmark analyzer
├── tools/        # Release packaging script & unit tests
├── audit/        # Historical hardware & compatibility audit reports
└── benchmarks/   # Historical empirical CSV/JSON logs
```

---

## Building from Source

```powershell
# 1. Rust checks & ARM64 release build
cd engine
cargo fmt --check
cargo test
cargo build --release --target aarch64-linux-android

# 2. Android unit tests & offline release APK
cd ..\android
.\gradlew.bat testDebugUnitTest assembleRelease --no-daemon --offline

# 3. Packaging tests & release bundle
cd ..
python -m unittest tools/test_package_release.py
python tools/package_release.py
```

---

## License

Apache-2.0
