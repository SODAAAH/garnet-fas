package com.garnet.fas.manager.ui.previews

import androidx.compose.runtime.Composable
import androidx.compose.ui.tooling.preview.Preview
import com.garnet.fas.manager.GarnetManagerShell
import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.ActiveGameInfo
import com.garnet.fas.manager.data.ActuationPlan
import com.garnet.fas.manager.data.BottleneckClass
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.data.ControllerState
import com.garnet.fas.manager.data.CpuTelemetry
import com.garnet.fas.manager.data.CpuTopologyInfo
import com.garnet.fas.manager.data.DaemonSnapshot
import com.garnet.fas.manager.data.FasConfig
import com.garnet.fas.manager.data.FasProfile
import com.garnet.fas.manager.data.FrameMetrics
import com.garnet.fas.manager.data.FrameSourceKind
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.GeneralConfig
import com.garnet.fas.manager.data.GpuTelemetry
import com.garnet.fas.manager.data.HardwareCapabilitiesReport
import com.garnet.fas.manager.data.JournalSummary
import com.garnet.fas.manager.data.MacroCapabilities
import com.garnet.fas.manager.data.MetricConfidence
import com.garnet.fas.manager.data.OperatingMode
import com.garnet.fas.manager.data.OwnershipMode
import com.garnet.fas.manager.data.SessionScorecard
import com.garnet.fas.manager.data.SystemProfileMode
import com.garnet.fas.manager.data.ThermalStage
import com.garnet.fas.manager.data.ThermalTelemetry
import com.garnet.fas.manager.ui.theme.GarnetFasTheme
import com.garnet.fas.manager.viewmodel.EditDraftState
import com.garnet.fas.manager.viewmodel.FasUiState
import com.garnet.fas.manager.viewmodel.LiveTelemetryState
import com.garnet.fas.manager.viewmodel.PersistedConfigState

