package com.agilecapsule.remotepc.protocol

import android.view.KeyEvent
import kotlinx.serialization.SerialName
import kotlinx.serialization.Serializable
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonElement
import java.nio.ByteBuffer
import java.nio.ByteOrder

object ControlCodec {
    const val POINTER_FRAME_MAGIC: Byte = 0x01
    const val POINTER_FRAME_LEN = 18
    const val KEY_FRAME_MAGIC: Byte = 0x02
    const val KEY_FRAME_LEN = 8
    const val GAMEPAD_FRAME_MAGIC: Byte = 0x03
    const val GAMEPAD_FRAME_LEN = 16
    const val CURSOR_FRAME_MAGIC: Byte = 0x04
    const val CURSOR_FRAME_LEN = 12

    // XUSB_BUTTON compatible bitmask matching Windows ViGEmBus Xbox 360 reports
    const val GP_DPAD_UP = 0x0001
    const val GP_DPAD_DOWN = 0x0002
    const val GP_DPAD_LEFT = 0x0004
    const val GP_DPAD_RIGHT = 0x0008
    const val GP_START = 0x0010
    const val GP_BACK = 0x0020
    const val GP_LEFT_THUMB = 0x0040
    const val GP_RIGHT_THUMB = 0x0080
    const val GP_LB = 0x0100
    const val GP_RB = 0x0200
    const val GP_GUIDE = 0x0400
    const val GP_A = 0x1000
    const val GP_B = 0x2000
    const val GP_X = 0x4000
    const val GP_Y = 0x8000

    const val MOD_CTRL: Int = 0x01
    const val MOD_SHIFT: Int = 0x02
    const val MOD_ALT: Int = 0x04
    const val MOD_WIN: Int = 0x08

    val json = Json {
        ignoreUnknownKeys = true
        encodeDefaults = true
    }

    enum class PointerAction(val code: Byte) {
        MOVE(0),
        DOWN(1),
        UP(2),
        WHEEL(3),
        HWHEEL(4),
        RELATIVE_MOVE(5),
        RELATIVE_DOWN(6),
        RELATIVE_UP(7)
    }

    enum class MouseButton(val code: Byte) {
        NONE(0),
        LEFT(1),
        RIGHT(2),
        MIDDLE(3),
        X1(4),
        X2(5)
    }

    data class PointerFrame(
        val action: PointerAction,
        val button: MouseButton,
        val monitorIndex: Int,
        val normX: Float,
        val normY: Float,
        val wheelDelta: Short = 0,
        val clientSeq: Int
    ) {
        fun encode(): ByteArray {
            val buf = ByteBuffer.allocate(POINTER_FRAME_LEN).order(ByteOrder.BIG_ENDIAN)
            val isRelative = action == PointerAction.RELATIVE_MOVE
            buf.put(POINTER_FRAME_MAGIC)
            buf.put(action.code)
            buf.put(button.code)
            buf.put(monitorIndex.toByte())
            buf.putFloat(if (isRelative) normX else normX.coerceIn(0f, 1f))
            buf.putFloat(if (isRelative) normY else normY.coerceIn(0f, 1f))
            buf.putShort(wheelDelta)
            buf.putInt(clientSeq)
            return buf.array()
        }
    }

    /**
     * Compact 16-byte Xbox 360 gamepad state frame matching Rust `pc-core::protocol::GamepadFrame`.
     */
    data class GamepadFrame(
        val controllerIndex: Int = 0,
        val buttons: Int = 0,
        val leftTrigger: Int = 0,
        val rightTrigger: Int = 0,
        val thumbLX: Short = 0,
        val thumbLY: Short = 0,
        val thumbRX: Short = 0,
        val thumbRY: Short = 0,
        val seq: Int = 0
    ) {
        fun encode(): ByteArray {
            val buf = ByteBuffer.allocate(GAMEPAD_FRAME_LEN).order(ByteOrder.BIG_ENDIAN)
            buf.put(GAMEPAD_FRAME_MAGIC)
            buf.put(controllerIndex.toByte())
            buf.putShort(buttons.toShort())
            buf.put(leftTrigger.coerceIn(0, 255).toByte())
            buf.put(rightTrigger.coerceIn(0, 255).toByte())
            buf.putShort(thumbLX)
            buf.putShort(thumbLY)
            buf.putShort(thumbRX)
            buf.putShort(thumbRY)
            buf.putShort(seq.toShort())
            return buf.array()
        }
    }

