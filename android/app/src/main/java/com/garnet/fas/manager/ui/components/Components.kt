package com.garnet.fas.manager.ui.components

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.defaultMinSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.FilterChip
import androidx.compose.material3.FilterChipDefaults
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.garnet.fas.manager.data.SessionScorecard
import com.garnet.fas.manager.ui.theme.GarnetPrimitives
import com.garnet.fas.manager.ui.theme.GarnetRadii
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetStroke
import com.garnet.fas.manager.ui.theme.GarnetTheme
import com.garnet.fas.manager.viewmodel.MetricFormatter
import com.garnet.fas.manager.viewmodel.SessionHistoryFilter
import java.util.Locale

@Composable
fun SectionHeader(
    title: String,
    meta: String? = null,
    modifier: Modifier = Modifier,
    trailing: (@Composable () -> Unit)? = null
) {
    val c = GarnetTheme.colors
    Column(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = GarnetSpacing.lg, vertical = GarnetSpacing.sm),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = title,
                fontSize = 13.sp,
                fontWeight = FontWeight.SemiBold,
                color = c.textPrimary,
                modifier = Modifier
                    .weight(1f)
                    .semantics { heading() }
            )
            if (trailing != null) {
                trailing()
            } else if (meta != null) {
                Text(
                    text = meta,
                    fontSize = 11.sp,
                    color = c.textMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
        HorizontalDivider(color = c.hairline, thickness = GarnetStroke.hairline)
    }
}

