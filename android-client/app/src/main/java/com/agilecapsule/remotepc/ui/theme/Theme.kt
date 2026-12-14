/*
 * P2P Remote PC · 零黑色冰川蓝 Bento 设计主题（与 PC 端 100% 同步）
 * 冰川雾底 #F5F9FF + 纯白浮卡 #FFFFFF + 电光蓝→天空青 #1677FF→#12B5F5 + 薄荷绿 #12A150。
 */
package com.agilecapsule.remotepc.ui.theme

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.lightColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

// —— TuDouPn/LiquidGlass-Vue 冰晶高透（Frosted Crystal）零黑色色板（与 PC 端 100% 同步） ——
private val GlacialBg           = Color(0xFFEDF0F5)
private val GlacialSurface      = Color(0xFFFFFFFF)
private val GlacialSurface2     = Color(0xFFF6F8FC)
private val GlacialSurface3     = Color(0xFFEDF5FF)
private val GlacialLine         = Color(0xFFDCE5F2)
private val GlacialBorderStrong = Color(0xFFC3D3E8)
private val GlacialText         = Color(0xFF14171F)
private val GlacialText2        = Color(0xFF4B5568)
private val GlacialText3        = Color(0xFF7A8599)
private val GlacialAccent       = Color(0xFF3291FF)
private val GlacialAccentEnd    = Color(0xFF5B7CFF)
private val GlacialAccentDeep   = Color(0xFF0F3A7A)
private val GlacialAccentSoft   = Color(0xFFDCEEFF)
private val GlacialAccentBorder = Color(0xFF8EC2FF)
private val GlacialGreen        = Color(0xFF0E8A4A)
private val GlacialGreenSoft    = Color(0xFFDCF5E7)
private val GlacialGreenBorder  = Color(0xFFA7E3C2)
private val GlacialWarn         = Color(0xFFD97706)
private val GlacialWarnSoft     = Color(0xFFFEF3C7)
private val GlacialDanger       = Color(0xFFB91C1C)
private val GlacialDangerSoft   = Color(0xFFFEE2E2)
private val GlacialDangerBorder = Color(0xFFFCA5A5)

private val GlacialScheme = lightColorScheme(
    primary = GlacialAccent,
    onPrimary = Color(0xFFFFFFFF),
    primaryContainer = GlacialAccentSoft,
    onPrimaryContainer = GlacialAccentDeep,
    secondary = GlacialAccentEnd,
    onSecondary = Color(0xFFFFFFFF),
    tertiary = GlacialWarn,
    error = GlacialDanger,
    onError = Color(0xFFFFFFFF),
    background = GlacialBg,
    onBackground = GlacialText,
    surface = GlacialSurface,
    onSurface = GlacialText,
    surfaceVariant = GlacialSurface2,
    onSurfaceVariant = GlacialText2,
    surfaceTint = GlacialAccent,
    outline = GlacialLine,
    outlineVariant = GlacialSurface3,
    scrim = Color(0x401A2B45)
)

private val Sans = FontFamily.SansSerif
private val Mono = FontFamily.Monospace

/** 大字号收紧字距、行高，正文放松——与 PC 端保持清晰的视觉层级。 */
private fun display(size: Int, line: Int, weight: FontWeight, track: Float) = TextStyle(
    fontFamily = Sans,
    fontWeight = weight,
    fontSize = size.sp,
    lineHeight = line.sp,
    letterSpacing = track.sp
)

private fun body(size: Int, line: Int, weight: FontWeight = FontWeight.Normal, track: Float = 0f) =
    TextStyle(
        fontFamily = Sans,
        fontWeight = weight,
        fontSize = size.sp,
        lineHeight = line.sp,
        letterSpacing = track.sp
    )

