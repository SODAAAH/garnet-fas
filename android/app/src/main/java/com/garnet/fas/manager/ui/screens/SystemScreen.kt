package com.garnet.fas.manager.ui.screens

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.garnet.fas.manager.BuildConfig
import com.garnet.fas.manager.data.ConnectionState
import com.garnet.fas.manager.ui.components.SectionHeader
import com.garnet.fas.manager.ui.components.SessionScorecardRow
import com.garnet.fas.manager.ui.components.ShowShortSessionsChip
import com.garnet.fas.manager.ui.components.StatusBadge
import com.garnet.fas.manager.ui.components.filterVisibleSessions
import com.garnet.fas.manager.ui.components.sessionStableKey
import com.garnet.fas.manager.ui.theme.GarnetPrimitives
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetStroke
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.FasUiState
import com.garnet.fas.manager.viewmodel.SessionHistoryFilter
import com.garnet.fas.manager.viewmodel.SystemSection
import java.util.Locale

private const val MAX_VISIBLE_LOGS = 80

@Composable
fun SystemScreen(
    state: FasUiState,
    targetSection: SystemSection = SystemSection.TOP,
    navigationNonce: Int = 0,
    showShortSessions: Boolean = false,
    onToggleShowShort: () -> Unit = {},
    onRefresh: () -> Unit = {},
    onExport: () -> Unit = {},
    onSafeDisable: () -> Unit = {}
) {
    val c = GarnetTheme.colors
    val snap = state.snapshot
    val hw = state.hardwareReport
    val connected = state.connection is ConnectionState.Connected
    val listState = rememberLazyListState()

    var showConfirmDisable by remember { mutableStateOf(false) }
    var diagnosticsExpanded by rememberSaveable { mutableStateOf(false) }
    var showLogs by rememberSaveable { mutableStateOf(false) }

    val hiddenShortCount = remember(state.scorecards) {
        SessionHistoryFilter.countHiddenShort(state.scorecards)
    }
    val visibleSessions = remember(state.scorecards, showShortSessions) {
        filterVisibleSessions(state.scorecards, showShortSessions)
    }

    LaunchedEffect(navigationNonce, targetSection) {
        when (targetSection) {
            SystemSection.RECOVERY -> listState.animateScrollToItem(0)
            SystemSection.DIAGNOSTICS -> {
                diagnosticsExpanded = true
                listState.animateScrollToItem(2)
            }
            SystemSection.TOP -> if (navigationNonce > 0) listState.animateScrollToItem(0)
        }
    }

    if (showConfirmDisable) {
        AlertDialog(
            onDismissRequest = { showConfirmDisable = false },
            containerColor = c.surfaceBand,
            title = { Text("Turn off Garnet FAS?", color = c.textPrimary) },
            text = {
                Text(
                    "Stops all boosting and asks the daemon to restore tracked settings back to their original values.",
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
                    colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary),
                    modifier = Modifier.testTag("confirm_safe_disable_button")
                ) {
                    Text("Turn off & restore")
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
        state = listState,
        modifier = Modifier
            .fillMaxSize()
            .background(c.canvas)
            .testTag("system_screen")
    ) {
        // 1. Recovery & Safety Protection (target for Open Recovery)
        item(key = "recovery_section") {
            SectionHeader(
                title = "Recovery & safety",
                meta = if (snap?.journal_summary?.error_safe_mode == true) "Safe Mode" else "Active"
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(c.surfaceBand)
                    .padding(horizontal = GarnetSpacing.lg, vertical = 12.dp)
                    .testTag("recovery_section"),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
                        Text("Thermal protection", fontSize = 14.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
                        Text(
                            "Hardware thermal limits stay active. CPU max frequency caps are never modified.",
                            fontSize = 12.sp,
                            color = c.textSecondary
                        )
                    }
                    StatusBadge("Always on", c.statusStableText, c.statusStableBg)
                }

                Text(
                    text = "Manager ${BuildConfig.VERSION_NAME} (code ${BuildConfig.VERSION_CODE}) · Engine ${snap?.engine_version?.ifBlank { null } ?: "Offline"}",
                    fontSize = 11.sp,
                    fontFamily = FontFamily.Monospace,
                    color = c.textMuted
                )

                Button(
                    onClick = { showConfirmDisable = true },
                    enabled = connected && !state.isBusy,
                    colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary),
                    modifier = Modifier
                        .fillMaxWidth()
                        .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                        .testTag("safe_disable_button")
                ) {
                    Text(if (state.isBusy) "Working..." else "Turn off & restore defaults", fontSize = 13.sp)
                }
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        // 2. Hardware Capabilities (read-only; includes removed Tune controls as locked entries)
        item(key = "hardware_capabilities") {
            val mc = snap?.macro_caps
            SectionHeader(
                title = "Hardware Capabilities",
                meta = if (hw?.is_garnet_verified == true) "garnet verified" else "read-only"
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp)
                    .testTag("hardware_capabilities_section"),
                verticalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                if (hw != null) {
                    Text(
                        text = "${hw.model} · Android ${hw.android_version} · Kernel ${hw.kernel_version}",
                        fontSize = 12.sp,
                        color = c.textSecondary
                    )
                    Text(
                        text = "CPU: ${hw.cpu_topology.little_cores.size} efficiency + ${hw.cpu_topology.big_cores.size} performance cores · SELinux ${hw.selinux_mode}",
                        fontSize = 11.sp,
                        color = c.textMuted
                    )
                }
                if (mc != null) {
                    CapabilityReadOnlyRow(
                        name = "WALT scheduling",
                        status = if (mc.walt_available) "Live" else "Unsupported",
                        detail = if (mc.walt_available) "${mc.walt_tunables.size} tunable(s) discovered" else "No writable walt/* tunables"
                    )
                    CapabilityReadOnlyRow(
                        name = "UFS read-ahead",
                        status = if (mc.ufs_read_ahead_paths.isNotEmpty()) "Live" else "Unsupported",
                        detail = "${mc.ufs_read_ahead_paths.size} queue node(s)"
                    )
                    CapabilityReadOnlyRow(
                        name = "KGSL GPU floor",
                        status = if (mc.kgsl.kgsl_floor_available) "Live" else "Unsupported",
                        detail = if (mc.kgsl.kgsl_floor_available) "${mc.kgsl.available_frequencies_hz.size} frequency steps" else mc.kgsl.reason.ifBlank { "Unavailable" }
                    )
                    CapabilityReadOnlyRow(
                        name = "Background cgroup limiter",
                        status = if (mc.bg_contention_file != null) "Live" else "Unsupported",
                        detail = mc.bg_contention_file ?: "Node not discovered"
                    )
                    CapabilityReadOnlyRow(
                        name = "ANGLE driver",
                        status = if (mc.angle_driver_available) "Live" else "Unsupported",
                        detail = mc.angle_reason.ifBlank { "Probe pending" }
                    )
                    CapabilityReadOnlyRow(
                        name = "HWUI renderer override",
                        status = if (mc.hwui_override_supported) "Live" else "Unsupported",
                        detail = "resetprop=${if (mc.resetprop_available) "found" else "missing"} · ${mc.hwui_reason.ifBlank { "global launch-time override" }}"
                    )
                    CapabilityReadOnlyRow(
                        name = "GameManager downscale",
                        status = if (mc.gamemanager_downscale_available) "Live" else "Unsupported",
                        detail = mc.gamemanager_reason.ifBlank { "Probe pending" }
                    )
                }
                HorizontalDivider(color = c.hairline.copy(alpha = 0.6f))
                // Explicitly read-only locked entries removed from Tune
                CapabilityReadOnlyRow(
                    name = "Screen Color Boost",
                    status = "Locked",
                    detail = mc?.saturation_reason?.ifBlank { null }
                        ?: "Disabled until ROM color restoration is verified safe.",
                    modifier = Modifier.testTag("cap_screen_color_boost")
                )
                CapabilityReadOnlyRow(
                    name = "Bypass Charging Guard",
                    status = "Locked",
                    detail = mc?.charge_guard_status?.ifBlank { null }
                        ?: "Waiting for real-device charging safety tests.",
                    modifier = Modifier.testTag("cap_bypass_charging_guard")
                )
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        // 3. Technical Diagnostics (collapsible; owns Journal & ExternalOverride counts)
        item(key = "technical_diagnostics") {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .defaultMinSize(minHeight = 52.dp)
                    .clickable { diagnosticsExpanded = !diagnosticsExpanded }
                    .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp)
                    .testTag("technical_diagnostics_toggle"),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        text = "Technical Diagnostics",
                        fontSize = 13.sp,
                        fontWeight = FontWeight.SemiBold,
                        color = c.textPrimary
                    )
                    val js = snap?.journal_summary
                    val summaryLine = if (js != null) {
                        "Journal ${js.total_entries} · ExternalOverride ${js.external_override_count}"
                    } else {
                        "Journal, ownership, observer, and daemon counters"
                    }
                    Text(summaryLine, fontSize = 11.sp, color = c.textMuted)
                }
                Text(
                    text = if (diagnosticsExpanded) "Hide" else "Show",
                    fontSize = 12.sp,
                    color = c.accentText
                )
            }

            AnimatedVisibility(
                visible = diagnosticsExpanded,
                enter = expandVertically(tween(GarnetPrimitives.MotionFastMs)),
                exit = shrinkVertically(tween(GarnetPrimitives.MotionFastMs))
            ) {
                val js = snap?.journal_summary
                val mc = snap?.macro_caps
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(c.surfaceBand)
                        .padding(horizontal = GarnetSpacing.lg, vertical = 12.dp)
                        .testTag("technical_diagnostics_content"),
                    verticalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    if (js != null) {
                        Text(
                            text = "Journal: ${js.total_entries} total · ${js.owned_count} Owned · ${js.recovering_count} Recovering · ${js.external_override_count} ExternalOverride · ${js.restored_count} Restored",
                            fontSize = 11.sp,
                            fontFamily = FontFamily.Monospace,
                            color = if (js.error_safe_mode || js.external_override_count > 0) c.statusWarnText else c.textSecondary
                        )
                        if (js.error_safe_mode) {
                            Text(
                                text = "ErrorSafeMode: ${js.error_safe_reason ?: "automatic restore needs attention"}",
                                fontSize = 11.sp,
                                color = c.accentText
                            )
                        }
                        if (js.boot_id.isNotBlank()) {
                            Text("Boot ID: ${js.boot_id}", fontSize = 11.sp, fontFamily = FontFamily.Monospace, color = c.textMuted)
                        }
                    }
                    if (snap != null) {
                        Text(
                            text = "Ownership mode: ${snap.ownership_mode.name}",
                            fontSize = 11.sp,
                            fontFamily = FontFamily.Monospace,
                            color = c.textSecondary
                        )
                        Text(
                            text = "Daemon: ${String.format(Locale.US, "%.1f MB", snap.daemon_rss_kb / 1024.0)} RSS · ${String.format(Locale.US, "%.1f%%", snap.daemon_cpu_pct)} CPU",
                            fontSize = 11.sp,
                            fontFamily = FontFamily.Monospace,
                            color = c.textSecondary
                        )
                        Text(
                            text = "Observer backend: ${snap.observer_backend.ifBlank { snap.frame.observer_backend }.ifBlank { "unknown" }}",
                            fontSize = 11.sp,
                            fontFamily = FontFamily.Monospace,
                            color = c.textSecondary
                        )
                        snap.ebpf_fallback_reason?.takeIf { it.isNotBlank() }?.let { reason ->
                            Text("eBPF fallback: $reason", fontSize = 11.sp, color = c.statusWarnText)
                        }
                        snap.last_error?.takeIf { it.isNotBlank() }?.let { err ->
                            Text("Last error: $err", fontSize = 11.sp, color = c.accentText)
                        }
                    }
                    if (mc != null && mc.active_macros.isNotEmpty()) {
                        Text(
                            text = "Active macros: ${mc.active_macros.joinToString(", ")}",
                            fontSize = 11.sp,
                            color = c.statusStableText
                        )
                    }
                    Spacer(modifier = Modifier.height(4.dp))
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
                            Text("Export report", fontSize = 12.sp)
                        }
                    }
                }
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        // 4. Recent Game Sessions (shared filter chip)
        item(key = "system_sessions_header") {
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
            item(key = "system_sessions_empty") {
                Text(
                    text = if (state.scorecards.isNotEmpty() && !showShortSessions) {
                        "Sessions under 60 seconds are hidden. Toggle Show short to view them."
                    } else {
                        "No recorded game sessions yet."
                    },
                    fontSize = 12.sp,
                    color = c.textMuted,
                    modifier = Modifier.padding(horizontal = GarnetSpacing.lg, vertical = 10.dp)
                )
                HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
            }
        } else {
            itemsIndexed(
                items = visibleSessions.take(15),
                key = { idx, card -> "sys_${sessionStableKey(card, idx)}" }
            ) { idx, card ->
                val label = state.appLabels[card.pkg]
                    ?: state.games.find { it.pkg == card.pkg }?.display_name
                    ?: card.pkg
                SessionScorecardRow(
                    card = card,
                    displayName = label,
                    showDivider = idx < visibleSessions.take(15).lastIndex
                )
            }
            item(key = "system_sessions_div") {
                HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
            }
        }

        // 5. Bounded Logs
        item(key = "logs_header") {
            val shownLogs = state.logs.asReversed().take(MAX_VISIBLE_LOGS)
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .defaultMinSize(minHeight = 52.dp)
                    .clickable { showLogs = !showLogs }
                    .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp)
                    .testTag("logs_toggle"),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = "Engine logs (latest ${shownLogs.size} of ${state.logs.size})",
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = c.textPrimary
                )
                Text(
                    text = if (showLogs) "Hide" else "Show",
                    fontSize = 12.sp,
                    color = c.accentText
                )
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        if (showLogs) {
            val boundedLogs = state.logs.asReversed().take(MAX_VISIBLE_LOGS)
            itemsIndexed(
                items = boundedLogs,
                key = { idx, line -> "log_${idx}_${line.hashCode()}" }
            ) { _, line ->
                Text(
                    text = line,
                    fontSize = 11.sp,
                    lineHeight = 16.sp,
                    fontFamily = FontFamily.Monospace,
                    color = when {
                        line.contains("[ERROR]") -> c.accentText
                        line.contains("[WARN]") -> c.statusWarnText
                        else -> c.textSecondary
                    },
                    modifier = Modifier.padding(horizontal = GarnetSpacing.lg, vertical = 4.dp)
                )
            }
        }

        item(key = "system_bottom_spacer") { Spacer(modifier = Modifier.height(16.dp)) }
    }
}

@Composable
private fun CapabilityReadOnlyRow(
    name: String,
    status: String,
    detail: String,
    modifier: Modifier = Modifier
) {
    val c = GarnetTheme.colors
    val (fg, bg) = when (status) {
        "Live" -> c.statusStableText to c.statusStableBg
        "Locked" -> c.statusWarnText to c.statusWarnBg
        else -> c.textMuted to c.surfaceControl
    }
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(vertical = 2.dp),
        horizontalArrangement = Arrangement.SpaceBetween,
        verticalAlignment = Alignment.Top
    ) {
        Column(modifier = Modifier.weight(1f).padding(end = 8.dp)) {
            Text(name, fontSize = 12.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
            Text(detail, fontSize = 11.sp, color = c.textMuted)
        }
        StatusBadge(status, fg, bg)
    }
}
