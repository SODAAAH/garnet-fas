# GARNET FAS v3.2.2 — Read-Only Engine & Telemetry Audit

> **HISTORICAL DOCUMENT — Original version: `v3.2.2` (2026-12-20).** Preserved as a historical engineering audit only. Most findings were addressed in `v3.2.2`–`v4.2.0`. Do **not** use as current operating instructions. See [docs/README.md](README.md) for current guides.

- **Scope:** Read-only source audit against the 105-minute MLBB session findings (`session_com_mobile_legends_1797760457894`, `6,328.211 s` wall clock, `7,010` CSV samples, `678,516` accepted frame intervals, `garnet-fasd.log`).
- **Baseline:** Manager `v3.2.1` (`versionCode = 321`, `android/app/build.gradle.kts:15-16`); Engine `garnet-fasd v3.2.0` (`engine/Cargo.toml:3`, `engine/src/main.rs:52`).
- **Target:** POCO X6 5G (`garnet`, SM7435), Android 16 (LunarisAOSP), Linux 5.10 GKI.
- **Mode:** Strictly read-only. No source, config, test, metadata, or device state was modified.
- **Environment availability note:** No ADB device was attached (`adb devices` empty) and neither `session_com_mobile_legends_1797760457894*`, `garnet-fasd.log`, nor `/data/adb/garnet-fas/run/recovery_journal.json` exists locally. All findings below are grounded in repository source and existing `audit/*.md` artifacts; runtime-only items that require those files or live read-only shell output are explicitly flagged.

---

## 1. Executive Audit Summary

1. **Thermal hold (`ThermalLimited`):** Hysteresis recovery logic (`engine/src/controller/state_machine.rs:454-482`) has **no state-machine defect** preventing exit when all conditions clear. The exact blocking domain across the reported `6,196.158 s` (`97.91%` zero-order-hold sampled-state duration estimate) hold **cannot be determined** from the exported CSV because `SessionRecorder` omits `skin_c`, `battery_c`, `thermal_throttling_active`, `active_cooling_reasons`, `gpu.thermal_pwrlevel`, `cpu_max_sensor`, and `sensor_confidence`.
2. **`ioprio_set` partial restore & self-inflicted `ExternalOverride`:** **Confirmed source defect.** `apply_tier1_priority_with_ops` captures raw `orig_ioprio` and `restore_tier1_priority_with_ops` / `set_real_nice_ioprio` (`engine/src/macro_orch/containment.rs:167, 196-211`) restores `nice` *before* calling `ioprio_set(tid, orig_ioprio)` unchanged. When `ioprio_set` fails with `EINVAL` (expected if Linux 5.10 returns `IOPRIO_CLASS_NONE | IOPRIO_NORM = 4`), `Err` propagates out before `journal.restore_entry_with_ops()` runs (`containment.rs:169`), while `MacroOrchestrator::restore_priorities()` has **already called `self.priority_snapshots.drain()`** (`engine/src/macro_orch/orchestrator.rs:742`). The journal stays `Owned` with stale `confirmed_value = "-6:16384"`. Any later re-apply reads live `restored_nice:16384` and triggers a self-inflicted `ExternalOverride` (`engine/src/journal.rs:460-474`).
3. **GameManager restart desync & unbounded retry/log loop:** **Confirmed source defect.** Three direct `gm_restore()` call sites bypass the persistent journal (`orchestrator.rs:587-591, 653-659, 663-669`), `main.rs` startup does not run `recover_all_real()` (`main.rs:157-158`), `MacroOrchestrator::new()` starts with empty `active_downscale` (`orchestrator.rs:212-214`), and `apply_gamemanager_downscale_with_ops()` compares freshly serialized JSON (`snap_json`) against stale `confirmed_value = "downscale:<ratio>"` (`per_app.rs:251-275`, `journal.rs:466`). On mismatch/relinquish, `active_downscale.insert()` is skipped (`orchestrator.rs:582`), causing **unbounded per-tick retries** running `cmd game list-modes` + `cmd game list-configs` and emitting `WARN [macro]` every tick with zero backoff or deduplication. Separately, `recover_all_real()` fakes GameManager reads (`journal.rs:405-410`) and `read_real_target()` returns literal `"__GAMEMANAGER_SNAP__"` (`journal.rs:1032-1034`), breaking `--restore-backup`.
4. **Android 16 DND (`global:zen_mode`):** **Confirmed source fragility; live shell interface unverified.** `apply_dnd_during_game_with_ops()` uses `settings put/get global zen_mode` directly (`per_app.rs:367-389`, `journal.rs:1035-1046, 1099-1119`). On read-back mismatch (`journal.rs:527-532`), `pending_write` is left dangling on an `Owned` entry, and `restore_dnd()` clears `self.active_dnd = false` even on restore error (`orchestrator.rs:766`). Live `cmd notification help` could not be inspected without ADB.
5. **Telemetry, scorecard & battery power accuracy:** **Confirmed instrumentation/reporting issues and polarity bug.** `battery_watts` assumes positive `current_now` = charging (`thermal/monitor.rs:147`), contradicting `audit/thermal-report.md:46` (`-5.66 A` during charging on `garnet`), so `unsigned_abs()` reports `~14.8 W` while `Charging` with no direction indicator in `DashboardScreen.kt:401-405, 439-446`. `SessionRecorder` drops valid `0.0 W` samples (`recorder.rs:246`), uses unweighted tick counts under variable polling (`557 ms` vs `915 ms`), and omits key thermal/power/signal columns from the CSV.

---

## 2. Classification Table

