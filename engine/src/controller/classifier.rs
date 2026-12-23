use crate::config::ThermalConfig;
use crate::types::{
    BottleneckClass, BottleneckSignals, CpuTelemetry, FrameMetrics, GpuTelemetry, MetricConfidence,
    ThermalTelemetry,
};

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
    // Zone 2 critical/sensor protection exclusively triggers BottleneckClass::ThermalLimited.
    let thermal_critical = thermal_sensors_unavailable
        || thermal.cpu_max_c >= thermal_cfg.cpu_critical_temp_c
        || thermal.gpu_max_c >= thermal_cfg.gpu_critical_temp_c
        || thermal.skin_c >= thermal_cfg.skin_critical_temp_c
        || thermal.battery_c >= thermal_cfg.battery_critical_temp_c;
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
                match (cpu_saturated, gpu_saturated) {
                    (true, true) => BottleneckClass::CombinedCpuGpu,
                    (true, false) => BottleneckClass::CpuBound,
                    (false, true) => BottleneckClass::GpuBound,
                    (false, false) => {
                        // Late GPU/app fences paired with moderate GPU util indicate GPU fence stalls
                        // rather than memory/compositor pacing issues.
                        if gpu.available
                            && frame.late_fence_ratio >= 0.25
                            && gpu.util_pct >= 58.0
                            && cpu.max_big_core_util_pct < 65.0
                        {
                            BottleneckClass::GpuBound
                        } else if cpu.big_util_pct >= 45.0 || frame.frame_time_variance_ms2 > 4.0 {
                            // Missed deadlines while both CPU big cluster and GPU appear below 72-76%:
                            // often single-thread WALT under-migration, memory/DDR latency, or frame pacing stall.
                            BottleneckClass::MemoryOrBandwidthLimited
                        } else {
                            BottleneckClass::CpuBound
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
