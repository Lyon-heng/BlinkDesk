package com.agilecapsule.remotepc.host

import android.Manifest
import android.app.Activity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.provider.Settings
import android.widget.Toast
import androidx.core.content.ContextCompat
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.ContentCopy
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import androidx.compose.ui.window.Dialog
import androidx.compose.ui.window.DialogProperties
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import com.agilecapsule.remotepc.net.LanHost
import com.agilecapsule.remotepc.ui.parseInviteToken
import com.agilecapsule.remotepc.ui.theme.Pc
import com.agilecapsule.remotepc.ui.theme.PcCard
import com.agilecapsule.remotepc.ui.theme.PcGhostButton
import com.agilecapsule.remotepc.ui.theme.StatusDot
import com.agilecapsule.remotepc.ui.wg.WgQrScannerScreen
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * 「网络与中继」tab 里的手机被控入口卡片。
 *
 * - 展示 6 位短码 + 8 位连接密码，可复制给电脑端输入；
 * - 开关负责申请 MediaProjection 录屏权限并启动 HostService；
 * - 「附近电脑」自动列出同一 Wi-Fi 下的电脑，点选即用该地址启动被控，无需手填 IP；
 * - 「扫码配对被控电脑」复用 App 内已有的 ML Kit 扫码能力，识别 ws 地址或 pcremote:// 口令；
 * - 无障碍授权按钮跳系统无障碍设置，并实时显示是否已开启；
 * - 状态文本跟随 HostRuntime（未启动 / 寻找电脑 / 等待连接 / 已连接 / 已停止）。
 */
