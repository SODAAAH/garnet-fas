use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ActivationTier {
    #[default]
    MonitorOnly,
    Controlled,
    Autonomous,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemProfileMode {
    #[default]
    Auto,
    Gaming,
    Balanced,
    Eco,
    Disabled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScreenState {
    On,
    Off,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GlDriverMode {
    #[default]
    Default,
    Angle,
    Native,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HwuiRendererMode {
    #[default]
    Default,
    SkiaGl,
    SkiaVk,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalStage {
    #[default]
    Nominal,
    PredictiveSoftTaper,
    HardThermalLimited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SensorFreshnessState {
    #[default]
    Observing,
    Fresh,
    Estimated,
    Stale,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalSupervisorState {
    #[default]
    Observing,
    Normal,
    Warning,
    StaleHold,
    EmergencyBrake,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct DomainFreshnessTelemetry {
    pub domain: String,
    #[serde(default)]
    pub last_valid_ms: Option<u64>,
    #[serde(default)]
    pub age_ms: Option<u64>,
    #[serde(default)]
    pub consecutive_failures: u32,
    #[serde(default)]
    pub state: SensorFreshnessState,
    #[serde(default)]
    pub unchanged_120s_diagnostic: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalZone {
    #[default]
    Normal,
    ThermalGuard,
    ThermalLimited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CgroupVersion {
    V1,
    V2,
    #[default]
    Unknown,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CgroupMountInfo {
    #[serde(default)]
    pub version: CgroupVersion,
    #[serde(default)]
    pub cpuset_mount: Option<String>,
    #[serde(default)]
    pub cpu_mount: Option<String>,
    #[serde(default)]
    pub unified_mount: Option<String>,
    #[serde(default)]
    pub mount_root: String,
    #[serde(default)]
    pub bg_cgroup_file: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct CpuPolicyInfo {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub related_cpus: Vec<u32>,
    #[serde(default)]
    pub governor: String,
    #[serde(default)]
    pub available_frequencies_khz: Vec<u64>,
    #[serde(default)]
    pub walt_tunables: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct KgslCapabilities {
    #[serde(default)]
    pub available: bool,
    #[serde(default)]
    pub kgsl_floor_available: bool,
    #[serde(default)]
    pub available_frequencies_hz: Vec<u64>,
    #[serde(default)]
    pub min_freq_writable: bool,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct JournalSummary {
    #[serde(default)]
    pub total_entries: usize,
    #[serde(default)]
    pub owned_count: usize,
    #[serde(default)]
    pub recovering_count: usize,
    #[serde(default)]
    pub external_override_count: usize,
    #[serde(default)]
    pub restored_count: usize,
    #[serde(default)]
    pub error_safe_mode: bool,
    #[serde(default)]
    pub error_safe_reason: Option<String>,
    #[serde(default)]
    pub boot_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ChargeNodeStatus {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub classification: String,
    #[serde(default)]
    pub present: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct MacroCapabilities {
    #[serde(default)]
    pub angle_driver_available: bool,
    #[serde(default)]
    pub angle_reason: String,
    #[serde(default)]
    pub hwui_override_supported: bool,
    #[serde(default)]
    pub hwui_reason: String,
    #[serde(default)]
    pub resetprop_available: bool,
    #[serde(default)]
    pub gamemanager_downscale_available: bool,
    #[serde(default)]
    pub gamemanager_reason: String,
    #[serde(default, alias = "color_scheme_available")]
    pub saturation_override_available: bool,
    #[serde(default)]
    pub saturation_reason: String,
    #[serde(default)]
    pub charge_guard_status: String,
    #[serde(default)]
    pub charge_guard_locked: bool,
    #[serde(default)]
    pub charge_nodes: Vec<ChargeNodeStatus>,
    #[serde(default)]
    pub lite_mode_freq_cap_status: String,
    #[serde(default)]
    pub stage2_supported: bool,
    #[serde(default)]
    pub walt_available: bool,
    #[serde(default)]
    pub walt_tunables: Vec<String>,
    #[serde(default)]
    pub ufs_read_ahead_paths: Vec<String>,
    #[serde(default)]
    pub bg_contention_file: Option<String>,
    #[serde(default)]
    pub bg_contention_version: CgroupVersion,
    #[serde(default)]
    pub cgroup_info: CgroupMountInfo,
    #[serde(default)]
    pub cpu_policies: Vec<CpuPolicyInfo>,
    #[serde(default)]
    pub kgsl: KgslCapabilities,
    #[serde(default)]
    pub advised_preload_mib: u64,
    #[serde(default)]
    pub active_macros: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlLawMode {
    #[default]
    AdpfPid,
    DiscreteTiers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OperatingMode {
    Disabled,
    MonitoringOnly,
    Adaptive,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FasProfile {
    Balanced,
    Gaming,
    Competitive,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControllerState {
    Idle,
    Observing,
    Stable,
    CpuRequest,
    GpuRequest,
    BalancedRequest,
    ThermalLimited,
    Recovery,
    ErrorSafeMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BottleneckClass {
    Stable,
    CpuBound,
    GpuBound,
    CombinedCpuGpu,
    ThermalLimited,
    MemoryOrBandwidthLimited,
    Unknown,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct BottleneckSignals {
    #[serde(default)]
    pub gpu_saturated: bool,
    #[serde(default)]
    pub cpu_saturated: bool,
    #[serde(default)]
    pub little_saturated: bool,
    #[serde(default)]
    pub thermal_warning: bool,
    #[serde(default)]
    pub hw_thermal_throttled: bool,
    #[serde(default)]
    pub simultaneous_flags: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FrameSourceKind {
    SurfaceFlingerPresentation,
    EbpfQueueBufferSubmission,
    SyntheticTest,
    Unavailable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SceneState {
    #[default]
    Unknown,
    Transitioning,
    ActiveGameplay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CpuBoundEvidenceKind {
    #[default]
    None,
    TierASchedstat,
    TierAPsiWithDemand,
    TierBLittleCoreSustained,
    TierBBigClusterUnsaturatedGpu,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MetricConfidence {
    Measured,
    Estimated,
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameSample {
    pub desired_present_ns: u64,
    pub actual_present_ns: u64,
    pub frame_ready_ns: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameMetrics {
    pub timestamp_ms: u64,
    pub source: FrameSourceKind,
    pub confidence: MetricConfidence,
    pub target_fps: u32,
    pub display_refresh_hz: f64,
    pub sample_count: usize,
    pub current_fps: f64,
    pub avg_fps: f64,
    pub low_1pct_fps: f64,
    pub low_0_1pct_fps: f64,
    pub avg_frame_time_ms: f64,
    pub p50_frame_time_ms: f64,
    pub p95_frame_time_ms: f64,
    pub p99_frame_time_ms: f64,
    pub frame_time_variance_ms2: f64,
    pub missed_deadlines: u32,
    pub missed_deadline_ratio: f64,
    pub jank_events: u32,
    pub recent_frame_times_ms: Vec<f64>,
    #[serde(default)]
    pub recent_frame_seq_end: u64,
    #[serde(default)]
    pub fast_sample_count: usize,
    #[serde(default)]
    pub fast_missed_deadline_ratio: f64,
    #[serde(default)]
    pub fast_p95_frame_time_ms: f64,
    #[serde(default)]
    pub fast_p99_frame_time_ms: f64,
    #[serde(default)]
    pub avg_render_to_present_ms: f64,
    #[serde(default)]
    pub late_fence_ratio: f64,
    #[serde(default)]
    pub display_refresh_valid: bool,
    #[serde(default)]
    pub static_session: bool,
    #[serde(default)]
    pub stale_duration_ms: u64,
    #[serde(default)]
    pub effective_target_fps: u32,
    #[serde(default)]
    pub cap_locked: bool,
    #[serde(default)]
    pub static_screen: bool,
    #[serde(default)]
    pub observer_backend: String,
    #[serde(default)]
    pub ebpf_fallback_reason: Option<String>,
    #[serde(default)]
    pub scene_state: SceneState,
    #[serde(default)]
    pub dropped_events_cumulative: u64,
    #[serde(default)]
    pub dropped_events_interval_delta: u64,
    #[serde(default)]
    pub batch_incomplete: bool,
    #[serde(default)]
    pub excluded_gap_count: u64,
    #[serde(default)]
    pub excluded_gap_total_ms: f64,
}

impl Default for FrameMetrics {
    fn default() -> Self {
        Self {
            timestamp_ms: 0,
            source: FrameSourceKind::Unavailable,
            confidence: MetricConfidence::Unavailable,
            target_fps: 120,
            display_refresh_hz: 120.0,
            sample_count: 0,
            current_fps: 0.0,
            avg_fps: 0.0,
            low_1pct_fps: 0.0,
            low_0_1pct_fps: 0.0,
            avg_frame_time_ms: 0.0,
            p50_frame_time_ms: 0.0,
            p95_frame_time_ms: 0.0,
            p99_frame_time_ms: 0.0,
            frame_time_variance_ms2: 0.0,
            missed_deadlines: 0,
            missed_deadline_ratio: 0.0,
            jank_events: 0,
            recent_frame_times_ms: Vec::new(),
            recent_frame_seq_end: 0,
            fast_sample_count: 0,
            fast_missed_deadline_ratio: 0.0,
            fast_p95_frame_time_ms: 0.0,
            fast_p99_frame_time_ms: 0.0,
            avg_render_to_present_ms: 0.0,
            late_fence_ratio: 0.0,
            display_refresh_valid: false,
            static_session: false,
            stale_duration_ms: 0,
            effective_target_fps: 120,
            cap_locked: false,
            static_screen: false,
            observer_backend: String::new(),
            ebpf_fallback_reason: None,
            scene_state: SceneState::Unknown,
            dropped_events_cumulative: 0,
            dropped_events_interval_delta: 0,
            batch_incomplete: false,
            excluded_gap_count: 0,
            excluded_gap_total_ms: 0.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CpuTopologyInfo {
    #[serde(default)]
    pub little_cores: Vec<u32>,
    #[serde(default)]
    pub big_cores: Vec<u32>,
    #[serde(default)]
    pub little_capacity: u32,
    #[serde(default)]
    pub big_capacity: u32,
    #[serde(default)]
    pub core_ctl_available: bool,
    #[serde(default)]
    pub core_ctl_path: String,
    #[serde(default)]
    pub topology_confidence: String,
    #[serde(default)]
    pub calibration_available: bool,
    #[serde(default)]
    pub big_migration_floor: u32,
    #[serde(default)]
    pub opp_steps_count: usize,
}

impl Default for CpuTopologyInfo {
    fn default() -> Self {
        Self {
            little_cores: vec![0, 1, 2, 3],
            big_cores: vec![4, 5, 6, 7],
            little_capacity: 0,
            big_capacity: 0,
            core_ctl_available: false,
            core_ctl_path: String::new(),
            topology_confidence: "fallback_default".to_string(),
            calibration_available: false,
            big_migration_floor: 0,
            opp_steps_count: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CpuTelemetry {
    pub little_util_pct: f64,
    pub big_util_pct: f64,
    #[serde(default)]
    pub max_big_core_util_pct: f32,
    #[serde(default)]
    pub single_core_saturated: bool,
    pub total_util_pct: f64,
    pub little_cur_khz: u64,
    pub little_min_khz: u64,
    pub little_max_khz: u64,
    pub big_cur_khz: u64,
    pub big_min_khz: u64,
    pub big_max_khz: u64,
    pub big_active_cpus: u32,
    pub big_min_cpus: u32,
    pub per_core_khz: Vec<u64>,
    pub little_governor: String,
    pub big_governor: String,
    #[serde(default)]
    pub topology: CpuTopologyInfo,
    #[serde(default)]
    pub verified_game_thread_runtime_delta_ticks: u64,
    #[serde(default)]
    pub schedstat_available: bool,
    #[serde(default)]
    pub schedstat_wait_delta_ns: u64,
    #[serde(default)]
    pub schedstat_run_delta_ns: u64,
    #[serde(default)]
    pub psi_available: bool,
    #[serde(default)]
    pub psi_cpu_some_delta_us: u64,
    #[serde(default)]
    pub tier1_little_core_streak: u32,
    #[serde(default)]
    pub tier1_little_core_sustained: bool,
    #[serde(default)]
    pub pressure_evidence_populated: bool,
}

impl Default for CpuTelemetry {
    fn default() -> Self {
        Self {
            little_util_pct: 0.0,
            big_util_pct: 0.0,
            max_big_core_util_pct: 0.0,
            single_core_saturated: false,
            total_util_pct: 0.0,
            little_cur_khz: 0,
            little_min_khz: 0,
            little_max_khz: 0,
            big_cur_khz: 0,
            big_min_khz: 0,
            big_max_khz: 0,
            big_active_cpus: 2,
            big_min_cpus: 2,
            per_core_khz: vec![0; 8],
            little_governor: String::new(),
            big_governor: String::new(),
            topology: CpuTopologyInfo::default(),
            verified_game_thread_runtime_delta_ticks: 0,
            schedstat_available: false,
            schedstat_wait_delta_ns: 0,
            schedstat_run_delta_ns: 0,
            psi_available: false,
            psi_cpu_some_delta_us: 0,
            tier1_little_core_streak: 0,
            tier1_little_core_sustained: false,
            pressure_evidence_populated: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GpuTelemetry {
    pub available: bool,
    pub model: String,
    pub util_pct: f64,
    pub cur_freq_hz: u64,
    pub min_freq_hz: u64,
    pub max_freq_hz: u64,
    pub thermal_pwrlevel: u32,
    pub governor: String,
}

impl Default for GpuTelemetry {
    fn default() -> Self {
        Self {
            available: false,
            model: String::new(),
            util_pct: 0.0,
            cur_freq_hz: 0,
            min_freq_hz: 0,
            max_freq_hz: 0,
            thermal_pwrlevel: 0,
            governor: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BatteryPowerDirection {
    Charging,
    Discharging,
    Zero,
    #[default]
    Unavailable,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ThermalTelemetry {
    pub cpu_max_c: f64,
    #[serde(default)]
    pub cpu_max_sensor: String,
    pub gpu_max_c: f64,
    pub skin_c: f64,
    pub battery_c: f64,
    pub battery_level_pct: Option<u32>,
    pub battery_status: String,
    pub battery_current_ua: Option<i64>,
    #[serde(default)]
    pub usb_online: Option<bool>,
    pub thermal_throttling_active: bool,
    pub active_cooling_reasons: Vec<String>,
    #[serde(default)]
    pub vendor_cap_reasons: Vec<String>,
    #[serde(default = "default_measured_confidence")]
    pub sensor_confidence: MetricConfidence,
    #[serde(default)]
    pub invalid_sensor_count: u32,
    #[serde(default)]
    pub missing_critical_domains: Vec<String>,
    #[serde(default = "default_one")]
    pub thermal_taper_scale: f64,
    #[serde(default)]
    pub max_heating_rate_c_per_s: f32,
    #[serde(default)]
    pub predictive_taper_active: bool,
    #[serde(default)]
    pub battery_voltage_uv: Option<i64>,
    #[serde(default)]
    pub battery_watts: f32,
    #[serde(default)]
    pub battery_power_dir: BatteryPowerDirection,
    #[serde(default)]
    pub thermal_stage: ThermalStage,
    #[serde(default)]
    pub stage2_supported: bool,
    #[serde(default)]
    pub stale_sensor_count: u32,
    #[serde(default)]
    pub supervisor_state: ThermalSupervisorState,
    #[serde(default)]
    pub startup_grace_active: bool,
    #[serde(default)]
    pub emergency_brake_active: bool,
    #[serde(default)]
    pub emergency_reasons: Vec<String>,
    #[serde(default)]
    pub warning_domains: Vec<String>,
    #[serde(default)]
    pub stale_domains: Vec<String>,
    #[serde(default)]
    pub unavailable_domains: Vec<String>,
    #[serde(default)]
    pub release_blockers: Vec<String>,
    #[serde(default)]
    pub domain_freshness: Vec<DomainFreshnessTelemetry>,
    #[serde(default)]
    pub optional_dplus_blocked: bool,
    #[serde(default)]
    pub boost_escalation_frozen: bool,
}

fn default_measured_confidence() -> MetricConfidence {
    MetricConfidence::Measured
}

fn default_one() -> f64 {
    1.0
}

impl Default for ThermalTelemetry {
    fn default() -> Self {
        Self {
            cpu_max_c: 0.0,
            cpu_max_sensor: String::new(),
            gpu_max_c: 0.0,
            skin_c: 0.0,
            battery_c: 0.0,
            battery_level_pct: None,
            battery_status: String::new(),
            battery_current_ua: None,
            usb_online: None,
            thermal_throttling_active: false,
            active_cooling_reasons: Vec::new(),
            vendor_cap_reasons: Vec::new(),
            sensor_confidence: MetricConfidence::Measured,
            invalid_sensor_count: 0,
            missing_critical_domains: Vec::new(),
            thermal_taper_scale: 1.0,
            max_heating_rate_c_per_s: 0.0,
            predictive_taper_active: false,
            battery_voltage_uv: None,
            battery_watts: 0.0,
            battery_power_dir: BatteryPowerDirection::Unavailable,
            thermal_stage: ThermalStage::Nominal,
            stage2_supported: false,
            stale_sensor_count: 0,
            supervisor_state: ThermalSupervisorState::Observing,
            startup_grace_active: false,
            emergency_brake_active: false,
            emergency_reasons: Vec::new(),
            warning_domains: Vec::new(),
            stale_domains: Vec::new(),
            unavailable_domains: Vec::new(),
            release_blockers: Vec::new(),
            domain_freshness: Vec::new(),
            optional_dplus_blocked: false,
            boost_escalation_frozen: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResourceOwnershipEntry {
    pub resource: String,
    pub owner: String,
    pub fas_access: String,
    pub notes: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CriticalThreadStat {
    pub tid: i32,
    pub pid: u32,
    pub comm: String,
    pub tier: u8,
    pub uclamp_min: u32,
    pub uclamp_max: u32,
    pub cpu_runtime_ms: u64,
    pub sched_state: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActuationPlan {
    pub target_uclamp_min: u32,
    pub target_uclamp_max: u32,
    pub latency_sensitive: bool,
    pub big_min_cpus: u32,
    pub gpu_min_freq_hz: Option<u64>,
    pub reason: String,
    #[serde(default)]
    pub uclamp_tier: u32,
    #[serde(default)]
    pub requested_uclamp_min: u32,
    #[serde(default)]
    pub applied_uclamp_min: u32,
    /// Final post-arbitration, post-safety-gating `uclamp_min` target (NOT pre-arbitration request).
    #[serde(default)]
    pub final_target_uclamp_min: u32,
    /// Reset/updated on every arbitration decision: `true` when the final target was written
    /// successfully OR confirmed already matching via no-op; `false` on write failure or when
    /// applied state cannot be established.
    #[serde(default)]
    pub last_write_succeeded: bool,
    /// Exact thermal domains/gates currently blocking exit from `ThermalLimited` (Zone 2)
    /// (shared directly with `state_machine.rs` recovery predicates).
    #[serde(default)]
    pub thermal_recovery_blockers: Vec<String>,
    /// Active 3-zone thermal restriction state (`normal` | `thermal_guard` | `thermal_limited`).
    #[serde(default)]
    pub thermal_zone: ThermalZone,
    /// Exact thermal domains currently blocking exit from `ThermalGuard` (Zone 1)
    /// (shared directly with `state_machine.rs` guard predicates).
    #[serde(default)]
    pub thermal_guard_blockers: Vec<String>,
    #[serde(default = "default_one")]
    pub thermal_taper_scale: f64,
    #[serde(default)]
    pub clamped_tids_count: usize,
    #[serde(default)]
    pub clamped_thread_names: Vec<String>,
    #[serde(default)]
    pub actual_top_app_uclamp_min_pct: Option<f32>,
    #[serde(default)]
    pub actual_big_min_cpus: Option<u32>,
    #[serde(default)]
    pub degraded_reason: Option<String>,
    #[serde(default)]
    pub explanation: String,
    #[serde(default = "default_mode_monitoring")]
    pub effective_mode: OperatingMode,
    #[serde(default = "default_profile_gaming")]
    pub effective_profile: FasProfile,
    #[serde(default)]
    pub per_game_override_active: bool,
    #[serde(default)]
    pub anti_bounce_hold_active: bool,
    #[serde(default)]
    pub critical_thread_stats: Vec<CriticalThreadStat>,
    #[serde(default)]
    pub opp_snapped_uclamp_min: u32,
    #[serde(default)]
    pub predictive_taper_active: bool,
    #[serde(default)]
    pub power_budget_heuristic_active: bool,
    #[serde(default)]
    pub tdp_conservation_active: bool,
    #[serde(default)]
    pub control_mode: ControlLawMode,
    #[serde(default)]
    pub tier2_uclamp_cap: Option<u32>,
    #[serde(default)]
    pub tier3_uclamp_cap: Option<u32>,
    #[serde(default)]
    pub thermal_supervisor_state: ThermalSupervisorState,
    #[serde(default)]
    pub emergency_brake_active: bool,
    #[serde(default)]
    pub optional_dplus_blocked: bool,
    #[serde(default)]
    pub boost_escalation_frozen: bool,
}

fn default_mode_monitoring() -> OperatingMode {
    OperatingMode::MonitoringOnly
}

fn default_profile_gaming() -> FasProfile {
    FasProfile::Gaming
}

impl ActuationPlan {
    /// Returns `true` iff the final post-arbitration, post-safety-gating target is non-zero AND
    /// the last arbitration write/confirm succeeded (`last_write_succeeded && final_target_uclamp_min > 0`).
    /// Deliberately does NOT derive from `applied_uclamp_min > 0`, because `cpu/uclamp.rs` can
    /// retain stale non-zero values on write error.
    pub fn effective_uclamp_active(&self) -> bool {
        self.last_write_succeeded && self.final_target_uclamp_min > 0
    }
}

impl Default for ActuationPlan {
    fn default() -> Self {
        Self {
            target_uclamp_min: 0,
            target_uclamp_max: 1024,
            latency_sensitive: false,
            big_min_cpus: 2,
            gpu_min_freq_hz: None,
            reason: "baseline".to_string(),
            uclamp_tier: 0,
            requested_uclamp_min: 0,
            applied_uclamp_min: 0,
            final_target_uclamp_min: 0,
            last_write_succeeded: false,
            thermal_recovery_blockers: Vec::new(),
            thermal_zone: ThermalZone::Normal,
            thermal_guard_blockers: Vec::new(),
            thermal_taper_scale: 1.0,
            clamped_tids_count: 0,
            clamped_thread_names: Vec::new(),
            actual_top_app_uclamp_min_pct: None,
            actual_big_min_cpus: None,
            degraded_reason: None,
            explanation: "Idle — no active foreground game".to_string(),
            effective_mode: OperatingMode::MonitoringOnly,
            effective_profile: FasProfile::Gaming,
            per_game_override_active: false,
            anti_bounce_hold_active: false,
            critical_thread_stats: Vec::new(),
            opp_snapped_uclamp_min: 0,
            predictive_taper_active: false,
            power_budget_heuristic_active: false,
            tdp_conservation_active: false,
            control_mode: ControlLawMode::AdpfPid,
            tier2_uclamp_cap: None,
            tier3_uclamp_cap: None,
            thermal_supervisor_state: ThermalSupervisorState::Observing,
            emergency_brake_active: false,
            optional_dplus_blocked: false,
            boost_escalation_frozen: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveGameInfo {
    pub package: String,
    pub display_name: String,
    pub pid: u32,
    pub target_fps: u32,
    pub profile: FasProfile,
    pub monitoring_only: bool,
    pub layer_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DaemonSnapshot {
    pub engine_version: String,
    pub protocol_version: u32,
    pub timestamp_ms: u64,
    #[serde(default)]
    pub elapsed_realtime_ms: u64,
    pub device_codename: String,
    pub device_model: String,
    pub operating_mode: OperatingMode,
    pub profile: FasProfile,
    pub controller_state: ControllerState,
    pub bottleneck: BottleneckClass,
    #[serde(default)]
    pub bottleneck_signals: BottleneckSignals,
    pub active_game: Option<ActiveGameInfo>,
    pub frame: FrameMetrics,
    pub cpu: CpuTelemetry,
    pub gpu: GpuTelemetry,
    pub thermal: ThermalTelemetry,
    pub actuation: ActuationPlan,
    pub resource_ownership: Vec<ResourceOwnershipEntry>,
    pub observer_status: String,
    pub ebpf_status: String,
    pub daemon_rss_kb: u64,
    pub daemon_cpu_pct: f64,
    pub session_recording: bool,
    pub last_error: Option<String>,
    #[serde(default)]
    pub daemon_affinity: Option<String>,
    #[serde(default)]
    pub observer_backend: String,
    #[serde(default)]
    pub ebpf_fallback_reason: Option<String>,
    #[serde(default)]
    pub activation_tier: ActivationTier,
    #[serde(default)]
    pub system_profile_mode: SystemProfileMode,
    #[serde(default)]
    pub active_system_profile: SystemProfileMode,
    #[serde(default)]
    pub disable_all_tweaks: bool,
    #[serde(default)]
    pub screen_state: ScreenState,
    #[serde(default)]
    pub journal_summary: JournalSummary,
    #[serde(default)]
    pub macro_caps: MacroCapabilities,
    #[serde(default)]
    pub thermal_zone: ThermalZone,
    #[serde(default)]
    pub session_recording_mode: SessionRecordingMode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SessionRecordingMode {
    Disabled,
    #[default]
    ManualMatch,
    AutoActiveGameUse,
}
