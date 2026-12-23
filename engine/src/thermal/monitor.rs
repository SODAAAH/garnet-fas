use crate::config::{FasConfig, ThermalConfig};
use crate::thermal::supervisor::{SupervisorInput, ThermalSupervisor};
use crate::types::{
    BatteryPowerDirection, MetricConfidence, SensorFreshnessState, ThermalStage, ThermalTelemetry,
};
use std::fs;
use std::path::Path;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const SLOPE_EMA_TAU_S: f64 = 1.2;
const SLOPE_CLAMP_C_PER_S: f32 = 5.0;

const STALE_MIN_DURATION_MS: u64 = 120_000;
const STALE_CPU_SWING_C: f64 = 8.0;
const STALE_POWER_SWING_W: f32 = 3.0;

#[derive(Default, Debug, Clone)]
struct DomainSlope {
    prev_temp_c: Option<f64>,
    prev_ms: u64,
    rate_c_per_s: f32,
    unchanged_since_ms: u64,
    unchanged_count: u32,
    unchanged_ref_cpu_c: Option<f64>,
    unchanged_ref_watts: Option<f32>,
}

impl DomainSlope {
    fn update_with_context(
        &mut self,
        valid: bool,
        temp_c: f64,
        now_ms: u64,
        concurrent_cpu_c: Option<f64>,
        concurrent_watts: Option<f32>,
    ) -> (f32, bool) {
        if !valid || !temp_c.is_finite() {
            return (0.0, false);
        }
        let mut stale = false;
        if let Some(prev_t) = self.prev_temp_c {
            if (temp_c - prev_t).abs() < 1e-4 {
                self.unchanged_count = self.unchanged_count.saturating_add(1);
                if self.unchanged_since_ms == 0 {
                    self.unchanged_since_ms = self.prev_ms;
                    self.unchanged_ref_cpu_c = concurrent_cpu_c;
                    self.unchanged_ref_watts = concurrent_watts;
                }
                let cpu_swing = match (self.unchanged_ref_cpu_c, concurrent_cpu_c) {
                    (Some(r), Some(c)) => (c - r).abs() >= STALE_CPU_SWING_C,
                    _ => false,
                };
                let power_swing = match (self.unchanged_ref_watts, concurrent_watts) {
                    (Some(r), Some(w)) => (w - r).abs() >= STALE_POWER_SWING_W,
                    _ => false,
                };
                // Quantized sensors (quiet_therm, battery) legitimately hold constant during steady
                // load; only mark stale after >= 120s AND a concurrent CPU-temp or power swing.
                if now_ms.saturating_sub(self.unchanged_since_ms) >= STALE_MIN_DURATION_MS
                    && (cpu_swing || power_swing)
                {
                    stale = true;
                }
            } else {
                self.unchanged_count = 0;
                self.unchanged_since_ms = now_ms;
                self.unchanged_ref_cpu_c = concurrent_cpu_c;
                self.unchanged_ref_watts = concurrent_watts;
            }
            let dt_ms = now_ms.saturating_sub(self.prev_ms);
            if (50..=60_000).contains(&dt_ms) {
                let raw_rate = ((temp_c - prev_t) / (dt_ms as f64 / 1000.0)) as f32;
                let clamped = raw_rate.clamp(-SLOPE_CLAMP_C_PER_S, SLOPE_CLAMP_C_PER_S);
                let alpha = (1.0 - (-(dt_ms as f64 / 1000.0) / SLOPE_EMA_TAU_S).exp()) as f32;
                self.rate_c_per_s = alpha * clamped + (1.0 - alpha) * self.rate_c_per_s;
            } else if dt_ms > 60_000 {
                self.rate_c_per_s = 0.0;
            }
        } else {
            self.unchanged_since_ms = now_ms;
            self.unchanged_ref_cpu_c = concurrent_cpu_c;
            self.unchanged_ref_watts = concurrent_watts;
        }
        self.prev_temp_c = Some(temp_c);
        self.prev_ms = now_ms;
        (self.rate_c_per_s, stale)
    }
}

