# GARNET FAS — Master Technical Reference

> **Audit Baseline:** Repository `garnet-fas/` at **v3.0.5** (`versionCode=305`), updated read-only offline on 2026-12-19 (delta audited from `v3.0.3` through `v3.0.5`, plus the 37.66-minute `v3.0.3` live soak test `benchmarks/soak_1h_20261219_121706/`).
> **Documentation Policy:** Existing docs (`README.md`, `ARCHITECTURE.md`, etc.) still state `v3.0.0` (`versionCode=300`) and are treated strictly as secondary evidence. All claims below cite actual source code.
> **Evidence Legend:** **Implemented** (executable code exists) · **Tested** (automated test executes behavior) · **Mock-verified** (synthetic fixtures / closures / temp files only) · **ROM-dependent** (depends on Android/OEM userspace) · **Hardware-dependent** (requires physical POCO X6 5G `garnet` validation) · **Unsupported** (intentionally locked/unavailable) · **Documentation-only** (claimed in docs/comments/UI/TOML but absent in live execution) · **Unverified** (insufficient evidence).

---

## 1. Project Overview & Target Platform

GARNET FAS (`garnet-fasd` + KernelSU Next module `garnet_fas` + Android Manager `com.garnet.fas.manager` + Python desktop `perf-lab/`) is a userspace Frame-Aware Scheduling (FAS) daemon targeting the **POCO X6 5G (`garnet`, model `23122PCD1G`, Qualcomm SM7435 / Snapdragon 7s Gen 2, board `parrot`)** running **Android 16 (API 36), Linux 5.10.272-gki aarch64 (no `CONFIG_DEBUG_INFO_BTF`), SELinux Enforcing, KernelSU Next**.

Historical device facts (`audit/device-audit.json`, recorded `2026-12-12T12:25:00Z` — **not** freshly re-verified during this offline audit):

| Component | Historical `garnet` Fact (`audit/device-audit.json`, `audit/*.md`) | Provenance |
|---|---|---|
| SoC / RAM / Display | SM7435 (`parrot`/`qcom`), 7,478,076 kB RAM, `1220x2712`, `60/90/120 Hz` (`hasArrSupport=false`, `vsync=8,333,333 ns`) | Historical audit |
| Little Cluster (`policy0`) | 4× Cortex-A55 (`0x41/0xd05`), 9 OPPs `691.2–1958.4 MHz`, `walt`, `core_ctl` `min=1/max=4/active=4` | Historical audit |
| Big Cluster (`policy4`) | 4× Cortex-A78 (`0x41/0xd41`), 12 OPPs `691.2–2400 MHz`, `walt`, `core_ctl` `min=2/max=4/active=2` | Historical audit |
| Scheduler / Uclamp | `CONFIG_UCLAMP_TASK=y` (20 buckets), `CONFIG_UCLAMP_TASK_GROUP=y`, `top-app` default `min=0.00, max=max, latency_sensitive=0` | Historical audit |
| GPU | `Adreno710v1`, `/sys/class/kgsl/kgsl-3d0`, `msm-adreno-tz`, 9 OPPs `295–940 MHz`, no `adrenoboost` | Historical audit |
| Thermal / Cooling | 76 thermal zones (`cpuss-0/1`=tz21/22, `cpu-0-0..3`=tz35..38, `cpu-1-0..7`=tz23..30, `gpuss-0/1`=tz31/32, `quiet_therm`=tz65, `cpu_therm`=tz67, `batt_therm`/`battery`=tz71/74), 58 cdevs; `android.hardware.thermal-service.qti` + `mi_thermald` | Historical audit |
| Kernel eBPF | `CONFIG_BPF_SYSCALL=y`, `BPF_JIT_ALWAYS_ON=y`, `UPROBES=y`, `BPF_EVENTS=y`, `unprivileged_bpf_disabled=0`, **`CONFIG_DEBUG_INFO_BTF` unset** | Historical audit |
| Coexisting Optimizer | AZenith `5.3 (2049-56aa3446-Stellars-Beta)` (`zx.azenith`), writes CPUFreq/KGSL on profile transitions only, not `uclamp` or `core_ctl/min_cpus` | Historical audit |
| Primary Test Game | `com.mobile.legends` `2.2.25.12357` (`arm64-v8a`) | Historical audit |

### Version Evolution (v1.0.0 → v3.0.3)