    /**
     * Compact 8-byte binary keyboard event frame matching Rust `pc-core::protocol::BinaryKeyFrame`.
     */
    data class BinaryKeyFrame(
        val isDown: Boolean,
        val isExtended: Boolean = false,
        val modifiersMask: Int = 0,
        val vkCode: Int,
        val scanCode: Int = 0
    ) {
        fun encode(): ByteArray {
            val buf = ByteBuffer.allocate(KEY_FRAME_LEN).order(ByteOrder.BIG_ENDIAN)
            buf.put(KEY_FRAME_MAGIC)
            buf.put(if (isDown) 1.toByte() else 0.toByte())
            buf.put(if (isExtended) 1.toByte() else 0.toByte())
            buf.put(modifiersMask.toByte())
            buf.putShort(vkCode.toShort())
            buf.putShort(scanCode.toShort())
            return buf.array()
        }
    }

    data class CursorStateFrame(
        val visible: Boolean,
        val kind: Int,
        val monitorIndex: Int,
        val normX: Float,
        val normY: Float
    )

    fun decodeCursorState(raw: ByteArray): CursorStateFrame? {
        if (raw.size != CURSOR_FRAME_LEN || raw[0] != CURSOR_FRAME_MAGIC) return null
        val buf = ByteBuffer.wrap(raw).order(ByteOrder.BIG_ENDIAN)
        buf.get() // magic
        val visible = buf.get().toInt() != 0
        val kind = buf.get().toInt() and 0xFF
        val monitorIndex = buf.get().toInt() and 0xFF
        val normX = buf.float.coerceIn(0f, 1f)
        val normY = buf.float.coerceIn(0f, 1f)
        return CursorStateFrame(visible, kind, monitorIndex, normX, normY)
    }

    /**
     * Maps ASCII character to Windows Virtual-Key code + whether Shift is required.
     */
    fun charToWindowsVk(ch: Char): Pair<Int, Boolean>? = when (ch) {
        in 'a'..'z' -> (0x41 + (ch - 'a')) to false
        in 'A'..'Z' -> (0x41 + (ch - 'A')) to true
        in '0'..'9' -> (0x30 + (ch - '0')) to false
        ' ' -> 0x20 to false
        '\n', '\r' -> 0x0D to false
        '\t' -> 0x09 to false
        '.' -> 0xBE to false
        ',' -> 0xBC to false
        '-' -> 0xBD to false
        '_' -> 0xBD to true
        '=' -> 0xBB to false
        '+' -> 0xBB to true
        '/' -> 0xBF to false
        '?' -> 0xBF to true
        ';' -> 0xBA to false
        ':' -> 0xBA to true
        '!' -> 0x31 to true
        '@' -> 0x32 to true
        '#' -> 0x33 to true
        '$' -> 0x34 to true
        '%' -> 0x35 to true
        '^' -> 0x36 to true
        '&' -> 0x37 to true
        '*' -> 0x38 to true
        '(' -> 0x39 to true
        ')' -> 0x30 to true
        else -> null
    }

