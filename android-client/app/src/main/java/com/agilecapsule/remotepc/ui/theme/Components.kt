package com.agilecapsule.remotepc.ui.theme

import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.spring
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.StrokeJoin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp

/**
 * LiquidGlass-Vue 柔和环境折射底盘：#EDF0F5 基底叠加柔和晴空蓝(#95C9FF)/樱粉(#F2ACE2)/暖阳(#FFE29D)光晕，
 * 让上方所有半透明 GlassCard 与冰晶高透按钮能够自然透出柔和色彩过渡。
 */
@Composable
fun LiquidGlassBackdrop(modifier: Modifier = Modifier) {
    Canvas(modifier = modifier) {
        drawRect(Color(0xFFEDF0F5))
        val w = size.width
        val h = size.height
        drawCircle(
            brush = Brush.radialGradient(
                colors = listOf(Color(0x9E95C9FF), Color.Transparent),
                center = Offset(w * 0.16f, h * 0.14f),
                radius = w * 0.78f
            ),
            center = Offset(w * 0.16f, h * 0.14f),
            radius = w * 0.78f
        )
        drawCircle(
            brush = Brush.radialGradient(
                colors = listOf(Color(0x88F2ACE2), Color.Transparent),
                center = Offset(w * 0.88f, h * 0.24f),
                radius = w * 0.76f
            ),
            center = Offset(w * 0.88f, h * 0.24f),
            radius = w * 0.76f
        )
        drawCircle(
            brush = Brush.radialGradient(
                colors = listOf(Color(0x8EFFEA9F), Color.Transparent),
                center = Offset(w * 0.50f, h * 0.88f),
                radius = w * 0.82f
            ),
            center = Offset(w * 0.50f, h * 0.88f),
            radius = w * 0.82f
        )
    }
}

/** 临界阻尼按压反馈：pointer-down 立即响应，零布局偏移。 */
@Composable
fun rememberPressScale(
    interactionSource: MutableInteractionSource,
    pressedScale: Float = 0.97f
): Float {
    val pressed by interactionSource.collectIsPressedAsState()
    val scale by animateFloatAsState(
        targetValue = if (pressed) pressedScale else 1f,
        animationSpec = spring(
            dampingRatio = Spring.DampingRatioNoBouncy,
            stiffness = Spring.StiffnessMedium
        ),
        label = "pressScale"
    )
    return scale
}

/** 与 PC 端 Variant 5 图标 100% 同源的零黑色矢量标志：电光蓝→天空青超椭圆 + 磨砂白悬浮窗 + 冰青流光弧 + 纯白指针。 */
@Composable
fun AppBrandMark(size: Dp = 28.dp, modifier: Modifier = Modifier) {
    Canvas(modifier = modifier.size(size)) {
        val w = this.size.width
        val h = this.size.height
        val corner = CornerRadius(w * 0.25f, h * 0.25f)

        // LiquidGlass 渐变底板（#3291FF -> #5CEBFF，与 PC 端同步）
        drawRoundRect(
            brush = Brush.linearGradient(
                colors = listOf(Color(0xFF2882FF), Color(0xFF3291FF), Color(0xFF5CEBFF)),
                start = Offset(0f, h),
                end = Offset(w, 0f)
            ),
            cornerRadius = corner
        )

        // 磨砂白悬浮窗口
        val winX = w * 0.19f
        val winY = h * 0.21f
        val winW = w * 0.59f
        val winH = h * 0.54f
        drawRoundRect(
            brush = Brush.verticalGradient(
                colors = listOf(Color(0xF5FFFFFF), Color(0xDCE8F4FF)),
                startY = winY,
                endY = winY + winH
            ),
            topLeft = Offset(winX, winY),
            size = Size(winW, winH),
            cornerRadius = CornerRadius(w * 0.085f, h * 0.085f)
        )
        // 窗口顶栏柔光带
        drawRoundRect(
            color = Color(0x66C7C2FF),
            topLeft = Offset(winX, winY),
            size = Size(winW, winH * 0.20f),
            cornerRadius = CornerRadius(w * 0.085f, h * 0.085f)
        )
        drawRoundRect(
            color = Color.White.copy(alpha = 0.72f),
            topLeft = Offset(winX, winY),
            size = Size(winW, winH),
            cornerRadius = CornerRadius(w * 0.085f, h * 0.085f),
            style = Stroke(width = (w * 0.025f).coerceAtLeast(1f))
        )

        // 柔紫动感弧光
        val arcPath = Path().apply {
            moveTo(w * 0.44f, h * 0.85f)
            cubicTo(
                w * 0.24f, h * 0.78f,
                w * 0.28f, h * 0.56f,
                w * 0.48f, h * 0.47f
            )
        }
        drawPath(
            path = arcPath,
            brush = Brush.linearGradient(
                colors = listOf(Color(0xFF9EA8FF), Color(0xFFEDE9FE)),
                start = Offset(w * 0.28f, h * 0.82f),
                end = Offset(w * 0.48f, h * 0.47f)
            ),
            style = Stroke(
                width = (w * 0.07f).coerceAtLeast(1.6f),
                cap = StrokeCap.Round
            )
        )

        // 纯白指针 + 晶蓝外描边
        val ptr = Path().apply {
            moveTo(w * 0.48f, h * 0.42f)
            lineTo(w * 0.59f, h * 0.81f)
            lineTo(w * 0.67f, h * 0.72f)
            lineTo(w * 0.77f, h * 0.83f)
            lineTo(w * 0.84f, h * 0.77f)
            lineTo(w * 0.74f, h * 0.66f)
            lineTo(w * 0.84f, h * 0.60f)
            close()
        }
        drawPath(
            path = ptr,
            color = Color(0xFF3291FF),
            style = Stroke(
                width = (w * 0.058f).coerceAtLeast(1.4f),
                join = StrokeJoin.Round
            )
        )
        drawPath(path = ptr, color = Color.White)
    }
}

