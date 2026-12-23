<p align="center">
  <img src="design/final-icon/garnet_fas_icon_1024.png" width="112" alt="Garnet FAS icon" />
</p>

<h1 align="center">Garnet FAS</h1>

<p align="center">
  <strong>Standalone, smooth, crash-safe Frame-Aware Scheduling for POCO X6 5G (<code>garnet</code>)</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/latest%20release-v4.1.0-blue" alt="Latest release v4.1.0" />
  <img src="https://img.shields.io/badge/dev%20branch-v4.2.0--dev-informational" alt="Development branch v4.2.0" />
  <img src="https://img.shields.io/badge/device-POCO%20X6%205G%20(garnet)-2ea44f" alt="POCO X6 5G" />
  <img src="https://img.shields.io/badge/root-KernelSU%20Next-orange" alt="KernelSU Next" />
  <img src="https://img.shields.io/badge/mode-100%25%20Standalone-6f42c1" alt="Standalone" />
  <img src="https://img.shields.io/badge/license-Apache--2.0-lightgrey" alt="Apache-2.0" />
</p>

> **Release status:** Latest published GitHub release is **`v4.1.0`**. The checked-out source tree targets **`v4.2.0`** (`versionCode = 420`, unreleased local development build pending live device validation).

---

## What Is Garnet FAS?

Many Android "gaming boosters" lock CPU and GPU clocks to maximum. That adds heat, drains battery faster, and triggers harsher thermal throttling that hurts frame pacing.

**Garnet FAS** takes a safer approach on the POCO X6 5G (`garnet`):

1. **Tracks real frames directly:** Uses lightweight kernel frame monitoring on Linux `5.10` and switches automatically to Android's standard frame monitor if needed.
2. **Boosts only when needed:** Raises scheduling priority for active game threads only when frame pacing slips and real CPU load supports it — never on idle menus.
3. **Keeps built-in safety intact:** Leaves system thermal protection (`mi_thermald`) and SELinux (`Enforcing`) untouched, backs off early as heat rises, applies an immediate Emergency Brake on real thermal throttling or missing sensors, and restores original settings on exit, crash, or reboot.
4. **Starts safe by default:** Fresh installs and upgrades from `v3.x` begin in **Monitor Only** mode with optional extras turned off.

---

## Compatibility & Requirements

| Requirement | Supported Value |
| :--- | :--- |
| **Device** | POCO X6 5G (`23122PCD1G`, codename `garnet`) |
| **Platform** | Snapdragon 7s Gen 2, Adreno 710, Linux `5.10` GKI kernel |
| **Android** | Android 16 |
| **Root** | KernelSU Next (`>= 3.4.2`) |
| **Other modules** | None required (**100% standalone** — avoid competing performance modules) |
| **Manager app root** | Not required (talks to the root service over local authenticated IPC) |

---

## Main Features & Evidence Status

Evidence labels: **DEVICE VERIFIED** (checked on POCO X6 5G) · **IMPLEMENTED** (in current source) · **AUTOMATED TESTED** (host unit/UI tests) · **PENDING** (real-device check not yet complete) · **UNSUPPORTED** (intentionally locked or excluded).

