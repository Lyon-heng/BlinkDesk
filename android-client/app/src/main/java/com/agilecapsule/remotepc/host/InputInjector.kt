package com.agilecapsule.remotepc.host

import android.accessibilityservice.AccessibilityService
import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Path
import android.media.AudioManager
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.View
import android.view.accessibility.AccessibilityNodeInfo
import kotlin.math.hypot

/**
 * 把 PC 端下发的指针 / 按键帧翻译成安卓无障碍操作。
 *
 * 所有回调都 post 到主线程执行：AccessibilityService 的 dispatchGesture / rootInActiveWindow
 * 都必须在主线程调用。
 */
class InputInjector(
    context: Context,
    private var screenWidth: Int,
    private var screenHeight: Int
) {
    private val tag = "HostInput"
    private val mainHandler = Handler(Looper.getMainLooper())
    private val clipboard = context.applicationContext
        .getSystemService(ClipboardManager::class.java)
    private val audioManager = context.applicationContext
        .getSystemService(AudioManager::class.java)

    // ---- 点击/拖拽/滚轮状态（只在主线程读写） ----
    // Android 8.0+ (API 26+) 使用 StrokeDescription(willContinue = true) + continueStroke
    // 实时连续注入手指按下/滑动/抬起，滑动期间按 16ms 节拍紧跟手指位置，原生支持长按拖拽与惯性甩动；
    // 旧版系统回退到抬起后整条路径回放。
    private var liveFingerDown = false
    private var liveCurX = 0f
    private var liveCurY = 0f
    private var liveTargetX = 0f
    private var liveTargetY = 0f
    private var liveActiveStroke: android.accessibilityservice.GestureDescription.StrokeDescription? = null
    private var liveSegmentInFlight = false
    private var livePendingRelease = false
    private var liveGen = 0
    private val liveWatchdogRunnable = Runnable { forceReleaseStaleLiveTouch() }

    private val stroke = mutableListOf<Pair<Float, Float>>()
    private var downAt = 0L
    private var longPressFired = false

    private val longPressRunnable = Runnable { fireLongPress() }

    /** 手势是否还在播放：滚轮要等它结束再发下一条。 */
    private var gestureInFlight = false
    private val clearGestureInFlight = Runnable { onGestureFinished() }

    // 滚轮：位置 + 累计位移（像素），24ms 内的多档滚轮合并成一次滑动。
    private var scrollX = 0f
    private var scrollY = 0f
    private var scrollAccX = 0f
    private var scrollAccY = 0f
    private val flushScrollRunnable = Runnable { flushScroll() }

    /** 记住 PC 端最近一次同步来的剪贴板文本：Android 10+ 后台读剪贴板受限时用它兜底粘贴。 */
    @Volatile
    private var remoteClipboardText: String = ""

    /** 「手机静音、仅电脑出声」模式状态及静音前原媒体音量（断开或关闭时自动恢复）。 */
    private var phoneMutedForPc = false
    private var savedMediaVolume = -1

    /** 手机静音状态变化回调：(phoneMuted, beforeVol, afterVol, streamMuted, err)。 */
    @Volatile
    var onPhoneMuteChanged: ((Boolean, Int, Int, Boolean, String) -> Unit)? = null

    fun isPhoneMutedForPc(): Boolean = phoneMutedForPc

    /** 会话断开或服务销毁时自动恢复手机原媒体音量，避免断开后手机一直静音。 */
    fun restorePhoneVolumeIfMuted() {
        mainHandler.post {
            if (!phoneMutedForPc) return@post
            setPhoneMuteForPcLocked(false)
        }
    }

    private fun setPhoneMuteForPcLocked(mute: Boolean) {
        val am = audioManager ?: run {
            onPhoneMuteChanged?.invoke(false, -1, -1, false, "AudioManager不可用")
            return
        }
        val beforeVol = runCatching { am.getStreamVolume(AudioManager.STREAM_MUSIC) }.getOrDefault(-1)
        var errMsg = ""
        if (mute) {
            if (savedMediaVolume < 0 && beforeVol > 0) {
                savedMediaVolume = beforeVol
            }
            // 策略 1：直接将媒体音量置 0（带 FLAG_SHOW_UI 方便小米 HyperOS / Android 14+ 放行并给用户直观反馈）
            runCatching {
                am.setStreamVolume(AudioManager.STREAM_MUSIC, 0, AudioManager.FLAG_SHOW_UI)
            }.onFailure { errMsg = it.message ?: it.javaClass.simpleName }

            // 策略 2：若仍未归零，再追加 ADJUST_MUTE
            var afterVol = runCatching { am.getStreamVolume(AudioManager.STREAM_MUSIC) }.getOrDefault(-1)
            var isMuted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                runCatching { am.isStreamMute(AudioManager.STREAM_MUSIC) }.getOrDefault(false)
            } else false
            if (afterVol > 0 && !isMuted && Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                runCatching {
                    am.adjustStreamVolume(
                        AudioManager.STREAM_MUSIC,
                        AudioManager.ADJUST_MUTE,
                        AudioManager.FLAG_SHOW_UI
                    )
                }.onFailure { if (errMsg.isEmpty()) errMsg = it.message ?: it.javaClass.simpleName }
                afterVol = runCatching { am.getStreamVolume(AudioManager.STREAM_MUSIC) }.getOrDefault(-1)
                isMuted = runCatching { am.isStreamMute(AudioManager.STREAM_MUSIC) }.getOrDefault(false)
            }

            // 策略 3：若系统拦截一次性置零，循环逐级 ADJUST_LOWER 降到 0
            if (afterVol > 0 && !isMuted) {
                runCatching {
                    val steps = afterVol.coerceAtMost(32)
                    repeat(steps) {
                        am.adjustStreamVolume(AudioManager.STREAM_MUSIC, AudioManager.ADJUST_LOWER, 0)
                    }
                }.onFailure { if (errMsg.isEmpty()) errMsg = it.message ?: it.javaClass.simpleName }
                afterVol = runCatching { am.getStreamVolume(AudioManager.STREAM_MUSIC) }.getOrDefault(-1)
                isMuted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    runCatching { am.isStreamMute(AudioManager.STREAM_MUSIC) }.getOrDefault(false)
                } else false
            }

            val actuallySilent = (afterVol == 0 || isMuted)
            phoneMutedForPc = actuallySilent
            Log.i(
                tag,
                "开启手机静音结果: before=$beforeVol after=$afterVol streamMuted=$isMuted saved=$savedMediaVolume err=$errMsg"
            )
            onPhoneMuteChanged?.invoke(phoneMutedForPc, beforeVol, afterVol, isMuted, errMsg)
        } else {
            runCatching {
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    am.adjustStreamVolume(AudioManager.STREAM_MUSIC, AudioManager.ADJUST_UNMUTE, 0)
                }
                val maxVol = am.getStreamMaxVolume(AudioManager.STREAM_MUSIC).coerceAtLeast(1)
                val target = if (savedMediaVolume > 0) {
                    savedMediaVolume.coerceIn(1, maxVol)
                } else {
                    (maxVol / 3).coerceAtLeast(1)
                }
                am.setStreamVolume(AudioManager.STREAM_MUSIC, target, AudioManager.FLAG_SHOW_UI)
            }.onFailure { errMsg = it.message ?: it.javaClass.simpleName }

            val afterVol = runCatching { am.getStreamVolume(AudioManager.STREAM_MUSIC) }.getOrDefault(-1)
            val isMuted = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                runCatching { am.isStreamMute(AudioManager.STREAM_MUSIC) }.getOrDefault(false)
            } else false
            savedMediaVolume = -1
            phoneMutedForPc = false
            Log.i(tag, "关闭手机静音结果: before=$beforeVol after=$afterVol streamMuted=$isMuted err=$errMsg")
            onPhoneMuteChanged?.invoke(false, beforeVol, afterVol, isMuted, errMsg)
        }
    }

    fun updateScreenSize(width: Int, height: Int) {
        mainHandler.post {
            if (width > 0 && height > 0) {
                screenWidth = width
                screenHeight = height
            }
        }
    }

    /** 会话断开或异常中断时强制抬起可能残留的按住态，避免远端手指卡死在屏幕上。 */
    fun cancelActiveTouch() {
        mainHandler.post {
            mainHandler.removeCallbacks(liveWatchdogRunnable)
            mainHandler.removeCallbacks(longPressRunnable)
            stroke.clear()
            longPressFired = false
            val service = HostAccessibilityService.instance
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && liveActiveStroke != null && service != null) {
                liveFingerDown = false
                if (!liveSegmentInFlight) {
                    dispatchLiveClose(service, liveGen)
                } else {
                    livePendingRelease = true
                }
            } else {
                resetLiveTouchState()
            }
        }
    }

    /**
     * 指针帧。action: 0 Move / 1 Down / 2 Up / 3 Wheel / 4 HWheel；
     * button: 0 None / 1 Left / 2 Right / 3 Middle。
     */
    fun onPointerFrame(action: Int, button: Int, normX: Float, normY: Float, wheelDelta: Int) {
        mainHandler.post {
            val service = HostAccessibilityService.instance ?: return@post
            val x = (normX.coerceIn(0f, 1f) * screenWidth).toFloat()
            val y = (normY.coerceIn(0f, 1f) * screenHeight).toFloat()
            when (action) {
                ACTION_MOVE -> onMove(service, x, y)
                ACTION_DOWN -> when (button) {
                    BUTTON_RIGHT -> service.performGlobalActionSafe(
                        android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK
                    )

                    BUTTON_MIDDLE -> service.performGlobalActionSafe(
                        android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_HOME
                    )

                    else -> onDown(service, x, y)
                }

                ACTION_UP -> when (button) {
                    BUTTON_RIGHT, BUTTON_MIDDLE -> Unit
                    else -> onUp(service, x, y)
                }

                ACTION_WHEEL -> onWheel(x, y, wheelDelta, horizontal = false)
                ACTION_HWHEEL -> onWheel(x, y, wheelDelta, horizontal = true)
            }
        }
    }

    /**
     * 按键帧。只处理按下事件，避免 down/up 各注入一次。
     * modifiers: bit0 CTRL / bit1 SHIFT / bit2 ALT / bit3 WIN。
     */
    fun onKeyFrame(isDown: Boolean, modifiers: Int, vkCode: Int) {
        if (!isDown) return
        mainHandler.post {
            val service = HostAccessibilityService.instance ?: return@post
            val ctrl = (modifiers and MOD_CTRL) != 0
            val shift = (modifiers and MOD_SHIFT) != 0
            val alt = (modifiers and MOD_ALT) != 0
            val win = (modifiers and MOD_WIN) != 0

            // Ctrl 组合键：只实现复制/粘贴，其它组合键不要退化成普通字符输入。
            if (ctrl || alt || win) {
                if (ctrl && vkCode == VK_V) pasteToFocused(service)
                if (ctrl && vkCode == VK_C) copyFromFocused(service)
                return@post
            }

            when (vkCode) {
                VK_ESCAPE -> service.performGlobalActionSafe(
                    android.accessibilityservice.AccessibilityService.GLOBAL_ACTION_BACK
                )

                VK_ENTER -> insertTextInternal(service, "\n")
                VK_BACKSPACE -> backspaceFocused(service)
                VK_TAB -> moveFocus(service, forward = !shift)
                VK_LEFT, VK_RIGHT, VK_UP, VK_DOWN -> moveFocusByArrow(service, vkCode)
                else -> {
                    val text = vkToText(vkCode, shift)
                    if (text != null) insertTextInternal(service, text)
                }
            }
        }
    }

    /** 执行手机专属底栏/侧栏动作（返回、主页、多任务、通知栏、音量加减、锁屏等）。 */
    fun performAction(action: String) {
        mainHandler.post {
            when (action) {
                "vol_up" -> {
                    runCatching {
                        audioManager?.adjustStreamVolume(
                            AudioManager.STREAM_MUSIC,
                            AudioManager.ADJUST_RAISE,
                            AudioManager.FLAG_SHOW_UI
                        )
                    }
                    return@post
                }

                "vol_down" -> {
                    runCatching {
                        audioManager?.adjustStreamVolume(
                            AudioManager.STREAM_MUSIC,
                            AudioManager.ADJUST_LOWER,
                            AudioManager.FLAG_SHOW_UI
                        )
                    }
                    return@post
                }

                "phone_mute_on" -> {
                    setPhoneMuteForPcLocked(true)
                    return@post
                }

                "phone_mute_off" -> {
                    setPhoneMuteForPcLocked(false)
                    return@post
                }

                "toggle_phone_mute" -> {
                    setPhoneMuteForPcLocked(!phoneMutedForPc)
                    return@post
                }
            }
            val service = HostAccessibilityService.instance ?: return@post
            when (action) {
                "back" -> service.performGlobalActionSafe(AccessibilityService.GLOBAL_ACTION_BACK)
                "home" -> service.performGlobalActionSafe(AccessibilityService.GLOBAL_ACTION_HOME)
                "recents" -> service.performGlobalActionSafe(AccessibilityService.GLOBAL_ACTION_RECENTS)
                "notifications" -> service.performGlobalActionSafe(AccessibilityService.GLOBAL_ACTION_NOTIFICATIONS)
                "quick_settings" -> service.performGlobalActionSafe(AccessibilityService.GLOBAL_ACTION_QUICK_SETTINGS)
                "screenshot" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                        service.performGlobalActionSafe(AccessibilityService.GLOBAL_ACTION_TAKE_SCREENSHOT)
                    }
                }
                "power" -> {
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
                        service.performGlobalActionSafe(AccessibilityService.GLOBAL_ACTION_LOCK_SCREEN)
                    } else {
                        service.performGlobalActionSafe(AccessibilityService.GLOBAL_ACTION_POWER_DIALOG)
                    }
                }
            }
        }
    }

    /** 直接插入一段文本（PC 端 text_input / 剪贴板粘贴兜底）。 */
    fun insertText(text: String) {
        mainHandler.post {
            val service = HostAccessibilityService.instance ?: return@post
            insertTextInternal(service, text)
        }
    }

    /** 把 PC 端剪贴板写入系统剪贴板，供 Ctrl+V 使用。 */
    fun applyRemoteClipboard(text: String) {
        remoteClipboardText = text
        mainHandler.post {
            runCatching {
                clipboard?.setPrimaryClip(ClipData.newPlainText("BlinkDesk", text))
            }.onFailure { Log.w(tag, "写入剪贴板失败: ${it.message}") }
        }
    }

    // ------------------------------------------------------------------
    // 手势引擎：
    // - Android 8.0+ (API 26+)：实时连续手势（willContinue + continueStroke），
    //   按下立刻注入 DOWN，滑动按 16ms 节拍紧跟最新指尖坐标，抬起自动保留惯性甩动速度；
    // - Android 7.x：回退抬起整段回放。
    // ------------------------------------------------------------------

    private fun onDown(service: HostAccessibilityService, x: Float, y: Float) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            onDownLive(service, x, y)
            return
        }
        mainHandler.removeCallbacks(longPressRunnable)
        stroke.clear()
        stroke.add(x to y)
        downAt = SystemClock.uptimeMillis()
        longPressFired = false
        mainHandler.postDelayed(longPressRunnable, LONG_PRESS_MS)
    }

    private fun onMove(service: HostAccessibilityService, x: Float, y: Float) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            onMoveLive(service, x, y)
            return
        }
        if (stroke.isEmpty()) return
        stroke.add(x to y)
        if (!longPressFired) {
            val start = stroke.first()
            if (hypot(x - start.first, y - start.second) >= TAP_SLOP_FRACTION * screenWidth) {
                mainHandler.removeCallbacks(longPressRunnable)
            }
        }
    }

    private fun onUp(service: HostAccessibilityService, x: Float, y: Float) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            onUpLive(service, x, y)
            return
        }
        mainHandler.removeCallbacks(longPressRunnable)
        if (stroke.isEmpty()) return
        stroke.add(x to y)
        val held = SystemClock.uptimeMillis() - downAt
        val points = stroke.map { (px, py) -> clampPoint(px, py) }
        stroke.clear()
        val wasLongPress = longPressFired
        longPressFired = false
        val start = points.first()
        if (maxTravel(points) < TAP_SLOP_FRACTION * screenWidth) {
            // 长按照片已经播过了，抬起不再补一次点按。
            if (wasLongPress) return
            val duration = if (held >= LONG_PRESS_MS) LONG_PRESS_DURATION_MS else TAP_MS
            dispatchStroke(service, Path().apply { moveTo(start.first, start.second) }, duration)
        } else {
            val filtered = filterDragPoints(points)
            val path = Path().apply {
                moveTo(filtered.first().first, filtered.first().second)
                filtered.drop(1).forEach { (px, py) -> lineTo(px, py) }
            }
            dispatchStroke(service, path, swipeDurationMs(held))
        }
    }

    private fun onDownLive(service: HostAccessibilityService, x: Float, y: Float) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val (cx, cy) = clampPoint(x, y)
        mainHandler.removeCallbacks(liveWatchdogRunnable)
        mainHandler.removeCallbacks(flushScrollRunnable)
        liveGen += 1
        val gen = liveGen
        liveFingerDown = true
        livePendingRelease = false
        liveCurX = cx
        liveCurY = cy
        liveTargetX = cx
        liveTargetY = cy
        liveActiveStroke = null
        liveSegmentInFlight = false
        mainHandler.postDelayed(liveWatchdogRunnable, LIVE_STALE_TIMEOUT_MS)

        val path = Path().apply { moveTo(cx, cy) }
        val initial = android.accessibilityservice.GestureDescription.StrokeDescription(
            path,
            0L,
            LIVE_DOWN_MS,
            true
        )
        dispatchLiveStroke(service, initial, gen, willContinue = true)
    }

    private fun onMoveLive(service: HostAccessibilityService, x: Float, y: Float) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        if (!liveFingerDown) return
        val (tx, ty) = clampPoint(x, y)
        liveTargetX = tx
        liveTargetY = ty
        mainHandler.removeCallbacks(liveWatchdogRunnable)
        mainHandler.postDelayed(liveWatchdogRunnable, LIVE_STALE_TIMEOUT_MS)

        if (!liveSegmentInFlight && liveActiveStroke != null) {
            if (hypot(liveTargetX - liveCurX, liveTargetY - liveCurY) >= LIVE_MOVE_MIN_PX) {
                pumpLiveContinuation(service, liveGen)
            }
        }
    }

    private fun onUpLive(service: HostAccessibilityService, x: Float, y: Float) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        if (!liveFingerDown) return
        val (ux, uy) = clampPoint(x, y)
        liveFingerDown = false
        liveTargetX = ux
        liveTargetY = uy
        mainHandler.removeCallbacks(liveWatchdogRunnable)

        if (liveSegmentInFlight) {
            livePendingRelease = true
        } else if (liveActiveStroke != null) {
            dispatchLiveClose(service, liveGen)
        } else {
            resetLiveTouchState()
        }
    }

    private fun pumpLiveContinuation(service: HostAccessibilityService, gen: Int) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        if (gen != liveGen || liveSegmentInFlight) return
        val prev = liveActiveStroke ?: return

        if (livePendingRelease || !liveFingerDown) {
            dispatchLiveClose(service, gen)
            return
        }

        val dist = hypot(liveTargetX - liveCurX, liveTargetY - liveCurY)
        if (dist < LIVE_MOVE_MIN_PX) {
            // 手指暂时停住：保留 willContinue 按住态（原生触发系统/App 长按），不空刷零位移段
            return
        }

        val path = Path().apply {
            moveTo(liveCurX, liveCurY)
            lineTo(liveTargetX, liveTargetY)
        }
        val nextStroke = prev.continueStroke(path, 0L, LIVE_STEP_MS, true)
        liveCurX = liveTargetX
        liveCurY = liveTargetY
        dispatchLiveStroke(service, nextStroke, gen, willContinue = true)
    }

    private fun dispatchLiveClose(service: HostAccessibilityService, gen: Int) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.O) return
        val prev = liveActiveStroke ?: run {
            resetLiveTouchState()
            return
        }
        liveActiveStroke = null
        livePendingRelease = false
        val dist = hypot(liveTargetX - liveCurX, liveTargetY - liveCurY)
        val path = Path().apply {
            moveTo(liveCurX, liveCurY)
            if (dist >= 0.5f) {
                lineTo(liveTargetX, liveTargetY)
            }
        }
        // 抬手瞬间若几乎无残留位移，用 1ms 极短闭合避免把 Android VelocityTracker 甩动惯性清零
        val closeDuration = if (dist < 1.5f) 1L else LIVE_CLOSE_MOVE_MS
        val finalStroke = prev.continueStroke(path, 0L, closeDuration, false)
        liveCurX = liveTargetX
        liveCurY = liveTargetY
        dispatchLiveStroke(service, finalStroke, gen, willContinue = false)
    }

    private fun dispatchLiveStroke(
        service: HostAccessibilityService,
        strokeDesc: android.accessibilityservice.GestureDescription.StrokeDescription,
        gen: Int,
        willContinue: Boolean
    ) {
        liveSegmentInFlight = true
        gestureInFlight = true
        if (willContinue) {
            liveActiveStroke = strokeDesc
        }
        val gesture = android.accessibilityservice.GestureDescription.Builder()
            .addStroke(strokeDesc)
            .build()
        val ok = service.dispatchGestureSafe(
            gesture,
            object : android.accessibilityservice.AccessibilityService.GestureResultCallback() {
                override fun onCompleted(gestureDescription: android.accessibilityservice.GestureDescription?) {
                    if (gen != liveGen) return
                    liveSegmentInFlight = false
                    if (!willContinue) {
                        gestureInFlight = false
                        if (scrollAccX != 0f || scrollAccY != 0f) {
                            flushScroll()
                        }
                    } else {
                        pumpLiveContinuation(service, gen)
                    }
                }

                override fun onCancelled(gestureDescription: android.accessibilityservice.GestureDescription?) {
                    if (gen != liveGen) return
                    resetLiveTouchState()
                    if (scrollAccX != 0f || scrollAccY != 0f) {
                        flushScroll()
                    }
                }
            }
        )
        if (!ok) {
            Log.w(tag, "实时触控段下发失败 (willContinue=$willContinue)")
            resetLiveTouchState()
        }
    }

    private fun forceReleaseStaleLiveTouch() {
        val service = HostAccessibilityService.instance
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && liveFingerDown && liveActiveStroke != null && service != null) {
            Log.w(tag, "触控保活超时，自动抬起防止卡死")
            liveFingerDown = false
            if (!liveSegmentInFlight) {
                dispatchLiveClose(service, liveGen)
            } else {
                livePendingRelease = true
            }
        } else {
            resetLiveTouchState()
        }
    }

    private fun resetLiveTouchState() {
        mainHandler.removeCallbacks(liveWatchdogRunnable)
        liveFingerDown = false
        liveActiveStroke = null
        liveSegmentInFlight = false
        livePendingRelease = false
        gestureInFlight = false
    }

    /** 按住超过 520ms 仍未移动：立刻播一个 550ms 的长按手势。 */
    private fun fireLongPress() {
        val service = HostAccessibilityService.instance ?: return
        if (stroke.isEmpty() || longPressFired) return
        if (maxTravel(stroke) >= TAP_SLOP_FRACTION * screenWidth) return
        longPressFired = true
        val start = stroke.first()
        dispatchStroke(service, Path().apply { moveTo(start.first, start.second) }, LONG_PRESS_DURATION_MS)
    }

    /**
     * 滚轮：Windows 的 wheelDelta 正数代表滚轮向上（内容上翻），对应手指向下滑。
     * 24ms 内的多档滚动合并成一次 12% 屏高的短滑，手势播放中则等它结束再发。
     */
    private fun onWheel(x: Float, y: Float, wheelDelta: Int, horizontal: Boolean) {
        if (wheelDelta == 0) return
        scrollX = x
        scrollY = y
        val notches = wheelDelta / 120f
        if (horizontal) scrollAccX += notches else scrollAccY += notches
        mainHandler.removeCallbacks(flushScrollRunnable)
        if (!gestureInFlight) mainHandler.postDelayed(flushScrollRunnable, SCROLL_GATHER_MS)
    }

    private fun flushScroll() {
        mainHandler.removeCallbacks(flushScrollRunnable)
        val service = HostAccessibilityService.instance ?: return
        if (gestureInFlight) return
        val w = screenWidth.toFloat()
        val h = screenHeight.toFloat()
        if (w < 2f || h < 2f) {
            scrollAccX = 0f
            scrollAccY = 0f
            return
        }
        val sx = scrollX.coerceIn(1f, w - 1f)
        val sy = scrollY.coerceIn(1f, h - 1f)
        val dx = (scrollAccX * SCROLL_STEP_FRACTION * w).coerceIn(-sx + 1f, (w - 1f) - sx)
        val dy = (scrollAccY * SCROLL_STEP_FRACTION * h).coerceIn(-sy + 1f, (h - 1f) - sy)
        scrollAccX = 0f
        scrollAccY = 0f
        if (kotlin.math.abs(dx) < 1f && kotlin.math.abs(dy) < 1f) return
        val path = Path().apply {
            moveTo(sx, sy)
            lineTo(sx + dx, sy + dy)
        }
        dispatchStroke(service, path, SCROLL_MS)
    }

    /** 下发一条手势；记录播放状态，滚轮以此串行化，避免两条手势互相取消。 */
    private fun dispatchStroke(service: HostAccessibilityService, path: Path, durationMs: Long) {
        val duration = durationMs.coerceAtLeast(1L)
        val gesture = android.accessibilityservice.GestureDescription.Builder()
            .addStroke(
                android.accessibilityservice.GestureDescription.StrokeDescription(path, 0, duration)
            )
            .build()
        gestureInFlight = true
        mainHandler.removeCallbacks(clearGestureInFlight)
        mainHandler.postDelayed(clearGestureInFlight, maxOf(GESTURE_TIMEOUT_MS, duration + 150L))
        val ok = service.dispatchGestureSafe(
            gesture,
            object : android.accessibilityservice.AccessibilityService.GestureResultCallback() {
                override fun onCompleted(gestureDescription: android.accessibilityservice.GestureDescription?) {
                    onGestureFinished()
                }

                override fun onCancelled(gestureDescription: android.accessibilityservice.GestureDescription?) {
                    onGestureFinished()
                }
            }
        )
        if (!ok) {
            Log.i(tag, "手势未下发")
            onGestureFinished()
        }
    }

    private fun onGestureFinished() {
        mainHandler.removeCallbacks(clearGestureInFlight)
        gestureInFlight = false
        if (scrollAccX != 0f || scrollAccY != 0f) {
            flushScroll()
        }
    }

    private fun clampPoint(x: Float, y: Float): Pair<Float, Float> {
        val maxX = (screenWidth - 1f).coerceAtLeast(0f)
        val maxY = (screenHeight - 1f).coerceAtLeast(0f)
        return (if (x.isFinite()) x.coerceIn(0f, maxX) else 0f) to
            (if (y.isFinite()) y.coerceIn(0f, maxY) else 0f)
    }

    private fun maxTravel(points: List<Pair<Float, Float>>): Float {
        val start = points.firstOrNull() ?: return 0f
        var max = 0f
        for (i in 1 until points.size) {
            val d = hypot(points[i].first - start.first, points[i].second - start.second)
            if (d > max) max = d
        }
        return max
    }

    /** 丢掉间距不足 1.5px 的抖动点，滑动手势更贴合手指轨迹。 */
    private fun filterDragPoints(points: List<Pair<Float, Float>>): List<Pair<Float, Float>> {
        if (points.isEmpty()) return points
        val result = ArrayList<Pair<Float, Float>>(points.size)
        var prev = points.first()
        result.add(prev)
        for (i in 1 until points.size) {
            val pt = points[i]
            if (hypot(pt.first - prev.first, pt.second - prev.second) >= DRAG_MIN_STEP_PX) {
                result.add(pt)
                prev = pt
            }
        }
        return result
    }

    private fun swipeDurationMs(heldMs: Long): Long =
        heldMs.coerceIn(SWIPE_MIN_MS, SWIPE_MAX_MS)

    // ------------------------------------------------------------------
    // 文本输入：对当前焦点可编辑节点执行 ACTION_SET_TEXT。
    // ------------------------------------------------------------------

    private fun focusedEditable(service: HostAccessibilityService): AccessibilityNodeInfo? {
        val root = service.rootInActiveWindow ?: return null
        val node = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
            ?: root.findFocus(AccessibilityNodeInfo.FOCUS_ACCESSIBILITY)
        return node?.takeIf { it.isEditable }
    }

    private fun insertTextInternal(service: HostAccessibilityService, text: String) {
        val node = focusedEditable(service) ?: return
        val current = node.text?.toString().orEmpty()
        setNodeText(node, current + text)
    }

    private fun backspaceFocused(service: HostAccessibilityService) {
        val node = focusedEditable(service) ?: return
        val current = node.text?.toString().orEmpty()
        if (current.isEmpty()) return
        setNodeText(node, current.dropLast(1))
    }

    private fun setNodeText(node: AccessibilityNodeInfo, text: String) {
        val args = Bundle().apply {
            putCharSequence(
                AccessibilityNodeInfo.ACTION_ARGUMENT_SET_TEXT_CHARSEQUENCE,
                text
            )
        }
        node.performAction(AccessibilityNodeInfo.ACTION_SET_TEXT, args)
    }

    /** Ctrl+V：优先 ACTION_PASTE；不可用时退回把剪贴板文本追加到焦点输入框。 */
    private fun pasteToFocused(service: HostAccessibilityService) {
        val node = focusedEditable(service)
        if (node != null && node.performAction(AccessibilityNodeInfo.ACTION_PASTE)) {
            return
        }
        // 优先使用 PC 同步过来的文本；系统剪贴板在 Android 10+ 后台读取时可能被拦截。
        val text = remoteClipboardText.ifEmpty { readClipboardText().orEmpty() }
        if (text.isNotEmpty()) insertTextInternal(service, text)
    }

    /** Ctrl+C：尽力把焦点节点文本写入系统剪贴板。 */
    private fun copyFromFocused(service: HostAccessibilityService) {
        val node = focusedEditable(service) ?: return
        val text = node.text?.toString().orEmpty()
        if (text.isEmpty()) return
        runCatching {
            clipboard?.setPrimaryClip(ClipData.newPlainText("BlinkDesk", text))
        }
    }

    private fun readClipboardText(): String? = runCatching {
        val clip = clipboard?.primaryClip ?: return@runCatching null
        if (clip.itemCount <= 0) return@runCatching null
        clip.getItemAt(0).text?.toString()
    }.getOrNull()

    private fun moveFocus(service: HostAccessibilityService, forward: Boolean) {
        moveFocusByDirection(
            service,
            if (forward) View.FOCUS_FORWARD else View.FOCUS_BACKWARD
        )
    }

    private fun moveFocusByArrow(service: HostAccessibilityService, vkCode: Int) {
        val direction = when (vkCode) {
            VK_UP -> View.FOCUS_UP
            VK_DOWN -> View.FOCUS_DOWN
            VK_LEFT -> View.FOCUS_LEFT
            VK_RIGHT -> View.FOCUS_RIGHT
            else -> return
        }
        moveFocusByDirection(service, direction)
    }

    private fun moveFocusByDirection(service: HostAccessibilityService, direction: Int) {
        val root = service.rootInActiveWindow ?: return
        val current = root.findFocus(AccessibilityNodeInfo.FOCUS_INPUT)
            ?: root.findFocus(AccessibilityNodeInfo.FOCUS_ACCESSIBILITY)
            ?: return
        val target = runCatching { current.focusSearch(direction) }.getOrNull() ?: return
        target.performAction(AccessibilityNodeInfo.ACTION_FOCUS)
    }

    /** Windows VK → 可打印文本；返回 null 表示不注入。 */
    private fun vkToText(vk: Int, shift: Boolean): String? {
        // A-Z
        if (vk in 0x41..0x5A) {
            val ch = ('a' + (vk - 0x41))
            return (if (shift) ch.uppercaseChar() else ch).toString()
        }
        // 主键盘数字
        if (vk in 0x30..0x39) {
            return if (shift) {
                ")!@#$%^&*("[(vk - 0x30)].toString()
            } else {
                ('0' + (vk - 0x30)).toString()
            }
        }
        // 小键盘数字
        if (vk in 0x60..0x69) {
            return ('0' + (vk - 0x60)).toString()
        }
        return when (vk) {
            VK_SPACE -> " "
            0x6A -> "*"
            0x6B -> "+"
            0x6D -> "-"
            0x6E -> "."
            0x6F -> "/"
            0xBA -> if (shift) ":" else ";"
            0xBB -> if (shift) "+" else "="
            0xBC -> if (shift) "<" else ","
            0xBD -> if (shift) "_" else "-"
            0xBE -> if (shift) ">" else "."
            0xBF -> if (shift) "?" else "/"
            0xC0 -> if (shift) "~" else "`"
            0xDB -> if (shift) "{" else "["
            0xDC -> if (shift) "|" else "\\"
            0xDD -> if (shift) "}" else "]"
            0xDE -> if (shift) "\"" else "'"
            else -> null
        }
    }

    companion object {
        private const val ACTION_MOVE = 0
        private const val ACTION_DOWN = 1
        private const val ACTION_UP = 2
        private const val ACTION_WHEEL = 3
        private const val ACTION_HWHEEL = 4

        private const val BUTTON_RIGHT = 2
        private const val BUTTON_MIDDLE = 3

        private const val MOD_CTRL = 0x01
        private const val MOD_SHIFT = 0x02
        private const val MOD_ALT = 0x04
        private const val MOD_WIN = 0x08

        private const val VK_BACKSPACE = 0x08
        private const val VK_TAB = 0x09
        private const val VK_ENTER = 0x0D
        private const val VK_ESCAPE = 0x1B
        private const val VK_SPACE = 0x20
        private const val VK_LEFT = 0x25
        private const val VK_UP = 0x26
        private const val VK_RIGHT = 0x27
        private const val VK_DOWN = 0x28
        private const val VK_C = 0x43
        private const val VK_V = 0x56

        private const val LIVE_DOWN_MS = 12L
        private const val LIVE_STEP_MS = 16L
        private const val LIVE_CLOSE_MOVE_MS = 14L
        private const val LIVE_MOVE_MIN_PX = 1.5f
        private const val LIVE_STALE_TIMEOUT_MS = 12_000L

        private const val TAP_MS = 40L
        private const val LONG_PRESS_MS = 520L
        private const val LONG_PRESS_DURATION_MS = 550L
        private const val SWIPE_MIN_MS = 80L
        private const val SWIPE_MAX_MS = 600L
        private const val GESTURE_TIMEOUT_MS = 700L
        /** 位移小于屏宽的 1.5% 视为点按/长按，而不是滑动。 */
        private const val TAP_SLOP_FRACTION = 0.015f
        private const val DRAG_MIN_STEP_PX = 1.5f
        /** 滚轮一档 = 12% 屏高/宽的一次短滑。 */
        private const val SCROLL_STEP_FRACTION = 0.12f
        private const val SCROLL_MS = 75L
        private const val SCROLL_GATHER_MS = 24L
    }
}
