# GARNET FAS — Hardware, Kernel & Android Interface Reference

> Every sysfs path, procfs file, cgroup node, Android property, syscall, Binder/CLI command, and runtime path accessed by `garnet-fas` v3.0.5. Paths marked **[Library-only]** exist inside `macro_orch/` or `journal.rs` helpers without live `main.rs` callers. Never assume an interface exists on a target device unless marked historically observed in `audit/device-audit.json` (`2026-12-12`).

---

## 1. CPU, Topology, CPUFreq, WALT & `core_ctl`

| Path / Syscall | R/W | Subsystem / File | When Accessed | Units / Type | Perms | Missing / Error Handling | Original Restore |
|---|---|---|---|---|---|---|---|
| `/sys/devices/system/cpu/cpu{0..15}/online` | R | `core_ctl.rs:205-233` | Startup (cached) | `0`/`1` | 0444 | Skips offline; missing → treated online | N/A |
| `/sys/devices/system/cpu/cpu{0..15}/cpu_capacity` | R | `core_ctl.rs:205-346` | Startup (cached) | `u32` (0..1024) | 0444 | Falls back to freq midpoint, then 4+4 | N/A |
| `/sys/devices/system/cpu/cpufreq/policy*/related_cpus` | R | `core_ctl.rs:8-55` | Boot + 5 s / 30 s reprobe | space-sep CPU IDs | 0444 | Empty vec | N/A |
| `/sys/devices/system/cpu/cpufreq/policy*/scaling_governor` | R | `core_ctl.rs:8-55` | Boot + 5 s / 30 s reprobe | string (`walt`, etc.) | 0444 | Skips policy | N/A |
| `/sys/devices/system/cpu/cpufreq/policy*/scaling_available_frequencies` | R | `core_ctl.rs:173-188` | Startup (cached) | kHz `u64` list | 0444 | Fallback 13-step SM7435 A78 table | N/A |
| `/sys/devices/system/cpu/cpufreq/policy*/cpuinfo_max_freq` | R | `core_ctl.rs`, `thermal/monitor.rs:435` | Startup / loop | kHz `u64` | 0444 | `0` | N/A |
| `/sys/devices/system/cpu/cpufreq/policy*/scaling_{cur,min,max}_freq` | **R ONLY** | `core_ctl.rs:415-431`, `thermal/monitor.rs:441` | Loop (info check) | kHz `u64` | 0444/0644 | Ignored (**zero writes in `engine/src/`!**) | N/A |
| `/sys/devices/system/cpu/cpufreq/policy*/walt/*` | R (probe) / W **[Library-only]** | `core_ctl.rs:37`, `macro_orch/walt_io.rs:37-73` | 5 s/30 s probe | string | root | Skipped if gov `!= "walt"` | Journal helper only |
| `/sys/devices/system/cpu/cpu{big}/core_ctl/min_cpus` (fallback `cpu4`) | **R/W** | `core_ctl.rs:314, 546-559`, `arbiter.rs:496` | Active loop | `u32` clamped `2..=4` | root | Skipped if missing & not fallback | `SysfsSnapshotGuard` |
| `/sys/devices/system/cpu/cpu{big}/core_ctl/active_cpus` | R | `core_ctl.rs:407` | Loop | `u32` | 0444 | `0` (brittle `.replace`) | N/A |
| `/sys/devices/system/cpu/cpu{0..7}/cpufreq/scaling_cur_freq` | R | `core_ctl.rs` | Loop | kHz `u64` | 0444 | `0` | N/A |
| `sched_getattr` (`SYS=275` aarch64) / `sched_setattr` (`SYS=274` aarch64) | **R/W** | `cpu/uclamp.rs:545-692` | Per tracked game TID | 56 B `SchedAttr`, flags `0x38`, `uclamp.min` `0..=1024` | `CAP_SYS_NICE`/root | `ESRCH` drops TID; `EINVAL` retries clamped; `EPERM` logs | `restore_task_uclamp_tracked` (`1033-1045`, no `start_ticks` check!) |
| `sched_setaffinity` (`SYS=122` aarch64) | W (self) | `cpu/core_ctl.rs:563-620` | Startup (opt-in `false`) | 128 B CPU mask | self | Skipped on `fallback_default` | Process exit |
| `setpriority(PRIO_PROCESS, 0, 10)` | W (self) | `main.rs:924-945` | Startup (opt-in `false`) | nice `+10` | self | Logged | Process exit |

> **Warning:** Raw syscall numbers `275`, `274`, `122` (`uclamp.rs`, `core_ctl.rs`) and `26`, `27` (`main.rs` inotify) are **aarch64-only** numbers lacking `#[cfg(target_arch = "aarch64")]`.

---

## 2. GPU (KGSL Adreno 710 Devfreq)