| Feature | Status | What It Does |
| :--- | :---: | :--- |
| **100% Standalone Engine** | DEVICE VERIFIED (`v4.1.0`) | Runs independently with no companion performance module. |
| **Advanced Frame Monitoring** | DEVICE VERIFIED (`v4.1.0`) | Tracks game frame submissions directly with automatic fallback to standard monitoring. |
| **Thermal Supervisor & Emergency Brake** | AUTOMATED TESTED / PENDING (`v4.2.0` live) | Separates warning temps from real throttling; immediately brakes on cooling throttling, GPU thermal limits, critical temps, or missing safety sensors. |
| **CPU Load Gate** | AUTOMATED TESTED / PENDING (`v4.2.0` live) | Requires real scheduler wait and CPU pressure evidence before escalating CPU-bound boosts. |
| **Safe Resolution-Scale Restore** | AUTOMATED TESTED / PENDING (`v4.2.0` live) | Safely verifies and restores game resolution scaling (`90% → 100%`) with crash-durable transactions. |
| **5-Tab Manager App** | DEVICE VERIFIED (`v4.1.0`) | **Monitor**, **Tune**, **Games**, **History**, and **System** tabs plus a fail-closed Quick Settings tile. |
| **Session History & Identification** | DEVICE VERIFIED (`v4.1.0`) | Cursor-paginated list with short ID suffix, format label derived from each file header, full ID copy button, and honest `Legacy` badges. |
| **Match Recording Modes** | PENDING (live match checks) | **Off**, **Manual**, or **Auto (Opt-in)**. Changing recording mode never enables performance boosts. |
| **On-Phone Export & Share ZIP** | DEVICE VERIFIED (`v4.1.0`) | Single-session **Share ZIP**, **Save All** snapshot, and token-redacted **Share Log** with no ADB required. |
| **Optional Tuning Extras** | IMPLEMENTED (off by default) | CPU scheduling optimization, storage optimization, background app CPU limits, file preloading, promotion-only thread priority, big-core CPU assist (`v4.2.0` dev), GPU frequency assist (`v4.2.0` dev), Do Not Disturb, refresh rate, ANGLE, resolution scaling, and global renderer. |
| **Color Boost & Bypass Charging Guard** | UNSUPPORTED (locked) | Locked until proven safe on physical hardware. |
| **CPU Max-Frequency Caps** | UNSUPPORTED (excluded) | Never written so built-in thermal clamps stay in full control. |

---

## How It Works (Simple Explanation)

1. The **KernelSU module** runs a small background service (`garnet-fasd`) that watches the foreground game's frame timing.
2. When frames run smoothly, Garnet FAS stays quiet. If frames start dropping and real CPU load backs it up, it gently raises scheduling priority for the game's active threads.
3. If the phone warms up or a mandatory safety sensor goes missing, the service scales back or immediately restores baseline values.
4. Every persistent change is recorded in a recovery journal before it is applied so settings can be verified and restored cleanly on exit, crash, or reboot.
5. The **Garnet FAS Manager** app lets you inspect live metrics, tune optional settings, manage game profiles, browse recordings, and export session ZIPs without needing root permission for the app itself.

---

## Safety & Default Behavior

Garnet FAS **never**:
- Changes CPU minimum/maximum frequency caps or governors.
- Writes to system thermal zones or cooling devices.
- Disables or bypasses `mi_thermald`, the QTI thermal HAL, or SELinux (`Enforcing`).
- Modifies boot, recovery, `dtbo`, or vendor partitions.
- Uses `SIGSTOP`, cache dropping, display size/density overrides, or `am force-stop`.
- Modifies real-time system threads (`SCHED_FIFO` / `SCHED_RR`) or `uclamp.max`.

Need to stop immediately? Open **System → Safe Disable & Restore Controls**, or disable/remove **Garnet FAS** in KernelSU Next Manager and reboot. See [SAFETY.md](SAFETY.md) and [docs/RECOVERY_AND_UNINSTALL.md](docs/RECOVERY_AND_UNINSTALL.md).

---

## Installation (Latest Public Release: `v4.1.0`)

