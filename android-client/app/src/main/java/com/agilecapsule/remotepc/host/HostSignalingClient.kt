package com.agilecapsule.remotepc.host

import android.util.Log
import com.agilecapsule.remotepc.signaling.OkHttpSignalingClient
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonArray
import kotlinx.serialization.json.JsonElement
import kotlinx.serialization.json.JsonNull
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.JsonPrimitive
import kotlinx.serialization.json.add
import kotlinx.serialization.json.booleanOrNull
import kotlinx.serialization.json.buildJsonArray
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.floatOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener
import java.util.UUID
import java.util.concurrent.Executors
import java.util.concurrent.ScheduledExecutorService
import java.util.concurrent.TimeUnit

/** 服务端下发的 ICE 配置（auth 报文中的 ice_servers）。 */
data class HostIceServer(
    val urls: List<String>,
    val username: String?,
    val credential: String?
)

/**
 * 安卓被控端信令客户端。
 *
 * 信封格式与 Go 信令服务完全一致：
 * `{"type":"...","request_id":"uuid","session_id":null|"...","ts_ms":毫秒,"payload":{...}}`
 * 仅使用固定消息类型：register / query / auth / offer / answer / ice_candidate / heartbeat / disconnect。
 *
 * 本机只作为「被控端」：
 * 1. 连接后立即 register（ZK 模式，不上报 secret）；
 * 2. 每 15s heartbeat；
 * 3. 收到 auth（服务端转发的 ZK 挑战）后本地 Argon2id + HMAC 校验，回 auth 确认；
 * 4. 收到 offer 交给 WebRTC 引擎，answer / ice_candidate 由引擎回调本类发送。
 */
