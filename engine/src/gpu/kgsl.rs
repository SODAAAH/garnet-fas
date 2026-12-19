use crate::cpu::uclamp::SysfsSnapshotGuard;
use crate::types::{GpuTelemetry, KgslCapabilities};
use std::fs;
use std::path::Path;

const KGSL_BASE: &str = "/sys/class/kgsl/kgsl-3d0";

/// Dynamically discovers KGSL Adreno OPP frequencies and `min_freq` writability.
/// Never relies on hardcoded GPU OPP fallback tables for actuation.
pub fn discover_kgsl_capabilities_from(base: &Path) -> KgslCapabilities {
    if !base.exists() {
        return KgslCapabilities {
            available: false,
            kgsl_floor_available: false,
            available_frequencies_hz: Vec::new(),
            min_freq_writable: false,
            reason: "KGSL sysfs node missing".to_string(),
        };
    }
    let avail_path = base.join("devfreq/available_frequencies");
    let min_path = base.join("devfreq/min_freq");
    let mut freqs: Vec<u64> = fs::read_to_string(&avail_path)
        .ok()
        .map(|raw| {
            raw.split_whitespace()
                .filter_map(|t| t.parse::<u64>().ok())
                .filter(|&f| f > 0)
                .collect()
        })
        .unwrap_or_default();
    freqs.sort_unstable();
    freqs.dedup();

    let min_writable =
        min_path.exists() && fs::metadata(&min_path).is_ok_and(|m| !m.permissions().readonly());
    let floor_ok = !freqs.is_empty() && min_writable;
    let reason = if freqs.is_empty() {
        "devfreq/available_frequencies missing or empty; GPU floor disabled".to_string()
    } else if !min_writable {
        "devfreq/min_freq absent or unwritable; GPU floor disabled".to_string()
    } else {
        format!("Verified {} KGSL OPPs (read/write min_freq)", freqs.len())
    };
    KgslCapabilities {
        available: true,
        kgsl_floor_available: floor_ok,
        available_frequencies_hz: freqs,
        min_freq_writable: min_writable,
        reason,
    }
}

pub fn discover_kgsl_capabilities() -> KgslCapabilities {
    discover_kgsl_capabilities_from(Path::new(KGSL_BASE))
}

#[derive(Default)]
pub struct GpuMonitor;

impl GpuMonitor {
    pub fn read(&mut self) -> GpuTelemetry {
        let base = Path::new(KGSL_BASE);
        if !base.exists() {
            return GpuTelemetry::default();
        }

        // Kernel KGSL resets gpubusy per ~1s window (`busy_us total_us`), matching `gpu_busy_percentage`.
        // Read `gpu_busy_percentage` directly (fallback single-window busy/total) so A/B/C/D match cleanly.
        let util_pct = read_str(&format!("{}/gpu_busy_percentage", KGSL_BASE))
            .trim_end_matches('%')
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v.clamp(0.0, 100.0))
            .or_else(read_single_window_gpubusy)
            .unwrap_or(0.0);

        GpuTelemetry {
            available: true,
            model: read_str(&format!("{}/gpu_model", KGSL_BASE)),
            util_pct,
            cur_freq_hz: read_u64(&format!("{}/devfreq/cur_freq", KGSL_BASE)),
            min_freq_hz: read_u64(&format!("{}/devfreq/min_freq", KGSL_BASE)),
            max_freq_hz: read_u64(&format!("{}/devfreq/max_freq", KGSL_BASE)),
            thermal_pwrlevel: read_u64(&format!("{}/thermal_pwrlevel", KGSL_BASE)) as u32,
            governor: read_str(&format!("{}/devfreq/governor", KGSL_BASE)),
        }
    }
}

fn read_single_window_gpubusy() -> Option<f64> {
    let raw = fs::read_to_string(format!("{}/gpubusy", KGSL_BASE)).ok()?;
    let mut parts = raw.split_whitespace();
    let busy = parts.next()?.parse::<u64>().ok()?;
    let total = parts.next()?.parse::<u64>().ok()?;
    if total > 0 {
        Some(((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0))
    } else {
        None
    }
}

/// Applies coordinated GPU min_freq only when thermal_pwrlevel == 0 and requested floor <= max_freq.
pub fn apply_gpu_min_freq(
    guard: &mut SysfsSnapshotGuard,
    min_freq_hz: u64,
    thermal_pwrlevel: u32,
    current_max_freq_hz: u64,
) -> Result<(), String> {
    let path = format!("{}/devfreq/min_freq", KGSL_BASE);
    if thermal_pwrlevel > 0 {
        // Actively release/restore any prior FAS min_freq override when thermal limiting kicks in.
        return guard.restore_path(&path);
    }
    if Path::new(&path).exists() {
        let capped = if current_max_freq_hz > 0 {
            min_freq_hz.min(current_max_freq_hz)
        } else {
            min_freq_hz
        };
        guard.write_with_backup(&path, &capped.to_string())?;
    }
    Ok(())
}

fn read_u64(path: &str) -> u64 {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0)
}

fn read_str(path: &str) -> String {
    fs::read_to_string(path)
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}
