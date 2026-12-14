package com.agilecapsule.remotepc.webrtc

import android.content.Context
import android.media.AudioAttributes
import android.net.wifi.WifiManager
import android.os.Build
import com.agilecapsule.remotepc.contract.AppSettings
import com.agilecapsule.remotepc.contract.AuthSessionContext
import com.agilecapsule.remotepc.contract.IceLinkMode
import com.agilecapsule.remotepc.contract.RtcEngine
import com.agilecapsule.remotepc.contract.RtcEngineListener
import com.agilecapsule.remotepc.protocol.ControlCodec
import org.webrtc.AudioTrack
import org.webrtc.DataChannel
import org.webrtc.DefaultVideoEncoderFactory
import org.webrtc.EglBase
import org.webrtc.IceCandidate
import org.webrtc.MediaConstraints
import org.webrtc.MediaStream
import org.webrtc.MediaStreamTrack
import org.webrtc.PeerConnection
import org.webrtc.PeerConnectionFactory
import org.webrtc.RtpReceiver
import org.webrtc.RtpTransceiver
import org.webrtc.SdpObserver
import org.webrtc.SessionDescription
import org.webrtc.VideoTrack
import org.webrtc.audio.JavaAudioDeviceModule
import java.nio.ByteBuffer
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService
import java.util.concurrent.TimeUnit

