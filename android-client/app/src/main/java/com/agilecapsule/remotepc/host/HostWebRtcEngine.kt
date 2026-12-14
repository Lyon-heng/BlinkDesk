package com.agilecapsule.remotepc.host

import android.content.Context
import android.media.projection.MediaProjection
import android.util.Log
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.jsonPrimitive
import org.webrtc.DataChannel
import org.webrtc.DefaultVideoDecoderFactory
import org.webrtc.DefaultVideoEncoderFactory
import org.webrtc.EglBase
import org.webrtc.IceCandidate
import org.webrtc.MediaConstraints
import org.webrtc.MediaStream
import org.webrtc.MediaStreamTrack
import org.webrtc.PeerConnection
import org.webrtc.PeerConnectionFactory
import org.webrtc.RtpCapabilities
import org.webrtc.RtpParameters
import org.webrtc.RtpReceiver
import org.webrtc.RtpSender
import org.webrtc.RtpTransceiver
import org.webrtc.ScreenCapturerAndroid
import org.webrtc.SdpObserver
import org.webrtc.SessionDescription
import org.webrtc.SoftwareVideoEncoderFactory
import org.webrtc.SurfaceTextureHelper
import org.webrtc.VideoCapturer
import org.webrtc.VideoCodecInfo
import org.webrtc.VideoEncoder
import org.webrtc.VideoEncoderFactory
import org.webrtc.VideoSource
import org.webrtc.VideoTrack
import java.nio.ByteBuffer
import java.nio.ByteOrder

/**
 * 安卓被控端 WebRTC 引擎（answerer + 屏幕共享）。
 *
 * 关键约束：电脑端（pc-client）只会解 H.264，所以：
 * 1. 自定义 [H264OnlyEncoderFactory]，getSupportedCodecs 只暴露 H264（及其 RTX）；
 * 2. setRemoteDescription(offer) 之后，对视频 transceiver 再 setCodecPreferences 只留 H264；
 * 这样 answer 里不会协商出 VP8/VP9，避免 PC 端黑屏。
 *
 * 数据通道由 PC 端创建，本机 onDataChannel 接收：
 * - control：可靠有序 JSON（剪贴板同步 / 文本输入）
 * - pointer：无序零重传，18 字节指针帧
 * - input：有序低重传，8 字节按键帧；onOpen 后必须回文本 "IN"
 */