| ID | Finding | Classification | Primary Location |
|---|---|---|---|
| T-1 | Recovery thresholds are CPU `≤ 75.0 °C`, GPU `≤ 71.0 °C`, Skin `≤ 43.5 °C`, Battery `≤ 41.5 °C` (`warn - 3.0`), plus `!thermal_throttling_active`, `gpu.thermal_pwrlevel == 0`, and `sensor_confidence != Unavailable` (no dwell timer). | `Expected safety behavior` | `config/garnet-fas.toml:49-57`, `engine/src/config.rs:430-440`, `engine/src/controller/state_machine.rs:454-482` |
| T-2 | `thermal_taper_scale` is computed independently of `ThermalLimited` entry/hold (`lookahead_s = 4.0`, `taper_margin_c = 3.5`, `Estimated` caps `0.75`, `Unavailable` forces `0.35`) and still copied into `ActuationPlan` while actuation is zeroed. | `Design limitation` | `engine/src/thermal/monitor.rs:504-534`, `engine/src/controller/state_machine.rs:447, 475` |
| T-3 | Exact blocking thermal domain across the `6,196.158 s` (`97.91%` zero-order-hold estimate) hold cannot be determined from CSV because `skin_c`, `battery_c`, `active_cooling_reasons`, `thermal_throttling_active`, `gpu.thermal_pwrlevel`, `cpu_max_sensor`, and `sensor_confidence` are not exported. | `Instrumentation/reporting issue` | `engine/src/diagnostics/recorder.rs:150, 209-232` |
| T-4 | `thermal_monitor.rs` guards warn checks with `*_valid`, whereas `classifier.rs` compares raw `*_c >= warn` without validity guards (benign while invalid reads `0.0`). | `Design limitation` | `engine/src/thermal/monitor.rs:586-591`, `engine/src/controller/classifier.rs:45-49` |
| T-5 | Whether the 103-minute `ThermalLimited` hold was caused by skin, battery, CPU, GPU, or cooling devices during live MLBB play. | `Unresolved hypothesis` | Missing session CSV / device telemetry |
| I-1 | `set_real_nice_ioprio()` calls `setpriority()` before `set_real_ioprio()` and passes captured `orig_ioprio` unchanged (no normalization of `IOPRIO_CLASS_NONE \| 4` → `0`). | `Confirmed source defect` | `engine/src/macro_orch/containment.rs:167, 196-211, 232-257` |
| I-2 | `restore_priorities()` calls `self.priority_snapshots.drain()` unconditionally *before* restoring; when `ioprio_set` returns `EINVAL`, snapshots are lost and `journal.restore_entry_with_ops()` is skipped, leaving stale `Owned` / `"-6:16384"`. | `Confirmed source defect` | `engine/src/macro_orch/orchestrator.rs:734-754`, `engine/src/macro_orch/containment.rs:167-170` |
| I-3 | Subsequent re-apply of a partially restored TID reads live `restored_nice:16384` against stale `confirmed_value = "-6:16384"` and marks FAS's own partial restore as `ExternalOverride`. | `Confirmed source defect` | `engine/src/macro_orch/orchestrator.rs:446-464`, `engine/src/journal.rs:460-474` |
| I-4 | `read_real_target(EphemeralThread)` returns `"0"` and `write_real_target(EphemeralThread)` is a no-op `Ok(())`, so `recover_all_real()` cannot verify or restore thread priorities. | `Design limitation` | `engine/src/journal.rs:1048, 1121` |
| I-5 | Per-TID correlation of the reported `24` `ioprio_set(<tid>, 4)` failures across `10` warning lines (and unique TID count). | `Previously reported runtime failure — not independently verified in this audit` *(log not local; TID count unresolved)* | Supplied runtime finding; `garnet-fasd.log` absent locally |
| G-1 | Direct `gm_restore()` calls in `reconcile()` (config clear) and both branches of `restore_all_with_ops()` bypass the persistent journal (duplicate drain + early return at line 661). | `Confirmed source defect` | `engine/src/macro_orch/orchestrator.rs:587-591, 653-659, 663-669` |
| G-2 | Startup does not reconcile persistent `Owned` entries, and empty `active_downscale` triggers `apply_gamemanager_downscale_with_ops()`, which compares `snap_json` against `confirmed_value = "downscale:<ratio>"` → false `ExternalOverride`. | `Confirmed source defect` | `engine/src/main.rs:157-158`, `engine/src/macro_orch/orchestrator.rs:212-214, 571-586`, `engine/src/macro_orch/per_app.rs:251-275`, `engine/src/journal.rs:460-474` |
| G-3 | Failed/relinquished `gamemanager:<pkg>` never populates `active_downscale`, so every tick re-runs `cmd game list-modes` + `cmd game list-configs`, hits `ExternalOverride`, and emits `WARN [macro]` with zero backoff, limit, or dedup. | `Confirmed source defect` | `engine/src/macro_orch/orchestrator.rs:573-586`, `engine/src/journal.rs:448-452`, `engine/src/main.rs:1160-1167` |
| G-4 | `recover_all_real()` fakes `gamemanager:` reads with `confirmed_value` (triggering double restore on clean shutdown) and `read_real_target()` returns `"__GAMEMANAGER_SNAP__"` (breaking `--restore-backup`). | `Confirmed source defect` | `engine/src/journal.rs:404-410, 976-981, 1032-1034`, `engine/src/main.rs:1302-1304` |
| G-5 | Exact on-device contents of `/data/adb/garnet-fas/run/recovery_journal.json` for `gamemanager:com.mobile.legends`. | `Unresolved hypothesis` | Device offline / no ADB |
| D-1 | `apply_dnd_during_game_with_ops()` writes/verifies `global:zen_mode` via `settings put/get`; read-back mismatch returns `Err` leaving `pending_write` set on an `Owned` entry, and `restore_dnd()` clears `active_dnd = false` even on error. | `Confirmed source defect` | `engine/src/macro_orch/per_app.rs:367-389`, `engine/src/journal.rs:525-532`, `engine/src/macro_orch/orchestrator.rs:756-768` |
| D-2 | Exact Android 16 LunarisAOSP `cmd notification` shell interface and whether `global:zen_mode` is authoritative vs ignored/rewritten by `NotificationManager`. | `Unresolved hypothesis` | Device offline / no ADB |
| M-1 | `avg_fps` in `compute_runwide_summary_from_file()` equals `n / observed_s` over `0.1 < dt_ms <= 250.0` (explaining `110.203` vs `frames / wall_s = 107.221`, excluded `171.267 s`), while `duration_s` truncates integer seconds and CSV running stats differ from finalized run-wide `low_1pct_fps` (`28.0` vs per-window median `69.6`). | `Instrumentation/reporting issue` | `engine/src/diagnostics/recorder.rs:202, 261-264, 279-287, 297, 362-380`, `engine/src/observer/stats.rs:224, 320, 390-401` |
| M-2 | `taper_active_pct`, `tdp_conserve_pct`, and `avg_watts` are unweighted sample-count ratios under variable polling (`~557 ms` boosted vs `~915 ms` thermally limited); `avg_watts` also silently drops valid `0.0 W` samples. `fwd_dt_ms` is audit-derived, not in native CSV. | `Instrumentation/reporting issue` | `engine/src/diagnostics/recorder.rs:150, 246-255, 298-302, 308, 321-322`, `engine/src/main.rs:1261-1279` |
| M-3 | CSV `bottleneck` records only the instantaneous primary enum where `ThermalLimited` masks `gpu_saturated` / `cpu_saturated` (`simultaneous_flags` omitted from CSV). | `Instrumentation/reporting issue` | `engine/src/diagnostics/recorder.rs:214`, `engine/src/controller/classifier.rs:54-85` |
| M-4 | `compute_battery_watts_with_context()` assumes `curr > 0` means charging and takes `unsigned_abs()` when `curr < 0`, contradicting `garnet` charging polarity (`-5.66 A` in `audit/thermal-report.md:46`); cold-start `< 10_000 µA` scales 1000× until sticky `> 20_000`; `0.0` conflates `Full`, `Charging`, missing, and invalid. | `Confirmed source defect` | `engine/src/thermal/monitor.rs:114-121, 126-170`, `audit/thermal-report.md:46` |
| M-5 | Dashboard displays `Charging · cap 67%` next to `Battery Power 14.8 W` with no charge/discharge direction sign or label; `SessionScorecardRow` hides valid `0.0 W` (`> 0.0f` check). | `Instrumentation/reporting issue` | `android/app/src/main/java/com/garnet/fas/manager/ui/screens/DashboardScreen.kt:401-405, 439-446`, `viewmodel/UiStateLayers.kt:298-314`, `ui/components/Components.kt:532-534` |

