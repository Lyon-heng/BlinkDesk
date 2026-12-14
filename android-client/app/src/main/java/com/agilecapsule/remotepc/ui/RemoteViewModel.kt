package com.agilecapsule.remotepc.ui

import android.app.Application
import android.content.Intent
import android.os.Build
import android.provider.Settings
import android.util.Log
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import com.agilecapsule.remotepc.clipboard.ClipboardSyncManager
import com.agilecapsule.remotepc.contract.AccessRouteKind
import com.agilecapsule.remotepc.contract.AppSettings
import com.agilecapsule.remotepc.contract.AuthSessionContext
import com.agilecapsule.remotepc.contract.EndpointClassifier
import com.agilecapsule.remotepc.contract.IceLinkMode
import com.agilecapsule.remotepc.contract.LanHostDto
import com.agilecapsule.remotepc.contract.LinkCategory
import com.agilecapsule.remotepc.contract.MonitorInfo
import com.agilecapsule.remotepc.contract.RemoteSessionUiState
import com.agilecapsule.remotepc.contract.RtcEngine
import com.agilecapsule.remotepc.contract.RtcEngineListener
import com.agilecapsule.remotepc.contract.SavedDeviceRecord
import com.agilecapsule.remotepc.contract.SignalingClient
import com.agilecapsule.remotepc.contract.SignalingEventListener
import com.agilecapsule.remotepc.contract.ViewportRect
import com.agilecapsule.remotepc.input.GamepadInputTracker
import com.agilecapsule.remotepc.input.GestureMapper
import com.agilecapsule.remotepc.protocol.ControlCodec
import com.agilecapsule.remotepc.net.DohDns
import com.agilecapsule.remotepc.net.LanDiscovery
import com.agilecapsule.remotepc.net.UdpVideoChannel
import com.agilecapsule.remotepc.webrtc.MediaCodecSurfaceDecoder
import com.agilecapsule.remotepc.signaling.OkHttpSignalingClient
import com.agilecapsule.remotepc.storage.SecureDeviceVault
import com.agilecapsule.remotepc.tailscale.TailscaleBridgeManager
import com.agilecapsule.remotepc.webrtc.WebRtcEngineImpl
import com.agilecapsule.remotepc.wg.WgStatus
import com.agilecapsule.remotepc.wg.WgTunnelManager
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import org.webrtc.EglBase
import org.webrtc.VideoTrack
import java.util.UUID
import java.util.concurrent.atomic.AtomicLong

class RemoteViewModel(app: Application) : AndroidViewModel(app) {

    val eglBase: EglBase = EglBase.create()

    private val vault = SecureDeviceVault(app.applicationContext)
    private val signaling: SignalingClient = OkHttpSignalingClient()
    private val rtc: RtcEngine = WebRtcEngineImpl(app.applicationContext)
    private val tailscale = TailscaleBridgeManager(app.applicationContext)
    private val wgTunnel = WgTunnelManager(app.applicationContext)
    val gestureMapper = GestureMapper()

    private val _wgStatus = MutableStateFlow(WgStatus())
    val wgStatus: StateFlow<WgStatus> = _wgStatus.asStateFlow()

    private val controlSeq = AtomicLong(1)

    // ==== B1：局域网独立 UDP 视频通道 ====
    // 视频绕开 WebRTC 的 jitter buffer 自己走 UDP，接收端固定重组窗口，
    // 由 MediaCodec 直出 Surface。只在 probe 成功且 Surface 就绪后启用。
    private var udpVideo: UdpVideoChannel? = null
    private var udpDecoder: MediaCodecSurfaceDecoder? = null
    private var udpSurface: android.view.Surface? = null
    private var udpOfferAddr: String? = null
    /** 服务端给的候选地址（局域网 IPv4 + 公网 IPv6），按顺序探测。 */
    private var udpOfferCandidates: List<Pair<String, Int>> = emptyList()
    private var udpOfferPort: Int = 0
    private var udpOfferToken: String? = null
    private var udpDecodeMisses = 0
    private var udpFrameCount = 0
    private var udpFpsCount = 0
    private var udpFpsWindowAt = System.currentTimeMillis()
    private var udpLatSum = 0L
    private var udpLatMax = 0L
    private var udpLatCount = 0
    private var udpNetSum = 0L
    private var udpNetMax = 0L
    private var udpNetCount = 0
    private var decodeQueue: java.util.concurrent.LinkedBlockingQueue<VFrame>? = null
    private var decodeThread: Thread? = null

    private data class VFrame(val data: ByteArray, val key: Boolean, val pts: Long)
    private val _udpVideoActive = MutableStateFlow(false)
    val udpVideoActive: StateFlow<Boolean> = _udpVideoActive.asStateFlow()
    /** 解码器实际输出的宽高（H264 常见 1080 对齐成 1088），用来让 SurfaceView 按真实比例布局。 */
    private val _udpVideoSize = MutableStateFlow(0 to 0)
    val udpVideoSize: StateFlow<Pair<Int, Int>> = _udpVideoSize.asStateFlow()
    /** 已收到 offer、正在等 Surface 就绪。UI 用它先把直出 Surface 显示出来。 */
    private val _udpVideoPending = MutableStateFlow(false)
    val udpVideoPending: StateFlow<Boolean> = _udpVideoPending.asStateFlow()
    private val _udpVideoStatus = MutableStateFlow("")
    val udpVideoStatus: StateFlow<String> = _udpVideoStatus.asStateFlow()

    companion object {
        /** 产品默认信令端口，仅在没有任何历史线索时用于推导地址。 */
        const val DEFAULT_SIGNALING_PORT = 8443
        /** 同一个服务端上，TLS 与明文信令分居两个端口时的默认配对。 */
        const val DEFAULT_PLAIN_PORT = 8443
        const val DEFAULT_TLS_PORT = 8444
    }

    private val _uiState = MutableStateFlow(
        run {
            val prefs = app.getSharedPreferences("remotepc_crash", android.content.Context.MODE_PRIVATE)
            val crashBanner = prefs.getString("last_crash", null)
            if (crashBanner != null) {
                prefs.edit().remove("last_crash").apply()
            }
            RemoteSessionUiState(
                savedDevices = vault.loadSavedDevices(),
                settings = vault.loadSettings(),
                errorBanner = crashBanner
            )
        }
    )
    val uiState: StateFlow<RemoteSessionUiState> = _uiState.asStateFlow()

    private val _remoteVideoTrack = MutableStateFlow<VideoTrack?>(null)
    val remoteVideoTrack: StateFlow<VideoTrack?> = _remoteVideoTrack.asStateFlow()

    private var lastConnectParams: Triple<String, String, String>? = null
    private var manualDisconnect = false
    private var reconnectJob: Job? = null
    @Volatile
    private var lastLocalPointerInputMs: Long = 0L
    @Volatile
    private var lastKeyframeRequestAtMs: Long = 0L
    private var lanStreamUpgradedForSession = false

    /** 用户在连接页选择的连接方式；只决定候选线路的优先顺序，失败仍自动回退。 */
    var preferredLinkCategory: LinkCategory = LinkCategory.LAN
        private set

    fun setPreferredLinkCategory(category: LinkCategory) {
        preferredLinkCategory = category
    }

    /** 待尝试的备选线路；首条失败时依次顺延，避免用户自己判断该走内网还是公网。 */
    private data class RouteCandidate(
        val label: String,
        val wsUrl: String,
        val password: String,
        val kind: AccessRouteKind? = null,
        val allowRelay: Boolean = true,
        val forceRelay: Boolean = false
    )

    private val routeQueue = ArrayDeque<RouteCandidate>()
    private var currentRouteLabel: String = ""
    /** 当前尝试是否允许 TURN；直连失败后的自动重连会升级为允许中继。 */
    private var currentAllowRelay: Boolean = true
    /** 当前尝试是否强制中继；仅「公网连接」首条线路使用，失败回退后放开直连。 */
    private var currentForceRelay: Boolean = false
    /** 固定 IP 失效后是否已经改走域名解析重试过，避免死循环。 */
    private var pinFallbackTried: Boolean = false
    /** 协商超时看门狗：ICE 无候选时会一直停在「连接中」，需要主动兜底。 */
    private var connectWatchdog: Job? = null
    /** 首次建连被网络重置时的快速重试次数（运营商 DPI 会概率性重置 TLS 握手）。 */
    private var quickRetryCount: Int = 0


    private val clipboardSync = ClipboardSyncManager(app.applicationContext) { text, hash ->
        val json = ControlCodec.encodeClipboardSync(controlSeq.getAndIncrement(), text, hash)
        rtc.sendControlJson(json)
    }

    private val clientId: String by lazy {
        val androidId = Settings.Secure.getString(
            app.contentResolver,
            Settings.Secure.ANDROID_ID
        ) ?: "unknown"
        "android_$androidId"
    }

