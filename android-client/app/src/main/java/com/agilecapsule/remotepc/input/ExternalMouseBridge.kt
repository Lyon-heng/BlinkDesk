package com.agilecapsule.remotepc.input

import android.content.Context
import android.hardware.input.InputManager
import android.os.Build
import android.view.InputDevice
import android.view.KeyCharacterMap
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.PointerIcon
import android.view.View
import com.agilecapsule.remotepc.contract.ViewportRect
import com.agilecapsule.remotepc.protocol.ControlCodec
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Coordinates external physical mouse (Pointer Capture + uncaptured PointerIcon-hidden fallback)
 * and physical keyboard routing so hardware peripherals plugged into the phone control the remote
 * Windows PC directly instead of navigating Android UI.
 *
 * Incorporates proven techniques from moonlight-stream/moonlight-android:
 * - Broad source matching (SOURCE_MOUSE, SOURCE_MOUSE_RELATIVE, SOURCE_CLASS_POSITION, DeX 12290)
 * - Batched MotionEvent historical axis accumulation for captured relative mice & touchpads
 * - Synthetic KEYCODE_BACK right-click interception from SOURCE_MOUSE / SOURCE_MOUSE_RELATIVE
 * - PointerIcon.TYPE_NULL hiding and capture-compatible InputDevice detection
 */
class ExternalMouseHandler {
    private var lastCapturedButtonsMask: Int = 0
    private var lastUncapturedButtonsMask: Int = 0
    private var lastUncapturedX: Float = Float.NaN
    private var lastUncapturedY: Float = Float.NaN

    fun resetButtons() {
        lastCapturedButtonsMask = 0
        lastUncapturedButtonsMask = 0
        lastUncapturedX = Float.NaN
        lastUncapturedY = Float.NaN
    }

    fun handleCapturedPointerEvent(
        ev: MotionEvent,
        isGameMouseMode: Boolean,
        viewport: ViewportRect,
        onGameDelta: (Float, Float) -> Unit,
        onGameButtonState: (ControlCodec.MouseButton, Boolean) -> Unit,
        onDesktopDelta: (Float, Float, ViewportRect) -> Unit,
        onDesktopButtonState: (ControlCodec.MouseButton, Boolean) -> Unit,
        onWheelStep: (Int) -> Unit,
        onHWheelStep: (Int) -> Unit
    ): Boolean {
        val action = ev.actionMasked
        val shouldReadDelta =
            action == MotionEvent.ACTION_MOVE ||
                action == MotionEvent.ACTION_HOVER_MOVE ||
                ev.source == InputDevice.SOURCE_MOUSE_RELATIVE
        if (shouldReadDelta) {
            val (dx, dy) = extractCapturedRelativeDelta(ev)
            if (abs(dx) > 0.001f || abs(dy) > 0.001f) {
                if (isGameMouseMode) {
                    onGameDelta(dx, dy)
                } else {
                    onDesktopDelta(dx, dy, viewport)
                }
            }
        }

        if (action == MotionEvent.ACTION_SCROLL) {
            dispatchScroll(ev, onWheelStep, onHWheelStep)
        }

        lastCapturedButtonsMask = dispatchButtonMaskDiff(
            prevMask = lastCapturedButtonsMask,
            nextMask = ev.buttonState,
            explicitAction = action,
            explicitActionButton = ev.actionButton
        ) { button, isDown ->
            if (isGameMouseMode) {
                onGameButtonState(button, isDown)
            } else {
                onDesktopButtonState(button, isDown)
            }
        }
        return true
    }

