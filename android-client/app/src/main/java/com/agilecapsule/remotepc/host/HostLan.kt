package com.agilecapsule.remotepc.host

import com.agilecapsule.remotepc.net.LanDiscovery
import com.agilecapsule.remotepc.net.LanHost
import java.net.Inet4Address
import java.net.NetworkInterface
import java.net.URI

/** 「手机被控」卡片默认展示的占位信令地址（不是真实可用地址）。 */
internal const val HOST_URL_PLACEHOLDER = "ws://192.168.1.100:8443/ws"

/**
 * 手机被控端的局域网发现工具：
 * - 判断现有信令地址是否可用（空 / 占位符 / 不属于本机所在局域网都要先重新发现）；
 * - 复用 [LanDiscovery] 搜索同一 Wi-Fi 下的电脑。
 */
internal object HostLan {

    private val IPV4 = Regex("^(\\d{1,3}\\.){3}\\d{1,3}$")

    /** 搜索同一 Wi-Fi 下的电脑；排除其他手机的本地信令端口，只保留电脑端信令地址。 */
    suspend fun discoverComputers(timeoutMs: Long = 1500): List<LanHost> =
        runCatching { LanDiscovery.discover(timeoutMs) }
            .getOrDefault(emptyList())
            .filter { it.wsUrl.isNotBlank() && !it.isAndroid }

    fun isPlaceholder(url: String): Boolean = url.trim() == HOST_URL_PLACEHOLDER

    /**
     * 是否需要先做局域网发现：
     * 地址为空、是占位符、主机不是 IPv4 字面量，或主机不在本机任一私有网段内。
     */
    fun needsDiscovery(url: String): Boolean {
        val trimmed = url.trim()
        if (trimmed.isEmpty() || isPlaceholder(trimmed)) return true
        val host = runCatching { URI(trimmed).host }.getOrNull()?.trim().orEmpty()
        if (host.isEmpty() || host == "localhost" || host == "127.0.0.1") return true
        if (!IPV4.matches(host)) return true
        val prefixes = localPrefixes()
        if (prefixes.isEmpty()) return false
        return prefixes.none { host.startsWith(it) }
    }

    /** 本机私有网段的 /24 前缀，例如 `192.168.1.`。 */
    private fun localPrefixes(): List<String> = runCatching {
        NetworkInterface.getNetworkInterfaces().toList()
            .filter { it.isUp && !it.isLoopback }
            .flatMap { it.inetAddresses.toList() }
            .filterIsInstance<Inet4Address>()
            .filter { it.isSiteLocalAddress }
            .mapNotNull { addr -> addr.hostAddress?.substringBeforeLast('.')?.plus(".") }
            .filter { it.length > 1 }
            .distinct()
    }.getOrDefault(emptyList())
}