---

## 3. Detailed Source Findings

### 3.1 Thermal Recovery & Hysteresis Policy

**Configured defaults** (`config/garnet-fas.toml:49-57`, `engine/src/config.rs:430-440`):

| Domain | `warn_temp_c` | `critical_temp_c` | `recovery_hysteresis_c` | Exit Threshold (`warn - 3.0`) | Taper Start (`warn - 3.5`) |
|---|---|---|---|---|---|
| CPU (`cpu_max_c`, excl. `cpu_therm`) | `78.0 °C` | `86.0 °C` | `3.0 °C` | `≤ 75.0 °C` | `74.5 °C` |
| GPU (`gpuss-*`) | `74.0 °C` | `82.0 °C` | `3.0 °C` | `≤ 71.0 °C` | `70.5 °C` |
| Skin (`quiet_therm` only) | `46.5 °C` | — | `3.0 °C` | `≤ 43.5 °C` | `43.0 °C` |
| Battery (`power_supply/battery/temp` preferred) | `44.5 °C` | — | `3.0 °C` | `≤ 41.5 °C` | `41.0 °C` |

- **Extra exit gates** (`engine/src/controller/state_machine.rs:456-458`): `!thermal.thermal_throttling_active`, `gpu.thermal_pwrlevel == 0`, and `thermal.sensor_confidence != MetricConfidence::Unavailable`.
  - There is **no cooling dwell timer**; once `cool_enough` is true, `self.state` transitions immediately to `ControllerState::Observing` (`state_machine.rs:481`).
  - `MetricConfidence::Estimated` does **not** block exit from `ThermalLimited`, though it caps `thermal_taper_scale` at `0.75` (`thermal/monitor.rs:532`).
  - `vendor_cap_reasons` is informational in `monitor.rs:551-579` and included in `BottleneckSignals.hw_thermal_throttled` (`classifier.rs:50-52`), but **not** in the `ThermalLimited` trigger (`classifier.rs:84`).
