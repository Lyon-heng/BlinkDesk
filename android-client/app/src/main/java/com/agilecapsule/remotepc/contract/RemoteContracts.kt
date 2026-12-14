package com.agilecapsule.remotepc.contract

import androidx.compose.runtime.Immutable
import org.webrtc.EglBase
import org.webrtc.VideoTrack

/** 对用户展示的三类连接方式，底层仍由 ICE 自动选择具体线路。 */
enum class LinkCategory(val label: String) {
    LAN("内网连接"),
    P2P("P2P连接"),
    PUBLIC("公网连接")
}

enum class IceLinkMode(
    val label: String,
    val shortBadge: String,
    val category: LinkCategory? = null
) {
    CONNECTING("连接中", "【连接中】"),
    LAN_HOST_V6("内网连接 (IPv6)", "【内网连接】", LinkCategory.LAN),
    LAN_HOST_V4("内网连接 (IPv4)", "【内网连接】", LinkCategory.LAN),
    STUN_P2P_V6("P2P连接 (IPv6)", "【P2P连接】", LinkCategory.P2P),
    STUN_P2P_V4("P2P连接 (IPv4)", "【P2P连接】", LinkCategory.P2P),
    TURN_RELAY_UDP("公网连接 (UDP)", "【公网连接】", LinkCategory.PUBLIC),
    TURN_RELAY_TLS443("公网连接 (TCP/TLS)", "【公网连接】", LinkCategory.PUBLIC),
    DISCONNECTED("未连接", "【未连接】")
}

@Immutable
data class OnlineDeviceDto(
    val deviceId: String,
    val pairCode: String = "",
    val deviceName: String,
    val os: String,
    val lanIps: List<String> = emptyList(),
    val resolution: String = "",
    val scaleFactor: Float = 1.0f,
    val codecs: List<String> = emptyList(),
    val busy: Boolean = false,
    val authMode: String = "zk_argon2id",
    val pwdSaltHex: String = "",
    val challengeNonce: String = "",
    val identityPubKeyB64: String = "",
    val identityFingerprint: String = ""
)

enum class AccessRouteKind(val label: String) {
    LAN("内网"),
    PUBLIC_DIRECT("公网直连"),
    TAILSCALE("Tailscale")
}

@Immutable
data class LanHostDto(
    val deviceId: String,
    val name: String = "",
    val pairCode: String = "",
    val ip: String = "",
    val wsUrl: String = "",
    val passwordless: Boolean = false,
    val lanSecret: String = "",
    val isAndroid: Boolean = false
)

@Immutable
data class SavedRouteCredential(
    val route: AccessRouteKind,
    val wsUrl: String,
    val password: String,
    val lastConnectedMs: Long
)

object EndpointClassifier {
    private val IPV4_REGEX = Regex("""^(\d{1,3})\.(\d{1,3})\.(\d{1,3})\.(\d{1,3})$""")

    fun extractHost(wsUrl: String): String {
        val raw = wsUrl.trim()
        if (raw.isEmpty()) return ""
        val uriHost = runCatching { java.net.URI(raw).host }.getOrNull()
        val candidate = (uriHost ?: raw.substringAfter("://").substringBefore("/").substringBefore(":"))
            .trim()
            .removePrefix("[")
            .removeSuffix("]")
            .lowercase()
        return candidate
    }

    fun isTailscaleHost(rawHost: String): Boolean {
        val clean = rawHost.trim().removePrefix("[").removeSuffix("]").lowercase()
        if (clean.endsWith(".ts.net")) return true
        val match = IPV4_REGEX.matchEntire(clean) ?: return false
        val a = match.groupValues[1].toIntOrNull() ?: return false
        val b = match.groupValues[2].toIntOrNull() ?: return false
        return a == 100 && b in 64..127
    }

