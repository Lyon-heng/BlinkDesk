// SPDX-License-Identifier: GPL-3.0-or-later
package com.agilecapsule.remotepc.host

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.util.Log
import android.view.WindowManager
import app.nectarlink.core.AppManageResult
import app.nectarlink.core.CallCommand
import app.nectarlink.core.CallLogEntry
import app.nectarlink.core.CallSim
import app.nectarlink.core.Contact
import app.nectarlink.core.DeviceInput
import app.nectarlink.core.FileToSend
import app.nectarlink.core.LinuxUnlockAttempt
import app.nectarlink.core.MediaAction
import app.nectarlink.core.MirrorInputEvent
import app.nectarlink.core.MirrorOptions
import app.nectarlink.core.PhoneApp
import app.nectarlink.core.PhoneToggleValue
import app.nectarlink.core.PhoneWallpaper
import app.nectarlink.core.Platform
import app.nectarlink.core.PointerPosition
import app.nectarlink.core.PointerScreen
import app.nectarlink.core.PhotoAlbum
import app.nectarlink.core.PhotoItem
import app.nectarlink.core.PhotoThumb
import app.nectarlink.core.ReportDevice
import app.nectarlink.core.SmsAttachment
import app.nectarlink.core.SmsMessage
import app.nectarlink.core.SmsPartData
import app.nectarlink.core.SmsThread
import app.nectarlink.core.StorageEntry
import app.nectarlink.core.StorageReadFile
import app.nectarlink.core.StorageWriteDone
import app.nectarlink.core.TaskNotify
import app.nectarlink.core.TouchPhase
import app.nectarlink.core.WatchFileOffer
import app.nectarlink.core.WebcamOptions

/**
 * NectarLink core 向手机提出的请求（`Platform`）。
 *
 * 我们只实现「被控」需要的最小集合：投屏请求 / 停止 / 关键帧 / 输入注入，
 * 以及剪贴板写入。通知、通话、短信、相册、文件、摄像头等能力本产品不提供，
 * 一律返回安全的空值，电脑端拿不到对应能力也就不会调用。
 */
internal class NectarPlatform(private val context: Context) : Platform {

    private val clipboard = context.getSystemService(ClipboardManager::class.java)

    private val injector: InputInjector by lazy {
        val (w, h) = screenSize()
        InputInjector(context, w, h)
    }

    fun release() = Unit

    // ---- 投屏 ----

    override fun mirrorRequested(pcId: String, options: MirrorOptions): Boolean {
        Log.i(
            TAG,
            "收到投屏请求 pc=$pcId ${options.maxSize}x${options.fps}fps ${options.bitrate}bps audio=${options.audio}",
        )
        // 应用窗口 / 副用户 / 纯声音暂不支持。
        if (options.app != null || options.session != 0u || options.soundOnly) {
            Log.i(TAG, "拒绝不支持的投屏请求: app=${options.app} session=${options.session}")
            return false
        }
        NectarMirrorConsentActivity.request(
            context = context,
            pcId = pcId,
            maxSize = options.maxSize.coerceIn(320u, 4096u).toInt(),
            fps = options.fps.coerceIn(1u, 120u).toInt(),
            bitrate = options.bitrate.coerceIn(500_000u, 50_000_000u).toInt(),
            audio = options.audio,
            stayAwake = options.stayAwake,
        )
        return true
    }

    override fun mirrorStopRequested(pcId: String, session: UInt) {
        if (session != 0u) return
        NectarMirrorService.stop(context)
    }

    override fun mirrorKeyframeRequested(pcId: String, session: UInt) {
        if (session != 0u) return
        NectarMirrorService.requestKeyframe()
    }

    override fun mirrorPowerRequested(pcId: String, stayAwake: Boolean, screenOff: Boolean) {
        NectarMirrorService.setStayAwake(context, stayAwake)
    }

    override fun mirrorSoundRequested(pcId: String, on: Boolean) = Unit

    override fun mirrorVolumeChanged(pcId: String, level: UByte) = Unit

    override fun mirrorResizeRequested(pcId: String, session: UInt, width: UInt, height: UInt, zoom: UInt) = Unit

    override fun mirrorRotateRequested(pcId: String, landscape: Boolean) = Unit

    override fun mirrorOpenNotification(pcId: String, session: UInt, key: String) = Unit