| Version | Key Changes (`CHANGELOG.md:1-60`, `releases/`) |
|---|---|
| `v1.0.0` (2026-12-12) | Initial `garnet-fasd`, `SysfsSnapshotGuard`, `overrides_backup.json`, cgroup+task `uclamp`, `core_ctl`, Android Manager, Perf Lab |
| `v1.1.0` (2026-12-18) | `recent_frame_seq_end`, `sensitivity=0.70`, 28-interval fast window, weighted thread tiers (`1.00/0.75/0.40`), `respect_azenith_profile` |
| `v1.2.0` (2026-12-19) | Runtime topology discovery, `sched_setattr` (`0x38`), `allow_cgroup_uclamp=false`, `taper_margin_c=3.5`, atomic TOML migration (`--merge-config`), 4-tab Swiss UI, data-app APK install |
| `v2.0.0` (2026-12-19) | Universal ADPF: `SiliconOppCalibration` (`±24` snap), `AdpfPidController` + Jank Surge + Anti-Bounce Hold (`8000 ms`), 4-domain predictive thermal EMA/MPC (`4.0 s` lookahead), TDP conservation, `DynamicTargetLadder` `[30,45,60,90]`, `HotTidTracker`, non-CO-RE eBPF uprobe (`1500 ms` watchdog) + TimeStats fallback, `battery_watts` + `scorecards.json`; defaults enabled `use_ebpf_uprobe=true`, `daemon_little_affinity=true`, `daemon_nice_10=true` |
| `v3.0.0` (2026-12-19) | Standalone AIO design: two-axis `ActivationTier` (`MonitorOnly`) × `SystemProfileMode` (`Auto`) + `disable_all_tweaks`, 7-step `recovery_journal.json` + `PairedAndroidSetting` + `ErrorSafeMode`, `service.sh` supervisor (`2→5→15→30 s`, 5 crashes/5 min halt), `macro_orch/` modules (library code — **see §6 live-wiring gap**), Stage 0/1/3 (`stage2_supported=false`, zero `scaling_max_freq` writes), ladder `[30,45,60,90,120]`, `daemon_little_affinity=false`/`daemon_nice_10=false` defaults, non-active `FasQuickTileService` |
| `v3.0.1` (2026-12-19) | Live-device fixes: SELinux MLS `ipc.token` xattr copy (`getxattr`/`lsetxattr`), freezer-resilient `IpcClient.kt` retry, eBPF `map_name` offset fix (`32→28` in 64 B attr), `AzenithScreen.kt` → `SystemScreen.kt` |
| `v3.0.2` (2026-12-19) | Dynamic post-boot WALT policy re-probe (`5 s` first 120 s or while unavailable, else `30 s`), optimistic UI toggles + animations |
| `v3.0.3` (2026-12-19) | Snapshot mirroring inside daemon lock + `mutationEpoch`/`activeMutations` zero-bounce UI guards |
| `v3.0.4` (2026-12-19) | Multi-PID eBPF `target_pid_map` (`BPF_MAP_TYPE_ARRAY` → 32-entry `BPF_MAP_TYPE_HASH`), `find_all_package_pids` (`/proc` scan incl. `:UnityKillsMe`), all-CPU uprobe attachment via `/sys/devices/system/cpu/online` (fixes C-2!), secondary `Surface::queueBuffer` ELF fallback, `ControllerLogDeduplicator` (`60 s` thermal retention heartbeat) |
| `v3.0.5` (2026-12-19) | Truth-gated `EbpfWatchdog::check_corroborated_fallback` (`2500 ms`, gated on `sf_fps >= 15.0` or `sf_new_frames >= 8`, SF polled at `900 ms` during silence), `reset_grace` on late subprocess spawn, `fallback_was_watchdog` auto re-arm on next session, `customize.sh` banner fix (`versionCode=305`) |

---

## 2. Repository Inventory & Build Boundaries

Total files under `garnet-fas/` excluding `.agents/`, `target/`, `build/`, `.gradle/`, `__pycache__/`, `.git/`, `perf-lab/.venv/`: **231 files** (10,435 files inside `perf-lab/.venv/` skipped; `.agents/` ignored per audit rules).

| Subsystem | Path(s) | Key Responsibility |
|---|---|---|
| Rust library & daemon | `engine/Cargo.toml`, `engine/.cargo/config.toml`, `engine/src/lib.rs`, `engine/src/main.rs` | `garnet-fasd` v`3.0.5` binary (`opt-level="s"`, `lto=true`, `codegen-units=1`, `strip="symbols"`, `panic="abort"`, deps: `serde`, `serde_json`, `toml`). Links `libdl.so`, `libc.so` (`/system/bin/linker64`, ELF64 LE DYN AArch64, 1,392,104 B) |
| Core types & config | `engine/src/types.rs` (796 L), `engine/src/config.rs` (559 L), `config/garnet-fas.toml` (138 L), `config/games.toml` (14 L) | Serde models, TOML load/save/merge/migration |
| Frame observation & eBPF | `ebpf/frame_uprobe.c` (82 L), `ebpf/frame_uprobe.o` (7,272 B), `engine/src/observer/{mod,ebpf_uprobe,surfaceflinger,stats}.rs` | Non-CO-RE uprobe object + multi-PID/all-CPU loader, SF `--latency`, SF `--timestats`, stats, `DynamicTargetLadder` |
| Control & arbitration | `engine/src/controller/{mod,classifier,profile_fsm,state_machine}.rs`, `engine/src/arbiter.rs` | Bottleneck classifier, `AutoProfileFsm`, `AdpfPidController` / `DiscreteTiers`, `HardwareArbiter` + `SysfsHardwareBackend` |
| CPU / GPU / Thermal | `engine/src/cpu/{mod,uclamp,core_ctl}.rs`, `engine/src/gpu/{mod,kgsl}.rs`, `engine/src/thermal/{mod,monitor}.rs` | `sched_setattr`, `HotTidTracker`, topology/OPP discovery, `core_ctl`, KGSL telemetry/`min_freq`, 4-domain thermal EMA/taper/watts |
| Macro orchestration | `engine/src/macro_orch/{mod,walt_io,preload,containment,per_app,graphics_api,saturation,charge_guard}.rs` | Read-only capability probing (live) + journaled actuation helpers (**not wired into `main.rs`**) |
| Recovery journal | `engine/src/journal.rs` (934 L) | 7-step two-phase JSON journal, `PairedTransaction`, cross-boot/same-boot recovery, `ErrorSafeMode` |
| IPC | `engine/src/ipc/{mod,protocol,server}.rs` | NDJSON v1 over TCP `127.0.0.1:47621` (token auth) + Unix socket `/data/adb/garnet-fas/run/fas.sock` (`0660`, no auth) |
| Detection & AZenith | `engine/src/game_detection/{mod,detector}.rs`, `engine/src/az_enith/{mod,adapter}.rs` | `mountinfo` cgroup discovery, screen state, foreground app detection, AZenith ownership probe |
| Diagnostics | `engine/src/diagnostics/{mod,hardware_audit,logger,recorder}.rs` | Hardware probe, ring logger, CSV/JSON/scorecard session recorder |
| Rust tests | `engine/tests/engine_tests.rs` (3,693 L) | 42 `#[test]` functions, 0 `#[ignore]` |
| KernelSU module | `module/{module.prop,post-fs-data.sh,service.sh,customize.sh,uninstall.sh,action.sh}` | Bootloop guard, config migration, APK install, supervisor, recovery, uninstall |
| Android Manager | `android/` (13 `.kt` files + Gradle/manifest/resources) | Compose Manager APK `com.garnet.fas.manager` v`3.0.5` (`minSdk=29`, `targetSdk=36`, `arm64-v8a`) |
| Desktop Perf Lab | `perf-lab/` (15 code/test/config files + 5 synthetic fixtures + PyInstaller `dist/`) | PySide6/PyQtGraph telemetry, A/B/C/D analyzer, Perfetto importer, 10 pytest tests |
| Tools & releases | `tools/` (7 scripts), `releases/` (21 artifacts: v1.0.0–v3.0.5 ZIP/APK + `GarnetFAS-Source.zip`) | Packaging, icon prep, sample generator, ADB benchmark harnesses |
| Historical data & docs | `audit/` (10), `benchmarks/` (37), `research/` (5), root `*.md` (7), `docs/` (5) | Historical Dec 12–13 2026 measurements & prior docs |
| Third-party archive | `AZenith-5.3-2049-56aa3446-Stellars-Beta.zip` (9,981,861 B) | Reference archive at repo root; excluded from `GarnetFAS-Source.zip` |

