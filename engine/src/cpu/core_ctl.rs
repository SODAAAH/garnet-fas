use crate::cpu::uclamp::SysfsSnapshotGuard;
use crate::types::{CpuPolicyInfo, CpuTelemetry, CpuTopologyInfo};
use std::fs;
use std::path::Path;

/// Dynamically discovers all `cpufreq/policy*` directories, `related_cpus`, `scaling_governor`,
/// `scaling_available_frequencies`, and writable `walt/*` tunables (zero hardcoded policy names).
pub fn discover_cpu_policies_from(cpu_root: &Path) -> Vec<CpuPolicyInfo> {
    let cpufreq_dir = cpu_root.join("cpufreq");
    let Ok(entries) = fs::read_dir(&cpufreq_dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("policy") {
            continue;
        }
        let p = entry.path();
        let related_cpus = fs::read_to_string(p.join("related_cpus"))
            .ok()
            .map(|raw| parse_cpulist(&raw.replace(' ', ",")))
            .unwrap_or_default();
        let governor = fs::read_to_string(p.join("scaling_governor"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let available_frequencies_khz = fs::read_to_string(p.join("scaling_available_frequencies"))
            .ok()
            .map(|raw| parse_freq_list_khz(&raw))
            .unwrap_or_default();
        let mut walt_tunables = Vec::new();
        let walt_dir = p.join("walt");
        if walt_dir.is_dir() {
            if let Ok(w_entries) = fs::read_dir(&walt_dir) {
                for we in w_entries.flatten() {
                    let wp = we.path();
                    if wp.is_file() && fs::metadata(&wp).is_ok_and(|m| !m.permissions().readonly())
                    {
                        walt_tunables.push(we.file_name().to_string_lossy().to_string());
                    }
                }
            }
        }
        walt_tunables.sort();
        out.push(CpuPolicyInfo {
            name,
            related_cpus,
            governor,
            available_frequencies_khz,
            walt_tunables,
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

pub fn discover_cpu_policies() -> Vec<CpuPolicyInfo> {
    discover_cpu_policies_from(Path::new("/sys/devices/system/cpu"))
}

#[derive(Default, Clone, Copy)]
struct CpuStatCounters {
    active: u64,
    total: u64,
}

/// Standard SM7435-AB (Snapdragon 7s Gen 2) Cortex-A78 OPP table in kHz (fallback when sysfs is absent).
pub const SM7435_A78_FALLBACK_FREQS_KHZ: &[u64] = &[
    691_200, 806_400, 940_800, 1_113_600, 1_324_800, 1_497_600, 1_651_200, 1_804_800, 1_958_400,
    2_054_400, 2_208_000, 2_304_000, 2_400_000,
];

/// Silicon-calibrated OPP capacity ladder for SM7435 big (Cortex-A78) cluster placement and snapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SiliconOppCalibration {
    pub little_capacity: u32,
    pub big_capacity: u32,
    pub big_migration_floor: u32,
    pub a78_opp_capacities: Vec<u32>,
}

impl Default for SiliconOppCalibration {
    fn default() -> Self {
        Self::from_capacities_and_freqs(448, 1024, SM7435_A78_FALLBACK_FREQS_KHZ)
    }
}

impl SiliconOppCalibration {
    pub fn from_capacities_and_freqs(
        little_capacity: u32,
        big_capacity: u32,
        freqs_khz: &[u64],
    ) -> Self {
        let eff_little = if little_capacity > 0 {
            little_capacity
        } else {
            448
        };
        let eff_big = if big_capacity > 0 { big_capacity } else { 1024 }.max(eff_little);
        let big_migration_floor = ((eff_little as f32) * 0.82).ceil().clamp(256.0, 512.0) as u32;

        let active_freqs = if freqs_khz.is_empty() {
            SM7435_A78_FALLBACK_FREQS_KHZ
        } else {
            freqs_khz
        };
        let max_freq_khz = active_freqs
            .iter()
            .copied()
            .max()
            .unwrap_or(2_400_000)
            .max(1);

        let mut a78_opp_capacities: Vec<u32> = active_freqs
            .iter()
            .filter(|&&f| f > 0)
            .map(|&f| ((f as f64 / max_freq_khz as f64) * eff_big as f64).round() as u32)
            .filter(|&c| c >= big_migration_floor && c <= eff_big)
            .collect();
        a78_opp_capacities.sort_unstable();
        a78_opp_capacities.dedup();
        if a78_opp_capacities.is_empty() {
            a78_opp_capacities.push(big_migration_floor.min(eff_big));
            if eff_big > big_migration_floor {
                a78_opp_capacities.push(eff_big);
            }
        }

        Self {
            little_capacity: eff_little,
            big_capacity: eff_big,
            big_migration_floor,
            a78_opp_capacities,
        }
    }

    pub fn from_topology(topo: &CpuTopologyInfo) -> Self {
        Self::from_capacities_and_freqs(
            topo.little_capacity,
            topo.big_capacity,
            SM7435_A78_FALLBACK_FREQS_KHZ,
        )
    }

    /// Snaps a positive `raw_uclamp` upward to the nearest A78 OPP capacity step (clamped to `max_cap`)
    /// with a `±24` unit hysteresis band around `last_snapped` to suppress redundant `sched_setattr` syscalls.
    pub fn snap_to_opp(&self, raw_uclamp: u32, last_snapped: u32, max_cap: u32) -> u32 {
        if raw_uclamp == 0 || max_cap == 0 {
            return 0;
        }
        let ceiling = max_cap.min(self.big_capacity).max(1);
        let target = raw_uclamp.min(ceiling);
        if last_snapped > 0 && last_snapped <= ceiling && target.abs_diff(last_snapped) <= 24 {
            return last_snapped;
        }
        let snapped = self
            .a78_opp_capacities
            .iter()
            .copied()
            .find(|&step| step >= target)
            .unwrap_or(ceiling);
        snapped.min(ceiling)
    }
}

pub fn parse_freq_list_khz(raw: &str) -> Vec<u64> {
    raw.split_whitespace()
        .filter_map(|tok| tok.parse::<u64>().ok())
        .filter(|&f| f > 0)
        .collect()
}

pub fn read_opp_calibration_from(cpu_root: &Path, topo: &CpuTopologyInfo) -> SiliconOppCalibration {
    let big_policy = topo.big_cores.first().copied().unwrap_or(4);
    let freq_path = cpu_root.join(format!(
        "cpufreq/policy{}/scaling_available_frequencies",
        big_policy
    ));
    let freqs = fs::read_to_string(&freq_path)
        .ok()
        .map(|raw| parse_freq_list_khz(&raw))
        .unwrap_or_default();
    SiliconOppCalibration::from_capacities_and_freqs(
        topo.little_capacity,
        topo.big_capacity,
        &freqs,
    )
}

#[derive(Default)]
pub struct CpuMonitor {
    prev_cores: [CpuStatCounters; 16],
    initialized: bool,
    cached_topology: Option<CpuTopologyInfo>,
    cached_opp: Option<SiliconOppCalibration>,
}

/// Discovers CPU topology, cluster capacities, online CPUs, and `core_ctl` availability from sysfs.
/// Falls back to safe `garnet` defaults (`0..3` little, `4..7` big) when sysfs nodes are absent.
pub fn discover_cpu_topology_from(
    cpu_root: &Path,
    cpuset_top_app_cpus_path: Option<&Path>,
) -> CpuTopologyInfo {
    let mut present_cpus: Vec<(u32, u32, u64)> = Vec::new(); // (cpu_id, capacity, max_freq_khz)
    for idx in 0..16u32 {
        let cpu_dir = cpu_root.join(format!("cpu{}", idx));
        if !cpu_dir.exists() {
            continue;
        }
        let online_path = cpu_dir.join("online");
        let is_online = if online_path.exists() {
            fs::read_to_string(&online_path)
                .ok()
                .and_then(|s| s.trim().parse::<u32>().ok())
                .map(|v| v == 1)
                .unwrap_or(true)
        } else {
            true
        };
        if !is_online {
            continue;
        }

        let cap = fs::read_to_string(cpu_dir.join("cpu_capacity"))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0);
        let max_khz = fs::read_to_string(cpu_dir.join("cpufreq/cpuinfo_max_freq"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        present_cpus.push((idx, cap, max_khz));
    }

    if present_cpus.is_empty() {
        return CpuTopologyInfo::default();
    }

    // Filter by effective top-app cpuset if readable
    if let Some(cpuset_path) = cpuset_top_app_cpus_path {
        if let Ok(raw_set) = fs::read_to_string(cpuset_path) {
            let allowed = parse_cpulist(&raw_set);
            if !allowed.is_empty() {
                let filtered: Vec<(u32, u32, u64)> = present_cpus
                    .iter()
                    .copied()
                    .filter(|(id, _, _)| allowed.contains(id))
                    .collect();
                if !filtered.is_empty() {
                    present_cpus = filtered;
                }
            }
        }
    }

    let min_cap = present_cpus
        .iter()
        .map(|(_, c, _)| *c)
        .filter(|&c| c > 0)
        .min()
        .unwrap_or(0);
    let max_cap = present_cpus.iter().map(|(_, c, _)| *c).max().unwrap_or(0);

    let mut little_cores = Vec::new();
    let mut big_cores = Vec::new();
    let mut confidence = "verified_sysfs".to_string();

    if min_cap > 0 && max_cap > min_cap {
        let mid_cap = (min_cap + max_cap) / 2;
        for (id, cap, _) in &present_cpus {
            if *cap <= mid_cap {
                little_cores.push(*id);
            } else {
                big_cores.push(*id);
            }
        }
    } else {
        let min_freq = present_cpus
            .iter()
            .map(|(_, _, f)| *f)
            .filter(|&f| f > 0)
            .min()
            .unwrap_or(0);
        let max_freq = present_cpus.iter().map(|(_, _, f)| *f).max().unwrap_or(0);
        if min_freq > 0 && max_freq > min_freq {
            confidence = "partial".to_string();
            let mid_freq = (min_freq + max_freq) / 2;
            for (id, _, freq) in &present_cpus {
                if *freq <= mid_freq {
                    little_cores.push(*id);
                } else {
                    big_cores.push(*id);
                }
            }
        } else {
            confidence = "fallback_default".to_string();
            little_cores = present_cpus
                .iter()
                .map(|(id, _, _)| *id)
                .filter(|&id| id < 4)
                .collect();
            big_cores = present_cpus
                .iter()
                .map(|(id, _, _)| *id)
                .filter(|&id| id >= 4)
                .collect();
        }
    }

    if little_cores.is_empty() || big_cores.is_empty() {
        return CpuTopologyInfo::default();
    }

    let mut core_ctl_path = String::new();
    for &bid in &big_cores {
        let candidate = cpu_root.join(format!("cpu{}/core_ctl/min_cpus", bid));
        if candidate.exists() {
            core_ctl_path = candidate.to_string_lossy().to_string();
            break;
        }
    }

    let calibration_available = min_cap > 0 && max_cap > min_cap;
    let big_policy = big_cores.first().copied().unwrap_or(4);
    let opp_path = cpu_root.join(format!(
        "cpufreq/policy{}/scaling_available_frequencies",
        big_policy
    ));
    let opp_freqs = fs::read_to_string(&opp_path)
        .ok()
        .map(|raw| parse_freq_list_khz(&raw))
        .unwrap_or_default();
    let opp = SiliconOppCalibration::from_capacities_and_freqs(min_cap, max_cap, &opp_freqs);
    CpuTopologyInfo {
        little_cores,
        big_cores,
        little_capacity: min_cap,
        big_capacity: max_cap,
        core_ctl_available: !core_ctl_path.is_empty(),
        core_ctl_path,
        topology_confidence: confidence,
        calibration_available,
        big_migration_floor: opp.big_migration_floor,
        opp_steps_count: opp.a78_opp_capacities.len(),
    }
}

pub fn discover_cpu_topology() -> CpuTopologyInfo {
    discover_cpu_topology_from(
        Path::new("/sys/devices/system/cpu"),
        Some(Path::new("/dev/cpuset/top-app/cpus")),
    )
}

pub fn parse_cpulist(raw: &str) -> Vec<u32> {
    let mut out = Vec::new();
    for part in raw.trim().split(',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        if let Some((a, b)) = part.split_once('-') {
            if let (Ok(start), Ok(end)) = (a.trim().parse::<u32>(), b.trim().parse::<u32>()) {
                for id in start..=end.min(63) {
                    out.push(id);
                }
            }
        } else if let Ok(id) = part.parse::<u32>() {
            out.push(id);
        }
    }
    out
}

impl CpuMonitor {
    pub fn topology(&mut self) -> &CpuTopologyInfo {
        if self.cached_topology.is_none() {
            let topo = discover_cpu_topology();
            self.cached_opp = Some(read_opp_calibration_from(
                Path::new("/sys/devices/system/cpu"),
                &topo,
            ));
            self.cached_topology = Some(topo);
        }
        self.cached_topology.as_ref().unwrap()
    }

    pub fn opp_calibration(&mut self) -> SiliconOppCalibration {
        let _ = self.topology();
        self.cached_opp.clone().unwrap_or_default()
    }

    pub fn read(&mut self) -> CpuTelemetry {
        self.read_with_threshold(88.0)
    }

    pub fn read_with_threshold(&mut self, single_core_sat_pct: f64) -> CpuTelemetry {
        let topo = self.topology().clone();
        let little_policy = topo.little_cores.first().copied().unwrap_or(0);
        let big_policy = topo.big_cores.first().copied().unwrap_or(4);

        let core_ctl_min_path = if !topo.core_ctl_path.is_empty() {
            topo.core_ctl_path.as_str()
        } else {
            "/sys/devices/system/cpu/cpu4/core_ctl/min_cpus"
        };
        let core_ctl_active_path = core_ctl_min_path.replace("min_cpus", "active_cpus");

        let mut tel = CpuTelemetry {
            little_cur_khz: read_u64(&format!(
                "/sys/devices/system/cpu/cpufreq/policy{}/scaling_cur_freq",
                little_policy
            )),
            little_min_khz: read_u64(&format!(
                "/sys/devices/system/cpu/cpufreq/policy{}/scaling_min_freq",
                little_policy
            )),
            little_max_khz: read_u64(&format!(
                "/sys/devices/system/cpu/cpufreq/policy{}/scaling_max_freq",
                little_policy
            )),
            big_cur_khz: read_u64(&format!(
                "/sys/devices/system/cpu/cpufreq/policy{}/scaling_cur_freq",
                big_policy
            )),
            big_min_khz: read_u64(&format!(
                "/sys/devices/system/cpu/cpufreq/policy{}/scaling_min_freq",
                big_policy
            )),
            big_max_khz: read_u64(&format!(
                "/sys/devices/system/cpu/cpufreq/policy{}/scaling_max_freq",
                big_policy
            )),
            big_active_cpus: read_u64(&core_ctl_active_path) as u32,
            big_min_cpus: read_u64(core_ctl_min_path) as u32,
            per_core_khz: (0..8)
                .map(|c| {
                    read_u64(&format!(
                        "/sys/devices/system/cpu/cpu{}/cpufreq/scaling_cur_freq",
                        c
                    ))
                })
                .collect(),
            little_governor: read_str(&format!(
                "/sys/devices/system/cpu/cpufreq/policy{}/scaling_governor",
                little_policy
            )),
            big_governor: read_str(&format!(
                "/sys/devices/system/cpu/cpufreq/policy{}/scaling_governor",
                big_policy
            )),
            topology: topo.clone(),
            ..Default::default()
        };

        if let Ok(stat) = fs::read_to_string("/proc/stat") {
            let mut cur = [CpuStatCounters::default(); 16];
            for line in stat.lines() {
                if !line.starts_with("cpu") {
                    continue;
                }
                let mut parts = line.split_whitespace();
                let Some(tag) = parts.next() else { continue };
                if tag == "cpu" {
                    continue;
                }
                let Ok(idx) = tag[3..].parse::<usize>() else {
                    continue;
                };
                if idx >= 16 {
                    continue;
                }
                let nums: Vec<u64> = parts.filter_map(|p| p.parse::<u64>().ok()).collect();
                if nums.len() >= 4 {
                    let idle = nums[3] + nums.get(4).copied().unwrap_or(0);
                    let total: u64 = nums.iter().sum();
                    cur[idx] = CpuStatCounters {
                        active: total.saturating_sub(idle),
                        total,
                    };
                }
            }

            if self.initialized {
                let mut little_sum = 0.0;
                let mut little_n = 0usize;
                for &cid in &topo.little_cores {
                    if (cid as usize) < 16 {
                        little_sum += util_pct(self.prev_cores[cid as usize], cur[cid as usize]);
                        little_n += 1;
                    }
                }
                let mut big_sum = 0.0;
                let mut big_n = 0usize;
                let mut max_big = 0.0_f64;
                for &cid in &topo.big_cores {
                    if (cid as usize) < 16 {
                        let u = util_pct(self.prev_cores[cid as usize], cur[cid as usize]);
                        big_sum += u;
                        big_n += 1;
                        if u > max_big {
                            max_big = u;
                        }
                    }
                }
                let total_n = little_n + big_n;
                tel.little_util_pct = if little_n > 0 {
                    little_sum / little_n as f64
                } else {
                    0.0
                };
                tel.big_util_pct = if big_n > 0 {
                    big_sum / big_n as f64
                } else {
                    0.0
                };
                tel.max_big_core_util_pct = max_big as f32;
                tel.single_core_saturated = max_big >= single_core_sat_pct;
                tel.total_util_pct = if total_n > 0 {
                    (little_sum + big_sum) / total_n as f64
                } else {
                    0.0
                };
            }
            self.prev_cores = cur;
            self.initialized = true;
        }

        tel
    }
}

fn util_pct(prev: CpuStatCounters, cur: CpuStatCounters) -> f64 {
    let dt = cur.total.saturating_sub(prev.total);
    if dt == 0 {
        return 0.0;
    }
    let da = cur.active.saturating_sub(prev.active);
    ((da as f64 / dt as f64) * 100.0).clamp(0.0, 100.0)
}

pub fn apply_big_core_floor(guard: &mut SysfsSnapshotGuard, min_cpus: u32) -> Result<(), String> {
    apply_big_core_floor_at(guard, min_cpus, None)
}

pub fn apply_big_core_floor_at(
    guard: &mut SysfsSnapshotGuard,
    min_cpus: u32,
    core_ctl_path: Option<&str>,
) -> Result<(), String> {
    let path = core_ctl_path
        .filter(|p| !p.is_empty())
        .unwrap_or("/sys/devices/system/cpu/cpu4/core_ctl/min_cpus");
    if Path::new(path).exists() {
        let clamped = min_cpus.clamp(2, 4).to_string();
        guard.write_with_backup(path, &clamped)?;
    }
    Ok(())
}

/// Applies optional daemon CPU affinity to discovered little cores, intersected with allowed CPUs.
#[cfg(any(target_os = "linux", target_os = "android"))]
pub fn apply_daemon_little_affinity(topo: &CpuTopologyInfo) -> Option<String> {
    if topo.little_cores.is_empty() || topo.topology_confidence == "fallback_default" {
        return None;
    }
    let mut allowed: Vec<u32> = Vec::new();
    if let Ok(raw) = fs::read_to_string("/proc/self/status") {
        for line in raw.lines() {
            if let Some(rest) = line.strip_prefix("Cpus_allowed_list:") {
                allowed = parse_cpulist(rest);
                break;
            }
        }
    }
    let target_cores: Vec<u32> = if allowed.is_empty() {
        topo.little_cores.clone()
    } else {
        topo.little_cores
            .iter()
            .copied()
            .filter(|c| allowed.contains(c))
            .collect()
    };
    if target_cores.is_empty() {
        return None;
    }
    // Linux cpu_set_t is 128 bytes (1024 bits) on aarch64
    let mut mask = [0u64; 16];
    for &c in &target_cores {
        let idx = (c as usize) / 64;
        let bit = (c as usize) % 64;
        if idx < mask.len() {
            mask[idx] |= 1u64 << bit;
        }
    }
    #[cfg(target_arch = "aarch64")]
    {
        const SYS_SCHED_SETAFFINITY: i64 = 122; // aarch64 __NR_sched_setaffinity
        extern "C" {
            fn syscall(num: i64, ...) -> i64;
        }
        let rc = unsafe {
            syscall(
                SYS_SCHED_SETAFFINITY,
                0i64,
                std::mem::size_of_val(&mask) as i64,
                mask.as_ptr(),
            )
        };
        if rc == 0 {
            Some(
                target_cores
                    .iter()
                    .map(|c| c.to_string())
                    .collect::<Vec<_>>()
                    .join(","),
            )
        } else {
            None
        }
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        let _ = (target_cores, mask);
        None
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
pub fn apply_daemon_little_affinity(_topo: &CpuTopologyInfo) -> Option<String> {
    None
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
