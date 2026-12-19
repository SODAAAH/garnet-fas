# GARNET FAS — Implementation, UI, IPC, Security & Release Audit

> Complete read-only engineering audit of `garnet-fas/` at **v3.0.5** (`versionCode=305`; delta updated from `v3.0.3` on 2026-12-19, including the `v3.0.3` 37.66-minute live soak test). Every finding cites exact repository-relative paths and line numbers verified during this audit. No working source file was modified.

---

## 1. Repository File-by-File Inventory Summary

Total non-`.agents/`, non-build, non-`.venv` files: **231** (10,435 files in `perf-lab/.venv/` excluded; `.agents/` ignored per policy).

| Path | Lang | Lines | Component | Responsibility | Audit Status |
|---|---|---|---|---|---|
| `engine/Cargo.toml` | TOML | 27 | Build | `garnet-fasd` v3.0.5, deps (`serde`, `serde_json`, `toml`), release profile | Inspected |
| `engine/.cargo/config.toml` | TOML | 3 | Build | Hardcoded Windows NDK 27.2.12479018 paths for `aarch64-linux-android` | Inspected |
| `engine/src/lib.rs` | Rust | 14 | Core | Exports 14 `pub mod`s | Inspected |
| `engine/src/main.rs` | Rust | 1,251 | Daemon | CLI, signals, startup, loop, `AzInotifyWaiter`, multi-PID eBPF & log dedup | Inspected |
| `engine/src/types.rs` | Rust | 796 | Core | 16 enums (`snake_case`), 22 structs, `DaemonSnapshot` | Inspected |
| `engine/src/config.rs` | Rust | 559 | Config | `FasConfig`, `GamesConfig`, `write_atomic`, `merge_*` | Inspected |
| `engine/src/arbiter.rs` | Rust | 528 | Control | `HardwareArbiter`, `SysfsHardwareBackend`, crash backup restore | Inspected |
| `engine/src/journal.rs` | Rust | 934 | Recovery | 7-step journal, `PairedTransaction`, `recover_*`, `ErrorSafeMode` | Inspected |
| `engine/src/az_enith/{mod,adapter}.rs` | Rust | 1+308 | Ownership | 4-signal AZenith ownership probe, `read_state`, ownership table | Inspected |
| `engine/src/game_detection/{mod,detector}.rs` | Rust | 1+429 | Detection | `mountinfo` cgroups, `DisplayStateMonitor`, 4-tier foreground game | Inspected |
| `engine/src/observer/{mod,ebpf_uprobe,surfaceflinger,stats}.rs` | Rust | 3+1419+640+337 | Observer | Multi-PID/all-CPU eBPF loader + truth-gated watchdog, SF, stats, ladder | Inspected |
| `ebpf/frame_uprobe.c` / `.o` | C / ELF | 82 / 7,272 B | eBPF | `uprobe/queue_buffer` (240 B), `target_pid_map` HASH(32), `frame_events` (16 KiB) | Inspected |
| `engine/src/controller/{mod,classifier,profile_fsm,state_machine}.rs` | Rust | 3+158+161+1043 | Control | Bottleneck classifier, `AutoProfileFsm`, `AdpfPid`/`DiscreteTiers`, `ControllerLogDeduplicator` | Inspected |
| `engine/src/cpu/{mod,uclamp,core_ctl}.rs` | Rust | 2+1189+638 | CPU | `HotTidTracker`, `find_all_package_pids`, `sched_setattr`, `SysfsSnapshotGuard`, OPP, `core_ctl` | Inspected |
| `engine/src/gpu/{mod,kgsl}.rs` | Rust | 1+136 | GPU | KGSL OPPs, telemetry, `min_freq` write | Inspected |
| `engine/src/thermal/{mod,monitor}.rs` | Rust | 1+521 | Thermal | 4-domain sensors, stale detect, EMA/MPC taper, cdevs, watts | Inspected |
| `engine/src/macro_orch/mod.rs` | Rust | 96 | Macro | Read-only capability aggregation + policy refresh | Inspected |
| `engine/src/macro_orch/{walt_io,preload,containment,per_app,graphics_api,saturation,charge_guard}.rs` | Rust | 99+94+66+216+181+87+59 | Macro | Library-only actuation helpers & probes (**no `main.rs` actuation callers!**) | Inspected |
| `engine/src/ipc/{mod,protocol,server}.rs` | Rust | 2+140+807 | IPC | NDJSON v1 protocol (24 cmds), TCP+UDS servers, token provisioning | Inspected |
| `engine/src/diagnostics/{mod,hardware_audit,logger,recorder}.rs` | Rust | 3+130+59+382 | Diagnostics | Hardware probe, `SelfCpuSampler`, ring logger, CSV/JSON/scorecard | Inspected |
| `engine/tests/engine_tests.rs` | Rust | 3,693 | Tests | 42 `#[test]` functions, 0 `#[ignore]` | Inspected |
| `config/{garnet-fas,games}.toml` | TOML | 138+14 | Config | Shipped defaults (1 game: MLBB) | Inspected |
| `module/{module.prop,post-fs-data.sh,service.sh,customize.sh,uninstall.sh,action.sh}` | Prop/Sh | 6+24+216+116+76+18 | Module | KernelSU Next lifecycle (all pure LF, CRLF=0) | Inspected |
| `android/{settings,build}.gradle.kts`, `gradle.properties`, `local.properties` | Gradle | 16+5+4+1 | Android | Project config (`local.properties` contains local SDK path!) | Inspected |
| `android/app/{build.gradle.kts,proguard-rules.pro}`, `AndroidManifest.xml` | Gradle/XML | 73+8+36 | Android | `com.garnet.fas.manager` v3.0.5 (`305`), debug-signed release | Inspected |
| `android/app/src/main/java/com/garnet/fas/manager/**` (13 `.kt` files) | Kotlin | 4,148 total | Android | 4 active screens, orphaned `DiagnosticsScreen.kt`, ViewModel, IPC, QS tile | Inspected |
| `android/app/src/main/res/**` | XML/PNG | 16 files | Android | Icons, `strings.xml`, `themes.xml` | Inspected (XML read; PNGs inventoried) |
| `perf-lab/garnet_perf_lab/*.py` (10 files) + `tests/test_perf_lab.py` | Python | 2,711+373 | Perf Lab | PySide6 desktop tool, legacy IPC v1/v2, ADB bridge, analyzer, 10 tests | Inspected |
| `perf-lab/{README.md,requirements.txt,GarnetFAS-PerfLab.spec,launch_perf_lab.bat}` | Misc | 73 | Perf Lab | Docs, deps, PyInstaller spec (`datas=[]`), launcher | Inspected |
| `perf-lab/sample_data/*.json` (5 files) + `dist/GarnetFAS-PerfLab.exe` | JSON/PE | Data/Bin | Perf Lab | Synthetic fixtures + 82.3 MB built EXE | Metadata inspected |
| `tools/*.py`, `tools/run_benchmark.ps1` (7 files) | Py/PS1 | 1,653 | Tools | Packaging, icon prep, sample gen, A/B/C/D & stress harnesses | Inspected |
| `audit/*` (10 files), `research/*` (5 files), root `*.md` (7), `docs/*.md` (5) | MD/JSON | 27 files | Docs | Historical Dec 12–13 2026 audits & prior docs | Inspected |
| `benchmarks/*` (45 files, incl. 8 in `soak_1h_20261219_121706/`) | CSV/JSON/HTML/PF/LOG | Data | Bench | Historical v1.0.0 runs + **37.66-min v3.0.3 live soak** | Summaries + soak logs inspected |
| `releases/*` (21 files) + `design/*` (10 images) + `AZenith-5.3-*.zip` | Bin/Img | Artifacts | Release | v1.0.0–v3.0.5 ZIP/APK, `GarnetFAS-Source.zip`, 3rd-party zip | Release audited |

