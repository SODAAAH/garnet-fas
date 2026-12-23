package com.garnet.fas.manager.data

import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable

@Serializable
enum class ActivationTier {
    @SerialName("monitor_only") MONITOR_ONLY,
    @SerialName("controlled") CONTROLLED,
    @SerialName("autonomous") AUTONOMOUS
}

@Serializable
enum class SystemProfileMode {
    @SerialName("auto") AUTO,
    @SerialName("gaming") GAMING,
    @SerialName("balanced") BALANCED,
    @SerialName("eco") ECO,
    @SerialName("disabled") DISABLED
}

@Serializable
enum class ScreenState {
    @SerialName("on") ON,
    @SerialName("off") OFF,
    @SerialName("unknown") UNKNOWN
}

@Serializable
enum class GlDriverMode {
    @SerialName("default") DEFAULT,
    @SerialName("angle") ANGLE,
    @SerialName("native") NATIVE
}

@Serializable
enum class HwuiRendererMode {
    @SerialName("default") DEFAULT,
    @SerialName("skia_gl") SKIA_GL,
    @SerialName("skia_vk") SKIA_VK
}

@Serializable
enum class ThermalStage {
    @SerialName("nominal") NOMINAL,
    @SerialName("predictive_soft_taper") PREDICTIVE_SOFT_TAPER,
    @SerialName("hard_thermal_limited") HARD_THERMAL_LIMITED
}

@Serializable
enum class SensorFreshnessState {
    @SerialName("observing") OBSERVING,
    @SerialName("fresh") FRESH,
    @SerialName("estimated") ESTIMATED,
    @SerialName("stale") STALE,
    @SerialName("unavailable") UNAVAILABLE
}

@Serializable
enum class ThermalSupervisorState {
    @SerialName("observing") OBSERVING,
    @SerialName("normal") NORMAL,
    @SerialName("warning") WARNING,
    @SerialName("stale_hold") STALE_HOLD,
    @SerialName("emergency_brake") EMERGENCY_BRAKE
}

@Serializable
enum class SessionRecordingMode {
    @SerialName("disabled") DISABLED,
    @SerialName("manual_match") MANUAL_MATCH,
    @SerialName("auto_active_game_use") AUTO_ACTIVE_GAME_USE
}

@Serializable
enum class SceneState {
    @SerialName("unknown") UNKNOWN,
    @SerialName("transitioning") TRANSITIONING,
    @SerialName("active_gameplay") ACTIVE_GAMEPLAY
}

@Serializable
data class DomainFreshnessTelemetry(
    val domain: String = "",
    val last_valid_ms: Long? = null,
    val age_ms: Long? = null,
    val consecutive_failures: Int = 0,
    val state: SensorFreshnessState = SensorFreshnessState.UNAVAILABLE,
    val unchanged_120s_diagnostic: Boolean = false
)

@Serializable
enum class ThermalZone {
    @SerialName("normal") NORMAL,
    @SerialName("thermal_guard") THERMAL_GUARD,
    @SerialName("thermal_limited") THERMAL_LIMITED
}

@Serializable
enum class CgroupVersion {
    @SerialName("v1") V1,
    @SerialName("v2") V2,
    @SerialName("unknown") UNKNOWN
}

@Serializable
data class JournalSummary(
    val total_entries: Int = 0,
    val owned_count: Int = 0,
    val recovering_count: Int = 0,
    val external_override_count: Int = 0,
    val restored_count: Int = 0,
    val error_safe_mode: Boolean = false,
    val error_safe_reason: String? = null,
    val boot_id: String = ""
)

@Serializable
data class ChargeNodeStatus(
    val name: String = "",
    val path: String = "",
    val classification: String = "",
    val present: Boolean = false
)

@Serializable
data class CpuPolicyInfo(
    val name: String = "",
    val related_cpus: List<Int> = emptyList(),
    val governor: String = "",
    val available_frequencies_khz: List<Long> = emptyList(),
    val walt_tunables: List<String> = emptyList()
)