class HostWebRtcEngine(
    private val context: Context,
    private val injector: InputInjector,
    private val listener: Listener
) {

    interface Listener {
        fun onAnswer(sessionId: String, sessionToken: String, sdp: String)
        fun onLocalIceCandidate(
            sessionId: String,
            sessionToken: String,
            sdpMid: String,
            sdpMLineIndex: Int,
            candidate: String
        )

        fun onRtcConnected()
        fun onRtcDisconnected(reason: String)

        /** 用户从系统浮层点了「停止共享」或系统回收了 MediaProjection。 */
        fun onProjectionStopped()
        fun onRtcError(message: String)
    }

    private val tag = "HostWebRtc"
    private val json = Json { ignoreUnknownKeys = true }

    private var eglBase: EglBase? = null
    private var factory: PeerConnectionFactory? = null

    private var peerConnection: PeerConnection? = null
    private var videoCapturer: ScreenCapturerAndroid? = null
    private var videoSource: VideoSource? = null
    private var videoTrack: VideoTrack? = null
    private var textureHelper: SurfaceTextureHelper? = null
    private var audioCapturer: HostAudioCapturer? = null
    @Volatile
    private var audioDataChannel: DataChannel? = null
    @Volatile
    private var controlDataChannel: DataChannel? = null

    /** 本次会话的 token / ICE 配置在 auth 阶段缓存，offer 到达时使用。 */
    @Volatile
    private var sessionId: String = ""

    @Volatile
    private var sessionToken: String = ""

    @Volatile
    private var iceServers: List<HostIceServer> = emptyList()

    private val iceLock = Any()
    private var remoteDescReady = false
    private val pendingRemoteIce = mutableListOf<IceCandidate>()

    @Volatile
    private var captureWidth = 1080
    @Volatile
    private var captureHeight = 2400

    /** 主动停止时忽略 MediaProjection.Callback.onStop，避免递归 stopSelf。 */
    @Volatile
    private var stoppingByUs = false

    fun setCaptureSize(width: Int, height: Int) {
        if (width > 0 && height > 0) {
            captureWidth = width
            captureHeight = height
        }
    }

    /** 运行中检测手机横竖屏变化后，实时切换 ScreenCapturerAndroid 采集分辨率并通知 PC 端自动横屏/竖屏。 */
    fun updateCaptureSize(width: Int, height: Int) {
        if (width <= 0 || height <= 0) return
        val changed = (captureWidth != width || captureHeight != height)
        captureWidth = width
        captureHeight = height
        val capturer = videoCapturer
        if (changed && capturer != null) {
            Log.i(tag, "检测到屏幕方向/分辨率变化，动态切换采集分辨率为 ${width}x${height}")
            runCatching {
                capturer.changeCaptureFormat(width, height, CAPTURE_FPS)
            }.onFailure {
                Log.w(tag, "动态切换屏幕采集分辨率失败: ${it.message}")
            }
            sendControlJson(
                """{"op":"phone_orientation","data":{"width":$width,"height":$height,"landscape":${width > height}}}"""
            )
        }
    }

    fun isCapturing(): Boolean = videoCapturer != null

    private fun sendControlJson(text: String) {
        val dc = controlDataChannel ?: return
        if (dc.state() != DataChannel.State.OPEN) return
        runCatching {
            val bytes = text.toByteArray(Charsets.UTF_8)
            dc.send(DataChannel.Buffer(ByteBuffer.wrap(bytes), false))
        }
    }

    /** 在 service 主线程调用；同一进程只初始化一次 WebRTC。 */
    fun initialize() {
        if (factory != null) return
        if (!factoryInitialized) {
            PeerConnectionFactory.initialize(
                PeerConnectionFactory.InitializationOptions.builder(context)
                    .setEnableInternalTracer(false)
                    .setFieldTrials("WebRTC-ZeroPlayoutDelay/Enabled/")
                    .createInitializationOptions()
            )
            factoryInitialized = true
        }
        val egl = EglBase.create()
        eglBase = egl
        factory = PeerConnectionFactory.builder()
            .setVideoEncoderFactory(H264OnlyEncoderFactory(egl.eglBaseContext))
            .setVideoDecoderFactory(DefaultVideoDecoderFactory(egl.eglBaseContext))
            .createPeerConnectionFactory()
    }

    /** 鉴权通过：缓存 ICE 与 token。 */
    fun onAuthorized(sessionId: String, sessionToken: String, iceServers: List<HostIceServer>) {
        this.sessionId = sessionId
        this.sessionToken = sessionToken
        this.iceServers = iceServers
    }

    /** 收到 PC 端 offer，建立 PeerConnection 并回 answer。 */
    fun handleOffer(sessionId: String, sessionToken: String, sdp: String, projectionIntent: android.content.Intent) {
        val pcFactory = factory ?: run {
            listener.onRtcError("WebRTC 尚未初始化")
            return
        }
        // 只关闭上一条 PeerConnection，保留已经启动的屏幕采集：
        // MediaProjection 的授权 token 只能消费一次，重连时不能重新 startCapture。
        val resolvedSessionId = sessionId.ifBlank { this.sessionId }
        val resolvedSessionToken = sessionToken.ifBlank { this.sessionToken }
        closePeerConnection()
        this.sessionId = resolvedSessionId
        this.sessionToken = resolvedSessionToken

        val iceList = iceServers.mapNotNull { server ->
            runCatching {
                val builder = PeerConnection.IceServer.builder(server.urls)
                if (!server.username.isNullOrEmpty()) builder.setUsername(server.username)
                if (!server.credential.isNullOrEmpty()) builder.setPassword(server.credential)
                builder.createIceServer()
            }.getOrNull()
        }

        val rtcConfig = PeerConnection.RTCConfiguration(iceList).apply {
            sdpSemantics = PeerConnection.SdpSemantics.UNIFIED_PLAN
            bundlePolicy = PeerConnection.BundlePolicy.MAXBUNDLE
            rtcpMuxPolicy = PeerConnection.RtcpMuxPolicy.REQUIRE
            iceTransportsType = PeerConnection.IceTransportsType.ALL
            continualGatheringPolicy = PeerConnection.ContinualGatheringPolicy.GATHER_CONTINUALLY
            enableDscp = true
        }

        val pc = pcFactory.createPeerConnection(rtcConfig, object : PeerConnection.Observer {
            override fun onSignalingChange(state: PeerConnection.SignalingState) {}

            override fun onIceConnectionChange(state: PeerConnection.IceConnectionState) {
                when (state) {
                    PeerConnection.IceConnectionState.CONNECTED,
                    PeerConnection.IceConnectionState.COMPLETED -> listener.onRtcConnected()

                    PeerConnection.IceConnectionState.DISCONNECTED,
                    PeerConnection.IceConnectionState.FAILED,
                    PeerConnection.IceConnectionState.CLOSED ->
                        listener.onRtcDisconnected("ICE $state")

                    else -> {}
                }
            }

            override fun onIceConnectionReceivingChange(receiving: Boolean) {}
            override fun onIceGatheringChange(state: PeerConnection.IceGatheringState) {}

            override fun onIceCandidate(candidate: IceCandidate) {
                val sid = this@HostWebRtcEngine.sessionId
                if (sid.isBlank()) return
                listener.onLocalIceCandidate(
                    sessionId = sid,
                    sessionToken = this@HostWebRtcEngine.sessionToken,
                    sdpMid = candidate.sdpMid ?: "0",
                    sdpMLineIndex = candidate.sdpMLineIndex,
                    candidate = candidate.sdp
                )
            }

            override fun onIceCandidatesRemoved(candidates: Array<out IceCandidate>) {}
            override fun onAddStream(stream: MediaStream) {}
            override fun onRemoveStream(stream: MediaStream) {}

            override fun onDataChannel(dc: DataChannel) {
                when (dc.label()) {
                    "control" -> attachControlChannel(dc)
                    "pointer" -> attachPointerChannel(dc)
                    "input" -> attachInputChannel(dc)
                    "audio" -> attachAudioChannel(dc)
                    else -> Log.w(tag, "忽略未知数据通道: ${dc.label()}")
                }
            }

            override fun onRenegotiationNeeded() {}
            override fun onAddTrack(receiver: RtpReceiver, mediaStreams: Array<out MediaStream>) {}
        }) ?: run {
            listener.onRtcError("无法创建 PeerConnection")
            return
        }
        peerConnection = pc

        synchronized(iceLock) {
            remoteDescReady = false
            pendingRemoteIce.clear()
        }
        val offer = SessionDescription(SessionDescription.Type.OFFER, sdp)
        pc.setRemoteDescription(object : SdpAdapter() {
            override fun onSetFailure(error: String) {
                listener.onRtcError("设置远端 Offer 失败: $error")
            }

            override fun onSetSuccess() {
                val queued = synchronized(iceLock) {
                    remoteDescReady = true
                    val copy = pendingRemoteIce.toList()
                    pendingRemoteIce.clear()
                    copy
                }
                queued.forEach { cand ->
                    runCatching { pc.addIceCandidate(cand) }
                }
                startCaptureAndAnswer(pc, pcFactory, projectionIntent)
            }
        }, offer)
    }

    fun addRemoteIceCandidate(sdpMid: String, sdpMLineIndex: Int, candidate: String) {
        val ice = IceCandidate(sdpMid, sdpMLineIndex, candidate)
        val applyNow = synchronized(iceLock) {
            if (remoteDescReady) {
                true
            } else {
                pendingRemoteIce.add(ice)
                false
            }
        }
        if (applyNow) {
            runCatching { peerConnection?.addIceCandidate(ice) }
        }
    }

    /** 启动屏幕采集、添加视频轨并生成只含 H264 的 answer。 */
    private fun startCaptureAndAnswer(
        pc: PeerConnection,
        pcFactory: PeerConnectionFactory,
        projectionIntent: android.content.Intent
    ) {
        try {
            val h264Caps = h264Capabilities(pcFactory)
            // offer 里的视频 transceiver 已经由 setRemoteDescription 创建；先锁定 H264。
            pc.transceivers
                .firstOrNull { it.mediaType == MediaStreamTrack.MediaType.MEDIA_TYPE_VIDEO }
                ?.let { if (h264Caps.isNotEmpty()) it.setCodecPreferences(h264Caps) }

            val track = ensureScreenTrack(pcFactory, projectionIntent)
            if (track == null) {
                listener.onRtcError("屏幕采集启动失败")
                return
            }

            // 直接复用远端 offer 里的视频 transceiver，避免 addTrack 另开一条 m-line 导致 answer 缺失视频。
            val videoTransceiver = pc.transceivers
                .firstOrNull { it.mediaType == MediaStreamTrack.MediaType.MEDIA_TYPE_VIDEO }
            val sender: RtpSender = if (videoTransceiver != null) {
                videoTransceiver.sender.setTrack(track, false)
                runCatching { videoTransceiver.sender.streams = listOf("screen") }
                videoTransceiver.setDirection(RtpTransceiver.RtpTransceiverDirection.SEND_ONLY)
                videoTransceiver.sender
            } else {
                pc.addTrack(track, listOf("screen"))
            }
            applyEncoderParams(sender)

            // 对实际发送视频的 transceiver 再锁一次 H264。
            pc.transceivers
                .firstOrNull { it.sender.track() === track }
                ?.let { if (h264Caps.isNotEmpty()) it.setCodecPreferences(h264Caps) }

            pc.createAnswer(object : SdpAdapter() {
                override fun onCreateSuccess(answer: SessionDescription) {
                    val boostedSdp = boostH264SdpBitrate(
                        answer.description,
                        startKbps = 6000,
                        minKbps = 3000,
                        maxKbps = 14000
                    )
                    val boostedAnswer = SessionDescription(answer.type, boostedSdp)
                    pc.setLocalDescription(object : SdpAdapter() {
                        override fun onSetSuccess() {
                            val sid = sessionId
                            if (sid.isNotBlank()) {
                                listener.onAnswer(sid, sessionToken, boostedAnswer.description)
                            }
                        }

                        override fun onSetFailure(error: String) {
                            listener.onRtcError("设置本地 Answer 失败: $error")
                        }
                    }, boostedAnswer)
                }

                override fun onCreateFailure(error: String) {
                    listener.onRtcError("创建 Answer 失败: $error")
                }
            }, MediaConstraints())
        } catch (t: Throwable) {
            Log.e(tag, "startCaptureAndAnswer failed", t)
            listener.onRtcError("启动屏幕采集失败: ${t.message ?: t.javaClass.simpleName}")
        }
    }

    /** 首次使用投影 token 启动采集；重连时直接复用已有 videoTrack。 */
    private fun ensureScreenTrack(
        pcFactory: PeerConnectionFactory,
        projectionIntent: android.content.Intent
    ): VideoTrack? {
        videoTrack?.let { return it }
        val helper = SurfaceTextureHelper.create("HostScreenCapture", eglBase?.eglBaseContext)
        textureHelper = helper
        // 使用 isScreencast=false（常规流畅视频模式），避开 libwebrtc kScreensharing 模式下
        // 把基础时间层锁在 5fps、并在码率未爬坡前激进丢帧的限制；清晰度由 MAINTAIN_RESOLUTION 保底。
        val source = pcFactory.createVideoSource(false)
        videoSource = source
        val capturer = ScreenCapturerAndroid(projectionIntent, projectionCallback)
        capturer.initialize(helper, context, source.capturerObserver)
        capturer.startCapture(captureWidth, captureHeight, CAPTURE_FPS)
        videoCapturer = capturer
        // 若 audio DataChannel 已经就绪，立刻启动系统内录声音
        tryStartAudioCapture()
        val track = pcFactory.createVideoTrack("screen0", source)
        videoTrack = track
        return track
    }

    /** 只暴露 H264 的视频能力（含 RTX），用于 setCodecPreferences。 */
    private fun h264Capabilities(pcFactory: PeerConnectionFactory): List<RtpCapabilities.CodecCapability> {
        val codecs = pcFactory
            .getRtpSenderCapabilities(MediaStreamTrack.MediaType.MEDIA_TYPE_VIDEO)
            .codecs
        val h264 = codecs.filter { it.name.equals("H264", ignoreCase = true) }
        val h264Payloads = h264.mapNotNull { it.preferredPayloadType }.toSet()
        val rtx = codecs.filter {
            it.name.equals("rtx", ignoreCase = true) &&
                it.parameters?.get("apt")?.toIntOrNull()?.let { apt -> apt in h264Payloads } == true
        }
        return h264 + rtx
    }

    private fun applyEncoderParams(sender: RtpSender) {
        runCatching {
            val params: RtpParameters = sender.parameters
            // 优先锁定高帧率，配合硬件 MediaCodec 零拷贝 H.264 编码与 3~14Mbps 充足码率，
            // 滑动、游戏与动画期间稳定维持 60fps 顺滑响应。
            params.degradationPreference = RtpParameters.DegradationPreference.MAINTAIN_FRAMERATE
            params.encodings.forEach { encoding ->
                encoding.minBitrateBps = MIN_BITRATE_BPS
                encoding.maxBitrateBps = MAX_BITRATE_BPS
                encoding.maxFramerate = CAPTURE_FPS
            }
            sender.setParameters(params)
        }
    }

    /** 往 H.264 的 a=fmtp 行注入 x-google-start/min/max-bitrate，避免开播前 5~10 秒被 GCC 300kbps 慢启动拖低帧率。 */
    private fun boostH264SdpBitrate(
        sdp: String,
        startKbps: Int,
        minKbps: Int,
        maxKbps: Int
    ): String {
        val lines = sdp.split("\r\n")
        val h264Pts = mutableSetOf<String>()
        val rtpmapRegex = Regex("""^a=rtpmap:(\d+)\s+H264/90000""", RegexOption.IGNORE_CASE)
        for (line in lines) {
            rtpmapRegex.find(line)?.groupValues?.getOrNull(1)?.let { h264Pts.add(it) }
        }
        if (h264Pts.isEmpty()) return sdp
        val extra = "x-google-start-bitrate=$startKbps;x-google-min-bitrate=$minKbps;x-google-max-bitrate=$maxKbps"
        val out = ArrayList<String>(lines.size)
        for (line in lines) {
            var updated = line
            if (line.startsWith("a=fmtp:")) {
                val pt = line.substringAfter("a=fmtp:").substringBefore(' ').trim()
                if (pt in h264Pts && !line.contains("x-google-start-bitrate")) {
                    updated = if (line.endsWith(";")) "$line$extra" else "$line;$extra"
                }
            }
            out.add(updated)
        }
        return out.joinToString("\r\n")
    }

    private val projectionCallback = object : MediaProjection.Callback() {
        override fun onStop() {
            if (!stoppingByUs) {
                listener.onProjectionStopped()
            }
        }
    }

    private fun attachControlChannel(dc: DataChannel) {
        controlDataChannel = dc
        injector.onPhoneMuteChanged = { muted, beforeVol, afterVol, streamMuted, err ->
            val safeErr = err.replace("\\", "\\\\").replace("\"", "\\\"")
            sendControlJson(
                """{"op":"phone_state","data":{"phone_muted":$muted,"before_vol":$beforeVol,"vol":$afterVol,"stream_muted":$streamMuted,"err":"$safeErr"}}"""
            )
        }
        dc.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) {}
            override fun onStateChange() {
                if (dc.state() == DataChannel.State.OPEN) {
                    val w = captureWidth
                    val h = captureHeight
                    sendControlJson(
                        """{"op":"phone_orientation","data":{"width":$w,"height":$h,"landscape":${w > h}}}"""
                    )
                    sendControlJson(
                        """{"op":"phone_state","data":{"phone_muted":${injector.isPhoneMutedForPc()}}}"""
                    )
                }
            }
            override fun onMessage(buffer: DataChannel.Buffer) {
                val bytes = readBytes(buffer)
                if (!buffer.binary || (bytes.isNotEmpty() && bytes[0] == '{'.code.toByte())) {
                    handleControlJson(String(bytes, Charsets.UTF_8))
                } else {
                    handleBinaryFrame(bytes)
                }
            }
        })
    }

    private fun attachPointerChannel(dc: DataChannel) {
        dc.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) {}
            override fun onStateChange() {}
            override fun onMessage(buffer: DataChannel.Buffer) {
                if (buffer.binary) handleBinaryFrame(readBytes(buffer))
            }
        })
    }

    private fun attachAudioChannel(dc: DataChannel) {
        audioDataChannel = dc
        audioCapturer?.attachChannel(dc)
        dc.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) {}
            override fun onStateChange() {
                if (dc.state() == DataChannel.State.OPEN) {
                    tryStartAudioCapture()
                }
            }
            override fun onMessage(buffer: DataChannel.Buffer) {}
        })
        if (dc.state() == DataChannel.State.OPEN) {
            tryStartAudioCapture()
        }
    }

    private fun tryStartAudioCapture() {
        val dc = audioDataChannel ?: return
        val projection = runCatching { videoCapturer?.mediaProjection }.getOrNull() ?: return
        val cap = audioCapturer ?: HostAudioCapturer(context).also { audioCapturer = it }
        cap.attachChannel(dc)
        cap.start(projection)
    }

    private fun attachInputChannel(dc: DataChannel) {
        var announced = false
        dc.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) {}

            override fun onStateChange() {
                // PC 端需要收到 "IN" 才把键盘/点击帧切到本通道。
                if (!announced && dc.state() == DataChannel.State.OPEN) {
                    announced = true
                    runCatching {
                        dc.send(DataChannel.Buffer(ByteBuffer.wrap("IN".toByteArray(Charsets.UTF_8)), false))
                    }
                }
            }

            override fun onMessage(buffer: DataChannel.Buffer) {
                if (buffer.binary) handleBinaryFrame(readBytes(buffer))
            }
        })
    }

    private fun readBytes(buffer: DataChannel.Buffer): ByteArray {
        val bytes = ByteArray(buffer.data.remaining())
        buffer.data.get(bytes)
        return bytes
    }

    private fun handleBinaryFrame(bytes: ByteArray) {
        if (bytes.isEmpty()) return
        when (bytes[0].toInt() and 0xFF) {
            POINTER_MAGIC -> decodePointerFrame(bytes)
            KEY_MAGIC -> decodeKeyFrame(bytes)
        }
    }

    /** 18 字节指针帧：magic/action/button/monitor/f32 normX/f32 normY/i16 wheel/u32 seq。 */
    private fun decodePointerFrame(bytes: ByteArray) {
        if (bytes.size < POINTER_FRAME_LEN) return
        val buffer = ByteBuffer.wrap(bytes).order(ByteOrder.BIG_ENDIAN)
        val action = bytes[1].toInt() and 0xFF
        val button = bytes[2].toInt() and 0xFF
        val normX = buffer.getFloat(4)
        val normY = buffer.getFloat(8)
        val wheelDelta = buffer.getShort(12).toInt()
        injector.onPointerFrame(action, button, normX, normY, wheelDelta)
    }

    /** 8 字节按键帧：magic/isDown/isExtended/modifiers/u16 vkCode/u16 scanCode。 */
    private fun decodeKeyFrame(bytes: ByteArray) {
        if (bytes.size < KEY_FRAME_LEN) return
        val isDown = bytes[1].toInt() != 0
        val modifiers = bytes[3].toInt() and 0xFF
        val vkCode = ((bytes[4].toInt() and 0xFF) shl 8) or (bytes[5].toInt() and 0xFF)
        injector.onKeyFrame(isDown, modifiers, vkCode)
    }

    /**
     * control 通道 JSON。PC 端当前外壳是 `{"op":"clipboard_sync","seq":...,"data":{...}}`，
     * 需求文档给出的兼容形态是 `{"type":"clipboard_sync","data":{"utf8_text":...}}`，两者都接受。
     */
    private fun handleControlJson(text: String) {
        if (text.startsWith("IN")) return
        val obj = runCatching { json.parseToJsonElement(text) as? JsonObject }.getOrNull() ?: return
        val op = obj["type"]?.jsonPrimitive?.contentOrNull
            ?: obj["op"]?.jsonPrimitive?.contentOrNull
            ?: return
        val data = obj["data"] as? JsonObject
        when (op) {
            "clipboard_sync" -> {
                val textValue = data?.get("utf8_text")?.jsonPrimitive?.contentOrNull
                if (textValue != null) injector.applyRemoteClipboard(textValue)
            }

            "text_input" -> {
                val textValue = data?.get("text")?.jsonPrimitive?.contentOrNull
                if (!textValue.isNullOrEmpty()) injector.insertText(textValue)
            }

            "android_action" -> {
                val action = data?.get("action")?.jsonPrimitive?.contentOrNull
                if (!action.isNullOrEmpty()) injector.performAction(action)
            }
        }
    }

    /** 只关闭 PeerConnection，保留屏幕采集与 MediaProjection，便于电脑端重连时复用授权。 */
    fun closePeerConnection() {
        injector.cancelActiveTouch()
        injector.restorePhoneVolumeIfMuted()
        injector.onPhoneMuteChanged = null
        runCatching { audioCapturer?.stop() }
        audioCapturer = null
        audioDataChannel = null
        controlDataChannel = null
        peerConnection?.let { pc ->
            runCatching { pc.close() }
            runCatching { pc.dispose() }
        }
        peerConnection = null
        synchronized(iceLock) {
            remoteDescReady = false
            pendingRemoteIce.clear()
        }
        sessionId = ""
        sessionToken = ""
    }

    /** 完整停止：关闭连接并释放录屏资源（MediaProjection.stop）。 */
    fun stopSession() {
        stoppingByUs = true
        closePeerConnection()

        val capturer = videoCapturer
        videoCapturer = null
        val projection = runCatching { capturer?.mediaProjection }.getOrNull()
        runCatching { capturer?.stopCapture() }
        runCatching { capturer?.dispose() }
        runCatching { projection?.stop() }

        videoTrack?.let { runCatching { it.dispose() } }
        videoTrack = null
        videoSource?.let { runCatching { it.dispose() } }
        videoSource = null
        textureHelper?.let { runCatching { it.dispose() } }
        textureHelper = null
        stoppingByUs = false
    }

    fun release() {
        stopSession()
        factory?.let { runCatching { it.dispose() } }
        factory = null
        eglBase?.let { runCatching { it.release() } }
        eglBase = null
    }

    private open class SdpAdapter : SdpObserver {
        override fun onCreateSuccess(sdp: SessionDescription) {}
        override fun onSetSuccess() {}
        override fun onCreateFailure(error: String) {}
        override fun onSetFailure(error: String) {}
    }

    companion object {
        private const val CAPTURE_FPS = 60
        private const val MIN_BITRATE_BPS = 3_000_000
        private const val MAX_BITRATE_BPS = 14_000_000
        private const val POINTER_MAGIC = 0x01
        private const val KEY_MAGIC = 0x02
        private const val POINTER_FRAME_LEN = 18
        private const val KEY_FRAME_LEN = 8

        @Volatile
        private var factoryInitialized = false
    }
}