---

## 2. Complete IPC Command Catalog (`engine/src/ipc/protocol.rs:17-78`, `server.rs:446-796`)

Wire: NDJSON, `PROTOCOL_VERSION = 1` (checked only in `ping`). Transport: TCP `127.0.0.1:47621` (`require_auth=true`) & UDS `/data/adb/garnet-fas/run/fas.sock` (`0660`, `require_auth=false`, no `SO_PEERCRED`). **Zero handlers check `ActivationTier`, `OwnershipMode`, or `ErrorSafeMode`.**

| Command (`cmd`) | Dir | Input | Output (`status: "ok"`) | Side Effects | Permission Gate | Android / PerfLab |
|---|---|---|---|---|---|---|
| `auth` | C→D | `token` | `message: "authenticated"` | Sets `authed=true`; fail re-provisions token & closes | Is auth gate | Both |
| `ping` | C→D | `client_protocol` | `message: "pong"` | Checks `== 1` | TCP token | Both |
| `get_snapshot` | C→D | — | `snapshot` | Clones snapshot | TCP token | Both |
| `get_config` | C→D | — | `config` | Clones config | TCP token | Android |
| `set_operating_mode` | C→D | `mode` | `message` | Sets `force_restore` if `!= Adaptive`, saves TOML, mirrors snapshot | TCP token | Both |
| `set_profile` | C→D | `profile` | `message` | Saves TOML, mirrors snapshot | TCP token | Both |
| `update_profile_tuning` | C→D | `profile, tuning` | `message` | Saves TOML (no validation!) | TCP token | Android |
| `set_azenith_respect` | C→D | `respect_profile, respect_thermalcore` | `message` | Forces `respect_thermalcore=true`, saves TOML | TCP token | Neither |
| `get_games` | C→D | — | `games` | Clones games | TCP token | Android |
| `upsert_game` | C→D | `game` | `message` | Replaces/appends, saves `games.toml` (no validation!) | TCP token | Android |
| `get_logs` | C→D | `limit` | `logs` (max 300) | Reads `RingLogger` | TCP token | Both |
| `get_sessions` | C→D | `limit` | `sessions` (max 50) | Clones sessions | TCP token | Android (unused!) |
| `get_session_scorecards` | C→D | — | `scorecards` | Clones all scorecards (uncapped) | TCP token | Android |
| `set_control_mode` | C→D | `mode` | `message` | Saves TOML, mirrors snapshot | TCP token | Android |
| `set_ebpf_enabled` | C→D | `enabled` | `message` | Saves TOML | TCP token | Android |
| `set_activation_tier` | C→D | `tier` | `message` | **Overwrites `operating_mode`** (`MonitorOnly`→`MonitoringOnly`, else→`Adaptive`, even from `Disabled`!), saves TOML | TCP token | Android |
| `set_system_profile_mode` | C→D | `mode` | `message` | Sets `force_restore` if `Disabled`; never edits `activation_tier` | TCP token | Android |
| `set_disable_all_tweaks` | C→D | `disabled` | `message` | Sets `force_restore` if `true`, saves TOML | TCP token | Android |
| `set_macro_config` | C→D | `macro_orch` | `message` | Forces `charge_hold_enabled=false`, saves TOML (**no validation; live loop ignores 9/10 fields!**) | TCP token | Android |
| `get_journal_status` | C→D | — | `journal_summary` | Clones startup snapshot summary | TCP token | Neither |
| `get_macro_capabilities` | C→D | — | `macro_caps` | Clones `macro_caps` | TCP token | Neither |
| `get_hardware_report` | C→D | — | `hardware` | Clones report | TCP token | Both |
| `export_diagnostic_report` | C→D | — | `exported_path, exported_json` | Writes JSON under mutex (same-ms overwrite, uncapped) | TCP token | Android |
| `safe_disable` | C→D | — | `message` | `operating_mode=Disabled`, `force_restore=true`, ignores TOML save err | TCP token | Android |