    override fun mirrorInput(pcId: String, session: UInt, input: MirrorInputEvent) {
        if (session != 0u) return
        when (input) {
            is MirrorInputEvent.Touch -> {
                val action = when (input.action) {
                    TouchPhase.DOWN -> ACTION_DOWN
                    TouchPhase.MOVE -> ACTION_MOVE
                    TouchPhase.UP -> ACTION_UP
                }
                if (input.action != TouchPhase.MOVE) {
                    Log.i(TAG, "输入 触摸${input.action} (${"%.2f".format(input.x)}, ${"%.2f".format(input.y)})")
                }
                injector.onPointerFrame(action, 0, input.x, input.y, 0)
            }

            is MirrorInputEvent.Scroll -> {
                val x = input.x
                val y = input.y
                if (input.dy != 0f) injector.onPointerFrame(ACTION_WHEEL, 0, x, y, input.dy.toInt())
                if (input.dx != 0f) injector.onPointerFrame(ACTION_HWHEEL, 0, x, y, input.dx.toInt())
            }

            is MirrorInputEvent.Key -> {
                Log.i(TAG, "输入 按键 ${input.key}")
                onKey(input.key)
            }

            is MirrorInputEvent.Text -> {
                Log.i(TAG, "输入 文本 ${input.text.length} 字")
                injector.insertText(input.text)
            }

            is MirrorInputEvent.Gamepad -> Unit
        }
    }

    private fun onKey(key: String) {
        when (key) {
            "back" -> injector.onKeyFrame(true, 0, VK_ESCAPE)
            "home" -> HostAccessibilityService.instance
                ?.performGlobalActionSafe(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_HOME)

            "recents" -> HostAccessibilityService.instance
                ?.performGlobalActionSafe(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_RECENTS)

            "notifications" -> HostAccessibilityService.instance
                ?.performGlobalActionSafe(android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_NOTIFICATIONS)

            "enter" -> injector.onKeyFrame(true, 0, VK_ENTER)
            "backspace" -> injector.onKeyFrame(true, 0, VK_BACKSPACE)
            "delete" -> injector.onKeyFrame(true, 0, VK_DELETE)
            "left" -> injector.onKeyFrame(true, 0, VK_LEFT)
            "right" -> injector.onKeyFrame(true, 0, VK_RIGHT)
            "up" -> injector.onKeyFrame(true, 0, VK_UP)
            "down" -> injector.onKeyFrame(true, 0, VK_DOWN)
            "tab" -> injector.onKeyFrame(true, 0, VK_TAB)
        }
    }

    // ---- 剪贴板 ----

    override fun setClipboard(text: String): Boolean = writeClip(ClipData.newPlainText("NectarLink", text))

    override fun setClipboardRich(text: String, html: String?, rtf: String?): Boolean =
        writeClip(ClipData.newPlainText("NectarLink", text))

    override fun setClipboardPrivate(text: String): Boolean = writeClip(ClipData.newPlainText("NectarLink", text))

    override fun clearClipboardPrivate(text: String) = Unit

    override fun setClipboardImage(mime: String, bytes: ByteArray): Boolean = false

    private fun writeClip(data: ClipData): Boolean = runCatching {
        clipboard?.setPrimaryClip(data)
        true
    }.getOrDefault(false)

    // ---- 不使用的能力：一律给安全空值 ----

    override fun startRinging() = Unit

    override fun stopRinging() = Unit

    override fun dismissNotification(key: String) = Unit

    override fun runNotificationAction(key: String, action: String, reply: String?) = Unit

    override fun mediaCommand(player: String, action: MediaAction, position: ULong?) = Unit

    override fun adbMayBeConnected(): Boolean = false

    override fun openLink(fromId: String, url: String): Boolean = false

    override fun watchOffered(fromId: String, player: String, title: String?, file: WatchFileOffer?): Boolean = false

    override fun taskNotify(fromId: String, task: TaskNotify): Boolean = false

    override fun openPhoto(id: String, shows: List<String>): FileToSend? = null

    override fun photoAlbums(): List<PhotoAlbum> = emptyList()

    override fun photoList(album: String?, before: Long?, beforeId: String, limit: UInt): List<PhotoItem> = emptyList()

    override fun photoThumbs(ids: List<String>): List<PhotoThumb> = emptyList()

    override fun photoDelete(ids: List<String>): UInt = 0u

    override fun callCommand(id: String, command: CallCommand): Boolean = false

    override fun callLog(before: Long?, limit: UInt): List<CallLogEntry> = emptyList()

    override fun callDial(number: String): Boolean = false

    override fun callSims(): List<CallSim> = emptyList()

    override fun callDialOn(number: String, sim: String): Boolean = false

    override fun contacts(query: String?, offset: UInt, limit: UInt): List<Contact> = emptyList()

    override fun diagFacts(): ReportDevice? = null

    override fun appUninstallRequested(pcId: String, pkg: String): Boolean = false

    override fun appManageRequested(pcId: String, pkg: String, action: String): AppManageResult =
        AppManageResult.UNSUPPORTED

    override fun pointerEnter(pcId: String, edge: String, y: Float): PointerScreen? = null

    override fun pointerMove(pcId: String, dx: Int, dy: Int, buttons: UByte, wheel: Byte) = Unit

