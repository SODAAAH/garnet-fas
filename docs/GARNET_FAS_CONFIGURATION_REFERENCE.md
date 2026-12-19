# GARNET FAS — Configuration Master Reference

> Source basis: `engine/src/config.rs:1-559`, `config/garnet-fas.toml:1-138`, `config/games.toml:1-14`, `android/app/src/main/java/com/garnet/fas/manager/data/FasModels.kt:1-581` (**v3.0.5**; zero config schema changes between `v3.0.3` and `v3.0.5`).
> **Validation Finding:** `config.rs` performs **no range validation or clamping** during deserialization or migration. The only runtime clamps are `poll_interval_ms.clamp(100, 2000)` (`main.rs:865`), `target_fps.max(30)` (`main.rs:549`), `sensitivity.clamp(0.1, 1.0)` (`classifier.rs:93`), `thermal_lookahead_s.clamp(0.0, 15.0)` (`thermal/monitor.rs:384`), `taper_margin_c.max(0.5)` (`monitor.rs:385`), `placement_hold_ms.clamp(1000, 30_000)` (`state_machine.rs:208`), and tier weights `.clamp(0.1, 1.0)`.

---

## 1. `garnet-fas.toml` (`FasConfig`, `engine/src/config.rs:11-399`)

### `[general]` (`GeneralConfig`, `config.rs:70-95, 301-318`; TOML `4-28`)

| Field | Type | Default (Rust & TOML) | Valid / Runtime Range | Unit | Description | Live Consumer | Requires / Status |
|---|---|---|---|---|---|---|---|
| `operating_mode` | `OperatingMode` | `"monitoring_only"` | `disabled\|monitoring_only\|adaptive` | enum | Legacy/effective actuator mode | `main.rs`, `arbiter.rs` | Live |
| `profile` | `FasProfile` | `"gaming"` | `balanced\|gaming\|competitive\|custom` | enum | Default FAS tuning profile | `main.rs`, `ipc/server.rs` | Live |
| `log_level` | `String` | `"info"` | Unchecked string | text | Intended log verbosity | **None** (`logger.rs` ignores it!) | **Unused** |
| `poll_interval_ms` | `u64` | `750` | Runtime `clamp(100, 2000)`; active `300..=400`, stable `500..=750` | ms | Base control loop cadence | `main.rs:865-876` | Live |
| `ipc_socket_path` | `String` | `"/data/adb/garnet-fas/run/fas.sock"` | Path | path | Unix socket bind path (`0660`, no auth) | `ipc/server.rs:285` | Live |
| `ipc_tcp_bind` | `String` | `"127.0.0.1:47621"` | `host:port` (no loopback guard!) | addr | TCP IPC bind address (token auth) | `ipc/server.rs:243` | Live |
| `ipc_token_path` | `String` | `"/data/adb/garnet-fas/run/ipc.token"` | Path | path | Daemon token output (`0600`) | `main.rs:154`, `ipc/server.rs:31` | Live |
| `diagnostics_dir` | `String` | `"/data/adb/garnet-fas/diagnostics"` | Path | path | Logs, sessions, scorecards, exports | `main.rs:125`, `recorder.rs`, `ipc/server.rs:757` | Live |
| `record_sessions` | `bool` | `true` | `bool` | flag | Write session CSV/JSON/scorecard | `main.rs:450, 856` | Live |
| `daemon_little_affinity` | `bool` | `false` (v2 was `true`) | `bool` | flag | Pin main thread to little cores at boot | `main.rs:176-201`, `core_ctl.rs:563` | Startup only |
| `daemon_nice_10` | `bool` | `false` (v2 was `true`) | `bool` | flag | `setpriority(PRIO_PROCESS, 0, 10)` | `main.rs:202-204, 924` | Startup only |
| `control_mode` | `ControlLawMode` | `"adpf_pid"` | `adpf_pid\|discrete_tiers` | enum | Active control law | `state_machine.rs:536, 632` | Live |
| `activation_tier` | `ActivationTier` | `"monitor_only"` | `monitor_only\|controlled\|autonomous` | enum | Axis 1 permission gate | `profile_fsm.rs`, `main.rs:703` | Live |
| `system_profile_mode` | `SystemProfileMode` | `"auto"` | `auto\|gaming\|balanced\|eco\|disabled` | enum | Axis 2 profile selector | `profile_fsm.rs`, `main.rs:703` | Live |
| `disable_all_tweaks` | `bool` | `false` | `bool` | flag | Master kill switch (blocks actuation, allows restore) | `profile_fsm.rs:51`, `main.rs:714` | Live |
| `enable_profile_notifications` | `bool` | `false` | `bool` | flag | Intended profile notifications | **None** (no `POST_NOTIFICATIONS`!) | **Unused / Doc-only** |