class WebRtcEngineImpl(
    private val appContext: Context
) : RtcEngine {

    private var factory: PeerConnectionFactory? = null
    private var audioDeviceModule: JavaAudioDeviceModule? = null
    private var peerConnection: PeerConnection? = null
    private var remoteAudioTrack: AudioTrack? = null
    private var controlDc: DataChannel? = null
    private var pointerDc: DataChannel? = null
    private var inputDc: DataChannel? = null
    private var audioDc: DataChannel? = null
    private val phoneAudioPlayer = RemotePhoneAudioPlayer()
    @Volatile
    private var remoteAudioMuted: Boolean = false
    @Volatile
    private var inputDcVerified: Boolean = false
    private val remoteIceLock = Any()
    private var remoteAnswerApplied: Boolean = false
    private val pendingRemoteIce = mutableListOf<IceCandidate>()
    private var listener: RtcEngineListener? = null
    private var statsExecutor: ScheduledExecutorService? = null
    private var wifiLock: WifiManager.WifiLock? = null
    private var lastFramesDecoded: Long = 0
    private var lastFramesDropped: Long = 0
    private var lastPacketsReceived: Long = 0
    private var lastPacketsLost: Long = 0
    private var lastBytesReceived: Long = 0
    private var lastJbDelaySec: Double = 0.0
    private var lastJbEmittedCount: Double = 0.0
    // jitterBufferTargetDelay / jitterBufferMinimumDelay 在 libwebrtc 里是累计值（秒×帧数），
    // 直接用会把历史累加当成"当前目标"，所以这里同样按窗口取差值再除以 emitted 帧数。
    private var lastJbTargetSec: Double = 0.0
    private var lastJbMinSec: Double = 0.0
    private var lastJbFlushCount: Long = 0L
    private var lastTotalDecodeSec: Double = 0.0
    private var lastStatsTimeNs: Long = 0L
    private var lastKeyframeRequestMs: Long = 0
    private var consecutiveHeavyDropWindows: Int = 0
    private var lastLoggedPairSummary: String = ""

    override fun initialize(eglContext: EglBase.Context, listener: RtcEngineListener) {
        this.listener = listener

        // 视频 jitter buffer 的 field trial 注入点：必须早于 PeerConnectionFactory.builder()，
        // native 只在初始化时读一次，之后再改无效（需 force-stop 重启进程）。
        val fieldTrials = resolveVideoFieldTrials(appContext)
        PeerConnectionFactory.initialize(
            PeerConnectionFactory.InitializationOptions.builder(appContext)
                .setEnableInternalTracer(false)
                .apply { if (fieldTrials.isNotEmpty()) setFieldTrials(fieldTrials) }
                .createInitializationOptions()
        )
        android.util.Log.i(
            "AgileCapsule/WebRTC",
            "video jb field trials = ${fieldTrials.ifEmpty { "<none>" }}"
        )

        // Use media playback attributes (USAGE_MEDIA) + low-latency stereo output instead of
        // voice-call earpiece routing, without requesting microphone permissions.
        val audioAttributes = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
            .build()
        val adm = JavaAudioDeviceModule.builder(appContext)
            .setAudioAttributes(audioAttributes)
            .setUseHardwareAcousticEchoCanceler(false)
            .setUseHardwareNoiseSuppressor(false)
            .setUseStereoOutput(true)
            .setUseLowLatency(true)
            .setOutputSampleRate(48000)
            .createAudioDeviceModule()
        audioDeviceModule = adm

        val decoderFactory = HevcCapableDecoderFactory(eglContext)
        val encoderFactory = DefaultVideoEncoderFactory(eglContext, true, true)

        factory = PeerConnectionFactory.builder()
            .setAudioDeviceModule(adm)
            .setVideoDecoderFactory(decoderFactory)
            .setVideoEncoderFactory(encoderFactory)
            .createPeerConnectionFactory()
    }

    override fun startSession(ctx: AuthSessionContext, settings: AppSettings) {
        val pcFactory = factory ?: error("RtcEngine not initialized")
        stopSession()
        lastFramesDecoded = 0
        lastFramesDropped = 0
        lastPacketsReceived = 0
        lastPacketsLost = 0
        lastBytesReceived = 0
        lastJbDelaySec = 0.0
        lastJbEmittedCount = 0.0
        lastJbTargetSec = 0.0
        lastJbMinSec = 0.0
        lastJbFlushCount = 0L
        lastTotalDecodeSec = 0.0
        lastStatsTimeNs = 0L
        lastKeyframeRequestMs = 0
        consecutiveHeavyDropWindows = 0
        lastLoggedPairSummary = ""
        acquireLowLatencyWifiLock()

        val iceList = ctx.iceServers.flatMap { srv ->
            var filteredUrls = if (ctx.localTurnPort > 0) {
                srv.urls.filterNot { it.contains("127.0.0.1:3478") || it.contains("localhost:3478") }
            } else {
                srv.urls
            }
            if (!ctx.allowRelay) {
                filteredUrls = filteredUrls.filterNot {
                    it.startsWith("turn:", ignoreCase = true) || it.startsWith("turns:", ignoreCase = true)
                }
            }
            if (filteredUrls.isEmpty()) {
                emptyList()
            } else {
                val builder = PeerConnection.IceServer.builder(filteredUrls)
                if (!srv.username.isNullOrEmpty()) builder.setUsername(srv.username)
                if (!srv.credential.isNullOrEmpty()) builder.setPassword(srv.credential)
                listOf(builder.createIceServer())
            }
        }.toMutableList()

        // Inject local Tailscale loopback TURN tunnel when connecting via embedded tsnet
        if (ctx.localTurnPort > 0 && ctx.allowRelay) {
            val turnAuth = ctx.iceServers.firstOrNull { srv ->
                srv.urls.any { it.startsWith("turn:", ignoreCase = true) || it.startsWith("turns:", ignoreCase = true) } &&
                    !srv.username.isNullOrEmpty() && !srv.credential.isNullOrEmpty()
            } ?: ctx.iceServers.firstOrNull { !it.username.isNullOrEmpty() && !it.credential.isNullOrEmpty() }

            val tsTurnBuilder = PeerConnection.IceServer.builder(
                "turn:127.0.0.1:${ctx.localTurnPort}?transport=udp"
            )
            if (turnAuth != null) {
                tsTurnBuilder.setUsername(turnAuth.username)
                tsTurnBuilder.setPassword(turnAuth.credential)
            }
            iceList.add(tsTurnBuilder.createIceServer())
        }

        // Append user-configured custom TURN server from SettingsScreen if provided
        if (settings.customTurnUrl.isNotBlank() && ctx.allowRelay) {
            val customBuilder = PeerConnection.IceServer.builder(settings.customTurnUrl.trim())
            if (settings.customTurnUser.isNotBlank()) customBuilder.setUsername(settings.customTurnUser.trim())
            if (settings.customTurnPass.isNotBlank()) customBuilder.setPassword(settings.customTurnPass)
            iceList.add(customBuilder.createIceServer())
        }

        val hasTurn = iceList.any { srv ->
            srv.urls.any { it.startsWith("turn:", ignoreCase = true) || it.startsWith("turns:", ignoreCase = true) }
        }
        val rtcCfg = PeerConnection.RTCConfiguration(iceList).apply {
            // 「公网连接」且存在可用 TURN 时才强制中继；纯局域网手机直连无 TURN 时必须走 ALL。
            iceTransportsType = if (ctx.forceRelay && hasTurn) {
                PeerConnection.IceTransportsType.RELAY
            } else {
                PeerConnection.IceTransportsType.ALL
            }
            bundlePolicy = PeerConnection.BundlePolicy.MAXBUNDLE
            rtcpMuxPolicy = PeerConnection.RtcpMuxPolicy.REQUIRE
            sdpSemantics = PeerConnection.SdpSemantics.UNIFIED_PLAN
            continualGatheringPolicy = PeerConnection.ContinualGatheringPolicy.GATHER_CONTINUALLY
            iceCandidatePoolSize = 2
            enableDscp = true
        }

        val pc = pcFactory.createPeerConnection(rtcCfg, object : PeerConnection.Observer {
            override fun onSignalingChange(state: PeerConnection.SignalingState) {}

            override fun onIceConnectionChange(state: PeerConnection.IceConnectionState) {
                when (state) {
                    PeerConnection.IceConnectionState.CHECKING ->
                        listener?.onIceLinkModeChanged(IceLinkMode.CONNECTING)
                    PeerConnection.IceConnectionState.DISCONNECTED,
                    PeerConnection.IceConnectionState.FAILED,
                    PeerConnection.IceConnectionState.CLOSED -> {
                        listener?.onIceLinkModeChanged(IceLinkMode.DISCONNECTED)
                        if (state == PeerConnection.IceConnectionState.FAILED) {
                            listener?.onRtcError("ICE 连接失败，准备触发自动重连")
                        }
                    }
                    else -> {}
                }
            }

            override fun onIceConnectionReceivingChange(receiving: Boolean) {}
            override fun onIceGatheringChange(state: PeerConnection.IceGatheringState) {}

            override fun onIceCandidate(candidate: IceCandidate) {
                if (settings.preferIpv6 && candidate.sdp.contains(":")) {
                    // Prioritize IPv6 candidates by forwarding immediately
                    listener?.onLocalIceCandidateGenerated(
                        candidate.sdpMid ?: "0",
                        candidate.sdpMLineIndex,
                        candidate.sdp
                    )
                    return
                }
                listener?.onLocalIceCandidateGenerated(
                    candidate.sdpMid ?: "0",
                    candidate.sdpMLineIndex,
                    candidate.sdp
                )
            }

            override fun onIceCandidatesRemoved(candidates: Array<out IceCandidate>) {}
            override fun onAddStream(stream: MediaStream) {}
            override fun onRemoveStream(stream: MediaStream) {}
            override fun onDataChannel(dc: DataChannel) {}
            override fun onRenegotiationNeeded() {}

            private var deliveredVideoTrackId: String? = null

            private fun handleIncomingTrack(track: MediaStreamTrack?) {
                when (track) {
                    is VideoTrack -> {
                        if (deliveredVideoTrackId == track.id()) return
                        deliveredVideoTrackId = track.id()
                        listener?.onRemoteVideoTrackReady(track)
                    }
                    is AudioTrack -> {
                        track.setEnabled(!remoteAudioMuted)
                        track.setVolume(if (remoteAudioMuted) 0.0 else 1.0)
                        remoteAudioTrack = track
                    }
                }
            }

            override fun onAddTrack(receiver: RtpReceiver, mediaStreams: Array<out MediaStream>) {
                handleIncomingTrack(receiver.track())
            }

            override fun onTrack(transceiver: RtpTransceiver) {
                handleIncomingTrack(transceiver.receiver?.track())
            }
        }) ?: run {
            listener?.onRtcError("无法创建 PeerConnection")
            return
        }

        peerConnection = pc

        val dcInit = DataChannel.Init().apply {
            ordered = true
            maxRetransmits = -1
        }
        val dc = pc.createDataChannel("control", dcInit)
        controlDc = dc

        // Unreliable unordered channel for high-frequency pointer MOVE events (prevents SCTP HoL lag)
        val ptrInit = DataChannel.Init().apply {
            ordered = false
            maxRetransmits = 0
        }
        pointerDc = pc.createDataChannel("pointer", ptrInit)

        // Dedicated ordered low-retransmit channel for keyboard & click events so stats/clipboard JSON never HoL-blocks keys
        val inputInit = DataChannel.Init().apply {
            ordered = true
            maxRetransmits = 3
        }
        inputDcVerified = false
        val inDc = pc.createDataChannel("input", inputInit)
        inDc.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) {}
            override fun onStateChange() {
                if (inDc.state() == DataChannel.State.CLOSED) {
                    inputDcVerified = false
                }
            }

            override fun onMessage(buffer: DataChannel.Buffer) {
                inputDcVerified = true
                if (buffer.binary) {
                    val bytes = ByteArray(buffer.data.remaining())
                    buffer.data.get(bytes)
                    ControlCodec.decodeCursorState(bytes)?.let { frame ->
                        listener?.onHostCursorState(frame)
                    }
                }
            }
        })
        inputDc = inDc

        // 手机控手机音频通道：接收被控手机内录的 48kHz Stereo IMA-ADPCM / PCM16 帧并实时播放
        val audioInit = DataChannel.Init().apply {
            ordered = false
            maxRetransmits = 0
        }
        val auDc = pc.createDataChannel("audio", audioInit)
        auDc.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) {}
            override fun onStateChange() {}
            override fun onMessage(buffer: DataChannel.Buffer) {
                if (!buffer.binary) return
                val bytes = ByteArray(buffer.data.remaining())
                buffer.data.get(bytes)
                phoneAudioPlayer.feedPacket(bytes)
            }
        })
        audioDc = auDc
        phoneAudioPlayer.setMuted(remoteAudioMuted)

        dc.registerObserver(object : DataChannel.Observer {
            override fun onBufferedAmountChange(previousAmount: Long) {}
            override fun onStateChange() {
                when (dc.state()) {
                    DataChannel.State.OPEN -> listener?.onDataChannelOpen()
                    DataChannel.State.CLOSED -> listener?.onDataChannelClosed()
                    else -> {}
                }
            }

            override fun onMessage(buffer: DataChannel.Buffer) {
                val bytes = ByteArray(buffer.data.remaining())
                buffer.data.get(bytes)
                if (!buffer.binary) {
                    listener?.onControlJsonMessage(String(bytes, Charsets.UTF_8))
                } else {
                    ControlCodec.decodeCursorState(bytes)?.let { frame ->
                        listener?.onHostCursorState(frame)
                    }
                }
            }
        })

        val transceiver = pc.addTransceiver(
            MediaStreamTrack.MediaType.MEDIA_TYPE_VIDEO,
            RtpTransceiver.RtpTransceiverInit(RtpTransceiver.RtpTransceiverDirection.RECV_ONLY)
        )
        val caps = pcFactory.getRtpReceiverCapabilities(MediaStreamTrack.MediaType.MEDIA_TYPE_VIDEO)
        val sortedCodecs = caps.codecs
            .filterNot {
                it.name.equals("H265", ignoreCase = true) || it.name.equals("HEVC", ignoreCase = true)
            }
            .sortedBy { codec ->
                if (codec.name.equals("H264", ignoreCase = true)) 0 else 1
            }
        if (sortedCodecs.isNotEmpty()) {
            transceiver.setCodecPreferences(sortedCodecs)
        }

        val audioTransceiver = pc.addTransceiver(
            MediaStreamTrack.MediaType.MEDIA_TYPE_AUDIO,
            RtpTransceiver.RtpTransceiverInit(RtpTransceiver.RtpTransceiverDirection.RECV_ONLY)
        )
        val audioCaps = pcFactory.getRtpReceiverCapabilities(MediaStreamTrack.MediaType.MEDIA_TYPE_AUDIO)
        val sortedAudioCodecs = audioCaps.codecs.sortedBy { codec ->
            if (codec.name.equals("opus", ignoreCase = true)) 0 else 1
        }
        if (sortedAudioCodecs.isNotEmpty()) {
            audioTransceiver.setCodecPreferences(sortedAudioCodecs)
        }

        createAndSendOffer(pc, iceRestart = false)
        startStatsPolling(pc)
    }

    override fun applyRemoteAnswer(sdp: String) {
        val pc = peerConnection ?: return
        val desc = SessionDescription(SessionDescription.Type.ANSWER, sdp)
        pc.setRemoteDescription(object : NoopSdpObserver() {
            override fun onSetSuccess() {
                val queued = synchronized(remoteIceLock) {
                    remoteAnswerApplied = true
                    val copy = pendingRemoteIce.toList()
                    pendingRemoteIce.clear()
                    copy
                }
                queued.forEach { cand ->
                    runCatching { pc.addIceCandidate(cand) }
                }
            }

            override fun onSetFailure(error: String) {
                listener?.onRtcError("设置远端 Answer 失败: $error")
            }
        }, desc)
    }

    override fun addRemoteIceCandidate(sdpMid: String, sdpMLineIndex: Int, candidate: String) {
        val ice = IceCandidate(sdpMid, sdpMLineIndex, candidate)
        val applyNow = synchronized(remoteIceLock) {
            if (remoteAnswerApplied) {
                true
            } else {
                pendingRemoteIce.add(ice)
                false
            }
        }
        if (applyNow) {
            peerConnection?.addIceCandidate(ice)
        }
    }

    override fun sendBinaryControlFrame(frame: ByteArray): Boolean {
        val isUnreliablePointerMove = frame.size >= 2 &&
            frame[0] == ControlCodec.POINTER_FRAME_MAGIC &&
            (frame[1] == ControlCodec.PointerAction.MOVE.code ||
                frame[1] == ControlCodec.PointerAction.RELATIVE_MOVE.code)
        val pointerChannel = pointerDc
        val inputChannel = inputDc
        val targetDc = when {
            isUnreliablePointerMove && pointerChannel?.state() == DataChannel.State.OPEN -> {
                if (pointerChannel.bufferedAmount() > 65_536L) {
                    return false
                }
                pointerChannel
            }
            inputDcVerified && inputChannel?.state() == DataChannel.State.OPEN -> inputChannel
            else -> controlDc
        }
        val dc = targetDc ?: return false
        if (dc.state() != DataChannel.State.OPEN) return false
        return dc.send(DataChannel.Buffer(ByteBuffer.wrap(frame), true))
    }

    override fun sendControlJson(json: String): Boolean {
        val dc = controlDc ?: return false
        if (dc.state() != DataChannel.State.OPEN) return false
        val bytes = json.toByteArray(Charsets.UTF_8)
        return dc.send(DataChannel.Buffer(ByteBuffer.wrap(bytes), false))
    }

    override fun triggerIceRestart() {
        val pc = peerConnection ?: return
        createAndSendOffer(pc, iceRestart = true)
    }

    override fun setRemoteAudioMuted(muted: Boolean) {
        remoteAudioMuted = muted
        phoneAudioPlayer.setMuted(muted)
        remoteAudioTrack?.let { t ->
            runCatching {
                t.setEnabled(!muted)
                t.setVolume(if (muted) 0.0 else 1.0)
            }
        }
    }

    override fun stopSession() {
        releaseLowLatencyWifiLock()
        statsExecutor?.shutdownNow()
        statsExecutor = null
        remoteAudioTrack?.setEnabled(false)
        remoteAudioTrack = null
        phoneAudioPlayer.release()
        audioDc?.close()
        audioDc = null
        pointerDc?.close()
        pointerDc = null
        inputDcVerified = false
        inputDc?.close()
        inputDc = null
        controlDc?.close()
        controlDc = null
        peerConnection?.close()
        peerConnection = null
        synchronized(remoteIceLock) {
            remoteAnswerApplied = false
            pendingRemoteIce.clear()
        }
    }

    override fun release() {
        stopSession()
        factory?.dispose()
        factory = null
        audioDeviceModule?.release()
        audioDeviceModule = null
    }

    private fun createAndSendOffer(pc: PeerConnection, iceRestart: Boolean) {
        val constraints = MediaConstraints().apply {
            if (iceRestart) {
                mandatory.add(MediaConstraints.KeyValuePair("IceRestart", "true"))
            }
        }
        pc.createOffer(object : NoopSdpObserver() {
            override fun onCreateSuccess(sdp: SessionDescription) {
                val boosted = boostOfferH264Bitrate(sdp.description)
                val finalSdp = SessionDescription(sdp.type, boosted)
                pc.setLocalDescription(NoopSdpObserver(), finalSdp)
                listener?.onLocalSdpOfferCreated(finalSdp.description)
            }

            override fun onCreateFailure(error: String) {
                listener?.onRtcError("创建 Offer 失败: $error")
            }
        }, constraints)
    }

    /** 往 Offer 的 H.264 a=fmtp 注入高起步码率，消除建立连接后前几秒 GCC 慢启动导致的掉帧和模糊。 */
    private fun boostOfferH264Bitrate(sdp: String): String {
        val lines = sdp.split("\r\n")
        val h264Pts = mutableSetOf<String>()
        val rtpmapRegex = Regex("""^a=rtpmap:(\d+)\s+H264/90000""", RegexOption.IGNORE_CASE)
        for (line in lines) {
            rtpmapRegex.find(line)?.groupValues?.getOrNull(1)?.let { h264Pts.add(it) }
        }
        if (h264Pts.isEmpty()) return sdp
        val extra = "x-google-start-bitrate=6000;x-google-min-bitrate=3000;x-google-max-bitrate=14000"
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

    private fun startStatsPolling(pc: PeerConnection) {
        statsExecutor?.shutdownNow()
        val exec = Executors.newSingleThreadScheduledExecutor()
        statsExecutor = exec
        exec.scheduleWithFixedDelay({
            pc.getStats { report ->
                val nowNs = System.nanoTime()
                val windowSec = if (lastStatsTimeNs > 0L) {
                    ((nowNs - lastStatsTimeNs).toDouble() / 1_000_000_000.0).coerceIn(0.2, 5.0)
                } else {
                    1.0
                }
                lastStatsTimeNs = nowNs

                var selectedPairId: String? = null
                var rttMs = 0
                var decodeFps = 0f
                var windowBitrateKbps = 0
                var lossPct = 0f
                var activeCodec: String? = null
                var jbDelayMs = 0
                var decodeMs = 0
                var droppedInWindow = 0
                var jitterMs = 0
                var emittedInWindow = 0
                var decodedInWindow = 0
                var jbTargetMs = 0
                var jbMinMs = 0
                var jbFlushInWindow = 0

                val candidates = mutableMapOf<String, Map<String, Any>>()
                val pairs = mutableMapOf<String, Map<String, Any>>()
                val codecs = mutableMapOf<String, String>()

                for ((id, stats) in report.statsMap) {
                    when (stats.type) {
                        "codec" -> {
                            val mime = stats.members["mimeType"] as? String
                            if (mime != null) {
                                codecs[id] = mime
                            }
                        }
                        "transport" -> {
                            selectedPairId = stats.members["selectedCandidatePairId"] as? String
                        }
                        "candidate-pair" -> {
                            pairs[id] = stats.members
                        }
                        "local-candidate", "remote-candidate" -> {
                            candidates[id] = stats.members
                        }
                        "inbound-rtp" -> {
                            if (stats.members["kind"] == "video") {
                                val codecId = stats.members["codecId"] as? String
                                val mime = codecId?.let { codecs[it] }
                                if (mime != null) {
                                    activeCodec = when {
                                        mime.contains("H265", ignoreCase = true) || mime.contains("HEVC", ignoreCase = true) -> "H265"
                                        mime.contains("H264", ignoreCase = true) -> "H264"
                                        else -> mime.substringAfter('/')
                                    }
                                }
                                decodeFps = (stats.members["framesPerSecond"] as? Number)?.toFloat() ?: 0f
                                val bytesReceived = (stats.members["bytesReceived"] as? Number)?.toLong() ?: 0L
                                val dBytes = (bytesReceived - lastBytesReceived).coerceAtLeast(0L)
                                lastBytesReceived = bytesReceived
                                windowBitrateKbps = ((dBytes.toDouble() * 8.0) / (windowSec * 1000.0)).toInt()
                                val rxPkts = (stats.members["packetsReceived"] as? Number)?.toLong() ?: 0L
                                val lostPkts = (stats.members["packetsLost"] as? Number)?.toLong() ?: 0L
                                val dRx = (rxPkts - lastPacketsReceived).coerceAtLeast(0L)
                                val dLost = (lostPkts - lastPacketsLost).coerceAtLeast(0L)
                                val totalPkts = dRx + dLost
                                if (totalPkts > 0) {
                                    lossPct = (dLost.toFloat() * 100f / totalPkts.toFloat()).coerceIn(0f, 100f)
                                }
                                lastPacketsReceived = rxPkts
                                lastPacketsLost = lostPkts

                                val decoded = (stats.members["framesDecoded"] as? Number)?.toLong() ?: 0L
                                val dropped = (stats.members["framesDropped"] as? Number)?.toLong() ?: 0L
                                val dDecoded = (decoded - lastFramesDecoded).coerceAtLeast(0L)
                                val dDropped = (dropped - lastFramesDropped).coerceAtLeast(0L)
                                lastFramesDecoded = decoded
                                lastFramesDropped = dropped
                                droppedInWindow = dDropped.toInt()
                                decodedInWindow = dDecoded.toInt()

                                // RTP 包到达间隔抖动（RFC3550 jitter，单位秒）：反映下行包到达节奏
                                val rtpJitterSec = (stats.members["jitter"] as? Number)?.toDouble() ?: 0.0
                                jitterMs = (rtpJitterSec * 1000.0).toInt().coerceIn(0, 5000)

                                // 窗口内抖动缓冲平均延迟（delta 差值，避免历史累计污染当前真实延迟）
                                val jbDelaySec = (stats.members["jitterBufferDelay"] as? Number)?.toDouble() ?: 0.0
                                val jbEmitted = (stats.members["jitterBufferEmittedCount"] as? Number)?.toDouble() ?: 0.0
                                val dJbDelay = (jbDelaySec - lastJbDelaySec).coerceAtLeast(0.0)
                                val dJbEmitted = (jbEmitted - lastJbEmittedCount).coerceAtLeast(0.0)
                                lastJbDelaySec = jbDelaySec
                                lastJbEmittedCount = jbEmitted
                                emittedInWindow = dJbEmitted.toInt()
                                if (dJbEmitted > 0.0 && dJbDelay > 0.0) {
                                    jbDelayMs = ((dJbDelay / dJbEmitted) * 1000.0).toInt().coerceIn(0, 5000)
                                }
                                // jb 目标/最小缓冲延迟（秒→ms），用于区分“目标被抬高”还是“排队超目标”
                                val jbTargetSec = (stats.members["jitterBufferTargetDelay"] as? Number)?.toDouble() ?: 0.0
                                val jbMinSec = (stats.members["jitterBufferMinimumDelay"] as? Number)?.toDouble() ?: 0.0
                                val dJbTarget = (jbTargetSec - lastJbTargetSec).coerceAtLeast(0.0)
                                val dJbMin = (jbMinSec - lastJbMinSec).coerceAtLeast(0.0)
                                lastJbTargetSec = jbTargetSec
                                lastJbMinSec = jbMinSec
                                if (dJbEmitted > 0.0) {
                                    jbTargetMs = ((dJbTarget / dJbEmitted) * 1000.0).toInt().coerceIn(0, 5000)
                                    jbMinMs = ((dJbMin / dJbEmitted) * 1000.0).toInt().coerceIn(0, 5000)
                                }
                                val flushCount = (stats.members["jitterBufferFlushCount"] as? Number)?.toLong() ?: 0L
                                jbFlushInWindow = (flushCount - lastJbFlushCount).coerceAtLeast(0L).toInt()
                                lastJbFlushCount = flushCount
                                // 窗口内单帧解码耗时
                                val totalDecodeSec = (stats.members["totalDecodeTime"] as? Number)?.toDouble() ?: 0.0
                                val dDecode = (totalDecodeSec - lastTotalDecodeSec).coerceAtLeast(0.0)
                                lastTotalDecodeSec = totalDecodeSec
                                if (dDecoded > 0 && dDecode > 0.0) {
                                    decodeMs = ((dDecode / dDecoded.toDouble()) * 1000.0).toInt().coerceIn(0, 5000)
                                }

                                val totalWindowFrames = dDecoded + dDropped
                                val anyFrameOrPktLoss =
                                    dDropped >= 1L || (dLost >= 3L && dRx > 0L && lossPct >= 1.5f)
                                val heavyBurstDrop =
                                    (dDropped >= 10 && totalWindowFrames > 0 && dDropped * 5 >= totalWindowFrames) ||
                                        (dDecoded == 0L && dRx > 20L && dDropped >= 3L)
                                if (anyFrameOrPktLoss) {
                                    consecutiveHeavyDropWindows = if (heavyBurstDrop) {
                                        consecutiveHeavyDropWindows + 1
                                    } else {
                                        0
                                    }
                                    val nowMs = System.currentTimeMillis()
                                    val cooldownMs = if (heavyBurstDrop) 1_500L else 800L
                                    if (nowMs - lastKeyframeRequestMs >= cooldownMs) {
                                        lastKeyframeRequestMs = nowMs
                                        if (consecutiveHeavyDropWindows >= 2) {
                                            listener?.onRtcError("检测到连续丢帧，正在请求关键帧恢复")
                                        } else {
                                            listener?.onRtcError("SILENT_KEYFRAME:LOSS_RECOVERY")
                                        }
                                    }
                                } else {
                                    consecutiveHeavyDropWindows = 0
                                }
                            }
                        }
                    }
                }

                val pair = selectedPairId?.let { pairs[it] }
                if (pair != null) {
                    val rttSec = (pair["currentRoundTripTime"] as? Number)?.toDouble() ?: 0.0
                    rttMs = (rttSec * 1000.0).toInt()

                    val localCand = candidates[pair["localCandidateId"] as? String]
                    val remoteCand = candidates[pair["remoteCandidateId"] as? String]
                    val localType = (localCand?.get("candidateType") as? String) ?: ""
                    val remoteType = (remoteCand?.get("candidateType") as? String) ?: ""
                    val ip = (remoteCand?.get("address") as? String)
                        ?: (localCand?.get("address") as? String)
                        ?: ""
                    val protocol = (localCand?.get("protocol") as? String) ?: "udp"
                    val isV6 = ip.contains(":")

                    val mode = when {
                        localType == "relay" || remoteType == "relay" ->
                            if (protocol.equals("tcp", true)) IceLinkMode.TURN_RELAY_TLS443 else IceLinkMode.TURN_RELAY_UDP
                        // host-host 也可能走公网 IPv6/公网 IPv4（手机流量直连被控端），
                        // 只有私网地址才算「内网连接」，否则按 P2P 直连展示。
                        localType == "host" && remoteType == "host" && isV6 && isPrivateV6(ip) ->
                            IceLinkMode.LAN_HOST_V6
                        localType == "host" && remoteType == "host" && isV6 ->
                            IceLinkMode.STUN_P2P_V6
                        localType == "host" && remoteType == "host" && isPrivateV4(ip) ->
                            IceLinkMode.LAN_HOST_V4
                        localType == "host" && remoteType == "host" ->
                            IceLinkMode.STUN_P2P_V4
                        (localType == "srflx" || localType == "prflx" || remoteType == "srflx" || remoteType == "prflx") && isV6 ->
                            IceLinkMode.STUN_P2P_V6
                        localType == "srflx" || localType == "prflx" || remoteType == "srflx" || remoteType == "prflx" ->
                            IceLinkMode.STUN_P2P_V4
                        else -> IceLinkMode.CONNECTING
                    }
                    val pairSummary = "$localType(${localCand?.get("address")}:${localCand?.get("port")}) <-> $remoteType(${remoteCand?.get("address")}:${remoteCand?.get("port")}) [$mode]"
                    if (pairSummary != lastLoggedPairSummary) {
                        lastLoggedPairSummary = pairSummary
                        android.util.Log.i("WebRtcStats", "Selected ICE pair: $pairSummary rtt=${rttMs}ms")
                    }
                    listener?.onIceLinkModeChanged(mode)
                }

                listener?.onStatsUpdated(
                    rttMs = rttMs,
                    decodeFps = decodeFps,
                    bitrateKbps = windowBitrateKbps,
                    lossPct = lossPct,
                    activeCodec = activeCodec,
                    jbDelayMs = jbDelayMs,
                    decodeMs = decodeMs,
                    framesDropped = droppedInWindow,
                    jitterMs = jitterMs,
                    framesEmitted = emittedInWindow,
                    framesDecoded = decodedInWindow,
                    jbTargetMs = jbTargetMs,
                    jbMinMs = jbMinMs,
                    jbFlush = jbFlushInWindow
                )
            }
        }, 1, 1, TimeUnit.SECONDS)
    }

    @Suppress("DEPRECATION")
    private fun acquireLowLatencyWifiLock() {
        runCatching {
            if (wifiLock?.isHeld == true) return
            val wm = appContext.applicationContext.getSystemService(Context.WIFI_SERVICE) as? WifiManager
                ?: return
            val mode = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                WifiManager.WIFI_MODE_FULL_LOW_LATENCY
            } else {
                WifiManager.WIFI_MODE_FULL_HIGH_PERF
            }
            wifiLock = wm.createWifiLock(mode, "P2PRemotePC:LowLatencyStream").apply {
                setReferenceCounted(false)
                acquire()
            }
        }
    }

    private fun releaseLowLatencyWifiLock() {
        runCatching {
            if (wifiLock?.isHeld == true) {
                wifiLock?.release()
            }
            wifiLock = null
        }
    }

    private open class NoopSdpObserver : SdpObserver {
        override fun onCreateSuccess(sdp: SessionDescription) {}
        override fun onSetSuccess() {}
        override fun onCreateFailure(error: String) {}
        override fun onSetFailure(error: String) {}
    }
}

