<p align="center">
  <img src="design/final-icon/garnet_fas_icon_1024.png" width="112" alt="Garnet FAS icon" />
</p>

<h1 align="center">Garnet FAS</h1>

<p align="center">
  <strong>Smooth, cool, crash-safe Frame-Aware Scheduling for POCO X6 5G (<code>garnet</code>)</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-v3.2.2-blue" alt="Version v3.2.2" />
  <img src="https://img.shields.io/badge/device-POCO%20X6%205G%20(garnet)-2ea44f" alt="POCO X6 5G" />
  <img src="https://img.shields.io/badge/root-KernelSU%20Next-orange" alt="KernelSU Next" />
  <img src="https://img.shields.io/badge/license-Apache--2.0-lightgrey" alt="Apache-2.0" />
</p>

---

## What Is Garnet FAS?

Most Android "gaming boosters" blindly max out your CPU and GPU clocks, which makes your phone hot, drains the battery fast, and actually causes **worse** lag once thermal throttling kicks in.

**Garnet FAS** takes the smart approach:

1. **Watches real frames directly:** Using a lightweight eBPF probe inside Linux `5.10`, it sees the exact moment your game finishes each frame — with zero invasive screen overlays or heavy polling.
2. **Gives just enough power:** It dynamically nudges per-thread scheduling (`uclamp.min`) and GPU frequency floors up *only* when frames start slowing down, and relaxes them when gameplay is already smooth.
3. **Respects your phone's safety systems:** It backs off before the phone overheats, **never** fights or disables built-in thermal protections, and automatically undoes its changes on exit, crash, or reboot.
4. **Starts safe by default:** Fresh installs run in **Monitor Only** mode — zero tweaks are applied until you turn them on yourself.

> **Compatible Device:** POCO X6 5G (`23122PCD1G`, codename `garnet`, Snapdragon 7s Gen 2, Adreno 710, Linux `5.10`, Android 14–16) with **KernelSU Next**. Works **standalone** (no other module needed) or alongside **AZenith 5.3**.

---

## Features at a Glance

| Area | Status in `v3.2.2` | What It Does |
| :--- | :---: | :--- |
| **Live Frame Tracking (eBPF)** | Active | Watches real game frames with very low CPU usage and switches to Android's built-in tracker automatically if needed. |
| **Smooth Adaptive Boost** | Active | Raises CPU boost only when frames slow down and relaxes it when gameplay is smooth, consistent at any poll speed. |
| **Smart GPU Support** | Active | Lifts minimum GPU speed when GPU-bound and drops it immediately if the phone gets warm. |
| **Heat Protection** | Active | Monitors CPU, GPU, skin, and battery temperatures and eases off early before overheating. |
| **Ownership & Recovery Journal (`v4`)** | Active | Tracks persistent tweaks (`gamemanager`, Android settings) in `recovery_journal.json` with typed snapshots, atomic `v3 → v4` backup migration, and fail-closed `ExternalOverride` protection. Thread priority (`nice`/`ioprio`) restoration is guaranteed within a single daemon lifetime. |
| **4-Tab Manager App (`v3.2.2`)** | Active | **Monitor**, **Tune**, **Games**, and **System** app (no root permission needed) with truthful battery charge/draw direction, separate Manager/Engine version badges, and a Quick Settings tile. |
| **Extra Gaming Controls** | Optional | Standalone toggles for WALT, storage read-ahead, background app limits, file preload, thread priority, DND (`cmd notification set_dnd`), refresh rate, ANGLE, resolution scaling, and graphics renderer. Color boost and charging bypass remain locked for safety. |
| **Telemetry & CSV Diagnostics** | Active | Exports 38 columns (20 legacy + 18 additive) with `CLOCK_BOOTTIME` zero-order-hold weighting, thermal recovery blockers, effective `uclamp` flag, and status-aware battery power direction. |

---

## Tested Live on POCO X6 5G (`v3.2.0` Baseline; `v3.2.2` Host-Verified)

Prior `v3.2.0` runtime verification on **POCO X6 5G (`garnet`, Android 16)** in **Mobile Legends: Bang Bang** *(note: `v3.2.2` is host-verified with 69 Rust tests, 15 Android tests, lint, and ARM64/APK release builds; live soak checks for `thermal_recovery_blockers` and daemon-context `cmd notification set_dnd` are pending on-device)*:

