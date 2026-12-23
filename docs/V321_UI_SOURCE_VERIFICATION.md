# GARNET FAS Manager v3.2.1 — Source Verification and Skill Audit

> **HISTORICAL DOCUMENT — Original version: Manager `v3.2.1` (2026-12-20).** Preserved as a historical verification record only. Do **not** use as current operating instructions (`v4.1.0` / `v4.2.0` use a 5-tab layout including History & Export). See [docs/README.md](README.md) for current guides.

## 1. Release Identity and Scope

- Product: GARNET FAS Manager
- Device target: POCO X6 5G (`garnet`, SM7435)
- Package: `com.garnet.fas.manager`
- Manager release: `3.2.1` (`versionCode = 321`)
- Engine binary preserved: `garnet-fasd` `3.2.0` (`module.prop` kept at `version=v3.2.0`, `versionCode=320`)
- ROM: Current ROM (device-side ROM verification was not performed in this release).
- Scope: Android Manager UI, state architecture, unit/Compose tests, offline build, and packaging. No Rust engine files, IPC protocol definitions, KernelSU scripts, or kernel/sysfs actuation paths were modified.

## 2. Skill Audit (Gate -1)

Skill root found: `.agents/skills/` (at workspace root and inside `garnet-fas/.agents/skills/`).

`SKILL.md` files read:
- `.agents/skills/ui-ux-pro-max/SKILL.md`
- `.agents/skills/design-system/SKILL.md`
- `.agents/skills/performance-optimization/SKILL.md`
- `.agents/skills/humanizer/SKILL.md`

Focused `ui-ux-pro-max` searches executed:
- `python .agents/skills/ui-ux-pro-max/scripts/search.py "stateflow lazycolumn semantics preview" --stack jetpack-compose -n 6`
- `python .agents/skills/ui-ux-pro-max/scripts/search.py "mobile dashboard hierarchy status" --domain ux -n 4`
- `python .agents/skills/ui-ux-pro-max/scripts/search.py "touch target modal bottom sheet" --domain ux -n 4`
- `python .agents/skills/ui-ux-pro-max/scripts/search.py "loading offline contrast overflow" --domain ux -n 4`

Applied guidance:
- Immutable Compose UI state, unidirectional data flow, `StateFlow` exposed via `asStateFlow()`, `collectAsStateWithLifecycle`, stable `LazyColumn` keys, `Modifier.semantics`, `testTag`, `48dp` minimum touch targets, `Modifier.offset { ... }` lambda overload, multiple state previews.
- Three-layer Kotlin token architecture (`GarnetPrimitives` -> `GarnetColors` -> `GarnetSpacing` / `GarnetRadii` / `GarnetStroke`) in `GarnetTheme.kt`.
- Transferable measurement-first performance principle (no game-engine code or workflows applied).
- Plain, direct UI copy without promotional phrasing.

Excluded or unavailable:
- `anti-ai-slop`, `compose-preview`, `frontend-design`, `web-design-guidelines`: not present in the skill archive.
- `ui-styling` (Tailwind/shadcn), web CSS token scripts, and game-engine skills (`godot-*`, `game-*`): excluded as not applicable to native Jetpack Compose.
- Compose preview rendering / screenshot inspection: no preview renderer or emulator attached; previews compile and Robolectric Compose UI tests run headless. Visual inspection status is **Pending device/emulator inspection**.

## 3. Repository, IPC, and Two-Axis Contract (Gate 0)

Verified in `engine/src/ipc/protocol.rs`, `engine/src/ipc/server.rs`, `engine/src/controller/profile_fsm.rs`, `engine/src/config.rs`, and `engine/src/main.rs`.

Existing IPC commands preserved (no changes):
- `get_snapshot`, `get_config`, `get_games`, `get_logs`, `get_sessions`, `get_session_scorecards`, `get_hardware_report`
- `set_operating_mode`, `set_profile`, `update_profile_tuning`, `set_control_mode`, `set_ebpf_enabled`
- `set_activation_tier`, `set_system_profile_mode`, `set_disable_all_tweaks`, `set_macro_config`
- `upsert_game`, `export_diagnostic_report`, `safe_disable`

Two-axis control contract:
- Axis 1 (`Boost mode`): maps to `OperatingMode` (`disabled`, `monitoring_only`, `adaptive`) and `ActivationTier` (`monitor_only`, `controlled`, `autonomous`).
  - **Smart Boost**: promotes `monitor_only` to `autonomous` when needed (preserves `controlled` if already manual), then sets `OperatingMode.ADAPTIVE`.
  - **Monitor Only**: sets `ActivationTier.MONITOR_ONLY` and `OperatingMode.MONITORING_ONLY`.
  - **Off**: sets `OperatingMode.DISABLED`.