> Full file-by-file inventory with line counts and audit status is in [GARNET_FAS_IMPLEMENTATION_AUDIT.md](GARNET_FAS_IMPLEMENTATION_AUDIT.md).

---

## 3. Layered Architecture

```mermaid
flowchart TB
    subgraph L5["Layer 5: KernelSU Module (module/)"]
        PFD["post-fs-data.sh\n(BOOTCOUNT guard, clean sock/pid)"]
        CUST["customize.sh\n(ABI gate, --merge-config, pm install APK)"]
        SVC["service.sh\n(wait boot, --restore-backup, supervise_daemon)"]
        UNI["uninstall.sh\n(TERM/KILL, restore, rm owned APK & data)"]
    end
    subgraph L4["Layer 4: Android Manager (com.garnet.fas.manager)"]
        UI["4 Tabs: Monitor / Tune / Games / System\n(+ orphaned DiagnosticsScreen.kt)"]
        QS["FasQuickTileService\n(non-active, cycles SystemProfileMode)"]
        VM["FasViewModel (1 s poll, optimistic epoch)"]
        IPC_C["IpcClient (TCP 127.0.0.1:47621, token)"]
    end
    subgraph L3["Layer 3: Rust Daemon (garnet-fasd)"]
        MAIN["main.rs loop\n(300-400ms active / 500-750ms stable / 2500ms idle)"]
        IPC_S["ipc/server.rs\n(NDJSON v1: TCP auth + UDS 0660)"]
        OBS["observer/\n(eBPF + SF latency + TimeStats + stats)"]
        DET["detector.rs + az_enith/adapter.rs\n(foreground, screen, ownership)"]
        TH["thermal/monitor.rs + gpu/kgsl.rs\n(4-domain EMA/MPC, watts, KGSL read)"]
        CTRL["controller/\n(classifier, AutoProfileFsm, AdpfPid/DiscreteTiers)"]
        ARB["arbiter.rs + SysfsHardwareBackend"]
        MACRO["macro_orch/\n(probe_macro_capabilities ONLY in live loop)"]
        JRN["journal.rs\n(open_or_safe_mode at boot; --restore-backup CLI)"]
        REC["diagnostics/recorder.rs + logger.rs"]
    end
    subgraph L1["Layer 1: Linux 5.10 / Android Interfaces"]
        SYS["uclamp (sched_setattr 0x38), core_ctl/min_cpus,\nKGSL devfreq/min_freq, thermal_zone*, cooling_device*,\npower_supply, cpuset/cpuctl, libgui.so uprobe, SurfaceFlinger"]
    end
    PFD --> SVC
    SVC --> MAIN
    UI --> VM --> IPC_C --> IPC_S
    QS --> IPC_C
    IPC_S <-->|"Arc<Mutex<SharedDaemonState>>"| MAIN
    MAIN --> DET & OBS & TH & MACRO
    DET & OBS & TH --> CTRL --> ARB --> SYS
    OBS --> SYS
    TH --> SYS
    MAIN --> REC
    SVC --> JRN
```

### Layer 1 — Hardware & Kernel Interface Summary
Full per-node matrix (exact path, R/W, units, owner, permissions, errors, restore) lives in [GARNET_FAS_HARDWARE_INTERFACE_REFERENCE.md](GARNET_FAS_HARDWARE_INTERFACE_REFERENCE.md). Key boundaries:
- **Live writable by `garnet-fasd`:** per-task `uclamp.min` via `sched_setattr` (`0x38`, `uclamp.max` untouched), optional `/dev/cpuctl/top-app/cpu.uclamp.{min,latency_sensitive}` (default off), big-cluster `core_ctl/min_cpus` (`2..=4`), optional `/sys/class/kgsl/kgsl-3d0/devfreq/min_freq` (default off, gated strictly), daemon self affinity (`sched_setaffinity(0, ...)`) and self `setpriority(PRIO_PROCESS, 0, 10)`.
- **Read-only:** CPU topology/OPPs/`cpu_capacity`/`scaling_{cur,min,max}_freq`, thermal zones & cooling devices, `power_supply/{battery,usb}`, `backlight`, `/proc/*`, `dumpsys SurfaceFlinger`/`power`/`display`/`activity`/`window`, `getprop`/`__system_property_get`, `getenforce`, `service check SurfaceFlinger`.
- **Prohibited operations verified absent from executable `engine/src/`:** zero writes to `scaling_max_freq`, `scaling_min_freq`, `scaling_governor`, `thermal_zone*`, `cooling_device*`, `thermal_pwrlevel`, `uclamp.max`, `iostats`, `drop_caches`, `wm size`, `SIGSTOP`, `setenforce`, `mi_thermald`, charge-bypass nodes.

