package com.agilecapsule.remotepc.ui

import android.app.Activity
import android.content.Context
import android.content.pm.ActivityInfo
import android.hardware.input.InputManager
import android.os.Handler
import android.os.Looper
import android.util.Log
import android.view.Gravity
import android.view.MotionEvent
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.view.View
import android.view.ViewTreeObserver
import android.view.WindowManager
import android.widget.FrameLayout
import android.widget.Toast
import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.animateIntOffsetAsState
import androidx.compose.animation.core.spring
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.scaleIn
import androidx.compose.animation.scaleOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.calculatePan
import androidx.compose.foundation.gestures.calculateZoom
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.WindowInsetsSides
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.only
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.Apps
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.FitScreen
import androidx.compose.material.icons.filled.Gamepad
import androidx.compose.material.icons.filled.GpsFixed
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.KeyboardArrowDown
import androidx.compose.material.icons.filled.KeyboardArrowUp
import androidx.compose.material.icons.filled.Lock
import androidx.compose.material.icons.filled.LockOpen
import androidx.compose.material.icons.filled.Monitor
import androidx.compose.material.icons.filled.Mouse
import androidx.compose.material.icons.filled.PowerSettingsNew
import androidx.compose.material.icons.filled.ScreenRotation
import androidx.compose.material.icons.filled.Speed
import androidx.compose.material.icons.filled.SportsEsports
import androidx.compose.material.icons.filled.TouchApp
import androidx.compose.material.icons.filled.Translate
import androidx.compose.material.icons.filled.Tune
import androidx.compose.material.icons.filled.Visibility
import androidx.compose.material.icons.filled.VisibilityOff
import androidx.compose.material.icons.filled.ZoomOutMap
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.TransformOrigin
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.layout.positionInWindow
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import com.agilecapsule.remotepc.contract.IceLinkMode
import com.agilecapsule.remotepc.contract.LinkCategory
import com.agilecapsule.remotepc.contract.RemoteSessionUiState
import com.agilecapsule.remotepc.contract.ViewportRect
import com.agilecapsule.remotepc.input.ExternalMouseHandler
import com.agilecapsule.remotepc.input.GestureMapper
import com.agilecapsule.remotepc.protocol.ControlCodec
import com.agilecapsule.remotepc.ui.theme.Pc
import com.agilecapsule.remotepc.ui.theme.PcCard
import com.agilecapsule.remotepc.ui.theme.PcChip
import com.agilecapsule.remotepc.ui.theme.PcGhostButton
import com.agilecapsule.remotepc.ui.theme.PcMetric
import com.agilecapsule.remotepc.ui.theme.PcPrimaryButton
import com.agilecapsule.remotepc.ui.theme.PcSectionLabel
import com.agilecapsule.remotepc.ui.theme.rememberPressScale
import kotlinx.coroutines.launch
import org.webrtc.EglBase
import org.webrtc.RendererCommon
import org.webrtc.SurfaceViewRenderer
import org.webrtc.VideoTrack
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.roundToInt

// LiquidGlass-Vue 冰晶高透磨砂白浮层材质（与 PC 控制端 pc-client 100% 同步）
private val GlassBg = Color(0xEDFFFFFF)
private val GlassSurface = Color(0xF8FFFFFF)
private val GlassTile = Color(0xFFF6F8FC)
private val GlassLine = Color(0xFFDCE5F2)
private val GlassText = Color(0xFF14171F)
private val GlassText2 = Color(0xFF4B5568)

private enum class ControlHubPage {
    MAIN,
    QUALITY,
    DISPLAYS,
    POWER
}

private val QUICK_RESOLUTION_PRESETS = listOf(
    1280 to 720,
    1366 to 768,
    1600 to 900,
    1920 to 1080,
    1920 to 1200,
    2400 to 1080,
    2560 to 1080,
    2560 to 1440,
    2560 to 1600,
    3200 to 1440,
    3840 to 2160
)

private val QUICK_FPS_PRESETS = listOf(30, 60, 90, 120, 144, 240)