- Axis 2 (`Performance profile`): five choices (`Adaptive (Recommended)`, `Battery Saver`, `Balanced`, `Gaming`, `Competitive`).
  - **Adaptive (Recommended)**: sets `SystemProfileMode.AUTO`; sets `ActivationTier.AUTONOMOUS` only when Boost mode is already active (`OperatingMode.ADAPTIVE` and tier != `MONITOR_ONLY`). Never silently enables actuation from Monitor Only or Off.
  - **Battery Saver / Balanced / Gaming / Competitive**: updates `SystemProfileMode` (`eco`/`balanced`/`gaming`/`gaming`) and `FasProfile` (`balanced`/`balanced`/`gaming`/`competitive`). Never mutates `ActivationTier` or `OperatingMode`, preserving `Manual (Fixed)` / `controlled`.
- **Pause all tweaks** (`disable_all_tweaks`) remains separate from Boost mode.
- **Match Global** per-game fallback: hidden and deferred to v3.3.0 because `GameProfileEntry.profile` in `engine/src/config.rs` is a non-optional `FasProfile` enum with no inherit/global variant.

Note on concurrency: the daemon IPC protocol does not expose a server-side revision token or atomic multi-command transaction. `FasStateController` performs sequential IPC calls, reports partial failures honestly via `MutationResult.PartialFailure`, and uses `mutationEpoch` + `activeMutations` to reject stale poll responses.

## 4. Ten-Control Audit

| # | Control | UI Location | Kotlin / Config Field | IPC Command | Rust Consumer | Journaled / Restore | Applies | Status |
|---|---|---|---|---|---|---|---|---|
| 1 | `boost_style` | Tune -> Advanced settings | `GeneralConfig.control_mode` | `set_control_mode` | `main.rs` -> `controller.set_control_mode` | Config atomic save | Immediate | Live |
| 2 | WALT scheduling control | Tune -> Advanced settings | `MacroConfig.enable_walt_tuning` | `set_macro_config` | `macro_orch/orchestrator.rs:299` | Yes (`JournalManager`) | Immediate (released on thermal limit/exit) | Live (capability-gated) |
| 3 | UFS read-ahead tuning / game-file preload | Tune -> Advanced settings | `MacroConfig.enable_ufs_tuning` / `enable_game_preload` | `set_macro_config` | `macro_orch/orchestrator.rs:362`, `:422` | UFS journaled; preload advisory only | UFS during Gaming; preload once per launch | Live (UFS) / Partial (preload advisory) |
| 4 | Background cgroup management | Tune -> Advanced settings | `MacroConfig.enable_bg_contention_mgmt` | `set_macro_config` | `macro_orch/orchestrator.rs:397` | Yes (`JournalManager`) | Immediate during Gaming | Live (capability-gated) |
| 5 | Tier 1 game-thread priority | Tune -> Advanced settings | `MacroConfig.enable_thread_priority` | `set_macro_config` | `macro_orch/orchestrator.rs:443` | Yes (`start_ticks` restore) | Active game, non-thermal-limited | Live |
| 6 | Light Boost | Games -> Details -> Display & Graphics | `GameProfileEntry.lite_mode` | `upsert_game` | `main.rs:1067` -> `controller.set_lite_mode` | In-controller scheduling floor only | Next evaluation tick | Partial (max CPU freq cap unsupported) |
| 7 | Do Not Disturb | Games -> Details -> Display & Graphics | `GameProfileEntry.dnd_during_game` | `upsert_game` | `macro_orch/orchestrator.rs:515` | Yes (`global:zen_mode`, only if `0`) | Active Gaming session; restored on focus loss | Live |
| 8 | HWUI graphics renderer | Tune -> Advanced settings | `MacroConfig.hwui_renderer` / `enable_hwui_renderer_override` | `set_macro_config` | `macro_orch/orchestrator.rs:471` | Yes (`JournalManager`, requires `resetprop`) | Next app launch | Live (capability-gated) |
| 9 | GameManager downscale / render resolution | Games -> Details -> Display & Graphics | `GameProfileEntry.gamemanager_downscale` | `upsert_game` | `macro_orch/orchestrator.rs:571` | Yes (lossless `list-modes`/`list-configs`) | Next game launch | Live (capability-gated) |
| 10 | Screen Refresh Override | Games -> Details -> Display & Graphics | `GameProfileEntry.display_refresh_override_hz` | `upsert_game` | `macro_orch/orchestrator.rs:532` | Yes (`paired:display_refresh_rate`) | Active game; restored on focus loss | Live |