/// Deterministic zero-current deadband in microamperes (`10 mA`, ~`0.04 W` at `4.0 V`).
/// Above fuel-gauge LSB noise on `garnet` while preserving real trickle-charge and draw readings.
pub const BATTERY_ZERO_CURRENT_DEADBAND_UA: i64 = 10_000;
const BATTERY_MAX_VALID_WATTS: f32 = 45.0;

#[derive(Default, Debug, Clone)]
struct ThermalSlopeTracker {
    cpu: DomainSlope,
    gpu: DomainSlope,
    skin: DomainSlope,
    battery: DomainSlope,
}

/// Computes battery-side power magnitude (`V * |I|`) and sign-derived current direction using
/// `garnet`'s verified Linux `power_supply` sysfs ABI units (`current_now` in `µA`,
/// `voltage_now` in `µV`).
///
/// Polarity rules (never inferred from `battery_status` string):
/// - `None` -> `(0.0, Unavailable)`.
/// - `Some(ua) > BATTERY_ZERO_CURRENT_DEADBAND_UA` -> `Discharging`.
/// - `Some(ua) < -BATTERY_ZERO_CURRENT_DEADBAND_UA` -> `Charging`.
/// - `|ua| <= BATTERY_ZERO_CURRENT_DEADBAND_UA` -> `(0.0, Zero)`.
///
/// Power magnitude `V * |I|` is computed only when `voltage_uv > 0` and within range.
/// Battery-side `V * I` measures battery pack inflow/outflow only — never charger input power
/// or isolated SoC TDP.
pub fn compute_battery_power(
    _status: &str,
    current_ua: Option<i64>,
    voltage_uv: Option<i64>,
) -> (f32, BatteryPowerDirection) {
    let Some(curr_ua) = current_ua else {
        return (0.0, BatteryPowerDirection::Unavailable);
    };
    let dir = if curr_ua > BATTERY_ZERO_CURRENT_DEADBAND_UA {
        BatteryPowerDirection::Discharging
    } else if curr_ua < -BATTERY_ZERO_CURRENT_DEADBAND_UA {
        BatteryPowerDirection::Charging
    } else {
        return (0.0, BatteryPowerDirection::Zero);
    };
    let watts = match voltage_uv {
        Some(volt_uv) if volt_uv > 0 => {
            let volts = volt_uv as f64 / 1_000_000.0;
            let amps = curr_ua.unsigned_abs() as f64 / 1_000_000.0;
            let w = (volts * amps) as f32;
            if w.is_finite() && w <= BATTERY_MAX_VALID_WATTS {
                w
            } else {
                0.0
            }
        }
        _ => 0.0,
    };
    (watts, dir)
}

/// Legacy compatibility wrapper returning battery-side power magnitude in Watts (`0.0` when
/// unavailable or within zero-current deadband). Prefer `compute_battery_power()`.
pub fn compute_battery_watts_with_context(
    status: &str,
    current_ua: Option<i64>,
    voltage_uv: Option<i64>,
    _pct_dropping: bool,
    _sticky_ua: bool,
) -> f32 {
    let (watts, dir) = compute_battery_power(status, current_ua, voltage_uv);
    match dir {
        BatteryPowerDirection::Unavailable => 0.0,
        _ => watts,
    }
}

pub fn compute_battery_watts(
    status: &str,
    current_ua: Option<i64>,
    voltage_uv: Option<i64>,
) -> f32 {
    compute_battery_watts_with_context(status, current_ua, voltage_uv, false, false)
}

pub fn should_include_thermal_zone(kind: &str, mode: Option<&str>) -> bool {
    if mode
        .map(|m| m.trim().eq_ignore_ascii_case("disabled"))
        .unwrap_or(false)
    {
        return false;
    }
    (kind.starts_with("cpu") && kind != "cpu_therm")
        || kind.starts_with("gpuss")
        || kind == "quiet_therm"
        || kind == "battery"
        || kind == "batt_therm"
}

