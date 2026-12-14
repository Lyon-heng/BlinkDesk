package com.agilecapsule.remotepc.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.FlowRow
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material.icons.filled.QrCodeScanner
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.unit.dp
import android.app.Activity
import android.content.Intent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.material3.AlertDialog
import com.agilecapsule.remotepc.contract.AppSettings
import com.agilecapsule.remotepc.contract.TailscaleStatusDto
import com.agilecapsule.remotepc.wg.WgStatus
import com.agilecapsule.remotepc.ui.wg.WgQrScannerScreen
import com.agilecapsule.remotepc.ui.theme.BentoKpiTile
import com.agilecapsule.remotepc.ui.theme.LiquidGlassBackdrop
import com.agilecapsule.remotepc.ui.theme.Pc
import com.agilecapsule.remotepc.ui.theme.PcCard
import com.agilecapsule.remotepc.ui.theme.PcChip
import com.agilecapsule.remotepc.ui.theme.PcGhostButton
import com.agilecapsule.remotepc.ui.theme.PcPrimaryButton
import com.agilecapsule.remotepc.ui.theme.PcSectionLabel

private val RESOLUTION_PRESETS = listOf(
    1280 to 720,
    1366 to 768,
    1600 to 900,
    1920 to 1080,
    1920 to 1200,
    2400 to 1080,
    2560 to 1080,
    2560 to 1440,
    2560 to 1600,
    3200 to 1440,
    3840 to 2160
)

