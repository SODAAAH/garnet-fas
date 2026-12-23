use crate::types::{
    ActivationTier, ControlLawMode, FasProfile, GlDriverMode, HwuiRendererMode, OperatingMode,
    SessionRecordingMode, SystemProfileMode,
};
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub const CURRENT_CONFIG_SCHEMA_VERSION: u32 = 5;
pub const LEGACY_V4_CONFIG_SCHEMA_VERSION: u32 = 4;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FasConfig {
    #[serde(default)]
    pub config_schema_version: u32,
    pub general: GeneralConfig,
    pub observer: ObserverConfig,
    pub thermal: ThermalConfig,
    pub hardware: HardwareConfig,
    #[serde(default)]
    pub threads: ThreadClassificationConfig,
    #[serde(default)]
    pub macro_orch: MacroConfig,
    pub profiles: ProfilesConfig,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaltPreset {
    #[serde(default)]
    pub up_rate_limit_us: Option<u64>,
    #[serde(default)]
    pub down_rate_limit_us: Option<u64>,
    #[serde(default)]
    pub hispeed_load: Option<u64>,
    #[serde(default)]
    pub hispeed_freq: Option<u64>,
    #[serde(default)]
    pub pl: Option<u64>,
}

impl WaltPreset {
    /// Returns allowlisted `(key, value)` pairs configured on this preset.
    pub fn entries(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        if let Some(v) = self.up_rate_limit_us {
            out.push(("up_rate_limit_us", v.to_string()));
        }
        if let Some(v) = self.down_rate_limit_us {
            out.push(("down_rate_limit_us", v.to_string()));
        }
        if let Some(v) = self.hispeed_load {
            out.push(("hispeed_load", v.clamp(1, 100).to_string()));
        }
        if let Some(v) = self.hispeed_freq {
            out.push(("hispeed_freq", v.to_string()));
        }
        if let Some(v) = self.pl {
            out.push(("pl", v.min(1).to_string()));
        }
        out
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WaltPresetsConfig {
    #[serde(default = "default_walt_gaming")]
    pub gaming: WaltPreset,
    #[serde(default = "default_walt_balanced")]
    pub balanced: WaltPreset,
    #[serde(default = "default_walt_eco")]
    pub eco: WaltPreset,
}

fn default_walt_gaming() -> WaltPreset {
    WaltPreset {
        up_rate_limit_us: Some(500),
        down_rate_limit_us: Some(10_000),
        hispeed_load: Some(85),
        hispeed_freq: None,
        pl: Some(1),
    }
}

fn default_walt_balanced() -> WaltPreset {
    WaltPreset {
        up_rate_limit_us: Some(1_000),
        down_rate_limit_us: Some(5_000),
        hispeed_load: Some(90),
        hispeed_freq: None,
        pl: None,
    }
}

fn default_walt_eco() -> WaltPreset {
    WaltPreset {
        up_rate_limit_us: Some(2_000),
        down_rate_limit_us: Some(2_000),
        hispeed_load: Some(95),
        hispeed_freq: None,
        pl: Some(0),
    }
}

impl Default for WaltPresetsConfig {
    fn default() -> Self {
        Self {
            gaming: default_walt_gaming(),
            balanced: default_walt_balanced(),
            eco: default_walt_eco(),
        }
    }
}

fn default_ufs_read_ahead_kb() -> u32 {
    512
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MacroConfig {
    #[serde(default)]
    pub enable_walt_tuning: bool,
    #[serde(default)]
    pub walt_presets: WaltPresetsConfig,
    #[serde(default)]
    pub enable_ufs_tuning: bool,
    #[serde(default = "default_ufs_read_ahead_kb")]
    pub ufs_read_ahead_kb: u32,
    #[serde(default)]
    pub enable_game_preload: bool,
    #[serde(default)]
    pub enable_thread_priority: bool,
    #[serde(default)]
    pub enable_bg_contention_mgmt: bool,
    #[serde(default)]
    pub enable_hwui_renderer_override: bool,
    #[serde(default)]
    pub hwui_renderer: HwuiRendererMode,
    #[serde(default)]
    pub enable_saturation_override: bool,
    #[serde(default = "default_saturation_one")]
    pub saturation_multiplier: f32,
    #[serde(default)]
    pub charge_hold_enabled: bool,
}

fn default_saturation_one() -> f32 {
    1.0
}

impl Default for MacroConfig {
    fn default() -> Self {
        Self {
            enable_walt_tuning: false,
            walt_presets: WaltPresetsConfig::default(),
            enable_ufs_tuning: false,
            ufs_read_ahead_kb: default_ufs_read_ahead_kb(),
            enable_game_preload: false,
            enable_thread_priority: false,
            enable_bg_contention_mgmt: false,
            enable_hwui_renderer_override: false,
            hwui_renderer: HwuiRendererMode::Default,
            enable_saturation_override: false,
            saturation_multiplier: 1.0,
            charge_hold_enabled: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GeneralConfig {
    pub operating_mode: OperatingMode,
    pub profile: FasProfile,
    pub log_level: String,
    pub poll_interval_ms: u64,
    pub ipc_socket_path: String,
    pub ipc_tcp_bind: String,
    pub ipc_token_path: String,
    pub diagnostics_dir: String,
    pub record_sessions: bool,
    #[serde(default)]
    pub session_recording_mode: SessionRecordingMode,
    #[serde(default)]
    pub daemon_little_affinity: bool,
    #[serde(default)]
    pub daemon_nice_10: bool,
    #[serde(default)]
    pub control_mode: ControlLawMode,
    #[serde(default)]
    pub activation_tier: ActivationTier,
    #[serde(default)]
    pub system_profile_mode: SystemProfileMode,
    #[serde(default)]
    pub disable_all_tweaks: bool,
    #[serde(default)]
    pub enable_profile_notifications: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ObserverConfig {
    pub use_surfaceflinger: bool,
    pub use_ebpf_uprobe: bool,
    pub frame_window_size: usize,
    pub idle_gap_threshold_ms: f64,
    pub missed_deadline_tolerance_pct: f64,
}

fn default_true() -> bool {
    true
}

pub const BATTERY_CRITICAL_MAX_TEMP_C: f64 = 44.5;
pub const LEGACY_SKIN_WARN_DEFAULT_C: f64 = 46.5;
pub const LEGACY_BATTERY_WARN_DEFAULT_C: f64 = 44.5;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThermalConfig {
    pub cpu_warn_temp_c: f64,
    pub cpu_critical_temp_c: f64,
    pub gpu_warn_temp_c: f64,
    pub gpu_critical_temp_c: f64,
    pub skin_warn_temp_c: f64,
    #[serde(default = "default_skin_critical_temp_c")]
    pub skin_critical_temp_c: f64,
    pub battery_warn_temp_c: f64,
    #[serde(default = "default_battery_critical_temp_c")]
    pub battery_critical_temp_c: f64,
    #[serde(default = "default_cpu_taper_ref_temp_c")]
    pub cpu_taper_ref_temp_c: f64,
    #[serde(default = "default_gpu_taper_ref_temp_c")]
    pub gpu_taper_ref_temp_c: f64,
    #[serde(default = "default_skin_taper_ref_temp_c")]
    pub skin_taper_ref_temp_c: f64,
    #[serde(default = "default_battery_taper_ref_temp_c")]
    pub battery_taper_ref_temp_c: f64,
    #[serde(default = "default_recovery_hysteresis_c")]
    pub recovery_hysteresis_c: f64,
    #[serde(default = "default_silicon_hysteresis_c")]
    pub silicon_hysteresis_c: f64,
    #[serde(default = "default_silicon_critical_hysteresis_c")]
    pub silicon_critical_hysteresis_c: f64,
    #[serde(default = "default_chassis_hysteresis_c")]
    pub chassis_hysteresis_c: f64,
    #[serde(default = "default_chassis_critical_hysteresis_c")]
    pub chassis_critical_hysteresis_c: f64,
    #[serde(default = "default_taper_margin_c")]
    pub taper_margin_c: f64,
    #[serde(default = "default_thermal_lookahead_s")]
    pub thermal_lookahead_s: f32,
    #[serde(default = "default_thermal_guard_max_uclamp")]
    pub thermal_guard_max_uclamp: u32,
    #[serde(default = "default_thermal_guard_min_uclamp")]
    pub thermal_guard_min_uclamp: u32,
    #[serde(default = "default_thermal_guard_big_min_cpus")]
    pub thermal_guard_big_min_cpus: u32,
}

fn default_skin_critical_temp_c() -> f64 {
    47.5
}

fn default_battery_critical_temp_c() -> f64 {
    44.5
}

fn default_cpu_taper_ref_temp_c() -> f64 {
    78.0
}

fn default_gpu_taper_ref_temp_c() -> f64 {
    74.0
}

fn default_skin_taper_ref_temp_c() -> f64 {
    46.5
}

fn default_battery_taper_ref_temp_c() -> f64 {
    44.5
}

fn default_recovery_hysteresis_c() -> f64 {
    3.0
}

fn default_silicon_hysteresis_c() -> f64 {
    3.0
}

fn default_silicon_critical_hysteresis_c() -> f64 {
    5.0
}

fn default_chassis_hysteresis_c() -> f64 {
    1.0
}

fn default_chassis_critical_hysteresis_c() -> f64 {
    1.5
}

fn default_taper_margin_c() -> f64 {
    3.5
}

fn default_thermal_lookahead_s() -> f32 {
    4.0
}

fn default_thermal_guard_max_uclamp() -> u32 {
    320
}

fn default_thermal_guard_min_uclamp() -> u32 {
    160
}

fn default_thermal_guard_big_min_cpus() -> u32 {
    2
}

impl ThermalConfig {
    /// Validates the 3-zone thermal policy thresholds, hysteresis ordering, safety ceiling,
    /// predictive-taper bounds, and Zone 1 actuation cap bounds.
    pub fn validate(&self) -> Result<(), String> {
        let floats = [
            ("cpu_warn_temp_c", self.cpu_warn_temp_c),
            ("cpu_critical_temp_c", self.cpu_critical_temp_c),
            ("gpu_warn_temp_c", self.gpu_warn_temp_c),
            ("gpu_critical_temp_c", self.gpu_critical_temp_c),
            ("skin_warn_temp_c", self.skin_warn_temp_c),
            ("skin_critical_temp_c", self.skin_critical_temp_c),
            ("battery_warn_temp_c", self.battery_warn_temp_c),
            ("battery_critical_temp_c", self.battery_critical_temp_c),
            ("cpu_taper_ref_temp_c", self.cpu_taper_ref_temp_c),
            ("gpu_taper_ref_temp_c", self.gpu_taper_ref_temp_c),
            ("skin_taper_ref_temp_c", self.skin_taper_ref_temp_c),
            ("battery_taper_ref_temp_c", self.battery_taper_ref_temp_c),
            ("recovery_hysteresis_c", self.recovery_hysteresis_c),
            ("silicon_hysteresis_c", self.silicon_hysteresis_c),
            (
                "silicon_critical_hysteresis_c",
                self.silicon_critical_hysteresis_c,
            ),
            ("chassis_hysteresis_c", self.chassis_hysteresis_c),
            (
                "chassis_critical_hysteresis_c",
                self.chassis_critical_hysteresis_c,
            ),
            ("taper_margin_c", self.taper_margin_c),
            ("thermal_lookahead_s", self.thermal_lookahead_s as f64),
        ];
        for (name, v) in floats {
            if !v.is_finite() {
                return Err(format!("thermal.{} must be finite", name));
            }
        }
        if self.battery_critical_temp_c > BATTERY_CRITICAL_MAX_TEMP_C {
            return Err(format!(
                "thermal.battery_critical_temp_c ({}) exceeds hard safety ceiling ({})",
                self.battery_critical_temp_c, BATTERY_CRITICAL_MAX_TEMP_C
            ));
        }
        for (domain, warn, crit, warn_hyst, crit_hyst) in [
            (
                "cpu",
                self.cpu_warn_temp_c,
                self.cpu_critical_temp_c,
                self.silicon_hysteresis_c,
                self.silicon_critical_hysteresis_c,
            ),
            (
                "gpu",
                self.gpu_warn_temp_c,
                self.gpu_critical_temp_c,
                self.silicon_hysteresis_c,
                self.silicon_critical_hysteresis_c,
            ),
            (
                "skin",
                self.skin_warn_temp_c,
                self.skin_critical_temp_c,
                self.chassis_hysteresis_c,
                self.chassis_critical_hysteresis_c,
            ),
            (
                "battery",
                self.battery_warn_temp_c,
                self.battery_critical_temp_c,
                self.chassis_hysteresis_c,
                self.chassis_critical_hysteresis_c,
            ),
        ] {
            if warn >= crit {
                return Err(format!(
                    "thermal.{}_warn_temp_c ({}) must be < {}_critical_temp_c ({})",
                    domain, warn, domain, crit
                ));
            }
            if warn_hyst <= 0.0 || crit_hyst <= 0.0 {
                return Err(format!(
                    "thermal.{} hysteresis values must be > 0.0 (warn_hyst={}, crit_hyst={})",
                    domain, warn_hyst, crit_hyst
                ));
            }
            let crit_exit = crit - crit_hyst;
            let warn_exit = warn - warn_hyst;
            if crit_exit < warn_exit {
                return Err(format!(
                    "thermal.{} exit ordering inverted: critical_exit ({}) < warn_exit ({})",
                    domain, crit_exit, warn_exit
                ));
            }
        }
        if self.recovery_hysteresis_c <= 0.0 {
            return Err(format!(
                "thermal.recovery_hysteresis_c ({}) must be > 0.0",
                self.recovery_hysteresis_c
            ));
        }
        if self.thermal_guard_min_uclamp == 0
            || self.thermal_guard_min_uclamp > self.thermal_guard_max_uclamp
            || self.thermal_guard_max_uclamp > 1024
        {
            return Err(format!(
                "thermal guard uclamp bounds invalid: min={}, max={} (require 0 < min <= max <= 1024)",
                self.thermal_guard_min_uclamp, self.thermal_guard_max_uclamp
            ));
        }
        if !(2..=4).contains(&self.thermal_guard_big_min_cpus) {
            return Err(format!(
                "thermal.thermal_guard_big_min_cpus ({}) must be in 2..=4",
                self.thermal_guard_big_min_cpus
            ));
        }
        if self.taper_margin_c < 0.5 {
            return Err(format!(
                "thermal.taper_margin_c ({}) must be >= 0.5",
                self.taper_margin_c
            ));
        }
        if !(0.0..=15.0).contains(&self.thermal_lookahead_s) {
            return Err(format!(
                "thermal.thermal_lookahead_s ({}) must be in 0.0..=15.0",
                self.thermal_lookahead_s
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HardwareConfig {
    pub allow_task_uclamp: bool,
    #[serde(default)]
    pub allow_cgroup_uclamp: bool,
    pub allow_core_ctl_min_cpus: bool,
    pub allow_gpu_min_freq: bool,
    #[serde(default = "default_single_core_sat_pct")]
    pub single_core_saturation_pct: f64,
    #[serde(default)]
    pub top_app_uclamp_cap: u32,
    #[serde(default)]
    pub enable_anti_bounce_hold: bool,
    #[serde(default = "default_placement_hold_ms")]
    pub placement_hold_ms: u64,
}

fn default_single_core_sat_pct() -> f64 {
    88.0
}

fn default_placement_hold_ms() -> u64 {
    8000
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThreadClassificationConfig {
    #[serde(default = "default_tier1_weight")]
    pub tier1_weight: f64,
    #[serde(default = "default_tier2_weight")]
    pub tier2_weight: f64,
    #[serde(default = "default_tier3_weight")]
    pub tier3_weight: f64,
    #[serde(default = "default_tier1_patterns")]
    pub tier1_patterns: Vec<String>,
    #[serde(default = "default_tier2_patterns")]
    pub tier2_patterns: Vec<String>,
    #[serde(default = "default_tier3_patterns")]
    pub tier3_patterns: Vec<String>,
    #[serde(default)]
    pub enable_experimental_engines: bool,
    #[serde(default = "default_true")]
    pub auto_discover_hot_tids: bool,
}

fn default_tier1_weight() -> f64 {
    1.00
}
fn default_tier2_weight() -> f64 {
    0.75
}
fn default_tier3_weight() -> f64 {
    0.40
}
fn default_tier1_patterns() -> Vec<String> {
    vec!["UnityMain".to_string(), "RenderThread".to_string()]
}
fn default_tier2_patterns() -> Vec<String> {
    vec!["UnityGfxDeviceW".to_string()]
}
fn default_tier3_patterns() -> Vec<String> {
    vec!["Job.Worker".to_string()]
}

impl Default for ThreadClassificationConfig {
    fn default() -> Self {
        Self {
            tier1_weight: default_tier1_weight(),
            tier2_weight: default_tier2_weight(),
            tier3_weight: default_tier3_weight(),
            tier1_patterns: default_tier1_patterns(),
            tier2_patterns: default_tier2_patterns(),
            tier3_patterns: default_tier3_patterns(),
            enable_experimental_engines: false,
            auto_discover_hot_tids: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileTuning {
    pub target_fps: u32,
    pub trigger_windows: u32,
    pub recover_windows: u32,
    pub cooldown_ms: u64,
    pub max_uclamp_min: u32,
    pub max_big_min_cpus: u32,
    pub max_gpu_floor_hz: u64,
    pub sensitivity: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfilesConfig {
    pub balanced: ProfileTuning,
    pub gaming: ProfileTuning,
    pub competitive: ProfileTuning,
    pub custom: ProfileTuning,
}

impl ProfilesConfig {
    pub fn for_profile(&self, profile: FasProfile) -> &ProfileTuning {
        match profile {
            FasProfile::Balanced => &self.balanced,
            FasProfile::Gaming => &self.gaming,
            FasProfile::Competitive => &self.competitive,
            FasProfile::Custom => &self.custom,
        }
    }

    pub fn for_profile_mut(&mut self, profile: FasProfile) -> &mut ProfileTuning {
        match profile {
            FasProfile::Balanced => &mut self.balanced,
            FasProfile::Gaming => &mut self.gaming,
            FasProfile::Competitive => &mut self.competitive,
            FasProfile::Custom => &mut self.custom,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameProfileEntry {
    pub package: String,
    pub display_name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    pub target_fps: u32,
    pub profile: FasProfile,
    #[serde(default)]
    pub monitoring_only: bool,
    #[serde(default)]
    pub renderer_hint: String,
    #[serde(default)]
    pub critical_threads: Vec<String>,
    #[serde(default)]
    pub last_benchmark_avg_fps: f64,
    #[serde(default)]
    pub last_benchmark_1pct_low: f64,
    #[serde(default)]
    pub gl_driver: GlDriverMode,
    #[serde(default)]
    pub lite_mode: bool,
    #[serde(default)]
    pub dnd_during_game: bool,
    #[serde(default)]
    pub display_refresh_override_hz: Option<u32>,
    #[serde(default)]
    pub gamemanager_downscale: Option<f32>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct GamesConfig {
    #[serde(default)]
    pub games: Vec<GameProfileEntry>,
}

impl Default for FasConfig {
    fn default() -> Self {
        Self {
            config_schema_version: CURRENT_CONFIG_SCHEMA_VERSION,
            general: GeneralConfig {
                operating_mode: OperatingMode::MonitoringOnly,
                profile: FasProfile::Gaming,
                log_level: "info".to_string(),
                poll_interval_ms: 750,
                ipc_socket_path: "/data/adb/garnet-fas/run/fas.sock".to_string(),
                ipc_tcp_bind: "127.0.0.1:47621".to_string(),
                ipc_token_path: "/data/adb/garnet-fas/run/ipc.token".to_string(),
                diagnostics_dir: "/data/adb/garnet-fas/diagnostics".to_string(),
                record_sessions: true,
                session_recording_mode: SessionRecordingMode::ManualMatch,
                daemon_little_affinity: false,
                daemon_nice_10: false,
                control_mode: ControlLawMode::AdpfPid,
                activation_tier: ActivationTier::MonitorOnly,
                system_profile_mode: SystemProfileMode::Auto,
                disable_all_tweaks: false,
                enable_profile_notifications: false,
            },
            observer: ObserverConfig {
                use_surfaceflinger: true,
                use_ebpf_uprobe: true,
                frame_window_size: 120,
                idle_gap_threshold_ms: 250.0,
                missed_deadline_tolerance_pct: 12.0,
            },
            thermal: ThermalConfig {
                cpu_warn_temp_c: 78.0,
                cpu_critical_temp_c: 86.0,
                gpu_warn_temp_c: 74.0,
                gpu_critical_temp_c: 82.0,
                skin_warn_temp_c: 45.5,
                skin_critical_temp_c: 47.5,
                battery_warn_temp_c: 42.5,
                battery_critical_temp_c: 44.5,
                cpu_taper_ref_temp_c: 78.0,
                gpu_taper_ref_temp_c: 74.0,
                skin_taper_ref_temp_c: 46.5,
                battery_taper_ref_temp_c: 44.5,
                recovery_hysteresis_c: 3.0,
                silicon_hysteresis_c: 3.0,
                silicon_critical_hysteresis_c: 5.0,
                chassis_hysteresis_c: 1.0,
                chassis_critical_hysteresis_c: 1.5,
                taper_margin_c: 3.5,
                thermal_lookahead_s: 4.0,
                thermal_guard_max_uclamp: 320,
                thermal_guard_min_uclamp: 160,
                thermal_guard_big_min_cpus: 2,
            },
            hardware: HardwareConfig {
                allow_task_uclamp: true,
                allow_cgroup_uclamp: false,
                allow_core_ctl_min_cpus: false,
                allow_gpu_min_freq: false,
                single_core_saturation_pct: 88.0,
                top_app_uclamp_cap: 0,
                enable_anti_bounce_hold: true,
                placement_hold_ms: 8000,
            },
            threads: ThreadClassificationConfig::default(),
            macro_orch: MacroConfig::default(),
            profiles: ProfilesConfig {
                balanced: ProfileTuning {
                    target_fps: 120,
                    trigger_windows: 3,
                    recover_windows: 6,
                    cooldown_ms: 1200,
                    max_uclamp_min: 384,
                    max_big_min_cpus: 3,
                    max_gpu_floor_hz: 500_000_000,
                    sensitivity: 0.45,
                },
                gaming: ProfileTuning {
                    target_fps: 120,
                    trigger_windows: 2,
                    recover_windows: 5,
                    cooldown_ms: 750,
                    max_uclamp_min: 640,
                    max_big_min_cpus: 4,
                    max_gpu_floor_hz: 650_000_000,
                    sensitivity: 0.70,
                },
                competitive: ProfileTuning {
                    target_fps: 120,
                    trigger_windows: 2,
                    recover_windows: 8,
                    cooldown_ms: 500,
                    max_uclamp_min: 768,
                    max_big_min_cpus: 4,
                    max_gpu_floor_hz: 734_000_000,
                    sensitivity: 0.88,
                },
                custom: ProfileTuning {
                    target_fps: 120,
                    trigger_windows: 2,
                    recover_windows: 5,
                    cooldown_ms: 750,
                    max_uclamp_min: 640,
                    max_big_min_cpus: 4,
                    max_gpu_floor_hz: 650_000_000,
                    sensitivity: 0.70,
                },
            },
        }
    }
}

pub fn load_config(path: &Path) -> Result<FasConfig, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed reading config {}: {}", path.display(), e))?;
    let cfg: FasConfig =
        toml::from_str(&raw).map_err(|e| format!("Failed parsing TOML {}: {}", path.display(), e))?;
    cfg.thermal.validate()?;
    Ok(cfg)
}

pub fn save_config_atomic(path: &Path, cfg: &FasConfig) -> Result<(), String> {
    let serialized =
        toml::to_string_pretty(cfg).map_err(|e| format!("Failed serializing config: {}", e))?;
    write_atomic(path, serialized.as_bytes())
}

pub fn load_games(path: &Path) -> Result<GamesConfig, String> {
    let raw = fs::read_to_string(path)
        .map_err(|e| format!("Failed reading games {}: {}", path.display(), e))?;
    toml::from_str(&raw).map_err(|e| format!("Failed parsing games {}: {}", path.display(), e))
}

pub fn save_games_atomic(path: &Path, games: &GamesConfig) -> Result<(), String> {
    let serialized =
        toml::to_string_pretty(games).map_err(|e| format!("Failed serializing games: {}", e))?;
    write_atomic(path, serialized.as_bytes())
}

pub fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed creating dir {}: {}", parent.display(), e))?;
    }
    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_name = format!(
        "{}.tmp.{}.{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("file"),
        pid,
        nanos
    );
    let tmp = path.with_file_name(tmp_name);
    {
        let mut f = File::create(&tmp)
            .map_err(|e| format!("Failed creating temp {}: {}", tmp.display(), e))?;
        f.write_all(data)
            .map_err(|e| format!("Failed writing {}: {}", tmp.display(), e))?;
        f.sync_all()
            .map_err(|e| format!("Failed syncing {}: {}", tmp.display(), e))?;
    }
    fs::rename(&tmp, path).map_err(|e| format!("Failed renaming {}: {}", path.display(), e))?;
    #[cfg(unix)]
    if let Some(parent) = path.parent() {
        if let Ok(dir) = File::open(parent) {
            let _ = dir.sync_all();
        }
    }
    Ok(())
}

/// Deep-merges `user_val` on top of `default_val`: preserves explicit user keys while adding new defaults.
fn merge_toml_values(default_val: &mut toml::Value, user_val: toml::Value) {
    if let (toml::Value::Table(def_tbl), toml::Value::Table(user_tbl)) = (default_val, user_val) {
        for (k, v) in user_tbl {
            if let Some(existing) = def_tbl.get_mut(&k) {
                if existing.is_table() && v.is_table() {
                    merge_toml_values(existing, v);
                } else {
                    *existing = v;
                }
            } else {
                def_tbl.insert(k, v);
            }
        }
    }
}

/// Migrates and merges an existing `garnet-fas.toml` with shipped defaults, preserving explicit user values.
/// Backs up the existing file prior to atomic replacement; never overwrites a valid file on error.
pub fn merge_config_file(
    user_cfg_path: &Path,
    defaults_cfg_path: Option<&Path>,
) -> Result<FasConfig, String> {
    let default_cfg = match defaults_cfg_path {
        Some(p) if p.exists() => load_config(p)?,
        _ => FasConfig::default(),
    };
    if !user_cfg_path.exists() {
        save_config_atomic(user_cfg_path, &default_cfg)?;
        return Ok(default_cfg);
    }

    let raw_user = fs::read_to_string(user_cfg_path).map_err(|e| {
        format!(
            "Failed reading existing config {}: {}",
            user_cfg_path.display(),
            e
        )
    })?;
    let user_val: toml::Value = toml::from_str(&raw_user)
        .map_err(|e| format!("Invalid TOML in {}: {}", user_cfg_path.display(), e))?;

    let mut merged_val = toml::Value::try_from(&default_cfg)
        .map_err(|e| format!("Failed encoding default config: {}", e))?;
    let user_schema_version = user_val
        .get("config_schema_version")
        .and_then(|v| v.as_integer())
        .unwrap_or(0)
        .max(0) as u32;
    let had_azenith_section = user_val.get("azenith").is_some();
    let legacy_missing_skin_crit = user_val
        .get("thermal")
        .and_then(|t| t.get("skin_critical_temp_c"))
        .is_none();
    let legacy_missing_batt_crit = user_val
        .get("thermal")
        .and_then(|t| t.get("battery_critical_temp_c"))
        .is_none();
    let user_has_recording_mode = user_val
        .get("general")
        .and_then(|g| g.get("session_recording_mode"))
        .is_some();
    let user_record_sessions = user_val
        .get("general")
        .and_then(|g| g.get("record_sessions"))
        .and_then(|v| v.as_bool());
    merge_toml_values(&mut merged_val, user_val);

    // Migrate ONLY known shipped pre-v3.2.3 chassis warning defaults (46.5 / 44.5) when the
    // corresponding critical key was absent from the original TOML. Never overwrite custom values.
    if let Some(th_tbl) = merged_val.get_mut("thermal").and_then(|v| v.as_table_mut()) {
        if legacy_missing_skin_crit {
            if let Some(w) = th_tbl.get("skin_warn_temp_c").and_then(|v| v.as_float()) {
                if (w - LEGACY_SKIN_WARN_DEFAULT_C).abs() < 1e-6 {
                    th_tbl.insert(
                        "skin_warn_temp_c".to_string(),
                        toml::Value::Float(default_cfg.thermal.skin_warn_temp_c),
                    );
                }
            }
        }
        if legacy_missing_batt_crit {
            if let Some(w) = th_tbl.get("battery_warn_temp_c").and_then(|v| v.as_float()) {
                if (w - LEGACY_BATTERY_WARN_DEFAULT_C).abs() < 1e-6 {
                    th_tbl.insert(
                        "battery_warn_temp_c".to_string(),
                        toml::Value::Float(default_cfg.thermal.battery_warn_temp_c),
                    );
                }
            }
        }
    }

    // Strip legacy [azenith] section if present in older on-device configs.
    if let Some(root_tbl) = merged_val.as_table_mut() {
        root_tbl.remove("azenith");
        root_tbl.insert(
            "config_schema_version".to_string(),
            toml::Value::Integer(CURRENT_CONFIG_SCHEMA_VERSION as i64),
        );
    }
    let is_legacy_pre_v4 = user_schema_version < LEGACY_V4_CONFIG_SCHEMA_VERSION
        || had_azenith_section
        || legacy_missing_skin_crit
        || legacy_missing_batt_crit;
    let is_legacy_pre_v5 = user_schema_version < CURRENT_CONFIG_SCHEMA_VERSION;
    if is_legacy_pre_v5 {
        if let Some(gen_tbl) = merged_val.get_mut("general").and_then(|v| v.as_table_mut()) {
            // Never silently enable AutoActiveGameUse during migration; preserve explicit disable.
            let target_mode = if user_record_sessions == Some(false) {
                "disabled"
            } else {
                "manual_match"
            };
            if is_legacy_pre_v4 || !user_has_recording_mode || user_record_sessions == Some(false) {
                gen_tbl.insert(
                    "session_recording_mode".to_string(),
                    toml::Value::String(target_mode.to_string()),
                );
            } else if gen_tbl
                .get("session_recording_mode")
                .and_then(|v| v.as_str())
                == Some("auto_active_game_use")
            {
                // Pre-v5 configs cannot silently carry auto-qualification without explicit v5 opt-in.
                gen_tbl.insert(
                    "session_recording_mode".to_string(),
                    toml::Value::String(target_mode.to_string()),
                );
            }
        }
    }
    if is_legacy_pre_v4 {
        if let Some(gen_tbl) = merged_val.get_mut("general").and_then(|v| v.as_table_mut()) {
            gen_tbl.insert(
                "operating_mode".to_string(),
                toml::Value::String("monitoring_only".to_string()),
            );
            gen_tbl.insert(
                "activation_tier".to_string(),
                toml::Value::String("monitor_only".to_string()),
            );
            gen_tbl.insert(
                "daemon_little_affinity".to_string(),
                toml::Value::Boolean(false),
            );
            gen_tbl.insert("daemon_nice_10".to_string(), toml::Value::Boolean(false));
        }
        if let Some(hw_tbl) = merged_val.get_mut("hardware").and_then(|v| v.as_table_mut()) {
            hw_tbl.insert(
                "allow_cgroup_uclamp".to_string(),
                toml::Value::Boolean(false),
            );
            hw_tbl.insert(
                "allow_core_ctl_min_cpus".to_string(),
                toml::Value::Boolean(false),
            );
            hw_tbl.insert(
                "allow_gpu_min_freq".to_string(),
                toml::Value::Boolean(false),
            );
        }
        if let Some(th_tbl) = merged_val.get_mut("threads").and_then(|v| v.as_table_mut()) {
            th_tbl.insert(
                "enable_experimental_engines".to_string(),
                toml::Value::Boolean(false),
            );
        }
        if let Some(m_tbl) = merged_val.get_mut("macro_orch").and_then(|v| v.as_table_mut()) {
            m_tbl.insert(
                "enable_walt_tuning".to_string(),
                toml::Value::Boolean(false),
            );
            m_tbl.insert(
                "enable_ufs_tuning".to_string(),
                toml::Value::Boolean(false),
            );
            m_tbl.insert(
                "enable_game_preload".to_string(),
                toml::Value::Boolean(false),
            );
            m_tbl.insert(
                "enable_thread_priority".to_string(),
                toml::Value::Boolean(false),
            );
            m_tbl.insert(
                "enable_bg_contention_mgmt".to_string(),
                toml::Value::Boolean(false),
            );
            m_tbl.insert(
                "enable_hwui_renderer_override".to_string(),
                toml::Value::Boolean(false),
            );
            m_tbl.insert(
                "hwui_renderer".to_string(),
                toml::Value::String("default".to_string()),
            );
            m_tbl.insert(
                "enable_saturation_override".to_string(),
                toml::Value::Boolean(false),
            );
            m_tbl.insert("saturation_multiplier".to_string(), toml::Value::Float(1.0));
            m_tbl.insert(
                "charge_hold_enabled".to_string(),
                toml::Value::Boolean(false),
            );
        }
    }

    let merged_cfg: FasConfig = merged_val
        .try_into()
        .map_err(|e| format!("Merged config failed schema validation: {}", e))?;
    merged_cfg.thermal.validate()?;

    let serialized = toml::to_string_pretty(&merged_cfg)
        .map_err(|e| format!("Failed serializing config: {}", e))?;
    if serialized == raw_user {
        return Ok(merged_cfg);
    }

    let backup_path = backup_path_for(user_cfg_path);
    write_atomic(&backup_path, raw_user.as_bytes())?;
    write_atomic(user_cfg_path, serialized.as_bytes())?;
    Ok(merged_cfg)
}

/// Merges existing `games.toml` with shipped defaults, preserving all user-configured games and settings.
pub fn merge_games_file(
    user_games_path: &Path,
    defaults_games_path: Option<&Path>,
) -> Result<GamesConfig, String> {
    let default_games = match defaults_games_path {
        Some(p) if p.exists() => load_games(p)?,
        _ => GamesConfig::default(),
    };
    if !user_games_path.exists() {
        save_games_atomic(user_games_path, &default_games)?;
        return Ok(default_games);
    }

    let raw_user = fs::read_to_string(user_games_path).map_err(|e| {
        format!(
            "Failed reading existing games {}: {}",
            user_games_path.display(),
            e
        )
    })?;
    let mut merged = load_games(user_games_path)?;
    for def_entry in default_games.games {
        if !merged.games.iter().any(|g| g.package == def_entry.package) {
            merged.games.push(def_entry);
        }
    }

    let backup_path = backup_path_for(user_games_path);
    write_atomic(&backup_path, raw_user.as_bytes())?;
    save_games_atomic(user_games_path, &merged)?;
    Ok(merged)
}

fn backup_path_for(path: &Path) -> std::path::PathBuf {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let fname = path
        .file_name()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "config".to_string());
    path.with_file_name(format!("{}.bak.{}", fname, ts))
}
