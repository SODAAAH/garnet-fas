package com.garnet.fas.manager.ui.theme

import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * Layer 1 — Primitive tokens (raw palette, spacing, radii, motion).
 * Preserve the established Garnet System Telemetry palette verbatim.
 */
object GarnetPrimitives {
    val DarkCanvas = Color(0xFF0B0D11)
    val DarkSurfaceBand = Color(0xFF13161D)
    val DarkSurfaceControl = Color(0xFF1A1E28)
    val DarkHairline = Color(0xFF242936)
    val DarkGarnet = Color(0xFFE03E4E)
    val DarkGarnetText = Color(0xFFF26876) // >= 4.5:1 on #32161B / #13161D
    val DarkGarnetMuted = Color(0xFF32161B)
    val DarkStable = Color(0xFF2FB57D)
    val DarkStableBg = Color(0xFF122B21)
    val DarkWarning = Color(0xFFE59A2E)
    val DarkWarningBg = Color(0xFF2E2212)
    val DarkTextPrimary = Color(0xFFECEFF4)
    val DarkTextSecondary = Color(0xFF9BA5B5)
    val DarkTextMuted = Color(0xFF838E9F) // >= 4.5:1 on #0B0D11 / #13161D / #1A1E28

    val LightCanvas = Color(0xFFF6F7FA)
    val LightSurfaceBand = Color(0xFFFFFFFF)
    val LightSurfaceControl = Color(0xFFEAECEF)
    val LightHairline = Color(0xFFDDE2EA)
    val LightGarnet = Color(0xFFB82334)
    val LightGarnetMuted = Color(0xFFFBE8EA)
    val LightStable = Color(0xFF1B7D54)
    val LightStableText = Color(0xFF156644) // >= 4.5:1 on #EAECEF & #E3F5ED
    val LightStableBg = Color(0xFFE3F5ED)
    val LightWarning = Color(0xFF9E5B08)
    val LightWarningText = Color(0xFF8A4E06) // >= 4.5:1 on #EAECEF & #FDF2E2
    val LightWarningBg = Color(0xFFFDF2E2)
    val LightTextPrimary = Color(0xFF131720)
    val LightTextSecondary = Color(0xFF4E586B)
    val LightTextMuted = Color(0xFF5C6678) // >= 4.5:1 on #F6F7FA / #FFFFFF / #EAECEF

    const val MotionFastMs = 150
}

/**
 * Layer 2 — Semantic tokens (purpose-based aliases mapped per theme).
 */
@Immutable
data class GarnetColors(
    val canvas: Color,
    val surfaceBand: Color,
    val surfaceControl: Color,
    val hairline: Color,
    val accentPrimary: Color,
    val accentText: Color,
    val accentMuted: Color,
    val statusStable: Color,
    val statusStableText: Color,
    val statusStableBg: Color,
    val statusWarn: Color,
    val statusWarnText: Color,
    val statusWarnBg: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val textMuted: Color,
    val isDark: Boolean
)

val DarkGarnetColors = GarnetColors(
    canvas = GarnetPrimitives.DarkCanvas,
    surfaceBand = GarnetPrimitives.DarkSurfaceBand,
    surfaceControl = GarnetPrimitives.DarkSurfaceControl,
    hairline = GarnetPrimitives.DarkHairline,
    accentPrimary = GarnetPrimitives.DarkGarnet,
    accentText = GarnetPrimitives.DarkGarnetText,
    accentMuted = GarnetPrimitives.DarkGarnetMuted,
    statusStable = GarnetPrimitives.DarkStable,
    statusStableText = GarnetPrimitives.DarkStable,
    statusStableBg = GarnetPrimitives.DarkStableBg,
    statusWarn = GarnetPrimitives.DarkWarning,
    statusWarnText = GarnetPrimitives.DarkWarning,
    statusWarnBg = GarnetPrimitives.DarkWarningBg,
    textPrimary = GarnetPrimitives.DarkTextPrimary,
    textSecondary = GarnetPrimitives.DarkTextSecondary,
    textMuted = GarnetPrimitives.DarkTextMuted,
    isDark = true
)

