package com.agilecapsule.remotepc.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.animateIntOffsetAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Apps
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.FitScreen
import androidx.compose.material.icons.filled.Home
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.LinkOff
import androidx.compose.material.icons.filled.MoreHoriz
import androidx.compose.material.icons.filled.Notifications
import androidx.compose.material.icons.filled.PhoneAndroid
import androidx.compose.material.icons.filled.PowerSettingsNew
import androidx.compose.material.icons.filled.ScreenRotation
import androidx.compose.material.icons.filled.Screenshot
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.VolumeDown
import androidx.compose.material.icons.filled.VolumeOff
import androidx.compose.material.icons.filled.VolumeUp
import androidx.compose.material.icons.filled.ZoomOutMap
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agilecapsule.remotepc.contract.IceLinkMode
import com.agilecapsule.remotepc.contract.LinkCategory
import com.agilecapsule.remotepc.contract.RemoteSessionUiState
import com.agilecapsule.remotepc.ui.theme.Pc
import kotlinx.coroutines.delay
import kotlin.math.roundToInt

// LiquidGlass-Vue 冰晶高透磨砂白浮层色板（与 PC 端 pc-client / pc-agent 100% 同步）
private val PhoneGlassBg = Color(0xDCEDF5FF)
private val PhoneGlassSurface = Color(0xE8FFFFFF)
private val PhoneGlassTile = Color(0xCFF4F8FE)
private val PhoneGlassLine = Color(0xFFDCE5F2)
private val PhoneGlassInk = Color(0xFF14171F)
private val PhoneGlassInk2 = Color(0xFF4B5568)

/**
 * 手机控手机触摸脉冲反馈：手指轻触远端手机画面时，在落点播放 240ms 冰川蓝轻盈水波环，
 * 既确认触控已送达远端，又完全不遮挡画面内容。
 */
@Composable
fun PhoneTouchRippleOverlay(
    ripplePos: Offset?,
    rippleSeq: Int,
    modifier: Modifier = Modifier
) {
    val progress = remember { Animatable(1f) }
    var lastPos by remember { mutableStateOf<Offset?>(null) }

    LaunchedEffect(rippleSeq) {
        if (rippleSeq > 0 && ripplePos != null) {
            lastPos = ripplePos
            progress.snapTo(0f)
            progress.animateTo(
                targetValue = 1f,
                animationSpec = tween(durationMillis = 240, easing = FastOutSlowInEasing)
            )
        }
    }

    val center = lastPos
    val t = progress.value
    if (center != null && t < 0.99f) {
        val density = LocalDensity.current
        val accentColor = Pc.accent
        Canvas(modifier = modifier.fillMaxSize()) {
            val minR = with(density) { 8.dp.toPx() }
            val maxR = with(density) { 26.dp.toPx() }
            val radius = minR + (maxR - minR) * t
            val alpha = (1f - t).coerceIn(0f, 1f)
            drawCircle(
                color = accentColor.copy(alpha = 0.22f * alpha),
                radius = radius * 0.72f,
                center = center
            )
            drawCircle(
                color = accentColor.copy(alpha = 0.78f * alpha),
                radius = radius,
                center = center,
                style = Stroke(width = with(density) { 2.dp.toPx() })
            )
        }
    }
}

/**
 * 手机控手机顶部轻盈状态胶囊（参考 Easycontrol / Scrcpy-mobile 极简单行 HUD）：
 * 显示：手机图标 + 被控机型 + 实时连接绿点 + FPS/RTT + 音频/防误触微标；
 * 单击直接打开手机专属控制面板（绝不打开 PC 控制台）。
 */
