# GARNET FAS — Recovery Journal, Ownership, Supervision & Failure Modes

> Source basis: `engine/src/journal.rs`, `engine/src/arbiter.rs`, `engine/src/az_enith/adapter.rs`, `engine/src/controller/profile_fsm.rs`, `engine/src/main.rs`, `module/*.sh` (**v3.0.5**; delta updated from `v3.0.3` on 2026-12-19).
> **Critical Wiring Distinction:** `journal.rs` implements the full 7-step two-phase protocol as library code invoked by tests and the `--restore-backup` CLI path (`main.rs:81-99`). At runtime, `main.rs:147` calls `JournalManager::open_or_safe_mode` (does **not** run `recover_journal_file` and does **not** pass `journal_mgr` to live writers). Live CPU/GPU/core_ctl actuation instead uses in-memory `SysfsSnapshotGuard` + legacy `overrides_backup.json` (`arbiter.rs:103-150`, `uclamp.rs:315-382`).

---

## 1. Two-Phase Recovery Journal Schema (`engine/src/journal.rs:8-176`)

- **Paths:** `DEFAULT_JOURNAL_PATH = "/data/adb/garnet-fas/run/recovery_journal.json"` (`8`); `LEGACY_BACKUP_PATH = "/data/adb/garnet-fas/run/overrides_backup.json"` (`9`).
- **Persistence:** `serde_json::to_vec_pretty` → `config::write_atomic` (`.tmp` write → `f.sync_all()` → `fs::rename` → unix parent dir `sync_all()`) → redundant `fsync_parent_dir` (`193-222`). **No explicit `0o600` chmod, no `O_NOFOLLOW`, no `flock`, no HMAC.**
- **`boot_id`:** `/proc/sys/kernel/random/boot_id` trimmed; fallback `"host-nonlinux-boot"` (`170-176`).

| Type | Lines | Fields / Variants | Notes |
|---|---|---|---|
| `JournalValue` | `13-52` | `Absent` \| `Present(String)` (`tag="state", content="value"`) | `parse_android_setting_output`: `"null"` → `Absent`. `android_prop_supports_exact_absence() == false`. **Unused in `JournalEntry` (raw strings used instead).** |
| `JournalKind` | `54-74` | `EphemeralSysfs`, `EphemeralThread`, `EphemeralProp`, `PersistentProp`, `PersistentAndroidSetting`, `PairedAndroidSetting` | `is_persistent()` = last 3 variants |
| `OwnershipState` | `76-83` | `Owned`, `ExternalOverride`, `Restored`, `Recovering` | Governs writes & recovery |
| `ThreadIdentity` | `85-91` | `pid: u32`, `tid: i32`, `proc_start_ticks: u64`, `tid_start_ticks: u64` | Checked via `/proc/{pid}/stat` & `/proc/{pid}/task/{tid}/stat` |
| `PendingWrite` | `93-98` | `previous_value`, `intended_value`, `generation: u64` | Monotonic generation |
| `PairedTransaction` | `100-118` | `target_a`, `target_b`, `orig_a`, `orig_b`, `confirmed_{a,b}?`, `intended_{a,b}?`, `valid_intermediates: Vec<(String,String)>`, `pending_gen?` | Two sequential writes (`ANGLE`) |
| `JournalEntry` | `120-135` | `target`, `kind`, `boot_id`, `original_value`, `confirmed_value?`, `pending_write?`, `ownership_state`, `thread_identity?`, `paired?` | Keyed by target/group in `BTreeMap` |
| `RecoveryJournal` | `137-168` | `schema_version=3`, `boot_id`, `next_generation=1`, `error_safe_mode`, `error_safe_reason?`, `entries` | Persisted JSON root |

---

## 2. Exact 7-Step Write Protocol (`journal.rs:313-422`)

