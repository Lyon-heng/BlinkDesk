package com.agilecapsule.remotepc.ui

import android.content.Context
import android.text.Editable
import android.text.InputType
import android.text.Selection
import android.text.SpannableStringBuilder
import android.view.KeyEvent
import android.view.View
import android.view.inputmethod.BaseInputConnection
import android.view.inputmethod.EditorInfo
import android.view.inputmethod.ExtractedText
import android.view.inputmethod.ExtractedTextRequest
import android.view.inputmethod.InputConnection
import android.view.inputmethod.InputMethodManager
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Close
import androidx.compose.material.icons.filled.Keyboard
import androidx.compose.material.icons.filled.Translate
import androidx.compose.material3.Icon
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import com.agilecapsule.remotepc.protocol.ControlCodec
import com.agilecapsule.remotepc.ui.theme.Pc
import com.agilecapsule.remotepc.ui.theme.PcChip
import kotlinx.coroutines.delay

enum class KeyboardPanelMode {
    IME,
    PC_FULL
}

private data class PcKeySpec(
    val label: String,
    val shiftLabel: String? = null,
    val vkCode: Int,
    val isExtended: Boolean = false,
    val weight: Float = 1f
)

@Composable
fun VirtualKeyboardPanel(
    mode: KeyboardPanelMode,
    onModeChange: (KeyboardPanelMode) -> Unit,
    onSendBinaryKeyTap: (vkCode: Int, isExtended: Boolean, modifiersMask: Int) -> Unit,
    onSendBinaryKeyState: (vkCode: Int, isDown: Boolean, isExtended: Boolean, modifiersMask: Int) -> Unit,
    onSendTextString: (text: String, modifiersMask: Int) -> Unit,
    onSendShortcut: (preset: String) -> Unit,
    modifier: Modifier = Modifier,
    onDismiss: (() -> Unit)? = null
) {
    val keyboardController = LocalSoftwareKeyboardController.current
    val haptic = LocalHapticFeedback.current

    var ctrlHeld by remember { mutableStateOf(false) }
    var shiftHeld by remember { mutableStateOf(false) }
    var altHeld by remember { mutableStateOf(false) }
    var winHeld by remember { mutableStateOf(false) }
    var capsOn by remember { mutableStateOf(false) }
    var showFunctionPage by remember { mutableStateOf(false) }

    val modMask =
        (if (ctrlHeld) ControlCodec.MOD_CTRL else 0) or
            (if (shiftHeld) ControlCodec.MOD_SHIFT else 0) or
            (if (altHeld) ControlCodec.MOD_ALT else 0) or
            (if (winHeld) ControlCodec.MOD_WIN else 0)

    val clearStickyModifiers: () -> Unit = {
        ctrlHeld = false
        shiftHeld = false
        altHeld = false
        winHeld = false
    }

    LaunchedEffect(mode) {
        if (mode == KeyboardPanelMode.PC_FULL) {
            keyboardController?.hide()
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            keyboardController?.hide()
            if (ctrlHeld) onSendBinaryKeyState(0x11, false, false, 0)
            if (shiftHeld) onSendBinaryKeyState(0x10, false, false, 0)
            if (altHeld) onSendBinaryKeyState(0x12, false, false, 0)
            if (winHeld) onSendBinaryKeyState(0x5B, false, true, 0)
        }
    }

    // 输入法模式：屏幕上只弹出手机系统键盘本身，无任何多余输入框或工具栏遮挡画面
    if (mode == KeyboardPanelMode.IME) {
        PurePhoneImeBridge(
            onCommitText = { text -> onSendTextString(text, 0) },
            onKeyTap = onSendBinaryKeyTap,
            onKeyState = onSendBinaryKeyState,
            onDismiss = onDismiss,
            modifier = modifier
        )
        return
    }

    // 电脑键盘模式：完整半透 Windows 实体键布局
    Surface(
        color = Color(0xEB0A1019),
        border = BorderStroke(1.dp, Color(0x2EFFFFFF)),
        shape = RoundedCornerShape(topStart = 18.dp, topEnd = 18.dp),
        modifier = modifier.fillMaxWidth()
    ) {
        Column(
            modifier = Modifier
                .navigationBarsPadding()
                .padding(horizontal = 10.dp, vertical = 8.dp),
            verticalArrangement = Arrangement.spacedBy(6.dp)
        ) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.SpaceBetween
            ) {
                Surface(
                    shape = RoundedCornerShape(50),
                    color = Color(0xFF121B28),
                    border = BorderStroke(1.dp, Pc.line)
                ) {
                    Row(
                        modifier = Modifier.padding(3.dp),
                        horizontalArrangement = Arrangement.spacedBy(3.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        ModeTabChip(
                            icon = Icons.Default.Translate,
                            label = "输入法",
                            selected = false
                        ) {
                            onModeChange(KeyboardPanelMode.IME)
                        }
                        ModeTabChip(
                            icon = Icons.Default.Keyboard,
                            label = "电脑键盘",
                            selected = true
                        ) {
                            onModeChange(KeyboardPanelMode.PC_FULL)
                        }
                    }
                }

                Row(
                    horizontalArrangement = Arrangement.spacedBy(6.dp),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    PcChip(
                        label = if (showFunctionPage) "主键盘" else "F1~F12/功能",
                        selected = showFunctionPage
                    ) { showFunctionPage = !showFunctionPage }

                    if (onDismiss != null) {
                        Surface(
                            onClick = {
                                keyboardController?.hide()
                                onDismiss()
                            },
                            shape = RoundedCornerShape(50),
                            color = Color(0xFF182232),
                            border = BorderStroke(1.dp, Pc.line)
                        ) {
                            Row(
                                modifier = Modifier.padding(horizontal = 10.dp, vertical = 6.dp),
                                verticalAlignment = Alignment.CenterVertically,
                                horizontalArrangement = Arrangement.spacedBy(3.dp)
                            ) {
                                Icon(
                                    Icons.Default.Close,
                                    contentDescription = "收起",
                                    tint = Pc.text2,
                                    modifier = Modifier.size(13.dp)
                                )
                                Text("收起", style = MaterialTheme.typography.labelSmall, color = Pc.text2)
                            }
                        }
                    }
                }
            }

            PcFullVirtualKeyboard(
                showFunctionPage = showFunctionPage,
                ctrlHeld = ctrlHeld,
                shiftHeld = shiftHeld,
                altHeld = altHeld,
                winHeld = winHeld,
                capsOn = capsOn,
                modMask = modMask,
                onToggleCtrl = { ctrlHeld = !ctrlHeld },
                onToggleShift = { shiftHeld = !shiftHeld },
                onToggleAlt = { altHeld = !altHeld },
                onToggleWin = { winHeld = !winHeld },
                onToggleCaps = {
                    capsOn = !capsOn
                    onSendBinaryKeyTap(0x14, false, 0)
                },
                onKeyDown = { spec ->
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    onSendBinaryKeyState(spec.vkCode, true, spec.isExtended, modMask)
                },
                onKeyUp = { spec ->
                    onSendBinaryKeyState(spec.vkCode, false, spec.isExtended, modMask)
                    if (modMask != 0) {
                        clearStickyModifiers()
                    }
                },
                onSendCombo = { vk, ext, mask ->
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    onSendBinaryKeyTap(vk, ext, mask)
                    clearStickyModifiers()
                },
                onSendShortcut = { preset ->
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    onSendShortcut(preset)
                    clearStickyModifiers()
                }
            )
        }
    }
}

