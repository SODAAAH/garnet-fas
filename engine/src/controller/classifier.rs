use crate::config::ThermalConfig;
use crate::types::{
    BottleneckClass, BottleneckSignals, CpuBoundEvidenceKind, CpuTelemetry, FrameMetrics,
    GpuTelemetry, MetricConfidence, ThermalStage, ThermalTelemetry,
};

/// Minimum schedstat runqueue-wait ratio (`Δwait / (Δrun + Δwait)`) for Tier A CPU pressure.
pub const TIER_A_SCHEDSTAT_WAIT_RATIO: f64 = 0.15;
/// Minimum CPU PSI `some` delta (`us`) concurrent with active game-thread runtime for Tier A.
pub const TIER_A_PSI_SOME_DELTA_US: u64 = 15_000;
/// Minimum consecutive field-39 LITTLE-core (CPU 0..=3) observations for Tier B fallback.
pub const TIER_B_LITTLE_STREAK_MIN: u32 = 3;

/// Evaluates strict Tier A / Tier B scheduling-pressure corroboration required for `CpuBound`.
///
/// Aggregate `/proc/stat` alone, a single field-39 sample, PSI without game-thread demand,
/// or irregular `queueBuffer` submissions alone NEVER qualify.
pub fn evaluate_cpu_bound_evidence(
    frame: &FrameMetrics,
    cpu: &CpuTelemetry,
    gpu: &GpuTelemetry,
    single_core_sat_pct: f64,
) -> CpuBoundEvidenceKind {
    // Incomplete batches caused by ring-buffer drops cannot establish CPU-bound stalls.
    if frame.batch_incomplete || frame.sample_count < 8 {
        return CpuBoundEvidenceKind::None;
    }
    // Fail closed: require verified pressure evidence and active game-thread runtime delta.
    if !cpu.pressure_evidence_populated || cpu.verified_game_thread_runtime_delta_ticks == 0 {
        return CpuBoundEvidenceKind::None;
    }
    // Tier A #1: verified game-thread schedstat runqueue-wait ratio.
    if cpu.schedstat_available && cpu.verified_game_thread_runtime_delta_ticks > 0 {
        let total = cpu.schedstat_wait_delta_ns.saturating_add(cpu.schedstat_run_delta_ns);
        if total > 0 {
            let wait_ratio = cpu.schedstat_wait_delta_ns as f64 / total as f64;
            if wait_ratio >= TIER_A_SCHEDSTAT_WAIT_RATIO {
                return CpuBoundEvidenceKind::TierASchedstat;
            }
        }
    }
    // Tier A #2: CPU PSI `some` delta concurrent with verified game-thread runtime demand.
    if cpu.psi_available
        && cpu.verified_game_thread_runtime_delta_ticks > 0
        && cpu.psi_cpu_some_delta_us >= TIER_A_PSI_SOME_DELTA_US
    {
        return CpuBoundEvidenceKind::TierAPsiWithDemand;
    }
    // Tier B #1: sustained (NOT single-sample) LITTLE-core placement on verified Tier 1 thread.
    if cpu.verified_game_thread_runtime_delta_ticks > 0
        && (cpu.tier1_little_core_sustained
            || cpu.tier1_little_core_streak >= TIER_B_LITTLE_STREAK_MIN)
    {
        return CpuBoundEvidenceKind::TierBLittleCoreSustained;
    }
    // Tier B #2: verified Tier 1 / single-core + big-cluster saturation while GPU is not saturated.
    let gpu_saturated = gpu.available && (gpu.util_pct >= 76.0 || is_gpu_near_cap(gpu));
    let single_core_saturated =
        cpu.single_core_saturated || (cpu.max_big_core_util_pct as f64) >= single_core_sat_pct;
    let big_cluster_saturated = cpu.big_util_pct >= 72.0 || cpu.total_util_pct >= 75.0;
    if !gpu_saturated
        && (!cpu.pressure_evidence_populated || cpu.verified_game_thread_runtime_delta_ticks > 0)
        && ((cpu.pressure_evidence_populated && single_core_saturated && big_cluster_saturated)
            || (!cpu.pressure_evidence_populated && (big_cluster_saturated || single_core_saturated)))
    {
        return CpuBoundEvidenceKind::TierBBigClusterUnsaturatedGpu;
    }
    CpuBoundEvidenceKind::None
}