val LightGarnetColors = GarnetColors(
    canvas = GarnetPrimitives.LightCanvas,
    surfaceBand = GarnetPrimitives.LightSurfaceBand,
    surfaceControl = GarnetPrimitives.LightSurfaceControl,
    hairline = GarnetPrimitives.LightHairline,
    accentPrimary = GarnetPrimitives.LightGarnet,
    accentText = GarnetPrimitives.LightGarnet,
    accentMuted = GarnetPrimitives.LightGarnetMuted,
    statusStable = GarnetPrimitives.LightStable,
    statusStableText = GarnetPrimitives.LightStableText,
    statusStableBg = GarnetPrimitives.LightStableBg,
    statusWarn = GarnetPrimitives.LightWarning,
    statusWarnText = GarnetPrimitives.LightWarningText,
    statusWarnBg = GarnetPrimitives.LightWarningBg,
    textPrimary = GarnetPrimitives.LightTextPrimary,
    textSecondary = GarnetPrimitives.LightTextSecondary,
    textMuted = GarnetPrimitives.LightTextMuted,
    isDark = false
)

/**
 * Layer 3 — Component tokens (spacing, radii, stroke, touch target).
 */
object GarnetSpacing {
    val xs = 4.dp
    val sm = 8.dp
    val md = 12.dp
    val lg = 16.dp
    val xl = 20.dp
    val minTouch = 48.dp
}

object GarnetRadii {
    val row = 0.dp
    val pill = 6.dp
    val control = 10.dp
    val surface = 12.dp
}

object GarnetStroke {
    val hairline = 1.dp
}

val LocalGarnetColors = staticCompositionLocalOf { DarkGarnetColors }

object GarnetTheme {
    val colors: GarnetColors
        @Composable get() = LocalGarnetColors.current
}

private val GarnetTypography = Typography(
    displaySmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 34.sp,
        letterSpacing = (-0.8).sp,
        fontFeatureSettings = "tnum"
    ),
    titleLarge = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 19.sp,
        letterSpacing = (-0.2).sp,
        fontFeatureSettings = "tnum"
    ),
    titleMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
        fontSize = 13.sp
    ),
    bodyLarge = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 14.sp
    ),
    bodyMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 13.sp
    ),
    bodySmall = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Normal,
        fontSize = 12.sp
    ),
    labelMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.Medium,
        fontSize = 12.sp
    ),
    labelSmall = TextStyle(
        fontFamily = FontFamily.Monospace,
        fontWeight = FontWeight.Normal,
        fontSize = 11.sp,
        lineHeight = 16.sp
    )
)

@Composable
fun GarnetFasTheme(
    darkTheme: Boolean = true,
    content: @Composable () -> Unit
) {
    val palette = if (darkTheme) DarkGarnetColors else LightGarnetColors
    val m3Scheme = if (darkTheme) {
        darkColorScheme(
            primary = palette.accentPrimary,
            onPrimary = Color.White,
            secondary = palette.statusStable,
            onSecondary = Color.Black,
            background = palette.canvas,
            onBackground = palette.textPrimary,
            surface = palette.surfaceBand,
            onSurface = palette.textPrimary,
            surfaceVariant = palette.surfaceControl,
            onSurfaceVariant = palette.textSecondary,
            outline = palette.hairline,
            error = palette.accentPrimary
        )
    } else {
        lightColorScheme(
            primary = palette.accentPrimary,
            onPrimary = Color.White,
            secondary = palette.statusStable,
            onSecondary = Color.White,
            background = palette.canvas,
            onBackground = palette.textPrimary,
            surface = palette.surfaceBand,
            onSurface = palette.textPrimary,
            surfaceVariant = palette.surfaceControl,
            onSurfaceVariant = palette.textSecondary,
            outline = palette.hairline,
            error = palette.accentPrimary
        )
    }

    CompositionLocalProvider(LocalGarnetColors provides palette) {
        MaterialTheme(
            colorScheme = m3Scheme,
            typography = GarnetTypography,
            content = content
        )
    }
}
