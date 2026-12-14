// SPDX-License-Identifier: GPL-3.0-or-later
package com.agilecapsule.remotepc.host

import android.content.Context
import android.os.Build
import android.provider.Settings
import android.util.Log
import app.nectarlink.core.DeviceInfo
import app.nectarlink.core.DeviceKind
import app.nectarlink.core.Event
import app.nectarlink.core.EventListener
import app.nectarlink.core.Link
import app.nectarlink.core.NectarlinkException
import app.nectarlink.core.NectarlinkNode
import app.nectarlink.core.NodeOptions
import app.nectarlink.core.PairedDevice
import app.nectarlink.core.PairingFailure
import app.nectarlink.core.PowerLevel
import app.nectarlink.core.installIdFrom
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

/** NectarLink 引擎阶段。 */
enum class NectarPhase { STOPPED, STARTING, RUNNING, ERROR }

/** 已配对电脑在界面上的样子。 */
data class NectarDevice(val id: String, val name: String, val online: Boolean)

data class NectarStatus(
    val phase: NectarPhase = NectarPhase.STOPPED,
    val detail: String = "",
    val devices: List<NectarDevice> = emptyList(),
    /** 电脑侧配对时双方比对的 6 位码。 */
    val pairingCode: String = "",
    val pairingPeer: String = "",
    /** 本机生成的配对链接（二维码内容），交给电脑端读取。 */
    val pairingLink: String = "",
)

/**
 * NectarLink core 在手机端的会话入口（被控侧）。
 *
 * 与现有 WebRTC 被控链路并行运行：这里只负责启动 core 节点、处理配对与
 * 事件；投屏由 [NectarMirrorService] 在电脑请求时按需建立。
 */
object NectarRuntime : EventListener {

    private const val TAG = "NectarRuntime"
    private const val PREFS = "nectar_pairing"
    private const val KEY_LINK = "pairing_link"

    private val _status = MutableStateFlow(NectarStatus())
    val status: StateFlow<NectarStatus> = _status.asStateFlow()

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    @Volatile
    private var appContext: Context? = null

    @Volatile
    var node: NectarlinkNode? = null
        private set

    private var platform: NectarPlatform? = null
    private var starting = false
    private var lastLink = ""

    /** 启动 core 节点（幂等）。[context] 只保存 applicationContext。 */
    fun start(context: Context) {
        val app = context.applicationContext
        appContext = app
        synchronized(this) {
            if (node != null || starting) return
            starting = true
        }
        _status.update { it.copy(phase = NectarPhase.STARTING, detail = "正在启动 NectarLink 引擎…") }
        scope.launch {
            try {
                val platform = NectarPlatform(app)
                this@NectarRuntime.platform = platform
                val started = NectarlinkNode.start(options(app), platform, NectarKeyProtector(), this@NectarRuntime)
                node = started
                // 声明本机能力：不声明 mirror.capture，电脑请求投屏会被 core 判为「对方不支持」。
                runCatching { started.updatePower(powerLevel(app), capabilities(app)) }
                val devices = runCatching { started.pairedDevices() }.getOrDefault(emptyList()).map { it.toUi() }
                // 配对链接只在配对界面打开后才重新生成；上次的链接仍可继续展示。
                _status.update {
                    it.copy(
                        phase = NectarPhase.RUNNING,
                        detail = "引擎已就绪",
                        devices = devices,
                        pairingLink = lastLink,
                    )
                }
                report("节点已启动，已配对 ${devices.size} 台电脑")
            } catch (e: LinkageError) {
                fail("本地库载入失败: ${e.message}")
            } catch (e: Throwable) {
                if (e is kotlinx.coroutines.CancellationException) throw e
                fail(e.message ?: e.javaClass.simpleName)
            } finally {
                synchronized(this@NectarRuntime) { starting = false }
            }
        }
    }

    fun stop() {
        val running = node
        if (running == null) {
            _status.update { NectarStatus() }
            return
        }
        node = null
        _status.update { it.copy(phase = NectarPhase.STOPPED, detail = "正在停止…") }
        scope.launch {
            runCatching { running.shutdown() }
            runCatching { running.close() }
            platform?.release()
            platform = null
            _status.update { NectarStatus(detail = "已停止", devices = it.devices) }
            report("节点已停止")
        }
    }

