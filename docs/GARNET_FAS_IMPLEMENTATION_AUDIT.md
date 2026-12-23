# GARNET FAS — Implementation, UI, IPC, Security & Release Audit (v3.1.2)

> **HISTORICAL DOCUMENT — Original version: `v3.1.2` (2026-12-19).** Preserved as an audit snapshot only. Do **not** use as current operating instructions (`v4.0.0+` removed AZenith integration and added session history, export, Thermal Supervisor, and `v4.2.0` remediation). See [docs/README.md](README.md) for current guides.

> Complete read-only audit of `garnet-fas/` at **v3.1.2** (`versionCode=312`, commit `9cd9323`). Updated from `v3.0.3` → `v3.0.5` → `v3.1.2` on 2026-12-19. Every claim cites verified source lines. Zero working source files modified.

---

## 1. Repository File Summary (242 non-`.agents`/non-build/non-`.venv` files)

| Path | Lang | Lines / Size | Component | Status |
|---|---|---|---|---|
| `engine/Cargo.toml`, `.cargo/config.toml`, `src/lib.rs` | TOML/Rs | 27+3+25 | Build/Core | `3.1.2`, `monotonic_ms()`, hardcoded Windows NDK path |
| `engine/src/main.rs` | Rs | 1,396 | Daemon | `ebpf_window`, `cached_sf_metrics`, `mono_now`, `truncate(50/20)` |
| `engine/src/types.rs`, `config.rs` | Rs | 796+570 | Core/Config | `write_atomic` `.tmp.{pid}.{nanos}`; no schema changes v3.0.5→3.1.2 |
| `engine/src/arbiter.rs` | Rs | 603 | Control | `ALLOWED_SYSFS_PREFIXES`, `Standalone` KGSL gate |
| `engine/src/journal.rs` | Rs | 959 | Recovery | `Recovering` guard (single), `matches_recovery_intermediate`, `status.success()` |
| `engine/src/ipc/{mod,protocol,server}.rs` | Rs | 2+140+1,091 | IPC | CSPRNG token, loopback, `read_bounded_line`, 8 clients, `SO_PEERCRED`, FD token write |
| `engine/src/observer/{mod,ebpf_uprobe,surfaceflinger,stats}.rs` | Rs | 3+1,716+640+403 | Observer | Single-FD uprobe, `DominantProducerTracker`, `1.0 ms` dedup, `ebpf_window` helpers |
| `ebpf/frame_uprobe.c` / `.o` | C/ELF | 91 / 7,944 B | eBPF | `24 B` event (`producer_ptr` from `x0`), `HASH(32)`, `RINGBUF(16 KiB)`, `"Apache-2.0"` |
| `engine/src/controller/{mod,classifier,profile_fsm,state_machine}.rs` | Rs | 3+158+161+1,070 | Control | H-6 decay, `!gpu_bound` surge, `effective_target`, `ControllerLogDeduplicator` |
| `engine/src/cpu/{mod,uclamp,core_ctl}.rs` | Rs | 2+1,331+646 | CPU | `find_all_package_pids` (32 cap), RT excl, `EPERM` backoff, `start_ticks` restore, `aarch64` guards |
| `engine/src/gpu/{mod,kgsl}.rs`, `thermal/{mod,monitor}.rs` | Rs | 1+138, 1+626 | GPU/Thermal | `NaN` filter, `pwrlevel>0` restore (bypassed), 120s+swing stale, sticky `µA` |
| `engine/src/game_detection/{mod,detector}.rs`, `az_enith/{mod,adapter}.rs` | Rs | 1+445, 1+308 | Detection | `v1_root`/`v2_root`, `az_dir` parameterized, 4-signal AZenith probe |
| `engine/src/macro_orch/*` (8 files) | Rs | 898 total | Macro | Read-only probes live; actuation helpers **pending v3.2** |
| `engine/src/diagnostics/*` (4 files) | Rs | 574 total | Diagnostics | Hardware probe, `SelfCpuSampler`, ring logger, recorder/scorecards |
| `engine/tests/engine_tests.rs` | Rs | 4,344 | Tests | **48 `#[test]` functions, 0 `#[ignore]`** |
| `module/*` (6 files) | Prop/Sh | 534 total | Module | Pure LF (`crlf=0`); safe `BOOTCOUNT`, lockdir, `is_matching_pid`, supervisor kill |
| `android/app/src/main/java/...` (**12 `.kt` files**) | Kt | ~3,850 | Android | **`DiagnosticsScreen.kt` deleted in v3.1.0**; `v3.2` toggles disabled & badged |
| `perf-lab/` (15 code/test + 5 synthetic + `dist/`) | Py | 3,157+ | Perf Lab | Legacy IPC v1/v2, 10 pytest tests |
| `tools/` (7 files) | Py/PS1 | 1,653 | Tools | `package_release.py` excludes `local.properties` & `*.pftrace` |
| `audit/` (10), `research/` (5), `benchmarks/` (45), `releases/` (27) | Misc | Data/Bin | Data/Rel | Dec 12–13 2026 audits + **v3.0.3 37.7-min soak** + v1.0.0–v3.1.2 releases |