    /**
     * Maps Android [KeyEvent] keyCode + modifier meta state to `(vkCode, isExtended, modifiersMask)`.
     * Pass `includeModifierMask = false` for physical keyboards where modifier keys emit their own
     * discrete key down/up events.
     */
    fun androidKeyToWindowsVk(
        event: KeyEvent,
        includeModifierMask: Boolean = true
    ): Triple<Int, Boolean, Int>? {
        val code = event.keyCode
        val baseMod = if (!includeModifierMask) {
            0
        } else {
            (if (event.isCtrlPressed) MOD_CTRL else 0) or
                (if (event.isShiftPressed) MOD_SHIFT else 0) or
                (if (event.isAltPressed) MOD_ALT else 0) or
                (if (event.isMetaPressed) MOD_WIN else 0)
        }

        return when (code) {
            KeyEvent.KEYCODE_DEL -> Triple(0x08, false, baseMod)
            KeyEvent.KEYCODE_FORWARD_DEL -> Triple(0x2E, true, baseMod)
            KeyEvent.KEYCODE_ENTER, KeyEvent.KEYCODE_NUMPAD_ENTER ->
                Triple(0x0D, code == KeyEvent.KEYCODE_NUMPAD_ENTER, baseMod)
            KeyEvent.KEYCODE_TAB -> Triple(0x09, false, baseMod)
            KeyEvent.KEYCODE_ESCAPE -> Triple(0x1B, false, baseMod)
            KeyEvent.KEYCODE_SPACE -> Triple(0x20, false, baseMod)
            KeyEvent.KEYCODE_DPAD_LEFT -> Triple(0x25, true, baseMod)
            KeyEvent.KEYCODE_DPAD_UP -> Triple(0x26, true, baseMod)
            KeyEvent.KEYCODE_DPAD_RIGHT -> Triple(0x27, true, baseMod)
            KeyEvent.KEYCODE_DPAD_DOWN -> Triple(0x28, true, baseMod)
            KeyEvent.KEYCODE_MOVE_HOME -> Triple(0x24, true, baseMod)
            KeyEvent.KEYCODE_MOVE_END -> Triple(0x23, true, baseMod)
            KeyEvent.KEYCODE_PAGE_UP -> Triple(0x21, true, baseMod)
            KeyEvent.KEYCODE_PAGE_DOWN -> Triple(0x22, true, baseMod)
            KeyEvent.KEYCODE_INSERT -> Triple(0x2D, true, baseMod)
            KeyEvent.KEYCODE_SYSRQ -> Triple(0x2C, true, baseMod)
            KeyEvent.KEYCODE_SCROLL_LOCK -> Triple(0x91, false, baseMod)
            KeyEvent.KEYCODE_BREAK -> Triple(0x13, false, baseMod)
            KeyEvent.KEYCODE_MENU -> Triple(0x5D, true, baseMod)
            KeyEvent.KEYCODE_CAPS_LOCK -> Triple(0x14, false, baseMod)
            KeyEvent.KEYCODE_NUM_LOCK -> Triple(0x90, true, baseMod)
            KeyEvent.KEYCODE_SHIFT_LEFT -> Triple(0xA0, false, 0)
            KeyEvent.KEYCODE_SHIFT_RIGHT -> Triple(0xA1, false, 0)
            KeyEvent.KEYCODE_CTRL_LEFT -> Triple(0xA2, false, 0)
            KeyEvent.KEYCODE_CTRL_RIGHT -> Triple(0xA3, true, 0)
            KeyEvent.KEYCODE_ALT_LEFT -> Triple(0xA4, false, 0)
            KeyEvent.KEYCODE_ALT_RIGHT -> Triple(0xA5, true, 0)
            KeyEvent.KEYCODE_META_LEFT -> Triple(0x5B, true, 0)
            KeyEvent.KEYCODE_META_RIGHT -> Triple(0x5C, true, 0)
            in KeyEvent.KEYCODE_A..KeyEvent.KEYCODE_Z ->
                Triple(0x41 + (code - KeyEvent.KEYCODE_A), false, baseMod)
            in KeyEvent.KEYCODE_0..KeyEvent.KEYCODE_9 ->
                Triple(0x30 + (code - KeyEvent.KEYCODE_0), false, baseMod)
            in KeyEvent.KEYCODE_F1..KeyEvent.KEYCODE_F12 ->
                Triple(0x70 + (code - KeyEvent.KEYCODE_F1), false, baseMod)
            in KeyEvent.KEYCODE_NUMPAD_0..KeyEvent.KEYCODE_NUMPAD_9 ->
                Triple(0x60 + (code - KeyEvent.KEYCODE_NUMPAD_0), false, baseMod)
            KeyEvent.KEYCODE_NUMPAD_MULTIPLY -> Triple(0x6A, false, baseMod)
            KeyEvent.KEYCODE_NUMPAD_ADD -> Triple(0x6B, false, baseMod)
            KeyEvent.KEYCODE_NUMPAD_SUBTRACT -> Triple(0x6D, false, baseMod)
            KeyEvent.KEYCODE_NUMPAD_DOT -> Triple(0x6E, false, baseMod)
            KeyEvent.KEYCODE_NUMPAD_DIVIDE -> Triple(0x6F, true, baseMod)
            KeyEvent.KEYCODE_NUMPAD_COMMA -> Triple(0xBC, false, baseMod)
            KeyEvent.KEYCODE_NUMPAD_EQUALS -> Triple(0xBB, false, baseMod)
            KeyEvent.KEYCODE_NUMPAD_LEFT_PAREN -> Triple(0x39, false, baseMod or MOD_SHIFT)
            KeyEvent.KEYCODE_NUMPAD_RIGHT_PAREN -> Triple(0x30, false, baseMod or MOD_SHIFT)
            KeyEvent.KEYCODE_MINUS -> Triple(0xBD, false, baseMod)
            KeyEvent.KEYCODE_EQUALS -> Triple(0xBB, false, baseMod)
            KeyEvent.KEYCODE_LEFT_BRACKET -> Triple(0xDB, false, baseMod)
            KeyEvent.KEYCODE_RIGHT_BRACKET -> Triple(0xDD, false, baseMod)
            KeyEvent.KEYCODE_BACKSLASH -> Triple(0xDC, false, baseMod)
            KeyEvent.KEYCODE_SEMICOLON -> Triple(0xBA, false, baseMod)
            KeyEvent.KEYCODE_APOSTROPHE -> Triple(0xDE, false, baseMod)
            KeyEvent.KEYCODE_GRAVE -> Triple(0xC0, false, baseMod)
            KeyEvent.KEYCODE_COMMA -> Triple(0xBC, false, baseMod)
            KeyEvent.KEYCODE_PERIOD -> Triple(0xBE, false, baseMod)
            KeyEvent.KEYCODE_SLASH -> Triple(0xBF, false, baseMod)
            KeyEvent.KEYCODE_AT -> Triple(0x32, false, baseMod or MOD_SHIFT)
            KeyEvent.KEYCODE_POUND -> Triple(0x33, false, baseMod or MOD_SHIFT)
            KeyEvent.KEYCODE_STAR -> Triple(0x38, false, baseMod or MOD_SHIFT)
            KeyEvent.KEYCODE_PLUS -> Triple(0xBB, false, baseMod or MOD_SHIFT)
            else -> linuxScanCodeToWindowsVk(event.scanCode)?.let { (vk, ext) ->
                Triple(vk, ext, baseMod)
            }
        }
    }

