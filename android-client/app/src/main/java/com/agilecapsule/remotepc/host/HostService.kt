package com.agilecapsule.remotepc.host

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.content.res.Configuration
import android.hardware.display.DisplayManager
import android.net.wifi.WifiManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.os.SystemClock
import android.util.DisplayMetrics
import android.util.Log
import android.view.Display
import android.view.Surface
import android.view.WindowManager
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import com.agilecapsule.remotepc.MainActivity
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.net.Inet4Address
import java.net.NetworkInterface

/**
 * 安卓被控端前台服务。
 *
 * 生命周期：Activity 拿到 MediaProjection 的 resultData 后 startForegroundService →
 * 本服务先 startForeground（Android 14 要求，且在 getMediaProjection 之前）→ 建立信令与 WebRTC。
 *
 * 录屏权限的 resultData 会一直保留到收到 offer 时才交给 ScreenCapturerAndroid；
 * 后者内部调用 MediaProjectionManager.getMediaProjection 并注册 MediaProjection.Callback
 * （此时本服务已处于 mediaProjection 类型的前台态），符合 Android 14 的时序要求。
 */
class HostService :
    Service(),
    HostSignalingClient.Listener,
    HostLocalSignalingServer.Listener,
    HostWebRtcEngine.Listener {

    private val tag = "HostService"

    @Volatile
    private var signaling: HostSignalingClient? = null
    private var engine: HostWebRtcEngine? = null
    private var injector: InputInjector? = null
    private var projectionIntent: Intent? = null
    private var wsUrl: String = ""
    private var captureWidth = 1080
    private var captureHeight = 2400
    private var lastRotation = -1
    private var naturalPortrait: Boolean? = null
    private var displayManager: DisplayManager? = null
    private var orientationWatchJob: Job? = null
    private val mainHandler = Handler(Looper.getMainLooper())

    private val displayListener = object : DisplayManager.DisplayListener {
        override fun onDisplayAdded(displayId: Int) {}
        override fun onDisplayRemoved(displayId: Int) {}
        override fun onDisplayChanged(displayId: Int) {
            if (displayId == Display.DEFAULT_DISPLAY) {
                refreshDisplayOrientation("DisplayListener")
            }
        }
    }

    private var wakeLock: PowerManager.WakeLock? = null
    private var wifiLock: WifiManager.WifiLock? = null

    private var currentClientName: String = ""
    private var started = false

    /** 发现电脑 / 重连的守护协程。 */
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
    private var supervisorJob: Job? = null

    private var identity: HostIdentity? = null
    private var profile: HostDeviceProfile? = null
    @Volatile
    private var localWsPort: Int = 0
    @Volatile
    private var localWsUrl: String = ""

    /** 已注册到信令服务（电脑端可见）。 */
    @Volatile
    private var registered = false

    @Volatile
    private var destroying = false

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            Log.i(tag, "收到停止指令")
            stopSelf()
            return START_NOT_STICKY
        }
        if (intent?.action != ACTION_START || started) {
            return START_NOT_STICKY
        }
        started = true

        val data = IntentCompat.getParcelableExtra(intent, EXTRA_RESULT_DATA, Intent::class.java)
        if (data == null) {
            Log.e(tag, "缺少 MediaProjection resultData")
            stopSelf()
            return START_NOT_STICKY
        }
        projectionIntent = data
        wsUrl = intent.getStringExtra(EXTRA_WS_URL).orEmpty()

        // Android 14：必须先进入 mediaProjection 类型前台服务，之后才能 getMediaProjection。
        startAsForeground()
        acquireLocks()
        HostRuntime.update(HostStatus(running = true, phase = HostPhase.STARTING, detail = "正在启动…"))

        try {
            val identity = HostIdentity.load(applicationContext)
            this.identity = identity
            val geom = resolveScreenGeometry()
            captureWidth = geom.capW
            captureHeight = geom.capH
            lastRotation = geom.rotation

            injector = InputInjector(applicationContext, geom.realW, geom.realH)
            engine = HostWebRtcEngine(applicationContext, injector!!, this).also {
                it.setCaptureSize(geom.capW, geom.capH)
                it.initialize()
            }

            // 注册屏幕旋转监听 + 轻量轮询兜底：手机横屏（如全屏看视频/打游戏）时实时切换采集分辨率并同步给电脑
            startOrientationMonitor()

            val lanIps = collectLanIps()
            profile = HostDeviceProfile(
                resolution = "${geom.capW}x${geom.capH}",
                scaleFactor = geom.density,
                lanIps = lanIps
            )

            // 复用 HostStandbyManager 常驻本地直连信令（8445）与 UDP 48899 发现应答，
            // 避免端口冲突，并在挂载后立刻接管按需授权期间暂存的来电会话（Offer + ICE）。
            val boundPort = HostStandbyManager.ensureStarted(applicationContext)
            localWsPort = boundPort
            localWsUrl = HostStandbyManager.localWsUrl()

            if (boundPort > 0) {
                HostRuntime.update(
                    HostStatus(
                        running = true,
                        phase = HostPhase.WAITING,
                        detail = "已就绪 · 供所有局域网电脑/手机免弹窗直连（短码 ${identity.pairCode}）",
                        localWsUrl = localWsUrl
                    )
                )
                updateNotification("已就绪（免弹窗连接）· 短码 ${identity.pairCode}")
            }

            HostStandbyManager.attachService(this)

            // 仅当用户显式指定了外部/公网信令地址时才连接外部信令；同局域网电脑与手机一律直连本机 8445，无需挑选电脑。
            val explicitExternal = wsUrl.trim().takeIf { it.isNotBlank() && !HostLan.isPlaceholder(it) }
            if (explicitExternal != null) {
                supervisorJob = scope.launch { superviseSignaling(explicitExternal) }
            }
        } catch (t: Throwable) {
            Log.e(tag, "启动被控端失败", t)
            HostRuntime.update {
                it.copy(phase = HostPhase.ERROR, detail = t.message ?: t.javaClass.simpleName)
            }
            stopSelf()
        }
        return START_NOT_STICKY
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        refreshDisplayOrientation("onConfigurationChanged")
    }

    override fun onDestroy() {
        Log.i(tag, "被控端服务销毁")
        destroying = true
        stopOrientationMonitor()
        runCatching { injector?.restorePhoneVolumeIfMuted() }
        runCatching { supervisorJob?.cancel() }
        supervisorJob = null
        runCatching { scope.cancel() }
        HostStandbyManager.detachService(this)
        runCatching { signaling?.stop() }
        signaling = null
        localWsPort = 0
        localWsUrl = ""
        runCatching { engine?.release() }
        engine = null
        injector = null
        releaseLocks()
        HostRuntime.update(
            HostStatus(
                running = false,
                phase = HostPhase.STOPPED,
                detail = "已停止"
            )
        )
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    // ------------------------------------------------------------------
    // 自动发现电脑 / 注册与重连
    // ------------------------------------------------------------------

    /**
     * 守护协程：保证服务运行期间始终注册在某一台电脑上。
     *
     * 1. 地址为空 / 占位符 / 不在本机局域网 → LanDiscovery 搜索同一 Wi-Fi 的电脑；
     * 2. 搜索不到 → 回退到调用方给的已保存地址；
     * 3. 注册成功后掉线超过宽限期 → 重新发现并重连，期间 UI 显示「重新寻找电脑中…」。
     */
    private suspend fun superviseSignaling(requestedUrl: String) {
        // 用户明确选过电脑（附近电脑/扫码/手动）后，以这个地址为优先；掉线也只重连它，
        // 避免局域网里有多台 BlinkDesk 电脑时被"重新发现"抢到另一台。
        var target = requestedUrl.trim().takeIf { it.isNotBlank() && !HostLan.isPlaceholder(it) }
            ?: savedSignalingUrl().ifBlank { null }
        var directFailures = 0
        while (!destroying && currentCoroutineContext().isActive) {
            if (target == null) {
                if (localWsPort == 0) {
                    HostRuntime.update {
                        it.copy(
                            running = true,
                            phase = HostPhase.STARTING,
                            detail = "正在搜索同一 Wi-Fi 下的电脑…"
                        )
                    }
                }
                val discovered = HostLan.discoverComputers(DISCOVERY_TIMEOUT_MS)
                    .firstOrNull()?.wsUrl.orEmpty()
                if (discovered.isBlank()) {
                    if (localWsPort == 0) {
                        HostRuntime.update {
                            it.copy(phase = HostPhase.STARTING, detail = "未找到同一 Wi-Fi 下的电脑，正在重新寻找…")
                        }
                    }
                    delay(RETRY_DELAY_MS)
                    continue
                }
                target = discovered
                directFailures = 0
            }
            connectAndHold(target!!)
            // 掉线后先原地重连同一台电脑，连续失败多次才放弃并重新发现。
            directFailures++
            if (directFailures >= RECONNECT_DIRECT_TRIES) {
                target = null
                directFailures = 0
            } else if (!destroying) {
                HostRuntime.update {
                    it.copy(phase = HostPhase.STARTING, detail = "与电脑的连接已断开，正在重连…")
                }
                delay(RECONNECT_RETRY_DELAY_MS)
            }
        }
    }

    /** 连接指定信令地址并等待注册；掉线超过宽限期后返回，由外层重新发现。 */
    private suspend fun connectAndHold(url: String) {
        val identity = identity ?: return
        val profile = profile ?: return
        registered = false
        wsUrl = url
        runCatching { signaling?.stop() }
        signaling = HostSignalingClient(url, identity, profile, this).also { it.start() }

        val deadline = SystemClock.elapsedRealtime() + REGISTER_TIMEOUT_MS
        while (!registered && !destroying && SystemClock.elapsedRealtime() < deadline) {
            delay(200)
        }
        if (!registered) return

        // 记录本次成功注册的电脑地址，后续掉线优先重连它。
        getSharedPreferences("remotepc_ip_override", Context.MODE_PRIVATE)
            .edit().putString("host_ws_url", url).apply()

        while (registered && !destroying) delay(500)
        if (destroying) return

        // 宽限期内由 HostSignalingClient 自行重连，避免 Wi-Fi 抖动时反复重新发现。
        HostRuntime.update {
            it.copy(phase = HostPhase.STARTING, detail = "与电脑的连接已断开，正在重连…")
        }
        val graceDeadline = SystemClock.elapsedRealtime() + RECONNECT_GRACE_MS
        while (!registered && !destroying && SystemClock.elapsedRealtime() < graceDeadline) {
            delay(300)
        }
        if (!registered && !destroying) {
            HostRuntime.update { it.copy(phase = HostPhase.STARTING, detail = "重新寻找电脑中…") }
        }
    }

    /** 已保存的信令地址（被控卡片保存优先，其次沿用 App 的 last_ws_url）。 */
    private fun savedSignalingUrl(): String {
        val prefs = getSharedPreferences("remotepc_ip_override", Context.MODE_PRIVATE)
        return prefs.getString("host_ws_url", "").orEmpty().trim()
            .ifBlank { prefs.getString("last_ws_url", "").orEmpty().trim() }
    }

    // ------------------------------------------------------------------
    // 前台通知
    // ------------------------------------------------------------------

    private fun startAsForeground() {
        createNotificationChannel()
        val notification = buildNotification("等待连接")
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun updateNotification(text: String) {
        runCatching {
            val manager = getSystemService(NotificationManager::class.java) ?: return
            manager.notify(NOTIFICATION_ID, buildNotification(text))
        }.onFailure { Log.w(tag, "更新通知失败: ${it.message}") }
    }

    private fun buildNotification(text: String): Notification {
        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val stopIntent = PendingIntent.getService(
            this,
            1,
            Intent(this, HostService::class.java).setAction(ACTION_STOP),
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(android.R.drawable.presence_video_online)
            .setContentTitle("BlinkDesk 手机被控")
            .setContentText(text)
            .setOngoing(true)
            .setOnlyAlertOnce(true)
            .setContentIntent(openIntent)
            .addAction(0, "停止被控", stopIntent)
            .build()
    }

    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val manager = getSystemService(NotificationManager::class.java) ?: return
        val channel = NotificationChannel(
            CHANNEL_ID,
            "手机被控",
            NotificationManager.IMPORTANCE_LOW
        ).apply {
            description = "免 ADB 的手机被控前台服务"
            setShowBadge(false)
        }
        manager.createNotificationChannel(channel)
    }

    // ------------------------------------------------------------------
    // 电源 / WiFi 锁
    // ------------------------------------------------------------------

    @Suppress("DEPRECATION")
    private fun acquireLocks() {
        runCatching {
            val power = getSystemService(PowerManager::class.java)
            wakeLock = power.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "BlinkDesk:HostCpu").apply {
                setReferenceCounted(false)
                acquire()
            }
        }
        runCatching {
            val wifi = applicationContext.getSystemService(WifiManager::class.java) ?: return@runCatching
            val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                WifiManager.WIFI_MODE_FULL_LOW_LATENCY
            } else {
                WifiManager.WIFI_MODE_FULL_HIGH_PERF
            }
            wifiLock = wifi.createWifiLock(mode, "BlinkDesk:HostWifi").apply {
                setReferenceCounted(false)
                acquire()
            }
        }
    }

    private fun releaseLocks() {
        runCatching {
            if (wakeLock?.isHeld == true) wakeLock?.release()
        }
        wakeLock = null
        runCatching {
            if (wifiLock?.isHeld == true) wifiLock?.release()
        }
        wifiLock = null
    }

    // ------------------------------------------------------------------
    // 屏幕参数与横竖屏实时检测
    // ------------------------------------------------------------------

    private data class ScreenGeometry(
        val realW: Int,
        val realH: Int,
        val capW: Int,
        val capH: Int,
        val density: Float,
        val rotation: Int
    )

    private fun startOrientationMonitor() {
        runCatching {
            val dm = getSystemService(DisplayManager::class.java)
            displayManager = dm
            dm?.registerDisplayListener(displayListener, mainHandler)
        }.onFailure { Log.w(tag, "注册 DisplayListener 失败: ${it.message}") }

        orientationWatchJob?.cancel()
        orientationWatchJob = scope.launch {
            while (!destroying && currentCoroutineContext().isActive) {
                delay(500)
                if (engine?.isCapturing() == true) {
                    val rot = currentDisplayRotation()
                    if (rot != lastRotation) {
                        mainHandler.post { refreshDisplayOrientation("poll") }
                    }
                }
            }
        }
    }

    private fun stopOrientationMonitor() {
        runCatching { orientationWatchJob?.cancel() }
        orientationWatchJob = null
        runCatching { displayManager?.unregisterDisplayListener(displayListener) }
        displayManager = null
    }

    private fun currentDisplayRotation(): Int {
        val dm = displayManager ?: getSystemService(DisplayManager::class.java)
        val display = dm?.getDisplay(Display.DEFAULT_DISPLAY)
        if (display != null) return display.rotation
        @Suppress("DEPRECATION")
        val wm = getSystemService(Context.WINDOW_SERVICE) as? WindowManager
        @Suppress("DEPRECATION")
        return wm?.defaultDisplay?.rotation ?: Surface.ROTATION_0
    }

    private fun refreshDisplayOrientation(source: String) {
        if (destroying) return
        val geom = resolveScreenGeometry()
        val sizeChanged = (geom.capW != captureWidth || geom.capH != captureHeight)
        val rotChanged = (geom.rotation != lastRotation)
        if (!sizeChanged && !rotChanged) return
        lastRotation = geom.rotation
        captureWidth = geom.capW
        captureHeight = geom.capH
        Log.i(
            tag,
            "屏幕方向更新($source): rot=${geom.rotation} real=${geom.realW}x${geom.realH} cap=${geom.capW}x${geom.capH}"
        )
        injector?.updateScreenSize(geom.realW, geom.realH)
        engine?.updateCaptureSize(geom.capW, geom.capH)
    }

    private fun resolveScreenGeometry(): ScreenGeometry {
        val density = resources.displayMetrics.density
        var rawW: Int
        var rawH: Int
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
            val wm = getSystemService(WindowManager::class.java)
            val bounds = wm.maximumWindowMetrics.bounds
            rawW = bounds.width().coerceAtLeast(2)
            rawH = bounds.height().coerceAtLeast(2)
        } else {
            val metrics = DisplayMetrics()
            @Suppress("DEPRECATION")
            val wm = getSystemService(Context.WINDOW_SERVICE) as? WindowManager
            @Suppress("DEPRECATION")
            wm?.defaultDisplay?.getRealMetrics(metrics)
            rawW = metrics.widthPixels.coerceAtLeast(2)
            rawH = metrics.heightPixels.coerceAtLeast(2)
        }

        val rotation = currentDisplayRotation()
        val rotated90 = (rotation == Surface.ROTATION_90 || rotation == Surface.ROTATION_270)
        val isNatPortrait = naturalPortrait ?: run {
            val computed = if (!rotated90) rawH >= rawW else rawW >= rawH
            naturalPortrait = computed
            computed
        }
        val shortEdge = minOf(rawW, rawH)
        val longEdge = maxOf(rawW, rawH)
        val isLandscape = if (isNatPortrait) rotated90 else !rotated90
        val realW = if (isLandscape) longEdge else shortEdge
        val realH = if (isLandscape) shortEdge else longEdge

        var capW = align16(realW)
        var capH = align16(realH)
        val capLong = maxOf(capW, capH)
        if (capLong > CAPTURE_LONG_EDGE_PX) {
            val scale = CAPTURE_LONG_EDGE_PX.toFloat() / capLong
            capW = align16((capW * scale).toInt())
            capH = align16((capH * scale).toInt())
        }
        return ScreenGeometry(
            realW = realW,
            realH = realH,
            capW = capW,
            capH = capH,
            density = density,
            rotation = rotation
        )
    }

    /** 对齐到 16 像素宏块边界，彻底避免高通/联发科硬件 H.264 编码器因非 16 对齐 stride 导致的花屏或斜纹。 */
    private fun align16(value: Int): Int = ((value.coerceAtLeast(16)) / 16) * 16

    /** 上报给 PC 端的局域网 IPv4（wlan/eth 优先）。 */
    private fun collectLanIps(): List<String> = runCatching {
        NetworkInterface.getNetworkInterfaces().toList()
            .filter { it.isUp && !it.isLoopback }
            .sortedByDescending { it.name.startsWith("wlan") || it.name.startsWith("eth") }
            .flatMap { it.inetAddresses.toList() }
            .filterIsInstance<Inet4Address>()
            .filter { !it.isLoopbackAddress && (it.isSiteLocalAddress || it.isLinkLocalAddress) }
            .mapNotNull { it.hostAddress }
            .distinct()
            .take(4)
    }.getOrDefault(emptyList())

    // ------------------------------------------------------------------
    // HostSignalingClient.Listener
    // ------------------------------------------------------------------

    override fun onRegistered(deviceId: String) {
        registered = true
        HostRuntime.update {
            it.copy(
                running = true,
                phase = HostPhase.WAITING,
                detail = "已在电脑端上线 ${identityPairCode()}"
            )
        }
        updateNotification("等待连接 · 短码 ${identityPairCode()}")
    }

    override fun onAuthorized(
        sessionId: String,
        sessionToken: String,
        clientName: String,
        iceServers: List<HostIceServer>
    ) {
        currentClientName = clientName.ifBlank { "电脑端" }
        engine?.onAuthorized(sessionId, sessionToken, iceServers)
        HostRuntime.update {
            it.copy(
                running = true,
                phase = HostPhase.STARTING,
                clientName = currentClientName,
                detail = "客户端已鉴权，正在建立视频连接…"
            )
        }
        updateNotification("客户端已鉴权 · 正在连接")
    }

    override fun onOffer(sessionId: String, sessionToken: String, sdp: String) {
        val intent = projectionIntent
        val rtc = engine
        if (intent == null || rtc == null) {
            Log.e(tag, "收到 offer 但缺少录屏权限或引擎")
            return
        }
        // 连接前同步一次当前横竖屏状态，确保横屏中发起连接也能直接以横屏分辨率开播
        refreshDisplayOrientation("onOffer")
        rtc.handleOffer(sessionId, sessionToken, sdp, intent)
    }

    override fun onRemoteIceCandidate(
        sessionId: String,
        sdpMid: String,
        sdpMLineIndex: Int,
        candidate: String
    ) {
        engine?.addRemoteIceCandidate(sdpMid, sdpMLineIndex, candidate)
    }

    override fun onPeerSessionClosed(reason: String) {
        Log.i(tag, "会话关闭: $reason")
        // 只关连接，保留录屏授权，电脑端重连时可继续用同一个 MediaProjection。
        engine?.closePeerConnection()
        HostRuntime.update {
            it.copy(
                running = true,
                phase = HostPhase.WAITING,
                clientName = "",
                detail = "会话已结束，等待连接"
            )
        }
        updateNotification("等待连接 · 短码 ${identityPairCode()}")
    }

    override fun onSignalingError(message: String) {
        Log.w(tag, "信令错误: $message")
        registered = false
        // 掉线由守护协程负责重新发现，这里只在已上线状态下更新细节，避免刷屏式报错。
        HostRuntime.update {
            if (it.phase == HostPhase.CONNECTED || it.phase == HostPhase.WAITING) {
                it.copy(detail = message)
            } else {
                it
            }
        }
    }

    // ------------------------------------------------------------------
    // HostLocalSignalingServer.Listener（纯手机局域网直连，无需电脑）
    // ------------------------------------------------------------------

    override fun onLocalClientAuthorized(sessionId: String, sessionToken: String, clientName: String) {
        onAuthorized(sessionId, sessionToken, clientName.ifBlank { "手机端" }, emptyList())
    }

    override fun onLocalOffer(sessionId: String, sessionToken: String, sdp: String) {
        onOffer(sessionId, sessionToken, sdp)
    }

    override fun onLocalIceCandidate(sessionId: String, sdpMid: String, sdpMLineIndex: Int, candidate: String) {
        onRemoteIceCandidate(sessionId, sdpMid, sdpMLineIndex, candidate)
    }

    override fun onLocalSessionClosed(sessionId: String, reason: String) {
        onPeerSessionClosed(reason)
    }

    // ------------------------------------------------------------------
    // HostWebRtcEngine.Listener
    // ------------------------------------------------------------------

    override fun onAnswer(sessionId: String, sessionToken: String, sdp: String) {
        if (HostStandbyManager.isActiveSession(sessionId)) {
            HostStandbyManager.sendAnswer(sessionId, sessionToken, sdp)
        } else {
            signaling?.sendAnswer(sessionId, sessionToken, sdp)
        }
    }

    override fun onLocalIceCandidate(
        sessionId: String,
        sessionToken: String,
        sdpMid: String,
        sdpMLineIndex: Int,
        candidate: String
    ) {
        if (HostStandbyManager.isActiveSession(sessionId)) {
            HostStandbyManager.sendIceCandidate(sessionId, sessionToken, sdpMid, sdpMLineIndex, candidate)
        } else {
            signaling?.sendIceCandidate(sessionId, sessionToken, sdpMid, sdpMLineIndex, candidate)
        }
    }

    override fun onRtcConnected() {
        HostRuntime.update {
            it.copy(
                running = true,
                phase = HostPhase.CONNECTED,
                clientName = currentClientName,
                detail = "已连接"
            )
        }
        updateNotification("已连接（$currentClientName）")
    }

    override fun onRtcDisconnected(reason: String) {
        HostRuntime.update {
            it.copy(
                running = true,
                phase = HostPhase.WAITING,
                detail = "视频连接断开（$reason），等待重连"
            )
        }
        updateNotification("等待重连 · 短码 ${identityPairCode()}")
    }

    override fun onProjectionStopped() {
        if (destroying) return
        Log.i(tag, "系统已停止屏幕共享")
        HostRuntime.update {
            it.copy(running = false, phase = HostPhase.STOPPED, detail = "屏幕共享已停止")
        }
        stopSelf()
    }

    override fun onRtcError(message: String) {
        Log.e(tag, "RTC 错误: $message")
        HostRuntime.update {
            it.copy(phase = HostPhase.ERROR, detail = message)
        }
    }

    private fun identityPairCode(): String =
        runCatching { HostIdentity.load(applicationContext).pairCode }.getOrDefault("")

    companion object {
        const val ACTION_START = "com.agilecapsule.remotepc.host.action.START"
        const val ACTION_STOP = "com.agilecapsule.remotepc.host.action.STOP"
        const val EXTRA_RESULT_DATA = "media_projection_result_data"
        const val EXTRA_WS_URL = "signaling_ws_url"

        private const val CHANNEL_ID = "blinkdesk_host_channel"
        private const val NOTIFICATION_ID = 42001

        /** 局域网发现超时（毫秒）。 */
        private const val DISCOVERY_TIMEOUT_MS = 1500L

        /** 未找到电脑时的重试间隔。 */
        private const val RETRY_DELAY_MS = 4000L

        /** 单次连接等待注册成功的上限。 */
        private const val REGISTER_TIMEOUT_MS = 12000L

        /** 掉线后先让信令层自行重连的宽限期。 */
        private const val RECONNECT_GRACE_MS = 8000L

        /** 掉线后优先原地重连同一台电脑的次数，超过才重新发现。 */
        private const val RECONNECT_DIRECT_TRIES = 3

        /** 原地重连之间的间隔。 */
        private const val RECONNECT_RETRY_DELAY_MS = 1000L

        /**
         * 投屏采集长边上限（16 像素对齐）：启用硬件 MediaCodec 零拷贝 H.264 编码后，
         * 1280 长边（如 576×1280）可轻松稳定 60fps 且画面清晰锐利。
         */
        private const val CAPTURE_LONG_EDGE_PX = 1280

        /** Activity 拿到录屏授权结果后调用。 */
        fun start(context: Context, resultData: Intent, wsUrl: String) {
            val intent = Intent(context, HostService::class.java).apply {
                action = ACTION_START
                putExtra(EXTRA_RESULT_DATA, resultData)
                putExtra(EXTRA_WS_URL, wsUrl)
            }
            ContextCompat.startForegroundService(context, intent)
        }

        fun stop(context: Context) {
            val intent = Intent(context, HostService::class.java).setAction(ACTION_STOP)
            runCatching { context.startService(intent) }
        }
    }
}