    fun classify(wsUrl: String): AccessRouteKind {
        val host = extractHost(wsUrl)
        if (host.isEmpty()) return AccessRouteKind.LAN
        if (isTailscaleHost(host)) return AccessRouteKind.TAILSCALE
        if (host == "localhost" || host == "::1" || host.endsWith(".local")) {
            return AccessRouteKind.LAN
        }
        val ipv4 = IPV4_REGEX.matchEntire(host)
        if (ipv4 != null) {
            val a = ipv4.groupValues[1].toIntOrNull() ?: 0
            val b = ipv4.groupValues[2].toIntOrNull() ?: 0
            val isPrivateV4 = a == 10 ||
                a == 127 ||
                (a == 172 && b in 16..31) ||
                (a == 192 && b == 168) ||
                (a == 169 && b == 254)
            return if (isPrivateV4) AccessRouteKind.LAN else AccessRouteKind.PUBLIC_DIRECT
        }
        if (host.contains(':')) {
            val isLocalV6 = host.startsWith("fe80:") ||
                host.startsWith("fc") ||
                host.startsWith("fd") ||
                host == "::1"
            return if (isLocalV6) AccessRouteKind.LAN else AccessRouteKind.PUBLIC_DIRECT
        }
        return AccessRouteKind.PUBLIC_DIRECT
    }
}