### Layer 2 — Runtime Discovery
- **CPU policies & clusters (`cpu/core_ctl.rs:8-55, 200-346`):** Scans `cpufreq/policy*` (lexicographic sort bug: `policy10` before `policy4`) and `cpu0..cpu15` (skips offline CPUs). Splits little/big using `cpu_capacity` midpoint (`"verified_sysfs"`, ignores `related_cpus`), else `cpuinfo_max_freq` midpoint (`"partial"`), else `id < 4` / `id >= 4` (`"fallback_default"`). Intersects `/dev/cpuset/top-app/cpus` when present. Re-probes WALT policies every `5 s` (first 120 s or while `!walt_available`) then `30 s` (`main.rs:339-364`).
- **OPPs (`core_ctl.rs:173-188`, `gpu/kgsl.rs:10-55`):** Big cluster reads `policy{big_cores[0] ?? 4}/scaling_available_frequencies` (fallback: 13-step SM7435 A78 table `691.2–2400 MHz`). KGSL reads `/sys/class/kgsl/kgsl-3d0/devfreq/available_frequencies` (no fallback OPP table).
- **Cgroup mounts (`game_detection/detector.rs:9-62`):** Parses `/proc/self/mountinfo` for `cgroup2` and `cgroup` (`cpuset`, `cpu`). Known bug: `mount_root` overwritten in hybrid v1+v2; dead `else if` at line `48`.
- **Foreground app 4-tier fallback (`detector.rs:236-429`):** (1) AZenith `gameinfo`, (2) hardcoded `/data/adb/.config/AZenith/app_status` (`focused_app <pkg> <pid>`, ignores `cfg.azenith.config_dir`!), (3) `top-app/cgroup.procs` or `tasks` skipping `oom_score_adj > 0` and preferring main process over `:subprocess`, (4) if `!azenith.running`, `dumpsys activity activities` / `window displays` + `pidof <pkg>`.
- **Screen state (`detector.rs:127-227`):** `DisplayStateMonitor` caches `5 s`, re-queries `dumpsys power` (fallback `dumpsys display`) immediately if backlight brightness changes. Never maps brightness `0` alone to `Off`.
- **Thermal & battery (`thermal/monitor.rs:106-192, 285-344, 462-479`):** Scans `/sys/class/thermal/{thermal_zone*,cooling_device*}`, skips `mode=disabled`, maps `cpu*` (excl. `cpu_therm`), `gpuss*`, `quiet_therm`, `battery`/`batt_therm` (overridden by `/sys/class/power_supply/battery/temp`). Reads battery `capacity`/`status`/`current_now`/`voltage_now` and `usb/online`.
- **AZenith ownership (`az_enith/adapter.rs:19-98`):** 4 signals: module dir without `disable`, `persist.sys.azenith.state == "running"`, `/proc/*/cmdline` substring `sys.azenith-service`/`sys.azenith-appmonitoring`, `{config_dir}/API` entry mtime `<= 300 s`. Any positive → `Coexistence`; none + `read_dir` error → `UnknownOwnership`; none + clean → `Standalone`.

### Layer 3 — Rust Daemon (`garnet-fasd`) Execution Model
- **CLI flags (`engine/src/main.rs:69-119`):** `--config`, `--games`, `--restore-backup` (`--journal-path`, `--backup-path`), `--merge-config` (`--defaults-config`, `--defaults-games`), `--check`. Note: `parse_arg` (`912-914`) uses `windows(2)` without `--flag=val` support.
- **Startup (`main.rs:121-325`):** (1) load TOMLs (silent default fallback on error); (2) `RingLogger` (400 lines, `<diagnostics_dir>/garnet-fasd.log`, no rotation); (3) legacy `recover_from_crash_backup(LEGACY_BACKUP_PATH)`; (4) `JournalManager::open_or_safe_mode(DEFAULT_JOURNAL_PATH)` (**note: does NOT call `recover_journal_file` on startup!**); (5) probe macro caps, AZenith ownership, hardware audit, eBPF cap; (6) generate fresh IPC token (fallback `"gfas_fallback_token"` on error) + provision app token (spawns 60 s retry thread if app dir absent); (7) optional daemon little affinity & nice `+10`; (8) spawn IPC servers (TCP + Unix, 1 OS thread per connection); (9) construct observers, `GpuMonitor`, `ThermalMonitor`, `FasController` (`error_safe_mode` latched once at startup), `AutoProfileFsm`, `DisplayStateMonitor`, `HardwareArbiter`, `SessionRecorder`, `SelfCpuSampler`, `AzInotifyWaiter`.
- **Threading & shared state:** Main control thread + optional unjoined 60 s token-retry thread + unbounded per-connection IPC threads + optional `gfas-ebpf` ringbuf consumer thread. Shared state protected by `Arc<Mutex<SharedDaemonState>>` (held across disk I/O during IPC writes). Cancellation via `shutdown: Arc<AtomicBool>` and static `SIGNAL_SHUTDOWN` (`SIGINT`/`SIGTERM`). No channels.
- **Main loop cadence (`main.rs:865-886`):** `Idle`: `2500 ms` (via `AzInotifyWaiter`, aarch64 raw syscall `26`/`27`); `static_session || cap_locked || target_fps <= 60`: `1000 ms`; active boost (`CpuRequest|GpuRequest|BalancedRequest|Recovery`): `base_poll.clamp(300, 400)`; `ThermalLimited`: `750 ms`; `Stable|Observing`: `base_poll.clamp(500, 750)`; `ErrorSafeMode`: `1000 ms`.
- **Shutdown (`main.rs:889-903`):** sets `shutdown=true`, disables TimeStats, deactivates eBPF, stops recorder (writes scorecard), calls `backend.restore_all()` (errors ignored), writes `/data/adb/garnet-fas/run/intentional_stop` = `"1\n"`, removes Unix socket & PID file. Does not join background threads.