- **`thermal_taper_scale` independence** (`engine/src/thermal/monitor.rs:504-534`):
  - Computed every poll via `t_pred = temp + lookahead_s * rate.max(0.0)` (`lookahead_s = 4.0`, `margin = 3.5`), `p_pred = ((t_pred - (warn - margin)) / margin).clamp(0.0, 1.0)`, `scale = (1.0 - 0.65 * max_p_pred).clamp(0.35, 1.0)`.
  - Clamped to `0.35` when `Unavailable` and `.min(0.75)` when `Estimated`.
  - Passed through into `ActuationPlan.thermal_taper_scale` even during `thermal_limited_release` (`state_machine.rs:447`) and `thermal_hysteresis_hold` (`state_machine.rs:475`) while actuation is zeroed via `reset_actuation()` (`state_machine.rs:428`).
- **Assessment of the ~103-minute (`6,196.158 s`, `97.91%`) hold:**
  - *State-machine defect (c)?* **No.** No code path prevents clearing `ThermalLimited` once all four domains drop to `<= warn - 3.0` and cooling flags clear.
  - *Expected safety behavior (a) vs overly conservative policy (b)?* **Unresolved instrumentation gap.** Because `SessionRecorder` omits `skin_c`, `battery_c`, `thermal_throttling_active`, `active_cooling_reasons`, `gpu.thermal_pwrlevel`, `cpu_max_sensor`, and `sensor_confidence` (`recorder.rs:150`), the blocking domain during that hold cannot be identified from the CSV. This audit does not infer the blocker from peak/average temperatures and does not prescribe a specific skin reactivation threshold.
- **Log dedup note:** `ControllerLogDeduplicator` (`state_machine.rs:1068-1108`) already coalesces alternating `thermal_limited_release` / `thermal_hysteresis_hold` `INFO` logs to a 60 s heartbeat.

### 3.2 `ioprio_set` Restore Failure & Self-Inflicted `ExternalOverride`

- **Apply path:** `apply_tier1_priority_with_ops()` (`engine/src/macro_orch/containment.rs:86-143`) targets `TIER1_TARGET_NICE = -6` and `IOPRIO_PRIO_BE_0 = 2 << 13 = 16384` (`containment.rs:68-70`). Original `(orig_nice, orig_ioprio)` is read via `get_real_nice_ioprio()` (`containment.rs:103, 174-193, 214-230`).
- **Raw `ioprio = 4` restore bug:** Linux 5.10 `ioprio_get` returns `IOPRIO_CLASS_NONE | IOPRIO_NORM` (`0 | 4 = 4`) for threads with no explicit I/O priority assigned. `set_real_ioprio()` (`containment.rs:233-257`) passes that raw `4` directly to `SYS_IOPRIO_SET` (`syscall 30` on aarch64), which rejects non-zero data with `IOPRIO_CLASS_NONE` (`EINVAL`, errno 22).
  - *Option A — Reset to `0` (`IOPRIO_CLASS_NONE | 0`):* Recommended when original class is `NONE` (`(orig_ioprio >> 13) == 0`). Matches Linux's documented reset-to-default semantics and restores the thread to kernel default inheritance without forcing an explicit class.
  - *Option B — `IOPRIO_PRIO_VALUE(BE, 4) = 16388`:* Avoids `EINVAL`, but changes kernel I/O class metadata from `NONE` to explicit `BE`, which is not an exact original restore if anything inspects class `NONE`.
  - *Option C — Explicit unset-default handling:* Track/compare canonicalized `NONE` (accepting `0` or `4` as equivalent default when verifying read-back) and always issue `0` on restore for class `NONE`. (Never substitute CPU `nice` for I/O priority — they control distinct kernel subsystems.)
- **Partial restore ordering:** `set_real_nice_ioprio()` (`containment.rs:196-211`) calls `setpriority(PRIO_PROCESS, tid, nice)` at line `201`, then `set_real_ioprio(tid, ioprio)` at line `210`. When `ioprio_set` fails with `EINVAL`, `nice` is already restored (`-10`, `-2`, or `0`) while `ioprio` remains stuck at `16384`.
- **Error propagation layer:** Errors are **not swallowed** by `set_real_nice_ioprio()` (`containment.rs:210`) or `restore_tier1_priority_with_ops()` (`containment.rs:167`, returns via `?`). The loss happens in `MacroOrchestrator::restore_priorities()` (`orchestrator.rs:734-754`):
  1. Line `742` calls `self.priority_snapshots.drain()` **before** invoking `restore_tier1_priority_with_ops()`, discarding every snapshot even when restoration fails.
  2. Line `169` (`journal.restore_entry_with_ops(...)`) is skipped because line `167` returned `Err`.
  3. Errors are only pushed to `errs` (`orchestrator.rs:750`) and logged as `WARN [macro]` (`main.rs:1162`).
- **Self-inflicted `ExternalOverride` chain:**
  1. Journal entry `thread_prio:<tid>` stays `OwnershipState::Owned` with `confirmed_value: Some("-6:16384")`.
  2. `self.priority_snapshots` no longer contains `tid` (drained at `orchestrator.rs:742`).
  3. On a later non-thermal tick while the TID is still alive, `orchestrator.rs:446` misses `contains_key(&tid)` and re-calls `apply_tier1_priority_with_ops()`.
  4. `journal.write_controlled_with_ops()` reads live `(restored_nice, 16384)` (e.g. `"0:16384"`) and compares against `confirmed_value` (`"-6:16384"`) at `journal.rs:460-474`, marking `ExternalOverride` and returning `Err("ExternalOverride detected on thread_prio:<tid> (expected '-6:16384', live '0:16384')")`.
  - Threads that exited or sessions that ended before re-apply do not hit step 3.
  - Because `garnet-fasd.log` is absent locally, exact per-TID correlation and unique TID count across the reported `24` failures / `10` warning lines cannot be independently computed here.

