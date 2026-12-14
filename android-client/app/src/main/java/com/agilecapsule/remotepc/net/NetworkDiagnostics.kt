package com.agilecapsule.remotepc.net

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import java.net.Inet4Address
import java.net.Inet6Address
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.NetworkInterface
import java.net.Socket
import java.net.URI

enum class CheckStatus { PASS, WARN, FAIL, SKIP, RUNNING }

data class DiagnosticItem(
    val key: String,
    val title: String,
    val status: CheckStatus,
    val value: String,
    val note: String = ""
)

/** 一次 STUN 探测的结果。 */
data class NatProbe(
    val mappedAddress: InetSocketAddress,
    /** OPEN / CONE / SYMMETRIC / UNKNOWN */
    val natType: String,
    val serversTried: Int,
    val serversOk: Int,
    val rttMs: Long,
    val firstServer: String
)

/**
 * 纯客户端网络体检：不依赖自建服务，全部走公开 STUN + TCP 握手。
 *
 * 检测项：
 * 1. 当前传输方式（Wi-Fi / 蜂窝 / 以太网）+ 系统估算带宽
 * 2. 本机地址（IPv4 私网地址、IPv6 全局地址）
 * 3. 公网 IPv4（STUN 映射地址）
 * 4. 是否处于运营商级 NAT（100.64.0.0/10）
 * 5. NAT 映射稳定性（同端口向两台 STUN 服务器请求，比对映射结果）
 * 6. IPv6 是否端到端可用（IPv6 STUN 探测）
 * 7. 到被控端信令端口的 TCP RTT（同时验证外网端口映射有效）
 */