### `[observer]` (`ObserverConfig`, `config.rs:97-104, 319-325`; TOML `30-37`)

| Field | Type | Default | Valid Range | Unit | Description | Live Consumer | Status |
|---|---|---|---|---|---|---|---|
| `use_surfaceflinger` | `bool` | `true` | `bool` | flag | Enable SF `--latency` polling | `main.rs:482, 535` | Live |
| `use_ebpf_uprobe` | `bool` | `true` | `bool` | flag | Attach `frame_uprobe.o` (multi-PID/all-CPU v3.0.4, truth-gated watchdog v3.0.5, dynamic toggle) | `main.rs:277, 388, 458` | Live (**C-3 SF-metrics bug + >32 PID/refresh edges open**) |
| `frame_window_size` | `usize` | `120` | Runtime `.max(64)` in SF ring | frames | Presentation sample ring capacity | `surfaceflinger.rs:30, 38` | Live |
| `idle_gap_threshold_ms` | `f64` | `250.0` | `> 0.1` | ms | Max interval kept (ignored by TimeStats!) | `stats.rs:157`, `surfaceflinger.rs:190` | Live (partial) |
| `missed_deadline_tolerance_pct` | `f64` | `12.0` | Unchecked (`NaN` hazard) | % | Deadline slack above `1000/fps` | `stats.rs:141`, `surfaceflinger.rs:476` | Live |

### `[azenith]` (`AzenithConfig`, `config.rs:106-114, 326-332`; TOML `39-44`)

| Field | Type | Default | Valid Range | Unit | Description | Live Consumer | Status |
|---|---|---|---|---|---|---|---|
| `enabled` | `bool` | `true` | `bool` | flag | Enable AZenith state/ownership polling | `main.rs:401, 691` | Live |
| `config_dir` | `String` | `"/data/adb/.config/AZenith"` | Path | path | AZenith config/API root (ignored by `detector.rs:259`!) | `adapter.rs`, `main.rs:314` | Live (partial bug) |
| `respect_azenith_profile` | `bool` | `true` | `bool` | flag | Halve cap & block GPU under AZenith Eco | `state_machine.rs:503` | Live |
| `respect_thermalcore` | `bool` | `true` (`default_true`) | Forced `true` by migrate & IPC | flag | ThermalCore respect flag | **None** in `controller`/`arbiter`/`thermal`! | **Omitted from shipped TOML; unused** |
| `fallback_foreground_poll` | `bool` | `true` | `bool` | flag | Allow `app_status`/`top-app`/`dumpsys` fallback | `detector.rs:255` | Live |

### `[thermal]` (`ThermalConfig`, `config.rs:120-133, 333-343`; TOML `46-57`)

