package com.agilecapsule.remotepc.net

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.InetSocketAddress

/**
 * 直连真实 STUN 服务器，验证 Binding Request 与映射地址解析。
 * 需要联网，仅作本地自检。
 */
class StunClientTest {

    @Test
    fun bindingRequestReturnsMappedAddress() {
        val target = StunClient.resolve("stun.cloudflare.com", ipv6 = false)
        assertNotNull("应能解析到 IPv4 地址", target)

        val sock = StunClient.newSocket(ipv6 = false)
        try {
            val reply = StunClient.query(sock, InetSocketAddress(target!!, 3478), 3000)
            assertNotNull("STUN 应返回 Binding Success", reply)
            val mapped = reply!!.address
            val ip = mapped.address.hostAddress
            println("mapped=$ip:${mapped.port} rtt=${reply.rttMs}ms")
            assertTrue("端口应在有效范围", mapped.port in 1..65535)
            assertTrue(
                "映射地址应为点分 IPv4，实际=$ip",
                ip != null && ip.matches(Regex("^\\d+\\.\\d+\\.\\d+\\.\\d+$"))
            )
        } finally {
            sock.close()
        }
    }

    @Test
    fun parseWsEndpointHandlesWssAndWs() {
        assertEquals("vpn.example.com" to 8443, NetworkDiagnostics.parseWsEndpoint("wss://vpn.example.com:8443/ws"))
        assertEquals("192.168.1.151" to 8443, NetworkDiagnostics.parseWsEndpoint("ws://192.168.1.151:8443/ws"))
        assertEquals("example.com" to 443, NetworkDiagnostics.parseWsEndpoint("wss://example.com/ws"))
        assertNull(NetworkDiagnostics.parseWsEndpoint(""))
    }
}
