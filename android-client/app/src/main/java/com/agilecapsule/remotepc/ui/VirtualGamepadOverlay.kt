package com.agilecapsule.remotepc.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.agilecapsule.remotepc.protocol.ControlCodec
import com.agilecapsule.remotepc.ui.theme.Pc
import kotlin.math.hypot
import kotlin.math.roundToInt

/**
 * Moonlight-inspired multi-touch translucent Xbox 360 virtual gamepad overlay.
 * Emits [ControlCodec.GamepadFrame] updates whenever buttons, triggers, or sticks move.
 */
@Composable
fun VirtualGamepadOverlay(
    driverAvailable: Boolean?,
    driverNotice: String,
    onGamepadState: (ControlCodec.GamepadFrame) -> Unit,
    onClose: () -> Unit,
    modifier: Modifier = Modifier
) {
    var buttonsMask by remember { mutableIntStateOf(0) }
    var leftTrig by remember { mutableIntStateOf(0) }
    var rightTrig by remember { mutableIntStateOf(0) }
    var lx by remember { mutableFloatStateOf(0f) }
    var ly by remember { mutableFloatStateOf(0f) }
    var rx by remember { mutableFloatStateOf(0f) }
    var ry by remember { mutableFloatStateOf(0f) }
    var seq by remember { mutableIntStateOf(1) }

    fun emitNow(
        nextButtons: Int = buttonsMask,
        nextLt: Int = leftTrig,
        nextRt: Int = rightTrig,
        nextLx: Float = lx,
        nextLy: Float = ly,
        nextRx: Float = rx,
        nextRy: Float = ry
    ) {
        buttonsMask = nextButtons
        leftTrig = nextLt
        rightTrig = nextRt
        lx = nextLx
        ly = nextLy
        rx = nextRx
        ry = nextRy
        seq += 1
        onGamepadState(
            ControlCodec.GamepadFrame(
                controllerIndex = 0,
                buttons = nextButtons,
                leftTrigger = nextLt,
                rightTrigger = nextRt,
                thumbLX = (nextLx.coerceIn(-1f, 1f) * 32767f).roundToInt().coerceIn(-32768, 32767).toShort(),
                thumbLY = (nextLy.coerceIn(-1f, 1f) * 32767f).roundToInt().coerceIn(-32768, 32767).toShort(),
                thumbRX = (nextRx.coerceIn(-1f, 1f) * 32767f).roundToInt().coerceIn(-32768, 32767).toShort(),
                thumbRY = (nextRy.coerceIn(-1f, 1f) * 32767f).roundToInt().coerceIn(-32768, 32767).toShort(),
                seq = seq
            )
        )
    }

    fun setMaskBit(bit: Int, down: Boolean) {
        val next = if (down) buttonsMask or bit else buttonsMask and bit.inv()
        if (next != buttonsMask) emitNow(nextButtons = next)
    }

    DisposableEffect(Unit) {
        onDispose {
            onGamepadState(ControlCodec.GamepadFrame())
        }
    }

    Box(
        modifier = modifier
            .fillMaxSize()
            .statusBarsPadding()
            .navigationBarsPadding()
            .padding(horizontal = 14.dp, vertical = 10.dp)
    ) {
        // Top shoulder triggers + system buttons + driver notice pill
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .align(Alignment.TopCenter)
                .padding(top = 36.dp),
            horizontalArrangement = Arrangement.SpaceBetween,
            verticalAlignment = Alignment.CenterVertically
        ) {
            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                PadHoldButton("LT", active = leftTrig > 0, width = 56.dp, height = 38.dp) {
                    emitNow(nextLt = if (it) 255 else 0)
                }
                PadHoldButton("LB", active = (buttonsMask and ControlCodec.GP_LB) != 0, width = 54.dp, height = 38.dp) {
                    setMaskBit(ControlCodec.GP_LB, it)
                }
            }

            Row(
                horizontalArrangement = Arrangement.spacedBy(6.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                PadHoldButton("BACK", active = (buttonsMask and ControlCodec.GP_BACK) != 0, width = 52.dp, height = 32.dp) {
                    setMaskBit(ControlCodec.GP_BACK, it)
                }
                PadHoldButton("XBOX", active = (buttonsMask and ControlCodec.GP_GUIDE) != 0, width = 56.dp, height = 32.dp, accent = Pc.accent) {
                    setMaskBit(ControlCodec.GP_GUIDE, it)
                }
                PadHoldButton("START", active = (buttonsMask and ControlCodec.GP_START) != 0, width = 54.dp, height = 32.dp) {
                    setMaskBit(ControlCodec.GP_START, it)
                }
                Surface(
                    onClick = onClose,
                    shape = RoundedCornerShape(50),
                    color = Color(0xCC141B26),
                    border = BorderStroke(1.dp, Color(0x44FF5A67))
                ) {
                    Text(
                        "隐藏手柄",
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.danger,
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 7.dp)
                    )
                }
            }

            Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                PadHoldButton("RB", active = (buttonsMask and ControlCodec.GP_RB) != 0, width = 54.dp, height = 38.dp) {
                    setMaskBit(ControlCodec.GP_RB, it)
                }
                PadHoldButton("RT", active = rightTrig > 0, width = 56.dp, height = 38.dp) {
                    emitNow(nextRt = if (it) 255 else 0)
                }
            }
        }

        if (driverAvailable == false && driverNotice.isNotBlank()) {
            Surface(
                shape = RoundedCornerShape(10.dp),
                color = Color(0xDD1A140B),
                border = BorderStroke(1.dp, Color(0x66FFB454)),
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .padding(top = 82.dp)
            ) {
                Text(
                    text = driverNotice,
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.warn,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp)
                )
            }
        }

        // Bottom left: Left Analog Stick + L3 + D-Pad
        Row(
            modifier = Modifier
                .align(Alignment.BottomStart)
                .padding(bottom = 8.dp),
            verticalAlignment = Alignment.Bottom,
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                VirtualThumbStick(
                    label = "L",
                    size = 124.dp,
                    onVectorChanged = { sx, sy ->
                        // screen sy > 0 is down, Xbox Y > 0 is up
                        emitNow(nextLx = sx, nextLy = -sy)
                    }
                )
                Spacer(Modifier.height(6.dp))
                PadHoldButton("L3", active = (buttonsMask and ControlCodec.GP_LEFT_THUMB) != 0, width = 48.dp, height = 28.dp) {
                    setMaskBit(ControlCodec.GP_LEFT_THUMB, it)
                }
            }
            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                PadHoldButton("▲", active = (buttonsMask and ControlCodec.GP_DPAD_UP) != 0, width = 42.dp, height = 40.dp) {
                    setMaskBit(ControlCodec.GP_DPAD_UP, it)
                }
                Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                    PadHoldButton("◀", active = (buttonsMask and ControlCodec.GP_DPAD_LEFT) != 0, width = 42.dp, height = 40.dp) {
                        setMaskBit(ControlCodec.GP_DPAD_LEFT, it)
                    }
                    Spacer(Modifier.width(12.dp))
                    PadHoldButton("▶", active = (buttonsMask and ControlCodec.GP_DPAD_RIGHT) != 0, width = 42.dp, height = 40.dp) {
                        setMaskBit(ControlCodec.GP_DPAD_RIGHT, it)
                    }
                }
                PadHoldButton("▼", active = (buttonsMask and ControlCodec.GP_DPAD_DOWN) != 0, width = 42.dp, height = 40.dp) {
                    setMaskBit(ControlCodec.GP_DPAD_DOWN, it)
                }
            }
        }

        // Bottom right: Right Analog Stick + R3 + ABXY Diamond
        Row(
            modifier = Modifier
                .align(Alignment.BottomEnd)
                .padding(bottom = 8.dp),
            verticalAlignment = Alignment.Bottom,
            horizontalArrangement = Arrangement.spacedBy(12.dp)
        ) {
            Column(horizontalAlignment = Alignment.CenterHorizontally) {
                VirtualThumbStick(
                    label = "R",
                    size = 116.dp,
                    onVectorChanged = { sx, sy ->
                        emitNow(nextRx = sx, nextRy = -sy)
                    }
                )
                Spacer(Modifier.height(6.dp))
                PadHoldButton("R3", active = (buttonsMask and ControlCodec.GP_RIGHT_THUMB) != 0, width = 48.dp, height = 28.dp) {
                    setMaskBit(ControlCodec.GP_RIGHT_THUMB, it)
                }
            }

            Column(
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.spacedBy(4.dp)
            ) {
                PadHoldButton("Y", active = (buttonsMask and ControlCodec.GP_Y) != 0, width = 46.dp, height = 46.dp, circular = true, accent = Color(0xFFFFC845)) {
                    setMaskBit(ControlCodec.GP_Y, it)
                }
                Row(horizontalArrangement = Arrangement.spacedBy(20.dp)) {
                    PadHoldButton("X", active = (buttonsMask and ControlCodec.GP_X) != 0, width = 46.dp, height = 46.dp, circular = true, accent = Color(0xFF4AA8FF)) {
                        setMaskBit(ControlCodec.GP_X, it)
                    }
                    PadHoldButton("B", active = (buttonsMask and ControlCodec.GP_B) != 0, width = 46.dp, height = 46.dp, circular = true, accent = Color(0xFFFF5A67)) {
                        setMaskBit(ControlCodec.GP_B, it)
                    }
                }
                PadHoldButton("A", active = (buttonsMask and ControlCodec.GP_A) != 0, width = 46.dp, height = 46.dp, circular = true, accent = Color(0xFFAED69F)) {
                    setMaskBit(ControlCodec.GP_A, it)
                }
            }
        }
    }
}