private val FPS_PRESETS = listOf(30, 60, 90, 120, 144, 240)

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun SettingsScreen(
    initial: AppSettings,
    tailscaleStatus: TailscaleStatusDto = TailscaleStatusDto(),
    onTailscaleLogin: () -> Unit = {},
    onTailscaleLogout: () -> Unit = {},
    wgStatus: WgStatus = WgStatus(),
    onPrepareWgPermission: () -> Intent? = { null },
    onStartWg: () -> Unit = {},
    onStopWg: () -> Unit = {},
    onImportWg: (String) -> Unit = {},
    onClearWgImport: () -> Unit = {},
    onOpenDiagnostics: () -> Unit = {},
    onSave: (AppSettings) -> Unit,
    onBack: () -> Unit
) {
    var maxWidth by remember { mutableIntStateOf(initial.defaultMaxWidth) }
    var maxHeight by remember { mutableIntStateOf(initial.defaultMaxHeight) }
    var isCustomRes by remember {
        mutableStateOf(RESOLUTION_PRESETS.none { it.first == initial.defaultMaxWidth && it.second == initial.defaultMaxHeight })
    }
    var customWText by remember { mutableStateOf(initial.defaultMaxWidth.toString()) }
    var customHText by remember { mutableStateOf(initial.defaultMaxHeight.toString()) }
    var bitrateKbps by remember { mutableFloatStateOf(initial.defaultBitrateKbps.toFloat()) }
    var fps by remember { mutableIntStateOf(initial.defaultFps) }
    var preferIpv6 by remember { mutableStateOf(initial.preferIpv6) }
    var autoReconnect by remember { mutableStateOf(initial.autoReconnect) }
    var cachePassword by remember { mutableStateOf(initial.cachePassword) }
    var turnUrl by remember { mutableStateOf(initial.customTurnUrl) }
    var turnUser by remember { mutableStateOf(initial.customTurnUser) }
    var turnPass by remember { mutableStateOf(initial.customTurnPass) }
    var tailscaleEnabled by remember { mutableStateOf(initial.tailscaleEnabled) }
    var showWgImportDialog by remember { mutableStateOf(false) }
    var showWgScanner by remember { mutableStateOf(false) }
    var wgImportText by remember { mutableStateOf("") }
    val haptic = LocalHapticFeedback.current

    val wgPermissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        if (result.resultCode == Activity.RESULT_OK) onStartWg()
    }

    fun requestStartWg() {
        val intent = onPrepareWgPermission()
        if (intent != null) wgPermissionLauncher.launch(intent) else onStartWg()
    }

    Box(modifier = Modifier.fillMaxSize()) {
        LiquidGlassBackdrop(modifier = Modifier.fillMaxSize())
        Column(
            modifier = Modifier
                .fillMaxSize()
                .navigationBarsPadding()
                .imePadding()
        ) {
            // 冰晶磨砂顶栏，自然融合系统状态栏
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .background(Color.White.copy(alpha = 0.72f))
                    .statusBarsPadding()
            ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .widthIn(max = 640.dp)
                    .align(Alignment.CenterHorizontally)
                    .padding(horizontal = 12.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                IconButton(
                    onClick = onBack,
                    modifier = Modifier.size(44.dp)
                ) {
                    Icon(
                        Icons.AutoMirrored.Filled.ArrowBack,
                        contentDescription = "返回",
                        tint = Pc.text2,
                        modifier = Modifier.size(20.dp)
                    )
                }
                Spacer(Modifier.size(4.dp))
                Column {
                    Text("设置", style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Bold), color = Pc.text)
                    Text(
                        "默认画质与网络策略",
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.text3
                    )
                }
            }
            Box(
                modifier = Modifier
                    .fillMaxWidth()
                    .height(1.dp)
                    .background(Color.White.copy(alpha = 0.78f))
            )
        }

        Box(
            modifier = Modifier
                .weight(1f)
                .fillMaxWidth()
        ) {
            Column(
                modifier = Modifier
                    .align(Alignment.TopCenter)
                    .widthIn(max = 640.dp)
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp)
            ) {
                Spacer(Modifier.height(14.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(10.dp)
                ) {
                    BentoKpiTile(
                        eyebrow = "RESOLUTION",
                        value = "${maxWidth}×${maxHeight}",
                        pill = if (isCustomRes) "自定义" else "标准预设",
                        modifier = Modifier.weight(1f)
                    )
                    BentoKpiTile(
                        eyebrow = "TARGET FPS",
                        value = "$fps Hz",
                        pill = "${bitrateKbps.toInt() / 1000} Mbps",
                        accentTile = true,
                        pillActive = fps >= 120,
                        modifier = Modifier.weight(1f)
                    )
                }

                Spacer(Modifier.height(16.dp))
                PcSectionLabel("网络诊断")
                Spacer(Modifier.height(8.dp))
                PcCard(padding = 0.dp) {
                    SettingNavRow(
                        title = "网络体检",
                        subtitle = "公网 IPv4 / NAT 类型 / IPv6 / 到被控端时延",
                        onClick = onOpenDiagnostics
                    )
                }

                Spacer(Modifier.height(18.dp))
                PcSectionLabel("画面 · 分辨率", trailing = "${maxWidth}×${maxHeight}")
                Spacer(Modifier.height(8.dp))
                PcCard {
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        RESOLUTION_PRESETS.forEach { (w, h) ->
                            PcChip(
                                label = "${w}×${h}",
                                selected = !isCustomRes && maxWidth == w && maxHeight == h
                            ) {
                                isCustomRes = false
                                maxWidth = w
                                maxHeight = h
                                customWText = w.toString()
                                customHText = h.toString()
                            }
                        }
                        PcChip(label = "自定义", selected = isCustomRes) { isCustomRes = true }
                    }
                    AnimatedVisibility(
                        visible = isCustomRes,
                        enter = fadeIn() + expandVertically(spring(dampingRatio = Spring.DampingRatioNoBouncy)),
                        exit = fadeOut() + shrinkVertically(spring(dampingRatio = Spring.DampingRatioNoBouncy))
                    ) {
                        Column {
                            Spacer(Modifier.height(10.dp))
                            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                                OutlinedTextField(
                                    value = customWText,
                                    onValueChange = { txt ->
                                        val clean = txt.filter(Char::isDigit).take(4)
                                        customWText = clean
                                        clean.toIntOrNull()?.let { if (it in 640..3840) maxWidth = it }
                                    },
                                    label = { Text("宽 px") },
                                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                                    singleLine = true,
                                    shape = RoundedCornerShape(10.dp),
                                    colors = pcFieldColors(),
                                    modifier = Modifier.weight(1f)
                                )
                                OutlinedTextField(
                                    value = customHText,
                                    onValueChange = { txt ->
                                        val clean = txt.filter(Char::isDigit).take(4)
                                        customHText = clean
                                        clean.toIntOrNull()?.let { if (it in 360..2160) maxHeight = it }
                                    },
                                    label = { Text("高 px") },
                                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Number),
                                    singleLine = true,
                                    shape = RoundedCornerShape(10.dp),
                                    colors = pcFieldColors(),
                                    modifier = Modifier.weight(1f)
                                )
                            }
                        }
                    }
                    Spacer(Modifier.height(6.dp))
                    Text(
                        "按被控端屏幕取整，超出上限会等比缩放",
                        style = MaterialTheme.typography.bodySmall,
                        color = Pc.text3
                    )
                }

                Spacer(Modifier.height(18.dp))
                PcSectionLabel("画面 · 码率与帧率", trailing = "${bitrateKbps.toInt()} kbps · $fps fps")
                Spacer(Modifier.height(8.dp))
                PcCard {
                    Slider(
                        value = bitrateKbps,
                        onValueChange = { bitrateKbps = it },
                        valueRange = 1000f..12000f,
                        steps = 0,
                        colors = SliderDefaults.colors(
                            thumbColor = Pc.accent,
                            activeTrackColor = Pc.accent,
                            inactiveTrackColor = Pc.surface3
                        )
                    )
                    Row(modifier = Modifier.fillMaxWidth()) {
                        Text("1 Mbps", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
                        Spacer(Modifier.weight(1f))
                        Text("12 Mbps", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
                    }
                    Spacer(Modifier.height(12.dp))
                    FlowRow(
                        horizontalArrangement = Arrangement.spacedBy(8.dp),
                        verticalArrangement = Arrangement.spacedBy(8.dp)
                    ) {
                        FPS_PRESETS.forEach { candidate ->
                            PcChip(label = "$candidate fps", selected = fps == candidate) { fps = candidate }
                        }
                    }
                }

                Spacer(Modifier.height(18.dp))
                PcSectionLabel("连接策略")
                Spacer(Modifier.height(8.dp))
                PcCard(padding = 0.dp) {
                    SettingSwitchRow(
                        title = "优先 IPv6",
                        subtitle = "双栈环境下先试 IPv6 P2P 直连",
                        checked = preferIpv6,
                        onCheckedChange = { preferIpv6 = it }
                    )
                    RowDivider()
                    SettingSwitchRow(
                        title = "断线自动重连",
                        subtitle = "指数退避，最多 5 次",
                        checked = autoReconnect,
                        onCheckedChange = { autoReconnect = it }
                    )
                    RowDivider()
                    SettingSwitchRow(
                        title = "记住已连接电脑密码",
                        subtitle = "首次连接后自动加密保存 ID 与密码 (AndroidKeyStore)",
                        checked = cachePassword,
                        onCheckedChange = { cachePassword = it }
                    )
                }

                Spacer(Modifier.height(18.dp))
                PcSectionLabel("公网组网 (内置 Tailscale)")
                Spacer(Modifier.height(8.dp))
                PcCard(padding = 0.dp) {
                    SettingSwitchRow(
                        title = "启用内置 Tailscale 异地组网",
                        subtitle = "App 内直连私网节点，不占系统 VPN 槽位",
                        checked = tailscaleEnabled,
                        onCheckedChange = { tailscaleEnabled = it }
                    )
                    if (tailscaleEnabled) {
                        RowDivider()
                        val tsStateLabel = when {
                            tailscaleStatus.state == "Running" && tailscaleStatus.ip4.isNotBlank() ->
                                "在线 · ${tailscaleStatus.ip4}"
                            tailscaleStatus.state == "NeedsLogin" -> "未登录"
                            else -> tailscaleStatus.state.ifBlank { "初始化中" }
                        }
                        InfoRow("节点状态", tsStateLabel)
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(start = 14.dp, end = 14.dp, bottom = 12.dp)
                        ) {
                            if (tailscaleStatus.state == "Running") {
                                PcGhostButton(
                                    text = "退出 Tailscale 登录",
                                    modifier = Modifier.fillMaxWidth()
                                ) { onTailscaleLogout() }
                            } else {
                                PcGhostButton(
                                    text = "前往浏览器登录 Tailscale",
                                    modifier = Modifier.fillMaxWidth()
                                ) { onTailscaleLogin() }
                            }
                        }
                    }
                }

                Spacer(Modifier.height(18.dp))
                PcSectionLabel("WireGuard 隧道 (内置)")
                Spacer(Modifier.height(8.dp))
                PcCard(padding = 0.dp) {
                    SettingSwitchRow(
                        title = "启用内嵌 WireGuard 隧道",
                        subtitle = "三层 VPN，仅内网与隧道网段走加密链路",
                        checked = wgStatus.isUp,
                        onCheckedChange = { if (it) requestStartWg() else onStopWg() }
                    )
                    RowDivider()
                    InfoRow("隧道状态", if (wgStatus.isUp) "在线" else "已断开")
                    InfoRow("配置来源", wgStatus.configSource)
                    if (wgStatus.isUp) {
                        InfoRow("收发", "${formatBytes(wgStatus.rxBytes)} ↓ / ${formatBytes(wgStatus.txBytes)} ↑")
                        InfoRow("最近握手", handshakeLabel(wgStatus.lastHandshakeEpochMs))
                    }
                    wgStatus.error?.let { err ->
                        Box(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 6.dp)
                        ) {
                            Text(err, style = MaterialTheme.typography.labelSmall, color = Pc.danger)
                        }
                    }
                    Box(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(start = 14.dp, end = 14.dp, bottom = 12.dp)
                    ) {
                        Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                            PcGhostButton(
                                text = "导入配置",
                                modifier = Modifier.weight(1f)
                            ) {
                                wgImportText = ""
                                showWgImportDialog = true
                            }
                            if (wgStatus.configSource == "导入") {
                                PcGhostButton(
                                    text = "清除配置",
                                    modifier = Modifier.weight(1f)
                                ) { onClearWgImport() }
                            }
                        }
                    }
                }

                Spacer(Modifier.height(18.dp))
                PcSectionLabel("TURN 中继", trailing = "可选")
                Spacer(Modifier.height(8.dp))
                PcCard {
                    Text(
                        "只在双方都拿不到直连地址时使用，留空则走内置 TURN。",
                        style = MaterialTheme.typography.bodySmall,
                        color = Pc.text3
                    )
                    Spacer(Modifier.height(10.dp))
                    OutlinedTextField(
                        value = turnUrl,
                        onValueChange = { turnUrl = it },
                        label = { Text("TURN URL") },
                        placeholder = { Text("turn:1.2.3.4:3478?transport=udp", color = Pc.text3) },
                        singleLine = true,
                        shape = RoundedCornerShape(10.dp),
                        colors = pcFieldColors(),
                        modifier = Modifier.fillMaxWidth()
                    )
                    Spacer(Modifier.height(10.dp))
                    Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                        OutlinedTextField(
                            value = turnUser,
                            onValueChange = { turnUser = it },
                            label = { Text("用户名") },
                            singleLine = true,
                            shape = RoundedCornerShape(10.dp),
                            colors = pcFieldColors(),
                            modifier = Modifier.weight(1f)
                        )
                        OutlinedTextField(
                            value = turnPass,
                            onValueChange = { turnPass = it },
                            label = { Text("密码") },
                            visualTransformation = PasswordVisualTransformation(),
                            singleLine = true,
                            shape = RoundedCornerShape(10.dp),
                            colors = pcFieldColors(),
                            modifier = Modifier.weight(1f)
                        )
                    }
                }

                Spacer(Modifier.height(18.dp))
                PcSectionLabel("关于")
                Spacer(Modifier.height(8.dp))
                PcCard {
                    InfoRow("版本", "1.0")
                    RowDivider()
                    InfoRow("媒体栈", "WebRTC 125.6422.06")
                    RowDivider()
                    InfoRow("鉴权", "Ed25519 + Argon2id · SAS 核验")
                }

                Spacer(Modifier.height(20.dp))
                PcPrimaryButton(
                    text = "保存设置并返回",
                    modifier = Modifier.fillMaxWidth()
                ) {
                    haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                    onSave(
                        AppSettings(
                            defaultMaxWidth = (customWText.toIntOrNull() ?: maxWidth).coerceIn(640, 3840),
                            defaultMaxHeight = (customHText.toIntOrNull() ?: maxHeight).coerceIn(360, 2160),
                            defaultBitrateKbps = bitrateKbps.toInt(),
                            defaultFps = fps,
                            preferIpv6 = preferIpv6,
                            customTurnUrl = turnUrl.trim(),
                            customTurnUser = turnUser.trim(),
                            customTurnPass = turnPass,
                            autoReconnect = autoReconnect,
                            cachePassword = cachePassword,
                            tailscaleEnabled = tailscaleEnabled
                        )
                    )
                    onBack()
                }

                if (showWgImportDialog) {
                    AlertDialog(
                        onDismissRequest = { showWgImportDialog = false },
                        containerColor = Pc.surface,
                        shape = RoundedCornerShape(18.dp),
                        title = { Text("导入 WireGuard 配置", color = Pc.text) },
                        text = {
                            Column {
                                OutlinedTextField(
                                    value = wgImportText,
                                    onValueChange = { wgImportText = it },
                                    placeholder = { Text("[Interface] / [Peer] ...", color = Pc.text3) },
                                    shape = RoundedCornerShape(10.dp),
                                    colors = pcFieldColors(),
                                    minLines = 8,
                                    modifier = Modifier.fillMaxWidth()
                                )
                                Spacer(Modifier.height(8.dp))
                                TextButton(onClick = {
                                    showWgImportDialog = false
                                    showWgScanner = true
                                }) {
                                    Icon(
                                        Icons.Default.QrCodeScanner,
                                        contentDescription = null,
                                        modifier = Modifier.size(18.dp),
                                        tint = Pc.accent
                                    )
                                    Spacer(Modifier.width(6.dp))
                                    Text("扫码导入配置")
                                }
                            }
                        },
                        confirmButton = {
                            TextButton(onClick = {
                                onImportWg(wgImportText)
                                showWgImportDialog = false
                            }) { Text("导入") }
                        },
                        dismissButton = {
                            TextButton(onClick = { showWgImportDialog = false }) { Text("取消") }
                        }
                    )
                }

                Spacer(Modifier.height(28.dp))
            }

            // 扫码页作为全屏覆盖层，置于可滚动 Column 之外，避免被布局约束压缩
            if (showWgScanner) {
                WgQrScannerScreen(
                    onResult = { content ->
                        onImportWg(content)
                        showWgScanner = false
                    },
                    onCancel = { showWgScanner = false }
                )
            }
        }
        }
    }
}