### Layer 4 — Android Manager (`com.garnet.fas.manager`)
- 4 active tabs (`MainActivity.kt:224-229`): **Monitor** (`DashboardScreen`), **Tune** (`PerformanceScreen`), **Games** (`GamesScreen`), **System** (`SystemScreen`). **`DiagnosticsScreen.kt` (297 L) is orphaned/unreachable.**
- `FasViewModel`: foreground `ON_START` polling every `1000 ms`, secondary fetches on cold start (double-fetch bug: 12 calls instead of 6) and on Games/System tab tap, optimistic UI mutations guarded by `mutationEpoch`.
- `IpcClient`: cleartext TCP `127.0.0.1:47621`, reads `filesDir/ipc.token` directly (no `su`), `2 s` connect / `3 s` read timeout, 1-shot retry with token reload.
- `FasQuickTileService`: non-active `TileService` (`BIND_QUICK_SETTINGS_TILE`, `QS_TILE`, no `ACTIVE_TILE`), cycles `SystemProfileMode` only (never promotes `ActivationTier`).
- **Notifications:** `POST_NOTIFICATIONS` absent; `enable_profile_notifications` is unused in both Rust and Kotlin.

### Layer 5 — KernelSU Module (`module/`)
- `module.prop`: `id=garnet_fas`, `version=v3.0.5`, `versionCode=305`. Zero `system/` overlays.
- Runtime dir: `/data/adb/garnet-fas/{config,run,diagnostics/sessions}`.
- Boot sequence: `post-fs-data.sh` (BOOTCOUNT > 2 disables module, cleans stale `fas.sock` & PID) → `service.sh` (waits `sys.boot_completed=1`, resets `BOOTCOUNT=0`, device gate `garnet`/`23122PCD1G`, waits AZenith up to 10 s, retries APK install, copies missing TOMLs, `chmod 0755`, stops prior PID, runs `--restore-backup`, spawns background `supervise_daemon()` with `2→5→15→30 s` backoff halting into `ErrorSafeMode` after 5 crashes in 300 s).
- `customize.sh`: aborts on non-`arm64-v8a`, runs `--merge-config`, installs/updates `apk/GarnetFASManager.apk`, writes `manager_owned` if freshly installed.
- `uninstall.sh`: writes `intentional_stop`, `TERM` (3 s) then `KILL` on daemon PID, runs `--restore-backup` + legacy `awk` fallback, uninstalls APK only if `manager_owned`, deletes `/data/data/com.garnet.fas.manager/files/ipc.token` and `rm -rf /data/adb/garnet-fas`.

---

## 4. Universal ADPF Engine Deep Dive

### 4.1 Three-Tier Frame Observation
1. **Tier 1 — Dual-Plane eBPF Uprobe (`ebpf/frame_uprobe.c`, `observer/ebpf_uprobe.rs`) — *Implemented (C-2 fixed in v3.0.4; C-3 & new edge cases open), Multi-PID/5.10 runtime unverified post-v3.0.3*:**
   - Non-CO-RE `SEC("uprobe/queue_buffer")` hooking `/system/lib64/libgui.so` (`BufferQueueProducer::queueBuffer` primary → `Surface::queueBuffer` secondary fallback via `try_fallback_symbol`; `.dynsym` + `PT_LOAD` file offset `st_value - p_vaddr + p_offset`), legacy `SEC("maps")`: **`target_pid_map` (`BPF_MAP_TYPE_HASH` (1), 4→4, `max_entries=32`)** + `frame_events` (`BPF_MAP_TYPE_RINGBUF`, 16 KiB), license `"Apache-2.0"`.
   - Raw `syscall()` loader (`SYS_BPF=280`, `SYS_PERF_EVENT_OPEN=241`, `cfg(target_arch = "aarch64")`-guarded), 64 B `BPF_MAP_CREATE` (`map_name` @ offset `28..44`), `BPF_PROG_TYPE_KPROBE=2`, `SHT_REL` `lddw` fd patching, **all-CPU `perf_event_open` attach** via `/sys/devices/system/cpu/online` (`parse_online_cpus_list`, `ebpf_uprobe.rs:304-334, 1216-1256` — **fixes C-2**!), `BPF_MAP_DELETE_ELEM`/`UPDATE_ELEM` diffs against `find_all_package_pids` (`/proc` scan refreshed at `500 ms` while silent and every `3 s`), `mmap` ringbuf consumer thread `"gfas-ebpf"` pinned to little cores (8 ms idle sleep, 512-entry `VecDeque`).
   - **v3.0.5 Truth-Gated Watchdog (`ebpf_uprobe.rs:17-19, 642-670`):** `EbpfWatchdog::check_corroborated_fallback` (`2500 ms` threshold, gated on `sf_observed_fps >= 15.0 || sf_new_frames >= 8`, SF polled at `900 ms` during silence), `reset_grace` on late subprocess PID spawn (`ebpf_uprobe.rs:831`), `fallback_was_watchdog` auto re-arm on next game session (`main.rs:458-485`).
   - **Remaining open bugs:** (a) **C-3 still open** — `main.rs:543-547, 724, 773-788` discards `_ts` and feeds `sf_observer.samples()` into `compute_frame_metrics` (double-computed at `607` & `780`!) while labeling `EbpfQueueBufferSubmission`; (b) uncapped `>32` PIDs incl. noise subprocesses with ignored `sys_bpf` errors (`ebpf_uprobe.rs:1038, 1049`, `uclamp.rs:496-534`); (c) `3000 ms` PID refresh > `2500 ms` watchdog timeout on same-package PID change; (d) stale SF ring buffer can defeat truth anchor; (e) silent partial CPU attach failure, FD leak on `CString` error (`1206-1207`), `"Apache-2.0"` license, silent ringbuf/`VecDeque` drops.
