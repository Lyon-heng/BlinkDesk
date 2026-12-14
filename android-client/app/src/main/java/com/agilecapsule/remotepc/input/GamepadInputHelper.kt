package com.agilecapsule.remotepc.input

import android.content.Context
import android.os.Build
import android.os.VibrationEffect
import android.os.Vibrator
import android.os.VibratorManager
import android.view.InputDevice
import android.view.KeyEvent
import android.view.MotionEvent
import com.agilecapsule.remotepc.protocol.ControlCodec
import kotlin.math.abs
import kotlin.math.roundToInt

/**
 * Translates physical Android controller KeyEvent / MotionEvent inputs into Xbox 360-compatible
 * [ControlCodec.GamepadFrame] payloads and routes host rumble feedback to controller/phone haptics.
 */
class GamepadInputTracker {
    private var keyButtonsMask: Int = 0
    private var hatButtonsMask: Int = 0
    private var digitalLt: Boolean = false
    private var digitalRt: Boolean = false
    private var analogLt: Int = 0
    private var analogRt: Int = 0
    private var lx: Short = 0
    private var ly: Short = 0
    private var rx: Short = 0
    private var ry: Short = 0

    fun currentFrame(seq: Int): ControlCodec.GamepadFrame =
        ControlCodec.GamepadFrame(
            controllerIndex = 0,
            buttons = keyButtonsMask or hatButtonsMask,
            leftTrigger = if (digitalLt) 255 else analogLt,
            rightTrigger = if (digitalRt) 255 else analogRt,
            thumbLX = lx,
            thumbLY = ly,
            thumbRX = rx,
            thumbRY = ry,
            seq = seq
        )

