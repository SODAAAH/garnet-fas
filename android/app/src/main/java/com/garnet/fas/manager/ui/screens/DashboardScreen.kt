package com.garnet.fas.manager.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.garnet.fas.manager.data.ActivationTier
import com.garnet.fas.manager.data.BottleneckClass
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.data.ControllerState
import com.garnet.fas.manager.data.FrameSourceKind
import com.garnet.fas.manager.data.GameProfileEntry
import com.garnet.fas.manager.data.MetricConfidence
import com.garnet.fas.manager.data.OperatingMode
import com.garnet.fas.manager.data.OwnershipMode
import com.garnet.fas.manager.data.ScreenState
import com.garnet.fas.manager.data.ThermalStage
import com.garnet.fas.manager.ui.components.FrameOscilloscope
import com.garnet.fas.manager.ui.components.LinearUtilizationRow
import com.garnet.fas.manager.ui.components.SectionHeader
import com.garnet.fas.manager.ui.components.StatusBadge
import com.garnet.fas.manager.ui.components.TabularMetric
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.FasUiState
import java.util.Locale

@Composable
fun DashboardScreen(
    state: FasUiState,
    onNavigateToGames: () -> Unit = {},
    onDisableGameMonitoringOnly: (GameProfileEntry) -> Unit = {}
) {
    val c = GarnetTheme.colors
    val snap = state.snapshot
    val connected = state.connection is ConnectionState.Connected

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .background(c.canvas)
    ) {
        // 1. Frame Pacing & Controller Reasoning Hero
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(c.surfaceBand)
                    .padding(horizontal = GarnetSpacing.lg, vertical = GarnetSpacing.md),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    val gameTitle = snap?.active_game?.display_name ?: "No game open"
                    val effProf = snap?.actuation?.effective_profile?.name?.lowercase()
                        ?.replaceFirstChar { it.uppercase() } ?: ""
                    Text(
                        text = if (snap?.active_game != null) "$gameTitle · $effProf" else gameTitle,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Medium,
                        color = c.textPrimary,
                        modifier = Modifier.weight(1f)
                    )

                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (snap?.frame?.static_session == true || snap?.frame?.static_screen == true) {
                            StatusBadge("Paused", c.textSecondary, c.surfaceControl)
                        }
                        if (snap?.frame?.cap_locked == true) {
                            StatusBadge("${snap.frame.effective_target_fps} FPS Limit", c.statusStable, c.statusStableBg)
                        }
                        val effMode = snap?.actuation?.effective_mode ?: snap?.operating_mode
                        val modeLabel = when {
                            !connected -> "Offline"
                            effMode == OperatingMode.DISABLED -> "Off"
                            effMode == OperatingMode.MONITORING_ONLY -> "Watch Only"
                            else -> "Active"
                        }
                        val (badgeFg, badgeBg) = when {
                            !connected -> c.accentPrimary to c.accentMuted
                            snap?.controller_state == ControllerState.THERMAL_LIMITED -> c.statusWarn to c.statusWarnBg
                            snap?.actuation?.degraded_reason != null -> c.statusWarn to c.statusWarnBg
                            effMode == OperatingMode.ADAPTIVE -> c.statusStable to c.statusStableBg
                            else -> c.textSecondary to c.surfaceControl
                        }
                        StatusBadge(modeLabel, badgeFg, badgeBg)
                    }
                }

                val measured = snap != null && snap.frame.confidence == MetricConfidence.MEASURED
                val heroFps = if (measured) String.format(Locale.US, "%.1f", snap!!.frame.avg_fps) else "--"
                val low1 = if (measured) String.format(Locale.US, "%.1f", snap!!.frame.low_1pct_fps) else "--"
                val p95 = if (measured) String.format(Locale.US, "%.1f", snap!!.frame.p95_frame_time_ms) else "--"
                val p99 = if (measured) String.format(Locale.US, "%.1f", snap!!.frame.p99_frame_time_ms) else "--"

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.Bottom,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Column(modifier = Modifier.weight(1.3f)) {
                        val dispHz = if (snap?.frame?.display_refresh_valid == true) {
                            String.format(Locale.US, " · %.0f Hz", snap.frame.display_refresh_hz)
                        } else ""
                        Text(
                            text = if (snap != null) "Target ${snap.frame.target_fps} FPS$dispHz" else "Current FPS",
                            fontSize = 11.sp,
                            color = c.textMuted,
                            maxLines = 1
                        )
                        Text(
                            text = heroFps,
                            style = TextStyle(
                                fontSize = 36.sp,
                                fontWeight = FontWeight.SemiBold,
                                letterSpacing = (-1.0).sp,
                                color = if (measured) c.accentPrimary else c.textMuted,
                                fontFeatureSettings = "tnum"
                            ),
                            maxLines = 1
                        )
                    }
                    TabularMetric("Dips (1%)", low1, modifier = Modifier.weight(0.95f))
                    TabularMetric("Slow 5%", p95, "ms", modifier = Modifier.weight(0.85f))
                    TabularMetric("Slow 1%", p99, "ms", modifier = Modifier.weight(0.85f))
                }

                // Simple status pills for how Garnet FAS is currently running
                if (snap != null) {
                    val backendLabel = when (snap.observer_backend.ifBlank { snap.frame.observer_backend }) {
                        "dual_plane_ebpf" -> "Fast Sensor"
                        "surfaceflinger_timestats" -> "Backup FPS"
                        else -> "Frame Sync"
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        val tierLabel = when (snap.activation_tier) {
                            ActivationTier.MONITOR_ONLY -> "Watch Only"
                            ActivationTier.CONTROLLED -> "Manual"
                            ActivationTier.AUTONOMOUS -> "Auto"
                        }
                        val scrLabel = when (snap.screen_state) {
                            ScreenState.ON -> "Screen On"
                            ScreenState.OFF -> "Screen Off"
                            ScreenState.UNKNOWN -> "Screen ?"
                        }
                        val thermLabel = when (snap.thermal.thermal_stage) {
                            ThermalStage.NOMINAL -> "Temp OK"
                            ThermalStage.PREDICTIVE_SOFT_TAPER -> "Cooling Down"
                            ThermalStage.HARD_THERMAL_LIMITED -> "Too Hot"
                        }
                        StatusBadge(tierLabel, c.textPrimary, c.surfaceControl)
                        StatusBadge(scrLabel, c.textSecondary, c.surfaceControl)
                        StatusBadge(
                            thermLabel,
                            if (snap.thermal.thermal_stage == ThermalStage.NOMINAL) c.textSecondary else c.statusWarn,
                            if (snap.thermal.thermal_stage == ThermalStage.NOMINAL) c.surfaceControl else c.statusWarnBg
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        StatusBadge(
                            text = backendLabel,
                            fg = if (backendLabel == "Fast Sensor") c.statusStable else c.textSecondary,
                            bg = if (backendLabel == "Fast Sensor") c.statusStableBg else c.surfaceControl
                        )
                        StatusBadge(
                            text = "Profile: ${snap.active_system_profile.name.lowercase().replaceFirstChar { it.uppercase() }}",
                            fg = c.textSecondary,
                            bg = c.surfaceControl
                        )
                        if (snap.actuation.power_budget_heuristic_active || snap.actuation.tdp_conservation_active) {
                            StatusBadge("Power Saver", c.statusStable, c.statusStableBg)
                        }
                    }
                    if (snap.journal_summary.error_safe_mode || snap.journal_summary.external_override_count > 0) {
                        val jMsg = if (snap.journal_summary.error_safe_mode) {
                            "Safe Mode: could not restore saved settings (${snap.journal_summary.error_safe_reason ?: "check System tab"})"
                        } else {
                            "${snap.journal_summary.external_override_count} setting(s) changed outside the app — left untouched"
                        }
                        StatusBadge(jMsg, c.statusWarn, c.statusWarnBg)
                    }
                }

                // Plain-English explanation of what the app is doing right now
                if (snap != null) {
                    val reasonText = when {
                        snap.actuation.degraded_reason != null -> snap.actuation.degraded_reason
                        snap.active_game == null -> "Open a game to track FPS. Right now your phone is running normally."
                        snap.activation_tier == ActivationTier.MONITOR_ONLY -> "Watching FPS only — no speed changes are being made."
                        snap.actuation.explanation.isNotBlank() -> snap.actuation.explanation
                        else -> "${formatBottleneck(snap.bottleneck)} · ${snap.controller_state.name.replace('_', ' ')}"
                    }
                    val reasonWarn = snap.actuation.degraded_reason != null ||
                        snap.controller_state == ControllerState.THERMAL_LIMITED ||
                        snap.actuation.thermal_taper_scale < 0.99

                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(6.dp))
                            .background(if (reasonWarn) c.statusWarnBg else c.canvas)
                            .border(
                                1.dp,
                                if (reasonWarn) c.statusWarn.copy(alpha = 0.4f) else c.hairline,
                                RoundedCornerShape(6.dp)
                            )
                            .padding(horizontal = 10.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text(
                            text = reasonText,
                            fontSize = 12.sp,
                            color = if (reasonWarn) c.statusWarn else c.textSecondary,
                            modifier = Modifier.weight(1f)
                        )
                        if (snap.actuation.per_game_override_active) {
                            Spacer(modifier = Modifier.padding(horizontal = 4.dp))
                            StatusBadge("Override", c.statusWarn, c.statusWarnBg)
                        }
                    }

                    val activeGame = snap.active_game
                    val globalProf = state.config?.general?.profile
                    val perGameMon = activeGame != null && activeGame.monitoring_only && snap.operating_mode == OperatingMode.ADAPTIVE
                    val perGameProfOverride = activeGame != null && globalProf != null && activeGame.profile != globalProf
                    if (perGameMon || perGameProfOverride) {
                        val gameEntry = state.games.find { it.pkg == activeGame!!.pkg }
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            if (perGameMon && gameEntry != null) {
                                OutlinedButton(onClick = { onDisableGameMonitoringOnly(gameEntry) }) {
                                    Text("Enable Boost for Game", fontSize = 11.sp)
                                }
                            }
                            OutlinedButton(onClick = onNavigateToGames) {
                                Text("Game Settings", fontSize = 11.sp)
                            }
                        }
                    }
                }
            }
            HorizontalDivider(color = c.hairline, thickness = 1.dp)
        }

        // 2. Compact Frame Oscilloscope
        if (snap != null) {
            item {
                val srcLabel = when (snap.observer_backend.ifBlank { snap.frame.observer_backend }) {
                    "dual_plane_ebpf" -> "Fast Sensor"
                    "surfaceflinger_timestats" -> "Backup FPS"
                    else -> when (snap.frame.source) {
                        FrameSourceKind.SURFACE_FLINGER_PRESENTATION -> "Frame Sync"
                        FrameSourceKind.EBPF_QUEUE_BUFFER_SUBMISSION -> "Fast Sensor"
                        FrameSourceKind.SYNTHETIC_TEST -> "Test Data"
                        FrameSourceKind.UNAVAILABLE -> "Idle"
                    }
                }
                FrameOscilloscope(
                    frameTimesMs = snap.frame.recent_frame_times_ms,
                    targetFps = snap.frame.target_fps,
                    sourceLabel = srcLabel
                )
                HorizontalDivider(color = c.hairline, thickness = 1.dp)
            }

            // 3. Hardware & Temperatures
            item {
                val taperPct = (snap.thermal.thermal_taper_scale * 100.0).toInt().coerceIn(0, 100)
                SectionHeader(
                    title = "Speed & Temperatures",
                    meta = "Max Boost $taperPct%"
                )
                LinearUtilizationRow(
                    label = if (snap.cpu.single_core_saturated) "Main Game Cores (Heavy Load)" else "Main Game Cores (CPU)",
                    detail = String.format(
                        Locale.US,
                        "%.0f%% avg · %.0f%% peak",
                        snap.cpu.big_util_pct,
                        snap.cpu.max_big_core_util_pct
                    ),
                    percent = snap.cpu.max_big_core_util_pct.toDouble().coerceAtLeast(snap.cpu.big_util_pct),
                    accent = if (snap.cpu.single_core_saturated) c.accentPrimary else c.statusStable
                )
                HorizontalDivider(color = c.hairline.copy(alpha = 0.55f), modifier = Modifier.padding(horizontal = GarnetSpacing.lg))

                LinearUtilizationRow(
                    label = "Graphics (GPU)",
                    detail = if (snap.gpu.available) {
                        String.format(Locale.US, "%.0f%% · %d MHz", snap.gpu.util_pct, snap.gpu.cur_freq_hz / 1_000_000)
                    } else "Not available",
                    percent = snap.gpu.util_pct,
                    accent = c.statusWarn
                )

                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Row(modifier = Modifier.fillMaxWidth()) {
                        TabularMetric("CPU", String.format(Locale.US, "%.0f", snap.thermal.cpu_max_c), "°C", modifier = Modifier.weight(1f))
                        TabularMetric("GPU", String.format(Locale.US, "%.0f", snap.thermal.gpu_max_c), "°C", modifier = Modifier.weight(1f))
                        TabularMetric("Phone", String.format(Locale.US, "%.1f", snap.thermal.skin_c), "°C", modifier = Modifier.weight(1f))
                        TabularMetric("Battery", String.format(Locale.US, "%.1f", snap.thermal.battery_c), "°C", modifier = Modifier.weight(1f))
                        TabularMetric("Draw", if (snap.thermal.battery_watts > 0.05f) String.format(Locale.US, "%.1f", snap.thermal.battery_watts) else "--", "W", modifier = Modifier.weight(1f))
                    }
                    if (snap.thermal.sensor_confidence != MetricConfidence.MEASURED) {
                        Text(
                            text = "Some temperature sensors look unreliable — limiting boost to stay safe.",
                            fontSize = 11.sp,
                            color = c.statusWarn
                        )
                    }
                }
                HorizontalDivider(color = c.hairline, thickness = 1.dp)
            }

            // 4. Current Boost Status
            item {
                SectionHeader(
                    title = "Boost Activity",
                    meta = if (snap.actuation.uclamp_tier == 0) "Idle" else "Level ${snap.actuation.uclamp_tier}/4"
                )
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp),
                    verticalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    val reqText = "${snap.actuation.requested_uclamp_min}"
                    val snapVal = if (snap.actuation.opp_snapped_uclamp_min > 0) snap.actuation.opp_snapped_uclamp_min else snap.actuation.applied_uclamp_min
                    val appText = "$snapVal (${snap.actuation.clamped_tids_count} threads)"
                    val verCore = snap.actuation.actual_big_min_cpus?.toString() ?: "--"

                    Row(modifier = Modifier.fillMaxWidth()) {
                        TabularMetric("Asked Boost", reqText, modifier = Modifier.weight(1f))
                        TabularMetric("Applied", appText, modifier = Modifier.weight(1.25f))
                        TabularMetric("Fast Cores", "$verCore active", modifier = Modifier.weight(1.1f))
                    }

                    if (snap.actuation.clamped_thread_names.isNotEmpty()) {
                        Text(
                            text = "Boosted game threads: ${snap.actuation.clamped_thread_names.joinToString(", ")}",
                            fontSize = 11.sp,
                            color = c.textSecondary
                        )
                    }

                    val fpsState = when (snap.frame.confidence) {
                        MetricConfidence.MEASURED -> "Live FPS data"
                        MetricConfidence.ESTIMATED -> "Estimated FPS data"
                        MetricConfidence.UNAVAILABLE -> "Waiting for game frames"
                    }
                    Text(
                        text = fpsState,
                        fontSize = 11.sp,
                        color = c.textMuted
                    )
                }
                HorizontalDivider(color = c.hairline, thickness = 1.dp)
            }
        }

        item { Spacer(modifier = Modifier.height(16.dp)) }
    }
}

private fun formatBottleneck(b: BottleneckClass): String = when (b) {
    BottleneckClass.STABLE -> "Stable"
    BottleneckClass.CPU_BOUND -> "CPU-Bound"
    BottleneckClass.GPU_BOUND -> "GPU-Bound"
    BottleneckClass.COMBINED_CPU_GPU -> "CPU + GPU"
    BottleneckClass.THERMAL_LIMITED -> "Thermal-Limited"
    BottleneckClass.MEMORY_OR_BANDWIDTH_LIMITED -> "Mem / Pacing"
    BottleneckClass.UNKNOWN -> "Observing"
}
