# Thermal Audit Report — POCO X6 5G (`garnet`)

**Classification:** VERIFIED

## 1. Active Thermal Subsystems

- **Vendor / ROM Thermal Daemons:**
  - `android.hardware.thermal-service.qti` (PID 1408, `root`)
  - `mi_thermald` (PID 1746, `root`)
- **Vendor Thermal Configs (`/vendor/etc/thermal-*.conf`):** 23 device profiles present (`thermal-normal.conf`, `thermal-mgame.conf`, `thermal-hp-mgame.conf`, `thermal-tgame.conf`, `thermal-cgame.conf`, `thermal-nolimits.conf`, etc.).
- **AZenith ThermalCore (`sys.azenith-rianixiathermalcore`):** Present in `/data/adb/modules/AZenith/system/bin/`, currently disabled (`persist.sys.azenithconf.thermalcore = 0`).

## 2. Key Thermal Zones (76 Total: `thermal_zone0` .. `thermal_zone75`)

| Zone | Type | Observed Idle/Warm Temp | Role |
|---|---|---|---|
| `thermal_zone21`, `22` | `cpuss-0`, `cpuss-1` | `51.2°C`, `53.3°C` | CPU subsystem average |
| `thermal_zone35..38` | `cpu-0-0..3` | `51.9–55.7°C` | Little cluster cores (A55) |
| `thermal_zone23..30` | `cpu-1-0..7` | `51.6–60.1°C` | Big cluster / core sensors (A78) |
| `thermal_zone31`, `32` | `gpuss-0`, `gpuss-1` | `46.1°C`, `48.2°C` | Adreno 710 GPU subsystem |
| `thermal_zone65` | `quiet_therm` | `38.2°C` | Board / skin thermal proxy |
| `thermal_zone63` | `xo-therm` | `39.3°C` | Crystal oscillator / board proxy |
| `thermal_zone67` | `cpu_therm` | `40.2°C` | PMIC/board CPU thermistor |
| `thermal_zone71`, `74` | `batt_therm`, `battery` | `40.5°C`, `35.4°C` | Battery thermistor / gauge |

- **Trip Points:** Readable under `/sys/class/thermal/thermal_zone*/trip_point_*` (e.g., `cpuss-0`: `trip_point_0_temp = 125000` passive, `trip_point_1_temp = 115000` passive).

## 3. Cooling Devices (58 Total: `cooling_device0` .. `cooling_device57`)

- CPU Frequency caps: `thermal-cpufreq-0` (max `8`), `thermal-cpufreq-1` (max `11`), `cpu-cluster0` (`8`), `cpu-cluster1` (`11`)
- GPU Frequency caps: `thermal-devfreq-0` (max `8`), `gpu` (max `8`), plus `/sys/class/kgsl/kgsl-3d0/thermal_pwrlevel`
- Core pause / hotplug: `pause-cpu{0..3,5..7}`, `cpu-hotplug{0..3,5..7}`
- Display / Battery: `display-fps` (max `3`), `battery` (max `16`), `panel0-backlight`, `ddr-cdev`

## 4. Thermal Safety Policy

Garnet FAS **never** disables, masks, or writes to `thermal_zone*` or `cooling_device*`, and never disables `mi_thermald`, `android.hardware.thermal-service.qti`, or AZenith ThermalCore. Instead, Garnet FAS monitors `cpuss-0/1`, `cpu-0-*`, `cpu-1-*`, `gpuss-0/1`, `quiet_therm`, `battery`, dynamically resolved cooling device `cur_state` (`cooling_device23/24/26/28/29/30`, noting `cooling_device28` is `display-fps` while `cooling_device29/30` are `cpu-cluster0/1`), and `kgsl-3d0/thermal_pwrlevel`. When cooling devices activate or temperatures approach sustained thermal limits, Garnet FAS transitions to `THERMAL_LIMITED`, releases boost floors, and defers to system thermal governance.

## 5. On-Device Verification of `78.4 °C` Transition & Userspace `mi_thermald` Throttling

Live inspection during Phase 6 (`task-825`) and post-benchmark audits (`task-966`, `task-1054`) clarified two distinct mechanisms:
1. **`78.4 °C` FAS Software Protection Transition (`cpu_warn_temp_c = 78.0 °C`):**
   - `cpu_max_c` is computed as the peak across CPU silicon junction zones (`cpuss-0`, `cpuss-1`, `cpu-0-0..3`, `cpu-1-0..7`, while excluding board proxy `cpu_therm`).
   - During transient CPU burst load (`cpuT = 78.4 °C`, `skin_c = 44.885 °C`), Garnet FAS entered `THERMAL_LIMITED` proactively via its own `78.0 °C` warning threshold (`thermal_limited_release`), held across `77.4–75.7 °C` (`thermal_hysteresis_hold`), and resumed at `75.0 °C` (`recovery_hysteresis_c = 3.0 °C`), even before kernel `cooling_device*` (`cur_state = 0`) engaged.
2. **Userspace `mi_thermald` Frequency Capping (`policy0` / `policy4` `scaling_max_freq`):**
   - Observed directly on-device: while all kernel `cooling_device*` (`thermal-cpufreq-0/1`, `thermal-devfreq-0`, `display-fps`) and `kgsl/thermal_pwrlevel` still read `0`, userspace `mi_thermald` lowered `policy4/scaling_max_freq` (`2400 -> 1497 MHz` during gaming, and `2400 -> 960 MHz` alongside `policy0` `1958 -> 1113 MHz` when `quiet_therm = 46.4–46.8 °C` and `battery = 44.5–45.2 °C` during `-5.66 A` charging).
   - `ThermalMonitor` now records exact `cpu_max_sensor` (e.g. `cpu-0-1`) and informational `vendor_cap_reasons` (e.g. `big_max_capped=960MHz/2400MHz`) separately from `thermal_throttling_active`, because AZenith Balanced also lowers `scaling_max_freq` intentionally without constituting a thermal fault. Native `mi_thermald` and kernel thermal trip points remain completely untouched.