2. **Tier 2 — SurfaceFlinger `--latency` (`observer/surfaceflinger.rs:5-329`) — *Implemented, Mock-verified, Hardware-dependent*:**
   - `dumpsys SurfaceFlinger --list` → prefers `SurfaceView[...](BLAST)` matching `package`, excludes `ActivityRecord*`/`Background for `/`Bounds for `. Polls `dumpsys SurfaceFlinger --latency <layer>`. Accepts refresh period `4–50 ms` (20–250 Hz); filters `actual == 0 || actual >= i64::MAX`. `drain_new_intervals_ms` keeps `0.1 < dt <= idle_gap_threshold_ms`. Static session: `>= 2000 ms` elapsed and `< 3` arrivals.
3. **Tier 3 — SurfaceFlinger `--timestats` Fallback (`observer/surfaceflinger.rs:334-619`) — *Implemented, Mock-verified, ROM-dependent*:**
   - Entered when `!ebpf_obs.active && latency_fail_streak >= 3` (`main.rs:496-533`). Runs `--timestats -clear -enable`, polls `--timestats -dump -clear`, re-probes latency every `15 s`. Expands `presentToPresent` histogram (hard `<= 250 ms`, `.min(240)` cap per bin!), aliases `low_0_1pct_fps = low_1pct_fps`, reuses full histogram for `fast_*`, labels `Measured` despite quantization.

### 4.2 Bottleneck Classifier (`controller/classifier.rs:28-141`)
Stateless classifier returning `(BottleneckClass, BottleneckSignals)`:
1. Flags: `single_core_sat` (`max_big >= single_core_sat_pct`), `cpu_sat` (`big >= 72 || total >= 75 || single_core_sat`), `little_sat` (`>= 82`, unused in primary), `gpu_sat` (`available && (util >= 76 || (cur >= 0.9*max && util >= 62))`), `thermal_warning` (`Unavailable || any domain >= warn`), `hw_thermal_throttled` (`throttling_active || pwrlevel > 0 || !vendor_cap_reasons.is_empty()`).
2. Primary order: `ThermalLimited` (`throttling_active || pwrlevel > 0 || thermal_warning`; note `vendor_cap_reasons` omitted!) → `Unknown` (`Unavailable || samples < 8`) → `Stable` (miss `<= 0.08 - 0.05*sens` AND p95 `<= budget*(1.28 - 0.14*sens)`, fast window preferred) → if stressed: `(cpu_sat, gpu_sat)` maps to `CombinedCpuGpu` / `CpuBound` / `GpuBound`; `(false, false)` checks late-fence GPU heuristic (`late_fence >= 0.25 && gpu >= 58 && max_big < 65` → `GpuBound`), else `big >= 45 || var > 4.0` → `MemoryOrBandwidthLimited`, else fallback `CpuBound`.
3. Anti-CPU-boost when GPU-bound lives in `state_machine.rs`: `gpu_tdp_conserve` freezes positive PID integral, caps Tier 1 to `big_migration_floor`, sets Tier 2/3 caps `Some(0)`, pins `big_min_cpus = 2`.

### 4.3 Hot Thread Discovery & Uclamp Actuation (`cpu/uclamp.rs`)
- Static anchors (`49-67`): Tier 1 (`UnityMain`, `RenderThread`, `GameThread`, `RHIThread`, `FEngineLoop`, `Godot`, `SDLThread`), Tier 2 (`UnityGfxDeviceW`, `RenderWorker`, `GLThread`, `Vulkan`, `HWUI`), Tier 3 (`Job.Worker`, `TaskGraph`, `WorkerThread`), plus noise filter (`34-47`), generic gate (`MainThread`, `NativeThread` blocked unless `enable_experimental_engines`), `per_game_critical` (checked *after* Tier 2/3 — bug!).
- `HotTidTracker` (`156-285`): `4000 ms` cadence, `>= 12%` Tier 1 / `>= 7%` Tier 2, 2-window streak, assumes `USER_HZ=100`. **Bug (`uclamp.rs:254, 742-744`):** promoted TIDs are skipped from `hot_samples`, so `promoted.retain` drops them next window, defeating the 2+2 cap.
- `start_ticks` validation (`692-703`) prunes dead/reused TIDs during active ticks, **but** `tracked_tids` is not cleared on `primary_pid` change (`705-708`) and `restore_task_uclamp_tracked` (`978-990`) does not verify `start_ticks` before restoring.
- Actuation: `#[repr(C)] SchedAttr` (56 B), `SYS_SCHED_SETATTR=274` (aarch64-only number), `sched_flags = 0x38` (`KEEP_POLICY | KEEP_PARAMS | UTIL_CLAMP_MIN`), `uclamp.max` untouched. Periodic read-back only every 8th call (`809-810`). No RT-thread exclusion. `EINVAL` retries once clamped to `cur_max`; `EPERM` has no backoff.