### 3.3 GameManager Journal Lifecycle, Restart Desync & Retry/Log Spam Loop

**Complete repository call-site inventory for `gm_restore()` / `restore_gamemanager_snapshot_*()`:**

| Call Site | Journal Updated? | Context |
|---|---|---|
| `engine/src/macro_orch/orchestrator.rs:587-591` | **No (bypass)** | Per-game config clears `game.gamemanager_downscale` |
| `engine/src/macro_orch/orchestrator.rs:653-659` | **No (bypass)** | `restore_all_with_ops()` when `active_hwui_mode.is_some()` (early return at `661`) |
| `engine/src/macro_orch/orchestrator.rs:663-669` | **No (bypass)** | `restore_all_with_ops()` when `active_hwui_mode.is_none()` |
| `engine/src/journal.rs:1093` | Yes (via `recover_all_*`) | `write_real_target()` for `gamemanager:` (`recover_all_real()` at `400-416`, `recover_journal_file()` at `965-984`) |
| `engine/tests/engine_tests.rs:5180` | N/A (unit test) | Direct test of `restore_gamemanager_snapshot_with_ops()` |

**Verified failure chain (restart → immediate relinquish → unbounded retry loop):**
1. `apply_gamemanager_downscale_with_ops()` (`per_app.rs:231-277`) persists `original_value = snap_json` (JSON), `confirmed_value = Some("downscale:<ratio>")` (string marker), and `ownership_state = Owned`.
2. Direct `gm_restore()` calls in `orchestrator.rs:587-591, 653-659, 663-669` do not mark the journal entry `Restored`.
3. On clean shutdown (`main.rs:1302-1304`), `macro_orch.restore_all()` runs first, then `journal_mgr.recover_all_real()`. Because `recover_all_real()` fakes `gamemanager:` reads to return `entry.confirmed_value` (`journal.rs:405-410`), it executes `gm_restore()` a **second** time. Any shutdown/kill/disable path where `recover_all_real()` fails or doesn't run leaves `gamemanager:<pkg>` stuck `Owned` in `recovery_journal.json`.
4. On restart, `main.rs:157-158` opens the journal **without** calling `recover_all_real()`, and `MacroOrchestrator::new()` (`orchestrator.rs:212-214`) starts with empty `active_downscale: HashMap::new()`.
5. On the first foreground launch (`orchestrator.rs:571-586`), `!self.active_downscale.contains_key(&game.package)` is true, so it calls `apply_gamemanager_downscale_with_ops()`, which invokes `gm_list` (`cmd game list-modes` + `cmd game list-configs`) and passes a closure returning `snap_json` while `applied_marker == false` (`per_app.rs:263-268`).
6. `journal.write_controlled_with_ops()` (`journal.rs:460-474`) compares `current` (`snap_json`) against `expected` (`"downscale:<ratio>"`), immediately flips `ownership_state` to `ExternalOverride`, saves the journal, and returns `Err`.
7. Because `Err` is returned, `self.active_downscale.insert(...)` (`orchestrator.rs:582`) is never reached.
8. Every subsequent tick repeats step 5 (`cmd game list-modes` + `cmd game list-configs`), hits `journal.rs:448-452` (`"Target ... relinquished due to ExternalOverride"`), appends to `errs`, and logs `WARN [macro]` (`main.rs:1162`). There is **no backoff, no rate-limit, no retry cap, and no deduplication** — clearly an oversight because `ExternalOverride` is fail-closed and cannot be reclaimed by retrying.
9. Separately, `read_real_target()` (`journal.rs:1032-1034`) returns `"__GAMEMANAGER_SNAP__"`, so `--restore-backup` (`recover_journal_file()` at `journal.rs:978`) fails the compare check and marks `gamemanager:<pkg>` as `ExternalOverride` instead of restoring it.

*On-device `/data/adb/garnet-fas/run/recovery_journal.json` could not be inspected (no ADB device connected).*

### 3.4 Crash-Safe Journal Lifecycle Specification (`thread_prio` & `gamemanager`)

1. **Successful restore:**
   - Execute target-specific restore using a canonicalized snapshot.
   - Read back and verify actual live state (`thread_prio`: nice + canonical ioprio class/level; `gamemanager`: parsed `GameModeConfigSnapshot` equal to original, or verified `disable`/`reset` outcome).
   - Only after verified restore (or verified dead/reused TID for `EphemeralThread`), mark journal `Restored`, clear `pending_write`, remove in-memory snapshot, and persist atomically.
2. **Failed or partial restore:**
   - **Never** `drain()` in-memory snapshots before per-entry restore succeeds; retain failed entries for bounded retry/cleanup.
   - Record partial restore explicitly (e.g. `Recovering` with updated `pending_write` reflecting post-partial state, or a dedicated `RestoreFailed` state / `last_live_value`), **never** leaving a stale `Owned` boost marker (`"-6:16384"`) that guarantees a self-inflicted `ExternalOverride` on the next tick.
   - For `thread_prio`, perform the reversible/non-failing step consistently and handle `EINVAL` on class-`NONE` `ioprio` by restoring `0` (with canonical class-`NONE` comparison).
   - For `gamemanager`, route **all** restores (config clear, `restore_all_with_ops`, shutdown, `--restore-backup`) through `JournalManager::restore_entry_with_ops()` using a real `gm_list` read-back instead of hardcoded `"__GAMEMANAGER_SNAP__"` or faked `confirmed_value`.
