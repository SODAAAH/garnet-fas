# GARNET FAS — Hardware, Kernel & Android Interface Reference (v3.2.0)

> **HISTORICAL DOCUMENT — Original version: `v3.2.0` (2026-12-20).** Preserved for technical review and hardware traceability only. Do **not** use as current operating instructions for `v4.1.0` / `v4.2.0`. See [docs/README.md](README.md) for current guides.

> Every sysfs path, procfs file, cgroup node, Android property, syscall, CLI command, and runtime path accessed by `garnet-fas` **v3.2.0**. Standalone `macro_orch/` controls are live opt-in via `MacroOrchestrator` + `JournalManager` under the strict `Standalone` gate.

---

## 1. CPU, Topology, CPUFreq, WALT, `core_ctl` & Scheduling Syscalls

| Path / Syscall | R/W | File | Notes / v3.1.2 Changes |
|---|---|---|---|
| `/sys/devices/system/cpu/cpu{0..15}/{online,cpu_capacity}` | R | `core_ctl.rs` | Cached at startup; skips offline CPUs |
| `/sys/devices/system/cpu/cpufreq/policy*/{related_cpus,scaling_governor,scaling_available_frequencies,cpuinfo_max_freq}` | R | `core_ctl.rs`, `thermal/monitor.rs` | Re-probed `5 s` early / `30 s` steady; lexicographic sort bug |
| `/sys/devices/system/cpu/cpufreq/policy*/scaling_{cur,min,max}_freq` | **R ONLY** | `core_ctl.rs:420,432`, `monitor.rs:559-564` | **Zero writes in `engine/src/`** |
| `/sys/devices/system/cpu/cpufreq/policy*/walt/*` | **R/W (opt-in `false`, allowlisted)** | `core_ctl.rs`, `macro_orch/walt_io.rs`, `orchestrator.rs` | Only `up_rate_limit_us`, `down_rate_limit_us`, `hispeed_load`, `hispeed_freq`, `pl`; `ENOENT -> ExternalOverride` |
| `/sys/devices/system/cpu/cpu{big}/core_ctl/{min_cpus,active_cpus}` | **R/W (`min_cpus` `2..=4`)** | `core_ctl.rs:407, 555`, `arbiter.rs` | `SysfsSnapshotGuard` (fallback `cpu4`) |
| `sched_getattr` (`275`) / `sched_setattr` (`274`) | **R/W** | `cpu/uclamp.rs:628-738` | **`cfg(target_arch="aarch64")` guarded (v3.1.0!)**, 56 B `SchedAttr`, `0x38`, RT (`FIFO`/`RR`) excluded, `15 s` `EPERM` backoff, `ENOSYS` off aarch64 |
| `sched_setaffinity` (`122`) | W (self) | `core_ctl.rs:597-627` | **`cfg(target_arch="aarch64")` guarded (v3.1.0!)** |
| `setpriority(PRIO_PROCESS, 0, 10)` | W (self) | `main.rs` | Opt-in (`false` default) |

## 2. GPU (KGSL Adreno 710) & Thermal / Power Supply / Backlight

| Path | R/W | File | Notes / v3.1.2 Changes |
|---|---|---|---|
| `/sys/class/kgsl/kgsl-3d0/devfreq/available_frequencies` | R | `gpu/kgsl.rs:10-55` | Sorted/dedup Hz; no fallback OPP table |
| `/sys/class/kgsl/kgsl-3d0/devfreq/min_freq` | **R/W (opt-in `false`)** | `gpu/kgsl.rs:105-125`, `arbiter.rs:579-591` | Strict `Standalone` gate (v3.1.0). `pwrlevel>0` restore in `kgsl.rs:112-115` bypassed by `arbiter.rs:582` |
| `/sys/class/kgsl/kgsl-3d0/{gpu_busy_percentage,gpubusy,gpu_model,thermal_pwrlevel}`, `devfreq/{cur_freq,max_freq,governor}` | **R ONLY** | `gpu/kgsl.rs:60-101` | `NaN` filtered (v3.1.0) |
| `/sys/class/thermal/thermal_zone*/{type,mode,temp}`, `cooling_device*/{type,cur_state}` | **R ONLY** | `thermal/monitor.rs` | `120 s` + swing stale rule (v3.1.0); single unreadable zone drops to `Estimated` |
| `/sys/class/power_supply/battery/{temp,capacity,status,current_now,voltage_now}`, `/sys/class/power_supply/usb/online` | **R ONLY** | `thermal/monitor.rs` | Sticky `current_is_ua` (`>20_000`); `"Charging"` + positive `current_now` drain still returns `0.0 W` |
| `/sys/class/power_supply/battery/{night_charging,charge_control_limit,battery_charging_enabled,input_suspend}` | `.exists()` ONLY | `macro_orch/charge_guard.rs` | Hard-locked |
| `/sys/class/backlight/panel0-backlight/brightness`, `/sys/class/leds/lcd-backlight/brightness` | R | `detector.rs` | Re-query hint only |