@Serializable
data class KgslCapabilities(
    val available: Boolean = false,
    val kgsl_floor_available: Boolean = false,
    val available_frequencies_hz: List<Long> = emptyList(),
    val min_freq_writable: Boolean = false,
    val reason: String = ""
)

@Serializable
data class CgroupMountInfo(
    val version: CgroupVersion = CgroupVersion.UNKNOWN,
    val cpuset_mount: String? = null,
    val cpu_mount: String? = null,
    val unified_mount: String? = null,
    val mount_root: String = "",
    val bg_cgroup_file: String? = null
)

@Serializable
data class MacroCapabilities(
    val angle_driver_available: Boolean = false,
    val angle_reason: String = "",
    val hwui_override_supported: Boolean = false,
    val hwui_reason: String = "",
    val resetprop_available: Boolean = false,
    val gamemanager_downscale_available: Boolean = false,
    val gamemanager_reason: String = "",
    val saturation_override_available: Boolean = false,
    val saturation_reason: String = "",
    val charge_guard_status: String = "Unsupported / Not Device Validated",
    val charge_guard_locked: Boolean = true,
    val charge_nodes: List<ChargeNodeStatus> = emptyList(),
    val lite_mode_freq_cap_status: String = "Unsupported — Shared Thermal Control Node",
    val stage2_supported: Boolean = false,
    val walt_available: Boolean = false,
    val walt_tunables: List<String> = emptyList(),
    val ufs_read_ahead_paths: List<String> = emptyList(),
    val bg_contention_file: String? = null,
    val bg_contention_version: CgroupVersion = CgroupVersion.UNKNOWN,
    val cgroup_info: CgroupMountInfo = CgroupMountInfo(),
    val cpu_policies: List<CpuPolicyInfo> = emptyList(),
    val kgsl: KgslCapabilities = KgslCapabilities(),
    val advised_preload_mib: Long = 0,
    val active_macros: List<String> = emptyList()
)

@Serializable
data class MacroConfig(
    val enable_walt_tuning: Boolean = false,
    val enable_ufs_tuning: Boolean = false,
    val enable_game_preload: Boolean = false,
    val enable_thread_priority: Boolean = false,
    val enable_bg_contention_mgmt: Boolean = false,
    val enable_hwui_renderer_override: Boolean = false,
    val hwui_renderer: HwuiRendererMode = HwuiRendererMode.DEFAULT,
    val enable_saturation_override: Boolean = false,
    val saturation_multiplier: Float = 1.0f,
    val charge_hold_enabled: Boolean = false
)

@Serializable
enum class ControlLawMode {
    @SerialName("adpf_pid") ADPF_PID,
    @SerialName("discrete_tiers") DISCRETE_TIERS
}

@Serializable
enum class OperatingMode {
    @SerialName("disabled") DISABLED,
    @SerialName("monitoring_only") MONITORING_ONLY,
    @SerialName("adaptive") ADAPTIVE
}

@Serializable
enum class FasProfile {
    @SerialName("balanced") BALANCED,
    @SerialName("gaming") GAMING,
    @SerialName("competitive") COMPETITIVE,
    @SerialName("custom") CUSTOM
}

@Serializable
enum class ControllerState {
    @SerialName("idle") IDLE,
    @SerialName("observing") OBSERVING,
    @SerialName("stable") STABLE,
    @SerialName("cpu_request") CPU_REQUEST,
    @SerialName("gpu_request") GPU_REQUEST,
    @SerialName("balanced_request") BALANCED_REQUEST,
    @SerialName("thermal_limited") THERMAL_LIMITED,
    @SerialName("recovery") RECOVERY,
    @SerialName("error_safe_mode") ERROR_SAFE_MODE
}