    init {
        if (_uiState.value.settings.tailscaleEnabled) {
            tailscale.ensureStarted()
        }
        viewModelScope.launch {
            tailscale.status.collect { ts ->
                _uiState.update { it.copy(tailscaleStatus = ts) }
            }
        }
        viewModelScope.launch {
            tailscale.peers.collect { peers ->
                _uiState.update { it.copy(tailscalePeers = peers) }
            }
        }
        viewModelScope.launch {
            wgTunnel.status.collect { wg -> _wgStatus.value = wg }
        }

        signaling.setListener(object : SignalingEventListener {
            override fun onSdpAnswerReceived(sessionId: String, sdp: String) {
                rtc.applyRemoteAnswer(sdp)
            }

            override fun onRemoteIceCandidate(
                sessionId: String,
                sdpMid: String,
                sdpMLineIndex: Int,
                candidate: String
            ) {
                rtc.addRemoteIceCandidate(sdpMid, sdpMLineIndex, candidate)
            }

            override fun onSessionClosed(reason: String) {
                val st = _uiState.value
                val hadActiveOrConnecting = st.isConnected || st.isConnecting || st.sessionId != null
                if (!hadActiveOrConnecting) {
                    return
                }
                if ((st.isConnected || st.sessionId != null) && !manualDisconnect && st.settings.autoReconnect && lastConnectParams != null) {
                    scheduleAutoReconnect("信令中断: $reason")
                } else {
                    disconnectInternal("会话已关闭: $reason")
                }
            }

            override fun onSignalingError(code: Int, message: String, fatal: Boolean) {
                val st = _uiState.value
                val hadEstablishedSession = st.isConnected || st.sessionId != null
                if (fatal && hadEstablishedSession && !manualDisconnect && st.settings.autoReconnect && lastConnectParams != null) {
                    scheduleAutoReconnect(message)
                } else if (st.isConnected || st.isConnecting || st.sessionId != null) {
                    _uiState.update { it.copy(errorBanner = "[$code] $message") }
                }
            }
        })

        rtc.initialize(eglBase.eglBaseContext, object : RtcEngineListener {
            override fun onLocalSdpOfferCreated(sdp: String) {
                val sid = _uiState.value.sessionId ?: return
                signaling.sendSdpOffer(sid, sdp)
            }

            override fun onLocalIceCandidateGenerated(
                sdpMid: String,
                sdpMLineIndex: Int,
                candidate: String
            ) {
                val sid = _uiState.value.sessionId ?: return
                signaling.sendIceCandidate(sid, sdpMid, sdpMLineIndex, candidate)
            }

            override fun onIceLinkModeChanged(mode: IceLinkMode) {
                android.util.Log.i("RemoteVM", "iceLinkMode=$mode")
                _uiState.update { it.copy(linkMode = mode) }
                val isLan = isTrueLan(mode)
                val st = _uiState.value.settings
                if (isLan && !lanStreamUpgradedForSession && _uiState.value.isConnected) {
                    val lanTarget = st.defaultBitrateKbps.coerceAtLeast(14000)
                    if (_uiState.value.targetBitrateKbps < lanTarget) {
                        lanStreamUpgradedForSession = true
                        _uiState.update { it.copy(targetBitrateKbps = lanTarget) }
                        rtc.sendControlJson(
                            ControlCodec.encodeStreamConfig(
                                seq = controlSeq.getAndIncrement(),
                                maxWidth = st.defaultMaxWidth,
                                maxHeight = st.defaultMaxHeight,
                                targetFps = st.defaultFps,
                                maxBitrateKbps = lanTarget
                            )
                        )
                    }
                }
            }

            override fun onRemoteVideoTrackReady(track: VideoTrack) {
                dbg("video-track-ready")
                connectWatchdog?.cancel()
                connectWatchdog = null
                _remoteVideoTrack.value = track
                _uiState.update {
                    it.copy(isConnecting = false, isConnected = true, reconnectAttempt = 0)
                }
            }

            override fun onDataChannelOpen() {
                dbg("dc-open")
                lanStreamUpgradedForSession = false
                clipboardSync.startListening()
                val cur = _uiState.value
                val st = cur.settings
                val routeKind = lastConnectParams?.first?.let { EndpointClassifier.classify(it) }
                val isLan = isTrueLan(cur.linkMode, routeKind)
                // 真局域网至少使用 14Mbps 保证 1080p/2K 文字与高速动态不糊；
                // 公网与 WireGuard 隧道初值给到 8Mbps，由主机拥塞控制结合 B1 丢包/FEC 反馈实时调节。
                val initBitrate = if (isLan) st.defaultBitrateKbps.coerceAtLeast(14000) else st.defaultBitrateKbps.coerceAtMost(8000)
                dbg("dc-open initBitrate=$initBitrate isLan=$isLan wgUp=${_wgStatus.value.isUp} onWifi=${isOnWifi()} mode=${cur.linkMode}")
                lanStreamUpgradedForSession = isLan
                _uiState.update {
                    it.copy(
                        targetFps = st.defaultFps,
                        targetBitrateKbps = initBitrate
                    )
                }
                rtc.sendControlJson(
                    ControlCodec.encodeStreamConfig(
                        seq = controlSeq.getAndIncrement(),
                        maxWidth = st.defaultMaxWidth,
                        maxHeight = st.defaultMaxHeight,
                        targetFps = st.defaultFps,
                        maxBitrateKbps = initBitrate
                    )
                )
                rtc.sendControlJson(
                    ControlCodec.encodeRequestKeyframe(controlSeq.getAndIncrement(), "FIRST_FRAME")
                )
                // B1：局域网与公网都尝试独立 UDP 视频通道。
                // 公网能不能通取决于服务端候选里的 IPv6 直连是否可达；
                // 不可达时客户端在 4 秒回退窗口内退回 WebRTC，不影响可用性。
                runCatching {
                    rtc.sendControlJson(
                        """{"op":"udp_video_probe","seq":${controlSeq.getAndIncrement()},"data":{}}"""
                    )
                }
            }

            override fun onDataChannelClosed() {
                clipboardSync.stopListening()
            }

            override fun onControlJsonMessage(json: String) {
                dbg("dc-json len=${json.length} head=${json.take(60)}")
                handleControlMessage(json)
            }

            override fun onHostCursorState(frame: ControlCodec.CursorStateFrame) {
                val now = System.currentTimeMillis()
                val allowPosSync = now - lastLocalPointerInputMs >= 120L
                if (allowPosSync) {
                    gestureMapper.syncCursorFromHost(frame.normX, frame.normY)
                }
                _uiState.update { st ->
                    st.copy(
                        hostCursorVisible = frame.visible,
                        hostCursorKind = frame.kind,
                        hostCursorNormX = if (allowPosSync) frame.normX else st.hostCursorNormX,
                        hostCursorNormY = if (allowPosSync) frame.normY else st.hostCursorNormY,
                        hostCursorVersion = st.hostCursorVersion + 1
                    )
                }
            }

            override fun onStatsUpdated(
                rttMs: Int,
                decodeFps: Float,
                bitrateKbps: Int,
                lossPct: Float,
                activeCodec: String?,
                jbDelayMs: Int,
                decodeMs: Int,
                framesDropped: Int,
                jitterMs: Int,
                framesEmitted: Int,
                framesDecoded: Int,
                jbTargetMs: Int,
                jbMinMs: Int,
                jbFlush: Int
            ) {
                val udp = _udpVideoActive.value
                val ch = if (udp) udpVideo else null
                var effRttMs = rttMs
                var effLossPct = lossPct
                var effDecodeFps = decodeFps
                var effFramesDropped = framesDropped
                var effFramesDecoded = framesDecoded
                if (ch != null) {
                    val curDel = ch.framesDelivered.get()
                    val curDrop = ch.framesDropped.get()
                    val curFec = ch.fecRecovered.get()
                    val dDel = (curDel - lastUdpStatDelivered).coerceAtLeast(0)
                    val dDrop = (curDrop - lastUdpStatDropped).coerceAtLeast(0)
                    val dFec = (curFec - lastUdpStatFec).coerceAtLeast(0)
                    lastUdpStatDelivered = curDel
                    lastUdpStatDropped = curDrop
                    lastUdpStatFec = curFec
                    val windowFrames = dDel + dDrop
                    // 完整丢帧按 100% 权重、单片 FEC 恢复按 35% 预警权重折算有效丢包率，
                    // 让主机 quality.rs 能在持续丢帧前及时平滑降码率。
                    effLossPct = if (windowFrames > 0) {
                        ((dDrop + dFec * 0.35f) / windowFrames * 100f).coerceIn(0f, 100f)
                    } else {
                        0f
                    }
                    effRttMs = ch.lastRttMs.takeIf { it > 0 } ?: rttMs
                    effDecodeFps = _uiState.value.decodeFps
                    effFramesDropped = dDrop
                    effFramesDecoded = curDel
                }
                _uiState.update {
                    // UDP 模式下 WebRTC 已不承载视频，它上报的 0fps 会盖掉我们自己算的帧率。
                    it.copy(
                        rttMs = effRttMs,
                        decodeFps = if (udp) it.decodeFps else decodeFps,
                        bitrateKbps = bitrateKbps,
                        codecName = activeCodec ?: it.codecName,
                        jbDelayMs = jbDelayMs,
                        decodeMs = decodeMs,
                        framesDropped = if (ch != null) ch.framesDropped.get() else framesDropped,
                        jitterMs = jitterMs,
                        framesEmitted = framesEmitted,
                        framesDecoded = effFramesDecoded,
                        jbTargetMs = jbTargetMs,
                        jbMinMs = jbMinMs,
                        jbFlush = jbFlush
                    )
                }
                if (_uiState.value.isConnected && effRttMs > 0) {
                    rtc.sendControlJson(
                        ControlCodec.encodeClientStats(
                            seq = controlSeq.getAndIncrement(),
                            rttMs = effRttMs,
                            lossPct = effLossPct,
                            decodeFps = effDecodeFps,
                            bitrateKbps = bitrateKbps,
                            jbDelayMs = jbDelayMs,
                            decodeMs = decodeMs,
                            framesDropped = effFramesDropped,
                            jitterMs = jitterMs,
                            framesEmitted = framesEmitted,
                            framesDecoded = effFramesDecoded,
                            jbTargetMs = jbTargetMs,
                            jbMinMs = jbMinMs,
                            jbFlush = jbFlush
                        )
                    )
                }
            }

            override fun onRtcError(message: String) {
                if (message.startsWith("SILENT_KEYFRAME:")) {
                    rtc.sendControlJson(
                        ControlCodec.encodeRequestKeyframe(controlSeq.getAndIncrement(), "BURST_DROP")
                    )
                    return
                }
                showToast(message)
                if (message.contains("关键帧")) {
                    rtc.sendControlJson(
                        ControlCodec.encodeRequestKeyframe(controlSeq.getAndIncrement(), "DECODE_ERROR")
                    )
                } else if (!manualDisconnect && _uiState.value.settings.autoReconnect) {
                    scheduleAutoReconnect(message)
                }
            }
        })
    }

    fun queryDevices(wsUrl: String, silent: Boolean = false) {
        val cleanUrl = wsUrl.trim()
        if (cleanUrl.isBlank() || _uiState.value.isQueryingDevices) return
        _uiState.update { it.copy(isQueryingDevices = true, errorBanner = if (silent) it.errorBanner else null) }
        viewModelScope.launch {
            val result = runCatching {
                val tunneled = tailscale.prepareSignalingEndpoint(cleanUrl)
                signaling.queryOnlineDevices(tunneled.effectiveWsUrl).getOrThrow()
            }
            result.onSuccess { list ->
                _uiState.update { it.copy(isQueryingDevices = false, onlineDevices = list) }
            }.onFailure { err ->
                _uiState.update {
                    it.copy(
                        isQueryingDevices = false,
                        errorBanner = if (silent) it.errorBanner else (err.message ?: "查询在线设备失败")
                    )
                }
            }
        }
    }

