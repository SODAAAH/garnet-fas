# Compatibility & Capability Matrix — Garnet FAS on POCO X6 5G

| Subsystem / Interface | Status | Owner | Garnet FAS Action |
|---|---|---|---|
| Device Identification (`garnet` / `23122PCD1G`) | VERIFIED | System | Read-only verification on startup |
| KernelSU Next (`u:r:ksu:s0`, ReZygisk, `susfs4ksu`) | VERIFIED | KernelSU Next | Coexist cleanly; non-intrusive systemless module |
| AZenith 5.3 Telemetry (`API/*`, `app_status`, `azenithApplist.json`) | VERIFIED | AZenith | Read-only consumption (profile, mode, active game, refresh rate) |
| CPUFreq (`policy0` A55, `policy4` A78, `walt`) | VERIFIED | AZenith + PowerHAL | **Do not fight** `scaling_governor` / `scaling_max_freq`; read telemetry only |
| Per-task Uclamp (`sched_setattr` `uclamp_min`/`uclamp_max`) | VERIFIED (Kernel `CONFIG_UCLAMP_TASK=y`) | **Garnet FAS** | Primary CPU scheduling control on active game render/main threads |
| Top-App Cgroup Uclamp (`/dev/cpuctl/top-app/cpu.uclamp.*`) | VERIFIED | **Garnet FAS** | Secondary cgroup latency hint (`latency_sensitive`, bounded `uclamp.min`) with full restore |
| Big Cluster `core_ctl` (`/sys/devices/system/cpu/cpu4/core_ctl/min_cpus`) | VERIFIED | **Garnet FAS** (game foreground only) | Adaptive 2 -> 3 -> 4 core floor on sustained CPU-bound misses; restore `2` on exit |
| Adreno 710 KGSL (`gpubusy`, `cur_freq`, `thermal_pwrlevel`) | VERIFIED | System / PowerHAL / AZenith | Telemetry read always; optional coordinated `devfreq/min_freq` boost only when GPU-bound & uncapped (`thermal_pwrlevel==0`) |
| Thermal Zones & Cooling Devices (`qti`, `mi_thermald`, ThermalCore) | VERIFIED | Vendor + AZenith | **Read-only**; trigger `THERMAL_LIMITED` state & release all FAS boosts on throttling |
| SurfaceFlinger `--latency <layer>` | VERIFIED | SurfaceFlinger | Primary live frame presentation & deadline-miss observer |
| Perfetto `android.surfaceflinger.frametimeline` | VERIFIED | SurfaceFlinger / Perfetto | Controlled benchmark & diagnostic trace capture |
| eBPF Uprobe (`libgui.so` `queueBuffer`) | PARTIALLY VERIFIED (`BTF` unset; `UPROBES=y`) | **Garnet FAS** (optional) | Runtime attachment `NOT TESTED`; enable only after Phase 5 verification |
