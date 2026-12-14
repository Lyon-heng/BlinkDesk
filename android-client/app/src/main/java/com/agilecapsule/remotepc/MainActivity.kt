package com.agilecapsule.remotepc

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.view.WindowManager
import android.widget.FrameLayout
import androidx.activity.ComponentActivity
import androidx.activity.compose.BackHandler
import androidx.activity.enableEdgeToEdge
import androidx.core.view.WindowCompat
import androidx.activity.viewModels
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.platform.ComposeView
import androidx.compose.ui.platform.ViewCompositionStrategy
import com.agilecapsule.remotepc.input.ExternalMouseHandler
import com.agilecapsule.remotepc.input.GamepadInputTracker
import com.agilecapsule.remotepc.protocol.ControlCodec
import com.agilecapsule.remotepc.ui.ConnectScreen
import com.agilecapsule.remotepc.ui.NetworkDiagnosticsScreen
import com.agilecapsule.remotepc.ui.RemoteDesktopScreen
import com.agilecapsule.remotepc.ui.RemoteViewModel
import com.agilecapsule.remotepc.ui.SettingsScreen
import com.agilecapsule.remotepc.ui.theme.RemotePcDarkTheme
import com.agilecapsule.remotepc.ui.theme.RemotePcTheme
import java.io.File
import java.io.PrintWriter
import java.io.StringWriter

class MainActivity : ComponentActivity() {

    private val viewModel: RemoteViewModel by viewModels()
    private val gamepadTracker = GamepadInputTracker()
    private var gamepadSeq = 1
    private var externalMouseInterceptor: ((MotionEvent) -> Boolean)? = null
    private var capturedPointerInterceptor: ((MotionEvent) -> Boolean)? = null
    private var captureHostView: PointerCaptureFrameLayout? = null
    private var isImeKeyboardOpen: () -> Boolean = { false }
    private var rightClickBackHandler: ((Boolean) -> Boolean)? = null
    private var windowFocusCallback: ((Boolean) -> Unit)? = null
    private var pointerCaptureCallback: ((Boolean) -> Unit)? = null