private fun sampleUiState(
    connected: Boolean = true,
    operatingMode: OperatingMode = OperatingMode.ADAPTIVE,
    activationTier: ActivationTier = ActivationTier.AUTONOMOUS,
    systemProfileMode: SystemProfileMode = SystemProfileMode.AUTO,
    fasProfile: FasProfile = FasProfile.GAMING,
    paused: Boolean = false,
    thermalStage: ThermalStage = ThermalStage.NOMINAL,
    errorSafeMode: Boolean = false,
    games: List<GameProfileEntry> = defaultSampleGames()
): FasUiState {
    val frameHistory = List(48) { idx ->
        when {
            idx == 18 || idx == 33 -> 14.8
            idx % 9 == 0 -> 10.6
            else -> 8.33
        }
    }
    val snap = DaemonSnapshot(
        engine_version = "3.2.0",
        protocol_version = 1,
        timestamp_ms = 1797079000000L,
        device_codename = "garnet",
        device_model = "23122PCD1G",
        operating_mode = operatingMode,
        profile = fasProfile,
        controller_state = if (thermalStage == ThermalStage.HARD_THERMAL_LIMITED) {
            ControllerState.THERMAL_LIMITED
        } else {
            ControllerState.CPU_REQUEST
        },
        bottleneck = BottleneckClass.CPU_BOUND,
        active_game = ActiveGameInfo(
            pkg = "com.mobile.legends",
            display_name = "Mobile Legends: Bang Bang",
            pid = 18420,
            target_fps = 120,
            profile = fasProfile,
            monitoring_only = activationTier == ActivationTier.MONITOR_ONLY
        ),
        frame = FrameMetrics(
            timestamp_ms = 1797079000000L,
            source = FrameSourceKind.EBPF_QUEUE_BUFFER_SUBMISSION,
            confidence = MetricConfidence.MEASURED,
            target_fps = 120,
            display_refresh_hz = 120.0,
            display_refresh_valid = true,
            sample_count = 119,
            current_fps = 116.4,
            avg_fps = 117.2,
            low_1pct_fps = 98.4,
            low_0_1pct_fps = 84.1,
            avg_frame_time_ms = 8.53,
            p50_frame_time_ms = 8.34,
            p95_frame_time_ms = 10.60,
            p99_frame_time_ms = 14.80,
            missed_deadlines = 3,
            missed_deadline_ratio = 0.025,
            jank_events = 2,
            recent_frame_times_ms = frameHistory,
            static_session = paused
        ),
        cpu = CpuTelemetry(
            little_util_pct = 38.0,
            big_util_pct = 46.0,
            max_big_core_util_pct = 91.0f,
            single_core_saturated = true,
            total_util_pct = 42.0,
            little_cur_khz = 1651200,
            big_cur_khz = 2112000,
            big_active_cpus = 3,
            topology = CpuTopologyInfo(
                little_cores = listOf(0, 1, 2, 3),
                big_cores = listOf(4, 5, 6, 7),
                little_capacity = 461,
                big_capacity = 1024,
                core_ctl_available = true,
                topology_confidence = "verified_sysfs"
            )
        ),
        gpu = GpuTelemetry(
            available = true,
            model = "Adreno710v1",
            util_pct = 54.0,
            cur_freq_hz = 500_000_000,
            max_freq_hz = 940_000_000
        ),
        thermal = ThermalTelemetry(
            cpu_max_c = 64.2,
            gpu_max_c = 55.6,
            skin_c = 39.4,
            battery_c = 36.8,
            battery_current_ua = 1_100_000L,
            battery_voltage_uv = 3_850_000L,
            battery_watts = 4.2f,
            sensor_confidence = MetricConfidence.MEASURED,
            thermal_taper_scale = if (thermalStage == ThermalStage.HARD_THERMAL_LIMITED) 0.35 else 1.0,
            thermal_stage = thermalStage
        ),
        actuation = ActuationPlan(
            uclamp_tier = 2,
            requested_uclamp_min = 320,
            applied_uclamp_min = 320,
            target_uclamp_min = 320,
            big_min_cpus = 3,
            thermal_taper_scale = 1.0,
            explanation = "Adjusting performance cores for active CPU load.",
            effective_mode = operatingMode,
            effective_profile = fasProfile,
            clamped_tids_count = 3,
            clamped_thread_names = listOf("UnityMain", "RenderThread", "UnityGfxDeviceW"),
            actual_big_min_cpus = 3
        ),
        activation_tier = activationTier,
        system_profile_mode = systemProfileMode,
        active_system_profile = if (systemProfileMode == SystemProfileMode.AUTO) SystemProfileMode.GAMING else systemProfileMode,
        disable_all_tweaks = paused,
        ownership_mode = OwnershipMode.STANDALONE,
        journal_summary = JournalSummary(
            total_entries = 4,
            owned_count = 2,
            recovering_count = 0,
            external_override_count = 1,
            restored_count = 1,
            error_safe_mode = errorSafeMode,
            error_safe_reason = if (errorSafeMode) "Paired setting mismatch" else null,
            boot_id = "boot-sample-001"
        ),
        macro_caps = MacroCapabilities(
            angle_driver_available = true,
            angle_reason = "System ANGLE available",
            hwui_override_supported = true,
            hwui_reason = "resetprop available",
            resetprop_available = true,
            gamemanager_downscale_available = true,
            gamemanager_reason = "cmd game verified",
            walt_available = true,
            walt_tunables = listOf("up_rate_limit_us"),
            ufs_read_ahead_paths = listOf("/sys/block/sda/queue/read_ahead_kb"),
            bg_contention_file = "/dev/cpuctl/background/cpu.shares",
            advised_preload_mib = 169
        ),
        observer_backend = "dual_plane_ebpf",
        daemon_rss_kb = 4920,
        daemon_cpu_pct = 1.8
    )

    return FasUiState(
        liveTelemetry = LiveTelemetryState(
            connection = if (connected) ConnectionState.Connected(1) else ConnectionState.Error("Offline"),
            snapshot = if (connected) snap else null,
            lastReceivedMs = if (connected) System.currentTimeMillis() else 0L,
            displayedThermalStage = thermalStage
        ),
        persistedConfig = PersistedConfigState(
            config = FasConfig(
                general = GeneralConfig(
                    operating_mode = operatingMode,
                    profile = fasProfile,
                    activation_tier = activationTier,
                    system_profile_mode = systemProfileMode,
                    disable_all_tweaks = paused
                )
            ),
            games = games
        ),
        editDraft = EditDraftState(),
        logs = listOf(
            "[1797078990][INFO][daemon] garnet-fasd v3.2.0 starting",
            "[1797078995][INFO][game] Foreground game com.mobile.legends (pid=18420)"
        ),
        scorecards = listOf(
            SessionScorecard(
                pkg = "com.mobile.legends",
                started_at_ms = 1797070000000L,
                duration_s = 740,
                target_fps = 120,
                avg_fps = 117.4,
                low_1pct_fps = 98.1,
                p99_ms = 13.8,
                avg_watts = 4.1f,
                peak_skin_c = 42.1
            ),
            SessionScorecard(
                pkg = "com.mobile.legends",
                started_at_ms = 1797071000000L,
                duration_s = 32,
                target_fps = 120,
                avg_fps = 112.0,
                low_1pct_fps = 90.0,
                p99_ms = 16.2,
                avg_watts = 3.8f,
                peak_skin_c = 38.0
            )
        ),
        hardwareReport = HardwareCapabilitiesReport(
            codename = "garnet",
            model = "23122PCD1G",
            android_version = "16",
            kernel_version = "5.10.272",
            is_garnet_verified = true,
            policy0_available = true,
            policy4_available = true,
            uclamp_supported = true,
            core_ctl_supported = true,
            kgsl_available = true,
            surfaceflinger_available = true,
            ebpf_uprobe_prereqs = true,
            btf_available = false,
            selinux_mode = "Enforcing"
        )
    )
}