@Serializable
enum class BottleneckClass {
    @SerialName("stable") STABLE,
    @SerialName("cpu_bound") CPU_BOUND,
    @SerialName("gpu_bound") GPU_BOUND,
    @SerialName("combined_cpu_gpu") COMBINED_CPU_GPU,
    @SerialName("thermal_limited") THERMAL_LIMITED,
    @SerialName("memory_or_bandwidth_limited") MEMORY_OR_BANDWIDTH_LIMITED,
    @SerialName("unknown") UNKNOWN
}

@Serializable
enum class FrameSourceKind {
    @SerialName("surface_flinger_presentation") SURFACE_FLINGER_PRESENTATION,
    @SerialName("ebpf_queue_buffer_submission") EBPF_QUEUE_BUFFER_SUBMISSION,
    @SerialName("synthetic_test") SYNTHETIC_TEST,
    @SerialName("unavailable") UNAVAILABLE
}

@Serializable
enum class MetricConfidence {
    @SerialName("measured") MEASURED,
    @SerialName("estimated") ESTIMATED,
    @SerialName("unavailable") UNAVAILABLE
}

@Serializable
data class FrameMetrics(
    val timestamp_ms: Long = 0,
    val source: FrameSourceKind = FrameSourceKind.UNAVAILABLE,
    val confidence: MetricConfidence = MetricConfidence.UNAVAILABLE,
    val target_fps: Int = 120,
    val display_refresh_hz: Double = 120.0,
    val sample_count: Int = 0,
    val current_fps: Double = 0.0,
    val avg_fps: Double = 0.0,
    val low_1pct_fps: Double = 0.0,
    val low_0_1pct_fps: Double = 0.0,
    val avg_frame_time_ms: Double = 0.0,
    val p50_frame_time_ms: Double = 0.0,
    val p95_frame_time_ms: Double = 0.0,
    val p99_frame_time_ms: Double = 0.0,
    val frame_time_variance_ms2: Double = 0.0,
    val missed_deadlines: Int = 0,
    val missed_deadline_ratio: Double = 0.0,
    val jank_events: Int = 0,
    val recent_frame_times_ms: List<Double> = emptyList(),
    val recent_frame_seq_end: Long = 0,
    val fast_sample_count: Int = 0,
    val fast_missed_deadline_ratio: Double = 0.0,
    val fast_p95_frame_time_ms: Double = 0.0,
    val fast_p99_frame_time_ms: Double = 0.0,
    val avg_render_to_present_ms: Double = 0.0,
    val late_fence_ratio: Double = 0.0,
    val display_refresh_valid: Boolean = false,
    val static_session: Boolean = false,
    val stale_duration_ms: Long = 0,
    val effective_target_fps: Int = 120,
    val cap_locked: Boolean = false,
    val static_screen: Boolean = false,
    val observer_backend: String = "",
    val ebpf_fallback_reason: String? = null,
    val scene_state: SceneState = SceneState.UNKNOWN,
    val dropped_events_cumulative: Long = 0,
    val dropped_events_interval_delta: Long = 0,
    val batch_incomplete: Boolean = false,
    val excluded_gap_count: Long = 0,
    val excluded_gap_total_ms: Double = 0.0
)

@Serializable
data class CpuTopologyInfo(
    val little_cores: List<Int> = listOf(0, 1, 2, 3),
    val big_cores: List<Int> = listOf(4, 5, 6, 7),
    val little_capacity: Int = 0,
    val big_capacity: Int = 0,
    val core_ctl_available: Boolean = false,
    val core_ctl_path: String = "",
    val topology_confidence: String = "fallback_default",
    val calibration_available: Boolean = false,
    val big_migration_floor: Int = 0,
    val opp_steps_count: Int = 0
)