1. Download **`GarnetFAS-KernelSU-v4.1.0.zip`** from **[GitHub Releases](https://github.com/SODAAAH/garnet-fas/releases)** *(includes the daemon, frame-monitoring module, safe defaults, and Manager app)*.
2. Open **KernelSU Next Manager** → **Modules** → **Install from storage**.
3. Select **`GarnetFAS-KernelSU-v4.1.0.zip`**, wait for it to finish, and tap **Reboot**.
4. Open **Garnet FAS** and confirm the top header shows `Manager 4.1.0 · Engine 4.1.0 · garnet` with a green **Live** pill.

To update only the app without rebooting, install **`GarnetFAS-Manager-v4.1.0.apk`** separately. Full details: [docs/INSTALLATION.md](docs/INSTALLATION.md).

---

## Screenshots

No current-release Manager screenshots are stored in the repository yet (only app icons under `design/`). Real-device screenshots will be added after the next on-device verification pass — no mockups are shown as live UI.

---

## Verification Status

### Published Release `v4.1.0` — POCO X6 5G (`garnet`, Android 16, Monitor Only)

Validated after upgrading from `v4.0.0` across **69 real historical sessions** (`38.6 MB`):

| Check | Result | Notes |
| :--- | :---: | :--- |
| Upgrade, first boot & safe migration | **PASS** | Single `garnet-fasd` v4.1.0 running, `config_schema_version = 5`, `monitoring_only` / `monitor_only`, `mi_thermald` active, SELinux `Enforcing`. |
| History pagination & legacy badges | **PASS** | `69/69` unique sessions (`50 + 19`); legacy files labeled honestly as not gameplay-verified. |
| Session ID & format labels | **PASS** | Cards show `ID: …<last10>` and actual header-based format; Detail header shows full ID + **Copy Session ID**. |
| Detail screen & gap handling | **PASS** | Missing fields show `Unavailable` (never `0.0`); timelines break on gaps `> 3.5 s`. |
| Share ZIP, Save All & Share Log | **PASS** | Android 16 / HyperOS share sheet opens cleanly; `6/6` single-session SHAs and `346/346` Save All SHAs verified with `0` token leaks. |
| Recording mode safety neutrality | **PASS** | Toggling `Manual` ↔ `Auto (Opt-in)` never changed Monitor Only or applied boosts. |
| Live match recording (`#4–#8`, `#12`) | **PENDING** | Manual start/quiet-touch/lock-pause/stop, 53-col live detail, and Auto shade/lock gates still pending on device. |

### Development Branch `v4.2.0-dev` (Uncommitted / Unreleased)

Host tests and local packaging checks are maintained for the `v4.2.0` remediation work (see [CHANGELOG.md](CHANGELOG.md)), including promotion-only thread priority, journal ownership safety, verified `uclamp.min` read-back, opt-in CPU/GPU assist controls, and battery-direction contradiction checks. **Physical-device validation of `v4.2.0` is pending** (see [docs/V420_BENCHMARK_PLANS.md](docs/V420_BENCHMARK_PLANS.md)).

> Historical `v1.0.0` A/B/C/D benchmarks are preserved unchanged in [BENCHMARKS.md](BENCHMARKS.md).

---

## Known Limitations

- Live gameplay validation is pending for `v4.1.0` match-recording checklist items (`#4–#8`, `#12`) and all `v4.2.0-dev` runtime changes.
- **Auto (Opt-in)** recording cannot distinguish active menu browsing from live matches and labels recordings *Active Game Use (Auto-Qualified)*, never *Confirmed Match*.
- Older 20-col and 38-col session files omit newer metrics and display `Unavailable` instead of inventing values.
- Global graphics renderer (`debug.hwui.renderer`) does **not** change native Unity renderers such as Mobile Legends: Bang Bang.
- Color Boost and Bypass Charging Guard remain locked, and CPU max-frequency caps are never modified.
- Release APKs are currently signed with the project's default debug keystore (consistent across upgrades; dedicated release signing planned before broader distribution).

Full list: [docs/KNOWN_LIMITATIONS.md](docs/KNOWN_LIMITATIONS.md).

---

## FAQ

<details>
<summary><strong>Do I need any other performance module installed?</strong></summary>
No. Garnet FAS is 100% standalone. Avoid running competing root performance modules alongside it.
</details>

<details>
<summary><strong>Does the Manager app need root permission?</strong></summary>
No. It communicates with the root background service over local IPC secured with a random 256-bit token.
</details>

<details>
<summary><strong>Does changing Recording Mode turn on performance boosts?</strong></summary>
No. Switching between <strong>Off</strong>, <strong>Manual</strong>, and <strong>Auto (Opt-in)</strong> only controls session logging and never disables <strong>Monitor Only</strong>.
</details>

<details>
<summary><strong>Why do older recordings show “Unavailable” for some metrics?</strong></summary>
Older 20-column and 38-column files did not capture newer battery, CPU load, or thermal supervisor columns. Garnet FAS shows <code>Unavailable</code> instead of inventing <code>0.0</code>.
</details>

<details>
<summary><strong>Can I export session data without ADB?</strong></summary>
Yes. Starting in <code>v4.1.0</code>, use <strong>Share ZIP</strong> on any session, <strong>Save All</strong> for a full snapshot, or <strong>Share Log</strong> directly from the phone.
</details>

<details>
<summary><strong>Why are Color Boost and Bypass Charging locked?</strong></summary>
They stay locked until verified safe on real hardware so system display calibration and charging protections remain untouched.
</details>

<details>
<summary><strong>How do I completely uninstall Garnet FAS?</strong></summary>
Remove <strong>Garnet FAS</strong> in KernelSU Next Manager and reboot. The uninstaller stops the service, restores captured original settings, removes the Manager APK only if the module originally installed it, and deletes runtime files.
</details>

---

## Documentation Hub

Full index with audience, version, and status tags: **[docs/README.md](docs/README.md)**

### For Users
- [Installation & Setup Guide](docs/INSTALLATION.md) — install, upgrade migration, and safe defaults
- [Recovery & Uninstall Guide](docs/RECOVERY_AND_UNINSTALL.md) — Safe Disable, crash recovery, and uninstall
- [Known Limitations](docs/KNOWN_LIMITATIONS.md) — limits, locked features, and pending checks
- [Safety Policy](SAFETY.md) — hard prohibitions and recovery guarantees
- [Wireless Debugging](docs/WIRELESS_DEBUGGING.md) — optional Windows ADB connection guide
- [Changelog](CHANGELOG.md) — `Unreleased` notes and published release history

### For Developers
- [Architecture Overview](ARCHITECTURE.md) — standalone engine, frame monitor, IPC, and 5-tab Manager
- [Development & Build Guide](DEVELOPMENT.md) — prerequisites, build/test commands, and packaging
- [Design System](docs/DESIGN_SYSTEM.md) — color, typography, spacing, and accessibility tokens
- [Project Rules](AGENTS.md) — repository quality, changelog, and release rules
- [v4.2.0 Benchmark Plans](docs/V420_BENCHMARK_PLANS.md) — controlled CPU-bound, GPU-bound, and normal plans
- [v4.1.0 Validation Checklist](docs/STAGE_V410_HUMAN_VALIDATION.md) — 14-item real-device checklist

### For Technical Reviewers & Historical Records
- [Benchmarks](BENCHMARKS.md) — preserved `v1.0.0` empirical baselines
- [Historical Audits & References](docs/README.md#for-technical-reviewers--historical-records) — pre-`v4` technical references, audits, and archived integration notes

---

## Project Layout

```text
garnet-fas/
├── android/      # Garnet FAS Manager (Kotlin + Jetpack Compose, 5 tabs + QS tile)
├── config/       # Default TOML configs (schema v5, safe Monitor Only defaults)
├── design/       # App icons and concept assets
├── docs/         # User guides, developer docs, validation checklists & historical refs
├── ebpf/         # Non-CO-RE eBPF programs (frame_uprobe.c + task_clone_tp.c)
├── engine/       # Standalone Rust daemon & library (garnet-fasd v4.2.0 dev)
├── module/       # KernelSU Next module scripts (service, post-fs-data, customize, uninstall)
├── perf-lab/     # Optional Windows Python telemetry & benchmark analyzer
├── tools/        # Release packaging & benchmark scripts + unit tests
├── audit/        # Historical hardware & compatibility audit reports
├── benchmarks/   # Historical empirical CSV/JSON logs
└── research/     # Historical architecture & technology analyses
```

---

## Building from Source

See [DEVELOPMENT.md](DEVELOPMENT.md) for prerequisites and full verification steps:

```powershell
cd engine; cargo fmt --check; cargo test; cargo build --release --target aarch64-linux-android
cd ..\android; .\gradlew.bat testDebugUnitTest assembleRelease --no-daemon --offline
cd ..; python -m unittest tools/test_package_release.py; python tools/package_release.py
```

---

## License

Apache-2.0