private fun defaultSampleGames(): List<GameProfileEntry> = listOf(
    GameProfileEntry(
        pkg = "com.mobile.legends",
        display_name = "Mobile Legends: Bang Bang",
        enabled = true,
        target_fps = 120,
        profile = FasProfile.GAMING,
        monitoring_only = false
    )
)

@Preview(name = "Monitor Dark Active", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewMonitorDark() {
    GarnetFasTheme(darkTheme = true) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = true, initialTab = 0)
    }
}

@Preview(name = "Monitor Light Active", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewMonitorLight() {
    GarnetFasTheme(darkTheme = false) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = false, initialTab = 0)
    }
}

@Preview(name = "Monitor Offline Dark", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewMonitorOfflineDark() {
    GarnetFasTheme(darkTheme = true) {
        GarnetManagerShell(state = sampleUiState(connected = false), darkTheme = true, initialTab = 0)
    }
}

@Preview(name = "Monitor Paused Critical", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewMonitorPausedCritical() {
    GarnetFasTheme(darkTheme = true) {
        GarnetManagerShell(
            state = sampleUiState(
                paused = true,
                thermalStage = ThermalStage.HARD_THERMAL_LIMITED,
                errorSafeMode = true
            ),
            darkTheme = true,
            initialTab = 0
        )
    }
}

@Preview(name = "Tune Dark", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewTuneDark() {
    GarnetFasTheme(darkTheme = true) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = true, initialTab = 1)
    }
}

@Preview(name = "Tune Light Manual", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewTuneLightManual() {
    GarnetFasTheme(darkTheme = false) {
        GarnetManagerShell(
            state = sampleUiState(
                activationTier = ActivationTier.CONTROLLED,
                systemProfileMode = SystemProfileMode.BALANCED,
                fasProfile = FasProfile.BALANCED
            ),
            darkTheme = false,
            initialTab = 1
        )
    }
}

@Preview(name = "Games Dark", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewGamesDark() {
    GarnetFasTheme(darkTheme = true) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = true, initialTab = 2)
    }
}

@Preview(name = "Games Empty Light", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewGamesEmptyLight() {
    GarnetFasTheme(darkTheme = false) {
        GarnetManagerShell(state = sampleUiState(games = emptyList()), darkTheme = false, initialTab = 2)
    }
}

@Preview(name = "System Dark", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewSystemDark() {
    GarnetFasTheme(darkTheme = true) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = true, initialTab = 3)
    }
}

@Preview(name = "System Light", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewSystemLight() {
    GarnetFasTheme(darkTheme = false) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = false, initialTab = 3)
    }
}