    /**
     * 重新声明电源等级与能力：用户打开无障碍（或关掉）后调用，
     * 让电脑端立刻获知能否注入输入（`mirror.input`）。
     */
    fun refreshCapabilities(context: Context) {
        val running = node ?: return
        val app = context.applicationContext
        val power = powerLevel(app)
        val caps = capabilities(app)
        scope.launch {
            runCatching { running.updatePower(power, caps) }
            report("已刷新能力: $power, ${caps.size} 项（含输入=${caps.contains("mirror.input")}）")
        }
    }

    /** 调试入口：等节点就绪后自动生成一次配对链接，并自动确认收到的配对码。 */
    fun debugStartAndPair() {
        scope.launch {
            var waited = 0
            while (node == null && waited < 20_000) {
                kotlinx.coroutines.delay(300)
                waited += 300
            }
            generatePairingLink()
            // 仅调试入口：手机侧也自动点「一致」，让无人值守联调能完成配对。
            var confirmWaited = 0
            while (confirmWaited < 120_000) {
                val code = _status.value.pairingCode
                if (code.isNotBlank()) {
                    report("调试模式自动确认配对码 $code")
                    confirmPairing(true)
                    return@launch
                }
                kotlinx.coroutines.delay(300)
                confirmWaited += 300
            }
        }
    }

    /** 生成（或刷新）配对链接；电脑端读取后发起配对，手机端收到 6 位码事件。 */
    suspend fun generatePairingLink(): String? = withContext(Dispatchers.IO) {
        val running = node ?: return@withContext null
        report("正在生成配对码…")
        val link = try {
            kotlinx.coroutines.withTimeout(15_000) { running.pairingStartQr() }
        } catch (e: NectarlinkException) {
            report("生成配对码失败: ${e.message}")
            _status.update { it.copy(detail = "生成配对码失败: ${e.message}") }
            return@withContext null
        } catch (e: kotlinx.coroutines.TimeoutCancellationException) {
            report("生成配对码超时")
            _status.update { it.copy(detail = "生成配对码超时") }
            return@withContext null
        }
        lastLink = link
        appContext?.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            ?.edit()?.putString(KEY_LINK, link)?.apply()
        _status.update { it.copy(pairingLink = link, detail = "等待电脑端读取配对码…") }
        report("配对链接已生成（${link.length} 字符）: $link")
        link
    }

    /** 用户核对完 6 位码后回答 core。 */
    fun confirmPairing(matches: Boolean) {
        val running = node ?: return
        scope.launch {
            runCatching { running.pairingConfirm(matches) }
            _status.update {
                if (matches) it.copy(detail = "配对已确认") else it.copy(detail = "已拒绝配对", pairingCode = "")
            }
        }
    }

    /** 关闭配对界面：停止接收新的配对请求。 */
    fun cancelPairing() {
        val running = node ?: return
        scope.launch {
            runCatching { running.pairingCancel() }
            lastLink = ""
            _status.update { it.copy(pairingCode = "", pairingPeer = "", pairingLink = "") }
        }
    }

    /** 电脑主动结束/被拒绝时通知 core，避免电脑端一直等。 */
    fun endMirror(pcId: String, reason: String) {
        val running = node ?: return
        scope.launch { runCatching { running.mirrorEnd(pcId, 0u, reason) } }
    }

    /** 开关某个设备级能力（如 `mirroring`）。 */
    fun setToggle(pcId: String, name: String, enabled: Boolean) {
        val running = node ?: return
        runCatching { running.setDeviceToggle(pcId, name, enabled) }
    }

    fun capabilities(pcId: String): List<String> =
        runCatching { node?.capabilities(pcId)?.map { it.id } }.getOrNull() ?: emptyList()

    // ------------------------------------------------------------------
    // 事件
    // ------------------------------------------------------------------