| Field | Type | Default | Runtime Clamp | Unit | Consumer | Status |
|---|---|---|---|---|---|---|
| `cpu_warn_temp_c` | `f64` | `78.0` | Unchecked | °C | `monitor.rs`, `classifier.rs`, `state_machine.rs` | Live |
| `cpu_critical_temp_c` | `f64` | `86.0` | Unchecked | °C | **None** (`monitor.rs` & `classifier.rs` ignore it!) | **Unused** |
| `gpu_warn_temp_c` | `f64` | `74.0` | Unchecked | °C | `monitor.rs`, `classifier.rs`, `state_machine.rs` | Live |
| `gpu_critical_temp_c` | `f64` | `82.0` | Unchecked | °C | **None** | **Unused** |
| `skin_warn_temp_c` | `f64` | `46.5` | Unchecked | °C | `monitor.rs`, `classifier.rs`, `state_machine.rs` | Live |
| `battery_warn_temp_c` | `f64` | `44.5` | Unchecked | °C | `monitor.rs`, `classifier.rs`, `state_machine.rs` | Live |
| `recovery_hysteresis_c` | `f64` | `3.0` | Unchecked | °C | `state_machine.rs:420-423` (unused in `monitor.rs`) | Live |
| `taper_margin_c` | `f64` | `3.5` | `.max(0.5)` | °C | `monitor.rs:385` | Live |
| `thermal_lookahead_s` | `f32` | `4.0` | `.clamp(0.0, 15.0)` | s | `monitor.rs:384` | Live |

### `[hardware]` (`HardwareConfig`, `config.rs:143-158, 344-353`; TOML `59-71`)

| Field | Type | Default | Range | Unit | Consumer | Status |
|---|---|---|---|---|---|---|
| `allow_task_uclamp` | `bool` | `true` | `bool` | flag | `arbiter.rs:440` | Live |
| `allow_cgroup_uclamp` | `bool` | `false` | `bool` | flag | `arbiter.rs:485` | Live (opt-in) |
| `allow_core_ctl_min_cpus` | `bool` | `true` | `bool` | flag | `arbiter.rs:496` | Live |
| `allow_gpu_min_freq` | `bool` | `false` | `bool` | flag | `arbiter.rs:506`, `state_machine.rs:900` | Live (opt-in, 13 guards) |
| `single_core_saturation_pct` | `f64` | `88.0` | Unchecked | % | `main.rs`, `classifier.rs:38` | Live |
| `top_app_uclamp_cap` | `u32` | `0` | `0` disables cgroup write | `0..1024` | `arbiter.rs:485` | Live |
| `enable_anti_bounce_hold` | `bool` | `true` | `bool` | flag | `state_machine.rs:581, 869` | Live |
| `placement_hold_ms` | `u64` | `8000` | Setter `.clamp(1000, 30_000)` | ms | `state_machine.rs:208, 586` | Live |

### `[threads]` (`ThreadClassificationConfig`, `config.rs:168-220`; TOML `73-81`)

| Field | Type | Default | Range | Unit | Consumer | Status |
|---|---|---|---|---|---|---|
| `tier1_weight` / `tier2_weight` / `tier3_weight` | `f64` | `1.00` / `0.75` / `0.40` | `.clamp(0.1, 1.0)` | ratio | `uclamp.rs:820-837` | Live |
| `tier1_patterns` | `Vec<String>` | `["UnityMain", "RenderThread"]` | Non-empty (no empty check!) | substr | `uclamp.rs:96-99` | Live (empty-string bug) |
| `tier2_patterns` | `Vec<String>` | `["UnityGfxDeviceW"]` | Non-empty (no empty check!) | substr | `uclamp.rs:106-109` | Live (empty-string bug) |
| `tier3_patterns` | `Vec<String>` | `["Job.Worker"]` | Non-empty (no empty check!) | substr | `uclamp.rs:116-119` | Live (empty-string bug) |
| `enable_experimental_engines` | `bool` | `false` | `bool` | flag | `uclamp.rs:89` (`MainThread`, `NativeThread`) | Live |
| `auto_discover_hot_tids` | `bool` | `true` | `bool` | flag | `uclamp.rs:722` (`HotTidTracker`) | Live (cap bug) |