3. **Genuine external override:**
   - Keep ownership strictly fail-closed (`ExternalOverride`); never auto-reclaim.
   - Track relinquished targets in-memory (keyed by target + generation/boot) so `MacroOrchestrator::reconcile()` skips subprocess calls (`cmd game list-modes`/`list-configs`) and retries on subsequent ticks.
   - Switch logging to **transition-based**: log once on detection, on state change, on explicit clearing (e.g. user reset / journal recovery), and optionally a low-frequency heartbeat summary.

### 3.5 Android 16 DND (`global:zen_mode` Read-Back Mismatch)

- **Current implementation:**
  - `apply_dnd_during_game_with_ops()` (`per_app.rs:367-389`) reads `global:zen_mode`, returns `Ok(false)` if `cur.trim() != "0"`, then writes `"1"` via `journal.write_controlled_with_ops("global:zen_mode", JournalKind::PersistentAndroidSetting, "1", ...)`.
  - Live I/O (`journal.rs:1035-1046, 1099-1119`) shells out to `settings get global zen_mode` and `settings put global zen_mode <val>`.
  - Manager UI (`GamesScreen.kt:472`) states: `"Sets zen_mode=1 only when currently off; restores on focus loss."`
- **Defects observed in source:**
  - If `settings get global zen_mode` does not read back `"1"` (e.g. Android 16 `NotificationManager` / ZenPolicy rejecting raw `settings put global zen_mode` writes or reconciling back to `0`), `journal.rs:527-532` returns `Err("Read-back mismatch...")` **without** clearing `pending_write` or marking unsupported/failed.
  - `MacroOrchestrator::restore_dnd()` (`orchestrator.rs:756-768`) sets `self.active_dnd = false` unconditionally even when `restore_entry_with_ops()` returns `Err`.
- **Android 16 interface gap:** `cmd notification help` could **not** be executed because no ADB device is attached. On Android 15/16, `cmd notification set_dnd` / `allow_dnd` (or `NotificationManager` policy access) may be required instead of raw `global:zen_mode`. Until verified read-only on LunarisAOSP, `probe_macro_capabilities()` (`macro_orch/mod.rs:56-100`) lacks any DND capability probe and reports no honest unsupported status.

### 3.6 Telemetry, Scorecard & Battery Power Accuracy

- **Frame-interval filter & FPS definitions:**
  - `0.1 < dt_ms <= 250.0` (with `idle_gap_threshold_ms = 250.0`, `config/garnet-fas.toml:36`) is applied identically in `observer/stats.rs:224` and `diagnostics/recorder.rs:202, 362`.
  - `compute_runwide_summary_from_file()` (`recorder.rs:368-369`) computes `avg_fps = 1000.0 / (sum(dt_ms) / n) = n / observed_s`, explaining `110.203` vs `frames / wall_s = 107.221` (wall clock `6,328.211 s`, observed `6,156.944 s`, excluded/unobserved `171.267 s`). `duration_s` (`recorder.rs:297`) truncates `(ended_ms - started_ms) / 1000`.
  - Session-wide `low_1pct_fps` (`recorder.rs:373-380`, reported `28.0`) takes the slowest 1% of **all accepted intervals** across the full session, whereas per-window `low_1pct_fps` (`observer/stats.rs:320, 390-401`, median `69.6`) uses the rolling `~120`-frame window. CSV running sums (`recorder.rs:261-264`) are overwritten on stop only if `intervals_count >= 2` (`recorder.rs:279-287`).
- **Unweighted tick aggregation under variable polling:**
  - Polling cadence varies by state (`main.rs:1261-1279`): `300–400 ms` active boost/recovery (`~557 ms` effective with work), `750 ms` `ThermalLimited` (`~915 ms` effective), `500–750 ms` `Stable`/`Observing`, `1000 ms` static/cap-locked, `2500 ms` `Idle`.
  - `recorder.rs:246-255, 298-302, 308, 321-322` computes `taper_active_pct`, `tdp_conserve_pct`, and `avg_watts` as **unweighted sample-count ratios**, under-weighting slower-polled `ThermalLimited` time.
  - `recorder.rs:246-249` (`if snap.thermal.battery_watts > 0.0`) **silently drops valid `0.0 W` samples** from `avg_watts`.
  - Any forward-attributed duration computed from `ts[i+1] - ts[i]` (final sample owning `[ts[last], ended_ms]`) is a **sampled-state duration estimate using zero-order hold**, not an exact transition duration unless transition timestamps are logged. `fwd_dt_ms` is audit-derived and **not** present in the native CSV.
- **Native exported CSV schema** (`engine/src/diagnostics/recorder.rs:150`):
  - Exact 20 columns: `timestamp_ms,state,bottleneck,avg_fps,low_1pct_fps,low_0_1pct_fps,p95_ms,p99_ms,missed_ratio,cpu_little_pct,cpu_big_pct,gpu_util_pct,gpu_freq_mhz,cpu_temp_c,gpu_temp_c,uclamp_min,big_min_cpus,daemon_rss_kb,max_big_core_pct,thermal_taper_scale`.
  - Missing for root-cause telemetry: `skin_c`, `battery_c`, `thermal_throttling_active`, `thermal_blocker` / `active_cooling_reasons`, `gpu_thermal_pwrlevel`, `cpu_max_sensor`, `sensor_confidence`, `bottleneck_flags` (`simultaneous_flags`), `battery_watts`, `battery_current_ua`, `battery_voltage_uv`, `battery_status`, `usb_online`, and `sample_dt_ms` (or explicit transition events).