    override fun onEvent(event: Event) {
        when (event) {
            is Event.PairingCode -> {
                _status.update {
                    it.copy(
                        pairingPeer = event.peer,
                        pairingCode = event.code,
                        detail = "请核对电脑上显示的 6 位码",
                    )
                }
                report("配对码 ${event.code}（电脑 ${event.peer}）")
            }

            is Event.Paired -> {
                val device = event.device.toUi()
                _status.update {
                    it.copy(
                        devices = (it.devices.filterNot { d -> d.id == device.id } + device),
                        pairingCode = "",
                        pairingPeer = "",
                        pairingLink = "",
                        detail = "已与 ${device.name} 配对",
                    )
                }
                lastLink = ""
                report("配对成功: ${device.name}")
            }

            is Event.DeviceAdded -> {
                val device = event.device.toUi()
                _status.update { it.copy(devices = it.devices.filterNot { d -> d.id == device.id } + device) }
            }

            is Event.DeviceRemoved -> {
                _status.update { it.copy(devices = it.devices.filterNot { d -> d.id == event.id }) }
            }

            is Event.LinkChanged -> {
                _status.update { st ->
                    st.copy(
                        devices = st.devices.map { d ->
                            if (d.id == event.id) d.copy(online = event.link is Link.Online) else d
                        }
                    )
                }
            }

            is Event.PairingFailed -> {
                _status.update {
                    it.copy(
                        pairingCode = "",
                        pairingPeer = "",
                        detail = "配对失败: ${describe(event.failure)}",
                    )
                }
            }

            else -> Unit
        }
    }

    // ------------------------------------------------------------------
    // 内部
    // ------------------------------------------------------------------

    private fun options(context: Context): NodeOptions {
        val androidId = runCatching {
            Settings.Secure.getString(context.contentResolver, Settings.Secure.ANDROID_ID)
        }.getOrNull().orEmpty()
        return NodeOptions(
            dataDir = context.noBackupFilesDir.resolve("nectar").apply { mkdirs() }.absolutePath,
            device = DeviceInfo(
                name = Build.MODEL?.takeIf { it.isNotBlank() } ?: "Android",
                kind = DeviceKind.PHONE,
                os = "android",
                osVersion = Build.VERSION.RELEASE.orEmpty(),
                model = Build.MODEL,
                accent = null,
                screen = null,
                installId = runCatching { installIdFrom(androidId) }.getOrNull(),
            ),
            appVersion = appVersion(context),
            power = powerLevel(context),
            awayMode = false,
            usbOnly = false,
            downloadsDir = context.cacheDir.resolve("nectar-received").apply { mkdirs() }.absolutePath,
            // 不启用 USB 回环端口：我们不走有线调试通道。
            usbPort = null,
        )
    }

    private fun powerLevel(context: Context): PowerLevel =
        if (HostAccessibilityService.isEnabled(context)) PowerLevel.ASSIST else PowerLevel.BASIC

    /** 本机对外声明的能力：投屏采集、剪贴板；无障碍开启时再加输入注入。 */
    private fun capabilities(context: Context): List<String> = buildList {
        add("clip.write")
        add("clip.share")
        add("mirror.capture")
        add("mirror.view")
        if (HostAccessibilityService.isEnabled(context)) add("mirror.input")
    }

    private fun appVersion(context: Context): String = runCatching {
        context.packageManager.getPackageInfo(context.packageName, 0).versionName
    }.getOrNull().orEmpty().ifBlank { "0" }

    private fun PairedDevice.toUi() = NectarDevice(
        id = id,
        name = info.name.ifBlank { id },
        online = link is Link.Online,
    )

    private fun describe(failure: PairingFailure): String = when (failure) {
        PairingFailure.Rejected -> "对方拒绝"
        PairingFailure.Declined -> "已取消"
        PairingFailure.Expired -> "配对码已过期"
        PairingFailure.Unreachable -> "连不上电脑"
        PairingFailure.NotPairing -> "电脑不在配对状态"
        is PairingFailure.Other -> failure.message
        else -> failure.toString()
    }

    private fun fail(detail: String) {
        _status.update { it.copy(phase = NectarPhase.ERROR, detail = detail) }
        report("启动失败: $detail")
    }

    private fun report(message: String) {
        Log.i(TAG, message)
        System.err.println("$TAG: $message")
    }
}
