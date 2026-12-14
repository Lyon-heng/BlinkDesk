package com.agilecapsule.remotepc.host

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.os.Build
import android.util.Log
import androidx.core.app.NotificationCompat
import com.agilecapsule.remotepc.R
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.net.Inet4Address
import java.net.NetworkInterface

data class HostStandbyState(
    val standbyActive: Boolean = false,
    val listeningPort: Int = 0,
    val localWsUrl: String = ""
)

/**
 * 手机零配置常驻待命管理器（参考 RustDesk / ToDesk / AirDroid 按需授权机制）：
 *
 * 1. 打开 BlinkDesk 即自动在后台启动轻量级本地信令（8445）+ UDP 48899 局域网应答，
 *    无需进入「网络与中继」、无需挑选电脑、无需提前弹录屏权限；
 * 2. 局域网内所有电脑和其他手机立刻自动发现本机；
 * 3. 当电脑或另一台手机点击「发起远程控制」时：
 *    - 若 HostService 已持有录屏授权 → 0 弹窗秒连；
 *    - 若尚未授权 → 暂存该会话的 Offer 与 ICE，立刻拉起透明授权页 HostConsentActivity，
 *      用户只需点一次「立即开始」即可无缝接通并推流，后续重连免弹窗。
 */
object HostStandbyManager : HostLocalSignalingServer.Listener {

    private const val tag = "HostStandby"
    private const val CONSENT_CHANNEL_ID = "blinkdesk_incoming_consent"
    const val CONSENT_NOTIFICATION_ID = 42009

    private data class PendingIce(
        val sdpMid: String,
        val sdpMLineIndex: Int,
        val candidate: String
    )

    private data class PendingSession(
        val sessionId: String,
        val sessionToken: String,
        val clientName: String,
        var offerSdp: String? = null,
        val iceList: MutableList<PendingIce> = mutableListOf()
    )

    private val lock = Any()
    private var appContext: Context? = null
    private var localSignaling: HostLocalSignalingServer? = null
    private var lanResponder: HostLanResponder? = null
    private var activeService: HostService? = null
    private var pendingSession: PendingSession? = null
    @Volatile
    private var appForeground: Boolean = false

    private val _state = MutableStateFlow(HostStandbyState())
    val state: StateFlow<HostStandbyState> = _state.asStateFlow()

    fun setForeground(foreground: Boolean) {
        appForeground = foreground
    }

    /** 幂等启动：打开 App 或启动 HostService 时调用，确保本地信令与 UDP 发现始终在线。 */
    fun ensureStarted(context: Context): Int {
        synchronized(lock) {
            val ctx = context.applicationContext
            appContext = ctx
            val existing = localSignaling
            if (existing != null && existing.listeningPort > 0) {
                refreshLocalUrlLocked(existing.listeningPort)
                return existing.listeningPort
            }
            val identity = HostIdentity.load(ctx)
            val srv = HostLocalSignalingServer(
                identity = identity,
                profileProvider = {
                    val dm = ctx.resources.displayMetrics
                    HostDeviceProfile(
                        resolution = "${dm.widthPixels}x${dm.heightPixels}",
                        scaleFactor = dm.density,
                        lanIps = collectLanIps()
                    )
                },
                listener = this
            )
            val port = srv.start()
            if (port > 0) {
                localSignaling = srv
                runCatching { lanResponder?.stop() }
                lanResponder = HostLanResponder.start(identity, port)
                refreshLocalUrlLocked(port)
                Log.i(tag, "手机自动待命已就绪: port=$port url=${_state.value.localWsUrl}")
            } else {
                Log.w(tag, "手机自动待命启动失败：无法绑定本地端口")
            }
            return port
        }
    }

