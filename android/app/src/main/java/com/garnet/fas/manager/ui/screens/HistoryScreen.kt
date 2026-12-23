package com.garnet.fas.manager.ui.screens

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.garnet.fas.manager.data.SessionRecordingMode
import com.garnet.fas.manager.data.SessionSummary
import com.garnet.fas.manager.export.SessionCsvParser
import com.garnet.fas.manager.ui.components.SectionHeader
import com.garnet.fas.manager.ui.components.StatusBadge
import com.garnet.fas.manager.ui.theme.GarnetRadii
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetStroke
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.FasUiState
import com.garnet.fas.manager.viewmodel.MetricFormatter
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

@Composable
fun HistoryScreen(
    state: FasUiState,
    onRefreshHistory: (Boolean) -> Unit,
    onStartManual: (String) -> Unit,
    onStopManual: (String?) -> Unit,
    onSetRecordingMode: (Boolean, SessionRecordingMode) -> Unit,
    onOpenDetail: (SessionSummary) -> Unit,
    onExportSessions: (List<SessionSummary>, Boolean) -> Unit,
    onExportAll: (Boolean) -> Unit,
    onExportLogs: (Boolean) -> Unit,
    onCancelExport: () -> Unit
) {
    val c = GarnetTheme.colors
    val active = state.activeSession
    val storage = state.storageStatus
    var selectedIds by remember { mutableStateOf(setOf<String>()) }
    var showStartDialog by remember { mutableStateOf(false) }
    var showAutoDisclosure by remember { mutableStateOf(false) }
    var showGlobalLogDisclosure by remember { mutableStateOf(false) }

    val configuredGame = state.games.firstOrNull { it.enabled }?.pkg
        ?: state.snapshot?.active_game?.pkg
        ?: "com.mobile.legends"

    LaunchedEffect(Unit) {
        onRefreshHistory(true)
    }

    val isRecording = active.isRecording
    val selectedList = state.historySessions.filter { it.session_id in selectedIds }

    LazyColumn(
        modifier = Modifier
            .fillMaxSize()
            .background(c.canvas)
            .testTag("history_screen")
    ) {
        // 1. Active Recording Control
        item {
            SectionHeader(title = "Match Recording", meta = active.displayStateLabel.uppercase(Locale.US))
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(c.surfaceBand)
                    .padding(GarnetSpacing.lg),
                verticalArrangement = Arrangement.spacedBy(GarnetSpacing.sm)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.SpaceBetween,
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    val (badgeText, fg, bg) = when {
                        active.isPaused -> Triple(active.displayStateLabel, c.statusWarnText, c.statusWarnBg)
                        isRecording -> Triple(active.displayStateLabel, c.accentText, c.accentMuted)
                        active.state == "candidate" -> Triple("Waiting for activity", c.statusWarnText, c.statusWarnBg)
                        else -> Triple(active.displayStateLabel, c.textSecondary, c.surfaceControl)
                    }
                    StatusBadge(text = badgeText, fg = fg, bg = bg, modifier = Modifier.testTag("history_recording_badge"))
                    Text(
                        text = if (isRecording) {
                            "${active.samples} samples · ${active.active_duration_s.toInt()}s active"
                        } else {
                            active.last_discard_reason ?: "Ready to record"
                        },
                        fontSize = 11.sp,
                        color = c.textMuted,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }

                if (isRecording) {
                    Text(
                        text = "${active.display_name ?: active.pkg ?: "Game"} · dropped ${active.dropped_rows} · inactive ${active.inactive_duration_s.toInt()}s",
                        fontSize = 12.sp,
                        color = c.textSecondary
                    )
                }

                active.last_recording_error?.let { err ->
                    Text(text = "Recording error: $err", fontSize = 11.sp, color = c.accentText)
                }

                Row(horizontalArrangement = Arrangement.spacedBy(GarnetSpacing.sm)) {
                    if (isRecording) {
                        Button(
                            onClick = { onStopManual(active.session_id) },
                            colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary),
                            modifier = Modifier.weight(1f).testTag("btn_stop_recording")
                        ) {
                            Text("Stop Match Recording", fontSize = 12.sp)
                        }
                    } else {
                        Button(
                            onClick = { showStartDialog = true },
                            enabled = storage?.recording_allowed != false,
                            colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary),
                            modifier = Modifier.weight(1f).testTag("btn_start_recording")
                        ) {
                            Text("Start Match Recording", fontSize = 12.sp)
                        }
                    }
                    OutlinedButton(onClick = { onRefreshHistory(true) }) {
                        Text("Refresh", fontSize = 12.sp)
                    }
                }
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        // 2. Recording Mode Selector
        item {
            SectionHeader(title = "Recording Mode", meta = "Safety-neutral")
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(c.surfaceBand)
                    .padding(GarnetSpacing.lg),
                verticalArrangement = Arrangement.spacedBy(GarnetSpacing.sm)
            ) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(6.dp)
                ) {
                    ModeChip(
                        label = "Off",
                        selected = !active.record_sessions || active.recording_mode == SessionRecordingMode.DISABLED,
                        modifier = Modifier.weight(1f),
                        onClick = { onSetRecordingMode(false, SessionRecordingMode.DISABLED) }
                    )
                    ModeChip(
                        label = "Manual",
                        selected = active.record_sessions && active.recording_mode == SessionRecordingMode.MANUAL_MATCH,
                        modifier = Modifier.weight(1f),
                        onClick = { onSetRecordingMode(true, SessionRecordingMode.MANUAL_MATCH) }
                    )
                    ModeChip(
                        label = "Auto (Opt-in)",
                        selected = active.record_sessions && active.recording_mode == SessionRecordingMode.AUTO_ACTIVE_GAME_USE,
                        modifier = Modifier.weight(1f),
                        onClick = { showAutoDisclosure = true }
                    )
                }
                Text(
                    text = "Manual mode records only when you press Start Match Recording. Recording mode never enables performance actuation or alters Monitor Only.",
                    fontSize = 11.sp,
                    color = c.textMuted
                )
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        // 3. Storage Banner
        if (storage != null) {
            item {
                val usedMb = storage.total_session_bytes / (1024.0 * 1024.0)
                val maxMb = storage.max_storage_bytes / (1024.0 * 1024.0)
                val freeMb = storage.free_bytes?.let { it / (1024.0 * 1024.0) }
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .background(if (storage.recording_allowed) c.surfaceControl else c.statusWarnBg)
                        .padding(horizontal = GarnetSpacing.lg, vertical = GarnetSpacing.sm),
                    verticalArrangement = Arrangement.spacedBy(2.dp)
                ) {
                    Text(
                        text = String.format(
                            Locale.US,
                            "%d sessions · %.1f / %.0f MiB used%s",
                            storage.session_count,
                            usedMb,
                            maxMb,
                            freeMb?.let { String.format(Locale.US, " · %.0f MiB free", it) } ?: ""
                        ),
                        fontSize = 11.sp,
                        fontWeight = FontWeight.Medium,
                        color = if (storage.recording_allowed) c.textSecondary else c.statusWarnText
                    )
                    storage.warning?.let {
                        Text(text = it, fontSize = 11.sp, color = c.statusWarnText)
                    }
                }
                HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
            }
        }

        // 4. Export Bar
        item {
            SectionHeader(
                title = "Recorded Sessions",
                meta = "${state.historySessions.size}/${state.totalHistorySessions}"
            )
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(c.surfaceBand)
                    .padding(horizontal = GarnetSpacing.lg, vertical = GarnetSpacing.sm),
                verticalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                if (state.exportProgress != null) {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        CircularProgressIndicator(modifier = Modifier.width(16.dp).height(16.dp), strokeWidth = 2.dp)
                        Text(state.exportProgress, fontSize = 12.sp, color = c.textPrimary, modifier = Modifier.weight(1f))
                        TextButton(onClick = onCancelExport) { Text("Cancel", fontSize = 11.sp) }
                    }
                } else {
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        OutlinedButton(
                            onClick = { onExportSessions(selectedList, true) },
                            enabled = selectedList.isNotEmpty(),
                            modifier = Modifier.weight(1f)
                        ) {
                            Text("Share (${selectedList.size})", fontSize = 11.sp, maxLines = 1)
                        }
                        OutlinedButton(
                            onClick = { onExportAll(false) },
                            enabled = state.totalHistorySessions > 0,
                            modifier = Modifier.weight(1f)
                        ) {
                            Text("Save All", fontSize = 11.sp, maxLines = 1)
                        }
                        OutlinedButton(
                            onClick = { showGlobalLogDisclosure = true },
                            modifier = Modifier.weight(1f)
                        ) {
                            Text("Share Log", fontSize = 11.sp, maxLines = 1)
                        }
                    }
                }
            }
            HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
        }

        // 5. Session Cards or Empty State
        if (state.historySessions.isEmpty() && !state.historyLoading) {
            item {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .padding(GarnetSpacing.xl),
                    contentAlignment = Alignment.Center
                ) {
                    Text(
                        text = "No recorded sessions yet. Tap Start Match Recording when you begin a match.",
                        fontSize = 13.sp,
                        color = c.textMuted
                    )
                }
            }
        } else {
            items(state.historySessions, key = { it.session_id }) { session ->
                SessionHistoryCard(
                    session = session,
                    formatSchema = state.sessionFormats[session.session_id],
                    selected = session.session_id in selectedIds,
                    onToggleSelect = {
                        selectedIds = if (session.session_id in selectedIds) {
                            selectedIds - session.session_id
                        } else {
                            selectedIds + session.session_id
                        }
                    },
                    onOpen = { onOpenDetail(session) }
                )
                HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
            }
        }

        if (state.historyLoading) {
            item {
                Box(
                    modifier = Modifier.fillMaxWidth().padding(GarnetSpacing.lg),
                    contentAlignment = Alignment.Center
                ) {
                    CircularProgressIndicator(strokeWidth = 2.dp)
                }
            }
        } else if (state.historySessions.size < state.totalHistorySessions) {
            item {
                Box(
                    modifier = Modifier.fillMaxWidth().padding(GarnetSpacing.lg),
                    contentAlignment = Alignment.Center
                ) {
                    OutlinedButton(
                        onClick = { onRefreshHistory(false) },
                        modifier = Modifier.testTag("btn_load_more_sessions")
                    ) {
                        Text("Load More (${state.totalHistorySessions - state.historySessions.size} remaining)")
                    }
                }
            }
        }
    }

    if (showStartDialog) {
        AlertDialog(
            onDismissRequest = { showStartDialog = false },
            title = { Text("Start Match Recording") },
            text = {
                Text(
                    "Target: $configuredGame\n\nManual recording starts only because you asked for it and is labeled \"User-Declared Match\". Quiet touch periods inside a match will NOT pause or discard this recording. Locking the screen or leaving the game will pause it."
                )
            },
            confirmButton = {
                Button(onClick = {
                    showStartDialog = false
                    onStartManual(configuredGame)
                }) {
                    Text("Start Recording")
                }
            },
            dismissButton = {
                TextButton(onClick = { showStartDialog = false }) { Text("Cancel") }
            }
        )
    }

    if (showAutoDisclosure) {
        AlertDialog(
            onDismissRequest = { showAutoDisclosure = false },
            title = { Text("Enable Auto Active Game Use?") },
            text = {
                Text(
                    "Automatic mode uses Android wakefulness, screen lock, focused app, and user-activity updates (no touch injection or raw touch hooks).\n\nImportant: it cannot distinguish active menu browsing from live gameplay. Auto-recorded sessions are labeled \"Active Game Use (Auto-Qualified)\", never \"Confirmed Match\"."
                )
            },
            confirmButton = {
                Button(onClick = {
                    showAutoDisclosure = false
                    onSetRecordingMode(true, SessionRecordingMode.AUTO_ACTIVE_GAME_USE)
                }) {
                    Text("Enable Opt-in")
                }
            },
            dismissButton = {
                TextButton(onClick = { showAutoDisclosure = false }) { Text("Cancel") }
            }
        )
    }

    if (showGlobalLogDisclosure) {
        AlertDialog(
            onDismissRequest = { showGlobalLogDisclosure = false },
            title = { Text("Share Global Diagnostic Log?") },
            text = {
                Text(
                    "This exports the daemon-wide diagnostic log (garnet-fasd.log). It is NOT scoped to a single game session. Authentication tokens are redacted defensively."
                )
            },
            confirmButton = {
                Button(onClick = {
                    showGlobalLogDisclosure = false
                    onExportLogs(true)
                }) {
                    Text("Export Log")
                }
            },
            dismissButton = {
                TextButton(onClick = { showGlobalLogDisclosure = false }) { Text("Cancel") }
            }
        )
    }
}