/**
 * 纯净系统输入法桥接视图：画面上不绘制任何可见文本框或多余按钮，仅呼出手机系统输入法，
 * 将中文/英文/标点、回车、以及删除键（含 `deleteSurroundingText` 与 `KEYCODE_DEL`）直接透传给电脑。
 */
@Composable
private fun PurePhoneImeBridge(
    onCommitText: (String) -> Unit,
    onKeyTap: (vkCode: Int, isExtended: Boolean, modifiersMask: Int) -> Unit,
    onKeyState: (vkCode: Int, isDown: Boolean, isExtended: Boolean, modifiersMask: Int) -> Unit,
    onDismiss: (() -> Unit)?,
    modifier: Modifier = Modifier
) {
    val density = LocalDensity.current
    val imeBottomPx = WindowInsets.ime.getBottom(density)
    var imeWasVisible by remember { mutableStateOf(false) }
    var bridgeViewRef by remember { mutableStateOf<ImeBridgeView?>(null) }

    LaunchedEffect(imeBottomPx) {
        if (imeBottomPx > 0) {
            imeWasVisible = true
        } else if (imeWasVisible) {
            delay(200)
            onDismiss?.invoke()
        }
    }

    LaunchedEffect(bridgeViewRef) {
        val v = bridgeViewRef ?: return@LaunchedEffect
        v.requestFocus()
        val imm = v.context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
        imm?.showSoftInput(v, InputMethodManager.SHOW_IMPLICIT)
        delay(120)
        if (imeBottomPx == 0) {
            v.requestFocus()
            imm?.showSoftInput(v, InputMethodManager.SHOW_IMPLICIT)
        }
    }

    DisposableEffect(Unit) {
        onDispose {
            bridgeViewRef?.let { v ->
                val imm = v.context.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
                imm?.hideSoftInputFromWindow(v.windowToken, 0)
            }
        }
    }

    Box(modifier = modifier.size(1.dp).alpha(0f)) {
        AndroidView(
            factory = { ctx ->
                ImeBridgeView(ctx).apply {
                    commitTextCb = onCommitText
                    keyTapCb = onKeyTap
                    keyStateCb = onKeyState
                    bridgeViewRef = this
                    post {
                        requestFocus()
                        val imm = ctx.getSystemService(Context.INPUT_METHOD_SERVICE) as? InputMethodManager
                        imm?.showSoftInput(this, InputMethodManager.SHOW_IMPLICIT)
                    }
                }
            },
            update = { v ->
                v.commitTextCb = onCommitText
                v.keyTapCb = onKeyTap
                v.keyStateCb = onKeyState
                if (bridgeViewRef !== v) {
                    bridgeViewRef = v
                }
            },
            modifier = Modifier.size(1.dp)
        )
    }
}