---

## 3. Android UI Control → IPC → Rust Backend Audit

| Screen / Component | Control | IPC Command | Rust Backend Reality |
|---|---|---|---|
| `DashboardScreen` | Enable Boost / Game Settings | `upsert_game` / nav | **Live** (flips `monitoring_only=false`); note `"Current FPS"` actually renders `avg_fps` (`112-134`); hides `ESTIMATED` FPS as `"--"` |
| `PerformanceScreen` | Operating Mode / Control Level / Power Profile / Pause All Tweaks | `set_operating_mode`, `set_activation_tier`, `set_system_profile_mode`, `set_disable_all_tweaks` | **Live** (note 3 overlapping off/watch switches; `set_activation_tier` overrides `Disabled`) |
| `PerformanceScreen` | WALT / UFS / Limit Background Apps / Preload Game Files / Game Thread Priority / Graphics Renderer (HWUI) | `set_macro_config` | **NO LIVE BACKEND!** Persists to `garnet-fas.toml` only — `main.rs` never invokes any `macro_orch` actuation helper |
| `PerformanceScreen` | Screen Color Boost / Bypass Charging Guard | None | Static `"Locked"` text |
| `PerformanceScreen` | Boost Style (`adpf_pid`/`discrete_tiers`), Fast Frame Sensor (`eBPF`) | `set_control_mode`, `set_ebpf_enabled` | **Live** (eBPF has CPU-0 & SF-metrics bugs!) |
| `PerformanceScreen` | Global Profile + Custom (`target_fps`, `sensitivity`, `cooldown_ms`, `max_uclamp_min`) | `set_profile`, `update_profile_tuning` | **Live** (`LaunchedEffect(cfg)` clobbers unsaved sliders; `Reset` only resets local UI state) |
| `GamesScreen` | Enabled, Watch Only, Target FPS, Profile, Light Boost Mode | `upsert_game` | **Live** (no delete-game action) |
| `GamesScreen` | Graphics Driver (`ANGLE`), DND, Screen Refresh Override, Render Resolution (`GameManager`) | `upsert_game` | **NO LIVE BACKEND!** Saved to `games.toml` only; `main.rs` never executes them (`display_refresh_override_hz` also unused & not capability-gated) |
| `SystemScreen` | Refresh, Export Report, Logs (latest 50), Turn Off & Restore Defaults | `export_diagnostic_report`, `safe_disable` | **Live** (Export lacks null-check/`try-catch`; no 1-tap re-enable; hardcodes CPU-limit & charge-guard strings at `191,202`) |
| `DiagnosticsScreen` (297 L) | Hardware matrix, Sessions, Filtered Logs | — | **ORPHANED / UNREACHABLE** (not wired into `MainActivity.kt:224-229`) |
| `FasQuickTileService` | Tile tap | `set_system_profile_mode` | **Live** (never promotes `ActivationTier`; stale default `AUTO` bug; socket leak; no lock-screen guard) |

