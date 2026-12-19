package com.garnet.fas.manager.ui.previews

import androidx.compose.runtime.Composable
import androidx.compose.ui.tooling.preview.Preview
import com.garnet.fas.manager.GarnetManagerShell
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
import com.garnet.fas.manager.data.GpuTelemetry
import com.garnet.fas.manager.data.HardwareCapabilitiesReport
import com.garnet.fas.manager.data.MetricConfidence
import com.garnet.fas.manager.data.OperatingMode
import com.garnet.fas.manager.data.SessionScorecard
import com.garnet.fas.manager.data.ThermalTelemetry
import com.garnet.fas.manager.ui.theme.GarnetFasTheme
import com.garnet.fas.manager.viewmodel.FasUiState

private fun sampleUiState(): FasUiState {
    val frameHistory = List(48) { idx ->
        when {
            idx == 18 || idx == 33 -> 14.8
            idx % 9 == 0 -> 10.6
            else -> 8.33
        }
    }
    return FasUiState(
        connection = ConnectionState.Connected(1),
        snapshot = DaemonSnapshot(
            engine_version = "3.0.3",
            protocol_version = 1,
            timestamp_ms = 1797079000000L,
            device_codename = "garnet",
            device_model = "23122PCD1G",
            operating_mode = OperatingMode.ADAPTIVE,
            profile = FasProfile.GAMING,
            controller_state = ControllerState.CPU_REQUEST,
            bottleneck = BottleneckClass.CPU_BOUND,
            active_game = ActiveGameInfo(
                pkg = "com.mobile.legends",
                display_name = "Mobile Legends: Bang Bang",
                pid = 18420,
                target_fps = 120,
                profile = FasProfile.GAMING,
                monitoring_only = false
            ),
            frame = FrameMetrics(
                timestamp_ms = 1797079000000L,
                source = FrameSourceKind.SURFACE_FLINGER_PRESENTATION,
                confidence = MetricConfidence.MEASURED,
                target_fps = 120,
                display_refresh_hz = 120.0,
                display_refresh_valid = true,
                sample_count = 120,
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
                recent_frame_times_ms = frameHistory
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
                sensor_confidence = MetricConfidence.MEASURED,
                thermal_taper_scale = 1.0,
                battery_watts = 4.2f
            ),
            actuation = ActuationPlan(
                uclamp_tier = 2,
                requested_uclamp_min = 320,
                applied_uclamp_min = 320,
                target_uclamp_min = 320,
                big_min_cpus = 3,
                thermal_taper_scale = 1.0,
                explanation = "Boosting Tier 2 (CpuBound: single A78 core saturated)",
                effective_mode = OperatingMode.ADAPTIVE,
                effective_profile = FasProfile.GAMING,
                clamped_tids_count = 3,
                clamped_thread_names = listOf("UnityMain", "RenderThread", "UnityGfxDeviceW"),
                actual_top_app_uclamp_min_pct = 0.0f,
                actual_big_min_cpus = 3
            ),
            observer_status = "dual-plane eBPF + SF anchor: SurfaceView[com.mobile.legends]#45",
            ebpf_status = "active: BufferQueueProducer::queueBuffer",
            observer_backend = "dual_plane_ebpf",
            daemon_rss_kb = 2480,
            daemon_cpu_pct = 0.4
        ),
        config = FasConfig(),
        games = listOf(
            GameProfileEntry(
                pkg = "com.mobile.legends",
                display_name = "Mobile Legends: Bang Bang",
                enabled = true,
                target_fps = 120,
                profile = FasProfile.GAMING,
                monitoring_only = false
            )
        ),
        logs = listOf(
            "[1797078990][INFO][daemon] garnet-fasd v3.0.3 starting",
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
                fps_per_watt = 28.6f,
                peak_cpu_c = 71.2,
                peak_skin_c = 42.1,
                taper_active_pct = 8.0f,
                tdp_conserve_pct = 12.0f,
                observer_backend = "dual_plane_ebpf",
                control_mode = "adpf_pid"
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

@Preview(name = "Monitor Dark", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewMonitorDark() {
    GarnetFasTheme(darkTheme = true) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = true, initialTab = 0)
    }
}

@Preview(name = "Monitor Light", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewMonitorLight() {
    GarnetFasTheme(darkTheme = false) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = false, initialTab = 0)
    }
}

@Preview(name = "Tune Dark", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewTuneDark() {
    GarnetFasTheme(darkTheme = true) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = true, initialTab = 1)
    }
}

@Preview(name = "Games Dark", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewGamesDark() {
    GarnetFasTheme(darkTheme = true) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = true, initialTab = 2)
    }
}

@Preview(name = "System Dark", widthDp = 390, heightDp = 844, showBackground = true)
@Composable
fun PreviewSystemDark() {
    GarnetFasTheme(darkTheme = true) {
        GarnetManagerShell(state = sampleUiState(), darkTheme = true, initialTab = 3)
    }
}
