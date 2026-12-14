package com.agilecapsule.remotepc.input

import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import com.agilecapsule.remotepc.protocol.ControlCodec
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

class GamepadAndRelativeMouseTest {

    @Test
    fun gamepadFrameEncodesMatchingRustAbi() {
        val frame = ControlCodec.GamepadFrame(
            controllerIndex = 0,
            buttons = ControlCodec.GP_A or ControlCodec.GP_LB or ControlCodec.GP_RB or ControlCodec.GP_DPAD_UP,
            leftTrigger = 200,
            rightTrigger = 128,
            thumbLX = -16384,
            thumbLY = 32767,
            thumbRX = 4096,
            thumbRY = -32768,
            seq = 99
        )
        val bytes = frame.encode()
        assertEquals(16, bytes.size)
        val buf = ByteBuffer.wrap(bytes).order(ByteOrder.BIG_ENDIAN)
        assertEquals(0x03.toByte(), buf.get())
        assertEquals(0.toByte(), buf.get())
        assertEquals(0x1301.toShort(), buf.short)
        assertEquals(200.toByte(), buf.get())
        assertEquals(128.toByte(), buf.get())
        assertEquals((-16384).toShort(), buf.short)
        assertEquals(32767.toShort(), buf.short)
        assertEquals(4096.toShort(), buf.short)
        assertEquals((-32768).toShort(), buf.short)
        assertEquals(99.toShort(), buf.short)
    }

    @Test
    fun relativeGameMousePreservesNegativeAndLargePixelDeltas() {
        val mapper = GestureMapper()
        val f = mapper.buildGameRelativeMoveFrame(
            monitorIndex = 0,
            deltaXPx = -40f,
            deltaYPx = 22f,
            sensitivity = 1.5f
        )
        val encoded = f.encode()
        assertEquals(18, encoded.size)
        val buf = ByteBuffer.wrap(encoded).order(ByteOrder.BIG_ENDIAN)
        assertEquals(ControlCodec.POINTER_FRAME_MAGIC, buf.get())
        assertEquals(ControlCodec.PointerAction.RELATIVE_MOVE.code, buf.get())
        assertEquals(ControlCodec.MouseButton.NONE.code, buf.get())
        assertEquals(0.toByte(), buf.get())
        assertEquals(-60f, buf.float, 0.001f)
        assertEquals(33f, buf.float, 0.001f)
    }

    @Test
    fun stickDeadzoneAndSignMapping() {
        assertEquals(0.toShort(), GamepadInputTracker.axisToStickShort(0.05f))
        assertEquals(0.toShort(), GamepadInputTracker.axisToStickShort(-0.07f))
        assertEquals(32767.toShort(), GamepadInputTracker.axisToStickShort(1.0f))
        assertEquals((-32767).toShort(), GamepadInputTracker.axisToStickShort(-1.0f))
    }

    @Test
    fun horizontalWheelFrameEncodesHWheelAction() {
        val mapper = GestureMapper()
        val f = mapper.buildHWheelUnitsFrame(monitorIndex = 1, wheelDeltaUnits = 240)
        val encoded = f.encode()
        assertEquals(18, encoded.size)
        val buf = ByteBuffer.wrap(encoded).order(ByteOrder.BIG_ENDIAN)
        assertEquals(ControlCodec.POINTER_FRAME_MAGIC, buf.get())
        assertEquals(ControlCodec.PointerAction.HWHEEL.code, buf.get())
        assertEquals(ControlCodec.MouseButton.NONE.code, buf.get())
        assertEquals(1.toByte(), buf.get())
        buf.float
        buf.float
        assertEquals(240.toShort(), buf.short)
    }