@Immutable
@kotlinx.serialization.Serializable
data class SavedDeviceRecord(
    val deviceId: String,
    val deviceName: String,
    val wsUrl: String,
    val pairCode: String = "",
    val cachedPassword: String = "",
    val identityFingerprint: String = "",
    val lastConnectedMs: Long = 0L,
    val lanWsUrl: String = "",
    val lanPassword: String = "",
    val lanLastConnectedMs: Long = 0L,
    val publicWsUrl: String = "",
    val publicPassword: String = "",
    val publicLastConnectedMs: Long = 0L,
    val tsWsUrl: String = "",
    val tsPassword: String = "",
    val tsLastConnectedMs: Long = 0L,
    val lastRouteName: String = "",
    val isAndroid: Boolean = false
) {
    /**
     * Migrates legacy single-URL records so previously saved devices immediately populate
     * the matching LAN / Public / Tailscale slot without losing credentials.
     */
    fun normalized(): SavedDeviceRecord {
        if (wsUrl.isBlank()) return this
        val kind = EndpointClassifier.classify(wsUrl)
        return when (kind) {
            AccessRouteKind.LAN -> if (lanWsUrl.isBlank()) {
                copy(
                    lanWsUrl = wsUrl,
                    lanPassword = lanPassword.ifEmpty { cachedPassword },
                    lanLastConnectedMs = if (lanLastConnectedMs > 0L) lanLastConnectedMs else lastConnectedMs,
                    lastRouteName = lastRouteName.ifBlank { kind.name }
                )
            } else this
            AccessRouteKind.PUBLIC_DIRECT -> if (publicWsUrl.isBlank()) {
                copy(
                    publicWsUrl = wsUrl,
                    publicPassword = publicPassword.ifEmpty { cachedPassword },
                    publicLastConnectedMs = if (publicLastConnectedMs > 0L) publicLastConnectedMs else lastConnectedMs,
                    lastRouteName = lastRouteName.ifBlank { kind.name }
                )
            } else this
            AccessRouteKind.TAILSCALE -> if (tsWsUrl.isBlank()) {
                copy(
                    tsWsUrl = wsUrl,
                    tsPassword = tsPassword.ifEmpty { cachedPassword },
                    tsLastConnectedMs = if (tsLastConnectedMs > 0L) tsLastConnectedMs else lastConnectedMs,
                    lastRouteName = lastRouteName.ifBlank { kind.name }
                )
            } else this
        }
    }

    fun savedRoutes(): List<SavedRouteCredential> {
        val norm = normalized()
        return buildList {
            if (norm.lanWsUrl.isNotBlank()) {
                add(
                    SavedRouteCredential(
                        route = AccessRouteKind.LAN,
                        wsUrl = norm.lanWsUrl,
                        password = norm.lanPassword.ifEmpty { norm.cachedPassword },
                        lastConnectedMs = norm.lanLastConnectedMs
                    )
                )
            }
            if (norm.publicWsUrl.isNotBlank()) {
                add(
                    SavedRouteCredential(
                        route = AccessRouteKind.PUBLIC_DIRECT,
                        wsUrl = norm.publicWsUrl,
                        password = norm.publicPassword.ifEmpty { norm.cachedPassword },
                        lastConnectedMs = norm.publicLastConnectedMs
                    )
                )
            }
            if (norm.tsWsUrl.isNotBlank()) {
                add(
                    SavedRouteCredential(
                        route = AccessRouteKind.TAILSCALE,
                        wsUrl = norm.tsWsUrl,
                        password = norm.tsPassword.ifEmpty { norm.cachedPassword },
                        lastConnectedMs = norm.tsLastConnectedMs
                    )
                )
            }
        }.sortedByDescending { it.lastConnectedMs }
    }

    fun routeCredential(kind: AccessRouteKind): SavedRouteCredential? =
        savedRoutes().firstOrNull { it.route == kind }

    fun resolvePasswordForUrl(targetWsUrl: String): String {
        val norm = normalized()
        val kind = EndpointClassifier.classify(targetWsUrl)
        val exactRoutePwd = when (kind) {
            AccessRouteKind.LAN -> norm.lanPassword
            AccessRouteKind.PUBLIC_DIRECT -> norm.publicPassword
            AccessRouteKind.TAILSCALE -> norm.tsPassword
        }
        return exactRoutePwd
            .ifEmpty { norm.cachedPassword }
            .ifEmpty { norm.publicPassword }
            .ifEmpty { norm.tsPassword }
            .ifEmpty { norm.lanPassword }
    }

    /**
     * Merges a newly authenticated session into the saved device record, keeping LAN,
     * Direct Public, and Tailscale routes + credentials saved independently.
     */
    fun mergeSuccess(
        wsUrl: String,
        deviceId: String,
        deviceName: String,
        pairCode: String,
        password: String,
        identityFingerprint: String,
        cachePassword: Boolean,
        nowMs: Long,
        isAndroid: Boolean = this.isAndroid
    ): SavedDeviceRecord {
        val base = normalized()
        val cleanUrl = wsUrl.trim()
        val kind = EndpointClassifier.classify(cleanUrl)
        val pwdToSave = if (cachePassword) password else ""

        val nextLanUrl = if (kind == AccessRouteKind.LAN) cleanUrl else base.lanWsUrl
        val nextLanPwd = if (cachePassword && nextLanUrl.isNotBlank()) pwdToSave else ""
        val nextLanMs = if (kind == AccessRouteKind.LAN) nowMs else base.lanLastConnectedMs

        val nextPubUrl = if (kind == AccessRouteKind.PUBLIC_DIRECT) cleanUrl else base.publicWsUrl
        val nextPubPwd = if (cachePassword && nextPubUrl.isNotBlank()) pwdToSave else ""
        val nextPubMs = if (kind == AccessRouteKind.PUBLIC_DIRECT) nowMs else base.publicLastConnectedMs

        val nextTsUrl = if (kind == AccessRouteKind.TAILSCALE) cleanUrl else base.tsWsUrl
        val nextTsPwd = if (cachePassword && nextTsUrl.isNotBlank()) pwdToSave else ""
        val nextTsMs = if (kind == AccessRouteKind.TAILSCALE) nowMs else base.tsLastConnectedMs

        return SavedDeviceRecord(
            deviceId = deviceId,
            deviceName = deviceName,
            wsUrl = cleanUrl,
            pairCode = pairCode,
            cachedPassword = pwdToSave.ifEmpty { if (cachePassword) base.cachedPassword else "" },
            identityFingerprint = identityFingerprint.ifBlank { base.identityFingerprint },
            lastConnectedMs = nowMs,
            lanWsUrl = nextLanUrl,
            lanPassword = nextLanPwd,
            lanLastConnectedMs = nextLanMs,
            publicWsUrl = nextPubUrl,
            publicPassword = nextPubPwd,
            publicLastConnectedMs = nextPubMs,
            tsWsUrl = nextTsUrl,
            tsPassword = nextTsPwd,
            tsLastConnectedMs = nextTsMs,
            lastRouteName = kind.name,
            isAndroid = isAndroid || base.isAndroid
        )
    }
}