@Composable
fun PhoneRemoteTopPill(
    uiState: RemoteSessionUiState,
    isWatchOnly: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier
) {
    val dotColor = when {
        uiState.reconnectAttempt > 0 -> Pc.warn
        uiState.linkMode == IceLinkMode.DISCONNECTED -> Pc.danger
        uiState.rttMs in 1..40 -> Pc.green
        uiState.rttMs in 41..90 -> Pc.accent
        else -> Pc.warn
    }
    val fps = uiState.decodeFps.roundToInt()
    val metrics = buildString {
        if (fps > 0) append("${fps}fps")
        if (uiState.rttMs > 0) {
            if (isNotEmpty()) append(" · ")
            append("${uiState.rttMs}ms")
        }
        if (isEmpty()) {
            append(if (uiState.reconnectAttempt > 0) "重连中" else "已连接")
        }
    }
    val title = uiState.remoteDeviceName.ifBlank { "远端手机" }

    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(999.dp),
        color = PhoneGlassBg,
        border = BorderStroke(1.dp, PhoneGlassLine),
        shadowElevation = 4.dp,
        modifier = modifier
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp)
        ) {
            Box(
                modifier = Modifier
                    .size(18.dp)
                    .clip(CircleShape)
                    .background(Pc.accentSoft),
                contentAlignment = Alignment.Center
            ) {
                Icon(
                    imageVector = Icons.Default.PhoneAndroid,
                    contentDescription = null,
                    tint = Pc.accent,
                    modifier = Modifier.size(12.dp)
                )
            }
            Text(
                text = title,
                color = PhoneGlassInk,
                style = MaterialTheme.typography.labelMedium,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                modifier = Modifier.widthIn(max = 112.dp)
            )
            Box(
                modifier = Modifier
                    .size(6.dp)
                    .clip(CircleShape)
                    .background(dotColor)
            )
            Text(
                text = metrics,
                color = PhoneGlassInk2,
                style = MaterialTheme.typography.labelSmall,
                maxLines = 1
            )
            if (isWatchOnly) {
                PhoneMiniTag("仅观看", Pc.warnSoft, Pc.warn)
            } else if (uiState.remotePhoneSpeakerMuted) {
                PhoneMiniTag("仅本机播", Pc.accentSoft, Pc.accent)
            } else if (uiState.remoteAudioMuted) {
                Icon(
                    imageVector = Icons.Default.VolumeOff,
                    contentDescription = "已静音",
                    tint = PhoneGlassInk2,
                    modifier = Modifier.size(13.dp)
                )
            }
        }
    }
}

@Composable
private fun PhoneMiniTag(
    label: String,
    bg: Color,
    fg: Color
) {
    Box(
        modifier = Modifier
            .clip(RoundedCornerShape(999.dp))
            .background(bg)
            .padding(horizontal = 6.dp, vertical = 1.dp)
    ) {
        Text(
            text = label,
            color = fg,
            fontSize = 10.sp,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1
        )
    }
}

/**
 * 手机控手机边缘贴靠悬浮球 + 单手快捷微栏（融合 Easycontrol 侧边拉条 + QuickBall 边缘交互）：
 * - 自由上下拖拽、左右跨边拖拽，松手后弹性吸附到最近侧边缘；
 * - 静止 3.5 秒自动半透明收轻，横屏打游戏/看剧零打扰；
 * - 单击展开贴边快捷竖条（返回 / 主页 / 多任务 / 本机声音 / 全部面板），单拇指全覆盖。
 */