/** 与 PC 端设备列表完全一致的圆形蓝底电脑/手机徽标（零黑色）。 */
@Composable
fun DeviceCircleBadge(
    active: Boolean,
    size: Dp = 36.dp,
    isPhone: Boolean = false,
    modifier: Modifier = Modifier
) {
    val bgColor = if (active) Pc.accent else Pc.accentSoft
    val fgColor = if (active) Color.White else Pc.accent
    Canvas(modifier = modifier.size(size)) {
        val w = this.size.width
        val h = this.size.height
        drawCircle(color = bgColor)
        val sw = (w * 0.062f).coerceAtLeast(1.5f)
        if (isPhone) {
            // 竖向圆角全面屏手机轮廓
            drawRoundRect(
                color = fgColor,
                topLeft = Offset(w * 0.33f, h * 0.20f),
                size = Size(w * 0.34f, h * 0.60f),
                cornerRadius = CornerRadius(w * 0.07f, h * 0.07f),
                style = Stroke(width = sw)
            )
            // 顶部听筒短条
            drawLine(
                color = fgColor,
                start = Offset(w * 0.44f, h * 0.29f),
                end = Offset(w * 0.56f, h * 0.29f),
                strokeWidth = sw,
                cap = StrokeCap.Round
            )
            // 底部全面屏手势横条
            drawLine(
                color = fgColor,
                start = Offset(w * 0.41f, h * 0.70f),
                end = Offset(w * 0.59f, h * 0.70f),
                strokeWidth = sw,
                cap = StrokeCap.Round
            )
        } else {
            // 显示器外框
            drawRoundRect(
                color = fgColor,
                topLeft = Offset(w * 0.24f, h * 0.27f),
                size = Size(w * 0.52f, h * 0.34f),
                cornerRadius = CornerRadius(w * 0.06f, h * 0.06f),
                style = Stroke(width = sw)
            )
            // 底座横杠
            drawLine(
                color = fgColor,
                start = Offset(w * 0.37f, h * 0.72f),
                end = Offset(w * 0.63f, h * 0.72f),
                strokeWidth = sw,
                cap = StrokeCap.Round
            )
            // 支架短柱
            drawLine(
                color = fgColor,
                start = Offset(w * 0.50f, h * 0.61f),
                end = Offset(w * 0.50f, h * 0.72f),
                strokeWidth = sw,
                cap = StrokeCap.Round
            )
        }
    }
}

/** LiquidGlass 玻璃卡片：66% 半透明白玻璃 + 高光白内边 + 22dp 圆角。 */
@Composable
fun PcCard(
    modifier: Modifier = Modifier,
    padding: Dp = 14.dp,
    containerColor: Color = Pc.glassSurface,
    borderColor: Color = Pc.glassRim,
    content: @Composable ColumnScope.() -> Unit
) {
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(22.dp),
        color = containerColor,
        border = BorderStroke(1.dp, borderColor)
    ) {
        Column(modifier = Modifier.padding(padding), content = content)
    }
}

