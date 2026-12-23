# GARNET FAS — Configuration Master Reference (v3.2.0)

> **HISTORICAL DOCUMENT — Original version: `v3.2.0` (2026-12-20).** Preserved for engineering traceability only. Do **not** use this document as current setup or configuration instructions (`v4.0.0+` is 100% standalone, removed `[azenith]` and `enable_profile_notifications`, and uses `config_schema_version = 5`). See [docs/README.md](README.md) for current guides.

> Source basis: `engine/src/config.rs`, `config/garnet-fas.toml`, `config/games.toml`, `engine/src/ipc/server.rs`, `android/.../FasModels.kt` (**v3.2.0**).
> **Schema Additions (`v3.2.0`, `#[serde(default)]` backward-compatible):** `macro_orch.walt_presets` (`gaming`, `balanced`, `eco` — allowlisted keys `up_rate_limit_us`, `down_rate_limit_us`, `hispeed_load`, `hispeed_freq`, `pl`) and `macro_orch.ufs_read_ahead_kb` (default `512`, clamped `128..=2048`).
> **Validation Note:** `config.rs` (`load_config`/`load_games`) still performs **no** range validation or clamping on disk load. In **v3.1.0**, IPC mutation handlers (`ipc/server.rs:764-781, 810-846, 967-986`) **do** validate bounds & finiteness (see §3).

---

## 1. `garnet-fas.toml` (`FasConfig`, `engine/src/config.rs`)

### `[general]` (`GeneralConfig`, `config.rs:301-318`)
| Field | Type | Default | Runtime / IPC Range | Consumer | Status |
|---|---|---|---|---|---|
| `operating_mode` | `OperatingMode` | `"monitoring_only"` | `disabled\|monitoring_only\|adaptive` | `main.rs`, `arbiter.rs` | Live |
| `profile` | `FasProfile` | `"gaming"` | `balanced\|gaming\|competitive\|custom` | `main.rs`, `ipc/server.rs` | Live |
| `log_level` | `String` | `"info"` | Unchecked | **None** (`logger.rs` ignores) | **Unused** |
| `poll_interval_ms` | `u64` | `750` | Runtime `clamp(100, 2000)` | `main.rs` | Live |
| `ipc_socket_path` | `String` | `"/data/adb/garnet-fas/run/fas.sock"` | Path | `ipc/server.rs` (`SO_PEERCRED`) | Live |
| `ipc_tcp_bind` | `String` | `"127.0.0.1:47621"` | **Loopback-only (`is_loopback_bind`, v3.1.0)** | `ipc/server.rs:30-34, 391-400` | Live |
| `ipc_token_path` | `String` | `"/data/adb/garnet-fas/run/ipc.token"` | Path | `main.rs`, `ipc/server.rs` (256-bit `/dev/urandom`) | Live |
| `diagnostics_dir` | `String` | `"/data/adb/garnet-fas/diagnostics"` | Path | `main.rs`, `recorder.rs`, `ipc/server.rs` | Live |
| `record_sessions` | `bool` | `true` | `bool` | `main.rs` | Live |
| `daemon_little_affinity` | `bool` | `false` | `bool` | `main.rs`, `core_ctl.rs` | Startup only |
| `daemon_nice_10` | `bool` | `false` | `bool` | `main.rs` | Startup only |
| `control_mode` | `ControlLawMode` | `"adpf_pid"` | `adpf_pid\|discrete_tiers` | `state_machine.rs` | Live |
| `activation_tier` | `ActivationTier` | `"monitor_only"` | `monitor_only\|controlled\|autonomous` | `profile_fsm.rs`, `main.rs` | Live (v3.1.0: no `Disabled→Adaptive` flip) |
| `system_profile_mode` | `SystemProfileMode` | `"auto"` | `auto\|gaming\|balanced\|eco\|disabled` | `profile_fsm.rs` | Live |
| `disable_all_tweaks` | `bool` | `false` | `bool` | `profile_fsm.rs`, `main.rs` | Live |
| `enable_profile_notifications` | `bool` | `false` | `bool` | **None** | **Unused / Doc-only** |