private class ImeBridgeView(context: Context) : View(context) {
    var commitTextCb: (String) -> Unit = {}
    var keyTapCb: (Int, Boolean, Int) -> Unit = { _, _, _ -> }
    var keyStateCb: (Int, Boolean, Boolean, Int) -> Unit = { _, _, _, _ -> }

    private val composingBuffer = SpannableStringBuilder()

    init {
        isFocusable = true
        isFocusableInTouchMode = true
    }

    override fun onCheckIsTextEditor(): Boolean = true

    override fun onCreateInputConnection(outAttrs: EditorInfo): InputConnection {
        outAttrs.inputType = InputType.TYPE_CLASS_TEXT
        outAttrs.imeOptions = EditorInfo.IME_ACTION_NONE or
            EditorInfo.IME_FLAG_NO_EXTRACT_UI or
            EditorInfo.IME_FLAG_NO_FULLSCREEN
        outAttrs.initialSelStart = 0
        outAttrs.initialSelEnd = 0

        return object : BaseInputConnection(this, true) {
            override fun getEditable(): Editable = composingBuffer

            override fun getTextBeforeCursor(n: Int, flags: Int): CharSequence {
                if (composingBuffer.isNotEmpty()) {
                    return super.getTextBeforeCursor(n, flags) ?: ""
                }
                // 当无组词内容时提供 1 字节占位，确保各大中文输入法的删除键都能触发 deleteSurroundingText
                return if (n > 0) " " else ""
            }

            override fun getExtractedText(request: ExtractedTextRequest?, flags: Int): ExtractedText? {
                if (request == null) return null
                return if (composingBuffer.isNotEmpty()) {
                    super.getExtractedText(request, flags)
                } else {
                    ExtractedText().apply {
                        text = " "
                        startOffset = 0
                        selectionStart = 1
                        selectionEnd = 1
                    }
                }
            }

            override fun setComposingText(text: CharSequence?, newCursorPosition: Int): Boolean {
                return super.setComposingText(text, newCursorPosition)
            }

            override fun commitText(text: CharSequence?, newCursorPosition: Int): Boolean {
                val str = text?.toString().orEmpty()
                clearComposingBuffer()
                if (str.isNotEmpty()) {
                    commitTextCb(str)
                }
                return true
            }

            override fun finishComposingText(): Boolean {
                if (composingBuffer.isNotEmpty()) {
                    val pending = composingBuffer.toString()
                    clearComposingBuffer()
                    if (pending.isNotEmpty()) {
                        commitTextCb(pending)
                    }
                }
                return super.finishComposingText()
            }

            override fun deleteSurroundingText(beforeLength: Int, afterLength: Int): Boolean {
                if (composingBuffer.isNotEmpty()) {
                    return super.deleteSurroundingText(beforeLength, afterLength)
                }
                if (beforeLength > 0) {
                    repeat(beforeLength.coerceIn(1, 8)) {
                        keyTapCb(0x08, false, 0)
                    }
                } else if (afterLength > 0) {
                    repeat(afterLength.coerceIn(1, 8)) {
                        keyTapCb(0x2E, true, 0)
                    }
                }
                return true
            }

            override fun deleteSurroundingTextInCodePoints(beforeLength: Int, afterLength: Int): Boolean {
                if (composingBuffer.isNotEmpty()) {
                    return super.deleteSurroundingTextInCodePoints(beforeLength, afterLength)
                }
                if (beforeLength > 0) {
                    repeat(beforeLength.coerceIn(1, 8)) {
                        keyTapCb(0x08, false, 0)
                    }
                } else if (afterLength > 0) {
                    repeat(afterLength.coerceIn(1, 8)) {
                        keyTapCb(0x2E, true, 0)
                    }
                }
                return true
            }

            override fun performEditorAction(editorAction: Int): Boolean {
                finishComposingText()
                keyTapCb(0x0D, false, 0)
                return true
            }

            override fun sendKeyEvent(event: KeyEvent): Boolean {
                if (composingBuffer.isNotEmpty()) {
                    if (event.keyCode == KeyEvent.KEYCODE_DEL) {
                        return super.sendKeyEvent(event)
                    }
                    if (event.action == KeyEvent.ACTION_DOWN) {
                        finishComposingText()
                    }
                }
                val mapped = ControlCodec.androidKeyToWindowsVk(event)
                if (mapped != null) {
                    val (vk, ext, mods) = mapped
                    when (event.action) {
                        KeyEvent.ACTION_DOWN -> keyStateCb(vk, true, ext, mods)
                        KeyEvent.ACTION_UP -> keyStateCb(vk, false, ext, mods)
                    }
                    return true
                }
                if (event.action == KeyEvent.ACTION_DOWN && event.unicodeChar > 0) {
                    commitTextCb(String(Character.toChars(event.unicodeChar)))
                    return true
                }
                return super.sendKeyEvent(event)
            }

            private fun clearComposingBuffer() {
                removeComposingSpans(composingBuffer)
                composingBuffer.clear()
                Selection.setSelection(composingBuffer, 0)
            }
        }
    }
}

