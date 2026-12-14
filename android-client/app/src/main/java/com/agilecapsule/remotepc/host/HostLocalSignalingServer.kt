package com.agilecapsule.remotepc.host

import android.util.Base64
import android.util.Log
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.add
import kotlinx.serialization.json.buildJsonObject
import kotlinx.serialization.json.contentOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonPrimitive
import kotlinx.serialization.json.put
import kotlinx.serialization.json.putJsonArray
import kotlinx.serialization.json.putJsonObject
import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.EOFException
import java.io.InputStream
import java.io.OutputStream
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketException
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.UUID
import java.util.concurrent.Executors

/**
 * 手机被控端内置的轻量级本地 WebSocket 信令服务（RFC 6455，零外部依赖）。
 *
 * 作用：让另一台手机（或电脑）在同一 Wi-Fi / 热点下**完全无需依赖电脑或公网服务器**，
 * 即可直接连接本机 `ws://<手机IP>:<port>/ws`，走完全相同的零知识 ZK 鉴权与 WebRTC 协商。
 * 与外部 [HostSignalingClient] 并行共存，互不冲突。
 */
class HostLocalSignalingServer(
    private val identity: HostIdentity,
    private val profileProvider: () -> HostDeviceProfile,
    private val listener: Listener
) {
    interface Listener {
        fun onLocalClientAuthorized(sessionId: String, sessionToken: String, clientName: String)
        fun onLocalOffer(sessionId: String, sessionToken: String, sdp: String)
        fun onLocalIceCandidate(sessionId: String, sdpMid: String, sdpMLineIndex: Int, candidate: String)
        fun onLocalSessionClosed(sessionId: String, reason: String)
    }

    private val tag = "HostLocalSig"
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }
    private val rng = SecureRandom()
    private val workerExec = Executors.newCachedThreadPool()

    @Volatile
    private var running = false
    private var serverSocket: ServerSocket? = null
    private var acceptThread: Thread? = null

    @Volatile
    var listeningPort: Int = 0
        private set

    @Volatile
    private var activeClient: ClientConn? = null

    @Volatile
    private var activeSessionId: String = ""

    fun start(preferredPorts: IntArray = intArrayOf(8445, 8446, 8447, 8448, 8449, 8450)): Int {
        if (running) return listeningPort
        var bound: ServerSocket? = null
        for (port in preferredPorts) {
            val attempt = runCatching {
                ServerSocket().apply {
                    reuseAddress = true
                    bind(InetSocketAddress(port))
                }
            }.getOrNull()
            if (attempt != null) {
                bound = attempt
                break
            }
        }
        if (bound == null) {
            Log.w(tag, "无法绑定本地手机信令端口")
            return 0
        }
        serverSocket = bound
        listeningPort = bound.localPort
        running = true
        acceptThread = Thread({ acceptLoop(bound) }, "host-local-ws-accept").apply {
            isDaemon = true
            start()
        }
        Log.i(tag, "手机本地直连信令已监听 ws://0.0.0.0:$listeningPort/ws")
        return listeningPort
    }

    fun isActiveSession(sessionId: String): Boolean =
        sessionId.isNotBlank() && sessionId == activeSessionId && activeClient != null

    fun sendAnswer(sessionId: String, sessionToken: String, sdp: String): Boolean {
        val conn = activeClient ?: return false
        if (sessionId != activeSessionId) return false
        val payload = buildJsonObject {
            put("session_token", sessionToken)
            put("sdp", sdp)
        }
        return conn.sendEnvelope("answer", sessionId, payload)
    }

    fun sendIceCandidate(
        sessionId: String,
        sessionToken: String,
        sdpMid: String,
        sdpMLineIndex: Int,
        candidate: String
    ): Boolean {
        val conn = activeClient ?: return false
        if (sessionId != activeSessionId) return false
        val payload = buildJsonObject {
            put("session_token", sessionToken)
            put("candidate", candidate)
            put("sdp_mid", sdpMid)
            put("sdp_m_line_index", sdpMLineIndex)
        }
        return conn.sendEnvelope("ice_candidate", sessionId, payload)
    }

    /** 主动拒绝或终止当前本地直连会话（例如用户在按需授权弹窗中点了取消）。 */
    fun closeSession(sessionId: String, reason: String, message: String = "") {
        val conn = activeClient ?: return
        if (sessionId.isNotBlank() && sessionId != activeSessionId) return
        val sid = activeSessionId
        activeSessionId = ""
        activeClient = null
        runCatching {
            conn.sendEnvelope(
                "disconnect",
                sid.ifBlank { null },
                buildJsonObject {
                    put("reason", reason)
                    if (message.isNotBlank()) put("message", message)
                }
            )
        }
        runCatching { conn.close() }
    }

    fun stop() {
        running = false
        listeningPort = 0
        activeSessionId = ""
        runCatching { activeClient?.close() }
        activeClient = null
        runCatching { serverSocket?.close() }
        serverSocket = null
        acceptThread = null
        runCatching { workerExec.shutdownNow() }
    }

    private fun acceptLoop(srv: ServerSocket) {
        while (running) {
            val sock = try {
                srv.accept()
            } catch (_: SocketException) {
                break
            } catch (t: Throwable) {
                if (!running) break
                continue
            }
            workerExec.execute { handleSocket(sock) }
        }
    }

    private fun handleSocket(socket: Socket) {
        var conn: ClientConn? = null
        var ownedSessionId = ""
        try {
            socket.tcpNoDelay = true
            socket.soTimeout = 0
            val input = BufferedInputStream(socket.getInputStream())
            val output = socket.getOutputStream()

            if (!performWebSocketHandshake(input, output)) {
                runCatching { socket.close() }
                return
            }

            val client = ClientConn(socket, output)
            conn = client
            var issuedNonceHex = ""

            while (running && !socket.isClosed) {
                val frame = readWsFrame(input) ?: break
                when (frame.opcode) {
                    0x8 -> { // Close
                        client.sendControl(0x8, ByteArray(0))
                        break
                    }
                    0x9 -> { // Ping -> Pong
                        client.sendControl(0xA, frame.payload)
                    }
                    0xA -> { // Pong
                    }
                    0x1 -> { // Text JSON envelope
                        val text = String(frame.payload, Charsets.UTF_8)
                        val env = runCatching { json.parseToJsonElement(text) as? JsonObject }.getOrNull()
                            ?: continue
                        val type = env["type"]?.jsonPrimitive?.contentOrNull ?: continue
                        val reqId = env["request_id"]?.jsonPrimitive?.contentOrNull
                        val envSessionId = env["session_id"]?.jsonPrimitive?.contentOrNull.orEmpty()
                        val payload = env["payload"] as? JsonObject ?: buildJsonObject {}

                        when (type) {
                            "query" -> {
                                val filter = payload["device_id"]?.jsonPrimitive?.contentOrNull.orEmpty().trim()
                                val matches = filter.isEmpty() ||
                                    filter == identity.deviceId ||
                                    filter.equals(identity.pairCode, ignoreCase = true)
                                issuedNonceHex = randomHex(16)
                                val prof = profileProvider()
                                val respPayload = buildJsonObject {
                                    putJsonArray("devices") {
                                        if (matches) {
                                            add(buildJsonObject {
                                                put("device_id", identity.deviceId)
                                                put("pair_code", identity.pairCode)
                                                put("device_name", identity.deviceName)
                                                put("os", identity.os)
                                                putJsonArray("lan_ips") { prof.lanIps.forEach { add(it) } }
                                                put("resolution", prof.resolution)
                                                put("scale_factor", prof.scaleFactor)
                                                putJsonArray("codecs") { add("H264") }
                                                put("busy", false)
                                                put("auth_mode", "zk_argon2id")
                                                put("pwd_salt_hex", identity.pwdSaltHex)
                                                put("challenge_nonce", issuedNonceHex)
                                                put("ed25519_pub_key_b64", identity.publicKeyB64)
                                                put("identity_fingerprint", identity.identityFingerprint)
                                            })
                                        }
                                    }
                                }
                                client.sendEnvelope("query", null, respPayload, reqId)
                            }

                            "auth" -> {
                                val target = payload["device_id"]?.jsonPrimitive?.contentOrNull.orEmpty().trim()
                                val targetOk = target.isEmpty() ||
                                    target == identity.deviceId ||
                                    target.equals(identity.pairCode, ignoreCase = true)
                                if (!targetOk) {
                                    client.sendEnvelope(
                                        "auth",
                                        null,
                                        buildJsonObject {
                                            put("ok", false)
                                            put("error", "目标手机不匹配")
                                        },
                                        reqId
                                    )
                                    continue
                                }

                                val nonceHex = payload["nonce_hex"]?.jsonPrimitive?.contentOrNull.orEmpty()
                                    .ifBlank { issuedNonceHex }
                                val clientProof = payload["client_proof_hex"]?.jsonPrimitive?.contentOrNull.orEmpty()
                                val sessionReqId = payload["session_req_id"]?.jsonPrimitive?.contentOrNull.orEmpty()
                                    .ifBlank { reqId.orEmpty() }
                                val plainPwd = payload["password"]?.jsonPrimitive?.contentOrNull.orEmpty()
                                val clientId = payload["client_id"]?.jsonPrimitive?.contentOrNull.orEmpty()
                                val clientName = payload["client_name"]?.jsonPrimitive?.contentOrNull.orEmpty()
                                    .ifBlank { "手机端" }

                                var hostProofHex = ""
                                val authed: Boolean
                                if (clientProof.isNotBlank() && nonceHex.isNotBlank()) {
                                    val matchedKey = identity.verifyClientProof(nonceHex, sessionReqId, clientProof)
                                    if (matchedKey != null) {
                                        hostProofHex = identity.computeHostProofHex(matchedKey, nonceHex, clientId)
                                        matchedKey.fill(0)
                                        authed = true
                                    } else {
                                        authed = false
                                    }
                                } else {
                                    authed = plainPwd == identity.password ||
                                        plainPwd == identity.lanPasswordlessSecret()
                                }

                                if (!authed) {
                                    client.sendEnvelope(
                                        "auth",
                                        null,
                                        buildJsonObject {
                                            put("ok", false)
                                            put("error", "密码错误，请核对 8 位连接密码")
                                        },
                                        reqId
                                    )
                                    continue
                                }

                                val sid = "local_${UUID.randomUUID().toString().replace("-", "").take(16)}"
                                val token = randomHex(24)
                                ownedSessionId = sid
                                activeClient?.takeIf { it !== client }?.let { prev ->
                                    runCatching { prev.close() }
                                }
                                activeClient = client
                                activeSessionId = sid

                                val authResp = buildJsonObject {
                                    put("ok", true)
                                    put("session_id", sid)
                                    put("session_token", token)
                                    put("device_id", identity.deviceId)
                                    if (hostProofHex.isNotBlank()) {
                                        put("host_proof_hex", hostProofHex)
                                    }
                                    put("identity_fingerprint", identity.identityFingerprint)
                                    putJsonArray("ice_servers") {}
                                }
                                client.sendEnvelope("auth", sid, authResp, reqId)
                                listener.onLocalClientAuthorized(sid, token, clientName)
                            }

                            "offer" -> {
                                val sdp = payload["sdp"]?.jsonPrimitive?.contentOrNull.orEmpty()
                                val token = payload["session_token"]?.jsonPrimitive?.contentOrNull.orEmpty()
                                val sid = envSessionId.ifBlank { ownedSessionId }
                                if (sdp.isNotBlank() && sid.isNotBlank()) {
                                    listener.onLocalOffer(sid, token, sdp)
                                }
                            }

                            "ice_candidate" -> {
                                val cand = payload["candidate"]?.jsonPrimitive?.contentOrNull.orEmpty()
                                val mid = payload["sdp_mid"]?.jsonPrimitive?.contentOrNull.orEmpty()
                                val idx = payload["sdp_m_line_index"]?.jsonPrimitive?.intOrNull ?: 0
                                val sid = envSessionId.ifBlank { ownedSessionId }
                                if (cand.isNotBlank() && sid.isNotBlank()) {
                                    listener.onLocalIceCandidate(sid, mid, idx, cand)
                                }
                            }

                            "heartbeat" -> {
                                client.sendEnvelope(
                                    "heartbeat",
                                    envSessionId.ifBlank { null },
                                    buildJsonObject { put("ok", true) },
                                    reqId
                                )
                            }

                            "disconnect" -> {
                                val reason = payload["reason"]?.jsonPrimitive?.contentOrNull ?: "CLIENT_DISCONNECT"
                                if (ownedSessionId.isNotBlank()) {
                                    listener.onLocalSessionClosed(ownedSessionId, reason)
                                    ownedSessionId = ""
                                }
                                break
                            }
                        }
                    }
                }
            }
        } catch (t: Throwable) {
            if (running) {
                Log.d(tag, "本地信令客户端连接结束: ${t.message}")
            }
        } finally {
            if (conn != null && activeClient === conn) {
                activeClient = null
                if (ownedSessionId.isNotBlank() && activeSessionId == ownedSessionId) {
                    activeSessionId = ""
                    listener.onLocalSessionClosed(ownedSessionId, "WS_CLOSED")
                }
            }
            runCatching { socket.close() }
        }
    }

    private fun performWebSocketHandshake(input: InputStream, output: OutputStream): Boolean {
        val headerBuf = ByteArrayOutputStream()
        var matched = 0
        while (headerBuf.size() < 8192) {
            val b = input.read()
            if (b == -1) return false
            headerBuf.write(b)
            matched = when {
                matched == 0 && b == '\r'.code -> 1
                matched == 1 && b == '\n'.code -> 2
                matched == 2 && b == '\r'.code -> 3
                matched == 3 && b == '\n'.code -> 4
                b == '\r'.code -> 1
                else -> 0
            }
            if (matched == 4) break
        }
        val headers = headerBuf.toString("UTF-8")
        var wsKey: String? = null
        for (line in headers.split("\r\n")) {
            val idx = line.indexOf(':')
            if (idx > 0) {
                val k = line.substring(0, idx).trim()
                if (k.equals("Sec-WebSocket-Key", ignoreCase = true)) {
                    wsKey = line.substring(idx + 1).trim()
                    break
                }
            }
        }
        if (wsKey.isNullOrBlank()) return false
        val acceptRaw = MessageDigest.getInstance("SHA-1")
            .digest((wsKey + WS_GUID).toByteArray(Charsets.US_ASCII))
        val accept = Base64.encodeToString(acceptRaw, Base64.NO_WRAP)
        val resp = "HTTP/1.1 101 Switching Protocols\r\n" +
            "Upgrade: websocket\r\n" +
            "Connection: Upgrade\r\n" +
            "Sec-WebSocket-Accept: $accept\r\n\r\n"
        output.write(resp.toByteArray(Charsets.US_ASCII))
        output.flush()
        return true
    }

    private data class WsFrame(val opcode: Int, val payload: ByteArray)

    private fun readWsFrame(input: InputStream): WsFrame? {
        var accOpcode = -1
        val acc = ByteArrayOutputStream()
        while (true) {
            val b0 = input.read()
            if (b0 == -1) return null
            val b1 = input.read()
            if (b1 == -1) return null
            val fin = (b0 and 0x80) != 0
            val opcode = b0 and 0x0F
            val masked = (b1 and 0x80) != 0
            var len = (b1 and 0x7F).toLong()
            if (len == 126L) {
                val hi = input.read()
                val lo = input.read()
                if (hi == -1 || lo == -1) return null
                len = ((hi shl 8) or lo).toLong()
            } else if (len == 127L) {
                var v = 0L
                for (i in 0 until 8) {
                    val c = input.read()
                    if (c == -1) return null
                    v = (v shl 8) or (c.toLong() and 0xFF)
                }
                len = v
            }
            if (len < 0 || len > 4 * 1024 * 1024) return null
            val mask = if (masked) readExact(input, 4) else null
            val data = readExact(input, len.toInt())
            if (mask != null) {
                for (i in data.indices) {
                    data[i] = (data[i].toInt() xor mask[i and 3].toInt()).toByte()
                }
            }
            // 控制帧（Close/Ping/Pong）直接返回
            if (opcode >= 0x8) {
                return WsFrame(opcode, data)
            }
            if (accOpcode == -1) accOpcode = opcode
            acc.write(data)
            if (fin) {
                return WsFrame(accOpcode, acc.toByteArray())
            }
        }
    }

    private fun readExact(input: InputStream, n: Int): ByteArray {
        val buf = ByteArray(n)
        var off = 0
        while (off < n) {
            val r = input.read(buf, off, n - off)
            if (r == -1) throw EOFException("ws eof")
            off += r
        }
        return buf
    }

    private fun randomHex(bytes: Int): String {
        val b = ByteArray(bytes)
        rng.nextBytes(b)
        val sb = StringBuilder(bytes * 2)
        for (v in b) sb.append(String.format("%02x", v))
        return sb.toString()
    }

    private inner class ClientConn(
        private val socket: Socket,
        private val output: OutputStream
    ) {
        private val writeLock = Any()

        fun sendEnvelope(
            type: String,
            sessionId: String?,
            payload: JsonObject,
            requestId: String? = UUID.randomUUID().toString()
        ): Boolean {
            val env = buildJsonObject {
                put("type", type)
                if (!requestId.isNullOrBlank()) put("request_id", requestId)
                if (!sessionId.isNullOrBlank()) put("session_id", sessionId)
                put("ts_ms", System.currentTimeMillis())
                put("payload", payload)
            }.toString()
            return sendFrame(0x1, env.toByteArray(Charsets.UTF_8))
        }

        fun sendControl(opcode: Int, payload: ByteArray): Boolean = sendFrame(opcode, payload)

        private fun sendFrame(opcode: Int, payload: ByteArray): Boolean = synchronized(writeLock) {
            runCatching {
                val len = payload.size
                val header = ByteArrayOutputStream(10)
                header.write(0x80 or (opcode and 0x0F))
                when {
                    len < 126 -> header.write(len)
                    len <= 65535 -> {
                        header.write(126)
                        header.write((len shr 8) and 0xFF)
                        header.write(len and 0xFF)
                    }
                    else -> {
                        header.write(127)
                        val l = len.toLong()
                        for (shift in 56 downTo 0 step 8) {
                            header.write(((l shr shift) and 0xFF).toInt())
                        }
                    }
                }
                output.write(header.toByteArray())
                if (len > 0) output.write(payload)
                output.flush()
                true
            }.getOrDefault(false)
        }

        fun close() {
            runCatching { socket.close() }
        }
    }

    companion object {
        private const val WS_GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"
    }
}