val RemotePcTypography = Typography(
    displayLarge = display(32, 38, FontWeight.Bold, -0.6f),
    displayMedium = display(28, 34, FontWeight.Bold, -0.5f),
    headlineLarge = display(24, 30, FontWeight.Bold, -0.35f),
    headlineMedium = display(20, 26, FontWeight.SemiBold, -0.2f),
    titleLarge = display(17, 22, FontWeight.SemiBold, -0.1f),
    titleMedium = display(15, 21, FontWeight.SemiBold, 0f),
    bodyLarge = body(15, 22),
    bodyMedium = body(14, 20),
    bodySmall = body(13, 18),
    labelLarge = body(14, 20, FontWeight.SemiBold),
    labelMedium = body(13, 18, FontWeight.Medium),
    labelSmall = body(11, 16, FontWeight.Medium, 0.1f)
)

val RemotePcShapes = Shapes(
    extraSmall = RoundedCornerShape(8.dp),
    small = RoundedCornerShape(14.dp),
    medium = RoundedCornerShape(20.dp),
    large = RoundedCornerShape(24.dp),
    extraLarge = RoundedCornerShape(28.dp)
)

object Pc {
    val mono: FontFamily = Mono
    val bg: Color @Composable get() = GlacialBg
    val surface: Color @Composable get() = GlacialSurface
    val surface2: Color @Composable get() = GlacialSurface2
    val surface3: Color @Composable get() = GlacialSurface3
    val line: Color @Composable get() = GlacialLine
    val borderStrong: Color @Composable get() = GlacialBorderStrong
    val text: Color @Composable get() = GlacialText
    val text2: Color @Composable get() = GlacialText2
    val text3: Color @Composable get() = GlacialText3
    val accent: Color @Composable get() = GlacialAccent
    val accentEnd: Color @Composable get() = GlacialAccentEnd
    val accentDeep: Color @Composable get() = GlacialAccentDeep
    val accentSoft: Color @Composable get() = GlacialAccentSoft
    val accentBorder: Color @Composable get() = GlacialAccentBorder
    val green: Color @Composable get() = GlacialGreen
    val greenSoft: Color @Composable get() = GlacialGreenSoft
    val greenBorder: Color @Composable get() = GlacialGreenBorder
    val warn: Color @Composable get() = GlacialWarn
    val warnSoft: Color @Composable get() = GlacialWarnSoft
    val danger: Color @Composable get() = GlacialDanger
    val dangerSoft: Color @Composable get() = GlacialDangerSoft
    val dangerBorder: Color @Composable get() = GlacialDangerBorder
    val info: Color @Composable get() = GlacialAccent
    val header: Color @Composable get() = GlacialSurface
    val promptBg: Color @Composable get() = GlacialSurface3
    val glassSurface: Color = Color.White.copy(alpha = 0.66f)
    val glassSubtile: Color = Color.White.copy(alpha = 0.44f)
    val glassRim: Color = Color.White.copy(alpha = 0.80f)
    val crystalPrimaryBg: Color = Color(0xFF3291FF).copy(alpha = 0.28f)
    val crystalPrimaryRim: Color = Color(0xFF3291FF).copy(alpha = 0.54f)
    val heroStart = Color(0xFF2882FF)
    val heroEnd = Color(0xFF7864FF)
    val heroInk = Color(0xFF0F3A7A)
    val heroGlass: Color = Color(0x4DFFFFFF)
    val heroGlassBorder: Color = Color(0x88FFFFFF)
    val heroSub: Color = Color(0xFFEBF2FF)
    val tileA = GlacialAccentSoft
    val tileB = GlacialGreenSoft
    val cta: Color @Composable get() = GlacialAccent
    val onCta: Color @Composable get() = Color.White
    val action: Color @Composable get() = GlacialAccent
    val onAction: Color @Composable get() = Color.White
}

@Composable
fun RemotePcTheme(
    @Suppress("UNUSED_PARAMETER") darkTheme: Boolean = false,
    content: @Composable () -> Unit
) {
    MaterialTheme(
        colorScheme = GlacialScheme,
        typography = RemotePcTypography,
        shapes = RemotePcShapes,
        content = content
    )
}

/** 远程会话浮层同样采用与 PC 控制端一致的零黑色冰川磨砂白体系。 */
@Composable
fun RemotePcDarkTheme(content: @Composable () -> Unit) {
    MaterialTheme(
        colorScheme = GlacialScheme,
        typography = RemotePcTypography,
        shapes = RemotePcShapes,
        content = content
    )
}
