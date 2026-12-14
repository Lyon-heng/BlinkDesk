package com.agilecapsule.remotepc.net

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.wifi.WifiManager
import android.util.Log
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.Inet4Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.SocketTimeoutException
import java.util.concurrent.ConcurrentHashMap

/** 局域网内被发现的被控端。 */
data class LanHost(
    val deviceId: String,
    val name: String,
    val pairCode: String,
    val ip: String,
    val wsUrl: String,
    val passwordless: Boolean,
    val lanSecret: String,
    val isAndroid: Boolean = false
)

/**
 * 局域网设备发现（高可靠并发收包 + 限速扫网版）：
 * 1. 先启动异步收包循环再发探测，避免发包期间内核收包队列阻塞或漏接回包；
 * 2. 优先绑定 Android Wi-Fi Network（绕过手机端 VPN/Clash/5G 双网分流），并增大 SO_RCVBUF 至 256KB；
 * 3. 短时持有 WifiManager.MulticastLock，防止国产 ROM 过滤广播回包；
 * 4. 第 1 阶段分 3 轮发广播（0ms / 220ms / 550ms），第 2 阶段按每批 16 台、间隔 16ms 限速补发 /24 单播探测
 *    （彻底避免一次性连发 254 包撑爆 Android Linux 128 条 ARP 邻接表导致后半段 IP 被丢弃）。
 */
object LanDiscovery {
    private const val TAG = "LanDiscovery"
    private const val PORT = 48899
    private const val MAGIC = "P2PREMOTE_DISCOVER_V1"

    data class LocalIpv4Info(
        val ifaceName: String,
        val address: Inet4Address,
        val prefixLength: Int,
        val broadcast: InetAddress?
    )

    /** 返回本机当前优先的局域网 Wi-Fi / 以太网 IPv4（用于诊断提示）。 */
    fun localLanIpv4(): String {
        val list = collectPrivateIpv4s()
        return list.firstOrNull()?.address?.hostAddress.orEmpty()
    }

