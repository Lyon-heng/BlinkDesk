package com.agilecapsule.remotepc.tailscale

import android.content.Context
import android.net.ConnectivityManager
import android.os.Build
import com.agilecapsule.remotepc.contract.TailscalePeerDto
import com.agilecapsule.remotepc.contract.TailscaleStatusDto
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json
import tsbridge.Tsbridge
import java.io.File
import java.net.URI

data class TunneledEndpoint(
    val effectiveWsUrl: String,
    val localTurnPort: Int
)

class TailscaleBridgeManager(private val appContext: Context) {

    @Serializable
    private data class TunnelPortsJson(
        val wsPort: Int = 0,
        val turnPort: Int = 0
    )

    @Serializable
    private data class AndroidIfaceJson(
        val name: String,
        val index: Int,
        val mtu: Int,
        val up: Boolean,
        val cidrs: List<String>
    )

    private val json = Json { ignoreUnknownKeys = true }
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    private val _status = MutableStateFlow(TailscaleStatusDto())
    val status: StateFlow<TailscaleStatusDto> = _status.asStateFlow()

    private val _peers = MutableStateFlow<List<TailscalePeerDto>>(emptyList())
    val peers: StateFlow<List<TailscalePeerDto>> = _peers.asStateFlow()

    private var pollJob: Job? = null

    fun ensureStarted() {
        scope.launch {
            runCatching {
                pushAndroidInterfaces()
                val stateDir = File(appContext.filesDir, "tailscale-state").apply { mkdirs() }
                val rawHost = "${Build.MANUFACTURER}-${Build.MODEL}"
                Tsbridge.start(stateDir.absolutePath, rawHost, "")
            }.onFailure { err ->
                _status.value = _status.value.copy(
                    error = err.message ?: "启动 Tailscale 失败"
                )
            }
            startPollingIfNeeded()
            refreshNow()
        }
    }

    fun stopAll() {
        pollJob?.cancel()
        pollJob = null
        scope.launch {
            runCatching { Tsbridge.stop() }
            _status.value = TailscaleStatusDto()
            _peers.value = emptyList()
        }
    }

    suspend fun startInteractiveLogin(): Result<String> = withContext(Dispatchers.IO) {
        runCatching {
            pushAndroidInterfaces()
            val stateDir = File(appContext.filesDir, "tailscale-state").apply { mkdirs() }
            val rawHost = "${Build.MANUFACTURER}-${Build.MODEL}"
            Tsbridge.start(stateDir.absolutePath, rawHost, "")
            startPollingIfNeeded()
            val authUrl = Tsbridge.startLogin()
            refreshNow()
            authUrl
        }
    }

    private fun pushAndroidInterfaces() {
        runCatching {
            val cm = appContext.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
                ?: return
            val networks = cm.allNetworks
            val items = mutableListOf<AndroidIfaceJson>()
            var idx = 2
            for (net in networks) {
                val lp = cm.getLinkProperties(net) ?: continue
                val ifName = lp.interfaceName?.takeIf { it.isNotBlank() } ?: continue
                val cidrs = lp.linkAddresses.mapNotNull { la ->
                    val hostAddr = la.address?.hostAddress?.substringBefore('%') ?: return@mapNotNull null
                    "$hostAddr/${la.prefixLength}"
                }
                if (cidrs.isEmpty()) continue
                val mtu = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) lp.mtu else 1500
                items.add(
                    AndroidIfaceJson(
                        name = ifName,
                        index = idx++,
                        mtu = if (mtu > 0) mtu else 1500,
                        up = true,
                        cidrs = cidrs
                    )
                )
            }
            if (items.isNotEmpty()) {
                Tsbridge.updateInterfaces(json.encodeToString(kotlinx.serialization.builtins.ListSerializer(AndroidIfaceJson.serializer()), items))
            }
        }
    }

    suspend fun logout(): Result<Unit> = withContext(Dispatchers.IO) {
        runCatching {
            Tsbridge.logout()
            _peers.value = emptyList()
            refreshNow()
        }
    }

    suspend fun refreshNow() = withContext(Dispatchers.IO) {
        pushAndroidInterfaces()
        val rawStatus = runCatching { Tsbridge.getStatus() }.getOrNull() ?: return@withContext
        val parsedStatus = runCatching {
            json.decodeFromString(TailscaleStatusDto.serializer(), rawStatus)
        }.getOrNull() ?: return@withContext
        _status.value = parsedStatus

        if (parsedStatus.state == "Running") {
            val rawPeers = runCatching { Tsbridge.listPeers() }.getOrNull()
            if (!rawPeers.isNullOrBlank()) {
                val parsedPeers = runCatching {
                    json.decodeFromString<List<TailscalePeerDto>>(rawPeers)
                }.getOrDefault(emptyList())
                _peers.value = parsedPeers
            }
        } else if (_peers.value.isNotEmpty()) {
            _peers.value = emptyList()
        }
    }

    suspend fun prepareSignalingEndpoint(rawWsUrl: String): TunneledEndpoint = withContext(Dispatchers.IO) {
        val trimmed = rawWsUrl.trim()
        val uri = runCatching { URI(trimmed) }.getOrNull()
            ?: return@withContext TunneledEndpoint(trimmed, 0)
        val host = uri.host?.trim()?.removePrefix("[")?.removeSuffix("]") ?: ""
        if (!isTailscaleHost(host)) {
            return@withContext TunneledEndpoint(trimmed, 0)
        }

        refreshNow()
        val cur = _status.value
        if (!cur.started) {
            error("公网组网未启动，请先在首页开启或登录 Tailscale")
        }
        if (cur.state != "Running") {
            error("Tailscale 尚未在线 (${cur.state})，请先点击「登录 Tailscale」完成授权")
        }

        val remoteWsPort = if (uri.port > 0) uri.port else 8443
        val rawPorts = Tsbridge.startTunnel(host, remoteWsPort.toLong(), 3478L)
        val ports = json.decodeFromString(TunnelPortsJson.serializer(), rawPorts)
        refreshNow()

        val pathAndQuery = buildString {
            val p = uri.rawPath?.takeIf { it.isNotEmpty() } ?: "/ws"
            append(p)
            if (!uri.rawQuery.isNullOrEmpty()) {
                append('?').append(uri.rawQuery)
            }
        }
        TunneledEndpoint(
            effectiveWsUrl = "ws://127.0.0.1:${ports.wsPort}$pathAndQuery",
            localTurnPort = ports.turnPort
        )
    }

    private fun startPollingIfNeeded() {
        if (pollJob?.isActive == true) return
        pollJob = scope.launch {
            while (isActive) {
                refreshNow()
                val delayMs = if (_status.value.state == "Running") 3000L else 1500L
                delay(delayMs)
            }
        }
    }

    companion object {
        fun isTailscaleHost(rawHost: String): Boolean =
            com.agilecapsule.remotepc.contract.EndpointClassifier.isTailscaleHost(rawHost)
    }
}