## 3. Cgroups, UFS, Procfs, eBPF & IPC

| Path / Syscall | R/W | File | Notes / v3.1.2 Changes |
|---|---|---|---|
| `/proc/self/mountinfo` | R | `detector.rs:14-58` | **`v1_root`/`v2_root` split (v3.1.0)** |
| `/dev/cpuset/top-app/{cpus,cgroup.procs,tasks}` (+ discovered mounts) | R | `detector.rs`, `uclamp.rs`, `core_ctl.rs` | Cluster filter & game PIDs |
| `/dev/cpuctl/top-app/cpu.uclamp.{min,latency_sensitive}` | **R/W (opt-in `false`)** | `uclamp.rs:1314-1331` | v1 path hardcoded; no read-back |
| `background/cpu.{shares,weight}`, `/sys/block/sd*/queue/read_ahead_kb` | **R/W (opt-in `false`, `Gaming`)** | `macro_orch/{containment,walt_io}.rs`, `orchestrator.rs` | `iostats` explicitly rejected; proportional 50% BG reduction |
| `/proc/<pid>/{cmdline,oom_score_adj,stat}`, `/proc/<pid>/task/<tid>/{comm,stat}` | R | `uclamp.rs:515-590`, `journal.rs` | `find_all_package_pids`: 32-PID cap + suffix exclusion (v3.1.0); `USER_HZ=100` |
| `/sys/devices/system/cpu/online` | R | `ebpf_uprobe.rs:335, 1487` | `select_single_uprobe_cpu` (v3.1.2 prefers CPU 0) |
| `/sys/bus/event_source/devices/uprobe/type`, `/system/lib64/libgui.so` | R | `ebpf_uprobe.rs` | `STT_FUNC` + `PF_X` checked; `BufferQueueProducer::queueBuffer` → `Surface::queueBuffer` |
| `bpf` (`280`), `perf_event_open` (`241`), `ioctl`, `mmap`, `poll(50 ms)` | **Exec/R/W** | `ebpf_uprobe.rs:993-1716` | **`cfg(target_arch="aarch64")`**, **single FD (v3.1.2)**, **`HASH(32)` + `RINGBUF(16 KiB)`**, **24 B event w/ `x0` `producer_ptr`**, `1.0 ms` dedup, `sys_bpf` errors returned |
| `inotify_init1` (`26`), `inotify_add_watch` (`27`) | R | `main.rs:1282-1323` | **`cfg(target_arch="aarch64")` guarded (v3.1.0!)** |
| TCP `127.0.0.1:47621` & UDS `/data/adb/garnet-fas/run/fas.sock` | IPC | `ipc/server.rs` | Loopback-only TCP (256-bit `/dev/urandom` token), UDS `SO_PEERCRED`, `65 KiB` bounded read, max 8 clients |
| `/data/data/com.garnet.fas.manager/files/ipc.token` (+ `/data/user/0/...`) | R/W | `ipc/server.rs:218-377` | `O_NOFOLLOW\|O_EXCL` + `fchmod(0600)`/`fchown`/`fsetxattr` (no `dirfd`/`openat` yet) |
| `/data/adb/garnet-fas/{config,run,diagnostics/sessions}` | R/W | `main.rs`, `config.rs`, `module/*.sh` | `service.sh` adds `supervisor.lock/` & `supervisor.pid` |

## 4. Android Properties, Settings & CLI Commands
- **Read-only live:** `__system_property_get`/`getprop` (`persist.sys.azenith.*`, `ro.product.*`, `ro.build.version.release`, `persist.sys.sf.color_saturation`), `dumpsys SurfaceFlinger {--list,--latency,--timestats}`, `dumpsys {power,display,activity activities,window displays}`, `pidof`, `getenforce`, `service check SurfaceFlinger`, `restorecon` (token fallback).
- **Live opt-in in `v3.2.0` (`Standalone` + `JournalManager`):** `setprop debug.hwui.renderer` + `resetprop -d` delete on unset restore, `settings {get,put,delete} global angle_gl_driver_selection_{pkgs,values}`, `global zen_mode`, `global low_power` (read-only 10 s cache), `system {min,peak}_refresh_rate`, `cmd game {list-modes,list-configs,set,reset,mode}` (Android 14–16 format verified), `posix_fadvise(POSIX_FADV_WILLNEED)`, `setpriority(-6)` + aarch64 `ioprio_set(30)`/`ioprio_get(31)` on Tier 1 `SCHED_OTHER`.
- **Locked:** `persist.sys.sf.color_saturation`, SF binder txn `1022` (absent), `charge_hold_enabled`.
- **AZenith paths:** `/data/adb/modules/AZenith{,/disable,/module.prop}`, `{cfg.azenith.config_dir}/{API/*,app_status}` (`detector.rs` honors configured dir in v3.1.0).