    suspend fun discover(
        timeoutMs: Long = 1800,
        context: Context? = null
    ): List<LanHost> = withContext(Dispatchers.IO) {
        val multicastLock = acquireMulticastLock(context)
        val wifiNetwork = findWifiOrLanNetwork(context)
        val localIfaces = collectPrivateIpv4s()
        val probe = MAGIC.toByteArray(Charsets.US_ASCII)
        val found = ConcurrentHashMap<String, LanHost>()
        val discoveredIps = ConcurrentHashMap.newKeySet<String>()

        val sockets = ArrayList<DatagramSocket>()
        try {
            val primaryIface = localIfaces.firstOrNull()
            // Socket 1：显式绑定到 Wi-Fi 私网 IPv4 + Wi-Fi Network（强穿透 VPN/5G）
            if (primaryIface != null) {
                runCatching {
                    val s = DatagramSocket(null).apply {
                        reuseAddress = true
                        broadcast = true
                        receiveBufferSize = 256 * 1024
                        soTimeout = 120
                        bind(InetSocketAddress(primaryIface.address, 0))
                    }
                    if (wifiNetwork != null) {
                        runCatching { wifiNetwork.bindSocket(s) }
                    }
                    sockets.add(s)
                }.onFailure {
                    Log.w(TAG, "绑定 Wi-Fi socket 失败: ${it.message}")
                }
            }
            // Socket 2：默认未绑定通配 socket 兜底（兼容部分 ROM 对已绑定单播 IP socket 的广播回包限制）
            runCatching {
                val fallback = DatagramSocket().apply {
                    broadcast = true
                    receiveBufferSize = 256 * 1024
                    soTimeout = 120
                }
                if (wifiNetwork != null) {
                    runCatching { wifiNetwork.bindSocket(fallback) }
                }
                sockets.add(fallback)
            }
            if (sockets.isEmpty()) return@withContext emptyList()

            val broadcastAddrs = buildBroadcastTargets(localIfaces)
            val deadline = System.currentTimeMillis() + timeoutMs

            fun sendBroadcastBurst() {
                sockets.forEach { sock ->
                    broadcastAddrs.forEach { addr ->
                        runCatching {
                            sock.send(DatagramPacket(probe, probe.size, addr, PORT))
                        }
                    }
                }
            }

            coroutineScope {
                // 每个 socket 开独立收包协程，确保任意时刻回包零延迟被立即取走
                val readers = sockets.map { sock ->
                    launch(Dispatchers.IO) {
                        val buf = ByteArray(2048)
                        while (isActive && System.currentTimeMillis() < deadline) {
                            val packet = DatagramPacket(buf, buf.size)
                            try {
                                sock.receive(packet)
                                val host = parse(packet) ?: continue
                                found[host.deviceId] = host
                                if (host.ip.isNotBlank()) {
                                    discoveredIps.add(host.ip)
                                }
                            } catch (_: SocketTimeoutException) {
                                // 继续等到 deadline
                            } catch (_: Throwable) {
                                break
                            }
                        }
                    }
                }

                // 并发发包协程：先发 3 轮广播，再限速分批补发 /24 单播（不触发 ARP 表溢出）
                val sender = launch(Dispatchers.IO) {
                    sendBroadcastBurst()
                    delay(200L)
                    sendBroadcastBurst()

                    // 限速 /24 单播补扫：每 16 个地址停 16ms（总计约 260ms），跳过已应答 IP
                    val sweepIface = localIfaces.firstOrNull()
                    if (sweepIface != null && isActive) {
                        val baseBytes = sweepIface.address.address
                        val selfLast = baseBytes[3].toInt() and 0xFF
                        val prefix = "${baseBytes[0].toInt() and 0xFF}.${baseBytes[1].toInt() and 0xFF}.${baseBytes[2].toInt() and 0xFF}."
                        val sweepSocket = sockets.first()
                        val targetBytes = baseBytes.copyOf()
                        var sentInBatch = 0
                        for (host in 1..254) {
                            if (!isActive || System.currentTimeMillis() >= deadline - 180L) break
                            if (host == selfLast) continue
                            if (discoveredIps.contains("$prefix$host")) continue
                            targetBytes[3] = host.toByte()
                            runCatching {
                                val dst = InetAddress.getByAddress(targetBytes)
                                sweepSocket.send(DatagramPacket(probe, probe.size, dst, PORT))
                            }
                            sentInBatch++
                            if (sentInBatch >= 16) {
                                sentInBatch = 0
                                delay(16L)
                            }
                        }
                    }

                    if (isActive && System.currentTimeMillis() < deadline - 200L) {
                        delay(120L)
                        sendBroadcastBurst()
                    }
                }

                sender.join()
                readers.forEach { it.join() }
            }

            found.values.sortedBy { it.name }
        } finally {
            sockets.forEach { s -> runCatching { s.close() } }
            runCatching {
                if (multicastLock?.isHeld == true) multicastLock.release()
            }
        }
    }

    private fun parse(packet: DatagramPacket): LanHost? {
        return runCatching {
            val text = String(packet.data, 0, packet.length, Charsets.UTF_8)
            val json = JSONObject(text)
            if (json.optString("t") != "p2premote.host") return null
            val deviceId = json.optString("device_id").trim()
            if (deviceId.isEmpty()) return null
            val ip = packet.address?.hostAddress ?: return null
            val wsPort = json.optInt("ws_port", 0)
            val isAndroid = json.optString("version").equals("android", ignoreCase = true)
            LanHost(
                deviceId = deviceId,
                name = json.optString("name").ifBlank { deviceId },
                pairCode = json.optString("pair_code"),
                ip = ip,
                wsUrl = if (wsPort > 0) "ws://$ip:$wsPort/ws" else "",
                passwordless = json.optBoolean("passwordless", false),
                lanSecret = json.optString("lan_secret"),
                isAndroid = isAndroid
            )
        }.getOrNull()
    }