@Composable
private fun ModeChip(
    label: String,
    selected: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    val c = GarnetTheme.colors
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(GarnetRadii.pill))
            .background(if (selected) c.accentMuted else c.surfaceControl)
            .border(
                width = 1.dp,
                color = if (selected) c.accentPrimary else c.hairline,
                shape = RoundedCornerShape(GarnetRadii.pill)
            )
            .clickable(onClick = onClick)
            .padding(vertical = 8.dp, horizontal = 6.dp),
        contentAlignment = Alignment.Center
    ) {
        Text(
            text = label,
            fontSize = 11.sp,
            fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
            color = if (selected) c.accentText else c.textSecondary,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
    }
}

@Composable
private fun SessionHistoryCard(
    session: SessionSummary,
    formatSchema: String?,
    selected: Boolean,
    onToggleSelect: () -> Unit,
    onOpen: () -> Unit
) {
    val c = GarnetTheme.colors
    val dateText = remember(session.started_ms) {
        if (session.started_ms > 0L) {
            SimpleDateFormat("MMM d, HH:mm", Locale.US).format(Date(session.started_ms))
        } else {
            "Unknown date"
        }
    }
    val formatLabel = remember(formatSchema) {
        SessionCsvParser.formatDisplayLabelFromSchema(formatSchema)
    }
    val idSuffix = remember(session.session_id) { session.shortIdSuffix() }
    val (badgeFg, badgeBg) = when {
        session.status == "recovered" || session.status == "interrupted" -> c.statusWarnText to c.statusWarnBg
        session.qualification_source == "manual_user_declared" -> c.statusStableText to c.statusStableBg
        session.qualification_source == "auto_active_game_use" -> c.statusStableText to c.statusStableBg
        else -> c.textSecondary to c.surfaceControl
    }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .background(c.surfaceBand)
            .clickable(onClick = onOpen)
            .padding(horizontal = GarnetSpacing.md, vertical = GarnetSpacing.sm)
            .testTag("session_card_${session.session_id}"),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Checkbox(checked = selected, onCheckedChange = { onToggleSelect() })
        Spacer(modifier = Modifier.width(4.dp))
        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = session.display_name.ifBlank { session.pkg },
                    fontSize = 13.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = c.textPrimary,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis,
                    modifier = Modifier.weight(1f)
                )
                Spacer(modifier = Modifier.width(6.dp))
                Text(text = dateText, fontSize = 11.sp, color = c.textMuted, maxLines = 1)
            }
            StatusBadge(text = session.badgeLabel, fg = badgeFg, bg = badgeBg)
            Text(
                text = "ID: $idSuffix",
                fontSize = 11.sp,
                lineHeight = 13.sp,
                color = c.textMuted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.testTag("session_id_suffix_${session.session_id}")
            )
            Text(
                text = "Format: $formatLabel",
                fontSize = 11.sp,
                lineHeight = 13.sp,
                color = c.textMuted,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.testTag("session_format_${session.session_id}")
            )
            Text(
                text = String.format(
                    Locale.US,
                    "%s · %d samples · Avg %.1f FPS · 1%% %.1f · P99 %.1f ms",
                    MetricFormatter.formatDuration(session.durationSeconds),
                    session.samples,
                    session.avg_fps,
                    session.low_1pct_fps,
                    session.p99_frame_time_ms
                ),
                fontSize = 11.sp,
                color = c.textSecondary,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}
