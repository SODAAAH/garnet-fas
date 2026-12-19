# Known Limitations & Honest Parity Notes — Garnet FAS v3.1.2

1. **Device Validation Status:** Core daemon, single-FD `cpus=[0]` eBPF uprobe, dominant `BufferQueueProducer*` locking, IPC, thermal, and reboot/supervisor paths are live-verified on POCO X6 5G (`garnet`, Linux `5.10.272-gki`) in `v3.1.2` (`avg_fps` `116.4–119.9` at `120 Hz`, `sample_count=119`, `fast_sample_count=28`, `daemon_cpu_pct` `4.79–9.14%`, `ebpf_fallback_reason=null`, `sensor_confidence=measured`, `stale_sensor_count=0`). Long-duration multi-hour thermal soaks on `v3.1.2` are still welcome.
2. **Unwired `v3.2.0` Macro/Per-App Controls:** `macro_orch/` actuation helpers (WALT, UFS, BG contention, preload, thread priority, global HWUI, per-app ANGLE/DND/refresh/GameManager downscale) are library-only in `v3.1.2` and honestly disabled/badged **Pending v3.2 Runtime Wiring** in the Android Manager UI.
3. **Thermal Stage 2 & Lite Mode Max-Freq Cap Excluded:** Zero writes to `cpufreq/policy*/scaling_max_freq` exist anywhere in `v3.1.2` due to unfixable TOCTOU races against concurrent vendor thermal clamps (`stage2_supported = false`; Lite Mode max-freq cap classified `Unsupported — Shared Thermal Control Node`).
4. **Smart Charge Guard Locked:** Read-only node classification only (`charge_control_limit` = µA current limit, NOT bypass; `input_suspend` never auto-tested). Locked until physical-device validated.
5. **Display Saturation Override Locked:** Fails closed until BOTH `persist.sys.sf.color_saturation` and runtime SurfaceFlinger transaction `1022` read-back are verified.
6. **Whole-Device Wattage Disclaimer:** Battery `V × I` measures whole-device discharge, **not** isolated SM7435 package wattage.
7. **Global Launch-Time HWUI Override:** `debug.hwui.renderer` is a global property for newly launched eligible HWUI processes—not per-app isolated.
8. **Quick Settings Tile:** Standard non-active `TileService` (Android manages lifecycle; cycles `SystemProfileMode` without promoting `ActivationTier`).
9. **Release APK Signing:** `android/app/build.gradle.kts` currently signs release builds with the default debug keystore (`H-11`); a dedicated release signing keystore is planned before wider public distribution.
10. **Historical Benchmarks Unchanged:** `BENCHMARKS.md` retains `v1.0.0` empirical data untouched.
