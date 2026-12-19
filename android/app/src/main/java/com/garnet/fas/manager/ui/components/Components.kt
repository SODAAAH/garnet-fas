package com.garnet.fas.manager.ui.components

import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.Canvas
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
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.garnet.fas.manager.ui.theme.GarnetSpacing
import com.garnet.fas.manager.ui.theme.GarnetTheme
import java.util.Locale

@Composable
fun SectionHeader(
    title: String,
    meta: String? = null,
    modifier: Modifier = Modifier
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
                color = c.textPrimary
            )
            if (meta != null) {
                Text(
                    text = meta,
                    fontSize = 11.sp,
                    color = c.textMuted,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
        HorizontalDivider(color = c.hairline, thickness = 1.dp)
    }
}

@Composable
fun StatusBadge(
    text: String,
    fg: Color,
    bg: Color,
    modifier: Modifier = Modifier
) {
    val animBg by animateColorAsState(bg, animationSpec = tween(220), label = "badge_bg")
    val animFg by animateColorAsState(fg, animationSpec = tween(220), label = "badge_fg")
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(6.dp))
            .background(animBg)
            .padding(horizontal = 8.dp, vertical = 4.dp)
    ) {
        AnimatedContent(
            targetState = text,
            transitionSpec = { fadeIn(tween(180)) togetherWith fadeOut(tween(120)) },
            label = "badge_text"
        ) { target ->
            Text(
                text = target,
                fontSize = 11.sp,
                fontWeight = FontWeight.Medium,
                color = animFg,
                maxLines = 1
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
    Column(modifier = modifier) {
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
                maxLines = 1
            )
            if (unit.isNotEmpty()) {
                Text(
                    text = " $unit",
                    fontSize = 11.sp,
                    color = c.textSecondary,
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
            .clip(RoundedCornerShape(10.dp))
            .background(c.surfaceControl)
            .border(1.dp, c.hairline, RoundedCornerShape(10.dp))
            .padding(3.dp)
    ) {
        val gap = 4.dp
        val itemWidth = ((maxWidth - gap * (count - 1)) / count).coerceAtLeast(1.dp)
        val indicatorOffset by animateDpAsState(
            targetValue = (itemWidth + gap) * selectedIdx,
            animationSpec = spring(
                dampingRatio = 0.82f,
                stiffness = Spring.StiffnessMedium
            ),
            label = "seg_indicator"
        )
        // Smooth sliding active pill behind the selected option
        Box(
            modifier = Modifier
                .offset(x = indicatorOffset)
                .width(itemWidth)
                .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                .clip(RoundedCornerShape(8.dp))
                .background(if (enabled) c.accentMuted else c.surfaceControl.copy(alpha = 0.7f))
                .border(
                    1.dp,
                    if (enabled) c.accentPrimary.copy(alpha = 0.6f) else c.hairline,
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
                    animationSpec = tween(160),
                    label = "seg_txt"
                )
                Box(
                    modifier = Modifier
                        .weight(1f)
                        .defaultMinSize(minHeight = GarnetSpacing.minTouch)
                        .clip(RoundedCornerShape(8.dp))
                        .clickable(enabled = enabled, role = Role.Tab) { onSelect(item) }
                        .semantics { contentDescription = label },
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
        animationSpec = tween(320),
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
            Text(text = label, fontSize = 13.sp, fontWeight = FontWeight.Medium, color = c.textPrimary)
            Text(
                text = detail,
                style = TextStyle(fontSize = 12.sp, color = c.textSecondary, fontFeatureSettings = "tnum")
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
            text = "Frame Pacing (${sourceLabel})",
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
                    .clip(RoundedCornerShape(6.dp))
                    .background(c.canvas)
                    .border(1.dp, c.hairline, RoundedCornerShape(6.dp))
                    .padding(horizontal = 16.dp),
                contentAlignment = Alignment.Center
            ) {
                Text(
                    text = "Waiting for foreground game frames",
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
                    .clip(RoundedCornerShape(6.dp))
                    .background(c.canvas)
                    .border(1.dp, c.hairline, RoundedCornerShape(6.dp))
                    .padding(horizontal = 8.dp, vertical = 8.dp)
            ) {
                val w = size.width
                val h = size.height

                fun yForMs(ms: Double): Float {
                    val clamped = ms.coerceIn(0.0, maxChartMs)
                    return h - ((clamped / maxChartMs) * h).toFloat()
                }

                // Target budget line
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