/**
 * 只保留 H.264 的视频编码工厂。
 *
 * 优先走 Android 硬件 MediaCodec 零拷贝 Surface H.264 编码（Constrained Baseline 无 B 帧，
 * 配合 16 像素对齐分辨率既避免高通/联发科 stride 花屏，又比软件 OpenH264 帧率高 2~3 倍、延迟直降），
 * 仅在硬件编码器不可用时回退软件编码器。
 */
class H264OnlyEncoderFactory(eglContext: EglBase.Context) : VideoEncoderFactory {

    // enableH264HighProfile=false 强制 Constrained Baseline（零 B 帧重排延迟，兼容 PC MF/OpenH264 与 Android MediaCodec）
    private val delegate = DefaultVideoEncoderFactory(eglContext, true, false)
    private val software = SoftwareVideoEncoderFactory()

    override fun createEncoder(info: VideoCodecInfo): VideoEncoder? {
        if (!info.name.equals("H264", ignoreCase = true)) return null
        // 优先硬件 MediaCodec 零拷贝编码以稳定跑满 60fps，不可用时再回退软件编码
        return delegate.createEncoder(info) ?: software.createEncoder(info)
    }

    override fun getSupportedCodecs(): Array<VideoCodecInfo> {
        val all = delegate.supportedCodecs + software.supportedCodecs
        val h264 = all.filter { it.name.equals("H264", ignoreCase = true) }
            .distinctBy { it.payload }
        val h264Payloads = h264.map { it.payload }.toSet()
        val rtx = all.filter { info ->
            if (!info.name.equals("rtx", ignoreCase = true)) return@filter false
            val apt = info.params["apt"]?.toIntOrNull()
            apt != null && apt in h264Payloads
        }.distinctBy { it.payload }
        return (h264 + rtx).toTypedArray()
    }
}