@Composable
private fun ModeTabChip(
    icon: ImageVector,
    label: String,
    selected: Boolean,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        shape = RoundedCornerShape(50),
        color = if (selected) Color(0x3335E0A1) else Color.Transparent,
        border = if (selected) BorderStroke(1.dp, Color(0x6635E0A1)) else null
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            Icon(
                imageVector = icon,
                contentDescription = label,
                tint = if (selected) Pc.accent else Pc.text3,
                modifier = Modifier.size(14.dp)
            )
            Text(
                text = label,
                style = MaterialTheme.typography.labelMedium,
                color = if (selected) Pc.accent else Pc.text2,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal
            )
        }
    }
}

@Composable
private fun PcFullVirtualKeyboard(
    showFunctionPage: Boolean,
    ctrlHeld: Boolean,
    shiftHeld: Boolean,
    altHeld: Boolean,
    winHeld: Boolean,
    capsOn: Boolean,
    modMask: Int,
    onToggleCtrl: () -> Unit,
    onToggleShift: () -> Unit,
    onToggleAlt: () -> Unit,
    onToggleWin: () -> Unit,
    onToggleCaps: () -> Unit,
    onKeyDown: (PcKeySpec) -> Unit,
    onKeyUp: (PcKeySpec) -> Unit,
    onSendCombo: (vkCode: Int, isExtended: Boolean, modifiersMask: Int) -> Unit,
    onSendShortcut: (String) -> Unit
) {
    val showUpper = shiftHeld || capsOn

    if (!showFunctionPage) {
        val row1 = remember {
            listOf(
                PcKeySpec("Esc", vkCode = 0x1B, weight = 1.2f),
                PcKeySpec("1", "!", 0x31),
                PcKeySpec("2", "@", 0x32),
                PcKeySpec("3", "#", 0x33),
                PcKeySpec("4", "$", 0x34),
                PcKeySpec("5", "%", 0x35),
                PcKeySpec("6", "^", 0x36),
                PcKeySpec("7", "&", 0x37),
                PcKeySpec("8", "*", 0x38),
                PcKeySpec("9", "(", 0x39),
                PcKeySpec("0", ")", 0x30),
                PcKeySpec("-", "_", 0xBD),
                PcKeySpec("=", "+", 0xBB),
                PcKeySpec("⌫", vkCode = 0x08, weight = 1.45f)
            )
        }
        val row2 = remember {
            listOf(
                PcKeySpec("Tab", vkCode = 0x09, weight = 1.35f),
                PcKeySpec("q", "Q", 0x51),
                PcKeySpec("w", "W", 0x57),
                PcKeySpec("e", "E", 0x45),
                PcKeySpec("r", "R", 0x52),
                PcKeySpec("t", "T", 0x54),
                PcKeySpec("y", "Y", 0x59),
                PcKeySpec("u", "U", 0x55),
                PcKeySpec("i", "I", 0x49),
                PcKeySpec("o", "O", 0x4F),
                PcKeySpec("p", "P", 0x50),
                PcKeySpec("[", "{", 0xDB),
                PcKeySpec("]", "}", 0xDD),
                PcKeySpec("\\", "|", 0xDC)
            )
        }
        val row3Middle = remember {
            listOf(
                PcKeySpec("a", "A", 0x41),
                PcKeySpec("s", "S", 0x53),
                PcKeySpec("d", "D", 0x44),
                PcKeySpec("f", "F", 0x46),
                PcKeySpec("g", "G", 0x47),
                PcKeySpec("h", "H", 0x48),
                PcKeySpec("j", "J", 0x4A),
                PcKeySpec("k", "K", 0x4B),
                PcKeySpec("l", "L", 0x4C),
                PcKeySpec(";", ":", 0xBA),
                PcKeySpec("'", "\"", 0xDE),
                PcKeySpec("Enter", vkCode = 0x0D, weight = 1.65f)
            )
        }
        val row4Middle = remember {
            listOf(
                PcKeySpec("z", "Z", 0x5A),
                PcKeySpec("x", "X", 0x58),
                PcKeySpec("c", "C", 0x43),
                PcKeySpec("v", "V", 0x56),
                PcKeySpec("b", "B", 0x42),
                PcKeySpec("n", "N", 0x4E),
                PcKeySpec("m", "M", 0x4D),
                PcKeySpec(",", "<", 0xBC),
                PcKeySpec(".", ">", 0xBE),
                PcKeySpec("/", "?", 0xBF),
                PcKeySpec("↑", vkCode = 0x26, isExtended = true)
            )
        }
        val spaceKey = remember { PcKeySpec("Space", vkCode = 0x20, weight = 4.2f) }
        val leftKey = remember { PcKeySpec("←", vkCode = 0x25, isExtended = true, weight = 1.1f) }
        val downKey = remember { PcKeySpec("↓", vkCode = 0x28, isExtended = true, weight = 1.1f) }
        val rightKey = remember { PcKeySpec("→", vkCode = 0x27, isExtended = true, weight = 1.1f) }

        Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                row1.forEach { k ->
                    HoldablePcKey(
                        label = if (shiftHeld && k.shiftLabel != null) k.shiftLabel else k.label,
                        weight = k.weight,
                        accent = k.vkCode == 0x1B,
                        onDown = { onKeyDown(k) },
                        onUp = { onKeyUp(k) }
                    )
                }
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                row2.forEach { k ->
                    val text = if (k.shiftLabel != null && (if (k.vkCode in 0x41..0x5A) showUpper else shiftHeld)) {
                        k.shiftLabel
                    } else {
                        k.label
                    }
                    HoldablePcKey(
                        label = text,
                        weight = k.weight,
                        onDown = { onKeyDown(k) },
                        onUp = { onKeyUp(k) }
                    )
                }
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                TogglePcKey(label = "Caps", active = capsOn, weight = 1.5f, onClick = onToggleCaps)
                row3Middle.forEach { k ->
                    val text = if (k.shiftLabel != null && (if (k.vkCode in 0x41..0x5A) showUpper else shiftHeld)) {
                        k.shiftLabel
                    } else {
                        k.label
                    }
                    HoldablePcKey(
                        label = text,
                        weight = k.weight,
                        accent = k.vkCode == 0x0D,
                        onDown = { onKeyDown(k) },
                        onUp = { onKeyUp(k) }
                    )
                }
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                TogglePcKey(label = "Shift", active = shiftHeld, weight = 1.65f, onClick = onToggleShift)
                row4Middle.forEach { k ->
                    val text = if (k.shiftLabel != null && (if (k.vkCode in 0x41..0x5A) showUpper else shiftHeld)) {
                        k.shiftLabel
                    } else {
                        k.label
                    }
                    HoldablePcKey(
                        label = text,
                        weight = k.weight,
                        onDown = { onKeyDown(k) },
                        onUp = { onKeyUp(k) }
                    )
                }
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                TogglePcKey(label = "Ctrl", active = ctrlHeld, weight = 1.35f, onClick = onToggleCtrl)
                TogglePcKey(label = "Win", active = winHeld, weight = 1.15f, onClick = onToggleWin)
                TogglePcKey(label = "Alt", active = altHeld, weight = 1.15f, onClick = onToggleAlt)
                HoldablePcKey(
                    label = if (modMask != 0) "组合键待发" else "Space",
                    weight = spaceKey.weight,
                    onDown = { onKeyDown(spaceKey) },
                    onUp = { onKeyUp(spaceKey) }
                )
                HoldablePcKey(label = leftKey.label, weight = leftKey.weight, onDown = { onKeyDown(leftKey) }, onUp = { onKeyUp(leftKey) })
                HoldablePcKey(label = downKey.label, weight = downKey.weight, onDown = { onKeyDown(downKey) }, onUp = { onKeyUp(downKey) })
                HoldablePcKey(label = rightKey.label, weight = rightKey.weight, onDown = { onKeyDown(rightKey) }, onUp = { onKeyUp(rightKey) })
            }
        }
    } else {
        val fnRow1 = remember {
            listOf(
                PcKeySpec("Esc", vkCode = 0x1B),
                PcKeySpec("F1", vkCode = 0x70),
                PcKeySpec("F2", vkCode = 0x71),
                PcKeySpec("F3", vkCode = 0x72),
                PcKeySpec("F4", vkCode = 0x73),
                PcKeySpec("F5", vkCode = 0x74),
                PcKeySpec("F6", vkCode = 0x75),
                PcKeySpec("PrtSc", vkCode = 0x2C, isExtended = true, weight = 1.2f)
            )
        }
        val fnRow2 = remember {
            listOf(
                PcKeySpec("F7", vkCode = 0x76),
                PcKeySpec("F8", vkCode = 0x77),
                PcKeySpec("F9", vkCode = 0x78),
                PcKeySpec("F10", vkCode = 0x79),
                PcKeySpec("F11", vkCode = 0x7A),
                PcKeySpec("F12", vkCode = 0x7B),
                PcKeySpec("Del", vkCode = 0x2E, isExtended = true, weight = 1.2f)
            )
        }
        val navRow = remember {
            listOf(
                PcKeySpec("Ins", vkCode = 0x2D, isExtended = true),
                PcKeySpec("Home", vkCode = 0x24, isExtended = true),
                PcKeySpec("PgUp", vkCode = 0x21, isExtended = true),
                PcKeySpec("End", vkCode = 0x23, isExtended = true),
                PcKeySpec("PgDn", vkCode = 0x22, isExtended = true),
                PcKeySpec("` ~", vkCode = 0xC0)
            )
        }
        val arrowsRow = remember {
            listOf(
                PcKeySpec("←", vkCode = 0x25, isExtended = true),
                PcKeySpec("↑", vkCode = 0x26, isExtended = true),
                PcKeySpec("↓", vkCode = 0x28, isExtended = true),
                PcKeySpec("→", vkCode = 0x27, isExtended = true)
            )
        }

        Column(verticalArrangement = Arrangement.spacedBy(5.dp)) {
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                fnRow1.forEach { k ->
                    HoldablePcKey(label = k.label, weight = k.weight, onDown = { onKeyDown(k) }, onUp = { onKeyUp(k) })
                }
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                fnRow2.forEach { k ->
                    HoldablePcKey(label = k.label, weight = k.weight, onDown = { onKeyDown(k) }, onUp = { onKeyUp(k) })
                }
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                navRow.forEach { k ->
                    HoldablePcKey(label = k.label, weight = k.weight, onDown = { onKeyDown(k) }, onUp = { onKeyUp(k) })
                }
            }
            Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                TogglePcKey(label = "Ctrl", active = ctrlHeld, weight = 1.15f, onClick = onToggleCtrl)
                TogglePcKey(label = "Shift", active = shiftHeld, weight = 1.15f, onClick = onToggleShift)
                TogglePcKey(label = "Alt", active = altHeld, weight = 1.15f, onClick = onToggleAlt)
                TogglePcKey(label = "Win", active = winHeld, weight = 1.15f, onClick = onToggleWin)
                arrowsRow.forEach { k ->
                    HoldablePcKey(label = k.label, weight = k.weight, onDown = { onKeyDown(k) }, onUp = { onKeyUp(k) })
                }
            }
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .horizontalScroll(rememberScrollState()),
                horizontalArrangement = Arrangement.spacedBy(6.dp)
            ) {
                PcChip("Win+D 桌面", selected = false) { onSendShortcut("WIN_D") }
                PcChip("Alt+Tab", selected = false) { onSendShortcut("ALT_TAB") }
                PcChip("任务管理器", selected = false) { onSendShortcut("TASK_MGR") }
                PcChip("全选 Ctrl+A", selected = false) { onSendCombo(0x41, false, ControlCodec.MOD_CTRL) }
                PcChip("复制 Ctrl+C", selected = false) { onSendCombo(0x43, false, ControlCodec.MOD_CTRL) }
                PcChip("粘贴 Ctrl+V", selected = false) { onSendCombo(0x56, false, ControlCodec.MOD_CTRL) }
                PcChip("撤销 Ctrl+Z", selected = false) { onSendCombo(0x5A, false, ControlCodec.MOD_CTRL) }
                PcChip("Alt+F4", selected = false) { onSendCombo(0x73, false, ControlCodec.MOD_ALT) }
            }
        }
    }
}

