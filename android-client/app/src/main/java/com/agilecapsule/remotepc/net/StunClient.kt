package com.agilecapsule.remotepc.net

import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.SocketTimeoutException
import java.util.Random

/**
 * 最小 STUN（RFC 5389）客户端：只做 Binding Request / 解析映射地址。
 * 与 Android 无关，可在 JVM 单元测试里直连真实服务器验证。
 */
internal object StunClient {

    data class Reply(val address: InetSocketAddress, val rttMs: Long)

    fun newSocket(ipv6: Boolean): DatagramSocket {
        return try {
            if (ipv6) {
                DatagramSocket(0, InetAddress.getByName("::"))
            } else {
                DatagramSocket(0, InetAddress.getByName("0.0.0.0"))
            }
        } catch (_: Throwable) {
            DatagramSocket()
        }
    }

    fun resolve(host: String, ipv6: Boolean): InetAddress? {
        return try {
            val all = InetAddress.getAllByName(host)
            all.firstOrNull { addr ->
                if (ipv6) {
                    addr is Inet6Address && !addr.isLinkLocalAddress && !addr.isLoopbackAddress
                } else {
                    addr is Inet4Address
                }
            }
        } catch (_: Throwable) {
            null
        }
    }

    fun query(socket: DatagramSocket, target: InetSocketAddress, timeoutMs: Int): Reply? {
        val txId = ByteArray(12)
        Random().nextBytes(txId)

        val req = ByteArray(20)
        req[0] = 0x00; req[1] = 0x01           // Binding Request
        req[2] = 0x00; req[3] = 0x00           // attributes length 0
        req[4] = 0x21; req[5] = 0x12
        req[6] = 0xA4.toByte(); req[7] = 0x42.toByte()   // magic cookie
        System.arraycopy(txId, 0, req, 8, 12)

        val start = System.nanoTime()
        try {
            socket.send(DatagramPacket(req, req.size, target))
            socket.soTimeout = timeoutMs
            val buf = ByteArray(1500)
            val deadline = start + timeoutMs * 1_000_000L
            while (System.nanoTime() < deadline) {
                val resp = DatagramPacket(buf, buf.size)
                try {
                    socket.receive(resp)
                } catch (_: SocketTimeoutException) {
                    return null
                }
                if (resp.length < 20) continue
                var sameTx = true
                for (i in 0 until 12) {
                    if (buf[8 + i] != txId[i]) { sameTx = false; break }
                }
                if (!sameTx) continue
                val type = ((buf[0].toInt() and 0xFF) shl 8) or (buf[1].toInt() and 0xFF)
                if (type != 0x0101) continue          // Binding Success Response
                val mapped = parseMappedAddress(buf, resp.length, txId) ?: continue
                return Reply(mapped, (System.nanoTime() - start) / 1_000_000)
            }
            return null
        } catch (_: Throwable) {
            return null
        }
    }

    private fun parseMappedAddress(buf: ByteArray, totalLen: Int, txId: ByteArray): InetSocketAddress? {
        var offset = 20
        while (offset + 4 <= totalLen) {
            val aType = ((buf[offset].toInt() and 0xFF) shl 8) or (buf[offset + 1].toInt() and 0xFF)
            val aLen = ((buf[offset + 2].toInt() and 0xFF) shl 8) or (buf[offset + 3].toInt() and 0xFF)
            val body = offset + 4
            if (body + aLen > totalLen) break

            if (aType == 0x0020 || aType == 0x0001) {   // XOR-MAPPED / MAPPED
                val family = buf[body + 1].toInt() and 0xFF
                val rawPort = ((buf[body + 2].toInt() and 0xFF) shl 8) or (buf[body + 3].toInt() and 0xFF)
                val xor = aType == 0x0020
                val port = if (xor) rawPort xor 0x2112 else rawPort

                if (family == 0x01 && aLen >= 8) {
                    var v = ((buf[body + 4].toInt() and 0xFF) shl 24) or
                        ((buf[body + 5].toInt() and 0xFF) shl 16) or
                        ((buf[body + 6].toInt() and 0xFF) shl 8) or
                        (buf[body + 7].toInt() and 0xFF)
                    if (xor) v = v xor 0x2112A442
                    val octets = byteArrayOf(
                        ((v ushr 24) and 0xFF).toByte(),
                        ((v ushr 16) and 0xFF).toByte(),
                        ((v ushr 8) and 0xFF).toByte(),
                        (v and 0xFF).toByte()
                    )
                    return InetSocketAddress(InetAddress.getByAddress(octets), port)
                }
                if (family == 0x02 && aLen >= 20) {
                    val octets = ByteArray(16)
                    val magic = byteArrayOf(0x21, 0x12, 0xA4.toByte(), 0x42.toByte())
                    for (i in 0 until 16) {
                        val src = buf[body + 4 + i].toInt() and 0xFF
                        val mask = if (xor) {
                            if (i < 4) magic[i].toInt() and 0xFF else txId[i - 4].toInt() and 0xFF
                        } else 0
                        octets[i] = (src xor mask).toByte()
                    }
                    return InetSocketAddress(InetAddress.getByAddress(octets), port)
                }
            }
            offset = body + aLen
            val pad = (4 - (aLen % 4)) % 4
            offset += pad
        }
        return null
    }
}
