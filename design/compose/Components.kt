package com.agilecapsule.remotepc.ui.theme

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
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
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

/** 一档容器：比底色亮一档 + 1px 描边，不靠阴影堆层级。 */
@Composable
fun PcCard(
    modifier: Modifier = Modifier,
    padding: Dp = 14.dp,
    content: @Composable ColumnScope.() -> Unit
) {
    Surface(
        modifier = modifier,
        shape = RoundedCornerShape(14.dp),
        color = Pc.surface,
        border = BorderStroke(1.dp, Pc.line)
    ) {
        Column(modifier = Modifier.padding(padding), content = content)
    }
}

/** 分组标题，右侧可挂当前值。 */
@Composable
fun PcSectionLabel(text: String, trailing: String? = null, modifier: Modifier = Modifier) {
    Row(
        modifier = modifier.fillMaxWidth().padding(horizontal = 2.dp, vertical = 2.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(text, style = MaterialTheme.typography.labelLarge, color = Pc.text)
        if (trailing != null) {
            Spacer(Modifier.weight(1f))
            Text(trailing, style = MaterialTheme.typography.labelSmall, color = Pc.text3)
        }
    }
}

/** 选中态芯片：选中的那一枚才拿绿色。 */
@Composable
fun PcChip(
    label: String,
    selected: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        modifier = modifier.heightIn(min = 32.dp),
        shape = RoundedCornerShape(9.dp),
        color = if (selected) Pc.accentSoft else Pc.surface2,
        border = BorderStroke(
            1.dp,
            if (selected) Pc.accent.copy(alpha = 0.42f) else Pc.line
        )
    ) {
        Box(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 7.dp),
            contentAlignment = Alignment.Center
        ) {
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                color = if (selected) Pc.accent else Pc.text2,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                maxLines = 1
            )
        }
    }
}

/** 主按钮：信号绿底 + 深色字，高度 48。 */
@Composable
fun PcPrimaryButton(
    text: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    loading: Boolean = false,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        enabled = enabled && !loading,
        modifier = modifier.height(48.dp),
        shape = RoundedCornerShape(12.dp),
        color = if (enabled) Pc.accent else Pc.surface2,
        border = if (enabled) null else BorderStroke(1.dp, Pc.line)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth().height(48.dp).padding(horizontal = 18.dp),
            horizontalArrangement = Arrangement.Center,
            verticalAlignment = Alignment.CenterVertically
        ) {
            if (loading) {
                CircularProgressIndicator(
                    modifier = Modifier.size(16.dp),
                    strokeWidth = 2.dp,
                    color = Pc.text
                )
                Spacer(Modifier.width(10.dp))
            }
            Text(
                text = text,
                style = MaterialTheme.typography.labelLarge,
                color = if (enabled) Color(0xFF04160F) else Pc.text3,
                maxLines = 1
            )
        }
    }
}

/** 次级按钮：透明底 + 描边。 */
@Composable
fun PcGhostButton(
    text: String,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.height(44.dp),
        shape = RoundedCornerShape(12.dp),
        color = Color.Transparent,
        border = BorderStroke(1.dp, Pc.line)
    ) {
        Box(
            modifier = Modifier.fillMaxWidth().height(44.dp).padding(horizontal = 14.dp),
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

/** 状态点：绿色只表示链路活着，所以不做呼吸动画以外的花样。 */
@Composable
fun StatusDot(active: Boolean, size: Dp = 6.dp, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .size(size)
            .background(if (active) Pc.accent else Pc.text3, CircleShape)
    )
}

/** 连接页缩略图：深色壁纸 + 白色窗口 + 绿色指针，比一块白方块更像桌面。 */
@Composable
fun MiniDesktopThumb(modifier: Modifier = Modifier) {
    Canvas(modifier = modifier) {
        val w = size.width
        val h = size.height
        drawRoundRect(
            brush = Brush.linearGradient(
                listOf(Color(0xFF1B4FA8), Color(0xFF0A1A33), Color(0xFF7A3BD1)),
                start = Offset(0f, 0f),
                end = Offset(w, h)
            ),
            cornerRadius = CornerRadius(w * 0.11f)
        )
        // 窗口
        val winW = w * 0.66f
        val winH = h * 0.56f
        val winX = w * 0.13f
        val winY = h * 0.17f
        drawRoundRect(
            color = Color(0xFFF2F5F9).copy(alpha = 0.94f),
            topLeft = Offset(winX, winY),
            size = Size(winW, winH),
            cornerRadius = CornerRadius(w * 0.03f)
        )
        // 标题条
        drawRect(
            color = Color(0xFFE4E9F0),
            topLeft = Offset(winX, winY),
            size = Size(winW, winH * 0.18f)
        )
        // 三行占位
        repeat(3) { i ->
            drawRoundRect(
                color = Color(0xFFD7DEE8),
                topLeft = Offset(winX + winW * 0.08f, winY + winH * (0.30f + i * 0.19f)),
                size = Size(winW * 0.66f, winH * 0.06f),
                cornerRadius = CornerRadius(1.5f)
            )
        }
        // 任务栏
        drawRect(
            color = Color(0xCC0A0F16),
            topLeft = Offset(0f, h - h * 0.14f),
            size = Size(w, h * 0.14f)
        )
        // 绿色指针
        val c = Offset(w * 0.80f, h * 0.62f)
        val p = Path().apply {
            moveTo(c.x, c.y)
            lineTo(c.x + w * 0.045f, c.y + h * 0.10f)
            lineTo(c.x + w * 0.020f, c.y + h * 0.105f)
            lineTo(c.x + w * 0.035f, c.y + h * 0.17f)
            lineTo(c.x + w * 0.020f, c.y + h * 0.175f)
            lineTo(c.x + w * 0.006f, c.y + h * 0.11f)
            lineTo(c.x, c.y + h * 0.145f)
            close()
        }
        drawPath(p, color = Color(0xFF35E0A1))
        drawRoundRect(
            color = Color.White.copy(alpha = 0.10f),
            cornerRadius = CornerRadius(w * 0.11f),
            style = Stroke(width = 1f)
        )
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