### `[observer]`, `[azenith]`, `[thermal]`, `[hardware]`, `[threads]`, `[profiles.*]`
| Section.Field | Default | v3.1.2 Notes / Live Consumer |
|---|---|---|
| `observer.use_surfaceflinger` | `true` | Live (truth anchor relaxed to `4500 ms` when eBPF healthy in v3.1.1) |
| `observer.use_ebpf_uprobe` | `true` | Live (v3.1.2 single-FD, `producer_ptr` lock, `1.0 ms` dedup, `ebpf_window`) |
| `observer.frame_window_size` | `120` | Live (`.max(64)` for SF ring & `ebpf_window`) |
| `observer.idle_gap_threshold_ms` | `250.0` | Live (ignored by TimeStats) |
| `observer.missed_deadline_tolerance_pct` | `12.0` | Live |
| `azenith.enabled` | `true` | Live |
| `azenith.config_dir` | `"/data/adb/.config/AZenith"` | Live (**fixed in v3.1.0**: `detector.rs:250-274` now honors it!) |
| `azenith.respect_azenith_profile` | `true` | Live |
| `azenith.respect_thermalcore` | `true` | Forced `true` in `merge_config_file` & `SetAzenithRespect` (omitted from shipped TOML; unused in `controller`/`arbiter`) |
| `azenith.fallback_foreground_poll` | `true` | Live |
| `thermal.cpu_warn/gpu_warn/skin_warn/battery_warn` | `78.0 / 74.0 / 46.5 / 44.5` | Live (°C) |
| `thermal.cpu_critical/gpu_critical` | `86.0 / 82.0` | **Unused** in `monitor.rs` & `classifier.rs` |
| `thermal.recovery_hysteresis_c` / `taper_margin_c` / `thermal_lookahead_s` | `3.0 / 3.5 / 4.0` | Live (`taper_margin_c >= 0.5`, `lookahead` `0..=15`) |
| `hardware.allow_task_uclamp` / `allow_core_ctl_min_cpus` | `true / true` | Live |
| `hardware.allow_cgroup_uclamp` / `allow_gpu_min_freq` | `false / false` | Live opt-in (KGSL requires `Standalone`) |
| `hardware.single_core_saturation_pct` / `top_app_uclamp_cap` | `88.0 / 0` | Live |
| `hardware.enable_anti_bounce_hold` / `placement_hold_ms` | `true / 8000` | Live (`1000..=30_000`) |
| `threads.tier{1,2,3}_weight` | `1.00 / 0.75 / 0.40` | Live (`.clamp(0.1, 1.0)`) |
| `threads.tier{1,2,3}_patterns` | `["UnityMain","RenderThread"]` / `["UnityGfxDeviceW"]` / `["Job.Worker"]` | Live (v3.1.0 ignores blank patterns!) |
| `threads.enable_experimental_engines` / `auto_discover_hot_tids` | `false / true` | Live |
| `profiles.balanced` | `120 fps, 3/6 win, 1200 ms, u=384, big=3, gpu=500 MHz, s=0.45` | Live |
| `profiles.gaming` / `custom` | `120 fps, 2/5 win, 750 ms, u=640, big=4, gpu=650 MHz, s=0.70` | Live |
| `profiles.competitive` | `120 fps, 2/8 win, 500 ms, u=768, big=4, gpu=734 MHz, s=0.88` | Live |

### `[macro_orch]` (`MacroConfig`) — **Live Opt-In in `v3.2.0` (Strict Standalone Gate)**
`enable_walt_tuning=false`, `enable_ufs_tuning=false`, `enable_game_preload=false`, `enable_thread_priority=false`, `enable_bg_contention_mgmt=false`, `enable_hwui_renderer_override=false`, `hwui_renderer="default"`, `enable_saturation_override=false` (locked), `saturation_multiplier=1.0` (locked), `charge_hold_enabled=false` (hard-locked by IPC).

---

## 2. `games.toml` (`GamesConfig` / `GameProfileEntry`)
Shipped entry: `com.mobile.legends` (`monitoring_only=true`, `target_fps=120`, `profile="gaming"`, `renderer_hint="skiavkthreaded"`, `critical_threads=["UnityMain","UnityGfxDeviceW","RenderThread","Job.Worker"]`).
- **Live:** `package`, `display_name`, `enabled`, `target_fps`, `profile`, `monitoring_only`, `critical_threads` (checked *before* Tier 2/3 in v3.1.0!), `lite_mode` (`false`).
- **Live in `v3.2.0` (Standalone + probe-gated):** `gl_driver`, `dnd_during_game`, `display_refresh_override_hz`, `gamemanager_downscale`.
- **Metadata / unused:** `renderer_hint`, `last_benchmark_avg_fps`, `last_benchmark_1pct_low`.

---

## 3. IPC Input Validation (Added in v3.1.0, `engine/src/ipc/server.rs`)
- **`UpdateProfileTuning` (`764-781`):** `target_fps` `30..=240`, `sensitivity` finite `0.05..=1.0`, `max_uclamp_min <= 1024`, `max_big_min_cpus <= 4`, `cooldown_ms <= 60_000`.
- **`UpsertGame` (`810-846`):** `validate_package_name` (`69-83`: length `1..=128`, ASCII `[a-zA-Z0-9._:]`, rejects `-`, `,`, `/`, `..`), `target_fps` `30..=240`, `gamemanager_downscale` finite `0.3..=1.0`, `display_refresh_override_hz` `30..=240`. *(Note: `games.len()` still uncapped.)*
- **`SetMacroConfig` (`967-986`):** `saturation_multiplier` finite `0.5..=2.0`, forces `charge_hold_enabled = false`.
- **Atomic writes (`config.rs:426-459`):** v3.1.0 switched from fixed `.tmp` to unique `{filename}.tmp.{pid}.{nanos}` (note: `.tmp` not unlinked on write error).
- **Android UI labels vs docs:** UI shows `"Off"` / `"Watch Only"` / `"Smart Boost"` and `"Watch Only"` / `"Manual"` / `"Automatic"` (docs still mix `"Adaptive"` / `"Monitor Only"`).