    private fun acquireMulticastLock(context: Context?): WifiManager.MulticastLock? {
        val ctx = context?.applicationContext ?: return null
        return runCatching {
            val wm = ctx.getSystemService(Context.WIFI_SERVICE) as? WifiManager ?: return null
            wm.createMulticastLock("BlinkDesk:LanDiscovery").apply {
                setReferenceCounted(false)
                acquire()
            }
        }.getOrNull()
    }

    private fun findWifiOrLanNetwork(context: Context?): Network? {
        val ctx = context?.applicationContext ?: return null
        return runCatching {
            val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
                ?: return null
            @Suppress("DEPRECATION")
            val all = cm.allNetworks
            all.firstOrNull { net ->
                val caps = cm.getNetworkCapabilities(net) ?: return@firstOrNull false
                !caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) &&
                    (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                        caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET))
            }
        }.getOrNull()
    }

    private fun collectPrivateIpv4s(): List<LocalIpv4Info> {
        val out = mutableListOf<LocalIpv4Info>()
        runCatching {
            val nifs = NetworkInterface.getNetworkInterfaces() ?: return@runCatching
            while (nifs.hasMoreElements()) {
                val nif = nifs.nextElement()
                if (!nif.isUp || nif.isLoopback) continue
                val name = nif.name.orEmpty().lowercase()
                if (name.startsWith("tun") || name.startsWith("tap") ||
                    name.startsWith("rmnet") || name.startsWith("ccmni") ||
                    name.startsWith("ppp") || name.startsWith("wg")
                ) {
                    continue
                }
                nif.interfaceAddresses.forEach { ia ->
                    val addr = ia.address as? Inet4Address ?: return@forEach
                    if (addr.isLoopbackAddress || addr.isLinkLocalAddress) return@forEach
                    if (!isPrivateLanV4(addr)) return@forEach
                    val prefix = ia.networkPrefixLength.toInt().coerceIn(8, 30)
                    val bcast = ia.broadcast ?: computeBroadcast(addr, prefix)
                    out.add(LocalIpv4Info(name, addr, prefix, bcast))
                }
            }
        }
        return out.sortedByDescending {
            when {
                it.ifaceName.startsWith("wlan") -> 3
                it.ifaceName.startsWith("eth") -> 2
                it.ifaceName.startsWith("ap") || it.ifaceName.startsWith("swlan") -> 1
                else -> 0
            }
        }
    }

    private fun isPrivateLanV4(addr: Inet4Address): Boolean {
        val b = addr.address
        val a = b[0].toInt() and 0xFF
        val c = b[1].toInt() and 0xFF
        if (a == 100 && c in 64..127) return false
        return a == 10 || (a == 172 && c in 16..31) || (a == 192 && c == 168)
    }

    private fun computeBroadcast(addr: Inet4Address, prefixLen: Int): InetAddress? {
        return runCatching {
            val b = addr.address
            val ipInt = ((b[0].toInt() and 0xFF) shl 24) or
                ((b[1].toInt() and 0xFF) shl 16) or
                ((b[2].toInt() and 0xFF) shl 8) or
                (b[3].toInt() and 0xFF)
            val mask = if (prefixLen <= 0) 0 else (-1 shl (32 - prefixLen))
            val bcast = ipInt or mask.inv()
            InetAddress.getByAddress(
                byteArrayOf(
                    ((bcast ushr 24) and 0xFF).toByte(),
                    ((bcast ushr 16) and 0xFF).toByte(),
                    ((bcast ushr 8) and 0xFF).toByte(),
                    (bcast and 0xFF).toByte()
                )
            )
        }.getOrNull()
    }

    private fun buildBroadcastTargets(localIfaces: List<LocalIpv4Info>): List<InetAddress> {
        val out = LinkedHashSet<InetAddress>()
        localIfaces.forEach { info ->
            info.broadcast?.let { out.add(it) }
        }
        runCatching { out.add(InetAddress.getByName("255.255.255.255")) }
        runCatching { out.add(InetAddress.getByName("127.0.0.1")) }
        return out.toList()
    }
}
