# GARNET FAS — Master Technical Reference

> **HISTORICAL DOCUMENT — Original version: `v3.1.2` (2026-12-19).** Preserved for engineering traceability only. Do **not** use as current operating instructions for `v4.1.0` / `v4.2.0` (AZenith coexistence was removed in `v4.0.0`). See [docs/README.md](README.md) for current guides.

> **Audit Baseline:** Repository `garnet-fas/` at **v3.1.2** (`versionCode=312`, git commit `9cd9323`), audited read-only offline on 2026-12-19 (delta updated from `v3.0.3` → `v3.0.5` → `v3.1.2`, incorporating the 37.66-min `v3.0.3` live soak test `benchmarks/soak_1h_20261219_121706/`).
> **Evidence Legend:** **Implemented** (executable code exists) · **Tested** (automated test executes behavior) · **Mock-verified** (synthetic fixtures / closures / temp files only) · **ROM-dependent** (depends on Android/OEM userspace) · **Hardware-dependent** (requires physical POCO X6 5G `garnet` validation) · **Unsupported** (intentionally locked/unavailable) · **Library-only / Pending v3.2** (probed or helper code only; UI disabled in v3.1.0) · **Unverified** (insufficient evidence).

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

### Version Evolution (v1.0.0 → v3.1.2)

| Version | Key Changes (`CHANGELOG.md:1-105`, `releases/`) |
|---|---|
| `v1.0.0` (2026-12-12) | Initial `garnet-fasd`, `SysfsSnapshotGuard`, `overrides_backup.json`, cgroup+task `uclamp`, `core_ctl`, Android Manager, Perf Lab |
| `v1.1.0` (2026-12-18) | `recent_frame_seq_end`, `sensitivity=0.70`, 28-interval fast window, weighted tiers (`1.00/0.75/0.40`), `respect_azenith_profile` |
| `v1.2.0` (2026-12-19) | Runtime topology discovery, `sched_setattr` (`0x38`), `allow_cgroup_uclamp=false`, `taper_margin_c=3.5`, atomic TOML migration (`--merge-config`), 4-tab Swiss UI, data-app APK install |
| `v2.0.0` (2026-12-19) | Universal ADPF: `SiliconOppCalibration` (`±24` snap), `AdpfPidController` + Jank Surge + Anti-Bounce Hold (`8000 ms`), 4-domain predictive thermal EMA/MPC (`4.0 s` lookahead), TDP conservation, `DynamicTargetLadder` `[30,45,60,90]`, `HotTidTracker`, non-CO-RE eBPF uprobe (`1500 ms` watchdog) + TimeStats fallback, `battery_watts` + `scorecards.json` |
| `v3.0.0` (2026-12-19) | Two-axis `ActivationTier` (`MonitorOnly`) × `SystemProfileMode` (`Auto`) + `disable_all_tweaks`, 7-step `recovery_journal.json` + `PairedAndroidSetting` + `ErrorSafeMode` (library + `--restore-backup`), `service.sh` supervisor (`2→5→15→30 s`, 5 crashes/5 min), `macro_orch/` library modules (pending v3.2 live wiring), Stage 0/1/3 (`stage2_supported=false`), ladder `[30,45,60,90,120]`, non-active `FasQuickTileService` |
| `v3.0.1` (2026-12-19) | SELinux MLS `ipc.token` xattr copy, freezer-resilient `IpcClient.kt` retry, eBPF `map_name` offset fix (`32→28` in 64 B attr), `AzenithScreen.kt` → `SystemScreen.kt` |
| `v3.0.2` (2026-12-19) | Dynamic post-boot WALT policy re-probe (`5 s` first 120 s or while unavailable, then `30 s`), optimistic UI toggles + animations |
| `v3.0.3` (2026-12-19) | Snapshot mirroring inside daemon lock + `mutationEpoch`/`activeMutations` zero-bounce UI guards. **37.66-min live soak test recorded** |
| `v3.0.4` (2026-12-19) | Multi-PID `target_pid_map` (`ARRAY(1)` → `HASH(32)`), `find_all_package_pids`, all-CPU uprobe attach, `Surface::queueBuffer` secondary ELF fallback, `ControllerLogDeduplicator` (`60 s` heartbeat) |
| `v3.0.5` (2026-12-19) | Truth-gated `EbpfWatchdog::check_corroborated_fallback` (`2500 ms`, `sf_fps>=15 \|\| sf_frames>=8`), `reset_grace` on late subprocess spawn, `fallback_was_watchdog` auto re-arm |
| `v3.1.0` (2026-12-19) | **Major hardening:** real `ebpf_window` fast plane (**C-3 fixed**), `monotonic_ms()`, 32-PID cap + noise exclusion + `sys_bpf` error checks, `AdpfPid` GPU step decay (**H-6**), `HotTidTracker` cap retention, `start_ticks` restore + PID-switch clear (**H-8**), RT exclusion (`FIFO`/`RR`), `EPERM` backoff, quantized-sensor non-staleness, `target_arch="aarch64"` syscall guards (**H-9**), `UnknownOwnership` KGSL gate, 256-bit `/dev/urandom` token (**H-1**), bounded IPC / 8-client cap / `SO_PEERCRED` / loopback check (**H-2**), FD-based `O_NOFOLLOW` token provisioning, `H-3`/`H-4`/`H-5` journal/backup fixes, `service.sh`/`uninstall.sh`/`post-fs-data.sh` lock+PID+bootcount hardening (**H-10**), honest `"Pending v3.2 Runtime Wiring"` UI gating, deleted `DiagnosticsScreen.kt`, `package_release.py` excludes `local.properties` & `*.pftrace` |
| `v3.1.1` (2026-12-19) | `EBPF_MIN_FRAME_GAP_NS = 1_000_000` (`1.0 ms`) dedup against ~8× duplicate `queueBuffer` calls/frame, `poll(ringbuf_fd, POLLIN, 50)`, relaxed SF anchor (`4500 ms`) & PID rescan (`3000 ms`) when eBPF healthy, skip SF `check_static_session` when eBPF active |
| `v3.1.2` (2026-12-19) | Single-FD uprobe attachment (`select_single_uprobe_cpu`, removes 8× duplicate kernel traps), 24 B `frame_submit_event` with ARM64 `x0` (`producer_ptr`), `DominantProducerTracker` (2.0 s window, 1.5 s stale re-lock, 1024 cap) isolating primary game producer from UI overlays |

