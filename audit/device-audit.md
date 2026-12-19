# Device Audit Summary — POCO X6 5G (`garnet`)

**Audit Date:** 2026-12-12  
**Audit Mode:** Read-only via Wireless ADB (`adb -s <REDACTED>`)  
**Status:** Complete (all hardware, kernel, graphics, and AZenith interfaces inspected without modifying device state)

## 1. Device Identity & OS

| Property | Measured Value | Classification |
|---|---|---|
| Model | `23122PCD1G` (POCO X6 5G) | VERIFIED |
| Device / Board / Platform | `garnet` / `parrot` / `parrot` (`qcom`) | VERIFIED |
| SoC | Qualcomm Snapdragon 7s Gen 2 (`parrot`) | VERIFIED |
| GPU | `Adreno710v1` (`kgsl-3d0`) | VERIFIED |
| CPU Topology | 4x Cortex-A55 (`0xd05`) + 4x Cortex-A78 (`0xd41`) | VERIFIED |
| RAM | `7,478,076 kB` (~7.48 GB usable; 8 GB physical) | VERIFIED |
| Android Version / SDK | Android 16 (API 36) | VERIFIED |
| ROM | LunarisAOSP `3.13` (`ro.lunaris.version=16.0`) | VERIFIED |
| Build Fingerprint | `[REDACTED]` (Pixel/Canary spoofed user release-keys) | VERIFIED |
| Kernel | `Linux 5.10.272-gki-gdac2fc1bc2d1 #2 SMP PREEMPT aarch64` | VERIFIED |
| SELinux | `Enforcing` | VERIFIED |
| Root Environment | KernelSU Next (`u:r:ksu:s0`), ReZygisk, `susfs4ksu` | VERIFIED |

## 2. Primary Target Game

| Property | Measured Value | Classification |
|---|---|---|
| Package | `com.mobile.legends` | VERIFIED |
| Version | `2.2.25.12357` (`versionCode=211812357`) | VERIFIED |
| Primary ABI | `arm64-v8a` | VERIFIED |
| AZenith Configured Renderer | `skiavkthreaded` | VERIFIED |

## 3. Key Architectural Implications

1. **No Kernel BTF (`CONFIG_DEBUG_INFO_BTF` unset):** `/sys/kernel/btf/` does not exist. Any eBPF program must be non-CO-RE (no `vmlinux.h` kernel struct field relocations), relying only on stable BPF helpers (`bpf_ktime_get_ns`, `bpf_get_current_pid_tgid`, `bpf_ringbuf_output`) and `perf_event_open` uprobe attachment. Runtime eBPF attachment remains `NOT TESTED` until Phase 5 authorization.
2. **AZenith 5.3 Coexistence:** AZenith runs an event-driven Rust daemon (`sys.azenith-service --run`) plus Java monitor (`sys.azenith-appmonitoring`). It sets CPU governors (`walt`), `scaling_min_freq`/`scaling_max_freq`, and KGSL devfreq *on profile transitions*, while leaving **Uclamp** (`/dev/cpuctl/top-app/cpu.uclamp.*` and per-task `sched_setattr`) and **`cpu4/core_ctl/min_cpus`** untouched.
3. **Lineage PowerHAL (`libperfmgr`):** `/vendor/etc/powerhint.json` drives `INTERACTION` touch boosts via `/sys/kernel/msm_performance/parameters/cpu_min_freq` (`0:1958400 ... 4:1497600`) and `/proc/sys/walt/sched_boost`.
4. **Verified Frame Timing Sources:** `dumpsys SurfaceFlinger --latency <layer>` provides actual presentation and frame-ready timestamps (`8,333,333 ns` VSync period at 120 Hz) in ~65 ms per poll, while `perfetto` (`android.surfaceflinger.frametimeline`) is available for offline benchmark verification.