@Composable
private fun VirtualThumbStick(
    label: String,
    size: Dp,
    onVectorChanged: (x: Float, y: Float) -> Unit
) {
    var boxW by remember { mutableFloatStateOf(1f) }
    var boxH by remember { mutableFloatStateOf(1f) }
    var knobOffset by remember { mutableStateOf(Offset.Zero) }

    Box(
        modifier = Modifier
            .size(size)
            .onSizeChanged {
                boxW = it.width.toFloat().coerceAtLeast(1f)
                boxH = it.height.toFloat().coerceAtLeast(1f)
            }
            .pointerInput(Unit) {
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    down.consume()
                    val center = Offset(boxW / 2f, boxH / 2f)
                    val maxRadius = (minOf(boxW, boxH) / 2f) * 0.72f

                    fun updateFromPos(pos: Offset) {
                        val dx = pos.x - center.x
                        val dy = pos.y - center.y
                        val dist = hypot(dx, dy)
                        val clamped = if (dist > maxRadius && dist > 0f) {
                            Offset(dx * maxRadius / dist, dy * maxRadius / dist)
                        } else {
                            Offset(dx, dy)
                        }
                        knobOffset = clamped
                        onVectorChanged(
                            (clamped.x / maxRadius).coerceIn(-1f, 1f),
                            (clamped.y / maxRadius).coerceIn(-1f, 1f)
                        )
                    }

                    updateFromPos(down.position)
                    do {
                        val event = awaitPointerEvent()
                        val change = event.changes.firstOrNull { it.id == down.id } ?: event.changes.firstOrNull()
                        if (change != null && change.pressed) {
                            change.consume()
                            updateFromPos(change.position)
                        } else {
                            break
                        }
                    } while (true)
                    knobOffset = Offset.Zero
                    onVectorChanged(0f, 0f)
                }
            },
        contentAlignment = Alignment.Center
    ) {
        val accentRingColor = Pc.accent.copy(alpha = 0.75f)
        Canvas(modifier = Modifier.fillMaxSize()) {
            val r = minOf(this.size.width, this.size.height) / 2f
            drawCircle(
                color = Color(0x880B121C),
                radius = r - 2f
            )
            drawCircle(
                color = Color(0x44FFFFFF),
                radius = r - 2f,
                style = Stroke(width = 2.5f)
            )
            val knobCenter = Offset(center.x + knobOffset.x, center.y + knobOffset.y)
            drawCircle(
                color = Color(0xCC202D40),
                radius = r * 0.42f,
                center = knobCenter
            )
            drawCircle(
                color = accentRingColor,
                radius = r * 0.42f,
                center = knobCenter,
                style = Stroke(width = 2.5f)
            )
        }
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = Color(0xAAECF2FA),
            fontWeight = FontWeight.SemiBold
        )
    }
}

