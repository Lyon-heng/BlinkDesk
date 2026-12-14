package com.agilecapsule.remotepc.host

import android.os.Build
import android.util.Log
import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetSocketAddress
import java.net.SocketTimeoutException

/**
 * 被控端 UDP 48899 应答器。
 *
 * 电脑端向局域网广播 `P2PREMOTE_DISCOVER_V1`，本类在 0.0.0.0:48899 监听并单播回一段 JSON，
 * 让电脑端的设备列表里直接出现这台手机。应答内容只包含发现所需的最小信息：
 * 设备 ID、型号名、短码、局域网免密口令与 `version=android` 标记；
 * 不含连接密码、盐与公钥。
 *
 * 只在被控服务运行期间开启；端口被占用时静默放弃，不影响被控主流程。
 */
class HostLanResponder private constructor(
    private val identity: HostIdentity,
    private val wsPort: Int
) {

    @Volatile
    private var running = false

    private var socket: DatagramSocket? = null
    private var thread: Thread? = null

    private fun bindAndStart(): Boolean {
        val bound = runCatching {
            DatagramSocket(null).apply {
                reuseAddress = true
                bind(InetSocketAddress(DISCOVERY_PORT))
                soTimeout = 500
            }
        }.getOrElse { error ->
            Log.w(TAG, "UDP $DISCOVERY_PORT 监听失败（可能被占用），局域网发现不可用: ${error.message}")
            return false
        }
        socket = bound
        running = true
        thread = Thread({ loop(bound) }, "host-lan-responder").apply {
            isDaemon = true
            start()
        }
        return true
    }

    private fun loop(sock: DatagramSocket) {
        val reply = buildReply().toByteArray(Charsets.UTF_8)
        val buffer = ByteArray(512)
        while (running) {
            val packet = DatagramPacket(buffer, buffer.size)
            try {
                sock.receive(packet)
            } catch (_: SocketTimeoutException) {
                continue
            } catch (t: Throwable) {
                if (!running) break
                continue
            }
            val probe = String(packet.data, 0, packet.length, Charsets.UTF_8).trim()
            if (!probe.startsWith(DISCOVERY_MAGIC)) continue
            runCatching {
                sock.send(DatagramPacket(reply, reply.size, packet.address, packet.port))
            }
        }
    }

    private fun buildReply(): String = JSONObject().apply {
        put("t", "p2premote.host")
        put("v", 1)
        put("device_id", identity.deviceId)
        put("name", identity.deviceName.ifBlank { Build.MODEL })
        put("pair_code", identity.pairCode)
        put("ws_port", wsPort)
        put("passwordless", true)
        put("lan_secret", identity.lanPasswordlessSecret())
        put("version", "android")
    }.toString()

    fun stop() {
        running = false
        runCatching { socket?.close() }
        socket = null
        thread = null
    }

    companion object {
        private const val TAG = "HostLanResponder"
        private const val DISCOVERY_PORT = 48899
        private const val DISCOVERY_MAGIC = "P2PREMOTE_DISCOVER_V1"

        /** 启动应答器；端口被占用时返回 null（不影响被控）。 */
        fun start(identity: HostIdentity, wsPort: Int = 0): HostLanResponder? {
            val responder = HostLanResponder(identity, wsPort)
            return if (responder.bindAndStart()) responder else null
        }
    }
}