### 4.4 Controller, Thermal & KGSL Overview
Detailed equations are in [GARNET_FAS_MATH_AND_CONTROL_LAWS.md](GARNET_FAS_MATH_AND_CONTROL_LAWS.md). Key behavioral notes:
- `AdpfPidController` includes **P + I + D** (unfiltered `d_err`, no `dt`), asymmetric attack/decay gains, Jank Surge (`+180*sens`, cap `240`, decay `0.85`, 2-tick streak gate, **not** gated on `gpu_bound`), Anti-Bounce Hold (`8000 ms`), OPP snap (`±24` hysteresis).
- **Bug (`state_machine.rs:618-629`):** in `AdpfPid` mode, `gpu_opp_boost_steps` increments up to 4 on `GpuBound`/`CombinedCpuGpu` and **never decrements on `Stable`**!
- **Thermal:** `ThermalStage` has 3 variants only (`Nominal`, `PredictiveSoftTaper`, `HardThermalLimited`; `stage2_supported=false`). `cpu_critical_temp_c`, `gpu_critical_temp_c`, and `recovery_hysteresis_c` are unused in `monitor.rs` (hysteresis lives in `state_machine.rs:415-443`).
- **Battery power (`monitor.rs:67-104`):** `P_battery = V_battery × I_battery` (whole-device discharge wattage, **not** SM7435 SoC package TDP); returns `0.0` when charging/full. Not coupled to KGSL floor lifting.
- **KGSL floor lifting (`state_machine.rs:900-920`, `kgsl.rs:104-123`):** requires 13 simultaneous guards (`allow_gpu_min_freq && coupled_gpu_eligible && Standalone && kgsl_floor_available && !opps.is_empty() && Nominal && Measured && gpu_max_c < 70.0 && !azenith.running && gpu_opp_boost_steps > 0 && !eco_active && !lite_mode && !cap_locked`). Bug: `kgsl.rs:110-112` skips write when `thermal_pwrlevel > 0` without actively restoring prior `min_freq`.

---

## 5. IPC Protocol & Permission Architecture

- **NDJSON v1 (`PROTOCOL_VERSION=1`)** over:
  - TCP `cfg.general.ipc_tcp_bind` (default `127.0.0.1:47621`, `require_auth=true`, token auth, no loopback enforcement)
  - Unix socket `/data/adb/garnet-fas/run/fas.sock` (`chmod 0660`, `require_auth=false`, no `SO_PEERCRED`)
- **24 `IpcRequest` variants** (`ipc/protocol.rs:17-78`): `auth`, `ping`, `get_snapshot`, `get_config`, `set_operating_mode`, `set_profile`, `update_profile_tuning`, `set_azenith_respect`, `get_games`, `upsert_game`, `get_logs`, `get_sessions`, `get_session_scorecards`, `set_control_mode`, `set_ebpf_enabled`, `set_activation_tier`, `set_system_profile_mode`, `set_disable_all_tweaks`, `set_macro_config`, `get_journal_status`, `get_macro_capabilities`, `get_hardware_report`, `export_diagnostic_report`, `safe_disable`.
- **Android client sends 21/24** (never calls `set_azenith_respect`, `get_journal_status`, `get_macro_capabilities`).
- **Perf Lab client sends 7/24** (`auth`, `ping`, `get_snapshot`, `get_logs`, `get_hardware_report`, `set_operating_mode`, `set_profile`).
- **No handler checks `ActivationTier`, `OwnershipMode`, or `ErrorSafeMode`.** `set_azenith_respect` forces `respect_thermalcore=true`; `set_macro_config` forces `charge_hold_enabled=false`; `set_activation_tier` silently flips `operating_mode = Disabled → Adaptive` when choosing `Controlled`/`Autonomous`.

---

## 6. Master Feature Status Matrix (Source-Verified)