---

## 4. Classified Engineering & Security Findings

### Critical
| ID | Location | Root Cause | Consequence | Fix / Regression Test |
|---|---|---|---|---|
| C-1 | `main.rs:23` + `macro_orch/*` + `config.rs:26-47` | **STILL OPEN in v3.0.5.** None of the 10 `macro_orch` actuation helpers or 7 `enable_*` config flags (nor `gl_driver`, `dnd`, `refresh_override`, `gamemanager_downscale`) are called in `main.rs` or `arbiter.rs`. **Live-confirmed in v3.0.3 soak `baseline.json`:** `enable_walt_tuning=true`, `hwui_renderer="skia_vk"`, `display_refresh_override_hz=120`, `gamemanager_downscale=0.9` were active in config while `journal_summary.total_entries == 0` and `per_game_override_active == false`. | Users toggling v3.0.x macro/per-app controls in Android Manager persist TOML values with **zero runtime effect**. | Wire each feature behind `journal_mgr` + ownership/tier gates (or explicitly gate UI as unimplemented). Add integration test asserting live loop dispatches/restores. |
| C-2 | `observer/ebpf_uprobe.rs:304-334, 1216-1256` | **FIXED in v3.0.4** (was CPU-0-only at `v3.0.3:855`). Now parses `/sys/devices/system/cpu/online` and calls `perf_event_open` per online CPU, closing all fds on error/`Drop`. Minor edge cases remain: no hotplug re-attach, silent partial attach failure (`1222-1231`), early `?` fd leak on `CString::new` (`1206-1207`). | Previously missed CPUs 1–7; multi-CPU attach now present (not yet post-v3.0.3 device-validated). | Log partial CPU attach failures; validate cpulist bounds; fix early `?` fd cleanup. |
| C-3 | `main.rs:543-547, 724, 773-788` | **STILL OPEN in v3.0.5.** `main.rs` discards `_ts` from `drain_timestamps_and_intervals`, unconditionally reads `sf_observer.samples()` (polled every `900 ms`/`1800 ms`), and feeds SF samples into `compute_frame_metrics` (even **twice per tick** at `607` and `780`!) while labeling `source = EbpfQueueBufferSubmission`. | eBPF timings never drive frame pacing/PID/percentiles; telemetry misleads operators. | Feed ringbuf timestamps into a dedicated eBPF ring buffer window (and validate units/drop counts). Test metric divergence. |
| C-4 | `ipc/server.rs:137-218` | Root daemon writes/chmods/chowns `/data/data/.../files/ipc.token.tmp` inside an app-writable directory without `O_NOFOLLOW` or `openat2`. | Compromised app UID (or shared UID) can symlink `ipc.token.tmp` → arbitrary root file overwrite/chown hijack. | Open parent dir fd safely, `open(..., O_WRONLY|O_CREAT|O_EXCL|O_NOFOLLOW, 0600)` or unlink+`O_NOFOLLOW`, `fchmod`/`fchown`/`fsetxattr` on fd. |