---

## 2. Prior Findings Tracker (`v3.0.3` → `v3.1.2`)

| ID | Prior Issue | v3.1.2 Status | Exact Evidence / Residual |
|---|---|---|---|
| **C-1** | `macro_orch/*` unwired | **OPEN (Intentional, Pending v3.2)** | `main.rs:23,153,376` probe only; Android UI disables & badges toggles `"Pending v3.2 Runtime Wiring"` (`PerformanceScreen.kt:207-292`, `GamesScreen.kt:145-209`) |
| **C-2** | eBPF CPU-0-only attach / `CString` leak | **PARTIAL / CHANGED** | `CString` leak **FIXED** (`ebpf_uprobe.rs:1354-1355`). v3.0.4 attached all CPUs; **v3.1.2 deliberately switched to single-FD attach** (`select_single_uprobe_cpu`, `1487-1505`) to stop 8× duplicate traps on Linux `5.10.272-gki`. `partial_warn` is now dead (`956, 1505`); hotplug re-attach & single-CPU upper bound open |
| **C-3** | eBPF timestamps discarded; SF fed to metrics; double compute | **FIXED** | `main.rs:602-608, 681-691, 890-906` feeds `ebpf_window` into `compute_frame_metrics_from_timestamps`; `cached_sf_metrics` eliminates double SF compute (`680, 715, 862, 876, 909`) |
| **C-4** | Symlink-following root write on `ipc.token.tmp` | **PARTIAL** | FD-based `O_WRONLY\|O_CREAT\|O_EXCL\|O_NOFOLLOW\|O_CLOEXEC` + `fchmod`/`fchown`/`fsetxattr` (`server.rs:326-361`), `lsetxattr` (`266`), `symlink_metadata` (`244-248, 275-279, 302-307`). **Still open:** no `dirfd`/`openat`/`renameat` (TOCTOU between check & op), `pkg_dir` uses `fs::metadata` (`232`), predictable `ipc.token.tmp.{pid}` (`301`), `generate_or_load_token` uses `fs::write` before `chmod` (`104-110`), `O_NOFOLLOW` `0o400000` assumes x86_64 off aarch64 (`313-314`), `provisioned=true` even if `!xattr_ok` (`361-365`) |
| **H-1** | Predictable token + `"gfas_fallback_token"` | **FIXED** | `generate_random_token` reads 32 B `/dev/urandom` (`server.rs:36-50`); TCP disabled if `None` (`main.rs:161-172`) |
| **H-2** | Unbounded `read_line`, threads, unauth re-provision | **FIXED (minor caveats)** | `read_bounded_line` (`65,536 B`, `server.rs:54-66`), `MAX_CONCURRENT_IPC_CLIENTS=8` (`17, 483-491`), unauth re-provision removed, 150 ms sleep on bad `Auth` (`649-656`), disconnect after 3 unauth cmds (`660-670`). **Caveat:** `bad_json` (`637-640`) doesn't count toward disconnect, letting a client pin a slot! |
| **H-3** | Paired ANGLE mid-recovery crash strands `orig_b` | **PARTIAL** | Fixed for single confirmed write (`matches_recovery_intermediate`, `journal.rs:773-775`). **Still open** for a *second* write on an `Owned` paired entry (`503-531` clears `confirmed_a/b`) |
| **H-4** | `read_real_target` ignores `getprop`/`settings` exit code | **FIXED** | `out.status.success()` checked (`journal.rs:870-872, 881-886`) |
| **H-5** | Startup skips journal recovery; crash backup arbitrary write | **PARTIAL** | `ALLOWED_SYSFS_PREFIXES` + `..`/`\0` guard + keeps backup on err (`arbiter.rs:124-176`). **Still open:** `restore_task_uclamp_tids` err ignored (`164`), no `canonicalize`/`O_NOFOLLOW`, `main.rs:147` still calls `open_or_safe_mode` (no startup `recover_journal_file`) |
| **H-6** | `AdpfPid` never decrements `gpu_opp_boost_steps` | **FIXED** | Decays on `good_streak.is_multiple_of(recover_windows)` (`state_machine.rs:618-633`) |
| **H-7** | `HotTidTracker` cap defeat | **PARTIAL** | Dummy samples retain tracked TIDs (`uclamp.rs:897-904`). **Still open:** RT/unreadable threads occupy promotion slots permanently (`278, 288, 957-958`); guard `953` runs *after* mutation; dead TIDs not pruned from `promoted`/`eperm_backoff_until_ms`; `retain_alive_promoted` dead code |
| **H-8** | `tracked_tids` kept across PID change; no `start_ticks` on restore | **FIXED** | Restores & clears on `primary_pid \|\| primary_start_ticks` change (`uclamp.rs:856-863`); `should_restore_tracked_tid` (`1161-1187`, bypasses only if `thread_start_ticks == 0`) |
| **H-9** | Unguarded raw aarch64 syscalls | **FIXED** | All 5 sites (`ebpf_uprobe.rs:993-1007`, `uclamp.rs:628-738`, `core_ctl.rs:597-627`, `main.rs:1282-1323`) now `cfg(target_arch = "aarch64")`-guarded |
| **H-10** | Shell `bootcount` exec, no lock, PID kill, uninstall race | **PARTIAL** | Safe `BOOTCOUNT` parse (`post-fs-data.sh:8-15`), `mkdir` lockdir + `is_matching_pid` + `intentional_stop` (`service.sh:20-32, 144-163`), supervisor killed first (`uninstall.sh:26-56`). **Still open:** `uninstall.sh:64-81` unguarded `awk` fallback writes arbitrary `NODE_PATH` & deletes `$BACKUP_JSON` unconditionally; `service.sh:46` unescaped `sed -i`; stale-lock `rm -rf` race (`152-153`); lock leaked on line `170`; no log rotation; misses multi-user token cleanup |
| **H-11** | Release APK signed with `debug` key | **STILL OPEN** | `android/app/build.gradle.kts:31` (`signingConfig = signingConfigs.getByName("debug")`) |
| **M-N1** | `>32` PIDs & ignored `sys_bpf` errs | **FIXED** | Capped at 32 (`ebpf_uprobe.rs:1019-1024`, `uclamp.rs:515-590`); `sys_bpf` returns errno errs (`1262-1303`) |
| **M-N2** | `3 s` PID refresh > `2.5 s` watchdog | **FIXED** | `500 ms` fast / `1 s` silent or flip / `3 s` only when healthy (`main.rs:566-577`) |
| **M-N3** | Stale SF ring buffer defeats watchdog | **FIXED** | Fresh-frame gate (`main.rs:719-725`) |
| **M-N4** | Non-monotonic `SystemTime` timers | **PARTIAL** | `monotonic_ms()` on watchdog, dedup, PID/SF/policy, ladder, thermal, arbiter (`main.rs:355+`); `display_mon`, `profile_fsm`, `controller.step`, `self_cpu` still use `loop_start` |
| **M-N5** | `try_attach` & `try_fallback_symbol` errors | **FIXED** | Loops all candidates (`ebpf_uprobe.rs:939-985`); returns `Result` & preserves err + `fallback_was_watchdog=true` (`1070-1145`) |
| **M-N6** | ELF checks & `target_pid_map` schema | **PARTIAL** | `STT_FUNC`/`PF_X`/`e_phentsize`/phdr+symtab overflow + `HASH(1), 4, 4` validated. Unchecked arith remains in `parse_elf64_shdrs`, `file_off`, `parse_bpf_object`, `patch_bpf_lddw_reloc` |
| **L-N1** | `fallback_was_watchdog`, `latency_fail_streak`, `now_ms=0` | **PARTIAL** | `latency_fail_streak` (`main.rs:648-658`) & `now_ms=0` (`ebpf_uprobe.rs:1056`) **FIXED**; transient re-arm still clears `fallback_was_watchdog` (`main.rs:485-512`) |