| Check | Result |
| :--- | :--- |
| **Background Footprint** | `~4.9 MB` RAM, `~1.9%` idle / `~5.3%` active CPU |
| **Safe Restore on Pause** | All modified settings (including HWUI, background limit, and WALT) reverted cleanly to defaults |
| **Overheat Response** | At `78.7°C`, stopped boosting and released aggressive scheduler tweaks automatically |
| **Extra Controls** | Verified preload (`169 MiB`), thread priority, ANGLE, 120 Hz override/restore, DND, 90% resolution scale, and Battery Saver auto-Eco |

Prior `v3.1.1` → `v3.1.2` eBPF comparison (`120 Hz` Practice Mode):

| Metric | `v3.1.1` (8-FD, no producer lock) | `v3.1.2` (1-FD + `BufferQueueProducer*` lock) |
| :--- | :---: | :---: |
| **Active Backend** | `dual_plane_ebpf` | `dual_plane_ebpf` |
| **Measured Avg FPS (120 Hz game)** | `139.7–144.1 FPS` *(inflated by UI overlays)* | **`116.4–119.9 FPS`** *(accurate 120 Hz)* |
| **Rolling Frame Window** | `119` intervals (`28` fast window) | **`119` intervals (`28` fast window)** |
| **Daemon CPU Usage** | `11.1–12.6%` | **`4.79–9.14%`** *(avg `6.99%`, ~41% lower)* |
| **Big-Core Capture (`cpu5–7`)** | Yes | **Yes** (`cpus=[0]` captures all 8 cores) |
| **Watchdog Fallbacks** | `0` (`null`) | **`0` (`null`)** |
| **Thermal Sensor Confidence** | `measured` (`stale=0`) | **`measured` (`stale=0`)** |

> Historical A/B/C/D benchmark baselines from `v1.0.0` are preserved unchanged in [BENCHMARKS.md](BENCHMARKS.md).

---

## Quick Start (5 Minutes)

### What You Need
- A **POCO X6 5G (`garnet`)** phone
- **KernelSU Next** (`>= 3.4.2`) installed and working
- *(Optional)* **AZenith 5.3** — Garnet FAS detects it automatically and stays out of its way

