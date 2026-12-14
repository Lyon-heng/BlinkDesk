package com.agilecapsule.remotepc.signaling

import com.agilecapsule.remotepc.contract.AuthSessionContext
import com.agilecapsule.remotepc.contract.IceServerDto
import com.agilecapsule.remotepc.contract.OnlineDeviceDto
import com.agilecapsule.remotepc.contract.SignalingClient
import com.agilecapsule.remotepc.contract.SignalingEventListener
import com.agilecapsule.remotepc.crypto.ZeroKnowledgeAuth
import com.agilecapsule.remotepc.net.DohDns
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.coroutines.TimeoutCancellationException
import kotlinx.coroutines.withTimeout
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import java.net.InetAddress
import java.net.URI
import java.util.UUID
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicLong

/**
 * WebSocket Signaling Client aligned with Go Signaling Server's 8 fixed JSON message types:
 * register, query, auth, offer, answer, ice_candidate, heartbeat, disconnect.
 */
class OkHttpSignalingClient(
    private val httpClient: OkHttpClient = OkHttpClient.Builder()
        .dns(DohDns)
        .connectTimeout(5, TimeUnit.SECONDS)
        .pingInterval(15, TimeUnit.SECONDS)
        .readTimeout(0, TimeUnit.MILLISECONDS)
        .build()
) : SignalingClient {

    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val hbSeq = AtomicLong(1)
    private val wsGeneration = AtomicLong(0)

    @Volatile
    private var webSocket: WebSocket? = null

    @Volatile
    private var connectedWsUrl: String = ""

    @Volatile
    private var listener: SignalingEventListener? = null

    @Volatile
    private var sessionToken: String = ""

    private var heartbeatJob: Job? = null
    private var pendingQuery: CompletableDeferred<List<OnlineDeviceDto>>? = null
    private var pendingAuth: CompletableDeferred<AuthRespDto>? = null

    override fun setListener(listener: SignalingEventListener?) {
        this.listener = listener
    }

    override suspend fun queryOnlineDevices(
        serverWsUrl: String,
        filterDeviceId: String
    ): Result<List<OnlineDeviceDto>> = withContext(Dispatchers.IO) {
        runCatching {
            val queryDef = CompletableDeferred<List<OnlineDeviceDto>>()
            pendingQuery = queryDef
            try {
                sendEnvelopeWithReconnect(
                    serverWsUrl = serverWsUrl,
                    type = "query",
                    sessionId = null,
                    payload = json.encodeToJsonElement(
                        QueryReqDto.serializer(),
                        QueryReqDto(deviceId = filterDeviceId.trim())
                    )
                )
                try {
                    withTimeout(8_000) { queryDef.await() }
                } catch (_: TimeoutCancellationException) {
                    error("查询在线设备超时 (8s)：请检查信令服务是否响应")
                }
            } finally {
                if (pendingQuery === queryDef) pendingQuery = null
            }
        }
    }

    override suspend fun connectAndAuthenticate(
        serverWsUrl: String,
        deviceId: String,
        password: String,
        clientId: String,
        clientName: String
    ): Result<AuthSessionContext> = withContext(Dispatchers.IO) {
        runCatching {
            val targetInput = deviceId.trim()
            val challengeList = queryOnlineDevices(serverWsUrl, targetInput).getOrThrow()
            val targetMeta = challengeList.firstOrNull {
                it.deviceId == targetInput ||
                    (it.pairCode.isNotBlank() && it.pairCode.equals(targetInput, ignoreCase = true))
            } ?: error("目标设备不在线或未注册: $targetInput")
            val targetId = targetMeta.deviceId

            val authDef = CompletableDeferred<AuthRespDto>()
            pendingAuth = authDef
            try {
                ensureConnected(serverWsUrl)

                val reqId = UUID.randomUUID().toString()
                var kPwd: ByteArray? = null
                var challengeNonceUsed = ""

                val payloadEl = if (
                    targetMeta.authMode == "zk_argon2id" &&
                    targetMeta.pwdSaltHex.isNotBlank() &&
                    targetMeta.challengeNonce.isNotBlank()
                ) {
                    val derived = ZeroKnowledgeAuth.deriveVerifyingKey(password, targetMeta.pwdSaltHex)
                    kPwd = derived
                    challengeNonceUsed = targetMeta.challengeNonce
                    val clientProofHex = ZeroKnowledgeAuth.computeClientProofHex(
                        verifyingKey = derived,
                        nonceHex = challengeNonceUsed,
                        deviceId = targetId,
                        sessionReqId = reqId
                    )
                    json.encodeToJsonElement(
                        AuthReqDto.serializer(),
                        AuthReqDto(
                            deviceId = targetId,
                            nonceHex = challengeNonceUsed,
                            clientProofHex = clientProofHex,
                            sessionReqId = reqId,
                            clientId = clientId,
                            clientName = clientName
                        )
                    )
                } else {
                    json.encodeToJsonElement(
                        AuthReqDto.serializer(),
                        AuthReqDto(
                            deviceId = targetId,
                            password = password,
                            clientId = clientId,
                            clientName = clientName
                        )
                    )
                }

                sendEnvelopeWithReconnect(
                    serverWsUrl = serverWsUrl,
                    type = "auth",
                    sessionId = null,
                    payload = payloadEl,
                    requestId = reqId
                )

                val resp = try {
                    withTimeout(10_000) { authDef.await() }
                } catch (_: TimeoutCancellationException) {
                    kPwd?.fill(0)
                    error("等待服务端鉴权响应超时 (10s)：请检查信令地址及设备是否在线")
                }
                if (!resp.ok || resp.sessionId.isNullOrEmpty() || resp.sessionToken.isNullOrEmpty()) {
                    kPwd?.fill(0)
                    error(resp.error ?: "鉴权失败")
                }

                // Verify host proof in ZK mode to prevent spoofed PC / malicious signaling server
                if (kPwd != null) {
                    val hostProofOk = !resp.hostProofHex.isNullOrBlank() &&
                        ZeroKnowledgeAuth.verifyHostProofHex(
                            verifyingKey = kPwd,
                            nonceHex = challengeNonceUsed,
                            clientId = clientId,
                            hostProofHex = resp.hostProofHex!!
                        )
                    kPwd.fill(0)
                    if (!hostProofOk) {
                        closeSession(resp.sessionId, "HOST_PROOF_INVALID")
                        error("安全校验失败：PC 被控端未能通过双向零知识证明")
                    }
                }

                sessionToken = resp.sessionToken
                startHeartbeatLoop(resp.sessionId)

                val effectiveFp = resp.identityFingerprint.ifBlank { targetMeta.identityFingerprint }
                val sasCode = ZeroKnowledgeAuth.computeSasCode(effectiveFp, resp.sessionId)

                AuthSessionContext(
                    deviceId = targetMeta.deviceId,
                    deviceName = targetMeta.deviceName,
                    targetOs = targetMeta.os,
                    pairCode = targetMeta.pairCode,
                    sessionId = resp.sessionId,
                    sessionToken = resp.sessionToken,
                    iceServers = resp.iceServers.map {
                        IceServerDto(it.urls, it.username, it.credential)
                    },
                    hostCodecs = targetMeta.codecs.ifEmpty { listOf("H265", "H264") },
                    identityFingerprint = effectiveFp,
                    sasShortCode = sasCode
                )
            } finally {
                if (pendingAuth === authDef) pendingAuth = null
            }
        }
    }

    override fun sendSdpOffer(sessionId: String, sdp: String) {
        sendEnvelope(
            type = "offer",
            sessionId = sessionId,
            payload = json.encodeToJsonElement(
                SdpPayloadDto.serializer(),
                SdpPayloadDto(sessionToken = sessionToken, sdp = sdp)
            )
        )
    }

    override fun sendIceCandidate(sessionId: String, sdpMid: String, sdpMLineIndex: Int, candidate: String) {
        sendEnvelope(
            type = "ice_candidate",
            sessionId = sessionId,
            payload = json.encodeToJsonElement(
                IceCandidatePayloadDto.serializer(),
                IceCandidatePayloadDto(
                    sessionToken = sessionToken,
                    candidate = candidate,
                    sdpMid = sdpMid,
                    sdpMLineIndex = sdpMLineIndex
                )
            )
        )
    }

    override fun closeSession(sessionId: String, reason: String) {
        heartbeatJob?.cancel()
        heartbeatJob = null
        sendEnvelope(
            type = "disconnect",
            sessionId = sessionId,
            payload = json.encodeToJsonElement(
                DisconnectDto.serializer(),
                DisconnectDto(reason = reason)
            )
        )
    }

    override fun disconnect() {
        // 先递增代际号，确保旧 WebSocket 异步回调的 onClosed/onFailure 绝不干扰后续新连接
        wsGeneration.incrementAndGet()
        heartbeatJob?.cancel()
        heartbeatJob = null
        connectedWsUrl = ""
        val ws = webSocket
        webSocket = null
        ws?.close(1000, "client disconnect")
    }

    private suspend fun sendEnvelopeWithReconnect(
        serverWsUrl: String,
        type: String,
        sessionId: String?,
        payload: JsonElement,
        requestId: String = UUID.randomUUID().toString()
    ) {
        ensureConnected(serverWsUrl)
        if (!sendEnvelope(type = type, sessionId = sessionId, payload = payload, requestId = requestId)) {
            disconnect()
            ensureConnected(serverWsUrl)
            if (!sendEnvelope(type = type, sessionId = sessionId, payload = payload, requestId = requestId)) {
                error("信令通道发送失败，请重试连接")
            }
        }
    }

    private suspend fun ensureConnected(serverWsUrl: String) {
        val normalizedUrl = serverWsUrl.trim()
        if (webSocket != null && connectedWsUrl == normalizedUrl) return
        if (webSocket != null) {
            disconnect()
        }
        validateSignalingUrlSecurity(normalizedUrl)
        val gen = wsGeneration.incrementAndGet()
        val opened = CompletableDeferred<Unit>()
        val request = Request.Builder().url(normalizedUrl).build()
        val ws = httpClient.newWebSocket(request, object : WebSocketListener() {
            override fun onOpen(webSocket: WebSocket, response: Response) {
                if (gen != wsGeneration.get()) {
                    webSocket.close(1000, "superseded")
                    if (!opened.isCompleted) {
                        opened.completeExceptionally(IllegalStateException("连接已被新会话替换"))
                    }
                    return
                }
                if (!opened.isCompleted) opened.complete(Unit)
            }

            override fun onMessage(webSocket: WebSocket, text: String) {
                if (gen != wsGeneration.get()) return
                handleIncomingText(text)
            }

            override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
                val failedDuringHandshake = !opened.isCompleted
                if (failedDuringHandshake) opened.completeExceptionally(t)
                if (gen != wsGeneration.get()) return
                if (this@OkHttpSignalingClient.webSocket === webSocket) {
                    this@OkHttpSignalingClient.webSocket = null
                    connectedWsUrl = ""
                }
                if (pendingQuery?.isCompleted == false) pendingQuery?.completeExceptionally(t)
                if (pendingAuth?.isCompleted == false) pendingAuth?.completeExceptionally(t)
                if (!failedDuringHandshake) {
                    listener?.onSignalingError(5000, t.message ?: "WebSocket failure", true)
                }
            }

            override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
                val closeErr = IllegalStateException("信令连接已断开 (${reason.ifEmpty { "WS_CLOSED" }})")
                if (!opened.isCompleted) opened.completeExceptionally(closeErr)
                // 旧 WebSocket 异步关闭时直接忽略，绝不误杀已切换后的新会话或新鉴权！
                if (gen != wsGeneration.get()) return
                if (this@OkHttpSignalingClient.webSocket === webSocket) {
                    this@OkHttpSignalingClient.webSocket = null
                    connectedWsUrl = ""
                }
                heartbeatJob?.cancel()
                if (pendingQuery?.isCompleted == false) pendingQuery?.completeExceptionally(closeErr)
                if (pendingAuth?.isCompleted == false) pendingAuth?.completeExceptionally(closeErr)
                listener?.onSessionClosed(reason.ifEmpty { "WS_CLOSED" })
            }
        })
        webSocket = ws
        connectedWsUrl = normalizedUrl
        try {
            withTimeout(14_000) { opened.await() }
        } catch (t: Throwable) {
            if (webSocket === ws) {
                webSocket = null
                connectedWsUrl = ""
            }
            ws.cancel()
            // 连接失败后清空连接池，避免后续重试复用一个已被对端掐断的死连接
            runCatching { httpClient.connectionPool.evictAll() }
            val host = runCatching { URI(normalizedUrl).host }.getOrNull().orEmpty()
            val note = if (host.isNotEmpty()) {
                runCatching { DohDns.describe(host) }.getOrElse { "解析信息获取失败" }
            } else ""
            if (t is TimeoutCancellationException) {
                error(
                    "连接信令服务器超时 (14s)：请确认服务端已启动且防火墙放行 8443 端口 ($normalizedUrl)" +
                        if (note.isNotEmpty()) "\n解析($host)=$note" else ""
                )
            }
            if (t is java.io.IOException) {
                throw java.io.IOException(
                    "${t.message ?: t.javaClass.simpleName}｜解析($host)=$note｜$normalizedUrl",
                    t
                )
            }
            throw t
        }
    }

    private fun startHeartbeatLoop(sessionId: String) {
        heartbeatJob?.cancel()
        heartbeatJob = scope.launch {
            while (isActive && webSocket != null) {
                delay(15_000)
                sendEnvelope(
                    type = "heartbeat",
                    sessionId = sessionId,
                    payload = json.encodeToJsonElement(
                        HeartbeatDto.serializer(),
                        HeartbeatDto(seq = hbSeq.getAndIncrement())
                    )
                )
            }
        }
    }

    private fun sendEnvelope(
        type: String,
        sessionId: String?,
        payload: JsonElement,
        requestId: String = UUID.randomUUID().toString()
    ): Boolean {
        val env = EnvelopeDto(
            type = type,
            requestId = requestId,
            sessionId = sessionId,
            tsMs = System.currentTimeMillis(),
            payload = payload
        )
        return webSocket?.send(json.encodeToString(env)) == true
    }

    private fun handleIncomingText(text: String) {
        val env = runCatching { json.decodeFromString<EnvelopeDto>(text) }.getOrNull() ?: return
        when (env.type) {
            "query" -> {
                val resp = json.decodeFromJsonElement(QueryRespDto.serializer(), env.payload)
                val list = resp.devices.map {
                    OnlineDeviceDto(
                        deviceId = it.deviceId,
                        pairCode = it.pairCode,
                        deviceName = it.deviceName,
                        os = it.os,
                        lanIps = it.lanIps,
                        resolution = it.resolution,
                        scaleFactor = it.scaleFactor,
                        codecs = it.codecs,
                        busy = it.busy,
                        authMode = it.authMode,
                        pwdSaltHex = it.pwdSaltHex,
                        challengeNonce = it.challengeNonce,
                        identityPubKeyB64 = it.identityPubKeyB64,
                        identityFingerprint = it.identityFingerprint
                    )
                }
                pendingQuery?.complete(list)
            }
            "auth" -> {
                val resp = json.decodeFromJsonElement(AuthRespDto.serializer(), env.payload)
                pendingAuth?.complete(resp)
            }
            "answer" -> {
                val ans = json.decodeFromJsonElement(SdpPayloadDto.serializer(), env.payload)
                listener?.onSdpAnswerReceived(env.sessionId ?: "", ans.sdp)
            }
            "ice_candidate" -> {
                val c = json.decodeFromJsonElement(IceCandidatePayloadDto.serializer(), env.payload)
                listener?.onRemoteIceCandidate(env.sessionId ?: "", c.sdpMid, c.sdpMLineIndex, c.candidate)
            }
            "disconnect" -> {
                val d = json.decodeFromJsonElement(DisconnectDto.serializer(), env.payload)
                val errText = d.error ?: d.reason
                if (pendingAuth?.isCompleted == false) {
                    pendingAuth?.completeExceptionally(IllegalStateException(errText))
                }
                listener?.onSessionClosed(errText)
            }
        }
    }

    @Serializable
    internal data class EnvelopeDto(
        val type: String,
        @SerialName("request_id") val requestId: String? = null,
        @SerialName("session_id") val sessionId: String? = null,
        @SerialName("ts_ms") val tsMs: Long,
        val payload: JsonElement
    )

    @Serializable
    internal data class QueryReqDto(@SerialName("device_id") val deviceId: String = "")

    @Serializable
    internal data class DeviceSummaryWireDto(
        @SerialName("device_id") val deviceId: String,
        @SerialName("pair_code") val pairCode: String = "",
        @SerialName("device_name") val deviceName: String = "",
        val os: String = "",
        @SerialName("lan_ips") val lanIps: List<String> = emptyList(),
        val resolution: String = "",
        @SerialName("scale_factor") val scaleFactor: Float = 1.0f,
        val codecs: List<String> = emptyList(),
        val busy: Boolean = false,
        @SerialName("auth_mode") val authMode: String = "zk_argon2id",
        @SerialName("pwd_salt_hex") val pwdSaltHex: String = "",
        @SerialName("challenge_nonce") val challengeNonce: String = "",
        @SerialName("ed25519_pub_key_b64") val identityPubKeyB64: String = "",
        @SerialName("identity_fingerprint") val identityFingerprint: String = ""
    )

    @Serializable
    internal data class QueryRespDto(val devices: List<DeviceSummaryWireDto> = emptyList())

    @Serializable
    internal data class AuthReqDto(
        @SerialName("device_id") val deviceId: String,
        val password: String = "",
        @SerialName("nonce_hex") val nonceHex: String = "",
        @SerialName("client_proof_hex") val clientProofHex: String = "",
        @SerialName("session_req_id") val sessionReqId: String = "",
        @SerialName("client_id") val clientId: String,
        @SerialName("client_name") val clientName: String
    )

    @Serializable
    internal data class IceServerWireDto(
        val urls: List<String>,
        val username: String? = null,
        val credential: String? = null
    )

    @Serializable
    internal data class AuthRespDto(
        val ok: Boolean,
        @SerialName("session_id") val sessionId: String? = null,
        @SerialName("session_token") val sessionToken: String? = null,
        @SerialName("device_id") val deviceId: String? = null,
        @SerialName("host_proof_hex") val hostProofHex: String? = null,
        @SerialName("identity_fingerprint") val identityFingerprint: String = "",
        @SerialName("ice_servers") val iceServers: List<IceServerWireDto> = emptyList(),
        val error: String? = null
    )

    @Serializable
    internal data class SdpPayloadDto(
        @SerialName("session_token") val sessionToken: String = "",
        val sdp: String
    )

    @Serializable
    internal data class IceCandidatePayloadDto(
        @SerialName("session_token") val sessionToken: String = "",
        val candidate: String,
        @SerialName("sdp_mid") val sdpMid: String,
        @SerialName("sdp_m_line_index") val sdpMLineIndex: Int
    )

    @Serializable
    internal data class HeartbeatDto(
        @SerialName("device_id") val deviceId: String? = null,
        val seq: Long
    )

    @Serializable
    internal data class DisconnectDto(
        val reason: String,
        val error: String? = null
    )

    companion object {
        private val IPV4_LITERAL_REGEX = Regex("""^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$""")

        /**
         * 用户在「服务器地址」里显式指定的直连主机。
         *
         * 这种地址是用户自己填的、点了绕过 DNS 直接连的端点（常见于家里只有公网 IPv6、
         * 又没配证书的场景），信任边界由用户自己承担，因此允许它对明文 ws:// 例外。
         * 其余公网地址仍然强制 wss://。
         */
        @Volatile
        var explicitlyTrustedHost: String = ""

        /**
         * Enforces TLS (`wss://`) for public endpoints while permitting cleartext `ws://`
         * strictly on loopback and private RFC1918 / link-local / IPv6 ULA LAN hosts.
         */
        internal fun validateSignalingUrlSecurity(serverWsUrl: String) {
            val trimmed = serverWsUrl.trim()
            val uri = runCatching { URI(trimmed) }.getOrElse {
                throw IllegalArgumentException("信令地址格式无效: $trimmed")
            }
            val scheme = uri.scheme?.lowercase().orEmpty()
            val host = uri.host?.takeIf { it.isNotBlank() }
                ?: throw IllegalArgumentException("信令地址缺少主机名: $trimmed")

            when (scheme) {
                "wss" -> return
                "ws" -> {
                    if (!isLocalOrPrivateLanHost(host)) {
                        throw IllegalArgumentException("公网信令地址必须使用加密 wss://，禁止明文 ws:// ($host)")
                    }
                }
                else -> throw IllegalArgumentException("信令地址必须以 ws:// 或 wss:// 开头: $trimmed")
            }
        }

        internal fun isLocalOrPrivateLanHost(rawHost: String): Boolean {
            val cleanHost = rawHost.removePrefix("[").removeSuffix("]").substringBefore("%").lowercase()
            if (cleanHost == "localhost" || cleanHost.endsWith(".local") || cleanHost.endsWith(".ts.net")) {
                return true
            }
            if (explicitlyTrustedHost.isNotBlank() &&
                cleanHost == explicitlyTrustedHost.removePrefix("[").removeSuffix("]").substringBefore("%").lowercase()
            ) {
                return true
            }

            val ipv4Match = IPV4_LITERAL_REGEX.matchEntire(cleanHost)
            if (ipv4Match != null) {
                val octets = ipv4Match.groupValues.drop(1).map { it.toIntOrNull() ?: return false }
                if (octets.any { it !in 0..255 }) return false
                val (a, b, _, _) = octets
                return a == 127 ||
                    a == 10 ||
                    (a == 100 && b in 64..127) ||
                    (a == 172 && b in 16..31) ||
                    (a == 192 && b == 168) ||
                    (a == 169 && b == 254)
            }

            if (cleanHost.contains(':')) {
                val addr = runCatching { InetAddress.getByName(cleanHost) }.getOrNull() ?: return false
                val bytes = addr.address
                val isUla = bytes.size == 16 && ((bytes[0].toInt() and 0xFE) == 0xFC)
                return addr.isLoopbackAddress || addr.isLinkLocalAddress || addr.isSiteLocalAddress || isUla
            }

            return false
        }
    }
}