    fun handleKeyEvent(event: KeyEvent): Boolean {
        val hasPadSource =
            (event.source and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
                (event.source and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
        val hasDpadSource = (event.source and InputDevice.SOURCE_DPAD) == InputDevice.SOURCE_DPAD
        val isAlphabeticKeyboard =
            (event.source and InputDevice.SOURCE_KEYBOARD) == InputDevice.SOURCE_KEYBOARD &&
                event.device?.keyboardType == InputDevice.KEYBOARD_TYPE_ALPHABETIC
        val isGamepadSource = hasPadSource || (hasDpadSource && !isAlphabeticKeyboard)
        if (!isGamepadSource) return false

        val isDown = event.action == KeyEvent.ACTION_DOWN
        if (event.action != KeyEvent.ACTION_DOWN && event.action != KeyEvent.ACTION_UP) {
            return false
        }

        val bit = when (event.keyCode) {
            KeyEvent.KEYCODE_BUTTON_A -> ControlCodec.GP_A
            KeyEvent.KEYCODE_BUTTON_B -> ControlCodec.GP_B
            KeyEvent.KEYCODE_BUTTON_X -> ControlCodec.GP_X
            KeyEvent.KEYCODE_BUTTON_Y -> ControlCodec.GP_Y
            KeyEvent.KEYCODE_BUTTON_L1 -> ControlCodec.GP_LB
            KeyEvent.KEYCODE_BUTTON_R1 -> ControlCodec.GP_RB
            KeyEvent.KEYCODE_BUTTON_START -> ControlCodec.GP_START
            KeyEvent.KEYCODE_BUTTON_SELECT -> ControlCodec.GP_BACK
            KeyEvent.KEYCODE_BUTTON_THUMBL -> ControlCodec.GP_LEFT_THUMB
            KeyEvent.KEYCODE_BUTTON_THUMBR -> ControlCodec.GP_RIGHT_THUMB
            KeyEvent.KEYCODE_BUTTON_MODE -> ControlCodec.GP_GUIDE
            KeyEvent.KEYCODE_DPAD_UP -> ControlCodec.GP_DPAD_UP
            KeyEvent.KEYCODE_DPAD_DOWN -> ControlCodec.GP_DPAD_DOWN
            KeyEvent.KEYCODE_DPAD_LEFT -> ControlCodec.GP_DPAD_LEFT
            KeyEvent.KEYCODE_DPAD_RIGHT -> ControlCodec.GP_DPAD_RIGHT
            KeyEvent.KEYCODE_BUTTON_L2 -> {
                digitalLt = isDown
                return true
            }
            KeyEvent.KEYCODE_BUTTON_R2 -> {
                digitalRt = isDown
                return true
            }
            else -> return false
        }

        keyButtonsMask = if (isDown) keyButtonsMask or bit else keyButtonsMask and bit.inv()
        return true
    }

    fun handleGenericMotion(event: MotionEvent): Boolean {
        val isJoystick =
            (event.source and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK ||
                (event.source and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD
        if (!isJoystick || event.action != MotionEvent.ACTION_MOVE) return false

        val hatX = event.getAxisValue(MotionEvent.AXIS_HAT_X)
        val hatY = event.getAxisValue(MotionEvent.AXIS_HAT_Y)
        hatButtonsMask =
            (if (hatX < -0.5f) ControlCodec.GP_DPAD_LEFT else 0) or
                (if (hatX > 0.5f) ControlCodec.GP_DPAD_RIGHT else 0) or
                (if (hatY < -0.5f) ControlCodec.GP_DPAD_UP else 0) or
                (if (hatY > 0.5f) ControlCodec.GP_DPAD_DOWN else 0)

        val lTrig = maxOf(
            event.getAxisValue(MotionEvent.AXIS_LTRIGGER),
            event.getAxisValue(MotionEvent.AXIS_BRAKE)
        ).coerceIn(0f, 1f)
        val rTrig = maxOf(
            event.getAxisValue(MotionEvent.AXIS_RTRIGGER),
            event.getAxisValue(MotionEvent.AXIS_GAS)
        ).coerceIn(0f, 1f)
        analogLt = (lTrig * 255f).roundToInt().coerceIn(0, 255)
        analogRt = (rTrig * 255f).roundToInt().coerceIn(0, 255)

        // Android joystick Y axis is -1.0 up / +1.0 down; Xbox 360 expects +32767 up / -32768 down
        lx = axisToStickShort(event.getAxisValue(MotionEvent.AXIS_X))
        ly = axisToStickShort(-event.getAxisValue(MotionEvent.AXIS_Y))
        // 多数 Xbox 兼容手柄右摇杆在 Z / RZ；部分 2.4G 接收器映射到 RX / RY，这里做回退兼容
        val zAxis = event.getAxisValue(MotionEvent.AXIS_Z)
        val rzAxis = event.getAxisValue(MotionEvent.AXIS_RZ)
        val altRx = event.getAxisValue(MotionEvent.AXIS_RX)
        val altRy = event.getAxisValue(MotionEvent.AXIS_RY)
        val useAltRightStick = abs(zAxis) < 0.01f &&
            abs(rzAxis) < 0.01f &&
            (abs(altRx) > 0.01f || abs(altRy) > 0.01f)
        rx = axisToStickShort(if (useAltRightStick) altRx else zAxis)
        ry = axisToStickShort(-(if (useAltRightStick) altRy else rzAxis))
        return true
    }

    fun reset(): ControlCodec.GamepadFrame {
        keyButtonsMask = 0
        hatButtonsMask = 0
        digitalLt = false
        digitalRt = false
        analogLt = 0
        analogRt = 0
        lx = 0
        ly = 0
        rx = 0
        ry = 0
        return currentFrame(0)
    }

    companion object {
        private const val DEADZONE = 0.08f

        fun axisToStickShort(rawAxis: Float): Short {
            val v = if (abs(rawAxis) < DEADZONE) 0f else rawAxis.coerceIn(-1f, 1f)
            return (v * 32767f).roundToInt().coerceIn(-32768, 32767).toShort()
        }

        @Suppress("DEPRECATION")
        fun applyHostRumble(context: Context, largeMotor: Int, smallMotor: Int) {
            val intensity = maxOf(largeMotor, smallMotor).coerceIn(0, 255)
            var vibratedExternal = false

            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                for (id in InputDevice.getDeviceIds()) {
                    val dev = InputDevice.getDevice(id) ?: continue
                    val isPad = (dev.sources and InputDevice.SOURCE_GAMEPAD) == InputDevice.SOURCE_GAMEPAD ||
                        (dev.sources and InputDevice.SOURCE_JOYSTICK) == InputDevice.SOURCE_JOYSTICK
                    if (!isPad) continue
                    val vm = dev.vibratorManager
                    val vibrators = vm.vibratorIds
                    if (vibrators.isNotEmpty()) {
                        vibratedExternal = true
                        if (intensity < 16) {
                            vm.cancel()
                        } else {
                            val amp = intensity.coerceIn(1, 255)
                            vm.defaultVibrator.vibrate(
                                VibrationEffect.createOneShot(180L, amp)
                            )
                        }
                    }
                }
            }

            if (vibratedExternal || intensity < 24) return

            val phoneVibrator: Vibrator? = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
                (context.getSystemService(Context.VIBRATOR_MANAGER_SERVICE) as? VibratorManager)?.defaultVibrator
            } else {
                context.getSystemService(Context.VIBRATOR_SERVICE) as? Vibrator
            }
            if (phoneVibrator?.hasVibrator() == true) {
                val amp = (intensity * 0.7f).roundToInt().coerceIn(20, 220)
                phoneVibrator.vibrate(VibrationEffect.createOneShot(48L, amp))
            }
        }
    }
}
