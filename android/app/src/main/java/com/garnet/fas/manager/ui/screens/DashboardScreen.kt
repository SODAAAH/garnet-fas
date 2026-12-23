package com.garnet.fas.manager.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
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
import com.garnet.fas.manager.data.ThermalStage
import com.garnet.fas.manager.data.ThermalZone
import com.garnet.fas.manager.ui.components.FrameOscilloscope
import com.garnet.fas.manager.ui.components.LinearUtilizationRow
import com.garnet.fas.manager.ui.components.SectionHeader
import com.garnet.fas.manager.ui.components.SessionScorecardRow
import com.garnet.fas.manager.ui.components.ShowShortSessionsChip
import com.garnet.fas.manager.ui.components.StatusBadge
import com.garnet.fas.manager.ui.components.TabularMetric
import com.garnet.fas.manager.ui.components.filterVisibleSessions
import com.garnet.fas.manager.ui.components.sessionStableKey
import com.garnet.fas.manager.ui.theme.GarnetRadii
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetStroke
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.FasUiState
import com.garnet.fas.manager.viewmodel.MetricFormatter
import com.garnet.fas.manager.viewmodel.SessionHistoryFilter
import java.util.Locale

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun DashboardScreen(
    state: FasUiState,
    showShortSessions: Boolean = false,
    onToggleShowShort: () -> Unit = {},
    onNavigateToGames: () -> Unit = {},
    onOpenSystem: () -> Unit = {},
    onOpenRecovery: () -> Unit = {},
    onOpenDiagnostics: () -> Unit = {},
    onDisableGameMonitoringOnly: (GameProfileEntry) -> Unit = {}
) {
    val c = GarnetTheme.colors
    val snap = state.snapshot
    val connected = state.connection is ConnectionState.Connected
    val paused = state.liveTelemetry.isPaused
    val isStale = remember(snap, state.liveTelemetry.lastReceivedMs, connected) {
        state.liveTelemetry.isStale(System.currentTimeMillis())
    }
    val displayedThermal = state.liveTelemetry.displayedThermalStage
    val thermalZone = MetricFormatter.resolveThermalZone(snap)
    val hiddenShortCount = remember(state.scorecards) {
        SessionHistoryFilter.countHiddenShort(state.scorecards)
    }
    val visibleSessions = remember(state.scorecards, showShortSessions) {
        filterVisibleSessions(state.scorecards, showShortSessions)
    }

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .background(c.canvas)
            .testTag("monitor_screen")
    ) {
        // 1. Primary Status & Telemetry Hero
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
                    val gameTitle = snap?.active_game?.display_name ?: "No active game"
                    val effProf = snap?.actuation?.effective_profile?.name?.lowercase(Locale.US)
                        ?.replaceFirstChar { it.uppercase() } ?: ""
                    Text(
                        text = if (snap?.active_game != null) "$gameTitle · $effProf" else gameTitle,
                        fontSize = 13.sp,
                        fontWeight = FontWeight.Medium,
                        color = c.textPrimary,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                        modifier = Modifier.weight(1f)
                    )

                    Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                        if (paused && connected) {
                            StatusBadge("Paused", c.statusWarnText, c.statusWarnBg)
                        }
                        val effMode = snap?.actuation?.effective_mode ?: snap?.operating_mode
                        val modeLabel = when {
                            !connected -> "Offline"
                            effMode == OperatingMode.DISABLED -> "Off"
                            effMode == OperatingMode.MONITORING_ONLY -> "Monitoring"
                            else -> "Active"
                        }
                        val (badgeFg, badgeBg) = when {
                            !connected -> c.accentText to c.accentMuted
                            thermalZone == ThermalZone.THERMAL_LIMITED || displayedThermal == ThermalStage.HARD_THERMAL_LIMITED -> c.accentText to c.accentMuted
                            thermalZone == ThermalZone.THERMAL_GUARD -> c.statusWarnText to c.statusWarnBg
                            snap?.actuation?.degraded_reason != null -> c.statusWarnText to c.statusWarnBg
                            effMode == OperatingMode.ADAPTIVE -> c.statusStableText to c.statusStableBg
                            else -> c.textSecondary to c.surfaceControl
                        }
                        StatusBadge(modeLabel, badgeFg, badgeBg)
                    }
                }

                // Truthful FPS hierarchy: Average FPS is the primary window metric.
                val measured = snap != null && snap.frame.confidence == MetricConfidence.MEASURED
                val avgFps = MetricFormatter.formatFpsValue(measured, snap?.frame?.avg_fps ?: -1.0)
                val showCurrentFps = MetricFormatter.hasSeparateCurrentFps(snap)
                val low1 = MetricFormatter.formatFpsValue(measured, snap?.frame?.low_1pct_fps ?: -1.0)
                val p95 = MetricFormatter.formatFrameTimeMs(measured, snap?.frame?.p95_frame_time_ms ?: -1.0)
                val p99 = MetricFormatter.formatFrameTimeMs(measured, snap?.frame?.p99_frame_time_ms ?: -1.0)

                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.Bottom,
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    Column(modifier = Modifier.weight(1.35f)) {
                        val dispHz = if (snap?.frame?.display_refresh_valid == true) {
                            String.format(Locale.US, " · %.0f Hz", snap.frame.display_refresh_hz)
                        } else ""
                        Text(
                            text = if (snap != null) "Average FPS$dispHz" else "Average FPS",
                            fontSize = 11.sp,
                            color = c.textMuted,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis,
                            modifier = Modifier.testTag("hero_fps_label")
                        )
                        Text(
                            text = avgFps,
                            style = TextStyle(
                                fontSize = 34.sp,
                                fontWeight = FontWeight.SemiBold,
                                letterSpacing = (-0.8).sp,
                                color = if (measured && !isStale) c.accentText else c.textMuted,
                                fontFeatureSettings = "tnum"
                            ),
                            maxLines = 1,
                            modifier = Modifier.testTag("hero_fps_value")
                        )
                    }
                    TabularMetric("1% Low", low1, "FPS", modifier = Modifier.weight(0.95f))
                    TabularMetric("P95", p95, "ms", modifier = Modifier.weight(0.85f))
                    TabularMetric("P99", p99, "ms", modifier = Modifier.weight(0.85f))
                }

                if (showCurrentFps && snap != null) {
                    Text(
                        text = String.format(
                            Locale.US,
                            "Current FPS (last 6 frames): %.1f · Target %d FPS",
                            snap.frame.current_fps,
                            snap.frame.target_fps
                        ),
                        style = TextStyle(fontSize = 12.sp, color = c.textSecondary, fontFeatureSettings = "tnum"),
                        modifier = Modifier.testTag("current_fps_row")
                    )
                }

                if (snap != null) {
                    val ageMs = if (state.liveTelemetry.lastReceivedMs > 0L) {
                        (System.currentTimeMillis() - state.liveTelemetry.lastReceivedMs).coerceAtLeast(0L)
                    } else 0L
                    val tierLabel = when (snap.activation_tier) {
                        ActivationTier.MONITOR_ONLY -> "Monitor Only"
                        ActivationTier.CONTROLLED -> "Manual (Fixed)"
                        ActivationTier.AUTONOMOUS -> "Autonomous"
                    }
                    val thermLabel = when {
                        thermalZone == ThermalZone.THERMAL_LIMITED || displayedThermal == ThermalStage.HARD_THERMAL_LIMITED -> "Thermal Limited"
                        thermalZone == ThermalZone.THERMAL_GUARD -> "Thermal Guard"
                        displayedThermal == ThermalStage.PREDICTIVE_SOFT_TAPER -> "Soft thermal taper"
                        else -> "Normal"
                    }
                    val thermFg = when {
                        thermalZone == ThermalZone.THERMAL_LIMITED || displayedThermal == ThermalStage.HARD_THERMAL_LIMITED -> c.accentText
                        thermalZone == ThermalZone.THERMAL_GUARD || displayedThermal == ThermalStage.PREDICTIVE_SOFT_TAPER -> c.statusWarnText
                        else -> c.statusStableText
                    }
                    val thermBg = when {
                        thermalZone == ThermalZone.THERMAL_LIMITED || displayedThermal == ThermalStage.HARD_THERMAL_LIMITED -> c.accentMuted
                        thermalZone == ThermalZone.THERMAL_GUARD || displayedThermal == ThermalStage.PREDICTIVE_SOFT_TAPER -> c.statusWarnBg
                        else -> c.statusStableBg
                    }
                    val profileName = snap.active_system_profile.name.lowercase(Locale.US)
                        .replaceFirstChar { it.uppercase() }

                    FlowRow(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        StatusBadge(tierLabel, c.textPrimary, c.surfaceControl)
                        StatusBadge("Profile: $profileName", c.textSecondary, c.surfaceControl)
                        StatusBadge(thermLabel, thermFg, thermBg)
                        if (isStale) {
                            StatusBadge(
                                "Stale · ${MetricFormatter.formatAgeLabel(ageMs)}",
                                c.statusWarnText,
                                c.statusWarnBg
                            )
                        }
                    }

                    // Tier 2 warning/critical banner ONLY (no routine Journal or ExternalOverride counts here).
                    val isCritical = snap.journal_summary.error_safe_mode ||
                        thermalZone == ThermalZone.THERMAL_LIMITED ||
                        displayedThermal == ThermalStage.HARD_THERMAL_LIMITED
                    val isWarning = thermalZone == ThermalZone.THERMAL_GUARD ||
                        snap.actuation.degraded_reason != null ||
                        snap.controller_state == ControllerState.THERMAL_LIMITED ||
                        snap.thermal.sensor_confidence != MetricConfidence.MEASURED
                    if (isCritical || isWarning) {
                        val title = when {
                            snap.journal_summary.error_safe_mode -> "Recovery safe mode active"
                            thermalZone == ThermalZone.THERMAL_LIMITED || displayedThermal == ThermalStage.HARD_THERMAL_LIMITED -> "Hard thermal limit reached"
                            thermalZone == ThermalZone.THERMAL_GUARD -> "Thermal Guard active"
                            snap.actuation.degraded_reason != null -> "Boost reduced"
                            else -> "Thermal warning"
                        }
                        val body = when {
                            snap.journal_summary.error_safe_mode ->
                                "${snap.journal_summary.error_safe_reason ?: "Automatic restore needs attention."} Boosting is paused."
                            thermalZone == ThermalZone.THERMAL_LIMITED || displayedThermal == ThermalStage.HARD_THERMAL_LIMITED ->
                                "Device temperature crossed the critical safety limit. Boost overrides are restored until temperatures recover."
                            thermalZone == ThermalZone.THERMAL_GUARD ->
                                "Temperatures reached the warning threshold. Boost floor is reduced until temperatures recover (not a hardware cap)."
                            snap.actuation.degraded_reason != null -> snap.actuation.degraded_reason
                            else -> "One or more temperature sensors look unreliable. Boost limits stay conservative."
                        }
                        val bg = if (isCritical) c.accentMuted else c.statusWarnBg
                        val borderCol = if (isCritical) c.accentPrimary else c.statusWarn
                        val fg = if (isCritical) c.accentText else c.statusWarnText
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .clip(RoundedCornerShape(GarnetRadii.pill))
                                .background(bg)
                                .border(GarnetStroke.hairline, borderCol.copy(alpha = 0.6f), RoundedCornerShape(GarnetRadii.pill))
                                .padding(horizontal = 12.dp, vertical = 10.dp)
                                .testTag("critical_safety_banner"),
                            verticalArrangement = Arrangement.spacedBy(6.dp)
                        ) {
                            Text(title, fontSize = 13.sp, fontWeight = FontWeight.SemiBold, color = fg)
                            Text(body, fontSize = 12.sp, color = c.textPrimary)
                            FlowRow(
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                verticalArrangement = Arrangement.spacedBy(4.dp)
                            ) {
                                TextButton(
                                    onClick = onOpenSystem,
                                    modifier = Modifier
                                        .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                                        .testTag("banner_open_system")
                                ) {
                                    Text("Open System", fontSize = 12.sp, color = fg)
                                }
                                TextButton(
                                    onClick = onOpenRecovery,
                                    modifier = Modifier
                                        .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                                        .testTag("banner_open_recovery")
                                ) {
                                    Text("Open Recovery", fontSize = 12.sp, color = fg)
                                }
                                TextButton(
                                    onClick = onOpenDiagnostics,
                                    modifier = Modifier
                                        .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                                        .testTag("banner_open_diagnostics")
                                ) {
                                    Text("Open Diagnostics", fontSize = 12.sp, color = fg)
                                }
                            }
                        }
                    }

                    // Concise runtime note
                    val reasonText = when {
                        snap.active_game == null -> "Open a configured game to track FPS."
                        snap.activation_tier == ActivationTier.MONITOR_ONLY -> "Observing FPS only. No scheduling boosts are active."
                        snap.actuation.explanation.isNotBlank() -> snap.actuation.explanation
                        else -> "${formatBottleneck(snap.bottleneck)} · ${snap.controller_state.name.replace('_', ' ')}"
                    }
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .clip(RoundedCornerShape(GarnetRadii.pill))
                            .background(c.canvas)
                            .border(GarnetStroke.hairline, c.hairline, RoundedCornerShape(GarnetRadii.pill))
                            .padding(horizontal = 10.dp, vertical = 8.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.SpaceBetween
                    ) {
                        Text(
                            text = reasonText,
                            fontSize = 12.sp,
                            color = c.textSecondary,
                            modifier = Modifier.weight(1f)
                        )
                        if (snap.actuation.per_game_override_active) {
                            Spacer(modifier = Modifier.padding(horizontal = 4.dp))
                            StatusBadge("Game override", c.statusWarnText, c.statusWarnBg)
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
                                OutlinedButton(
                                    onClick = { onDisableGameMonitoringOnly(gameEntry) },
                                    modifier = Modifier.defaultMinSize(minHeight = GarnetSpacing.minTouch)
                                ) {
                                    Text("Enable boost", fontSize = 12.sp)
                                }
                            }
                            OutlinedButton(
                                onClick = onNavigateToGames,
                                modifier = Modifier.defaultMinSize(minHeight = GarnetSpacing.minTouch)
                            ) {
                                Text("Game settings", fontSize = 12.sp)
                            }
                        }
                    }
                } else {
                    Text(
                        text = if (connected) "Waiting for first snapshot." else "Daemon offline. Telemetry is unavailable.",
                        fontSize = 12.sp,
                        color = c.textSecondary
                    )
                }
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        // 2. Frame-time chart (real samples only)
        if (snap != null) {
            item {
                val srcLabel = when (snap.observer_backend.ifBlank { snap.frame.observer_backend }) {
                    "dual_plane_ebpf" -> "eBPF uprobe"
                    "surfaceflinger_timestats" -> "SurfaceFlinger"
                    else -> when (snap.frame.source) {
                        FrameSourceKind.SURFACE_FLINGER_PRESENTATION -> "SurfaceFlinger"
                        FrameSourceKind.EBPF_QUEUE_BUFFER_SUBMISSION -> "eBPF uprobe"
                        FrameSourceKind.SYNTHETIC_TEST -> "Test data"
                        FrameSourceKind.UNAVAILABLE -> "Unavailable"
                    }
                }
                FrameOscilloscope(
                    frameTimesMs = snap.frame.recent_frame_times_ms,
                    targetFps = snap.frame.target_fps,
                    sourceLabel = srcLabel
                )
                HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
            }

            // 3. Thermal and Battery Power Summary
            item {
                val taperPct = (snap.thermal.thermal_taper_scale * 100.0).toInt().coerceIn(0, 100)
                val powerState = MetricFormatter.formatPowerState(snap.thermal)
                SectionHeader(
                    title = "Thermal & battery",
                    meta = powerState?.let { "$it · cap $taperPct%" } ?: "Boost cap $taperPct%"
                )
                LinearUtilizationRow(
                    label = if (snap.cpu.single_core_saturated) "Performance cores (saturated)" else "Performance cores (CPU)",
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
                    label = "GPU",
                    detail = if (snap.gpu.available) {
                        String.format(Locale.US, "%.0f%% · %d MHz", snap.gpu.util_pct, snap.gpu.cur_freq_hz / 1_000_000)
                    } else "Unavailable",
                    percent = if (snap.gpu.available) snap.gpu.util_pct else 0.0,
                    accent = c.statusWarn
                )

                val sc = snap.thermal.sensor_confidence
                Row(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    TabularMetric("CPU", MetricFormatter.formatTempC(snap.thermal.cpu_max_c, sc), "°C", modifier = Modifier.weight(1f))
                    TabularMetric("GPU", MetricFormatter.formatTempC(snap.thermal.gpu_max_c, sc), "°C", modifier = Modifier.weight(1f))
                    TabularMetric("Skin", MetricFormatter.formatDecimalTempC(snap.thermal.skin_c, sc), "°C", modifier = Modifier.weight(1f))
                    TabularMetric("Battery", MetricFormatter.formatDecimalTempC(snap.thermal.battery_c, sc), "°C", modifier = Modifier.weight(1f))
                    TabularMetric(
                        label = MetricFormatter.formatBatteryPowerLabel(snap.thermal),
                        value = MetricFormatter.formatBatteryPower(snap.thermal),
                        unit = "W",
                        modifier = Modifier
                            .weight(1.15f)
                            .testTag("battery_power_metric")
                    )
                }
                HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
            }
        }

        // 4. Recent Game Sessions (hides < 60s by default; non-destructive Show short chip)
        item {
            SectionHeader(
                title = "Recent game sessions",
                trailing = {
                    ShowShortSessionsChip(
                        showShort = showShortSessions,
                        hiddenCount = hiddenShortCount,
                        onToggle = onToggleShowShort
                    )
                }
            )
        }

        if (visibleSessions.isEmpty()) {
            item {
                val emptyText = if (state.scorecards.isNotEmpty() && !showShortSessions) {
                    "Only sessions under 60 seconds were recorded. Toggle Show short to view them."
                } else {
                    "No recorded game sessions yet."
                }
                Text(
                    text = emptyText,
                    fontSize = 12.sp,
                    color = c.textMuted,
                    modifier = Modifier
                        .padding(horizontal = GarnetSpacing.lg, vertical = 12.dp)
                        .testTag("sessions_empty_state")
                )
                HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
            }
        } else {
            itemsIndexed(
                items = visibleSessions.take(10),
                key = { idx, card -> sessionStableKey(card, idx) }
            ) { idx, card ->
                val label = state.appLabels[card.pkg]
                    ?: state.games.find { it.pkg == card.pkg }?.display_name
                    ?: card.pkg
                SessionScorecardRow(
                    card = card,
                    displayName = label,
                    showDivider = idx < visibleSessions.take(10).lastIndex
                )
            }
            item {
                HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
            }
        }

        item { Spacer(modifier = Modifier.height(16.dp)) }
    }
}

private fun formatBottleneck(b: BottleneckClass): String = when (b) {
    BottleneckClass.STABLE -> "Stable"
    BottleneckClass.CPU_BOUND -> "CPU-bound"
    BottleneckClass.GPU_BOUND -> "GPU-bound"
    BottleneckClass.COMBINED_CPU_GPU -> "CPU + GPU"
    BottleneckClass.THERMAL_LIMITED -> "Thermal-limited"
    BottleneckClass.MEMORY_OR_BANDWIDTH_LIMITED -> "Memory / pacing"
    BottleneckClass.UNKNOWN -> "Observing"
}