@Composable
fun PhoneEdgeQuickBall(
    containerW: Float,
    containerH: Float,
    rttMs: Int,
    reconnecting: Boolean,
    remoteAudioMuted: Boolean,
    remotePhoneSpeakerMuted: Boolean,
    isWatchOnly: Boolean,
    onAction: (String) -> Unit,
    onToggleLocalAudioMute: () -> Unit,
    onOpenSheet: () -> Unit
) {
    val density = LocalDensity.current
    val haptic = LocalHapticFeedback.current
    val ballPx = with(density) { 42.dp.toPx() }
    val marginPx = with(density) { 8.dp.toPx() }
    val minY = with(density) { 64.dp.toPx() }
    val maxY = (containerH - ballPx - with(density) { 88.dp.toPx() }).coerceAtLeast(minY)

    var dockedRight by remember { mutableStateOf(true) }
    var yFraction by remember { mutableFloatStateOf(0.46f) }
    var dragging by remember { mutableStateOf(false) }
    var dragX by remember { mutableFloatStateOf(0f) }
    var dragY by remember { mutableFloatStateOf(0f) }
    var expanded by remember { mutableStateOf(false) }
    var interactSeq by remember { mutableStateOf(0) }
    var idleDimmed by remember { mutableStateOf(false) }

    LaunchedEffect(interactSeq, expanded, dragging) {
        if (expanded || dragging) {
            idleDimmed = false
        } else {
            idleDimmed = false
            delay(3500L)
            idleDimmed = true
        }
    }

    val ballAlpha by animateFloatAsState(
        targetValue = if (idleDimmed) 0.56f else 1f,
        animationSpec = tween(280),
        label = "phoneBallAlpha"
    )

    val restX = if (dockedRight) {
        (containerW - ballPx - marginPx).coerceAtLeast(marginPx)
    } else {
        marginPx
    }
    val restY = (minY + (maxY - minY) * yFraction).coerceIn(minY, maxY)

    val animatedOffset by animateIntOffsetAsState(
        targetValue = IntOffset(
            x = (if (dragging) dragX else restX).roundToInt(),
            y = (if (dragging) dragY else restY).roundToInt()
        ),
        animationSpec = spring(
            dampingRatio = Spring.DampingRatioMediumBouncy,
            stiffness = Spring.StiffnessMedium
        ),
        label = "phoneBallOffset"
    )

    // 展开时点空白处自动收起
    if (expanded) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null
                ) { expanded = false }
        )
    }

    val dotColor = when {
        reconnecting -> Pc.warn
        isWatchOnly -> Pc.warn
        rttMs in 1..40 -> Pc.green
        rttMs in 41..90 -> Pc.accent
        else -> Pc.green
    }

    // 根据贴靠在左侧还是右侧，计算竖条与悬浮球的整体垂直坐标，避免溢出底部
    val stripHeightPx = with(density) { 252.dp.toPx() }
    val stripY = if (expanded) {
        animatedOffset.y.toFloat().coerceIn(
            minY,
            (containerH - stripHeightPx - with(density) { 28.dp.toPx() }).coerceAtLeast(minY)
        ).roundToInt()
    } else {
        animatedOffset.y
    }

    Box(
        modifier = Modifier
            .offset { IntOffset(animatedOffset.x, stripY) }
            .alpha(ballAlpha)
    ) {
        AnimatedVisibility(
            visible = expanded,
            enter = fadeIn(tween(140)) + expandVertically(expandFrom = Alignment.CenterVertically),
            exit = fadeOut(tween(120)) + shrinkVertically(shrinkTowards = Alignment.CenterVertically)
        ) {
            Surface(
                shape = RoundedCornerShape(22.dp),
                color = PhoneGlassSurface,
                border = BorderStroke(1.dp, PhoneGlassLine),
                shadowElevation = 8.dp,
                modifier = Modifier.width(44.dp)
            ) {
                Column(
                    horizontalAlignment = Alignment.CenterHorizontally,
                    verticalArrangement = Arrangement.spacedBy(2.dp),
                    modifier = Modifier.padding(vertical = 6.dp)
                ) {
                    PhoneEdgeMiniButton(
                        icon = Icons.AutoMirrored.Filled.ArrowBack,
                        contentDescription = "返回",
                        tint = PhoneGlassInk
                    ) {
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        onAction("back")
                    }
                    PhoneEdgeMiniButton(
                        icon = Icons.Default.Home,
                        contentDescription = "主页",
                        tint = PhoneGlassInk
                    ) {
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        onAction("home")
                    }
                    PhoneEdgeMiniButton(
                        icon = Icons.Default.Apps,
                        contentDescription = "多任务",
                        tint = PhoneGlassInk
                    ) {
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        onAction("recents")
                    }
                    PhoneEdgeMiniButton(
                        icon = if (remoteAudioMuted) Icons.Default.VolumeOff else Icons.Default.VolumeUp,
                        contentDescription = "声音开关",
                        tint = when {
                            remoteAudioMuted -> PhoneGlassInk2
                            remotePhoneSpeakerMuted -> Pc.accent
                            else -> Pc.green
                        }
                    ) {
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        onToggleLocalAudioMute()
                    }
                    HorizontalDivider(
                        color = PhoneGlassLine.copy(alpha = 0.7f),
                        modifier = Modifier
                            .width(22.dp)
                            .padding(vertical = 2.dp)
                    )
                    PhoneEdgeMiniButton(
                        icon = Icons.Default.Tune,
                        contentDescription = "全部控制",
                        tint = Pc.accent
                    ) {
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        expanded = false
                        onOpenSheet()
                    }
                    PhoneEdgeMiniButton(
                        icon = Icons.Default.Close,
                        contentDescription = "收起",
                        tint = PhoneGlassInk2
                    ) {
                        expanded = false
                        interactSeq++
                    }
                }
            }
        }

        if (!expanded) {
            Surface(
                onClick = {
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    interactSeq++
                    expanded = true
                },
                shape = CircleShape,
                color = PhoneGlassBg,
                border = BorderStroke(1.2.dp, PhoneGlassLine),
                shadowElevation = 6.dp,
                modifier = Modifier
                    .size(42.dp)
                    .pointerInput(containerW, containerH) {
                        detectDragGestures(
                            onDragStart = {
                                dragging = true
                                dragX = restX
                                dragY = restY
                                interactSeq++
                            },
                            onDragEnd = {
                                dragging = false
                                dockedRight = dragX + ballPx / 2f >= containerW / 2f
                                val span = (maxY - minY).coerceAtLeast(1f)
                                yFraction = ((dragY - minY) / span).coerceIn(0f, 1f)
                                interactSeq++
                            },
                            onDragCancel = {
                                dragging = false
                                interactSeq++
                            },
                            onDrag = { change, dragAmount ->
                                change.consume()
                                dragX = (dragX + dragAmount.x).coerceIn(
                                    marginPx,
                                    (containerW - ballPx - marginPx).coerceAtLeast(marginPx)
                                )
                                dragY = (dragY + dragAmount.y).coerceIn(minY, maxY)
                            }
                        )
                    }
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(
                        imageVector = Icons.Default.PhoneAndroid,
                        contentDescription = "手机控制球",
                        tint = Pc.accent,
                        modifier = Modifier.size(19.dp)
                    )
                    // 右上角实时状态小圆点
                    Box(
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .padding(top = 7.dp, end = 7.dp)
                            .size(7.dp)
                            .clip(CircleShape)
                            .background(Color.White)
                            .padding(1.2.dp)
                            .clip(CircleShape)
                            .background(dotColor)
                    )
                }
            }
        }
    }
}

