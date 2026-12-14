package com.agilecapsule.remotepc.wg

import android.app.Service
import android.content.Intent
import android.os.Bundle
import android.os.IBinder
import com.agilecapsule.remotepc.wg.ipc.IWgBackend
import com.wireguard.android.backend.BackendException
import com.wireguard.android.backend.GoBackend
import com.wireguard.android.backend.Tunnel
import com.wireguard.config.Config
import java.io.BufferedReader
import java.io.StringReader

/**
 * 运行在独立 `:wg` 进程的 WG 后端宿主。
 *
 * 内嵌 wireguard-go（libwg-go）运行时只在本进程构造与调用；主进程通过 AIDL 代理
 * 启停与读取统计，从而与主进程内的 Tailscale Go 运行时（libgojni）物理隔离，
 * 避免两个静态链接 Go runtime 同进程冲突导致的 native SIGSEGV。
 *
 * 本进程与主进程同 UID，私有目录互通；配置 ini 由主进程读取后经 AIDL 字符串传入，
 * 宿主不直接访问加密 prefs / Keystore。
 */
class WgHostService : Service() {

    private val backend: GoBackend by lazy { GoBackend(applicationContext) }

    private val tunnel = object : Tunnel {
        override fun getName(): String = "home"
        override fun onStateChange(state: Tunnel.State) {
            currentState = state.name
        }
    }

    @Volatile private var currentState: String = "DOWN"
    @Volatile private var lastError: String? = null

    private val stub = object : IWgBackend.Stub() {

        override fun startTunnel(configIni: String?): Int {
            if (configIni.isNullOrBlank()) return CODE_BAD_CONFIG
            return runCatching {
                val config = Config.parse(BufferedReader(StringReader(configIni)))
                backend.setState(tunnel, Tunnel.State.UP, config)
                currentState = "UP"
                lastError = null
                refreshStatistics()
                CODE_OK
            }.getOrElse { e ->
                lastError = e.message ?: e.javaClass.simpleName
                mapReason(e)
            }
        }

        override fun stopTunnel() {
            runCatching {
                backend.setState(tunnel, Tunnel.State.DOWN, null)
            }.onFailure { e ->
                lastError = e.message ?: e.javaClass.simpleName
            }
            currentState = "DOWN"
            refreshStatistics()
        }

        override fun getStatus(): Bundle = Bundle().apply {
            refreshStatistics()
            putString(KEY_STATE, currentState)
            putLong(KEY_RX, rxBytes)
            putLong(KEY_TX, txBytes)
            putLong(KEY_HANDSHAKE, handshakeEpochMs)
            putString(KEY_ERROR, lastError)
        }
    }

    @Volatile private var rxBytes: Long = 0L
    @Volatile private var txBytes: Long = 0L
    @Volatile private var handshakeEpochMs: Long = 0L

    private fun refreshStatistics() {
        runCatching {
            val stats = backend.getStatistics(tunnel)
            val peerKey = stats.peers().firstOrNull()
            val peer = peerKey?.let { stats.peer(it) }
            rxBytes = stats.totalRx()
            txBytes = stats.totalTx()
            handshakeEpochMs = peer?.latestHandshakeEpochMillis() ?: 0L
        }
    }

    private fun mapReason(e: Throwable): Int = when (e) {
        is BackendException -> when (e.reason) {
            BackendException.Reason.VPN_NOT_AUTHORIZED -> CODE_NOT_AUTHORIZED
            BackendException.Reason.TUNNEL_MISSING_CONFIG -> CODE_BAD_CONFIG
            BackendException.Reason.UNABLE_TO_START_VPN -> CODE_UNABLE_START_VPN
            BackendException.Reason.TUN_CREATION_ERROR -> CODE_TUN_FAILED
            BackendException.Reason.DNS_RESOLUTION_FAILURE -> CODE_DNS_FAILED
            BackendException.Reason.GO_ACTIVATION_ERROR_CODE -> CODE_GO_ACTIVATION
            else -> CODE_OTHER
        }
        else -> CODE_OTHER
    }

    override fun onBind(intent: Intent?): IBinder = stub

    companion object {
        const val CODE_OK = 0
        const val CODE_NOT_AUTHORIZED = 1
        const val CODE_BAD_CONFIG = 2
        const val CODE_UNABLE_START_VPN = 3
        const val CODE_TUN_FAILED = 4
        const val CODE_DNS_FAILED = 5
        const val CODE_GO_ACTIVATION = 6
        const val CODE_OTHER = -1

        const val KEY_STATE = "state"
        const val KEY_RX = "rx"
        const val KEY_TX = "tx"
        const val KEY_HANDSHAKE = "handshake"
        const val KEY_ERROR = "error"
    }
}