Removed from Tune and retained read-only under `System -> Hardware Capabilities`:
- **Screen Color Boost** (`enable_saturation_override`): Locked by server (`ipc/server.rs:979`).
- **Bypass Charging Guard** (`charge_hold_enabled`): Locked by server (`ipc/server.rs:978`).

## 5. Metric Truthfulness and Contrast Verification

- Primary Monitor hero FPS is labeled **Average FPS** (backed by `frame.avg_fps`). **Current FPS (last 6 frames)** (`frame.current_fps`) is displayed separately only when sourced from `EBPF_QUEUE_BUFFER_SUBMISSION`.
- **Battery Power** (`thermal.battery_watts`) is labeled as Battery Power, displays `--` when `battery_current_ua` or `battery_voltage_uv` is null, and preserves valid `0.0 W`.
- Missing/unavailable metrics display `--`, never `0`.
- Thermal stage UI uses a symmetric `2500 ms` debouncer for `NOMINAL` <-> `PREDICTIVE_SOFT_TAPER`; `HARD_THERMAL_LIMITED` is never delayed.
- WCAG contrast check adjusted text-role tokens without changing background surfaces:
  - `DarkTextMuted`: `#838E9F` (5.03–5.87:1 across dark surfaces)
  - `DarkGarnetText`: `#F26876` (5.54–6.50:1 across dark surfaces/accentMuted)
  - `LightTextMuted`: `#5C6678` (4.89–5.79:1 across light surfaces)
  - `LightStableText`: `#156644` (5.88–6.96:1 across light surfaces/stableBg)
  - `LightWarningText`: `#8A4E06` (5.59–6.62:1 across light surfaces/warnBg)

## 6. UI State Architecture

Separated into:
- `LiveTelemetryState` (read-only daemon snapshots, freshness timestamp, debounced thermal stage, independent `isPaused`).
- `PersistedConfigState` (last confirmed `FasConfig`, `games`, local confirmation counter).
- `EditDraftState` (`tuneDraft`, `gameDraft` with dirty tracking that survives telemetry refreshes).
- `MutationState` (`activeEpoch`, `inFlightCount`, `MutationResult` including `PartialFailure`).

Single foreground-only polling owner in `FasViewModel.onForegroundChanged`. Installed app metadata and icons load once off the main thread (`Dispatchers.IO`) and are cached in memory.

## 7. Tests, Build, and Release Verification

Command executed:
```powershell
.\gradlew.bat --offline --no-daemon :app:testDebugUnitTest :app:lint :app:assembleRelease
```

Results:
- `com.garnet.fas.manager.FasStateArchitectureTest`: 9 tests, 0 failures, 0 errors
- `com.garnet.fas.manager.GarnetManagerUiTest` (Robolectric SDK 34 + Compose UI test): 6 tests, 0 failures, 0 errors
- `:app:lint`: passed (0 errors; pre-existing `QueryAllPackagesPermission` suppressed in `AndroidManifest.xml` with rationale for sideloaded root game discovery)
- `:app:assembleRelease`: passed (`BUILD SUCCESSFUL`)

Artifacts:
- APK: `releases/GarnetFAS-Manager-v3.2.1.apk` (2,599,543 bytes)
  - `package`: `com.garnet.fas.manager`, `versionCode=321`, `versionName=3.2.1`
  - APK SHA-256: `AC9D656CAA4D068371DF3D45AE70C7A325514712DF285CD06D9FD43674658D33`
  - Signature: `apksigner verify` passed (APK Signature Scheme v2, Android Debug signing config matching repository `build.gradle.kts`, cert SHA-256 `65ee01373bf3ac57b477a2c0631a2ffb9bc30dfbe3faa54635c0856d93927955`)
- KernelSU ZIP: `releases/GarnetFAS-KernelSU-v3.2.1.zip` (2,208,276 bytes; contains Manager APK v3.2.1 and unchanged Engine v3.2.0 `module.prop` + `garnet-fasd`)
- Source ZIP: `releases/GarnetFAS-Source.zip`

Engine binary integrity (`engine/target/aarch64-linux-android/release/garnet-fasd`, 1,605,912 bytes):
- Before packaging SHA-256: `C7B820007CC3E296919CF3FB31CB6F140F288C8FEF8B8497514059F38C806668`
- Inside release ZIP SHA-256: `C7B820007CC3E296919CF3FB31CB6F140F288C8FEF8B8497514059F38C806668`

Visual inspection status: **Pending device/emulator inspection** (no emulator or preview renderer attached).
Physical device status: No APK install, module flash, ADB setting change, or root command was executed on a physical device.