- **`bottleneck` CSV column:** Written from instantaneous `snap.bottleneck` (`recorder.rs:214` ← `classifier.rs:83-138`) at each tick end, with no per-interval aggregation. Because `ThermalLimited` takes strict precedence in the primary enum (`classifier.rs:84`), `bottleneck` hides concurrent `gpu_saturated` / `cpu_saturated` flags tracked in `bottleneck_signals.simultaneous_flags` (which are not exported).
- **Battery power polarity & UI:**
  - `compute_battery_watts_with_context()` (`thermal/monitor.rs:143-158`) returns `0.0` only when `is_charging_label && !pct_dropping && curr > 0`. On `garnet`, `audit/thermal-report.md:46` directly recorded **`-5.66 A` during charging**. Negative `curr` bypasses line `147`, hits `curr.unsigned_abs()` (`line 158`), and outputs positive **`14.8 W`** while `battery_status == "Charging"`.
  - `thermal/monitor.rs:114-121, 159-163` latches `sticky_ua` only once `|I| > 20_000` (cold-start `< 10_000 µA` scales 1000× as mA).
  - `thermal/monitor.rs:137-149` collapses `Full`, `Charging`, missing sensors, and invalid values into `0.0` (only `MetricFormatter.formatBatteryPower` at `UiStateLayers.kt:298-303` distinguishes missing `current_now`/`voltage_now` as `"--"`).
  - `DashboardScreen.kt:401-405, 439-446` shows `Charging · cap 67%` and `Battery Power 14.8 W` with **no charge/discharge direction sign or label**. `Components.kt:532-534` hides valid `0.0 W` in `SessionScorecardRow` (`if (card.avg_watts > 0.0f)`).
  - Battery-side `V × I` measures battery pack inflow/outflow only — **never** charger input power or isolated SoC TDP.

---

## 4. Existing Test Coverage vs Missing Regression Tests

**Existing relevant tests (`engine/tests/engine_tests.rs`):**
- Thermal & battery: `test_thermal_monitor_filters_disabled_zones_and_garnet_cdevs` (`855`), `test_thermal_hysteresis_holds_for_skin_and_battery_domains` (`1040`), `test_v120_thermal_taper_and_invalid_sensor_safety` (`1525`), `test_v200_predictive_thermal_mpc_and_tdp_routing` (`2055`), `test_v200_timestats_parser_and_session_scorecard_watts` (`2369`), `test_v304_thermal_retention_log_deduplication` (`3577`), `test_v310_..._thermal_battery` (`3809`), `test_v313_thermal_ema_cadence_invariance` (`4469`).
- Macro / journal: `test_v320_macro_orchestrator_gates_thermal_and_teardown` (`4673`), `test_v320_tier1_priority_sched_fifo_skip_and_start_ticks_guard` (`4963` — **uses mock `orig_ioprio = 0x4004`, never `4`!**), `test_v320_gamemanager_roundtrip_and_sanitization` (`5126` — **never tests restart, `restore_all_with_ops()`, or `ExternalOverride` retry loop!**).

**Missing regression tests required for `v3.2.2`:**
1. **Daemon restart after GameManager downscale:** Apply downscale → `restore_all_with_ops()` (assert journal is marked `Restored`, no direct bypass) → construct new `MacroOrchestrator` on same journal → reconcile foreground launch (assert zero false `ExternalOverride` and zero duplicate `gm_restore()`).
2. **Stale GameManager `Owned` journal recovery:** Simulate crash leaving `gamemanager:<pkg>` `Owned` with `confirmed_value = "downscale:0.85"` → restart → verify live read-back via `gm_list` (not `"__GAMEMANAGER_SNAP__"`) either restores cleanly or relinquishes **once**.
3. **Genuine GameManager `ExternalOverride` retry/log suppression:** External mode change → verify fail-closed `ExternalOverride`, zero subsequent `gm_list` calls on later ticks, and single transition `WARN` log (no per-tick spam).
4. **`ioprio` default (`4`) vs explicit (`0x4004` / `BE/4`) restore:** Verify `orig_ioprio = 4` (`IOPRIO_CLASS_NONE | 4`) maps to `0` on `ioprio_set` and verifies cleanly as class `NONE`, while explicit `BE/4` (`16388`) restores `16388` unchanged.
5. **Partial `thread_prio` restore failure (`EINVAL`):** Inject `set_nice_ioprio` failure after `nice` was restored → assert snapshot is **retained** (not drained), journal does **not** stay `Owned` with stale `"-6:16384"`, and subsequent non-thermal tick does **not** produce a self-inflicted `ExternalOverride`.
6. **DND read-back mismatch & failed restore:** Simulate `settings put global zen_mode 1` reading back `0` → assert no dangling `pending_write` / honest unsupported status; simulate restore error → assert `active_dnd` is not silently cleared before recovery.
7. **Battery polarity & time-weighted scorecard:** Verify `"Charging"` + negative `current_now` (`-5.66 A`) reports signed charging state (not discharge); verify `"Discharging"` preserves positive discharge; verify `0.0 W` valid samples are included in time-weighted `avg_watts`; verify missing sensors remain `None`/`"--"`.
8. **CSV schema & thermal blocker export:** Verify exported CSV includes `skin_c`, `battery_c`, `thermal_throttling_active`, `thermal_blocker` / cooling reasons, `gpu_thermal_pwrlevel`, `sensor_confidence`, and `bottleneck_flags`, plus time-weighted `taper_active_pct` / `tdp_conserve_pct` under variable polling cadence.

---

## 5. Recommended Minimal `v3.2.2` Patch Scope

