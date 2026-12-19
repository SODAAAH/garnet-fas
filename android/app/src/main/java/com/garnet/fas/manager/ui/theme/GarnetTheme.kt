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

@Immutable
data class GarnetColors(
    val canvas: Color,
    val surfaceBand: Color,
    val surfaceControl: Color,
    val hairline: Color,
    val accentPrimary: Color,
    val accentMuted: Color,
    val statusStable: Color,
    val statusStableBg: Color,
    val statusWarn: Color,
    val statusWarnBg: Color,
    val textPrimary: Color,
    val textSecondary: Color,
    val textMuted: Color,
    val isDark: Boolean
)

val DarkGarnetColors = GarnetColors(
    canvas = Color(0xFF0B0D11),
    surfaceBand = Color(0xFF13161D),
    surfaceControl = Color(0xFF1A1E28),
    hairline = Color(0xFF242936),
    accentPrimary = Color(0xFFE03E4E),
    accentMuted = Color(0xFF32161B),
    statusStable = Color(0xFF2FB57D),
    statusStableBg = Color(0xFF122B21),
    statusWarn = Color(0xFFE59A2E),
    statusWarnBg = Color(0xFF2E2212),
    textPrimary = Color(0xFFECEFF4),
    textSecondary = Color(0xFF9BA5B5),
    textMuted = Color(0xFF697386),
    isDark = true
)

val LightGarnetColors = GarnetColors(
    canvas = Color(0xFFF6F7FA),
    surfaceBand = Color(0xFFFFFFFF),
    surfaceControl = Color(0xFFEAECEF),
    hairline = Color(0xFFDDE2EA),
    accentPrimary = Color(0xFFB82334),
    accentMuted = Color(0xFFFBE8EA),
    statusStable = Color(0xFF1B7D54),
    statusStableBg = Color(0xFFE3F5ED),
    statusWarn = Color(0xFF9E5B08),
    statusWarnBg = Color(0xFFFDF2E2),
    textPrimary = Color(0xFF131720),
    textSecondary = Color(0xFF4E586B),
    textMuted = Color(0xFF6E788A),
    isDark = false
)

object GarnetSpacing {
    val xs = 4.dp
    val sm = 8.dp
    val md = 12.dp
    val lg = 16.dp
    val xl = 20.dp
    val minTouch = 48.dp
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
        letterSpacing = (-0.2).sp
    ),
    titleMedium = TextStyle(
        fontFamily = FontFamily.SansSerif,
        fontWeight = FontWeight.SemiBold,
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