@Composable
private fun PhoneEdgeMiniButton(
    icon: ImageVector,
    contentDescription: String,
    tint: Color,
    onClick: () -> Unit
) {
    Box(
        modifier = Modifier
            .size(36.dp)
            .clip(CircleShape)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = tint,
            modifier = Modifier.size(19.dp)
        )
    }
}

/**
 * 可一键隐藏的超薄磨砂底栏导航胶囊（参考 Scrcpy-mobile / Easycontrol 极简三键胶囊）：
 * 纯矢量图标无臃肿文字，竖屏/横屏均极省空间；看视频或玩游戏时可在控制面板里一键隐藏。
 */
@Composable
fun PhoneSlimNavBar(
    remoteAudioMuted: Boolean,
    remotePhoneSpeakerMuted: Boolean,
    onAction: (String) -> Unit,
    onToggleLocalAudioMute: () -> Unit,
    onOpenSheet: () -> Unit,
    modifier: Modifier = Modifier
) {
    val haptic = LocalHapticFeedback.current
    Surface(
        shape = RoundedCornerShape(999.dp),
        color = PhoneGlassBg,
        border = BorderStroke(1.dp, PhoneGlassLine),
        shadowElevation = 6.dp,
        modifier = modifier.padding(bottom = 10.dp)
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp)
        ) {
            PhoneSlimIconButton(
                icon = Icons.AutoMirrored.Filled.ArrowBack,
                label = "返回",
                tint = PhoneGlassInk
            ) {
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onAction("back")
            }
            PhoneSlimIconButton(
                icon = Icons.Default.Home,
                label = "主页",
                tint = PhoneGlassInk
            ) {
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onAction("home")
            }
            PhoneSlimIconButton(
                icon = Icons.Default.Apps,
                label = "最近任务",
                tint = PhoneGlassInk
            ) {
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onAction("recents")
            }
            Box(
                modifier = Modifier
                    .padding(horizontal = 3.dp)
                    .width(1.dp)
                    .height(18.dp)
                    .background(PhoneGlassLine)
            )
            PhoneSlimIconButton(
                icon = if (remoteAudioMuted) Icons.Default.VolumeOff else Icons.Default.VolumeUp,
                label = "声音",
                tint = when {
                    remoteAudioMuted -> PhoneGlassInk2
                    remotePhoneSpeakerMuted -> Pc.accent
                    else -> Pc.green
                },
                bg = when {
                    remoteAudioMuted -> Color.Transparent
                    remotePhoneSpeakerMuted -> Pc.accentSoft
                    else -> Pc.greenSoft
                }
            ) {
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onToggleLocalAudioMute()
            }
            PhoneSlimIconButton(
                icon = Icons.Default.MoreHoriz,
                label = "更多控制",
                tint = Pc.accent,
                bg = Pc.accentSoft
            ) {
                haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                onOpenSheet()
            }
        }
    }
}

@Composable
private fun PhoneSlimIconButton(
    icon: ImageVector,
    label: String,
    tint: Color,
    bg: Color = Color.Transparent,
    onClick: () -> Unit
) {
    Box(
        modifier = Modifier
            .size(width = 44.dp, height = 34.dp)
            .clip(RoundedCornerShape(999.dp))
            .background(bg)
            .clickable(onClick = onClick),
        contentAlignment = Alignment.Center
    ) {
        Icon(
            imageVector = icon,
            contentDescription = label,
            tint = tint,
            modifier = Modifier.size(19.dp)
        )
    }
}

/**
 * 手机控手机专属控制面板（完全独立于 PC ControlHubPanel）：
 * 参考 RustDesk 移动端控制面板 + Easycontrol 快捷工具矩阵，零 Windows/键鼠冗余项。
 */