    override fun pointerWhere(pcId: String): PointerPosition? = null

    override fun pointerLeave(pcId: String) = Unit

    override fun webcamRequested(pcId: String, options: WebcamOptions): Boolean = false

    override fun webcamStopRequested(pcId: String) = Unit

    override fun micRequested(pcId: String): Boolean = false

    override fun micStopRequested(pcId: String) = Unit

    override fun proximityAllowOnce(pcId: String, pcName: String, what: String): Boolean = false

    override fun callAudioRequested(pcId: String, callId: String): Boolean = false

    override fun callAudioStopRequested(pcId: String) = Unit

    override fun webcamKeyframeRequested(pcId: String) = Unit

    override fun cameraCaptureRequested(pcId: String, requestId: String, mode: String): Boolean = false

    override fun cameraCaptureCancelled(pcId: String, requestId: String) = Unit

    override fun phoneApps(withOff: Boolean): List<PhoneApp> = emptyList()

    override fun smsThreads(limit: UInt): List<SmsThread> = emptyList()

    override fun smsMessages(thread: String, before: Long?, limit: UInt): List<SmsMessage> = emptyList()

    override fun smsSend(to: List<String>, body: String): Boolean = false

    override fun sendSmsWithAttachments(to: List<String>, body: String, attachments: List<SmsAttachment>): Boolean =
        false

    override fun smsSims(): List<CallSim> = emptyList()

    override fun smsSendOn(to: List<String>, body: String, attachments: List<SmsAttachment>, sim: String): Boolean =
        false

    override fun smsSendGroup(
        to: List<String>,
        body: String,
        attachments: List<SmsAttachment>,
        sim: String?
    ): Boolean = false

    override fun smsMarkRead(thread: String): Boolean = false

    override fun smsMarkUnread(thread: String, message: String?): Boolean = false

    override fun smsDelete(thread: String, messages: List<String>, before: Long?): Boolean = false

    override fun smsPart(id: String): SmsPartData? = null

    override fun setPhoneToggle(id: String, value: PhoneToggleValue): Boolean = false

    override fun phoneWallpaper(): PhoneWallpaper = PhoneWallpaper(null, "none")

    override fun unlockWrap(
        pc: String,
        pcName: String,
        userName: String,
        user: String,
        key: ByteArray
    ): ByteArray = throw UnsupportedOperationException("unlock not supported")

    override fun unlockUnwrap(
        pc: String,
        pcName: String,
        userName: String,
        user: String,
        wrapped: ByteArray
    ): ByteArray = throw UnsupportedOperationException("unlock not supported")

    override fun unlockForget(pc: String, user: String?) = Unit

    override fun linuxUnlockEnroll(
        pc: String,
        pcName: String,
        userName: String,
        uid: UInt,
        timeoutMs: ULong,
        attempt: LinuxUnlockAttempt
    ): ByteArray = throw UnsupportedOperationException("linux unlock not supported")

    override fun linuxUnlockSign(
        pc: String,
        uid: UInt,
        transcript: ByteArray,
        attempt: LinuxUnlockAttempt
    ): ByteArray = throw UnsupportedOperationException("linux unlock not supported")

    override fun linuxUnlockForget(pc: String, uid: UInt?) = Unit

    override fun storageList(path: String): List<StorageEntry> = emptyList()

    override fun storageOpenRead(path: String): StorageReadFile =
        throw UnsupportedOperationException("storage not supported")

    override fun storageWrite(path: String, stagedPath: String, modified: Long?): StorageWriteDone =
        throw UnsupportedOperationException("storage not supported")

    override fun storageMkdir(path: String) = Unit

    override fun storageRename(from: String, to: String, replace: Boolean) = Unit

    override fun storageDelete(path: String, confirmed: Boolean) = Unit

    override fun deviceInput(peer: String, input: DeviceInput): Boolean = false

    // ------------------------------------------------------------------

    private fun screenSize(): Pair<Int, Int> {
        val wm = context.getSystemService(WindowManager::class.java)
        val bounds = wm?.maximumWindowMetrics?.bounds
        val w = bounds?.width() ?: 1080
        val h = bounds?.height() ?: 2400
        return w to h
    }

    private companion object {
        const val TAG = "NectarPlatform"

        const val ACTION_MOVE = 0
        const val ACTION_DOWN = 1
        const val ACTION_UP = 2
        const val ACTION_WHEEL = 3
        const val ACTION_HWHEEL = 4

        const val VK_ESCAPE = 0x1B
        const val VK_TAB = 0x09
        const val VK_ENTER = 0x0D
        const val VK_BACKSPACE = 0x08
        const val VK_DELETE = 0x2E
        const val VK_LEFT = 0x25
        const val VK_UP = 0x26
        const val VK_RIGHT = 0x27
        const val VK_DOWN = 0x28
    }
}
