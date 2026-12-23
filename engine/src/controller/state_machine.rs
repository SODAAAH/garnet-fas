use crate::config::{HardwareConfig, ProfileTuning, ThermalConfig};
use crate::controller::classifier::evaluate_bottleneck_signals_with_threshold;
use crate::cpu::core_ctl::SiliconOppCalibration;
use crate::types::{
    ActuationPlan, BottleneckClass, BottleneckSignals, ControlLawMode,
    ControllerState, CpuTelemetry, FasProfile, FrameMetrics, GpuTelemetry, MetricConfidence,
    OperatingMode, ThermalStage, ThermalTelemetry, ThermalZone,
};

/// Returns `true` when any temperature domain crosses its Zone 1 (`ThermalGuard`) warning threshold.
pub fn evaluate_thermal_guard_entry(
    thermal: &ThermalTelemetry,
    thermal_cfg: &ThermalConfig,
) -> bool {
    thermal.cpu_max_c >= thermal_cfg.cpu_warn_temp_c
        || thermal.gpu_max_c >= thermal_cfg.gpu_warn_temp_c
        || thermal.skin_c >= thermal_cfg.skin_warn_temp_c
        || thermal.battery_c >= thermal_cfg.battery_warn_temp_c
}

/// Single shared source of truth for `ThermalGuard` (Zone 1) exit blockers.
/// Returns every domain currently blocking exit from `ThermalGuard` back to `Normal`
/// using split silicon/chassis warning hysteresis.
pub fn evaluate_thermal_guard_blockers(
    thermal: &ThermalTelemetry,
    thermal_cfg: &ThermalConfig,
) -> Vec<&'static str> {
    let mut blockers = Vec::new();
    if thermal.cpu_max_c > (thermal_cfg.cpu_warn_temp_c - thermal_cfg.silicon_hysteresis_c) {
        blockers.push("cpu");
    }
    if thermal.gpu_max_c > (thermal_cfg.gpu_warn_temp_c - thermal_cfg.silicon_hysteresis_c) {
        blockers.push("gpu");
    }
    if thermal.skin_c > (thermal_cfg.skin_warn_temp_c - thermal_cfg.chassis_hysteresis_c) {
        blockers.push("skin");
    }
    if thermal.battery_c > (thermal_cfg.battery_warn_temp_c - thermal_cfg.chassis_hysteresis_c) {
        blockers.push("battery");
    }
    blockers
}

/// Single shared source of truth for `ThermalLimited` (Zone 2) recovery blockers.
/// Returns every domain/condition currently blocking exit from `ThermalLimited` using
/// critical thresholds with split silicon/chassis critical hysteresis plus unconditional
/// hardware/sensor protection gates. `hw_thermal_throttled` / `vendor_cap_reasons` are
/// deliberately excluded.
pub fn evaluate_thermal_recovery_blockers(
    thermal: &ThermalTelemetry,
    gpu: &GpuTelemetry,
    thermal_cfg: &ThermalConfig,
) -> Vec<&'static str> {
    let mut blockers = Vec::new();
    if thermal.thermal_throttling_active {
        blockers.push("thermal_throttling_active");
    }
    if gpu.thermal_pwrlevel != 0 {
        blockers.push("gpu_thermal_pwrlevel");
    }
    if thermal.sensor_confidence == MetricConfidence::Unavailable
        || !thermal.unavailable_domains.is_empty()
    {
        blockers.push("sensor_confidence_unavailable");
    }
    if !thermal.stale_domains.is_empty() {
        blockers.push("mandatory_sensor_stale");
    }
    for b in &thermal.release_blockers {
        if b.starts_with("release_dwell:") {
            blockers.push("release_dwell");
            break;
        }
    }
    if thermal.cpu_max_c
        > (thermal_cfg.cpu_critical_temp_c - thermal_cfg.silicon_critical_hysteresis_c)
    {
        blockers.push("cpu");
    }
    if thermal.gpu_max_c
        > (thermal_cfg.gpu_critical_temp_c - thermal_cfg.silicon_critical_hysteresis_c)
    {
        blockers.push("gpu");
    }
    if thermal.skin_c > (thermal_cfg.skin_critical_temp_c - thermal_cfg.chassis_critical_hysteresis_c)
    {
        blockers.push("skin");
    }
    if thermal.battery_c
        > (thermal_cfg.battery_critical_temp_c - thermal_cfg.chassis_critical_hysteresis_c)
    {
        blockers.push("battery");
    }
    blockers
}

/// Computes the Zone 1 (`ThermalGuard`) upper cap on FAS's own `uclamp.min` boost floor.
/// `thermal_guard_min_uclamp` is the lower bound of the calculated cap, NOT a minimum
/// floor applied to PID requests.
pub fn compute_thermal_guard_cap(thermal: &ThermalTelemetry, thermal_cfg: &ThermalConfig) -> u32 {
    let p_domain = |temp: f64, warn: f64, crit: f64| -> f64 {
        let span = (crit - warn).max(0.1);
        ((temp - warn) / span).clamp(0.0, 1.0)
    };
    let p_cpu = p_domain(
        thermal.cpu_max_c,
        thermal_cfg.cpu_warn_temp_c,
        thermal_cfg.cpu_critical_temp_c,
    );
    let p_gpu = p_domain(
        thermal.gpu_max_c,
        thermal_cfg.gpu_warn_temp_c,
        thermal_cfg.gpu_critical_temp_c,
    );
    let p_skin = p_domain(
        thermal.skin_c,
        thermal_cfg.skin_warn_temp_c,
        thermal_cfg.skin_critical_temp_c,
    );
    let p_battery = p_domain(
        thermal.battery_c,
        thermal_cfg.battery_warn_temp_c,
        thermal_cfg.battery_critical_temp_c,
    );
    let p_guard = p_cpu.max(p_gpu).max(p_skin).max(p_battery);
    let guard_high = thermal_cfg.thermal_guard_max_uclamp;
    let guard_low = thermal_cfg.thermal_guard_min_uclamp.min(guard_high);
    (guard_high as f64 - p_guard * (guard_high - guard_low) as f64)
        .round()
        .clamp(guard_low as f64, guard_high as f64) as u32
}

#[derive(Debug, Clone)]
pub struct ControllerDecision {
    pub state: ControllerState,
    pub bottleneck: BottleneckClass,
    pub bottleneck_signals: BottleneckSignals,
    pub actuation: ActuationPlan,
}

/// Asymmetric ADPF-grade PID controller with deadband, conditional anti-windup,
/// decoupled Teamfight Jank Surge, and SM7435 OPP capacity snapping.
#[derive(Debug, Clone, Default)]
pub struct AdpfPidController {
    pub integral: f32,
    pub prev_error: f32,
    pub jank_surge: f32,
    pub last_snapped_uclamp: u32,
    pub last_tick_ms: Option<u64>,
    pub last_frame_ms: Option<f64>,
    pub filtered_deriv: f64,
    severe_drop_streak: u32,
}

impl AdpfPidController {
    pub fn reset(&mut self) {
        self.integral = 0.0;
        self.prev_error = 0.0;
        self.jank_surge = 0.0;
        self.last_snapped_uclamp = 0;
        self.last_tick_ms = None;
        self.last_frame_ms = None;
        self.filtered_deriv = 0.0;
        self.severe_drop_streak = 0;
    }