| Path | R/W | Subsystem / File | Units / Type | Error Handling | Restore |
|---|---|---|---|---|---|
| `/sys/class/kgsl/kgsl-3d0/devfreq/available_frequencies` | R | `gpu/kgsl.rs:10-55` | Hz `u64` list (sorted/dedup) | Empty → `kgsl_floor_available=false` | N/A |
| `/sys/class/kgsl/kgsl-3d0/devfreq/min_freq` | **R/W** (opt-in `false`) | `gpu/kgsl.rs:104-123` | Hz `u64` (`<= max_freq`) | Weak `!readonly()` check; skips write if `pwrlevel > 0` (**no release!**) | `SysfsSnapshotGuard` |
| `/sys/class/kgsl/kgsl-3d0/devfreq/{cur_freq,max_freq,governor}` | **R ONLY** | `gpu/kgsl.rs:60-101` | Hz `u64` / string | `0` / empty | N/A |
| `/sys/class/kgsl/kgsl-3d0/{gpu_busy_percentage,gpubusy,gpu_model,thermal_pwrlevel}` | R | `gpu/kgsl.rs:60-101` | `%` (`NaN.clamp` bug!), `busy total`, string, `u32` | Fallback `gpubusy` | N/A |

---

## 3. Thermal Zones, Cooling Devices, Battery & Backlight

| Path | R/W | Subsystem / File | Units / Conversion | Valid Range / Edge Handling |
|---|---|---|---|---|
| `/sys/class/thermal/thermal_zone*/{type,mode,temp}` | **R ONLY** | `thermal/monitor.rs:106-192, 285-344` | m°C ÷ `1000.0` | Skips `mode=disabled`; rejects `<= 0` or `> 200_000`; `cpu*` (excl. `cpu_therm`) & `gpuss*` `<130°C`, `quiet_therm` & `battery`/`batt_therm` `<85°C` |
| `/sys/class/thermal/cooling_device*/{type,cur_state}` | **R ONLY** | `thermal/monitor.rs:120-138, 417-430` | `u32` state | 14 allowlisted cdev names; `>0` adds `thermal_throttling_active` |
| `/sys/class/power_supply/battery/temp` | **R ONLY** | `thermal/monitor.rs:217, 335-344` | tenths °C ÷ `10.0` | Overrides zone battery temp if `0 < raw < 1000` (99.9°C cap vs 85°C zone!) |
| `/sys/class/power_supply/battery/{capacity,status,current_now,voltage_now}` | **R ONLY** | `thermal/monitor.rs:67-104, 462-479` | `%`, str, µA/mA heuristic, µV/mV heuristic | `0.0 W` if charging/full; `<10_000 µA` bug (1000× inflated!) |
| `/sys/class/power_supply/usb/online` | **R ONLY** | `thermal/monitor.rs:462-479` | `0`/`1` | Sets `usb_online` (`is_charging` in `main.rs:702`) |
| `/sys/class/power_supply/battery/{night_charging,charge_control_limit,battery_charging_enabled,input_suspend}` | `.exists()` ONLY | `macro_orch/charge_guard.rs:6-59` | Existence only | **Never opened/read/written; permanently locked** |
| `/sys/class/backlight/panel0-backlight/brightness`, `/sys/class/leds/lcd-backlight/brightness` | R | `game_detection/detector.rs:198-210` | `u32` | Re-query hint only (never marks `Off` from `0`) |

---

## 4. Cgroups, UFS, Procfs & eBPF / Tracing