    /** HostService 拿到 MediaProjection 后挂载，若有待处理的来电会话立刻接管并回发 Answer。 */
    fun attachService(service: HostService) {
        val replay: PendingSession?
        synchronized(lock) {
            appContext = service.applicationContext
            ensureStarted(service.applicationContext)
            activeService = service
            replay = pendingSession
            pendingSession = null
        }
        cancelConsentNotification(service.applicationContext)
        if (replay != null) {
            Log.i(tag, "HostService 已就绪，立刻接管待连接会话: ${replay.sessionId} (${replay.clientName})")
            service.onLocalClientAuthorized(replay.sessionId, replay.sessionToken, replay.clientName)
            replay.offerSdp?.let { sdp ->
                service.onLocalOffer(replay.sessionId, replay.sessionToken, sdp)
            }
            replay.iceList.forEach { ice ->
                service.onLocalIceCandidate(replay.sessionId, ice.sdpMid, ice.sdpMLineIndex, ice.candidate)
            }
        }
    }

    fun detachService(service: HostService) {
        synchronized(lock) {
            if (activeService === service) {
                activeService = null
            }
        }
    }

    /** 用户在按需授权弹窗中点了取消：立刻关闭等待中的来电连接，避免电脑端干等。 */
    fun rejectPendingSession(reason: String, message: String) {
        val rejected: PendingSession?
        val srv: HostLocalSignalingServer?
        val ctx: Context?
        synchronized(lock) {
            rejected = pendingSession
            pendingSession = null
            srv = localSignaling
            ctx = appContext
        }
        ctx?.let { cancelConsentNotification(it) }
        if (rejected != null) {
            Log.i(tag, "用户拒绝了来电投屏授权: ${rejected.sessionId} reason=$reason")
            srv?.closeSession(rejected.sessionId, reason, message)
        }
    }

    fun isActiveSession(sessionId: String): Boolean =
        localSignaling?.isActiveSession(sessionId) == true

    fun sendAnswer(sessionId: String, sessionToken: String, sdp: String): Boolean =
        localSignaling?.sendAnswer(sessionId, sessionToken, sdp) == true

    fun sendIceCandidate(
        sessionId: String,
        sessionToken: String,
        sdpMid: String,
        sdpMLineIndex: Int,
        candidate: String
    ): Boolean = localSignaling?.sendIceCandidate(sessionId, sessionToken, sdpMid, sdpMLineIndex, candidate) == true

    fun localWsUrl(): String = _state.value.localWsUrl

    fun listeningPort(): Int = _state.value.listeningPort

    // ------------------------------------------------------------------
    // HostLocalSignalingServer.Listener
    // ------------------------------------------------------------------

    override fun onLocalClientAuthorized(sessionId: String, sessionToken: String, clientName: String) {
        val svc: HostService?
        val ctx: Context?
        synchronized(lock) {
            svc = activeService
            ctx = appContext
            if (svc == null) {
                pendingSession = PendingSession(
                    sessionId = sessionId,
                    sessionToken = sessionToken,
                    clientName = clientName.ifBlank { "远端设备" }
                )
            }
        }
        if (svc != null) {
            svc.onLocalClientAuthorized(sessionId, sessionToken, clientName)
        } else if (ctx != null) {
            Log.i(tag, "收到来电远控请求($clientName)，拉起一键录屏授权页")
            triggerOnDemandConsent(ctx, clientName.ifBlank { "远端设备" })
        }
    }

    override fun onLocalOffer(sessionId: String, sessionToken: String, sdp: String) {
        val svc: HostService?
        synchronized(lock) {
            svc = activeService
            if (svc == null) {
                val p = pendingSession
                if (p != null && p.sessionId == sessionId) {
                    p.offerSdp = sdp
                } else {
                    pendingSession = PendingSession(
                        sessionId = sessionId,
                        sessionToken = sessionToken,
                        clientName = "远端设备",
                        offerSdp = sdp
                    )
                }
            }
        }
        svc?.onLocalOffer(sessionId, sessionToken, sdp)
    }

