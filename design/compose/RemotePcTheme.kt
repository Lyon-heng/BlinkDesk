/*
 * P2P Remote PC · 设计主题
 * 与 design/ui-preview.html 的 :root token 同源。
 */
package com.agilecapsule.remotepc.ui.theme

import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

private val DarkAppBg    = Color(0xFF0B1119)
private val DarkBg       = Color(0xFF05080D)
private val DarkSurface  = Color(0xFF111A26)
private val DarkSurface2 = Color(0xFF17212E)
private val DarkSurface3 = Color(0xFF1E2A38)
private val DarkLine     = Color(0x13FFFFFF)
private val DarkText     = Color(0xFFE9EEF6)
private val DarkText2    = Color(0xFFA8B5C6)
private val Accent       = Color(0xFF35E0A1)
private val Accent2      = Color(0xFF14A574)
private val AccentSoft   = Color(0x1F35E0A1)
private val Info         = Color(0xFF7FB0FF)
private val Warn         = Color(0xFFFFB454)
private val Danger       = Color(0xFFFF6B6B)

private val LightBg       = Color(0xFFF2F5F9)
private val LightSurface  = Color(0xFFFFFFFF)
private val LightSurface2 = Color(0xFFF0F3F8)
private val LightSurface3 = Color(0xFFE6EBF2)
private val LightLine     = Color(0x17101826)
private val LightText     = Color(0xFF0F1725)
private val LightText2    = Color(0xFF4C5A6D)
private val LightAccent   = Color(0xFF0E9B6B)
private val LightAccent2  = Color(0xFF0A7C55)
private val LightAccentSoft = Color(0x1A0E9B6B)
private val LightInfo     = Color(0xFF2F6FD0)
private val LightWarn     = Color(0xFFB26A12)
private val LightDanger   = Color(0xFFD64545)

private val DarkScheme = darkColorScheme(
    primary = Accent,
    onPrimary = Color(0xFF04160F),
    primaryContainer = AccentSoft,
    onPrimaryContainer = Accent,
    secondary = Info,
    onSecondary = Color(0xFF06101F),
    tertiary = Warn,
    error = Danger,
    onError = Color(0xFF1A0505),
    background = DarkAppBg,
    onBackground = DarkText,
    surface = DarkSurface,
    onSurface = DarkText,
    surfaceVariant = DarkSurface2,
    onSurfaceVariant = DarkText2,
    surfaceTint = Accent,
    outline = DarkLine,
    outlineVariant = DarkSurface3,
    scrim = Color(0xCC000000)
)

private val LightScheme = lightColorScheme(
    primary = LightAccent,
    onPrimary = Color(0xFFF2FFF9),
    primaryContainer = LightAccentSoft,
    onPrimaryContainer = LightAccent2,
    secondary = LightInfo,
    onSecondary = Color(0xFFF5F9FF),
    tertiary = LightWarn,
    error = LightDanger,
    onError = Color(0xFFFFF5F5),
    background = LightBg,
    onBackground = LightText,
    surface = LightSurface,
    onSurface = LightText,
    surfaceVariant = LightSurface2,
    onSurfaceVariant = LightText2,
    surfaceTint = LightAccent,
    outline = LightLine,
    outlineVariant = LightSurface3,
    scrim = Color(0x66000000)
)

private val Sans = FontFamily.SansSerif
private val Mono = FontFamily.Monospace

private fun num(size: Int, weight: FontWeight = FontWeight.SemiBold) = TextStyle(
    fontFamily = Sans,
    fontWeight = weight,
    fontSize = size.sp,
    lineHeight = (size * 1.2f).sp,
    letterSpacing = (-0.02).sp
)

val RemotePcTypography = Typography(
    displayLarge = num(30, FontWeight.SemiBold),
    headlineLarge = num(24, FontWeight.SemiBold),
    headlineMedium = num(19, FontWeight.SemiBold),
    titleLarge = num(16, FontWeight.SemiBold),
    titleMedium = num(15, FontWeight.Medium),
    bodyLarge = TextStyle(fontFamily = Sans, fontSize = 13.sp, lineHeight = 20.sp),
    bodySmall = TextStyle(fontFamily = Sans, fontSize = 11.sp, lineHeight = 16.sp),
    labelLarge = TextStyle(fontFamily = Sans, fontSize = 12.5f.sp, fontWeight = FontWeight.SemiBold),
    labelMedium = TextStyle(fontFamily = Sans, fontSize = 10.5f.sp, fontWeight = FontWeight.Medium),
    labelSmall = TextStyle(fontFamily = Sans, fontSize = 9.5f.sp, letterSpacing = 0.5.sp, fontWeight = FontWeight.Medium)
)

val RemotePcShapes = Shapes(
    extraSmall = RoundedCornerShape(8.dp),
    small = RoundedCornerShape(12.dp),
    medium = RoundedCornerShape(14.dp),
    large = RoundedCornerShape(20.dp),
    extraLarge = RoundedCornerShape(26.dp)
)

object Pc {
    val mono: FontFamily = Mono
    val bg: Color @Composable get() = MaterialTheme.colorScheme.background
    val surface: Color @Composable get() = MaterialTheme.colorScheme.surface
    val surface2: Color @Composable get() = MaterialTheme.colorScheme.surfaceVariant
    val surface3: Color @Composable get() = MaterialTheme.colorScheme.outlineVariant
    val line: Color @Composable get() = MaterialTheme.colorScheme.outline
    val text: Color @Composable get() = MaterialTheme.colorScheme.onSurface
    val text2: Color @Composable get() = MaterialTheme.colorScheme.onSurfaceVariant
    val text3: Color @Composable get() = MaterialTheme.colorScheme.onSurfaceVariant.copy(alpha = 0.66f)
    val accent: Color @Composable get() = MaterialTheme.colorScheme.primary
    val accentSoft: Color @Composable get() = MaterialTheme.colorScheme.primaryContainer
    val danger: Color @Composable get() = MaterialTheme.colorScheme.error
    val info: Color @Composable get() = MaterialTheme.colorScheme.secondary
    val warn: Color @Composable get() = MaterialTheme.colorScheme.tertiary
}

@Composable
fun RemotePcTheme(
    darkTheme: Boolean = isSystemInDarkTheme(),
    content: @Composable () -> Unit
) {
    MaterialTheme(
        colorScheme = if (darkTheme) DarkScheme else LightScheme,
        typography = RemotePcTypography,
        shapes = RemotePcShapes,
        content = content
    )
}