    /// Freeze positive integral accumulation without wiping existing baseline.
    pub fn freeze_positive_integral(&mut self) {
        if self.prev_error > 0.0 {
            self.prev_error = 0.0;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        now_ms: u64,
        frame_ms: f64,
        budget_ms: f64,
        fast_missed_ratio: f64,
        fast_p99_ms: f64,
        miss_threshold: f64,
        sensitivity: f64,
        effective_max_uclamp: u32,
        max_uclamp_for_tier: u32,
        good_streak: u32,
        recover_windows: u32,
        gpu_bound: bool,
        opp: &SiliconOppCalibration,
    ) -> (u32, u32, u32) {
        let safe_budget = budget_ms.max(1.0);
        // Dimensionless sensitivity scale (uclamp per fractional frame-time error), not seconds.
        let sens = sensitivity.clamp(0.1, 1.0);
        let max_u = effective_max_uclamp.min(1024);

        // Elapsed dt_s with long-pause guard (> 5_000 ms treated as fresh tick)
        let (is_fresh, dt_s, r_k) = match self.last_tick_ms {
            Some(prev) if now_ms > prev && now_ms - prev <= 5_000 => {
                let dt = ((now_ms - prev) as f64 / 1000.0).clamp(0.2, 1.25);
                let r = (dt / 0.5).clamp(0.4, 2.5);
                (false, dt, r)
            }
            _ => (true, 0.5, 1.0),
        };

        // 1. Continuous soft deadband (0.35 ms) normalized by raw target frame budget
        let d_raw = frame_ms - safe_budget;
        let d_eff = if d_raw.abs() <= 0.35 {
            0.0
        } else {
            d_raw.signum() * (d_raw.abs() - 0.35)
        };
        let e_k = d_eff / safe_budget;
        self.prev_error = e_k as f32;

        // 2. Asymmetric gains: fast attack on late frames, gentle bleed on early frames
        let kp0 = 340.0 * sens;
        let ki0 = 140.0 * sens;
        let kd0 = 90.0 * sens;
        let (k_p, k_i) = if e_k > 0.0 {
            (kp0, ki0)
        } else {
            (kp0 / 3.5, ki0 / 4.0)
        };

        // 3. Filtered derivative-on-measurement (no target-switch kick, gain applied once)
        let raw_d = if !is_fresh {
            if let Some(prev_f) = self.last_frame_ms {
                (frame_ms - prev_f) / (safe_budget * r_k)
            } else {
                0.0
            }
        } else {
            0.0
        };
        let alpha_d = 1.0 - (-dt_s / 0.8).exp();
        self.filtered_deriv = alpha_d * raw_d + (1.0 - alpha_d) * self.filtered_deriv;
        let k_d = if self.filtered_deriv > 0.0 {
            kd0
        } else {
            kd0 / 3.0
        };
        let d_term = k_d * self.filtered_deriv;

        // 4. Conditional anti-windup + dt-normalized integral and deadband decay
        if e_k == 0.0 && good_streak >= recover_windows {
            self.integral = (self.integral as f64 * 0.90_f64.powf(r_k)) as f32;
            if self.integral < 24.0 {
                self.integral = 0.0;
            }
        } else {
            let at_ceiling = max_u > 0 && self.last_snapped_uclamp >= max_u;
            let delta_i = k_i * e_k * r_k;
            if !(delta_i > 0.0 && (at_ceiling || gpu_bound)) {
                self.integral = (self.integral as f64 + delta_i).clamp(0.0, max_u as f64) as f32;
            }
        }

        // 5. Decoupled heuristic teamfight jank surge (outside integral; suppressed when GPU-bound)
        let severe_drop =
            fast_missed_ratio >= (miss_threshold * 2.5) || fast_p99_ms >= (safe_budget * 1.35);
        if severe_drop && !gpu_bound {
            self.severe_drop_streak = self.severe_drop_streak.saturating_add(1);
            if self.severe_drop_streak >= 2 {
                self.jank_surge = (self.jank_surge as f64 + 180.0 * sens).min(240.0) as f32;
            }
        } else {
            self.severe_drop_streak = 0;
            self.jank_surge = (self.jank_surge as f64 * 0.85_f64.powf(r_k)) as f32;
            if self.jank_surge < 12.0 {
                self.jank_surge = 0.0;
            }
        }

        let p_term = k_p * e_k;
        let raw = (self.integral as f64 + p_term + d_term + self.jank_surge as f64)
            .clamp(0.0, max_u as f64)
            .round() as u32;
        let snapped = opp.snap_to_opp(raw, self.last_snapped_uclamp, max_u);
        self.last_snapped_uclamp = snapped;
        self.last_tick_ms = Some(now_ms);
        self.last_frame_ms = Some(frame_ms);

        let derived_tier = if snapped == 0 {
            0
        } else {
            (((snapped as f32 / max_uclamp_for_tier.max(1) as f32) * 4.0).ceil() as u32).clamp(1, 4)
        };
        (snapped, raw, derived_tier)
    }
}

pub struct FasController {
    state: ControllerState,
    thermal_zone: ThermalZone,
    bad_streak: u32,
    good_streak: u32,
    last_step_ms: u64,
    uclamp_tier: u32, // 0..4
    gpu_opp_boost_steps: usize,
    big_min_cpus: u32,
    in_error_safe_mode: bool,
    single_core_sat_pct: f64,
    enable_anti_bounce_hold: bool,
    placement_hold_ms: u64,
    anti_bounce_until_ms: u64,
    effective_profile: FasProfile,
    per_game_override_active: bool,
    control_mode: ControlLawMode,
    pid: AdpfPidController,
    had_active_boost: bool,
    opp_calibration: SiliconOppCalibration,
    lite_mode: bool,
    coupled_gpu_eligible: bool,
    kgsl_floor_available: bool,
    discovered_gpu_opps_hz: Vec<u64>,
    /// Stage 3 producer-gated observation integrity: prevents duplicate/out-of-order integration.
    last_obs_seq: Option<u64>,
    last_obs_ts_ms: Option<u64>,
    pub duplicate_obs_rejected_count: u64,
    pub out_of_order_obs_rejected_count: u64,
}

impl Default for FasController {
    fn default() -> Self {
        Self {
            state: ControllerState::Idle,
            thermal_zone: ThermalZone::Normal,
            bad_streak: 0,
            good_streak: 0,
            last_step_ms: 0,
            uclamp_tier: 0,
            gpu_opp_boost_steps: 0,
            big_min_cpus: 2,
            in_error_safe_mode: false,
            single_core_sat_pct: 88.0,
            enable_anti_bounce_hold: true,
            placement_hold_ms: 8000,
            anti_bounce_until_ms: 0,
            effective_profile: FasProfile::Gaming,
            per_game_override_active: false,
            control_mode: ControlLawMode::AdpfPid,
            pid: AdpfPidController::default(),
            had_active_boost: false,
            opp_calibration: SiliconOppCalibration::default(),
            lite_mode: false,
            coupled_gpu_eligible: false,
            kgsl_floor_available: false,
            discovered_gpu_opps_hz: Vec::new(),
            last_obs_seq: None,
            last_obs_ts_ms: None,
            duplicate_obs_rejected_count: 0,
            out_of_order_obs_rejected_count: 0,
        }
    }
}

impl FasController {
    pub fn set_single_core_sat_pct(&mut self, pct: f64) {
        self.single_core_sat_pct = pct.clamp(50.0, 100.0);
    }

