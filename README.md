<p align="center">
  <img src="design/final-icon/garnet_fas_icon_1024.png" width="112" alt="Garnet FAS icon" />
</p>

<h1 align="center">Garnet FAS</h1>

<p align="center">
  <strong>Smooth, cool, crash-safe Frame-Aware Scheduling for POCO X6 5G (<code>garnet</code>)</strong>
</p>

<p align="center">
  <img src="https://img.shields.io/badge/version-v3.2.0-blue" alt="Version v3.2.0" />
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

| Area | Status in `v3.2.0` | What It Does |
| :--- | :---: | :--- |
| **Dual-Plane eBPF Frame Probe** | Active | Tracks real `BufferQueueProducer::queueBuffer` submissions via a single `cpus=[0]` uprobe FD, locks onto the dominant game surface (ignoring UI overlays), and automatically falls back to SurfaceFlinger if ever needed. |
| **Cadence-Invariant ADPF PID** | Active | Smoothly adjusts `uclamp.min` on key game threads (`dt`-normalized across 300–1000 ms ticks, `0.35 ms` soft deadband, filtered derivative-on-measurement, Jank Surge, Anti-Bounce hold). |
| **GPU Floor Coordination** | Active | Lifts KGSL minimum frequency smoothly when GPU-bound and automatically releases it the instant thermal throttling engages. |
| **4-Domain Thermal Protection** | Active | Tracks CPU, GPU, skin, and battery sensors with time-constant EMA (`tau = 1.2 s`), predictive taper, quantized-sensor false-stale protection, and sticky battery wattage (`V × I`). |
| **Live Recovery Journal** | Active | Two-phase write-and-verify journal (`recovery_journal.json`) wired live into sysfs baselines (`core_ctl`, `kgsl`, `top-app`) and all `macro_orch/` engines, updating `journal_summary` dynamically in `DaemonSnapshot`. |
| **Hardened Root IPC & Supervision** | Active | 256-bit `/dev/urandom` token (fail-closed), symlink-safe `O_NOFOLLOW` token provisioning, loopback-only TCP, `SO_PEERCRED` Unix socket auth, and single-instance supervisor lockdir. |
| **4-Tab Manager App** | Active | Clean **Monitor**, **Tune**, **Games**, and **System** Jetpack Compose app with live `journal_summary`, `active_macros`, and probe-gated standalone controls. |
| **Standalone `macro_orch/` Engines** | Active (Opt-In) | Live `MacroOrchestrator` gated on `Standalone + !disable_all_tweaks + Controlled/Autonomous`: allowlisted WALT presets, UFS `read_ahead_kb`, advisory `posix_fadvise` preload, Tier 1 `SCHED_OTHER` priority, BG cgroup contention, paired ANGLE/Refresh, DND, GameManager downscale, and `resetprop`-verified global HWUI. Display Saturation & Smart Charge Guard remain locked. |

---

## Verified Real-Device Results (`v3.2.0` on `garnet`)

Tested live on **POCO X6 5G (`garnet`, Linux `5.10.272-gki`, Android 16 LunarisAOSP)** in **Mobile Legends: Bang Bang**:

| Subsystem | Live Result |
| :--- | :--- |
| **eBPF Fast Plane (`dual_plane_ebpf`)** | `cpus=[0]` single-FD attached, `sample_count=118`, `fast_sample_count=28`, `4.86 MB` RSS, `1.91%` idle / `5.26%` active CPU, `ebpf_fallback_reason=null` |
| **Live `JournalManager` (`recovery_journal.json`)** | `error_safe_mode=false`; full `set_disable_all_tweaks` teardown restored all 8 entries (`HWUI=[]` via `resetprop -d`, `cpu.shares=1024`, WALT `0`) |
| **Thermal Safety + WALT Release** | At `78.7°C`, entered `thermal_limited`, zeroed `uclamp.min` (`big_min_cpus=2`), auto-restored all 6 WALT entries |
| **Standalone `macro_orch/` Engines** | Verified live: `walt:Gaming`/`walt:Eco`, `bg_contention`, `preload:169mib`, `tier1_prio:11` (`start_ticks` safe skip on exit), `hwui:SkiaVk`, paired `angle` (system `.so`), coupled `refresh:120hz` (`60.0/120.0 → 120/120 → 60.0/120.0`), `dnd` (`zen_mode`), GameManager `downscale:0.90`, `low_power=1` Eco trigger |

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
- **`GarnetFAS-KernelSU-v3.2.0.zip`** *(all-in-one installer — includes the daemon, eBPF probe, and Manager app)*

*(You can also install `GarnetFAS-Manager-v3.2.0.apk` separately if you ever want to update just the app.)*

### Step 2: Flash & Reboot
1. Open **KernelSU Next Manager** → **Modules** → **Install from storage**.
2. Select **`GarnetFAS-KernelSU-v3.2.0.zip`**.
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
<summary><strong>Why are some toggles disabled and labeled "Pending v3.2 Runtime Wiring"?</strong></summary>
Those extra macro and per-app controls (WALT, UFS, preload, ANGLE, DND, refresh override, etc.) are planned for <code>v3.2.0</code>. Rather than showing fake switches that do nothing, Garnet FAS disables and badges them honestly until their runtime wiring is finished and device-tested.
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
- [Known Limitations](docs/KNOWN_LIMITATIONS.md) — honest parity notes and what is coming in `v3.2.0`
- [Safety & Resource Protection](SAFETY.md) — hard prohibitions, journal protocol, and bootloop guard
- [Changelog](CHANGELOG.md) — full version history from `v1.0.0` to `v3.2.0`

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
├── engine/       # Rust daemon & library (garnet-fasd, 48 integration tests)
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
