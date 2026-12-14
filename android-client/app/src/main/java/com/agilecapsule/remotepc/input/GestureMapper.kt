package com.agilecapsule.remotepc.input

import com.agilecapsule.remotepc.contract.ViewportRect
import com.agilecapsule.remotepc.protocol.ControlCodec.MouseButton
import com.agilecapsule.remotepc.protocol.ControlCodec.PointerAction
import com.agilecapsule.remotepc.protocol.ControlCodec.PointerFrame
import java.util.concurrent.atomic.AtomicInteger

/**
 * Pure-Kotlin coordinate & touch-to-mouse mapper strictly implementing the 5 required gesture rules:
 * 1. Single-finger drag -> Mouse Move
 * 2. Single tap -> Left Click
 * 3. Long press -> Right Click
 * 4. Two-finger pinch -> Local Video Zoom
 * 5. Two-finger vertical swipe -> Mouse Wheel
 */
class GestureMapper {
    private val seqGen = AtomicInteger(1)
    private var cursorNormX: Float = 0.5f
    private var cursorNormY: Float = 0.5f

    fun computeViewportRect(
        viewW: Float,
        viewH: Float,
        streamW: Int,
        streamH: Int
    ): ViewportRect {
        if (viewW <= 0f || viewH <= 0f || streamW <= 0 || streamH <= 0) {
            return ViewportRect(0f, 0f, viewW.coerceAtLeast(1f), viewH.coerceAtLeast(1f))
        }
        val viewRatio = viewW / viewH
        val streamRatio = streamW.toFloat() / streamH.toFloat()
        return if (viewRatio > streamRatio) {
            val renderedW = viewH * streamRatio
            val ox = (viewW - renderedW) / 2f
            ViewportRect(ox, 0f, renderedW, viewH)
        } else {
            val renderedH = viewW / streamRatio
            val oy = (viewH - renderedH) / 2f
            ViewportRect(0f, oy, viewW, renderedH)
        }
    }

    fun currentCursorNorm(): Pair<Float, Float> = cursorNormX to cursorNormY

    fun syncCursorFromHost(normX: Float, normY: Float) {
        cursorNormX = normX.coerceIn(0f, 1f)
        cursorNormY = normY.coerceIn(0f, 1f)
    }

    /**
     * Converts touch coordinates (touchX, touchY) accounting for pinch zoom and pan
     * into normalized remote screen coordinates (u, v) in [0.0, 1.0].
     */
    fun screenToNormalized(
        touchX: Float,
        touchY: Float,
        viewport: ViewportRect,
        zoomScale: Float = 1.0f,
        panX: Float = 0f,
        panY: Float = 0f,
        ignoreLetterbox: Boolean = false
    ): Pair<Float, Float>? {
        val safeZoom = zoomScale.coerceAtLeast(1.0f)
        val baseX = (touchX - panX) / safeZoom
        val baseY = (touchY - panY) / safeZoom

        val rawU = (baseX - viewport.offsetX) / viewport.width.coerceAtLeast(1f)
        val rawV = (baseY - viewport.offsetY) / viewport.height.coerceAtLeast(1f)

        if (ignoreLetterbox && (rawU < 0f || rawU > 1f || rawV < 0f || rawV > 1f)) {
            return null
        }

        val u = rawU.coerceIn(0f, 1f)
        val v = rawV.coerceIn(0f, 1f)
        cursorNormX = u
        cursorNormY = v
        return u to v
    }

    /** 手机控手机直通触控帧：把手指按下/滑动/抬起直接透传给被控手机无障碍手势引擎。 */
    fun buildDirectTouchFrame(
        monitorIndex: Int,
        action: PointerAction,
        normX: Float,
        normY: Float
    ): PointerFrame {
        cursorNormX = normX.coerceIn(0f, 1f)
        cursorNormY = normY.coerceIn(0f, 1f)
        return PointerFrame(
            action = action,
            button = MouseButton.LEFT,
            monitorIndex = monitorIndex,
            normX = cursorNormX,
            normY = cursorNormY,
            wheelDelta = 0,
            clientSeq = seqGen.getAndIncrement()
        )
    }

    /** Rule 1: Single-finger drag -> Mouse Move */
    fun buildMouseMoveFrame(monitorIndex: Int, normX: Float, normY: Float): PointerFrame {
        cursorNormX = normX.coerceIn(0f, 1f)
        cursorNormY = normY.coerceIn(0f, 1f)
        return PointerFrame(
            action = PointerAction.MOVE,
            button = MouseButton.NONE,
            monitorIndex = monitorIndex,
            normX = cursorNormX,
            normY = cursorNormY,
            wheelDelta = 0,
            clientSeq = seqGen.getAndIncrement()
        )
    }

    /** FreeRemoteDesk-inspired Trackpad mode: move relative to current cursor position. */
    fun buildRelativeMoveFrame(
        monitorIndex: Int,
        deltaXPx: Float,
        deltaYPx: Float,
        viewport: ViewportRect,
        sensitivity: Float = 1.65f
    ): PointerFrame {
        val normDx = (deltaXPx * sensitivity) / viewport.width.coerceAtLeast(1f)
        val normDy = (deltaYPx * sensitivity) / viewport.height.coerceAtLeast(1f)
        return buildMouseMoveFrame(monitorIndex, cursorNormX + normDx, cursorNormY + normDy)
    }

