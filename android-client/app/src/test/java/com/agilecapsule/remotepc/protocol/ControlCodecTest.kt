package com.agilecapsule.remotepc.protocol

import com.agilecapsule.remotepc.protocol.ControlCodec.BinaryKeyFrame
import com.agilecapsule.remotepc.protocol.ControlCodec.MouseButton
import com.agilecapsule.remotepc.protocol.ControlCodec.PointerAction
import com.agilecapsule.remotepc.protocol.ControlCodec.PointerFrame
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test
import java.nio.ByteBuffer
import java.nio.ByteOrder

class ControlCodecTest {
    @Test
    fun pointerFrameMatchesRust18ByteLayout() {
        val frame = PointerFrame(
            action = PointerAction.DOWN,
            button = MouseButton.LEFT,
            monitorIndex = 1,
            normX = 0.75f,
            normY = 0.25f,
            wheelDelta = -120,
            clientSeq = 42
        )
        val encoded = frame.encode()
        assertEquals(18, encoded.size)

        val buf = ByteBuffer.wrap(encoded).order(ByteOrder.BIG_ENDIAN)
        assertEquals(0x01.toByte(), buf.get())
        assertEquals(1.toByte(), buf.get())
        assertEquals(1.toByte(), buf.get())
        assertEquals(1.toByte(), buf.get())
        assertEquals(0.75f, buf.getFloat(), 0.0001f)
        assertEquals(0.25f, buf.getFloat(), 0.0001f)
        assertEquals((-120).toShort(), buf.getShort())
        assertEquals(42, buf.getInt())

        assertArrayEquals(
            byteArrayOf(
                0x01, 0x01, 0x01, 0x01,
                0x3F, 0x40, 0x00, 0x00,
                0x3E, 0x80.toByte(), 0x00, 0x00,
                0xFF.toByte(), 0x88.toByte(),
                0x00, 0x00, 0x00, 0x2A
            ),
            encoded
        )
    }

    @Test
    fun binaryKeyFrameMatchesRust8ByteLayoutAndCharMapping() {
        val kf = BinaryKeyFrame(
            isDown = true,
            isExtended = false,
            modifiersMask = ControlCodec.MOD_CTRL or ControlCodec.MOD_SHIFT,
            vkCode = 0x43, // 'C'
            scanCode = 0x2E
        )
        val encoded = kf.encode()
        assertEquals(8, encoded.size)
        assertArrayEquals(
            byteArrayOf(0x02, 0x01, 0x00, 0x03, 0x00, 0x43, 0x00, 0x2E),
            encoded
        )

        assertEquals(0x41 to false, ControlCodec.charToWindowsVk('a'))
        assertEquals(0x41 to true, ControlCodec.charToWindowsVk('A'))
        assertEquals(0x20 to false, ControlCodec.charToWindowsVk(' '))
        assertEquals(0x1B to false, ControlCodec.linuxScanCodeToWindowsVk(1))
        assertEquals(0x0D to false, ControlCodec.linuxScanCodeToWindowsVk(28))
        assertEquals(0x25 to true, ControlCodec.linuxScanCodeToWindowsVk(105))
        assertEquals(0x5B to true, ControlCodec.linuxScanCodeToWindowsVk(125))
    }

    @Test
    fun cursorStateFrameDecodesMatchingRust12ByteLayout() {
        val raw = ByteBuffer.allocate(ControlCodec.CURSOR_FRAME_LEN).order(ByteOrder.BIG_ENDIAN).apply {
            put(ControlCodec.CURSOR_FRAME_MAGIC)
            put(1.toByte())
            put(11.toByte())
            put(1.toByte())
            putFloat(0.375f)
            putFloat(0.625f)
        }.array()
        val parsed = ControlCodec.decodeCursorState(raw)!!
        assertEquals(true, parsed.visible)
        assertEquals(11, parsed.kind)
        assertEquals(1, parsed.monitorIndex)
        assertEquals(0.375f, parsed.normX, 0.0001f)
        assertEquals(0.625f, parsed.normY, 0.0001f)
    }
}