@Serializable
data class CpuTelemetry(
    val little_util_pct: Double = 0.0,
    val big_util_pct: Double = 0.0,
    val max_big_core_util_pct: Float = 0f,
    val single_core_saturated: Boolean = false,
    val total_util_pct: Double = 0.0,
    val little_cur_khz: Long = 0,
    val little_min_khz: Long = 0,
    val little_max_khz: Long = 0,
    val big_cur_khz: Long = 0,
    val big_min_khz: Long = 0,
    val big_max_khz: Long = 0,
    val big_active_cpus: Int = 0,
    val big_min_cpus: Int = 2,
    val per_core_khz: List<Long> = emptyList(),
    val little_governor: String = "",
    val big_governor: String = "",
    val topology: CpuTopologyInfo = CpuTopologyInfo(),
    val verified_game_thread_runtime_delta_ticks: Long = 0,
    val schedstat_available: Boolean = false,
    val schedstat_wait_delta_ns: Long = 0,
    val schedstat_run_delta_ns: Long = 0,
    val psi_available: Boolean = false,
    val psi_cpu_some_delta_us: Long = 0,
    val tier1_little_core_streak: Int = 0,
    val tier1_little_core_sustained: Boolean = false,
    val pressure_evidence_populated: Boolean = false
)

@Serializable
data class GpuTelemetry(
    val available: Boolean = false,
    val model: String = "",
    val util_pct: Double = 0.0,
    val cur_freq_hz: Long = 0,
    val min_freq_hz: Long = 0,
    val max_freq_hz: Long = 0,
    val thermal_pwrlevel: Int = 0,
    val governor: String = ""
)

@Serializable
enum class BatteryPowerDirection {
    @SerialName("charging") CHARGING,
    @SerialName("discharging") DISCHARGING,
    @SerialName("zero") ZERO,
    @SerialName("unavailable") UNAVAILABLE
}

@Serializable
data class ThermalTelemetry(
    val cpu_max_c: Double = 0.0,
    val cpu_max_sensor: String = "",
    val gpu_max_c: Double = 0.0,
    val skin_c: Double = 0.0,
    val battery_c: Double = 0.0,
    val battery_level_pct: Int? = null,
    val battery_status: String = "",
    val battery_current_ua: Long? = null,
    val usb_online: Boolean? = null,
    val thermal_throttling_active: Boolean = false,
    val active_cooling_reasons: List<String> = emptyList(),
    val vendor_cap_reasons: List<String> = emptyList(),
    val sensor_confidence: MetricConfidence = MetricConfidence.UNAVAILABLE,
    val invalid_sensor_count: Int = 0,
    val missing_critical_domains: List<String> = emptyList(),
    val thermal_taper_scale: Double = 1.0,
    val max_heating_rate_c_per_s: Float = 0f,
    val predictive_taper_active: Boolean = false,
    val battery_voltage_uv: Long? = null,
    val battery_watts: Float = 0f,
    val battery_power_dir: BatteryPowerDirection = BatteryPowerDirection.UNAVAILABLE,
    val thermal_stage: ThermalStage = ThermalStage.NOMINAL,
    val stage2_supported: Boolean = false,
    val stale_sensor_count: Int = 0,
    val supervisor_state: ThermalSupervisorState = ThermalSupervisorState.OBSERVING,
    val startup_grace_active: Boolean = false,
    val emergency_brake_active: Boolean = false,
    val emergency_reasons: List<String> = emptyList(),
    val warning_domains: List<String> = emptyList(),
    val stale_domains: List<String> = emptyList(),
    val unavailable_domains: List<String> = emptyList(),
    val release_blockers: List<String> = emptyList(),
    val domain_freshness: List<DomainFreshnessTelemetry> = emptyList(),
    val optional_dplus_blocked: Boolean = true,
    val boost_escalation_frozen: Boolean = true
)

@Serializable
data class ResourceOwnershipEntry(
    val resource: String,
    val owner: String,
    val fas_access: String,
    val notes: String
)

@Serializable
data class CriticalThreadStat(
    val tid: Int = 0,
    val pid: Int = 0,
    val comm: String = "",
    val tier: Int = 0,
    val uclamp_min: Int = 0,
    val uclamp_max: Int = 1024,
    val cpu_runtime_ms: Long = 0,
    val sched_state: String = ""
)