@Immutable
@kotlinx.serialization.Serializable
data class AppSettings(
    val defaultMaxWidth: Int = 1920,
    val defaultMaxHeight: Int = 1080,
    val defaultBitrateKbps: Int = 14000,
    val defaultFps: Int = 60,
    val preferIpv6: Boolean = true,
    val customTurnUrl: String = "",
    val customTurnUser: String = "",
    val customTurnPass: String = "",
    val autoReconnect: Boolean = true,
    val cachePassword: Boolean = true,
    val tailscaleEnabled: Boolean = true
)

@Immutable
@kotlinx.serialization.Serializable
data class TailscaleStatusDto(
    val started: Boolean = false,
    val state: String = "Stopped",
    val authUrl: String = "",
    val ip4: String = "",
    val ip6: String = "",
    val hostname: String = "",
    val error: String = "",
    val tunnelActive: Boolean = false,
    val targetHost: String = "",
    val localWsPort: Int = 0,
    val localTurnPort: Int = 0
)

@Immutable
@kotlinx.serialization.Serializable
data class TailscalePeerDto(
    val id: String = "",
    val hostName: String = "",
    val dnsName: String = "",
    val ip4: String = "",
    val os: String = "",
    val online: Boolean = false
)

@Immutable
data class ViewportRect(
    val offsetX: Float,
    val offsetY: Float,
    val width: Float,
    val height: Float
)

@Immutable
data class MonitorInfo(
    val index: Int,
    val name: String,
    val isPrimary: Boolean,
    val isVirtual: Boolean = false,
    val physWidth: Int,
    val physHeight: Int,
    val scaleFactor: Float
)

@Immutable
data class RemoteSessionUiState(
    val isQueryingDevices: Boolean = false,
    val onlineDevices: List<OnlineDeviceDto> = emptyList(),
    val isDiscoveringLan: Boolean = false,
    val lanDevices: List<LanHostDto> = emptyList(),
    val savedDevices: List<SavedDeviceRecord> = emptyList(),
    val settings: AppSettings = AppSettings(),
    val isConnecting: Boolean = false,
    val isConnected: Boolean = false,
    val isRemoteAndroid: Boolean = false,
    val remoteDeviceName: String = "",
    val remoteAudioMuted: Boolean = false,
    val remotePhoneSpeakerMuted: Boolean = false,
    val reconnectAttempt: Int = 0,
    val sessionId: String? = null,
    val linkMode: IceLinkMode = IceLinkMode.DISCONNECTED,
    val monitors: List<MonitorInfo> = emptyList(),
    val activeMonitorIndex: Int = 0,
    val vddInstalled: Boolean = false,
    val maxVirtualDisplays: Int = 3,
    val isCreatingVirtualDisplay: Boolean = false,
    val streamWidth: Int = 1920,
    val streamHeight: Int = 1080,
    val targetFps: Int = 60,
    val targetBitrateKbps: Int = 8000,
    val rttMs: Int = 0,
    val decodeFps: Float = 0f,
    val bitrateKbps: Int = 0,
    val codecName: String = "H264",
    val zoomScale: Float = 1.0f,
    val panX: Float = 0f,
    val panY: Float = 0f,
    val isHostLocked: Boolean = false,
    val sasShortCode: String = "",
    val identityFingerprint: String = "",
    val isTrackpadMode: Boolean = false,
    val isGameMouseMode: Boolean = false,
    val hostComposeCursor: Boolean = false,
    val hostCursorVisible: Boolean = true,
    val hostCursorKind: Int = 0,
    val hostCursorNormX: Float = 0.5f,
    val hostCursorNormY: Float = 0.5f,
    val hostCursorVersion: Int = 0,
    val isVirtualGamepadVisible: Boolean = false,
    val showDetailedStatsHud: Boolean = false,
    val gamepadBackendAvailable: Boolean? = null,
    val gamepadStatusMessage: String = "",
    val jbDelayMs: Int = 0,
    val decodeMs: Int = 0,
    val framesDropped: Int = 0,
    val jitterMs: Int = 0,
    val framesEmitted: Int = 0,
    val framesDecoded: Int = 0,
    val jbTargetMs: Int = 0,
    val jbMinMs: Int = 0,
    val jbFlush: Int = 0,
    val showVirtualKeyboardBar: Boolean = false,
    val tailscaleStatus: TailscaleStatusDto = TailscaleStatusDto(),
    val tailscalePeers: List<TailscalePeerDto> = emptyList(),
    val isTailscaleBusy: Boolean = false,
    val errorBanner: String? = null,
    val toastMessage: String? = null
)

