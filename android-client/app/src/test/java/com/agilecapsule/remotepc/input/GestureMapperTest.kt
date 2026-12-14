package com.agilecapsule.remotepc.input

import com.agilecapsule.remotepc.protocol.ControlCodec.MouseButton
import com.agilecapsule.remotepc.protocol.ControlCodec.PointerAction
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class GestureMapperTest {
    @Test
    fun letterboxedViewportAndZoomPanMapping() {
        val mapper = GestureMapper()
        val vp = mapper.computeViewportRect(1080f, 2400f, 1920, 1080)
        assertEquals(0f, vp.offsetX, 0.1f)
        assertEquals(896.25f, vp.offsetY, 0.1f)
        assertEquals(1080f, vp.width, 0.1f)
        assertEquals(607.5f, vp.height, 0.1f)

        val landscapeVp = mapper.computeViewportRect(2400f, 1080f, 1920, 1080)
        assertEquals(240f, landscapeVp.offsetX, 0.1f)
        assertEquals(0f, landscapeVp.offsetY, 0.1f)
        assertEquals(1920f, landscapeVp.width, 0.1f)
        assertEquals(1080f, landscapeVp.height, 0.1f)

        assertNull(mapper.screenToNormalized(540f, 100f, vp, ignoreLetterbox = true))

        val center = mapper.screenToNormalized(540f, 1200f, vp)!!
        assertEquals(0.5f, center.first, 0.001f)
        assertEquals(0.5f, center.second, 0.001f)

        val zoomed = mapper.screenToNormalized(540f, 1200f, vp, zoomScale = 2f, panX = -540f, panY = -1200f)!!
        assertEquals(0.5f, zoomed.first, 0.001f)
        assertEquals(0.5f, zoomed.second, 0.001f)
    }

    @Test
    fun strictFiveGestureRulesProduceExpectedFrames() {
        val mapper = GestureMapper()

        // Rule 1: Single-finger drag -> Mouse Move
        val move = mapper.buildMouseMoveFrame(0, 0.4f, 0.6f)
        assertEquals(PointerAction.MOVE, move.action)
        assertEquals(MouseButton.NONE, move.button)

        // Rule 2: Single tap -> Left Click
        val left = mapper.buildLeftClickFrames(0, 0.25f, 0.75f)
        assertEquals(3, left.size)
        assertEquals(PointerAction.MOVE, left[0].action)
        assertEquals(PointerAction.DOWN, left[1].action)
        assertEquals(MouseButton.LEFT, left[1].button)
        assertEquals(PointerAction.UP, left[2].action)

        // Rule 3: Long press -> Right Click
        val right = mapper.buildRightClickFrames(0, 0.8f, 0.2f)
        assertEquals(3, right.size)
        assertEquals(MouseButton.RIGHT, right[1].button)
        assertEquals(MouseButton.RIGHT, right[2].button)

        // Rule 5: Two-finger vertical swipe -> Mouse Wheel
        val wheel = mapper.buildWheelFrame(0, -48f)
        assertEquals(PointerAction.WHEEL, wheel.action)
        assertEquals((-120).toShort(), wheel.wheelDelta)
    }

    @Test
    fun trackpadRelativeMovementAndClicksStayAnchoredToCursor() {
        val mapper = GestureMapper()
        val vp = mapper.computeViewportRect(1000f, 1000f, 1000, 1000)

        val move1 = mapper.buildRelativeMoveFrame(0, 100f, -50f, vp, sensitivity = 1.0f)
        assertEquals(0.6f, move1.normX, 0.001f)
        assertEquals(0.45f, move1.normY, 0.001f)

        val click = mapper.buildCurrentCursorLeftClickFrames(0)
        assertEquals(0.6f, click[1].normX, 0.001f)
        assertEquals(0.45f, click[1].normY, 0.001f)
        assertEquals(MouseButton.LEFT, click[1].button)

        val rightClick = mapper.buildCurrentCursorRightClickFrames(0)
        assertEquals(MouseButton.RIGHT, rightClick[1].button)
        assertEquals(0.6f, rightClick[1].normX, 0.001f)

        val downFrame = mapper.buildCurrentCursorLeftButtonStateFrame(0, true)
        assertEquals(PointerAction.DOWN, downFrame.action)
        assertEquals(MouseButton.LEFT, downFrame.button)
    }
}