@Serializable
data class ActuationPlan(
    val uclamp_tier: Int = 0,
    val requested_uclamp_min: Int = 0,
    val applied_uclamp_min: Int = 0,
    val target_uclamp_min: Int = 0,
    val target_uclamp_max: Int = 1024,
    val latency_sensitive: Boolean = false,
    val big_min_cpus: Int = 2,
    val gpu_min_freq_hz: Long? = null,
    val reason: String = "",
    val thermal_taper_scale: Double = 1.0,
    val degraded_reason: String? = null,
    val explanation: String = "",
    val effective_mode: OperatingMode = OperatingMode.MONITORING_ONLY,
    val effective_profile: FasProfile = FasProfile.GAMING,
    val per_game_override_active: Boolean = false,
    val anti_bounce_hold_active: Boolean = false,
    val clamped_tids_count: Int = 0,
    val clamped_thread_names: List<String> = emptyList(),
    val critical_thread_stats: List<CriticalThreadStat> = emptyList(),
    val actual_top_app_uclamp_min_pct: Float? = null,
    val actual_big_min_cpus: Int? = null,
    val opp_snapped_uclamp_min: Int = 0,
    val predictive_taper_active: Boolean = false,
    val power_budget_heuristic_active: Boolean = false,
    val tdp_conservation_active: Boolean = false,
    val control_mode: ControlLawMode = ControlLawMode.ADPF_PID,
    val thermal_zone: ThermalZone = ThermalZone.NORMAL,
    val thermal_guard_blockers: List<String> = emptyList(),
    val thermal_supervisor_state: ThermalSupervisorState = ThermalSupervisorState.OBSERVING,
    val emergency_brake_active: Boolean = false,
    val optional_dplus_blocked: Boolean = true,
    val boost_escalation_frozen: Boolean = true
)

@Serializable
data class ActiveGameInfo(
    val package_name: String = "",
    @SerialName("package") val pkg: String = "",
    val display_name: String = "",
    val pid: Int = 0,
    val target_fps: Int = 120,
    val profile: FasProfile = FasProfile.GAMING,
    val monitoring_only: Boolean = false,
    val layer_name: String? = null
)

@Serializable
data class DaemonSnapshot(
    val engine_version: String = "",
    val protocol_version: Int = 1,
    val timestamp_ms: Long = 0,
    val device_codename: String = "",
    val device_model: String = "",
    val operating_mode: OperatingMode = OperatingMode.DISABLED,
    val profile: FasProfile = FasProfile.GAMING,
    val controller_state: ControllerState = ControllerState.IDLE,
    val bottleneck: BottleneckClass = BottleneckClass.UNKNOWN,
    val active_game: ActiveGameInfo? = null,
    val frame: FrameMetrics = FrameMetrics(),
    val cpu: CpuTelemetry = CpuTelemetry(),
    val gpu: GpuTelemetry = GpuTelemetry(),
    val thermal: ThermalTelemetry = ThermalTelemetry(),
    val actuation: ActuationPlan = ActuationPlan(),
    val resource_ownership: List<ResourceOwnershipEntry> = emptyList(),
    val observer_status: String = "",
    val ebpf_status: String = "",
    val daemon_rss_kb: Long = 0,
    val daemon_cpu_pct: Double = 0.0,
    val daemon_affinity: String? = null,
    val session_recording: Boolean = false,
    val last_error: String? = null,
    val observer_backend: String = "",
    val ebpf_fallback_reason: String? = null,
    val activation_tier: ActivationTier = ActivationTier.MONITOR_ONLY,
    val system_profile_mode: SystemProfileMode = SystemProfileMode.AUTO,
    val active_system_profile: SystemProfileMode = SystemProfileMode.AUTO,
    val disable_all_tweaks: Boolean = false,
    val screen_state: ScreenState = ScreenState.UNKNOWN,
    val journal_summary: JournalSummary = JournalSummary(),
    val macro_caps: MacroCapabilities = MacroCapabilities(),
    val thermal_zone: ThermalZone = ThermalZone.NORMAL,
    val session_recording_mode: SessionRecordingMode = SessionRecordingMode.MANUAL_MATCH
)