1. **Read live value** via `read_fn()` (blocked upfront if `error_safe_mode == true`).
2. **Verify ownership:**
   - `ExternalOverride` → return `Err` (never fight external writer).
   - `Owned` → compare `current` vs `confirmed_value.unwrap_or(&original_value)`. Mismatch → mark `ExternalOverride`, clear `pending_write`, save, return `Err`. Already `intended_value` → `Ok(())`.
   - `Restored` → re-baseline `original_value = current`, `confirmed_value = None`, `boot_id`, `Owned`, `thread_identity`. *(Bug: does not update `kind`.)*
   - **`Recovering` gap:** not rejected — falls through and overwrites `pending_write`!
   - New entry → insert `Owned` (skip if `current == intended_value`).
3. **Assign monotonic `generation` & persist `pending_write`** atomically (`self.save()?`).
4. **fsync journal parent directory** (inside `write_atomic` + `fsync_parent_dir`).
5. **Execute target write** `write_fn(intended_value)?`.
6. **Read back & verify** `read_fn()? == intended_value` (mismatch returns `Err`, leaving `pending_write` intact).
7. **Promote `intended → confirmed`**, clear `pending_write`, set `Owned`, call `self.save()?`.

*(Multi-sysfs operations are **never** globally atomic; `PairedAndroidSetting` is two sequential `settings put/delete` calls.)*

---

## 3. Journal State, Crash & Recovery Diagrams

### 3.1 Normal Write vs Crash Before/After Write vs External Override

```mermaid
sequenceDiagram
    participant W as Writer
    participant J as recovery_journal.json
    participant T as Target (sysfs/prop/setting)
    W->>T: 1. read_fn() -> cur
    W->>W: 2. Check ownership (Owned/Restored/New)
    W->>J: 3-4. Atomic save + fsync (pending_write, gen)
    Note over W,T: Crash BEFORE step 5 -> live==orig, pending_write set -> Recovery restores orig
    W->>T: 5. write_fn(intended)
    Note over W,T: Crash AFTER step 5 -> live==intended, pending_write set -> Recovery restores orig
    W->>T: 6. read_fn() verify == intended
    W->>J: 7. Save confirmed=intended, pending_write=None
    Note over T: External edit -> cur != expected -> Owned becomes ExternalOverride (no write!)
```

### 3.2 Paired ANGLE Interrupted Write & Confirmed-Entry Recovery Bug (`journal.rs:428-554, 756-805`)

```mermaid
flowchart LR
    S0["(orig_a, orig_b)"] -->|"save pending + valid_intermediates\n[(int_a,cur_b),(cur_a,int_b),(int_a,int_b)]"| S1["write A"]
    S1 -->|"crash mid-pair"| R1["Recovery sees valid_intermediate\n-> restores orig_a then orig_b"]
    S1 --> S2["write B + verify + clear intended/intermediates"]
    S2 --> C["Confirmed (conf_a, conf_b)"]
    C -->|"Recovery step 1: write orig_a"| M["(orig_a, conf_b)"]
    M -->|"CRASH before write orig_b"| BUG["BUG journal.rs:756-765:\nintended_* & intermediates were cleared!\nFalsely marked ExternalOverride -> orig_b STRANDED"]
```

### 3.3 Same-Boot, Cross-Boot, Recovery Failure & `ErrorSafeMode`

```mermaid
flowchart TD
    BOOT["garnet-fasd --restore-backup / recover_all_with_ops"] --> LOAD{"load_journal OK?"}
    LOAD -- "Corrupt / IO error" --> ESM1["ErrorSafeMode (in-memory)\nCorrupt file PRESERVED untouched"]
    LOAD -- "OK" --> EACH["For each entry"]
    EACH --> XBOOT{"entry.boot_id != current_boot_id?"}
    XBOOT -- "Yes + Ephemeral*" --> DISC1["Discard (kernel reset on reboot)"]
    XBOOT -- "Yes + Persistent*" --> CHK
    XBOOT -- "No (same boot)" --> THR{"EphemeralThread?"}
    THR -- "Yes + dead/reused start_ticks" --> DISC2["Discard (avoid TID reuse!)"]
    THR -- "No / live match" --> CHK["Read live value (BUG: exit code ignored for prop/settings)"]
    CHK --> MATCH{"== orig | confirmed | pending | valid_inter?"}
    MATCH -- "No" --> EXT["Mark ExternalOverride (skip write)"]
    MATCH -- "Yes + == orig" --> RST["Mark Restored"]
    MATCH -- "Yes + needs restore" --> REC["Save Recovering -> write orig (no read-back!)"]
    REC -- "Write error" --> ESM2["report.errors non-empty -> persist ErrorSafeMode=true"]
    REC -- "OK" --> RST
```