---

## 2. Repository Inventory & Build Boundaries

Total files under `garnet-fas/` excluding `.agents/`, `target/`, `build/`, `.gradle/`, `__pycache__/`, `.git/`, `perf-lab/.venv/`: **242 files** (10,435 files inside `perf-lab/.venv/` skipped; `.agents/` ignored). Note: `.pytest_cache/` at root (4 files) and `perf-lab/.pytest_cache/` exist on disk but are excluded from `GarnetFAS-Source.zip`.

| Subsystem | Path(s) | Key Responsibility |
|---|---|---|
| Rust library & daemon | `engine/Cargo.toml`, `engine/.cargo/config.toml`, `engine/src/lib.rs` (25 L), `engine/src/main.rs` (1,396 L) | `garnet-fasd` v`3.1.2` (`opt-level="s"`, `lto=true`, `codegen-units=1`, `strip="symbols"`, `panic="abort"`, deps: `serde`, `serde_json`, `toml`). ELF64 LE DYN AArch64, `1,429,280 B`. `lib.rs` exports 14 `pub mod`s + `monotonic_ms()` |
| Core types & config | `engine/src/types.rs` (796 L), `engine/src/config.rs` (570 L), `config/garnet-fas.toml` (138 L), `config/games.toml` (14 L) | Serde models, TOML load/save/merge/migration, unique `.tmp.{pid}.{nanos}` atomic writes |
| Frame observation & eBPF | `ebpf/frame_uprobe.c` (91 L), `ebpf/frame_uprobe.o` (7,944 B), `engine/src/observer/{mod,ebpf_uprobe,surfaceflinger,stats}.rs` | Non-CO-RE uprobe (`24 B` event w/ `x0` `producer_ptr`, `HASH(32)`, `RINGBUF(16 KiB)`), single-FD loader, `DominantProducerTracker`, `1.0 ms` dedup, SF `--latency`/`--timestats`, `ebpf_window`, `DynamicTargetLadder` |
| Control & arbitration | `engine/src/controller/{mod,classifier,profile_fsm,state_machine}.rs`, `engine/src/arbiter.rs` (603 L) | Bottleneck classifier, `AutoProfileFsm`, `AdpfPidController` / `DiscreteTiers`, `ControllerLogDeduplicator`, `HardwareArbiter` + allowlisted crash backup restore |
| CPU / GPU / Thermal | `engine/src/cpu/{mod,uclamp,core_ctl}.rs`, `engine/src/gpu/{mod,kgsl}.rs`, `engine/src/thermal/{mod,monitor}.rs` | `sched_setattr` (`0x38`), RT exclusion, `EPERM` backoff, `HotTidTracker`, `find_all_package_pids` (32 cap), OPP/`core_ctl`, KGSL `min_freq` + `NaN` filter, 4-domain thermal EMA/MPC/watts |
| Macro orchestration | `engine/src/macro_orch/{mod,walt_io,preload,containment,per_app,graphics_api,saturation,charge_guard}.rs` | Live read-only capability probing + library-only actuation helpers (**pending v3.2 runtime wiring**) |
| Recovery journal | `engine/src/journal.rs` (959 L) | 7-step two-phase JSON journal, `PairedTransaction` w/ recovery intermediates, cross-boot/same-boot recovery, `ErrorSafeMode` |
| IPC | `engine/src/ipc/{mod,protocol,server}.rs` (2+140+1,091 L) | NDJSON v1 over loopback TCP `127.0.0.1:47621` (256-bit token) + UDS `/data/adb/garnet-fas/run/fas.sock` (`SO_PEERCRED`), bounded read, max 8 clients |
| Detection & AZenith | `engine/src/game_detection/{mod,detector}.rs` (1+445 L), `engine/src/az_enith/{mod,adapter}.rs` (1+308 L) | `mountinfo` v1/v2 roots, `DisplayStateMonitor`, 4-tier foreground game, 4-signal AZenith ownership probe |
| Diagnostics | `engine/src/diagnostics/{mod,hardware_audit,logger,recorder}.rs` | Hardware probe, `SelfCpuSampler`, ring logger, CSV/JSON/scorecard session recorder |
| Rust tests | `engine/tests/engine_tests.rs` (4,344 L) | **48 `#[test]` functions, 0 `#[ignore]`** |
| KernelSU module | `module/{module.prop,post-fs-data.sh,service.sh,customize.sh,uninstall.sh,action.sh}` | Safe `BOOTCOUNT` parse, `mkdir` supervisor lock, `is_matching_pid`, APK install, recovery, uninstall |
| Android Manager | `android/` (**12 `.kt` files**; `DiagnosticsScreen.kt` deleted in v3.1.0) | Compose APK `com.garnet.fas.manager` v`3.1.2` (`versionCode=312`, `minSdk=29`, `targetSdk=36`, `arm64-v8a`) |
| Desktop Perf Lab | `perf-lab/` (15 code/test/config files + 5 synthetic fixtures + PyInstaller `dist/`) | PySide6/PyQtGraph telemetry, legacy IPC v1/v2, ADB bridge, analyzer, 10 pytest tests |
| Tools, data & releases | `tools/` (7), `releases/` (27 files: v1.0.0–v3.1.2 ZIP/APK + `Source.zip`), `audit/` (10), `benchmarks/` (45 incl. `soak_1h_20261219_121706/`), `research/` (5) | Packaging, icon prep, sample gen, harnesses, historical Dec 12–13 2026 & Dec 19 soak data |

