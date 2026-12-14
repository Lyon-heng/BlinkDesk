package com.agilecapsule.remotepc.signaling

import com.agilecapsule.remotepc.ui.parseInviteToken
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SignalingProtocolTest {
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

    @Test
    fun authAndQueryJsonMatchesGoServerContract() {
        val authPayload = json.encodeToJsonElement(
            OkHttpSignalingClient.AuthReqDto.serializer(),
            OkHttpSignalingClient.AuthReqDto(
                deviceId = "pc-win-01",
                password = "secret",
                clientId = "android_1",
                clientName = "Pixel 9"
            )
        )
        val env = OkHttpSignalingClient.EnvelopeDto(
            type = "auth",
            requestId = "req-1",
            tsMs = 123456L,
            payload = authPayload
        )
        val wire = json.encodeToString(env)
        assertTrue(wire.contains("\"type\":\"auth\""))
        assertTrue(wire.contains("\"device_id\":\"pc-win-01\""))

        val serverRespWire = """
            {
              "type": "auth",
              "session_id": "sess_1",
              "ts_ms": 123457,
              "payload": {
                "ok": true,
                "session_id": "sess_1",
                "session_token": "tok_abc",
                "device_id": "pc-win-01",
                "ice_servers": [
                  {"urls": ["stun:1.2.3.4:3478"]},
                  {"urls": ["turn:1.2.3.4:3478?transport=udp"], "username": "u", "credential": "p"}
                ]
              }
            }
        """.trimIndent()
        val parsedEnv = json.decodeFromString<OkHttpSignalingClient.EnvelopeDto>(serverRespWire)
        val authResp = json.decodeFromJsonElement(
            OkHttpSignalingClient.AuthRespDto.serializer(),
            parsedEnv.payload
        )
        assertTrue(authResp.ok)
        assertEquals("sess_1", authResp.sessionId)
        assertEquals(2, authResp.iceServers.size)
        assertEquals("u", authResp.iceServers[1].username)
    }

    @Test
    fun validateSignalingUrlPermitsPrivateLanWsAndBlocksPublicWs() {
        val allowed = listOf(
            "wss://remote.example.com:8443/ws",
            "wss://8.8.8.8:8443/ws",
            "ws://192.168.1.151:8443/ws",
            "ws://10.0.0.12:8443/ws",
            "ws://172.16.5.2:8443/ws",
            "ws://172.31.255.1:8443/ws",
            "ws://127.0.0.1:8443/ws",
            "ws://localhost:8443/ws",
            "ws://pc-office.local:8443/ws",
            "ws://[::1]:8443/ws",
            "ws://[fd00::1]:8443/ws"
        )
        allowed.forEach { url ->
            OkHttpSignalingClient.validateSignalingUrlSecurity(url)
        }

        val blocked = listOf(
            "ws://8.8.8.8:8443/ws",
            "ws://172.32.0.1:8443/ws",
            "ws://192.169.1.1:8443/ws",
            "ws://remote.example.com:8443/ws",
            "http://192.168.1.151:8443/ws"
        )
        blocked.forEach { url ->
            val thrown = runCatching {
                OkHttpSignalingClient.validateSignalingUrlSecurity(url)
            }.exceptionOrNull()
            assertTrue("Expected $url to be rejected", thrown is IllegalArgumentException)
        }
    }

    @Test
    fun parseInviteTokenExtractsSignalingPairCodeAndPassword() {
        val parsed = parseInviteToken("pcremote://connect?ws=ws://192.168.1.151:8443/ws&id=x7k2q9&pwd=ABCD2345")
        assertEquals("ws://192.168.1.151:8443/ws", parsed?.wsUrl)
        assertEquals("x7k2q9", parsed?.deviceIdOrCode)
        assertEquals("ABCD2345", parsed?.password)
        assertEquals(null, parseInviteToken("random clipboard text"))
    }
}