### Step 1: Download
Go to the **[Releases](https://github.com/SODAAAH/garnet-fas/releases)** page and grab:
- **`GarnetFAS-KernelSU-v3.2.2.zip`** *(all-in-one installer — includes the `v3.2.2` daemon, eBPF probe, and Manager app)*

*(You can also install `GarnetFAS-Manager-v3.2.2.apk` separately if you ever want to update just the app.)*

### Step 2: Flash & Reboot
1. Open **KernelSU Next Manager** → **Modules** → **Install from storage**.
2. Select **`GarnetFAS-KernelSU-v3.2.2.zip`**.
3. Wait for *"Module installed successfully!"* and tap **Reboot**.

### Step 3: Verify & Enable When Ready
1. Open the **Garnet FAS** app — the status badge in the top-right should turn **Live**.
2. By default, everything starts safely in **Monitor Only** mode (it watches FPS and temps without touching performance settings).
3. When you're ready to enable adaptive scheduling, switch to **Adaptive** in the **Tune** tab — and if a game entry (like MLBB) has per-game **Monitor Only** turned on, tap the banner button to turn it off for that game.

> Need step-by-step screenshots or upgrade notes? See [docs/INSTALLATION.md](docs/INSTALLATION.md).

---

## Safety First

Garnet FAS is built around strict safety guardrails. It **never**:
- Writes to `cpufreq/policy*/scaling_max_freq`, `scaling_min_freq`, or `scaling_governor`
- Touches `/sys/class/thermal/thermal_zone*` or `cooling_device*`
- Disables or bypasses `mi_thermald`, QTI thermal HAL, or SELinux (`Enforcing` stays on)
- Freezes apps (`SIGSTOP`), drops caches (`vm.drop_caches`), disables `iostats`, or forces `wm size`
- Modifies real-time threads (`SCHED_FIFO`/`SCHED_RR`) or `uclamp.max`

And if anything ever goes wrong:
- **Quick off switch:** **System** tab → **Safe Disable & Restore Controls**
- **Bootloop guard:** Automatically disables itself after 2 incomplete boots
- **Clean uninstall:** Remove **Garnet FAS** in KernelSU Next Manager and reboot — all overrides and owned files are restored/removed automatically

Full details: [SAFETY.md](SAFETY.md) and [docs/RECOVERY_AND_UNINSTALL.md](docs/RECOVERY_AND_UNINSTALL.md).

---

## FAQ

<details>
<summary><strong>Do I need AZenith installed?</strong></summary>
No. Garnet FAS works great completely standalone. If you already use AZenith 5.3, Garnet FAS automatically detects it and enters coexistence mode so the two never fight over settings.
</details>

<details>
<summary><strong>Does the Garnet FAS Manager app need root access?</strong></summary>
No. The app talks to the root daemon over a locked-down local IPC channel using a randomly generated 256-bit token. You do not need to grant root permission to the UI app.
</details>

<details>
<summary><strong>Why are some optional controls (Color Boost, Bypass Charging) still locked?</strong></summary>
Optional standalone controls (WALT, UFS read-ahead, background app limits, preload, thread priority, DND, refresh override, ANGLE, GameManager downscale, and HWUI renderer) are active when running standalone. <strong>Display Color Boost</strong> and <strong>Bypass Charging Guard</strong> remain safely locked until verified safe on real hardware.
</details>

<details>
<summary><strong>Will this void my phone's heat protection or damage the battery?</strong></summary>
No. System thermal limits stay completely untouched, GPU/CPU boosts back off as temperatures rise, and battery charge-hold controls remain safely locked.
</details>

<details>
<summary><strong>How do I completely uninstall Garnet FAS?</strong></summary>
Remove <strong>Garnet FAS</strong> from KernelSU Next Manager and reboot. The uninstaller stops the supervisor first, restores saved baselines, removes the Manager APK <em>only</em> if the module originally installed it, and cleans up runtime files.
</details>

---

## Documentation Hub

### For Users
- [Installation & Setup Guide](docs/INSTALLATION.md) — first-time install, config migration, and safe defaults
- [Recovery & Uninstall Guide](docs/RECOVERY_AND_UNINSTALL.md) — Safe Disable, crash recovery, and clean removal
- [Known Limitations](docs/KNOWN_LIMITATIONS.md) — honest parity notes, `v3.2.2` caveats, and deferred checks
- [Safety & Resource Protection](SAFETY.md) — hard prohibitions, journal protocol, and bootloop guard
- [Changelog](CHANGELOG.md) — full version history from `v1.0.0` to `v3.2.2`

### For Developers & Tinkerers
- [Architecture Overview](ARCHITECTURE.md) — how the daemon, eBPF probe, IPC, and Manager fit together
- [AZenith Integration](AZENITH_INTEGRATION.md) — how coexistence and ownership detection work
- [Development & Build Guide](DEVELOPMENT.md) — prerequisites, commands, and testing workflow
- [Benchmarks](BENCHMARKS.md) — historical A/B/C/D empirical baselines
- [Technical Reference Docs](docs/) — configuration, hardware interfaces, control laws, recovery & audit reports

---

## Project Layout

```text
garnet-fas/
├── android/      # Garnet FAS Manager (Kotlin + Jetpack Compose, 4 tabs + QS tile)
├── config/       # Default TOML configs (garnet-fas.toml, games.toml)
├── docs/         # User guides & deep technical references
├── ebpf/         # Non-CO-RE eBPF uprobe (frame_uprobe.c + compiled frame_uprobe.o)
├── engine/       # Rust daemon & library (garnet-fasd v3.2.2, 1 unit + 68 integration tests)
├── module/       # KernelSU Next module scripts (service, post-fs-data, customize, uninstall)
├── perf-lab/     # Optional Windows Python telemetry & benchmark analyzer
├── tools/        # Release packaging & benchmark automation scripts
├── audit/        # Hardware & compatibility audit reports
└── benchmarks/   # Empirical CSV/JSON run logs & soak telemetry
```

---

## Building from Source

```powershell
# 1. (Optional) Recompile the non-CO-RE eBPF object with Android NDK Clang
clang -O2 -g -target bpf -c ebpf\frame_uprobe.c -o ebpf\frame_uprobe.o

# 2. Check, test, and build the ARM64 Rust daemon
cd engine
cargo fmt --check
cargo test
cargo clippy --all-targets -- -D warnings
cargo build --release --target aarch64-linux-android

# 3. Run Perf Lab tests
cd ..\perf-lab
.\.venv\Scripts\python.exe -m pytest -v tests/test_perf_lab.py

# 4. Build the Android Manager release APK
cd ..\android
.\gradlew.bat clean assembleRelease --no-daemon --offline

# 5. Package KernelSU ZIP, Manager APK, and clean Source ZIP
cd ..
python tools\package_release.py
```

See [DEVELOPMENT.md](DEVELOPMENT.md) for full tool versions and verification steps.

---

## License

Licensed under the **Apache License 2.0**. Built specifically for **POCO X6 5G (`garnet`)**.
