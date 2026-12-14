package com.agilecapsule.remotepc.net

import android.util.Log
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import javax.crypto.Cipher
import javax.crypto.spec.GCMParameterSpec
import javax.crypto.spec.SecretKeySpec

/**
 * B1：局域网独立 UDP 视频接收通道。
 *
 * 视频不再经过 WebRTC 的 jitter buffer（那是 50~70ms 延迟的主因），
 * 而是自己收 UDP：按 frame_id 重组、单丢包用 XOR 校验片恢复、
 * 恢复不了的帧直接丢并请求 IDR。局域网固定码率，不做拥塞控制。
 *
 * 包头 32 字节，与 pc-agent/src/udp_video.rs 保持一致。
 */
class UdpVideoChannel(
    private val onFrame: (data: ByteArray, isKeyframe: Boolean, ptsUs: Long) -> Unit,
    private val onIdrRequest: () -> Unit,
    private val onLog: (String) -> Unit = {}
) {
    companion object {
        private const val TAG = "UdpVideo"
        private const val HEADER_LEN = 32
        /** 控制包末尾截断的 HMAC-SHA256 鉴权标签长度（128 bit）。 */
        private const val CTRL_MAC_LEN = 16
        /** 单片明文上限：1200 MTU − 32 头 − 16 GCM tag。 */
        private const val PLAIN_MAX = 1152
        /** 单片密文上限（明文 + tag）。 */
        private const val PAYLOAD_MAX = PLAIN_MAX + 16
        /** 数据面加密方向位，与 pc-agent/src/udp_video.rs 一致。 */
        private const val DIR_UP = 0
        private const val DIR_DOWN = 1
        private val MAGIC = byteArrayOf('A'.code.toByte(), 'C'.code.toByte(), 'V'.code.toByte(), '1'.code.toByte())

        private const val T_DATA = 1
        private const val T_PARITY = 2
        private const val T_HELLO = 3
        private const val T_HELLO_ACK = 4
        private const val T_PING = 5
        private const val T_PONG = 6
        private const val T_IDR_REQ = 7
        private const val T_BYE = 8

        private const val FLAG_KEYFRAME = 0x01
        private const val FLAG_AUTH = 0x02

        private const val PING_INTERVAL_MS = 500L
        private const val BUCKET_TTL_MS = 250L
        /** 60fps 下 250ms 内存活的帧有十几帧，桶上限必须大于这个数，否则正常帧会被挤掉。 */
        private const val MAX_BUCKETS = 24
        private const val IDR_COOLDOWN_MS = 800L
    }

    private var socket: DatagramSocket? = null
    /**
     * 公网打洞回调：参数是（本机全局 IPv6, 本机源端口）。
     * 由上层通过控制通道发给服务端，让它先出站把光猫的防火墙状态打开。
     */
    var onNeedPunch: ((String, Int) -> Unit)? = null
    private var peer: InetAddress? = null
    private var peerPort = 0
    private var token: ByteArray = ByteArray(0)
    /** 数据面解密器：密钥由 token 经 HKDF-SHA256 派生，与服务端一致。 */
    private var crypto: UdpCrypto? = null
    private val decryptFails = AtomicInteger(0)
    private val running = AtomicBoolean(false)
    private val seq = AtomicInteger(1)
    private val pingsSent = AtomicInteger(0)

    /** 客户端墙钟（epoch 微秒），和服务端 now_us() 同一基准，用于算时钟偏移。 */
    private fun clientUs(): Long = System.currentTimeMillis() * 1000L

    @Volatile private var clockOffsetUs = 0L
    @Volatile private var bestRttUs = Long.MAX_VALUE
    @Volatile var clockReady = false
        private set

    /** 最近一次收到 PONG 的时刻；0 表示还没通过 PONG。回退判定只看它。 */
    @Volatile var lastPongAt = 0L
        private set

    /** 最近一次 PONG 实测 RTT（毫秒），用于上报给主机拥塞控制。 */
    @Volatile var lastRttMs = 0
        private set

    /** 把服务端时间戳换算到客户端时钟。未校准时返回 0。 */
    fun clientTimeOf(serverUs: Long): Long = if (clockReady) serverUs - clockOffsetUs else 0L
    private var lastIdrMs = 0L

    /** 握手是否已被对端确认；没确认前 ping 循环会重发 HELLO（丢包/重启都能自愈）。 */
    @Volatile
    private var helloAcked = false

    /** 统计：收包数、丢帧数、FEC 恢复次数、交付帧数。 */
    val packetsReceived = AtomicInteger(0)
    val framesDropped = AtomicInteger(0)
    val fecRecovered = AtomicInteger(0)
    val framesDelivered = AtomicInteger(0)

    private val buckets = LinkedHashMap<Int, Bucket>()

    private class Bucket(
        val sliceCnt: Int,
        val totalLen: Int,
        val isKeyframe: Boolean,
        val ptsUs: Long
    ) {
        val slices = arrayOfNulls<ByteArray>(sliceCnt)
        var parity: ByteArray? = null
        var received = 0
        var firstSeenMs = System.currentTimeMillis()
        var delivered = false
    }

    private data class Picked(
        val socket: DatagramSocket,
        val addr: InetAddress,
        val port: Int,
        val label: String
    )

    /**
     * 按顺序试候选地址，谁先回 HELLO_ACK 用谁。
     *
     * 局域网走 IPv4，公网优先 IPv6（无 NAT，不需要 STUN 和端口映射）。
     * 探测用的 socket 命中后直接接着用，避免换 socket 让服务端记的 peer 端口失效。
     */
    private fun probe(hosts: List<Pair<String, Int>>): Picked? {
        val buf = ByteArray(2048)
        for ((host, port) in hosts) {
            val addr = runCatching { InetAddress.getByName(host) }.getOrNull() ?: continue
            val s = try {
                openSocket(addr)
            } catch (e: Exception) {
                onLog("UDP 候选 $host:$port 建 socket 失败: ${e.message}")
                continue
            }
            try {
                s.soTimeout = 200
                runCatching { s.receiveBufferSize = 1 shl 20 }

                // 每 200ms 重发一次 HELLO：避免单包丢包或早于服务端打洞抵达时干等整个超时窗口。
                fun waitAck(timeoutMs: Long): Boolean {
                    val hello = buildPacket(T_HELLO, 0, token, 0)
                    s.send(DatagramPacket(hello, hello.size, addr, port))
                    var nextSend = System.currentTimeMillis() + 200L
                    val deadline = System.currentTimeMillis() + timeoutMs
                    while (System.currentTimeMillis() < deadline) {
                        val now = System.currentTimeMillis()
                        if (now >= nextSend) {
                            runCatching { s.send(DatagramPacket(hello, hello.size, addr, port)) }
                            nextSend = now + 200L
                        }
                        val pkt = DatagramPacket(buf, buf.size)
                        try {
                            s.receive(pkt)
                        } catch (_: java.net.SocketTimeoutException) {
                            continue
                        }
                        if (pkt.length >= HEADER_LEN &&
                            buf[0] == MAGIC[0] && buf[1] == MAGIC[1] &&
                            buf[2] == MAGIC[2] && buf[3] == MAGIC[3] &&
                            (buf[4].toInt() and 0xFF) == T_HELLO_ACK &&
                            verifyCtrlIfPresent(buf, pkt.length)
                        ) {
                            return true
                        }
                    }
                    return false
                }

                // 局域网/WireGuard IPv4 RTT 均在 5~60ms 内，450ms（发 2~3 次 HELLO）已足够；
                // 公网无 WG 时无需白等 1.2s，可快速切到 IPv6 打洞。
                val firstTimeoutMs = if (addr is java.net.Inet6Address) 500L else 450L
                if (waitAck(firstTimeoutMs)) {
                    onLog("UDP 候选 $host:$port 命中")
                    return Picked(s, addr, port, "$host:$port")
                }

                // 公网 IPv6：家用光猫的防火墙是有状态的，只放行"本机先出站"的流。
                // 客户端单方面打来的 HELLO 属于新入站流，会被静默丢弃。
                // 所以先把自己这一侧的地址告诉服务端，让它先出站打洞，
                // 短等 200ms 后由 waitAck 每 200ms 持续发 HELLO，光猫一开孔即刻命中（总耗时 ~1.2~1.5s）。
                if (addr is java.net.Inet6Address) {
                    // 必须上报内核真实会用的源地址：IPv6 隐私扩展下出站偏好临时地址，
                    // 而遍历网卡拿到的往往是 mngtmpaddr，两者不是同一个地址，
                    // 光猫的 conntrack 按五元组匹配，源地址错一个字节就打不通。
                    runCatching { s.connect(addr, port) }
                    val self = (runCatching { s.localAddress }.getOrNull() as? java.net.Inet6Address)
                        ?.hostAddress?.substringBefore('%')
                        ?: localGlobalV6()
                    if (self != null) {
                        onLog("UDP 候选 $host:$port 首次无响应，请求服务端打洞 -> $self:${s.localPort}")
                        onNeedPunch?.invoke(self, s.localPort)
                        Thread.sleep(200)
                        if (waitAck(2200)) {
                            onLog("UDP 候选 $host:$port 打洞后命中")
                            return Picked(s, addr, port, "$host:$port")
                        }
                    }
                }
            } catch (e: Throwable) {
                onLog("UDP 候选 $host:$port 探测异常: ${e.javaClass.simpleName} ${e.message}")
            }
            runCatching { s.close() }
            onLog("UDP 候选 $host:$port 无响应")
        }
        return null
    }

    /** 本机第一个全局 IPv6（排除回环/链路本地），用于告诉服务端往哪里打洞。 */
    private fun localGlobalV6(): String? = runCatching {
        val ifaces = java.net.NetworkInterface.getNetworkInterfaces()
        while (ifaces.hasMoreElements()) {
            val ni = ifaces.nextElement()
            if (!ni.isUp || ni.isLoopback) continue
            val addrs = ni.inetAddresses
            while (addrs.hasMoreElements()) {
                val a = addrs.nextElement()
                if (a is java.net.Inet6Address && !a.isLoopbackAddress && !a.isLinkLocalAddress) {
                    return@runCatching a.hostAddress?.substringBefore('%')
                }
            }
        }
        null
    }.getOrNull()

    /** IPv6 目标必须显式绑一个 v6 本地地址，否则 `DatagramSocket()` 只能发 IPv4。 */
    private fun openSocket(target: InetAddress): DatagramSocket {
        return if (target is java.net.Inet6Address) {
            val s = DatagramSocket(null)
            s.bind(java.net.InetSocketAddress(java.net.Inet6Address.getByName("::"), 0))
            s
        } else {
            DatagramSocket()
        }
    }

    fun start(hosts: List<Pair<String, Int>>, tokenHex: String): Boolean {
        stop()
        if (hosts.isEmpty()) return false
        return try {
            token = tokenHex.chunked(2).map { it.toInt(16).toByte() }.toByteArray()
            crypto = UdpCrypto(token)
            val picked = probe(hosts) ?: run {
                onLog("UDP 候选全部无响应")
                return false
            }
            val s = picked.socket
            socket = s
            peer = picked.addr
            peerPort = picked.port
            running.set(true)
            Thread({
                runCatching { android.os.Process.setThreadPriority(android.os.Process.THREAD_PRIORITY_URGENT_AUDIO) }
                receiveLoop(s)
            }, "udp-video-rx").apply {
                isDaemon = true
                priority = Thread.MAX_PRIORITY
            }.start()
            Thread({ pingLoop(s) }, "udp-video-ping").apply { isDaemon = true }.start()
            sendPacket(T_HELLO, 0, null, 0)
            onLog("UDP 视频通道已启动 -> ${picked.label} rcvbuf=${runCatching { s.receiveBufferSize }.getOrDefault(-1)}")
            true
        } catch (e: Exception) {
            Log.w(TAG, "start failed", e)
            onLog("UDP 通道启动失败: ${e.message}")
            stop()
            false
        }
    }

    /** 单地址入口，保留给内部/兼容调用。 */
    fun start(host: String, port: Int, tokenHex: String): Boolean =
        start(listOf(host to port), tokenHex)

    fun stop() {
        if (running.getAndSet(false)) {
            runCatching { sendPacket(T_BYE, 0, null, 0) }
        }
        runCatching { socket?.close() }
        socket = null
        buckets.clear()
    }

    fun isRunning(): Boolean = running.get()

    /** 解码端跟不上了（输入缓冲满/帧不完整）时，显式要一个关键帧重新对齐。 */
    fun requestIdr() {
        requestIdrIfAllowed()
    }

    private var lastStatAt = 0L
    private var lastStatPackets = 0

    private fun receiveLoop(s: DatagramSocket) {
        val buf = ByteArray(2048)
        lastStatAt = System.currentTimeMillis()
        while (running.get()) {
            try {
                val pkt = DatagramPacket(buf, buf.size)
                s.receive(pkt)
                if (pkt.length < HEADER_LEN) continue
                packetsReceived.incrementAndGet()
                handlePacketGuarded(buf, pkt.length)
                expireBuckets()
                val now = System.currentTimeMillis()
                if (now - lastStatAt >= 1000) {
                    val total = packetsReceived.get()
                    onLog(
                        "收包 $total (+${total - lastStatPackets}/s) 帧 $framesDelivered 丢 $framesDropped " +
                            "FEC $fecRecovered 桶 ${buckets.size} ping ${pingsSent.get()}"
                    )
                    lastStatPackets = total
                    lastStatAt = now
                }
            } catch (_: java.net.SocketTimeoutException) {
                expireBuckets()
                val now = System.currentTimeMillis()
                if (now - lastStatAt >= 1000) {
                    val total = packetsReceived.get()
                    onLog(
                        "收包 $total (+${total - lastStatPackets}/s) 帧 $framesDelivered 丢 $framesDropped " +
                            "FEC $fecRecovered 桶 ${buckets.size} ping ${pingsSent.get()}"
                    )
                    lastStatPackets = total
                    lastStatAt = now
                }
            } catch (e: Exception) {
                onLog("recv 退出: ${e.javaClass.simpleName} ${e.message}")
                break
            }
        }
    }

    private fun pingLoop(s: DatagramSocket) {
        while (running.get()) {
            try {
                Thread.sleep(PING_INTERVAL_MS)
                if (!running.get()) break
                if (!helloAcked) {
                    // 握手包丢了或主机端接收任务刚重启：重发 HELLO，直到收到 ACK
                    sendPacket(T_HELLO, 0, null, 0)
                } else {
                    sendPacket(T_PING, seq.getAndIncrement(), null, clientUs())
                    pingsSent.incrementAndGet()
                }
            } catch (_: InterruptedException) {
                break
            } catch (e: Exception) {
                if (running.get()) Log.w(TAG, "ping error", e)
            }
        }
    }

    /** 单个坏包不能把接收线程带走：抓异常写进日志继续收。 */
    private fun handlePacketGuarded(buf: ByteArray, len: Int) {
        try {
            handlePacket(buf, len)
        } catch (e: Throwable) {
            onLog("包处理异常: ${e.javaClass.simpleName} ${e.message}")
        }
    }

    private fun handlePacket(buf: ByteArray, len: Int) {
        if (buf[0] != MAGIC[0] || buf[1] != MAGIC[1] || buf[2] != MAGIC[2] || buf[3] != MAGIC[3]) return
        val type = buf[4].toInt() and 0xFF
        val flags = buf[5].toInt() and 0xFF
        val sliceIdx = u16(buf, 6)
        val sliceCnt = u16(buf, 8)
        val payloadLen = u16(buf, 10)
        val frameId = u32(buf, 12)
        val seqNo = u32(buf, 16)
        val ptsUs = u64(buf, 20)
        val totalLen = u32(buf, 28)

        when (type) {
            T_DATA -> {
                if (sliceCnt <= 0 || sliceCnt > 4096) return
                var b = buckets[frameId]
                if (b == null) {
                    b = Bucket(sliceCnt, totalLen, (flags and FLAG_KEYFRAME) != 0, ptsUs)
                    buckets[frameId] = b
                    while (buckets.size > MAX_BUCKETS) {
                        val oldest = buckets.keys.first()
                        buckets.remove(oldest)?.let { framesDropped.incrementAndGet() }
                    }
                }
                if (b.slices.size != sliceCnt) return
                if (b.slices[sliceIdx] == null) {
                    val copyLen = minOf(payloadLen, len - HEADER_LEN)
                    if (copyLen <= 0) return
                    val plain = decrypt(seqNo, buf, HEADER_LEN, copyLen) ?: return
                    b.slices[sliceIdx] = plain
                    b.received++
                }
                tryDeliver(frameId, b)
            }
            T_PARITY -> {
                val b = buckets[frameId] ?: return
                if (b.parity == null) {
                    val copyLen = minOf(payloadLen, len - HEADER_LEN)
                    if (copyLen <= 0) return
                    val plain = decrypt(seqNo, buf, HEADER_LEN, copyLen) ?: return
                    b.parity = plain
                    recoverWithParity(b)
                }
                tryDeliver(frameId, b)
            }
            T_HELLO_ACK -> {
                if (!verifyCtrlIfPresent(buf, len)) return
                helloAcked = true
                onLog("UDP 握手成功")
                // 解码器从关键帧起跑，握手后马上要一个 IDR
                sendPacket(T_IDR_REQ, seq.getAndIncrement(), null, 0)
            }
            T_PONG -> {
                if (!verifyCtrlIfPresent(buf, len)) return
                // 链路活性的唯一可靠证据：PONG 只反映往返通不通，与"画面有没有变化"无关。
                // （编码器按需出帧，静止桌面本来就可能几秒没有视频包，不能拿视频包判掉线。）
                lastPongAt = System.currentTimeMillis()
                // NTP 式估时钟偏移：pts 回显的是客户端发 PING 的时刻，
                // payload 8 字节是服务端收包时刻，收到时再取本地 t3。
                if (payloadLen >= 8 && len >= HEADER_LEN + 8) {
                    val t1 = ptsUs
                    val t2 = u64(buf, HEADER_LEN)
                    val t3 = clientUs()
                    if (t1 > 0 && t2 > 0 && t3 > t1) {
                        val rtt = t3 - t1
                        if (rtt in 0..2_000_000L) {
                            lastRttMs = (rtt / 1000L).toInt().coerceAtLeast(1)
                        }
                        val offset = t2 - (t1 + t3) / 2
                        // 只接受"正常往返"的样本：刚起流时 PING 可能排在关键帧后面，
                        // 那种几百毫秒的 RTT 会把时钟偏移估歪，之后每帧延迟都跟着错。
                        if (rtt in 0..150_000 && rtt < bestRttUs) {
                            bestRttUs = rtt
                            clockOffsetUs = offset
                            clockReady = true
                        }
                    }
                }
            }
            else -> {}
        }
    }

    /** 单包解不开（密钥不一致 / 被篡改）就丢弃，不能让坏包进重组。 */
    private fun decrypt(seqNo: Int, buf: ByteArray, off: Int, len: Int): ByteArray? {
        val c = crypto ?: return null
        val out = c.open(DIR_DOWN, seqNo, buf, off, len)
        if (out == null && decryptFails.incrementAndGet() % 200 == 1) {
            onLog("解密失败 ${decryptFails.get()} 个包（检查两端 token 是否一致）")
        }
        return out
    }

    private fun recoverWithParity(b: Bucket) {
        val parity = b.parity ?: return
        if (b.received != b.sliceCnt - 1) return
        val missing = b.slices.indexOfFirst { it == null }
        if (missing < 0) return
        val recovered = parity.copyOf()
        for (i in 0 until b.sliceCnt) {
            if (i == missing) continue
            val s = b.slices[i] ?: return
            for (j in s.indices) {
                if (j < recovered.size) recovered[j] = (recovered[j].toInt() xor s[j].toInt()).toByte()
            }
        }
        val sliceLen = if (missing == b.sliceCnt - 1) {
            (b.totalLen - missing * PLAIN_MAX).coerceIn(1, PLAIN_MAX)
        } else {
            PLAIN_MAX
        }
        if (recovered.size < sliceLen) return
        b.slices[missing] = recovered.copyOf(sliceLen)
        b.received++
        fecRecovered.incrementAndGet()
    }

    private fun tryDeliver(frameId: Int, b: Bucket) {
        if (b.delivered || b.received < b.sliceCnt) return
        b.delivered = true
        buckets.remove(frameId)
        val out = ByteArray(b.totalLen)
        var off = 0
        for (i in 0 until b.sliceCnt) {
            val s = b.slices[i] ?: return
            val n = minOf(s.size, out.size - off)
            if (n <= 0) break
            System.arraycopy(s, 0, out, off, n)
            off += n
        }
        framesDelivered.incrementAndGet()
        onFrame(out, b.isKeyframe, b.ptsUs)
    }

    private fun expireBuckets() {
        if (buckets.isEmpty()) return
        val now = System.currentTimeMillis()
        val it = buckets.entries.iterator()
        var lostAny = false
        while (it.hasNext()) {
            val e = it.next()
            if (now - e.value.firstSeenMs > BUCKET_TTL_MS) {
                it.remove()
                if (!e.value.delivered) {
                    framesDropped.incrementAndGet()
                    lostAny = true
                    // 关键帧丢了后面必然花屏，P 帧丢了参考链也断了，统一请 IDR。
                    requestIdrIfAllowed()
                }
            }
        }
        if (lostAny && buckets.size > 2) {
            while (buckets.size > MAX_BUCKETS) {
                buckets.remove(buckets.keys.first())
            }
        }
    }

    private fun requestIdrIfAllowed() {
        val now = System.currentTimeMillis()
        if (now - lastIdrMs < IDR_COOLDOWN_MS) return
        lastIdrMs = now
        onIdrRequest()
        sendPacket(T_IDR_REQ, seq.getAndIncrement(), null, 0)
    }

    /** 若服务端带了 FLAG_AUTH，必须通过 16B HMAC-SHA256 常量时间校验；未带位时兼容旧版主机。 */
    private fun verifyCtrlIfPresent(buf: ByteArray, len: Int): Boolean {
        if (len < HEADER_LEN) return false
        val flags = buf[5].toInt() and 0xFF
        if ((flags and FLAG_AUTH) == 0) return true
        val payloadLen = u16(buf, 10)
        val msgEnd = HEADER_LEN + payloadLen
        if (len < msgEnd + CTRL_MAC_LEN) return false
        val c = crypto ?: return false
        return c.verifyCtrl(buf, msgEnd, CTRL_MAC_LEN)
    }

    private fun buildPacket(type: Int, s: Int, body: ByteArray, ptsUs: Long): ByteArray {
        val c = crypto
        val msgLen = HEADER_LEN + body.size
        val signed = c != null
        val out = ByteArray(if (signed) msgLen + CTRL_MAC_LEN else msgLen)
        out[0] = MAGIC[0]; out[1] = MAGIC[1]; out[2] = MAGIC[2]; out[3] = MAGIC[3]
        out[4] = type.toByte()
        out[5] = if (signed) FLAG_AUTH.toByte() else 0
        writeU16(out, 6, 0)
        writeU16(out, 8, 0)
        writeU16(out, 10, body.size)
        writeU32(out, 12, 0)
        writeU32(out, 16, s)
        writeU64(out, 20, ptsUs)
        writeU32(out, 28, 0)
        if (body.isNotEmpty()) System.arraycopy(body, 0, out, HEADER_LEN, body.size)
        if (c != null) {
            val tag = c.signCtrl(out, msgLen)
            System.arraycopy(tag, 0, out, msgLen, CTRL_MAC_LEN)
        }
        return out
    }

    private fun sendPacket(type: Int, s: Int, payload: ByteArray?, ptsUs: Long) {
        val socket = socket ?: return
        val peer = peer ?: return
        val body = when (type) {
            T_HELLO -> token
            else -> payload ?: ByteArray(0)
        }
        val out = buildPacket(type, s, body, ptsUs)
        runCatching { socket.send(DatagramPacket(out, out.size, peer, peerPort)) }
    }

    private fun u16(b: ByteArray, o: Int) = (b[o].toInt() and 0xFF) or ((b[o + 1].toInt() and 0xFF) shl 8)
    private fun u32(b: ByteArray, o: Int): Int =
        (b[o].toInt() and 0xFF) or ((b[o + 1].toInt() and 0xFF) shl 8) or
            ((b[o + 2].toInt() and 0xFF) shl 16) or ((b[o + 3].toInt() and 0xFF) shl 24)
    private fun u64(b: ByteArray, o: Int): Long {
        var v = 0L
        for (i in 7 downTo 0) v = (v shl 8) or (b[o + i].toLong() and 0xFF)
        return v
    }
    private fun writeU16(b: ByteArray, o: Int, v: Int) {
        b[o] = (v and 0xFF).toByte(); b[o + 1] = ((v ushr 8) and 0xFF).toByte()
    }
    private fun writeU32(b: ByteArray, o: Int, v: Int) {
        for (i in 0..3) b[o + i] = ((v ushr (8 * i)) and 0xFF).toByte()
    }
    private fun writeU64(b: ByteArray, o: Int, v: Long) {
        for (i in 0..7) b[o + i] = ((v ushr (8 * i)) and 0xFF).toByte()
    }
}

