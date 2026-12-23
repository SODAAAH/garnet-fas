# GARNET FAS — Recovery Journal, Ownership, Supervision & Failure Modes (v3.1.2)

> **HISTORICAL DOCUMENT — Original version: `v3.1.2` (2026-12-19).** Preserved for engineering traceability only. Do **not** use as current recovery instructions (`v3.2.2+` upgraded the journal to `schema_version = 4` and `v4.0.0+` removed AZenith ownership modes). See [RECOVERY_AND_UNINSTALL.md](RECOVERY_AND_UNINSTALL.md) for current instructions.

> Source basis: `engine/src/journal.rs` (959 L), `engine/src/arbiter.rs` (603 L), `engine/src/az_enith/adapter.rs` (308 L), `engine/src/controller/profile_fsm.rs` (161 L), `engine/src/main.rs` (1,396 L), `module/*.sh` (**v3.1.2**, `9cd9323`).
> **Runtime Wiring Note:** `journal.rs` runtime hooks remain deferred to `v3.2.0`. `main.rs:147` calls `JournalManager::open_or_safe_mode` (does **not** run `recover_journal_file` or pass `journal_mgr` to live writers). Live CPU/GPU/`core_ctl` overrides use in-memory `SysfsSnapshotGuard` + legacy `overrides_backup.json` (`arbiter.rs:107-176`).

---

## 1. Two-Phase Recovery Journal (`engine/src/journal.rs`)

- **Paths:** `/data/adb/garnet-fas/run/recovery_journal.json` (`DEFAULT_JOURNAL_PATH`), `/data/adb/garnet-fas/run/overrides_backup.json` (`LEGACY_BACKUP_PATH`).
- **Persistence:** `config::write_atomic` (v3.1.0: unique `{filename}.tmp.{pid}.{nanos}` → `sync_all()` → `rename` → parent `sync_all()`). **Still lacks:** `0o600` chmod, `O_NOFOLLOW`, `flock`, HMAC.
- **7-step write protocol (`write_controlled_with_ops`, `313-422`):** read → verify ownership (`Recovering` now rejected at `341-346`; `Restored` now updates `existing.kind` at `367`) → persist `pending_write` + monotonic `generation` → fsync parent dir → write → read back → promote `confirmed`.
- **Paired transaction (`write_paired_with_ops`, `428-554`):**
  - **Fixed in v3.1.0 (`773-775`):** `matches_recovery_intermediate` accepts `(orig_a, confirmed_b)` and `(confirmed_a, orig_b)`.
  - **Still open:** `write_paired_with_ops` omits the `Recovering` guard (`456-484`) and clears `confirmed_a/b` when starting a *second* write on an `Owned` paired entry (`503-531`).
- **`read_real_target` (`860-891`):** **Fixed in v3.1.0 (H-4)** — checks `out.status.success()` for `getprop` and `settings get`.
- **Residual limitations:** no read-back verification after recovery writes (`677-697, 806-827`); `EphemeralThread` stubbed (`889, 941`); `hwui` `"__UNSET__"` unsupported via `setprop` (`901-907`); `save()` errors swallowed in 7 sites; `recover_paired_entry` (`819-822`) doesn't clear paired metadata on `Restored`; `read_real_target` returns `"null"` for absent settings vs `"__UNSET__"`.

---

## 2. Legacy Crash Backup (`engine/src/arbiter.rs:124-176`)

- **Fixed in v3.1.0 (H-5):** Enforces `ALLOWED_SYSFS_PREFIXES` (`/sys/devices/system/cpu/`, `/sys/class/kgsl/kgsl-3d0/`, `/dev/cpuctl/`), rejects `..` and `\0`, preserves malformed JSON, deletes backup only `if errs.is_empty()`.
- **Residual:** `restore_task_uclamp_tids` errors ignored (`164`); no `canonicalize`/`O_NOFOLLOW`; `restore_task_uclamp` (`234-238`) ignores TID errors and clears backup.

---

## 3. Two-Axis `AutoProfileFsm` & Ownership Matrix (v3.1.2)

- **Permission Matrix Changes in v3.1.0:**
  - `arbiter.rs:579-580` now strictly enforces **`ownership_mode == OwnershipMode::Standalone && !az_state.running`** for KGSL `min_freq` — both `Coexistence` and `UnknownOwnership` fail closed!
  - `ipc/server.rs:911-930`: `set_activation_tier` no longer flips `Disabled → Adaptive`.
  - **Still open:** `main.rs:1030` hardcodes `battery_saver = false`; `arbiter.rs:511-574` doesn't gate task/cgroup/`core_ctl` on `UnknownOwnership`; no `ErrorSafeMode` gate on mutating IPC commands (`ipc/server.rs:687-1080`).

