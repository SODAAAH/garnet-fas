# Technology Stack Decisions — Garnet FAS

| Layer | Choice | Justification |
|---|---|---|
| Core Daemon | **Rust (stable 1.x, `aarch64-linux-android`)** | Memory-safe, single static-ish binary (~1–2 MB stripped), sub-5ms RSS footprint, no GC pauses during 120 FPS gameplay, zero Nightly requirement. |
| eBPF Probe | **C (`clang -target bpf`, non-CO-RE) + raw Linux `bpf()` / `perf_event_open` loader** | Kernel `5.10.272` lacks `CONFIG_DEBUG_INFO_BTF`; non-CO-RE C compiled via NDK Clang avoids Nightly `bpf-linker` and `vmlinux.h` dependencies. |
| Frame Observer | **Hybrid: `SurfaceFlinger --latency` (Primary) + Optional eBPF Uprobe + Perfetto Benchmark Harness** | Guarantees real presentation & missed-deadline metrics on Android 16 today while keeping low-overhead uprobe extensibility. |
| CPU/GPU Actuation | **Per-task `sched_setattr` Uclamp + `top-app` cgroup Uclamp + `cpu4/core_ctl/min_cpus` + Coordinated KGSL `min_freq`** | Zero writer conflict with AZenith (`scaling_governor`/`max_freq`) and PowerHAL (`msm_performance`). Full snapshot & restore on every change. |
| IPC | **Local Unix Domain Socket (`/dev/socket/garnet_fas.sock` / `/data/adb/garnet-fas/run/fas.sock`) with typed JSON-Lines + SO_PEERCRED / token check** | Simple, fast (<1ms), bounded ring-buffered telemetry, survives app close/relaunch without keeping the app alive. |
| Android Manager | **Kotlin + Jetpack Compose + Material 3 Custom Design System + Gradle Kotlin DSL** | Modern Android 16 (API 36) support, custom Canvas frame-time charting without bloated charting libraries, dark-first precision instrument UI. |
| App Icon | **Google Gemini Nano Banana 3 (native Antigravity image generator)** | Adaptive icon (`foreground` 1024x1024 transparent PNG + background XML/vector + mipmap fallbacks). |
| Deployment | **KernelSU Next systemless module** | Clean `post-fs-data.sh`, `service.sh`, `uninstall.sh`, bootloop guard, no partition modification, ReZygisk/SUSFS safe. |