/** 1×1 移动端冰晶指标拼块：半透玻璃面 + Eyebrow 标签 + 高对比数值 + 胶囊徽章。 */
@Composable
fun BentoKpiTile(
    eyebrow: String,
    value: String,
    pill: String,
    modifier: Modifier = Modifier,
    accentTile: Boolean = false,
    pillActive: Boolean = false,
    onClick: (() -> Unit)? = null
) {
    val bg = if (accentTile) Color(0xFFEDF5FF).copy(alpha = 0.74f) else Pc.glassSurface
    val bd = if (accentTile) Pc.accentBorder.copy(alpha = 0.72f) else Pc.glassRim
    val content: @Composable () -> Unit = {
        Column(modifier = Modifier.padding(horizontal = 14.dp, vertical = 12.dp)) {
            Text(
                eyebrow,
                style = MaterialTheme.typography.labelSmall.copy(letterSpacing = 0.6.sp),
                color = if (accentTile) Pc.heroInk else Pc.text3,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Spacer(Modifier.height(4.dp))
            Text(
                value,
                style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Bold),
                color = if (pillActive) Pc.accent else Pc.text,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Spacer(Modifier.height(8.dp))
            Surface(
                shape = RoundedCornerShape(50),
                color = if (pillActive) Pc.greenSoft.copy(alpha = 0.85f) else Color.White.copy(alpha = 0.56f),
                border = BorderStroke(1.dp, if (pillActive) Pc.greenBorder else Color.White.copy(alpha = 0.82f))
            ) {
                Text(
                    pill,
                    modifier = Modifier.padding(horizontal = 9.dp, vertical = 3.dp),
                    style = MaterialTheme.typography.labelSmall,
                    color = if (pillActive) Pc.green else Pc.text2,
                    fontWeight = FontWeight.Medium,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
    }
    if (onClick != null) {
        Surface(
            onClick = onClick,
            modifier = modifier,
            shape = RoundedCornerShape(22.dp),
            color = bg,
            border = BorderStroke(1.dp, bd)
        ) { content() }
    } else {
        Surface(
            modifier = modifier,
            shape = RoundedCornerShape(22.dp),
            color = bg,
            border = BorderStroke(1.dp, bd)
        ) { content() }
    }
}

/** 主舞台玻璃卡：24dp 大圆角 + 镜面白色描边。 */
@Composable
fun PcGlassCard(
    modifier: Modifier = Modifier,
    padding: Dp = 16.dp,
    cornerRadius: Dp = 24.dp,
    content: @Composable ColumnScope.() -> Unit
) {
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(cornerRadius),
        color = Pc.glassSurface,
        border = BorderStroke(1.dp, Pc.glassRim)
    ) {
        Column(modifier = Modifier.padding(padding), content = content)
    }
}

/** 6 位配对短码分格输入框：冰川雾格 + 电光蓝高亮。 */
@Composable
fun PcSegmentedCodeInput(
    value: String,
    onValueChange: (String) -> Unit,
    modifier: Modifier = Modifier
) {
    val normalized = value.trim()
    val isShortCode = normalized.length <= 6 && !normalized.contains("_") && !normalized.contains("-")
    BasicTextField(
        value = value,
        onValueChange = onValueChange,
        singleLine = true,
        cursorBrush = SolidColor(Pc.accent),
        textStyle = TextStyle(color = Color.Transparent, fontSize = 1.sp),
        keyboardOptions = KeyboardOptions(
            capitalization = KeyboardCapitalization.None,
            autoCorrectEnabled = false,
            keyboardType = KeyboardType.Ascii
        ),
        modifier = modifier.fillMaxWidth(),
        decorationBox = {
            if (isShortCode) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    for (idx in 0 until 6) {
                        val ch = normalized.getOrNull(idx)?.toString() ?: ""
                        val isFilled = ch.isNotEmpty()
                        val isCurrent = idx == normalized.length.coerceAtMost(5)
                        val isMid = idx == 2 || idx == 3
                        val borderColor = when {
                            isCurrent -> Pc.accent
                            isMid && isFilled -> Pc.accentBorder
                            isFilled -> Pc.borderStrong
                            else -> Pc.line
                        }
                        Box(
                            modifier = Modifier
                                .weight(1f)
                                .height(54.dp)
                                .background(
                                    if (isCurrent) Pc.surface else Pc.surface2,
                                    RoundedCornerShape(12.dp)
                                )
                                .border(
                                    if (isCurrent) 1.5.dp else 1.dp,
                                    borderColor,
                                    RoundedCornerShape(12.dp)
                                ),
                            contentAlignment = Alignment.Center
                        ) {
                            Text(
                                text = if (isFilled) ch else "•",
                                style = MaterialTheme.typography.headlineMedium.copy(
                                    fontFamily = Pc.mono,
                                    fontWeight = FontWeight.SemiBold
                                ),
                                color = when {
                                    isFilled && isMid -> Pc.accent
                                    isFilled -> Pc.text
                                    else -> Pc.text3.copy(alpha = 0.55f)
                                }
                            )
                        }
                    }
                }
            } else {
                Box(
                    modifier = Modifier
                        .fillMaxWidth()
                        .height(54.dp)
                        .background(Pc.surface2, RoundedCornerShape(12.dp))
                        .border(1.dp, Pc.accentBorder, RoundedCornerShape(12.dp))
                        .padding(horizontal = 16.dp),
                    contentAlignment = Alignment.CenterStart
                ) {
                    Text(
                        text = value,
                        style = MaterialTheme.typography.bodyLarge.copy(fontFamily = Pc.mono),
                        color = Pc.text,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
    )
}

/** 分组标题：清晰蓝灰字 + 右侧计数/说明。 */
@Composable
fun PcSectionLabel(text: String, trailing: String? = null, modifier: Modifier = Modifier) {
    Row(
        modifier = modifier
            .fillMaxWidth()
            .padding(start = 2.dp, end = 2.dp, bottom = 6.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(
            text,
            style = MaterialTheme.typography.labelMedium.copy(
                fontWeight = FontWeight.SemiBold,
                letterSpacing = 0.1.sp
            ),
            color = Pc.text2
        )
        if (trailing != null) {
            Spacer(Modifier.weight(1f))
            Text(trailing, style = MaterialTheme.typography.labelSmall, color = Pc.text3)
        }
    }
}

/** 冰晶胶囊芯片：全圆角胶囊 + 半透明淡蓝晶体高亮。 */
@Composable
fun PcChip(
    label: String,
    selected: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    val interactionSource = remember { MutableInteractionSource() }
    val scale = rememberPressScale(interactionSource)
    Surface(
        onClick = onClick,
        interactionSource = interactionSource,
        modifier = modifier
            .heightIn(min = 36.dp)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            },
        shape = RoundedCornerShape(50),
        color = if (selected) Pc.crystalPrimaryBg else Color.White.copy(alpha = 0.46f),
        border = BorderStroke(1.dp, if (selected) Pc.crystalPrimaryRim else Color.White.copy(alpha = 0.78f))
    ) {
        Box(
            modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp),
            contentAlignment = Alignment.Center
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                color = if (selected) Pc.heroInk else Pc.text2,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                maxLines = 1
            )
        }
    }
}

/** 主按钮：LiquidGlass 冰晶高透全胶囊（淡蓝透光晶体 + 蓝晶描边 + 高对比深蓝字）。 */
@Composable
fun PcPrimaryButton(
    text: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    loading: Boolean = false,
    onClick: () -> Unit
) {
    val interactionSource = remember { MutableInteractionSource() }
    val scale = rememberPressScale(interactionSource)
    val shape = RoundedCornerShape(50)
    val active = enabled && !loading
    Box(
        modifier = modifier
            .height(48.dp)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            }
            .clip(shape)
            .then(
                if (enabled) {
                    Modifier
                        .background(Color.White.copy(alpha = 0.45f), shape)
                        .background(
                            Brush.horizontalGradient(
                                listOf(
                                    Color(0xFF3291FF).copy(alpha = 0.30f),
                                    Color(0xFF5B7CFF).copy(alpha = 0.26f)
                                )
                            ),
                            shape
                        )
                        .border(1.dp, Pc.crystalPrimaryRim, shape)
                } else {
                    Modifier
                        .background(Color.White.copy(alpha = 0.35f), shape)
                        .border(1.dp, Pc.line, shape)
                }
            )
            .clickable(
                enabled = active,
                interactionSource = interactionSource,
                indication = null,
                onClick = onClick
            ),
        contentAlignment = Alignment.Center
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 18.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (loading) {
                CircularProgressIndicator(
                    modifier = Modifier.size(16.dp),
                    strokeWidth = 2.dp,
                    color = if (enabled) Pc.heroInk else Pc.text3
                )
                Spacer(Modifier.width(10.dp))
            }
            Text(
                text = text,
                style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Bold),
                color = if (enabled) Pc.heroInk else Pc.text3,
                maxLines = 1
            )
        }
    }
}