class HostSignalingClient(
    private val wsUrl: String,
    private val identity: HostIdentity,
    private val profile: HostDeviceProfile,
    private val listener: Listener
) {

    interface Listener {
        /** 已成功注册到信令服务。 */
        fun onRegistered(deviceId: String)

        /** ZK 鉴权通过（已回 auth 确认），电脑端即将发起 WebRTC offer。 */
        fun onAuthorized(sessionId: String, sessionToken: String, clientName: String, iceServers: List<HostIceServer>)

        /** 收到 WebRTC offer，需要本机作为 answerer 应答。 */
        fun onOffer(sessionId: String, sessionToken: String, sdp: String)

        /** 收到远端 ICE candidate。 */
        fun onRemoteIceCandidate(sessionId: String, sdpMid: String, sdpMLineIndex: Int, candidate: String)

        /** 服务端终止了当前会话。 */
        fun onPeerSessionClosed(reason: String)

        /** 信令层错误（可恢复错误不会停止重连）。 */
        fun onSignalingError(message: String)
    }

    private val tag = "HostSignaling"
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

    private val httpClient = OkHttpClient.Builder()
        .connectTimeout(8, TimeUnit.SECONDS)
        .pingInterval(15, TimeUnit.SECONDS)
        .readTimeout(0, TimeUnit.MILLISECONDS)
        .build()

    private val heartbeatExec: ScheduledExecutorService = Executors.newSingleThreadScheduledExecutor()
    private val reconnectExec: ScheduledExecutorService = Executors.newSingleThreadScheduledExecutor()

    /** Argon2id 派生较慢，放到独立线程校验，避免阻塞 OkHttp 的读线程。 */
    private val authExec = Executors.newSingleThreadExecutor()

    @Volatile
    private var webSocket: WebSocket? = null

    @Volatile
    private var stopped = false

    @Volatile
    private var registered = false

    private var heartbeatSeq = 1L

    private var heartbeatFuture: java.util.concurrent.ScheduledFuture<*>? = null

    /** 当前会话（应答 answer / ice 时使用）。 */
    @Volatile
    private var currentSessionId: String = ""

    @Volatile
    private var currentSessionToken: String = ""

    fun start() {
        stopped = false
        runCatching { OkHttpSignalingClient.validateSignalingUrlSecurity(wsUrl) }
            .onFailure {
                listener.onSignalingError("信令地址不安全：${it.message}")
                return
            }
        connect()
    }

    fun stop() {
        stopped = true
        try {
            heartbeatFuture?.cancel(true)
            heartbeatFuture = null
        } catch (_: Throwable) {
        }
        try {
            heartbeatExec.shutdownNow()
        } catch (_: Throwable) {
        }
        try {
            reconnectExec.shutdownNow()
        } catch (_: Throwable) {
        }
        try {
            authExec.shutdownNow()
        } catch (_: Throwable) {
        }
        val ws = webSocket
        webSocket = null
        runCatching { ws?.close(1000, "host stopped") }
    }

    /** 发送 WebRTC answer。 */
    fun sendAnswer(sessionId: String, sessionToken: String, sdp: String) {
        sendEnvelope(
            type = "answer",
            sessionId = sessionId,
            payload = buildJsonObject {
                put("session_token", sessionToken)
                put("sdp", sdp)
            }
        )
    }

    /** 发送本机 ICE candidate。 */
    fun sendIceCandidate(sessionId: String, sessionToken: String, sdpMid: String, sdpMLineIndex: Int, candidate: String) {
        sendEnvelope(
            type = "ice_candidate",
            sessionId = sessionId,
            payload = buildJsonObject {
                put("session_token", sessionToken)
                put("candidate", candidate)
                put("sdp_mid", sdpMid)
                put("sdp_m_line_index", sdpMLineIndex)
            }
        )
    }

    private fun connect() {
        if (stopped || webSocket != null) return
        val request = Request.Builder().url(wsUrl).build()
        val ws = httpClient.newWebSocket(request, SocketListener())
        webSocket = ws
    }

    private fun scheduleReconnect() {
        if (stopped) return
        runCatching {
            reconnectExec.schedule({ if (!stopped) connect() }, 3, TimeUnit.SECONDS)
        }
    }

    private inner class SocketListener : WebSocketListener() {
        override fun onOpen(webSocket: WebSocket, response: Response) {
            if (this@HostSignalingClient.webSocket !== webSocket) return
            registered = false
            sendRegister()
        }

        override fun onMessage(webSocket: WebSocket, text: String) {
            if (this@HostSignalingClient.webSocket !== webSocket) return
            handleEnvelope(text)
        }

        override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) {
            if (this@HostSignalingClient.webSocket !== webSocket) return
            this@HostSignalingClient.webSocket = null
            registered = false
            listener.onSignalingError("信令连接失败：${t.message ?: t.javaClass.simpleName}")
            scheduleReconnect()
        }

        override fun onClosed(webSocket: WebSocket, code: Int, reason: String) {
            if (this@HostSignalingClient.webSocket !== webSocket) return
            this@HostSignalingClient.webSocket = null
            registered = false
            if (!stopped) {
                listener.onSignalingError("信令连接已断开：${reason.ifBlank { "WS_CLOSED" }}")
                scheduleReconnect()
            }
        }
    }

    /** 注册帧：第一帧必须是 register，且不携带 secret（ZK 模式）。 */
    private fun sendRegister() {
        val payload = buildJsonObject {
            put("device_id", identity.deviceId)
            put("pair_code", identity.pairCode)
            put("pwd_salt_hex", identity.pwdSaltHex)
            put("ed25519_pub_key_b64", identity.publicKeyB64)
            put("identity_fingerprint", identity.identityFingerprint)
            put("device_name", identity.deviceName)
            put("os", identity.os)
            putJsonArray("codecs") { add("H264") }
            putJsonArray("lan_ips") { profile.lanIps.forEach { ip -> add(ip) } }
            put("resolution", profile.resolution)
            put("scale_factor", profile.scaleFactor)
        }
        sendEnvelope(type = "register", sessionId = null, payload = payload)
    }

    private fun startHeartbeat() {
        // 重连后重新注册时会再次调用；先取消旧任务，避免心跳越积越多。
        runCatching { heartbeatFuture?.cancel(true) }
        heartbeatFuture = heartbeatExec.scheduleWithFixedDelay({
            if (stopped) return@scheduleWithFixedDelay
            sendEnvelope(
                type = "heartbeat",
                sessionId = null,
                payload = buildJsonObject {
                    put("device_id", identity.deviceId)
                    put("seq", heartbeatSeq++)
                }
            )
        }, 15, 15, TimeUnit.SECONDS)
    }

    private fun handleEnvelope(text: String) {
        val env = runCatching { json.parseToJsonElement(text) }.getOrNull() as? JsonObject ?: return
        val type = env["type"]?.jsonPrimitive?.contentOrNull ?: return
        val envelopeSessionId = env["session_id"]?.jsonPrimitive?.contentOrNull.orEmpty()
        val payload = env["payload"] as? JsonObject ?: return

        when (type) {
            "register" -> {
                val ok = payload["ok"]?.jsonPrimitive?.booleanOrNull == true
                if (ok) {
                    registered = true
                    Log.i(tag, "注册成功 device=${identity.deviceId} pair=${identity.pairCode}")
                    listener.onRegistered(identity.deviceId)
                    startHeartbeat()
                } else {
                    val err = payload["error"]?.jsonPrimitive?.contentOrNull ?: "注册被拒绝"
                    listener.onSignalingError(err)
                }
            }

            "heartbeat" -> {
                // 服务端心跳确认，无需处理。
            }

            "auth" -> handleAuth(envelopeSessionId, payload)

            "offer" -> {
                val token = payload["session_token"]?.jsonPrimitive?.contentOrNull.orEmpty()
                val sdp = payload["sdp"]?.jsonPrimitive?.contentOrNull.orEmpty()
                if (sdp.isBlank()) return
                currentSessionId = envelopeSessionId
                currentSessionToken = token
                listener.onOffer(envelopeSessionId, token, sdp)
            }

            "ice_candidate" -> {
                val cand = payload["candidate"]?.jsonPrimitive?.contentOrNull.orEmpty()
                if (cand.isBlank()) return
                val mid = payload["sdp_mid"]?.jsonPrimitive?.contentOrNull.orEmpty()
                val idx = payload["sdp_m_line_index"]?.jsonPrimitive?.intOrNull ?: 0
                listener.onRemoteIceCandidate(envelopeSessionId, mid, idx, cand)
            }

            "disconnect" -> {
                val reason = payload["error"]?.jsonPrimitive?.contentOrNull
                    ?: payload["reason"]?.jsonPrimitive?.contentOrNull
                    ?: "会话已断开"
                listener.onPeerSessionClosed(reason)
            }
        }
    }

    /**
     * 服务端转发的 ZK 挑战。字段：
     * - nonce_hex / client_proof_hex / session_req_id 来自客户端这次 auth 请求；
     * - session_token / session_id 供后续 answer / ice_candidate 使用；
     * - ice_servers 用于建立 PeerConnection。
     */
    private fun handleAuth(envelopeSessionId: String, payload: JsonObject) {
        val sessionId = payload["session_id"]?.jsonPrimitive?.contentOrNull ?: envelopeSessionId
        val clientId = payload["client_id"]?.jsonPrimitive?.contentOrNull.orEmpty()
        val clientName = payload["client_name"]?.jsonPrimitive?.contentOrNull.orEmpty()
        val sessionToken = payload["session_token"]?.jsonPrimitive?.contentOrNull.orEmpty()
        val nonceHex = payload["nonce_hex"]?.jsonPrimitive?.contentOrNull.orEmpty()
        val clientProofHex = payload["client_proof_hex"]?.jsonPrimitive?.contentOrNull.orEmpty()
        val sessionReqId = payload["session_req_id"]?.jsonPrimitive?.contentOrNull.orEmpty()
        val authVerifying = payload["auth_verifying"]?.jsonPrimitive?.booleanOrNull == true
        val iceServers = parseIceServers(payload["ice_servers"])

        if (sessionId.isBlank()) return

        if (!authVerifying || nonceHex.isBlank() || clientProofHex.isBlank()) {
            // 兼容分支：服务端已自行完成校验（历史 legacy 流程），直接进入会话。
            currentSessionId = sessionId
            currentSessionToken = sessionToken
            listener.onAuthorized(sessionId, sessionToken, clientName, iceServers)
            return
        }

        authExec.execute {
            if (stopped) return@execute
            // session_req_id 为空时按 PC 被控端实现回落到 session_id。
            val reqId = sessionReqId.ifBlank { sessionId }
            val matchedKey = identity.verifyClientProof(nonceHex, reqId, clientProofHex)
            if (matchedKey == null) {
                sendEnvelope(
                    type = "auth",
                    sessionId = sessionId,
                    payload = buildJsonObject {
                        put("ok", false)
                        put("session_id", sessionId)
                        put("error", "密码错误")
                    }
                )
                return@execute
            }
            val hostProof = identity.computeHostProofHex(matchedKey, nonceHex, clientId)
            sendEnvelope(
                type = "auth",
                sessionId = sessionId,
                payload = buildJsonObject {
                    put("ok", true)
                    put("session_id", sessionId)
                    put("host_proof_hex", hostProof)
                    put("nonce_hex", nonceHex)
                }
            )
            currentSessionId = sessionId
            currentSessionToken = sessionToken
            listener.onAuthorized(sessionId, sessionToken, clientName, iceServers)
        }
    }

    private fun parseIceServers(element: JsonElement?): List<HostIceServer> {
        val array = element as? JsonArray ?: return emptyList()
        return array.mapNotNull { item ->
            val obj = item as? JsonObject ?: return@mapNotNull null
            val urls = (obj["urls"] as? JsonArray)
                ?.mapNotNull { it.jsonPrimitive.contentOrNull }
                .orEmpty()
            if (urls.isEmpty()) return@mapNotNull null
            HostIceServer(
                urls = urls,
                username = obj["username"]?.jsonPrimitive?.contentOrNull,
                credential = obj["credential"]?.jsonPrimitive?.contentOrNull
            )
        }
    }

    private fun sendEnvelope(type: String, sessionId: String?, payload: JsonObject): Boolean {
        val ws = webSocket ?: return false
        if (!registered && type != "register") return false
        val envelope = buildJsonObject {
            put("type", type)
            put("request_id", UUID.randomUUID().toString())
            put("session_id", sessionId?.let { JsonPrimitive(it) } ?: JsonNull)
            put("ts_ms", System.currentTimeMillis())
            put("payload", payload)
        }
        return ws.send(envelope.toString())
    }
}