@Composable
fun RemoteDesktopScreen(
    uiState: RemoteSessionUiState,
    videoTrack: VideoTrack?,
    eglBase: EglBase,
    gestureMapper: GestureMapper,
    onSingleTap: (Float, Float, ViewportRect) -> Unit,
    onLongPressRightClick: (Float, Float, ViewportRect) -> Unit,
    onSingleFingerMove: (Float, Float, ViewportRect) -> Unit,
    onRemotePhoneTouch: (ControlCodec.PointerAction, Float, Float, ViewportRect) -> Unit = { _, _, _, _ -> },
    onSendAndroidAction: (String) -> Unit = {},
    onToggleRemoteAudioMute: () -> Unit = {},
    onToggleRemotePhoneSpeakerMute: () -> Unit = {},
    onTrackpadMove: (Float, Float, ViewportRect) -> Unit,
    onTrackpadTapClick: () -> Unit,
    onTrackpadMiddleClick: () -> Unit = {},
    onTrackpadMiddleButtonState: (Boolean) -> Unit = {},
    onTrackpadTwoFingerRightClick: () -> Unit,
    onTrackpadDragState: (Boolean) -> Unit,
    onToggleTrackpadMode: () -> Unit,
    onToggleGameMouseMode: () -> Unit = {},
    onGameMouseDelta: (Float, Float) -> Unit = { _, _ -> },
    onGameMouseClick: (ControlCodec.MouseButton) -> Unit = {},
    onGameMouseButtonState: (ControlCodec.MouseButton, Boolean) -> Unit = { _, _ -> },
    onExternalDesktopMouseMove: (Float, Float, ViewportRect) -> Unit = { _, _, _ -> },
    onExternalDesktopMouseButtonState: (ControlCodec.MouseButton, Boolean) -> Unit = { _, _ -> },
    onToggleVirtualGamepad: () -> Unit = {},
    onToggleDetailedStatsHud: () -> Unit = {},
    onSendGamepadFrame: (ControlCodec.GamepadFrame) -> Unit = {},
    onRegisterExternalMouseInterceptor: (((MotionEvent) -> Boolean)?, () -> Boolean) -> Unit = { _, _ -> },
    onRegisterExternalWindowCallbacks: (
        rightClickBack: ((Boolean) -> Boolean)?,
        onFocusChanged: ((Boolean) -> Unit)?,
        onCaptureChanged: ((Boolean) -> Unit)?
    ) -> Unit = { _, _, _ -> },
    onConfigurePointerCaptureHost: (
        enabled: Boolean,
        capturedHandler: ((MotionEvent) -> Boolean)?
    ) -> Unit = { _, _ -> },
    onTwoFingerWheel: (Float) -> Unit,
    onWheelStep: (Int) -> Unit = {},
    onHWheelStep: (Int) -> Unit = {},
    onZoomPan: (Float, Float, Float, Float, Float) -> Unit,
    onToggleKeyboardPanel: () -> Unit,
    onSendBinaryKeyTap: (Int, Boolean, Int) -> Unit,
    onSendBinaryKeyState: (Int, Boolean, Boolean, Int) -> Unit = { _, _, _, _ -> },
    onSendTextString: (String, Int) -> Unit,
    onSendShortcut: (String) -> Unit,
    onPowerAction: (String, Boolean) -> Unit,
    onStreamQualityChange: (maxW: Int, maxH: Int, fps: Int, bitrateKbps: Int) -> Unit,
    onPushClipboardNow: () -> Unit,
    onSwitchMonitor: (Int) -> Unit,
    onCreateVirtualDisplay: (Int, Int, Int) -> Unit,
    onRemoveVirtualDisplay: (Int) -> Unit,
    onDisconnect: () -> Unit,
    onRequestFirstFrame: () -> Unit = {},
    udpVideoActive: Boolean = false,
    udpVideoSize: Pair<Int, Int> = 0 to 0,
    onUdpSurfaceChanged: (android.view.Surface?) -> Unit = {}
) {
    val view = LocalView.current
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()

    var hubOpen by remember { mutableStateOf(false) }
    var hubPage by remember { mutableStateOf(ControlHubPage.MAIN) }
    var phoneSheetOpen by remember { mutableStateOf(false) }
    var phoneShowSlimNav by remember { mutableStateOf(true) }
    var phoneRipplePos by remember { mutableStateOf<Offset?>(null) }
    var phoneRippleSeq by remember { mutableIntStateOf(0) }
    var keyboardMode by remember { mutableStateOf(KeyboardPanelMode.IME) }
    var isWatchOnly by remember { mutableStateOf(false) }
    var showMiniHud by remember { mutableStateOf(true) }
    var fillViewport by remember { mutableStateOf(false) }
    // 0: 跟随系统, 1: 锁定横屏, 2: 锁定竖屏
    var orientationMode by remember { mutableIntStateOf(0) }
    var pendingPowerConfirm by remember { mutableStateOf<String?>(null) }

    BackHandler(enabled = phoneSheetOpen || hubOpen) {
        phoneSheetOpen = false
        hubOpen = false
    }

    var viewW by remember { mutableFloatStateOf(1f) }
    var viewH by remember { mutableFloatStateOf(1f) }
    var stageOriginX by remember { mutableFloatStateOf(0f) }
    var stageOriginY by remember { mutableFloatStateOf(0f) }
    var decodedW by remember { mutableIntStateOf(0) }
    var decodedH by remember { mutableIntStateOf(0) }
    val effectiveStreamW = when {
        udpVideoActive && udpVideoSize.first > 0 -> udpVideoSize.first
        decodedW > 0 -> decodedW
        else -> uiState.streamWidth
    }
    val effectiveStreamH = when {
        udpVideoActive && udpVideoSize.second > 0 -> udpVideoSize.second
        decodedH > 0 -> decodedH
        else -> uiState.streamHeight
    }
    val viewport = remember(viewW, viewH, effectiveStreamW, effectiveStreamH, fillViewport) {
        if (fillViewport) {
            computeCoverViewportRect(viewW, viewH, effectiveStreamW, effectiveStreamH)
        } else {
            gestureMapper.computeViewportRect(viewW, viewH, effectiveStreamW, effectiveStreamH)
        }
    }

    // 沉浸全屏控制 + 保持屏幕常亮 + 退出会话时恢复系统方向设置
    DisposableEffect(view) {
        val activity = view.context as? Activity
        activity?.window?.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        val controller = activity?.window?.let { WindowCompat.getInsetsController(it, view) }
        controller?.systemBarsBehavior =
            WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        controller?.hide(WindowInsetsCompat.Type.systemBars())
        onDispose {
            activity?.window?.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            controller?.show(WindowInsetsCompat.Type.systemBars())
            activity?.requestedOrientation = ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
        }
    }

    LaunchedEffect(orientationMode, uiState.isRemoteAndroid, effectiveStreamW, effectiveStreamH) {
        val activity = view.context as? Activity ?: return@LaunchedEffect
        activity.requestedOrientation = when (orientationMode) {
            1 -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            2 -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
            else -> if (uiState.isRemoteAndroid && effectiveStreamW > 0 && effectiveStreamH > 0) {
                if (effectiveStreamW > effectiveStreamH) {
                    ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
                } else {
                    ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
                }
            } else {
                ActivityInfo.SCREEN_ORIENTATION_UNSPECIFIED
            }
        }
    }

    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(Color(0xFF05080D))
    ) {
        val isPortrait = maxHeight > maxWidth
        val showPortraitTrackpadDeck =
            !uiState.isRemoteAndroid && isPortrait && uiState.isTrackpadMode && !uiState.showVirtualKeyboardBar && !isWatchOnly
        val showPortraitQuickDock =
            !uiState.isRemoteAndroid && isPortrait && !uiState.isTrackpadMode && !uiState.showVirtualKeyboardBar && !isWatchOnly && !hubOpen
        val portraitTouchpadHeight = (maxHeight * 0.23f).coerceIn(136.dp, 210.dp)
        val topStartSafeInsets =
            WindowInsets.displayCutout.only(WindowInsetsSides.Top + WindowInsetsSides.Start)
                .union(WindowInsets.statusBars.only(WindowInsetsSides.Top))
        val topEndSafeInsets =
            WindowInsets.displayCutout.only(WindowInsetsSides.Top + WindowInsetsSides.End)
                .union(WindowInsets.statusBars.only(WindowInsetsSides.Top))
        val topCenterSafeInsets =
            WindowInsets.displayCutout.only(WindowInsetsSides.Top + WindowInsetsSides.Horizontal)
                .union(WindowInsets.statusBars.only(WindowInsetsSides.Top))
        val bottomStartSafeInsets =
            WindowInsets.navigationBars.only(WindowInsetsSides.Bottom)
                .union(WindowInsets.displayCutout.only(WindowInsetsSides.Bottom + WindowInsetsSides.Start))
        val phoneMatchedSize = remember(viewW, viewH) {
            computePhoneMatchedResolution(viewW, viewH)
        }

        Column(modifier = Modifier.fillMaxSize()) {
            // 主视频舞台（去除四周常驻大胶囊，完整留出任务栏和窗口按钮视野）
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .weight(1f)
                    .background(Color.Black)
                    .onSizeChanged { size ->
                        viewW = size.width.toFloat().coerceAtLeast(1f)
                        viewH = size.height.toFloat().coerceAtLeast(1f)
                    }
                    .onGloballyPositioned { coords ->
                        val pos = coords.positionInWindow()
                        stageOriginX = pos.x
                        stageOriginY = pos.y
                    }
            ) {
                var containerRef by remember { mutableStateOf<AspectFitVideoContainer?>(null) }
                val rendererRef = containerRef?.renderer
                val latestRequestFirstFrame by rememberUpdatedState(onRequestFirstFrame)
                val isZoomed = uiState.zoomScale > 1.001f ||
                    kotlin.math.abs(uiState.panX) > 0.5f ||
                    kotlin.math.abs(uiState.panY) > 0.5f
                LaunchedEffect(isPortrait) {
                    if (uiState.zoomScale > 1.001f ||
                        kotlin.math.abs(uiState.panX) > 0.5f ||
                        kotlin.math.abs(uiState.panY) > 0.5f
                    ) {
                        onZoomPan(0.1f, 0f, 0f, viewW, viewH)
                    }
                    containerRef?.let { c ->
                        c.post {
                            c.requestLayout()
                            c.renderer.requestLayout()
                        }
                    }
                }
                LaunchedEffect(viewW, viewH, effectiveStreamW, effectiveStreamH, fillViewport) {
                    containerRef?.updateStreamConfig(effectiveStreamW, effectiveStreamH, fillViewport)
                }
                val zoomContainerModifier = if (isZoomed) {
                    Modifier
                        .fillMaxSize()
                        .graphicsLayer {
                            scaleX = uiState.zoomScale
                            scaleY = uiState.zoomScale
                            translationX = uiState.panX
                            translationY = uiState.panY
                            transformOrigin = TransformOrigin(0f, 0f)
                        }
                } else {
                    Modifier.fillMaxSize()
                }

                Box(modifier = zoomContainerModifier) {
                    AndroidView(
                        factory = { ctx ->
                            AspectFitVideoContainer(
                                context = ctx,
                                eglContext = eglBase.eglBaseContext,
                                initialStreamW = effectiveStreamW,
                                initialStreamH = effectiveStreamH,
                                initialFill = fillViewport,
                                onSurfaceReady = { latestRequestFirstFrame() },
                                onResolutionChanged = { rw, rh ->
                                    decodedW = rw
                                    decodedH = rh
                                }
                            ).also { containerRef = it
                                it.onUdpSurfaceChanged = onUdpSurfaceChanged
                            }
                        },
                        update = { viewRef ->
                            if (containerRef !== viewRef) {
                                containerRef = viewRef
                            }
                            viewRef.onUdpSurfaceChanged = onUdpSurfaceChanged
                            viewRef.setUdpMode(udpVideoActive)
                            viewRef.updateStreamConfig(effectiveStreamW, effectiveStreamH, fillViewport)
                        },
                        onRelease = { viewRef ->
                            viewRef.release()
                        },
                        modifier = Modifier.fillMaxSize()
                    )
                }

                DisposableEffect(videoTrack, containerRef) {
                    val c = containerRef
                    if (videoTrack != null && c != null) {
                        videoTrack.addSink(c.renderer)
                        c.post {
                            c.requestLayout()
                            c.renderer.requestLayout()
                            latestRequestFirstFrame()
                        }
                    }
                    onDispose {
                        if (videoTrack != null && c != null) {
                            videoTrack.removeSink(c.renderer)
                        }
                    }
                }

                // 统一多点触控与鼠标交互手势状态机
                var cursorDotNorm by remember { mutableStateOf(gestureMapper.currentCursorNorm()) }
                LaunchedEffect(uiState.hostCursorVersion) {
                    cursorDotNorm = gestureMapper.currentCursorNorm()
                }
                val latestViewport by rememberUpdatedState(viewport)
                val latestTrackpad by rememberUpdatedState(uiState.isTrackpadMode)
                val latestGameMouse by rememberUpdatedState(uiState.isGameMouseMode)
                val latestRemoteAndroid by rememberUpdatedState(uiState.isRemoteAndroid)
                val latestWatchOnly by rememberUpdatedState(isWatchOnly)
                val latestViewW by rememberUpdatedState(viewW)
                val latestViewH by rememberUpdatedState(viewH)
                val latestSingleTap by rememberUpdatedState(onSingleTap)
                val latestLongPressRight by rememberUpdatedState(onLongPressRightClick)
                val latestSingleMove by rememberUpdatedState(onSingleFingerMove)
                val latestPhoneTouch by rememberUpdatedState(onRemotePhoneTouch)
                val latestTrackpadMove by rememberUpdatedState(onTrackpadMove)
                val latestTrackpadTap by rememberUpdatedState(onTrackpadTapClick)
                val latestTrackpadRight by rememberUpdatedState(onTrackpadTwoFingerRightClick)
                val latestTrackpadDrag by rememberUpdatedState(onTrackpadDragState)
                val latestGameDelta by rememberUpdatedState(onGameMouseDelta)
                val latestGameClick by rememberUpdatedState(onGameMouseClick)
                val latestGameBtnState by rememberUpdatedState(onGameMouseButtonState)
                val latestExternalDesktopMove by rememberUpdatedState(onExternalDesktopMouseMove)
                val latestExternalDesktopBtn by rememberUpdatedState(onExternalDesktopMouseButtonState)
                val latestWheel by rememberUpdatedState(onTwoFingerWheel)
                val latestWheelStep by rememberUpdatedState(onWheelStep)
                val latestHWheelStep by rememberUpdatedState(onHWheelStep)
                val latestZoomPan by rememberUpdatedState(onZoomPan)
                val externalMouseHandler = remember { ExternalMouseHandler() }
                val imeKeyboardActive = uiState.showVirtualKeyboardBar && keyboardMode == KeyboardPanelMode.IME
                val shouldCaptureExternalMouse =
                    !isWatchOnly && !hubOpen && !uiState.isVirtualGamepadVisible && !imeKeyboardActive
                val latestImeActive by rememberUpdatedState(imeKeyboardActive)
                val latestStageOriginX by rememberUpdatedState(stageOriginX)
                val latestStageOriginY by rememberUpdatedState(stageOriginY)
                var hasShownCaptureToast by remember { mutableStateOf(false) }
                var seenExternalMouse by remember { mutableStateOf(false) }
                var isPointerCaptureLocked by remember { mutableStateOf(false) }
                var externalMouseEventCount by remember { mutableIntStateOf(0) }
                var triggerImmediateCapture by remember { mutableStateOf<(() -> Unit)?>(null) }
                val hardwareMouseDetected = seenExternalMouse ||
                    isPointerCaptureLocked ||
                    ExternalMouseHandler.hasCaptureCompatibleInputDevice(view.context)

                // 自动接管手机外接物理鼠标：由 Activity 根部的 PointerCaptureFrameLayout 承接 Android View 焦点与
                // dispatchCapturedPointerEvent（避开 AndroidComposeView.requestFocus() 吞掉焦点链导致捕获事件丢失），
                // 并结合 Moonlight 500ms 延迟申请、同步点击手势触发、InputDeviceListener 热插拔、PointerIcon.TYPE_NULL 隐藏光标、右键 BACK 拦截。
                DisposableEffect(view, rendererRef, shouldCaptureExternalMouse) {
                    val appCtx = view.context
                    val decorView = (appCtx as? Activity)?.window?.decorView
                    val inputManager = appCtx.getSystemService(InputManager::class.java)
                    val mainHandler = Handler(Looper.getMainLooper())

                    if (!shouldCaptureExternalMouse) {
                        ExternalMouseHandler.applyHiddenPointerIcon(appCtx, false, view, rendererRef, decorView)
                        externalMouseHandler.resetButtons()
                        isPointerCaptureLocked = false
                        triggerImmediateCapture = null
                        onRegisterExternalMouseInterceptor(null) { latestImeActive }
                        onRegisterExternalWindowCallbacks(null, null, null)
                        onConfigurePointerCaptureHost(false, null)
                        view.setOnCapturedPointerListener(null)
                        rendererRef?.setOnCapturedPointerListener(null)
                        if (view.hasPointerCapture()) {
                            view.releasePointerCapture()
                        }
                        onDispose { }
                    } else {
                        val initialHasMouse =
                            seenExternalMouse || ExternalMouseHandler.hasCaptureCompatibleInputDevice(appCtx)
                        if (initialHasMouse) {
                            ExternalMouseHandler.applyHiddenPointerIcon(appCtx, true, view, rendererRef, decorView)
                        }

                        val capturedHandler: (MotionEvent) -> Boolean = { ev ->
                            seenExternalMouse = true
                            externalMouseEventCount += 1
                            externalMouseHandler.handleCapturedPointerEvent(
                                ev = ev,
                                isGameMouseMode = latestGameMouse,
                                viewport = latestViewport,
                                onGameDelta = latestGameDelta,
                                onGameButtonState = latestGameBtnState,
                                onDesktopDelta = { dx, dy, vp ->
                                    latestExternalDesktopMove(dx, dy, vp)
                                    cursorDotNorm = gestureMapper.currentCursorNorm()
                                },
                                onDesktopButtonState = latestExternalDesktopBtn,
                                onWheelStep = latestWheelStep,
                                onHWheelStep = latestHWheelStep
                            )
                        }

                        val requestCaptureNow = {
                            if (shouldCaptureExternalMouse) {
                                ExternalMouseHandler.applyHiddenPointerIcon(appCtx, true, view, rendererRef, decorView)
                                onConfigurePointerCaptureHost(true, capturedHandler)
                                view.setOnCapturedPointerListener { _, ev -> capturedHandler(ev) }
                                rendererRef?.setOnCapturedPointerListener { _, ev -> capturedHandler(ev) }
                            }
                        }
                        triggerImmediateCapture = requestCaptureNow

                        var captureScheduled = false
                        val captureRunnable = Runnable {
                            captureScheduled = false
                            val hasMouseDevice =
                                seenExternalMouse || ExternalMouseHandler.hasCaptureCompatibleInputDevice(appCtx)
                            if (hasMouseDevice) {
                                requestCaptureNow()
                            }
                        }
                        val scheduleDelayedCapture = { force: Boolean ->
                            val hasMouseDevice =
                                force || seenExternalMouse || ExternalMouseHandler.hasCaptureCompatibleInputDevice(appCtx)
                            if (!captureScheduled && hasMouseDevice) {
                                captureScheduled = true
                                mainHandler.removeCallbacks(captureRunnable)
                                mainHandler.postDelayed(captureRunnable, 500L)
                            }
                        }

                        view.setOnCapturedPointerListener { _, ev -> capturedHandler(ev) }
                        rendererRef?.setOnCapturedPointerListener { _, ev -> capturedHandler(ev) }

                        onRegisterExternalMouseInterceptor({ ev ->
                            seenExternalMouse = true
                            externalMouseEventCount += 1
                            ExternalMouseHandler.applyHiddenPointerIcon(appCtx, true, view, rendererRef, decorView)
                            externalMouseHandler.handleUncapturedMouseEvent(
                                ev = ev,
                                targetView = decorView ?: view,
                                stageOriginX = latestStageOriginX,
                                stageOriginY = latestStageOriginY,
                                isGameMouseMode = latestGameMouse,
                                viewport = latestViewport,
                                onRequestDelayedCapture = { scheduleDelayedCapture(true) },
                                onRequestImmediateCapture = { requestCaptureNow() },
                                onDesktopAbsoluteMove = { x, y, vp ->
                                    latestSingleMove(x, y, vp)
                                    cursorDotNorm = gestureMapper.currentCursorNorm()
                                },
                                onDesktopButtonState = latestExternalDesktopBtn,
                                onGameDelta = latestGameDelta,
                                onGameButtonState = latestGameBtnState,
                                onWheelStep = latestWheelStep,
                                onHWheelStep = latestHWheelStep
                            )
                        }) { latestImeActive }

                        onRegisterExternalWindowCallbacks(
                            { isDown ->
                                seenExternalMouse = true
                                externalMouseEventCount += 1
                                if (latestGameMouse) {
                                    latestGameBtnState(ControlCodec.MouseButton.RIGHT, isDown)
                                } else {
                                    latestExternalDesktopBtn(ControlCodec.MouseButton.RIGHT, isDown)
                                }
                                true
                            },
                            { hasFocus ->
                                if (hasFocus) {
                                    scheduleDelayedCapture(false)
                                }
                            },
                            { hasCapture ->
                                Log.i("RemoteDesktopScreen", "onPointerCaptureChanged=$hasCapture")
                                isPointerCaptureLocked = hasCapture
                                if (hasCapture) {
                                    ExternalMouseHandler.applyHiddenPointerIcon(appCtx, true, view, rendererRef, decorView)
                                    if (!hasShownCaptureToast) {
                                        hasShownCaptureToast = true
                                        Toast.makeText(
                                            appCtx,
                                            "已锁定实体鼠标控制电脑",
                                            Toast.LENGTH_SHORT
                                        ).show()
                                    }
                                }
                            }
                        )

                        val inputDeviceListener = object : InputManager.InputDeviceListener {
                            override fun onInputDeviceAdded(deviceId: Int) {
                                if (ExternalMouseHandler.hasCaptureCompatibleInputDevice(appCtx)) {
                                    ExternalMouseHandler.applyHiddenPointerIcon(appCtx, true, view, rendererRef, decorView)
                                }
                                scheduleDelayedCapture(false)
                            }

                            override fun onInputDeviceRemoved(deviceId: Int) {
                                if (!ExternalMouseHandler.hasCaptureCompatibleInputDevice(appCtx)) {
                                    seenExternalMouse = false
                                    isPointerCaptureLocked = false
                                    ExternalMouseHandler.applyHiddenPointerIcon(appCtx, false, view, rendererRef, decorView)
                                    onConfigurePointerCaptureHost(false, null)
                                }
                            }

                            override fun onInputDeviceChanged(deviceId: Int) {
                                scheduleDelayedCapture(false)
                            }
                        }
                        inputManager?.registerInputDeviceListener(inputDeviceListener, mainHandler)

                        val focusListener = ViewTreeObserver.OnWindowFocusChangeListener { hasFocus ->
                            if (hasFocus) {
                                scheduleDelayedCapture(false)
                            }
                        }
                        view.viewTreeObserver.addOnWindowFocusChangeListener(focusListener)
                        scheduleDelayedCapture(false)

                        onDispose {
                            mainHandler.removeCallbacks(captureRunnable)
                            inputManager?.unregisterInputDeviceListener(inputDeviceListener)
                            view.viewTreeObserver.removeOnWindowFocusChangeListener(focusListener)
                            ExternalMouseHandler.applyHiddenPointerIcon(appCtx, false, view, rendererRef, decorView)
                            externalMouseHandler.resetButtons()
                            isPointerCaptureLocked = false
                            triggerImmediateCapture = null
                            onRegisterExternalMouseInterceptor(null) { false }
                            onRegisterExternalWindowCallbacks(null, null, null)
                            onConfigurePointerCaptureHost(false, null)
                            view.setOnCapturedPointerListener(null)
                            rendererRef?.setOnCapturedPointerListener(null)
                            if (view.hasPointerCapture()) {
                                view.releasePointerCapture()
                            }
                        }
                    }
                }

                Box(
                    modifier = Modifier
                        .fillMaxSize()
                        .pointerInput(Unit) {
                            awaitEachGesture {
                                val firstDown = awaitFirstDown(requireUnconsumed = false)
                                val startPos = firstDown.position
                                var lastTouchPos = startPos
                                val startMs = System.currentTimeMillis()
                                var maxFingers = 1
                                var totalSingleMove = 0f
                                var longPressTriggered = false
                                var trackpadDragging = false
                                var gameDragging = false
                                var phoneTouchActive = false
                                var lastMoveSentMs = 0L
                                var twoFingerStartMs = 0L
                                var twoFingerTotalMove = 0f

                                if (latestRemoteAndroid && !latestWatchOnly) {
                                    // 手机控手机直通触摸：按下即发 DOWN，真实还原滑动/点击/长按，并展示轻盈水波反馈
                                    phoneTouchActive = true
                                    phoneRipplePos = startPos
                                    phoneRippleSeq += 1
                                    latestPhoneTouch(
                                        ControlCodec.PointerAction.DOWN,
                                        startPos.x,
                                        startPos.y,
                                        latestViewport
                                    )
                                } else if (!latestWatchOnly && !latestTrackpad && !latestGameMouse) {
                                    latestSingleMove(startPos.x, startPos.y, latestViewport)
                                    cursorDotNorm = gestureMapper.currentCursorNorm()
                                }

                                val longPressJob = scope.launch {
                                    kotlinx.coroutines.delay(400L)
                                    if (!latestRemoteAndroid && !latestWatchOnly && !longPressTriggered && maxFingers == 1 && totalSingleMove < 14f) {
                                        longPressTriggered = true
                                        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                        if (latestGameMouse) {
                                            gameDragging = true
                                            latestGameBtnState(ControlCodec.MouseButton.LEFT, true)
                                        } else if (latestTrackpad) {
                                            trackpadDragging = true
                                            latestTrackpadDrag(true)
                                        } else {
                                            latestLongPressRight(startPos.x, startPos.y, latestViewport)
                                            cursorDotNorm = gestureMapper.currentCursorNorm()
                                        }
                                    }
                                }

                                try {
                                    do {
                                        val event = awaitPointerEvent()
                                        val activeCount = event.changes.count { it.pressed }
                                        if (activeCount >= 2) {
                                            if (phoneTouchActive) {
                                                phoneTouchActive = false
                                                latestPhoneTouch(
                                                    ControlCodec.PointerAction.UP,
                                                    lastTouchPos.x,
                                                    lastTouchPos.y,
                                                    latestViewport
                                                )
                                            }
                                            if (maxFingers < 2) {
                                                longPressJob.cancel()
                                                twoFingerStartMs = System.currentTimeMillis()
                                                twoFingerTotalMove = 0f
                                            }
                                            maxFingers = maxFingers.coerceAtLeast(activeCount)
                                            val zoom = event.calculateZoom()
                                            val pan = event.calculatePan()
                                            twoFingerTotalMove += pan.getDistance()
                                            if (kotlin.math.abs(zoom - 1f) > 0.025f || (latestWatchOnly && kotlin.math.abs(pan.x) + kotlin.math.abs(pan.y) > 2f)) {
                                                latestZoomPan(zoom, pan.x, pan.y, latestViewW, latestViewH)
                                            } else if (!latestWatchOnly && !latestRemoteAndroid && kotlin.math.abs(pan.y) > 2.5f) {
                                                latestWheel(pan.y)
                                            }
                                            event.changes.forEach { it.consume() }
                                        } else if (activeCount == 1 && maxFingers == 1) {
                                            val c = event.changes.first()
                                            lastTouchPos = c.position
                                            val delta = c.position - c.previousPosition
                                            val dist = delta.getDistance()
                                            totalSingleMove += dist
                                            if (totalSingleMove >= 14f) {
                                                longPressJob.cancel()
                                            }
                                            if (latestWatchOnly) {
                                                if (dist > 0.5f) {
                                                    latestZoomPan(1f, delta.x, delta.y, latestViewW, latestViewH)
                                                }
                                            } else if (phoneTouchActive) {
                                                val nowMs = System.currentTimeMillis()
                                                if (dist > 0.5f && nowMs - lastMoveSentMs >= 8L) {
                                                    lastMoveSentMs = nowMs
                                                    latestPhoneTouch(
                                                        ControlCodec.PointerAction.MOVE,
                                                        c.position.x,
                                                        c.position.y,
                                                        latestViewport
                                                    )
                                                }
                                            } else {
                                                val nowMs = System.currentTimeMillis()
                                                if (dist > 0.5f && nowMs - lastMoveSentMs >= 6L) {
                                                    lastMoveSentMs = nowMs
                                                    when {
                                                        latestGameMouse -> latestGameDelta(delta.x, delta.y)
                                                        latestTrackpad -> latestTrackpadMove(delta.x, delta.y, latestViewport)
                                                        else -> latestSingleMove(c.position.x, c.position.y, latestViewport)
                                                    }
                                                    cursorDotNorm = gestureMapper.currentCursorNorm()
                                                }
                                            }
                                        } else if (phoneTouchActive && activeCount == 0) {
                                            event.changes.firstOrNull()?.position?.let { lastTouchPos = it }
                                        }
                                    } while (event.changes.any { it.pressed })
                                } finally {
                                    longPressJob.cancel()
                                    if (phoneTouchActive) {
                                        phoneTouchActive = false
                                        latestPhoneTouch(
                                            ControlCodec.PointerAction.UP,
                                            lastTouchPos.x,
                                            lastTouchPos.y,
                                            latestViewport
                                        )
                                    }
                                }

                                if (!latestWatchOnly && !latestRemoteAndroid) {
                                    val elapsed = System.currentTimeMillis() - startMs
                                    if (gameDragging) {
                                        latestGameBtnState(ControlCodec.MouseButton.LEFT, false)
                                    } else if (trackpadDragging) {
                                        latestTrackpadDrag(false)
                                    } else if (maxFingers == 1 && !longPressTriggered && totalSingleMove < 14f && elapsed < 360L) {
                                        when {
                                            latestGameMouse -> latestGameClick(ControlCodec.MouseButton.LEFT)
                                            latestTrackpad -> latestTrackpadTap()
                                            else -> latestSingleTap(startPos.x, startPos.y, latestViewport)
                                        }
                                        cursorDotNorm = gestureMapper.currentCursorNorm()
                                    } else if ((latestTrackpad || latestGameMouse) && maxFingers >= 2 &&
                                        System.currentTimeMillis() - twoFingerStartMs < 280L &&
                                        twoFingerTotalMove < 22f
                                    ) {
                                        haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                        if (latestGameMouse) {
                                            latestGameClick(ControlCodec.MouseButton.RIGHT)
                                        } else {
                                            latestTrackpadRight()
                                        }
                                    }
                                }
                            }
                        }
                )

                // 本地鼠标指针（仅控电脑时显示；手机控手机直接手指触控，不画 Windows 鼠标箭头）
                if (!uiState.isRemoteAndroid && !isWatchOnly && !uiState.hostComposeCursor && uiState.hostCursorVisible && !uiState.isGameMouseMode) {
                    Canvas(modifier = Modifier.fillMaxSize()) {
                        val (u, v) = cursorDotNorm
                        val cx = (viewport.offsetX + u * viewport.width) * uiState.zoomScale + uiState.panX
                        val cy = (viewport.offsetY + v * viewport.height) * uiState.zoomScale + uiState.panY
                        // 按远端桌面实际渲染高度等比例缩放指针（Windows 1080p/1440p 默认指针高约桌面高度的 1.6%），
                        // 避免在手机 3x~3.5x 高分屏上用固定 dp 显得过粗过大。
                        val renderedVpH = (viewport.height * uiState.zoomScale).coerceAtLeast(180f)
                        val h = (renderedVpH * 0.016f).coerceIn(13f, 36f)
                        val w = h * 0.62f
                        val outlinePx = (h * 0.08f).coerceIn(1.1f, 2.4f)
                        when (uiState.hostCursorKind) {
                            1 -> {
                                // Windows I-Beam 文本输入光标，热点在中心 (cx, cy)
                                val halfH = h * 0.46f
                                val capW = h * 0.16f
                                val outerW = (outlinePx * 1.9f).coerceAtLeast(2.2f)
                                val innerW = (outlinePx * 0.9f).coerceAtLeast(1.0f)
                                drawLine(Color.Black, Offset(cx, cy - halfH), Offset(cx, cy + halfH), strokeWidth = outerW)
                                drawLine(Color.Black, Offset(cx - capW, cy - halfH), Offset(cx + capW, cy - halfH), strokeWidth = outerW)
                                drawLine(Color.Black, Offset(cx - capW, cy + halfH), Offset(cx + capW, cy + halfH), strokeWidth = outerW)
                                drawLine(Color.White, Offset(cx, cy - halfH), Offset(cx, cy + halfH), strokeWidth = innerW)
                                drawLine(Color.White, Offset(cx - capW, cy - halfH), Offset(cx + capW, cy - halfH), strokeWidth = innerW)
                                drawLine(Color.White, Offset(cx - capW, cy + halfH), Offset(cx + capW, cy + halfH), strokeWidth = innerW)
                            }
                            3 -> {
                                // Crosshair 十字准星，热点在中心 (cx, cy)
                                val arm = h * 0.42f
                                val outerW = (outlinePx * 1.9f).coerceAtLeast(2.2f)
                                val innerW = (outlinePx * 0.9f).coerceAtLeast(1.0f)
                                drawLine(Color.Black, Offset(cx - arm, cy), Offset(cx + arm, cy), strokeWidth = outerW)
                                drawLine(Color.Black, Offset(cx, cy - arm), Offset(cx, cy + arm), strokeWidth = outerW)
                                drawLine(Color.White, Offset(cx - arm, cy), Offset(cx + arm, cy), strokeWidth = innerW)
                                drawLine(Color.White, Offset(cx, cy - arm), Offset(cx, cy + arm), strokeWidth = innerW)
                            }
                            else -> {
                                // Windows 标准白底黑边指针箭头，热点在尖端 (cx, cy)
                                val arrow = Path().apply {
                                    moveTo(cx, cy)
                                    lineTo(cx, cy + h)
                                    lineTo(cx + w * 0.32f, cy + h * 0.72f)
                                    lineTo(cx + w * 0.56f, cy + h * 1.06f)
                                    lineTo(cx + w * 0.75f, cy + h * 1.00f)
                                    lineTo(cx + w * 0.51f, cy + h * 0.65f)
                                    lineTo(cx + w, cy + h * 0.65f)
                                    close()
                                }
                                drawPath(arrow, color = Color.White)
                                drawPath(arrow, color = Color(0xFF0A0A0A), style = Stroke(width = outlinePx))
                            }
                        }
                    }
                }

                // 手机控手机触摸脉冲水波层
                if (uiState.isRemoteAndroid) {
                    PhoneTouchRippleOverlay(
                        ripplePos = phoneRipplePos,
                        rippleSeq = phoneRippleSeq
                    )
                }

                // 仅在控电脑且检测到实体鼠标但尚未被系统锁定时显示轻量引导徽标，锁定后自动隐藏以免遮挡画面
                if (!uiState.isRemoteAndroid && hardwareMouseDetected && !isPointerCaptureLocked && !isWatchOnly && !hubOpen) {
                    Surface(
                        onClick = { triggerImmediateCapture?.invoke() },
                        color = GlassBg,
                        shape = RoundedCornerShape(999.dp),
                        border = BorderStroke(1.dp, Color(0xAAFFB74D)),
                        modifier = Modifier
                            .align(Alignment.TopEnd)
                            .windowInsetsPadding(topEndSafeInsets)
                            .padding(top = 8.dp, end = 10.dp)
                    ) {
                        Row(
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(5.dp),
                            modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp)
                        ) {
                            Icon(
                                imageVector = Icons.Default.Mouse,
                                contentDescription = null,
                                tint = Color(0xFFFFB74D),
                                modifier = Modifier.size(13.dp)
                            )
                            Text(
                                text = "点此锁控鼠标 ($externalMouseEventCount)",
                                color = GlassText,
                                style = MaterialTheme.typography.labelSmall
                            )
                        }
                    }
                }

                // 顶部状态胶囊：手机控手机使用专属轻盈手机胶囊，控电脑使用 PC 遥测胶囊，完全隔离
                if (uiState.isRemoteAndroid) {
                    if (showMiniHud && !phoneSheetOpen) {
                        PhoneRemoteTopPill(
                            uiState = uiState,
                            isWatchOnly = isWatchOnly,
                            onClick = {
                                if (uiState.showVirtualKeyboardBar) {
                                    onToggleKeyboardPanel()
                                }
                                phoneSheetOpen = true
                            },
                            modifier = Modifier
                                .align(Alignment.TopStart)
                                .windowInsetsPadding(topStartSafeInsets)
                                .padding(start = 10.dp, end = 10.dp, top = 8.dp)
                                .widthIn(max = if (isPortrait) 290.dp else 420.dp)
                        )
                    }
                } else if (showMiniHud) {
                    MiniTelemetryPill(
                        uiState = uiState,
                        streamW = effectiveStreamW,
                        streamH = effectiveStreamH,
                        isWatchOnly = isWatchOnly,
                        onClick = {
                            if (uiState.showVirtualKeyboardBar && keyboardMode == KeyboardPanelMode.IME) {
                                onToggleKeyboardPanel()
                            }
                            hubPage = ControlHubPage.MAIN
                            hubOpen = true
                        },
                        modifier = Modifier
                            .align(Alignment.TopStart)
                            .windowInsetsPadding(topStartSafeInsets)
                            .padding(start = 10.dp, end = 10.dp, top = 8.dp)
                            .widthIn(max = if (isPortrait) 270.dp else 420.dp)
                    )
                }

                // 详细性能统计 HUD（与 PC 端 3 行右下角悬浮编码卡完全同步：不遮挡核心视野且信息完整无截断）
                if (uiState.showDetailedStatsHud) {
                    DetailedStreamHud(
                        uiState = uiState,
                        streamW = effectiveStreamW,
                        streamH = effectiveStreamH,
                        modifier = Modifier
                            .align(Alignment.BottomEnd)
                            .windowInsetsPadding(bottomStartSafeInsets)
                            .padding(end = 10.dp, bottom = 10.dp)
                    )
                }

                // Sunshine/Moonlight 风格多点触控 Xbox 360 虚拟手柄浮层（仅控电脑）
                if (!uiState.isRemoteAndroid && uiState.isVirtualGamepadVisible && !isWatchOnly && !hubOpen && !uiState.showVirtualKeyboardBar) {
                    VirtualGamepadOverlay(
                        driverAvailable = uiState.gamepadBackendAvailable,
                        driverNotice = uiState.gamepadStatusMessage,
                        onGamepadState = onSendGamepadFrame,
                        onClose = onToggleVirtualGamepad
                    )
                }

                // Toast 反馈条
                androidx.compose.animation.AnimatedVisibility(
                    visible = uiState.toastMessage != null,
                    enter = fadeIn() + slideInVertically { -it / 2 },
                    exit = fadeOut(),
                    modifier = Modifier
                        .align(Alignment.TopCenter)
                        .windowInsetsPadding(topCenterSafeInsets)
                        .padding(top = 42.dp, start = 24.dp, end = 24.dp)
                ) {
                    uiState.toastMessage?.let { msg ->
                        Surface(
                            color = GlassSurface,
                            border = BorderStroke(1.dp, Pc.accentBorder),
                            shape = RoundedCornerShape(50)
                        ) {
                            Text(
                                text = msg,
                                color = Pc.accent,
                                style = MaterialTheme.typography.labelMedium,
                                maxLines = 2,
                                overflow = TextOverflow.Ellipsis,
                                modifier = Modifier.padding(horizontal = 14.dp, vertical = 8.dp)
                            )
                        }
                    }
                }

                // 横屏触控板模式下的轻量左下角鼠标辅助胶囊（仅控电脑）
                if (!uiState.isRemoteAndroid && !isPortrait && uiState.isTrackpadMode && !uiState.showVirtualKeyboardBar && !isWatchOnly && !hubOpen) {
                    LandscapeTrackpadAuxPill(
                        onLeftClick = {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onTrackpadTapClick()
                        },
                        onMiddleClick = onTrackpadMiddleClick,
                        onMiddleButtonState = onTrackpadMiddleButtonState,
                        onWheelScroll = onTwoFingerWheel,
                        onRightClick = {
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            onTrackpadTwoFingerRightClick()
                        },
                        onKeyboard = onToggleKeyboardPanel,
                        modifier = Modifier
                            .align(Alignment.BottomStart)
                            .windowInsetsPadding(bottomStartSafeInsets)
                            .padding(start = 14.dp, bottom = 14.dp)
                    )
                }

                // 双模式键盘悬浮面板：输入法(手机中文直输) <-> 电脑键盘(全按键)
                if (uiState.showVirtualKeyboardBar) {
                    VirtualKeyboardPanel(
                        mode = if (uiState.isRemoteAndroid) KeyboardPanelMode.IME else keyboardMode,
                        onModeChange = { keyboardMode = it },
                        onSendBinaryKeyTap = onSendBinaryKeyTap,
                        onSendBinaryKeyState = onSendBinaryKeyState,
                        onSendTextString = onSendTextString,
                        onSendShortcut = onSendShortcut,
                        onDismiss = onToggleKeyboardPanel,
                        modifier = Modifier.align(Alignment.BottomCenter)
                    )
                }

                // 贴边可拖拽悬浮球：手机控手机用 Easycontrol/QuickBall 风格单手悬浮球，控电脑用 PC 悬浮球
                if (uiState.isRemoteAndroid) {
                    if (!phoneSheetOpen && !uiState.showVirtualKeyboardBar) {
                        PhoneEdgeQuickBall(
                            containerW = viewW,
                            containerH = viewH,
                            rttMs = uiState.rttMs,
                            reconnecting = uiState.reconnectAttempt > 0,
                            remoteAudioMuted = uiState.remoteAudioMuted,
                            remotePhoneSpeakerMuted = uiState.remotePhoneSpeakerMuted,
                            isWatchOnly = isWatchOnly,
                            onAction = onSendAndroidAction,
                            onToggleLocalAudioMute = onToggleRemoteAudioMute,
                            onOpenSheet = { phoneSheetOpen = true }
                        )
                    }
                } else if (!hubOpen) {
                    FloatingEdgeBall(
                        containerW = viewW,
                        containerH = viewH,
                        rttMs = uiState.rttMs,
                        reconnecting = uiState.reconnectAttempt > 0,
                        isTrackpad = uiState.isTrackpadMode,
                        isWatchOnly = isWatchOnly,
                        onTap = {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            if (uiState.showVirtualKeyboardBar && keyboardMode == KeyboardPanelMode.IME) {
                                onToggleKeyboardPanel()
                            }
                            hubPage = ControlHubPage.MAIN
                            hubOpen = true
                        }
                    )
                }
            }

            // 竖屏 + 触控板模式下的独立「掌中触控甲板」
            if (showPortraitTrackpadDeck) {
                PortraitTrackpadDeck(
                    viewport = viewport,
                    touchpadHeight = portraitTouchpadHeight,
                    onToggleTrackpadMode = onToggleTrackpadMode,
                    onToggleKeyboardPanel = onToggleKeyboardPanel,
                    onOpenHub = {
                        hubPage = ControlHubPage.MAIN
                        hubOpen = true
                    },
                    onTrackpadMove = onTrackpadMove,
                    onTrackpadTapClick = onTrackpadTapClick,
                    onTrackpadMiddleClick = onTrackpadMiddleClick,
                    onTrackpadMiddleButtonState = onTrackpadMiddleButtonState,
                    onTrackpadTwoFingerRightClick = onTrackpadTwoFingerRightClick,
                    onTrackpadDragState = onTrackpadDragState,
                    onTwoFingerWheel = onTwoFingerWheel,
                    onDisconnect = onDisconnect
                )
            } else if (showPortraitQuickDock) {
                PortraitBottomControlDock(
                    linkMode = uiState.linkMode,
                    onSwitchToTrackpad = onToggleTrackpadMode,
                    onToggleKeyboardPanel = onToggleKeyboardPanel,
                    onSendShortcut = onSendShortcut,
                    onOpenHub = {
                        hubPage = ControlHubPage.MAIN
                        hubOpen = true
                    },
                    onDisconnect = onDisconnect
                )
            }
        }

        // 手机控手机专属极简底部导航胶囊（可一键在面板内隐藏，看剧/打游戏零遮挡）
        AnimatedVisibility(
            visible = uiState.isRemoteAndroid && phoneShowSlimNav && !phoneSheetOpen && !uiState.showVirtualKeyboardBar,
            enter = fadeIn() + slideInVertically { it / 2 },
            exit = fadeOut() + slideOutVertically { it / 2 },
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .navigationBarsPadding()
        ) {
            PhoneSlimNavBar(
                remoteAudioMuted = uiState.remoteAudioMuted,
                remotePhoneSpeakerMuted = uiState.remotePhoneSpeakerMuted,
                onAction = onSendAndroidAction,
                onToggleLocalAudioMute = onToggleRemoteAudioMute,
                onOpenSheet = { phoneSheetOpen = true }
            )
        }

        // 手机控手机专属控制面板（完全独立于 PC ControlHubPanel）
        if (uiState.isRemoteAndroid) {
            PhoneControlSheet(
                visible = phoneSheetOpen,
                uiState = uiState,
                isPortrait = isPortrait,
                maxPanelHeight = if (isPortrait) maxHeight * 0.82f else maxHeight * 0.90f,
                effectiveStreamW = effectiveStreamW,
                effectiveStreamH = effectiveStreamH,
                isWatchOnly = isWatchOnly,
                showTopPill = showMiniHud,
                showSlimNav = phoneShowSlimNav,
                fillViewport = fillViewport,
                orientationMode = orientationMode,
                isZoomed = uiState.zoomScale > 1.001f ||
                    kotlin.math.abs(uiState.panX) > 0.5f ||
                    kotlin.math.abs(uiState.panY) > 0.5f,
                onAction = onSendAndroidAction,
                onToggleLocalAudioMute = onToggleRemoteAudioMute,
                onTogglePhoneSpeakerMute = onToggleRemotePhoneSpeakerMute,
                onOpenImeKeyboard = {
                    keyboardMode = KeyboardPanelMode.IME
                    if (!uiState.showVirtualKeyboardBar) {
                        onToggleKeyboardPanel()
                    }
                },
                onPushClipboard = onPushClipboardNow,
                onCycleOrientation = { orientationMode = (orientationMode + 1) % 3 },
                onToggleFillViewport = { fillViewport = !fillViewport },
                onToggleSlimNav = { phoneShowSlimNav = !phoneShowSlimNav },
                onToggleTopPill = { showMiniHud = !showMiniHud },
                onToggleWatchOnly = { isWatchOnly = !isWatchOnly },
                onToggleDetailedStatsHud = onToggleDetailedStatsHud,
                onResetZoom = { onZoomPan(0.1f, 0f, 0f, viewW, viewH) },
                onClose = { phoneSheetOpen = false },
                onDisconnect = onDisconnect
            )
        }

        // 虚拟鼠标可自由拖拽专用滚轮浮条（仅控电脑）
        if (!uiState.isRemoteAndroid && uiState.isTrackpadMode && !isWatchOnly && !hubOpen && !uiState.showVirtualKeyboardBar) {
            DraggableFloatingScrollWheel(
                containerW = constraints.maxWidth.toFloat(),
                containerH = constraints.maxHeight.toFloat(),
                onWheelStep = onWheelStep
            )
        }

        // PC 控制中心遮罩 + 浮层（仅控电脑时展示，手机控手机使用独立 PhoneControlSheet）
        AnimatedVisibility(
            visible = !uiState.isRemoteAndroid && hubOpen,
            enter = fadeIn(),
            exit = fadeOut(),
            modifier = Modifier.fillMaxSize()
        ) {
            Box(
                modifier = Modifier
                    .fillMaxSize()
                    .background(Color(0x4D1A2B45))
                    .clickable(
                        interactionSource = remember { MutableInteractionSource() },
                        indication = null
                    ) { hubOpen = false }
            )
        }

        AnimatedVisibility(
            visible = !uiState.isRemoteAndroid && hubOpen,
            enter = fadeIn() + scaleIn(initialScale = 0.95f) + slideInVertically { it / 6 },
            exit = fadeOut() + scaleOut(targetScale = 0.96f) + slideOutVertically { it / 6 },
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .then(if (isPortrait) Modifier.fillMaxWidth() else Modifier.widthIn(max = 580.dp).fillMaxWidth())
        ) {
            ControlHubPanel(
                uiState = uiState,
                page = hubPage,
                onPageChange = { hubPage = it },
                isPortrait = isPortrait,
                maxPanelHeight = if (isPortrait) maxHeight * 0.80f else maxHeight * 0.90f,
                effectiveStreamW = effectiveStreamW,
                effectiveStreamH = effectiveStreamH,
                phoneMatchedSize = phoneMatchedSize,
                isWatchOnly = isWatchOnly,
                onToggleWatchOnly = {
                    isWatchOnly = !isWatchOnly
                    hubOpen = false
                },
                showMiniHud = showMiniHud,
                onToggleMiniHud = { showMiniHud = !showMiniHud },
                fillViewport = fillViewport,
                onToggleFillViewport = { fillViewport = !fillViewport },
                orientationMode = orientationMode,
                onCycleOrientation = { orientationMode = (orientationMode + 1) % 3 },
                isZoomed = uiState.zoomScale > 1.001f ||
                    kotlin.math.abs(uiState.panX) > 0.5f ||
                    kotlin.math.abs(uiState.panY) > 0.5f,
                onResetZoom = { onZoomPan(0.1f, 0f, 0f, viewW, viewH) },
                onToggleTrackpadMode = {
                    onToggleTrackpadMode()
                    hubOpen = false
                },
                onToggleGameMouseMode = {
                    onToggleGameMouseMode()
                    hubOpen = false
                },
                onToggleVirtualGamepad = {
                    onToggleVirtualGamepad()
                    hubOpen = false
                },
                onToggleDetailedStatsHud = {
                    onToggleDetailedStatsHud()
                },
                keyboardMode = keyboardMode,
                onOpenKeyboardMode = { targetMode ->
                    keyboardMode = targetMode
                    if (!uiState.showVirtualKeyboardBar) {
                        onToggleKeyboardPanel()
                    }
                    hubOpen = false
                },
                onSendBinaryKeyTap = onSendBinaryKeyTap,
                onSendShortcut = onSendShortcut,
                onPushClipboard = {
                    onPushClipboardNow()
                    hubOpen = false
                },
                onApplyQuality = { w, h, fps, br ->
                    onStreamQualityChange(w, h, fps, br)
                    hubOpen = false
                },
                onSwitchMonitor = onSwitchMonitor,
                onCreateVirtualDisplay = onCreateVirtualDisplay,
                onRemoveVirtualDisplay = onRemoveVirtualDisplay,
                onLockScreen = {
                    onPowerAction("LOCK", false)
                    hubOpen = false
                },
                onRequestShutdown = { pendingPowerConfirm = "SHUTDOWN" },
                onRequestRestart = { pendingPowerConfirm = "RESTART" },
                onCloseHub = { hubOpen = false },
                onDisconnect = {
                    hubOpen = false
                    onDisconnect()
                }
            )
        }
    }

    pendingPowerConfirm?.let { action ->
        val label = if (action == "SHUTDOWN") "关机" else "重启"
        AlertDialog(
            onDismissRequest = { pendingPowerConfirm = null },
            containerColor = Pc.surface,
            shape = RoundedCornerShape(18.dp),
            title = { Text("确认远程$label？", color = Pc.text) },
            text = {
                Text(
                    "这个操作会立刻作用在远端 Windows 上，当前会话会被切断。",
                    color = Pc.text2
                )
            },
            confirmButton = {
                TextButton(onClick = {
                    onPowerAction(action, true)
                    pendingPowerConfirm = null
                    hubOpen = false
                }) {
                    Text("确认$label", color = Pc.danger)
                }
            },
            dismissButton = {
                TextButton(onClick = { pendingPowerConfirm = null }) { Text("取消", color = Pc.text2) }
            }
        )
    }
}