---

## 3. Active Remaining Findings in v3.1.2 (Prioritized)

### High
1. **`module/uninstall.sh:64-81`:** Legacy `awk` fallback writes arbitrary `NODE_PATH` without allowlist/`[ -L ]` check and deletes `$BACKUP_JSON` unconditionally even if `--restore-backup` intentionally preserved it on error.
2. **`android/app/build.gradle.kts:31`:** Release APK signed with `debug` key.
3. **`engine/src/ipc/server.rs:232-365, 104-110` (C-4 residual):** Missing `dirfd`/`openat`/`renameat` (TOCTOU symlink race in app-writable `files/`); `fs::metadata` on `pkg_dir`; `fs::write` before `chmod 0600` on `token_path`.

### Medium
4. **`engine/src/observer/ebpf_uprobe.rs:461-466, 396-496`:** Stale re-lock after 1.5 s lets a single overlay/toast frame hijack the producer lock until `>=10 && 2x`; raw `producer_ptr` keyed without `pid` (ABA / cross-PID collision); `1024`-entry cap shrinks 2 s window under bursts.
5. **`ebpf/frame_uprobe.c:79-87`:** No kernel-side dedup or drop counter; 16 KiB ringbuf silently drops >512 events (`"Apache-2.0"` license unchanged).
6. **`engine/src/thermal/monitor.rs:143-149, 114-121, 490-499`:** `"Charging"` + positive `current_now` returns `0.0 W` while draining until integer `%` drops; cold-start `< 10_000 µA` scales 1000×; any single unreadable thermal zone degrades confidence to `Estimated` (caps taper `0.75`, disables KGSL).
7. **`engine/src/arbiter.rs:582-591` vs `gpu/kgsl.rs:112-115`:** `thermal_pwrlevel > 0` KGSL restore is bypassed because `state_machine.rs:932` sets `gpu_min_freq_hz = None`.
8. **`engine/src/ipc/server.rs:637-640, 687-1080, 1032-1065`:** `bad_json` can pin one of 8 shared IPC slots indefinitely; no `ErrorSafeMode` gate on mutating IPC commands; mutating handlers edit memory before `save_config_atomic`; `export_diagnostic_report` writes non-atomically under mutex with default umask.
9. **`engine/src/journal.rs:456-484, 503-531, 806-827`:** `write_paired_with_ops` omits `Recovering` guard and clears `confirmed_a/b` on 2nd write (H-3 edge); no read-back after recovery writes; `EphemeralThread` stubbed; `save()` errors swallowed in 7 sites; no `0o600`/`O_NOFOLLOW`/`flock`.
10. **`engine/src/arbiter.rs:211, 234-238, 308, 525, 593`:** Drops `_max` (`uclamp_max`); ignores `restore_task_uclamp_tracked` errors; overwrites `plan.applied_uclamp_min` (can still log `app > req` on EPERM/error!); unconditionally clears `degraded_reason`.
11. **`engine/src/cpu/uclamp.rs:1017, 1190-1199, 446-498`:** Per-tick `EINVAL` retry storm when capped `< requested_min`; `restore_task_uclamp_tids` lacks `start_ticks` and forces `0`; `find_related_game_pids` lacks noise filters/cap; `apply_top_app_cgroup_uclamp` hardcodes v1 path; `SysfsSnapshotGuard` lacks path allowlist.
12. **`IpcClient.kt:39, 306, 292`, `FasQuickTileService.kt:22, 43-50, 80`:** `close()` locks `synchronized(this)` vs coroutine `mutex`; unbounded `readText()` on `ipc.token`; tile lacks `isLocked` guard and reuses cached `currentMode`.
13. **`module/service.sh:46, 145-171`:** Unescaped `$DEVICE`/`$MODEL` in `sed -i`; stale-lock race; lock leaked on recovery failure; unbounded logs.