@Serializable
data class ProfileTuning(
    val target_fps: Int = 120,
    val trigger_windows: Int = 2,
    val recover_windows: Int = 5,
    val cooldown_ms: Long = 750,
    val max_uclamp_min: Int = 640,
    val max_big_min_cpus: Int = 4,
    val max_gpu_floor_hz: Long = 650_000_000,
    val sensitivity: Double = 0.70
)

@Serializable
data class ProfilesConfig(
    val balanced: ProfileTuning = ProfileTuning(),
    val gaming: ProfileTuning = ProfileTuning(),
    val competitive: ProfileTuning = ProfileTuning(),
    val custom: ProfileTuning = ProfileTuning()
)

@Serializable
data class GeneralConfig(
    val operating_mode: OperatingMode = OperatingMode.ADAPTIVE,
    val profile: FasProfile = FasProfile.GAMING,
    val log_level: String = "info",
    val poll_interval_ms: Long = 250,
    val ipc_socket_path: String = "",
    val ipc_tcp_bind: String = "127.0.0.1:47621",
    val ipc_token_path: String = "",
    val diagnostics_dir: String = "",
    val record_sessions: Boolean = true,
    val session_recording_mode: SessionRecordingMode = SessionRecordingMode.MANUAL_MATCH,
    val daemon_little_affinity: Boolean = false,
    val daemon_nice_10: Boolean = false,
    val control_mode: ControlLawMode = ControlLawMode.ADPF_PID,
    val activation_tier: ActivationTier = ActivationTier.MONITOR_ONLY,
    val system_profile_mode: SystemProfileMode = SystemProfileMode.AUTO,
    val disable_all_tweaks: Boolean = false,
    val enable_profile_notifications: Boolean = false
)

@Serializable
data class ObserverConfig(
    val use_surfaceflinger: Boolean = true,
    val use_ebpf_uprobe: Boolean = true,
    val frame_window_size: Int = 120,
    val idle_gap_threshold_ms: Double = 250.0,
    val missed_deadline_tolerance_pct: Double = 12.0
)

@Serializable
data class FasConfig(
    val general: GeneralConfig = GeneralConfig(),
    val observer: ObserverConfig = ObserverConfig(),
    val macro_orch: MacroConfig = MacroConfig(),
    val profiles: ProfilesConfig = ProfilesConfig()
)

@Serializable
data class GameProfileEntry(
    @SerialName("package") val pkg: String,
    val display_name: String,
    val enabled: Boolean = true,
    val target_fps: Int = 120,
    val profile: FasProfile = FasProfile.GAMING,
    val monitoring_only: Boolean = false,
    val renderer_hint: String = "default",
    val critical_threads: List<String> = listOf("UnityMain", "RenderThread"),
    val last_benchmark_avg_fps: Double = 0.0,
    val last_benchmark_1pct_low: Double = 0.0,
    val gl_driver: GlDriverMode = GlDriverMode.DEFAULT,
    val lite_mode: Boolean = false,
    val dnd_during_game: Boolean = false,
    val display_refresh_override_hz: Int? = null,
    val gamemanager_downscale: Float? = null
)

