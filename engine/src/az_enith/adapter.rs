use crate::types::{AzProfile, AzState, OwnershipMode, ResourceOwnershipEntry};
use std::fs;
use std::path::Path;
use std::time::{Duration, SystemTime};

#[derive(Debug, Clone, Default)]
pub struct OwnershipSignals {
    pub proc_active: bool,
    pub prop_running: bool,
    pub module_enabled: bool,
    pub recent_api_activity: bool,
    pub probe_error: bool,
}

/// Fail-closed multi-signal ownership resolver:
/// - `0` positive signals and no probe errors -> `Standalone`
/// - any positive signal -> `Coexistence`
/// - unreadable/ambiguous probe error with 0 confirmed signals -> `UnknownOwnership` (fails closed)
pub fn resolve_ownership_mode(signals: &OwnershipSignals) -> OwnershipMode {
    if signals.proc_active
        || signals.prop_running
        || signals.module_enabled
        || signals.recent_api_activity
    {
        OwnershipMode::Coexistence
    } else if signals.probe_error {
        OwnershipMode::UnknownOwnership
    } else {
        OwnershipMode::Standalone
    }
}

pub fn probe_ownership_mode(config_dir: &str) -> OwnershipMode {
    let mut sig = OwnershipSignals::default();

    // 1. Module dir present without `disable`
    let mod_dir = Path::new("/data/adb/modules/AZenith");
    if mod_dir.exists() && !mod_dir.join("disable").exists() {
        sig.module_enabled = true;
    }

    // 2. persist.sys.azenith.state
    let prop_state = getprop("persist.sys.azenith.state");
    if prop_state == "running" {
        sig.prop_running = true;
    }

    // 3. Active AZenith processes via /proc/*/cmdline
    match fs::read_dir("/proc") {
        Ok(entries) => {
            for entry in entries.flatten() {
                let name = entry.file_name();
                if !name.to_string_lossy().chars().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                if let Ok(bytes) = fs::read(entry.path().join("cmdline")) {
                    let s = String::from_utf8_lossy(&bytes);
                    if s.contains("sys.azenith-service") || s.contains("sys.azenith-appmonitoring")
                    {
                        sig.proc_active = true;
                        break;
                    }
                }
            }
        }
        Err(_) => {
            sig.probe_error = true;
        }
    }

    // 4. Recent API file activity (< 5 min)
    let api_dir = Path::new(config_dir).join("API");
    if api_dir.exists() {
        match fs::read_dir(&api_dir) {
            Ok(entries) => {
                let now = SystemTime::now();
                for entry in entries.flatten() {
                    if let Ok(meta) = entry.metadata() {
                        if let Ok(modified) = meta.modified() {
                            if now
                                .duration_since(modified)
                                .is_ok_and(|d| d <= Duration::from_secs(300))
                            {
                                sig.recent_api_activity = true;
                                break;
                            }
                        }
                    }
                }
            }
            Err(_) => {
                sig.probe_error = true;
            }
        }
    }

    resolve_ownership_mode(&sig)
}

pub struct AzenithAdapter {
    config_dir: String,
    cached_version: String,
}

impl AzenithAdapter {
    pub fn new(config_dir: String) -> Self {
        let cached_version = read_azenith_module_version();
        Self {
            config_dir,
            cached_version,
        }
    }

    pub fn ownership_mode(&self) -> OwnershipMode {
        probe_ownership_mode(&self.config_dir)
    }

    pub fn read_state(&self) -> AzState {
        let module_exists = Path::new("/data/adb/modules/AZenith").exists();
        let config_exists = Path::new(&self.config_dir).exists();
        if !module_exists && !config_exists {
            return AzState::default();
        }

        let prop_state = getprop("persist.sys.azenith.state");
        let running = prop_state == "running";
        let thermalcore_enabled = getprop("persist.sys.azenithconf.thermalcore") == "1";

        let profile_num = fs::read_to_string(format!("{}/API/current_profile", self.config_dir))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .unwrap_or(0);
        let profile = match profile_num {
            1 => AzProfile::Performance,
            2 => AzProfile::Balanced,
            3 => AzProfile::Eco,
            _ => AzProfile::Unknown,
        };

        let auto_mode = fs::read_to_string(format!("{}/API/current_modes", self.config_dir))
            .ok()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .map(|v| v == 1)
            .unwrap_or(false);

        let (active_game_pkg, active_game_pid) =
            parse_gameinfo(&format!("{}/API/gameinfo", self.config_dir));

        let refresh_rate_hz = parse_app_status_refresh(&format!("{}/app_status", self.config_dir));

        let mut conflict_warnings = Vec::new();
        if module_exists && !running {
            conflict_warnings.push(
                "AZenith module is installed but persist.sys.azenith.state is not running"
                    .to_string(),
            );
        }

        AzState {
            installed: true,
            running,
            version: if self.cached_version.is_empty() {
                "Detected".to_string()
            } else {
                self.cached_version.clone()
            },
            profile,
            auto_mode,
            thermalcore_enabled,
            active_game_pkg,
            active_game_pid,
            refresh_rate_hz,
            conflict_warnings,
        }
    }
}

