package com.agilecapsule.remotepc.net

import okhttp3.Dns
import okhttp3.OkHttpClient
import okhttp3.Request
import org.json.JSONObject
import java.net.InetAddress
import java.net.UnknownHostException
import java.util.concurrent.TimeUnit

/**
 * 域名解析优先走 DoH（HTTPS 上的 DNS），绕开 UDP 53 的投毒/劫持。
 *
 * 背景：部分 DDNS 域名（例如 example.duckdns.org）在国内部分网络经 UDP 53 查询会拿到污染 IP，
 * 而 HTTPS 通道里的查询返回的才是权威记录（DuckDNS 侧记录本身是对的）。
 *
 * 策略：
 *  1. 依次尝试国内可直连的 DoH 端点（腾讯 doh.pub、阿里 dns.alidns.com）；
 *  2. 结果与系统解析合并，DoH 地址排在前面，系统地址追加在后作为兜底
 *     （OkHttp 会按顺序尝试，前一个连不上会自动换下一个）；
 *  3. DoH 不可用时完全退回系统解析，不改变原有行为。
 */
internal object DohDns : Dns {

    private const val TIMEOUT_SECONDS = 3L

    private val client: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(TIMEOUT_SECONDS, TimeUnit.SECONDS)
            .readTimeout(TIMEOUT_SECONDS, TimeUnit.SECONDS)
            .callTimeout(TIMEOUT_SECONDS + 1, TimeUnit.SECONDS)
            .build()
    }

    /** 国内可直连的 DoH 端点，按实测可用性排序。 */
    private val endpoints = listOf(
        "https://doh.pub/dns-query",
        "https://dns.alidns.com/resolve"
    )

    /** 手工固定的"域名 -> IP"映射，命中时完全跳过 DNS。 */
    @Volatile
    var pinHost: String? = null
        private set

    @Volatile
    var pinIp: String? = null
        private set

    fun setPin(host: String, ip: String) {
        pinHost = host.trim().lowercase()
        pinIp = ip.trim()
    }

    fun clearPin() {
        pinHost = null
        pinIp = null
    }

    /** 最近一次解析结果缓存，仅用于把真实解析地址写进错误提示（不做额外网络请求）。 */
    private val lastLookup = java.util.concurrent.ConcurrentHashMap<String, String>()

    /** 返回一句话描述本次解析结果，用于把失败原因写进错误提示。 */
    fun describe(hostname: String): String {
        val pinned = pinIp?.takeIf { pinHost != null && hostname.equals(pinHost, true) }
        if (pinned != null) return "已固定 $pinned"
        return lastLookup[hostname.trim().lowercase()] ?: "未解析"
    }

    override fun lookup(hostname: String): List<InetAddress> {
        val key = hostname.trim().lowercase()
        val pinned = pinIp
        if (pinned != null && pinHost != null && hostname.equals(pinHost, true)) {
            runCatching { InetAddress.getByName(pinned) }.getOrNull()?.let {
                lastLookup[key] = "$pinned(固定)"
                return listOf(it)
            }
        }

        val fromDoh = dohLookup(hostname)
        val fromSystem = runCatching { Dns.SYSTEM.lookup(hostname) }.getOrDefault(emptyList())

        // 部分移动网络拿到了 IPv6 记录却没有可用 IPv6 出口，按系统顺序会先撞 IPv6 再回落，
        // 这里只要存在 IPv4 就优先只用 IPv4，保证信令建连不被无效 AAAA 拖住。
        val all = fromDoh + fromSystem.filter { sys ->
            fromDoh.none { it.address.contentEquals(sys.address) }
        }
        val v4 = all.filterIsInstance<java.net.Inet4Address>().distinctBy { it.hostAddress }
        val merged = v4.ifEmpty { all }
        if (merged.isEmpty()) {
            lastLookup[key] = "空(DoH失败且系统无记录)"
            throw UnknownHostException("域名解析失败: $hostname")
        }
        lastLookup[key] = merged.joinToString(" / ") { it.hostAddress }
        return merged
    }

    /** 只走 DoH 解析，失败返回空列表（供诊断页复用时调用）。 */
    fun resolveViaDoh(hostname: String): List<InetAddress> = dohLookup(hostname)

    private fun dohLookup(hostname: String): List<InetAddress> {
        for (base in endpoints) {
            val body = runCatching {
                val request = Request.Builder()
                    .url("$base?name=$hostname&type=A")
                    .header("Accept", "application/dns-json")
                    .build()
                client.newCall(request).execute().use { response ->
                    if (response.isSuccessful) response.body?.string().orEmpty() else ""
                }
            }.getOrDefault("")

            if (body.isBlank()) continue
            val addresses = parseAnswers(body)
            if (addresses.isNotEmpty()) return addresses
        }
        return emptyList()
    }

    private fun parseAnswers(json: String): List<InetAddress> {
        val root = runCatching { JSONObject(json) }.getOrNull() ?: return emptyList()
        val answers = root.optJSONArray("Answer") ?: return emptyList()
        val out = mutableListOf<InetAddress>()
        for (index in 0 until answers.length()) {
            val record = answers.optJSONObject(index) ?: continue
            if (record.optInt("type", -1) != 1) continue
            val data = record.optString("data")
            if (data.isBlank()) continue
            runCatching { InetAddress.getByName(data) }.getOrNull()?.let { out.add(it) }
        }
        return out
    }
}