@Serializable
data class SessionSummary(
    val session_id: String,
    @SerialName("package") val pkg: String,
    val display_name: String,
    val started_ms: Long,
    val ended_ms: Long,
    val samples: Int,
    val avg_fps: Double,
    val low_1pct_fps: Double,
    val p95_frame_time_ms: Double,
    val p99_frame_time_ms: Double,
    val max_cpu_c: Double,
    val max_gpu_c: Double,
    val mode: String,
    val profile: String,
    val csv_path: String,
    val intervals_path: String? = null,
    // Additive v4.1.0 metadata (safe defaults for pre-v4.1.0 JSON records).
    val schema_version: Int = 0,
    val status: String = "",
    val completion_reason: String = "",
    val recording_mode: String = "",
    val qualification_source: String = "",
    val active_duration_s: Double = 0.0,
    val inactive_duration_s: Double = 0.0,
    val unobserved_duration_s: Double = 0.0,
    val wall_duration_s: Double = 0.0,
    val dropped_rows: Long = 0,
    val engine_version: String = "",
    val android_version: String = "",
    val kernel_version: String = "",
    val config_schema_version: Int = 0,
    val activation_tier: String = "",
    val effective_mode: String = "",
    val observer_backend: String = ""
) {
    val isLegacy: Boolean
        get() = qualification_source == "legacy_unverified" ||
            (schema_version < 410 && qualification_source.isBlank())

    val durationSeconds: Long
        get() = when {
            wall_duration_s > 0.0 -> wall_duration_s.toLong()
            ended_ms > started_ms -> (ended_ms - started_ms) / 1000L
            else -> 0L
        }

    val statusLabel: String
        get() = when (status) {
            "in_progress" -> "Recording"
            "recovered" -> "Recovered"
            "interrupted" -> "Interrupted"
            "completed" -> "Completed"
            "legacy" -> "Legacy"
            else -> status.ifBlank { if (isLegacy) "Legacy" else "Completed" }
        }

    val recordingModeLabel: String
        get() = when (qualification_source) {
            "user_declared_match" -> "User-Declared Match"
            "active_game_use_auto" -> "Active Game Use (Auto-Qualified)"
            "legacy_unverified", "" -> "Legacy — foreground-triggered; gameplay not verified"
            else -> "Unknown ($qualification_source)"
        }

    val badgeLabel: String
        get() = when {
            status == "in_progress" -> "Recording"
            status == "recovered" -> "Recovered"
            status == "interrupted" -> "Interrupted"
            isLegacy -> "Legacy — foreground-triggered; gameplay not verified"
            qualification_source == "user_declared_match" -> "User-Declared Match"
            qualification_source == "active_game_use_auto" -> "Active Game Use (Auto-Qualified)"
            else -> "Completed (${qualification_source.ifBlank { "unknown" }})"
        }

    /**
     * Compact unique identifier suffix (last 10 characters of session_id, prefixed with ellipsis
     * when truncated) for narrow History list cards. Never modifies the underlying session_id.
     */
    fun shortIdSuffix(maxChars: Int = 10): String {
        val trimmed = session_id.trim()
        val take = maxChars.coerceAtLeast(1)
        return when {
            trimmed.isEmpty() -> "Unknown"
            trimmed.length <= take -> trimmed
            else -> "…${trimmed.takeLast(take)}"
        }
    }
}

@Serializable
data class ActiveSessionStatus(
    val state: String = "idle",
    val recording_mode: SessionRecordingMode = SessionRecordingMode.MANUAL_MATCH,
    val record_sessions: Boolean = true,
    val qualification_source: String? = null,
    val session_id: String? = null,
    @SerialName("package") val pkg: String? = null,
    val display_name: String? = null,
    val started_ms: Long = 0,
    val active_duration_s: Double = 0.0,
    val inactive_duration_s: Double = 0.0,
    val samples: Int = 0,
    val dropped_rows: Long = 0,
    val paused: Boolean = false,
    val last_discard_reason: String? = null,
    val last_recording_error: String? = null,
    val focused_pkg: String? = null,
    val wakefulness_awake: Boolean? = null,
    val keyguard_showing: Boolean? = null,
    val ua_advance_count: Int = 0
) {
    val isPaused: Boolean
        get() = paused || state == "paused_manual" || state == "paused_auto"

    val isRecording: Boolean
        get() = state == "recording_manual" || state == "recording_auto" ||
            state == "paused_manual" || state == "paused_auto"

    val isManual: Boolean
        get() = state == "recording_manual" || state == "paused_manual" ||
            qualification_source == "user_declared_match"

    val displayStateLabel: String
        get() = when (state) {
            "recording_manual" -> "Recording (Manual)"
            "recording_auto" -> "Recording (Auto)"
            "paused_manual" -> "Paused (Manual)"
            "paused_auto" -> "Paused (Auto)"
            "candidate" -> "Waiting for activity"
            "idle", "" -> "Idle"
            else -> "Unknown ($state)"
        }
}