### 3.4 What Can and Cannot Be Restored Exactly
- **Restorable (when journaled):** `EphemeralSysfs` (same boot), `PersistentAndroidSetting` / `PairedAndroidSetting` (`"null"` → `settings delete`, though literal string `"null"` collides with absent).
- **Cannot be restored exactly:**
  - **Absent vs `""` Android properties:** `getprop` returns `""` for both; `setprop` cannot delete; restoring `"__UNSET__"` returns `Err` (`journal.rs:877-882`) and triggers `ErrorSafeMode`.
  - **`EphemeralThread`:** `read_real_target` returns stub `"0"` (`864`) and `write_real_target` is a no-op `Ok(())` (`916`).
  - **`sf_runtime:transaction_1022_saturation`:** no binder txn 1022 path exists in `journal.rs`.
  - **Live `SysfsHardwareBackend` multi-node state:** `restore_all()` / `recover_from_crash_backup()` delete `overrides_backup.json` unconditionally even if writes fail (`arbiter.rs:148, 286`).

---

## 4. Two-Axis `AutoProfileFsm` (`engine/src/controller/profile_fsm.rs`)

```mermaid
stateDiagram-v2
    [*] --> Balanced
    state "Autonomous + Auto" as AA {
        Balanced --> Gaming: game_confirmed && screen==On
        Gaming --> Gaming_Grace: game lost (release micro immediately, hold macro <20s)
        Gaming_Grace --> Gaming: game_confirmed && screen==On
        Gaming_Grace --> Balanced: elapsed >= 20,000 ms (macro teardown)
        Gaming --> Eco: battery_saver || (!charging && batt<=20%)
        Balanced --> Eco: battery_saver || (!charging && batt<=20%)
        Eco --> Gaming: cleared && game_confirmed && screen==On
        Gaming --> Idle_Off: screen==Off >= 10,000 ms (active_profile=Disabled)
        Balanced --> Idle_Off: screen==Off >= 10,000 ms
        Eco --> Idle_Off: screen==Off >= 10,000 ms
        Idle_Off --> Gaming: screen==On && game_confirmed
    }
    note right of AA: MonitorOnly or disable_all_tweaks -> actuation=false, release_micro=true\nControlled + Auto -> actuation=false (never auto-promotes!)\nManual mode != Auto -> bypasses Eco & 10s screen-off grace
```

*(Note: `main.rs:893` hardcodes `battery_saver = false`, so battery-saver Eco entry never triggers from live OS state.)*

---

## 5. Complete Activation & Permission Matrix

