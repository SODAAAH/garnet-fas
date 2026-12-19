use crate::cpu::core_ctl::discover_cpu_topology;
use crate::types::CpuTopologyInfo;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use std::process::Command;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareCapabilitiesReport {
    pub codename: String,
    pub model: String,
    pub android_version: String,
    pub kernel_version: String,
    pub is_garnet_verified: bool,
    pub policy0_available: bool,
    pub policy4_available: bool,
    pub uclamp_supported: bool,
    pub core_ctl_supported: bool,
    pub kgsl_available: bool,
    pub surfaceflinger_available: bool,
    pub ebpf_uprobe_prereqs: bool,
    pub btf_available: bool,
    pub selinux_mode: String,
    #[serde(default)]
    pub cpu_topology: CpuTopologyInfo,
}

pub fn probe_hardware_capabilities() -> HardwareCapabilitiesReport {
    let codename = getprop("ro.product.device");
    let model = getprop("ro.product.model");
    let android_version = getprop("ro.build.version.release");
    let kernel_version = fs::read_to_string("/proc/version")
        .map(|s| s.lines().next().unwrap_or("").trim().to_string())
        .unwrap_or_default();
    let selinux_mode = Command::new("getenforce")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_else(|| "Unknown".to_string());

    let cpu_topology = discover_cpu_topology();
    HardwareCapabilitiesReport {
        is_garnet_verified: codename == "garnet" || model == "23122PCD1G",
        codename,
        model,
        android_version,
        kernel_version,
        policy0_available: Path::new("/sys/devices/system/cpu/cpufreq/policy0").exists(),
        policy4_available: Path::new("/sys/devices/system/cpu/cpufreq/policy4").exists(),
        uclamp_supported: Path::new("/dev/cpuctl/top-app/cpu.uclamp.min").exists(),
        core_ctl_supported: cpu_topology.core_ctl_available
            || Path::new("/sys/devices/system/cpu/cpu4/core_ctl/min_cpus").exists(),
        kgsl_available: Path::new("/sys/class/kgsl/kgsl-3d0/gpubusy").exists(),
        surfaceflinger_available: Command::new("service")
            .args(["check", "SurfaceFlinger"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false),
        ebpf_uprobe_prereqs: Path::new("/sys/kernel/tracing/uprobe_events").exists()
            && Path::new("/sys/fs/bpf").exists(),
        btf_available: Path::new("/sys/kernel/btf/vmlinux").exists(),
        selinux_mode,
        cpu_topology,
    }
}

pub fn read_self_rss_kb() -> u64 {
    let Ok(raw) = fs::read_to_string("/proc/self/status") else {
        return 0;
    };
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("VmRSS:") {
            return rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(0);
        }
    }
    0
}

#[derive(Default)]
pub struct SelfCpuSampler {
    prev_proc_ticks: u64,
    prev_wall_ms: u64,
}

impl SelfCpuSampler {
    pub fn sample_pct(&mut self, now_ms: u64) -> f64 {
        let Ok(raw) = fs::read_to_string("/proc/self/stat") else {
            return 0.0;
        };
        let Some(rparen) = raw.rfind(')') else {
            return 0.0;
        };
        let fields: Vec<&str> = raw[rparen + 1..].split_whitespace().collect();
        // After ')': index 11 is utime (field 14), index 12 is stime (field 15)
        let utime = fields
            .get(11)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let stime = fields
            .get(12)
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let total_ticks = utime.saturating_add(stime);

        let pct = if self.prev_wall_ms > 0 && now_ms > self.prev_wall_ms {
            let dt_sec = (now_ms - self.prev_wall_ms) as f64 / 1000.0;
            let d_ticks = total_ticks.saturating_sub(self.prev_proc_ticks) as f64;
            // Linux USER_HZ is 100 ticks/sec on aarch64 Android
            ((d_ticks / 100.0) / dt_sec * 100.0).clamp(0.0, 800.0)
        } else {
            0.0
        };
        self.prev_proc_ticks = total_ticks;
        self.prev_wall_ms = now_ms;
        pct
    }
}

fn getprop(key: &str) -> String {
    Command::new("getprop")
        .arg(key)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}