@Composable
fun PhoneControlSheet(
    visible: Boolean,
    uiState: RemoteSessionUiState,
    isPortrait: Boolean,
    maxPanelHeight: Dp,
    effectiveStreamW: Int,
    effectiveStreamH: Int,
    isWatchOnly: Boolean,
    showTopPill: Boolean,
    showSlimNav: Boolean,
    fillViewport: Boolean,
    orientationMode: Int,
    isZoomed: Boolean,
    onAction: (String) -> Unit,
    onToggleLocalAudioMute: () -> Unit,
    onTogglePhoneSpeakerMute: () -> Unit,
    onOpenImeKeyboard: () -> Unit,
    onPushClipboard: () -> Unit,
    onCycleOrientation: () -> Unit,
    onToggleFillViewport: () -> Unit,
    onToggleSlimNav: () -> Unit,
    onToggleTopPill: () -> Unit,
    onToggleWatchOnly: () -> Unit,
    onToggleDetailedStatsHud: () -> Unit,
    onResetZoom: () -> Unit,
    onClose: () -> Unit,
    onDisconnect: () -> Unit
) {
    val haptic = LocalHapticFeedback.current

    // 半透明冰蓝遮罩
    AnimatedVisibility(
        visible = visible,
        enter = fadeIn(tween(160)),
        exit = fadeOut(tween(140)),
        modifier = Modifier.fillMaxSize()
    ) {
        Box(
            modifier = Modifier
                .fillMaxSize()
                .background(Color(0x4A162842))
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null
                ) { onClose() }
        )
    }

    Box(
        modifier = Modifier.fillMaxSize(),
        contentAlignment = Alignment.BottomCenter
    ) {
        AnimatedVisibility(
            visible = visible,
            enter = fadeIn(tween(160)) + scaleIn(initialScale = 0.96f) + slideInVertically { it / 5 },
            exit = fadeOut(tween(130)) + scaleOut(targetScale = 0.97f) + slideOutVertically { it / 5 },
            modifier = Modifier
                .then(
                    if (isPortrait) Modifier.fillMaxWidth()
                    else Modifier
                        .widthIn(max = 520.dp)
                        .fillMaxWidth()
                )
        ) {
            Surface(
                shape = RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp),
                color = PhoneGlassSurface,
                border = BorderStroke(1.dp, PhoneGlassLine),
                shadowElevation = 14.dp,
                modifier = Modifier
                    .heightIn(max = maxPanelHeight)
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null
                    ) {}
            ) {
                Column(
                    modifier = Modifier
                        .fillMaxWidth()
                        .navigationBarsPadding()
                        .verticalScroll(rememberScrollState())
                        .padding(horizontal = 16.dp, vertical = 12.dp),
                    verticalArrangement = Arrangement.spacedBy(12.dp)
                ) {
                    // 顶部轻巧拖拽条
                    Box(
                        modifier = Modifier.fillMaxWidth(),
                        contentAlignment = Alignment.Center
                    ) {
                        Box(
                            modifier = Modifier
                                .width(38.dp)
                                .height(4.dp)
                                .clip(RoundedCornerShape(999.dp))
                                .background(PhoneGlassLine)
                        )
                    }

                    // 1. 头部：手机图标 + 被控设备名 + 实时链路信息 + 断开按钮
                    PhoneSheetHeader(
                        uiState = uiState,
                        effectiveStreamW = effectiveStreamW,
                        effectiveStreamH = effectiveStreamH,
                        onDisconnect = {
                            onClose()
                            onDisconnect()
                        },
                        onClose = onClose
                    )

                    // 2. 系统物理/导航键（4 等宽触感键）
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        PhoneNavKeyTile(
                            icon = Icons.AutoMirrored.Filled.ArrowBack,
                            label = "返回",
                            modifier = Modifier.weight(1f)
                        ) {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onAction("back")
                        }
                        PhoneNavKeyTile(
                            icon = Icons.Default.Home,
                            label = "主页",
                            modifier = Modifier.weight(1f)
                        ) {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onAction("home")
                        }
                        PhoneNavKeyTile(
                            icon = Icons.Default.Apps,
                            label = "多任务",
                            modifier = Modifier.weight(1f)
                        ) {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onAction("recents")
                        }
                        PhoneNavKeyTile(
                            icon = Icons.Default.Notifications,
                            label = "通知栏",
                            modifier = Modifier.weight(1f)
                        ) {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onAction("notifications")
                            onClose()
                        }
                    }

                    // 3. 声音与音量专属卡片（支持「本机声音开关」+「对方手机静音·仅本机播」+ 音量加减）
                    PhoneAudioCard(
                        remoteAudioMuted = uiState.remoteAudioMuted,
                        remotePhoneSpeakerMuted = uiState.remotePhoneSpeakerMuted,
                        onToggleLocalAudioMute = {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onToggleLocalAudioMute()
                        },
                        onTogglePhoneSpeakerMute = {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onTogglePhoneSpeakerMute()
                        },
                        onVolDown = {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onAction("vol_down")
                        },
                        onVolUp = {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onAction("vol_up")
                        }
                    )

                    // 4. 快捷工具矩阵（2 行 × 4 列，全部是手机端真实高频动作）
                    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            PhoneToolTile(
                                icon = Icons.Default.Keyboard,
                                label = "输入文字",
                                modifier = Modifier.weight(1f)
                            ) {
                                onClose()
                                onOpenImeKeyboard()
                            }
                            PhoneToolTile(
                                icon = Icons.Default.ContentPaste,
                                label = "发剪贴板",
                                modifier = Modifier.weight(1f)
                            ) {
                                onPushClipboard()
                                onClose()
                            }
                            PhoneToolTile(
                                icon = Icons.Default.Tune,
                                label = "控制中心",
                                modifier = Modifier.weight(1f)
                            ) {
                                onAction("quick_settings")
                                onClose()
                            }
                            PhoneToolTile(
                                icon = Icons.Default.Screenshot,
                                label = "远端截屏",
                                modifier = Modifier.weight(1f)
                            ) {
                                onAction("screenshot")
                                onClose()
                            }
                        }

                        Row(
                            modifier = Modifier.fillMaxWidth(),
                            horizontalArrangement = Arrangement.spacedBy(8.dp)
                        ) {
                            val orientLabel = when (orientationMode) {
                                1 -> "锁定横屏"
                                2 -> "锁定竖屏"
                                else -> "自动旋转"
                            }
                            PhoneToolTile(
                                icon = Icons.Default.ScreenRotation,
                                label = orientLabel,
                                active = orientationMode != 0,
                                modifier = Modifier.weight(1f)
                            ) { onCycleOrientation() }

                            PhoneToolTile(
                                icon = Icons.Default.FitScreen,
                                label = if (fillViewport) "铺满屏幕" else "适应屏幕",
                                active = fillViewport,
                                modifier = Modifier.weight(1f)
                            ) { onToggleFillViewport() }

                            PhoneToolTile(
                                icon = if (isWatchOnly) Icons.Default.Visibility else Icons.Default.VisibilityOff,
                                label = if (isWatchOnly) "仅观看中" else "防误触",
                                active = isWatchOnly,
                                modifier = Modifier.weight(1f)
                            ) {
                                onToggleWatchOnly()
                                onClose()
                            }

                            PhoneToolTile(
                                icon = Icons.Default.PowerSettingsNew,
                                label = "锁屏",
                                danger = true,
                                modifier = Modifier.weight(1f)
                            ) {
                                onAction("power")
                                onClose()
                            }
                        }
                    }

                    // 5. 界面显示开关条（底栏胶囊 / 顶部状态 / 性能监控 / 重置缩放）
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        PhoneFooterPill(
                            label = if (showSlimNav) "底栏: 开" else "底栏: 关",
                            active = showSlimNav,
                            modifier = Modifier.weight(1f)
                        ) { onToggleSlimNav() }

                        PhoneFooterPill(
                            label = if (showTopPill) "状态条: 开" else "状态条: 关",
                            active = showTopPill,
                            modifier = Modifier.weight(1f)
                        ) { onToggleTopPill() }

                        PhoneFooterPill(
                            label = if (uiState.showDetailedStatsHud) "性能: 开" else "性能: 关",
                            active = uiState.showDetailedStatsHud,
                            icon = Icons.Default.Speed,
                            modifier = Modifier.weight(1f)
                        ) { onToggleDetailedStatsHud() }

                        if (isZoomed) {
                            PhoneFooterPill(
                                label = "重置缩放",
                                active = true,
                                icon = Icons.Default.ZoomOutMap,
                                modifier = Modifier.weight(1f)
                            ) {
                                onResetZoom()
                                onClose()
                            }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun PhoneSheetHeader(
    uiState: RemoteSessionUiState,
    effectiveStreamW: Int,
    effectiveStreamH: Int,
    onDisconnect: () -> Unit,
    onClose: () -> Unit
) {
    val linkLabel = when (uiState.linkMode.category) {
        LinkCategory.LAN -> "局域网直连"
        LinkCategory.P2P -> "P2P 直连"
        LinkCategory.PUBLIC -> "公网连接"
        null -> if (uiState.linkMode == IceLinkMode.DISCONNECTED) "未连接" else "连接中"
    }
    val fps = uiState.decodeFps.roundToInt()
    val subtitle = buildString {
        append(linkLabel)
        if (effectiveStreamW > 0 && effectiveStreamH > 0) {
            append(" · ${effectiveStreamW}×${effectiveStreamH}")
        }
        if (fps > 0) append(" · ${fps}fps")
        if (uiState.rttMs > 0) append(" · ${uiState.rttMs}ms")
    }

    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Box(
            modifier = Modifier
                .size(40.dp)
                .clip(CircleShape)
                .background(
                    Brush.linearGradient(
                        listOf(Color(0xFF2882FF), Color(0xFF3291FF), Color(0xFF5CEBFF))
                    )
                ),
            contentAlignment = Alignment.Center
        ) {
            Icon(
                imageVector = Icons.Default.PhoneAndroid,
                contentDescription = null,
                tint = Color.White,
                modifier = Modifier.size(21.dp)
            )
        }

        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = uiState.remoteDeviceName.ifBlank { "远端 Android 手机" },
                color = PhoneGlassInk,
                style = MaterialTheme.typography.titleSmall,
                fontWeight = FontWeight.Bold,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Text(
                text = subtitle,
                color = PhoneGlassInk2,
                style = MaterialTheme.typography.labelSmall,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }

        Surface(
            onClick = onDisconnect,
            shape = RoundedCornerShape(999.dp),
            color = Pc.dangerSoft,
            border = BorderStroke(1.dp, Pc.dangerBorder)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(4.dp),
                modifier = Modifier.padding(horizontal = 11.dp, vertical = 6.dp)
            ) {
                Icon(
                    imageVector = Icons.Default.LinkOff,
                    contentDescription = null,
                    tint = Pc.danger,
                    modifier = Modifier.size(14.dp)
                )
                Text(
                    text = "断开",
                    color = Pc.danger,
                    style = MaterialTheme.typography.labelMedium,
                    fontWeight = FontWeight.SemiBold
                )
            }
        }

        Box(
            modifier = Modifier
                .size(32.dp)
                .clip(CircleShape)
                .background(PhoneGlassTile)
                .clickable(onClick = onClose),
            contentAlignment = Alignment.Center
        ) {
            Icon(
                imageVector = Icons.Default.Close,
                contentDescription = "关闭面板",
                tint = PhoneGlassInk2,
                modifier = Modifier.size(17.dp)
            )
        }
    }
}