| Condition | `AutoProfileFsm.actuation_allowed` | `coupled_gpu_eligible` | `effective_operating_mode` (`main.rs:714-723`) | Task Uclamp | Cgroup Uclamp | `core_ctl/min_cpus` | KGSL `min_freq` | Recovery / Restore |
|---|---|---|---|---|---|---|---|---|
| `disable_all_tweaks=true` | `false` | `false` | `MonitoringOnly` | Blocked | Blocked | Blocked | Blocked | Always permitted |
| `MonitorOnly` (any profile) | `false` | `false` | `MonitoringOnly` | Blocked | Blocked | Blocked | Blocked | Always permitted |
| `SystemProfileMode::Disabled` | `false` | `false` | `MonitoringOnly` | Blocked | Blocked | Blocked | Blocked | Always permitted |
| `Controlled` + `Auto` | `false` | `false` | `MonitoringOnly` | Blocked | Blocked | Blocked | Blocked | Always permitted |
| `Controlled` + `Gaming` (manual) | `true` | `false` | `config.operating_mode` | If `Adaptive` | If flag+cap | If flag | **Blocked** | Always permitted |
| `Autonomous` + `Auto` (game + `On`) | `true` | `true` | `config.operating_mode` | If `Adaptive` | If flag+cap | If flag | Only if all 13 guards | Always permitted |
| `Autonomous` + `Eco` | `true` | `false` | `config.operating_mode` | Capped `0.5×` | If flag+cap | `2` | **Blocked** | Always permitted |
| `Standalone` | (per tier) | (per tier) | (per tier) | Allowed | Allowed | Allowed | Allowed (13 guards) | Always permitted |
| `Coexistence` (`azenith.running`) | (per tier) | (per tier) | (per tier) | Allowed | Allowed | Allowed | **Blocked** (`!az.running`) | Always permitted |
| `UnknownOwnership` | (per tier) | (per tier) | (per tier) | **Allowed!** (`arbiter.rs` does NOT check `UnknownOwnership`!) | **Allowed!** | **Allowed!** | **Blocked** (`state_machine.rs:902` requires `Standalone`) | Always permitted |
| `ErrorSafeMode` | — | — | Controller returns `ErrorSafeMode` | **Blocked** (`arbiter.rs:405`) | **Blocked** | **Blocked** | **Blocked** | CLI `--restore-backup` only |

> **Ownership Discrepancy vs `ARCHITECTURE.md`:** Docs claim `UnknownOwnership` blocks writes identically to `Coexistence`. In actual code, `arbiter.rs` never checks `OwnershipMode` — only `coupled GPU` in `state_machine.rs:902` checks `OwnershipMode::Standalone`.

---

## 6. Resource Ownership Matrix (External Writers vs GARNET FAS)