@Composable
private fun MiniTelemetryPill(
    uiState: RemoteSessionUiState,
    streamW: Int,
    streamH: Int,
    isWatchOnly: Boolean,
    onClick: () -> Unit,
    modifier: Modifier = Modifier
) {
    val dotColor = when {
        uiState.reconnectAttempt > 0 -> Pc.warn
        uiState.rttMs <= 40 -> Pc.green
        uiState.rttMs <= 100 -> Pc.warn
        else -> Pc.danger
    }
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(50),
        color = GlassBg,
        border = BorderStroke(1.dp, GlassLine),
        modifier = modifier
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Box(
                modifier = Modifier
                    .size(6.dp)
                    .background(dotColor, CircleShape)
            )
            Text(
                text = buildString {
                    if (uiState.reconnectAttempt > 0) {
                        append("重连 ${uiState.reconnectAttempt}/5")
                    } else {
                        append("${uiState.decodeFps.toInt()}/${uiState.targetFps} fps · ${uiState.rttMs}ms · ${streamW}×${streamH}")
                    }
                    if (isWatchOnly) append(" · 观看")
                },
                style = MaterialTheme.typography.labelSmall,
                color = GlassText,
                fontFamily = Pc.mono,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                softWrap = false,
                overflow = TextOverflow.Ellipsis
            )
            Text(
                text = "控制 ▾",
                style = MaterialTheme.typography.labelSmall,
                color = Pc.accent,
                fontWeight = FontWeight.SemiBold,
                maxLines = 1,
                softWrap = false
            )
        }
    }
}