    pub fn set_anti_bounce_hold(&mut self, enabled: bool) {
        self.enable_anti_bounce_hold = enabled;
        if !enabled {
            self.anti_bounce_until_ms = 0;
        }
    }

    pub fn set_placement_hold_ms(&mut self, ms: u64) {
        self.placement_hold_ms = ms.clamp(1000, 30_000);
    }

    pub fn set_control_mode(&mut self, mode: ControlLawMode) {
        if self.control_mode != mode {
            self.control_mode = mode;
            self.pid.reset();
        }
    }

    pub fn set_opp_calibration(&mut self, opp: SiliconOppCalibration) {
        self.opp_calibration = opp;
    }

    pub fn set_lite_mode(&mut self, lite: bool) {
        self.lite_mode = lite;
    }

    pub fn set_coupled_gpu_context(
        &mut self,
        eligible: bool,
        kgsl_floor_available: bool,
        discovered_opps_hz: Vec<u64>,
    ) {
        self.coupled_gpu_eligible = eligible;
        self.kgsl_floor_available = kgsl_floor_available;
        self.discovered_gpu_opps_hz = discovered_opps_hz;
    }

    pub fn pid_state(&self) -> &AdpfPidController {
        &self.pid
    }

    pub fn set_effective_context(&mut self, profile: FasProfile, per_game_override_active: bool) {
        self.effective_profile = profile;
        self.per_game_override_active = per_game_override_active;
    }

    pub fn set_error_safe_mode(&mut self, active: bool) {
        self.in_error_safe_mode = active;
        if active {
            self.reset_actuation();
            self.anti_bounce_until_ms = 0;
            self.state = ControllerState::ErrorSafeMode;
        }
    }

    pub fn reset_to_idle(&mut self) {
        self.reset_actuation();
        self.bad_streak = 0;
        self.good_streak = 0;
        self.anti_bounce_until_ms = 0;
        self.thermal_zone = ThermalZone::Normal;
        self.last_obs_seq = None;
        self.last_obs_ts_ms = None;
        self.state = ControllerState::Idle;
    }