@Composable
fun HostSettingsCard(
    signalingUrl: String,
    modifier: Modifier = Modifier
) {
    val context = LocalContext.current
    val clipboard = LocalClipboardManager.current
    val identity = remember { HostIdentity.load(context) }
    val status by HostRuntime.status.collectAsState()
    val standby by HostStandbyManager.state.collectAsState()
    val resolvedUrl = remember(signalingUrl) { resolveHostSignalingUrl(context, signalingUrl) }
    val scope = rememberCoroutineScope()
    var showAdvancedBind by remember { mutableStateOf(false) }

    var accessibilityEnabled by remember {
        mutableStateOf(HostAccessibilityService.isEnabled(context))
    }
    // 从系统无障碍设置返回时刷新授权状态。
    val lifecycleOwner = LocalContext.current as? LifecycleOwner
    DisposableEffect(lifecycleOwner) {
        val owner = lifecycleOwner
        if (owner == null) {
            onDispose { }
        } else {
            val observer = LifecycleEventObserver { _, event ->
                if (event == Lifecycle.Event.ON_RESUME) {
                    accessibilityEnabled = HostAccessibilityService.isEnabled(context)
                }
            }
            owner.lifecycle.addObserver(observer)
            onDispose { owner.lifecycle.removeObserver(observer) }
        }
    }

    var nearby by remember { mutableStateOf<List<LanHost>>(emptyList()) }
    var discovering by remember { mutableStateOf(false) }
    var showScanner by remember { mutableStateOf(false) }
    /** 用户点选附近电脑 / 扫码得到的地址；为空时沿用解析出的信令地址。 */
    var pickedUrl by remember { mutableStateOf("") }
    var pendingUrl by remember { mutableStateOf<String?>(null) }
    val effectiveUrl = pickedUrl.ifBlank { resolvedUrl }

    fun refreshNearby() {
        if (discovering) return
        discovering = true
        scope.launch {
            val found = runCatching { HostLan.discoverComputers(1500) }.getOrDefault(emptyList())
            nearby = found
            discovering = false
        }
    }

    // 进入卡片就主动搜一次同一 Wi-Fi 下的电脑。
    LaunchedEffect(Unit) { refreshNearby() }

    val projectionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        val target = pendingUrl ?: ""
        pendingUrl = null
        val data = result.data
        if (result.resultCode == Activity.RESULT_OK && data != null) {
            HostService.start(context, data, target)
        } else {
            Toast.makeText(context, "未获得录屏权限，无法开启被控", Toast.LENGTH_SHORT).show()
        }
    }

    fun launchScreenCaptureOnly() {
        val manager = runCatching {
            context.getSystemService(MediaProjectionManager::class.java)
        }.getOrNull()
        val intent = runCatching { manager?.createScreenCaptureIntent() }.getOrNull()
        if (intent != null) {
            projectionLauncher.launch(intent)
        } else {
            pendingUrl = null
            Toast.makeText(context, "无法申请录屏权限", Toast.LENGTH_SHORT).show()
        }
    }

    val audioPermLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { _ ->
        // 无论是否允许音频权限，都继续发起录屏授权；允许时电脑端即可同步播放手机声音
        launchScreenCaptureOnly()
    }

    fun requestProjection(targetUrl: String) {
        pendingUrl = targetUrl
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q &&
            ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO)
            != PackageManager.PERMISSION_GRANTED
        ) {
            audioPermLauncher.launch(Manifest.permission.RECORD_AUDIO)
        } else {
            launchScreenCaptureOnly()
        }
    }

    /** 选中一台电脑并走与开关一致的启动流程（仍需用户点系统录屏授权）。 */
    fun startWith(targetUrl: String) {
        // 已经在这台电脑上运行时不重复重启，避免误触把正常会话打断。
        if (status.running && effectiveUrl == targetUrl) return
        pickedUrl = targetUrl
        if (status.running) {
            // 已在被控：先停掉旧连接，等它完全退出后再用新电脑启动，避免新启动被忽略。
            HostService.stop(context)
            scope.launch {
                var waited = 0
                while (HostRuntime.status.value.running && waited < 3000) {
                    delay(150)
                    waited += 150
                }
                requestProjection(targetUrl)
            }
        } else {
            requestProjection(targetUrl)
        }
    }

    fun copyToClipboard(text: String) {
        clipboard.setText(AnnotatedString(text))
        Toast.makeText(context, "已复制", Toast.LENGTH_SHORT).show()
    }

    PcCard(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    "手机被控（免 ADB）",
                    style = MaterialTheme.typography.titleMedium,
                    color = Pc.text
                )
                Text(
                    "MediaProjection 录屏 + WebRTC 推流 + 无障碍注入",
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3
                )
            }
            StatusDot(
                active = status.running && status.phase != HostPhase.ERROR,
                size = 7.dp
            )
            Spacer(Modifier.width(5.dp))
            Text(
                phaseLabel(status),
                style = MaterialTheme.typography.labelSmall,
                color = when (status.phase) {
                    HostPhase.CONNECTED -> Pc.green
                    HostPhase.WAITING, HostPhase.STARTING -> Pc.accent
                    HostPhase.ERROR -> Pc.danger
                    HostPhase.STOPPED -> Pc.text3
                },
                fontWeight = FontWeight.SemiBold,
                maxLines = 1
            )
        }

        Spacer(Modifier.height(12.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            horizontalArrangement = Arrangement.spacedBy(10.dp)
        ) {
            HostCredentialTile(
                eyebrow = "PAIR CODE",
                label = "6 位短码",
                value = identity.pairCode,
                accentTile = false,
                modifier = Modifier.weight(1f),
                onCopy = { copyToClipboard(identity.pairCode) }
            )
            HostCredentialTile(
                eyebrow = "PASSWORD",
                label = "8 位密码",
                value = identity.password,
                accentTile = true,
                modifier = Modifier.weight(1f),
                onCopy = { copyToClipboard(identity.password) }
            )
        }
        Spacer(Modifier.height(6.dp))
        Text(
            if (standby.standbyActive) {
                "已自动待命：打开 App 后同局域网电脑和其他手机可直接发现并点击发起远控，无需挑选电脑；首次连接时点一次系统「允许」即可。"
            } else {
                "开启后，另一台手机或电脑在同一 Wi-Fi 下可直接扫描发现并控制本机；也可输入短码 + 密码连接。"
            },
            style = MaterialTheme.typography.labelSmall,
            color = if (standby.standbyActive) Pc.accent else Pc.text3
        )
        val directWs = status.localWsUrl.ifBlank { standby.localWsUrl }
        if (directWs.isNotBlank()) {
            Spacer(Modifier.height(8.dp))
            PcGhostButton(
                text = "复制本机直连口令（${directWs.removePrefix("ws://").removeSuffix("/ws")}）",
                onClick = {
                    val wsEnc = java.net.URLEncoder.encode(directWs, "UTF-8")
                    val invite = "pcremote://connect?ws=$wsEnc&id=${identity.pairCode}&pwd=${identity.password}"
                    copyToClipboard(invite)
                },
                modifier = Modifier.fillMaxWidth()
            )
        }

        Spacer(Modifier.height(12.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    "提前开启免弹窗被控",
                    style = MaterialTheme.typography.labelLarge,
                    color = Pc.text
                )
                Text(
                    if (status.running) statusText(status)
                    else "关闭时也能被电脑发现，发起远控时按需弹一次允许；开启后连入零弹窗",
                    style = MaterialTheme.typography.labelSmall,
                    color = if (status.phase == HostPhase.CONNECTED) Pc.green else Pc.text3,
                    maxLines = 2
                )
            }
            Switch(
                checked = status.running,
                onCheckedChange = { checked ->
                    if (checked) {
                        if (!status.running) {
                            // 局域网直连无需挑选电脑，直接传空字符串复用本机 8445 直连信令
                            requestProjection("")
                        }
                    } else {
                        HostService.stop(context)
                    }
                },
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

        Spacer(Modifier.height(10.dp))
        PcGhostButton(
            text = if (showAdvancedBind) "收起高级：跨网绑定外部信令电脑 ▲" else "高级：跨网/公网绑定指定电脑（可选） ▼",
            modifier = Modifier.fillMaxWidth()
        ) {
            showAdvancedBind = !showAdvancedBind
            if (showAdvancedBind && nearby.isEmpty()) refreshNearby()
        }
        if (showAdvancedBind) {
            Spacer(Modifier.height(10.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        "附近电脑（可选外部信令）",
                        style = MaterialTheme.typography.labelLarge,
                        color = Pc.text
                    )
                    Text(
                        when {
                            discovering -> "正在搜索同一 Wi-Fi 下的电脑…"
                            nearby.isEmpty() -> "未发现电脑，请确认电脑端 BlinkDesk 已打开"
                            else -> "仅跨网或旧版电脑需要；同局域网直接点电脑端连接即可"
                        },
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.text3,
                        maxLines = 2
                    )
                }
                IconButton(onClick = { refreshNearby() }, enabled = !discovering) {
                    Icon(
                        Icons.Default.Refresh,
                        contentDescription = "刷新附近电脑",
                        tint = if (discovering) Pc.text3 else Pc.accent,
                        modifier = Modifier.size(18.dp)
                    )
                }
            }
            nearby.forEach { host ->
                Spacer(Modifier.height(6.dp))
                NearbyComputerRow(
                    name = host.name.ifBlank { host.deviceId },
                    ip = host.ip,
                    selected = effectiveUrl == host.wsUrl,
                    onClick = { startWith(host.wsUrl) }
                )
            }

            Spacer(Modifier.height(10.dp))
            PcGhostButton(text = "扫码配对外部信令电脑", modifier = Modifier.fillMaxWidth()) {
                showScanner = true
            }
        }

        Spacer(Modifier.height(10.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    "无障碍授权",
                    style = MaterialTheme.typography.labelLarge,
                    color = Pc.text
                )
                Text(
                    if (accessibilityEnabled) {
                        "已开启：可点按 / 滑动 / 键盘输入"
                    } else {
                        "未开启：只能看画面，无法点击或输入"
                    },
                    style = MaterialTheme.typography.labelSmall,
                    color = if (accessibilityEnabled) Pc.green else Pc.warn,
                    maxLines = 2
                )
            }
            PcGhostButton(
                text = if (accessibilityEnabled) "已授权" else "去授权",
                modifier = Modifier.width(96.dp)
            ) {
                runCatching {
                    context.startActivity(
                        Intent(Settings.ACTION_ACCESSIBILITY_SETTINGS)
                            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    )
                }.onFailure {
                    Toast.makeText(context, "无法打开无障碍设置", Toast.LENGTH_SHORT).show()
                }
            }
        }

        Spacer(Modifier.height(10.dp))
        Surface(
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(10.dp),
            color = Pc.surface2,
            border = BorderStroke(1.dp, Pc.line)
        ) {
            Column(modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp)) {
                Text(
                    "信令地址",
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3
                )
                Text(
                    effectiveUrl,
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
        }
        if (status.detail.isNotBlank()) {
            Spacer(Modifier.height(8.dp))
            Text(
                status.detail,
                style = MaterialTheme.typography.labelSmall,
                color = if (status.phase == HostPhase.ERROR) Pc.danger else Pc.text3,
                maxLines = 2
            )
        }
    }

    NectarLinkCard(modifier = Modifier.padding(top = 12.dp))

    if (showScanner) {
        Dialog(
            onDismissRequest = { showScanner = false },
            properties = DialogProperties(usePlatformDefaultWidth = false)
        ) {
            WgQrScannerScreen(
                title = "扫描被控电脑二维码",
                hint = "对准电脑端「手机被控」中的二维码，自动识别",
                onResult = { raw ->
                    showScanner = false
                    val ws = extractSignalingUrl(raw)
                    if (ws.isNullOrBlank()) {
                        Toast.makeText(context, "二维码内容无法识别为信令地址", Toast.LENGTH_SHORT).show()
                    } else {
                        Toast.makeText(context, "已识别电脑地址，请授权录屏", Toast.LENGTH_SHORT).show()
                        startWith(ws)
                    }
                },
                onCancel = { showScanner = false }
            )
        }
    }
}