/** 次级按钮：透明冰晶白胶囊（半透明磨砂白 + 白色镜面高光边）。 */
@Composable
fun PcGhostButton(
    text: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onClick: () -> Unit
) {
    val interactionSource = remember { MutableInteractionSource() }
    val scale = rememberPressScale(interactionSource)
    Surface(
        onClick = onClick,
        enabled = enabled,
        interactionSource = interactionSource,
        modifier = modifier
            .height(44.dp)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            },
        shape = RoundedCornerShape(50),
        color = Color.White.copy(alpha = 0.46f),
        border = BorderStroke(1.dp, Color.White.copy(alpha = 0.80f))
    ) {
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(44.dp)
                .padding(horizontal = 16.dp),
            contentAlignment = Alignment.Center
        ) {
            Text(
                text = text,
                style = MaterialTheme.typography.labelLarge,
                color = if (enabled) Pc.text else Pc.text3,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

/** 状态点：薄荷绿表示在线/活跃，灰蓝表示离线。 */
@Composable
fun StatusDot(active: Boolean, size: Dp = 7.dp, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .size(size)
            .background(if (active) Pc.green else Pc.text3, CircleShape)
    )
}

/** 亮色冰川桌面缩略图（零黑色）：电光蓝→天空青壁纸 + 磨砂白窗 + 纯白指针。 */
@Composable
fun MiniDesktopThumb(modifier: Modifier = Modifier) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        drawRoundRect(
            brush = Brush.linearGradient(
                listOf(Color(0xFF2882FF), Color(0xFF7864FF)),
                start = Offset(0f, h),
                end = Offset(w, 0f)
            ),
            cornerRadius = CornerRadius(w * 0.14f)
        )
        val winW = w * 0.64f
        val winH = h * 0.56f
        val winX = w * 0.14f
        val winY = h * 0.18f
        drawRoundRect(
            color = Color.White.copy(alpha = 0.88f),
            topLeft = Offset(winX, winY),
            size = Size(winW, winH),
            cornerRadius = CornerRadius(w * 0.05f)
        )
        drawRoundRect(
            color = Color(0xFFDCEEFF),
            topLeft = Offset(winX, winY),
            size = Size(winW, winH * 0.20f),
            cornerRadius = CornerRadius(w * 0.05f)
        )
        repeat(2) { i ->
            drawRoundRect(
                color = Color(0xFFEDF0F5),
                topLeft = Offset(winX + winW * 0.10f, winY + winH * (0.38f + i * 0.22f)),
                size = Size(winW * (0.68f - i * 0.16f), winH * 0.08f),
                cornerRadius = CornerRadius(2f)
            )
        }
        val c = Offset(w * 0.70f, h * 0.54f)
        val p = Path().apply {
            moveTo(c.x, c.y)
            lineTo(c.x + w * 0.04f, c.y + h * 0.28f)
            lineTo(c.x + w * 0.09f, c.y + h * 0.22f)
            lineTo(c.x + w * 0.15f, c.y + h * 0.32f)
            lineTo(c.x + w * 0.19f, c.y + h * 0.28f)
            lineTo(c.x + w * 0.13f, c.y + h * 0.18f)
            lineTo(c.x + w * 0.20f, c.y + h * 0.15f)
            close()
        }
        drawPath(p, color = Color(0xFF3291FF), style = Stroke(width = 2.2f, join = StrokeJoin.Round))
        drawPath(p, color = Color.White)
    }
}

/** 指标条：数字等宽，标签弱化。 */
@Composable
fun PcMetric(value: String, unit: String, label: String, modifier: Modifier = Modifier) {
    Column(modifier = modifier) {
        Row(verticalAlignment = Alignment.Bottom) {
            Text(
                value,
                style = MaterialTheme.typography.headlineMedium,
                color = Pc.text,
                fontFamily = Pc.mono
            )
            if (unit.isNotEmpty()) {
                Text(
                    unit,
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3,
                    modifier = Modifier.padding(start = 3.dp, bottom = 3.dp)
                )
            }
        }
        Text(label, style = MaterialTheme.typography.labelSmall, color = Pc.text3)
    }
}