@Composable
private fun RowScope.HoldablePcKey(
    label: String,
    weight: Float = 1f,
    accent: Boolean = false,
    onDown: () -> Unit,
    onUp: () -> Unit
) {
    var pressed by remember { mutableStateOf(false) }
    val bgColor = when {
        pressed -> Color(0x4435E0A1)
        accent -> Color(0xFF1A283A)
        else -> Color(0xFF141D2B)
    }
    val borderColor = if (pressed) Pc.accent else Color(0x26FFFFFF)

    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .weight(weight)
            .height(36.dp)
            .background(bgColor, RoundedCornerShape(7.dp))
            .border(1.dp, borderColor, RoundedCornerShape(7.dp))
            .pointerInput(label) {
                awaitEachGesture {
                    awaitFirstDown(requireUnconsumed = false)
                    pressed = true
                    onDown()
                    waitForUpOrCancellation()
                    pressed = false
                    onUp()
                }
            }
    ) {
        Text(
            text = label,
            color = if (pressed) Pc.accent else Pc.text,
            fontSize = if (label.length >= 4) 10.sp else 12.sp,
            fontWeight = FontWeight.Medium,
            maxLines = 1,
            softWrap = false
        )
    }
}

@Composable
private fun RowScope.TogglePcKey(
    label: String,
    active: Boolean,
    weight: Float = 1f,
    onClick: () -> Unit
) {
    val bgColor = if (active) Color(0x3635E0A1) else Color(0xFF1A2434)
    val borderColor = if (active) Color(0xAA35E0A1) else Color(0x2AFFFFFF)

    Box(
        contentAlignment = Alignment.Center,
        modifier = Modifier
            .weight(weight)
            .height(36.dp)
            .background(bgColor, RoundedCornerShape(7.dp))
            .border(1.dp, borderColor, RoundedCornerShape(7.dp))
            .clickable { onClick() }
    ) {
        Text(
            text = label,
            color = if (active) Pc.accent else Pc.text2,
            fontSize = 11.sp,
            fontWeight = if (active) FontWeight.SemiBold else FontWeight.Medium,
            maxLines = 1,
            softWrap = false
        )
    }
}