### `[macro_orch]` (`MacroConfig`, `config.rs:25-68`; TOML `83-98`)

| Field | Type | Default | Consumer Outside `config.rs`/`ipc` | Status |
|---|---|---|---|---|
| `enable_walt_tuning` | `bool` | `false` | **None** | **Unwired / Doc-only** |
| `enable_ufs_tuning` | `bool` | `false` | **None** | **Unwired / Doc-only** |
| `enable_game_preload` | `bool` | `false` | **None** | **Unwired / Doc-only** |
| `enable_thread_priority` | `bool` | `false` | **None** | **Unwired / Doc-only** |
| `enable_bg_contention_mgmt` | `bool` | `false` | **None** | **Unwired / Doc-only** |
| `enable_hwui_renderer_override` | `bool` | `false` | **None** | **Unwired / Doc-only** |
| `hwui_renderer` | `HwuiRendererMode` | `"default"` (`default\|skiagl\|skiavk`) | **None** | **Unwired / Doc-only** |
| `enable_saturation_override` | `bool` | `false` | **None** | **Locked / Unwired** |
| `saturation_multiplier` | `f32` | `1.0` | Validator only (`saturation.rs:8`) | **Locked / Unwired** |
| `charge_hold_enabled` | `bool` | `false` (forced `false` by IPC!) | `ipc/server.rs:694` | **Hard-locked** |

### `[profiles.{balanced,gaming,competitive,custom}]` (`ProfileTuning`, `config.rs:222-240, 356-397`; TOML `100-138`)

| Profile | `target_fps` | `trigger_windows` | `recover_windows` | `cooldown_ms` | `max_uclamp_min` | `max_big_min_cpus` | `max_gpu_floor_hz` | `sensitivity` |
|---|---|---|---|---|---|---|---|---|
| `balanced` | `120` | `3` | `6` | `1200` | `384` | `3` | `500_000_000` | `0.45` |
| `gaming` | `120` | `2` | `5` | `750` | `640` | `4` | `650_000_000` | `0.70` |
| `competitive` | `120` | `2` | `8` | `500` | `768` | `4` | `734_000_000` | `0.88` |
| `custom` | `120` | `2` | `5` | `750` | `640` | `4` | `650_000_000` | `0.70` |

*(Android Tune screen edits only `custom.{target_fps, sensitivity, cooldown_ms, max_uclamp_min}`; the other 4 fields are uneditable in UI.)*

---

## 2. `games.toml` (`GamesConfig` / `GameProfileEntry`, `config.rs:262-296`; `config/games.toml:1-14`)

Shipped entry: `com.mobile.legends` (`"Mobile Legends: Bang Bang"`, `enabled=true`, `target_fps=120`, `profile="gaming"`, `monitoring_only=true`, `renderer_hint="skiavkthreaded"`, `critical_threads=["UnityMain","UnityGfxDeviceW","RenderThread","Job.Worker"]`, `last_benchmark_avg_fps=0.0`, `last_benchmark_1pct_low=0.0`).