    /** 启动或手动刷新时扫描当前 Wi-Fi 下的电脑与手机，并自动用发现的当前 Wi-Fi 信令地址查询在线设备。 */
    fun discoverLan(silent: Boolean = false) {
        if (_uiState.value.isDiscoveringLan) return
        _uiState.update { it.copy(isDiscoveringLan = true) }
        viewModelScope.launch {
            val selfId = runCatching {
                com.agilecapsule.remotepc.host.HostIdentity.load(getApplication()).deviceId
            }.getOrDefault("")
            val hosts = runCatching { LanDiscovery.discover(context = getApplication()) }.getOrDefault(emptyList())
            val mapped = hosts
                .filter { it.deviceId != selfId }
                .map {
                    LanHostDto(
                        deviceId = it.deviceId,
                        name = it.name,
                        pairCode = it.pairCode,
                        ip = it.ip,
                        wsUrl = it.wsUrl,
                        passwordless = it.passwordless,
                        lanSecret = it.lanSecret,
                        isAndroid = it.isAndroid
                    )
                }
            _uiState.update { it.copy(isDiscoveringLan = false, lanDevices = mapped) }

            // 自动挑选当前 Wi-Fi 下的电脑信令地址并静默查询在线设备，启动即完成信令地址更新与查询
            val savedFirst = _uiState.value.savedDevices.firstOrNull()
            val bestPc = mapped.firstOrNull { host ->
                !host.isAndroid && host.wsUrl.isNotBlank() && savedFirst != null &&
                    (host.deviceId == savedFirst.deviceId ||
                        (savedFirst.pairCode.isNotBlank() && host.pairCode.equals(savedFirst.pairCode, ignoreCase = true)))
            } ?: mapped.firstOrNull { !it.isAndroid && it.wsUrl.isNotBlank() }

            if (bestPc != null) {
                getApplication<Application>()
                    .getSharedPreferences("remotepc_ip_override", android.content.Context.MODE_PRIVATE)
                    .edit()
                    .putString("last_ws_url", bestPc.wsUrl)
                    .apply()
                queryDevices(bestPc.wsUrl, silent = true)
            } else {
                // 当前 Wi-Fi 没扫到电脑（例如 4G/5G 或跨网），静默兜底查一次已保存地址
                val fallbackUrl = savedFirst?.wsUrl.orEmpty().trim()
                if (fallbackUrl.isNotBlank() && fallbackUrl != "ws://192.168.1.100:8443/ws") {
                    queryDevices(fallbackUrl, silent = true)
                }
            }

            if (!silent) {
                if (mapped.isEmpty()) {
                    val localIp = LanDiscovery.localLanIpv4()
                    val hint = if (localIp.isBlank()) {
                        "未检测到 Wi-Fi 局域网，请确认新手机已连上与电脑相同的 Wi-Fi"
                    } else {
                        "未发现设备（本机IP: $localIp），请确认与电脑同网段且未开访客隔离"
                    }
                    showToast(hint)
                } else {
                    showToast("发现 ${mapped.size} 台局域网设备")
                }
            }
        }
    }

    fun startTailscaleLogin(onOpenUrl: (String) -> Unit) {
        if (_uiState.value.isTailscaleBusy) return
        _uiState.update { it.copy(isTailscaleBusy = true, errorBanner = null) }
        viewModelScope.launch {
            val res = tailscale.startInteractiveLogin()
            _uiState.update { it.copy(isTailscaleBusy = false) }
            res.onSuccess { authUrl ->
                if (authUrl.isNotBlank()) {
                    onOpenUrl(authUrl)
                } else if (_uiState.value.tailscaleStatus.state == "Running") {
                    showToast("Tailscale 已在线")
                } else {
                    showToast("正在等待 Tailscale 登录链接，请稍后再试")
                }
            }.onFailure { err ->
                _uiState.update { it.copy(errorBanner = "Tailscale 登录失败: ${err.message}") }
            }
        }
    }

    fun logoutTailscale() {
        viewModelScope.launch {
            tailscale.logout()
                .onSuccess { showToast("已注销 Tailscale 账号") }
                .onFailure { err -> showToast("注销失败: ${err.message}") }
        }
    }

    fun refreshTailscale() {
        viewModelScope.launch {
            tailscale.refreshNow()
        }
    }

    // ---- 内嵌 WireGuard 隧道（并列可选接入链路） ----

    /** 若系统尚未授权本 App 建立 VPN，返回需拉起的授权 Intent；null 表示已授权。 */
    fun prepareWgPermission(): Intent? = wgTunnel.prepareVpnPermission()

    fun startWgTunnel() = wgTunnel.start()

    fun stopWgTunnel() = wgTunnel.stop()

    fun toggleWgTunnel() = wgTunnel.toggle()

    fun importWgConfig(ini: String) {
        wgTunnel.importConfig(ini)
            .onSuccess { showToast("WG 配置已导入") }
            .onFailure { showToast("导入失败: ${it.message ?: "格式错误"}") }
    }

    fun clearWgImportedConfig() = wgTunnel.clearImportedConfig()

    fun connect(wsUrl: String, deviceId: String, password: String) {
        if (_uiState.value.isConnecting) return
        manualDisconnect = false
        reconnectJob?.cancel()
        pinFallbackTried = false
        quickRetryCount = 0
        val candidates = buildRouteCandidates(wsUrl.trim(), deviceId.trim(), password)
        routeQueue.clear()
        candidates.drop(1).forEach { routeQueue.addLast(it) }
        val first = candidates.first()
        currentRouteLabel = first.label
        lastConnectParams = Triple(first.wsUrl, deviceId.trim(), first.password)
        currentAllowRelay = first.allowRelay
        currentForceRelay = first.forceRelay
        startConnectAttempt(first.wsUrl, deviceId.trim(), first.password, first.allowRelay, first.forceRelay)
    }

    /**
     * 组装候选线路：先用手上这条地址，再依次补上已保存的内网 / 公网 / Tailscale 路由，
     * 最后按被控端上报的局域网 IP 现拼一条。
     *
     * 端口一律沿用地址里原有写法，不假设固定端口；只有完全新推导时才用产品默认端口，
     * 这样部署方把信令挂在 443 或任意端口都不会被客户端改坏。
     */
    private fun buildRouteCandidates(url: String, deviceId: String, password: String): List<RouteCandidate> {
        val out = ArrayList<RouteCandidate>(4)
        fun push(label: String, rawUrl: String, pwd: String, kind: AccessRouteKind? = null) {
            val clean = rawUrl.trim()
            if (clean.isEmpty()) return
            if (out.any { it.wsUrl.equals(clean, ignoreCase = true) }) return
            out += RouteCandidate(
                label,
                clean,
                pwd.ifEmpty { password },
                kind ?: EndpointClassifier.classify(clean)
            )
        }

        val isDirectLanPhone = _uiState.value.lanDevices.any {
            it.isAndroid && (it.deviceId == deviceId || it.wsUrl.equals(url, ignoreCase = true))
        } || (portOf(url) in 8445..8450 && EndpointClassifier.classify(url) == AccessRouteKind.LAN)
        if (isDirectLanPhone && url.isNotBlank()) {
            return listOf(
                RouteCandidate(
                    label = "手机局域网直连",
                    wsUrl = url,
                    password = password,
                    kind = AccessRouteKind.LAN,
                    allowRelay = true,
                    forceRelay = false
                )
            )
        }

        // 自建服务端常把明文与 TLS 分在相邻两个端口（ws:8443 / wss:8444）。
        // 地址里协议与端口不匹配时（如 wss 写到明文口），先把配对端口排在前面，避免必然失败的握手。
        val paired = pairedPortVariant(url)
        if (paired != null) {
            push(if (paired.startsWith("wss", true)) "TLS 端口" else "明文端口", paired, password)
        }
        push(EndpointClassifier.classify(url).label, url, password)
        // 同域名换成产品标准端口再试一次：部署方改了映射端口时靠这条兜住，
        // 端口本身来自地址写法，不改动用户显式填的内容。
        standardPortVariant(url)?.takeIf { !it.equals(paired, ignoreCase = true) }
            ?.let { push("标准端口", it, password) }
        val saved = _uiState.value.savedDevices.firstOrNull {
            it.deviceId == deviceId ||
                (it.pairCode.isNotBlank() && it.pairCode.equals(deviceId, ignoreCase = true))
        }
        if (saved != null) {
            val lanReachable = isOnWifi() || _wgStatus.value.isUp || isVpnActive()
            val tsEnabled = _uiState.value.settings.tailscaleEnabled
            saved.savedRoutes().sortedByDescending { it.lastConnectedMs }.forEach {
                if (it.route == AccessRouteKind.LAN && !lanReachable) return@forEach
                if (it.route == AccessRouteKind.TAILSCALE && !tsEnabled) return@forEach
                push(it.route.label, it.wsUrl, it.password, it.route)
            }
            if (saved.lanWsUrl.isBlank() && lanReachable) {
                val lanPort = portOf(saved.publicWsUrl)
                    ?.let { if (it == DEFAULT_TLS_PORT) DEFAULT_PLAIN_PORT else it }
                    ?: DEFAULT_SIGNALING_PORT
                _uiState.value.onlineDevices
                    .firstOrNull { it.deviceId == saved.deviceId }
                    ?.lanIps
                    ?.forEach { ip ->
                        push(
                            AccessRouteKind.LAN.label,
                            "ws://$ip:$lanPort/ws",
                            saved.lanPassword,
                            AccessRouteKind.LAN
                        )
                    }
            }
        }
        // 用户选择的连接方式只调整优先级：第一条失败后仍按其余线路自动回退。
        val order = when (preferredLinkCategory) {
            LinkCategory.LAN ->
                listOf(AccessRouteKind.LAN, AccessRouteKind.PUBLIC_DIRECT, AccessRouteKind.TAILSCALE)
            LinkCategory.P2P ->
                listOf(AccessRouteKind.PUBLIC_DIRECT, AccessRouteKind.LAN, AccessRouteKind.TAILSCALE)
            LinkCategory.PUBLIC ->
                listOf(AccessRouteKind.TAILSCALE, AccessRouteKind.PUBLIC_DIRECT, AccessRouteKind.LAN)
        }
        out.sortBy { candidate ->
            candidate.kind?.let { order.indexOf(it) }?.takeIf { it >= 0 } ?: order.size
        }
        // 内网/P2P 的首条尝试禁用 TURN，强制走直连；失败后的回退线路才启用中继。
        // 公网连接则反过来：首条线路强制只走 TURN 中继，失败后才回退直连。
        val preferDirectFirst = preferredLinkCategory != LinkCategory.PUBLIC
        val forceRelayMode = preferredLinkCategory == LinkCategory.PUBLIC
        return out.take(4)
            .mapIndexed { index, candidate ->
                val force = forceRelayMode && index == 0
                candidate.copy(
                    allowRelay = force || !(preferDirectFirst && index == 0),
                    forceRelay = force
                )
            }
            .ifEmpty {
                listOf(
                    RouteCandidate(
                        "指定地址",
                        url,
                        password,
                        EndpointClassifier.classify(url),
                        allowRelay = !preferDirectFirst,
                        forceRelay = forceRelayMode
                    )
                )
            }
    }

    /** 同协议、同主机、换成标准信令端口的地址；已经是标准端口时返回 null。 */
    private fun standardPortVariant(url: String): String? = runCatching {
        val uri = java.net.URI(url)
        if (uri.host.isNullOrBlank() || uri.port == DEFAULT_SIGNALING_PORT) return@runCatching null
        java.net.URI(
            uri.scheme,
            uri.userInfo,
            uri.host,
            DEFAULT_SIGNALING_PORT,
            uri.path.ifBlank { "/ws" },
            uri.query,
            uri.fragment
        ).toString()
    }.getOrNull()

    /**
     * 同主机、换成“协议对应端口”的地址：wss 落在明文端口时补 TLS 端口，ws 落在 TLS 端口时补明文端口。
     * 只改端口、不换协议，所以不会把用户的地址意图改掉；不是这两个端口的部署原样返回 null。
     */
    private fun pairedPortVariant(url: String): String? = runCatching {
        val uri = java.net.URI(url)
        if (uri.host.isNullOrBlank()) return@runCatching null
        val paired = when {
            uri.scheme.equals("wss", true) && uri.port == DEFAULT_PLAIN_PORT -> DEFAULT_TLS_PORT
            uri.scheme.equals("ws", true) && uri.port == DEFAULT_TLS_PORT -> DEFAULT_PLAIN_PORT
            else -> return@runCatching null
        }
        java.net.URI(
            uri.scheme,
            uri.userInfo,
            uri.host,
            paired,
            uri.path.ifBlank { "/ws" },
            uri.query,
            uri.fragment
        ).toString()
    }.getOrNull()