| Path / Syscall | R/W | Subsystem / File | Notes / Error Handling |
|---|---|---|---|
| `/proc/self/mountinfo` | R | `detector.rs:9-62` | Discovers cgroup v1 (`cpuset`, `cpu`) & v2; hybrid `mount_root` overwrite bug |
| `/dev/cpuset/top-app/{cpus,cgroup.procs,tasks}` (+ discovered mounts) | R | `core_ctl.rs`, `detector.rs:285`, `uclamp.rs:445` | Cluster filter & game PID enum |
| `/dev/cpuctl/top-app/cpu.uclamp.{min,latency_sensitive}` | **R/W** (opt-in `false`) | `uclamp.rs:1108-1125`, `arbiter.rs:485` | Percentage `"{:.2}"`, `"1"`/`"0"`; no version check or read-back |
| `{cpu_mount}/{background,system-background}/cpu.shares`, `{unified}/background/cpu.weight` | R (probe) / W **[Library-only]** | `detector.rs:39-50`, `macro_orch/containment.rs:31-60` | Proportional `max(min, floor(0.5*cur))` |
| `/sys/block/sd*/queue/read_ahead_kb` (requires `device/` exists) | R (probe) / W **[Library-only]** | `macro_orch/walt_io.rs:8-99` | Clamped `128..=2048`; rejects `iostats` |
| `/proc/version`, `/proc/self/{status,stat}`, `/proc/<pid>/{cmdline,oom_score_adj,stat}`, `/proc/<pid>/task/<tid>/{comm,stat}` | R | `hardware_audit.rs`, `adapter.rs`, `detector.rs`, `uclamp.rs:480-534`, `journal.rs` | `find_all_package_pids` (v3.0.4) scans all `/proc/<pid>/cmdline` (incl. non-rendering helpers, no 32-PID cap); `USER_HZ=100` assumed |
| `/proc/sys/kernel/random/boot_id` | R | `journal.rs:170-176` | Cross-boot detection (fallback `"host-nonlinux-boot"`) |
| `/sys/kernel/tracing/uprobe_events`, `/sys/fs/bpf`, `/sys/kernel/btf/vmlinux` | `.exists()` | `ebpf_uprobe.rs:28-70`, `hardware_audit.rs:59-61` | Note: `attach()` never touches `uprobe_events` or `bpffs` |
| `/sys/devices/system/cpu/online` | R | `ebpf_uprobe.rs:304-334, 1216` | cpulist (`0-7`) parsed at attach; fallback `[0]`, skips malformed tokens |
| `/sys/bus/event_source/devices/uprobe/type` | R | `ebpf_uprobe.rs:53, 1104` | PMU type ID for `perf_event_open` |
| `/system/lib64/libgui.so` | R (ELF64 parse) | `ebpf_uprobe.rs:194-295, 761` | Resolves `BufferQueueProducer::queueBuffer` → `Surface::queueBuffer` fallback |
| `bpf` (`280`), `perf_event_open` (`241`), `ioctl` (`0x4004_2408`, `0x2400`), `mmap` | **Exec/R/W** | `ebpf_uprobe.rs:993-1419` | **`HASH(32)` + `RINGBUF(16 KiB)`, all online CPUs (v3.0.4)**, `cfg(target_arch="aarch64")`; `sys_bpf` diff errors ignored; `"Apache-2.0"` license |
| `inotify_init1` (`26`), `inotify_add_watch` (`27`) | R | `main.rs:1150-1151` | Watches AZenith `config_dir` & `API/` (unguarded aarch64 syscall #s!) |

---

## 5. Android Properties, Settings, Binder/CLI & Runtime Paths

| Interface | R/W | Subsystem / File | Status / Notes |
|---|---|---|---|
| `__system_property_get` (Android FFI) / `getprop` | R | `adapter.rs:278`, `hardware_audit.rs:30`, `journal.rs:850` | Reads `persist.sys.azenith.state`, `persist.sys.azenithconf.thermalcore`, `ro.product.{device,model}`, `ro.build.version.release`, `persist.sys.sf.color_saturation` |
| `setprop debug.hwui.renderer` / `persist.sys.sf.color_saturation` | W **[Library-only / Locked]** | `graphics_api.rs`, `saturation.rs`, `journal.rs:876` | `"__UNSET__"` returns `Err` (cannot delete absent prop!) |
| `settings get global angle_gl_driver_all_angle`, `pm list packages angle` | R | `graphics_api.rs:35-49` | Probe only (`contains("angle")` false-positive risk) |
| `settings {get,put,delete} global angle_gl_driver_selection_{pkgs,values}` | W **[Library-only]** | `graphics_api.rs:116-139`, `journal.rs:856-914` | Paired txn; no live `main.rs` caller |
| `settings {get,put,delete} system {min,peak}_refresh_rate`, `global zen_mode` | W **[Library-only]** | `per_app.rs:163-216`, `journal.rs:856-914` | Non-atomic refresh pair; global scope |
| `cmd game help` / `build_gamemanager_set_args` | R (probe) / Arg builder **[Library-only]** | `per_app.rs:117-160` | No live execution/restore; `package` not sanitized against leading `-` |
| `sf_runtime:transaction_1022_saturation` | None | `saturation.rs:5` | Constant only — **no binder txn 1022 implementation exists** |
| `dumpsys SurfaceFlinger {--list, --latency <layer>, --timestats ...}` | R (exec) | `surfaceflinger.rs` | No shell (`Command::args`); ROM-dependent output format |
| `dumpsys {power, display, activity activities, window displays}` | R (exec) | `detector.rs` | `mState=` overly broad |
| `pidof <pkg>`, `getenforce`, `service check SurfaceFlinger`, `restorecon` | R / xattr | `detector.rs`, `hardware_audit.rs`, `ipc/server.rs:120` | Read-only except `restorecon` fallback on `ipc.token` |
| `/data/adb/modules/AZenith{,/disable,/module.prop}`, `/data/adb/.config/AZenith/{API/*,app_status}` | R | `adapter.rs`, `detector.rs:259` | `detector.rs:259` ignores configured `config_dir` |
| `/data/adb/garnet-fas/{config,run,diagnostics/sessions}` | R/W | `main.rs`, `config.rs`, `journal.rs`, `module/*.sh` | `service.sh:123` sets `0755` on `$DATA_DIR` & `$RUN_DIR` |
| `/data/data/com.garnet.fas.manager/files/ipc.token` (+ `/data/user/0/...`) | R/W | `ipc/server.rs:130-228`, `IpcClient.kt:290` | `0600` + app UID/GID + MLS xattr (**symlink vulnerability on `.tmp`!**) |
| TCP `127.0.0.1:47621` & UDS `/data/adb/garnet-fas/run/fas.sock` | IPC | `ipc/server.rs:230-320`, `IpcClient.kt:31` | TCP token auth (cleartext); UDS `0660` no auth |