    /** Sunshine/Moonlight-style FPS relative mouse motion (dx/dy pixels, unbounded). */
    fun buildGameRelativeMoveFrame(
        monitorIndex: Int,
        deltaXPx: Float,
        deltaYPx: Float,
        sensitivity: Float = 1.35f
    ): PointerFrame = PointerFrame(
        action = PointerAction.RELATIVE_MOVE,
        button = MouseButton.NONE,
        monitorIndex = monitorIndex,
        normX = deltaXPx * sensitivity,
        normY = deltaYPx * sensitivity,
        wheelDelta = 0,
        clientSeq = seqGen.getAndIncrement()
    )

    fun buildGameRelativeButtonStateFrame(
        monitorIndex: Int,
        button: MouseButton,
        isDown: Boolean
    ): PointerFrame = PointerFrame(
        action = if (isDown) PointerAction.RELATIVE_DOWN else PointerAction.RELATIVE_UP,
        button = button,
        monitorIndex = monitorIndex,
        normX = 0f,
        normY = 0f,
        wheelDelta = 0,
        clientSeq = seqGen.getAndIncrement()
    )

    fun buildGameRelativeClickFrames(monitorIndex: Int, button: MouseButton): List<PointerFrame> = listOf(
        buildGameRelativeButtonStateFrame(monitorIndex, button, true),
        buildGameRelativeButtonStateFrame(monitorIndex, button, false)
    )

    /** Trackpad mode tap -> Left Click at current cursor without jumping. */
    fun buildCurrentCursorLeftClickFrames(monitorIndex: Int): List<PointerFrame> =
        buildClickFrames(monitorIndex, cursorNormX, cursorNormY, MouseButton.LEFT)

    /** Trackpad mode two-finger tap -> Right Click at current cursor without jumping. */
    fun buildCurrentCursorRightClickFrames(monitorIndex: Int): List<PointerFrame> =
        buildClickFrames(monitorIndex, cursorNormX, cursorNormY, MouseButton.RIGHT)

    /** Trackpad mode wheel/middle tap -> Middle Click at current cursor without jumping. */
    fun buildCurrentCursorMiddleClickFrames(monitorIndex: Int): List<PointerFrame> =
        buildClickFrames(monitorIndex, cursorNormX, cursorNormY, MouseButton.MIDDLE)

    /** Trackpad mode button state -> Mouse Button Down / Up at current cursor. */
    fun buildCurrentCursorButtonStateFrame(
        monitorIndex: Int,
        button: MouseButton,
        isDown: Boolean
    ): PointerFrame =
        PointerFrame(
            action = if (isDown) PointerAction.DOWN else PointerAction.UP,
            button = button,
            monitorIndex = monitorIndex,
            normX = cursorNormX,
            normY = cursorNormY,
            wheelDelta = 0,
            clientSeq = seqGen.getAndIncrement()
        )

    /** Trackpad mode long-press drag start/end -> Mouse Left Down / Up at current cursor. */
    fun buildCurrentCursorLeftButtonStateFrame(monitorIndex: Int, isDown: Boolean): PointerFrame =
        buildCurrentCursorButtonStateFrame(monitorIndex, MouseButton.LEFT, isDown)

    /** Rule 2: Single tap -> Left Click */
    fun buildLeftClickFrames(monitorIndex: Int, normX: Float, normY: Float): List<PointerFrame> =
        buildClickFrames(monitorIndex, normX, normY, MouseButton.LEFT)

    /** Rule 3: Long press -> Right Click */
    fun buildRightClickFrames(monitorIndex: Int, normX: Float, normY: Float): List<PointerFrame> =
        buildClickFrames(monitorIndex, normX, normY, MouseButton.RIGHT)

    /** Rule 5: Two-finger vertical swipe -> Mouse Wheel */
    fun buildWheelFrame(monitorIndex: Int, verticalDeltaPx: Float): PointerFrame =
        buildWheelUnitsFrame(monitorIndex, (verticalDeltaPx * 2.5f).toInt())

    /** Explicit Windows WHEEL_DELTA units (+ up / - down). */
    fun buildWheelUnitsFrame(monitorIndex: Int, wheelDeltaUnits: Int): PointerFrame {
        val deltaUnits = wheelDeltaUnits.coerceIn(-600, 600).toShort()
        return PointerFrame(
            action = PointerAction.WHEEL,
            button = MouseButton.NONE,
            monitorIndex = monitorIndex,
            normX = cursorNormX,
            normY = cursorNormY,
            wheelDelta = deltaUnits,
            clientSeq = seqGen.getAndIncrement()
        )
    }

    fun buildHWheelUnitsFrame(monitorIndex: Int, wheelDeltaUnits: Int): PointerFrame {
        val deltaUnits = wheelDeltaUnits.coerceIn(-600, 600).toShort()
        return PointerFrame(
            action = PointerAction.HWHEEL,
            button = MouseButton.NONE,
            monitorIndex = monitorIndex,
            normX = cursorNormX,
            normY = cursorNormY,
            wheelDelta = deltaUnits,
            clientSeq = seqGen.getAndIncrement()
        )
    }

    private fun buildClickFrames(
        monitorIndex: Int,
        normX: Float,
        normY: Float,
        button: MouseButton
    ): List<PointerFrame> {
        val x = normX.coerceIn(0f, 1f)
        val y = normY.coerceIn(0f, 1f)
        cursorNormX = x
        cursorNormY = y
        return listOf(
            PointerFrame(PointerAction.MOVE, MouseButton.NONE, monitorIndex, x, y, 0, seqGen.getAndIncrement()),
            PointerFrame(PointerAction.DOWN, button, monitorIndex, x, y, 0, seqGen.getAndIncrement()),
            PointerFrame(PointerAction.UP, button, monitorIndex, x, y, 0, seqGen.getAndIncrement())
        )
    }
}