@Serializable
data class SessionChunkPayload(
    val session_id: String = "",
    val file_kind: String = "",
    val offset: Long = 0,
    val total_bytes: Long = 0,
    val eof: Boolean = true,
    val data_base64: String = "",
    val csv_schema: String? = null
)

@Serializable
data class RecordingStorageStatus(
    val sessions_dir: String = "",
    val session_count: Int = 0,
    val total_session_bytes: Long = 0,
    val max_storage_bytes: Long = 100L * 1024L * 1024L,
    val free_bytes: Long? = null,
    val min_free_bytes: Long = 256L * 1024L * 1024L,
    val quota_exceeded: Boolean = false,
    val low_disk_space: Boolean = false,
    val recording_allowed: Boolean = true,
    val warning: String? = null
)

data class SessionPageResult(
    val sessions: List<SessionSummary>,
    val totalSessions: Int,
    val hasMore: Boolean? = null,
    val snapshotMaxStartedMs: Long? = null,
    val snapshotMaxSessionId: String? = null
)

@Serializable
data class HardwareCapabilitiesReport(
    val codename: String = "",
    val model: String = "",
    val android_version: String = "",
    val kernel_version: String = "",
    val is_garnet_verified: Boolean = false,
    val policy0_available: Boolean = false,
    val policy4_available: Boolean = false,
    val uclamp_supported: Boolean = false,
    val core_ctl_supported: Boolean = false,
    val kgsl_available: Boolean = false,
    val surfaceflinger_available: Boolean = false,
    val ebpf_uprobe_prereqs: Boolean = false,
    val btf_available: Boolean = false,
    val selinux_mode: String = "",
    val cpu_topology: CpuTopologyInfo = CpuTopologyInfo()
)

@Serializable
data class SessionScorecard(
    @SerialName("package") val pkg: String = "",
    val started_at_ms: Long = 0,
    val duration_s: Long = 0,
    val target_fps: Int = 120,
    val avg_fps: Double = 0.0,
    val low_1pct_fps: Double = 0.0,
    val p99_ms: Double = 0.0,
    val avg_watts: Float = 0f,
    val fps_per_watt: Float = 0f,
    val peak_cpu_c: Double = 0.0,
    val peak_skin_c: Double = 0.0,
    val taper_active_pct: Float = 0f,
    val tdp_conserve_pct: Float = 0f,
    val observer_backend: String = "",
    val control_mode: String = "",
    val thermal_guard_pct: Float = 0f
)

@Serializable
data class IpcResponse(
    val status: String,
    val protocol_version: Int = 1,
    val code: String? = null,
    val message: String? = null,
    val snapshot: DaemonSnapshot? = null,
    val config: FasConfig? = null,
    val games: List<GameProfileEntry>? = null,
    val logs: List<String>? = null,
    val sessions: List<SessionSummary>? = null,
    val scorecards: List<SessionScorecard>? = null,
    val hardware: HardwareCapabilitiesReport? = null,
    val journal_summary: JournalSummary? = null,
    val macro_caps: MacroCapabilities? = null,
    val exported_path: String? = null,
    val exported_json: String? = null,
    val total_sessions: Int? = null,
    val session_detail: SessionSummary? = null,
    val active_session: ActiveSessionStatus? = null,
    val chunk: SessionChunkPayload? = null,
    val storage_status: RecordingStorageStatus? = null,
    val has_more: Boolean? = null,
    val snapshot_max_started_ms: Long? = null,
    val snapshot_max_session_id: String? = null
)