@Composable
private fun PadHoldButton(
    label: String,
    active: Boolean,
    width: Dp,
    height: Dp,
    circular: Boolean = false,
    accent: Color = Color(0xFFECF2FA),
    onStateChange: (Boolean) -> Unit
) {
    val haptic = LocalHapticFeedback.current
    val shape = if (circular) CircleShape else RoundedCornerShape(12.dp)
    Box(
        modifier = Modifier
            .size(width, height)
            .background(
                color = if (active) accent.copy(alpha = 0.30f) else Color(0x8C0B121C),
                shape = shape
            )
            .pointerInput(label) {
                awaitEachGesture {
                    val down = awaitFirstDown(requireUnconsumed = false)
                    down.consume()
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    onStateChange(true)
                    try {
                        do {
                            val event = awaitPointerEvent()
                            val activeDown = event.changes.any { it.id == down.id && it.pressed }
                            event.changes.forEach { if (it.id == down.id) it.consume() }
                        } while (activeDown)
                    } finally {
                        onStateChange(false)
                    }
                }
            },
        contentAlignment = Alignment.Center
    ) {
        Surface(
            modifier = Modifier.fillMaxSize(),
            shape = shape,
            color = Color.Transparent,
            border = BorderStroke(
                1.dp,
                if (active) accent.copy(alpha = 0.90f) else Color(0x44FFFFFF)
            )
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text(
                    text = label,
                    style = MaterialTheme.typography.labelMedium,
                    color = if (active) accent else Color(0xDDECF2FA),
                    fontWeight = FontWeight.SemiBold
                )
            }
        }
    }
}
