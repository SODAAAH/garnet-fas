# GARNET FAS — Test Traceability, Perf Lab & Verification Matrix

> Complete offline inspection of `engine/tests/engine_tests.rs` (**3,693 lines**, **42 `#[test]`**, **0 `#[ignore]`**) and `perf-lab/tests/test_perf_lab.py` (**373 lines**, **10 tests**). Zero tests exercise live Android/Linux syscalls (`bpf()`, `perf_event_open`, `sched_setattr`, `fadvise`, binder txn 1022, Unix sockets) or real `/sys`, `/proc`, `dumpsys`, `settings`, or `setprop`. Note: tests were inspected statically during this read-only audit (no build output directory mutation performed).

---

## 1. Rust Shared Test Helpers (`engine/tests/engine_tests.rs:28-96`)

- **`MockHardwareBackend` (`28-83`):** In-memory call counters (`task_uclamp_calls`, `cgroup_uclamp_calls`, `core_ctl_calls`, `gpu_floor_calls`, `restore_calls`). `apply_task_uclamp` always returns `1`; conflates `last_uclamp_min` across task and cgroup calls.
- **`steady_samples(count, period_ns)` (`85-96`):** Evenly spaced `FrameSample`s starting at `1_000_000_000 ns`, `frame_ready_ns = t - 1_000_000`.
- **Inline fixtures:** Temp dirs (note fixed collision-prone names at `550`, `576`, `591`, `719`), PID-scoped temp dirs, closure-backed KV stores, synthetic 512 B aarch64 ELF64, repo `config/garnet-fas.toml` (`CARGO_MANIFEST_DIR`), and CWD-relative `../ebpf/frame_uprobe.o` (`2224`).

---

## 2. Complete Rust Test Inventory (42/42 `#[test]`)