| Kernel / Android Resource | GARNET FAS Access | External Owner(s) | Conflict Risk |
|---|---|---|---|
| Per-task `uclamp.min` (`sched_setattr 0x38`) | Active writer (default opt-in `true`, Tier 1–3 game TIDs) | Kernel scheduler, PowerHAL / GameManager hints | Low–Med (PowerHAL rarely sets per-TID game clamp; RT exclusion missing!) |
| `/dev/cpuctl/top-app/cpu.uclamp.{min,latency_sensitive}` | Opt-in (`allow_cgroup_uclamp=false`) | Android PowerHAL / libperfmgr | **High** if enabled |
| `cpu{big}/core_ctl/min_cpus` | Active writer (`2..=4`) | Vendor init / `core_ctl` | Low (AZenith does not write `min_cpus` per historical audit) |
| `cpufreq/policy*/scaling_{min,max}_freq`, `scaling_governor` | **Read-only** | QTI thermal HAL, `mi_thermald`, PowerHAL, AZenith | None (FAS never writes) |
| `cpufreq/policy*/walt/*` | **Library-only** (`enable_walt_tuning=false`, no `main.rs` caller) | AZenith (`walttunes=1`), vendor init | High if later wired under `Coexistence` |
| `/sys/class/kgsl/kgsl-3d0/devfreq/min_freq` | Opt-in (`allow_gpu_min_freq=false`, `Standalone` + 13 guards) | KGSL devfreq (`msm-adreno-tz`), AZenith, thermal HAL | Med–High on thermal transition (`pwrlevel>0` doesn't release!) |
| `/sys/class/thermal/**` (`thermal_zone*`, `cooling_device*`) | **Read-only** | Kernel thermal, QTI thermal HAL, `mi_thermald` | None |
| `power_supply/battery/*` | **Read-only** (Charge Guard hard-locked) | Kernel charger / MIUI/HyperOS BMS | None |
| `angle_gl_driver_selection_{pkgs,values}`, `debug.hwui.renderer`, `zen_mode`, `{min,peak}_refresh_rate`, `cmd game` | **Library-only** (no `main.rs` caller) | Android Settings, GameManager, user | High if user edits externally (handled via `ExternalOverride` in journal helpers) |
| `persist.sys.sf.color_saturation` / SF txn 1022 | **Locked** (`runtime_readback_supported=false`) | SurfaceFlinger / Display settings | None |

---

## 7. AZenith Ownership Detection (`engine/src/az_enith/adapter.rs:19-98`)

4 signals evaluated by `probe_ownership_mode`:
1. `/data/adb/modules/AZenith` exists AND `/data/adb/modules/AZenith/disable` absent.
2. `getprop("persist.sys.azenith.state") == "running"`.
3. Any numeric `/proc/<pid>/cmdline` contains `"sys.azenith-service"` or `"sys.azenith-appmonitoring"`.
4. Any entry in `{config_dir}/API` has `mtime` within `<= 300 s`.
- `probe_error` = `read_dir("/proc")` failed OR `read_dir("{config_dir}/API")` failed (ignores individual `cmdline`/`metadata`/`getprop` errors).
- Decision: **any signal true → `Coexistence`**; else if `probe_error` → **`UnknownOwnership`**; else **`Standalone`**.

---

## 8. KernelSU Module Boot, Supervision & Uninstall Lifecycle (`module/`)

1. **`post-fs-data.sh`:** Sources `$MODDIR/bootcount.sh` (**shell-exec bug**); increments `BOOTCOUNT`; if `> 2`, touches `$MODDIR/disable`, deletes `bootcount.sh`, updates `module.prop` to `[Safety Disabled]`, exits 0. Deletes stale `fas.sock` and `garnet-fasd.pid`.
2. **`customize.sh`:** Rejects non-`arm64-v8a`; warns if not `garnet`/`23122PCD1G`; creates `/data/adb/garnet-fas/{config,run,diagnostics/sessions}`; sets `0755`/`0644`; runs `--merge-config` if TOML exists else copies defaults; installs/updates `apk/GarnetFASManager.apk` comparing `versionCode` (sets `manager_owned` only on fresh install; caches `permanent_error` by `versionCode`; sets `manager_install_pending` on transient failure).
3. **`service.sh`:** Waits `sys.boot_completed=1` → resets `BOOTCOUNT=0` → device gate → waits AZenith up to 10 s → `ensure_manager_apk()` (30 s PM wait) → `chmod 0755` `$DATA_DIR` & `$RUN_DIR` → checks `$BIN` (else `error_safe_mode = daemon_binary_missing`) → kills old PID (**no `intentional_stop`, no cmdline check**) → runs `--restore-backup` (failure sets `error_safe_mode = boot_recovery_failed` and exits 1) → backgrounds `supervise_daemon()`.
   - `supervise_daemon()`: clears `intentional_stop`; spawns daemon; clean exit (`rc==0` or `intentional_stop` exists) stops cleanly; crash/SIGKILL runs `--restore-backup` (failure → `error_safe_mode = crash_recovery_failed`); tracks crashes in `300 s` window; backoff **`2 → 5 → 15 → 30 s`**; halts at **`>= 5` crashes** (`crash_loop_halted`).
4. **`uninstall.sh`:** Writes `intentional_stop`, sends `TERM` (3 s) then `KILL` to PID (**never kills supervisor!**), runs `--restore-backup`, legacy single-line `awk` fallback for `overrides_backup.json` (**no allowlist/symlink check**), uninstalls APK if `manager_owned`, removes `/data/data/com.garnet.fas.manager/files/ipc.token` and `rm -rf /data/adb/garnet-fas`.

---

## 9. Formal Failure-Mode & Prohibited-Operation Analysis

| Failure Mode | Detection | Immediate Response | Recovery | Residual Risk |
|---|---|---|---|---|
| Daemon crash / `SIGKILL` | `wait` rc!=0, no `intentional_stop` | `service.sh` runs `--restore-backup` | Backoff respawn (`2→5→15→30 s`), halt at 5/5 min | Live `SysfsSnapshotGuard` changes only in `overrides_backup.json` (not `journal`) |
| Clean `SIGTERM` / `SIGINT` | Signal handler sets `SIGNAL_SHUTDOWN` | `restore_all()`, writes `intentional_stop`, removes sock/PID | Clean stop | Errors in `restore_all()` ignored; background threads unjoined |
| Sudden power loss | Next boot `service.sh` | `--restore-backup` | Cross-boot discards `Ephemeral*`, restores `Persistent*` | Non-fsynced legacy `overrides_backup.json` may lose last write |
| Corrupted `recovery_journal.json` | JSON parse error in `open_or_safe_mode` | `error_safe_mode=true`; file preserved | Manual inspection | Frozen at startup in `main.rs` |
| Partial sysfs write | Step 6 read-back mismatch (journal) | Returns `Err`, keeps `pending_write` | `--restore-backup` | Live path uses `SysfsSnapshotGuard` (no read-back) |
| Partial paired ANGLE write | Step 6 or mid-pair crash | `valid_intermediates` match | Restores A & B | **BUG `journal.rs:756-765`**: crash during confirmed recovery strands `orig_b` |
| External vendor thermal edit | `thermal_zone*` / `cdev` / `scaling_max_freq` | `ThermalLimited` (`reset_actuation`) | Hysteresis hold in `state_machine.rs` | `vendor_cap_reasons` alone doesn't trigger `ThermalLimited` |
| AZenith installed / running | 4-signal `probe_ownership_mode` | `Coexistence`, blocks KGSL | Profile change triggers `restore_all()` | `main.rs` doesn't block WALT if later wired |
| Unknown ownership | `read_dir` error + 0 signals | `UnknownOwnership` (blocks KGSL only) | Re-probed each loop | **Task/cgroup/core_ctl still writable** |
| Stale process / TID reuse | `start_ticks` mismatch in `uclamp.rs:692-703` | Prunes TID during active ticks | Discards `EphemeralThread` in journal | **No `start_ticks` check in `restore_task_uclamp_tracked` or `HotTidTracker`!** |
| Missing / stuck thermal sensor | `0` valid sensors / 12 polls & 10 s flat | `Unavailable` (`0.35`) / `Estimated` (`<=0.75`) | Auto-recovers when reading changes | False stale on quantized steady temps! |
| Invalid CPU topology / missing KGSL | Empty clusters / empty `available_frequencies` | `fallback_default` / `kgsl_floor_available=false` | Disables KGSL; uses 4+4 defaults | May mis-bucket tri-cluster SoCs |
| SF `--latency` / eBPF failure | `latency_fail_streak>=3` / **v3.0.5 `2500 ms` SF-corroborated watchdog** (`sf_fps>=15 \|\| sf_frames>=8`) | Switches to TimeStats / tries `Surface::queueBuffer` then deactivates eBPF | Re-probes latency every `15 s`; `fallback_was_watchdog` auto re-arms eBPF next session | Stale SF ring can defeat truth anchor; `3000 ms` PID refresh > `2500 ms` watchdog; non-monotonic `SystemTime` |
| IPC disconnect / oversized payload | `IOException` / `>64 KiB` | Android 1-shot retry; server sends `too_large` | Re-reads `ipc.token` | **`read_line` allocates before cap (OOM DoS!)** |
| Config corruption | `toml::from_str` error | `--merge-config` refuses; `main.rs` falls back silently | Raw `.bak.<ts>` kept by migration | Silent default fallback at boot |
| Crash loop / missing APK / missing binary | `CRASH_COUNT>=5` / `pm` err / `[ ! -x $BIN ]` | `ErrorSafeMode` halt / `manager_install_pending` | Manual reset / retry on next boot | `permanent_error` cached by `versionCode` forever |

### Prohibited-Operation Audit (Executable `engine/src/` Verified via Regex Search)
Zero executable writes or invocations exist for: `scaling_max_freq` (read-only info check only at `core_ctl.rs:419,431`, `thermal/monitor.rs:441`), `thermal_zone*` / `cooling_device*`, governor `performance` locks, `setenforce 0` / SELinux disabling, `mi_thermald` disabling, `SIGSTOP`, `vm.drop_caches = 3`, `iostats = 0` (explicitly rejected at `walt_io.rs:87`), `wm size`, charge bypass activation (`charge_guard.rs` is `.exists()`-only; IPC forces `false`), or `uclamp.max` (flag `0x40` omitted). Broad top-app cgroup `uclamp` defaults **off** (`allow_cgroup_uclamp = false`).
