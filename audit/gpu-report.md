# GPU Audit Report — Adreno 710 (`kgsl-3d0`)

**Classification:** VERIFIED

## 1. Hardware & Sysfs Interface

- **GPU Model:** `Adreno710v1`
- **Sysfs Path:** `/sys/class/kgsl/kgsl-3d0` (devfreq symlink to `3d00000.qcom,kgsl-3d0`)
- **Devfreq Governor:** `msm-adreno-tz` (only available governor)
- **Power Scaling Enabled (`pwrscale`):** `1`
- **Power Levels:** `num_pwrlevels = 9`, `min_pwrlevel = 8`, `max_pwrlevel = 0`, `thermal_pwrlevel = 0`
- **Available Frequencies (Hz):** `940000000, 875000000, 816000000, 734000000, 650000000, 600000000, 500000000, 345000000, 295000000` (295 MHz to 940 MHz)
- **`adrenoboost` node:** `MISSING` (not present on this kernel/driver)

## 2. Utilization & Telemetry Nodes

- `/sys/class/kgsl/kgsl-3d0/gpubusy`: `<busy_ticks> <total_ticks>` (e.g., `580133 1007223`) — exact hardware busy ratio
- `/sys/class/kgsl/kgsl-3d0/gpu_busy_percentage`: instant percentage string (e.g., `57 %`)
- `/sys/class/kgsl/kgsl-3d0/gpuclk` / `devfreq/cur_freq`: current frequency in Hz
- `/sys/class/kgsl/kgsl-3d0/thermal_pwrlevel`: current thermal cap index (`0` = uncapped)
- `/sys/class/kgsl/kgsl-3d0/gpu_clock_stats`: time-in-state frequency residency

## 3. Existing GPU Writers & Thermal Caps

- **`devfreq/min_freq` & `devfreq/max_freq`:** Writable by `root` (`-rw-r--r--`). Written by `powerhint.json` during `SUSTAINED_PERFORMANCE` (`min=345MHz, max=500MHz`) and by AZenith on profile transitions.
- **`thermal_pwrlevel` / Cooling Device `thermal-devfreq-0` / `gpu`:** Managed by `android.hardware.thermal-service.qti` and `mi_thermald` (max cooling state `8`).

## 4. Safe FAS GPU Policy

- **Default Telemetry:** Read `gpubusy` delta (more accurate over a rolling window than instantaneous `gpu_busy_percentage`), `cur_freq`, `max_freq`, and `thermal_pwrlevel`.
- **Coordinated GPU Floor Control:** Only raise `devfreq/min_freq` (or `min_pwrlevel`) conservatively one or two OPP steps (e.g., 345 MHz -> 500 MHz -> 600 MHz) when GPU-bound (`gpu_util >= 78%` and missed frame deadlines persist) AND `thermal_pwrlevel == 0` (no thermal cap active). Never touch `max_freq` or `thermal_pwrlevel`. Restore original `min_freq` immediately on stabilization or game exit.
