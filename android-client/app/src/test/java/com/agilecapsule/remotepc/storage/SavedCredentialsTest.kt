package com.agilecapsule.remotepc.storage

import com.agilecapsule.remotepc.contract.AccessRouteKind
import com.agilecapsule.remotepc.contract.EndpointClassifier
import com.agilecapsule.remotepc.contract.SavedDeviceRecord
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SavedCredentialsTest {

    @Test
    fun endpointClassifierSeparatesLanPublicAndTailscale() {
        assertEquals(AccessRouteKind.LAN, EndpointClassifier.classify("ws://192.168.1.151:8443/ws"))
        assertEquals(AccessRouteKind.LAN, EndpointClassifier.classify("ws://10.0.0.5:8443/ws"))
        assertEquals(AccessRouteKind.LAN, EndpointClassifier.classify("ws://[fde9:44d2:5b13::1]:8443/ws"))
        assertEquals(AccessRouteKind.PUBLIC_DIRECT, EndpointClassifier.classify("ws://203.0.113.10:8443/ws"))
        assertEquals(AccessRouteKind.PUBLIC_DIRECT, EndpointClassifier.classify("wss://pc.example.com:8443/ws"))
        assertEquals(AccessRouteKind.PUBLIC_DIRECT, EndpointClassifier.classify("ws://[2001:db8::1]:8443/ws"))
        assertEquals(AccessRouteKind.TAILSCALE, EndpointClassifier.classify("ws://100.64.10.2:8443/ws"))
        assertEquals(AccessRouteKind.TAILSCALE, EndpointClassifier.classify("ws://win-host.tail123.ts.net:8443/ws"))
    }

    @Test
    fun mergeSuccessPreservesLanPublicAndTailscaleCredentialsIndependently() {
        val base = SavedDeviceRecord(
            deviceId = "dev_abc123",
            deviceName = "MyPC",
            wsUrl = ""
        )

        val afterLan = base.mergeSuccess(
            wsUrl = "ws://192.168.1.151:8443/ws",
            deviceId = "dev_abc123",
            deviceName = "MyPC",
            pairCode = "abc123",
            password = "PWD_A",
            identityFingerprint = "fp1",
            cachePassword = true,
            nowMs = 1000L
        )
        assertEquals("ws://192.168.1.151:8443/ws", afterLan.lanWsUrl)
        assertEquals("PWD_A", afterLan.lanPassword)

        val afterPublic = afterLan.mergeSuccess(
            wsUrl = "ws://203.0.113.10:8443/ws",
            deviceId = "dev_abc123",
            deviceName = "MyPC",
            pairCode = "def456",
            password = "PWD_A",
            identityFingerprint = "fp1",
            cachePassword = true,
            nowMs = 2000L
        )
        assertEquals("ws://192.168.1.151:8443/ws", afterPublic.lanWsUrl)
        assertEquals("PWD_A", afterPublic.lanPassword)
        assertEquals("ws://203.0.113.10:8443/ws", afterPublic.publicWsUrl)
        assertEquals("PWD_A", afterPublic.publicPassword)

        val afterTs = afterPublic.mergeSuccess(
            wsUrl = "ws://100.64.10.2:8443/ws",
            deviceId = "dev_abc123",
            deviceName = "MyPC",
            pairCode = "ghi789",
            password = "PWD_B",
            identityFingerprint = "fp1",
            cachePassword = true,
            nowMs = 3000L
        )
        assertEquals("ws://192.168.1.151:8443/ws", afterTs.lanWsUrl)
        assertEquals("ws://203.0.113.10:8443/ws", afterTs.publicWsUrl)
        assertEquals("ws://100.64.10.2:8443/ws", afterTs.tsWsUrl)
        assertEquals("PWD_B", afterTs.resolvePasswordForUrl("ws://192.168.1.151:8443/ws"))
        assertEquals("PWD_B", afterTs.resolvePasswordForUrl("ws://203.0.113.10:8443/ws"))
        assertEquals("PWD_B", afterTs.resolvePasswordForUrl("ws://100.64.10.2:8443/ws"))

        val routes = afterTs.savedRoutes()
        assertEquals(3, routes.size)
        assertEquals(AccessRouteKind.TAILSCALE, routes[0].route)
        assertEquals(AccessRouteKind.PUBLIC_DIRECT, routes[1].route)
        assertEquals(AccessRouteKind.LAN, routes[2].route)
    }

    @Test
    fun legacyRecordMigrationAndDisabledCacheWork() {
        val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }
        val legacyJson = """[{"deviceId":"dev_1","deviceName":"OfficePC","wsUrl":"ws://203.0.113.10:8443/ws","cachedPassword":"PASS1","lastConnectedMs":500}]"""
        val decoded = json.decodeFromString<List<SavedDeviceRecord>>(legacyJson).map { it.normalized() }
        assertEquals(1, decoded.size)
        assertEquals("ws://203.0.113.10:8443/ws", decoded[0].publicWsUrl)
        assertEquals("PASS1", decoded[0].publicPassword)
        assertEquals("PASS1", decoded[0].resolvePasswordForUrl("ws://203.0.113.20:8443/ws"))

        val cleared = decoded[0].mergeSuccess(
            wsUrl = "ws://192.168.1.151:8443/ws",
            deviceId = "dev_1",
            deviceName = "OfficePC",
            pairCode = "xyz111",
            password = "PASS1",
            identityFingerprint = "fp",
            cachePassword = false,
            nowMs = 900L
        )
        assertEquals("", cleared.cachedPassword)
        assertEquals("", cleared.lanPassword)
        assertEquals("", cleared.publicPassword)
        assertTrue(json.encodeToString(cleared).contains("publicWsUrl"))
    }
}