@Composable
private fun PhoneNavKeyTile(
    icon: ImageVector,
    label: String,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = PhoneGlassTile,
        border = BorderStroke(1.dp, PhoneGlassLine),
        modifier = modifier
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(4.dp),
            modifier = Modifier.padding(vertical = 10.dp, horizontal = 4.dp)
        ) {
            Icon(
                imageVector = icon,
                contentDescription = label,
                tint = PhoneGlassInk,
                modifier = Modifier.size(20.dp)
            )
            Text(
                text = label,
                color = PhoneGlassInk,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = FontWeight.Medium,
                maxLines = 1
            )
        }
    }
}

@Composable
private fun PhoneAudioCard(
    remoteAudioMuted: Boolean,
    remotePhoneSpeakerMuted: Boolean,
    onToggleLocalAudioMute: () -> Unit,
    onTogglePhoneSpeakerMute: () -> Unit,
    onVolDown: () -> Unit,
    onVolUp: () -> Unit
) {
    Surface(
        shape = RoundedCornerShape(16.dp),
        color = PhoneGlassTile,
        border = BorderStroke(1.dp, PhoneGlassLine),
        modifier = Modifier.fillMaxWidth()
    ) {
        Column(
            verticalArrangement = Arrangement.spacedBy(8.dp),
            modifier = Modifier.padding(10.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                // 本机声音开关
                Surface(
                    onClick = onToggleLocalAudioMute,
                    shape = RoundedCornerShape(12.dp),
                    color = if (!remoteAudioMuted) Pc.greenSoft else Color.White,
                    border = BorderStroke(
                        1.dp,
                        if (!remoteAudioMuted) Pc.greenBorder else PhoneGlassLine
                    ),
                    modifier = Modifier.weight(1f)
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.Center,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 9.dp)
                    ) {
                        Icon(
                            imageVector = if (remoteAudioMuted) Icons.Default.VolumeOff else Icons.Default.VolumeUp,
                            contentDescription = null,
                            tint = if (!remoteAudioMuted) Pc.green else PhoneGlassInk2,
                            modifier = Modifier.size(16.dp)
                        )
                        Spacer(Modifier.width(5.dp))
                        Text(
                            text = if (remoteAudioMuted) "本机已静音" else "本机声音开",
                            color = if (!remoteAudioMuted) Pc.green else PhoneGlassInk,
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1
                        )
                    }
                }

                // 对方手机静音（仅本机播放）
                Surface(
                    onClick = onTogglePhoneSpeakerMute,
                    shape = RoundedCornerShape(12.dp),
                    color = if (remotePhoneSpeakerMuted) Pc.accentSoft else Color.White,
                    border = BorderStroke(
                        1.dp,
                        if (remotePhoneSpeakerMuted) Pc.accentBorder else PhoneGlassLine
                    ),
                    modifier = Modifier.weight(1f)
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.Center,
                        modifier = Modifier.padding(horizontal = 8.dp, vertical = 9.dp)
                    ) {
                        Icon(
                            imageVector = if (remotePhoneSpeakerMuted) Icons.Default.VolumeOff else Icons.Default.PhoneAndroid,
                            contentDescription = null,
                            tint = if (remotePhoneSpeakerMuted) Pc.accent else PhoneGlassInk2,
                            modifier = Modifier.size(16.dp)
                        )
                        Spacer(Modifier.width(5.dp))
                        Text(
                            text = if (remotePhoneSpeakerMuted) "仅本机播放" else "对方手机静音",
                            color = if (remotePhoneSpeakerMuted) Pc.accent else PhoneGlassInk,
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.SemiBold,
                            maxLines = 1
                        )
                    }
                }
            }

            // 对方媒体音量加减条
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                Surface(
                    onClick = onVolDown,
                    shape = RoundedCornerShape(10.dp),
                    color = Color.White,
                    border = BorderStroke(1.dp, PhoneGlassLine),
                    modifier = Modifier.weight(1f)
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.Center,
                        modifier = Modifier.padding(vertical = 7.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.VolumeDown,
                            contentDescription = "音量减",
                            tint = PhoneGlassInk,
                            modifier = Modifier.size(17.dp)
                        )
                        Spacer(Modifier.width(4.dp))
                        Text(
                            text = "音量 −",
                            color = PhoneGlassInk,
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.Medium
                        )
                    }
                }

                Surface(
                    onClick = onVolUp,
                    shape = RoundedCornerShape(10.dp),
                    color = Color.White,
                    border = BorderStroke(1.dp, PhoneGlassLine),
                    modifier = Modifier.weight(1f)
                ) {
                    Row(
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.Center,
                        modifier = Modifier.padding(vertical = 7.dp)
                    ) {
                        Icon(
                            imageVector = Icons.Default.VolumeUp,
                            contentDescription = "音量加",
                            tint = PhoneGlassInk,
                            modifier = Modifier.size(17.dp)
                        )
                        Spacer(Modifier.width(4.dp))
                        Text(
                            text = "音量 +",
                            color = PhoneGlassInk,
                            style = MaterialTheme.typography.labelMedium,
                            fontWeight = FontWeight.Medium
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun PhoneToolTile(
    icon: ImageVector,
    label: String,
    active: Boolean = false,
    danger: Boolean = false,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    val bg = when {
        danger -> Pc.dangerSoft
        active -> Pc.accentSoft
        else -> PhoneGlassTile
    }
    val border = when {
        danger -> Pc.dangerBorder
        active -> Pc.accentBorder
        else -> PhoneGlassLine
    }
    val tint = when {
        danger -> Pc.danger
        active -> Pc.accent
        else -> PhoneGlassInk
    }

    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = bg,
        border = BorderStroke(1.dp, border),
        modifier = modifier
    ) {
        Column(
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(5.dp),
            modifier = Modifier.padding(vertical = 10.dp, horizontal = 4.dp)
        ) {
            Icon(
                imageVector = icon,
                contentDescription = label,
                tint = tint,
                modifier = Modifier.size(19.dp)
            )
            Text(
                text = label,
                color = tint,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = if (active || danger) FontWeight.SemiBold else FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                textAlign = TextAlign.Center
            )
        }
    }
}

@Composable
private fun PhoneFooterPill(
    label: String,
    active: Boolean,
    icon: ImageVector? = null,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(999.dp),
        color = if (active) Pc.accentSoft else PhoneGlassTile,
        border = BorderStroke(1.dp, if (active) Pc.accentBorder else PhoneGlassLine),
        modifier = modifier
    ) {
        Row(
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center,
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 7.dp)
        ) {
            if (icon != null) {
                Icon(
                    imageVector = icon,
                    contentDescription = null,
                    tint = if (active) Pc.accent else PhoneGlassInk2,
                    modifier = Modifier.size(13.dp)
                )
                Spacer(Modifier.width(3.dp))
            }
            Text(
                text = label,
                color = if (active) Pc.accent else PhoneGlassInk2,
                style = MaterialTheme.typography.labelSmall,
                fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}
