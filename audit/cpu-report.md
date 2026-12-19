# CPU Audit Report — Snapdragon 7s Gen 2 (`garnet`)

**Classification:** VERIFIED

## 1. Topology & Microarchitecture

- **Cluster 0 (Little) — `/sys/devices/system/cpu/cpufreq/policy0`**
  - Cores: `0, 1, 2, 3`
  - Implementer / Part: `0x41` / `0xd05` (ARM Cortex-A55)
  - Available Frequencies (kHz): `691200, 806400, 940800, 1113600, 1324800, 1497600, 1651200, 1804800, 1958400` (9 OPPs)
  - Active Governor: `walt` (Available: `walt conservative powersave performance schedutil`)
  - WALT Tunables Present: `adaptive_high_freq`, `adaptive_low_freq`, `boost`, `down_rate_limit_us`, `hispeed_freq` (`1110000`), `hispeed_load` (`85`), `pl` (`0`), `rtg_boost_freq` (`614400`), `target_load_shift` (`4`), `target_load_thresh` (`1024`), `up_rate_limit_us`
  - `core_ctl` (`/sys/devices/system/cpu/cpu0/core_ctl`): `min_cpus=1`, `max_cpus=4`, `active_cpus=4`

- **Cluster 1 (Big) — `/sys/devices/system/cpu/cpufreq/policy4`**
  - Cores: `4, 5, 6, 7`
  - Implementer / Part: `0x41` / `0xd41` (ARM Cortex-A78)
  - Available Frequencies (kHz): `691200, 960000, 1190400, 1344000, 1497600, 1651200, 1900800, 2054400, 2112000, 2208000, 2304000, 2400000` (12 OPPs)
  - Active Governor: `walt` (Available: `walt conservative powersave performance schedutil`)
  - WALT Tunables Present: `hispeed_freq` (`1190000`), `hispeed_load` (`85`), `boost` (observed `-6` under AZenith Balanced), `rtg_boost_freq` (`0`), `target_load_shift` (`4`), `target_load_thresh` (`1024`)
  - `core_ctl` (`/sys/devices/system/cpu/cpu4/core_ctl`): `min_cpus=2`, `max_cpus=4`, `active_cpus=2`

## 2. Utilization Clamping (Uclamp) & Cgroups

- Kernel Config: `CONFIG_UCLAMP_TASK=y`, `CONFIG_UCLAMP_BUCKETS_COUNT=20`, `CONFIG_UCLAMP_TASK_GROUP=y`
- Global sysctl (`/proc/sys/kernel/sched_util_clamp_{min,max}`): `1024` / `1024`
- `/dev/cpuctl/` cgroups present: `top-app`, `foreground`, `foreground_window`, `background`, `system-background`, `rt`, `camera-daemon`, `dex2oat`, `nnapi-hal`
- Observed values in `top-app`:
  - `cpu.uclamp.min = 0.00`
  - `cpu.uclamp.max = max`
  - `cpu.uclamp.latency_sensitive = 0`
  - `cpu.shares = 1024`
- Permissions: Writable by `root` (`-rw-r--r--`). Neither AZenith nor `powerhint.json` sets `uclamp` on `top-app` or per-task `sched_setattr`.

## 3. Existing Frequency Writers (Conflict Risk)

- **`scaling_min_freq` / `scaling_max_freq`:** Written by AZenith (`sys.azenith-profilesettings`) on profile transitions (`-rw-rw-r-- system:system`).
- **`/sys/kernel/msm_performance/parameters/cpu_min_freq` & `cpu_max_freq`:** Written by Lineage `libperfmgr` (`powerhint.json` on `INTERACTION`, `LAUNCH`, `SUSTAINED_PERFORMANCE`, `CAMERA_STREAMING_LOW`).
- **Thermal Cooling Devices:** `thermal-cpufreq-0` (max 8), `thermal-cpufreq-1` (max 11), `cpu-cluster0` (max 8), `cpu-cluster1` (max 11), `cpu-hotplug0..7`, `pause-cpu0..7`.

## 4. Safe FAS Control Surfaces

1. **Per-Task Uclamp (`sched_setattr`):** Directly hints WALT/EAS capacity requirements (`uclamp_min` / `uclamp_max`) for the active game's render/main threads without touching `scaling_min_freq` or fighting AZenith/PowerHAL.
2. **Top-App Cgroup Uclamp (`/dev/cpuctl/top-app/cpu.uclamp.min` & `latency_sensitive`):** Clean cgroup-level latency hint with original-value restore on exit.
3. **Big Cluster `core_ctl` (`/sys/devices/system/cpu/cpu4/core_ctl/min_cpus`):** Smoothly raises minimum active Cortex-A78 cores from `2` to `3` or `4` only when CPU-bound frame deadline misses persist, restoring `2` on exit.