    override fun onLocalIceCandidate(sessionId: String, sdpMid: String, sdpMLineIndex: Int, candidate: String) {
        val svc: HostService?
        synchronized(lock) {
            svc = activeService
            if (svc == null) {
                val p = pendingSession
                if (p != null && p.sessionId == sessionId) {
                    p.iceList.add(PendingIce(sdpMid, sdpMLineIndex, candidate))
                }
            }
        }
        svc?.onLocalIceCandidate(sessionId, sdpMid, sdpMLineIndex, candidate)
    }

    override fun onLocalSessionClosed(sessionId: String, reason: String) {
        val svc: HostService?
        val ctx: Context?
        synchronized(lock) {
            svc = activeService
            ctx = appContext
            if (pendingSession?.sessionId == sessionId) {
                pendingSession = null
            }
        }
        ctx?.let { cancelConsentNotification(it) }
        svc?.onLocalSessionClosed(sessionId, reason)
    }

    // ------------------------------------------------------------------
    // 拉起透明按需授权页 + 后台横幅通知兜底
    // ------------------------------------------------------------------

    private fun triggerOnDemandConsent(context: Context, clientName: String) {
        val intent = Intent(context, HostConsentActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_SINGLE_TOP)
            putExtra(HostConsentActivity.EXTRA_CLIENT_NAME, clientName)
        }
        // 前台时直接弹出系统录屏确认窗；后台时额外发一条高优先级横幅通知（用户点一下即可同意）
        if (!appForeground) {
            postConsentNotification(context, clientName, intent)
        }
        runCatching {
            context.startActivity(intent)
        }.onFailure { err ->
            Log.w(tag, "直接拉起授权页受限，改由通知入口唤起: ${err.message}")
            postConsentNotification(context, clientName, intent)
        }
    }

    private fun postConsentNotification(context: Context, clientName: String, intent: Intent) {
        runCatching {
            val nm = context.getSystemService(NotificationManager::class.java) ?: return
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                val ch = NotificationChannel(
                    CONSENT_CHANNEL_ID,
                    "远控连接请求",
                    NotificationManager.IMPORTANCE_HIGH
                ).apply {
                    description = "当电脑或其他手机请求控制本机时弹出快速同意通知"
                }
                nm.createNotificationChannel(ch)
            }
            val flags = PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
            val pi = PendingIntent.getActivity(context, 42009, intent, flags)
            val notif = NotificationCompat.Builder(context, CONSENT_CHANNEL_ID)
                .setSmallIcon(R.mipmap.ic_launcher)
                .setContentTitle("$clientName 请求控制本机")
                .setContentText("点此允许屏幕共享并立即接通远控")
                .setPriority(NotificationCompat.PRIORITY_HIGH)
                .setCategory(NotificationCompat.CATEGORY_CALL)
                .setAutoCancel(true)
                .setContentIntent(pi)
                .setFullScreenIntent(pi, true)
                .build()
            nm.notify(CONSENT_NOTIFICATION_ID, notif)
        }
    }

    fun cancelConsentNotification(context: Context) {
        runCatching {
            val nm = context.getSystemService(NotificationManager::class.java)
            nm?.cancel(CONSENT_NOTIFICATION_ID)
        }
    }

    private fun refreshLocalUrlLocked(port: Int) {
        val ips = collectLanIps()
        val url = if (port > 0 && ips.isNotEmpty()) "ws://${ips.first()}:$port/ws" else ""
        _state.value = HostStandbyState(
            standbyActive = port > 0,
            listeningPort = port,
            localWsUrl = url
        )
    }

    private fun collectLanIps(): List<String> = runCatching {
        NetworkInterface.getNetworkInterfaces().toList()
            .filter { it.isUp && !it.isLoopback }
            .sortedByDescending { it.name.startsWith("wlan") || it.name.startsWith("eth") }
            .flatMap { it.inetAddresses.toList() }
            .filterIsInstance<Inet4Address>()
            .filter { !it.isLoopbackAddress && (it.isSiteLocalAddress || it.isLinkLocalAddress) }
            .mapNotNull { it.hostAddress }
            .distinct()
            .take(4)
    }.getOrDefault(emptyList())
}