    fun handleUncapturedMouseEvent(
        ev: MotionEvent,
        targetView: View?,
        stageOriginX: Float,
        stageOriginY: Float,
        isGameMouseMode: Boolean,
        viewport: ViewportRect,
        onRequestDelayedCapture: (() -> Unit)? = null,
        onRequestImmediateCapture: (() -> Unit)? = null,
        onDesktopAbsoluteMove: (Float, Float, ViewportRect) -> Unit,
        onDesktopButtonState: (ControlCodec.MouseButton, Boolean) -> Unit,
        onGameDelta: (Float, Float) -> Unit,
        onGameButtonState: (ControlCodec.MouseButton, Boolean) -> Unit,
        onWheelStep: (Int) -> Unit,
        onHWheelStep: (Int) -> Unit
    ): Boolean {
        if (!isExternalMouseMotion(ev)) return false

        val action = ev.actionMasked
        targetView?.let { v ->
            if (v.hasWindowFocus() && !v.hasPointerCapture()) {
                if (action == MotionEvent.ACTION_DOWN || action == MotionEvent.ACTION_BUTTON_PRESS) {
                    onRequestImmediateCapture?.invoke()
                } else {
                    onRequestDelayedCapture?.invoke()
                }
            }
        }
        // Activity dispatchGenericMotionEvent / dispatchTouchEvent coordinates (ev.x/y) are already
        // in Window coordinates matching Compose positionInWindow() (stageOriginX/Y).
        var localX = ev.x - stageOriginX
        var localY = ev.y - stageOriginY
        if (ev.x == 0f && ev.y == 0f && (ev.rawX != 0f || ev.rawY != 0f)) {
            localX = ev.rawX - stageOriginX
            localY = ev.rawY - stageOriginY
        }

        if (action == MotionEvent.ACTION_HOVER_MOVE || action == MotionEvent.ACTION_MOVE) {
            if (isGameMouseMode) {
                val (relDx, relDy) = extractUncapturedRelativeFallback(ev, localX, localY)
                if (abs(relDx) > 0.001f || abs(relDy) > 0.001f) {
                    onGameDelta(relDx, relDy)
                }
            } else {
                onDesktopAbsoluteMove(localX, localY, viewport)
            }
        } else if (action == MotionEvent.ACTION_HOVER_ENTER || action == MotionEvent.ACTION_HOVER_EXIT) {
            lastUncapturedX = localX
            lastUncapturedY = localY
            return true
        }

        if (action == MotionEvent.ACTION_SCROLL) {
            dispatchScroll(ev, onWheelStep, onHWheelStep)
        }

        lastUncapturedButtonsMask = dispatchButtonMaskDiff(
            prevMask = lastUncapturedButtonsMask,
            nextMask = ev.buttonState,
            explicitAction = action,
            explicitActionButton = ev.actionButton
        ) { button, isDown ->
            if (isGameMouseMode) {
                onGameButtonState(button, isDown)
            } else {
                if (isDown) {
                    onDesktopAbsoluteMove(localX, localY, viewport)
                }
                onDesktopButtonState(button, isDown)
            }
        }
        return true
    }

    private fun extractCapturedRelativeDelta(ev: MotionEvent): Pair<Float, Float> {
        // Moonlight AndroidNativePointerCaptureProvider axis rules:
        // - SOURCE_MOUSE_RELATIVE -> AXIS_X / AXIS_Y (+ historical samples)
        // - SOURCE_TOUCHPAD / captured standard mouse -> AXIS_RELATIVE_X / AXIS_RELATIVE_Y,
        //   falling back to AXIS_X / AXIS_Y if relative axes are zero (OEM quirks).
        val preferXyAxes = ev.source == InputDevice.SOURCE_MOUSE_RELATIVE
        val primaryXAxis = if (preferXyAxes) MotionEvent.AXIS_X else MotionEvent.AXIS_RELATIVE_X
        val primaryYAxis = if (preferXyAxes) MotionEvent.AXIS_Y else MotionEvent.AXIS_RELATIVE_Y

        var dx = sumAxisWithHistory(ev, primaryXAxis)
        var dy = sumAxisWithHistory(ev, primaryYAxis)
        if (abs(dx) <= 0.001f && abs(dy) <= 0.001f) {
            val fallbackXAxis = if (preferXyAxes) MotionEvent.AXIS_RELATIVE_X else MotionEvent.AXIS_X
            val fallbackYAxis = if (preferXyAxes) MotionEvent.AXIS_RELATIVE_Y else MotionEvent.AXIS_Y
            dx = sumAxisWithHistory(ev, fallbackXAxis)
            dy = sumAxisWithHistory(ev, fallbackYAxis)
        }
        return dx to dy
    }

    private fun extractUncapturedRelativeFallback(
        ev: MotionEvent,
        localX: Float,
        localY: Float
    ): Pair<Float, Float> {
        val axisRelX = ev.getAxisValue(MotionEvent.AXIS_RELATIVE_X)
        val axisRelY = ev.getAxisValue(MotionEvent.AXIS_RELATIVE_Y)
        if (abs(axisRelX) > 0.01f || abs(axisRelY) > 0.01f) {
            lastUncapturedX = localX
            lastUncapturedY = localY
            return axisRelX to axisRelY
        }
        val dx = if (!lastUncapturedX.isNaN()) localX - lastUncapturedX else 0f
        val dy = if (!lastUncapturedY.isNaN()) localY - lastUncapturedY else 0f
        lastUncapturedX = localX
        lastUncapturedY = localY
        return dx to dy
    }

