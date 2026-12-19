# Pre-Deployment Safety & Quality Review — Garnet FAS

**Date:** 2026-12-12  
**Device Target:** POCO X6 5G (`23122PCD1G`, `garnet`)  
**Device State:** Unmodified (read-only audit only)

## 1. Monitoring-Only Enforcement
- **Safe-by-Default Config:** `FasConfig::default()`, `config/garnet-fas.toml`, and `config/games.toml` default to `operating_mode = "monitoring_only"`, `monitoring_only = true`, and `allow_gpu_min_freq = false`.
- **Structural Write Gate (`HardwareArbiter::apply`):** Refuses to call `apply_task_uclamp`, `apply_cgroup_uclamp`, `apply_big_core_floor`, or `apply_gpu_min_freq` whenever `mode != OperatingMode::Adaptive`, `game_monitoring_only == true`, `!observer_healthy`, `game_pid.is_none()`, or `state` is `Idle | Observing | ThermalLimited | ErrorSafeMode`. If any override existed prior to switching into `MonitoringOnly`, `restore_all()` is immediately executed.

## 2. AZenith Compatibility
- **KGSL Single-Writer Guarantee:** Device inspection confirmed `sys.azenith-profilesettings` inspects `/sys/class/kgsl/kgsl-3d0/devfreq` and `powerhint.json` writes `/sys/class/kgsl/kgsl-3d0/devfreq/min_freq` during `SUSTAINED_PERFORMANCE`. Therefore `HardwareArbiter` **blocks** KGSL `devfreq/min_freq` writes whenever `az_state.running == true`, and `allow_gpu_min_freq` defaults to `false`.
- **Profile Transition & ThermalCore:** `HardwareArbiter` monitors `az_state.profile` and immediately calls `restore_all()` if AZenith changes profiles mid-session so snapshots never go stale. `ThermalLimited` overrides FPS targets when cooling devices or sensors reach thresholds.

## 3. Frame Detection
- **Layer Discovery:** `SurfaceFlingerObserver` prefers `SurfaceView[<pkg>/...]` over `ActivityRecord` / wrapper layers.
- **Presentation vs Submission:** `dumpsys SurfaceFlinger --latency <layer>` yields `(desiredPresentTime, actualPresentTime, frameReadyTime)` in nanoseconds. Pending frames (`actual == 0` or `>= i64::MAX`) and idle pauses (`> 250 ms`) are filtered out. Actual MLBB live tracking remains **NOT TESTED ON DEVICE** until Phase 5 monitoring-only deployment.

## 4. Recovery & Unsuccessful Observer Safety
- **POSIX Signal Handling:** `garnet-fasd` installs `SIGINT` and `SIGTERM` handlers setting `SIGNAL_SHUTDOWN`, triggering clean loop exit, session flush, `restore_all()`, and removal of `fas.sock` / `garnet-fasd.pid`.
- **SIGKILL Crash Recovery:** `SysfsHardwareBackend` persists pre-override originals to `/data/adb/garnet-fas/run/overrides_backup.json`; on startup `recover_from_crash_backup` restores any stale overrides before entering the control loop.
- **Observer Failure Decay:** `FasController` resets actuation when `frame.confidence == Unavailable` (`BottleneckClass::Unknown`), and `HardwareArbiter` enforces `observer_healthy` (`observer_error_streak < 2`).

## 5. Security
- **Zero-Root Android Manager:** Removed `su` completely from `IpcClient.kt`. `garnet-fasd` provisions the random per-boot handshake token (`gfas_...`) directly into `/data/data/com.garnet.fas.manager/files/ipc.token` (`chown(app_uid, app_gid)`, `chmod 0600`).
- **Component & Manifest Audit:** `android:allowBackup="false"`, `usesCleartextTraffic="false"`, only `MainActivity` (`MAIN`/`LAUNCHER`) is exported, and no arbitrary shell execution exists in the APK.

## 6. APK Optimization
- Removed `material-icons-extended` (~32 MB DEX bloat) in favor of 5 inline Compose `ImageVector`s.
- Enabled R8 (`isMinifyEnabled = true`, `isShrinkResources = true`) with explicit `kotlinx.serialization` keep rules.
- Moved adaptive foreground asset to `res/drawable-xxxhdpi/ic_launcher_foreground.png` (`432x432`), retaining the `1024x1024` master in `design/final-icon/`.
