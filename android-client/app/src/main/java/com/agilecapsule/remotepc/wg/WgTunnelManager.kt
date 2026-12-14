package com.agilecapsule.remotepc.wg

import android.content.Context
import android.content.Intent
import android.content.ServiceConnection
import android.net.VpnService
import android.os.IBinder
import com.agilecapsule.remotepc.wg.ipc.IWgBackend
import com.wireguard.config.Config
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import java.io.BufferedReader
import java.io.StringReader

/** WG 隧道运行状态快照，供 UI 渲染。 */
data class WgStatus(
    val state: String = "DOWN", // DOWN / UP / UNKNOWN
    val rxBytes: Long = 0,
    val txBytes: Long = 0,
    val lastHandshakeEpochMs: Long = 0L,
    val configSource: String = "未配置",
    val needsVpnAuthorization: Boolean = false,
    val error: String? = null
) {
    val isUp: Boolean get() = state == "UP"
}

/**
 * 内嵌 WireGuard 隧道管理器（主进程代理侧）。
 *
 * 真正持有 wireguard-go（libwg-go）运行时的 [WgHostService] 运行在独立 `:wg` 进程；
 * 本类在主进程通过 AIDL [IWgBackend] 代理启停与读取统计。这样主进程内的 Tailscale Go
 * 运行时（libgojni）与 WG Go 运行时分处两个进程，互不干扰，规避双 Go runtime 同进程冲突。
 *
 * 链路定位：并列可选接入链路。WG 是三层 VPN，把到内网 192.168.1.0/24 与
 * 隧道网段 10.7.0.0/24 的路由拉入隧道；信令/WebRTC 连内网地址时由系统路由自动走隧道。
 */
class WgTunnelManager(private val appContext: Context) {

    private val configStore = WgConfigStore(appContext)

    private val exceptionHandler = CoroutineExceptionHandler { _, throwable ->
        _status.update {
            it.copy(error = throwable.message ?: throwable.javaClass.simpleName)
        }
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO + exceptionHandler)
    private var statsJob: Job? = null

    private val _status = MutableStateFlow(
        WgStatus(configSource = if (configStore.hasImported()) "导入" else "未配置")
    )
    val status: StateFlow<WgStatus> = _status.asStateFlow()

    @Volatile private var proxy: IWgBackend? = null
    @Volatile private var binderReady = CompletableDeferred<IWgBackend>()
    private var bound = false

    private val connection = object : ServiceConnection {
        override fun onServiceConnected(name: android.content.ComponentName?, binder: IBinder) {
            val backend = IWgBackend.Stub.asInterface(binder)
            proxy = backend
            if (!binderReady.isCompleted) binderReady.complete(backend)
        }

        override fun onServiceDisconnected(name: android.content.ComponentName?) {
            proxy = null
            binderReady = CompletableDeferred()
        }
    }

    private fun ensureBound() {
        if (!bound) {
            val intent = Intent(appContext, WgHostService::class.java)
            appContext.bindService(intent, connection, Context.BIND_AUTO_CREATE)
            bound = true
        }
    }

    private suspend fun awaitProxy(): IWgBackend {
        ensureBound()
        return binderReady.await()
    }

    /**
     * 开启前调用：若系统尚未授权本 App 建立 VPN，返回需拉起的授权 Intent；
     * 返回 null 表示已授权，可直接 [start]。
     */
    fun prepareVpnPermission(): Intent? = runCatching {
        VpnService.prepare(appContext)
    }.onFailure { e ->
        _status.update { it.copy(error = e.message ?: e.javaClass.simpleName) }
    }.getOrNull()

    fun start() {
        scope.launch {
            runCatching {
                val ini = configStore.loadConfigIni()
                if (ini.isNullOrBlank()) {
                    _status.update {
                        it.copy(error = "请先在「设置 → WireGuard 隧道」导入或扫码添加配置")
                    }
                    return@launch
                }
                val backend = awaitProxy()
                val code = backend.startTunnel(ini)
                applyStartResult(code)
            }.onFailure { e ->
                _status.update {
                    it.copy(error = e.message ?: "开启 WG 隧道失败")
                }
            }
        }
    }

    fun stop() {
        scope.launch {
            runCatching {
                val backend = awaitProxy()
                backend.stopTunnel()
                statsJob?.cancel()
                _status.update { it.copy(state = "DOWN", rxBytes = 0, txBytes = 0, lastHandshakeEpochMs = 0) }
            }.onFailure { e ->
                _status.update { it.copy(error = e.message ?: "关闭 WG 隧道失败") }
            }
        }
    }

    fun toggle() {
        if (_status.value.isUp) stop() else start()
    }

    /** 校验并保存导入的 conf；若隧道正在运行则用新配置重载。 */
    fun importConfig(ini: String): Result<Unit> {
        val trimmed = ini.trim()
        if (trimmed.isBlank()) return Result.failure(IllegalArgumentException("配置为空"))
        return runCatching {
            parseConfig(trimmed) // 仅做格式校验，不落盘直到通过
            configStore.saveImported(trimmed)
            _status.update { it.copy(configSource = "导入", needsVpnAuthorization = false, error = null) }
            if (_status.value.isUp) {
                scope.launch {
                    runCatching {
                        val backend = awaitProxy()
                        applyStartResult(backend.startTunnel(trimmed))
                    }.onFailure { e ->
                        _status.update { it.copy(error = e.message ?: "重载 WG 配置失败") }
                    }
                }
            }
        }
    }

    /** 清除导入配置；若隧道正在运行则自动停止。 */
    fun clearImportedConfig() {
        configStore.clearImported()
        _status.update { it.copy(configSource = "未配置", error = null) }
        if (_status.value.isUp) {
            stop()
        }
    }

    private fun applyStartResult(code: Int) {
        when (code) {
            WgHostService.CODE_OK -> {
                _status.update { it.copy(state = "UP", error = null, needsVpnAuthorization = false) }
                startStatsPolling()
            }
            WgHostService.CODE_NOT_AUTHORIZED -> {
                _status.update { it.copy(needsVpnAuthorization = true, error = null) }
            }
            else -> {
                _status.update { it.copy(error = reasonMessage(code)) }
            }
        }
    }

    private fun reasonMessage(code: Int): String = when (code) {
        WgHostService.CODE_BAD_CONFIG -> "WG 配置非法"
        WgHostService.CODE_UNABLE_START_VPN -> "无法启动 VPN 服务"
        WgHostService.CODE_TUN_FAILED -> "隧道(TUN)创建失败"
        WgHostService.CODE_DNS_FAILED -> "DNS 解析失败"
        WgHostService.CODE_GO_ACTIVATION -> "WG 后端激活失败"
        else -> "开启 WG 隧道失败"
    }

    private fun parseConfig(ini: String): Config =
        Config.parse(BufferedReader(StringReader(ini)))

    private fun startStatsPolling() {
        if (statsJob?.isActive == true) return
        statsJob = scope.launch {
            while (isActive) {
                refreshStatistics()
                delay(3000L)
            }
        }
    }

    private fun refreshStatistics() {
        runCatching {
            val backend = proxy ?: return@runCatching
            val status = backend.status
            _status.update {
                it.copy(
                    state = status.getString(WgHostService.KEY_STATE) ?: it.state,
                    rxBytes = status.getLong(WgHostService.KEY_RX),
                    txBytes = status.getLong(WgHostService.KEY_TX),
                    lastHandshakeEpochMs = status.getLong(WgHostService.KEY_HANDSHAKE),
                    error = status.getString(WgHostService.KEY_ERROR) ?: it.error
                )
            }
        }
    }
}