/** 私网 IPv4：10/8、172.16/12、192.168/16、127/8、169.254/16。 */
private fun isPrivateV4(raw: String): Boolean {
    val ip = raw.substringBefore('%').trim()
    val parts = ip.split(".").mapNotNull { it.toIntOrNull() }
    if (parts.size != 4) return false
    val a = parts[0]
    val b = parts[1]
    return a == 10 || (a == 172 && b in 16..31) || (a == 192 && b == 168) ||
        a == 127 || (a == 169 && b == 254)
}

/** 私网/本地 IPv6：fe80::/10 链路本地、fc00::/7 唯一本地、::1 回环。 */
private fun isPrivateV6(raw: String): Boolean {
    val ip = raw.substringBefore('%').trim().lowercase()
    if (ip == "::1") return true
    if (ip.startsWith("fe80:") || ip.startsWith("fe8") || ip.startsWith("fe9") ||
        ip.startsWith("fea") || ip.startsWith("feb")
    ) return true
    return ip.startsWith("fc") || ip.startsWith("fd")
}

/**
 * 视频 jitter buffer 的 field trial 串。
 *
 * 背景：webrtc-sdk 125.6422.06 的 Java 层没有暴露任何视频 jb 配置
 * （RtpReceiver 只有 track/getParameters/id/SetObserver/setFrameDecryptor，
 * RTCConfiguration 里只有 audioJitterBufferMaxPackets 这类音频字段），
 * field trial 是唯一还能触达 native 视频 jb 的入口。
 *
 * 改值必须 force-stop 重启进程才生效——native 只在初始化时读一次。
 * 也可以不改代码，直接用 adb 覆盖（无需重新编译安装）：
 *   adb shell settings put global agilecapsule_fieldtrials "WebRTC-ZeroPlayoutDelay/Enabled/"
 *   adb shell am force-stop com.agilecapsule.remotepc
 * 恢复默认（清空覆盖后回到下面的常量）：
 *   adb shell settings delete global agilecapsule_fieldtrials
 *
 * 三轮盲试候选，一次只填一个，每轮看服务端日志的 client_jb_target_ms / client_jb_delay_ms：
 *   1) WebRTC-ZeroPlayoutDelay/Enabled/
 *   2) WebRTC-FrameBuffer3/arm:Enabled/
 *   3) WebRTC-ForcePlayoutDelay/Enabled/
 * 若三轮 jb_target_ms 都不动，说明该版本未编译进这些 trial（不存在的 trial 会被静默忽略，
 * 不会崩溃），此时应放弃在 WebRTC 内压 jb，转 Moonlight 式自建视频通道。
 */
private const val DEFAULT_VIDEO_FIELD_TRIALS = "WebRTC-ZeroPlayoutDelay/Enabled/"

/** adb 可写的覆盖键（Settings.Global）。 */
private const val FIELD_TRIALS_SETTING_KEY = "agilecapsule_fieldtrials"

/** 读 field trial 串：adb 覆盖优先，否则用内置常量。 */
private fun resolveVideoFieldTrials(context: Context): String {
    val override = runCatching {
        android.provider.Settings.Global.getString(context.contentResolver, FIELD_TRIALS_SETTING_KEY)
    }.getOrNull()
    return (override ?: DEFAULT_VIDEO_FIELD_TRIALS).trim()
}