    @Test
    fun externalMouseSourceDetectionMatchesMoonlightSources() {
        assertTrue(ExternalMouseHandler.isExternalMouseSource(InputDevice.SOURCE_MOUSE, MotionEvent.TOOL_TYPE_MOUSE))
        assertTrue(ExternalMouseHandler.isExternalMouseSource(InputDevice.SOURCE_MOUSE_RELATIVE, MotionEvent.TOOL_TYPE_MOUSE))
        assertTrue(ExternalMouseHandler.isExternalMouseSource(InputDevice.SOURCE_MOUSE_RELATIVE, null))
        assertTrue(ExternalMouseHandler.isExternalMouseSource(InputDevice.SOURCE_TOUCHPAD, MotionEvent.TOOL_TYPE_FINGER))
        assertTrue(ExternalMouseHandler.isExternalMouseSource(InputDevice.SOURCE_TRACKBALL, MotionEvent.TOOL_TYPE_UNKNOWN))
        assertTrue(ExternalMouseHandler.isExternalMouseSource(ExternalMouseHandler.SOURCE_SAMSUNG_DEX_MOUSE, MotionEvent.TOOL_TYPE_FINGER))
        assertFalse(ExternalMouseHandler.isExternalMouseSource(InputDevice.SOURCE_TOUCHSCREEN, MotionEvent.TOOL_TYPE_FINGER))
        assertFalse(ExternalMouseHandler.isExternalMouseSource(InputDevice.SOURCE_STYLUS, MotionEvent.TOOL_TYPE_STYLUS))
    }

    @Test
    fun rightClickSyntheticBackKeyIsInterceptedOnlyFromMouse() {
        assertTrue(ExternalMouseHandler.isMouseBackKeySource(KeyEvent.KEYCODE_BACK, InputDevice.SOURCE_MOUSE))
        assertTrue(ExternalMouseHandler.isMouseBackKeySource(KeyEvent.KEYCODE_BACK, InputDevice.SOURCE_MOUSE_RELATIVE))
        assertTrue(ExternalMouseHandler.isMouseBackKeySource(KeyEvent.KEYCODE_BACK, ExternalMouseHandler.SOURCE_SAMSUNG_DEX_MOUSE))
        assertFalse(ExternalMouseHandler.isMouseBackKeySource(KeyEvent.KEYCODE_BACK, InputDevice.SOURCE_KEYBOARD))
        assertFalse(ExternalMouseHandler.isMouseBackKeySource(KeyEvent.KEYCODE_A, InputDevice.SOURCE_MOUSE))
    }

    @Test
    fun physicalKeyboardFilterAcceptsUsbDeviceZeroAndRejectsSoftKeyboard() {
        assertTrue(
            ExternalMouseHandler.isPhysicalKeyboardEvent(
                keyCode = KeyEvent.KEYCODE_A,
                deviceId = 7,
                flags = 0,
                source = InputDevice.SOURCE_KEYBOARD
            )
        )
        assertTrue(
            ExternalMouseHandler.isPhysicalKeyboardEvent(
                keyCode = KeyEvent.KEYCODE_ENTER,
                deviceId = 0,
                flags = 0,
                source = InputDevice.SOURCE_KEYBOARD or InputDevice.SOURCE_DPAD
            )
        )
        assertFalse(
            ExternalMouseHandler.isPhysicalKeyboardEvent(
                keyCode = KeyEvent.KEYCODE_A,
                deviceId = android.view.KeyCharacterMap.VIRTUAL_KEYBOARD,
                flags = 0,
                source = InputDevice.SOURCE_KEYBOARD
            )
        )
        assertFalse(
            ExternalMouseHandler.isPhysicalKeyboardEvent(
                keyCode = KeyEvent.KEYCODE_A,
                deviceId = 7,
                flags = KeyEvent.FLAG_SOFT_KEYBOARD,
                source = InputDevice.SOURCE_KEYBOARD
            )
        )
        assertFalse(
            ExternalMouseHandler.isPhysicalKeyboardEvent(
                keyCode = KeyEvent.KEYCODE_VOLUME_UP,
                deviceId = 7,
                flags = 0,
                source = InputDevice.SOURCE_KEYBOARD
            )
        )
    }
}