/// Strict compute cooling-device allowlist for `thermal_throttling_active`.
///
/// Exact names: `thermal-cpufreq-0`, `thermal-cpufreq-1`, `thermal-devfreq-0`, `gpu`,
/// `cpu-cluster0`, `cpu-cluster1`.
/// Exact patterns: `pause-cpu<0-7>`, `cpu-hotplug<0-7>`, `thermal-pause-<1-2 uppercase HEX>`.
/// All non-compute, unlisted, or malformed names (including DDR, display, backlight, battery,
/// UFS, CX, CDSP, modem, SDR, PA, mmw, WLAN) are excluded.
pub fn should_include_cooling_device(kind: &str) -> bool {
    match kind {
        "thermal-cpufreq-0"
        | "thermal-cpufreq-1"
        | "thermal-devfreq-0"
        | "gpu"
        | "cpu-cluster0"
        | "cpu-cluster1" => true,
        _ => {
            if let Some(rest) = kind.strip_prefix("pause-cpu") {
                rest.len() == 1 && matches!(rest.as_bytes()[0], b'0'..=b'7')
            } else if let Some(rest) = kind.strip_prefix("cpu-hotplug") {
                rest.len() == 1 && matches!(rest.as_bytes()[0], b'0'..=b'7')
            } else if let Some(rest) = kind.strip_prefix("thermal-pause-") {
                (rest.len() == 1 || rest.len() == 2)
                    && rest.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'F'))
            } else {
                false
            }
        }
    }
}

pub struct ThermalMonitor {
    zones: Vec<(String, String)>,           // filtered (temp_path, type)
    cooling_devices: Vec<(String, String)>, // filtered (cur_state_path, type)
    slopes: Mutex<ThermalSlopeTracker>,
    supervisor: Mutex<ThermalSupervisor>,
}

impl Default for ThermalMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl ThermalMonitor {
    pub fn new() -> Self {
        Self::from_base_dir(Path::new("/sys/class/thermal"))
    }