| Feature | Config Key | Live Runtime Status | Tier / Mode / Ownership Required | Recovery | Tests | Device Validated |
|---|---|---|---|---|---|---|
| Frame obs: SF `--latency` | `observer.use_surfaceflinger` | **Implemented** | Any (read-only) | N/A | Mock-verified (2 parse tests) | Unverified (v3.0.x); historical v1.0.0 |
| Frame obs: SF `--timestats` | fallback on 3 fails | **Implemented** (distorted bins) | Any (read-only) | `--timestats -disable` | Mock-verified (1 parse test) | Unverified |
| Frame obs: Dual-plane eBPF | `observer.use_ebpf_uprobe` | **Implemented (C-2 FIXED in v3.0.4; C-3 SF-metrics bug + >32 PID/refresh edges open)** | Any (read-only) | `Drop`/ioctl disable + auto re-arm | Mock-verified (ELF/multi-PID/watchdog) | v3.0.3 attached & tripped 1.5 s watchdog; v3.0.5 unverified on device |
| `AdpfPidController` + Jank Surge | `general.control_mode` | **Implemented** | `Controlled`/`Autonomous`, `Adaptive`, not `MonitorOnly`/`Disabled` | `reset_actuation()` | Mock-verified | Unverified |
| Legacy `DiscreteTiers` | `general.control_mode` | **Implemented** | Same | Same | Partially tested | Unverified |
| Anti-Bounce Hold (`8000 ms`) | `hardware.enable_anti_bounce_hold`, `placement_hold_ms` | **Implemented** | Same + `!eco && !cap_locked` | Cleared on expiry/thermal/exit | Mock-verified (no expiry test) | Unverified |
| Dynamic FPS Ladder `[30,45,60,90,120]` | per-game `target_fps` | **Implemented** | Any | Resets on game change | Mock-verified (60/120 only) | Unverified |
| Per-task `uclamp.min` (`0x38`) | `hardware.allow_task_uclamp` | **Implemented** (`HotTidTracker` cap bug) | Same | `SysfsSnapshotGuard` (no `start_ticks` on restore) | Mock-verified (no real syscall) | Unverified (v3.0.x) |
| Top-app cgroup `uclamp` | `hardware.allow_cgroup_uclamp` (default `false`) | **Implemented** | Same + `top_app_uclamp_cap > 0` | `SysfsSnapshotGuard` | Mock-verified | Unverified |
| `core_ctl` big min floor | `hardware.allow_core_ctl_min_cpus` | **Implemented** | Same + `core_ctl_available` or fallback | `SysfsSnapshotGuard` | Mock-verified (no real write) | Unverified |
| KGSL `min_freq` floor lift | `hardware.allow_gpu_min_freq` (default `false`) | **Implemented** (13 guards; step never decays in `AdpfPid`; no `pwrlevel>0` release) | `Autonomous` + `Standalone` + `Nominal` + `<70°C` | `SysfsSnapshotGuard` | Empty-dir probe only | Unverified |
| 4-domain thermal EMA/taper | `thermal.*` | **Implemented** (stale bug on quantized temps) | Always read | Read-only | Mock-verified | Unverified |
| Battery wattage & scorecards | `general.record_sessions` | **Implemented** (`V×I` heuristic) | Active game | N/A | Mock-verified | Unverified |
| Daemon affinity / nice `+10` | `daemon_little_affinity`, `daemon_nice_10` (default `false`) | **Implemented** | Startup only | Process exit | Untested | Unverified |
| Two-phase `recovery_journal.json` | N/A | **Implemented (CLI `--restore-backup` only; NOT run at daemon boot or live writes!)** | CLI / tests | 7-step + `ErrorSafeMode` | Mock-verified (paired crash bug) | Unverified |
| `AutoProfileFsm` | `activation_tier`, `system_profile_mode` | **Implemented** (arg `battery_saver=false` hardcoded in `main.rs:712`) | `Autonomous` + `Auto` | Micro release on switch/off | Mock-verified | Unverified |
| WALT tuning | `macro_orch.enable_walt_tuning` | **Documentation-only / Library-only** (no presets, no `main.rs` caller!) | Intended: `Standalone` | Journal helper only | Reprobe only | Unsupported live |
| UFS `read_ahead_kb` | `macro_orch.enable_ufs_tuning` | **Documentation-only / Library-only** (no `main.rs` caller!) | Intended: `Standalone` | Journal helper only | Untested | Unsupported live |
| Advisory game preload | `macro_orch.enable_game_preload` | **Documentation-only / Library-only** (NO `posix_fadvise` syscall, no `main.rs` caller!) | Intended: `Standalone` | Advisory | Budget/abort closure tests | Unsupported live |
| Thread priority (`nice -6`, `ioprio`) | `macro_orch.enable_thread_priority` | **Documentation-only** (only `policy == 0` predicate!) | N/A | None | Untested | Unsupported live |
| BG CPU contention | `macro_orch.enable_bg_contention_mgmt` | **Documentation-only / Library-only** (no `main.rs` caller!) | Intended: `Standalone` | Journal helper only | Math helper only | Unsupported live |
| Per-app ANGLE driver | `games[].gl_driver` | **Documentation-only / Library-only** (no `main.rs` caller!) | Intended: `Standalone` | Paired helper only | Helper tests only | Unsupported live |
| Global HWUI override | `macro_orch.enable_hwui_renderer_override`, `hwui_renderer` | **Documentation-only / Library-only** (no `main.rs` caller; `__UNSET__` errors on restore!) | Intended: `Standalone` | Fails on `__UNSET__` | Partial mock | Unsupported live |
| GameManager downscale | `games[].gamemanager_downscale` | **Documentation-only / Library-only** (no apply/restore/caller!) | Intended: `Standalone` | None | Parser/validator only | Unsupported live |
| DND / Refresh override | `games[].dnd_during_game`, `display_refresh_override_hz` | **Documentation-only / Library-only** (no `main.rs` caller; `display_refresh_override_hz` unused!) | Intended: `Standalone` | Helper only | Untested | Unsupported live |
| Low-Boost Scheduling Mode | `games[].lite_mode` | **Implemented** (`0.5× uclamp.min`, `big=2`, no GPU lift) | Active game | Cleared on exit | Mock-verified | Unverified |
| Display saturation (txn 1022) | `macro_orch.enable_saturation_override` | **Unsupported / Locked** (no txn 1022 code) | Hard-locked | N/A | 1 probe test | Unsupported |
| Charge Guard | `macro_orch.charge_hold_enabled` | **Unsupported / Locked** (read-only `.exists()`; IPC forces `false`) | Hard-locked | N/A | 1 probe test | Unsupported |
| Stage 2 thermal (`scaling_max_freq`) | N/A | **Unsupported** (`stage2_supported=false`) | Hard-locked | N/A | Checked via flag | Unsupported |
| Profile notifications | `general.enable_profile_notifications` | **Documentation-only** (no Android permission/code) | N/A | N/A | Untested | Unsupported |

---

## 7. Cross-Links to Companion Reference Documents

- Mathematics & worked SM7435 examples: [GARNET_FAS_MATH_AND_CONTROL_LAWS.md](GARNET_FAS_MATH_AND_CONTROL_LAWS.md)
- Complete file inventory, bugs, UI mapping & release audit: [GARNET_FAS_IMPLEMENTATION_AUDIT.md](GARNET_FAS_IMPLEMENTATION_AUDIT.md)
- Two-phase journal, crash diagrams, ownership & supervision: [GARNET_FAS_RECOVERY_AND_OWNERSHIP.md](GARNET_FAS_RECOVERY_AND_OWNERSHIP.md)
- All TOML / Rust / IPC / Kotlin configuration keys: [GARNET_FAS_CONFIGURATION_REFERENCE.md](GARNET_FAS_CONFIGURATION_REFERENCE.md)
- Full test matrix, fixtures, Perf Lab & coverage gaps: [GARNET_FAS_TEST_TRACEABILITY.md](GARNET_FAS_TEST_TRACEABILITY.md)
- Every sysfs node, property, syscall, cgroup & Android command: [GARNET_FAS_HARDWARE_INTERFACE_REFERENCE.md](GARNET_FAS_HARDWARE_INTERFACE_REFERENCE.md)