    /**
     * Fallback Linux evdev keycode (`KeyEvent.scanCode`) -> `(vkCode, isExtended)` mapping for
     * USB/OTG keyboards whose keys emit `KEYCODE_UNKNOWN` or vendor-specific Android keycodes.
     */
    internal fun linuxScanCodeToWindowsVk(scanCode: Int): Pair<Int, Boolean>? = when (scanCode) {
        1 -> 0x1B to false      // KEY_ESC
        12 -> 0xBD to false     // KEY_MINUS
        13 -> 0xBB to false     // KEY_EQUAL
        14 -> 0x08 to false     // KEY_BACKSPACE
        15 -> 0x09 to false     // KEY_TAB
        26 -> 0xDB to false     // KEY_LEFTBRACE
        27 -> 0xDD to false     // KEY_RIGHTBRACE
        28 -> 0x0D to false     // KEY_ENTER
        29 -> 0xA2 to false     // KEY_LEFTCTRL
        39 -> 0xBA to false     // KEY_SEMICOLON
        40 -> 0xDE to false     // KEY_APOSTROPHE
        41 -> 0xC0 to false     // KEY_GRAVE
        42 -> 0xA0 to false     // KEY_LEFTSHIFT
        43 -> 0xDC to false     // KEY_BACKSLASH
        51 -> 0xBC to false     // KEY_COMMA
        52 -> 0xBE to false     // KEY_DOT
        53 -> 0xBF to false     // KEY_SLASH
        54 -> 0xA1 to false     // KEY_RIGHTSHIFT
        55 -> 0x6A to false     // KEY_KPASTERISK
        56 -> 0xA4 to false     // KEY_LEFTALT
        57 -> 0x20 to false     // KEY_SPACE
        58 -> 0x14 to false     // KEY_CAPSLOCK
        in 59..68 -> (0x70 + (scanCode - 59)) to false // KEY_F1..KEY_F10
        69 -> 0x90 to true      // KEY_NUMLOCK
        70 -> 0x91 to false     // KEY_SCROLLLOCK
        87 -> 0x7A to false     // KEY_F11
        88 -> 0x7B to false     // KEY_F12
        96 -> 0x0D to true      // KEY_KPENTER
        97 -> 0xA3 to true      // KEY_RIGHTCTRL
        98 -> 0x6F to true      // KEY_KPSLASH
        99 -> 0x2C to true      // KEY_SYSRQ (PrintScreen)
        100 -> 0xA5 to true     // KEY_RIGHTALT
        102 -> 0x24 to true     // KEY_HOME
        103 -> 0x26 to true     // KEY_UP
        104 -> 0x21 to true     // KEY_PAGEUP
        105 -> 0x25 to true     // KEY_LEFT
        106 -> 0x27 to true     // KEY_RIGHT
        107 -> 0x23 to true     // KEY_END
        108 -> 0x28 to true     // KEY_DOWN
        109 -> 0x22 to true     // KEY_PAGEDOWN
        110 -> 0x2D to true     // KEY_INSERT
        111 -> 0x2E to true     // KEY_DELETE
        119 -> 0x13 to false    // KEY_PAUSE
        125 -> 0x5B to true     // KEY_LEFTMETA
        126 -> 0x5C to true     // KEY_RIGHTMETA
        127 -> 0x5D to true     // KEY_COMPOSE (Menu)
        else -> null
    }