| Field | Type | Serde Default | Consumer | Status |
|---|---|---|---|---|
| `package` | `String` | required | `detector.rs`, `main.rs`, `ipc/server.rs` | Live |
| `display_name` | `String` | required | `ActiveGameInfo`, Android UI | Live |
| `enabled` | `bool` | `true` | `detector.rs` | Live |
| `target_fps` | `u32` | `120` (runtime `.max(30)`) | `main.rs:549` | Live |
| `profile` | `FasProfile` | `"gaming"` | `main.rs:682` | Live |
| `monitoring_only` | `bool` | `false` (shipped MLBB: `true`) | `arbiter.rs:416` | Live |
| `renderer_hint` | `String` | `""` (shipped MLBB: `"skiavkthreaded"`) | **None** | **Unused** |
| `critical_threads` | `Vec<String>` | `[]` | `uclamp.rs:125` | Live (checked after Tier 2/3 bug) |
| `last_benchmark_avg_fps` | `f64` | `0.0` | **None** | **Unused** |
| `last_benchmark_1pct_low` | `f64` | `0.0` | **None** | **Unused** |
| `gl_driver` | `GlDriverMode` | `"default"` (`default\|angle\|native`) | **None** (`main.rs` ignores) | **Unwired** |
| `lite_mode` | `bool` | `false` | `main.rs`, `state_machine.rs` (`0.5×`, `big=2`, no GPU) | Live |
| `dnd_during_game` | `bool` | `false` | **None** (`main.rs` ignores) | **Unwired** |
| `display_refresh_override_hz` | `Option<u32>` | `None` | **None** (`main.rs` & `per_app.rs` ignore) | **Unused / Unwired** |
| `gamemanager_downscale` | `Option<f32>` | `None` | Validator only (`per_app.rs:12`) | **Unwired** |

---

## 3. Aliases, Inconsistencies, Unsafe Combinations & v2→v3 Migration

- **Serde aliases:** Zero in `config.rs`. Only `MacroCapabilities.saturation_override_available` defines `#[serde(alias = "color_scheme_available")]` (`types.rs:165`).
- **TOML vs Rust inconsistency:** `azenith.respect_thermalcore` is omitted from `config/garnet-fas.toml:39-44` (comment only), though Rust defaults and migration force `true`.
- **Android model anomaly:** `ActiveGameInfo` (`FasModels.kt:382-391`) declares both `package_name` and `@SerialName("package") pkg`; `FrameMetrics` duplicates 10 fields already on `DaemonSnapshot`.
- **v2.0.0 → v3.0.0 / v3.0.3 Migration (`config.rs:451-559`, `customize.sh:44-57`):**
  1. `merge_config_file` deep-merges user TOML onto shipped defaults (new v3.0.0 sections `[macro_orch]` and `[general].{activation_tier, system_profile_mode, disable_all_tweaks}` get safe defaults while existing user preferences are preserved).
  2. Forces `azenith.respect_thermalcore = true` twice (`497-502, 507`).
  3. Validates via `try_into::<FasConfig>()`; invalid TOML errors out without modifying user file (`customize.sh` logs warning and preserves it).
  4. Saves raw user file to `<filename>.bak.<unix_secs>` (no pruning; same-second runs collide).
  5. Writes atomically via `path.with_extension("tmp")` (`config.rs:431` — collision risk across concurrent writers or same-stem files).
  6. `merge_games_file` appends shipped packages absent from user's `games.toml`, leaving existing entries intact.
- **Note on v2→v3 default flips:** Existing v2.0.0 configs carrying `daemon_little_affinity = true` or `daemon_nice_10 = true` keep `true` after migration (new installs get `false`); existing configs missing `activation_tier` default to `monitor_only` (safe fresh activation).
- **Unsafe / confusing combinations:**
  - `operating_mode = adaptive` + `activation_tier = monitor_only` + `system_profile_mode = gaming` → blocked safely, yet Tune screen presents 3 overlapping off/watch controls.
  - `ipc_tcp_bind = "0.0.0.0:47621"` → exposes plaintext token-auth JSON IPC to LAN (no loopback enforcement!).
  - `allow_cgroup_uclamp = true` + `top_app_uclamp_cap = 0` → silently disables cgroup writes.
  - `enable_anti_bounce_hold = true` + `placement_hold_ms` out of bounds → silently clamped only via setter (TOML loads raw value directly into `state_machine` if bypassed).
  - `tier1_patterns = [""]` → matches every non-noise thread.
  - `enable_hwui_renderer_override = true` + `hwui_renderer = "default"` → if ever wired, `"__UNSET__"` fails restoration with `ErrorSafeMode`.