### Low / Hygiene
- `main.rs:129-130, 485-512, 640+811, 832-836, 1030, 1129, 1239-1241`: silent TOML fallback, transient re-arm clears `fallback_was_watchdog`, double `dumpsys` on reprobe, 1 dropped inter-batch CSV interval/tick, hardcoded `battery_saver=false`, hardcoded `"23122PCD1G"` in loop snapshot, `parse_arg` lacks `--flag=val`, `last_logged_producer` not reset on exit, unjoined token-retry/IPC threads.
- `stats.rs:50, 186-203`, `core_ctl.rs:53, 137, 407, 555`, `state_machine.rs:39, 473, 542, 729`, `detector.rs:166, 242, 414`.
- `FasViewModel.kt:59, 75-92, 129, 387-388`: no `onCleared()` socket close, racy duplicate `refreshSecondaryData()`, unused `get_sessions` poll. `PerformanceScreen.kt:88-95, 191-199`: `LaunchedEffect(cfg)` clobbers unsaved Custom sliders; misleading unlock hint.
- `tools/package_release.py:5, 16, 58-61`: stale `"v1.1.0"` fallback, warns only on missing binary, no signature/SHA-256 check, hardcoded Windows `ROOT`.
- `perf-lab/`: still legacy v1/v2 IPC, unsynchronized QThread socket race, blocking `readline()`, unquoted shell interpolation.