| # | Test Name | Lines | Feature / Subsystem | Fixture | Verified Behavior & Skeptical Notes |
|---|---|---|---|---|---|
| 1 | `test_safe_defaults_are_monitoring_only_and_gpu_safe` | `98-112` | Config defaults | Repo TOML | Checks only `operating_mode==MonitoringOnly` and `!allow_gpu_min_freq` |
| 2 | `test_frame_metrics_steady_120fps` | `114-131` | Stats | `steady_samples` | `Measured`, `avg≈120`, 0 misses, `p99<8.5` |
| 3 | `test_frame_metrics_drops_and_idle_gap_filtered` | `133-159` | Stats | 50+gap+50 | `100<avg<120`, `missed>=4`, `low_1pct<70` (doesn't assert gap boundary) |
| 4 | `test_sf_latency_parser_ignores_pending_int64_max` | `161-170` | SF `--latency` | 4-line text | `refresh_period_ns==8_333_333`, `len==2` |
| 5 | `test_sf_layer_selection_prefers_surfaceview` | `172-184` | SF layer pick | 5-line text | Picks `SurfaceView[...](BLAST)#7693` |
| 6 | `test_classifier_distinguishes_cpu_gpu_and_thermal` | `186-269` | Classifier | Synthetic | `CpuBound`, `GpuBound`, `ThermalLimited` |
| 7 | `test_controller_hysteresis_thermal_and_observer_failure_decay` | `271-385` | Controller | Synthetic | 2-tick trigger, observer drop→0, thermal→0 (**no hysteresis hold/gradual decay tested**) |
| 8 | `test_arbiter_strictly_blocks_writes_in_monitoring_only_and_observer_failure` | `387-473` | Arbiter | `MockHardwareBackend` | `MonitoringOnly`=0 calls; `Adaptive`=1 each; bad observer restores |
| 9 | `test_azenith_running_blocks_kgsl_and_profile_change_restores` | `475-546` | Arbiter/AZenith | `MockHardwareBackend` | AZ running→`gpu=0`; profile change restores |
| 10 | `test_snapshot_guard_and_crash_backup_recovery` | `548-572` | `SnapshotGuard` | Fixed temp file | Drop restores `"2"`; hand-crafted JSON (no `tids`) recovered & deleted |
| 11 | `test_azenith_gameinfo_parser` | `574-587` | AZenith parser | Fixed temp file | Parses MLBB PID & `NULL 0 0` |
| 12 | `test_ipc_dispatch_protocol_and_safe_disable` | `589-712` | IPC dispatch | In-memory | Only 3 requests (`Ping` mismatch `99`, `SetProfile`, `SafeDisable`) |
| 13 | `test_crash_and_uninstall_backup_restores_exact_captured_sentinels` | `714-751` | Crash backup | Fixed temp dir | Restores `"18.75"`/`"1"` (**never invokes `uninstall.sh`!**) |
| 14 | `test_simultaneous_gpu_saturation_and_thermal_warning_not_hidden` | `753-818` | Classifier+Ctrl | Synthetic | `ThermalLimited` keeps `gpu_saturated` & `thermal_warning` flags |
| 15 | `test_snapshot_guard_deduplicates_writes_and_tracks_dirty` | `820-844` | `SnapshotGuard` | PID temp dir | Dirty flag only (doesn't assert write skipped on disk) |
| 16 | `test_thermal_monitor_filters_disabled_zones_and_garnet_cdevs` | `846-911` | Thermal monitor | PID temp dir | Skips disabled zones; reads `batt_therm`/`quiet_therm`/cdevs |
| 17 | `test_top_app_cgroup_game_detection_prefers_main_pid_and_ignores_cached` | `913-969` | Game detector | PID temp dir | Skips `oom_score_adj=900` & `:UnityKillsMe`; parses `topResumedActivity` |
| 18 | `test_single_big_core_saturation_classifies_cpu_bound` | `971-1029` | Classifier | Synthetic | Single-core sat & late fence→`CpuBound` |
| 19 | `test_thermal_hysteresis_holds_for_skin_and_battery_domains` | `1031-1145` | Ctrl hysteresis | Synthetic | Skin/batt hold & exit (CPU/GPU not swept) |
| 20 | `test_severity_escalation_gradual_core_ctl_recovery_and_eco_respect` | `1147-1323` | Ctrl escalation | Synthetic | Warmup returns discarded (`1202-1218`); conditional `if ==640` (`1236`) |
| 21 | `test_weighted_uclamp_scoped_cgroup_and_dual_window_blast_fence` | `1325-1432` | Weights/BLAST | Mock+synthetic | `640/640/480/256/0`; `last_uclamp_min==192` (doesn't check call count) |
| 22 | `test_v120_config_migration_and_invalid_preservation` | `1434-1514` | Migration | PID temp dir | v1.1→v1.2 merge, forces `respect_thermalcore=true`, broken TOML untouched |
| 23 | `test_v120_thermal_taper_and_invalid_sensor_safety` | `1516-1625` | Taper/empty dir | PID temp dir | Empty dir only (**no NaN/negative/corrupt/stuck sensor test!**) |
| 24 | `test_v120_cpu_topology_discovery_and_sched_hardening` | `1627-1712` | Topology/`EINVAL` | Temp+closure | **Comment says reject `Godot`, assertion accepts `Godot=>Some(1)`!** |
| 25 | `test_v120_static_session_decay_cadence_guard_and_malformed_backup` | `1714-1836` | Static/30fps/corrupt | Synthetic+temp | `static_session:true` on fresh idle ctrl; dead `mock.restore_all()` at `1833` |
| 26 | `test_v200_silicon_opp_calibration_and_hysteresis_snap` | `1838-1889` | OPP calib | PID temp dir | `big_migration_floor==368`, `±20` holds snap |
| 27 | `test_v200_adpf_pid_asymmetry_anti_windup_jank_surge_and_hold` | `1891-2043` | ADPF PID/Hold | Pure | Deadband, attack>decay, GPU freeze, surge 0→peak→decay, hold (**no expiry test**) |
| 28 | `test_v200_predictive_thermal_mpc_and_tdp_routing` | `2045-2154` | Thermal MPC/TDP | PID temp dir | `70→73°C/1.5s` predictive taper; TDP conserve (**no cooling recovery**) |
| 29 | `test_v200_dynamic_target_ladder_and_hot_tid_tracker` | `2156-2213` | Ladder/HotTid | Pure | 120→60 lock `>=2500ms`; 1-tick unlock; `EngineLoop` promoted (only 60/120) |
| 30 | `test_v200_ebpf_elf_resolver_real_object_and_watchdog` | `2215-2355` | eBPF ELF | `../ebpf/frame_uprobe.o` | Updated in v3.0.4/v3.0.5: asserts `HASH` map, 64 B attr (`map_name` @ `28..44`), `lddw`, `PT_LOAD`, and `2500ms` watchdog (`ebpf_watchdog_zero_events_sf_active_2500ms`; **zero syscalls**) |
| 31 | `test_v200_timestats_parser_and_session_scorecard_watts` | `2357-2465` | TimeStats/Scorecard | Inline+temp | BLAST pick, `uA/uV` & `mA/mV`→W, charging→0, `fps_per_watt>20` (loose) |
| 32 | `test_v300_two_phase_journal_recovery_paired_and_cross_boot` | `2467-2801` | Journal | Closure+temp | Crash before/after (**2nd restore checks `is_ok()` only!**), ANGLE mid-pair, cross-boot, `ErrorSafeMode` |
| 33 | `test_v300_two_axis_activation_fsm_screen_state_and_thermal_safety` | `2803-3008` | FSM/Screen/Lite | Inline | **Hardcodes `ThermalStage::Nominal`, `thermal_hot=false`, `is_charging=false` — zero thermal safety tested!** |
| 34 | `test_v300_macro_orch_probes_contention_preload_and_full_ladder` | `3010-3177` | `macro_orch` | Temp+closure | **Asserts ladder constant only**; KGSL empty dir only; HWUI doesn't assert restore |
| 35 | `test_v300_audit_journal_value_corrupt_preserve_and_paired_relinquish` | `3179-3297` | Journal audit | Closure+temp | Corrupt file preserved; ANGLE relinquish; TID reuse uses hardcoded `\| _ \| false` (no `/proc` `start_ticks`) |
| 36 | `test_v302_dynamic_walt_policy_reprobe` | `3299-3351` | WALT reprobe | PID+nanos temp | `performance`→`walt`→`schedutil` dynamic transition |
| 37 | `test_v304_multi_pid_ebpf_tracking_and_pruning` | `3353-3488` | eBPF multi-PID | Temp `/proc` + ELF64 | `matches_package_argv0`, `discover_package_pids_in_proc`, `set_target_pids` diff/prune, `parse_online_cpus_list`, symbol priority (`BufferQueueProducer` > `Surface`) |
| 38 | `test_v304_ringbuf_accepts_secondary_subprocess_and_rejects_background` | `3490-3556` | eBPF ringbuf filter | In-memory | Filters bg PID, keeps secondary+main PIDs; **passes stale `"ebpf_watchdog_zero_events_1500ms"` literal & never asserts reason/action text in output!** |
| 39 | `test_v304_thermal_retention_log_deduplication` | `3558-3601` | Log dedup | Pure | Suppresses alternating thermal msgs until `60 s` heartbeat (no `heartbeat-1` / `reset()` / clock-regression test) |
| 40 | `test_v305_cold_launch_splash_pause_never_trips_watchdog` | `3603-3621` | eBPF watchdog | Pure | **Misleading coupling**: passes `sf_fps=8.0, sf_frames=3` — returns `None` solely because `!sf_active` (`check_corroborated_fallback` never reads `has_proven_events()`) |
| 41 | `test_v305_late_subprocess_spawn_resets_watchdog_grace` | `3623-3663` | eBPF watchdog | Mock obs | New PID `11847` resets timer (`15_400=None`, `15_500=Some(...)`) |
| 42 | `test_v305_silent_uprobe_under_active_sf_trips_and_auto_rearms` | `3665-3693` | eBPF re-arm | Mock obs | Trips at `22_500`, sets/clears `fallback_was_watchdog` (manual flag toggle only; no `try_fallback_symbol` or `main.rs` session B test) |

---

## 3. Perf Lab Python Tests (`perf-lab/tests/test_perf_lab.py`, 10 Tests)

1. `test_analyzer_rejects_single_run_correlated_samples` (`36-41`) — N=1 rejected (`INSUFFICIENT DATA`).
2. `test_analyzer_improved_and_no_meaningful_change_across_5_runs` (`44-57`) — synthetic `a/b/c` fixtures.
3. `test_analyzer_insufficient_and_regression_detection` (`60-94`) — empty, N=2 warning, synthetic `REGRESSED`.
4. `test_extreme_stress_schedule_counterbalanced` (`97-109`) — 8 slots, mean rank 4.5.
5. `test_perfetto_json_import_and_exports` (`112-133`) — `sample_perfetto_frametimeline.json` (3 synthetic frames), CSV/JSON/HTML.
6. `test_pyside6_main_window_offscreen_smoke` (`136-148`) — offscreen 7-tab smoke check.
7. `test_usb_first_device_selection_and_transport_pinning` (`151-188`) — monkeypatched `adb devices -l` (embeds literal serial `16f876e8`!).
8. `test_readonly_parser_simultaneous_signals_usb_and_ring_dedup` (`191-242`) — synthetic 25-row SF + 98% GPU + `gpuss-0=77.5°C`.
9. `test_cpu_workload_gate_and_comparability_checks` (`245-306`) — CPU gate & mismatch checks.
10. `test_condition_a_sensitivity_alignment_and_runwide_pooled_metrics` (`309-373`) — sensitivity `0.70` vs `0.0`, pooled 200 intervals.

---

## 4. Synthetic vs Historical Live Benchmarks (Never Confuse!)

| Artifact | Provenance | Summary |
|---|---|---|
| `perf-lab/sample_data/*.json` | **SYNTHETIC offline fixture** (`"NOT real device benchmark data"`) | Generated by `tools/generate_sample_data.py` (5 runs × 25 samples, MLBB 120 FPS) |
| `perf-lab/sample_data/sample_perfetto_frametimeline.json` | **SYNTHETIC** | 3 frames (1 `AppDeadlineMissed`) |
| `benchmarks/summary_20261212_223516.json` | **Historical v1.0.0** (Dec 12, 2026, N=2×25 s, MLBB 120 Hz, AZenith Performance) | A `119.82` (54 win) / B `119.86` (96 win, `5.88% CPU`, `5.34 MB`) / C `119.83` (94 win) / D `119.86` (95 win). All **`NO MEANINGFUL CHANGE`** (>15% window asymmetry!) |
| `benchmarks/extreme_effects/extreme_effects_summary_20261213_020444.json` | **Historical v1.0.0** (Dec 13, 2026, 26.4 min, N=2×150 s, AZenith Balanced) | A `52.43` (97 win) / B `52.50` (369 win, `1.30% CPU`, `4.38 MB`) / C `52.82` (370 win) / D `52.60` (366 win). All **`NO MEANINGFUL CHANGE`** (99% GPU + thermal cap; **~3.8× window asymmetry!**) |
| `benchmarks/soak_1h_20261219_121706/` | **LIVE v3.0.3 soak** (Dec 19, 2026, 2259.7 s / 37.66 min, stopped early `user_lowbat`, `38%→23%`) | MLBB `100.47` avg / `12.68` 1% low / `P99 25.01 ms`, `thermal_limited` **98.63%**, `big_max_capped=1497MHz` **71.95%**, `0` restarts/reconnects/errors, RSS `4892→4812 KB` (`-26.1 KB` 30s-avg drift), CPU `5.96%` avg. Confirmed `1500 ms` eBPF watchdog trip (`daemon_logs.log:22`), `122/187` thermal log spam, `battery_watts=0.0` while draining, `stale_sensor_count=1`, and unwired `macro_orch` (`total_entries=0`) |
| CPU-bound stress test | **NOT RUN** | Harness exists (`tools/run_cpu_bound_stress_test.py`); zero recorded results |
| v3.0.4 / v3.0.5 live validation | **NOT RUN** | Zero on-device soak/benchmark runs recorded after `v3.0.3` |

---

## 5. Four-Category Verification Matrix

1. **Compiled / statically present offline:** `garnet-fasd` v3.0.5 (`1,392,104 B` aarch64), `frame_uprobe.o` (`7,272 B` BPF, `HASH(32)` + `RINGBUF(16384)`), `GarnetFAS-Manager-v3.0.5.apk` (`2,377,263 B`), `GarnetFAS-KernelSU-v3.0.5.zip` (`1,990,974 B`), `GarnetFAS-Source.zip` (210 entries).
2. **Verified against mocked sysfs / synthetic fixtures:** 42 Rust unit/mock tests + 10 Python Perf Lab tests (static inspection only; no live syscalls).
3. **Historically observed on target POCO X6 (`garnet`) (pre-v3.0.5):** Hardware audit (`2026-12-12`), v1.0.0 A/B/C/D & Extreme Effects (`2026-12-12/13`), and **v3.0.3 37.66-min live soak (`2026-12-19`, `benchmarks/soak_1h_20261219_121706/`)**. **Zero v3.0.4/v3.0.5 physical-device validation recorded yet.**
4. **Unsupported / unverified / missing coverage:**
   - Real Linux 5.10 multi-PID `BPF_MAP_TYPE_HASH` + all-CPU eBPF uprobe attach/ringbuf, `Apache-2.0` verifier check, `try_fallback_symbol` integration, >32 PID behavior, real `sched_setattr`/`sched_getattr` live read-back, `core_ctl` real writes, populated KGSL writes/thermal release.
   - `check_corroborated_fallback` boundary cases (`14.9/7` vs `15.0/0` vs `0.0/8`), transient SF dip reset, `ControllerLogDeduplicator` `heartbeat-1` / `reset()`.
   - Live `macro_orch/*` runtime execution (absent in `main.rs`), `posix_fadvise`, nice `-6`/`ioprio`, WALT presets.
   - Journal live runtime writes, mid-recovery paired crash, real `/proc` `start_ticks` TID-reuse test, `uninstall.sh`/supervisor tests.
   - IPC socket/auth/malformed/oversized/symlink security tests, Android unit/UI tests (0 exist!), `perf-lab` `ipc_client.py`/SQLite Perfetto/`_welch_t` edge tests.
   - Physical-device CPU-bound stress test, v2.0.0 & v3.0.x A/B/C/D benchmarks, ROM-specific GameManager/ANGLE/HWUI/saturation tests.