    private fun portOf(url: String): Int? =
        runCatching { java.net.URI(url) }.getOrNull()?.port?.takeIf { it > 0 }

    /**
     * 当前是不是在 Wi-Fi / 有线网上。蜂窝网络下内网地址必然不可达，
     * 与其排队等一轮超时，不如直接跳过。
     */
    private fun isOnWifi(): Boolean = runCatching {
        val cm = getApplication<Application>()
            .getSystemService(android.content.Context.CONNECTIVITY_SERVICE) as android.net.ConnectivityManager
        val caps = cm.getNetworkCapabilities(cm.activeNetwork) ?: return@runCatching true
        caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_WIFI) ||
            caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_ETHERNET)
    }.getOrDefault(true)

    private fun isVpnActive(): Boolean = runCatching {
        val cm = getApplication<Application>()
            .getSystemService(android.content.Context.CONNECTIVITY_SERVICE) as android.net.ConnectivityManager
        val caps = cm.getNetworkCapabilities(cm.activeNetwork) ?: return@runCatching false
        caps.hasTransport(android.net.NetworkCapabilities.TRANSPORT_VPN)
    }.getOrDefault(false)

    /**
     * 判断当前是否真正处于物理局域网（排除内置 WireGuard 隧道、系统 VPN 及蜂窝网络）。
     * WireGuard 虽把路由映射到内网私有网段（如 192.168.x.x），但底层常走 5G/公网，不能直接套用 14Mbps 局域网起跑码率。
     */
    private fun isTrueLan(mode: IceLinkMode, routeKind: AccessRouteKind? = null): Boolean {
        if (_wgStatus.value.isUp || isVpnActive() || !isOnWifi()) return false
        return mode == IceLinkMode.LAN_HOST_V4 ||
            mode == IceLinkMode.LAN_HOST_V6 ||
            routeKind == AccessRouteKind.LAN
    }

    /**
     * 读取"服务器 IP 覆盖"设置。
     *
     * 两种用法：
     *  - 目标是域名 → 把该 IP 钉给域名（绕过 DoH 与系统解析，避免 DNS 被投毒）；
     *  - 目标是 IP 字面量 → 直接替换成这个地址。保存的设备常常记着内网 IP，
     *    换到公网（4G / 别的 Wi-Fi）后内网 IP 必然不可达，此时覆盖值才是真正该连的。
     *
     * 返回实际要连接的信令地址。
     */
    private fun applyServerIpOverride(wsUrl: String): String {
        val prefs = getApplication<Application>()
            .getSharedPreferences("remotepc_ip_override", android.content.Context.MODE_PRIVATE)
        val ip = prefs.getString("server_ip", "").orEmpty().trim()
        val uri = runCatching { java.net.URI(wsUrl) }.getOrNull()
        val host = uri?.host.orEmpty().trim()
        val port = uri?.port ?: -1
        // 局域网扫描到的手机/电脑直连地址不受旧「服务器 IP 覆盖」劫持
        val isDiscoveredLanHost = _uiState.value.lanDevices.any {
            it.ip.equals(host, ignoreCase = true) || it.wsUrl.equals(wsUrl, ignoreCase = true)
        } || (port in 8445..8450 && EndpointClassifier.classify(wsUrl) == AccessRouteKind.LAN)
        if (isDiscoveredLanHost) {
            DohDns.clearPin()
            return wsUrl
        }
        prefs.edit().putString("last_ws_url", wsUrl).apply()
        if (ip.isEmpty() || host.isEmpty()) {
            DohDns.clearPin()
            return wsUrl
        }
        val hostIsLiteral = Regex("^\\d{1,3}(\\.\\d{1,3}){3}$").matches(host) || host.contains(':')
        if (hostIsLiteral) {
            val scheme = uri?.scheme ?: "ws"
            val port = uri?.port ?: -1
            val path = uri?.rawPath.orEmpty().let { if (it.isBlank()) "/ws" else it }
            val literal = if (ip.contains(':')) "[$ip]" else ip
            DohDns.clearPin()
            // 用户显式指定的直连端点：允许明文 ws://（家里通常没有可用证书）。
            com.agilecapsule.remotepc.signaling.OkHttpSignalingClient.explicitlyTrustedHost = ip
            return "$scheme://$literal" + (if (port > 0) ":$port" else "") + path
        }
        com.agilecapsule.remotepc.signaling.OkHttpSignalingClient.explicitlyTrustedHost = ""
        DohDns.setPin(host, ip)
        return wsUrl
    }

    /**
     * 清掉失效的「服务器 IP 覆盖」。公网 IP 会变动，旧固定值会让连接一直打到废弃地址，
     * 所以网络层失败时自动清除并改走域名解析。
     */
    private fun clearServerIpOverride() {
        getApplication<Application>()
            .getSharedPreferences("remotepc_ip_override", android.content.Context.MODE_PRIVATE)
            .edit()
            .remove("server_ip")
            .apply()
        DohDns.clearPin()
    }

    /**
     * 信令走公网域名时，服务端下发的 TURN 若还是内网地址，对手机流量毫无意义。
     * 这里把内网 TURN 主机替换成当前可达的公网信令主机（端口/传输方式不变），
     * 让「公网连接」在路由器已转发 TURN 端口时能真正走通中继。
     */
    private fun retargetPrivateTurnHosts(
        ctx: AuthSessionContext,
        wsUrl: String
    ): AuthSessionContext {
        val wsHost = EndpointClassifier.extractHost(wsUrl)
        if (wsHost.isBlank()) return ctx
        if (EndpointClassifier.classify(wsUrl) != AccessRouteKind.PUBLIC_DIRECT) return ctx
        val servers = ctx.iceServers.map { srv ->
            srv.copy(
                urls = srv.urls.map { raw ->
                    val url = raw.trim()
                    val scheme = url.substringBefore(":", "")
                    if (!scheme.equals("turn", true) && !scheme.equals("turns", true)) return@map url
                    val afterScheme = url.substringAfter(":")
                    val hostPort = afterScheme.substringBefore("?").substringBefore(",")
                    val turnHost = hostPort.substringBeforeLast(":")
                    val port = hostPort.substringAfterLast(":", "")
                    if (turnHost.isBlank() || port.isBlank()) return@map url
                    if (EndpointClassifier.classify("ws://$turnHost") != AccessRouteKind.LAN) return@map url
                    val query = afterScheme.substringAfter("?", "")
                    "$scheme:$wsHost:$port" + if (query.isEmpty()) "" else "?$query"
                }
            )
        }
        return ctx.copy(iceServers = servers)
    }

    private fun startConnectAttempt(
        wsUrl: String,
        deviceId: String,
        password: String,
        allowRelay: Boolean = true,
        forceRelay: Boolean = false
    ) {
        currentAllowRelay = allowRelay
        currentForceRelay = forceRelay
        connectWatchdog?.cancel()
        connectWatchdog = null
        android.util.Log.i(
            "RemoteVM",
            "connect attempt ws=$wsUrl allowRelay=$allowRelay forceRelay=$forceRelay"
        )
        val effectiveWs = applyServerIpOverride(wsUrl.trim())
        _uiState.update {
            it.copy(isConnecting = true, errorBanner = null, linkMode = IceLinkMode.CONNECTING)
        }
        viewModelScope.launch {
            val tunneledRes = runCatching {
                tailscale.prepareSignalingEndpoint(effectiveWs)
            }
            val tunneled = tunneledRes.getOrElse { err ->
                _uiState.update {
                    it.copy(
                        isConnecting = false,
                        isConnected = false,
                        linkMode = IceLinkMode.DISCONNECTED,
                        errorBanner = err.message ?: "Tailscale 隧道建立失败"
                    )
                }
                return@launch
            }

            val result = signaling.connectAndAuthenticate(
                serverWsUrl = tunneled.effectiveWsUrl,
                deviceId = deviceId,
                password = password,
                clientId = clientId,
                clientName = "${Build.MANUFACTURER} ${Build.MODEL}"
            )
            result.onSuccess { rawCtx ->
                val ctx = retargetPrivateTurnHosts(
                    rawCtx.copy(
                        localTurnPort = tunneled.localTurnPort,
                        allowRelay = allowRelay,
                        forceRelay = forceRelay
                    ),
                    effectiveWs
                )
                val settings = _uiState.value.settings
                val canonicalId = ctx.deviceId.ifBlank { deviceId }
                val existing = _uiState.value.savedDevices.firstOrNull {
                    it.deviceId == canonicalId || it.deviceId == deviceId
                }
                if (existing != null &&
                    existing.identityFingerprint.isNotBlank() &&
                    ctx.identityFingerprint.isNotBlank() &&
                    existing.identityFingerprint != ctx.identityFingerprint
                ) {
                    signaling.closeSession(ctx.sessionId, "IDENTITY_FINGERPRINT_MISMATCH")
                    signaling.disconnect()
                    _uiState.update {
                        it.copy(
                            isConnecting = false,
                            isConnected = false,
                            linkMode = IceLinkMode.DISCONNECTED,
                            errorBanner = "安全告警：目标 PC 公钥指纹变更，疑似中间人劫持，已拦截连接！"
                        )
                    }
                    return@onSuccess
                }

                val matchedOnline = _uiState.value.onlineDevices.firstOrNull {
                    it.deviceId == canonicalId ||
                        (it.pairCode.isNotBlank() && it.pairCode.equals(deviceId, ignoreCase = true))
                }
                val matchedLan = _uiState.value.lanDevices.firstOrNull {
                    it.deviceId == canonicalId ||
                        (it.pairCode.isNotBlank() && it.pairCode.equals(deviceId, ignoreCase = true))
                }
                val matchedName = ctx.deviceName.ifBlank {
                    matchedOnline?.deviceName ?: matchedLan?.name ?: existing?.deviceName ?: canonicalId
                }
                val isRemoteAndroid = ctx.targetOs.lowercase().contains("android") ||
                    matchedOnline?.os?.lowercase()?.contains("android") == true ||
                    matchedLan?.isAndroid == true
                val resolvedPairCode = ctx.pairCode.ifBlank {
                    matchedOnline?.pairCode ?: existing?.pairCode ?: ""
                }
                val baseRecord = existing ?: SavedDeviceRecord(
                    deviceId = canonicalId,
                    deviceName = matchedName,
                    wsUrl = ""
                )
                vault.upsertSavedDevice(
                    baseRecord.mergeSuccess(
                        wsUrl = wsUrl,
                        deviceId = canonicalId,
                        deviceName = matchedName,
                        pairCode = resolvedPairCode,
                        password = password,
                        identityFingerprint = ctx.identityFingerprint,
                        cachePassword = settings.cachePassword,
                        nowMs = System.currentTimeMillis(),
                        isAndroid = isRemoteAndroid
                    )
                )
                val codecName = if (ctx.hostCodecs.contains("H265")) "H265" else "H264"
                rtc.setRemoteAudioMuted(false)
                _uiState.update {
                    it.copy(
                        sessionId = ctx.sessionId,
                        isRemoteAndroid = isRemoteAndroid,
                        remoteDeviceName = matchedName,
                        remoteAudioMuted = false,
                        remotePhoneSpeakerMuted = false,
                        streamWidth = if (isRemoteAndroid) 468 else it.streamWidth,
                        streamHeight = if (isRemoteAndroid) 1024 else it.streamHeight,
                        codecName = codecName,
                        sasShortCode = ctx.sasShortCode,
                        identityFingerprint = ctx.identityFingerprint,
                        savedDevices = vault.loadSavedDevices()
                    )
                }
                rtc.startSession(ctx, settings)
                armConnectWatchdog(ctx.sessionId, wsUrl, deviceId, password, allowRelay, forceRelay)
            }.onFailure { err ->
                android.util.Log.w("RemoteVM", "connect failed: ${err.message}")
                // 只有网络层失败才换线；密码错、地址写错这类问题换线路也没用。
                val networkIssue = err is java.io.IOException
                // 固定 IP 已失效（换公网 IP / DDNS 已更新）时，清掉固定值用域名重试一次。
                val host = runCatching { java.net.URI(wsUrl).host }.getOrNull()
                val pinActive = host != null && DohDns.pinIp != null &&
                    DohDns.pinHost?.equals(host, ignoreCase = true) == true
                if (networkIssue && pinActive && !pinFallbackTried && !manualDisconnect) {
                    pinFallbackTried = true
                    android.util.Log.w("RemoteVM", "stale pin ${DohDns.pinIp} cleared, retry via DNS")
                    clearServerIpOverride()
                    _uiState.update {
                        it.copy(isConnecting = false, errorBanner = "固定 IP 已失效，正在改用域名解析重试…")
                    }
                    startConnectAttempt(wsUrl, deviceId, password, allowRelay, forceRelay)
                    return@onFailure
                }
                val next = if (networkIssue && !manualDisconnect) routeQueue.removeFirstOrNull() else null
                if (next != null) {
                    val failedLabel = currentRouteLabel
                    currentRouteLabel = next.label
                    lastConnectParams = Triple(next.wsUrl, deviceId, next.password)
                    _uiState.update {
                        it.copy(
                            isConnecting = false,
                            errorBanner = "「$failedLabel」不通，正在换线重试…"
                        )
                    }
                    startConnectAttempt(next.wsUrl, deviceId, next.password, next.allowRelay, next.forceRelay)
                    return@onFailure
                }
                // 运营商 DPI 会概率性重置 TLS 握手：所有线路都失败后再整体快速重试两次。
                if (networkIssue && !manualDisconnect && quickRetryCount < 2) {
                    quickRetryCount++
                    android.util.Log.w("RemoteVM", "quick retry #$quickRetryCount after network failure")
                    _uiState.update {
                        it.copy(isConnecting = false, errorBanner = "网络握手被重置，正在自动重试…")
                    }
                    viewModelScope.launch {
                        delay(1500)
                        if (manualDisconnect) return@launch
                        val retry = buildRouteCandidates(wsUrl, deviceId, password)
                        routeQueue.clear()
                        retry.drop(1).forEach { routeQueue.addLast(it) }
                        val firstRetry = retry.first()
                        currentRouteLabel = firstRetry.label
                        lastConnectParams = Triple(firstRetry.wsUrl, deviceId, firstRetry.password)
                        startConnectAttempt(
                            firstRetry.wsUrl,
                            deviceId,
                            firstRetry.password,
                            firstRetry.allowRelay,
                            firstRetry.forceRelay
                        )
                    }
                    return@onFailure
                }
                _uiState.update {
                    it.copy(
                        isConnecting = false,
                        isConnected = false,
                        linkMode = IceLinkMode.DISCONNECTED,
                        errorBanner = err.message ?: "连接失败"
                    )
                }
            }
        }
    }

    /**
     * 协商超时兜底：ICE 拿不到任何候选时不会自己进入 FAILED，界面会永远停在「连接中」。
     * 超时后按当前策略依次降级：强制中继 → 放开直连 → 换线路 → 自动重连。
     */
    private fun armConnectWatchdog(
        sessionId: String,
        wsUrl: String,
        deviceId: String,
        password: String,
        allowRelay: Boolean,
        forceRelay: Boolean
    ) {
        connectWatchdog?.cancel()
        connectWatchdog = viewModelScope.launch {
            // 强制中继时，中继不可达通常几秒内就能确定，别让用户干等。
            delay(if (forceRelay) 7_000 else 12_000)
            val st = _uiState.value
            android.util.Log.w(
                "RemoteVM",
                "watchdog fired isConnected=${st.isConnected} sameSession=${st.sessionId == sessionId} manual=$manualDisconnect"
            )
            if (manualDisconnect || st.isConnected || st.sessionId != sessionId) return@launch
            if (forceRelay) {
                _uiState.update {
                    it.copy(isConnecting = false, errorBanner = "中继不可达，正在改走直连重试…")
                }
                runCatching { signaling.closeSession(sessionId, "CONNECT_TIMEOUT") }
                signaling.disconnect()
                startConnectAttempt(wsUrl, deviceId, password, allowRelay = true, forceRelay = false)
                return@launch
            }
            val next = routeQueue.removeFirstOrNull()
            if (next != null) {
                val failedLabel = currentRouteLabel
                currentRouteLabel = next.label
                lastConnectParams = Triple(next.wsUrl, deviceId, next.password)
                _uiState.update {
                    it.copy(isConnecting = false, errorBanner = "「$failedLabel」无响应，正在换线重试…")
                }
                runCatching { signaling.closeSession(sessionId, "CONNECT_TIMEOUT") }
                signaling.disconnect()
                startConnectAttempt(next.wsUrl, deviceId, next.password, next.allowRelay, next.forceRelay)
                return@launch
            }
            if (st.settings.autoReconnect && lastConnectParams != null) {
                runCatching { signaling.closeSession(sessionId, "CONNECT_TIMEOUT") }
                signaling.disconnect()
                scheduleAutoReconnect("连接超时，准备自动重连")
            } else {
                disconnectInternal("连接超时")
            }
        }
    }

    private fun scheduleAutoReconnect(reason: String) {
        if (reconnectJob?.isActive == true) return
        val params = lastConnectParams ?: return
        val initialAllowRelay = currentAllowRelay
        val initialForceRelay = currentForceRelay
        reconnectJob = viewModelScope.launch {
            for (attempt in 1..5) {
                if (manualDisconnect) break
                _uiState.update { it.copy(reconnectAttempt = attempt, errorBanner = reason) }
                delay((2000L * (1L shl (attempt - 1))).coerceAtMost(16_000L))
                if (manualDisconnect) break
                signaling.disconnect()
                // 首次沿用原策略；直连失败后从第二次起放开 TURN 兜底并取消强制中继。
                val keepForce = initialForceRelay && attempt == 1
                startConnectAttempt(
                    params.first,
                    params.second,
                    params.third,
                    allowRelay = initialAllowRelay || attempt > 1 || keepForce,
                    forceRelay = keepForce
                )
                delay(4000L)
                if (_uiState.value.isConnected && _uiState.value.reconnectAttempt == 0) {
                    return@launch
                }
            }
            if (!_uiState.value.isConnected) {
                disconnectInternal("自动重连失败: $reason")
            }
        }
    }

    fun disconnect() {
        manualDisconnect = true
        reconnectJob?.cancel()
        val sid = _uiState.value.sessionId
        if (sid != null) {
            signaling.closeSession(sid, "USER_HANGUP")
        }
        disconnectInternal(null)
    }

    private fun disconnectInternal(banner: String?) {
        connectWatchdog?.cancel()
        connectWatchdog = null
        clipboardSync.stopListening()
        _remoteVideoTrack.value = null
        rtc.setRemoteAudioMuted(false)
        rtc.stopSession()
        signaling.disconnect()
        _uiState.update { cur ->
            RemoteSessionUiState(
                lanDevices = cur.lanDevices,
                onlineDevices = cur.onlineDevices,
                savedDevices = vault.loadSavedDevices(),
                settings = vault.loadSettings(),
                tailscaleStatus = cur.tailscaleStatus,
                tailscalePeers = cur.tailscalePeers,
                errorBanner = banner,
                linkMode = IceLinkMode.DISCONNECTED
            )
        }
    }

    fun deleteSavedDevice(deviceId: String) {
        vault.removeSavedDevice(deviceId)
        _uiState.update { it.copy(savedDevices = vault.loadSavedDevices()) }
    }

    fun setCachePasswordEnabled(enabled: Boolean) {
        val updated = _uiState.value.settings.copy(cachePassword = enabled)
        vault.saveSettings(updated)
        _uiState.update { it.copy(settings = updated) }
    }

    fun saveSettings(newSettings: AppSettings) {
        val prevEnabled = _uiState.value.settings.tailscaleEnabled
        vault.saveSettings(newSettings)
        _uiState.update { it.copy(settings = newSettings) }
        if (newSettings.tailscaleEnabled && !prevEnabled) {
            tailscale.ensureStarted()
        } else if (!newSettings.tailscaleEnabled && prevEnabled) {
            tailscale.stopAll()
        }
    }

    fun toggleVirtualKeyboardPanel() {
        _uiState.update { it.copy(showVirtualKeyboardBar = !it.showVirtualKeyboardBar) }
    }

    fun toggleTrackpadMode() {
        val next = !_uiState.value.isTrackpadMode
        _uiState.update {
            it.copy(
                isTrackpadMode = next,
                isGameMouseMode = if (next) false else it.isGameMouseMode
            )
        }
        showToast(if (next) "已切换：触控板模式（单指滑动相对移鼠）" else "已切换：触屏直点模式")
    }

    fun toggleGameMouseMode() {
        val next = !_uiState.value.isGameMouseMode
        _uiState.update {
            it.copy(
                isGameMouseMode = next,
                isTrackpadMode = if (next) false else it.isTrackpadMode
            )
        }
        showToast(
            if (next) "已开启游戏相对鼠标模式（FPS 360° 视角无边界锁定）"
            else "已退出游戏相对鼠标模式"
        )
    }

    fun toggleVirtualGamepad() {
        val next = !_uiState.value.isVirtualGamepadVisible
        _uiState.update { it.copy(isVirtualGamepadVisible = next) }
        rtc.sendControlJson(ControlCodec.encodeGamepadEnable(controlSeq.getAndIncrement(), next))
        showToast(if (next) "已开启 Xbox 360 虚拟手柄" else "已关闭虚拟手柄")
    }

    fun toggleDetailedStatsHud() {
        val next = !_uiState.value.showDetailedStatsHud
        _uiState.update { it.copy(showDetailedStatsHud = next) }
    }

    fun onGameMouseDelta(deltaXPx: Float, deltaYPx: Float) {
        val st = _uiState.value
        val frame = gestureMapper.buildGameRelativeMoveFrame(st.activeMonitorIndex, deltaXPx, deltaYPx)
        rtc.sendBinaryControlFrame(frame.encode())
    }

    fun onGameMouseClick(button: ControlCodec.MouseButton) {
        val st = _uiState.value
        gestureMapper.buildGameRelativeClickFrames(st.activeMonitorIndex, button)
            .forEach { rtc.sendBinaryControlFrame(it.encode()) }
    }

    fun onGameMouseButtonState(button: ControlCodec.MouseButton, isDown: Boolean) {
        val st = _uiState.value
        val frame = gestureMapper.buildGameRelativeButtonStateFrame(st.activeMonitorIndex, button, isDown)
        rtc.sendBinaryControlFrame(frame.encode())
    }

    fun sendGamepadFrame(frame: ControlCodec.GamepadFrame) {
        rtc.sendBinaryControlFrame(frame.encode())
    }

    fun onTrackpadMove(deltaX: Float, deltaY: Float, viewport: ViewportRect) {
        lastLocalPointerInputMs = System.currentTimeMillis()
        val st = _uiState.value
        val frame = gestureMapper.buildRelativeMoveFrame(st.activeMonitorIndex, deltaX, deltaY, viewport)
        rtc.sendBinaryControlFrame(frame.encode())
    }

    fun onTrackpadTapLeftClick() {
        val st = _uiState.value
        gestureMapper.buildCurrentCursorLeftClickFrames(st.activeMonitorIndex)
            .forEach { rtc.sendBinaryControlFrame(it.encode()) }
    }

    fun onTrackpadTwoFingerRightClick() {
        val st = _uiState.value
        gestureMapper.buildCurrentCursorRightClickFrames(st.activeMonitorIndex)
            .forEach { rtc.sendBinaryControlFrame(it.encode()) }
    }

    fun onTrackpadMiddleClick() {
        val st = _uiState.value
        gestureMapper.buildCurrentCursorMiddleClickFrames(st.activeMonitorIndex)
            .forEach { rtc.sendBinaryControlFrame(it.encode()) }
    }

    fun onTrackpadMiddleButtonState(isDown: Boolean) {
        val st = _uiState.value
        val frame = gestureMapper.buildCurrentCursorButtonStateFrame(
            st.activeMonitorIndex,
            ControlCodec.MouseButton.MIDDLE,
            isDown
        )
        rtc.sendBinaryControlFrame(frame.encode())
    }

    fun onTrackpadLeftButtonState(isDown: Boolean) {
        val st = _uiState.value
        val frame = gestureMapper.buildCurrentCursorLeftButtonStateFrame(st.activeMonitorIndex, isDown)
        rtc.sendBinaryControlFrame(frame.encode())
    }

    // 手机控手机直通触控：把手指按下 / 拖动 / 抬起直接映射为被控手机的真实触摸手势
    fun onRemotePhoneTouch(
        action: ControlCodec.PointerAction,
        x: Float,
        y: Float,
        viewport: ViewportRect
    ) {
        lastLocalPointerInputMs = System.currentTimeMillis()
        val st = _uiState.value
        val (u, v) = gestureMapper.screenToNormalized(
            x, y, viewport, st.zoomScale, st.panX, st.panY
        ) ?: return
        val frame = gestureMapper.buildDirectTouchFrame(st.activeMonitorIndex, action, u, v)
        rtc.sendBinaryControlFrame(frame.encode())
    }

    /** 手机控手机专属快捷指令：back / home / recents / notifications / vol_up / vol_down / power。 */
    fun sendAndroidAction(action: String) {
        rtc.sendControlJson(
            ControlCodec.encodeAndroidAction(controlSeq.getAndIncrement(), action)
        )
    }

    /** 切换本机是否静音播放远端声音。 */
    fun toggleRemoteAudioMute() {
        val next = !_uiState.value.remoteAudioMuted
        rtc.setRemoteAudioMuted(next)
        _uiState.update { it.copy(remoteAudioMuted = next) }
        showToast(if (next) "已静音本机播放声音" else "已开启本机播放声音")
    }

    /** 手机控手机：切换「对方手机静音、仅本机播放声音」。 */
    fun toggleRemotePhoneSpeakerMute() {
        val next = !_uiState.value.remotePhoneSpeakerMuted
        _uiState.update { it.copy(remotePhoneSpeakerMuted = next) }
        if (next) {
            // 开启「对方静音、仅本机播」时确保本机取消静音
            rtc.setRemoteAudioMuted(false)
            _uiState.update { it.copy(remoteAudioMuted = false) }
            showToast("对方手机已静音 · 声音仅由本机播放")
        } else {
            showToast("已恢复对方手机声音输出")
        }
        sendAndroidAction(if (next) "phone_mute_on" else "phone_mute_off")
    }

    // Gesture Rule 1: Single-finger drag -> Mouse Move
    fun onSingleFingerMove(x: Float, y: Float, viewport: ViewportRect) {
        lastLocalPointerInputMs = System.currentTimeMillis()
        val st = _uiState.value
        val (u, v) = gestureMapper.screenToNormalized(
            x, y, viewport, st.zoomScale, st.panX, st.panY
        ) ?: return
        val frame = gestureMapper.buildMouseMoveFrame(st.activeMonitorIndex, u, v)
        rtc.sendBinaryControlFrame(frame.encode())
    }

    // Gesture Rule 2: Single tap -> Left Click
    fun onSingleTapLeftClick(x: Float, y: Float, viewport: ViewportRect) {
        val st = _uiState.value
        val (u, v) = gestureMapper.screenToNormalized(
            x, y, viewport, st.zoomScale, st.panX, st.panY
        ) ?: return
        gestureMapper.buildLeftClickFrames(st.activeMonitorIndex, u, v)
            .forEach { rtc.sendBinaryControlFrame(it.encode()) }
    }

    // Gesture Rule 3: Long press -> Right Click
    fun onLongPressRightClick(x: Float, y: Float, viewport: ViewportRect) {
        val st = _uiState.value
        val (u, v) = gestureMapper.screenToNormalized(
            x, y, viewport, st.zoomScale, st.panX, st.panY
        ) ?: return
        gestureMapper.buildRightClickFrames(st.activeMonitorIndex, u, v)
            .forEach { rtc.sendBinaryControlFrame(it.encode()) }
    }

    // Gesture Rule 4: Two-finger pinch -> Local video zoom
    fun updateZoomPan(scaleDelta: Float, panDeltaX: Float, panDeltaY: Float, viewW: Float, viewH: Float) {
        _uiState.update { st ->
            val newScale = (st.zoomScale * scaleDelta).coerceIn(1.0f, 4.0f)
            if (newScale <= 1.01f) {
                st.copy(zoomScale = 1.0f, panX = 0f, panY = 0f)
            } else {
                val maxPanX = viewW * (newScale - 1f)
                val maxPanY = viewH * (newScale - 1f)
                st.copy(
                    zoomScale = newScale,
                    panX = (st.panX + panDeltaX).coerceIn(-maxPanX, 0f),
                    panY = (st.panY + panDeltaY).coerceIn(-maxPanY, 0f)
                )
            }
        }
    }

    // Gesture Rule 5: Two-finger vertical swipe -> Mouse Wheel
    fun onTwoFingerWheel(verticalDeltaPx: Float) {
        val st = _uiState.value
        val frame = gestureMapper.buildWheelFrame(st.activeMonitorIndex, verticalDeltaPx)
        rtc.sendBinaryControlFrame(frame.encode())
    }

    fun onWheelStep(wheelDeltaUnits: Int) {
        if (wheelDeltaUnits == 0) return
        val st = _uiState.value
        val frame = gestureMapper.buildWheelUnitsFrame(st.activeMonitorIndex, wheelDeltaUnits)
        rtc.sendBinaryControlFrame(frame.encode())
    }

    fun onHWheelStep(wheelDeltaUnits: Int) {
        if (wheelDeltaUnits == 0) return
        val st = _uiState.value
        val frame = gestureMapper.buildHWheelUnitsFrame(st.activeMonitorIndex, wheelDeltaUnits)
        rtc.sendBinaryControlFrame(frame.encode())
    }

    fun onExternalDesktopMouseMove(deltaXPx: Float, deltaYPx: Float, viewport: ViewportRect) {
        lastLocalPointerInputMs = System.currentTimeMillis()
        val st = _uiState.value
        val frame = gestureMapper.buildRelativeMoveFrame(
            st.activeMonitorIndex,
            deltaXPx,
            deltaYPx,
            viewport,
            sensitivity = 1.0f
        )
        rtc.sendBinaryControlFrame(frame.encode())
    }

    fun onExternalDesktopMouseButtonState(button: ControlCodec.MouseButton, isDown: Boolean) {
        val st = _uiState.value
        val frame = gestureMapper.buildCurrentCursorButtonStateFrame(st.activeMonitorIndex, button, isDown)
        rtc.sendBinaryControlFrame(frame.encode())
    }

    fun sendBinaryKeyState(vkCode: Int, isDown: Boolean, isExtended: Boolean, modifiersMask: Int) {
        rtc.sendBinaryControlFrame(
            ControlCodec.BinaryKeyFrame(
                isDown = isDown,
                isExtended = isExtended,
                modifiersMask = modifiersMask,
                vkCode = vkCode
            ).encode()
        )
    }

    fun sendBinaryKeyTap(vkCode: Int, isExtended: Boolean, modifiersMask: Int) {
        sendBinaryKeyState(vkCode, isDown = true, isExtended = isExtended, modifiersMask = modifiersMask)
        sendBinaryKeyState(vkCode, isDown = false, isExtended = isExtended, modifiersMask = modifiersMask)
    }

    fun sendTextString(text: String, baseModifiersMask: Int) {
        if (text.isEmpty()) return
        if (baseModifiersMask == 0) {
            if (rtc.sendControlJson(ControlCodec.encodeTextInput(controlSeq.getAndIncrement(), text))) {
                return
            }
        }
        for (ch in text) {
            val mapped = ControlCodec.charToWindowsVk(ch) ?: continue
            val (vk, needShift) = mapped
            val mask = baseModifiersMask or (if (needShift) ControlCodec.MOD_SHIFT else 0)
            sendBinaryKeyTap(vk, false, mask)
        }
    }

    fun sendShortcut(preset: String) {
        rtc.sendControlJson(ControlCodec.encodeShortcut(controlSeq.getAndIncrement(), preset))
    }

    fun sendPowerAction(action: String, force: Boolean) {
        rtc.sendControlJson(ControlCodec.encodePowerAction(controlSeq.getAndIncrement(), action, force))
    }

    fun updateStreamQuality(maxW: Int, maxH: Int, fps: Int, bitrateKbps: Int) {
        val sent = rtc.sendControlJson(
            ControlCodec.encodeStreamConfig(
                seq = controlSeq.getAndIncrement(),
                maxWidth = maxW,
                maxHeight = maxH,
                targetFps = fps,
                maxBitrateKbps = bitrateKbps,
                applyDisplayMode = true
            )
        )
        if (!sent) {
            showToast("控制通道尚未就绪，请稍后重试")
            return
        }
        _uiState.update {
            it.copy(
                streamWidth = maxW,
                streamHeight = maxH,
                targetFps = fps,
                targetBitrateKbps = bitrateKbps
            )
        }
        showToast("已应用分辨率 ${maxW}×${maxH} @ ${fps}fps")
    }

    fun pushClipboardNow() {
        clipboardSync.pushCurrentClipboardNow()
        showToast("已同步手机剪贴板至 PC")
    }

    /** Ask host to emit an immediate IDR keyframe (used when SurfaceView attaches/recreates). */
    fun requestKeyframeNow(reason: String = "SURFACE_READY") {
        val now = android.os.SystemClock.uptimeMillis()
        if (now - lastKeyframeRequestAtMs < 150L) return
        lastKeyframeRequestAtMs = now
        rtc.sendControlJson(
            ControlCodec.encodeRequestKeyframe(controlSeq.getAndIncrement(), reason)
        )
    }

    fun switchMonitor(index: Int) {
        rtc.sendControlJson(ControlCodec.encodeSwitchMonitor(controlSeq.getAndIncrement(), index))
    }

    fun createVirtualDisplay(width: Int, height: Int, fps: Int) {
        if (!_uiState.value.isConnected || _uiState.value.isCreatingVirtualDisplay) return
        _uiState.update { it.copy(isCreatingVirtualDisplay = true) }
        rtc.sendControlJson(
            ControlCodec.encodeCreateVirtualDisplay(
                seq = controlSeq.getAndIncrement(),
                width = width,
                height = height,
                fps = fps,
                autoSwitch = true
            )
        )
        viewModelScope.launch {
            delay(5500)
            _uiState.update { if (it.isCreatingVirtualDisplay) it.copy(isCreatingVirtualDisplay = false) else it }
        }
    }

    fun removeVirtualDisplay(monitorIndex: Int) {
        if (!_uiState.value.isConnected) return
        rtc.sendControlJson(
            ControlCodec.encodeRemoveVirtualDisplay(
                seq = controlSeq.getAndIncrement(),
                monitorIndex = monitorIndex
            )
        )
    }

    // B1 诊断日志：绝不能在收包/解码线程上做文件 IO，全部转交给独立写盘线程。
    private val dbgQueue = java.util.concurrent.ConcurrentLinkedQueue<String>()
    private val dbgScheduler: java.util.concurrent.ScheduledExecutorService by lazy {
        java.util.concurrent.Executors.newSingleThreadScheduledExecutor { r ->
            Thread(r, "b1-log").apply { isDaemon = true }
        }.also { ex ->
            ex.scheduleWithFixedDelay({
                try {
                    val sb = StringBuilder()
                    while (true) {
                        val line = dbgQueue.poll() ?: break
                        sb.append(line)
                        if (sb.length > 128 * 1024) break
                    }
                    if (sb.isNotEmpty()) {
                        val dir = getApplication<Application>().getExternalFilesDir(null)
                        java.io.File(dir, "b1.log").appendText(sb.toString())
                    }
                } catch (_: Throwable) {
                }
            }, 0, 300, java.util.concurrent.TimeUnit.MILLISECONDS)
        }
    }

    private fun dbg(msg: String) {
        runCatching { dbgQueue.offer("${System.currentTimeMillis()} $msg\n") }
        dbgScheduler // 惰性启动写盘线程
    }

    // ==================== B1：UDP 视频通道 ====================

    /** UI 的 SurfaceView 在 surfaceCreated / surfaceDestroyed 时调用。 */
    fun attachUdpSurface(surface: android.view.Surface?) {
        dbg("attachUdpSurface valid=${surface?.isValid}")
        if (surface == null) {
            stopUdpVideo()
            udpSurface = null
            return
        }
        udpSurface = surface
        // 通道已经建好（可能刚在打洞里建完），只是 SurfaceView 换了个 Surface：
        // 把解码输出切过去就行，别去重建通道 —— 重建会换源端口，打洞白做了。
        val liveCh = udpVideo
        val liveDec = udpDecoder
        if (liveCh != null && liveDec != null) {
            dbg("Surface 重建，切到新 Surface")
            liveDec.requestOutputSurface(surface)
            return
        }
        tryStartUdpVideo()
    }

    /** 主动关闭 UDP 通道并回退到 WebRTC 渲染。 */
    fun stopUdpVideo() {
        udpPendingFallbackJob?.cancel()
        udpPendingFallbackJob = null
        runCatching { udpVideo?.stop() }
        udpVideo = null
        runCatching { decodeThread?.interrupt() }
        runCatching { decodeThread?.join(400) }
        decodeThread = null
        decodeQueue?.clear()
        decodeQueue = null
        runCatching { udpDecoder?.release() }
        udpDecoder = null
        udpDecodeMisses = 0
        lastUdpStatDelivered = 0
        lastUdpStatDropped = 0
        lastUdpStatFec = 0
        if (_udpVideoActive.value) {
            _udpVideoActive.value = false
            runCatching {
                rtc.sendControlJson(
                    """{"op":"udp_video_off","seq":${controlSeq.getAndIncrement()},"data":{}}"""
                )
            }
            rtc.sendControlJson(
                ControlCodec.encodeRequestKeyframe(controlSeq.getAndIncrement(), "UDP_FALLBACK")
            )
        }
    }

    /** 防止 Surface 回调和 offer 分支同时进来，把通道/解码器建两份。 */
    private val udpStarting = java.util.concurrent.atomic.AtomicBoolean(false)
    private var udpPendingFallbackJob: Job? = null
    private var lastUdpStatDelivered = 0
    private var lastUdpStatDropped = 0
    private var lastUdpStatFec = 0

    private fun tryStartUdpVideo() {
        if (udpVideo != null) return
        if (!udpStarting.compareAndSet(false, true)) return
        // 这个方法由 SurfaceHolder 回调触发，天然在 UI 线程上。
        // 探测要发 UDP 包（StrictMode 会直接抛 NetworkOnMainThread）而且要等 ACK，
        // 必须挪到后台线程，否则候选全部"瞬间无响应"。
        if (android.os.Looper.myLooper() == android.os.Looper.getMainLooper()) {
            Thread({
                try {
                    tryStartUdpVideoInner()
                } finally {
                    udpStarting.set(false)
                }
            }, "udp-try-start").apply { isDaemon = true }.start()
            return
        }
        try {
            tryStartUdpVideoInner()
        } finally {
            udpStarting.set(false)
        }
    }

    private fun tryStartUdpVideoInner() {
        val surface = udpSurface
        dbg("tryStart surface=${surface != null} host=$udpOfferAddr port=$udpOfferPort")
        if (surface == null) return
        val host = udpOfferAddr ?: return
        val port = udpOfferPort
        val token = udpOfferToken ?: return
        if (port <= 0 || token.isEmpty()) return

        var chRef: UdpVideoChannel? = null
        // 起流前几秒不统计端到端：首帧要等 MediaCodec 初始化完成，
        // 会带出几百毫秒到 1 秒多的"首帧延迟"，混进统计后最大值永远难看。
        val statsWarmAt = System.currentTimeMillis() + 3000
        val dec = MediaCodecSurfaceDecoder(surface, 1920, 1080, { msg ->
            _udpVideoStatus.value = msg
            dbg("dec: $msg")
        }, { w, h ->
            _udpVideoSize.value = w to h
        }, { ptsUs ->
            // 端到端：服务端发包时刻 → 这一帧真正贴到 Surface
            if (System.currentTimeMillis() >= statsWarmAt) {
                val local = chRef?.clientTimeOf(ptsUs) ?: 0L
                if (local > 0) {
                    val latUs = System.currentTimeMillis() * 1000L - local
                    if (latUs in 0..2_000_000L) {
                        udpLatSum += latUs
                        if (latUs > udpLatMax) udpLatMax = latUs
                        udpLatCount++
                    }
                }
            }
        })
        // 收包线程绝不能直接喂解码器：dequeueInputBuffer 会阻塞几毫秒，
        // 关键帧上百片会直接把内核接收缓冲冲爆。中间隔一个有界队列，满了就丢帧要 IDR。
        val frameQueue = java.util.concurrent.LinkedBlockingQueue<VFrame>(2)
        decodeQueue = frameQueue
        val decoderThread = Thread({
            while (true) {
                val f = try {
                    frameQueue.poll(4, java.util.concurrent.TimeUnit.MILLISECONDS)
                } catch (_: InterruptedException) {
                    break
                }
                if (f == null) {
                    // 没有新帧也要把已解码的输出及时贴到 Surface
                    if (dec.isStarted) dec.pump()
                    continue
                }
                val ok = dec.queue(f.data, f.key, f.pts)
                if (!ok && dec.isStarted) {
                    udpDecodeMisses++
                    if (udpDecodeMisses % 3 == 0) chRef?.requestIdr()
                } else if (ok) {
                    udpDecodeMisses = 0
                }
            }
        }, "udp-video-decode").apply { isDaemon = true; start() }
        decodeThread = decoderThread

        val ch = UdpVideoChannel(
            onFrame = { data, isKey, pts ->
                udpFrameCount++
                // 起流时服务端可能正处在 GOP 中间，头几秒全是 P 帧。
                // 解码器没有 SPS/PPS 就永远起不来（屏幕全黑），必须主动要一个 IDR。
                if (!isKey && !dec.isStarted) chRef?.requestIdr()
                if (udpFrameCount == 1 || udpFrameCount % 60 == 0) {
                    dbg("frame#$udpFrameCount bytes=${data.size} key=$isKey q=${frameQueue.size}")
                }
                // 网络 + 重组这一段的耗时（不含解码上屏），用来把总延迟拆开看
                val netLocal = chRef?.clientTimeOf(pts) ?: 0L
                if (netLocal > 0) {
                    val netUs = System.currentTimeMillis() * 1000L - netLocal
                    if (netUs in 0..2_000_000L) {
                        udpNetSum += netUs
                        if (netUs > udpNetMax) udpNetMax = netUs
                        udpNetCount++
                    }
                }
                // HUD 用：UDP 模式下 WebRTC 的 decodeFps 归 0，这里按 1 秒窗自己算。
                val nowMs = System.currentTimeMillis()
                udpFpsCount++
                val spanMs = nowMs - udpFpsWindowAt
                if (spanMs >= 1000) {
                    val fps = udpFpsCount * 1000f / spanMs
                    udpFpsCount = 0
                    udpFpsWindowAt = nowMs
                    _uiState.update { it.copy(decodeFps = fps) }
                    if (udpLatCount > 0) {
                        dbg(
                            "端到端 平均 ${"%.1f".format(udpLatSum / 1000.0 / udpLatCount)}ms " +
                                "最大 ${"%.1f".format(udpLatMax / 1000.0)}ms n=$udpLatCount fps=${"%.0f".format(fps)}" +
                                (if (udpNetCount > 0) {
                                    " | 网络+重组 平均 ${"%.1f".format(udpNetSum / 1000.0 / udpNetCount)}ms " +
                                        "最大 ${"%.1f".format(udpNetMax / 1000.0)}ms"
                                } else "")
                        )
                        udpLatSum = 0L
                        udpLatMax = 0L
                        udpLatCount = 0
                        udpNetSum = 0L
                        udpNetMax = 0L
                        udpNetCount = 0
                    }
                }
                if (!frameQueue.offer(VFrame(data, isKey, pts))) {
                    // 解码跟不上：丢新帧保实时，并要一个关键帧重新对齐
                    chRef?.requestIdr()
                }
            },
            onIdrRequest = { /* UdpVideoChannel 已自行发 T_IDR_REQ */ },
            onLog = { msg ->
                _udpVideoStatus.value = msg
                dbg("ch: $msg")
            }
        )
        chRef = ch
        // 公网打洞：把自己的全局 IPv6 + 源端口交给服务端，让它先出站，
        // 否则家用光猫会把我们发去的 HELLO 当成新入站流丢掉。
        ch.onNeedPunch = { addrV6, localPort ->
            runCatching {
                rtc.sendControlJson(
                    """{"op":"udp_video_punch","seq":${controlSeq.getAndIncrement()},"data":{"addr":"$addrV6","port":$localPort}}"""
                )
            }
        }

        if (ch.start(udpOfferCandidates.ifEmpty { listOf(host to port) }, token)) {
            // 公网打洞那几秒里 SurfaceView 可能已经换了一个 Surface。
            // 解码器还挂在旧的（已销毁）Surface 上，表现就是"通道通了但屏幕全黑"。
            val live = udpSurface
            if (live != null && live !== surface) {
                dbg("起流期间 Surface 已更换，切到新 Surface")
                dec.requestOutputSurface(live)
            }
            udpPendingFallbackJob?.cancel()
            udpPendingFallbackJob = null
            lastUdpStatDelivered = 0
            lastUdpStatDropped = 0
            lastUdpStatFec = 0
            udpVideo = ch
            udpDecoder = dec
            _udpVideoActive.value = true
            _udpVideoPending.value = false
            dbg("started $host:$port")
            // 断流看门狗：只看 PONG。静止桌面本来就可能几秒没有视频帧，
            // 拿视频包判掉线会误伤；PONG 断了才是真断了（主机进程挂了 / 端口被回收）。
            viewModelScope.launch {
                val startedAt = System.currentTimeMillis()
                var lastSeenPong = 0L
                while (_udpVideoActive.value && udpVideo === ch) {
                    kotlinx.coroutines.delay(1000)
                    val t = ch.lastPongAt
                    if (t > lastSeenPong) lastSeenPong = t
                    val now = System.currentTimeMillis()
                    // 两类都能判死：一直没通过 PONG（4s 宽限），或者曾经通过但已静默 3s。
                    val dead = (lastSeenPong == 0L && now - startedAt > 4000) ||
                        (lastSeenPong > 0 && now - lastSeenPong > 3000)
                    if (dead) {
                        val idle = if (lastSeenPong > 0) (now - lastSeenPong) / 1000 else 0
                        dbg("UDP 链路${if (idle > 0) " ${idle}s 无 PONG" else "未通过 PONG"}，回退 WebRTC")
                        _udpVideoStatus.value = "UDP 断流，已回退 WebRTC"
                        stopUdpVideo()
                        break
                    }
                }
            }
        } else {
            dec.release()
            _udpVideoActive.value = false
            _udpVideoPending.value = false
        }
    }

    private fun handleControlMessage(rawJson: String) {
        val env = runCatching {
            ControlCodec.json.decodeFromString(ControlCodec.ControlEnvelope.serializer(), rawJson)
        }.getOrNull() ?: run {
            Log.w("UdpVideo", "control envelope parse failed: ${rawJson.take(120)}")
            return
        }
        
        dbg("op=${env.op}")

        when (env.op) {
            "udp_video_offer" -> {                dbg("offer ${env.data}")
                val obj = env.data.jsonObject
                val ok = obj["ok"]?.jsonPrimitive?.booleanOrNull ?: false
                if (!ok) {
                    _udpVideoStatus.value = "主机未启用 UDP 视频通道"
                } else {
                    val addr = obj["addr"]?.jsonPrimitive?.contentOrNull
                    val port = obj["port"]?.jsonPrimitive?.intOrNull ?: 0
                    val token = obj["token"]?.jsonPrimitive?.contentOrNull
                    // 服务端按"局域网 IPv4 → 公网 IPv6"给候选，客户端逐个试，谁先 ACK 用谁。
                    val candidates: List<Pair<String, Int>> =
                        (obj["candidates"] as? kotlinx.serialization.json.JsonArray)?.mapNotNull { el ->
                            val o = el as? kotlinx.serialization.json.JsonObject ?: return@mapNotNull null
                            val a = (o["addr"] as? kotlinx.serialization.json.JsonPrimitive)?.contentOrNull
                            val p = (o["port"] as? kotlinx.serialization.json.JsonPrimitive)?.intOrNull ?: 0
                            if (a != null && p > 0) a to p else null
                        }.orEmpty()
                    if (addr != null && token != null && port > 0) {
                        udpOfferAddr = addr
                        udpOfferPort = port
                        udpOfferToken = token
                        udpOfferCandidates = candidates.ifEmpty { listOf(addr to port) }
                        // 先把直出 Surface 显示出来（它会触发 surfaceCreated），
                        // 否则 Surface 一直是 GONE、永远拿不到，通道就起不来。
                        _udpVideoPending.value = true
                        tryStartUdpVideo()
                        // 探测 + 公网 IPv6 反向打洞最坏需要 ~3.5s，兜底回退窗口留足到 7 秒，
                        // 避免打洞尚未完成就被定时器提前销毁 Surface。
                        udpPendingFallbackJob?.cancel()
                        udpPendingFallbackJob = viewModelScope.launch {
                            delay(7000)
                            if (!_udpVideoActive.value && _udpVideoPending.value) {
                                _udpVideoPending.value = false
                                runCatching { udpDecoder?.release() }
                                udpDecoder = null
                                Log.w("UdpVideo", "UDP 通道 7s 内未起流，回退 WebRTC")
                            }
                        }
                    } else {
                        _udpVideoStatus.value = "UDP 参数无效"
                    }
                }
            }
            "display_topology" -> {
                val topo = runCatching {
                    ControlCodec.json.decodeFromJsonElement(
                        ControlCodec.DisplayTopologyDto.serializer(),
                        env.data
                    )
                }.getOrNull() ?: return
                val activeMon = topo.monitors.firstOrNull { it.index == topo.activeMonitor }
                    ?: topo.monitors.firstOrNull()
                _uiState.update {
                    it.copy(
                        activeMonitorIndex = topo.activeMonitor,
                        vddInstalled = topo.vddInstalled,
                        maxVirtualDisplays = topo.maxVirtualDisplays.coerceAtLeast(1),
                        isCreatingVirtualDisplay = false,
                        streamWidth = activeMon?.streamW ?: 1920,
                        streamHeight = activeMon?.streamH ?: 1080,
                        monitors = topo.monitors.map { m ->
                            MonitorInfo(
                                index = m.index,
                                name = m.name,
                                isPrimary = m.isPrimary,
                                isVirtual = m.isVirtual,
                                physWidth = m.physRect.w,
                                physHeight = m.physRect.h,
                                scaleFactor = m.scaleFactor
                            )
                        }
                    )
                }
            }
            "virtual_display_notice" -> {
                val notice = runCatching {
                    ControlCodec.json.decodeFromJsonElement(
                        ControlCodec.VirtualDisplayNoticeDto.serializer(),
                        env.data
                    )
                }.getOrNull() ?: return
                _uiState.update { it.copy(isCreatingVirtualDisplay = false) }
                if (notice.message.isNotBlank()) {
                    showToast(notice.message)
                }
            }
            "phone_orientation" -> {
                val obj = env.data.jsonObject
                val w = obj["width"]?.jsonPrimitive?.intOrNull ?: 0
                val h = obj["height"]?.jsonPrimitive?.intOrNull ?: 0
                if (w > 0 && h > 0) {
                    _uiState.update { st ->
                        st.copy(
                            isRemoteAndroid = true,
                            streamWidth = w,
                            streamHeight = h
                        )
                    }
                }
            }
            "phone_state" -> {
                val obj = env.data.jsonObject
                val muted = obj["phone_muted"]?.jsonPrimitive?.booleanOrNull
                if (muted != null) {
                    _uiState.update { it.copy(remotePhoneSpeakerMuted = muted) }
                }
            }
            "clipboard_sync" -> {
                val clip = runCatching {
                    ControlCodec.json.decodeFromJsonElement(
                        ControlCodec.ClipboardSyncDto.serializer(),
                        env.data
                    )
                }.getOrNull() ?: return
                if (clipboardSync.applyRemoteClipboard(clip.utf8Text, clip.hashSha256)) {
                    showToast("已同步 PC 剪贴板到手机")
                }
            }
            "host_telemetry" -> {
                val tel = runCatching {
                    ControlCodec.json.decodeFromJsonElement(
                        ControlCodec.HostTelemetryDto.serializer(),
                        env.data
                    )
                }.getOrNull() ?: return
                _uiState.update {
                    it.copy(
                        isHostLocked = tel.lockedOrUac,
                        hostComposeCursor = tel.composeCursor
                    )
                }
                if (tel.lockedOrUac) {
                    showToast("对端处于锁屏或 UAC 安全桌面（GDI 兼容模式）")
                }
            }
            "gamepad_status" -> {
                val st = runCatching {
                    ControlCodec.json.decodeFromJsonElement(
                        ControlCodec.GamepadStatusDto.serializer(),
                        env.data
                    )
                }.getOrNull() ?: return
                _uiState.update {
                    it.copy(
                        gamepadBackendAvailable = st.available,
                        gamepadStatusMessage = st.message
                    )
                }
                if (!st.available && _uiState.value.isVirtualGamepadVisible && st.message.isNotBlank()) {
                    showToast(st.message)
                }
            }
            "gamepad_rumble" -> {
                val rumble = runCatching {
                    ControlCodec.json.decodeFromJsonElement(
                        ControlCodec.GamepadRumbleDto.serializer(),
                        env.data
                    )
                }.getOrNull() ?: return
                GamepadInputTracker.applyHostRumble(
                    getApplication(),
                    rumble.largeMotor,
                    rumble.smallMotor
                )
            }
        }
    }

    private fun showToast(msg: String) {
        viewModelScope.launch {
            _uiState.update { it.copy(toastMessage = msg) }
            delay(2200)
            _uiState.update { if (it.toastMessage == msg) it.copy(toastMessage = null) else it }
        }
    }

    override fun onCleared() {
        super.onCleared()
        clipboardSync.stopListening()
        tailscale.stopAll()
        signaling.disconnect()
        rtc.release()
        eglBase.release()
    }
}