---

## 4. Packaging & Release Verification (Checked Directly on Disk — v3.1.2)

| Artifact | Size (B) | SHA-256 | Notes |
|---|---|---|---|
| `GarnetFAS-KernelSU-v3.1.2.zip` | 2,012,018 | `91bd8de08191f3168e59928c77dc40e0033129ce6b4e018b209476c7fc87bc81` | All 11 payloads match disk & APK byte-for-byte; pure LF `.sh` (`crlf=0`), `0755`, zero `system/` overlays |
| `GarnetFAS-Manager-v3.1.2.apk` | 2,377,263 | `effca42dc0b04bf28c04df3e5c3ab8b1637e1551e469c265b683fc0ef5fbafe6` | `versionCode=312`, `versionName=3.1.2`, debug-signed |
| `bin/garnet-fasd` (in v3.1.2 ZIP) | 1,429,280 | `aca20d17ee81867f...` (matches disk release binary) | ELF64 LE DYN AArch64, built `2026-12-19 17:33:51` |
| `ebpf/frame_uprobe.o` | 7,944 | `19e20b70114540f719c02659bf4871ddc68884e95f2abcf2cf68d85ada423080` | ELF64 LE REL BPF, `uprobe/queue_buffer` (264 B), `HASH(32)` + `RINGBUF(16384)`, `"Apache-2.0\0"`, built `17:29:37` |
| `GarnetFAS-KernelSU-v3.1.1.zip` / APK | 2,010,252 / 2,377,259 | `81ae6bac...` / `a7468fed...` | Archived intermediate |
| `GarnetFAS-KernelSU-v3.1.0.zip` / APK | 2,010,063 / 2,377,263 | `dcfeff12...` / `aa3185c5...` | Archived intermediate |
| `GarnetFAS-Source.zip` | 6,846,191 | `204d99f69a546060fb3e47373f617aefa8a5aab7ef3b45deffe7721c05183a6f` | `207` entries, `.agents=0`, `AZenith-*.zip=0`, **`local.properties=False`**, `pytest_cache=0`, `build_artifacts=0`, `soak_1h=8`. **6 docs mismatched vs disk** (edited `17:47:32`, after ZIP built `17:35:40`: `DEVELOPMENT.md`, `README.md`, `SAFETY.md`, `docs/{INSTALLATION,KNOWN_LIMITATIONS,RECOVERY_AND_UNINSTALL}.md`) |

---

## 5. Documentation Accuracy Cross-Check (v3.1.2)

- **Updated to `v3.1.2`:** `README.md`, `SAFETY.md`, `DEVELOPMENT.md`, `CHANGELOG.md`, `docs/INSTALLATION.md`, `docs/RECOVERY_AND_UNINSTALL.md`, `docs/KNOWN_LIMITATIONS.md`.
- **Stale version headers:** `ARCHITECTURE.md` (`v3.1.0`), `AZENITH_INTEGRATION.md` (`v3.1.0` / `v3.0.0`).
- **Remaining contradictions vs code:**
  1. `SAFETY.md:22-26` states *"Every controlled write uses `recovery_journal.json`"*, contradicting `ARCHITECTURE.md:5` and actual code (`main.rs` uses `SysfsSnapshotGuard` + `overrides_backup.json`; journal runtime hooks deferred to `v3.2.0`).
  2. `SAFETY.md:33` & `docs/RECOVERY_AND_UNINSTALL.md:12` say failed recovery preserves backup files, contradicting `module/uninstall.sh:80` unconditional `rm -f "$BACKUP_JSON"`.
  3. `README.md:88-89`, `docs/INSTALLATION.md:28-29`, `SAFETY.md:28` use `"Adaptive"` / `"Monitor Only"` while `PerformanceScreen.kt` displays `"Smart Boost"` / `"Watch Only"` / `"Off"`.
  4. `ARCHITECTURE.md:36-38` diagram shows `macro_orch` blocks inside `garnet-fasd` without marking them unwired.
  5. `GarnetFAS-Source.zip` (`17:35:40`) is slightly behind the `17:47:32` doc refresh.