    @Serializable
    data class ControlEnvelope(
        val op: String,
        val seq: Long = 0L,
        val data: JsonElement
    )

    @Serializable
    data class RectDto(val x: Int, val y: Int, val w: Int, val h: Int)

    @Serializable
    data class MonitorDto(
        val index: Int,
        val name: String,
        @SerialName("is_primary") val isPrimary: Boolean,
        @SerialName("is_virtual") val isVirtual: Boolean = false,
        @SerialName("phys_rect") val physRect: RectDto,
        @SerialName("scale_factor") val scaleFactor: Float,
        @SerialName("stream_w") val streamW: Int,
        @SerialName("stream_h") val streamH: Int
    )

    @Serializable
    data class DisplayTopologyDto(
        @SerialName("active_monitor") val activeMonitor: Int,
        @SerialName("virtual_rect") val virtualRect: RectDto,
        val monitors: List<MonitorDto>,
        @SerialName("vdd_installed") val vddInstalled: Boolean = false,
        @SerialName("max_virtual_displays") val maxVirtualDisplays: Int = 3
    )

    @Serializable
    data class StreamConfigDto(
        @SerialName("max_width") val maxWidth: Int,
        @SerialName("max_height") val maxHeight: Int,
        @SerialName("target_fps") val targetFps: Int,
        @SerialName("max_bitrate_kbps") val maxBitrateKbps: Int,
        @SerialName("codec_pref") val codecPref: String = "AUTO",
        @SerialName("apply_display_mode") val applyDisplayMode: Boolean = false
    )

    @Serializable
    data class PowerActionDto(val action: String, val force: Boolean = false)

    @Serializable
    data class ClipboardSyncDto(
        val mime: String = "TEXT_PLAIN",
        @SerialName("utf8_text") val utf8Text: String,
        @SerialName("hash_sha256") val hashSha256: String
    )