@Composable
private fun DetailedStreamHud(
    uiState: RemoteSessionUiState,
    streamW: Int,
    streamH: Int,
    modifier: Modifier = Modifier
) {
    val dotColor = when {
        uiState.reconnectAttempt > 0 -> Pc.warn
        uiState.rttMs <= 40 -> Pc.green
        uiState.rttMs <= 100 -> Pc.warn
        else -> Pc.danger
    }
    Surface(
        shape = RoundedCornerShape(12.dp),
        color = Color(0xE0FFFFFF),
        border = BorderStroke(1.dp, GlassLine),
        modifier = modifier
    ) {
        Column(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 7.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Box(
                    modifier = Modifier
                        .size(7.dp)
                        .background(dotColor, CircleShape)
                )
                Text(
                    text = "${streamW}×${streamH} · ${uiState.decodeFps.toInt()}/${uiState.targetFps} fps · ${uiState.rttMs} ms · ${String.format("%.1f", uiState.bitrateKbps / 1000f)} Mbps",
                    style = MaterialTheme.typography.labelSmall,
                    color = GlassText,
                    fontFamily = Pc.mono,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    softWrap = false
                )
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Surface(
                    shape = RoundedCornerShape(5.dp),
                    color = Pc.accentSoft,
                    border = BorderStroke(1.dp, Pc.accentBorder)
                ) {
                    Text(
                        text = "编码",
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.accent,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp)
                    )
                }
                Text(
                    text = "${uiState.codecName} · 抖动 ${uiState.jbDelayMs}ms · 丢帧 ${uiState.framesDropped}",
                    style = MaterialTheme.typography.labelSmall,
                    color = GlassText2,
                    fontFamily = Pc.mono,
                    maxLines = 1,
                    softWrap = false
                )
            }
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Surface(
                    shape = RoundedCornerShape(5.dp),
                    color = Pc.greenSoft,
                    border = BorderStroke(1.dp, Pc.greenBorder)
                ) {
                    Text(
                        text = "解码",
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.green,
                        fontWeight = FontWeight.SemiBold,
                        modifier = Modifier.padding(horizontal = 5.dp, vertical = 1.dp)
                    )
                }
                Text(
                    text = "硬解 ${uiState.decodeMs}ms · ${uiState.linkMode.label}",
                    style = MaterialTheme.typography.labelSmall,
                    color = GlassText2,
                    fontFamily = Pc.mono,
                    maxLines = 1,
                    softWrap = false
                )
            }
        }
    }
}

@Composable
private fun FloatingEdgeBall(
    containerW: Float,
    containerH: Float,
    rttMs: Int,
    reconnecting: Boolean,
    isTrackpad: Boolean,
    isWatchOnly: Boolean,
    onTap: () -> Unit
) {
    val density = LocalDensity.current
    val safeTopPx = max(
        WindowInsets.statusBars.getTop(density),
        WindowInsets.displayCutout.getTop(density)
    ).toFloat()
    val safeBottomPx = max(
        WindowInsets.navigationBars.getBottom(density),
        WindowInsets.displayCutout.getBottom(density)
    ).toFloat()
    val safeLeftPx = WindowInsets.displayCutout.getLeft(density, LayoutDirection.Ltr).toFloat()
    val safeRightPx = WindowInsets.displayCutout.getRight(density, LayoutDirection.Ltr).toFloat()
    val ballPx = with(density) { 46.dp.toPx() }
    val marginPx = with(density) { 10.dp.toPx() }

    val minX = safeLeftPx + marginPx
    val maxX = (containerW - ballPx - safeRightPx - marginPx).coerceAtLeast(minX)
    val minY = (safeTopPx + with(density) { 42.dp.toPx() }).coerceAtMost((containerH - ballPx - marginPx).coerceAtLeast(0f))
    val maxY = (containerH - ballPx - safeBottomPx - marginPx).coerceAtLeast(minY)

    var snappedRight by remember { mutableStateOf(true) }
    var yFraction by remember { mutableFloatStateOf(0.45f) }
    var isDragging by remember { mutableStateOf(false) }
    var dragX by remember { mutableFloatStateOf(maxX) }
    var dragY by remember { mutableFloatStateOf((minY + (maxY - minY) * yFraction).coerceIn(minY, maxY)) }

    val restX = if (snappedRight) maxX else minX
    val restY = (minY + (maxY - minY) * yFraction).coerceIn(minY, maxY)
    val targetOffset = if (isDragging) {
        IntOffset(dragX.roundToInt(), dragY.roundToInt())
    } else {
        IntOffset(restX.roundToInt(), restY.roundToInt())
    }
    val animOffset by animateIntOffsetAsState(
        targetValue = targetOffset,
        animationSpec = spring(dampingRatio = 0.78f, stiffness = Spring.StiffnessMedium),
        label = "floatingBallOffset"
    )
    val idleAlpha by animateFloatAsState(
        targetValue = if (isDragging) 1f else 0.84f,
        label = "floatingBallAlpha"
    )
    val dotColor = when {
        reconnecting || rttMs > 100 -> Pc.warn
        else -> Pc.green
    }

    Surface(
        onClick = onTap,
        shape = CircleShape,
        color = GlassBg,
        border = BorderStroke(
            width = 1.5.dp,
            color = if (isWatchOnly) Pc.warn else Pc.accentBorder
        ),
        modifier = Modifier
            .offset { animOffset }
            .size(46.dp)
            .alpha(idleAlpha)
            .pointerInput(containerW, containerH, minX, maxX, minY, maxY) {
                detectDragGestures(
                    onDragStart = {
                        isDragging = true
                        dragX = restX
                        dragY = restY
                    },
                    onDragEnd = {
                        isDragging = false
                        snappedRight = (dragX + ballPx / 2f) >= containerW / 2f
                        yFraction = if (maxY > minY) {
                            ((dragY - minY) / (maxY - minY)).coerceIn(0f, 1f)
                        } else {
                            0.5f
                        }
                    },
                    onDragCancel = {
                        isDragging = false
                    },
                    onDrag = { change, dragAmount ->
                        change.consume()
                        dragX = (dragX + dragAmount.x).coerceIn(minX, maxX)
                        dragY = (dragY + dragAmount.y).coerceIn(minY, maxY)
                    }
                )
            }
    ) {
        Box(contentAlignment = Alignment.Center) {
            Icon(
                imageVector = when {
                    isWatchOnly -> Icons.Default.Lock
                    isTrackpad -> Icons.Default.Mouse
                    else -> Icons.Default.Apps
                },
                contentDescription = "打开控制中心",
                tint = if (isWatchOnly) Pc.warn else Pc.accent,
                modifier = Modifier.size(20.dp)
            )
            Box(
                modifier = Modifier
                    .align(Alignment.TopEnd)
                    .padding(8.dp)
                    .size(7.dp)
                    .background(dotColor, CircleShape)
                    .border(1.dp, Color.White, CircleShape)
            )
        }
    }
}

@Composable
private fun LandscapeTrackpadAuxPill(
    onLeftClick: () -> Unit,
    onMiddleClick: () -> Unit,
    onMiddleButtonState: (Boolean) -> Unit,
    onWheelScroll: (Float) -> Unit,
    onRightClick: () -> Unit,
    onKeyboard: () -> Unit,
    modifier: Modifier = Modifier
) {
    Surface(
        shape = RoundedCornerShape(50),
        color = GlassBg,
        border = BorderStroke(1.dp, GlassLine),
        modifier = modifier
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 6.dp, vertical = 4.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Surface(
                onClick = onLeftClick,
                shape = RoundedCornerShape(50),
                color = GlassTile
            ) {
                Text(
                    "左键",
                    style = MaterialTheme.typography.labelMedium,
                    color = GlassText,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp)
                )
            }
            TrackpadScrollWheelKey(
                onMiddleClick = onMiddleClick,
                onMiddleButtonState = onMiddleButtonState,
                onWheelScroll = onWheelScroll,
                compact = true
            )
            Surface(
                onClick = onRightClick,
                shape = RoundedCornerShape(50),
                color = GlassTile
            ) {
                Text(
                    "右键",
                    style = MaterialTheme.typography.labelMedium,
                    color = GlassText,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 7.dp)
                )
            }
            Surface(
                onClick = onKeyboard,
                shape = CircleShape,
                color = Color.Transparent
            ) {
                Box(
                    modifier = Modifier.size(34.dp),
                    contentAlignment = Alignment.Center
                ) {
                    Icon(
                        Icons.Default.Keyboard,
                        contentDescription = "虚拟键盘",
                        tint = GlassText,
                        modifier = Modifier.size(16.dp)
                    )
                }
            }
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ControlHubPanel(
    uiState: RemoteSessionUiState,
    page: ControlHubPage,
    onPageChange: (ControlHubPage) -> Unit,
    isPortrait: Boolean,
    maxPanelHeight: androidx.compose.ui.unit.Dp,
    effectiveStreamW: Int,
    effectiveStreamH: Int,
    phoneMatchedSize: Pair<Int, Int>,
    isWatchOnly: Boolean,
    onToggleWatchOnly: () -> Unit,
    showMiniHud: Boolean,
    onToggleMiniHud: () -> Unit,
    fillViewport: Boolean,
    onToggleFillViewport: () -> Unit,
    orientationMode: Int,
    onCycleOrientation: () -> Unit,
    isZoomed: Boolean,
    onResetZoom: () -> Unit,
    onToggleTrackpadMode: () -> Unit,
    onToggleGameMouseMode: () -> Unit,
    onToggleVirtualGamepad: () -> Unit,
    onToggleDetailedStatsHud: () -> Unit,
    keyboardMode: KeyboardPanelMode,
    onOpenKeyboardMode: (KeyboardPanelMode) -> Unit,
    onSendBinaryKeyTap: (Int, Boolean, Int) -> Unit,
    onSendShortcut: (String) -> Unit,
    onPushClipboard: () -> Unit,
    onApplyQuality: (maxW: Int, maxH: Int, fps: Int, bitrateKbps: Int) -> Unit,
    onSwitchMonitor: (Int) -> Unit,
    onCreateVirtualDisplay: (Int, Int, Int) -> Unit,
    onRemoveVirtualDisplay: (Int) -> Unit,
    onLockScreen: () -> Unit,
    onRequestShutdown: () -> Unit,
    onRequestRestart: () -> Unit,
    onCloseHub: () -> Unit,
    onDisconnect: () -> Unit
) {
    val cornerShape = if (isPortrait) {
        RoundedCornerShape(topStart = 24.dp, topEnd = 24.dp)
    } else {
        RoundedCornerShape(topStart = 22.dp, topEnd = 22.dp, bottomStart = 18.dp, bottomEnd = 18.dp)
    }

    Surface(
        shape = cornerShape,
        color = GlassSurface,
        border = BorderStroke(1.dp, GlassLine),
        modifier = Modifier
            .then(if (isPortrait) Modifier else Modifier.padding(bottom = 10.dp))
            .windowInsetsPadding(
                WindowInsets.navigationBars.union(
                    WindowInsets.displayCutout.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal)
                )
            )
            .heightIn(max = maxPanelHeight)
            .clickable(
                interactionSource = remember { MutableInteractionSource() },
                indication = null
            ) {}
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .imePadding()
                .padding(horizontal = 16.dp, vertical = 12.dp)
        ) {
            // 顶部拖拽把手
            Box(
                modifier = Modifier
                    .align(Alignment.CenterHorizontally)
                    .width(36.dp)
                    .height(4.dp)
                    .background(Pc.borderStrong, RoundedCornerShape(2.dp))
            )
            Spacer(Modifier.height(10.dp))

            when (page) {
                ControlHubPage.MAIN -> ControlHubMainPage(
                    uiState = uiState,
                    effectiveStreamW = effectiveStreamW,
                    effectiveStreamH = effectiveStreamH,
                    isWatchOnly = isWatchOnly,
                    onToggleWatchOnly = onToggleWatchOnly,
                    showMiniHud = showMiniHud,
                    onToggleMiniHud = onToggleMiniHud,
                    fillViewport = fillViewport,
                    onToggleFillViewport = onToggleFillViewport,
                    orientationMode = orientationMode,
                    onCycleOrientation = onCycleOrientation,
                    isZoomed = isZoomed,
                    onResetZoom = onResetZoom,
                    onToggleTrackpadMode = onToggleTrackpadMode,
                    onToggleGameMouseMode = onToggleGameMouseMode,
                    onToggleVirtualGamepad = onToggleVirtualGamepad,
                    onToggleDetailedStatsHud = onToggleDetailedStatsHud,
                    keyboardMode = keyboardMode,
                    onOpenKeyboardMode = onOpenKeyboardMode,
                    onOpenQuality = { onPageChange(ControlHubPage.QUALITY) },
                    onOpenDisplays = { onPageChange(ControlHubPage.DISPLAYS) },
                    onOpenPower = { onPageChange(ControlHubPage.POWER) },
                    onSwitchMonitor = onSwitchMonitor,
                    onPushClipboard = onPushClipboard,
                    onSendBinaryKeyTap = onSendBinaryKeyTap,
                    onSendShortcut = onSendShortcut,
                    onCloseHub = onCloseHub,
                    onDisconnect = onDisconnect
                )
                ControlHubPage.QUALITY -> ControlHubQualityPage(
                    uiState = uiState,
                    phoneMatchedSize = phoneMatchedSize,
                    onBack = { onPageChange(ControlHubPage.MAIN) },
                    onApplyQuality = onApplyQuality
                )
                ControlHubPage.DISPLAYS -> ControlHubDisplaysPage(
                    uiState = uiState,
                    phoneMatchedSize = phoneMatchedSize,
                    onBack = { onPageChange(ControlHubPage.MAIN) },
                    onSwitchMonitor = onSwitchMonitor,
                    onCreateVirtualDisplay = onCreateVirtualDisplay,
                    onRemoveVirtualDisplay = onRemoveVirtualDisplay
                )
                ControlHubPage.POWER -> ControlHubPowerPage(
                    onBack = { onPageChange(ControlHubPage.MAIN) },
                    onLockScreen = onLockScreen,
                    onRequestRestart = onRequestRestart,
                    onRequestShutdown = onRequestShutdown
                )
            }
        }
    }
}