@Composable
private fun NearbyComputerRow(
    name: String,
    ip: String,
    selected: Boolean,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(10.dp),
        color = if (selected) Pc.accentSoft else Pc.surface2,
        border = BorderStroke(1.dp, if (selected) Pc.accentBorder else Pc.line)
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(horizontal = 10.dp, vertical = 9.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            StatusDot(active = selected, size = 6.dp)
            Spacer(Modifier.width(8.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    name,
                    style = MaterialTheme.typography.labelLarge,
                    color = if (selected) Pc.accent else Pc.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                Text(
                    ip,
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3,
                    maxLines = 1
                )
            }
            Text(
                "连接 ›",
                style = MaterialTheme.typography.labelSmall,
                color = if (selected) Pc.accent else Pc.text3,
                fontWeight = FontWeight.SemiBold
            )
        }
    }
}

@Composable
private fun HostCredentialTile(
    eyebrow: String,
    label: String,
    value: String,
    accentTile: Boolean,
    modifier: Modifier = Modifier,
    onCopy: () -> Unit
) {
    Surface(
        onClick = onCopy,
        modifier = modifier,
        shape = RoundedCornerShape(18.dp),
        color = if (accentTile) Pc.promptBg.copy(alpha = 0.74f) else Pc.glassSubtile,
        border = BorderStroke(1.dp, if (accentTile) Pc.accentBorder.copy(alpha = 0.72f) else Pc.glassRim)
    ) {
        Column(modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp)) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Text(
                    eyebrow,
                    style = MaterialTheme.typography.labelSmall,
                    color = if (accentTile) Pc.accent else Pc.text3,
                    modifier = Modifier.weight(1f),
                    maxLines = 1
                )
                Icon(
                    Icons.Default.ContentCopy,
                    contentDescription = "复制$label",
                    tint = Pc.accent,
                    modifier = Modifier.size(14.dp)
                )
            }
            Spacer(Modifier.height(4.dp))
            Text(
                value,
                style = MaterialTheme.typography.titleLarge.copy(
                    fontFamily = Pc.mono,
                    fontWeight = FontWeight.Bold
                ),
                color = Pc.text,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis
            )
            Text(
                label,
                style = MaterialTheme.typography.labelSmall,
                color = Pc.text3,
                maxLines = 1
            )
        }
    }
}