    @Serializable
    data class ShortcutActionDto(val preset: String)

    @Serializable
    data class TextInputDto(val text: String)

    @Serializable
    data class SwitchMonitorDto(@SerialName("monitor_index") val monitorIndex: Int)

    @Serializable
    data class RequestKeyframeDto(val reason: String)

    @Serializable
    data class AndroidActionDto(val action: String)

    @Serializable
    data class ClientStatsDto(
        @SerialName("rtt_ms") val rttMs: Int,
        @SerialName("loss_pct") val lossPct: Float,
        @SerialName("decode_fps") val decodeFps: Float,
        @SerialName("bitrate_kbps") val bitrateKbps: Int,
        /** 抖动缓冲实测平均延迟（毫秒）：包到达到交给解码器之间在缓冲里待了多久 */
        @SerialName("jb_delay_ms") val jbDelayMs: Int = 0,
        /** 单帧解码耗时（毫秒，窗口平均值） */
        @SerialName("decode_ms") val decodeMs: Int = 0,
        /** 窗口内被丢弃的帧数（解码器/渲染跟不上或缓冲溢出） */
        @SerialName("frames_dropped") val framesDropped: Int = 0,
        /** RTP 包到达间隔抖动（毫秒，RFC3550 jitter）：反映下行包到达节奏是否平顺 */
        @SerialName("jitter_ms") val jitterMs: Int = 0,
        /** 窗口内从抖动缓冲送出交给解码器的帧数 */
        @SerialName("frames_emitted") val framesEmitted: Int = 0,
        /** 窗口内成功解码的帧数 */
        @SerialName("frames_decoded") val framesDecoded: Int = 0,
        /** jb 目标播放延迟（毫秒）：接收端为自己设定的缓冲目标 */
        @SerialName("jb_target_ms") val jbTargetMs: Int = 0,
        /** jb 当前最小缓冲延迟（毫秒） */
        @SerialName("jb_min_ms") val jbMinMs: Int = 0,
        /** 窗口内 jb 被冲刷（flush）的次数 */
        @SerialName("jb_flush") val jbFlush: Int = 0
    )

    @Serializable
    data class HostTelemetryDto(
        @SerialName("locked_or_uac") val lockedOrUac: Boolean = false,
        @SerialName("capture_backend") val captureBackend: String = "",
        @SerialName("encoder_backend") val encoderBackend: String = "",
        @SerialName("compose_cursor") val composeCursor: Boolean = false
    )

    @Serializable
    data class CreateVirtualDisplayDto(
        val width: Int,
        val height: Int,
        val fps: Int,
        @SerialName("auto_switch") val autoSwitch: Boolean = true
    )

    @Serializable
    data class RemoveVirtualDisplayDto(
        @SerialName("monitor_index") val monitorIndex: Int
    )

    @Serializable
    data class VirtualDisplayNoticeDto(
        val ok: Boolean = true,
        val message: String = ""
    )

    @Serializable
    data class GamepadRumbleDto(
        @SerialName("controller_index") val controllerIndex: Int = 0,
        @SerialName("large_motor") val largeMotor: Int = 0,
        @SerialName("small_motor") val smallMotor: Int = 0
    )

    @Serializable
    data class GamepadStatusDto(
        val available: Boolean = false,
        val backend: String = "",
        val message: String = ""
    )

    @Serializable
    data class GamepadEnableDto(
        val enabled: Boolean = true
    )

    fun encodeGamepadEnable(seq: Long, enabled: Boolean): String {
        val data = json.encodeToJsonElement(
            GamepadEnableDto.serializer(),
            GamepadEnableDto(enabled)
        )
        return json.encodeToString(ControlEnvelope("gamepad_enable", seq, data))
    }