@Composable
private fun ControlHubMainPage(
    uiState: RemoteSessionUiState,
    effectiveStreamW: Int,
    effectiveStreamH: Int,
    isWatchOnly: Boolean,
    onToggleWatchOnly: () -> Unit,
    showMiniHud: Boolean,
    onToggleMiniHud: () -> Unit,
    fillViewport: Boolean,
    onToggleFillViewport: () -> Unit,
    orientationMode: Int,
    onCycleOrientation: () -> Unit,
    isZoomed: Boolean,
    onResetZoom: () -> Unit,
    onToggleTrackpadMode: () -> Unit,
    onToggleGameMouseMode: () -> Unit,
    onToggleVirtualGamepad: () -> Unit,
    onToggleDetailedStatsHud: () -> Unit,
    keyboardMode: KeyboardPanelMode,
    onOpenKeyboardMode: (KeyboardPanelMode) -> Unit,
    onOpenQuality: () -> Unit,
    onOpenDisplays: () -> Unit,
    onOpenPower: () -> Unit,
    onSwitchMonitor: (Int) -> Unit,
    onPushClipboard: () -> Unit,
    onSendBinaryKeyTap: (Int, Boolean, Int) -> Unit,
    onSendShortcut: (String) -> Unit,
    onCloseHub: () -> Unit,
    onDisconnect: () -> Unit
) {
    // 顶部状态头 + 断开/关闭（紧凑呈现 RTT/FPS/Mbps/核验码）
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Row(
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                Box(
                    modifier = Modifier
                        .size(7.dp)
                        .background(
                            if (uiState.reconnectAttempt == 0) Pc.accent else Pc.warn,
                            CircleShape
                        )
                )
                Text(
                    text = if (uiState.reconnectAttempt > 0) {
                        "重连中 ${uiState.reconnectAttempt}/5"
                    } else {
                        uiState.linkMode.label
                    },
                    style = MaterialTheme.typography.titleMedium,
                    color = Pc.text,
                    fontWeight = FontWeight.SemiBold
                )
                if (uiState.sasShortCode.isNotEmpty()) {
                    Surface(
                        shape = RoundedCornerShape(6.dp),
                        color = Pc.greenSoft,
                        border = BorderStroke(1.dp, Pc.greenBorder)
                    ) {
                        Text(
                            text = "SAS ${uiState.sasShortCode.take(4)}",
                            style = MaterialTheme.typography.labelSmall,
                            color = Pc.green,
                            fontFamily = Pc.mono,
                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp)
                        )
                    }
                }
            }
            Spacer(Modifier.height(2.dp))
            Text(
                text = "${uiState.codecName} · ${effectiveStreamW}×${effectiveStreamH} · ${uiState.rttMs}ms · ${uiState.decodeFps.toInt()}/${uiState.targetFps}fps · ${String.format("%.1f", uiState.bitrateKbps / 1000f)}Mbps",
                style = MaterialTheme.typography.labelSmall,
                color = Pc.text3,
                fontFamily = Pc.mono,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
        Row(
            horizontalArrangement = Arrangement.spacedBy(6.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Surface(
                onClick = onDisconnect,
                shape = RoundedCornerShape(50),
                color = Pc.dangerSoft,
                border = BorderStroke(1.dp, Pc.dangerBorder)
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Icon(Icons.Default.PowerSettingsNew, null, tint = Pc.danger, modifier = Modifier.size(13.dp))
                    Text("断开", style = MaterialTheme.typography.labelMedium, color = Pc.danger)
                }
            }
            Surface(
                onClick = onCloseHub,
                shape = CircleShape,
                color = GlassTile,
                border = BorderStroke(1.dp, GlassLine),
                modifier = Modifier.size(32.dp)
            ) {
                Box(contentAlignment = Alignment.Center) {
                    Icon(Icons.Default.Close, contentDescription = "关闭控制中心", tint = GlassText2, modifier = Modifier.size(16.dp))
                }
            }
        }
    }

    if (uiState.isHostLocked) {
        Spacer(Modifier.height(8.dp))
        Surface(
            shape = RoundedCornerShape(10.dp),
            color = Pc.warn.copy(alpha = 0.12f),
            border = BorderStroke(1.dp, Pc.warn.copy(alpha = 0.32f))
        ) {
            Text(
                text = "对端处于锁屏 / UAC 安全桌面，输入可能受限",
                style = MaterialTheme.typography.labelSmall,
                color = Pc.warn,
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 10.dp, vertical = 7.dp)
            )
        }
    }

    // 一级前置：多屏直切栏（借鉴 UU远程 重构菜单将多屏与虚拟屏提至一级）
    Spacer(Modifier.height(12.dp))
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(8.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        var physIdx = 0
        var virtIdx = 0
        uiState.monitors.forEach { m ->
            val label = if (m.isVirtual) {
                virtIdx += 1
                "虚拟屏$virtIdx · ${m.physWidth}×${m.physHeight}"
            } else {
                physIdx += 1
                "物理屏$physIdx · ${m.physWidth}×${m.physHeight}"
            }
            PcChip(
                label = label,
                selected = m.index == uiState.activeMonitorIndex
            ) {
                onSwitchMonitor(m.index)
            }
        }
        PcChip(
            label = "+ 虚拟屏/管理",
            selected = false
        ) { onOpenDisplays() }
    }

    // 核心 4 列控制宫格（借鉴 ToDesk / UU远程 / 向日葵 移动端功能矩阵）
    Spacer(Modifier.height(12.dp))
    val orientationLabel = when (orientationMode) {
        1 -> "横屏"
        2 -> "竖屏"
        else -> "自动旋转"
    }
    Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            HubGridTile(
                icon = if (uiState.isTrackpadMode) Icons.Default.Mouse else Icons.Default.TouchApp,
                title = if (uiState.isTrackpadMode) "触控板" else "触屏直点",
                subtitle = if (uiState.isTrackpadMode) "精细指针" else "点击即触",
                active = uiState.isTrackpadMode,
                modifier = Modifier.weight(1f),
                onClick = onToggleTrackpadMode
            )
            HubGridTile(
                icon = Icons.Default.Translate,
                title = "系统输入法",
                subtitle = "中文/语音直输",
                active = uiState.showVirtualKeyboardBar && keyboardMode == KeyboardPanelMode.IME,
                modifier = Modifier.weight(1f),
                onClick = { onOpenKeyboardMode(KeyboardPanelMode.IME) }
            )
            HubGridTile(
                icon = Icons.Default.Keyboard,
                title = "电脑键盘",
                subtitle = "QWERTY · F1-F12",
                active = uiState.showVirtualKeyboardBar && keyboardMode == KeyboardPanelMode.PC_FULL,
                modifier = Modifier.weight(1f),
                onClick = { onOpenKeyboardMode(KeyboardPanelMode.PC_FULL) }
            )
            HubGridTile(
                icon = Icons.Default.Tune,
                title = "画质分辨率",
                subtitle = "${effectiveStreamW}×${effectiveStreamH}",
                active = false,
                modifier = Modifier.weight(1f),
                onClick = onOpenQuality
            )
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            HubGridTile(
                icon = Icons.Default.Monitor,
                title = "屏幕管理",
                subtitle = "${uiState.monitors.size} 块屏幕",
                active = uiState.monitors.any { it.isVirtual },
                modifier = Modifier.weight(1f),
                onClick = onOpenDisplays
            )
            HubGridTile(
                icon = Icons.Default.ScreenRotation,
                title = orientationLabel,
                subtitle = "方向切换",
                active = orientationMode != 0,
                modifier = Modifier.weight(1f),
                onClick = onCycleOrientation
            )
            HubGridTile(
                icon = Icons.Default.FitScreen,
                title = if (fillViewport) "铺满全屏" else "完整适应",
                subtitle = if (fillViewport) "无黑边" else "原比例",
                active = fillViewport,
                modifier = Modifier.weight(1f),
                onClick = onToggleFillViewport
            )
            HubGridTile(
                icon = if (isWatchOnly) Icons.Default.Lock else Icons.Default.LockOpen,
                title = if (isWatchOnly) "防误触中" else "观看锁定",
                subtitle = if (isWatchOnly) "仅缩放看" else "纯享防点",
                active = isWatchOnly,
                activeAccent = Pc.warn,
                modifier = Modifier.weight(1f),
                onClick = onToggleWatchOnly
            )
        }

        // Sunshine / Moonlight 游戏增强控制行
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            HubGridTile(
                icon = Icons.Default.SportsEsports,
                title = "虚拟手柄",
                subtitle = when {
                    uiState.isVirtualGamepadVisible -> "Xbox360 开启"
                    uiState.gamepadBackendAvailable == true -> "ViGEm 已就绪"
                    uiState.gamepadBackendAvailable == false -> "需 ViGEmBus"
                    else -> "手柄/震动"
                },
                active = uiState.isVirtualGamepadVisible,
                modifier = Modifier.weight(1f),
                onClick = onToggleVirtualGamepad
            )
            HubGridTile(
                icon = Icons.Default.GpsFixed,
                title = "游戏鼠标",
                subtitle = if (uiState.isGameMouseMode) "FPS 相对锁定" else "3D 视角转身",
                active = uiState.isGameMouseMode,
                modifier = Modifier.weight(1f),
                onClick = onToggleGameMouseMode
            )
            HubGridTile(
                icon = Icons.Default.Speed,
                title = "串流 HUD",
                subtitle = if (uiState.showDetailedStatsHud) "解:${uiState.decodeMs}ms 抖:${uiState.jbDelayMs}ms" else "延迟/丢帧面板",
                active = uiState.showDetailedStatsHud,
                modifier = Modifier.weight(1f),
                onClick = onToggleDetailedStatsHud
            )
        }
    }

    // 高频系统组合键条（向日葵 + ToDesk 风格：无需展开全键盘一键直达）
    Spacer(Modifier.height(12.dp))
    Text("常用快捷键", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
    Spacer(Modifier.height(6.dp))
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .horizontalScroll(rememberScrollState()),
        horizontalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        PcChip("Esc", selected = false) { onSendBinaryKeyTap(0x1B, false, 0) }
        PcChip("Win", selected = false) { onSendBinaryKeyTap(0x5B, true, 0) }
        PcChip("Alt+Tab", selected = false) { onSendShortcut("ALT_TAB") }
        PcChip("桌面 Win+D", selected = false) { onSendShortcut("WIN_D") }
        PcChip("复制", selected = false) { onSendBinaryKeyTap(0x43, false, ControlCodec.MOD_CTRL) }
        PcChip("粘贴", selected = false) { onSendBinaryKeyTap(0x56, false, ControlCodec.MOD_CTRL) }
        PcChip("任务管理器", selected = false) { onSendShortcut("TASK_MGR") }
        PcChip("Alt+F4", selected = false) { onSendBinaryKeyTap(0x73, false, ControlCodec.MOD_ALT) }
    }

    // 底部轻辅助条：重置缩放 / 传剪贴板 / 状态角标开关 / 电源管理
    Spacer(Modifier.height(12.dp))
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(6.dp)
    ) {
        HubMiniBarButton(
            icon = Icons.Default.ZoomOutMap,
            label = if (isZoomed) "1:1还原" else "1:1视野",
            active = isZoomed,
            modifier = Modifier.weight(1f),
            onClick = {
                onResetZoom()
                onCloseHub()
            }
        )
        HubMiniBarButton(
            icon = Icons.Default.ContentPaste,
            label = "剪贴板",
            active = false,
            modifier = Modifier.weight(1f),
            onClick = onPushClipboard
        )
        HubMiniBarButton(
            icon = if (showMiniHud) Icons.Default.Visibility else Icons.Default.VisibilityOff,
            label = if (showMiniHud) "角标开" else "角标关",
            active = showMiniHud,
            modifier = Modifier.weight(1f),
            onClick = onToggleMiniHud
        )
        HubMiniBarButton(
            icon = Icons.Default.PowerSettingsNew,
            label = "电源",
            active = false,
            modifier = Modifier.weight(1f),
            onClick = onOpenPower
        )
    }
}