@Composable
fun StatusBadge(
    text: String,
    fg: Color,
    bg: Color,
    modifier: Modifier = Modifier
) {
    val animBg by animateColorAsState(bg, animationSpec = tween(GarnetPrimitives.MotionFastMs), label = "badge_bg")
    val animFg by animateColorAsState(fg, animationSpec = tween(GarnetPrimitives.MotionFastMs), label = "badge_fg")
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(GarnetRadii.pill))
            .background(animBg)
            .padding(horizontal = 8.dp, vertical = 4.dp)
            .semantics { contentDescription = text }
    ) {
        AnimatedContent(
            targetState = text,
            transitionSpec = {
                fadeIn(tween(GarnetPrimitives.MotionFastMs)) togetherWith
                    fadeOut(tween(GarnetPrimitives.MotionFastMs))
            },
            label = "badge_text"
        ) { target ->
            Text(
                text = target,
                fontSize = 11.sp,
                fontWeight = FontWeight.Medium,
                color = animFg,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

@Composable
fun TabularMetric(
    label: String,
    value: String,
    unit: String = "",
    valueColor: Color = GarnetTheme.colors.textPrimary,
    modifier: Modifier = Modifier
) {
    val c = GarnetTheme.colors
    Column(modifier = modifier.semantics(mergeDescendants = true) {}) {
        Text(
            text = label,
            fontSize = 11.sp,
            color = c.textMuted,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
        Row(verticalAlignment = Alignment.Bottom) {
            Text(
                text = value,
                style = TextStyle(
                    fontSize = 19.sp,
                    fontWeight = FontWeight.SemiBold,
                    color = valueColor,
                    fontFeatureSettings = "tnum"
                ),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            if (unit.isNotEmpty() && value != "--") {
                Text(
                    text = " $unit",
                    fontSize = 11.sp,
                    color = c.textSecondary,
                    maxLines = 1,
                    modifier = Modifier.padding(bottom = 2.dp)
                )
            }
        }
    }
}

@Composable
fun <T> SegmentedStrip(
    options: List<Pair<T, String>>,
    selected: T,
    enabled: Boolean = true,
    onSelect: (T) -> Unit,
    modifier: Modifier = Modifier
) {
    val c = GarnetTheme.colors
    val count = options.size.coerceAtLeast(1)
    val selectedIdx = options.indexOfFirst { it.first == selected }.coerceAtLeast(0)
    BoxWithConstraints(
        modifier = modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(GarnetRadii.control))
            .background(c.surfaceControl)
            .border(GarnetStroke.hairline, c.hairline, RoundedCornerShape(GarnetRadii.control))
            .padding(3.dp)
    ) {
        val gap = 4.dp
        val itemWidth = ((maxWidth - gap * (count - 1)) / count).coerceAtLeast(1.dp)
        val indicatorOffset by animateDpAsState(
            targetValue = (itemWidth + gap) * selectedIdx,
            animationSpec = tween(GarnetPrimitives.MotionFastMs),
            label = "seg_indicator"
        )
        Box(
            modifier = Modifier
                .offset { IntOffset(indicatorOffset.roundToPx(), 0) }
                .width(itemWidth)
                .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                .clip(RoundedCornerShape(8.dp))
                .background(if (enabled) c.accentMuted else c.surfaceControl)
                .border(
                    GarnetStroke.hairline,
                    if (enabled) c.accentPrimary else c.hairline,
                    RoundedCornerShape(8.dp)
                )
        )
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(gap)
        ) {
            options.forEach { (item, label) ->
                val isSelected = item == selected
                val txtColor by animateColorAsState(
                    targetValue = when {
                        !enabled -> c.textMuted
                        isSelected -> c.textPrimary
                        else -> c.textSecondary
                    },
                    animationSpec = tween(GarnetPrimitives.MotionFastMs),
                    label = "seg_txt"
                )
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                        .clip(RoundedCornerShape(8.dp))
                        .clickable(enabled = enabled, role = Role.Tab) { onSelect(item) }
                        .semantics {
                            contentDescription = label
                            this.selected = isSelected
                        },
                    contentAlignment = Alignment.Center
                ) {
                    Text(
                        text = label,
                        fontSize = 12.sp,
                        fontWeight = if (isSelected) FontWeight.SemiBold else FontWeight.Medium,
                        color = txtColor,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
    }
}

@Composable
fun LinearUtilizationRow(
    label: String,
    detail: String,
    percent: Double,
    accent: Color,
    modifier: Modifier = Modifier
) {
    val c = GarnetTheme.colors
    val animPct by animateFloatAsState(
        targetValue = (percent / 100.0).toFloat().coerceIn(0f, 1f),
        animationSpec = tween(GarnetPrimitives.MotionFastMs),
        label = "util_bar"
    )
    Column(
        modifier = modifier
            .fillMaxWidth()
            .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Text(
                text = label,
                fontSize = 13.sp,
                fontWeight = FontWeight.Medium,
                color = c.textPrimary,
                modifier = Modifier.weight(1f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Spacer(modifier = Modifier.width(8.dp))
            Text(
                text = detail,
                style = TextStyle(fontSize = 12.sp, color = c.textSecondary, fontFeatureSettings = "tnum"),
                maxLines = 1
            )
        }
        Spacer(modifier = Modifier.height(6.dp))
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(4.dp)
                .clip(RoundedCornerShape(2.dp))
                .background(c.surfaceControl)
        ) {
            Box(
                modifier = Modifier
                    .fillMaxWidth(animPct)
                    .height(4.dp)
                    .clip(RoundedCornerShape(2.dp))
                    .background(accent)
            )
        }
    }
}

@Composable
fun FrameOscilloscope(
    frameTimesMs: List<Double>,
    targetFps: Int,
    sourceLabel: String,
    modifier: Modifier = Modifier
) {
    val c = GarnetTheme.colors
    val safeTarget = targetFps.coerceAtLeast(30)
    val budgetMs = 1000.0 / safeTarget
    val maxChartMs = (budgetMs * 2.5).coerceAtLeast(24.0)

    Column(
        modifier = modifier
            .fillMaxWidth()
            .background(c.surfaceBand)
            .padding(horizontal = GarnetSpacing.lg, vertical = 12.dp)
    ) {
        Text(
            text = "Frame time ($sourceLabel · target ${"%.1f".format(Locale.US, budgetMs)} ms)",
            fontSize = 11.sp,
            fontWeight = FontWeight.Medium,
            color = c.textMuted
        )
        Spacer(modifier = Modifier.height(6.dp))

        if (frameTimesMs.isEmpty()) {
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(84.dp)
                    .clip(RoundedCornerShape(GarnetRadii.pill))
                    .background(c.canvas)
                    .border(GarnetStroke.hairline, c.hairline, RoundedCornerShape(GarnetRadii.pill))
                    .padding(horizontal = 16.dp),
                contentAlignment = Alignment.Center
            ) {
                Text(
                    text = "No frame samples yet",
                    fontSize = 12.sp,
                    color = c.textMuted,
                    textAlign = TextAlign.Center
                )
            }
        } else {
            Canvas(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(84.dp)
                    .clip(RoundedCornerShape(GarnetRadii.pill))
                    .background(c.canvas)
                    .border(GarnetStroke.hairline, c.hairline, RoundedCornerShape(GarnetRadii.pill))
                    .padding(horizontal = 8.dp, vertical = 8.dp)
                    .semantics {
                        contentDescription = "Frame time chart with ${frameTimesMs.size} samples from $sourceLabel"
                    }
            ) {
                val w = size.width
                val h = size.height

                fun yForMs(ms: Double): Float {
                    val clamped = ms.coerceIn(0.0, maxChartMs)
                    return h - ((clamped / maxChartMs) * h).toFloat()
                }

                val targetY = yForMs(budgetMs)
                drawLine(
                    color = c.statusStable.copy(alpha = 0.7f),
                    start = Offset(0f, targetY),
                    end = Offset(w, targetY),
                    strokeWidth = 1.5f,
                    pathEffect = PathEffect.dashPathEffect(floatArrayOf(6f, 6f))
                )

                val slotW = w / frameTimesMs.size.coerceAtLeast(1).toFloat()
                val barW = (slotW * 0.72f).coerceAtLeast(2f)

                frameTimesMs.forEachIndexed { idx, ft ->
                    val topY = yForMs(ft)
                    val barColor = when {
                        ft <= budgetMs * 1.12 -> c.statusStable
                        ft <= budgetMs * 1.5 -> c.statusWarn
                        else -> c.accentPrimary
                    }
                    drawRect(
                        color = barColor,
                        topLeft = Offset(idx * slotW, topY),
                        size = Size(barW, (h - topY).coerceAtLeast(2f))
                    )
                }
            }
        }
    }
}

@Composable
fun AppIconBadge(
    label: String,
    icon: ImageBitmap?,
    modifier: Modifier = Modifier
) {
    val c = GarnetTheme.colors
    if (icon != null) {
        Image(
            bitmap = icon,
            contentDescription = null,
            modifier = modifier
                .size(36.dp)
                .clip(RoundedCornerShape(8.dp))
        )
    } else {
        val initials = label.trim().take(2).uppercase(Locale.US).ifBlank { "G" }
        Box(
            modifier = modifier
                .size(36.dp)
                .clip(RoundedCornerShape(8.dp))
                .background(c.surfaceControl)
                .border(GarnetStroke.hairline, c.hairline, RoundedCornerShape(8.dp)),
            contentAlignment = Alignment.Center
        ) {
            Text(
                text = initials,
                fontSize = 12.sp,
                fontWeight = FontWeight.SemiBold,
                color = c.textSecondary
            )
        }
    }
}

@Composable
fun ShowShortSessionsChip(
    showShort: Boolean,
    hiddenCount: Int,
    onToggle: () -> Unit,
    modifier: Modifier = Modifier
) {
    val c = GarnetTheme.colors
    val chipText = if (!showShort && hiddenCount > 0) "Show short ($hiddenCount)" else "Show short"
    FilterChip(
        selected = showShort,
        onClick = onToggle,
        label = { Text(chipText, fontSize = 11.sp, maxLines = 1) },
        colors = FilterChipDefaults.filterChipColors(
            selectedContainerColor = c.accentMuted,
            selectedLabelColor = c.textPrimary,
            containerColor = c.surfaceControl,
            labelColor = c.textSecondary
        ),
        border = FilterChipDefaults.filterChipBorder(
            enabled = true,
            selected = showShort,
            borderColor = c.hairline,
            selectedBorderColor = c.accentPrimary
        ),
        modifier = modifier
            .defaultMinSize(minHeight = GarnetSpacing.minTouch)
            .testTag("show_short_chip")
            .semantics {
                selected = showShort
                contentDescription = "Show short sessions under 60 seconds"
            }
    )
}

@Composable
fun SessionScorecardRow(
    card: SessionScorecard,
    displayName: String,
    showDivider: Boolean,
    modifier: Modifier = Modifier
) {
    val c = GarnetTheme.colors
    Column(modifier = modifier.fillMaxWidth()) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = GarnetSpacing.lg, vertical = 10.dp),
            verticalArrangement = Arrangement.spacedBy(3.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.SpaceBetween,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    text = displayName.ifBlank { card.pkg },
                    fontSize = 13.sp,
                    fontWeight = FontWeight.Medium,
                    color = c.textPrimary,
                    modifier = Modifier.weight(1f),
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                Spacer(modifier = Modifier.width(8.dp))
                Text(
                    text = MetricFormatter.formatDuration(card.duration_s),
                    style = TextStyle(fontSize = 11.sp, color = c.textMuted, fontFeatureSettings = "tnum"),
                    maxLines = 1
                )
            }
            val metricsLine = buildString {
                append(String.format(Locale.US, "Avg %.1f FPS · 1%% low %.1f", card.avg_fps, card.low_1pct_fps))
                if (card.p99_ms > 0.0) {
                    append(String.format(Locale.US, " · P99 %.1f ms", card.p99_ms))
                }
                if (card.avg_watts.isFinite() && card.avg_watts >= 0.0f) {
                    append(String.format(Locale.US, " · %.1f W batt", card.avg_watts))
                } else {
                    append(" · -- W batt")
                }
                if (card.peak_skin_c > 0.0) {
                    append(String.format(Locale.US, " · Peak %.1f°C", card.peak_skin_c))
                }
            }
            Text(
                text = metricsLine,
                fontSize = 11.sp,
                fontFamily = FontFamily.Monospace,
                color = c.textSecondary,
                maxLines = 2,
                overflow = TextOverflow.Ellipsis
            )
        }
        if (showDivider) {
            HorizontalDivider(
                color = c.hairline.copy(alpha = 0.6f),
                thickness = GarnetStroke.hairline,
                modifier = Modifier.padding(horizontal = GarnetSpacing.lg)
            )
        }
    }
}

fun sessionStableKey(card: SessionScorecard, index: Int): String =
    "${card.pkg}_${card.started_at_ms}_${card.duration_s}_$index"

fun filterVisibleSessions(scorecards: List<SessionScorecard>, showShort: Boolean): List<SessionScorecard> =
    SessionHistoryFilter.filterSessions(scorecards, showShort)