    fun encodeClientStats(
        seq: Long,
        rttMs: Int,
        lossPct: Float,
        decodeFps: Float,
        bitrateKbps: Int,
        jbDelayMs: Int = 0,
        decodeMs: Int = 0,
        framesDropped: Int = 0,
        jitterMs: Int = 0,
        framesEmitted: Int = 0,
        framesDecoded: Int = 0,
        jbTargetMs: Int = 0,
        jbMinMs: Int = 0,
        jbFlush: Int = 0
    ): String {
        val data = json.encodeToJsonElement(
            ClientStatsDto.serializer(),
            ClientStatsDto(
                rttMs, lossPct, decodeFps, bitrateKbps, jbDelayMs, decodeMs, framesDropped,
                jitterMs, framesEmitted, framesDecoded, jbTargetMs, jbMinMs, jbFlush
            )
        )
        return json.encodeToString(ControlEnvelope("client_stats", seq, data))
    }

    fun encodeStreamConfig(
        seq: Long,
        maxWidth: Int,
        maxHeight: Int,
        targetFps: Int,
        maxBitrateKbps: Int,
        codecPref: String = "AUTO",
        applyDisplayMode: Boolean = false
    ): String {
        val data = json.encodeToJsonElement(
            StreamConfigDto.serializer(),
            StreamConfigDto(maxWidth, maxHeight, targetFps, maxBitrateKbps, codecPref, applyDisplayMode)
        )
        return json.encodeToString(ControlEnvelope("stream_config", seq, data))
    }

    fun encodePowerAction(seq: Long, action: String, force: Boolean = false): String {
        val data = json.encodeToJsonElement(PowerActionDto.serializer(), PowerActionDto(action, force))
        return json.encodeToString(ControlEnvelope("power_action", seq, data))
    }

    fun encodeClipboardSync(seq: Long, text: String, sha256Hex: String): String {
        val data = json.encodeToJsonElement(
            ClipboardSyncDto.serializer(),
            ClipboardSyncDto(utf8Text = text, hashSha256 = sha256Hex)
        )
        return json.encodeToString(ControlEnvelope("clipboard_sync", seq, data))
    }

    fun encodeShortcut(seq: Long, preset: String): String {
        val data = json.encodeToJsonElement(ShortcutActionDto.serializer(), ShortcutActionDto(preset))
        return json.encodeToString(ControlEnvelope("shortcut_action", seq, data))
    }

    fun encodeTextInput(seq: Long, text: String): String {
        val data = json.encodeToJsonElement(TextInputDto.serializer(), TextInputDto(text))
        return json.encodeToString(ControlEnvelope("text_input", seq, data))
    }

    fun encodeSwitchMonitor(seq: Long, monitorIndex: Int): String {
        val data = json.encodeToJsonElement(
            SwitchMonitorDto.serializer(),
            SwitchMonitorDto(monitorIndex)
        )
        return json.encodeToString(ControlEnvelope("switch_monitor", seq, data))
    }

    fun encodeCreateVirtualDisplay(
        seq: Long,
        width: Int,
        height: Int,
        fps: Int,
        autoSwitch: Boolean = true
    ): String {
        val data = json.encodeToJsonElement(
            CreateVirtualDisplayDto.serializer(),
            CreateVirtualDisplayDto(width, height, fps, autoSwitch)
        )
        return json.encodeToString(ControlEnvelope("create_virtual_display", seq, data))
    }

    fun encodeRemoveVirtualDisplay(seq: Long, monitorIndex: Int): String {
        val data = json.encodeToJsonElement(
            RemoveVirtualDisplayDto.serializer(),
            RemoveVirtualDisplayDto(monitorIndex)
        )
        return json.encodeToString(ControlEnvelope("remove_virtual_display", seq, data))
    }

    fun encodeRequestKeyframe(seq: Long, reason: String): String {
        val data = json.encodeToJsonElement(
            RequestKeyframeDto.serializer(),
            RequestKeyframeDto(reason)
        )
        return json.encodeToString(ControlEnvelope("request_keyframe", seq, data))
    }

    fun encodeAndroidAction(seq: Long, action: String): String {
        val data = json.encodeToJsonElement(
            AndroidActionDto.serializer(),
            AndroidActionDto(action)
        )
        return json.encodeToString(ControlEnvelope("android_action", seq, data))
    }
}