/**
 * 数据面 AES-256-GCM。
 *
 * 密钥 = HKDF-SHA256(ikm=token, salt="ACV1-udp-video", info="aes-256-gcm", 32B)，
 * 与 `pc-agent/src/udp_video.rs` 的 `derive_cipher` 完全对应，握手时不需要再协商密钥。
 *
 * nonce(12B) = [方向位, 0, 0, 0, seq(u64 BE)]：收发共用一把密钥，
 * 靠方向位 + 单调包序号保证 nonce 永不重复（GCM 的硬性要求）。
 */
private class UdpCrypto(token: ByteArray) {
    private val key: ByteArray = hkdfSha256(token, SALT, INFO, 32)
    private val ctrlKey: ByteArray = hkdfSha256(token, SALT, CTRL_INFO, 32)
    private val cipherLocal = object : ThreadLocal<Cipher>() {
        override fun initialValue(): Cipher = Cipher.getInstance("AES/GCM/NoPadding")
    }
    private val macLocal = object : ThreadLocal<javax.crypto.Mac>() {
        override fun initialValue(): javax.crypto.Mac =
            javax.crypto.Mac.getInstance("HmacSHA256").apply {
                init(SecretKeySpec(ctrlKey, "HmacSHA256"))
            }
    }

    fun signCtrl(buf: ByteArray, msgLen: Int): ByteArray {
        val m = macLocal.get()!!
        m.reset()
        m.update(buf, 0, msgLen)
        return m.doFinal()
    }