    private fun sumAxisWithHistory(ev: MotionEvent, axis: Int): Float {
        var total = 0f
        for (i in 0 until ev.historySize) {
            total += ev.getHistoricalAxisValue(axis, i)
        }
        total += ev.getAxisValue(axis)
        return total
    }

    private fun dispatchScroll(
        ev: MotionEvent,
        onWheelStep: (Int) -> Unit,
        onHWheelStep: (Int) -> Unit
    ) {
        val vScroll = ev.getAxisValue(MotionEvent.AXIS_VSCROLL)
        if (abs(vScroll) > 0.01f) {
            onWheelStep((vScroll * 120f).roundToInt().coerceIn(-600, 600))
        }
        val hScroll = ev.getAxisValue(MotionEvent.AXIS_HSCROLL)
        if (abs(hScroll) > 0.01f) {
            onHWheelStep((hScroll * 120f).roundToInt().coerceIn(-600, 600))
        }
    }

    private fun dispatchButtonMaskDiff(
        prevMask: Int,
        nextMask: Int,
        explicitAction: Int,
        explicitActionButton: Int,
        emit: (ControlCodec.MouseButton, Boolean) -> Unit
    ): Int {
        var resolvedMask = nextMask
        if (explicitAction == MotionEvent.ACTION_DOWN && resolvedMask == 0 && prevMask == 0) {
            resolvedMask = MotionEvent.BUTTON_PRIMARY
        } else if (explicitAction == MotionEvent.ACTION_UP && explicitActionButton == 0 && prevMask == MotionEvent.BUTTON_PRIMARY) {
            resolvedMask = 0
        }

        val pairs = listOf(
            MotionEvent.BUTTON_PRIMARY to ControlCodec.MouseButton.LEFT,
            MotionEvent.BUTTON_SECONDARY to ControlCodec.MouseButton.RIGHT,
            MotionEvent.BUTTON_TERTIARY to ControlCodec.MouseButton.MIDDLE,
            MotionEvent.BUTTON_BACK to ControlCodec.MouseButton.X1,
            MotionEvent.BUTTON_FORWARD to ControlCodec.MouseButton.X2
        )
        var emittedAny = false
        for ((androidBit, pcBtn) in pairs) {
            val wasDown = (prevMask and androidBit) != 0
            val isDown = (resolvedMask and androidBit) != 0
            if (wasDown != isDown) {
                emit(pcBtn, isDown)
                emittedAny = true
            }
        }

        if (!emittedAny && (explicitAction == MotionEvent.ACTION_BUTTON_PRESS || explicitAction == MotionEvent.ACTION_BUTTON_RELEASE)) {
            val isDownAction = explicitAction == MotionEvent.ACTION_BUTTON_PRESS
            val btnPair = pairs.firstOrNull { it.first == explicitActionButton }
            if (btnPair != null) {
                val (androidBit, pcBtn) = btnPair
                val wasDown = (prevMask and androidBit) != 0
                if (isDownAction != wasDown) {
                    emit(pcBtn, isDownAction)
                    resolvedMask = if (isDownAction) {
                        resolvedMask or androidBit
                    } else {
                        resolvedMask and androidBit.inv()
                    }
                }
            }
        }
        return resolvedMask
    }