    private fun isRemoteSessionActive(): Boolean =
        viewModel.uiState.value.isConnected || viewModel.remoteVideoTrack.value != null

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        windowFocusCallback?.invoke(hasFocus)
    }

    override fun onPointerCaptureChanged(hasCapture: Boolean) {
        super.onPointerCaptureChanged(hasCapture)
        pointerCaptureCallback?.invoke(hasCapture)
    }

    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        if (handleRemoteKeyEvent(event)) {
            return true
        }
        return super.dispatchKeyEvent(event)
    }

    private fun handleRemoteKeyEvent(event: KeyEvent): Boolean {
        if (!isRemoteSessionActive()) return false
        if (gamepadTracker.handleKeyEvent(event)) {
            gamepadSeq += 1
            viewModel.sendGamepadFrame(gamepadTracker.currentFrame(gamepadSeq))
            return true
        }
        if (ExternalMouseHandler.isRightClickBackKey(event) && rightClickBackHandler != null) {
            if (event.action == KeyEvent.ACTION_DOWN) {
                if (event.repeatCount == 0) {
                    rightClickBackHandler?.invoke(true)
                }
                return true
            } else if (event.action == KeyEvent.ACTION_UP) {
                rightClickBackHandler?.invoke(false)
                return true
            }
        }
        if (ExternalMouseHandler.isPhysicalKeyboardEvent(event)) {
            when (event.action) {
                KeyEvent.ACTION_DOWN, KeyEvent.ACTION_UP -> {
                    val mapped = ControlCodec.androidKeyToWindowsVk(event, includeModifierMask = false)
                    if (mapped != null) {
                        val (vk, ext, mask) = mapped
                        viewModel.sendBinaryKeyState(
                            vkCode = vk,
                            isDown = event.action == KeyEvent.ACTION_DOWN,
                            isExtended = ext,
                            modifiersMask = mask
                        )
                        return true
                    }
                }
                KeyEvent.ACTION_MULTIPLE -> {
                    val chars = event.characters
                    if (!chars.isNullOrEmpty()) {
                        viewModel.sendTextString(chars, 0)
                        return true
                    }
                }
            }
        }
        return false
    }

    override fun dispatchGenericMotionEvent(event: MotionEvent): Boolean {
        if (isRemoteSessionActive()) {
            window?.decorView?.requestUnbufferedDispatch(event)
            if (gamepadTracker.handleGenericMotion(event)) {
                gamepadSeq += 1
                viewModel.sendGamepadFrame(gamepadTracker.currentFrame(gamepadSeq))
                return true
            }
            if (ExternalMouseHandler.isExternalMouseMotion(event) &&
                externalMouseInterceptor?.invoke(event) == true
            ) {
                return true
            }
        }
        return super.dispatchGenericMotionEvent(event)
    }

    override fun dispatchTouchEvent(ev: MotionEvent): Boolean {
        if (isRemoteSessionActive()) {
            if (ev.actionMasked == MotionEvent.ACTION_DOWN) {
                window?.decorView?.requestUnbufferedDispatch(ev)
            }
            if (ExternalMouseHandler.isExternalMouseMotion(ev) &&
                externalMouseInterceptor?.invoke(ev) == true
            ) {
                return true
            }
        }
        return super.dispatchTouchEvent(ev)
    }

    /**
     * 调试 / 自动化入口：`am start -n <pkg>/.MainActivity --es server_ip 2408:...`
     * 会把地址写进"服务器地址覆盖"，之后任何连接都会把信令主机替换成它。
     * 手机上手动敲 IPv6 会被输入法吞掉字母，这条通道保证跨网场景可复现、可脚本化。
     */
    private fun applyLaunchOverrides(intent: Intent?) {
        val i = intent ?: return
        val ip = i.getStringExtra("server_ip")?.trim().orEmpty()
        if (ip.isEmpty()) return
        getSharedPreferences("remotepc_ip_override", Context.MODE_PRIVATE)
            .edit().putString("server_ip", ip).apply()
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        applyLaunchOverrides(intent)
    }

    override fun onResume() {
        super.onResume()
        com.agilecapsule.remotepc.host.HostStandbyManager.setForeground(true)
        com.agilecapsule.remotepc.host.HostStandbyManager.ensureStarted(applicationContext)
        // 用户从系统设置打开/关闭无障碍后回到 App：同步一次能力声明。
        com.agilecapsule.remotepc.host.NectarRuntime.refreshCapabilities(this)
    }

    override fun onPause() {
        com.agilecapsule.remotepc.host.HostStandbyManager.setForeground(false)
        super.onPause()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        installCrashRecorder()
        // 打开 App 即启动轻量级局域网自动待命（无需提前弹录屏权限、无需挑选电脑），
        // 电脑或其他手机可直接发现本机并在发起连接时按需弹出一次系统授权。
        com.agilecapsule.remotepc.host.HostStandbyManager.ensureStarted(applicationContext)
        // 启动时自检 NectarLink core（Rust 动态库）是否可用，失败会写进日志便于排查。
        com.agilecapsule.remotepc.host.NectarCore.selfCheck()
        // 调试/自动化入口：`am start ... --ez nectar_auto true` 直接启动 NectarLink 节点并生成配对码。
        if (intent?.getBooleanExtra("nectar_auto", false) == true) {
            com.agilecapsule.remotepc.host.NectarHostService.start(this)
            com.agilecapsule.remotepc.host.NectarRuntime.debugStartAndPair()
        }
        enableEdgeToEdge()
        WindowCompat.getInsetsController(window, window.decorView).apply {
            isAppearanceLightStatusBars = true
            isAppearanceLightNavigationBars = true
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        super.onCreate(savedInstanceState)
        applyLaunchOverrides(intent)
        val composeView = ComposeView(this).apply {
            setViewCompositionStrategy(ViewCompositionStrategy.DisposeOnViewTreeLifecycleDestroyed)
        }
        val captureContainer = PointerCaptureFrameLayout(
            context = this,
            onCapturedPointer = { ev -> capturedPointerInterceptor?.invoke(ev) == true },
            onPreImeKey = { ev ->
                !isImeKeyboardOpen() &&
                    ExternalMouseHandler.isPhysicalKeyboardEvent(ev) &&
                    handleRemoteKeyEvent(ev)
            }
        )
        captureContainer.addView(
            composeView,
            FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        )
        captureHostView = captureContainer
        setContentView(captureContainer)
        composeView.setContent {
            RemotePcTheme {
                val uiState by viewModel.uiState.collectAsState()
                val videoTrack by viewModel.remoteVideoTrack.collectAsState()
                val wgStatus by viewModel.wgStatus.collectAsState()
            val udpVideoActive by viewModel.udpVideoActive.collectAsState()
            val udpVideoPending by viewModel.udpVideoPending.collectAsState()
            val udpVideoSize by viewModel.udpVideoSize.collectAsState()
                var showSettings by remember { mutableStateOf(false) }
                var showDiagnostics by remember { mutableStateOf(false) }
                // 设置/诊断页拦截系统返回（含左右边缘的返回手势），避免直接退出整个应用。
                BackHandler(enabled = showSettings || showDiagnostics) {
                    when {
                        showSettings -> showSettings = false
                        showDiagnostics -> showDiagnostics = false
                    }
                }
                fun diagnosticsUrlNow(): String =
                    uiState.savedDevices.firstOrNull()?.wsUrl?.takeIf { it.isNotBlank() }
                        ?: getSharedPreferences("remotepc_ip_override", Context.MODE_PRIVATE)
                            .getString("last_ws_url", "").orEmpty()

                when {
                    uiState.isConnected || videoTrack != null -> {
                        RemotePcDarkTheme {
                        RemoteDesktopScreen(
                            uiState = uiState,
                            videoTrack = videoTrack,
                            eglBase = viewModel.eglBase,
                            gestureMapper = viewModel.gestureMapper,
                            onSingleTap = viewModel::onSingleTapLeftClick,
                            onLongPressRightClick = viewModel::onLongPressRightClick,
                            onSingleFingerMove = viewModel::onSingleFingerMove,
                            onRemotePhoneTouch = viewModel::onRemotePhoneTouch,
                            onSendAndroidAction = viewModel::sendAndroidAction,
                            onToggleRemoteAudioMute = viewModel::toggleRemoteAudioMute,
                            onToggleRemotePhoneSpeakerMute = viewModel::toggleRemotePhoneSpeakerMute,
                            onTrackpadMove = viewModel::onTrackpadMove,
                            onTrackpadTapClick = viewModel::onTrackpadTapLeftClick,
                            onTrackpadMiddleClick = viewModel::onTrackpadMiddleClick,
                            onTrackpadMiddleButtonState = viewModel::onTrackpadMiddleButtonState,
                            onTrackpadTwoFingerRightClick = viewModel::onTrackpadTwoFingerRightClick,
                            onTrackpadDragState = viewModel::onTrackpadLeftButtonState,
                            onToggleTrackpadMode = viewModel::toggleTrackpadMode,
                            onToggleGameMouseMode = viewModel::toggleGameMouseMode,
                            onGameMouseDelta = viewModel::onGameMouseDelta,
                            onGameMouseClick = viewModel::onGameMouseClick,
                            onGameMouseButtonState = viewModel::onGameMouseButtonState,
                            onExternalDesktopMouseMove = viewModel::onExternalDesktopMouseMove,
                            onExternalDesktopMouseButtonState = viewModel::onExternalDesktopMouseButtonState,
                            onToggleVirtualGamepad = viewModel::toggleVirtualGamepad,
                            onToggleDetailedStatsHud = viewModel::toggleDetailedStatsHud,
                            onSendGamepadFrame = viewModel::sendGamepadFrame,
                            onRegisterExternalMouseInterceptor = { interceptor, imeOpenProvider ->
                                externalMouseInterceptor = interceptor
                                isImeKeyboardOpen = imeOpenProvider
                            },
                            onRegisterExternalWindowCallbacks = { rightBack, focusCb, captureCb ->
                                rightClickBackHandler = rightBack
                                windowFocusCallback = focusCb
                                pointerCaptureCallback = captureCb
                            },
                            onConfigurePointerCaptureHost = { enabled, capturedHandler ->
                                capturedPointerInterceptor = capturedHandler
                                val host = captureHostView
                                val decor = window?.decorView
                                val content = findViewById<View>(android.R.id.content)
                                if (enabled && capturedHandler != null) {
                                    val listener = View.OnCapturedPointerListener { _, ev ->
                                        capturedPointerInterceptor?.invoke(ev) == true
                                    }
                                    decor?.setOnCapturedPointerListener(listener)
                                    content?.setOnCapturedPointerListener(listener)
                                    host?.setOnCapturedPointerListener(listener)
                                    host?.setCaptureFocusLock(true)
                                    if (host != null && host.hasWindowFocus()) {
                                        host.requestFocus()
                                        if (!host.hasPointerCapture()) {
                                            host.requestPointerCapture()
                                        }
                                    }
                                } else {
                                    decor?.setOnCapturedPointerListener(null)
                                    content?.setOnCapturedPointerListener(null)
                                    host?.setOnCapturedPointerListener(null)
                                    host?.setCaptureFocusLock(false)
                                    if (host?.hasPointerCapture() == true) {
                                        host.releasePointerCapture()
                                    }
                                    if (decor?.hasPointerCapture() == true) {
                                        decor.releasePointerCapture()
                                    }
                                }
                            },
                            onTwoFingerWheel = viewModel::onTwoFingerWheel,
                            onWheelStep = viewModel::onWheelStep,
                            onHWheelStep = viewModel::onHWheelStep,
                            onZoomPan = viewModel::updateZoomPan,
                            onToggleKeyboardPanel = viewModel::toggleVirtualKeyboardPanel,
                            onSendBinaryKeyTap = viewModel::sendBinaryKeyTap,
                            onSendBinaryKeyState = viewModel::sendBinaryKeyState,
                            onSendTextString = viewModel::sendTextString,
                            onSendShortcut = viewModel::sendShortcut,
                            onPowerAction = viewModel::sendPowerAction,
                            onStreamQualityChange = viewModel::updateStreamQuality,
                            onPushClipboardNow = viewModel::pushClipboardNow,
                            onSwitchMonitor = viewModel::switchMonitor,
                            onCreateVirtualDisplay = viewModel::createVirtualDisplay,
                            onRemoveVirtualDisplay = viewModel::removeVirtualDisplay,
                            onRequestFirstFrame = { viewModel.requestKeyframeNow("SURFACE_READY") },
                            udpVideoActive = udpVideoActive || udpVideoPending,
                            udpVideoSize = udpVideoSize,
                            onUdpSurfaceChanged = viewModel::attachUdpSurface,
                            onDisconnect = viewModel::disconnect
                        )
                        }
                    }
                    showDiagnostics -> {
                        NetworkDiagnosticsScreen(
                            signalingUrl = diagnosticsUrlNow(),
                            onBack = { showDiagnostics = false }
                        )
                    }
                    showSettings -> {
                        SettingsScreen(
                            initial = uiState.settings,
                            tailscaleStatus = uiState.tailscaleStatus,
                            onTailscaleLogin = {
                                viewModel.startTailscaleLogin { url ->
                                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                                }
                            },
                            onTailscaleLogout = viewModel::logoutTailscale,
                            wgStatus = wgStatus,
                            onPrepareWgPermission = viewModel::prepareWgPermission,
                            onStartWg = viewModel::startWgTunnel,
                            onStopWg = viewModel::stopWgTunnel,
                            onImportWg = { viewModel.importWgConfig(it) },
                            onClearWgImport = viewModel::clearWgImportedConfig,
                            onOpenDiagnostics = { showDiagnostics = true },
                            onSave = viewModel::saveSettings,
                            onBack = { showSettings = false }
                        )
                    }
                    else -> {
                        ConnectScreen(
                            uiState = uiState,
                            onQueryDevicesClick = { viewModel.queryDevices(it) },
                            onConnectClick = viewModel::connect,
                            onSelectLinkMode = viewModel::setPreferredLinkCategory,
                            onDeleteSavedDevice = viewModel::deleteSavedDevice,
                            onToggleCachePassword = viewModel::setCachePasswordEnabled,
                            onTailscaleLogin = {
                                viewModel.startTailscaleLogin { url ->
                                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
                                }
                            },
                            onTailscaleLogout = viewModel::logoutTailscale,
                            onTailscaleRefresh = viewModel::refreshTailscale,
                            onDiscoverLan = { viewModel.discoverLan() },
                            wgStatus = wgStatus,
                            onPrepareWgPermission = viewModel::prepareWgPermission,
                            onStartWg = viewModel::startWgTunnel,
                            onStopWg = viewModel::stopWgTunnel,
                            onOpenSettings = { showSettings = true }
                        )
                    }
                }
            }
        }
    }

    private fun installCrashRecorder() {
        val prev = Thread.getDefaultUncaughtExceptionHandler()
        Thread.setDefaultUncaughtExceptionHandler { thread, throwable ->
            try {
                val sw = StringWriter()
                throwable.printStackTrace(PrintWriter(sw))
                val fullTrace = sw.toString()
                val snippet = fullTrace.lineSequence().take(8).joinToString("\n")
                getSharedPreferences("remotepc_crash", Context.MODE_PRIVATE)
                    .edit()
                    .putString("last_crash", "上次闪退 (${thread.name}):\n$snippet")
                    .commit()
                runCatching {
                    val crashDir = File(filesDir, "crashes")
                    crashDir.mkdirs()
                    File(crashDir, "latest.txt").writeText(
                        "thread=${thread.name}\n${fullTrace}",
                        Charsets.UTF_8
                    )
                }
            } catch (_: Throwable) {
            }
            prev?.uncaughtException(thread, throwable)
        }
    }

    private class PointerCaptureFrameLayout(
        context: Context,
        private val onCapturedPointer: (MotionEvent) -> Boolean,
        private val onPreImeKey: (KeyEvent) -> Boolean
    ) : FrameLayout(context) {
        init {
            isFocusable = true
            isFocusableInTouchMode = true
            descendantFocusability = ViewGroup.FOCUS_AFTER_DESCENDANTS
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                requestUnbufferedDispatch(
                    InputDevice.SOURCE_CLASS_BUTTON or
                        InputDevice.SOURCE_CLASS_JOYSTICK or
                        InputDevice.SOURCE_CLASS_POINTER or
                        InputDevice.SOURCE_CLASS_POSITION or
                        InputDevice.SOURCE_CLASS_TRACKBALL
                )
            }
        }

        fun setCaptureFocusLock(enabled: Boolean) {
            descendantFocusability = if (enabled) {
                ViewGroup.FOCUS_BLOCK_DESCENDANTS
            } else {
                ViewGroup.FOCUS_AFTER_DESCENDANTS
            }
            if (enabled) {
                findFocus()?.takeIf { it !== this }?.clearFocus()
                requestFocus()
            }
        }

        override fun dispatchKeyEventPreIme(event: KeyEvent): Boolean {
            if (onPreImeKey(event)) {
                return true
            }
            return super.dispatchKeyEventPreIme(event)
        }

        override fun dispatchCapturedPointerEvent(event: MotionEvent): Boolean {
            requestUnbufferedDispatch(event)
            if (onCapturedPointer(event)) {
                return true
            }
            return super.dispatchCapturedPointerEvent(event)
        }
    }
}