private fun phaseLabel(status: HostStatus): String = when (status.phase) {
    HostPhase.CONNECTED -> "已连接"
    HostPhase.WAITING -> "等待连接"
    HostPhase.STARTING -> "启动中"
    HostPhase.ERROR -> "异常"
    HostPhase.STOPPED -> if (status.detail.isNotBlank()) "已停止" else "未启动"
}

private fun statusText(status: HostStatus): String = when (status.phase) {
    HostPhase.CONNECTED -> "已连接（${status.clientName.ifBlank { "电脑端" }}）"
    HostPhase.WAITING -> "等待连接"
    HostPhase.STARTING -> status.detail.ifBlank { "启动中…" }
    HostPhase.ERROR -> "异常：${status.detail}"
    HostPhase.STOPPED -> if (status.detail.isNotBlank()) "已停止" else "未启动"
}

/**
 * NectarLink 引擎卡片：启动/停止 core 节点、生成配对链接、确认 6 位配对码。
 * 与上面的 WebRTC 被控链路并行运行，互不影响。
 */
@Composable
private fun NectarLinkCard(modifier: Modifier = Modifier) {
    val context = LocalContext.current
    val clipboard = LocalClipboardManager.current
    val status by NectarRuntime.status.collectAsState()
    val scope = rememberCoroutineScope()
    val running = status.phase != NectarPhase.STOPPED

    PcCard(modifier = modifier.fillMaxWidth()) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    "NectarLink 引擎",
                    style = MaterialTheme.typography.titleMedium,
                    color = Pc.text
                )
                Text(
                    "新会话内核（Rust core）· 与 WebRTC 并行",
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3
                )
            }
            StatusDot(active = status.phase == NectarPhase.RUNNING, size = 7.dp)
            Spacer(Modifier.width(5.dp))
            Text(
                when (status.phase) {
                    NectarPhase.RUNNING -> "运行中"
                    NectarPhase.STARTING -> "启动中"
                    NectarPhase.ERROR -> "异常"
                    NectarPhase.STOPPED -> "未启动"
                },
                style = MaterialTheme.typography.labelSmall,
                color = when (status.phase) {
                    NectarPhase.RUNNING -> Pc.green
                    NectarPhase.STARTING -> Pc.accent
                    NectarPhase.ERROR -> Pc.danger
                    NectarPhase.STOPPED -> Pc.text3
                },
                fontWeight = FontWeight.SemiBold
            )
        }

        Spacer(Modifier.height(12.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text("启动引擎", style = MaterialTheme.typography.labelLarge, color = Pc.text)
                Text(
                    status.detail.ifBlank { if (running) "等待电脑连接" else "启动后可由电脑配对并投屏" },
                    style = MaterialTheme.typography.labelSmall,
                    color = if (status.phase == NectarPhase.ERROR) Pc.danger else Pc.text3,
                    maxLines = 2
                )
            }
            Switch(
                checked = running,
                onCheckedChange = { checked ->
                    if (checked) {
                        NectarHostService.start(context)
                    } else {
                        NectarRuntime.cancelPairing()
                        NectarHostService.stop(context)
                    }
                },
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

        if (status.phase == NectarPhase.RUNNING) {
            Spacer(Modifier.height(10.dp))
            PcGhostButton(
                text = if (status.pairingLink.isBlank()) "生成配对码" else "刷新配对码",
                modifier = Modifier.fillMaxWidth()
            ) {
                scope.launch { NectarRuntime.generatePairingLink() }
            }

            if (status.pairingLink.isNotBlank()) {
                Spacer(Modifier.height(8.dp))
                Surface(
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(10.dp),
                    color = Pc.surface2,
                    border = BorderStroke(1.dp, Pc.line)
                ) {
                    Column(modifier = Modifier.padding(horizontal = 10.dp, vertical = 8.dp)) {
                        Text("配对链接（电脑端读取一次）", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
                        Text(
                            status.pairingLink,
                            style = MaterialTheme.typography.labelSmall,
                            color = Pc.text,
                            maxLines = 4,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }
                Spacer(Modifier.height(6.dp))
                PcGhostButton(text = "复制配对链接", modifier = Modifier.fillMaxWidth()) {
                    clipboard.setText(AnnotatedString(status.pairingLink))
                    Toast.makeText(context, "已复制配对链接", Toast.LENGTH_SHORT).show()
                }
            }

            if (status.pairingCode.isNotBlank()) {
                Spacer(Modifier.height(10.dp))
                Text("电脑端显示的 6 位配对码", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
                Text(
                    status.pairingCode,
                    style = MaterialTheme.typography.headlineMedium.copy(
                        fontFamily = Pc.mono,
                        fontWeight = FontWeight.SemiBold
                    ),
                    color = Pc.text
                )
                Spacer(Modifier.height(6.dp))
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    horizontalArrangement = Arrangement.spacedBy(8.dp)
                ) {
                    PcGhostButton(text = "一致，确认", modifier = Modifier.weight(1f)) {
                        NectarRuntime.confirmPairing(true)
                    }
                    PcGhostButton(text = "不一致", modifier = Modifier.weight(1f)) {
                        NectarRuntime.confirmPairing(false)
                    }
                }
            }

            if (status.devices.isNotEmpty()) {
                Spacer(Modifier.height(12.dp))
                Text("已配对电脑", style = MaterialTheme.typography.labelLarge, color = Pc.text)
                status.devices.forEach { device ->
                    Spacer(Modifier.height(6.dp))
                    Row(
                        modifier = Modifier.fillMaxWidth(),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        StatusDot(active = device.online, size = 6.dp)
                        Spacer(Modifier.width(8.dp))
                        Text(
                            device.name,
                            style = MaterialTheme.typography.labelLarge,
                            color = Pc.text,
                            modifier = Modifier.weight(1f),
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                        Text(
                            if (device.online) "已连接" else "离线",
                            style = MaterialTheme.typography.labelSmall,
                            color = if (device.online) Pc.green else Pc.text3
                        )
                    }
                }
            }
        }
    }
}

/**
 * 扫码内容解析：
 * 1. 纯信令地址（`ws://...` / `wss://...`）；
 * 2. `pcremote://connect?...&ws=...` 口令，从 query 里取 `ws`（复用现有口令解析，含 URL 解码）。
 */
private fun extractSignalingUrl(raw: String): String? {
    val trimmed = raw.trim()
    if (trimmed.isEmpty()) return null
    if (trimmed.startsWith("ws://", ignoreCase = true) ||
        trimmed.startsWith("wss://", ignoreCase = true)
    ) {
        return trimmed
    }
    val fromInvite = runCatching { parseInviteToken(trimmed)?.wsUrl }.getOrNull()
    return fromInvite?.trim()?.takeIf { it.isNotEmpty() }
}

/**
 * 解析被控端要连的信令地址：
 * 1. 优先使用界面当前填写的 ws 地址（非占位值）；
 * 2. 退回到现有 App 保存的 last_ws_url；
 * 3. 如果用户填了「服务器地址」覆盖，则把主机替换成该 IP（端口与路径不变）。
 */
private fun resolveHostSignalingUrl(context: Context, current: String): String {
    val prefs = context.getSharedPreferences("remotepc_ip_override", Context.MODE_PRIVATE)
    val candidate = current.trim()
        .takeIf { it.isNotEmpty() && it != HOST_URL_PLACEHOLDER }
        ?: prefs.getString("last_ws_url", "").orEmpty().trim().takeIf { it.isNotEmpty() }
        ?: HOST_URL_PLACEHOLDER

    val overrideIp = prefs.getString("server_ip", "").orEmpty().trim()
    if (overrideIp.isEmpty()) return candidate
    val uri = runCatching { java.net.URI(candidate) }.getOrNull() ?: return candidate
    // 信令地址本身已是 IP 字面量时不需要「服务器地址覆盖」：覆盖项是给域名防污染用的，
    // 直接套用会把 IPv4 信令误改成 IPv6（或反之），导致被控端注册不上。
    val hostPart = uri.host.orEmpty()
    val isIpLiteral = hostPart.contains(':') ||
        Regex("^(\\d{1,3}\\.){3}\\d{1,3}$").matches(hostPart)
    if (isIpLiteral) return candidate
    val scheme = uri.scheme ?: "ws"
    val port = if (uri.port > 0) ":${uri.port}" else ""
    val path = uri.rawPath?.takeIf { it.isNotBlank() } ?: "/ws"
    val literal = if (overrideIp.contains(':')) "[$overrideIp]" else overrideIp
    return "$scheme://$literal$port$path"
}