> Full file-by-file inventory, bugs, and release hashes are in [GARNET_FAS_IMPLEMENTATION_AUDIT.md](GARNET_FAS_IMPLEMENTATION_AUDIT.md).

---

## 3. Layered Architecture

```mermaid
flowchart TB
    subgraph L5["Layer 5: KernelSU Module (module/)"]
        PFD["post-fs-data.sh\n(safe BOOTCOUNT int, clean sock/pid)"]
        CUST["customize.sh\n(ABI gate, --merge-config, pm install APK)"]
        SVC["service.sh\n(lockdir, --restore-backup, supervise_daemon)"]
        UNI["uninstall.sh\n(kill supervisor -> daemon, restore, rm owned APK)"]
    end
    subgraph L4["Layer 4: Android Manager (com.garnet.fas.manager, 12 .kt)"]
        UI["4 Tabs: Monitor / Tune / Games / System\n(v3.2 macro toggles disabled & badged)"]
        QS["FasQuickTileService\n(non-active, Closeable IPC, cycles SystemProfileMode)"]
        VM["FasViewModel (1 s poll, mutationEpoch)"]
        IPC_C["IpcClient (Closeable TCP 127.0.0.1:47621, token)"]
    end
    subgraph L3["Layer 3: Rust Daemon (garnet-fasd v3.1.2)"]
        MAIN["main.rs loop + monotonic_ms()"]
        IPC_S["ipc/server.rs\n(NDJSON v1, 256-bit token, SO_PEERCRED, <=8 clients)"]
        OBS["observer/\n(single-FD eBPF + producer lock + 1ms dedup\n-> ebpf_window + SF truth anchor)"]
        DET["detector.rs + az_enith/adapter.rs"]
        TH["thermal/monitor.rs + gpu/kgsl.rs"]
        CTRL["controller/\n(classifier, AutoProfileFsm, AdpfPid/DiscreteTiers, LogDedup)"]
        ARB["arbiter.rs + SysfsHardwareBackend (allowlisted backup)"]
        MACRO["macro_orch/ (probe_macro_capabilities ONLY in live loop)"]
        JRN["journal.rs (open_or_safe_mode at boot; --restore-backup CLI)"]
        REC["diagnostics/recorder.rs + logger.rs"]
    end
    subgraph L1["Layer 1: Linux 5.10 / Android Interfaces"]
        SYS["sched_setattr 0x38, core_ctl/min_cpus, KGSL min_freq,\nthermal_zone*, cooling_device*, power_supply,\ncpuset/cpuctl, libgui.so uprobe (1 FD), SurfaceFlinger"]
    end
    PFD --> SVC --> MAIN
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

### Key Runtime Layers
- **Layer 1 (Interfaces):** See [GARNET_FAS_HARDWARE_INTERFACE_REFERENCE.md](GARNET_FAS_HARDWARE_INTERFACE_REFERENCE.md). Zero executable writes to `scaling_max_freq`, `scaling_min_freq`, `scaling_governor`, `thermal_zone*`, `cooling_device*`, `thermal_pwrlevel`, `uclamp.max`, `iostats`, `drop_caches`, `wm size`, `SIGSTOP`, `setenforce`, `mi_thermald`, or charge bypass.
- **Layer 2 (Discovery):** CPU clusters via `cpu_capacity` midpoint (fallback `cpuinfo_max_freq`, then 4+4), OPPs from `policy{big}/scaling_available_frequencies` and KGSL `available_frequencies`, WALT policy re-probe (`5 s` early / `30 s` steady), cgroup v1/v2 `mountinfo` (`v1_root`/`v2_root` split in v3.1.0), 4-tier foreground game detection (`cfg.azenith.config_dir` honored), 4-signal AZenith ownership probe (`Standalone` / `Coexistence` / `UnknownOwnership`), 4-domain thermal + battery discovery.
- **Layer 3 (Daemon `main.rs`, 1,396 L):** Single main control loop + optional unjoined 60 s token-retry thread + max-8 concurrent IPC threads + optional `gfas-ebpf` `poll(50 ms)` consumer thread (joined in `Drop`). Uses `monotonic_ms()` for watchdog, log dedup, PID/SF/policy timers, ladder, and thermal stale checks (note: `display_mon.query`, `profile_fsm.evaluate`, `controller.step`, `self_cpu.sample_pct` still receive wall-clock `loop_start`). Active loop cadence: `2500 ms` idle (`AzInotifyWaiter`), `1000 ms` static/cap-locked/`<=60 FPS`/`ErrorSafeMode`, `750 ms` thermal, `300–400 ms` boost, `500–750 ms` stable/observing (capped `500 ms` when eBPF silent).
- **Layer 4 (Android Manager, 12 `.kt` files):** 4 tabs (`Monitor`, `Tune`, `Games`, `System`; `DiagnosticsScreen.kt` deleted in v3.1.0). All unwired macro/per-app toggles disabled and badged `"Pending v3.2 Runtime Wiring"`. `IpcClient` is `Closeable`; `FasQuickTileService` uses `.use {}` and cycles `SystemProfileMode` only (never promotes `ActivationTier`). No `POST_NOTIFICATIONS`.
- **Layer 5 (KernelSU Module):** `id=garnet_fas`, `version=v3.1.2`, `versionCode=312`, zero `system/` overlays. `post-fs-data.sh` parses `BOOTCOUNT` safely (disables on 3rd incomplete boot). `service.sh` uses `mkdir` supervisor lock, `is_matching_pid`, `intentional_stop`, `--restore-backup`, and `2→5→15→30 s` backoff halting at 5 crashes/300 s. `uninstall.sh` kills supervisor before daemon, restores, uninstalls owned APK, and removes `/data/adb/garnet-fas`.

---

## 4. Universal ADPF Engine Deep Dive (v3.1.2)

### 4.1 Three-Tier Frame Observation
1. **Tier 1 — Dual-Plane eBPF Uprobe (`ebpf/frame_uprobe.c`, `observer/ebpf_uprobe.rs`, `main.rs`) — *Implemented, C-2 & C-3 resolved; `producer_ptr`/single-FD v3.1.2 pending live soak*:**
   - Hooks `/system/lib64/libgui.so` `BufferQueueProducer::queueBuffer` (`STT_FUNC` + `PF_X` validated) with `Surface::queueBuffer` secondary fallback (`try_attach` tries all candidates; `try_fallback_symbol` preserves real errors & `fallback_was_watchdog=true`).
   - `target_pid_map`: 32-entry `BPF_MAP_TYPE_HASH` (validated `map_type=1, key=4, value=4`), populated via `find_all_package_pids` (`uclamp.rs:515-590`: excludes `:push*`, `:remote*`, `:sandboxed_process*`, `:webview*`; prioritizes `primary_pid` > base > `:unity`/`:game`/`:render`).
   - **Single-FD attach (v3.1.2):** `select_single_uprobe_cpu` (`ebpf_uprobe.rs:380-386, 1487-1505`) opens one `perf_event_open` FD (prefers CPU 0) so Linux `5.10.272-gki` registers one global `local_trace_uprobe` consumer instead of 8 duplicate traps.
   - **24 B `frame_submit_event` (v3.1.2):** `{ timestamp_ns, pid, tid, producer_ptr = ctx->regs[0] }`. Consumer thread `"gfas-ebpf"` uses `poll(ringbuf_fd, POLLIN, 50)` (v3.1.1), runs `DominantProducerTracker` (2.0 s window, 1.5 s stale re-lock, 1024 cap) *before* `EBPF_MIN_FRAME_GAP_NS = 1_000_000` (`1.0 ms`) dedup.
   - **Real fast-plane window (v3.1.0, C-3 FIXED):** `main.rs:598-608, 681-691, 890-906` feeds `ebpf_window: VecDeque<i64>` into `compute_frame_metrics_from_timestamps` (`EbpfQueueBufferSubmission`), overlaying SF truth-anchor metadata (`display_refresh_hz`, `late_fence_ratio`, `avg_render_to_present_ms`) without replacing eBPF intervals.
   - **Truth-gated watchdog (v3.0.5/v3.1.0):** `EbpfWatchdog::check_corroborated_fallback` (`2500 ms`, `sf_fps>=15.0 || sf_new_frames>=8` gated on *fresh* SF frames only at `main.rs:719-725`); SF anchor relaxes `900 → 4500 ms` and PID scan `1000 → 3000 ms` when `ebpf_healthy_active`.
   - **Remaining eBPF edge cases:** stale re-lock hijack on single overlay frame (`ebpf_uprobe.rs:461-466`), raw `producer_ptr` without `pid` key / 1024-entry window truncation, no kernel-side dedup or drop counter (`frame_uprobe.c:79-87`), `"Apache-2.0"` license, 1 dropped inter-batch interval/tick in CSV (`main.rs:832-836`), transient re-arm clears `fallback_was_watchdog` (`main.rs:485-512`).
2. **Tier 2 — SurfaceFlinger `--latency` (`observer/surfaceflinger.rs:5-329`):** Prefers `SurfaceView[...](BLAST)` matching `package`; validates `4–50 ms` refresh period; ignores `actual == 0 || actual >= i64::MAX`.
3. **Tier 3 — SurfaceFlinger `--timestats` Fallback (`observer/surfaceflinger.rs:334-619`):** Entered on `latency_fail_streak >= 3` (no longer incremented on SF errors while eBPF is active). Re-probes latency every `15 s`. `.min(240)` bin cap and aliased `low_0_1pct_fps`.

### 4.2 Controller, Thread Discovery, Thermal & KGSL Highlights
- **Classifier (`controller/classifier.rs`):** Stateless; adaptive `miss_threshold = 0.08 - 0.05*s`, `p95_limit = budget*(1.28 - 0.14*s)`.
- **`AdpfPidController` (`controller/state_machine.rs`):** Asymmetric P+I+D (no `dt`), Jank Surge (`+180*s`, cap `240`, decay `0.85`, 2-tick streak, now gated on `!gpu_bound` in v3.1.0!), Anti-Bounce Hold (`8000 ms`), **GPU step decay on `Stable` (H-6 fixed in v3.1.0)**, cadence guard now uses `effective_target <= 60` (`state_machine.rs:516, 822`). Inside `build_plan()`, `applied <= requested` holds (note `arbiter.rs:525, 594` overwrites `applied` with cached `last_min` on EPERM/error!).
- **Hot threads & uclamp (`cpu/uclamp.rs`):** Empty pattern guard fixed, `per_game_critical` checked before Tier 2/3, RT exclusion (`SCHED_FIFO`/`SCHED_RR`, not `SCHED_DEADLINE`), `15 s` `EPERM` backoff, `primary_pid` switch restores+clears `tracked_tids`, `should_restore_tracked_tid` checks `start_ticks` (bypassed if `0`). Residual: `HotTidTracker` RT/unreadable slot leak, no immediate post-write read-back, `USER_HZ=100`, `EINVAL` retry storm when capped `< requested_min`.
- **Thermal & battery (`thermal/monitor.rs`):** EMA `alpha=0.35`, clamp `[-5, +5]`, lookahead `4.0 s`, margin `3.5 °C`, Stage 0/1/3 (`stage2_supported=false`). Stale check now requires `>= 120 s` AND `>= 8 °C` CPU swing or `>= 3 W` power swing. Residual: `battery_status="Charging"` with positive `current_now` during net drain still returns `0.0 W` until integer `%` drops.
- **KGSL (`gpu/kgsl.rs`):** `NaN` filter fixed; `thermal_pwrlevel > 0` calls `guard.restore_path(&path)` inside `kgsl.rs:112-115` (**bypassed** by `arbiter.rs:582` when `state_machine.rs:932` sets `gpu_min_freq_hz = None`!). `arbiter.rs:579-580` enforces `OwnershipMode::Standalone` for KGSL.

---

## 5. Master Feature Status Matrix (v3.1.2)

| Feature | Config Key | Live Runtime Status | Device Validation Status |
|---|---|---|---|
| SF `--latency` | `observer.use_surfaceflinger` | **Implemented** | Validated in v3.0.3 37.7-min soak (99.82%) |
| SF `--timestats` | fallback (`streak >= 3`) | **Implemented** (bin distortion) | Observed in v3.0.3 soak (0.18%) |
| Dual-plane eBPF | `observer.use_ebpf_uprobe` | **Implemented** (v3.1.2 single-FD, `producer_ptr`, `1.0 ms` dedup, `ebpf_window`) | v3.0.3 attached & tripped 1.5 s watchdog; v3.1.2 unverified in soak archive |
| `AdpfPidController` + Jank Surge + Hold | `general.control_mode` | **Implemented** (H-6 fixed; `!gpu_bound` surge gate) | Exercised in v3.0.3 soak (`1.07%` active; 98.63% thermal-limited) |
| Per-task `uclamp.min` (`0x38`) + `HotTidTracker` | `hardware.allow_task_uclamp` | **Implemented** (H-8 fixed; RT excl; H-7 partial) | Exercised in v3.0.3 soak (`max 539`) |
| Top-app cgroup `uclamp` | `hardware.allow_cgroup_uclamp` (`false`) | **Implemented** (v1 path hardcoded) | Unverified |
| `core_ctl` big floor (`2..=4`) | `hardware.allow_core_ctl_min_cpus` | **Implemented** | Exercised in v3.0.3 soak (`0.84%` `>2`) |
| KGSL `min_freq` | `hardware.allow_gpu_min_freq` (`false`) | **Implemented** (`Standalone` + 13 guards; `pwrlevel>0` restore bypassed) | Off in soak (`0%`) |
| 4-domain thermal EMA/taper | `thermal.*` | **Implemented** (v3.1.0 non-stale rule) | Exercised in v3.0.3 soak (`avg taper 0.597`) |
| Battery wattage & scorecards | `general.record_sessions` | **Implemented** (`"Charging"` positive-current drain blind spot) | Soak saw `0.0 W` while `38%→23%` |
| `AutoProfileFsm` | `activation_tier`, `system_profile_mode` | **Implemented** (`battery_saver=false` hardcoded) | Exercised in v3.0.3 soak |
| Two-phase `recovery_journal.json` | N/A | **Library + `--restore-backup` CLI** (runtime hooks deferred to v3.2.0) | `total_entries=0` in soak |
| `macro_orch/*` (WALT, UFS, Preload, BG, ThreadPrio, ANGLE, HWUI, GameManager, DND, Refresh) | `macro_orch.*`, `games[].*` | **Library-only / Pending v3.2** (UI disabled & badged in v3.1.0) | None (intentionally off) |
| Display Saturation (txn 1022) / Charge Guard / Stage 2 | locked | **Unsupported / Hard-locked** | None |
| Low-Boost Scheduling Mode (`lite_mode`) | `games[].lite_mode` | **Implemented** (`0.5×`, `big=2`, no GPU lift) | Unverified |
| Notifications | `general.enable_profile_notifications` | **Documentation-only** | None |

---

## 6. Companion Reference Documents

- [GARNET_FAS_MATH_AND_CONTROL_LAWS.md](GARNET_FAS_MATH_AND_CONTROL_LAWS.md)
- [GARNET_FAS_IMPLEMENTATION_AUDIT.md](GARNET_FAS_IMPLEMENTATION_AUDIT.md)
- [GARNET_FAS_RECOVERY_AND_OWNERSHIP.md](GARNET_FAS_RECOVERY_AND_OWNERSHIP.md)
- [GARNET_FAS_CONFIGURATION_REFERENCE.md](GARNET_FAS_CONFIGURATION_REFERENCE.md)
- [GARNET_FAS_TEST_TRACEABILITY.md](GARNET_FAS_TEST_TRACEABILITY.md)
- [GARNET_FAS_HARDWARE_INTERFACE_REFERENCE.md](GARNET_FAS_HARDWARE_INTERFACE_REFERENCE.md)