### High
| ID | Location | Root Cause | Consequence | Fix / Test |
|---|---|---|---|---|
| H-1 | `ipc/server.rs:36-42`, `main.rs:157-161` | **STILL OPEN.** Token derived from `nanos ^ (pid << 48) ^ const`; falls back to literal `"gfas_fallback_token"`. | Local attacker can guess TCP IPC token and gain root control of `garnet-fasd`. | Read 16–32 bytes from `/dev/urandom` (`getrandom`); fail closed (disable TCP) on error. |
| H-2 | `ipc/server.rs:379-387, 253, 303, 408, 419` | `read_line` allocates unboundedly before checking `MAX_LINE_BYTES`; unbounded thread-per-connection; unauth failures call root `provision_app_token_if_present`. | Any local app with `INTERNET` can OOM-kill root daemon, exhaust threads, or amplify root FS ops. | Use bounded `.take(MAX_LINE_BYTES+1)`, fixed worker pool/conn cap, rate-limit auth fails, remove root re-provision on unauth path. |
| H-3 | `journal.rs:756-765` | Confirmed paired entry clears `intended_*` & `valid_intermediates`; crash between `orig_a` and `orig_b` writes leaves `(orig_a, confirmed_b)`. | Next recovery falsely marks `ExternalOverride` and permanently strands `orig_b` (`ANGLE` pair split). | Retain `(orig_a, confirmed_b)` / `(confirmed_a, orig_b)` during `Recovering` state in paired recovery. Add mid-recovery crash test. |
| H-4 | `journal.rs:849-863` | `read_real_target` ignores `out.status.success()` for `getprop`/`settings get`. | Failed command returns `Ok("")`, risking false `ExternalOverride` or false `Restored`. | Check `status.success()`; return `Err` on non-zero exit. |
| H-5 | `main.rs:147`, `arbiter.rs:132-148` | **STILL OPEN.** Startup calls `open_or_safe_mode` (never runs `recover_journal_file`); `recover_from_crash_backup` writes arbitrary JSON paths with no allowlist & deletes backup even on error. | Crashes bypassed by `service.sh` don't auto-recover inside daemon; tampered legacy backup JSON is an arbitrary-write primitive. | Allowlist sysfs prefixes, keep backup on errors, reconcile startup recovery design. |
| H-6 | `controller/state_machine.rs:616-629` | **STILL OPEN.** In `AdpfPid`, `gpu_opp_boost_steps` increments up to 4 on `GpuBound`/`CombinedCpuGpu` and never decrements on `Stable`. | Pins GPU floor step at max for rest of session. | Add decay/cooldown decrement on `Stable`. |
| H-7 | `cpu/uclamp.rs:254, 797-799, 831-834` | **STILL OPEN.** Promoted hot TIDs are skipped from `hot_samples`, so `promoted.retain` drops them next 4 s window. | Defeats the 2-Tier-1 / 2-Tier-2 cap; can accumulate unbounded tracked TIDs (2+2 per 8 s). | Keep tracking promoted TIDs in `seen` or enforce total cap on `tracked_tids`. |
| H-8 | `cpu/uclamp.rs:760-763, 1033-1045` | **STILL OPEN.** `tracked_tids` not cleared on `primary_pid` change; `restore_task_uclamp_tracked` writes `orig_min` without verifying `pid`/`start_ticks`. | Old game keeps receiving new game's boost; TID reuse on restore modifies unrelated thread's `uclamp.min`. | Clear & restore old PID's `tracked_tids` on switch; verify `start_ticks` before restore. |
| H-9 | `cpu/uclamp.rs:564, 609`, `core_ctl.rs:597`, `main.rs:1150-1151` | **PARTIAL.** `ebpf_uprobe.rs:993-1007` IS `target_arch="aarch64"`-guarded, but `uclamp.rs`, `core_ctl.rs`, and `main.rs` raw syscalls (`275`, `274`, `122`, `26`, `27`) still lack `target_arch`. | Compiling on x86_64 Linux invokes wrong syscalls (`ptrace`, `mincore`, etc.). | Gate with `target_arch = "aarch64"` or use `libc`. |
| H-10 | `module/service.sh:132-136, 215`, `uninstall.sh:14-28, 75`, `post-fs-data.sh:10` | No supervisor lock; `kill` without PID identity check; `service.sh` kills old child without `intentional_stop`; `uninstall.sh` doesn't kill supervisor; `post-fs-data.sh` executes `. "$COUNT_FILE"`. | Concurrent supervisors, wrong-PID kill, respawn race after uninstall, shell execution of corrupted bootcount file. | Use `flock`/lockfile, verify `/proc/$pid/cmdline`, write `intentional_stop` before stop, kill supervisor in uninstall, parse integer safely. |
| H-11 | `android/app/build.gradle.kts:31` | Release build signed with `debug` signingConfig. | Non-production key; update conflicts across rebuilds; security/trust risk. | Configure release keystore outside repo/Source ZIP. |