pub fn build_resource_ownership(
    az_running: bool,
    gpu_floor_enabled: bool,
) -> Vec<ResourceOwnershipEntry> {
    let az_owner = if az_running {
        "AZenith"
    } else {
        "System/PowerHAL"
    };
    vec![
        ResourceOwnershipEntry {
            resource: "CPUFreq Governors & Max/Min Caps (policy0/policy4)".to_string(),
            owner: az_owner.to_string(),
            fas_access: "Read-only telemetry".to_string(),
            notes: "Never overwritten by Garnet FAS to prevent dual-writer conflicts".to_string(),
        },
        ResourceOwnershipEntry {
            resource: "Per-Task Uclamp (sched_setattr on Game Threads)".to_string(),
            owner: "Garnet FAS".to_string(),
            fas_access: "Exclusive active writer".to_string(),
            notes: "Direct WALT/EAS capacity hinting on UnityMain/RenderThread".to_string(),
        },
        ResourceOwnershipEntry {
            resource: "Top-App Cgroup Uclamp (/dev/cpuctl/top-app)".to_string(),
            owner: "Garnet FAS".to_string(),
            fas_access: "Active writer (restored on exit)".to_string(),
            notes: "Unclaimed by AZenith and PowerHAL".to_string(),
        },
        ResourceOwnershipEntry {
            resource: "Big Cluster core_ctl min_cpus (cpu4)".to_string(),
            owner: "Garnet FAS (game foreground)".to_string(),
            fas_access: "Active writer (restored to original)".to_string(),
            notes: "Adjusts active Cortex-A78 floor 2..4 during sustained misses".to_string(),
        },
        ResourceOwnershipEntry {
            resource: "Adreno 710 KGSL devfreq/min_freq".to_string(),
            owner: if gpu_floor_enabled {
                "Coordinated (Garnet FAS floor / Thermal cap)".to_string()
            } else {
                "System/PowerHAL".to_string()
            },
            fas_access: if gpu_floor_enabled {
                "Conditional floor only (thermal_pwrlevel==0)".to_string()
            } else {
                "Read-only telemetry".to_string()
            },
            notes: "Never touches max_freq or thermal_pwrlevel".to_string(),
        },
        ResourceOwnershipEntry {
            resource: "Thermal Zones & Cooling Devices".to_string(),
            owner: "QTI Thermal / mi_thermald / AZenith ThermalCore".to_string(),
            fas_access: "Read-only".to_string(),
            notes: "Thermal enforcement always overrides FAS FPS targets".to_string(),
        },
    ]
}

fn read_azenith_module_version() -> String {
    let Ok(raw) = fs::read_to_string("/data/adb/modules/AZenith/module.prop") else {
        return String::new();
    };
    for line in raw.lines() {
        if let Some(rest) = line.strip_prefix("version=") {
            return rest.trim().to_string();
        }
    }
    String::new()
}

pub fn parse_gameinfo(path: &str) -> (Option<String>, Option<u32>) {
    let Ok(raw) = fs::read_to_string(path) else {
        return (None, None);
    };
    let Some(first) = raw.lines().next() else {
        return (None, None);
    };
    let mut parts = first.split_whitespace();
    let Some(pkg) = parts.next() else {
        return (None, None);
    };
    if pkg == "NULL" || pkg.is_empty() {
        return (None, None);
    }
    let pid = parts
        .next()
        .and_then(|p| p.parse::<u32>().ok())
        .filter(|&p| p > 0);
    (Some(pkg.to_string()), pid)
}

fn parse_app_status_refresh(path: &str) -> Option<u32> {
    let raw = fs::read_to_string(path).ok()?;
    for line in raw.lines() {
        if let Some(val) = line.strip_prefix("refresh_rate ") {
            return val.trim().parse::<u32>().ok();
        }
    }
    None
}

#[cfg(target_os = "android")]
fn getprop(key: &str) -> String {
    extern "C" {
        fn __system_property_get(
            name: *const std::ffi::c_char,
            value: *mut std::ffi::c_char,
        ) -> i32;
    }
    let Ok(c_name) = std::ffi::CString::new(key) else {
        return String::new();
    };
    let mut buf = [0 as std::ffi::c_char; 128];
    let len = unsafe { __system_property_get(c_name.as_ptr(), buf.as_mut_ptr()) };
    if len <= 0 {
        return String::new();
    }
    unsafe { std::ffi::CStr::from_ptr(buf.as_ptr()) }
        .to_string_lossy()
        .trim()
        .to_string()
}

#[cfg(not(target_os = "android"))]
fn getprop(key: &str) -> String {
    std::process::Command::new("getprop")
        .arg(key)
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default()
}