| Order | Area | Files | Minimal Change & Risk | Objective Acceptance Criteria |
|---|---|---|---|---|
| 1 | `ioprio` restore & snapshot retention | `engine/src/macro_orch/containment.rs`, `engine/src/macro_orch/orchestrator.rs` | Normalize `orig_ioprio` with class `NONE` (`(io >> 13) == 0`) to `0` for `ioprio_set`; retain failed snapshots instead of draining unconditionally; transition failed journal entry cleanly so no stale `"-6:16384"` `Owned` marker persists. **Risk:** Low (affects only opt-in `enable_thread_priority`). | Tests #4 & #5 pass; on-device `garnet` shows `0` `ioprio_set` `EINVAL` warnings and `0` self-inflicted `thread_prio` `ExternalOverride` entries. |
| 2 | GameManager journal lifecycle & retry suppression | `engine/src/macro_orch/orchestrator.rs`, `engine/src/macro_orch/per_app.rs`, `engine/src/journal.rs`, `engine/src/main.rs` | Route all 3 `gm_restore()` sites through `journal.restore_entry_with_ops()` (remove duplicate drain at `653-669`); replace `"__GAMEMANAGER_SNAP__"` / faked `confirmed_value` reads with real `gm_list` snapshot comparison; cache relinquished keys in `MacroOrchestrator` to suppress per-tick `gm_list` + log spam (transition-based logging). **Risk:** Medium (touches journal recovery). | Tests #1, #2 & #3 pass; `--restore-backup` restores or accurately flags `gamemanager:<pkg>`; zero per-tick `cmd game list-*` calls after `ExternalOverride`. |
| 3 | Telemetry & thermal-blocker instrumentation | `engine/src/diagnostics/recorder.rs`, `engine/src/thermal/monitor.rs`, `engine/src/types.rs` | Add additive CSV columns (`skin_c`, `battery_c`, `thermal_throttling_active`, `cooling_reasons`, `gpu_thermal_pwrlevel`, `cpu_max_sensor`, `sensor_confidence`, `bottleneck_flags`, `battery_watts`, `battery_status`, `battery_current_ua`, `battery_voltage_uv`, `usb_online`, `sample_dt_ms`); switch `avg_watts`, `taper_active_pct`, and `tdp_conserve_pct` to elapsed-time weighting (zero-order hold) including valid `0.0 W`. **Risk:** Low (additive schema; keep existing 20 column positions). | Test #8 passes; next MLBB soak uniquely identifies the exact blocking thermal domain per tick; old CSV readers remain compatible with leading 20 columns. |
| 4 | Battery power polarity & UI truthfulness | `engine/src/thermal/monitor.rs`, `engine/src/types.rs`, `android/app/src/main/java/com/garnet/fas/manager/ui/screens/DashboardScreen.kt`, `viewmodel/UiStateLayers.kt`, `ui/components/Components.kt` | Stop using `curr > 0` alone as charging heuristic; preserve signed `battery_power_dir` (`charging`/`discharging`/`zero`/`unavailable`) without calling battery power "charger input"; fix Manager label to show direction (e.g. `+14.8 W chg` vs `4.8 W dis`) and preserve valid `0.0 W`. **Risk:** Low. | Test #7 passes; UI never displays unlabelled `14.8 W` next to `Charging` without direction. |
| 5 | Android 16 DND probe & journal hygiene | `engine/src/macro_orch/per_app.rs`, `engine/src/macro_orch/orchestrator.rs`, `engine/src/macro_orch/mod.rs`, `engine/src/journal.rs` | First run read-only `cmd notification help` on LunarisAOSP device; clear/fail `pending_write` cleanly on read-back mismatch; only clear `active_dnd` after verified restore; surface honest unsupported status if shell interface cannot write/read back reliably. **Risk:** Low (blocked on live device check for final shell command). | Test #6 passes; DND either round-trips cleanly on Android 16 or reports unsupported without claiming success. |

---

## 6. Addendum — User-Supplied Live Device Evidence (Post-Audit)

The following device evidence was supplied after the initial read-only source audit. Journal ownership states are distinguished from independently verified syscall failures:

- **`recovery_journal.json` (ownership state observations; live GameManager state unverified at capture time):**
  - `thread_prio` (`orig_ioprio = 4`): `41/41` (`100%`) ended in `external_override`.
  - `thread_prio` (`orig_ioprio = 0`): `12/18` (`66.7%`) restored; `6/18` ended in `external_override`.
  - `thread_prio` (`orig_ioprio = 16384`): `55/62` (`88.7%`) restored; `7/62` ended in `external_override`.
  - `95/121` (`78.5%`) `thread_prio` entries belonged to a prior `boot_id`.
  - `gamemanager:com.mobile.legends` persisted `original_value` JSON alongside `confirmed_value = "downscale:0.90"` in `external_override` from a prior `boot_id` (live GameManager state was not verified at capture time).
- **Android 16 LunarisAOSP `D-2` root-shell evidence (`adb shell su -c`):**
  - `su -c 'cmd notification set_dnd priority'` returned `rc=0` with `settings get global zen_mode == 1` (`mZenMode=ZEN_MODE_IMPORTANT_INTERRUPTIONS`).
  - `su -c 'cmd notification set_dnd off'` returned `rc=0` with `settings get global zen_mode == 0` (`mZenMode=ZEN_MODE_OFF`).
  - **Deferred gate:** `garnet-fasd`'s daemon SELinux context has not yet been tested directly; verifying `rc=0` and round-trip `global:zen_mode` under the daemon context remains a live-soak acceptance gate.