class NetworkDiagnostics(
    private val context: Context,
    private val signalingUrl: String
) {

    private data class StunServer(val host: String, val port: Int)

    private val stunServers = listOf(
        StunServer("stun.hitv.com", 3478),
        StunServer("stun.chat.bilibili.com", 3478),
        StunServer("stun.miwifi.com", 3478),
        StunServer("stun.cloudflare.com", 3478)
    )

    private val stunV6Hosts = listOf("stun.hitv.com", "stun.cloudflare.com")

    // ---------------------------------------------------------------- 传输方式

    suspend fun checkTransport(): DiagnosticItem = withContext(Dispatchers.IO) {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
        val caps = cm?.getNetworkCapabilities(cm.activeNetwork)
        val label = when {
            caps == null -> "未知"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "Wi-Fi"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "蜂窝网络"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "以太网"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) -> "VPN"
            else -> "其他"
        }
        val down = caps?.linkDownstreamBandwidthKbps ?: 0
        val up = caps?.linkUpstreamBandwidthKbps ?: 0
        val note = if (down > 0) {
            "系统估算 ↓${down / 1000} Mbps · ↑${up / 1000} Mbps"
        } else {
            "系统未给出带宽估算"
        }
        DiagnosticItem("transport", "传输方式", CheckStatus.PASS, label, note)
    }

    // ---------------------------------------------------------------- 本机地址

    suspend fun checkLocalAddress(): DiagnosticItem = withContext(Dispatchers.IO) {
        val v4 = mutableListOf<String>()
        val v6Global = mutableListOf<String>()
        val v6Ula = mutableListOf<String>()
        collectAddresses(v4, v6Global, v6Ula)

        val value = buildString {
            append("IPv4 ")
            append(v4.firstOrNull() ?: "无")
            append(" · IPv6 ")
            append(if (v6Global.isEmpty()) "无全局" else "${v6Global.size} 个")
        }
        val note = when {
            v6Global.isNotEmpty() -> v6Global.first()
            v6Ula.isNotEmpty() -> "仅有 ULA 私网地址 ${v6Ula.first()}"
            else -> "未取得全局 IPv6"
        }
        DiagnosticItem(
            "local", "本机地址",
            if (v4.isNotEmpty()) CheckStatus.PASS else CheckStatus.WARN,
            value, note
        )
    }

    // ------------------------------------------------------------ 公网 IPv4 / NAT

    suspend fun probePublicV4(): NatProbe? = withContext(Dispatchers.IO) { doProbeV4() }

    fun v4Items(probe: NatProbe?): List<DiagnosticItem> {
        if (probe == null) {
            return listOf(
                DiagnosticItem("public4", "公网 IPv4", CheckStatus.FAIL, "探测失败",
                    "所有 STUN 服务器均无响应，可能被网络策略拦截"),
                DiagnosticItem("nat", "NAT 映射", CheckStatus.SKIP, "未知", "缺少 STUN 结果，无法判定")
            )
        }
        val ip = probe.mappedAddress.address.hostAddress ?: "?"
        val port = probe.mappedAddress.port
        val cgnat = isCgnat(ip)
        val publicItem = DiagnosticItem(
            "public4", "公网 IPv4",
            if (cgnat) CheckStatus.WARN else CheckStatus.PASS,
            "$ip:$port",
            if (cgnat) "落在运营商级 NAT 段 100.64/10，非独占公网地址"
            else "STUN 于 ${probe.rttMs}ms 内回包，服务器 ${probe.firstServer}"
        )

        val natStatus: CheckStatus
        val natValue: String
        val natNote: String
        when (probe.natType) {
            "CONE" -> {
                natStatus = CheckStatus.PASS
                natValue = "锥形映射 · 稳定"
                natNote = "同一端口向两台 STUN 得到同一映射，适合 UDP 打洞"
            }
            "SYMMETRIC", "PER_DEST" -> {
                natStatus = CheckStatus.WARN
                natValue = "端口受限 · 按目标分配"
                natNote = "同一端口访问不同目标会换映射；ICE 双向发包仍可打洞，失败时走中继"
            }
            "OPEN" -> {
                natStatus = CheckStatus.PASS
                natValue = "无 NAT（直连公网）"
                natNote = "映射地址与本机一致，可直接被外部访问"
            }
            else -> {
                natStatus = CheckStatus.SKIP
                natValue = "未能判定"
                natNote = "仅 ${probe.serversOk}/${probe.serversTried} 台 STUN 可用，无法比对映射稳定性"
            }
        }
        return listOf(
            publicItem,
            DiagnosticItem("nat", "NAT 映射", natStatus, natValue, natNote)
        )
    }

    // ------------------------------------------------------------------- IPv6

    suspend fun checkIpv6(): DiagnosticItem = withContext(Dispatchers.IO) {
        val globals = mutableListOf<String>()
        val ulas = mutableListOf<String>()
        collectAddresses(mutableListOf(), globals, ulas)

        if (globals.isEmpty()) {
            return@withContext DiagnosticItem(
                "ipv6", "公网 IPv6", CheckStatus.WARN, "无全局地址",
                if (ulas.isEmpty()) "运营商或设备未下发 IPv6，当前只能走 IPv4 路径"
                else "仅有 ${ulas.first()} 这类 ULA 私网前缀，不具备公网可达性"
            )
        }

        // 用 IPv6 STUN 验证端到端可达：成功即说明真实公网 IPv6 可用
        var reply: StunClient.Reply? = null
        for (host in stunV6Hosts) {
            val target = StunClient.resolve(host, ipv6 = true) ?: continue
            val sock = StunClient.newSocket(ipv6 = true)
            try {
                reply = StunClient.query(sock, InetSocketAddress(target, 3478), 2000)
            } catch (_: Throwable) {
            } finally {
                try { sock.close() } catch (_: Throwable) {}
            }
            if (reply != null) break
        }
        val hit = reply
        if (hit != null) {
            DiagnosticItem(
                "ipv6", "公网 IPv6", CheckStatus.PASS,
                hit.address.address.hostAddress ?: globals.first(),
                "IPv6 STUN ${hit.rttMs}ms 回包，端到端可用"
            )
        } else {
            DiagnosticItem(
                "ipv6", "公网 IPv6", CheckStatus.WARN,
                globals.first(),
                "本机有全局地址，但出网未验证成功（可能仅本地分配）"
            )
        }
    }

    // --------------------------------------------------------------- 信令 RTT

    suspend fun checkSignaling(): DiagnosticItem = withContext(Dispatchers.IO) {
        val hp = parseWsEndpoint(signalingUrl)
            ?: return@withContext DiagnosticItem(
                "signal", "被控端信令", CheckStatus.SKIP, "未配置地址",
                "先在连接页保存一次设备，即可实测外网端口与时延"
            )
        val host = hp.first
        val port = hp.second
        // 经 Tailscale 隧道时保存的是本机地址，测不到公网时延
        if (host == "localhost" || host.startsWith("127.") || host == "::1" || host.startsWith("10.")) {
            return@withContext DiagnosticItem(
                "signal", "被控端信令", CheckStatus.SKIP, "$host:$port 为本地/隧道地址",
                "无法反映公网时延，改用公网 wss 地址再测一次"
            )
        }
        val times = mutableListOf<Long>()
        var lastError = ""
        // 优先用固定 IP / DoH 解析出的地址，避免 UDP 53 被污染时测到一个错误 IP
        val resolved = DohDns.lookup(host).firstOrNull()
        val target = resolved ?: runCatching { java.net.InetAddress.getByName(host) }.getOrNull()
        if (target == null) {
            return@withContext DiagnosticItem(
                "signal", "被控端信令", CheckStatus.FAIL,
                "$host:$port 无法解析",
                "DoH 与系统解析均失败"
            )
        }
        repeat(3) {
            try {
                val t0 = System.nanoTime()
                Socket().use { s ->
                    s.connect(java.net.InetSocketAddress(target, port), 3000)
                }
                times.add((System.nanoTime() - t0) / 1_000_000)
            } catch (e: Throwable) {
                lastError = e.javaClass.simpleName + ": " + (e.message ?: "无描述")
            }
        }
        if (times.isEmpty()) {
            return@withContext DiagnosticItem(
                "signal", "被控端信令", CheckStatus.FAIL,
                "$host:$port 不可达",
                lastError.ifBlank { "TCP 握手失败" }
            )
        }
        val min = times.min()
        val max = times.max()
        val avg = times.average().toLong()
        val jitter = max - min
        val status = if (jitter > 20 || avg > 60) CheckStatus.WARN else CheckStatus.PASS
        // TCP 通了再单独做一次 TLS 握手，定位"能连但被重置"到底卡在哪一层
        val tlsInfo = if (times.isNotEmpty()) {
            runCatching {
                val raw = Socket()
                raw.connect(java.net.InetSocketAddress(target, port), 5000)
                val factory = javax.net.ssl.SSLSocketFactory.getDefault() as javax.net.ssl.SSLSocketFactory
                val ssl = factory.createSocket(raw, host, port, true) as javax.net.ssl.SSLSocket
                ssl.soTimeout = 6000
                ssl.startHandshake()
                val info = "TLS 握手成功：${ssl.session.protocol} / ${ssl.session.cipherSuite}"
                ssl.close()
                info
            }.getOrElse { e ->
                val cause = generateSequence(e) { it.cause }.last()
                "TLS 握手失败：${e.javaClass.simpleName}: ${e.message ?: ""}" +
                    if (cause !== e) "（根因 ${cause.javaClass.simpleName}: ${cause.message ?: ""}）" else ""
            }
        } else ""
        DiagnosticItem(
            "signal", "被控端信令",
            status,
            "$host:$port · RTT ${avg}ms",
            "三次采样 ${times.joinToString("/")}ms，抖动 ${jitter}ms，解析到 ${target.hostAddress}" +
                if (tlsInfo.isNotBlank()) "\n$tlsInfo" else ""
        )
    }

    // ---------------------------------------------------------------- 结论生成

    fun verdictOf(items: List<DiagnosticItem>): Pair<String, String> {
        val byKey = items.associateBy { it.key }
        val pub = byKey["public4"]
        val nat = byKey["nat"]
        val v6 = byKey["ipv6"]
        val sig = byKey["signal"]

        val cone = nat?.value.orEmpty().contains("锥形") ||
            nat?.value.orEmpty().contains("端口受限") ||
            nat?.value.orEmpty().contains("无 NAT")
        val hasPublicV4 = pub?.status == CheckStatus.PASS
        val v6Ok = v6?.status == CheckStatus.PASS

        var title: String
        val detail = StringBuilder()
        when {
            hasPublicV4 && cone -> {
                title = "具备 P2P 直连条件"
                detail.append("公网 IPv4 与 NAT 映射均正常，UDP 打洞成功率较高。")
            }
            v6Ok -> {
                title = "IPv4 受限，建议走 IPv6 直连"
                detail.append("当前使用运营商级/对称 NAT，没有可直接使用的公网 IPv4；")
                detail.append("但 IPv6 端到端可用，被控端同样启用 IPv6 时可直接穿透。")
            }
            else -> {
                title = "打洞条件不足"
                detail.append("既无可用公网 IPv4，IPv6 也未验证通过；")
                detail.append("换到其它网络时建议保留 TURN 中继作为兜底。")
            }
        }
        if (sig != null && sig.status != CheckStatus.SKIP) {
            detail.append("\n")
            if (sig.status == CheckStatus.FAIL) {
                detail.append("注意：被控端信令端口当前不可达，先检查映射与防火墙。")
            } else {
                val rtt = sig.value.substringAfter("RTT ", "").substringBefore("ms")
                detail.append("到被控端信令实测 ${rtt} ms，这部分是空口 + 家宽接入的固有开销。")
            }
        }
        return title to detail.toString()
    }

    // --------------------------------------------------------------- 内部实现

    private fun doProbeV4(): NatProbe? {
        val resolved = mutableListOf<Triple<String, Int, InetAddress>>()
        for (s in stunServers) {
            val addr = StunClient.resolve(s.host, ipv6 = false) ?: continue
            resolved.add(Triple(s.host, s.port, addr))
        }
        if (resolved.isEmpty()) return null

        val sock = StunClient.newSocket(ipv6 = false)
        try {
            var firstReply: InetSocketAddress? = null
            var firstHost = ""
            var firstRtt = 0L
            var okCount = 0

            for ((host, port, addr) in resolved) {
                val r = queryWithRetry(sock, addr, port)
                if (r != null) {
                    firstReply = r.address
                    firstHost = host
                    firstRtt = r.rttMs
                    okCount++
                    break
                }
            }
            if (firstReply == null) return null

            // 用同一个本地端口向另一台服务器请求，比对映射是否随目标变化
            var secondReply: InetSocketAddress? = null
            for ((host, port, addr) in resolved) {
                if (host == firstHost) continue
                val r = queryWithRetry(sock, addr, port)
                if (r != null) {
                    secondReply = r.address
                    okCount++
                    break
                }
            }

            val type = when {
                secondReply == null -> "UNKNOWN"
                firstReply.address.hostAddress == secondReply.address.hostAddress &&
                    firstReply.port == secondReply.port -> "CONE"
                else -> "PER_DEST"
            }
            val effectiveType = if (isLocalSameAs(firstReply)) "OPEN" else type
            return NatProbe(
                mappedAddress = firstReply,
                natType = effectiveType,
                serversTried = resolved.size,
                serversOk = okCount,
                rttMs = firstRtt,
                firstServer = firstHost
            )
        } catch (_: Throwable) {
            return null
        } finally {
            try { sock.close() } catch (_: Throwable) {}
        }
    }

    /** STUN 常丢包，单次请求给两次机会。 */
    private fun queryWithRetry(
        sock: java.net.DatagramSocket,
        addr: InetAddress,
        port: Int
    ): StunClient.Reply? {
        val first = StunClient.query(sock, InetSocketAddress(addr, port), 1500)
        if (first != null) return first
        return StunClient.query(sock, InetSocketAddress(addr, port), 1500)
    }

    /** 映射地址与本机地址一致 → 直接暴露在公网，无 NAT。 */
    private fun isLocalSameAs(mapped: InetSocketAddress): Boolean {
        return try {
            val local = localIPv4()
            local != null && mapped.address.hostAddress == local
        } catch (_: Throwable) {
            false
        }
    }

    private fun localIPv4(): String? {
        val nifs = NetworkInterface.getNetworkInterfaces() ?: return null
        for (nif in nifs) {
            if (!nif.isUp || nif.isLoopback) continue
            for (a in nif.inetAddresses) {
                if (a is Inet4Address && !a.isLoopbackAddress) return a.hostAddress
            }
        }
        return null
    }

    private fun collectAddresses(
        v4Out: MutableList<String>,
        v6GlobalOut: MutableList<String>,
        v6UlaOut: MutableList<String>
    ) {
        try {
            val nifs = NetworkInterface.getNetworkInterfaces() ?: return
            for (nif in nifs) {
                if (!nif.isUp || nif.isLoopback) continue
                val name = nif.name.orEmpty()
                if (name.startsWith("dummy") || name.startsWith("tun")) continue
                for (addr in nif.inetAddresses) {
                    if (addr.isLoopbackAddress) continue
                    when (addr) {
                        is Inet4Address -> {
                            val host = addr.hostAddress ?: continue
                            if (v4Out.none { it == host }) v4Out.add(host)
                        }
                        is Inet6Address -> {
                            if (addr.isLinkLocalAddress) continue
                            val host = addr.hostAddress ?: continue
                            if (isUla(host)) {
                                if (v6UlaOut.none { it == host }) v6UlaOut.add(host)
                            } else {
                                if (v6GlobalOut.none { it == host }) v6GlobalOut.add(host)
                            }
                        }
                    }
                }
            }
        } catch (_: Throwable) {
        }
    }

    private fun isUla(host: String): Boolean {
        val h = host.lowercase()
        return h.startsWith("fc") || h.startsWith("fd")
    }

    private fun isCgnat(ip: String): Boolean {
        val parts = ip.split(".")
        if (parts.size != 4) return false
        val a = parts[0].toIntOrNull() ?: return false
        val b = parts[1].toIntOrNull() ?: return false
        return a == 100 && b in 64..127
    }

    companion object {
        /** 生成可复制的纯文本报告。 */
        fun buildReport(items: List<DiagnosticItem>, verdict: Pair<String, String>?): String {
            val sb = StringBuilder()
            sb.append("网络体检报告\n")
            sb.append("━━━━━━━━━━━━━━━━\n")
            for (item in items) {
                val mark = when (item.status) {
                    CheckStatus.PASS -> "[通过]"
                    CheckStatus.WARN -> "[注意]"
                    CheckStatus.FAIL -> "[失败]"
                    CheckStatus.SKIP -> "[跳过]"
                    CheckStatus.RUNNING -> "[进行]"
                }
                sb.append("$mark ${item.title}：${item.value}\n")
                if (item.note.isNotBlank()) sb.append("      ${item.note}\n")
            }
            if (verdict != null) {
                sb.append("━━━━━━━━━━━━━━━━\n")
                sb.append("结论：${verdict.first}\n")
                sb.append(verdict.second).append("\n")
            }
            return sb.toString()
        }

        /** 从 ws://host:port/path 解析出主机与端口。 */
        fun parseWsEndpoint(url: String): Pair<String, Int>? {
            if (url.isBlank()) return null
            return try {
                val uri = URI(url)
                val host = uri.host ?: return null
                val port = when {
                    uri.port > 0 -> uri.port
                    uri.scheme.equals("wss", true) || uri.scheme.equals("https", true) -> 443
                    else -> 80
                }
                host to port
            } catch (_: Throwable) {
                null
            }
        }
    }
}
