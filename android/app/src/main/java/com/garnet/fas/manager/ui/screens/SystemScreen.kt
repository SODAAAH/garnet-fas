package com.garnet.fas.manager.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.ui.components.SectionHeader
import com.garnet.fas.manager.ui.components.StatusBadge
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.FasUiState
import java.util.Locale

@Composable
fun SystemScreen(
    state: FasUiState,
    onRefresh: () -> Unit = {},
    onExport: () -> Unit = {},
    onSafeDisable: () -> Unit = {}
) {
    val c = GarnetTheme.colors
    val snap = state.snapshot
    val hw = state.hardwareReport
    val connected = state.connection is ConnectionState.Connected

    var showConfirmDisable by remember { mutableStateOf(false) }
    var showLogs by remember { mutableStateOf(false) }

    if (showConfirmDisable) {
        AlertDialog(
            onDismissRequest = { showConfirmDisable = false },
            containerColor = c.surfaceBand,
            title = { Text("Turn off Garnet FAS?", color = c.textPrimary) },
            text = {
                Text(
                    "Stops all boosting and restores every modified phone setting back to its original value.",
                    color = c.textSecondary,
                    fontSize = 13.sp
                )
            },
            confirmButton = {
                Button(
                    onClick = {
                        showConfirmDisable = false
                        onSafeDisable()
                    },
                    colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary)
                ) {
                    Text("Turn Off & Restore")
                }
            },
            dismissButton = {
                TextButton(onClick = { showConfirmDisable = false }) {
                    Text("Cancel", color = c.textSecondary)
                }
            }
        )
    }

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .background(c.canvas)
    ) {
        // 1. Heat & Safety Protection
        item {
            SectionHeader(title = "Safety Protection")
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .defaultMinSize(minHeight = 56.dp)
                    .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                    Text("Overheat Protection", fontSize = 13.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                    Text("Always active. Automatically lowers boost when the phone gets warm so built-in safety limits stay in charge.", fontSize = 11.sp, color = c.textMuted)
                }
                StatusBadge("Always On", c.statusStable, c.statusStableBg)
            }
            HorizontalDivider(color = c.hairline, thickness = 1.dp)
        }

        // 2. Device & Engine Info
        item {
            SectionHeader(
                title = "Device & Engine",
                meta = snap?.let { "v${it.engine_version}" } ?: "Offline"
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                val topo = snap?.cpu?.topology ?: hw?.cpu_topology
                if (hw != null) {
                    Text(
                        text = "${hw.model} · Android ${hw.android_version} · Kernel ${hw.kernel_version}",
                        fontSize = 12.sp,
                        color = c.textSecondary
                    )
                }
                if (topo != null) {
                    Text(
                        text = "CPU Cores: ${topo.little_cores.size} efficiency + ${topo.big_cores.size} performance cores",
                        fontSize = 12.sp,
                        color = c.textSecondary
                    )
                }
                if (snap != null) {
                    val readerName = when (snap.observer_backend.ifBlank { snap.frame.observer_backend }) {
                        "dual_plane_ebpf" -> "Fast Frame Sensor (eBPF)"
                        "surfaceflinger_timestats" -> "Backup FPS Reader"
                        else -> "Standard Frame Sync"
                    }
                    Text(
                        text = "Background service: ${String.format(Locale.US, "%.1f MB", snap.daemon_rss_kb / 1024.0)} RAM · ${String.format(Locale.US, "%.1f%%", snap.daemon_cpu_pct)} CPU",
                        fontSize = 11.sp,
                        color = c.textMuted
                    )
                    Text(
                        text = "Active FPS reader: $readerName",
                        fontSize = 11.sp,
                        color = c.textMuted
                    )
                    snap.ebpf_fallback_reason?.takeIf { it.isNotBlank() }?.let { reason ->
                        Text("Fast sensor note: switched to backup ($reason)", fontSize = 11.sp, color = c.statusWarn)
                    }
                    snap.last_error?.let {
                        Text("Recent issue: $it", fontSize = 11.sp, color = c.statusWarn)
                    }
                }
            }
            HorizontalDivider(color = c.hairline, thickness = 1.dp)
        }

        // 3. Recovery & Safety Check
        item {
            val js = snap?.journal_summary
            val mc = snap?.macro_caps
            SectionHeader(
                title = "Backup & Hardware Support",
                meta = if (js?.error_safe_mode == true) "Safe Mode" else "OK"
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp),
                verticalArrangement = Arrangement.spacedBy(5.dp)
            ) {
                if (js != null) {
                    Text(
                        text = "Journal: ${js.owned_count} Owned · ${js.recovering_count} Recovering · ${js.external_override_count} ExternalOverride · ${js.restored_count} Restored",
                        fontSize = 11.sp,
                        color = if (js.error_safe_mode || js.external_override_count > 0) c.statusWarn else c.textSecondary
                    )
                    if (js.error_safe_mode) {
                        Text("ErrorSafeMode active: ${js.error_safe_reason ?: "automatic restore needs attention"}", fontSize = 11.sp, color = c.statusWarn)
                    }
                }
                if (mc != null) {
                    Text("CPU frequency limits: untouched (managed safely by phone)", fontSize = 11.sp, color = c.textMuted)
                    Text(
                        text = "GPU speed steps: ${if (mc.kgsl.kgsl_floor_available) "${mc.kgsl.available_frequencies_hz.size} supported" else "not available"}",
                        fontSize = 11.sp,
                        color = c.textMuted
                    )
                    Text(
                        text = "Background app limiter: ${if (mc.bg_contention_file != null) "supported" else "not available"}",
                        fontSize = 11.sp,
                        color = c.textMuted
                    )
                    Text(
                        text = "ANGLE probe: ${if (mc.angle_driver_available) "available" else "unavailable"} — ${mc.angle_reason}",
                        fontSize = 11.sp,
                        color = c.textMuted
                    )
                    Text(
                        text = "resetprop / HWUI probe: resetprop=${if (mc.resetprop_available) "found" else "missing"} · ${mc.hwui_reason.ifBlank { if (mc.hwui_override_supported) "supported" else "unavailable" }}",
                        fontSize = 11.sp,
                        color = c.textMuted
                    )
                    if (mc.active_macros.isNotEmpty()) {
                        Text(
                            text = "Active macros: ${mc.active_macros.joinToString(", ")}",
                            fontSize = 11.sp,
                            color = c.statusStable
                        )
                    }
                    Text("Bypass charging guard: locked until real-device testing", fontSize = 11.sp, color = c.statusWarn)
                }
            }
            HorizontalDivider(color = c.hairline, thickness = 1.dp)
        }

        // 4. Recent Game Sessions
        item {
            SectionHeader(
                title = "Recent Game Sessions",
                meta = "${state.scorecards.size} saved"
            )
            if (state.scorecards.isEmpty()) {
                Text(
                    text = "Play a game and finish your session to see average FPS, battery use, and peak temperature here.",
                    fontSize = 12.sp,
                    color = c.textMuted,
                    modifier = Modifier.padding(horizontal = GarnetSpacing.lg, vertical = 10.dp)
                )
            } else {
                Column(modifier = Modifier.fillMaxWidth()) {
                    state.scorecards.take(10).forEachIndexed { idx, card ->
                        Column(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = GarnetSpacing.lg, vertical = 8.dp),
                            verticalArrangement = Arrangement.spacedBy(2.dp)
                        ) {
                            Row(
                                modifier = Modifier.fillMaxWidth(),
                                horizontalArrangement = Arrangement.SpaceBetween
                            ) {
                                Text(
                                    text = card.pkg,
                                    fontSize = 12.sp,
                                    fontWeight = FontWeight.Medium,
                                    color = c.textPrimary,
                                    modifier = Modifier.weight(1f)
                                )
                                Text(
                                    text = "${card.duration_s / 60}m ${card.duration_s % 60}s",
                                    fontSize = 10.sp,
                                    color = c.textMuted
                                )
                            }
                            Text(
                                text = String.format(
                                    Locale.US,
                                    "Avg %.1f FPS · Dips %.1f FPS · %.2f W · Peak %.1f°C",
                                    card.avg_fps,
                                    card.low_1pct_fps,
                                    card.avg_watts,
                                    card.peak_skin_c
                                ),
                                fontSize = 11.sp,
                                fontFamily = FontFamily.Monospace,
                                color = c.textSecondary
                            )
                        }
                        if (idx < state.scorecards.take(10).lastIndex) {
                            HorizontalDivider(
                                color = c.hairline.copy(alpha = 0.5f),
                                modifier = Modifier.padding(horizontal = GarnetSpacing.lg)
                            )
                        }
                    }
                }
            }
            HorizontalDivider(color = c.hairline, thickness = 1.dp)
        }

        // 5. Actions & Logs
        item {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = GarnetSpacing.lg, vertical = 12.dp),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    OutlinedButton(
                        onClick = onRefresh,
                        modifier = Modifier
                            .weight(1f)
                            .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                    ) {
                        Text("Refresh", fontSize = 12.sp)
                    }
                    OutlinedButton(
                        onClick = onExport,
                        enabled = connected && !state.isBusy,
                        modifier = Modifier
                            .weight(1f)
                            .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                    ) {
                        Text("Export Report", fontSize = 12.sp)
                    }
                    OutlinedButton(
                        onClick = { showLogs = !showLogs },
                        modifier = Modifier
                            .weight(0.9f)
                            .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                    ) {
                        Text(if (showLogs) "Hide Logs" else "Logs (${state.logs.size})", fontSize = 12.sp)
                    }
                }

                Button(
                    onClick = { showConfirmDisable = true },
                    enabled = connected && !state.isBusy,
                    colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary),
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                ) {
                    Text("Turn Off & Restore Defaults", fontSize = 12.sp)
                }
            }
            HorizontalDivider(color = c.hairline, thickness = 1.dp)
        }

        if (showLogs) {
            items(state.logs.asReversed().take(50)) { line ->
                Text(
                    text = line,
                    fontSize = 11.sp,
                    fontFamily = FontFamily.Monospace,
                    color = if (line.contains("[WARN]") || line.contains("[ERROR]")) c.statusWarn else c.textSecondary,
                    modifier = Modifier.padding(horizontal = GarnetSpacing.lg, vertical = 4.dp)
                )
            }
        }

        item { Spacer(modifier = Modifier.height(16.dp)) }
    }
}
