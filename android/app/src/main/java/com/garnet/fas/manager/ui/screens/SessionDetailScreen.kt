package com.garnet.fas.manager.ui.screens

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.Button
import androidx.compose.material3.ButtonDefaults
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
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.garnet.fas.manager.data.SessionSummary
import com.garnet.fas.manager.export.ParsedSessionCsv
import com.garnet.fas.manager.export.SessionCsvParser
import com.garnet.fas.manager.ui.components.SectionHeader
import com.garnet.fas.manager.ui.components.StatusBadge
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetStroke
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.MetricFormatter
import kotlinx.coroutines.delay
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

@Composable
fun SessionDetailScreen(
    session: SessionSummary,
    parsedCsv: ParsedSessionCsv?,
    isLoading: Boolean,
    errorText: String?,
    onBack: () -> Unit,
    onShare: (SessionSummary) -> Unit,
    onSave: (SessionSummary) -> Unit,
    formatHint: String? = null
) {
    val c = GarnetTheme.colors
    val rows = parsedCsv?.rows.orEmpty()
    val clipboard = LocalClipboardManager.current
    var idCopied by remember(session.session_id) { mutableStateOf(false) }
    val dateTimeText = remember(session.started_ms) {
        if (session.started_ms > 0L) {
            SimpleDateFormat("MMM d, yyyy · HH:mm:ss", Locale.US).format(Date(session.started_ms))
        } else {
            "Unknown date"
        }
    }
    val formatLabel = remember(parsedCsv, formatHint) {
        SessionCsvParser.formatDisplayLabel(parsedCsv, formatHint)
    }

    LaunchedEffect(idCopied) {
        if (idCopied) {
            delay(2_000L)
            idCopied = false
        }
    }

    Column(
        modifier = Modifier
            .fillMaxSize()
            .background(c.canvas)
            .testTag("session_detail_screen")
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .background(c.surfaceBand)
                .padding(horizontal = GarnetSpacing.sm, vertical = GarnetSpacing.xs),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            TextButton(onClick = onBack, modifier = Modifier.testTag("btn_detail_back")) {
                Text("← Back", color = c.textPrimary)
            }
            Row(horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                OutlinedButton(onClick = { onSave(session) }) { Text("Save ZIP", fontSize = 11.sp) }
                Button(
                    onClick = { onShare(session) },
                    colors = ButtonDefaults.buttonColors(containerColor = c.accentPrimary)
                ) {
                    Text("Share ZIP", fontSize = 11.sp)
                }
            }
        }
        HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)

        LazyColumn(modifier = Modifier.fillMaxSize()) {
            // Identification Header
            item {
                SectionHeader(title = "Identification", meta = session.shortIdSuffix())
                DetailBand {
                    StatusBadge(
                        text = session.badgeLabel,
                        fg = if (session.isLegacy) c.textSecondary else c.statusStableText,
                        bg = if (session.isLegacy) c.surfaceControl else c.statusStableBg
                    )
                    if (session.isLegacy) {
                        Text(
                            text = "Legacy foreground-triggered session. Gameplay activity was not verified when recorded.",
                            fontSize = 11.sp,
                            color = c.statusWarnText
                        )
                    }
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        Column(modifier = Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                            Text(
                                text = "Session ID",
                                fontSize = 11.sp,
                                color = c.textMuted
                            )
                            Text(
                                text = session.session_id,
                                fontSize = 11.sp,
                                fontFamily = FontFamily.Monospace,
                                fontWeight = FontWeight.Medium,
                                color = c.textPrimary,
                                modifier = Modifier.testTag("detail_full_session_id")
                            )
                        }
                        OutlinedButton(
                            onClick = {
                                clipboard.setText(AnnotatedString(session.session_id))
                                idCopied = true
                            },
                            modifier = Modifier.testTag("btn_copy_session_id")
                        ) {
                            Text(
                                text = if (idCopied) "Copied" else "Copy Session ID",
                                fontSize = 11.sp,
                                maxLines = 1,
                                overflow = TextOverflow.Ellipsis
                            )
                        }
                    }
                    if (idCopied) {
                        Text(
                            text = "Session ID copied to clipboard",
                            fontSize = 11.sp,
                            color = c.statusStableText,
                            modifier = Modifier.testTag("copy_id_confirmation")
                        )
                    }
                    KvRow("App", "${session.display_name.ifBlank { session.pkg }} (${session.pkg})")
                    KvRow("Date & Time", dateTimeText)
                    KvRow("Format", formatLabel)
                    KvRow("Recording Source", session.recordingModeLabel)
                    KvRow("Duration (Wall)", MetricFormatter.formatDuration(session.durationSeconds))
                }
            }

            // Section 1: Overview
            item {
                SectionHeader(title = "1. Overview", meta = session.statusLabel)
                DetailBand {
                    KvRow("Status / Reason", "${session.statusLabel} / ${session.completion_reason.ifBlank { "Unavailable" }}")
                    KvRow("Qualification", session.qualification_source.ifBlank { "Unavailable" })
                    KvRow("Active / Inactive", String.format(Locale.US, "%.0fs / %.0fs", session.active_duration_s, session.inactive_duration_s))
                    KvRow("Unobserved / Dropped", String.format(Locale.US, "%.0fs / %d rows", session.unobserved_duration_s, session.dropped_rows))
                    KvRow("Versions", "eng=${session.engine_version.ifBlank { "—" }} · cfg=${if (session.config_schema_version > 0) session.config_schema_version else "—"}")
                }
            }

            if (isLoading) {
                item {
                    Box(modifier = Modifier.fillMaxWidth().padding(GarnetSpacing.xl), contentAlignment = Alignment.Center) {
                        CircularProgressIndicator(strokeWidth = 2.dp)
                    }
                }
            }
            if (errorText != null) {
                item {
                    Text(
                        text = "CSV unavailable: $errorText",
                        fontSize = 12.sp,
                        color = c.accentText,
                        modifier = Modifier.padding(GarnetSpacing.lg)
                    )
                }
            }

            // Section 2: Frame Pacing
            item {
                SectionHeader(title = "2. Frame Pacing", meta = "${session.samples} samples")
                DetailBand {
                    KvRow("Avg FPS", String.format(Locale.US, "%.1f", session.avg_fps))
                    KvRow("1% Low FPS", String.format(Locale.US, "%.1f", session.low_1pct_fps))
                    KvRow("P95 / P99", String.format(Locale.US, "%.2f / %.2f ms", session.p95_frame_time_ms, session.p99_frame_time_ms))
                    if (rows.isNotEmpty()) {
                        GapAwareTimeline(
                            label = "FPS Timeline (breaks on >3.5s gaps)",
                            values = rows.map { it.avgFps },
                            timestamps = rows.map { it.timestampMs },
                            lineColor = c.statusStable
                        )
                    } else {
                        Text("Insufficient timeline data", fontSize = 11.sp, color = c.textMuted)
                    }
                }
            }

            // Section 3: CPU
            item {
                val littleAvg = rows.mapNotNull { it.cpuLittlePct }.takeIf { it.isNotEmpty() }?.average()
                val bigAvg = rows.mapNotNull { it.cpuBigPct }.takeIf { it.isNotEmpty() }?.average()
                val waitAvg = rows.mapNotNull { it.schedstatWaitRatio }.takeIf { it.isNotEmpty() }?.average()
                SectionHeader(title = "3. CPU & Pressure")
                DetailBand {
                    KvRow("LITTLE / BIG Avg", "${fmtPct(littleAvg)} / ${fmtPct(bigAvg)}")
                    KvRow("Schedstat Wait Ratio", waitAvg?.let { String.format(Locale.US, "%.3f", it) } ?: "Unavailable")
                    KvRow("Pressure Populated", if (parsedCsv != null && parsedCsv.columns.contains("pressure_evidence_populated")) "${parsedCsv.pressurePopulatedSamples}/${rows.size} rows" else "Unavailable")
                }
            }

            // Section 4: GPU
            item {
                val gpuUtil = rows.mapNotNull { it.gpuUtilPct }.takeIf { it.isNotEmpty() }?.average()
                val gpuMhz = rows.mapNotNull { it.gpuFreqMhz }.takeIf { it.isNotEmpty() }?.maxOrNull()
                val pwrMax = rows.mapNotNull { it.gpuThermalPwrlevel }.takeIf { it.isNotEmpty() }?.maxOrNull()
                SectionHeader(title = "4. GPU")
                DetailBand {
                    KvRow("Avg Utilization", fmtPct(gpuUtil))
                    KvRow("Peak Freq", gpuMhz?.let { String.format(Locale.US, "%.0f MHz", it) } ?: "Unavailable")
                    KvRow("Max Thermal PwrLevel", pwrMax?.toString() ?: "Unavailable")
                }
            }

            // Section 5: Thermals
            item {
                val skinMax = rows.mapNotNull { it.skinC }.takeIf { it.isNotEmpty() }?.maxOrNull()
                val battMax = rows.mapNotNull { it.batteryC }.takeIf { it.isNotEmpty() }?.maxOrNull()
                SectionHeader(title = "5. Thermals")
                DetailBand {
                    KvRow("Peak CPU / GPU", String.format(Locale.US, "%.1f °C / %.1f °C", session.max_cpu_c, session.max_gpu_c))
                    KvRow("Peak Skin / Battery", "${fmtC(skinMax)} / ${fmtC(battMax)}")
                    KvRow("Emergency Brake Rows", if (parsedCsv != null && parsedCsv.columns.contains("emergency_brake_active")) "${parsedCsv.emergencyBrakeSamples}" else "Unavailable")
                    if (rows.any { it.cpuTempC != null }) {
                        GapAwareTimeline(
                            label = "CPU Temp (°C)",
                            values = rows.map { it.cpuTempC },
                            timestamps = rows.map { it.timestampMs },
                            lineColor = c.statusWarn
                        )
                    }
                }
            }

            // Section 6: Battery & Power
            item {
                val avgW = rows.mapNotNull { it.batteryWatts }.takeIf { it.isNotEmpty() }?.average()
                val minLv = rows.mapNotNull { it.batteryLevelPct }.takeIf { it.isNotEmpty() }?.minOrNull()
                val maxLv = rows.mapNotNull { it.batteryLevelPct }.takeIf { it.isNotEmpty() }?.maxOrNull()
                val dirLast = rows.lastOrNull { it.batteryPowerDir != null }?.batteryPowerDir
                SectionHeader(title = "6. Battery & Power")
                DetailBand {
                    KvRow("Avg Power", avgW?.let { String.format(Locale.US, "%.2f W", it) } ?: "Unavailable")
                    KvRow("Power Direction", dirLast ?: "Unavailable")
                    KvRow("Battery Level Range", if (minLv != null && maxLv != null) "$maxLv% → $minLv%" else "Unavailable")
                }
            }

            // Section 7: Controller & Safety
            item {
                val maxUclamp = rows.mapNotNull { it.appliedUclampMin }.takeIf { it.isNotEmpty() }?.maxOrNull()
                val lastSup = rows.lastOrNull { it.supervisorState != null }?.supervisorState
                SectionHeader(title = "7. Controller & Safety")
                DetailBand {
                    KvRow("Effective Mode", session.effective_mode.ifBlank { session.mode })
                    KvRow("Activation Tier", session.activation_tier.ifBlank { "Unavailable" })
                    KvRow("Supervisor State", lastSup ?: "Unavailable")
                    KvRow("Max Applied uclamp.min", maxUclamp?.toString() ?: "Unavailable")
                }
            }

            // Section 8: GameManager
            item {
                SectionHeader(title = "8. GameManager & Profile")
                DetailBand {
                    KvRow("Package", session.pkg)
                    KvRow("Profile", session.profile)
                    KvRow("Observer Backend", session.observer_backend.ifBlank { "Unavailable" })
                }
            }

            // Section 9: Events & Diagnostics
            item {
                val cooling = rows.mapNotNull { it.coolingReasons }.filter { it.isNotBlank() && it != "none" }.distinct()
                val blockers = rows.mapNotNull { it.thermalRecoveryBlockers }.filter { it.isNotBlank() && it != "none" }.distinct()
                SectionHeader(title = "9. Events & Diagnostics")
                DetailBand {
                    KvRow("Dropped eBPF Events", if (parsedCsv != null && parsedCsv.columns.contains("dropped_events_delta")) "${parsedCsv.droppedEventTotal}" else "Unavailable")
                    KvRow("Batch Incomplete Rows", if (parsedCsv != null && parsedCsv.columns.contains("batch_incomplete")) "${parsedCsv.batchIncompleteSamples}" else "Unavailable")
                    KvRow("Cooling Reasons", cooling.takeIf { it.isNotEmpty() }?.joinToString(", ") ?: "None recorded")
                    KvRow("Recovery Blockers", blockers.takeIf { it.isNotEmpty() }?.joinToString(", ") ?: "None recorded")
                }
            }

            // Section 10: Data Quality & Gaps
            item {
                SectionHeader(title = "10. Data Quality & Gaps")
                DetailBand {
                    KvRow("CSV Schema", parsedCsv?.schema ?: "Unavailable")
                    KvRow("Columns / Rows", parsedCsv?.let { "${it.columns.size} cols / ${it.rows.size} rows" } ?: "Unavailable")
                    KvRow("Malformed Rows", parsedCsv?.malformedRows?.toString() ?: "Unavailable")
                    KvRow("Timeline Gaps (>3.5s)", parsedCsv?.gapsCount?.toString() ?: "Unavailable")
                }
                Spacer(modifier = Modifier.height(24.dp))
            }
        }
    }
}