    pub fn from_base_dir(base: &Path) -> Self {
        let mut zones = Vec::new();
        let mut cooling_devices = Vec::new();
        if let Ok(entries) = fs::read_dir(base) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("thermal_zone") {
                    let type_path = entry.path().join("type");
                    let mode_path = entry.path().join("mode");
                    let temp_path = entry.path().join("temp");
                    if let Ok(kind_raw) = fs::read_to_string(&type_path) {
                        let kind = kind_raw.trim();
                        let mode = fs::read_to_string(&mode_path).ok();
                        if should_include_thermal_zone(kind, mode.as_deref()) {
                            zones.push((temp_path.to_string_lossy().to_string(), kind.to_string()));
                        }
                    }
                } else if name.starts_with("cooling_device") {
                    let type_path = entry.path().join("type");
                    let state_path = entry.path().join("cur_state");
                    if let Ok(kind_raw) = fs::read_to_string(&type_path) {
                        let kind = kind_raw.trim();
                        if should_include_cooling_device(kind) {
                            cooling_devices
                                .push((state_path.to_string_lossy().to_string(), kind.to_string()));
                        }
                    }
                }
            }
        }
        Self {
            zones,
            cooling_devices,
            slopes: Mutex::new(ThermalSlopeTracker::default()),
            supervisor: Mutex::new(ThermalSupervisor::new()),
        }
    }

    pub fn zone_types(&self) -> Vec<&str> {
        self.zones.iter().map(|(_, k)| k.as_str()).collect()
    }

    pub fn cooling_device_types(&self) -> Vec<&str> {
        self.cooling_devices
            .iter()
            .map(|(_, k)| k.as_str())
            .collect()
    }

    pub fn read(&self, gpu_thermal_pwrlevel: u32) -> ThermalTelemetry {
        let default_therm = FasConfig::default().thermal;
        self.read_with_config(gpu_thermal_pwrlevel, &default_therm)
    }

    pub fn read_with_config(
        &self,
        gpu_thermal_pwrlevel: u32,
        thermal_cfg: &ThermalConfig,
    ) -> ThermalTelemetry {
        self.read_with_battery_temp_path_and_config(
            gpu_thermal_pwrlevel,
            Some(Path::new("/sys/class/power_supply/battery/temp")),
            thermal_cfg,
        )
    }

    pub fn read_with_battery_temp_path(
        &self,
        gpu_thermal_pwrlevel: u32,
        battery_temp_path: Option<&Path>,
    ) -> ThermalTelemetry {
        let default_therm = FasConfig::default().thermal;
        self.read_with_battery_temp_path_and_config(
            gpu_thermal_pwrlevel,
            battery_temp_path,
            &default_therm,
        )
    }

    pub fn read_with_battery_temp_path_and_config(
        &self,
        gpu_thermal_pwrlevel: u32,
        battery_temp_path: Option<&Path>,
        thermal_cfg: &ThermalConfig,
    ) -> ThermalTelemetry {
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.read_with_battery_temp_path_and_config_at_ms(
            gpu_thermal_pwrlevel,
            battery_temp_path,
            thermal_cfg,
            now_ms,
        )
    }

    pub fn read_with_config_at_ms(
        &self,
        gpu_thermal_pwrlevel: u32,
        thermal_cfg: &ThermalConfig,
        now_ms: u64,
    ) -> ThermalTelemetry {
        self.read_with_battery_temp_path_and_config_at_ms(
            gpu_thermal_pwrlevel,
            Some(Path::new("/sys/class/power_supply/battery/temp")),
            thermal_cfg,
            now_ms,
        )
    }

    pub fn read_with_battery_temp_path_and_config_at_ms(
        &self,
        gpu_thermal_pwrlevel: u32,
        battery_temp_path: Option<&Path>,
        thermal_cfg: &ThermalConfig,
        now_ms: u64,
    ) -> ThermalTelemetry {
        let mut cpu_max_c = 0.0_f64;
        let mut cpu_valid = false;
        let mut cpu_max_sensor = String::new();
        let mut gpu_max_c = 0.0_f64;
        let mut gpu_valid = false;
        let mut skin_c = 0.0_f64;
        let mut skin_valid = false;
        let mut battery_c = 0.0_f64;
        let mut battery_valid = false;
        let mut invalid_sensor_count: u32 = 0;

        for (path, kind) in &self.zones {
            let Ok(raw) = fs::read_to_string(path) else {
                invalid_sensor_count += 1;
                continue;
            };
            let Ok(val) = raw.trim().parse::<i64>() else {
                invalid_sensor_count += 1;
                continue;
            };
            if val <= -100_000 || val > 200_000 || val <= 0 {
                invalid_sensor_count += 1;
                continue;
            }
            let c = val as f64 / 1000.0;
            if kind.starts_with("cpu") && kind != "cpu_therm" {
                if c <= 0.0 || c >= 130.0 {
                    invalid_sensor_count += 1;
                    continue;
                }
                cpu_valid = true;
                if c > cpu_max_c {
                    cpu_max_c = c;
                    cpu_max_sensor = kind.clone();
                }
            } else if kind.starts_with("gpuss") {
                if c <= 0.0 || c >= 130.0 {
                    invalid_sensor_count += 1;
                    continue;
                }
                gpu_valid = true;
                gpu_max_c = gpu_max_c.max(c);
            } else if kind == "quiet_therm" {
                if c <= 0.0 || c >= 85.0 {
                    invalid_sensor_count += 1;
                    continue;
                }
                skin_valid = true;
                // quiet_therm tracks board/skin temperature without xo-therm/batt_therm bias
                skin_c = skin_c.max(c);
            } else if kind == "battery" || kind == "batt_therm" {
                if c <= 0.0 || c >= 85.0 {
                    invalid_sensor_count += 1;
                    continue;
                }
                battery_valid = true;
                battery_c = battery_c.max(c);
            }
        }

        // Prefer battery fuel-gauge temp (/sys/class/power_supply/battery/temp, tenths of C)
        if let Some(batt_path) = battery_temp_path {
            if let Ok(raw) = fs::read_to_string(batt_path) {
                if let Ok(t) = raw.trim().parse::<i64>() {
                    if t > 0 && t < 1000 {
                        battery_valid = true;
                        battery_c = t as f64 / 10.0;
                    }
                }
            }
        }

        let mut missing_critical_domains = Vec::new();
        if !cpu_valid {
            missing_critical_domains.push("cpu".to_string());
        }
        if !gpu_valid {
            missing_critical_domains.push("gpu".to_string());
        }
        if !skin_valid {
            missing_critical_domains.push("skin".to_string());
        }
        if !battery_valid {
            missing_critical_domains.push("battery".to_string());
        }

        let battery_level_pct = fs::read_to_string("/sys/class/power_supply/battery/capacity")
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok());
        let battery_status = fs::read_to_string("/sys/class/power_supply/battery/status")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let battery_current_ua = fs::read_to_string("/sys/class/power_supply/battery/current_now")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok());
        let battery_voltage_uv = fs::read_to_string("/sys/class/power_supply/battery/voltage_now")
            .ok()
            .and_then(|s| s.trim().parse::<i64>().ok());
        let (battery_watts, battery_power_dir) =
            compute_battery_power(&battery_status, battery_current_ua, battery_voltage_uv);
        let ctx_cpu = if cpu_valid { Some(cpu_max_c) } else { None };
        let ctx_watts =
            (battery_power_dir != BatteryPowerDirection::Unavailable).then_some(battery_watts);
        let (cpu_rate, gpu_rate, skin_rate, batt_rate, stale_sensor_count) =
            if let Ok(mut sl) = self.slopes.lock() {
                let (cr, cs) = sl
                    .cpu
                    .update_with_context(cpu_valid, cpu_max_c, now_ms, ctx_cpu, ctx_watts);
                let (gr, gs) = sl
                    .gpu
                    .update_with_context(gpu_valid, gpu_max_c, now_ms, ctx_cpu, ctx_watts);
                let (sr, ss) = sl
                    .skin
                    .update_with_context(skin_valid, skin_c, now_ms, ctx_cpu, ctx_watts);
                let (br, bs) = sl.battery.update_with_context(
                    battery_valid,
                    battery_c,
                    now_ms,
                    ctx_cpu,
                    ctx_watts,
                );
                let stale = (cs as u32) + (gs as u32) + (ss as u32) + (bs as u32);
                (cr, gr, sr, br, stale)
            } else {
                (0.0, 0.0, 0.0, 0.0, 0)
            };
        let max_heating_rate_c_per_s = [cpu_rate, gpu_rate, skin_rate, batt_rate]
            .into_iter()
            .fold(0.0_f32, f32::max);

        // Stage 2A: Predictive 35% per-tick thermal taper is removed.
        // Thermal safety is governed solely by the independent ThermalSupervisor.
        let predictive_taper_active = false;
        let thermal_taper_scale = 1.0_f64;

        let mut cooling_reasons = Vec::new();
        for (cdev, label) in &self.cooling_devices {
            if let Ok(raw) = fs::read_to_string(cdev) {
                if let Ok(state) = raw.trim().parse::<u32>() {
                    if state > 0 {
                        cooling_reasons.push(format!("{}={}", label, state));
                    }
                }
            }
        }
        let compute_cooling_active = !cooling_reasons.is_empty();

        if gpu_thermal_pwrlevel > 0 {
            cooling_reasons.push(format!("kgsl_thermal_pwrlevel={}", gpu_thermal_pwrlevel));
        }

        // Informational check: record when policy0/policy4 scaling_max_freq sits below hardware max
        // (e.g. userspace mi_thermald throttling). Diagnostic only; never triggers Emergency Brake.
        let mut vendor_cap_reasons = Vec::new();
        for (policy, label) in [("policy0", "little"), ("policy4", "big")] {
            let info_p = format!(
                "/sys/devices/system/cpu/cpufreq/{}/cpuinfo_max_freq",
                policy
            );
            let scal_p = format!(
                "/sys/devices/system/cpu/cpufreq/{}/scaling_max_freq",
                policy
            );
            if let (Ok(info_s), Ok(scal_s)) =
                (fs::read_to_string(info_p), fs::read_to_string(scal_p))
            {
                if let (Ok(info_khz), Ok(scal_khz)) =
                    (info_s.trim().parse::<u64>(), scal_s.trim().parse::<u64>())
                {
                    if info_khz > 0 && scal_khz > 0 && scal_khz < info_khz {
                        vendor_cap_reasons.push(format!(
                            "{}_max_capped={}MHz/{}MHz",
                            label,
                            scal_khz / 1000,
                            info_khz / 1000
                        ));
                    }
                }
            }
        }

        let usb_online = fs::read_to_string("/sys/class/power_supply/usb/online")
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
            .map(|v| v == 1);

        let sup_decision = if let Ok(mut sup) = self.supervisor.lock() {
            sup.evaluate(
                SupervisorInput {
                    now_ms,
                    cpu_valid,
                    cpu_c: cpu_max_c,
                    gpu_valid,
                    gpu_c: gpu_max_c,
                    skin_valid,
                    skin_c,
                    battery_valid,
                    battery_c,
                    compute_cooling_active,
                    gpu_thermal_pwrlevel,
                },
                thermal_cfg,
            )
        } else {
            Default::default()
        };

        // Preserve last known reading when a domain is temporarily unreadable (Estimated/Stale)
        // while keeping freshness metadata honest in `domain_freshness`.
        let (eff_cpu_c, eff_gpu_c, eff_skin_c, eff_batt_c) = if let Ok(sup) = self.supervisor.lock()
        {
            (
                if cpu_valid {
                    cpu_max_c
                } else {
                    sup.cpu.last_value_c.unwrap_or(0.0)
                },
                if gpu_valid {
                    gpu_max_c
                } else {
                    sup.gpu.last_value_c.unwrap_or(0.0)
                },
                if skin_valid {
                    skin_c
                } else {
                    sup.skin.last_value_c.unwrap_or(0.0)
                },
                if battery_valid {
                    battery_c
                } else {
                    sup.battery.last_value_c.unwrap_or(0.0)
                },
            )
        } else {
            (cpu_max_c, gpu_max_c, skin_c, battery_c)
        };

        // Derive confidence from mandatory-domain freshness bands.
        // 120s unchanged heuristic is diagnostic `Estimated` only — never `Stale` or Emergency.
        let sensor_confidence = if !sup_decision.unavailable_domains.is_empty() {
            MetricConfidence::Unavailable
        } else if sup_decision.startup_grace_active
            || !sup_decision.stale_domains.is_empty()
            || invalid_sensor_count > 0
            || stale_sensor_count > 0
            || sup_decision.unchanged_diagnostic_count > 0
            || sup_decision
                .domain_freshness
                .iter()
                .any(|f| f.state != SensorFreshnessState::Fresh)
        {
            MetricConfidence::Estimated
        } else {
            MetricConfidence::Measured
        };

        let thermal_stage = if sup_decision.emergency_brake_active {
            ThermalStage::HardThermalLimited
        } else {
            ThermalStage::Nominal
        };

        ThermalTelemetry {
            cpu_max_c: eff_cpu_c,
            cpu_max_sensor,
            gpu_max_c: eff_gpu_c,
            skin_c: eff_skin_c,
            battery_c: eff_batt_c,
            battery_level_pct,
            battery_status,
            battery_current_ua,
            usb_online,
            thermal_throttling_active: compute_cooling_active,
            active_cooling_reasons: cooling_reasons,
            vendor_cap_reasons,
            sensor_confidence,
            invalid_sensor_count,
            missing_critical_domains,
            thermal_taper_scale,
            max_heating_rate_c_per_s,
            predictive_taper_active,
            battery_voltage_uv,
            battery_watts,
            battery_power_dir,
            thermal_stage,
            stage2_supported: false,
            stale_sensor_count: stale_sensor_count.max(sup_decision.unchanged_diagnostic_count),
            supervisor_state: sup_decision.supervisor_state,
            startup_grace_active: sup_decision.startup_grace_active,
            emergency_brake_active: sup_decision.emergency_brake_active,
            emergency_reasons: sup_decision.emergency_reasons,
            warning_domains: sup_decision.warning_domains,
            stale_domains: sup_decision.stale_domains,
            unavailable_domains: sup_decision.unavailable_domains,
            release_blockers: sup_decision.release_blockers,
            domain_freshness: sup_decision.domain_freshness,
            optional_dplus_blocked: sup_decision.optional_dplus_blocked,
            boost_escalation_frozen: sup_decision.boost_escalation_frozen,
        }
    }
}