@Composable
private fun HubGridTile(
    icon: ImageVector,
    title: String,
    subtitle: String,
    active: Boolean,
    modifier: Modifier = Modifier,
    activeAccent: Color = Pc.accent,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(14.dp),
        color = if (active) activeAccent.copy(alpha = 0.16f) else GlassTile,
        border = BorderStroke(
            1.dp,
            if (active) activeAccent.copy(alpha = 0.55f) else GlassLine
        ),
        modifier = modifier
    ) {
        Column(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 6.dp, vertical = 10.dp),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            Icon(
                imageVector = icon,
                contentDescription = title,
                tint = if (active) activeAccent else GlassText,
                modifier = Modifier.size(20.dp)
            )
            Text(
                text = title,
                style = MaterialTheme.typography.labelMedium,
                color = if (active) activeAccent else GlassText,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Text(
                text = subtitle,
                style = MaterialTheme.typography.labelSmall,
                color = GlassText2,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

@Composable
private fun HubMiniBarButton(
    icon: ImageVector,
    label: String,
    active: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(12.dp),
        color = if (active) Pc.accentSoft else GlassTile,
        border = BorderStroke(1.dp, if (active) Pc.accentBorder else GlassLine),
        modifier = modifier
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 8.dp, vertical = 9.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center
        ) {
            Icon(
                imageVector = icon,
                contentDescription = label,
                tint = if (active) Pc.accent else GlassText2,
                modifier = Modifier.size(14.dp)
            )
            Spacer(Modifier.width(5.dp))
            Text(
                text = label,
                style = MaterialTheme.typography.labelSmall,
                color = if (active) Pc.accent else GlassText2,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
        }
    }
}

@Composable
private fun SubPageHeader(
    title: String,
    trailing: String? = null,
    onBack: () -> Unit
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically
    ) {
        IconButton(onClick = onBack, modifier = Modifier.size(36.dp)) {
            Icon(
                Icons.AutoMirrored.Filled.ArrowBack,
                contentDescription = "返回控制中心",
                tint = GlassText,
                modifier = Modifier.size(18.dp)
            )
        }
        Spacer(Modifier.width(4.dp))
        Text(
            text = title,
            style = MaterialTheme.typography.titleMedium,
            color = GlassText,
            modifier = Modifier.weight(1f)
        )
        if (!trailing.isNullOrBlank()) {
            Text(
                text = trailing,
                style = MaterialTheme.typography.labelSmall,
                color = Pc.accent,
                fontFamily = Pc.mono
            )
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ControlHubQualityPage(
    uiState: RemoteSessionUiState,
    phoneMatchedSize: Pair<Int, Int>,
    onBack: () -> Unit,
    onApplyQuality: (maxW: Int, maxH: Int, fps: Int, bitrateKbps: Int) -> Unit
) {
    var selectedW by remember(uiState.streamWidth, uiState.streamHeight) { mutableIntStateOf(uiState.streamWidth) }
    var selectedH by remember(uiState.streamWidth, uiState.streamHeight) { mutableIntStateOf(uiState.streamHeight) }
    var isCustomRes by remember(uiState.streamWidth, uiState.streamHeight, phoneMatchedSize) {
        mutableStateOf(
            QUICK_RESOLUTION_PRESETS.none { it.first == uiState.streamWidth && it.second == uiState.streamHeight } &&
                !(phoneMatchedSize.first == uiState.streamWidth && phoneMatchedSize.second == uiState.streamHeight)
        )
    }
    var customWText by remember(uiState.streamWidth, uiState.streamHeight) { mutableStateOf(uiState.streamWidth.toString()) }
    var customHText by remember(uiState.streamWidth, uiState.streamHeight) { mutableStateOf(uiState.streamHeight.toString()) }
    var targetFps by remember(uiState.targetFps) { mutableIntStateOf(uiState.targetFps) }
    var bitrate by remember(uiState.targetBitrateKbps) { mutableFloatStateOf(uiState.targetBitrateKbps.toFloat()) }

    SubPageHeader(
        title = "画质与分辨率",
        trailing = "${selectedW}×${selectedH} · ${targetFps}fps",
        onBack = onBack
    )
    Spacer(Modifier.height(10.dp))

    PcCard {
        Text("分辨率", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
        Spacer(Modifier.height(8.dp))
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            PcChip(
                label = "匹配手机 ${phoneMatchedSize.first}×${phoneMatchedSize.second}",
                selected = !isCustomRes &&
                    selectedW == phoneMatchedSize.first &&
                    selectedH == phoneMatchedSize.second
            ) {
                isCustomRes = false
                selectedW = phoneMatchedSize.first
                selectedH = phoneMatchedSize.second
                customWText = phoneMatchedSize.first.toString()
                customHText = phoneMatchedSize.second.toString()
            }
            QUICK_RESOLUTION_PRESETS.forEach { (w, h) ->
                PcChip(
                    label = "$w×$h",
                    selected = !isCustomRes && selectedW == w && selectedH == h
                ) {
                    isCustomRes = false
                    selectedW = w
                    selectedH = h
                    customWText = w.toString()
                    customHText = h.toString()
                }
            }
            PcChip(label = "自定义", selected = isCustomRes) { isCustomRes = true }
        }

        if (isCustomRes) {
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                OutlinedTextField(
                    value = customWText,
                    onValueChange = { txt ->
                        val clean = txt.filter(Char::isDigit).take(4)
                        customWText = clean
                        clean.toIntOrNull()?.let { if (it in 640..3840) selectedW = it }
                    },
                    label = { Text("宽") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    singleLine = true,
                    shape = RoundedCornerShape(10.dp),
                    colors = drawerFieldColors(),
                    modifier = Modifier.weight(1f)
                )
                OutlinedTextField(
                    value = customHText,
                    onValueChange = { txt ->
                        val clean = txt.filter(Char::isDigit).take(4)
                        customHText = clean
                        clean.toIntOrNull()?.let { if (it in 360..2160) selectedH = it }
                    },
                    label = { Text("高") },
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                    singleLine = true,
                    shape = RoundedCornerShape(10.dp),
                    colors = drawerFieldColors(),
                    modifier = Modifier.weight(1f)
                )
            }
        }

        Spacer(Modifier.height(12.dp))
        Text("帧率上限", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
        Spacer(Modifier.height(8.dp))
        FlowRow(
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            QUICK_FPS_PRESETS.forEach { f ->
                PcChip(label = "$f fps", selected = targetFps == f) { targetFps = f }
            }
        }

        Spacer(Modifier.height(10.dp))
        Row(modifier = Modifier.fillMaxWidth()) {
            Text("码率上限", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
            Spacer(Modifier.weight(1f))
            Text(
                "${bitrate.toInt()} kbps",
                style = MaterialTheme.typography.labelSmall,
                color = Pc.text2,
                fontFamily = Pc.mono
            )
        }
        Slider(
            value = bitrate,
            onValueChange = { bitrate = it },
            valueRange = 1000f..12000f,
            colors = SliderDefaults.colors(
                thumbColor = Pc.accent,
                activeTrackColor = Pc.accent,
                inactiveTrackColor = Pc.surface3
            )
        )
        PcPrimaryButton(
            text = "应用 ${selectedW}×${selectedH} @ ${targetFps}fps",
            modifier = Modifier.fillMaxWidth()
        ) {
            val w = (customWText.toIntOrNull() ?: selectedW).coerceIn(640, 3840)
            val h = (customHText.toIntOrNull() ?: selectedH).coerceIn(360, 2160)
            selectedW = w
            selectedH = h
            onApplyQuality(w, h, targetFps, bitrate.toInt())
        }
    }
}

@OptIn(ExperimentalLayoutApi::class)
@Composable
private fun ControlHubDisplaysPage(
    uiState: RemoteSessionUiState,
    phoneMatchedSize: Pair<Int, Int>,
    onBack: () -> Unit,
    onSwitchMonitor: (Int) -> Unit,
    onCreateVirtualDisplay: (Int, Int, Int) -> Unit,
    onRemoveVirtualDisplay: (Int) -> Unit
) {
    var showVddCreator by remember { mutableStateOf(false) }
    var newVddPresetIdx by remember { mutableIntStateOf(7) }
    var newVddFps by remember { mutableIntStateOf(60) }

    val virtualMonitorsCount = uiState.monitors.count { it.isVirtual }
    val physicalMonitorsCount = uiState.monitors.count { !it.isVirtual }
    val maxVirtual = uiState.maxVirtualDisplays.coerceAtLeast(1)

    SubPageHeader(
        title = "显示器与虚拟屏",
        trailing = "虚拟 ${virtualMonitorsCount}/${maxVirtual} · 共 ${uiState.monitors.size} 屏",
        onBack = onBack
    )
    Spacer(Modifier.height(10.dp))

    PcCard(padding = 12.dp) {
        var physSeq = 0
        var virtSeq = 0
        if (uiState.monitors.isEmpty()) {
            Text(
                "正在获取电脑显示器拓扑…",
                style = MaterialTheme.typography.bodySmall,
                color = Pc.text3
            )
        } else {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                val modeHint = when {
                    virtualMonitorsCount > 0 && physicalMonitorsCount > 0 ->
                        "双屏并行中：电脑物理屏与虚拟屏同时运行，互不干扰"
                    virtualMonitorsCount > 0 ->
                        "当前仅虚拟屏运行中（无头 / 隐私模式）"
                    else ->
                        "当前仅物理屏运行；新建虚拟屏可突破物理分辨率与比例限制"
                }
                Surface(
                    shape = RoundedCornerShape(10.dp),
                    color = if (virtualMonitorsCount > 0) Pc.accentSoft else Pc.surface2,
                    border = BorderStroke(
                        1.dp,
                        if (virtualMonitorsCount > 0) Pc.accentBorder else Pc.line
                    )
                ) {
                    Text(
                        text = modeHint,
                        style = MaterialTheme.typography.labelSmall,
                        color = if (virtualMonitorsCount > 0) Pc.accent else Pc.text2,
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 10.dp, vertical = 7.dp)
                    )
                }
                uiState.monitors.forEach { m ->
                    val friendlyLabel = if (m.isVirtual) {
                        virtSeq += 1
                        "虚拟屏 $virtSeq"
                    } else {
                        physSeq += 1
                        if (m.isPrimary) "物理屏 $physSeq (主屏)" else "物理屏 $physSeq"
                    }
                    val selected = m.index == uiState.activeMonitorIndex
                    Surface(
                        onClick = { onSwitchMonitor(m.index) },
                        shape = RoundedCornerShape(12.dp),
                        color = if (selected) Pc.accentSoft else Pc.surface2,
                        border = BorderStroke(
                            1.dp,
                            if (selected) Pc.accentBorder else Pc.line
                        )
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 10.dp, vertical = 9.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.SpaceBetween
                        ) {
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(8.dp),
                                modifier = Modifier.weight(1f)
                            ) {
                                Box(
                                    modifier = Modifier
                                        .size(7.dp)
                                        .background(
                                            when {
                                                selected -> Pc.accent
                                                m.isVirtual -> Pc.info
                                                else -> Pc.text3
                                            },
                                            CircleShape
                                        )
                                )
                                Column {
                                    Text(
                                        text = friendlyLabel,
                                        style = MaterialTheme.typography.labelLarge,
                                        color = if (selected) Pc.text else Pc.text2
                                    )
                                    Text(
                                        text = "${m.physWidth}×${m.physHeight}" +
                                            if (m.isVirtual) " · 虚拟扩展屏" else " · 物理显示器",
                                        style = MaterialTheme.typography.labelSmall,
                                        color = Pc.text3,
                                        fontFamily = Pc.mono
                                    )
                                }
                            }
                            Row(
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(6.dp)
                            ) {
                                if (selected) {
                                    Surface(
                                        shape = RoundedCornerShape(6.dp),
                                        color = Pc.greenSoft,
                                        border = BorderStroke(1.dp, Pc.greenBorder)
                                    ) {
                                        Text(
                                            text = "当前画面",
                                            style = MaterialTheme.typography.labelSmall,
                                            color = Pc.green,
                                            modifier = Modifier.padding(horizontal = 6.dp, vertical = 3.dp)
                                        )
                                    }
                                }
                                if (m.isVirtual) {
                                    Surface(
                                        onClick = { onRemoveVirtualDisplay(m.index) },
                                        shape = RoundedCornerShape(8.dp),
                                        color = Pc.dangerSoft,
                                        border = BorderStroke(1.dp, Pc.dangerBorder)
                                    ) {
                                        Icon(
                                            Icons.Default.Close,
                                            contentDescription = "移除虚拟屏",
                                            tint = Pc.danger,
                                            modifier = Modifier
                                                .padding(6.dp)
                                                .size(14.dp)
                                        )
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        Spacer(Modifier.height(10.dp))
        val vddPresets = listOf(
            Triple("匹配手机", phoneMatchedSize.first, phoneMatchedSize.second),
            Triple("720P", 1280, 720),
            Triple("900P", 1600, 900),
            Triple("1080P", 1920, 1080),
            Triple("16:10", 1920, 1200),
            Triple("20:9", 2400, 1080),
            Triple("2K", 2560, 1440),
            Triple("2K 16:10", 2560, 1600),
            Triple("4K", 3840, 2160)
        )
        val selectedPreset = vddPresets.getOrElse(newVddPresetIdx) { vddPresets[7] }

        if (virtualMonitorsCount < maxVirtual) {
            if (!showVddCreator) {
                PcGhostButton(
                    text = if (uiState.isCreatingVirtualDisplay) {
                        "正在创建虚拟屏…"
                    } else {
                        "+ 新建虚拟屏 (${virtualMonitorsCount}/${maxVirtual})"
                    },
                    modifier = Modifier.fillMaxWidth()
                ) {
                    if (!uiState.isCreatingVirtualDisplay) {
                        showVddCreator = true
                    }
                }
            } else {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Text(
                        "选择虚拟屏幕分辨率（突破物理屏限制）",
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.text2
                    )
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalArrangement = Arrangement.spacedBy(6.dp)
                    ) {
                        vddPresets.forEachIndexed { i, (label, w, h) ->
                            PcChip(
                                label = "$label ${w}×${h}",
                                selected = newVddPresetIdx == i
                            ) {
                                newVddPresetIdx = i
                            }
                        }
                    }
                    Row(
                        horizontalArrangement = Arrangement.spacedBy(6.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        listOf(60, 120, 144, 240).forEach { fpsOpt ->
                            PcChip(
                                label = "$fpsOpt Hz",
                                selected = newVddFps == fpsOpt
                            ) {
                                newVddFps = fpsOpt
                            }
                        }
                    }
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        PcGhostButton("取消", Modifier.weight(1f)) {
                            showVddCreator = false
                        }
                        PcPrimaryButton(
                            text = if (uiState.isCreatingVirtualDisplay) "创建中…" else "创建并切换",
                            enabled = !uiState.isCreatingVirtualDisplay,
                            modifier = Modifier.weight(1.6f)
                        ) {
                            onCreateVirtualDisplay(selectedPreset.second, selectedPreset.third, newVddFps)
                            showVddCreator = false
                        }
                    }
                }
            }
        } else {
            Text(
                "已创建上限 ${maxVirtual} 块虚拟屏，移除后可继续新建",
                style = MaterialTheme.typography.labelSmall,
                color = Pc.text3
            )
        }

        if (!uiState.vddInstalled && virtualMonitorsCount == 0) {
            Spacer(Modifier.height(6.dp))
            Text(
                "提示：若被控端尚未安装或升级虚拟屏驱动，请先在电脑端点击「安装虚拟屏驱动」",
                style = MaterialTheme.typography.labelSmall,
                color = Pc.warn
            )
        }
    }
}

@Composable
private fun ControlHubPowerPage(
    onBack: () -> Unit,
    onLockScreen: () -> Unit,
    onRequestRestart: () -> Unit,
    onRequestShutdown: () -> Unit
) {
    SubPageHeader(
        title = "电源与安全",
        onBack = onBack
    )
    Spacer(Modifier.height(10.dp))
    PcCard(padding = 12.dp) {
        PcGhostButton("锁定 Windows 屏幕 (Win+L)", Modifier.fillMaxWidth()) { onLockScreen() }
        Spacer(Modifier.height(8.dp))
        Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
            PcGhostButton("重启电脑", Modifier.weight(1f)) { onRequestRestart() }
            PcGhostButton("关闭电脑", Modifier.weight(1f)) { onRequestShutdown() }
        }
    }
}

/**
 * Portrait direct-touch dock: two balanced rows instead of one scrollable strip,
 * so the input mode, current link category and disconnect stay visible together.
 */
@Composable
private fun PortraitBottomControlDock(
    linkMode: IceLinkMode,
    onSwitchToTrackpad: () -> Unit,
    onToggleKeyboardPanel: () -> Unit,
    onSendShortcut: (String) -> Unit,
    onOpenHub: () -> Unit,
    onDisconnect: () -> Unit
) {
    val dockShape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(Pc.surface, dockShape)
            .border(BorderStroke(1.dp, Pc.line), dockShape)
            .windowInsetsPadding(
                WindowInsets.navigationBars.union(
                    WindowInsets.displayCutout.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal)
                )
            )
            .padding(start = 12.dp, end = 12.dp, top = 10.dp, bottom = 8.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp)
        ) {
            Surface(
                shape = RoundedCornerShape(50),
                color = Pc.surface,
                border = BorderStroke(1.dp, Pc.line)
            ) {
                Row(
                    modifier = Modifier.padding(3.dp),
                    horizontalArrangement = Arrangement.spacedBy(2.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    InputModePill(
                        icon = { tint, size ->
                            Icon(Icons.Default.TouchApp, null, tint = tint, modifier = Modifier.size(size))
                        },
                        label = "触屏",
                        selected = true
                    ) {}
                    InputModePill(
                        icon = { tint, size ->
                            Icon(Icons.Default.Mouse, null, tint = tint, modifier = Modifier.size(size))
                        },
                        label = "触控板",
                        selected = false
                    ) { onSwitchToTrackpad() }
                }
            }
            Spacer(Modifier.weight(1f))
            LinkModeChip(linkMode)
            Surface(
                onClick = onDisconnect,
                shape = RoundedCornerShape(50),
                color = Pc.dangerSoft,
                border = BorderStroke(1.dp, Pc.dangerBorder)
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 11.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Icon(Icons.Default.Close, contentDescription = null, tint = Pc.danger, modifier = Modifier.size(15.dp))
                    Text("断开", style = MaterialTheme.typography.labelMedium, color = Pc.danger)
                }
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            DockAction(
                modifier = Modifier.weight(1f),
                icon = Icons.Default.Keyboard,
                label = "键盘",
                onClick = onToggleKeyboardPanel
            )
            DockAction(
                modifier = Modifier.weight(1f),
                label = "Win",
                onClick = { onSendShortcut("WIN") }
            )
            DockAction(
                modifier = Modifier.weight(1f),
                label = "切换",
                onClick = { onSendShortcut("ALT_TAB") }
            )
            DockAction(
                modifier = Modifier.weight(1f),
                icon = Icons.Default.Apps,
                label = "控制",
                onClick = onOpenHub
            )
        }
    }
}

/** Current transport grouped into 内网 / P2P / 公网, colored for quick recognition. */
@Composable
private fun LinkModeChip(linkMode: IceLinkMode) {
    val tint = when (linkMode.category) {
        LinkCategory.LAN -> Pc.info
        LinkCategory.P2P -> Pc.accent
        LinkCategory.PUBLIC -> Pc.warn
        null -> Pc.text3
    }
    Surface(
        shape = RoundedCornerShape(50),
        color = tint.copy(alpha = 0.12f),
        border = BorderStroke(1.dp, tint.copy(alpha = 0.32f))
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 9.dp, vertical = 6.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(5.dp)
        ) {
            Box(
                modifier = Modifier
                    .size(6.dp)
                    .background(tint, CircleShape)
            )
            Text(
                text = linkMode.category?.label ?: linkMode.label,
                style = MaterialTheme.typography.labelSmall,
                color = tint,
                maxLines = 1
            )
        }
    }
}

@Composable
private fun DockAction(
    modifier: Modifier = Modifier,
    icon: ImageVector? = null,
    label: String,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        modifier = modifier.height(38.dp),
        shape = RoundedCornerShape(12.dp),
        color = Pc.surface,
        border = BorderStroke(1.dp, Pc.line)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.Center
        ) {
            if (icon != null) {
                Icon(icon, contentDescription = null, tint = Pc.text2, modifier = Modifier.size(16.dp))
                Spacer(Modifier.width(5.dp))
            }
            Text(label, style = MaterialTheme.typography.labelMedium, color = Pc.text, maxLines = 1)
        }
    }
}

@Composable
private fun PortraitTrackpadDeck(
    viewport: ViewportRect,
    touchpadHeight: androidx.compose.ui.unit.Dp = 210.dp,
    onToggleTrackpadMode: () -> Unit,
    onToggleKeyboardPanel: () -> Unit,
    onOpenHub: () -> Unit,
    onTrackpadMove: (Float, Float, ViewportRect) -> Unit,
    onTrackpadTapClick: () -> Unit,
    onTrackpadMiddleClick: () -> Unit = {},
    onTrackpadMiddleButtonState: (Boolean) -> Unit = {},
    onTrackpadTwoFingerRightClick: () -> Unit,
    onTrackpadDragState: (Boolean) -> Unit,
    onTwoFingerWheel: (Float) -> Unit,
    onDisconnect: () -> Unit
) {
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val latestViewport by rememberUpdatedState(viewport)
    var touchActive by remember { mutableStateOf(false) }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(Pc.surface)
            .border(1.dp, Pc.line)
            .windowInsetsPadding(
                WindowInsets.navigationBars.union(
                    WindowInsets.displayCutout.only(WindowInsetsSides.Bottom + WindowInsetsSides.Horizontal)
                )
            )
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalArrangement = Arrangement.spacedBy(10.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Surface(
                shape = RoundedCornerShape(50),
                color = Pc.surface,
                border = BorderStroke(1.dp, Pc.line)
            ) {
                Row(
                    modifier = Modifier.padding(4.dp),
                    horizontalArrangement = Arrangement.spacedBy(4.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    InputModePill(
                        icon = { tint, size ->
                            Icon(Icons.Default.TouchApp, null, tint = tint, modifier = Modifier.size(size))
                        },
                        label = "触屏",
                        selected = false
                    ) { onToggleTrackpadMode() }
                    InputModePill(
                        icon = { tint, size ->
                            Icon(Icons.Default.Mouse, null, tint = tint, modifier = Modifier.size(size))
                        },
                        label = "触控板",
                        selected = true
                    ) {}
                    IconPill(contentDescription = "虚拟键盘", onClick = onToggleKeyboardPanel) {
                        Icon(Icons.Default.Keyboard, null, tint = Pc.text, modifier = Modifier.size(18.dp))
                    }
                    IconPill(contentDescription = "控制中心", onClick = onOpenHub) {
                        Icon(Icons.Default.Apps, null, tint = Pc.text, modifier = Modifier.size(18.dp))
                    }
                }
            }

            Surface(
                onClick = onDisconnect,
                shape = RoundedCornerShape(50),
                color = Pc.dangerSoft,
                border = BorderStroke(1.dp, Pc.dangerBorder)
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Icon(Icons.Default.Close, contentDescription = null, tint = Pc.danger, modifier = Modifier.size(15.dp))
                    Text("断开", style = MaterialTheme.typography.labelMedium, color = Pc.danger)
                }
            }
        }

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(touchpadHeight)
                .background(
                    brush = Brush.verticalGradient(listOf(Pc.surface2, Pc.bg)),
                    shape = RoundedCornerShape(22.dp)
                )
                .border(
                    width = 1.dp,
                    color = if (touchActive) Pc.accent.copy(alpha = 0.45f) else Pc.line,
                    shape = RoundedCornerShape(22.dp)
                )
                .pointerInput(Unit) {
                    awaitEachGesture {
                        awaitFirstDown(requireUnconsumed = false)
                        touchActive = true
                        val startMs = System.currentTimeMillis()
                        var maxFingers = 1
                        var totalMove = 0f
                        var dragging = false
                        var lastMoveMs = 0L
                        var twoFingerStartMs = 0L
                        var twoFingerMove = 0f

                        val longJob = scope.launch {
                            kotlinx.coroutines.delay(380L)
                            if (maxFingers == 1 && totalMove < 14f) {
                                dragging = true
                                haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                                onTrackpadDragState(true)
                            }
                        }
                        try {
                            do {
                                val ev = awaitPointerEvent()
                                val count = ev.changes.count { it.pressed }
                                if (count >= 2) {
                                    if (maxFingers < 2) {
                                        longJob.cancel()
                                        twoFingerStartMs = System.currentTimeMillis()
                                        twoFingerMove = 0f
                                    }
                                    maxFingers = maxFingers.coerceAtLeast(count)
                                    val pan = ev.calculatePan()
                                    twoFingerMove += pan.getDistance()
                                    if (kotlin.math.abs(pan.y) > 2.2f) {
                                        onTwoFingerWheel(pan.y)
                                    }
                                    ev.changes.forEach { it.consume() }
                                } else if (count == 1 && maxFingers == 1) {
                                    val c = ev.changes.first()
                                    val d = c.position - c.previousPosition
                                    val dist = d.getDistance()
                                    totalMove += dist
                                    if (totalMove >= 14f) longJob.cancel()
                                    val now = System.currentTimeMillis()
                                    if (dist > 0.4f && now - lastMoveMs >= 8L) {
                                        lastMoveMs = now
                                        onTrackpadMove(d.x, d.y, latestViewport)
                                    }
                                }
                            } while (ev.changes.any { it.pressed })
                        } finally {
                            longJob.cancel()
                            touchActive = false
                        }

                        val elapsed = System.currentTimeMillis() - startMs
                        if (dragging) {
                            onTrackpadDragState(false)
                        } else if (maxFingers == 1 && totalMove < 14f && elapsed < 340L) {
                            haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            onTrackpadTapClick()
                        } else if (maxFingers >= 2 &&
                            System.currentTimeMillis() - twoFingerStartMs < 280L &&
                            twoFingerMove < 22f
                        ) {
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            onTrackpadTwoFingerRightClick()
                        }
                    }
                },
            contentAlignment = Alignment.Center
        ) {
            Canvas(modifier = Modifier.fillMaxSize()) {
                val step = 22.dp.toPx()
                val cols = (size.width / step).toInt()
                val rows = (size.height / step).toInt()
                for (r in 1 until rows) {
                    for (c in 1 until cols) {
                        drawCircle(
                            color = Color.White.copy(alpha = if (touchActive) 0.08f else 0.045f),
                            radius = 1.2f,
                            center = Offset(c * step, r * step)
                        )
                    }
                }
            }
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                Box(
                    modifier = Modifier
                        .size(8.dp)
                        .background(
                            if (touchActive) Pc.accent else Pc.accent.copy(alpha = 0.55f),
                            CircleShape
                        )
                )
                Spacer(Modifier.height(8.dp))
                Text(
                    "单指移动 · 轻点左键 · 悬浮滚轮条可随意拖动",
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3
                )
            }
        }

        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            TrackpadMouseButton(
                label = "左键",
                modifier = Modifier.weight(1f),
                onClick = {
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    onTrackpadTapClick()
                }
            )
            TrackpadScrollWheelKey(
                onMiddleClick = onTrackpadMiddleClick,
                onMiddleButtonState = onTrackpadMiddleButtonState,
                onWheelScroll = onTwoFingerWheel,
                modifier = Modifier.weight(0.75f),
                compact = false
            )
            TrackpadMouseButton(
                label = "右键",
                modifier = Modifier.weight(1f),
                onClick = {
                    haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                    onTrackpadTwoFingerRightClick()
                }
            )
        }
    }
}