@Composable
private fun DetailBand(content: @Composable () -> Unit) {
    val c = GarnetTheme.colors
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(c.surfaceBand)
            .padding(GarnetSpacing.lg),
        verticalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        content()
    }
    HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
}

@Composable
private fun KvRow(label: String, value: String) {
    val c = GarnetTheme.colors
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.SpaceBetween
    ) {
        Text(text = label, fontSize = 12.sp, color = c.textMuted, modifier = Modifier.weight(0.45f))
        Text(
            text = value,
            fontSize = 12.sp,
            fontWeight = FontWeight.Medium,
            color = c.textPrimary,
            modifier = Modifier.weight(0.55f)
        )
    }
}

@Composable
private fun GapAwareTimeline(
    label: String,
    values: List<Double?>,
    timestamps: List<Long?>,
    lineColor: Color
) {
    val c = GarnetTheme.colors
    val nonNull = values.filterNotNull()
    if (nonNull.size < 2) {
        Text("$label: Insufficient data", fontSize = 11.sp, color = c.textMuted)
        return
    }
    val minV = nonNull.minOrNull() ?: 0.0
    val maxV = (nonNull.maxOrNull() ?: 1.0).coerceAtLeast(minV + 1.0)
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        Text(label, fontSize = 11.sp, color = c.textMuted)
        Canvas(
            modifier = Modifier
                .fillMaxWidth()
                .height(84.dp)
                .background(c.surfaceControl)
                .padding(6.dp)
        ) {
            val n = values.size.coerceAtLeast(2)
            for (i in 1 until values.size) {
                val prev = values[i - 1]
                val cur = values[i]
                val tPrev = timestamps.getOrNull(i - 1)
                val tCur = timestamps.getOrNull(i)
                // Break line on missing sample or gap > 3.5 s — never interpolate across gaps!
                val hasGap = tPrev != null && tCur != null && (tCur - tPrev) > 3_500L
                if (prev != null && cur != null && !hasGap) {
                    val x1 = (i - 1).toFloat() / (n - 1).toFloat() * size.width
                    val x2 = i.toFloat() / (n - 1).toFloat() * size.width
                    val y1 = size.height - (((prev - minV) / (maxV - minV)).toFloat() * size.height)
                    val y2 = size.height - (((cur - minV) / (maxV - minV)).toFloat() * size.height)
                    drawLine(lineColor, Offset(x1, y1), Offset(x2, y2), strokeWidth = 3f)
                }
            }
        }
    }
}

private fun fmtPct(v: Double?): String = v?.let { String.format(Locale.US, "%.1f%%", it) } ?: "Unavailable"
private fun fmtC(v: Double?): String = v?.let { String.format(Locale.US, "%.1f °C", it) } ?: "Unavailable"