@Composable
private fun pcFieldColors() = OutlinedTextFieldDefaults.colors(
    focusedTextColor = Pc.text,
    unfocusedTextColor = Pc.text,
    focusedContainerColor = Pc.surface,
    unfocusedContainerColor = Pc.surface2,
    cursorColor = Pc.accent,
    focusedBorderColor = Pc.accent,
    unfocusedBorderColor = Pc.borderStrong,
    focusedLabelColor = Pc.accent,
    unfocusedLabelColor = Pc.text3
)

@Composable
private fun RowDivider() {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 14.dp)
            .height(1.dp)
            .background(Pc.line)
    )
}

@Composable
private fun SettingSwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(start = 16.dp, end = 10.dp, top = 12.dp, bottom = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.SpaceBetween
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                color = Pc.text,
                fontWeight = FontWeight.Medium
            )
            Text(text = subtitle, style = MaterialTheme.typography.labelSmall, color = Pc.text3)
        }
        Switch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            colors = SwitchDefaults.colors(
                checkedThumbColor = Color.White,
                checkedTrackColor = Pc.green,
                checkedBorderColor = Pc.green,
                uncheckedThumbColor = Color.White,
                uncheckedTrackColor = Pc.borderStrong,
                uncheckedBorderColor = Pc.borderStrong
            )
        )
    }
}