    companion object {
        // Samsung DeX combines SOURCE_MOUSE | SOURCE_TOUCHSCREEN into source 12290 (0x3002).
        const val SOURCE_SAMSUNG_DEX_MOUSE: Int = 12290

        fun isExternalMouseMotion(ev: MotionEvent): Boolean {
            val toolType = if (ev.pointerCount > 0) ev.getToolType(0) else null
            if (isExternalMouseSource(ev.source, toolType)) return true
            if (toolType != MotionEvent.TOOL_TYPE_FINGER &&
                toolType != MotionEvent.TOOL_TYPE_STYLUS &&
                toolType != MotionEvent.TOOL_TYPE_ERASER
            ) {
                val dev = ev.device
                if (dev != null && !dev.isVirtual &&
                    (dev.supportsSource(InputDevice.SOURCE_MOUSE) ||
                        dev.supportsSource(InputDevice.SOURCE_MOUSE_RELATIVE)) &&
                    !dev.supportsSource(InputDevice.SOURCE_TOUCHSCREEN)
                ) {
                    return true
                }
            }
            return false
        }

        internal fun isExternalMouseSource(source: Int, toolType: Int?): Boolean {
            if (toolType == MotionEvent.TOOL_TYPE_MOUSE) return true
            if (toolType == MotionEvent.TOOL_TYPE_STYLUS || toolType == MotionEvent.TOOL_TYPE_ERASER) {
                return false
            }
            if (source == SOURCE_SAMSUNG_DEX_MOUSE) return true
            if (source == InputDevice.SOURCE_MOUSE ||
                (source and InputDevice.SOURCE_MOUSE) == InputDevice.SOURCE_MOUSE ||
                source == InputDevice.SOURCE_MOUSE_RELATIVE ||
                (source and InputDevice.SOURCE_MOUSE_RELATIVE) == InputDevice.SOURCE_MOUSE_RELATIVE ||
                source == InputDevice.SOURCE_TRACKBALL ||
                (source and InputDevice.SOURCE_CLASS_TRACKBALL) != 0
            ) {
                return true
            }
            if ((source and InputDevice.SOURCE_CLASS_POSITION) != 0 &&
                (source and InputDevice.SOURCE_TOUCHSCREEN) != InputDevice.SOURCE_TOUCHSCREEN
            ) {
                return true
            }
            return false
        }

        fun isRightClickBackKey(event: KeyEvent): Boolean {
            return isMouseBackKeySource(event.keyCode, event.source)
        }

        internal fun isMouseBackKeySource(keyCode: Int, source: Int): Boolean {
            if (keyCode != KeyEvent.KEYCODE_BACK) return false
            return source == InputDevice.SOURCE_MOUSE ||
                source == InputDevice.SOURCE_MOUSE_RELATIVE ||
                source == SOURCE_SAMSUNG_DEX_MOUSE ||
                (source and InputDevice.SOURCE_MOUSE) == InputDevice.SOURCE_MOUSE ||
                (source and InputDevice.SOURCE_MOUSE_RELATIVE) == InputDevice.SOURCE_MOUSE_RELATIVE
        }

        fun hasCaptureCompatibleInputDevice(context: Context): Boolean {
            val im = context.getSystemService(InputManager::class.java)
            val ids = im?.inputDeviceIds ?: InputDevice.getDeviceIds()
            val isChromeOs = context.packageManager.hasSystemFeature("org.chromium.arc")
            for (id in ids) {
                val dev = im?.getInputDevice(id) ?: InputDevice.getDevice(id) ?: continue
                if (dev.isVirtual) continue
                val supportsRelativeOrMouse =
                    dev.supportsSource(InputDevice.SOURCE_MOUSE) ||
                        dev.supportsSource(InputDevice.SOURCE_MOUSE_RELATIVE) ||
                        dev.supportsSource(InputDevice.SOURCE_TOUCHPAD)
                if (!supportsRelativeOrMouse) continue
                // Integrated laptop/phone touchscreens can also report mouse-like capabilities;
                // skip TOUCHSCREEN devices outside ChromeOS unless they also expose SOURCE_MOUSE_RELATIVE.
                if (dev.supportsSource(InputDevice.SOURCE_TOUCHSCREEN) &&
                    !dev.supportsSource(InputDevice.SOURCE_MOUSE_RELATIVE) &&
                    !isChromeOs
                ) {
                    continue
                }
                return true
            }
            return false
        }

        fun applyHiddenPointerIcon(context: Context, hidden: Boolean, vararg views: View?) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.N) return
            val icon = if (hidden) PointerIcon.getSystemIcon(context, PointerIcon.TYPE_NULL) else null
            for (v in views) {
                v?.pointerIcon = icon
            }
        }

        fun isPhysicalKeyboardEvent(event: KeyEvent): Boolean {
            return isPhysicalKeyboardEvent(
                keyCode = event.keyCode,
                deviceId = event.deviceId,
                flags = event.flags,
                source = event.source
            )
        }

        internal fun isPhysicalKeyboardEvent(
            keyCode: Int,
            deviceId: Int,
            flags: Int,
            source: Int
        ): Boolean {
            if (deviceId == KeyCharacterMap.VIRTUAL_KEYBOARD || deviceId < 0) return false
            if ((flags and KeyEvent.FLAG_SOFT_KEYBOARD) != 0) return false
            if ((source and InputDevice.SOURCE_TOUCHSCREEN) == InputDevice.SOURCE_TOUCHSCREEN &&
                (source and InputDevice.SOURCE_KEYBOARD) == 0
            ) {
                return false
            }
            if (isMouseBackKeySource(keyCode, source)) return false
            return when (keyCode) {
                KeyEvent.KEYCODE_VOLUME_UP,
                KeyEvent.KEYCODE_VOLUME_DOWN,
                KeyEvent.KEYCODE_VOLUME_MUTE,
                KeyEvent.KEYCODE_POWER,
                KeyEvent.KEYCODE_CAMERA,
                KeyEvent.KEYCODE_HEADSETHOOK -> false
                else -> true
            }
        }
    }
}