    fun verifyCtrl(buf: ByteArray, msgEnd: Int, tagLen: Int): Boolean {
        val expected = signCtrl(buf, msgEnd)
        val expectedSlice = expected.copyOf(tagLen)
        val actualSlice = buf.copyOfRange(msgEnd, msgEnd + tagLen)
        return java.security.MessageDigest.isEqual(expectedSlice, actualSlice)
    }

    fun open(dir: Int, seq: Int, src: ByteArray, off: Int, len: Int): ByteArray? {
        return try {
            val nonce = ByteArray(12)
            nonce[0] = dir.toByte()
            val n = seq.toLong() and 0xFFFF_FFFFL
            for (i in 0..7) nonce[4 + i] = ((n ushr (8 * (7 - i))) and 0xFF).toByte()
            val c = cipherLocal.get()!!
            c.init(Cipher.DECRYPT_MODE, SecretKeySpec(key, "AES"), GCMParameterSpec(128, nonce))
            c.doFinal(src, off, len)
        } catch (_: Throwable) {
            null
        }
    }

    companion object {
        private val SALT = "ACV1-udp-video".toByteArray()
        private val INFO = "aes-256-gcm".toByteArray()
        private val CTRL_INFO = "hmac-sha256-ctrl".toByteArray()

        private fun hkdfSha256(ikm: ByteArray, salt: ByteArray, info: ByteArray, len: Int): ByteArray {
            val mac = javax.crypto.Mac.getInstance("HmacSHA256")
            mac.init(SecretKeySpec(salt, "HmacSHA256"))
            val prk = mac.doFinal(ikm)
            mac.init(SecretKeySpec(prk, "HmacSHA256"))
            val out = ByteArray(len)
            var prev = ByteArray(0)
            var pos = 0
            var counter = 1
            while (pos < len) {
                mac.update(prev)
                mac.update(info)
                mac.update(counter.toByte())
                prev = mac.doFinal()
                val n = minOf(prev.size, len - pos)
                System.arraycopy(prev, 0, out, pos, n)
                pos += n
                counter++
            }
            return out
        }
    }
}