pub fn evaluate_bottleneck_signals(
    frame: &FrameMetrics,
    cpu: &CpuTelemetry,
    gpu: &GpuTelemetry,
    thermal: &ThermalTelemetry,
    thermal_cfg: &ThermalConfig,
    sensitivity: f64,
) -> (BottleneckClass, BottleneckSignals) {
    evaluate_bottleneck_signals_with_threshold(
        frame,
        cpu,
        gpu,
        thermal,
        thermal_cfg,
        sensitivity,
        88.0,
    )
}

/// Evaluates simultaneous hardware/thermal bottleneck flags without hiding GPU/CPU saturation
/// behind an exclusive ThermalLimited classification, while preserving ThermalLimited priority.
pub fn evaluate_bottleneck_signals_with_threshold(
    frame: &FrameMetrics,
    cpu: &CpuTelemetry,
    gpu: &GpuTelemetry,
    thermal: &ThermalTelemetry,
    thermal_cfg: &ThermalConfig,
    sensitivity: f64,
    single_core_sat_pct: f64,
) -> (BottleneckClass, BottleneckSignals) {
    let single_core_saturated =
        cpu.single_core_saturated || (cpu.max_big_core_util_pct as f64) >= single_core_sat_pct;
    let big_cluster_saturated = cpu.big_util_pct >= 72.0 || cpu.total_util_pct >= 75.0;
    let cpu_saturated = big_cluster_saturated || single_core_saturated;
    let little_saturated = cpu.little_util_pct >= 82.0;
    let gpu_saturated = gpu.available && (gpu.util_pct >= 76.0 || is_gpu_near_cap(gpu));
    // Missing all critical thermal sensors is treated conservatively as a thermal warning.
    let thermal_sensors_unavailable = thermal.sensor_confidence == MetricConfidence::Unavailable;
    // Warning-level flags remain surfaced in BottleneckSignals for diagnostics/Zone 1,
    // but CANNOT independently trigger BottleneckClass::ThermalLimited.
    let thermal_warning = thermal_sensors_unavailable
        || thermal.cpu_max_c >= thermal_cfg.cpu_warn_temp_c
        || thermal.gpu_max_c >= thermal_cfg.gpu_warn_temp_c
        || thermal.skin_c >= thermal_cfg.skin_warn_temp_c
        || thermal.battery_c >= thermal_cfg.battery_warn_temp_c;
    // Zone 2 / Emergency Brake exclusively triggers BottleneckClass::ThermalLimited.
    // Immediate undebounced triggers: allowlisted compute cooling, gpu.thermal_pwrlevel > 0,
    // mandatory sensor Unavailable, fresh skin >= critical, fresh battery >= critical.
    // CPU/GPU temperature-only critical crossings are debounced by ThermalSupervisor
    // (`emergency_brake_active` / `ThermalStage::HardThermalLimited`), never single-sample.
    let thermal_critical = thermal.emergency_brake_active
        || thermal.thermal_stage == ThermalStage::HardThermalLimited
        || thermal_sensors_unavailable
        || thermal.skin_c >= thermal_cfg.skin_critical_temp_c
        || thermal.battery_c >= thermal_cfg.battery_critical_temp_c;
    // `vendor_cap_reasons` is diagnostic only and never triggers ThermalLimited or Emergency Brake.
    let hw_thermal_throttled = thermal.thermal_throttling_active
        || gpu.thermal_pwrlevel > 0
        || !thermal.vendor_cap_reasons.is_empty();

    let mut flags = Vec::new();
    if cpu_saturated {
        flags.push("cpu_saturated".to_string());
    }
    if single_core_saturated {
        flags.push("single_core_saturated".to_string());
    }
    if little_saturated {
        flags.push("little_saturated".to_string());
    }
    if gpu_saturated {
        flags.push("gpu_saturated".to_string());
    }
    if thermal_warning {
        flags.push("thermal_warning".to_string());
    }
    if hw_thermal_throttled {
        flags.push("hw_thermal_throttled".to_string());
    }

    let signals = BottleneckSignals {
        gpu_saturated,
        cpu_saturated,
        little_saturated,
        thermal_warning,
        hw_thermal_throttled,
        simultaneous_flags: flags,
    };

    // Reserve BottleneckClass::ThermalLimited exclusively for Zone 2 critical/HW/sensor protection.
    // hw_thermal_throttled / vendor_cap_reasons stay deliberately excluded from Zone 2 gating.
    let primary =
        if thermal.thermal_throttling_active || gpu.thermal_pwrlevel > 0 || thermal_critical {
            BottleneckClass::ThermalLimited
        } else if frame.confidence == MetricConfidence::Unavailable || frame.sample_count < 8 {
            BottleneckClass::Unknown
        } else {
            let safe_target = frame.target_fps.max(1) as f64;
            let budget_ms = 1000.0 / safe_target;

            // Sensitivity adjusts how strictly missed-deadline ratio & P95 trigger escalation.
            let sens = sensitivity.clamp(0.1, 1.0);
            let miss_threshold = 0.08 - (sens * 0.05); // 0.03 .. 0.075
            let p95_limit_ms = budget_ms * (1.28 - sens * 0.14); // ~1.14x .. 1.27x budget

            // Use fast control window (~28 intervals) when populated so teamfight spikes react immediately.
            let control_miss_ratio = if frame.fast_sample_count > 0 {
                frame.fast_missed_deadline_ratio
            } else {
                frame.missed_deadline_ratio
            };
            let control_p95_ms = if frame.fast_sample_count > 0 {
                frame.fast_p95_frame_time_ms
            } else {
                frame.p95_frame_time_ms
            };

            let frame_stressed =
                control_miss_ratio > miss_threshold || control_p95_ms > p95_limit_ms;

            if !frame_stressed {
                BottleneckClass::Stable
            } else {
                // Fail closed: coarse `cpu_saturated` / aggregate `/proc/stat` alone NEVER
                // establishes CpuBound when verified scheduling-pressure evidence is unavailable.
                let cpu_evidence =
                    evaluate_cpu_bound_evidence(frame, cpu, gpu, single_core_sat_pct);
                let corroborated_cpu =
                    cpu.pressure_evidence_populated && cpu_evidence != CpuBoundEvidenceKind::None;
                match (corroborated_cpu, gpu_saturated) {
                    (true, true) => BottleneckClass::CombinedCpuGpu,
                    (true, false) => BottleneckClass::CpuBound,
                    (false, true) => BottleneckClass::GpuBound,
                    (false, false) => {
                        // Late GPU/app fences paired with moderate GPU util indicate GPU fence stalls.
                        // Without corroborated CPU scheduling pressure or GPU saturation, classify
                        // residual stalls as Unknown — never default to MemoryOrBandwidthLimited
                        // or CpuBound.
                        if gpu.available
                            && frame.late_fence_ratio >= 0.25
                            && gpu.util_pct >= 58.0
                            && cpu.max_big_core_util_pct < 65.0
                        {
                            BottleneckClass::GpuBound
                        } else {
                            BottleneckClass::Unknown
                        }
                    }
                }
            }
        };

    (primary, signals)
}

/// Classifies the active workload bottleneck using frame timing, CPU cluster utilization,
/// GPU busy/frequency, and thermal throttling signals. FPS alone never decides the class.
pub fn classify_bottleneck(
    frame: &FrameMetrics,
    cpu: &CpuTelemetry,
    gpu: &GpuTelemetry,
    thermal: &ThermalTelemetry,
    thermal_cfg: &ThermalConfig,
    sensitivity: f64,
) -> BottleneckClass {
    evaluate_bottleneck_signals(frame, cpu, gpu, thermal, thermal_cfg, sensitivity).0
}

fn is_gpu_near_cap(gpu: &GpuTelemetry) -> bool {
    gpu.max_freq_hz > 0 && gpu.cur_freq_hz >= (gpu.max_freq_hz * 90 / 100) && gpu.util_pct >= 62.0
}