    fn reset_actuation(&mut self) {
        self.uclamp_tier = 0;
        self.gpu_opp_boost_steps = 0;
        self.big_min_cpus = 2;
        self.pid.reset();
        self.had_active_boost = false;
    }

    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        now_ms: u64,
        mode: OperatingMode,
        game_active: bool,
        game_monitoring_only: bool,
        tuning: &ProfileTuning,
        thermal_cfg: &ThermalConfig,
        hw_cfg: &HardwareConfig,
        frame: &FrameMetrics,
        cpu: &CpuTelemetry,
        gpu: &GpuTelemetry,
        thermal: &ThermalTelemetry,
    ) -> ControllerDecision {
        let effective_mode = if mode == OperatingMode::Disabled {
            OperatingMode::Disabled
        } else if game_monitoring_only {
            OperatingMode::MonitoringOnly
        } else {
            mode
        };

        if self.in_error_safe_mode {
            return ControllerDecision {
                state: ControllerState::ErrorSafeMode,
                bottleneck: BottleneckClass::Unknown,
                bottleneck_signals: BottleneckSignals::default(),
                actuation: ActuationPlan {
                    reason: "error_safe_mode".to_string(),
                    explanation: "Error safe mode active; hardware controls restored".to_string(),
                    effective_mode,
                    effective_profile: self.effective_profile,
                    per_game_override_active: self.per_game_override_active,
                    thermal_taper_scale: thermal.thermal_taper_scale,
                    ..Default::default()
                },
            };
        }

        if mode == OperatingMode::Disabled || !game_active {
            self.reset_to_idle();
            let explanation = if mode == OperatingMode::Disabled {
                "Garnet FAS is disabled"
            } else {
                "No valid foreground game was detected"
            };
            return ControllerDecision {
                state: ControllerState::Idle,
                bottleneck: BottleneckClass::Unknown,
                bottleneck_signals: BottleneckSignals::default(),
                actuation: ActuationPlan {
                    reason: "idle".to_string(),
                    explanation: explanation.to_string(),
                    effective_mode,
                    effective_profile: self.effective_profile,
                    per_game_override_active: self.per_game_override_active,
                    thermal_taper_scale: thermal.thermal_taper_scale,
                    predictive_taper_active: thermal.predictive_taper_active,
                    control_mode: self.control_mode,
                    ..Default::default()
                },
            };
        }

        // Stage 3 — 8.33 ms 120 Hz reference only when actual target/display refresh supports 120 Hz.
        let mut effective_target = if frame.effective_target_fps > 0 && frame.target_fps > 0 {
            frame.effective_target_fps.min(frame.target_fps)
        } else if frame.effective_target_fps > 0 {
            frame.effective_target_fps
        } else {
            frame.target_fps.max(1)
        };
        if frame.display_refresh_valid && frame.display_refresh_hz > 0.0 {
            let hz_cap = frame.display_refresh_hz.round().max(1.0) as u32;
            effective_target = effective_target.min(hz_cap);
        }
        let mut frame_for_ctrl = frame.clone();
        frame_for_ctrl.target_fps = effective_target;

        let (bottleneck, bottleneck_signals) = evaluate_bottleneck_signals_with_threshold(
            &frame_for_ctrl,
            cpu,
            gpu,
            thermal,
            thermal_cfg,
            tuning.sensitivity,
            self.single_core_sat_pct,
        );

        if mode == OperatingMode::MonitoringOnly || game_monitoring_only {
            self.reset_actuation();
            self.anti_bounce_until_ms = 0;
            let mut recovery_blockers = Vec::new();
            let mut guard_blockers = Vec::new();
            if bottleneck == BottleneckClass::ThermalLimited {
                self.thermal_zone = ThermalZone::ThermalLimited;
                self.state = ControllerState::ThermalLimited;
                recovery_blockers = evaluate_thermal_recovery_blockers(thermal, gpu, thermal_cfg)
                    .into_iter()
                    .map(str::to_string)
                    .collect();
            } else if self.thermal_zone == ThermalZone::ThermalLimited {
                let blockers = evaluate_thermal_recovery_blockers(thermal, gpu, thermal_cfg);
                if !blockers.is_empty() {
                    self.state = ControllerState::ThermalLimited;
                    recovery_blockers = blockers.into_iter().map(str::to_string).collect();
                } else {
                    let ge = evaluate_thermal_guard_entry(thermal, thermal_cfg);
                    let gb = evaluate_thermal_guard_blockers(thermal, thermal_cfg);
                    if ge || !gb.is_empty() {
                        self.thermal_zone = ThermalZone::ThermalGuard;
                        guard_blockers = gb.into_iter().map(str::to_string).collect();
                    } else {
                        self.thermal_zone = ThermalZone::Normal;
                    }
                    self.state = ControllerState::Observing;
                }
            } else {
                let ge = evaluate_thermal_guard_entry(thermal, thermal_cfg);
                let gb = evaluate_thermal_guard_blockers(thermal, thermal_cfg);
                if self.thermal_zone == ThermalZone::ThermalGuard {
                    if gb.is_empty() {
                        self.thermal_zone = ThermalZone::Normal;
                    } else {
                        guard_blockers = gb.into_iter().map(str::to_string).collect();
                    }
                } else if ge {
                    self.thermal_zone = ThermalZone::ThermalGuard;
                    guard_blockers = gb.into_iter().map(str::to_string).collect();
                }
                self.state = ControllerState::Observing;
            }
            let explanation = if game_monitoring_only && mode == OperatingMode::Adaptive {
                "Game is configured for Monitor Only (per-game override)".to_string()
            } else {
                "Global Monitor Only mode active (zero hardware writes)".to_string()
            };
            return ControllerDecision {
                state: self.state,
                bottleneck,
                bottleneck_signals,
                actuation: ActuationPlan {
                    reason: "monitoring_only".to_string(),
                    explanation,
                    effective_mode,
                    effective_profile: self.effective_profile,
                    per_game_override_active: self.per_game_override_active,
                    thermal_taper_scale: thermal.thermal_taper_scale,
                    thermal_zone: self.thermal_zone,
                    thermal_recovery_blockers: recovery_blockers,
                    thermal_guard_blockers: guard_blockers,
                    ..Default::default()
                },
            };
        }

        // Zone 2 (ThermalLimited / Emergency Brake): unconditional safety override.
        if bottleneck == BottleneckClass::ThermalLimited || thermal.emergency_brake_active {
            let mut blockers: Vec<String> = if !thermal.release_blockers.is_empty() {
                thermal.release_blockers.clone()
            } else {
                evaluate_thermal_recovery_blockers(thermal, gpu, thermal_cfg)
                    .into_iter()
                    .map(str::to_string)
                    .collect()
            };
            if blockers.is_empty() {
                blockers = evaluate_thermal_recovery_blockers(thermal, gpu, thermal_cfg)
                    .into_iter()
                    .map(str::to_string)
                    .collect();
            }
            self.reset_actuation();
            self.bad_streak = 0;
            self.good_streak = 0;
            self.anti_bounce_until_ms = 0;
            self.thermal_zone = ThermalZone::ThermalLimited;
            self.state = ControllerState::ThermalLimited;
            return ControllerDecision {
                state: self.state,
                bottleneck: BottleneckClass::ThermalLimited,
                bottleneck_signals,
                actuation: ActuationPlan {
                    reason: "thermal_limited_release".to_string(),
                    explanation: if thermal.sensor_confidence == MetricConfidence::Unavailable {
                        "Thermal sensors unavailable; safety release active".to_string()
                    } else {
                        "Emergency Thermal Brake active; owned controls released".to_string()
                    },
                    effective_mode,
                    effective_profile: self.effective_profile,
                    per_game_override_active: self.per_game_override_active,
                    thermal_taper_scale: 1.0,
                    thermal_zone: ThermalZone::ThermalLimited,
                    thermal_recovery_blockers: blockers,
                    thermal_supervisor_state: thermal.supervisor_state,
                    emergency_brake_active: true,
                    optional_dplus_blocked: true,
                    boost_escalation_frozen: true,
                    ..Default::default()
                },
            };
        }

        // Startup grace: remain Observing with zero actuation and no boost escalation.
        if thermal.startup_grace_active {
            self.reset_actuation();
            self.bad_streak = 0;
            self.anti_bounce_until_ms = 0;
            self.state = ControllerState::Observing;
            return ControllerDecision {
                state: self.state,
                bottleneck: BottleneckClass::Unknown,
                bottleneck_signals,
                actuation: ActuationPlan {
                    reason: "thermal_startup_grace".to_string(),
                    explanation: "Thermal supervisor startup grace (Observing; zero actuation)"
                        .to_string(),
                    effective_mode,
                    effective_profile: self.effective_profile,
                    per_game_override_active: self.per_game_override_active,
                    thermal_taper_scale: 1.0,
                    thermal_zone: self.thermal_zone,
                    thermal_supervisor_state: thermal.supervisor_state,
                    emergency_brake_active: false,
                    optional_dplus_blocked: true,
                    boost_escalation_frozen: true,
                    ..Default::default()
                },
            };
        }

        // Zone 2 hysteresis out of ThermalLimited: all critical domains + HW/sensor gates must clear.
        if self.state == ControllerState::ThermalLimited
            || self.thermal_zone == ThermalZone::ThermalLimited
        {
            let blockers = evaluate_thermal_recovery_blockers(thermal, gpu, thermal_cfg);
            if !blockers.is_empty() {
                return ControllerDecision {
                    state: ControllerState::ThermalLimited,
                    bottleneck: BottleneckClass::ThermalLimited,
                    bottleneck_signals,
                    actuation: ActuationPlan {
                        reason: "thermal_hysteresis_hold".to_string(),
                        explanation: "Critical thermal protection is active (cooling hysteresis hold)"
                            .to_string(),
                        effective_mode,
                        effective_profile: self.effective_profile,
                        per_game_override_active: self.per_game_override_active,
                        thermal_taper_scale: thermal.thermal_taper_scale,
                        thermal_zone: ThermalZone::ThermalLimited,
                        thermal_recovery_blockers: blockers
                            .into_iter()
                            .map(str::to_string)
                            .collect(),
                        ..Default::default()
                    },
                };
            }
            // Zone 2 cleared: drop into ThermalGuard if Zone 1 entry or hold conditions are active,
            // otherwise Normal; controller exits into Observing until streaks trigger.
            let guard_enter = evaluate_thermal_guard_entry(thermal, thermal_cfg);
            let guard_blockers = evaluate_thermal_guard_blockers(thermal, thermal_cfg);
            self.thermal_zone = if guard_enter || !guard_blockers.is_empty() {
                ThermalZone::ThermalGuard
            } else {
                ThermalZone::Normal
            };
            self.state = ControllerState::Observing;
        } else {
            // Zone 0 <-> Zone 1 stateful hysteresis tracking (never triggers reset_actuation / restore_all).
            let guard_enter = evaluate_thermal_guard_entry(thermal, thermal_cfg);
            let guard_blockers = evaluate_thermal_guard_blockers(thermal, thermal_cfg);
            if self.thermal_zone == ThermalZone::ThermalGuard {
                if guard_blockers.is_empty() {
                    self.thermal_zone = ThermalZone::Normal;
                }
            } else if guard_enter {
                self.thermal_zone = ThermalZone::ThermalGuard;
            }
        }
        let active_guard_blockers: Vec<String> = if self.thermal_zone == ThermalZone::ThermalGuard {
            evaluate_thermal_guard_blockers(thermal, thermal_cfg)
                .into_iter()
                .map(str::to_string)
                .collect()
        } else {
            Vec::new()
        };
        // Warning thresholds (Zone 1 / ThermalGuard) are diagnostic telemetry and block optional
        // D+ escalation only — they never cap or reduce Condition C `uclamp.min`.
        let guard_cap_opt: Option<u32> = None;
        let optional_dplus_blocked = thermal.optional_dplus_blocked
            || self.thermal_zone == ThermalZone::ThermalGuard
            || !active_guard_blockers.is_empty();
        let boost_escalation_frozen = thermal.boost_escalation_frozen
            || !thermal.stale_domains.is_empty();

        // Stage 3 — Producer-gated observation integrity (`obs.seq` and `obs.ts_ms`).
        // Reject duplicate or out-of-order frames so PID never integrates the same observation twice.
        let obs_seq = frame.recent_frame_seq_end;
        let obs_ts_ms = frame.timestamp_ms;
        let is_duplicate_seq =
            obs_seq > 0 && self.last_obs_seq.map(|prev| obs_seq <= prev).unwrap_or(false);
        let is_out_of_order_ts =
            obs_ts_ms > 0 && self.last_obs_ts_ms.map(|prev| obs_ts_ms < prev).unwrap_or(false);
        if is_duplicate_seq || is_out_of_order_ts {
            if is_duplicate_seq {
                self.duplicate_obs_rejected_count =
                    self.duplicate_obs_rejected_count.saturating_add(1);
            }
            if is_out_of_order_ts {
                self.out_of_order_obs_rejected_count =
                    self.out_of_order_obs_rejected_count.saturating_add(1);
            }
            let held_uclamp = self.pid.last_snapped_uclamp;
            return ControllerDecision {
                state: self.state,
                bottleneck: BottleneckClass::Unknown,
                bottleneck_signals,
                actuation: ActuationPlan {
                    target_uclamp_min: held_uclamp,
                    requested_uclamp_min: held_uclamp,
                    applied_uclamp_min: held_uclamp,
                    big_min_cpus: self.big_min_cpus.clamp(2, 4),
                    reason: if is_duplicate_seq {
                        "stale_duplicate_obs_seq".to_string()
                    } else {
                        "out_of_order_obs_ts".to_string()
                    },
                    explanation: "Duplicate or out-of-order observation rejected; PID state held"
                        .to_string(),
                    effective_mode,
                    effective_profile: self.effective_profile,
                    per_game_override_active: self.per_game_override_active,
                    thermal_taper_scale: 1.0,
                    thermal_zone: self.thermal_zone,
                    thermal_guard_blockers: active_guard_blockers,
                    thermal_supervisor_state: thermal.supervisor_state,
                    emergency_brake_active: thermal.emergency_brake_active,
                    optional_dplus_blocked,
                    boost_escalation_frozen: true,
                    control_mode: self.control_mode,
                    ..Default::default()
                },
            };
        }
        if obs_seq > 0 {
            self.last_obs_seq = Some(obs_seq);
        }
        if obs_ts_ms > 0 {
            self.last_obs_ts_ms = Some(obs_ts_ms);
        }

        // Stage 3 — Explicit arbitration priority #4: scene validity gate.
        // Unknown and Transitioning MUST NEVER initiate CPU boost escalation.
        if matches!(
            frame.scene_state,
            crate::types::SceneState::Transitioning | crate::types::SceneState::Unknown
        ) {
            let is_transitioning = frame.scene_state == crate::types::SceneState::Transitioning;
            self.reset_actuation();
            self.bad_streak = 0;
            self.anti_bounce_until_ms = 0;
            self.state = ControllerState::Observing;
            return ControllerDecision {
                state: self.state,
                bottleneck: BottleneckClass::Unknown,
                bottleneck_signals,
                actuation: ActuationPlan {
                    reason: if is_transitioning {
                        "scene_transitioning".to_string()
                    } else {
                        "scene_unknown".to_string()
                    },
                    explanation: if is_transitioning {
                        "Scene transitioning; boost escalation blocked".to_string()
                    } else {
                        "Scene state unknown; boost escalation blocked".to_string()
                    },
                    effective_mode,
                    effective_profile: self.effective_profile,
                    per_game_override_active: self.per_game_override_active,
                    thermal_taper_scale: 1.0,
                    thermal_zone: self.thermal_zone,
                    thermal_guard_blockers: active_guard_blockers,
                    thermal_supervisor_state: thermal.supervisor_state,
                    optional_dplus_blocked: true,
                    boost_escalation_frozen: true,
                    control_mode: self.control_mode,
                    ..Default::default()
                },
            };
        }

        // Stale-frame / static session decay (Part 9.3)
        if frame.static_session || frame.static_screen {
            self.reset_actuation();
            self.bad_streak = 0;
            self.good_streak = 0;
            self.anti_bounce_until_ms = 0;
            self.state = ControllerState::Observing;
            return ControllerDecision {
                state: self.state,
                bottleneck: BottleneckClass::Stable,
                bottleneck_signals,
                actuation: ActuationPlan {
                    reason: "static_session_decay".to_string(),
                    explanation: "Session is static/paused (<3 new frames in 2s); boosts released"
                        .to_string(),
                    effective_mode,
                    effective_profile: self.effective_profile,
                    per_game_override_active: self.per_game_override_active,
                    thermal_taper_scale: thermal.thermal_taper_scale,
                    predictive_taper_active: thermal.predictive_taper_active,
                    control_mode: self.control_mode,
                    thermal_zone: self.thermal_zone,
                    thermal_guard_blockers: active_guard_blockers,
                    ..Default::default()
                },
            };
        }

        if bottleneck == BottleneckClass::Unknown {
            // An unsuccessful/stale observer must never leave elevated boosts pinned.
            self.reset_actuation();
            self.bad_streak = 0;
            self.anti_bounce_until_ms = 0;
            self.state = ControllerState::Observing;
            return ControllerDecision {
                state: self.state,
                bottleneck,
                bottleneck_signals,
                actuation: ActuationPlan {
                    reason: "observing_frames".to_string(),
                    explanation: "Frame observer confidence is insufficient".to_string(),
                    effective_mode,
                    effective_profile: self.effective_profile,
                    per_game_override_active: self.per_game_override_active,
                    thermal_taper_scale: thermal.thermal_taper_scale,
                    thermal_zone: self.thermal_zone,
                    thermal_guard_blockers: active_guard_blockers,
                    ..Default::default()
                },
            };
        }

        // Compute SM7435 workload routing flags (GPU TDP CPU-slash limiter removed in v4.0.0).
        let single_core_stall = cpu.single_core_saturated
            && cpu.big_util_pct < 70.0
            && !bottleneck_signals.gpu_saturated;
        let multi_core_stall = cpu.big_util_pct >= 72.0
            || cpu.total_util_pct >= 75.0
            || bottleneck == BottleneckClass::CombinedCpuGpu;
        let gpu_tdp_conserve = false;
        let gpu_bound_no_cpu_boost = bottleneck == BottleneckClass::GpuBound
            || bottleneck == BottleneckClass::MemoryOrBandwidthLimited;

        if frame.cap_locked {
            self.anti_bounce_until_ms = 0;
        }
        let lite_cap_factor = if self.lite_mode { 0.5 } else { 1.0 };

        // Cap-locked cadence guard uses DynamicTargetLadder (or effective_target <= 60 fallback)
        let cadence_cap = if frame.cap_locked || effective_target <= 60 {
            384
        } else {
            tuning.max_uclamp_min
        };
        let max_uclamp =
            ((tuning.max_uclamp_min.min(cadence_cap) as f64) * lite_cap_factor).round() as u32;
        // Stage 2A: Predictive 35% per-tick thermal taper removed; Condition C ceiling is untapered.
        let effective_max_uclamp = if boost_escalation_frozen {
            self.pid.last_snapped_uclamp.min(max_uclamp)
        } else {
            max_uclamp
        };

        let mut pid_snapped_uclamp: Option<u32> = None;
        let mut pid_raw_uclamp: Option<u32> = None;

        if self.control_mode == ControlLawMode::AdpfPid {
            if bottleneck == BottleneckClass::Stable {
                self.bad_streak = 0;
                self.good_streak = self.good_streak.saturating_add(1);
            } else {
                self.good_streak = 0;
                self.bad_streak = self.bad_streak.saturating_add(1);
            }

            let safe_target = effective_target.max(1) as f64;
            let budget_ms = (1000.0 / safe_target).max(1.0);
            let sens = tuning.sensitivity.clamp(0.1, 1.0);
            let miss_threshold = 0.08 - (sens * 0.05);
            let frame_ms = if frame.fast_sample_count > 0 && frame.fast_p95_frame_time_ms > 0.0 {
                frame.fast_p95_frame_time_ms
            } else if frame.avg_frame_time_ms > 0.0 {
                frame.avg_frame_time_ms
            } else {
                budget_ms
            };
            let fast_missed = if frame.fast_sample_count > 0 {
                frame.fast_missed_deadline_ratio
            } else {
                frame.missed_deadline_ratio
            };
            let fast_p99 = if frame.fast_sample_count > 0 {
                frame.fast_p99_frame_time_ms
            } else {
                frame.p99_frame_time_ms
            };

            let prev_uclamp = self.pid.last_snapped_uclamp;
            let (snapped_raw, raw_val, derived_tier_raw) = self.pid.step(
                now_ms,
                frame_ms,
                budget_ms,
                fast_missed,
                fast_p99,
                miss_threshold,
                sens,
                effective_max_uclamp,
                max_uclamp,
                self.good_streak,
                tuning.recover_windows,
                gpu_bound_no_cpu_boost,
                &self.opp_calibration,
            );
            // Only CpuBound / CombinedCpuGpu may escalate CPU uclamp.min.
            // GpuBound, MemoryOrBandwidthLimited, Unknown, and StaleHold never increase CPU boost.
            let allow_cpu_escalation = !boost_escalation_frozen
                && matches!(
                    bottleneck,
                    BottleneckClass::CpuBound | BottleneckClass::CombinedCpuGpu
                );
            let snapped = if !allow_cpu_escalation && snapped_raw > prev_uclamp {
                self.pid.last_snapped_uclamp = prev_uclamp;
                prev_uclamp
            } else {
                snapped_raw
            };
            let derived_tier = if snapped == 0 {
                0
            } else if snapped == snapped_raw {
                derived_tier_raw
            } else {
                (((snapped as f32 / max_uclamp.max(1) as f32) * 4.0).ceil() as u32).clamp(1, 4)
            };
            let raw = if allow_cpu_escalation {
                raw_val
            } else {
                raw_val.min(prev_uclamp)
            };
            let prev_had_boost = self.had_active_boost;
            self.uclamp_tier = derived_tier;
            pid_snapped_uclamp = Some(snapped);
            pid_raw_uclamp = Some(raw);

            if snapped > 0 {
                self.had_active_boost = true;
                self.anti_bounce_until_ms = 0;
            } else if prev_had_boost
                && self.enable_anti_bounce_hold
                && !frame.cap_locked
            {
                self.had_active_boost = false;
                self.anti_bounce_until_ms = now_ms.saturating_add(self.placement_hold_ms);
            } else {
                self.had_active_boost = false;
            }

            // Route big_min_cpus by SM7435 TDP class
            let cadence_big_cap = if frame.cap_locked || effective_target <= 60 {
                3.min(tuning.max_big_min_cpus).max(2)
            } else {
                tuning.max_big_min_cpus.clamp(2, 4)
            };
            if single_core_stall {
                self.big_min_cpus = 2;
            } else if multi_core_stall && snapped > 0 {
                let ratio = snapped as f32 / max_uclamp.max(1) as f32;
                let desired = if ratio >= 0.78 {
                    4
                } else if ratio >= 0.45 {
                    3
                } else {
                    2
                };
                self.big_min_cpus = desired.clamp(2, cadence_big_cap);
            } else if snapped == 0 {
                self.big_min_cpus = 2;
            } else {
                self.big_min_cpus = big_floor_for_tier(derived_tier, cadence_big_cap);
            }

            self.state = match bottleneck {
                BottleneckClass::Stable => {
                    // Smoothly decay GPU boost floor steps on sustained Stable recovery windows
                    // (matching DiscreteTiers decay behavior instead of pinning at 4).
                    let rec_win = tuning.recover_windows.max(1);
                    if self.gpu_opp_boost_steps > 0
                        && self.good_streak > 0
                        && self.good_streak.is_multiple_of(rec_win)
                    {
                        self.gpu_opp_boost_steps = self.gpu_opp_boost_steps.saturating_sub(1);
                    }
                    if snapped == 0 && self.gpu_opp_boost_steps == 0 {
                        ControllerState::Stable
                    } else {
                        ControllerState::Recovery
                    }
                }
                BottleneckClass::GpuBound => {
                    if self.gpu_opp_boost_steps < 4 {
                        self.gpu_opp_boost_steps += 1;
                    }
                    ControllerState::GpuRequest
                }
                BottleneckClass::CombinedCpuGpu => {
                    if self.gpu_opp_boost_steps < 4 {
                        self.gpu_opp_boost_steps += 1;
                    }
                    ControllerState::BalancedRequest
                }
                BottleneckClass::CpuBound => ControllerState::CpuRequest,
                BottleneckClass::MemoryOrBandwidthLimited
                | BottleneckClass::Unknown
                | BottleneckClass::ThermalLimited => ControllerState::Observing,
            };
        } else {
            // Legacy DiscreteTiers control law
            let cooldown_elapsed = now_ms.saturating_sub(self.last_step_ms) >= tuning.cooldown_ms;

            if bottleneck == BottleneckClass::Stable {
                self.bad_streak = 0;
                self.good_streak = self.good_streak.saturating_add(1);
                if self.good_streak >= tuning.recover_windows && cooldown_elapsed {
                    if self.uclamp_tier > 0 || self.gpu_opp_boost_steps > 0 || self.big_min_cpus > 2
                    {
                        let prev_tier = self.uclamp_tier;
                        self.uclamp_tier = self.uclamp_tier.saturating_sub(1);
                        self.gpu_opp_boost_steps = self.gpu_opp_boost_steps.saturating_sub(1);
                        self.big_min_cpus = self.big_min_cpus.min(big_floor_for_tier(
                            self.uclamp_tier,
                            tuning.max_big_min_cpus,
                        ));
                        self.last_step_ms = now_ms;
                        self.good_streak = 0;
                        if self.uclamp_tier == 0
                            && self.gpu_opp_boost_steps == 0
                            && self.big_min_cpus <= 2
                        {
                            self.state = ControllerState::Stable;
                            if self.enable_anti_bounce_hold
                                && prev_tier == 1
                                && !frame.cap_locked
                            {
                                self.anti_bounce_until_ms =
                                    now_ms.saturating_add(self.placement_hold_ms);
                            }
                        } else {
                            self.state = ControllerState::Recovery;
                        }
                    } else {
                        self.state = ControllerState::Stable;
                    }
                } else if self.uclamp_tier == 0
                    && self.gpu_opp_boost_steps == 0
                    && self.big_min_cpus <= 2
                {
                    self.state = ControllerState::Stable;
                }
            } else {
                self.good_streak = 0;
                self.bad_streak = self.bad_streak.saturating_add(1);
                self.anti_bounce_until_ms = 0;

                if self.bad_streak >= tuning.trigger_windows && cooldown_elapsed {
                    self.bad_streak = 0;
                    self.last_step_ms = now_ms;

                    let safe_target = effective_target.max(1) as f64;
                    let budget_ms = 1000.0 / safe_target;
                    let sens = tuning.sensitivity.clamp(0.1, 1.0);
                    let miss_threshold = 0.08 - (sens * 0.05);
                    let fast_missed = if frame.fast_sample_count > 0 {
                        frame.fast_missed_deadline_ratio
                    } else {
                        frame.missed_deadline_ratio
                    };
                    let fast_p99 = if frame.fast_sample_count > 0 {
                        frame.fast_p99_frame_time_ms
                    } else {
                        frame.p99_frame_time_ms
                    };
                    let severe_drop =
                        fast_missed >= (miss_threshold * 2.5) || fast_p99 >= (budget_ms * 1.6);
                    let allow_two_tier = severe_drop
                        && !boost_escalation_frozen
                        && frame.confidence == MetricConfidence::Measured;
                    let tier_step = if allow_two_tier { 2 } else { 1 };

                    match bottleneck {
                        BottleneckClass::CpuBound if !boost_escalation_frozen => {
                            self.uclamp_tier = (self.uclamp_tier + tier_step).min(4);
                            if single_core_stall {
                                self.big_min_cpus = 2;
                            } else if self.uclamp_tier >= 2 {
                                let target_floor =
                                    big_floor_for_tier(self.uclamp_tier, tuning.max_big_min_cpus);
                                self.big_min_cpus = self.big_min_cpus.max(target_floor);
                            }
                            self.state = ControllerState::CpuRequest;
                        }
                        BottleneckClass::GpuBound => {
                            if !boost_escalation_frozen && self.gpu_opp_boost_steps < 4 {
                                self.gpu_opp_boost_steps += 1;
                            }
                            // Never escalate CPU uclamp.min merely because GPU saturation exists.
                            self.state = ControllerState::GpuRequest;
                        }
                        BottleneckClass::CombinedCpuGpu if !boost_escalation_frozen => {
                            self.uclamp_tier = (self.uclamp_tier + tier_step).min(4);
                            if self.gpu_opp_boost_steps < 4 {
                                self.gpu_opp_boost_steps += 1;
                            }
                            let target_floor =
                                big_floor_for_tier(self.uclamp_tier, tuning.max_big_min_cpus)
                                    .max((self.big_min_cpus + 1).min(tuning.max_big_min_cpus));
                            self.big_min_cpus = self.big_min_cpus.max(target_floor);
                            self.state = ControllerState::BalancedRequest;
                        }
                        BottleneckClass::MemoryOrBandwidthLimited
                        | BottleneckClass::Stable
                        | BottleneckClass::ThermalLimited
                        | BottleneckClass::Unknown
                        | BottleneckClass::CpuBound
                        | BottleneckClass::CombinedCpuGpu => {}
                    }
                }
            }
        }

        let reason = format!(
            "{:?}_tier{}_gpu{}_big{}",
            self.state, self.uclamp_tier, self.gpu_opp_boost_steps, self.big_min_cpus
        );
        let actuation = self.build_plan(
            now_ms,
            tuning,
            effective_target,
            thermal_cfg,
            hw_cfg,
            thermal,
            effective_mode,
            bottleneck,
            &reason,
            frame.cap_locked,
            pid_snapped_uclamp,
            pid_raw_uclamp,
            single_core_stall,
            gpu_tdp_conserve,
            guard_cap_opt,
            active_guard_blockers,
            optional_dplus_blocked,
            boost_escalation_frozen,
        );
        ControllerDecision {
            state: self.state,
            bottleneck,
            bottleneck_signals,
            actuation,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn build_plan(
        &mut self,
        now_ms: u64,
        tuning: &ProfileTuning,
        effective_target: u32,
        _thermal_cfg: &ThermalConfig,
        hw_cfg: &HardwareConfig,
        thermal: &ThermalTelemetry,
        effective_mode: OperatingMode,
        bottleneck: BottleneckClass,
        reason: &str,
        cap_locked: bool,
        pid_snapped_uclamp: Option<u32>,
        pid_raw_uclamp: Option<u32>,
        single_core_stall: bool,
        gpu_tdp_conserve: bool,
        guard_cap_opt: Option<u32>,
        thermal_guard_blockers: Vec<String>,
        optional_dplus_blocked: bool,
        boost_escalation_frozen: bool,
    ) -> ActuationPlan {
        if cap_locked {
            self.anti_bounce_until_ms = 0;
        }
        let lite_cap_factor = if self.lite_mode { 0.5 } else { 1.0 };

        let cadence_cap = if cap_locked || effective_target <= 60 {
            384
        } else {
            tuning.max_uclamp_min
        };
        let max_uclamp =
            ((tuning.max_uclamp_min.min(cadence_cap) as f64) * lite_cap_factor).round() as u32;
        // Stage 2A: Predictive 35% per-tick thermal taper removed.
        let taper = 1.0_f64;
        let effective_max_uclamp = match guard_cap_opt {
            Some(gc) => max_uclamp.min(gc),
            None => max_uclamp,
        };
        let migration_floor = self
            .opp_calibration
            .big_migration_floor
            .min(effective_max_uclamp);

        let allow_uclamp = hw_cfg.allow_task_uclamp || hw_cfg.allow_cgroup_uclamp;
        let mut applied_uclamp_min = if allow_uclamp {
            if let Some(snapped) = pid_snapped_uclamp {
                snapped
            } else {
                let raw_tier = (max_uclamp * self.uclamp_tier) / 4;
                if raw_tier > 0 {
                    ((raw_tier as f64) * taper).round().clamp(1.0, 1024.0) as u32
                } else {
                    0
                }
            }
        } else {
            0
        };
        let mut requested_uclamp_min = if allow_uclamp {
            if let Some(raw) = pid_raw_uclamp {
                // Report pre-taper desired target based on post-OPP-snap value so `app <= req` holds.
                let desired = applied_uclamp_min.max(raw);
                if taper < 0.99 && desired > 0 {
                    (((desired as f64) / taper)
                        .round()
                        .clamp(desired as f64, max_uclamp.max(desired) as f64))
                        as u32
                } else {
                    desired
                }
            } else {
                ((max_uclamp * self.uclamp_tier) / 4).max(applied_uclamp_min)
            }
        } else {
            0
        };

        let mut tier2_uclamp_cap: Option<u32> = None;
        let mut tier3_uclamp_cap: Option<u32> = None;
        let tdp_conservation_active = false;
        let mut anti_bounce_hold_active = false;

        // Stage 2A: GPU TDP Conservation CPU-slash behavior removed.
        // Only concentrate Tier 3 on A55 for single-core stalls when CPU boost is actually active.
        if allow_uclamp && !gpu_tdp_conserve && single_core_stall && applied_uclamp_min > 0 {
            tier3_uclamp_cap = Some(self.opp_calibration.big_migration_floor.saturating_sub(16));
        }

        // Anti-Bounce Placement Hold: maintain placement-only floor on Tier 1 threads after active boost decays.
        // Disabled in Zone 1 (ThermalGuard) so a PID request of 0 always remains 0.
        if allow_uclamp
            && self.enable_anti_bounce_hold
            && self.thermal_zone != ThermalZone::ThermalGuard
            && applied_uclamp_min == 0
            && now_ms < self.anti_bounce_until_ms
            && !cap_locked
        {
            applied_uclamp_min = migration_floor;
            requested_uclamp_min = migration_floor;
            tier2_uclamp_cap = Some(0);
            tier3_uclamp_cap = Some(0);
            anti_bounce_hold_active = applied_uclamp_min > 0;
        } else if now_ms >= self.anti_bounce_until_ms || self.thermal_zone == ThermalZone::ThermalGuard {
            self.anti_bounce_until_ms = 0;
        }

        // Zone 1 (ThermalGuard): bounded boost-floor upper cap (NEVER raises PID requests or forces a floor).
        if let Some(guard_cap) = guard_cap_opt {
            applied_uclamp_min = applied_uclamp_min.min(guard_cap);
        }

        // Guarantee invariant: applied_uclamp_min <= requested_uclamp_min
        requested_uclamp_min = requested_uclamp_min.max(applied_uclamp_min);

        let opp_snapped_uclamp_min = applied_uclamp_min;
        let cadence_big_cap = if cap_locked || effective_target <= 60 {
            3.min(tuning.max_big_min_cpus)
        } else {
            tuning.max_big_min_cpus
        };
        let big_min_cpus = if optional_dplus_blocked || self.thermal_zone == ThermalZone::ThermalGuard {
            2
        } else if hw_cfg.allow_core_ctl_min_cpus
            && !self.lite_mode
            && !anti_bounce_hold_active
        {
            self.big_min_cpus.clamp(2, cadence_big_cap.max(2))
        } else {
            2
        };

        // Coupled GPU Floor Lifting (optional D+): strictly blocked on warning/stale/emergency/grace
        let gpu_min_freq_hz = if hw_cfg.allow_gpu_min_freq
            && !optional_dplus_blocked
            && self.coupled_gpu_eligible
            && self.kgsl_floor_available
            && !self.discovered_gpu_opps_hz.is_empty()
            && self.thermal_zone == ThermalZone::Normal
            && thermal.thermal_stage == ThermalStage::Nominal
            && thermal.sensor_confidence == MetricConfidence::Measured
            && thermal.gpu_max_c < 70.0
            && self.gpu_opp_boost_steps > 0
            && !self.lite_mode
            && !cap_locked
        {
            let idx = self
                .gpu_opp_boost_steps
                .min(self.discovered_gpu_opps_hz.len() - 1);
            Some(self.discovered_gpu_opps_hz[idx].min(tuning.max_gpu_floor_hz))
        } else {
            None
        };

        let explanation = if applied_uclamp_min == 0 {
            "Frame pacing is currently stable".to_string()
        } else if tdp_conservation_active {
            format!(
                "GPU TDP Conservation: Tier 1 capped at {} for Adreno headroom",
                applied_uclamp_min
            )
        } else if let Some(guard_cap) = guard_cap_opt {
            format!(
                "Thermal Guard: boost floor capped at {} (cap {}, big min {})",
                applied_uclamp_min, guard_cap, big_min_cpus
            )
        } else if thermal.predictive_taper_active {
            format!(
                "Predictive thermal taper ({:.0}%) limits uclamp to {}",
                taper * 100.0,
                applied_uclamp_min
            )
        } else if taper < 0.99 {
            format!(
                "Thermal taper ({:.0}%) limits Tier {} boost",
                taper * 100.0,
                self.uclamp_tier
            )
        } else if anti_bounce_hold_active {
            format!(
                "Anti-bounce placement hold ({}) on Tier 1",
                applied_uclamp_min
            )
        } else if self.control_mode == ControlLawMode::AdpfPid {
            format!(
                "ADPF PID uclamp {} (Tier {}, {:?})",
                applied_uclamp_min, self.uclamp_tier, bottleneck
            )
        } else {
            format!("Boosting Tier {} ({:?})", self.uclamp_tier, bottleneck)
        };

        ActuationPlan {
            target_uclamp_min: applied_uclamp_min,
            target_uclamp_max: 1024,
            latency_sensitive: applied_uclamp_min > 0,
            big_min_cpus,
            gpu_min_freq_hz,
            reason: reason.to_string(),
            uclamp_tier: self.uclamp_tier,
            requested_uclamp_min,
            applied_uclamp_min,
            thermal_taper_scale: taper,
            effective_mode,
            effective_profile: self.effective_profile,
            per_game_override_active: self.per_game_override_active,
            anti_bounce_hold_active,
            explanation,
            opp_snapped_uclamp_min,
            predictive_taper_active: thermal.predictive_taper_active,
            power_budget_heuristic_active: tdp_conservation_active,
            tdp_conservation_active,
            control_mode: self.control_mode,
            tier2_uclamp_cap,
            tier3_uclamp_cap,
            thermal_zone: self.thermal_zone,
            thermal_guard_blockers,
            thermal_supervisor_state: thermal.supervisor_state,
            emergency_brake_active: thermal.emergency_brake_active,
            optional_dplus_blocked,
            boost_escalation_frozen,
            ..Default::default()
        }
    }
}

fn big_floor_for_tier(tier: u32, max_big_min_cpus: u32) -> u32 {
    let max_cap = max_big_min_cpus.clamp(2, 4);
    match tier {
        4.. => max_cap,
        2 | 3 => 3.min(max_cap).max(2),
        _ => 2,
    }
}

pub const CONTROLLER_LOG_HEARTBEAT_MS: u64 = 60_000;

/// Deduplicates controller state-retention INFO logs so long thermal holds
/// (including alternating `thermal_limited_release` / `thermal_hysteresis_hold`)
/// emit on entry and at most once per heartbeat interval while unchanged.
#[derive(Debug, Clone, Default)]
pub struct ControllerLogDeduplicator {
    last_state: Option<ControllerState>,
    last_reason: String,
    last_logged_ms: u64,
}

impl ControllerLogDeduplicator {
    pub fn reset(&mut self) {
        self.last_state = None;
        self.last_reason.clear();
        self.last_logged_ms = 0;
    }

    pub fn should_log(&mut self, state: ControllerState, reason: &str, now_ms: u64) -> bool {
        let same_state = self.last_state == Some(state);
        let is_thermal_retention = same_state
            && state == ControllerState::ThermalLimited
            && matches!(
                reason,
                "thermal_limited_release" | "thermal_hysteresis_hold"
            )
            && matches!(
                self.last_reason.as_str(),
                "thermal_limited_release" | "thermal_hysteresis_hold"
            );
        let unchanged = same_state && (self.last_reason == reason || is_thermal_retention);
        if unchanged && now_ms.saturating_sub(self.last_logged_ms) < CONTROLLER_LOG_HEARTBEAT_MS {
            return false;
        }
        self.last_state = Some(state);
        self.last_reason = reason.to_string();
        self.last_logged_ms = now_ms;
        true
    }
}