/**
 * 虚拟鼠标可自由拖拽滚轮浮条（拖动顶部 ⋮⋮ 把手可摆放在屏幕任意位置并持久化记住；中间上下滑轮或点按 ▲/▼ 控制电脑滚动）。
 */
@Composable
private fun DraggableFloatingScrollWheel(
    containerW: Float,
    containerH: Float,
    onWheelStep: (Int) -> Unit
) {
    val context = LocalContext.current
    val prefs = remember(context) {
        context.getSharedPreferences("remotepc_ui", Context.MODE_PRIVATE)
    }
    val density = LocalDensity.current
    val haptic = LocalHapticFeedback.current
    val latestWheelStep by rememberUpdatedState(onWheelStep)

    val barW = 48.dp
    val barH = 176.dp
    val barWPx = with(density) { barW.toPx() }
    val barHPx = with(density) { barH.toPx() }
    val sidePadPx = with(density) { 10.dp.toPx() }
    val safeLeftPx = WindowInsets.displayCutout.getLeft(density, LayoutDirection.Ltr).toFloat()
    val safeRightPx = WindowInsets.displayCutout.getRight(density, LayoutDirection.Ltr).toFloat()
    val safeTopPx = max(
        WindowInsets.statusBars.getTop(density),
        WindowInsets.displayCutout.getTop(density)
    ).toFloat()
    val safeBottomPx = max(
        WindowInsets.navigationBars.getBottom(density),
        WindowInsets.displayCutout.getBottom(density)
    ).toFloat()
    val topSafePx = safeTopPx + with(density) { 28.dp.toPx() }
    val bottomSafePx = safeBottomPx + with(density) { 16.dp.toPx() }

    val minX = safeLeftPx + sidePadPx
    val maxX = (containerW - barWPx - safeRightPx - sidePadPx).coerceAtLeast(minX)
    val minY = topSafePx.coerceAtMost((containerH - barHPx - bottomSafePx).coerceAtLeast(0f))
    val maxY = (containerH - barHPx - bottomSafePx).coerceAtLeast(minY)

    var normX by remember {
        mutableFloatStateOf(prefs.getFloat("wheel_norm_x", 0.96f).coerceIn(0f, 1f))
    }
    var normY by remember {
        mutableFloatStateOf(prefs.getFloat("wheel_norm_y", 0.45f).coerceIn(0f, 1f))
    }
    var draggingBar by remember { mutableStateOf(false) }
    var dragX by remember { mutableFloatStateOf(0f) }
    var dragY by remember { mutableFloatStateOf(0f) }
    var wheelDragging by remember { mutableStateOf(false) }
    var wheelPhasePx by remember { mutableFloatStateOf(0f) }

    val currentX = if (draggingBar) dragX else (minX + normX * (maxX - minX))
    val currentY = if (draggingBar) dragY else (minY + normY * (maxY - minY))

    val shape = RoundedCornerShape(24.dp)
    val accentColor = Pc.accent
    val active = wheelDragging || draggingBar
    val borderColor = if (active) accentColor.copy(alpha = 0.78f) else GlassLine

    Column(
        modifier = Modifier
            .offset { IntOffset(currentX.roundToInt(), currentY.roundToInt()) }
            .size(barW, barH)
            .clip(shape)
            .background(GlassBg, shape)
            .border(1.dp, borderColor, shape),
        horizontalAlignment = Alignment.CenterHorizontally
    ) {
        // 顶部自由拖拽把手（6 点握持纹理）
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(26.dp)
                .background(if (draggingBar) accentColor.copy(alpha = 0.16f) else Pc.surface2)
                .pointerInput(containerW, containerH, minX, maxX, minY, maxY) {
                    detectDragGestures(
                        onDragStart = {
                            dragX = minX + normX * (maxX - minX)
                            dragY = minY + normY * (maxY - minY)
                            draggingBar = true
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                        },
                        onDragEnd = {
                            normX = ((dragX - minX) / (maxX - minX).coerceAtLeast(1f)).coerceIn(0f, 1f)
                            normY = ((dragY - minY) / (maxY - minY).coerceAtLeast(1f)).coerceIn(0f, 1f)
                            prefs.edit()
                                .putFloat("wheel_norm_x", normX)
                                .putFloat("wheel_norm_y", normY)
                                .apply()
                            draggingBar = false
                        },
                        onDragCancel = {
                            draggingBar = false
                        },
                        onDrag = { change, dragAmount ->
                            change.consume()
                            dragX = (dragX + dragAmount.x).coerceIn(minX, maxX)
                            dragY = (dragY + dragAmount.y).coerceIn(minY, maxY)
                        }
                    )
                },
            contentAlignment = Alignment.Center
        ) {
            val gripDotColor = if (draggingBar) accentColor else Pc.text3.copy(alpha = 0.68f)
            Canvas(modifier = Modifier.size(22.dp, 12.dp)) {
                val dotColor = gripDotColor
                val r = 1.4.dp.toPx()
                val dx = size.width / 4f
                val dy = size.height / 3f
                for (row in 1..2) {
                    for (col in 1..3) {
                        drawCircle(
                            color = dotColor,
                            radius = r,
                            center = Offset(col * dx, row * dy)
                        )
                    }
                }
            }
        }

        WheelRepeatArrowButton(
            icon = Icons.Default.KeyboardArrowUp,
            contentDescription = "滚轮向上",
            stepUnits = 120,
            holdStepUnits = 90,
            onWheelStep = onWheelStep,
            modifier = Modifier
                .fillMaxWidth()
                .height(34.dp)
        )

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .weight(1f)
                .background(if (wheelDragging) accentColor.copy(alpha = 0.12f) else Color.Transparent)
                .pointerInput(Unit) {
                    awaitEachGesture {
                        awaitFirstDown(requireUnconsumed = false)
                        wheelDragging = true
                        var pendingUnits = 0f
                        var hapticAccumPx = 0f
                        var lastSendMs = 0L
                        try {
                            do {
                                val ev = awaitPointerEvent()
                                val activeTouch = ev.changes.firstOrNull { it.pressed } ?: break
                                val dy = activeTouch.position.y - activeTouch.previousPosition.y
                                val absDy = abs(dy)
                                if (absDy > 0.25f) {
                                    wheelPhasePx += dy
                                    pendingUnits += -dy * 3.2f
                                    hapticAccumPx += absDy
                                    if (hapticAccumPx >= 32f) {
                                        hapticAccumPx = 0f
                                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    }
                                    val nowMs = System.currentTimeMillis()
                                    if (abs(pendingUnits) >= 6f && nowMs - lastSendMs >= 8L) {
                                        lastSendMs = nowMs
                                        val units = pendingUnits.roundToInt()
                                        if (units != 0) {
                                            latestWheelStep(units)
                                            pendingUnits -= units
                                        }
                                    }
                                    activeTouch.consume()
                                }
                            } while (ev.changes.any { it.pressed })
                            val remain = pendingUnits.roundToInt()
                            if (remain != 0) {
                                latestWheelStep(remain)
                            }
                        } finally {
                            wheelDragging = false
                        }
                    }
                },
            contentAlignment = Alignment.Center
        ) {
            val idleRibColor = Pc.text3.copy(alpha = 0.35f)
            Canvas(modifier = Modifier.fillMaxSize()) {
                val stepPx = 10.dp.toPx()
                val phase = ((wheelPhasePx % stepPx) + stepPx) % stepPx
                val ribColor = if (wheelDragging) {
                    accentColor.copy(alpha = 0.42f)
                } else {
                    idleRibColor
                }
                val padX = size.width * 0.22f
                var y = phase - stepPx
                while (y < size.height + stepPx) {
                    if (y in 4f..(size.height - 4f)) {
                        drawLine(
                            color = ribColor,
                            start = Offset(padX, y),
                            end = Offset(size.width - padX, y),
                            strokeWidth = 1.6.dp.toPx()
                        )
                    }
                    y += stepPx
                }
            }
            Text(
                text = "滑轮",
                style = MaterialTheme.typography.labelSmall,
                color = if (wheelDragging) accentColor else Pc.text2,
                modifier = Modifier
                    .background(Pc.surface.copy(alpha = 0.92f), RoundedCornerShape(6.dp))
                    .padding(horizontal = 4.dp, vertical = 1.dp)
            )
        }

        WheelRepeatArrowButton(
            icon = Icons.Default.KeyboardArrowDown,
            contentDescription = "滚轮向下",
            stepUnits = -120,
            holdStepUnits = -90,
            onWheelStep = onWheelStep,
            modifier = Modifier
                .fillMaxWidth()
                .height(34.dp)
        )
    }
}