```mermaid
flowchart TD
    OWN["probe_ownership_mode\n(module dir, prop, /proc, API mtime)"] --> SA["Standalone"] & CO["Coexistence"] & UN["UnknownOwnership"]
    SA -->|"Autonomous + Auto + game + On\n+ Nominal + Measured + gpu<70C"| KGSL["KGSL min_freq ALLOWED\n(13 guards)"]
    CO --> BLK["KGSL min_freq BLOCKED"]
    UN --> BLK
    note1["Note: task uclamp / core_ctl / cgroup\nstill rely on effective_operating_mode (not UnknownOwnership)"]
```

---

## 4. KernelSU Module Supervision & Uninstall (`module/`, v3.1.2)

- **`post-fs-data.sh` (29 L):** Safe integer parse (`grep -m1 '^BOOTCOUNT=' | cut -d= -f2 | tr -cd '0-9'`, **fixed H-10**); disables on 3rd incomplete boot; deletes stale `fas.sock` & `garnet-fasd.pid` (leaves `supervisor.pid`/`supervisor.lock`/`intentional_stop`).
- **`service.sh` (250 L):** Atomic `mkdir "$SUPERVISOR_LOCK_DIR"` + `supervisor.pid`, `is_matching_pid()` cmdline check before kills, writes `intentional_stop` before stopping prior daemon, `--restore-backup` before launch & after crashes, `2→5→15→30 s` backoff halting at 5 crashes/300 s. **Residual:** stale-lock `rm -rf` race (`152-153`), lock leaked on boot recovery failure (`170`), unescaped `$DEVICE`/`$MODEL` in `sed -i` (`46`), `sleep 1` without exit poll/`SIGKILL`, unbounded `recovery.log`/`service_stdout.log`.
- **`uninstall.sh` (104 L):** Writes `intentional_stop`, kills supervisor (`service.sh`) first (3 s + `SIGKILL`), then kills `garnet-fasd`, runs `--restore-backup`, uninstalls `manager_owned` APK, deletes `/data/data/com.garnet.fas.manager/files/ipc.token` (misses multi-user!) and `rm -rf /data/adb/garnet-fas`. **High residual bug (`64-81`):** legacy `awk` fallback writes arbitrary `NODE_PATH` without allowlist/`[ -L ]` check and deletes `$BACKUP_JSON` unconditionally.

---

## 5. Failure-Mode Delta Summary (v3.1.2)

| Failure Mode | v3.1.2 Status | Residual Risk |
|---|---|---|
| IPC token symlink hijack | FD-based `O_NOFOLLOW`/`O_EXCL`/`fchmod`/`fchown`/`fsetxattr` | No `dirfd`/`openat`/`renameat`; `token_path` `fs::write` before `chmod` |
| Local IPC token guessing / OOM DoS | 256-bit `/dev/urandom`, fail-closed TCP, `65 KiB` cap, 8-client cap, `SO_PEERCRED`, loopback check | `bad_json` can pin a slot; no cross-conn auth rate limit |
| Same-package PID flip | Handled (`main.rs:541-560`, `uclamp.rs:856-863` restores+clears old TIDs) | `sf_observer`/`target_ladder` not reset on flip |
| Quantized constant thermal sensor | Fixed (`>=120 s` + `>=8°C` CPU or `>=3 W` swing) | Unreadable single zone still drops confidence to `Estimated` |
| eBPF silent/crash/duplicate traps | Single-FD, `HASH(32)` cap, `1.0 ms` dedup, `producer_ptr` lock, `2500 ms` fresh-SF watchdog, `try_fallback_symbol` | Stale re-lock hijack; no kernel drop counter; `"Apache-2.0"` license |
| Crash during `uninstall.sh` restore | Supervisor stopped before daemon | `awk` fallback unguarded + deletes `$BACKUP_JSON` unconditionally |
| Prohibited ops (`scaling_max_freq`, thermal, `iostats`, `SIGSTOP`, `drop_caches`, `wm size`, `setenforce`, `mi_thermald`, charge bypass, `uclamp.max`) | **ZERO executable violations verified** | None |