@Composable
private fun InfoRow(label: String, value: String) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 14.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Text(label, style = MaterialTheme.typography.bodyLarge, color = Pc.text2)
        Spacer(Modifier.weight(1f))
        Text(
            value,
            style = MaterialTheme.typography.labelMedium,
            color = Pc.text3,
            fontFamily = Pc.mono
        )
    }
}

@Composable
private fun SettingNavRow(
    title: String,
    subtitle: String,
    onClick: () -> Unit
) {
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clickable(onClick = onClick)
            .padding(start = 16.dp, end = 16.dp, top = 14.dp, bottom = 14.dp),
        verticalAlignment = Alignment.CenterVertically
    ) {
        Column(modifier = Modifier.weight(1f)) {
            Text(
                text = title,
                style = MaterialTheme.typography.titleMedium,
                color = Pc.text,
                fontWeight = FontWeight.Medium
            )
            Text(text = subtitle, style = MaterialTheme.typography.labelSmall, color = Pc.text3)
        }
        Text(text = "›", style = MaterialTheme.typography.titleLarge, color = Pc.text3)
    }
}

private fun formatBytes(b: Long): String {
    if (b <= 0) return "0 B"
    val kb = b / 1024.0
    val mb = kb / 1024.0
    val gb = mb / 1024.0
    return when {
        gb >= 1 -> "%.2f GB".format(gb)
        mb >= 1 -> "%.1f MB".format(mb)
        kb >= 1 -> "%.1f KB".format(kb)
        else -> "$b B"
    }
}

private fun handshakeLabel(epochMs: Long): String {
    if (epochMs <= 0) return "—"
    val diff = System.currentTimeMillis() - epochMs
    if (diff < 0) return "刚握手"
    val sec = diff / 1000
    return when {
        sec < 60 -> "${sec}s 前"
        sec < 3600 -> "${sec / 60}m 前"
        else -> "${sec / 3600}h 前"
    }
}