### Medium
- `ipc/server.rs:290, 355-363, 243`: UDS `0660` bypasses auth with no `SO_PEERCRED`; TCP bind lacks loopback guard.
- `ipc/server.rs:641-646`: `set_activation_tier` flips `operating_mode = Disabled → Adaptive`.
- `ipc/server.rs:519-573, 691-702`: IPC omits range/NaN/package validation (`saturation`, `downscale`, `package` `,`/`-`).
- `macro_orch/mod.rs:76` vs `journal.rs:877-882`: `hwui_override_supported: true` contradicts `__UNSET__` restoration error (`ErrorSafeMode`).
- `thermal/monitor.rs:27-36, 413`: Quantized constant temps trigger false `stale=true` after 10 s → `Estimated` → caps taper `<= 0.75`!
- `thermal/monitor.rs:93-97`: `current_now < 10_000 µA` mis-scaled 1000× as mA.
- `gpu/kgsl.rs:110-112`: `thermal_pwrlevel > 0` skips write without restoring prior `min_freq`.
- `gpu/kgsl.rs:74` & `observer/stats.rs:71`: `NaN` propagation (`NaN.clamp`, ladder won't unlock).
- `cpu/uclamp.rs:96-119, 125-130, 518, 809-810`: Empty `tier*_patterns` matches all threads; `per_game_critical` checked after Tier 2/3; no RT-thread exclusion; no immediate post-write read-back; no `EPERM` backoff.
- `observer/surfaceflinger.rs:77, 138, 303, 410-416, 487-505`: Substring layer collision; `last_present_ns`/ring not cleared on layer switch; TimeStats `.min(240)` bin cap + aliased `low_0_1pct_fps`.
- `game_detection/detector.rs:28-52, 259`: `mount_root` overwrite + dead `else if`; hardcoded `/data/adb/.config/AZenith/app_status`.
- `controller/state_machine.rs:514, 540-546, 105-107`: Checks static `tuning.target_fps <= 60` instead of `effective_target`; `avg` vs `p95` fallback mismatch vs `classifier.rs`; `jank_surge` not gated on `!gpu_bound`.
- `arbiter.rs:185, 281-287, 506, 518`: Drops `target_uclamp_max`; clears backup unconditionally; checks `!az_state.running` instead of `Standalone`; clears `degraded_reason`.
- `main.rs:121-122, 433, 667, 712, 852`: Silent TOML load fallback; same-package PID restart doesn't reset observers; unbounded `st.sessions` growth; `battery_saver=false` hardcoded; `journal_mgr` summary frozen at startup.
- `diagnostics/logger.rs:38-42` & `recorder.rs:129-131`: Unbounded log ignoring `log_level`; `pkg.replace('.', "_")` lacks `/` / `..` sanitization.
- `FasQuickTileService.kt:21-22, 27, 48`, `FasViewModel.kt:88-93, 320-347`, `MainActivity.kt:268`: Stale tile default `AUTO`, socket leak, cold-start double-fetch, unguarded `getExternalFilesDir(null)` export write, hardcoded `38.dp` top inset.
- `perf-lab/main_window.py:40-130, 578-590`, `adb_bridge.py:113-114, 303-345`: Unsynchronized QThread socket race; blocking `readline()` defeats timeout; unquoted shell interpolation of `layer_arg`/`token_path`.
- `tools/package_release.py:21-25, 61-68, 92-102`: Silent downgrade to unsigned/debug APK; omits `*.o`/`*.pftrace`/`local.properties` exclusions; no SHA-256 manifest.
- `ebpf/frame_uprobe.c:81`: License `"Apache-2.0"` (not GPL-compatible; unverified on 5.10 verifier paths).

### New Findings Introduced in v3.0.4 / v3.0.5 (Medium / Low)
- **M-N1 (`ebpf_uprobe.rs:815, 1038, 1049`, `uclamp.rs:496-534`):** `target_pid_map` is capped at `32` in BPF, yet userspace never caps at `32` or excludes non-rendering/webview/service subprocesses; `sys_bpf` update/delete errors are discarded, so >32 PIDs silently drop higher-PID renderers (sorted ascending).
- **M-N2 (`main.rs:522` vs `ebpf_uprobe.rs:17`):** `3_000 ms` PID refresh interval exceeds `2_500 ms` watchdog timeout; a same-package PID change after the 500 ms one-shot recheck can falsely trip the watchdog.
- **M-N3 (`main.rs:596-617`, `surfaceflinger.rs:176`):** Stale SF ring buffer defeats `check_corroborated_fallback` when `observer_error_streak > 0` (`pre_static=false`) or during sparse loading animations (`>= 3` frames/2 s).
- **M-N4 (`ebpf_uprobe.rs:642-670`, `state_machine.rs:1035`, `main.rs:1109-1114`):** Non-monotonic `SystemTime` drives both watchdog timeout and `ControllerLogDeduplicator` `60 s` heartbeat.
- **M-N5 (`ebpf_uprobe.rs:761-789, 903-907`, `main.rs:671`):** `try_attach` only attempts `candidates[0]` (no secondary symbol fallback on initial load failure); `try_fallback_symbol` failure leaves `active_pid_set` populated and `main.rs:671` overwrites the actual attach error.
- **M-N6 (`ebpf_uprobe.rs:1206-1207, 1222-1231, 205-208, 257-261, 1149-1151`):** Early `?` fd leak on `CString::new(libgui_path)`; silent partial per-CPU attach failure; broad `Surface` match lacking `STT_FUNC`/`PF_X`/`e_phentsize < 56`/mul-overflow checks; `target_pid_map` lacks `map_type`/`key_size`/`value_size`/`fd >= 0` checks.
- **L-N1 (`main.rs:459-462, 577-578, 607+780`, `ebpf_uprobe.rs:840-842`):** Transient auto re-arm attach error permanently clears `fallback_was_watchdog`; `latency_fail_streak` increments on SF `Err` even while eBPF active; `compute_frame_metrics` called twice per tick on SF samples when eBPF active; latent `set_target_pids` passes `now_ms=0` (would disable watchdog if called non-empty when already populated).

### Live-Observed Anomalies from v3.0.3 37.66-Min Soak (`benchmarks/soak_1h_20261219_121706/`)
- **Battery wattage blind spot (`baseline.json`, `final.json`):** `battery_status` reported `"Charging"` continuously while level fell `38% → 23%` (`~1.0–1.1 A` at `3.63–3.74 V`), so `compute_battery_watts` emitted **`0.0 W`** for the entire 37.7 minutes.
- **Quantized-sensor false stale confirmed:** `baseline.json` showed `stale_sensor_count=1`, `sensor_confidence="estimated"`, `thermal_taper_scale=0.5755`.
- **`app > req` log anomaly (`daemon_logs.log:38, 49`):** `Recovery_tier3_gpu0_big3; req=402 app=410` and `req=151 app=410` (applied uclamp `410` exceeded `req`).
- **PID flipping (`events.jsonl:2-12`, `daemon_logs.log:20`):** Foreground PID flipped `23154 ↔ 23155` (and transient `18083`). Note `main.rs:453` still ignores same-package PID changes.
- **v3.0.3 soak triggers fixed in v3.0.4/v3.0.5:** Single-PID `23154` tripped `ebpf_watchdog_zero_events_1500ms` 1 s after detect (`daemon_logs.log:22`); `122/187` (`65.2%`) lines were alternating `thermal_limited_release` (62×) / `thermal_hysteresis_hold` (60×).

### Low / Informational
- Dead/orphaned code: `DiagnosticsScreen.kt` (297 L), `AdpfPidController::freeze_positive_integral()` (`state_machine.rs:39-43`), `SiliconOppCalibration::from_topology()` (`core_ctl.rs:137-143`), `JournalValue` unused in journal structs (`journal.rs:13-52`), `enable_profile_notifications` (`config.rs:88`).
- `config.rs:431`: Fixed `with_extension("tmp")` atomic temp filename collision risk.
- `android/local.properties` (contains `sdk.dir=C\:\\Users\\jahnm\\AppData\\Local\\Android\\Sdk`) is bundled inside `releases/GarnetFAS-Source.zip`.
- `perf-lab` + `tools/run_*` still use legacy v1/v2 `set_operating_mode`/`set_profile` IPC and misclassify AZenith caps as `hw_throttled`.

---

## 5. Packaging & Release Verification (Checked Directly on Disk — v3.0.5)

| Artifact | Size (B) | SHA-256 | Notes |
|---|---|---|---|
| `GarnetFAS-KernelSU-v3.0.5.zip` | 1,990,974 | `fe2c4b846c1765e42fea6c04acb201d3f0581669bf7e9669ddda0e2a6bb06a2d` | All 11 payload files match disk & `GarnetFAS-Manager-v3.0.5.apk` byte-for-byte! Pure LF on all `.sh` (`crlf=0`), `0755` exec bits, zero `system/` overlays |
| `GarnetFAS-Manager-v3.0.5.apk` | 2,377,263 | `e9ecd1fa6910cf7b2f376812bcaff48f7ae120022e61a36ca02323ed465af45b` | `versionCode=305`, `versionName=3.0.5`, debug-signed release |
| `GarnetFAS-KernelSU-v3.0.4.zip` | 1,990,140 | `47f531c8477dccf09b513c43a41861457285b79a59bb691a2c435c09bf014a92` | Archived intermediate release |
| `GarnetFAS-Manager-v3.0.4.apk` | 2,377,263 | `fddfdb0c19ac6393b00409bf5a2eacacbfd117c1756708be197d279fdd1cc115` | Archived intermediate release |
| `bin/garnet-fasd` (in v3.0.5 ZIP) | 1,392,104 | `f94a3a0bf7e0b7ec...` (matches `engine/target/aarch64-linux-android/release/garnet-fasd`) | ELF64 LE DYN AArch64, built `2026-12-19 13:23:27` |
| `ebpf/frame_uprobe.o` | 7,272 | `acd0f83653c5edfb57571466fe979737b8ac2cbe0cae247a90011cdc3372a586` | ELF64 LE REL BPF, `uprobe/queue_buffer` (240 B), `maps` (40 B: **HASH(32)** + RINGBUF 16384), `license="Apache-2.0\0"`, built `13:06:10`, matches v3.0.5 ZIP |
| `GarnetFAS-Source.zip` | 7,681,931 | `e6a0b3c9b12deb8539c24bbbfaf252aa4e6f1a60b5c96e56e96f137aedfc0711` | **210 entries**, `.agents=0`, `AZenith-*.zip=0`, `releases/=0`, `build/target/.venv/dist=0`, `soak_1h=8`, `GARNET_FAS_*=7`, **0 byte mismatches vs disk**; **still contains `android/local.properties`** |

Earlier historical releases in `releases/` (`v1.0.0`, `v1.1.0`, `v1.2.0`, `v2.0.0`, `v3.0.0`, `v3.0.1`, `v3.0.2`, `v3.0.3`, `v3.0.4`) remain archived alongside `v3.0.5`.

---

## 6. Documentation Accuracy Cross-Check

| Existing Doc | Stated Version | Contradictions / Outdated Claims vs Source |
|---|---|---|
| `README.md` | v3.0.0 | Stale version (disk is v3.0.5); implies full standalone macro feature set is live (actually library-only) |
| `ARCHITECTURE.md` | v3.0.0 | Claims `journal.rs` 7-step protocol guards live runtime writes (not wired in `main.rs`); stale version |
| `SAFETY.md` | v3.0.0 | Claims opt-in Tier 1 `SCHED_OTHER` nice `-6` + `ioprio_set` and WALT exist (absent in `engine/src/`); line 29 phrasing ambiguous (`disable_all_tweaks = false`) |
| `AZENITH_INTEGRATION.md` | v3.0.0 | Claims AZenith profile/modes shown in System tab (UI removed in v3.0.1); WALT tuning unimplemented in `main.rs` |
| `CHANGELOG.md` | v3.0.5 | Accurate chronology through v3.0.5, **except** v3.0.0 claims `posix_fadvise`, `nice=-6/ioprio`, and live 7-step journal writes which are absent in code |
| `DEVELOPMENT.md` | v3.0.0 | Manual APK check expects `versionCode="300"` / `3.0.0`; says NDK/JDK/Gradle versions not enforced in scripts |
| `docs/KNOWN_LIMITATIONS.md` | v3.0.0 | Says zero v3.0.0 features tested on device, conflicting with `CHANGELOG.md` v3.0.1 "Live Device" fixes & `benchmarks/soak_1h_20261219_121706/` |
| `docs/INSTALLATION.md` | v1.2-era | Outdated `operating_mode=monitoring_only` & AZenith coexistence wording |
| `docs/RECOVERY_AND_UNINSTALL.md` | v1.2-era | Outdated `overrides_backup.json` / `SysfsSnapshotGuard` / deletes malformed JSON (conflicts with v3.0.0 `ErrorSafeMode` preserving corrupt journal) |
| `BENCHMARKS.md` | v1.0.0 | Claims Condition A uses `gpubusy` delta (`adb_bridge.py` reads `gpu_busy_percentage` first, then cumulative `gpubusy`); labels `97 vs 366–370` windows "comparable" (~3.8× asymmetry) |