interface SignalingClient {
    suspend fun queryOnlineDevices(serverWsUrl: String, filterDeviceId: String = ""): Result<List<OnlineDeviceDto>>

    suspend fun connectAndAuthenticate(
        serverWsUrl: String,
        deviceId: String,
        password: String,
        clientId: String,
        clientName: String
    ): Result<AuthSessionContext>

    fun sendSdpOffer(sessionId: String, sdp: String)
    fun sendIceCandidate(sessionId: String, sdpMid: String, sdpMLineIndex: Int, candidate: String)
    fun closeSession(sessionId: String, reason: String)
    fun setListener(listener: SignalingEventListener?)
    fun disconnect()
}

interface SignalingEventListener {
    fun onSdpAnswerReceived(sessionId: String, sdp: String)
    fun onRemoteIceCandidate(sessionId: String, sdpMid: String, sdpMLineIndex: Int, candidate: String)
    fun onSessionClosed(reason: String)
    fun onSignalingError(code: Int, message: String, fatal: Boolean)
}

interface RtcEngine {
    fun initialize(eglContext: EglBase.Context, listener: RtcEngineListener)
    fun startSession(ctx: AuthSessionContext, settings: AppSettings)
    fun applyRemoteAnswer(sdp: String)
    fun addRemoteIceCandidate(sdpMid: String, sdpMLineIndex: Int, candidate: String)
    fun sendBinaryControlFrame(frame: ByteArray): Boolean
    fun sendControlJson(json: String): Boolean
    fun setRemoteAudioMuted(muted: Boolean) {}
    fun triggerIceRestart()
    fun stopSession() {}
    fun release()
}

interface RtcEngineListener {
    fun onLocalSdpOfferCreated(sdp: String)
    fun onLocalIceCandidateGenerated(sdpMid: String, sdpMLineIndex: Int, candidate: String)
    fun onIceLinkModeChanged(mode: IceLinkMode)
    fun onRemoteVideoTrackReady(track: VideoTrack)
    fun onDataChannelOpen()
    fun onDataChannelClosed()
    fun onControlJsonMessage(json: String)
    fun onHostCursorState(frame: com.agilecapsule.remotepc.protocol.ControlCodec.CursorStateFrame) {}
    fun onStatsUpdated(
        rttMs: Int,
        decodeFps: Float,
        bitrateKbps: Int,
        lossPct: Float = 0f,
        activeCodec: String? = null,
        jbDelayMs: Int = 0,
        decodeMs: Int = 0,
        framesDropped: Int = 0,
        jitterMs: Int = 0,
        framesEmitted: Int = 0,
        framesDecoded: Int = 0,
        jbTargetMs: Int = 0,
        jbMinMs: Int = 0,
        jbFlush: Int = 0
    )
    fun onRtcError(message: String)
}

data class AuthSessionContext(
    val deviceId: String = "",
    val deviceName: String = "",
    val targetOs: String = "",
    val pairCode: String = "",
    val sessionId: String,
    val sessionToken: String,
    val iceServers: List<IceServerDto>,
    val hostCodecs: List<String>,
    val identityFingerprint: String = "",
    val sasShortCode: String = "",
    val localTurnPort: Int = 0,
    /** false 时不注入 TURN，ICE 只能走内网/STUN 直连；P2P 模式首次尝试使用。 */
    val allowRelay: Boolean = true,
    /** true 时只接受 TURN 中继候选（IceTransportsType.RELAY），对应「公网连接」。 */
    val forceRelay: Boolean = false
)

data class IceServerDto(
    val urls: List<String>,
    val username: String? = null,
    val credential: String? = null
)