@Composable
private fun WheelRepeatArrowButton(
    icon: ImageVector,
    contentDescription: String,
    stepUnits: Int,
    holdStepUnits: Int,
    onWheelStep: (Int) -> Unit,
    modifier: Modifier = Modifier
) {
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val latestStep by rememberUpdatedState(onWheelStep)
    var pressed by remember { mutableStateOf(false) }

    Box(
        modifier = modifier
            .background(if (pressed) Pc.accent.copy(alpha = 0.2f) else Color.Transparent)
            .pointerInput(stepUnits, holdStepUnits) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    pressed = true
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    latestStep(stepUnits)
                    val repeatJob = scope.launch {
                        kotlinx.coroutines.delay(240L)
                        while (true) {
                            latestStep(holdStepUnits)
                            kotlinx.coroutines.delay(65L)
                        }
                    }
                    try {
                        do {
                            val ev = awaitPointerEvent()
                        } while (ev.changes.any { it.pressed })
                    } finally {
                        repeatJob.cancel()
                        pressed = false
                    }
                }
            },
        contentAlignment = Alignment.Center
    ) {
        Icon(
            imageVector = icon,
            contentDescription = contentDescription,
            tint = if (pressed) Pc.accent else Pc.text2,
            modifier = Modifier.size(18.dp)
        )
    }
}

@Composable
private fun TrackpadScrollWheelKey(
    onMiddleClick: () -> Unit,
    onMiddleButtonState: (Boolean) -> Unit,
    onWheelScroll: (Float) -> Unit,
    modifier: Modifier = Modifier,
    compact: Boolean = false
) {
    val haptic = LocalHapticFeedback.current
    val scope = rememberCoroutineScope()
    val latestMiddleClick by rememberUpdatedState(onMiddleClick)
    val latestMiddleState by rememberUpdatedState(onMiddleButtonState)
    val latestWheelScroll by rememberUpdatedState(onWheelScroll)

    var pressed by remember { mutableStateOf(false) }
    var middleHeld by remember { mutableStateOf(false) }
    var scrolling by remember { mutableStateOf(false) }
    var wheelPhasePx by remember { mutableFloatStateOf(0f) }

    val cornerRadius = if (compact) 50.dp else 14.dp
    val shape = RoundedCornerShape(cornerRadius)
    val activeHighlight = scrolling || middleHeld
    val bgColor = when {
        activeHighlight -> Pc.accentSoft
        compact -> GlassTile
        else -> Pc.surface2
    }
    val borderColor = when {
        activeHighlight -> Pc.accent.copy(alpha = 0.72f)
        pressed -> Pc.text3
        else -> Pc.line
    }

    Box(
        modifier = modifier
            .then(if (compact) Modifier else Modifier.height(48.dp))
            .clip(shape)
            .background(bgColor, shape)
            .border(1.dp, borderColor, shape)
            .pointerInput(Unit) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    pressed = true
                    var totalVertMove = 0f
                    var isWheelScrolling = false
                    var isMiddleHeld = false
                    var pendingScrollPx = 0f
                    var hapticAccumPx = 0f
                    var lastSendMs = 0L

                    val longJob = scope.launch {
                        kotlinx.coroutines.delay(380L)
                        if (!isWheelScrolling && totalVertMove < 10f) {
                            isMiddleHeld = true
                            middleHeld = true
                            haptic.performHapticFeedback(HapticFeedbackType.LongPress)
                            latestMiddleState(true)
                        }
                    }

                    try {
                        do {
                            val ev = awaitPointerEvent()
                            val active = ev.changes.firstOrNull { it.pressed } ?: break
                            val dy = active.position.y - active.previousPosition.y
                            val absDy = abs(dy)
                            if (absDy > 0.2f) {
                                totalVertMove += absDy
                                if (!isMiddleHeld && (isWheelScrolling || totalVertMove >= 7f)) {
                                    if (!isWheelScrolling) {
                                        isWheelScrolling = true
                                        scrolling = true
                                        longJob.cancel()
                                    }
                                    wheelPhasePx += dy
                                    // 向上滑 (dy < 0) -> 正向滚轮 (向上滚动); 向下滑 (dy > 0) -> 负向滚轮 (向下滚动)
                                    pendingScrollPx += -dy
                                    hapticAccumPx += absDy
                                    if (hapticAccumPx >= 36f) {
                                        hapticAccumPx = 0f
                                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                                    }
                                    val nowMs = System.currentTimeMillis()
                                    if (abs(pendingScrollPx) >= 2.0f && nowMs - lastSendMs >= 8L) {
                                        lastSendMs = nowMs
                                        latestWheelScroll(pendingScrollPx * 1.25f)
                                        pendingScrollPx = 0f
                                    }
                                    active.consume()
                                }
                            }
                        } while (ev.changes.any { it.pressed })
                        if (isWheelScrolling && abs(pendingScrollPx) >= 0.8f) {
                            latestWheelScroll(pendingScrollPx * 1.25f)
                        }
                    } finally {
                        longJob.cancel()
                        pressed = false
                        scrolling = false
                        middleHeld = false
                        if (isMiddleHeld) {
                            latestMiddleState(false)
                        }
                    }

                    if (!isMiddleHeld && !isWheelScrolling) {
                        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                        latestMiddleClick()
                    }
                }
            },
        contentAlignment = Alignment.Center
    ) {
        val accentColor = Pc.accent
        val idleRibColor = Pc.text3
        Canvas(modifier = Modifier.matchParentSize()) {
            val stepPx = 9.dp.toPx()
            val phase = ((wheelPhasePx % stepPx) + stepPx) % stepPx
            val lineAlpha = when {
                scrolling -> 0.35f
                pressed -> 0.28f
                else -> 0.22f
            }
            val ribColor = if (activeHighlight) {
                accentColor.copy(alpha = lineAlpha)
            } else {
                idleRibColor.copy(alpha = lineAlpha)
            }
            val horizontalPad = size.width * 0.2f
            var y = phase - stepPx
            while (y < size.height + stepPx) {
                if (y in 4f..(size.height - 4f)) {
                    drawLine(
                        color = ribColor,
                        start = Offset(horizontalPad, y),
                        end = Offset(size.width - horizontalPad, y),
                        strokeWidth = 1.2.dp.toPx()
                    )
                }
                y += stepPx
            }
        }

        Text(
            text = if (scrolling) "滚轮" else "中键",
            style = if (compact) MaterialTheme.typography.labelMedium else MaterialTheme.typography.labelLarge,
            color = if (activeHighlight) Pc.accent else if (compact) GlassText else Pc.text,
            modifier = if (compact) Modifier.padding(horizontal = 12.dp, vertical = 7.dp) else Modifier
        )
    }
}

@Composable
private fun TrackpadMouseButton(
    label: String,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    val interaction = remember { MutableInteractionSource() }
    val scale = rememberPressScale(interaction)
    Surface(
        onClick = onClick,
        interactionSource = interaction,
        modifier = modifier
            .height(48.dp)
            .graphicsLayer {
                scaleX = scale
                scaleY = scale
            },
        shape = RoundedCornerShape(14.dp),
        color = Pc.surface2,
        border = BorderStroke(1.dp, Pc.line)
    ) {
        Box(contentAlignment = Alignment.Center) {
            Text(label, style = MaterialTheme.typography.labelLarge, color = Pc.text)
        }
    }
}

@Composable
private fun InputModePill(
    icon: @Composable (Color, androidx.compose.ui.unit.Dp) -> Unit,
    label: String,
    selected: Boolean,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(50),
        color = if (selected) Pc.accentSoft else Color.Transparent,
        border = if (selected) BorderStroke(1.dp, Pc.accentBorder) else null
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            icon(if (selected) Pc.accent else GlassText2, 15.dp)
            Text(
                label,
                style = MaterialTheme.typography.labelMedium,
                color = if (selected) Pc.accent else GlassText2,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal
            )
        }
    }
}

@Composable
private fun IconPill(
    contentDescription: String,
    onClick: () -> Unit,
    content: @Composable () -> Unit
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(50),
        color = Color.Transparent
    ) {
        Box(
            modifier = Modifier.size(38.dp),
            contentAlignment = Alignment.Center
        ) {
            content()
        }
    }
}

private class AspectFitVideoContainer(
    context: Context,
    eglContext: EglBase.Context,
    initialStreamW: Int,
    initialStreamH: Int,
    initialFill: Boolean,
    private val onSurfaceReady: () -> Unit,
    private val onResolutionChanged: (Int, Int) -> Unit
) : FrameLayout(context) {

    val renderer: SurfaceViewRenderer = SurfaceViewRenderer(context)
    /** B1 UDP 通道的直出画面。MediaCodec 绑这个 Surface，不经过 libwebrtc 的 EglRenderer。 */
    private val udpSurfaceView: SurfaceView = SurfaceView(context)
    private var udpMode = false
    var onUdpSurfaceChanged: ((android.view.Surface?) -> Unit)? = null
    private var streamW: Int = initialStreamW.coerceAtLeast(1)
    private var streamH: Int = initialStreamH.coerceAtLeast(1)
    private var fillViewport: Boolean = initialFill

    init {
        setBackgroundColor(android.graphics.Color.BLACK)
        renderer.init(
            eglContext,
            object : RendererCommon.RendererEvents {
                override fun onFirstFrameRendered() {}
                override fun onFrameResolutionChanged(
                    videoWidth: Int,
                    videoHeight: Int,
                    rotation: Int
                ) {
                    val rw = if (rotation == 90 || rotation == 270) videoHeight else videoWidth
                    val rh = if (rotation == 90 || rotation == 270) videoWidth else videoHeight
                    if (rw > 0 && rh > 0) {
                        post {
                            if (streamW != rw || streamH != rh) {
                                streamW = rw
                                streamH = rh
                                requestLayout()
                                renderer.requestLayout()
                            }
                            onResolutionChanged(rw, rh)
                        }
                    }
                }
            }
        )
        renderer.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                post {
                    requestLayout()
                    renderer.requestLayout()
                    onSurfaceReady()
                }
            }

            override fun surfaceChanged(
                holder: SurfaceHolder,
                format: Int,
                width: Int,
                height: Int
            ) {
                post {
                    requestLayout()
                    renderer.requestLayout()
                }
            }

            override fun surfaceDestroyed(holder: SurfaceHolder) {}
        })
        renderer.setScalingType(
            if (initialFill) RendererCommon.ScalingType.SCALE_ASPECT_FILL
            else RendererCommon.ScalingType.SCALE_ASPECT_FIT
        )
        renderer.setEnableHardwareScaler(false)
        renderer.setMirror(false)
        addView(
            renderer,
            LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT, Gravity.CENTER)
        )

        udpSurfaceView.visibility = android.view.View.GONE
        udpSurfaceView.holder.addCallback(object : SurfaceHolder.Callback {
            override fun surfaceCreated(holder: SurfaceHolder) {
                if (udpMode && holder.surface.isValid) onUdpSurfaceChanged?.invoke(holder.surface)
            }

            override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {}

            override fun surfaceDestroyed(holder: SurfaceHolder) {
                onUdpSurfaceChanged?.invoke(null)
            }
        })
        addView(
            udpSurfaceView,
            LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT, Gravity.CENTER)
        )
    }

    /** 切到 UDP 直出：隐藏 WebRTC 渲染视图、显示直出 Surface（同层只留一个，避免 Z 序打架）。 */
    fun setUdpMode(on: Boolean) {
        if (on == udpMode) return
        udpMode = on
        renderer.visibility = if (on) android.view.View.GONE else android.view.View.VISIBLE
        udpSurfaceView.visibility = if (on) android.view.View.VISIBLE else android.view.View.GONE
        if (on) {
            post {
                val s = udpSurfaceView.holder.surface
                if (s != null && s.isValid) onUdpSurfaceChanged?.invoke(s)
            }
        } else {
            onUdpSurfaceChanged?.invoke(null)
        }
        requestLayout()
    }

    fun updateStreamConfig(w: Int, h: Int, fill: Boolean) {
        val nw = w.coerceAtLeast(1)
        val nh = h.coerceAtLeast(1)
        if (nw != streamW || nh != streamH || fill != fillViewport) {
            streamW = nw
            streamH = nh
            fillViewport = fill
            renderer.setScalingType(
                if (fill) RendererCommon.ScalingType.SCALE_ASPECT_FILL
                else RendererCommon.ScalingType.SCALE_ASPECT_FIT
            )
            requestLayout()
            renderer.requestLayout()
            invalidate()
        }
    }

    override fun onSizeChanged(w: Int, h: Int, oldw: Int, oldh: Int) {
        super.onSizeChanged(w, h, oldw, oldh)
        if (w != oldw || h != oldh) {
            post {
                requestLayout()
                renderer.requestLayout()
            }
        }
    }

    override fun onMeasure(widthMeasureSpec: Int, heightMeasureSpec: Int) {
        val containerW = MeasureSpec.getSize(widthMeasureSpec).coerceAtLeast(1)
        val containerH = MeasureSpec.getSize(heightMeasureSpec).coerceAtLeast(1)
        setMeasuredDimension(containerW, containerH)
        if (fillViewport) {
            renderer.measure(
                MeasureSpec.makeMeasureSpec(containerW, MeasureSpec.EXACTLY),
                MeasureSpec.makeMeasureSpec(containerH, MeasureSpec.EXACTLY)
            )
        } else {
            val containerRatio = containerW.toFloat() / containerH.toFloat()
            val streamRatio = streamW.toFloat() / streamH.toFloat()
            val childW: Int
            val childH: Int
            if (containerRatio > streamRatio) {
                childH = containerH
                childW = (containerH * streamRatio).roundToInt().coerceIn(1, containerW)
            } else {
                childW = containerW
                childH = (containerW / streamRatio).roundToInt().coerceIn(1, containerH)
            }
            renderer.measure(
                MeasureSpec.makeMeasureSpec(childW, MeasureSpec.EXACTLY),
                MeasureSpec.makeMeasureSpec(childH, MeasureSpec.EXACTLY)
            )
        }
        val (udpW, udpH) = udpChildSize(containerW, containerH)
        udpSurfaceView.measure(
            MeasureSpec.makeMeasureSpec(udpW, MeasureSpec.EXACTLY),
            MeasureSpec.makeMeasureSpec(udpH, MeasureSpec.EXACTLY)
        )
    }

    /**
     * UDP 直出 Surface 只能等比缩放、无法像 WebRTC renderer 那样裁切，
     * 所以这里独立按视频真实宽高算 aspect-fit 尺寸，不跟随 renderer 的 measure 结果。
     */
    private fun udpChildSize(containerW: Int, containerH: Int): Pair<Int, Int> {
        val ratio = if (streamW > 0 && streamH > 0) streamW.toFloat() / streamH.toFloat() else 16f / 9f
        return if (containerW / containerH.toFloat() > ratio) {
            val h = containerH
            val w = (containerH * ratio).roundToInt().coerceIn(1, containerW)
            w to h
        } else {
            val w = containerW
            val h = (containerW / ratio).roundToInt().coerceIn(1, containerH)
            w to h
        }
    }

    override fun onLayout(changed: Boolean, left: Int, top: Int, right: Int, bottom: Int) {
        val containerW = (right - left).coerceAtLeast(1)
        val containerH = (bottom - top).coerceAtLeast(1)
        val childW = renderer.measuredWidth.coerceAtLeast(1)
        val childH = renderer.measuredHeight.coerceAtLeast(1)
        val cx = (containerW - childW) / 2
        val cy = (containerH - childH) / 2
        renderer.layout(cx, cy, cx + childW, cy + childH)
        val uw = udpSurfaceView.measuredWidth.coerceAtLeast(1)
        val uh = udpSurfaceView.measuredHeight.coerceAtLeast(1)
        val ux = (containerW - uw) / 2
        val uy = (containerH - uh) / 2
        udpSurfaceView.layout(ux, uy, ux + uw, uy + uh)
    }

    fun release() {
        onUdpSurfaceChanged?.invoke(null)
        renderer.release()
    }
}

private fun computeCoverViewportRect(
    viewW: Float,
    viewH: Float,
    streamW: Int,
    streamH: Int
): ViewportRect {
    val safeViewW = viewW.coerceAtLeast(1f)
    val safeViewH = viewH.coerceAtLeast(1f)
    val safeStreamW = streamW.coerceAtLeast(1).toFloat()
    val safeStreamH = streamH.coerceAtLeast(1).toFloat()
    val scale = max(safeViewW / safeStreamW, safeViewH / safeStreamH)
    val width = safeStreamW * scale
    val height = safeStreamH * scale
    return ViewportRect(
        offsetX = (safeViewW - width) / 2f,
        offsetY = (safeViewH - height) / 2f,
        width = width,
        height = height
    )
}

private fun computePhoneMatchedResolution(viewW: Float, viewH: Float): Pair<Int, Int> {
    val safeW = viewW.coerceAtLeast(100f)
    val safeH = viewH.coerceAtLeast(100f)
    return if (safeW >= safeH) {
        val w = 2400
        val h = ((w * safeH / safeW).toInt().coerceIn(720, 2160)) and 1.inv()
        w to h
    } else {
        val h = 1920
        val w = ((h * safeW / safeH).toInt().coerceIn(720, 1920)) and 1.inv()
        w to h
    }
}

@Composable
private fun drawerFieldColors() = OutlinedTextFieldDefaults.colors(
    focusedTextColor = Pc.text,
    unfocusedTextColor = Pc.text,
    focusedContainerColor = Pc.surface2,
    unfocusedContainerColor = Pc.surface2,
    cursorColor = Pc.accent,
    focusedBorderColor = Pc.accent.copy(alpha = 0.6f),
    unfocusedBorderColor = Pc.line,
    focusedLabelColor = Pc.text2,
    unfocusedLabelColor = Pc.text3
)

