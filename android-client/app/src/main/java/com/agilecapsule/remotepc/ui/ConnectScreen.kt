package com.agilecapsule.remotepc.ui

import android.app.Activity
import android.content.Intent
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.expandVertically
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkVertically
import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.filled.Add
import androidx.compose.material.icons.filled.ContentPaste
import androidx.compose.material.icons.filled.Delete
import androidx.compose.material.icons.filled.Monitor
import androidx.compose.material.icons.filled.Refresh
import androidx.compose.material.icons.filled.Search
import androidx.compose.material.icons.filled.Security
import androidx.compose.material.icons.filled.Settings
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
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
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalClipboardManager
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.LifecycleEventObserver
import androidx.lifecycle.LifecycleOwner
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.agilecapsule.remotepc.contract.AccessRouteKind
import com.agilecapsule.remotepc.contract.EndpointClassifier
import com.agilecapsule.remotepc.net.LanDiscovery
import com.agilecapsule.remotepc.contract.LinkCategory
import com.agilecapsule.remotepc.contract.OnlineDeviceDto
import com.agilecapsule.remotepc.contract.RemoteSessionUiState
import com.agilecapsule.remotepc.contract.SavedDeviceRecord
import com.agilecapsule.remotepc.contract.SavedRouteCredential
import com.agilecapsule.remotepc.host.HostSettingsCard
import com.agilecapsule.remotepc.wg.WgStatus
import com.agilecapsule.remotepc.ui.theme.AppBrandMark
import com.agilecapsule.remotepc.ui.theme.BentoKpiTile
import com.agilecapsule.remotepc.ui.theme.DeviceCircleBadge
import com.agilecapsule.remotepc.ui.theme.LiquidGlassBackdrop
import com.agilecapsule.remotepc.ui.theme.MiniDesktopThumb
import com.agilecapsule.remotepc.ui.theme.Pc
import com.agilecapsule.remotepc.ui.theme.PcCard
import com.agilecapsule.remotepc.ui.theme.PcChip
import com.agilecapsule.remotepc.ui.theme.PcGhostButton
import com.agilecapsule.remotepc.ui.theme.PcGlassCard
import com.agilecapsule.remotepc.ui.theme.PcPrimaryButton
import com.agilecapsule.remotepc.ui.theme.PcSectionLabel
import com.agilecapsule.remotepc.ui.theme.PcSegmentedCodeInput
import com.agilecapsule.remotepc.ui.theme.StatusDot
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.net.Inet4Address
import java.net.URI

data class ParsedInviteToken(
    val wsUrl: String,
    val tsWsUrl: String = "",
    val deviceIdOrCode: String,
    val password: String
)

internal fun parseInviteToken(raw: String): ParsedInviteToken? {
    val trimmed = raw.trim()
    val startIdx = trimmed.indexOf("pcremote://")
    if (startIdx < 0) return null
    val uriStr = trimmed.substring(startIdx).lineSequence().firstOrNull()?.trim() ?: return null
    val uri = runCatching { URI(uriStr) }.getOrNull() ?: return null
    val query = uri.rawQuery ?: return null
    val params = query.split("&").mapNotNull { pair ->
        val idx = pair.indexOf('=')
        if (idx <= 0) null else pair.substring(0, idx) to java.net.URLDecoder.decode(pair.substring(idx + 1), "UTF-8")
    }.toMap()
    val ws = params["ws"]?.trim().orEmpty()
    val ts = params["ts"]?.trim().orEmpty()
    val id = params["id"]?.trim().orEmpty()
    val pwd = params["pwd"]?.trim().orEmpty()
    if (ws.isEmpty() && ts.isEmpty() && id.isEmpty() && pwd.isEmpty()) return null
    return ParsedInviteToken(wsUrl = ws, tsWsUrl = ts, deviceIdOrCode = id, password = pwd)
}

private const val PLACEHOLDER_WS_URL = "ws://192.168.1.100:8443/ws"

/** 与 RemoteViewModel 共用的"服务器 IP 覆盖"存储。 */
private const val IP_OVERRIDE_PREFS = "remotepc_ip_override"
private const val IP_OVERRIDE_KEY = "server_ip"

private fun findMatchingSaved(
    savedDevices: List<SavedDeviceRecord>,
    idOrCode: String,
    targetWsUrl: String = ""
): SavedDeviceRecord? {
    val cleanId = idOrCode.trim()
    if (cleanId.isNotEmpty()) {
        savedDevices.firstOrNull {
            it.deviceId == cleanId || (it.pairCode.isNotBlank() && it.pairCode.equals(cleanId, ignoreCase = true))
        }?.let { return it }
    }
    val cleanUrl = targetWsUrl.trim()
    if (cleanUrl.isNotEmpty() && cleanUrl != PLACEHOLDER_WS_URL) {
        savedDevices.firstOrNull { saved ->
            saved.wsUrl.equals(cleanUrl, ignoreCase = true) ||
                saved.lanWsUrl.equals(cleanUrl, ignoreCase = true) ||
                saved.publicWsUrl.equals(cleanUrl, ignoreCase = true) ||
                saved.tsWsUrl.equals(cleanUrl, ignoreCase = true)
        }?.let { return it }
    }
    return null
}

@Composable
fun ConnectScreen(
    uiState: RemoteSessionUiState,
    onQueryDevicesClick: (wsUrl: String) -> Unit,
    onConnectClick: (wsUrl: String, deviceId: String, password: String) -> Unit,
    onSelectLinkMode: (LinkCategory) -> Unit = {},
    onDeleteSavedDevice: (deviceId: String) -> Unit,
    onToggleCachePassword: (Boolean) -> Unit = {},
    onTailscaleLogin: () -> Unit = {},
    onTailscaleLogout: () -> Unit = {},
    onTailscaleRefresh: () -> Unit = {},
    onDiscoverLan: () -> Unit = {},
    wgStatus: com.agilecapsule.remotepc.wg.WgStatus = com.agilecapsule.remotepc.wg.WgStatus(),
    onPrepareWgPermission: () -> android.content.Intent? = { null },
    onStartWg: () -> Unit = {},
    onStopWg: () -> Unit = {},
    onOpenSettings: () -> Unit
) {
    val clipboardManager = LocalClipboardManager.current
    val haptic = LocalHapticFeedback.current
    val latestSaved = uiState.savedDevices.firstOrNull()
    val matchedOnline = latestSaved?.let { saved ->
        uiState.onlineDevices.firstOrNull { online ->
            online.deviceId == saved.deviceId ||
                (saved.pairCode.isNotBlank() && online.pairCode.equals(saved.pairCode, ignoreCase = true))
        }
    }
    var wsUrl by remember {
        val initial = latestSaved?.savedRoutes()
            ?.firstOrNull { it.route == AccessRouteKind.LAN }
            ?.wsUrl
            ?.takeIf { it.isNotBlank() }
            ?: latestSaved?.wsUrl
            ?: PLACEHOLDER_WS_URL
        mutableStateOf(normalizeSignalingUrl(initial))
    }
    var tsWsUrlHint by remember { mutableStateOf("") }
    var deviceId by remember {
        mutableStateOf(latestSaved?.deviceId ?: "")
    }
    var password by remember {
        mutableStateOf(latestSaved?.resolvePasswordForUrl(latestSaved.wsUrl) ?: "")
    }
    // 手动连接独立输入态：不与左侧点选的局域网免密设备 ID / 64 位口令互相串扰
    var manualCode by remember { mutableStateOf("") }
    var manualPassword by remember { mutableStateOf("") }
    var manualMode by remember { mutableStateOf(false) }
    var inviteParseNotice by remember { mutableStateOf<String?>(null) }
    var networkOpen by remember { mutableStateOf(false) }

    LaunchedEffect(latestSaved?.deviceId, latestSaved?.cachedPassword, latestSaved?.wsUrl) {
        if (latestSaved != null) {
            if (wsUrl == PLACEHOLDER_WS_URL || wsUrl.isBlank()) {
                wsUrl = latestSaved.wsUrl
            }
            if (deviceId.isBlank()) {
                deviceId = latestSaved.deviceId
            }
            val savedPwd = latestSaved.resolvePasswordForUrl(wsUrl)
            if (password.isBlank() && savedPwd.isNotEmpty()) {
                password = savedPwd
            }
        }
    }

    LaunchedEffect(uiState.onlineDevices, uiState.savedDevices, wsUrl) {
        val onlineMatch = uiState.onlineDevices.firstNotNullOfOrNull { online ->
            val saved = findMatchingSaved(uiState.savedDevices, online.deviceId, wsUrl)
            if (saved != null) online to saved else null
        }
        if (onlineMatch != null) {
            val (online, saved) = onlineMatch
            if (deviceId.isBlank()) {
                deviceId = online.deviceId
            }
            val resolvedPwd = saved.resolvePasswordForUrl(wsUrl)
            if (password.isBlank() && resolvedPwd.isNotEmpty()) {
                password = resolvedPwd
            }
        }
    }

    val screenContext = LocalContext.current

    // 启动 App 即扫描当前 Wi-Fi 下的信令地址与局域网设备，不再盲查过期的旧 IP
    LaunchedEffect(Unit) {
        if (wsUrl == PLACEHOLDER_WS_URL || wsUrl.isBlank()) {
            val localIp = withContext(Dispatchers.IO) { currentWifiIpv4(screenContext) }
            val subnetWs = localIp?.let { rewriteHostToSubnet(PLACEHOLDER_WS_URL, it) }
            if (!subnetWs.isNullOrBlank()) {
                wsUrl = subnetWs
            }
        }
        onDiscoverLan()
    }

    // 扫描到当前 Wi-Fi 下的电脑后，自动把信令地址同步为当前 Wi-Fi 真实地址；
    // 新手机首次启动时顺手自动选中第一台设备，点「发起远程控制」即可直连。
    LaunchedEffect(uiState.lanDevices) {
        val lanPc = uiState.lanDevices.firstOrNull { host ->
            !host.isAndroid && host.wsUrl.isNotBlank() && latestSaved != null &&
                (host.deviceId == latestSaved.deviceId ||
                    (latestSaved.pairCode.isNotBlank() && host.pairCode.equals(latestSaved.pairCode, ignoreCase = true)))
        } ?: uiState.lanDevices.firstOrNull { !it.isAndroid && it.wsUrl.isNotBlank() }

        if (lanPc != null) {
            val isCurrentUrlLanOrPlaceholder = wsUrl.isBlank() ||
                wsUrl == PLACEHOLDER_WS_URL ||
                EndpointClassifier.classify(wsUrl) == AccessRouteKind.LAN
            if (isCurrentUrlLanOrPlaceholder && !wsUrl.equals(lanPc.wsUrl, ignoreCase = true)) {
                wsUrl = lanPc.wsUrl
            }
            if (deviceId.isBlank()) {
                deviceId = lanPc.deviceId
                if (password.isBlank() && lanPc.passwordless && lanPc.lanSecret.isNotBlank()) {
                    password = lanPc.lanSecret
                }
            }
        } else if (deviceId.isBlank()) {
            val firstAny = uiState.lanDevices.firstOrNull { it.wsUrl.isNotBlank() }
            if (firstAny != null) {
                deviceId = firstAny.deviceId
                if (wsUrl.isBlank() || wsUrl == PLACEHOLDER_WS_URL) {
                    wsUrl = firstAny.wsUrl
                }
                if (password.isBlank() && firstAny.passwordless && firstAny.lanSecret.isNotBlank()) {
                    password = firstAny.lanSecret
                }
            }
        }
    }

    val lifecycleOwner = LocalContext.current as? LifecycleOwner
    DisposableEffect(lifecycleOwner) {
        val owner = lifecycleOwner
        if (owner == null) {
            onDispose { }
        } else {
            val observer = LifecycleEventObserver { _, event ->
                if (event == Lifecycle.Event.ON_RESUME) {
                    onTailscaleRefresh()
                    // 切换 Wi-Fi 回到 App 时自动重新扫描当前 Wi-Fi 信令地址
                    onDiscoverLan()
                }
            }
            owner.lifecycle.addObserver(observer)
            onDispose { owner.lifecycle.removeObserver(observer) }
        }
    }

    val pickDevice: (String, Boolean) -> Unit = { picked, preserveCurrentWsUrl ->
        deviceId = picked
        val savedMatch = findMatchingSaved(uiState.savedDevices, picked, wsUrl)
        if (savedMatch != null) {
            val shouldUpdateUrl = !preserveCurrentWsUrl || wsUrl.isBlank() || wsUrl == PLACEHOLDER_WS_URL
            val targetUrl = if (shouldUpdateUrl) savedMatch.wsUrl else wsUrl
            if (shouldUpdateUrl) {
                wsUrl = savedMatch.wsUrl
            }
            deviceId = savedMatch.deviceId
            val resolvedPwd = savedMatch.resolvePasswordForUrl(targetUrl)
            if (resolvedPwd.isNotEmpty()) {
                password = resolvedPwd
            }
        }
    }

    val onWsUrlEdited: (String) -> Unit = { updatedUrl ->
        wsUrl = updatedUrl
        val savedMatch = findMatchingSaved(uiState.savedDevices, deviceId, updatedUrl)
        if (savedMatch != null) {
            if (deviceId.isBlank()) deviceId = savedMatch.deviceId
            val resolvedPwd = savedMatch.resolvePasswordForUrl(updatedUrl)
            if (password.isBlank() && resolvedPwd.isNotEmpty()) {
                password = resolvedPwd
            }
        }
    }

    val onPickTailscalePeer: (com.agilecapsule.remotepc.contract.TailscalePeerDto) -> Unit = { peer ->
        val peerWs = "ws://${peer.ip4}:8443/ws"
        wsUrl = peerWs
        val savedMatch = findMatchingSaved(uiState.savedDevices, deviceId, peerWs)
            ?: uiState.savedDevices.singleOrNull()
        if (savedMatch != null) {
            deviceId = savedMatch.deviceId
            val resolvedPwd = savedMatch.resolvePasswordForUrl(peerWs)
            if (resolvedPwd.isNotEmpty()) {
                password = resolvedPwd
            }
        }
        onQueryDevicesClick(peerWs)
    }

    val pasteInvite: () -> Unit = {
        haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
        val parsed = parseInviteToken(clipboardManager.getText()?.text.orEmpty())
        if (parsed != null) {
            if (parsed.wsUrl.isNotEmpty()) wsUrl = parsed.wsUrl
            if (parsed.tsWsUrl.isNotEmpty()) {
                tsWsUrlHint = parsed.tsWsUrl
                if (uiState.tailscaleStatus.state == "Running" && parsed.wsUrl.isEmpty()) {
                    wsUrl = parsed.tsWsUrl
                }
            }
            if (parsed.deviceIdOrCode.isNotEmpty()) {
                deviceId = parsed.deviceIdOrCode
                manualCode = parsed.deviceIdOrCode
            }
            if (parsed.password.isNotEmpty()) {
                password = parsed.password
                manualPassword = parsed.password
            }
            inviteParseNotice = if (parsed.tsWsUrl.isNotEmpty()) {
                "已自动填入地址（含 Tailscale 公网）、短码与密码"
            } else {
                "已自动填入地址、6 位短码与连接密码"
            }
        } else {
            inviteParseNotice = "剪贴板里没找到 pcremote:// 口令，请在电脑端点「复制手机口令」"
        }
    }

    BoxWithConstraints(
        modifier = Modifier
            .fillMaxSize()
            .background(Pc.bg)
    ) {
        val twoPane = maxWidth >= 600.dp
        Column(modifier = Modifier.fillMaxSize()) {
            if (twoPane) {
                BrandBar(
                    manualMode = manualMode,
                    onToggleManual = { manualMode = !manualMode },
                    onOpenSettings = onOpenSettings
                )
            }
            if (twoPane) {
                Row(modifier = Modifier.fillMaxSize()) {
                    Box(
                        modifier = Modifier
                            .width(264.dp)
                            .fillMaxHeight()
                            .background(Pc.surface)
                    ) {
                        DeviceRail(
                            uiState = uiState,
                            selectedId = if (manualMode) "" else deviceId,
                            manualSelected = manualMode,
                            onSelectManual = { manualMode = true },
                            onPickLan = { host ->
                                manualMode = false
                                if (host.wsUrl.isNotBlank()) wsUrl = host.wsUrl
                                deviceId = host.deviceId
                                val savedMatch = findMatchingSaved(uiState.savedDevices, host.deviceId, host.wsUrl)
                                val resolvedPwd = if (host.passwordless && host.lanSecret.isNotBlank()) {
                                    host.lanSecret
                                } else {
                                    savedMatch?.resolvePasswordForUrl(host.wsUrl).orEmpty()
                                }
                                if (resolvedPwd.isNotBlank()) {
                                    password = resolvedPwd
                                }
                            },
                            onPickOnline = {
                                manualMode = false
                                pickDevice(it, true)
                            },
                            onPickSaved = {
                                manualMode = false
                                pickDevice(it, false)
                            },
                            onDeleteSaved = onDeleteSavedDevice,
                            onRefresh = {
                                onDiscoverLan()
                                val normalized = normalizeSignalingUrl(wsUrl)
                                if (normalized.isNotBlank() && normalized != PLACEHOLDER_WS_URL) {
                                    onQueryDevicesClick(normalized)
                                }
                            }
                        )
                        Box(
                            modifier = Modifier
                                .align(Alignment.CenterEnd)
                                .width(1.dp)
                                .fillMaxHeight()
                                .background(Pc.line)
                        )
                    }
                    Column(
                        modifier = Modifier
                            .weight(1f)
                            .fillMaxHeight()
                            .verticalScroll(rememberScrollState())
                            .navigationBarsPadding()
                            .imePadding()
                            .padding(horizontal = 28.dp, vertical = 18.dp)
                    ) {
                        Column(modifier = Modifier.widthIn(max = 620.dp).fillMaxWidth()) {
                            if (manualMode) {
                                Row(verticalAlignment = Alignment.CenterVertically) {
                                    Column(modifier = Modifier.weight(1f)) {
                                        Text(
                                            "手动连接设备",
                                            style = MaterialTheme.typography.headlineLarge,
                                            color = Pc.text
                                        )
                                        Spacer(Modifier.height(2.dp))
                                        Text(
                                            "输入 6 位短码、粘贴电脑/手机口令，或指定跨网信令地址",
                                            style = MaterialTheme.typography.bodySmall,
                                            color = Pc.text3
                                        )
                                    }
                                }
                                Spacer(Modifier.height(16.dp))
                                ManualConnectPanel(
                                    uiState = uiState,
                                    code = manualCode,
                                    password = manualPassword,
                                    wsUrl = wsUrl,
                                    inviteParseNotice = inviteParseNotice,
                                    expectName = latestSaved?.deviceName,
                                    onCodeChange = { manualCode = it },
                                    onPasswordChange = { manualPassword = it },
                                    onWsUrlChange = onWsUrlEdited,
                                    onToggleCachePassword = onToggleCachePassword,
                                    onPasteInvite = pasteInvite,
                                    onConnect = {
                                        val target = manualCode.trim()
                                        val pwd = manualPassword
                                        deviceId = target
                                        password = pwd
                                        onConnectClick(normalizeSignalingUrl(wsUrl), target, pwd)
                                    }
                                )
                            } else {
                                val selectedLan = uiState.lanDevices.firstOrNull {
                                    it.deviceId == deviceId ||
                                        (it.pairCode.isNotBlank() && it.pairCode.equals(deviceId, true))
                                }
                                val headerTitle = selectedLan?.name?.ifBlank { selectedLan.deviceId }
                                    ?: matchedOnline?.deviceName?.ifBlank { matchedOnline.deviceId }
                                    ?: latestSaved?.deviceName?.ifBlank { latestSaved.deviceId }
                                val headerOnline = selectedLan != null || matchedOnline != null
                                if (!headerTitle.isNullOrBlank()) {
                                    Row(verticalAlignment = Alignment.CenterVertically) {
                                        Text(
                                            headerTitle,
                                            style = MaterialTheme.typography.headlineLarge,
                                            color = Pc.text,
                                            maxLines = 1,
                                            overflow = TextOverflow.Ellipsis,
                                            modifier = Modifier.weight(1f)
                                        )
                                        Spacer(Modifier.width(12.dp))
                                        Row(verticalAlignment = Alignment.CenterVertically) {
                                            StatusDot(active = headerOnline)
                                            Spacer(Modifier.width(5.dp))
                                            Text(
                                                when {
                                                    selectedLan?.passwordless == true -> "局域网免密 · 可直连"
                                                    headerOnline -> "在线 · 可直连"
                                                    else -> "已保存"
                                                },
                                                style = MaterialTheme.typography.labelMedium,
                                                color = if (headerOnline) Pc.accent else Pc.text3
                                            )
                                        }
                                    }
                                    Spacer(Modifier.height(16.dp))
                                }
                                ConnectDetail(
                                    uiState = uiState,
                                    latestSaved = latestSaved,
                                    matchedOnline = matchedOnline,
                                    wsUrl = wsUrl,
                                    tsWsUrlHint = tsWsUrlHint,
                                    deviceId = deviceId,
                                    password = password,
                                    networkOpen = networkOpen,
                                    inviteParseNotice = inviteParseNotice,
                                    onWsUrlChange = onWsUrlEdited,
                                    onDeviceIdChange = { deviceId = it },
                                    onPasswordChange = { password = it },
                                    onToggleCachePassword = onToggleCachePassword,
                                    onToggleNetwork = { networkOpen = !networkOpen },
                                    onPickOnline = { pickDevice(it, true) },
                                    onPickSaved = { pickDevice(it, false) },
                                    onTailscaleLogin = onTailscaleLogin,
                                    onTailscaleLogout = onTailscaleLogout,
                                    wgStatus = wgStatus,
                                    onPrepareWgPermission = onPrepareWgPermission,
                                    onStartWg = onStartWg,
                                    onStopWg = onStopWg,
                                    onSelectTailscalePeer = onPickTailscalePeer,
                                    onSelectLinkMode = onSelectLinkMode,
                                    onQuickConnectRoute = { routeUrl, routePwd ->
                                        if (latestSaved != null) {
                                            val targetId = matchedOnline?.deviceId?.ifBlank { null }
                                                ?: latestSaved.deviceId
                                            val usePwd = routePwd.ifEmpty {
                                                latestSaved.resolvePasswordForUrl(routeUrl).ifEmpty { password }
                                            }
                                            wsUrl = routeUrl
                                            deviceId = targetId
                                            if (usePwd.isNotEmpty()) {
                                                password = usePwd
                                                onConnectClick(normalizeSignalingUrl(routeUrl), targetId, usePwd)
                                            }
                                        }
                                    },
                                    onQueryDevices = { onQueryDevicesClick(normalizeSignalingUrl(wsUrl)) },
                                    onDeleteSaved = onDeleteSavedDevice,
                                    onPasteInvite = pasteInvite,
                                    onOpenManualConnect = { manualMode = true },
                                    onConnect = { onConnectClick(normalizeSignalingUrl(wsUrl), deviceId, password) },
                                    twoPane = true
                                )
                            }
                        }
                    }
                }
            } else {
                FlatConnectBody(
                    uiState = uiState,
                    latestSaved = latestSaved,
                    matchedOnline = matchedOnline,
                    wsUrl = wsUrl,
                    deviceId = deviceId,
                    password = password,
                    manualCode = manualCode,
                    manualPassword = manualPassword,
                    inviteParseNotice = inviteParseNotice,
                    wgStatus = wgStatus,
                    onWsUrlChange = onWsUrlEdited,
                    onDeviceIdChange = { deviceId = it },
                    onPasswordChange = { password = it },
                    onManualCodeChange = { manualCode = it },
                    onManualPasswordChange = { manualPassword = it },
                    onToggleCachePassword = onToggleCachePassword,
                    onPickOnline = { pickDevice(it, true) },
                    onPickSaved = { pickDevice(it, false) },
                    onTailscaleLogin = onTailscaleLogin,
                    onTailscaleLogout = onTailscaleLogout,
                    onSelectTailscalePeer = onPickTailscalePeer,
                    onPrepareWgPermission = onPrepareWgPermission,
                    onStartWg = onStartWg,
                    onStopWg = onStopWg,
                    onSelectLinkMode = onSelectLinkMode,
                    onPasteInvite = pasteInvite,
                    onQueryDevices = {
                        val normalized = normalizeSignalingUrl(wsUrl)
                        if (normalized.isNotBlank() && normalized != PLACEHOLDER_WS_URL) {
                            onQueryDevicesClick(normalized)
                        }
                    },
                    onDiscoverLan = onDiscoverLan,
                    onDeleteSaved = onDeleteSavedDevice,
                    onConnect = { url, targetId, pwd ->
                        onConnectClick(
                            normalizeSignalingUrl(url),
                            targetId.ifBlank { deviceId },
                            pwd.ifBlank { password }
                        )
                    },
                    onOpenSettings = onOpenSettings
                )
            }
        }
    }
}

@Composable
private fun FlatConnectBody(
    uiState: RemoteSessionUiState,
    latestSaved: SavedDeviceRecord?,
    matchedOnline: OnlineDeviceDto?,
    wsUrl: String,
    deviceId: String,
    password: String,
    manualCode: String,
    manualPassword: String,
    inviteParseNotice: String?,
    wgStatus: com.agilecapsule.remotepc.wg.WgStatus,
    onWsUrlChange: (String) -> Unit,
    onDeviceIdChange: (String) -> Unit,
    onPasswordChange: (String) -> Unit,
    onManualCodeChange: (String) -> Unit,
    onManualPasswordChange: (String) -> Unit,
    onToggleCachePassword: (Boolean) -> Unit,
    onPickOnline: (String) -> Unit,
    onPickSaved: (String) -> Unit,
    onTailscaleLogin: () -> Unit,
    onTailscaleLogout: () -> Unit,
    onSelectTailscalePeer: (com.agilecapsule.remotepc.contract.TailscalePeerDto) -> Unit,
    onPrepareWgPermission: () -> android.content.Intent?,
    onStartWg: () -> Unit,
    onStopWg: () -> Unit,
    onSelectLinkMode: (LinkCategory) -> Unit,
    onPasteInvite: () -> Unit,
    onQueryDevices: () -> Unit,
    onDiscoverLan: () -> Unit = {},
    onDeleteSaved: (String) -> Unit,
    onConnect: (url: String, targetDeviceId: String, password: String) -> Unit,
    onOpenSettings: () -> Unit
) {
    var tab by remember { mutableStateOf(0) }
    // 手机端也要能改"服务器地址"：换到公网（4G / 别人家 Wi-Fi）时，
    // 保存的内网信令地址必然不可达，必须能填一个公网 IPv4 / IPv6 顶上。
    val flatCtx = LocalContext.current
    val flatIpPrefs = remember(flatCtx) {
        flatCtx.getSharedPreferences(IP_OVERRIDE_PREFS, android.content.Context.MODE_PRIVATE)
    }
    var flatServerIp by remember { mutableStateOf(flatIpPrefs.getString(IP_OVERRIDE_KEY, "").orEmpty()) }
    var mode by remember(latestSaved?.deviceId) {
        mutableStateOf(
            if (latestSaved?.savedRoutes()?.any { it.route == AccessRouteKind.LAN } == true) {
                LinkCategory.LAN
            } else {
                LinkCategory.P2P
            }
        )
    }

    val items = remember(uiState.onlineDevices, uiState.lanDevices, uiState.savedDevices) {
        val out = LinkedHashMap<String, FlatDeviceItem>()
        uiState.lanDevices.forEach { host ->
            val rec = uiState.savedDevices.firstOrNull {
                it.deviceId == host.deviceId ||
                    (it.pairCode.isNotBlank() && it.pairCode.equals(host.pairCode, true))
            }
            val onlineDto = uiState.onlineDevices.firstOrNull {
                it.deviceId == host.deviceId ||
                    (host.pairCode.isNotBlank() && it.pairCode.equals(host.pairCode, true))
            }
            out[host.deviceId] = FlatDeviceItem(
                id = host.deviceId,
                name = host.name.ifBlank { onlineDto?.deviceName?.ifBlank { host.deviceId } ?: host.deviceId },
                meta = buildString {
                    append(host.ip.ifBlank { "局域网" })
                    if (host.isAndroid) {
                        append(" · 手机直连")
                    }
                    if (!onlineDto?.resolution.isNullOrBlank()) {
                        append(" · ${onlineDto?.resolution}")
                    }
                    if (!onlineDto?.codecs.isNullOrEmpty()) {
                        append(" · ${onlineDto?.codecs?.joinToString("/")}")
                    }
                },
                online = true,
                saved = rec != null,
                passwordless = host.passwordless || (rec?.cachedPassword?.isNotEmpty() == true) || (rec?.lanPassword?.isNotEmpty() == true),
                isAndroid = host.isAndroid || onlineDto?.os?.lowercase()?.contains("android") == true,
                lanHost = host
            )
        }
        uiState.onlineDevices.forEach { dev ->
            if (out.containsKey(dev.deviceId)) return@forEach
            val rec = uiState.savedDevices.firstOrNull {
                it.deviceId == dev.deviceId ||
                    (it.pairCode.isNotBlank() && it.pairCode.equals(dev.pairCode, true))
            }
            val devIsAndroid = dev.os.lowercase().contains("android")
            out[dev.deviceId] = FlatDeviceItem(
                id = dev.deviceId,
                name = dev.deviceName.ifBlank { dev.deviceId },
                meta = buildString {
                    if (dev.lanIps.isNotEmpty()) append(dev.lanIps.first())
                    if (dev.resolution.isNotBlank()) {
                        if (isNotEmpty()) append(" · ")
                        append(dev.resolution)
                    }
                    if (dev.codecs.isNotEmpty()) {
                        if (isNotEmpty()) append(" · ")
                        append(dev.codecs.joinToString("/"))
                    }
                    if (isEmpty()) append(if (devIsAndroid) "Android 手机" else "Windows")
                },
                online = true,
                saved = rec != null,
                passwordless = rec?.cachedPassword?.isNotEmpty() == true || rec?.savedRoutes()?.any { it.password.isNotEmpty() } == true,
                isAndroid = devIsAndroid
            )
        }
        uiState.savedDevices.forEach { saved ->
            if (out.containsKey(saved.deviceId)) return@forEach
            val hasPwd = saved.cachedPassword.isNotEmpty() || saved.savedRoutes().any { it.password.isNotEmpty() }
            out[saved.deviceId] = FlatDeviceItem(
                id = saved.deviceId,
                name = saved.deviceName.ifBlank { saved.deviceId },
                meta = saved.savedRoutes().joinToString(" / ") { it.route.label }
                    .ifBlank { if (saved.isAndroid) "已保存手机" else "已保存电脑" },
                online = false,
                saved = true,
                passwordless = hasPwd,
                isAndroid = saved.isAndroid ||
                    saved.lanWsUrl.contains(":8445/") ||
                    saved.wsUrl.contains(":8445/")
            )
        }
        out.values.toList()
    }
    val selectedItem = items.firstOrNull { it.id == deviceId } ?: items.firstOrNull()
    val selectedName = selectedItem?.name
        ?: latestSaved?.deviceName
        ?: deviceId.ifBlank { "未选择电脑" }
    val lanMatched = uiState.lanDevices.any {
        it.deviceId == deviceId ||
            (it.pairCode.isNotBlank() && it.pairCode == latestSaved?.pairCode)
    }
    val isHeroOnline = selectedItem?.online == true || matchedOnline != null || lanMatched
    val isHeroPasswordless = selectedItem?.passwordless == true || password.isNotBlank() || latestSaved?.cachedPassword?.isNotEmpty() == true
    val heroSubtitle = selectedItem?.meta?.takeIf { it.isNotBlank() }
        ?: if (latestSaved != null) "支持 60/120/240fps 硬件编解码 · 已保存凭证" else "点击下方「扫描刷新」或「手动连接电脑」"
    val heroModeBadge = when {
        mode == LinkCategory.LAN && isHeroPasswordless -> "局域网免密 · UDP直连"
        mode == LinkCategory.LAN -> "局域网直连优先"
        mode == LinkCategory.P2P -> "P2P 直连优先"
        else -> "公网加密中继"
    }

    // 按当前选择的线路解析实际连接地址：
    // 内网优先使用刚发现的局域网地址 / 已保存的内网线路，避免误用旧公网地址或旧 deviceId。
    fun connectNow(
        extraUrl: String? = null,
        explicitDeviceId: String? = null,
        extraPwd: String? = null
    ) {
        val activeDeviceId = explicitDeviceId?.takeIf { it.isNotBlank() }
            ?: deviceId.ifBlank { selectedItem?.id.orEmpty() }
        if (activeDeviceId.isNotBlank() && deviceId != activeDeviceId) {
            onDeviceIdChange(activeDeviceId)
        }
        val lanHost = uiState.lanDevices.firstOrNull {
            it.deviceId == activeDeviceId ||
                (it.pairCode.isNotBlank() && it.pairCode.equals(activeDeviceId, ignoreCase = true))
        }
        val matchedSaved = uiState.savedDevices.firstOrNull {
            it.deviceId == activeDeviceId ||
                (it.pairCode.isNotBlank() && it.pairCode.equals(activeDeviceId, ignoreCase = true))
        } ?: if (lanHost == null) latestSaved else null
        val routes = matchedSaved?.savedRoutes().orEmpty()
        val lanRoute = routes.firstOrNull { it.route == AccessRouteKind.LAN }
        val publicRoute = routes.firstOrNull { it.route != AccessRouteKind.LAN }
        val lanUrl = listOf(extraUrl, lanHost?.wsUrl, lanRoute?.wsUrl)
            .firstOrNull { !it.isNullOrBlank() }
            .orEmpty()
        val isLanPhone = lanHost?.isAndroid == true && lanHost.wsUrl.isNotBlank()
        val targetUrl = when {
            !extraUrl.isNullOrBlank() -> extraUrl
            isLanPhone -> lanHost!!.wsUrl
            mode == LinkCategory.LAN && lanUrl.isNotBlank() -> lanUrl
            wsUrl.isNotBlank() -> wsUrl
            else -> publicRoute?.wsUrl.orEmpty()
        }
        val targetPwd = extraPwd?.takeIf { it.isNotBlank() }
            ?: if (isLanPhone || mode == LinkCategory.LAN) {
                lanHost?.lanSecret?.takeIf { lanHost.passwordless && it.isNotBlank() }
                    ?: lanRoute?.password?.takeIf { it.isNotBlank() }
                    ?: matchedSaved?.lanPassword?.takeIf { it.isNotBlank() }
            } else {
                publicRoute?.password?.takeIf { it.isNotBlank() }
                    ?: matchedSaved?.cachedPassword?.takeIf { it.isNotBlank() }
            }
            ?: password
        onConnect(targetUrl, activeDeviceId, targetPwd)
    }

    Box(modifier = Modifier.fillMaxSize()) {
        LiquidGlassBackdrop(modifier = Modifier.fillMaxSize())
        Column(
            modifier = Modifier
                .fillMaxSize()
                .navigationBarsPadding()
                .imePadding()
        ) {
        GlacialMobileHeader(
            tab = tab,
            onlineCount = items.count { it.online },
            onSelectTab = { tab = it },
            onOpenSettings = onOpenSettings
        )
        Column(
            modifier = Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
                .padding(horizontal = 16.dp)
        ) {
            Spacer(Modifier.height(14.dp))

        if (tab == 0) {
            GlacialTargetHero(
                name = selectedName,
                subtitle = heroSubtitle,
                modeBadge = heroModeBadge,
                online = isHeroOnline,
                saved = latestSaved != null || selectedItem != null,
                connecting = uiState.isConnecting,
                canConnect = !uiState.isConnecting && (deviceId.isNotBlank() || latestSaved != null || selectedItem != null),
                onPrimaryClick = {
                    val lh = selectedItem?.lanHost
                    if (lh != null) {
                        if (lh.wsUrl.isNotBlank()) onWsUrlChange(lh.wsUrl)
                        onDeviceIdChange(lh.deviceId)
                        val pwd = if (lh.passwordless && lh.lanSecret.isNotBlank()) {
                            lh.lanSecret
                        } else {
                            password
                        }
                        if (pwd.isNotBlank()) onPasswordChange(pwd)
                        connectNow(lh.wsUrl.ifBlank { null }, lh.deviceId, pwd.ifBlank { null })
                    } else {
                        connectNow(explicitDeviceId = selectedItem?.id)
                    }
                }
            )

            if (!uiState.errorBanner.isNullOrBlank()) {
                Spacer(Modifier.height(10.dp))
                Surface(
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(14.dp),
                    color = Pc.dangerSoft,
                    border = BorderStroke(1.dp, Pc.dangerBorder)
                ) {
                    Text(
                        uiState.errorBanner,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = Pc.danger
                    )
                }
            }

            Spacer(Modifier.height(10.dp))
            // Interface Atlas 移动端 2 列 KPI 便当拼块（与 PC 端右上 1×1 格同步）
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                BentoKpiTile(
                    eyebrow = "TARGET FPS",
                    value = "${uiState.settings.defaultFps} Hz",
                    pill = "${uiState.settings.defaultMaxWidth}×${uiState.settings.defaultMaxHeight}",
                    pillActive = uiState.settings.defaultFps >= 120,
                    modifier = Modifier.weight(1f),
                    onClick = onOpenSettings
                )
                BentoKpiTile(
                    eyebrow = "AUTH & ROUTE",
                    value = if (isHeroPasswordless) "免密就绪" else "需验证码",
                    pill = mode.label,
                    accentTile = true,
                    pillActive = isHeroPasswordless,
                    modifier = Modifier.weight(1f),
                    onClick = {
                        val entries = LinkCategory.entries
                        val next = entries[(entries.indexOf(mode) + 1) % entries.size]
                        mode = next
                        onSelectLinkMode(next)
                    }
                )
            }

            Spacer(Modifier.height(14.dp))
            // 与 PC 端完全同步的「我的设备 (N)」+「扫描刷新」标题行
            Row(
                modifier = Modifier.fillMaxWidth(),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Icon(
                    Icons.Default.Monitor,
                    contentDescription = null,
                    tint = Pc.text2,
                    modifier = Modifier.size(16.dp)
                )
                Spacer(Modifier.width(6.dp))
                Text(
                    "我的设备 (${items.size})",
                    style = MaterialTheme.typography.titleMedium,
                    color = Pc.text
                )
                Spacer(Modifier.weight(1f))
                val isScanning = uiState.isDiscoveringLan || uiState.isQueryingDevices
                Surface(
                    onClick = {
                        if (!isScanning) {
                            onDiscoverLan()
                            onQueryDevices()
                        }
                    },
                    shape = RoundedCornerShape(50),
                    color = Pc.glassSurface,
                    border = BorderStroke(1.dp, Pc.glassRim)
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 11.dp, vertical = 6.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp)
                    ) {
                        Icon(
                            Icons.Default.Refresh,
                            contentDescription = "扫描刷新",
                            tint = Pc.accent,
                            modifier = Modifier.size(14.dp)
                        )
                        Text(
                            if (isScanning) "扫描中…" else "扫描刷新",
                            style = MaterialTheme.typography.labelMedium,
                            color = Pc.text,
                            fontWeight = FontWeight.Medium,
                            maxLines = 1,
                            softWrap = false
                        )
                    }
                }
            }

            Spacer(Modifier.height(10.dp))
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                items.forEach { cell ->
                    GlacialDeviceRowCard(
                        item = cell,
                        selected = cell.id == deviceId || (deviceId.isBlank() && cell.id == selectedItem?.id),
                        onClick = {
                            val lh = cell.lanHost
                            if (lh != null) {
                                if (lh.wsUrl.isNotBlank()) onWsUrlChange(lh.wsUrl)
                                onDeviceIdChange(lh.deviceId)
                                val pwd = if (lh.passwordless && lh.lanSecret.isNotBlank()) {
                                    lh.lanSecret
                                } else {
                                    latestSaved?.lanPassword?.takeIf { it.isNotBlank() }
                                        ?: latestSaved?.cachedPassword.orEmpty()
                                }
                                if (pwd.isNotBlank()) {
                                    onPasswordChange(pwd)
                                }
                            } else if (cell.online) {
                                onPickOnline(cell.id)
                            } else {
                                onPickSaved(cell.id)
                            }
                        },
                        onDelete = { onDeleteSaved(cell.id) }
                    )
                }

                if (items.isEmpty()) {
                    Surface(
                        onClick = { tab = 1 },
                        modifier = Modifier.fillMaxWidth(),
                        shape = RoundedCornerShape(14.dp),
                        color = Pc.surface,
                        border = BorderStroke(1.dp, Pc.line)
                    ) {
                        Row(
                            modifier = Modifier
                                .fillMaxWidth()
                                .padding(horizontal = 14.dp, vertical = 14.dp),
                            verticalAlignment = Alignment.CenterVertically
                        ) {
                            Box(
                                modifier = Modifier
                                    .size(34.dp)
                                    .background(Pc.accentSoft, CircleShape)
                                    .border(1.dp, Pc.accentBorder, CircleShape),
                                contentAlignment = Alignment.Center
                            ) {
                                Icon(
                                    Icons.Default.Add,
                                    contentDescription = "手动连接",
                                    tint = Pc.accent,
                                    modifier = Modifier.size(18.dp)
                                )
                            }
                            Spacer(Modifier.width(12.dp))
                            Column(modifier = Modifier.weight(1f)) {
                                Text(
                                    "暂未发现局域网设备",
                                    style = MaterialTheme.typography.titleMedium,
                                    color = Pc.text
                                )
                                Text(
                                    "可点上方「扫描刷新」，或前往手动连接输入短码",
                                    style = MaterialTheme.typography.labelSmall,
                                    color = Pc.text3
                                )
                            }
                            Text(
                                "去连接 ›",
                                style = MaterialTheme.typography.labelMedium,
                                color = Pc.accent,
                                fontWeight = FontWeight.SemiBold
                            )
                        }
                    }
                }
            }

            Spacer(Modifier.height(14.dp))
            // 线路优先级 Bento 卡片
            PcCard(modifier = Modifier.fillMaxWidth(), padding = 14.dp) {
                Row(
                    modifier = Modifier.fillMaxWidth(),
                    verticalAlignment = Alignment.CenterVertically
                ) {
                    Text(
                        "优先连接线路",
                        style = MaterialTheme.typography.titleMedium,
                        color = Pc.text
                    )
                    Spacer(Modifier.weight(1f))
                    Text(
                        if (isHeroPasswordless) "免密就绪" else "需验证密码",
                        style = MaterialTheme.typography.labelSmall,
                        color = if (isHeroPasswordless) Pc.green else Pc.warn,
                        fontWeight = FontWeight.Medium
                    )
                }
                Spacer(Modifier.height(10.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    LinkCategory.entries.forEach { candidate ->
                        B5ModeChip(
                            label = candidate.label,
                            selected = mode == candidate,
                            modifier = Modifier.weight(1f)
                        ) {
                            mode = candidate
                            onSelectLinkMode(candidate)
                        }
                    }
                }
                Spacer(Modifier.height(8.dp))
                Text(
                    "只影响优先线路，不可达时自动平滑回退到下一条通道",
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3
                )
            }

            Spacer(Modifier.height(10.dp))
            // 2 列快捷工具 Bento 卡片（对应 PC 端 2×2 悬浮功能卡片）
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                Surface(
                    onClick = {
                        onPasteInvite()
                        tab = 1
                    },
                    modifier = Modifier.weight(1f),
                    shape = RoundedCornerShape(22.dp),
                    color = Pc.glassSurface,
                    border = BorderStroke(1.dp, Pc.glassRim)
                ) {
                    Column(modifier = Modifier.padding(14.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Box(
                                modifier = Modifier
                                    .size(28.dp)
                                    .background(Pc.accentSoft, RoundedCornerShape(8.dp)),
                                contentAlignment = Alignment.Center
                            ) {
                                Icon(
                                    Icons.Default.ContentPaste,
                                    contentDescription = "粘贴口令",
                                    tint = Pc.accent,
                                    modifier = Modifier.size(15.dp)
                                )
                            }
                            Spacer(Modifier.width(8.dp))
                            Text(
                                "粘贴口令",
                                style = MaterialTheme.typography.titleMedium,
                                color = Pc.text
                            )
                        }
                        Spacer(Modifier.height(6.dp))
                        Text(
                            "一键识别 pcremote://",
                            style = MaterialTheme.typography.labelSmall,
                            color = Pc.text3,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }

                Surface(
                    onClick = { onOpenSettings() },
                    modifier = Modifier.weight(1f),
                    shape = RoundedCornerShape(22.dp),
                    color = Pc.promptBg.copy(alpha = 0.74f),
                    border = BorderStroke(1.dp, Pc.accentBorder.copy(alpha = 0.72f))
                ) {
                    Column(modifier = Modifier.padding(14.dp)) {
                        Row(verticalAlignment = Alignment.CenterVertically) {
                            Box(
                                modifier = Modifier
                                    .size(28.dp)
                                    .background(Pc.surface, RoundedCornerShape(8.dp)),
                                contentAlignment = Alignment.Center
                            ) {
                                Icon(
                                    Icons.Default.Settings,
                                    contentDescription = "画质与设置",
                                    tint = Pc.accent,
                                    modifier = Modifier.size(15.dp)
                                )
                            }
                            Spacer(Modifier.width(8.dp))
                            Text(
                                "画质与设置",
                                style = MaterialTheme.typography.titleMedium,
                                color = Pc.text
                            )
                        }
                        Spacer(Modifier.height(6.dp))
                        Text(
                            "${uiState.settings.defaultFps}fps · 网络体检",
                            style = MaterialTheme.typography.labelSmall,
                            color = Pc.text2,
                            maxLines = 1,
                            overflow = TextOverflow.Ellipsis
                        )
                    }
                }
            }

            if (inviteParseNotice != null) {
                Spacer(Modifier.height(10.dp))
                Surface(
                    modifier = Modifier.fillMaxWidth(),
                    shape = RoundedCornerShape(12.dp),
                    color = Pc.accentSoft,
                    border = BorderStroke(1.dp, Pc.accentBorder)
                ) {
                    Text(
                        inviteParseNotice,
                        modifier = Modifier.padding(horizontal = 12.dp, vertical = 9.dp),
                        style = MaterialTheme.typography.bodySmall,
                        color = Pc.accent
                    )
                }
            }

            Spacer(Modifier.height(16.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.Center,
                verticalAlignment = Alignment.CenterVertically
            ) {
                Icon(
                    Icons.Default.Security,
                    contentDescription = null,
                    tint = Pc.accent,
                    modifier = Modifier.size(13.dp)
                )
                Spacer(Modifier.width(6.dp))
                Text(
                    "Ed25519 身份校验 · Argon2id 零明文 · DTLS-SRTP",
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3
                )
            }
            Spacer(Modifier.height(26.dp))
        } else if (tab == 1) {
            ManualConnectPanel(
                uiState = uiState,
                code = manualCode,
                password = manualPassword,
                wsUrl = wsUrl,
                inviteParseNotice = inviteParseNotice,
                expectName = latestSaved?.deviceName,
                onCodeChange = onManualCodeChange,
                onPasswordChange = onManualPasswordChange,
                onWsUrlChange = onWsUrlChange,
                onToggleCachePassword = onToggleCachePassword,
                onPasteInvite = onPasteInvite,
                onConnect = {
                    val target = manualCode.trim()
                    val pwd = manualPassword
                    onDeviceIdChange(target)
                    onPasswordChange(pwd)
                    connectNow(wsUrl, target, pwd)
                }
            )
            Spacer(Modifier.height(26.dp))
        } else {
            PcSectionLabel("网络加速")
            if (uiState.settings.tailscaleEnabled) {
                TailscaleStatusCard(
                    uiState = uiState,
                    currentWsUrl = wsUrl,
                    tsWsUrlHint = "",
                    onUseTsHint = {},
                    onLogin = onTailscaleLogin,
                    onLogout = onTailscaleLogout,
                    onPickPeer = onSelectTailscalePeer
                )
                Spacer(Modifier.height(10.dp))
            }
            WgTunnelCard(
                wgStatus = wgStatus,
                onPrepare = onPrepareWgPermission,
                onStart = onStartWg,
                onStop = onStopWg
            )
            Spacer(Modifier.height(18.dp))
            PcSectionLabel("手机作为被控端")
            HostSettingsCard(signalingUrl = wsUrl)
            Spacer(Modifier.height(18.dp))
            PcSectionLabel("信令")
            PcCard {
                PcField(value = wsUrl, label = "信令 WS / WSS 地址", onValueChange = onWsUrlChange)
                Spacer(Modifier.height(8.dp))
                SignalingWifiUpdate(
                    wsUrl = wsUrl,
                    expectName = latestSaved?.deviceName,
                    onWsUrlChange = onWsUrlChange
                )
                Spacer(Modifier.height(10.dp))
                PcField(
                    value = flatServerIp,
                    label = "服务器地址（可选；跨网时填公网 IPv4 / IPv6）",
                    onValueChange = { raw ->
                        val cleaned = raw.trim().filter {
                            it.isDigit() || it == '.' || it == ':' || it.lowercaseChar() in 'a'..'f'
                        }
                        flatServerIp = cleaned
                        flatIpPrefs.edit().putString(IP_OVERRIDE_KEY, cleaned).apply()
                    }
                )
                if (flatServerIp.isNotBlank()) {
                    Spacer(Modifier.height(6.dp))
                    Text(
                        "连接时把上面的信令主机替换成 $flatServerIp（端口与路径不变）。回到内网后请清空。",
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.text3
                    )
                }
                Spacer(Modifier.height(10.dp))
                PcGhostButton("刷新在线设备", Modifier.fillMaxWidth()) { onQueryDevices() }
            }
            Spacer(Modifier.height(14.dp))
            Text(
                "网络加速用于跨网场景；内网与 P2P 优先直连，公网自动走中继。",
                style = MaterialTheme.typography.labelSmall,
                color = Pc.text3
            )
            Spacer(Modifier.height(26.dp))
        }
        }
        }
    }
}

private data class FlatDeviceItem(
    val id: String,
    val name: String,
    val meta: String,
    val online: Boolean,
    val saved: Boolean,
    val passwordless: Boolean = false,
    val isAndroid: Boolean = false,
    val lanHost: com.agilecapsule.remotepc.contract.LanHostDto? = null
)

@Composable
private fun GlacialMobileHeader(
    tab: Int,
    onlineCount: Int,
    onSelectTab: (Int) -> Unit,
    onOpenSettings: () -> Unit
) {
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(Color.White.copy(alpha = 0.72f))
            .statusBarsPadding()
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 8.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            AppBrandMark(size = 28.dp)
            Spacer(Modifier.width(10.dp))
            Text(
                "BlinkDesk",
                style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Bold),
                color = Pc.text
            )
            Spacer(Modifier.weight(1f))
            val hostStatus by com.agilecapsule.remotepc.host.HostRuntime.status.collectAsState()
            val standbyState by com.agilecapsule.remotepc.host.HostStandbyManager.state.collectAsState()
            val hostReady = hostStatus.running
            val standbyReady = standbyState.standbyActive
            val pillLabel = when {
                hostStatus.phase == com.agilecapsule.remotepc.host.HostPhase.CONNECTED -> "被控中"
                hostReady -> "免弹窗被控"
                standbyReady -> "可被控"
                onlineCount > 0 -> "在线 $onlineCount"
                else -> "待命"
            }
            val pillGreen = hostReady || onlineCount > 0
            val pillAccent = !pillGreen && standbyReady
            Surface(
                onClick = { onSelectTab(2) },
                shape = RoundedCornerShape(50),
                color = when {
                    pillGreen -> Pc.greenSoft
                    pillAccent -> Pc.accentSoft
                    else -> Pc.surface2
                },
                border = BorderStroke(
                    1.dp,
                    when {
                        pillGreen -> Pc.greenBorder
                        pillAccent -> Pc.accentBorder
                        else -> Pc.line
                    }
                )
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 9.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp)
                ) {
                    StatusDot(active = pillGreen || pillAccent, size = 6.dp)
                    Text(
                        pillLabel,
                        style = MaterialTheme.typography.labelSmall,
                        color = when {
                            pillGreen -> Pc.green
                            pillAccent -> Pc.accent
                            else -> Pc.text2
                        },
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
            IconButton(onClick = onOpenSettings, modifier = Modifier.size(40.dp)) {
                Icon(
                    Icons.Default.Settings,
                    contentDescription = "设置",
                    tint = Pc.text2,
                    modifier = Modifier.size(20.dp)
                )
            }
        }

        // 冰晶高透分段胶囊导航：我的设备 | 手动连接 | 网络与中继
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(start = 16.dp, end = 16.dp, bottom = 10.dp)
                .background(Color.Black.copy(alpha = 0.05f), RoundedCornerShape(50))
                .border(1.dp, Color.White.copy(alpha = 0.70f), RoundedCornerShape(50))
                .padding(3.dp),
            horizontalArrangement = Arrangement.spacedBy(4.dp)
        ) {
            GlacialSegmentTab(
                label = "我的设备",
                selected = tab == 0,
                modifier = Modifier.weight(1f)
            ) { onSelectTab(0) }
            GlacialSegmentTab(
                label = "手动连接",
                selected = tab == 1,
                modifier = Modifier.weight(1f)
            ) { onSelectTab(1) }
            GlacialSegmentTab(
                label = "网络与中继",
                selected = tab == 2,
                modifier = Modifier.weight(1f)
            ) { onSelectTab(2) }
        }

        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(Color.White.copy(alpha = 0.80f))
        )
    }
}

@Composable
private fun GlacialSegmentTab(
    label: String,
    selected: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        modifier = modifier.height(34.dp),
        shape = RoundedCornerShape(50),
        color = if (selected) Color.White.copy(alpha = 0.88f) else Color.Transparent,
        border = if (selected) BorderStroke(1.dp, Color.White.copy(alpha = 0.92f)) else null
    ) {
        Box(contentAlignment = Alignment.Center) {
            Text(
                label,
                style = MaterialTheme.typography.labelMedium,
                color = if (selected) Pc.accent else Pc.text2,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Medium
            )
        }
    }
}

/** 与 PC 端 2×2 Bento Hero 舞台完全同步的 #4D7CFE → #7A5CFF 渐变主格。 */
@Composable
private fun GlacialTargetHero(
    name: String,
    subtitle: String,
    modeBadge: String,
    online: Boolean,
    saved: Boolean,
    connecting: Boolean,
    canConnect: Boolean,
    onPrimaryClick: () -> Unit
) {
    val shape = RoundedCornerShape(26.dp)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(
                Brush.linearGradient(
                    listOf(Pc.heroStart.copy(alpha = 0.84f), Pc.heroEnd.copy(alpha = 0.84f))
                ),
                shape
            )
            .border(1.dp, Color.White.copy(alpha = 0.65f), shape)
            .padding(horizontal = 18.dp, vertical = 16.dp)
    ) {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Surface(
                shape = RoundedCornerShape(50),
                color = if (online) Pc.greenSoft else Color.White,
                border = BorderStroke(1.dp, if (online) Pc.greenBorder else Color.White)
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp)
                ) {
                    StatusDot(active = online, size = 7.dp)
                    Text(
                        when {
                            online -> "LIVE"
                            saved -> "已保存"
                            else -> "未选设备"
                        },
                        style = MaterialTheme.typography.labelSmall,
                        color = if (online) Pc.green else Pc.text2,
                        fontWeight = FontWeight.Bold
                    )
                }
            }
            Spacer(Modifier.weight(1f))
            Surface(
                shape = RoundedCornerShape(50),
                color = Pc.heroGlass,
                border = BorderStroke(1.dp, Pc.heroGlassBorder)
            ) {
                Text(
                    modeBadge,
                    modifier = Modifier.padding(horizontal = 10.dp, vertical = 4.dp),
                    style = MaterialTheme.typography.labelSmall,
                    color = Color.White,
                    fontWeight = FontWeight.Medium
                )
            }
        }

        Spacer(Modifier.height(12.dp))
        Text(
            name,
            color = Color.White,
            fontSize = 22.sp,
            fontWeight = FontWeight.Bold,
            letterSpacing = (-0.3).sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )
        Spacer(Modifier.height(4.dp))
        Text(
            subtitle,
            style = MaterialTheme.typography.bodySmall,
            color = Pc.heroSub,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis
        )

        Spacer(Modifier.height(14.dp))
        Surface(
            onClick = onPrimaryClick,
            enabled = canConnect,
            modifier = Modifier
                .fillMaxWidth()
                .height(44.dp),
            shape = RoundedCornerShape(50),
            color = if (canConnect) Color.White.copy(alpha = 0.82f) else Color.White.copy(alpha = 0.45f),
            border = BorderStroke(1.dp, Color.White.copy(alpha = 0.90f))
        ) {
            Box(contentAlignment = Alignment.Center) {
                Text(
                    text = if (connecting) "正在发起连接…" else "发起远程控制 →",
                    color = Pc.heroInk,
                    style = MaterialTheme.typography.labelLarge.copy(fontWeight = FontWeight.Bold),
                    maxLines = 1
                )
            }
        }
    }
}

/** 与 PC 端「我的设备」列表同步的 Bento 便当设备卡片。 */
@Composable
private fun GlacialDeviceRowCard(
    item: FlatDeviceItem,
    selected: Boolean,
    onClick: () -> Unit,
    onDelete: () -> Unit
) {
    val shape = RoundedCornerShape(20.dp)
    Surface(
        onClick = onClick,
        modifier = Modifier.fillMaxWidth(),
        shape = shape,
        color = if (selected) Pc.accentSoft.copy(alpha = 0.72f) else Pc.glassSurface,
        border = BorderStroke(
            if (selected) 1.5.dp else 1.dp,
            if (selected) Pc.accent.copy(alpha = 0.65f) else Pc.glassRim
        )
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .padding(
                    start = 12.dp,
                    end = if (item.saved && !item.online) 6.dp else 12.dp,
                    top = 11.dp,
                    bottom = 11.dp
                ),
            verticalAlignment = Alignment.CenterVertically
        ) {
            DeviceCircleBadge(active = selected || item.online, size = 36.dp, isPhone = item.isAndroid)
            Spacer(Modifier.width(12.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    item.name,
                    style = MaterialTheme.typography.titleMedium,
                    color = if (selected) Pc.accent else Pc.text,
                    fontWeight = FontWeight.SemiBold,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    item.meta,
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
            Spacer(Modifier.width(8.dp))
            if (item.isAndroid) {
                Surface(
                    shape = RoundedCornerShape(50),
                    color = Pc.accentSoft,
                    border = BorderStroke(1.dp, Pc.accentBorder)
                ) {
                    Text(
                        "手机",
                        modifier = Modifier.padding(horizontal = 9.dp, vertical = 3.dp),
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.accent,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            } else if (item.passwordless) {
                Surface(
                    shape = RoundedCornerShape(50),
                    color = Pc.greenSoft,
                    border = BorderStroke(1.dp, Pc.greenBorder)
                ) {
                    Text(
                        "免密",
                        modifier = Modifier.padding(horizontal = 9.dp, vertical = 3.dp),
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.green,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            } else if (item.online) {
                Surface(
                    shape = RoundedCornerShape(50),
                    color = Pc.accentSoft,
                    border = BorderStroke(1.dp, Pc.accentBorder)
                ) {
                    Text(
                        "在线",
                        modifier = Modifier.padding(horizontal = 9.dp, vertical = 3.dp),
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.accent,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
            if (item.saved && !item.online) {
                IconButton(onClick = onDelete, modifier = Modifier.size(34.dp)) {
                    Icon(
                        Icons.Default.Delete,
                        contentDescription = "删除已保存设备",
                        tint = Pc.text3,
                        modifier = Modifier.size(16.dp)
                    )
                }
            }
        }
    }
}

@Composable
private fun B5ModeChip(
    label: String,
    selected: Boolean,
    modifier: Modifier = Modifier,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        modifier = modifier.height(38.dp),
        shape = RoundedCornerShape(10.dp),
        color = if (selected) Pc.accentSoft else Pc.surface2,
        border = BorderStroke(1.dp, if (selected) Pc.accentBorder else Pc.line)
    ) {
        Box(contentAlignment = Alignment.Center) {
            Text(
                label,
                style = MaterialTheme.typography.labelMedium,
                color = if (selected) Pc.accent else Pc.text2,
                fontWeight = if (selected) FontWeight.SemiBold else FontWeight.Normal,
                maxLines = 1
            )
        }
    }
}

@Composable
private fun ManualConnectPanel(
    uiState: RemoteSessionUiState,
    code: String,
    password: String,
    wsUrl: String,
    inviteParseNotice: String?,
    expectName: String?,
    onCodeChange: (String) -> Unit,
    onPasswordChange: (String) -> Unit,
    onWsUrlChange: (String) -> Unit,
    onToggleCachePassword: (Boolean) -> Unit,
    onPasteInvite: () -> Unit,
    onConnect: () -> Unit
) {
    val ctx = LocalContext.current
    val ipPrefs = remember(ctx) {
        ctx.getSharedPreferences(IP_OVERRIDE_PREFS, android.content.Context.MODE_PRIVATE)
    }
    var serverIp by remember { mutableStateOf(ipPrefs.getString(IP_OVERRIDE_KEY, "").orEmpty()) }
    var addressExpanded by remember {
        mutableStateOf(
            wsUrl.isBlank() || wsUrl == PLACEHOLDER_WS_URL || serverIp.isNotBlank()
        )
    }
    val currentHostLabel = remember(wsUrl, serverIp) {
        when {
            serverIp.isNotBlank() -> "公网覆盖: $serverIp"
            wsUrl.isBlank() || wsUrl == PLACEHOLDER_WS_URL -> "尚未设置信令地址"
            else -> EndpointClassifier.extractHost(wsUrl).ifBlank { wsUrl }
        }
    }

    PcGlassCard {
        Text(
            "CONNECT ANYWHERE",
            style = MaterialTheme.typography.labelSmall.copy(letterSpacing = 0.6.sp),
            color = Pc.text3
        )
        Spacer(Modifier.height(4.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    "6 位短码 / 口令连接",
                    style = MaterialTheme.typography.titleMedium,
                    color = Pc.text
                )
                Spacer(Modifier.height(2.dp))
                Text(
                    "输入电脑或手机被控端 6 位短码，或直接粘贴口令",
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3
                )
            }
            Spacer(Modifier.width(8.dp))
            Surface(
                onClick = onPasteInvite,
                shape = RoundedCornerShape(50),
                color = Pc.accentSoft,
                border = BorderStroke(1.dp, Pc.accentBorder)
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 11.dp, vertical = 7.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp)
                ) {
                    Icon(
                        Icons.Default.ContentPaste,
                        contentDescription = "粘贴口令",
                        tint = Pc.accent,
                        modifier = Modifier.size(14.dp)
                    )
                    Text(
                        "粘贴口令",
                        style = MaterialTheme.typography.labelMedium,
                        color = Pc.accent,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
        }

        Spacer(Modifier.height(14.dp))
        PcSegmentedCodeInput(
            value = code,
            onValueChange = { onCodeChange(it.trim()) }
        )

        if (inviteParseNotice != null) {
            Spacer(Modifier.height(10.dp))
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(10.dp),
                color = Pc.accentSoft,
                border = BorderStroke(1.dp, Pc.accentBorder)
            ) {
                Text(
                    inviteParseNotice,
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = Pc.accent
                )
            }
        }

        Spacer(Modifier.height(12.dp))
        PcField(
            value = password,
            label = "连接密码",
            password = true,
            onValueChange = onPasswordChange
        )

        Spacer(Modifier.height(12.dp))
        Surface(
            onClick = { addressExpanded = !addressExpanded },
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(10.dp),
            color = Pc.surface2,
            border = BorderStroke(1.dp, Pc.line)
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 12.dp, vertical = 9.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        "目标信令地址（跨网可选）",
                        style = MaterialTheme.typography.labelMedium,
                        color = Pc.text,
                        fontWeight = FontWeight.Medium
                    )
                    Text(
                        currentHostLabel,
                        style = MaterialTheme.typography.labelSmall,
                        color = if (serverIp.isNotBlank()) Pc.accent else Pc.text3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
                Text(
                    if (addressExpanded) "收起" else "展开",
                    style = MaterialTheme.typography.labelMedium,
                    color = Pc.accent,
                    fontWeight = FontWeight.SemiBold
                )
            }
        }

        AnimatedVisibility(
            visible = addressExpanded,
            enter = expandVertically(spring(stiffness = Spring.StiffnessMediumLow)) + fadeIn(),
            exit = shrinkVertically(spring(stiffness = Spring.StiffnessMediumLow)) + fadeOut()
        ) {
            Column(modifier = Modifier.padding(top = 10.dp)) {
                PcField(
                    value = wsUrl,
                    label = "信令 WS / WSS 地址",
                    onValueChange = onWsUrlChange
                )
                Spacer(Modifier.height(8.dp))
                SignalingWifiUpdate(
                    wsUrl = wsUrl,
                    expectName = expectName,
                    onWsUrlChange = onWsUrlChange
                )
                Spacer(Modifier.height(10.dp))
                PcField(
                    value = serverIp,
                    label = "公网 IP 覆盖（可选；跨网时临时替换信令主机）",
                    onValueChange = { raw ->
                        val cleaned = raw.trim().filter {
                            it.isDigit() || it == '.' || it == ':' || it.lowercaseChar() in 'a'..'f'
                        }
                        serverIp = cleaned
                        ipPrefs.edit().putString(IP_OVERRIDE_KEY, cleaned).apply()
                    }
                )
                if (serverIp.isNotBlank()) {
                    Spacer(Modifier.height(4.dp))
                    Text(
                        "连接时将信令主机替换为 $serverIp（端口与路径不变），回到内网后请清空。",
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.text3
                    )
                }
            }
        }

        Spacer(Modifier.height(10.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    "保存登录凭证",
                    style = MaterialTheme.typography.labelLarge,
                    color = Pc.text
                )
                Text(
                    "公网、内网连接后分别加密保存，下次免密直连",
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3
                )
            }
            Switch(
                checked = uiState.settings.cachePassword,
                onCheckedChange = onToggleCachePassword,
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

        if (uiState.errorBanner != null) {
            Spacer(Modifier.height(12.dp))
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(12.dp),
                color = Pc.dangerSoft,
                border = BorderStroke(1.dp, Pc.dangerBorder)
            ) {
                Text(
                    text = uiState.errorBanner,
                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = Pc.danger
                )
            }
        }

        Spacer(Modifier.height(16.dp))
        PcPrimaryButton(
            text = if (uiState.isConnecting) "正在鉴权并连接…" else "鉴权并连接",
            modifier = Modifier.fillMaxWidth(),
            loading = uiState.isConnecting,
            enabled = code.isNotBlank() && password.isNotBlank()
        ) { onConnect() }
    }

    Spacer(Modifier.height(12.dp))
    Surface(
        modifier = Modifier.fillMaxWidth(),
        shape = RoundedCornerShape(12.dp),
        color = Pc.surface,
        border = BorderStroke(1.dp, Pc.line)
    ) {
        Row(
            modifier = Modifier.padding(horizontal = 12.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Icon(
                Icons.Default.Security,
                contentDescription = null,
                tint = Pc.accent,
                modifier = Modifier.size(15.dp)
            )
            Spacer(Modifier.width(8.dp))
            Text(
                "同 Wi-Fi 设备会自动出现在「我的设备」中免密直连；跨网段或未开启免密时在此通过 6 位短码配对。",
                style = MaterialTheme.typography.labelSmall,
                color = Pc.text3
            )
        }
    }
}

@Composable
private fun BrandBar(
    manualMode: Boolean,
    onToggleManual: () -> Unit,
    onOpenSettings: () -> Unit
) {
    val hostStatus by com.agilecapsule.remotepc.host.HostRuntime.status.collectAsState()
    val standbyState by com.agilecapsule.remotepc.host.HostStandbyManager.state.collectAsState()
    val hostReady = hostStatus.running
    val standbyReady = standbyState.standbyActive
    val pillLabel = when {
        hostStatus.phase == com.agilecapsule.remotepc.host.HostPhase.CONNECTED -> "被控中"
        hostReady -> "免弹窗被控"
        standbyReady -> "可被控"
        else -> null
    }

    Column(
        modifier = Modifier
            .fillMaxWidth()
            .background(Color.White.copy(alpha = 0.72f))
            .statusBarsPadding()
    ) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .height(58.dp)
                .padding(start = 18.dp, end = 10.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            AppBrandMark(size = 28.dp)
            Spacer(Modifier.width(10.dp))
            Text(
                text = "BlinkDesk",
                style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Bold),
                color = Pc.text
            )
            Spacer(Modifier.width(8.dp))
            Surface(
                shape = RoundedCornerShape(6.dp),
                color = Pc.accentSoft,
                border = BorderStroke(1.dp, Pc.accentBorder)
            ) {
                Text(
                    "平板/宽屏",
                    modifier = Modifier.padding(horizontal = 6.dp, vertical = 2.dp),
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.accent,
                    fontWeight = FontWeight.SemiBold
                )
            }
            Spacer(Modifier.weight(1f))
            if (pillLabel != null) {
                val pillGreen = hostReady
                Surface(
                    shape = RoundedCornerShape(50),
                    color = if (pillGreen) Pc.greenSoft else Pc.accentSoft,
                    border = BorderStroke(1.dp, if (pillGreen) Pc.greenBorder else Pc.accentBorder)
                ) {
                    Row(
                        modifier = Modifier.padding(horizontal = 10.dp, vertical = 5.dp),
                        verticalAlignment = Alignment.CenterVertically,
                        horizontalArrangement = Arrangement.spacedBy(5.dp)
                    ) {
                        StatusDot(active = true, size = 6.dp)
                        Text(
                            pillLabel,
                            style = MaterialTheme.typography.labelSmall,
                            color = if (pillGreen) Pc.green else Pc.accent,
                            fontWeight = FontWeight.SemiBold
                        )
                    }
                }
                Spacer(Modifier.width(8.dp))
            }
            Surface(
                onClick = onToggleManual,
                shape = RoundedCornerShape(50),
                color = if (manualMode) Pc.accent else Pc.accentSoft,
                border = BorderStroke(1.dp, if (manualMode) Pc.accent else Pc.accentBorder)
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 6.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp)
                ) {
                    Icon(
                        Icons.Default.Add,
                        contentDescription = "手动连接",
                        tint = if (manualMode) Color.White else Pc.accent,
                        modifier = Modifier.size(15.dp)
                    )
                    Text(
                        if (manualMode) "手动连接中" else "手动连接",
                        style = MaterialTheme.typography.labelMedium,
                        color = if (manualMode) Color.White else Pc.accent,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
            Spacer(Modifier.width(4.dp))
            IconButton(onClick = onOpenSettings, modifier = Modifier.size(44.dp)) {
                Icon(
                    Icons.Default.Settings,
                    contentDescription = "设置",
                    tint = Pc.text2,
                    modifier = Modifier.size(21.dp)
                )
            }
        }
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(Pc.line)
        )
    }
}

private fun savedMetaSummary(saved: SavedDeviceRecord): String {
    val routes = saved.savedRoutes()
    val hasPwd = saved.cachedPassword.isNotEmpty() || routes.any { it.password.isNotEmpty() }
    val routeSummary = routes.joinToString(" + ") { it.route.label }
    return when {
        hasPwd && routeSummary.isNotEmpty() -> "$routeSummary · 已存凭证免密"
        hasPwd -> "已保存凭证 · 点击免密填入"
        routeSummary.isNotEmpty() -> "$routeSummary · 需输入密码"
        else -> "${saved.deviceId} · 需输入密码"
    }
}

/** 左栏设备列表，仅在 ≥600 dp（平板 / 折叠屏 / 横屏）出现，完整展示所有局域网发现设备、信令在线设备与已保存设备，底部常驻「+ 手动连接」入口。 */
@Composable
private fun DeviceRail(
    uiState: RemoteSessionUiState,
    selectedId: String,
    manualSelected: Boolean,
    onSelectManual: () -> Unit,
    onPickLan: (com.agilecapsule.remotepc.contract.LanHostDto) -> Unit,
    onPickOnline: (String) -> Unit,
    onPickSaved: (String) -> Unit,
    onDeleteSaved: (String) -> Unit,
    onRefresh: () -> Unit
) {
    val lanIds = remember(uiState.lanDevices) { uiState.lanDevices.map { it.deviceId }.toSet() }
    val extraOnline = remember(uiState.onlineDevices, lanIds) {
        uiState.onlineDevices.filterNot { it.deviceId in lanIds }
    }
    val totalCount = uiState.lanDevices.size + extraOnline.size +
        uiState.savedDevices.count { s -> s.deviceId !in lanIds && extraOnline.none { it.deviceId == s.deviceId } }
    val isScanning = uiState.isDiscoveringLan || uiState.isQueryingDevices

    Column(
        modifier = Modifier
            .fillMaxSize()
            .navigationBarsPadding()
            .padding(start = 12.dp, end = 12.dp, top = 12.dp, bottom = 10.dp)
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(
                if (totalCount > 0) "我的设备 ($totalCount)" else "我的设备",
                style = MaterialTheme.typography.titleMedium,
                color = Pc.text
            )
            Spacer(Modifier.weight(1f))
            Surface(
                onClick = { if (!isScanning) onRefresh() },
                shape = RoundedCornerShape(8.dp),
                color = Pc.surface,
                border = BorderStroke(1.dp, Pc.borderStrong)
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 8.dp, vertical = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(4.dp)
                ) {
                    Icon(
                        Icons.Default.Refresh,
                        contentDescription = "扫描刷新",
                        tint = Pc.accent,
                        modifier = Modifier.size(13.dp)
                    )
                    Text(
                        if (isScanning) "扫描中…" else "扫描刷新",
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.text
                    )
                }
            }
        }
        Spacer(Modifier.height(8.dp))

        Column(
            modifier = Modifier
                .weight(1f)
                .verticalScroll(rememberScrollState())
        ) {
            // 1. 同局域网发现的所有电脑与手机（核心展示，避免被单一信令服务器的 onlineDevices 遮蔽其他电脑）
            uiState.lanDevices.forEach { host ->
                RailRow(
                    name = host.name.ifBlank { host.deviceId },
                    meta = buildString {
                        append(host.ip.ifBlank { "局域网" })
                        if (host.isAndroid) append(" · 手机")
                        else if (host.pairCode.isNotBlank()) append(" · ${host.pairCode}")
                    },
                    right = when {
                        host.isAndroid -> "手机"
                        host.passwordless -> "免密"
                        else -> "LAN"
                    },
                    active = true,
                    isPhone = host.isAndroid,
                    selected = !manualSelected && (
                        selectedId == host.deviceId ||
                            (host.pairCode.isNotBlank() && selectedId.equals(host.pairCode, true))
                        )
                ) { onPickLan(host) }
            }

            // 2. 跨网/公网信令服务器上的其他在线设备（去重后展示）
            extraOnline.forEach { dev ->
                val isPhone = dev.os.lowercase().contains("android")
                RailRow(
                    name = dev.deviceName.ifBlank { dev.deviceId },
                    meta = buildString {
                        if (dev.pairCode.isNotBlank()) append("短码 ${dev.pairCode} · ")
                        append(dev.os.ifBlank { "Windows" })
                    },
                    right = "在线",
                    active = true,
                    isPhone = isPhone,
                    selected = !manualSelected && (
                        selectedId == dev.deviceId ||
                            (dev.pairCode.isNotBlank() && selectedId.equals(dev.pairCode, true))
                        )
                ) { onPickOnline(dev.deviceId) }
            }

            if (uiState.savedDevices.isNotEmpty()) {
                Spacer(Modifier.height(14.dp))
                Text("已保存", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
                Spacer(Modifier.height(4.dp))
                uiState.savedDevices.forEach { saved ->
                    val isPhone = saved.isAndroid ||
                        saved.lanWsUrl.contains(":8445/") ||
                        saved.wsUrl.contains(":8445/")
                    RailRow(
                        name = saved.deviceName.ifBlank { saved.deviceId },
                        meta = savedMetaSummary(saved),
                        right = null,
                        active = false,
                        isPhone = isPhone,
                        selected = !manualSelected && (
                            selectedId == saved.deviceId ||
                                (saved.pairCode.isNotBlank() && selectedId.equals(saved.pairCode, true))
                            ),
                        onDelete = { onDeleteSaved(saved.deviceId) }
                    ) { onPickSaved(saved.deviceId) }
                }
            }

            if (uiState.lanDevices.isEmpty() && uiState.onlineDevices.isEmpty() && uiState.savedDevices.isEmpty()) {
                Spacer(Modifier.height(10.dp))
                Text(
                    "暂无设备。请确认电脑已打开 BlinkDesk 且与本机连接同一 Wi-Fi，再点上方「扫描刷新」。",
                    style = MaterialTheme.typography.bodySmall,
                    color = Pc.text3
                )
            }
            Spacer(Modifier.height(8.dp))
        }

        // 底部常驻区：与 PC 端左侧栏对齐的「+ 手动连接」入口 + 局域网扫描状态
        Box(
            modifier = Modifier
                .fillMaxWidth()
                .height(1.dp)
                .background(Pc.line)
        )
        Spacer(Modifier.height(8.dp))
        Surface(
            onClick = onSelectManual,
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(12.dp),
            color = if (manualSelected) Pc.accentSoft else Pc.surface2,
            border = BorderStroke(1.dp, if (manualSelected) Pc.accentBorder else Pc.line)
        ) {
            Row(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(horizontal = 10.dp, vertical = 9.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                Box(
                    modifier = Modifier
                        .size(30.dp)
                        .background(
                            if (manualSelected) Pc.accent else Pc.surface,
                            CircleShape
                        )
                        .border(
                            1.dp,
                            if (manualSelected) Pc.accent else Pc.accentBorder,
                            CircleShape
                        ),
                    contentAlignment = Alignment.Center
                ) {
                    Icon(
                        Icons.Default.Add,
                        contentDescription = "手动连接",
                        tint = if (manualSelected) Color.White else Pc.accent,
                        modifier = Modifier.size(16.dp)
                    )
                }
                Spacer(Modifier.width(10.dp))
                Column(modifier = Modifier.weight(1f)) {
                    Text(
                        "手动连接",
                        style = MaterialTheme.typography.labelLarge,
                        color = if (manualSelected) Pc.accent else Pc.text,
                        fontWeight = FontWeight.SemiBold
                    )
                    Text(
                        "6 位短码 / 口令 / 跨网",
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.text3,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis
                    )
                }
            }
        }
        Spacer(Modifier.height(8.dp))
        Row(
            modifier = Modifier.padding(horizontal = 4.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Icon(
                Icons.Default.Monitor,
                contentDescription = null,
                tint = Pc.text3,
                modifier = Modifier.size(13.dp)
            )
            Spacer(Modifier.width(6.dp))
            Text(
                if (isScanning) "正在扫描局域网设备…" else "已发现 ${uiState.lanDevices.size} 台局域网设备",
                style = MaterialTheme.typography.labelSmall,
                color = Pc.text3
            )
        }
    }
}

@Composable
private fun RailRow(
    name: String,
    meta: String,
    right: String?,
    active: Boolean,
    selected: Boolean,
    isPhone: Boolean = false,
    onDelete: (() -> Unit)? = null,
    onClick: () -> Unit
) {
    Surface(
        onClick = onClick,
        modifier = Modifier
            .fillMaxWidth()
            .padding(vertical = 3.dp),
        shape = RoundedCornerShape(12.dp),
        color = if (selected) Pc.accentSoft else Color.Transparent,
        border = if (selected) BorderStroke(1.dp, Pc.accentBorder) else null
    ) {
        Row(
            modifier = Modifier.padding(
                start = 8.dp,
                end = if (onDelete != null) 0.dp else 8.dp,
                top = 8.dp,
                bottom = 8.dp
            ),
            verticalAlignment = Alignment.CenterVertically
        ) {
            DeviceCircleBadge(active = selected || active, size = 32.dp, isPhone = isPhone)
            Spacer(Modifier.width(10.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    name,
                    style = MaterialTheme.typography.labelLarge,
                    color = if (selected) Pc.accent else Pc.text,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
                Text(
                    meta,
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3,
                    maxLines = 1,
                    overflow = TextOverflow.Ellipsis
                )
            }
            if (right != null) {
                Surface(
                    shape = RoundedCornerShape(50),
                    color = if (active) Pc.greenSoft else Pc.surface2,
                    border = BorderStroke(1.dp, if (active) Pc.greenBorder else Pc.line)
                ) {
                    Text(
                        right,
                        modifier = Modifier.padding(horizontal = 7.dp, vertical = 2.dp),
                        style = MaterialTheme.typography.labelSmall,
                        color = if (active) Pc.green else Pc.text3,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
            if (onDelete != null) {
                IconButton(onClick = onDelete, modifier = Modifier.size(36.dp)) {
                    Icon(
                        Icons.Default.Delete,
                        contentDescription = "删除已保存设备",
                        tint = Pc.text3,
                        modifier = Modifier.size(16.dp)
                    )
                }
            }
        }
    }
}

@Composable
private fun ConnectDetail(
    uiState: RemoteSessionUiState,
    latestSaved: SavedDeviceRecord?,
    matchedOnline: OnlineDeviceDto?,
    wsUrl: String,
    tsWsUrlHint: String,
    deviceId: String,
    password: String,
    networkOpen: Boolean,
    inviteParseNotice: String?,
    onWsUrlChange: (String) -> Unit,
    onDeviceIdChange: (String) -> Unit,
    onPasswordChange: (String) -> Unit,
    onToggleCachePassword: (Boolean) -> Unit,
    onToggleNetwork: () -> Unit,
    onPickOnline: (String) -> Unit,
    onPickSaved: (String) -> Unit,
    onTailscaleLogin: () -> Unit,
    onTailscaleLogout: () -> Unit,
    wgStatus: com.agilecapsule.remotepc.wg.WgStatus,
    onPrepareWgPermission: () -> android.content.Intent?,
    onStartWg: () -> Unit,
    onStopWg: () -> Unit,
    onSelectTailscalePeer: (com.agilecapsule.remotepc.contract.TailscalePeerDto) -> Unit,
    onSelectLinkMode: (LinkCategory) -> Unit,
    onQuickConnectRoute: (routeUrl: String, routePwd: String) -> Unit,
    onQueryDevices: () -> Unit,
    onDeleteSaved: (String) -> Unit,
    onPasteInvite: () -> Unit,
    onOpenManualConnect: () -> Unit = {},
    onConnect: () -> Unit,
    twoPane: Boolean
) {
    val detailContext = LocalContext.current
    val ipPrefs = remember {
        detailContext.getSharedPreferences(IP_OVERRIDE_PREFS, android.content.Context.MODE_PRIVATE)
    }
    var serverIp by remember { mutableStateOf(ipPrefs.getString(IP_OVERRIDE_KEY, "").orEmpty()) }

    if (!twoPane) {
        Spacer(Modifier.height(14.dp))
    }

    val selectedLanHost = uiState.lanDevices.firstOrNull {
        it.deviceId == deviceId ||
            (it.pairCode.isNotBlank() && it.pairCode.equals(deviceId, true))
    }
    val showLanHero = selectedLanHost != null &&
        (latestSaved == null || selectedLanHost.deviceId != latestSaved.deviceId)

    if (showLanHero) {
        val lanHost = selectedLanHost!!
        val lanPwd = if (lanHost.passwordless && lanHost.lanSecret.isNotBlank()) {
            lanHost.lanSecret
        } else {
            password
        }
        val lanSubtitle = buildList {
            if (lanHost.ip.isNotBlank()) add(lanHost.ip)
            add(if (lanHost.isAndroid) "手机局域网直连" else "局域网电脑 · 支持高帧率硬解")
            if (lanHost.passwordless) add("免密直连")
        }.joinToString(" · ")

        GlacialTargetHero(
            name = lanHost.name.ifBlank { lanHost.deviceId },
            subtitle = lanSubtitle,
            modeBadge = if (lanHost.passwordless) "局域网免密 · UDP直连" else "局域网直连",
            online = true,
            saved = false,
            connecting = uiState.isConnecting,
            canConnect = !uiState.isConnecting && lanPwd.isNotBlank(),
            onPrimaryClick = {
                if (lanHost.wsUrl.isNotBlank()) onWsUrlChange(lanHost.wsUrl)
                onDeviceIdChange(lanHost.deviceId)
                if (lanPwd.isNotBlank()) onPasswordChange(lanPwd)
                onConnect()
            }
        )
        Spacer(Modifier.height(16.dp))
    } else if (latestSaved != null) {
        val isOnline = matchedOnline != null
        val savedRoutes = latestSaved.savedRoutes()
        var selectedQuickUrl by remember(latestSaved.deviceId, latestSaved.wsUrl) {
            mutableStateOf(latestSaved.wsUrl.ifBlank { savedRoutes.firstOrNull()?.wsUrl.orEmpty() })
        }
        var selectedMode by remember(latestSaved.deviceId) {
            mutableStateOf(
                if (savedRoutes.any { it.route == AccessRouteKind.LAN }) LinkCategory.LAN
                else LinkCategory.P2P
            )
        }
        fun routeForMode(mode: LinkCategory): SavedRouteCredential? = when (mode) {
            LinkCategory.LAN -> savedRoutes.firstOrNull { it.route == AccessRouteKind.LAN }
            LinkCategory.P2P -> savedRoutes.firstOrNull { it.route == AccessRouteKind.PUBLIC_DIRECT }
            LinkCategory.PUBLIC -> savedRoutes.firstOrNull { it.route == AccessRouteKind.TAILSCALE }
                ?: savedRoutes.firstOrNull { it.route == AccessRouteKind.PUBLIC_DIRECT }
        }
        val activeRoute = savedRoutes.firstOrNull { it.wsUrl.equals(selectedQuickUrl, ignoreCase = true) }
            ?: routeForMode(selectedMode)
            ?: savedRoutes.firstOrNull()
        val activeUrl = activeRoute?.wsUrl?.ifBlank { null } ?: latestSaved.wsUrl
        val activePwd = activeRoute?.password?.ifEmpty { null }
            ?: latestSaved.resolvePasswordForUrl(activeUrl)

        val metaLine = buildList {
            matchedOnline?.resolution?.takeIf { it.isNotBlank() }?.let { add(it) }
            matchedOnline?.codecs?.takeIf { it.isNotEmpty() }?.let { add(it.joinToString("/")) }
            add(
                if (activePwd.isNotEmpty()) "已存凭证 · ${EndpointClassifier.extractHost(activeUrl)}"
                else "下方填写密码"
            )
        }.joinToString(" · ")

        GlacialTargetHero(
            name = latestSaved.deviceName.ifBlank { latestSaved.deviceId },
            subtitle = metaLine,
            modeBadge = "${selectedMode.label} · ${if (activePwd.isNotEmpty()) "免密直连" else "密码鉴权"}",
            online = isOnline,
            saved = true,
            connecting = uiState.isConnecting,
            canConnect = !uiState.isConnecting && (activePwd.isNotEmpty() || password.isNotBlank()),
            onPrimaryClick = { onQuickConnectRoute(activeUrl, activePwd) }
        )
        Spacer(Modifier.height(10.dp))
        PcCard(modifier = Modifier.fillMaxWidth(), padding = 12.dp) {
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(8.dp)
            ) {
                LinkCategory.entries.forEach { mode ->
                    PcChip(
                        label = mode.label,
                        selected = selectedMode == mode,
                        modifier = Modifier.weight(1f)
                    ) {
                        selectedMode = mode
                        onSelectLinkMode(mode)
                        val target = routeForMode(mode)
                        if (target != null) {
                            selectedQuickUrl = target.wsUrl
                            onWsUrlChange(target.wsUrl)
                            if (target.password.isNotEmpty()) {
                                onPasswordChange(target.password)
                            }
                        }
                    }
                }
            }
        }
        Spacer(Modifier.height(16.dp))
    } else if (twoPane) {
        PcGlassCard {
            Text(
                "尚未选择远控设备",
                style = MaterialTheme.typography.titleLarge,
                color = Pc.text
            )
            Spacer(Modifier.height(6.dp))
            Text(
                "请在左侧列表选择局域网发现的电脑/手机免密直连，或使用「手动连接」输入 6 位短码、粘贴口令跨网连接。",
                style = MaterialTheme.typography.bodySmall,
                color = Pc.text3
            )
            Spacer(Modifier.height(14.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                PcPrimaryButton(
                    text = "手动连接设备",
                    modifier = Modifier.weight(1f)
                ) { onOpenManualConnect() }
                PcGhostButton(
                    text = "粘贴口令",
                    modifier = Modifier.weight(1f)
                ) {
                    onPasteInvite()
                    onOpenManualConnect()
                }
            }
        }
        Spacer(Modifier.height(16.dp))
    }

    if (twoPane && uiState.errorBanner != null) {
        Surface(
            modifier = Modifier.fillMaxWidth(),
            shape = RoundedCornerShape(12.dp),
            color = Pc.dangerSoft,
            border = BorderStroke(1.dp, Pc.dangerBorder)
        ) {
            Text(
                text = uiState.errorBanner,
                modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                style = MaterialTheme.typography.bodySmall,
                color = Pc.danger
            )
        }
        Spacer(Modifier.height(14.dp))
    }

    // 6-digit Pairing Stage：宽屏平板已移至左侧栏/顶栏专属「手动连接」视图，不再堆叠在设备 Hero 下方。
    if (!twoPane) {
    PcGlassCard {
        Text(
            "CONNECT ANYWHERE",
            style = MaterialTheme.typography.labelSmall.copy(letterSpacing = 0.6.sp),
            color = Pc.text3
        )
        Spacer(Modifier.height(4.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text("6 位连接短码", style = MaterialTheme.typography.titleMedium, color = Pc.text)
                Text(
                    "对照电脑端短码输入，或直接粘贴口令",
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3
                )
            }
            Surface(
                onClick = onPasteInvite,
                shape = RoundedCornerShape(50),
                color = Pc.accentSoft,
                border = BorderStroke(1.dp, Pc.accent.copy(alpha = 0.40f))
            ) {
                Row(
                    modifier = Modifier.padding(horizontal = 12.dp, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(5.dp)
                ) {
                    Icon(
                        Icons.Default.ContentPaste,
                        contentDescription = "粘贴电脑口令",
                        tint = Pc.accent,
                        modifier = Modifier.size(14.dp)
                    )
                    Text(
                        "粘贴口令",
                        style = MaterialTheme.typography.labelMedium,
                        color = Pc.accent,
                        fontWeight = FontWeight.SemiBold
                    )
                }
            }
        }

        Spacer(Modifier.height(14.dp))
        PcSegmentedCodeInput(
            value = deviceId,
            onValueChange = { raw ->
                val clean = raw.trim()
                onDeviceIdChange(if (clean.length <= 6 && !clean.contains("_")) clean else clean)
            }
        )

        if (inviteParseNotice != null) {
            Spacer(Modifier.height(8.dp))
            Text(inviteParseNotice, style = MaterialTheme.typography.bodySmall, color = Pc.accent)
        }

        Spacer(Modifier.height(12.dp))
        PcField(
            value = password,
            label = "连接密码（已存设备自动填入）",
            password = true,
            onValueChange = onPasswordChange
        )

        Spacer(Modifier.height(8.dp))
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.SpaceBetween
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text(
                    "保存登录凭证",
                    style = MaterialTheme.typography.labelLarge,
                    color = Pc.text
                )
                Text(
                    "公网、内网连接后分别加密保存，下次免密直连",
                    style = MaterialTheme.typography.labelSmall,
                    color = Pc.text3
                )
            }
            Switch(
                checked = uiState.settings.cachePassword,
                onCheckedChange = onToggleCachePassword,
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

        if (uiState.errorBanner != null) {
            Spacer(Modifier.height(12.dp))
            Surface(
                modifier = Modifier.fillMaxWidth(),
                shape = RoundedCornerShape(12.dp),
                color = Pc.danger.copy(alpha = 0.10f),
                border = BorderStroke(1.dp, Pc.danger.copy(alpha = 0.28f))
            ) {
                Text(
                    text = uiState.errorBanner,
                    modifier = Modifier.padding(horizontal = 14.dp, vertical = 10.dp),
                    style = MaterialTheme.typography.bodySmall,
                    color = Pc.danger
                )
            }
        }

        Spacer(Modifier.height(14.dp))
        // 已经有保存设备时，短码只是备用入口，弱化为次级按钮，避免一屏两个主按钮。
        if (latestSaved == null) {
            PcPrimaryButton(
                text = if (uiState.isConnecting) "正在鉴权并连接…" else "鉴权并连接 Windows 桌面",
                modifier = Modifier.fillMaxWidth(),
                loading = uiState.isConnecting,
                enabled = deviceId.isNotBlank() && password.isNotBlank()
            ) { onConnect() }
        } else {
            PcGhostButton(
                text = if (uiState.isConnecting) "正在鉴权并连接…" else "用短码鉴权并连接",
                modifier = Modifier.fillMaxWidth(),
                enabled = deviceId.isNotBlank() && password.isNotBlank() && !uiState.isConnecting
            ) { onConnect() }
        }
    }
    }

    Spacer(Modifier.height(24.dp))
    PcSectionLabel("网络加速")
    if (uiState.settings.tailscaleEnabled) {
        TailscaleStatusCard(
            uiState = uiState,
            currentWsUrl = wsUrl,
            tsWsUrlHint = tsWsUrlHint,
            onUseTsHint = {
                if (tsWsUrlHint.isNotBlank()) {
                    onWsUrlChange(tsWsUrlHint)
                }
            },
            onLogin = onTailscaleLogin,
            onLogout = onTailscaleLogout,
            onPickPeer = onSelectTailscalePeer
        )
        Spacer(Modifier.height(12.dp))
    }

    WgTunnelCard(
        wgStatus = wgStatus,
        onPrepare = onPrepareWgPermission,
        onStart = onStartWg,
        onStop = onStopWg
    )

    if (!twoPane) {
        if (uiState.onlineDevices.isNotEmpty()) {
            Spacer(Modifier.height(18.dp))
            val onlineLabel = if (EndpointClassifier.classify(wsUrl) == AccessRouteKind.LAN) {
                "局域网内在线"
            } else {
                "当前节点在线"
            }
            PcSectionLabel(onlineLabel, "${uiState.onlineDevices.size} 台")
            Spacer(Modifier.height(8.dp))
            PcCard(padding = 0.dp) {
                uiState.onlineDevices.forEach { dev ->
                    RailRow(
                        name = dev.deviceName.ifBlank { dev.deviceId },
                        meta = buildString {
                            if (dev.pairCode.isNotBlank()) append("短码 ${dev.pairCode} · ")
                            append(dev.os.ifBlank { "Windows" })
                            if (dev.resolution.isNotBlank()) append(" · ${dev.resolution}")
                        },
                        right = "在线",
                        active = true,
                        selected = deviceId == dev.deviceId ||
                            (dev.pairCode.isNotBlank() && deviceId.equals(dev.pairCode, true))
                    ) { onPickOnline(dev.deviceId) }
                }
            }
        }
        if (uiState.savedDevices.isNotEmpty()) {
            Spacer(Modifier.height(18.dp))
            PcSectionLabel("已保存设备", "${uiState.savedDevices.size} 台")
            Spacer(Modifier.height(8.dp))
            PcCard(padding = 0.dp) {
                uiState.savedDevices.forEach { saved ->
                    val hasPwd = saved.cachedPassword.isNotEmpty() || saved.savedRoutes().any { it.password.isNotEmpty() }
                    RailRow(
                        name = saved.deviceName.ifBlank { saved.deviceId },
                        meta = savedMetaSummary(saved),
                        right = if (hasPwd) "已记住" else null,
                        active = hasPwd,
                        selected = deviceId == saved.deviceId ||
                            (saved.pairCode.isNotBlank() && deviceId.equals(saved.pairCode, true)),
                        onDelete = { onDeleteSaved(saved.deviceId) }
                    ) { onPickSaved(saved.deviceId) }
                }
            }
        }
    }

    Spacer(Modifier.height(16.dp))
    PcCard(padding = 0.dp) {
        Row(
            modifier = Modifier
                .fillMaxWidth()
                .clickable { onToggleNetwork() }
                .padding(horizontal = 14.dp, vertical = 14.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            Column(modifier = Modifier.weight(1f)) {
                Text("信令地址与在线查询", style = MaterialTheme.typography.titleMedium, color = Pc.text)
                Text(wsUrl, style = MaterialTheme.typography.labelSmall, color = Pc.text3, maxLines = 1)
            }
            Text(
                if (networkOpen) "收起" else "展开",
                style = MaterialTheme.typography.labelMedium,
                color = Pc.text2
            )
        }
        AnimatedVisibility(
            visible = networkOpen,
            enter = fadeIn() + expandVertically(spring(dampingRatio = Spring.DampingRatioNoBouncy)),
            exit = fadeOut() + shrinkVertically(spring(dampingRatio = Spring.DampingRatioNoBouncy))
        ) {
            Column(
                modifier = Modifier
                    .fillMaxWidth()
                    .padding(start = 14.dp, end = 14.dp, bottom = 14.dp),
                verticalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                PcField(value = wsUrl, label = "信令 WS / WSS 地址", onValueChange = onWsUrlChange)
                Spacer(Modifier.height(8.dp))
                SignalingWifiUpdate(
                    wsUrl = wsUrl,
                    expectName = latestSaved?.deviceName,
                    onWsUrlChange = onWsUrlChange
                )
                Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    PcChip(
                        label = "局域网 ws://",
                        selected = wsUrl.trim().lowercase().startsWith("ws://"),
                        modifier = Modifier.weight(1f)
                    ) { onWsUrlChange(switchScheme(wsUrl, "ws://")) }
                    PcChip(
                        label = "公网 wss://",
                        selected = wsUrl.trim().lowercase().startsWith("wss://"),
                        modifier = Modifier.weight(1f)
                    ) { onWsUrlChange(switchScheme(wsUrl, "wss://")) }
                }
                PcField(
                    value = serverIp,
                    label = "服务器地址（可选，绕过 DNS 污染；支持 IPv4 或 IPv6，如 2408:8256::1）",
                    onValueChange = { raw ->
                        // IPv4 只允许数字和点；IPv6 还要允许冒号和十六进制字母。
                        val cleaned = raw.trim().filter {
                            it.isDigit() || it == '.' || it == ':' ||
                                it.lowercaseChar() in 'a'..'f'
                        }
                        serverIp = cleaned
                        ipPrefs.edit().putString(IP_OVERRIDE_KEY, cleaned).apply()
                    }
                )
                if (serverIp.isNotBlank()) {
                    Text(
                        "已指定服务器地址：连接时直接连 $serverIp（目标若是内网 IP 会整体替换，端口与路径不变）。改域名后请清空。",
                        style = MaterialTheme.typography.labelSmall,
                        color = Pc.text3
                    )
                }
                PcGhostButton(
                    text = if (uiState.isQueryingDevices) "查询中…" else "查询在线设备",
                    modifier = Modifier.fillMaxWidth(),
                    enabled = wsUrl.isNotBlank() && !uiState.isQueryingDevices
                ) { onQueryDevices() }
            }
        }
    }

    Spacer(Modifier.height(18.dp))
    Row(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.Center,
        verticalAlignment = Alignment.CenterVertically
    ) {
        Icon(
            Icons.Default.Security,
            contentDescription = null,
            tint = Pc.accent,
            modifier = Modifier.size(13.dp)
        )
        Spacer(Modifier.width(6.dp))
        Text(
            "Ed25519 身份校验 · Argon2id 零明文 · DTLS-SRTP",
            style = MaterialTheme.typography.labelSmall,
            color = Pc.text3
        )
    }
}

@Composable
private fun TailscaleStatusCard(
    uiState: RemoteSessionUiState,
    currentWsUrl: String,
    tsWsUrlHint: String,
    onUseTsHint: () -> Unit,
    onLogin: () -> Unit,
    onLogout: () -> Unit,
    onPickPeer: (com.agilecapsule.remotepc.contract.TailscalePeerDto) -> Unit
) {
    val ts = uiState.tailscaleStatus
    val isRunning = ts.state == "Running"
    PcCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically
        ) {
            StatusDot(active = isRunning)
            Spacer(Modifier.width(8.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text("公网组网 · Tailscale", style = MaterialTheme.typography.titleMedium, color = Pc.text)
                val subtitle = when {
                    isRunning && ts.ip4.isNotBlank() -> "在线 · 本机虚拟 IP ${ts.ip4}"
                    uiState.isTailscaleBusy -> "正在获取登录链接…"
                    ts.state == "NeedsLogin" -> "需登录 Tailscale 账号即可跨网直连"
                    ts.error.isNotBlank() -> ts.error
                    else -> "状态: ${ts.state.ifBlank { "启动中" }}"
                }
                Text(subtitle, style = MaterialTheme.typography.labelSmall, color = if (isRunning) Pc.accent else Pc.text3, maxLines = 1)
            }
            if (isRunning) {
                PcChip(label = "注销", selected = false) { onLogout() }
            } else {
                PcChip(
                    label = if (uiState.isTailscaleBusy) "登录中…" else "登录 Tailscale",
                    selected = true
                ) {
                    if (!uiState.isTailscaleBusy) onLogin()
                }
            }
        }

        if (isRunning && tsWsUrlHint.isNotBlank() && !currentWsUrl.equals(tsWsUrlHint, ignoreCase = true)) {
            Spacer(Modifier.height(10.dp))
            PcGhostButton(
                text = "切换为口令中的 Tailscale 公网地址 ($tsWsUrlHint)",
                modifier = Modifier.fillMaxWidth()
            ) { onUseTsHint() }
        }

        if (isRunning && uiState.tailscalePeers.isNotEmpty()) {
            Spacer(Modifier.height(10.dp))
            Text("组网内设备 (${uiState.tailscalePeers.size})", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
            Spacer(Modifier.height(6.dp))
            uiState.tailscalePeers.forEach { peer ->
                val selected = currentWsUrl.contains(peer.ip4)
                RailRow(
                    name = peer.hostName.ifBlank { peer.dnsName },
                    meta = "${peer.ip4} · ${peer.os.ifBlank { "未知系统" }}",
                    right = if (peer.online) "在线" else "离线",
                    active = peer.online,
                    selected = selected
                ) {
                    onPickPeer(peer)
                }
            }
        }
    }
}

@Composable
private fun WgTunnelCard(
    wgStatus: WgStatus,
    onPrepare: () -> Intent?,
    onStart: () -> Unit,
    onStop: () -> Unit
) {
    val launcher = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        if (result.resultCode == Activity.RESULT_OK) onStart()
    }

    val subtitle = when {
        wgStatus.error != null -> wgStatus.error
        wgStatus.isUp -> "在线 · ${wgStatus.configSource}配置 · 仅内网/隧道网段走隧道"
        else -> "未连接 · 三层加密 VPN，内网与隧道网段走 WG"
    }

    PcCard {
        Row(
            modifier = Modifier.fillMaxWidth(),
            verticalAlignment = Alignment.CenterVertically
        ) {
            StatusDot(active = wgStatus.isUp)
            Spacer(Modifier.width(8.dp))
            Column(modifier = Modifier.weight(1f)) {
                Text("WireGuard 加密隧道", style = MaterialTheme.typography.titleMedium, color = Pc.text)
                Text(
                    subtitle,
                    style = MaterialTheme.typography.labelSmall,
                    color = if (wgStatus.isUp) Pc.accent else Pc.text3,
                    maxLines = 2
                )
            }
            Switch(
                checked = wgStatus.isUp,
                onCheckedChange = { checked ->
                    if (checked) {
                        val intent = onPrepare()
                        if (intent != null) launcher.launch(intent) else onStart()
                    } else {
                        onStop()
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
        if (wgStatus.isUp) {
            Spacer(Modifier.height(10.dp))
            Row(horizontalArrangement = Arrangement.spacedBy(10.dp)) {
                Text("↓ ${formatWgBytes(wgStatus.rxBytes)}", style = MaterialTheme.typography.labelSmall, color = Pc.text2)
                Text("↑ ${formatWgBytes(wgStatus.txBytes)}", style = MaterialTheme.typography.labelSmall, color = Pc.text2)
                Text("握手 ${wgHandshakeLabel(wgStatus.lastHandshakeEpochMs)}", style = MaterialTheme.typography.labelSmall, color = Pc.text3)
            }
        }
    }
}

private fun formatWgBytes(b: Long): String {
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

private fun wgHandshakeLabel(epochMs: Long): String {
    if (epochMs <= 0) return "—"
    val diff = System.currentTimeMillis() - epochMs
    if (diff < 0) return "刚"
    val sec = diff / 1000
    return when {
        sec < 60 -> "${sec}s 前"
        sec < 3600 -> "${sec / 60}m 前"
        else -> "${sec / 3600}h 前"
    }
}

private fun switchScheme(current: String, scheme: String): String {
    val trimmed = current.trim()
    val other = if (scheme == "ws://") "wss://" else "ws://"
    val switched = when {
        trimmed.startsWith(scheme, ignoreCase = true) -> trimmed
        trimmed.startsWith(other, ignoreCase = true) -> scheme + trimmed.substring(other.length)
        trimmed.isEmpty() -> scheme
        else -> scheme + trimmed
    }
    return alignSchemePort(switched)
}

/**
 * 只做形式归一：去首尾空白、补默认路径。
 * 端口一律照用户/邀请口令里写的原样使用——判断该走哪个端口是连接流程的事，
 * 界面层不改写地址，避免把别人部署在非标准端口上的服务改坏。
 */
private fun normalizeSignalingUrl(url: String): String {
    val trimmed = url.trim()
    if (trimmed.isEmpty()) return trimmed
    val hasPath = trimmed.substringAfter("://", "").contains('/')
    return if (hasPath) trimmed else "$trimmed/ws"
}

private fun alignSchemePort(url: String): String = normalizeSignalingUrl(url)

@Composable
private fun AvatarBox(size: Dp = 32.dp) {
    Box(
        modifier = Modifier
            .size(size)
            .background(Pc.surface2, RoundedCornerShape(9.dp)),
        contentAlignment = Alignment.Center
    ) {
        AppBrandMark(size = size * 0.85f)
    }
}

@Composable
private fun PcField(
    value: String,
    label: String,
    password: Boolean = false,
    onValueChange: (String) -> Unit
) {
    OutlinedTextField(
        value = value,
        onValueChange = onValueChange,
        modifier = Modifier.fillMaxWidth(),
        singleLine = true,
        shape = RoundedCornerShape(14.dp),
        label = { Text(label, style = MaterialTheme.typography.labelMedium, color = Pc.text3) },
        textStyle = MaterialTheme.typography.bodyLarge,
        visualTransformation = if (password) PasswordVisualTransformation() else VisualTransformation.None,
        keyboardOptions = if (password) {
            KeyboardOptions(keyboardType = KeyboardType.Password)
        } else {
            KeyboardOptions(keyboardType = KeyboardType.Uri)
        },
        colors = OutlinedTextFieldDefaults.colors(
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
    )
}

/**
 * 「按当前 Wi-Fi 更新地址」：
 * 1. 先做局域网发现（UDP 48899），找到电脑端就直接用它当前的 `ws://ip:port/ws`；
 * 2. 找不到时退化为「按本机 Wi-Fi 网段重写信令主机的前三段 IP」，保留端口与路径。
 */
@Composable
private fun SignalingWifiUpdate(
    wsUrl: String,
    expectName: String?,
    onWsUrlChange: (String) -> Unit
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    var busy by remember { mutableStateOf(false) }
    var notice by remember { mutableStateOf<String?>(null) }

    Column(modifier = Modifier.fillMaxWidth()) {
        PcGhostButton(
            if (busy) "正在按当前 Wi-Fi 更新…" else "按当前 Wi-Fi 更新地址",
            Modifier.fillMaxWidth()
        ) {
            if (busy) return@PcGhostButton
            busy = true
            notice = null
            scope.launch {
                val outcome = withContext(Dispatchers.IO) {
                    val hosts = runCatching { LanDiscovery.discover(1600, context) }
                        .getOrDefault(emptyList())
                        .filter { it.wsUrl.isNotBlank() && !it.isAndroid }
                    val matched = hosts.firstOrNull { host ->
                        expectName != null && expectName.isNotBlank() && host.name.contains(expectName)
                    } ?: hosts.firstOrNull()
                    if (matched != null) {
                        matched.wsUrl to "已发现「${matched.name.ifBlank { matched.ip }}」，地址已更新"
                    } else {
                        val local = currentWifiIpv4(context)
                        val rewritten = local?.let { rewriteHostToSubnet(wsUrl, it) }
                        if (rewritten != null) {
                            rewritten to "未发现电脑端，已按本机网段更新为 $rewritten"
                        } else {
                            null
                        }
                    }
                }
                if (outcome != null) {
                    onWsUrlChange(outcome.first)
                    notice = outcome.second
                } else {
                    notice = "当前 Wi-Fi 下未发现电脑端：请确认电脑端已启动且与手机同一网络"
                }
                busy = false
            }
        }
        if (notice != null) {
            Spacer(Modifier.height(6.dp))
            Text(
                notice!!,
                style = MaterialTheme.typography.labelSmall,
                color = Pc.text3
            )
        }
    }
}

/** 当前 Wi-Fi / 有线网卡的 IPv4 地址（VPN 抢占默认网络时枚举网卡兜底）。 */
private fun currentWifiIpv4(context: android.content.Context): String? {
    val cm = context.getSystemService(android.content.Context.CONNECTIVITY_SERVICE)
        as? android.net.ConnectivityManager
    val link = cm?.let { manager ->
        manager.activeNetwork?.let { manager.getLinkProperties(it) }
    }
    val iface = link?.interfaceName.orEmpty()
    if (iface.startsWith("wlan") || iface.startsWith("eth")) {
        link?.linkAddresses
            ?.map { it.address }
            ?.filterIsInstance<Inet4Address>()
            ?.firstOrNull()
            ?.hostAddress
            ?.let { return it }
    }
    return runCatching {
        java.net.NetworkInterface.getNetworkInterfaces()
            .toList()
            .filter { it.isUp && !it.isLoopback }
            .filter { it.name.startsWith("wlan") || it.name.startsWith("eth") }
            .flatMap { it.inetAddresses.toList() }
            .filterIsInstance<Inet4Address>()
            .mapNotNull { it.hostAddress }
            .firstOrNull()
    }.getOrNull()
}

/** 把信令地址的主机前三段替换成当前 Wi-Fi 网段，保留原主机最后一段、端口与路径。 */
private fun rewriteHostToSubnet(wsUrl: String, localIp: String): String? {
    val uri = runCatching { URI(wsUrl.trim()) }.getOrNull() ?: return null
    val host = uri.host ?: return null
    val hostParts = host.split(".")
    val localParts = localIp.split(".")
    if (hostParts.size != 4 || localParts.size != 4) return null
    if (hostParts.any { it.toIntOrNull() == null } || localParts.any { it.toIntOrNull() == null }) {
        return null
    }
    val newHost = "${localParts[0]}.${localParts[1]}.${localParts[2]}.${hostParts[3]}"
    val scheme = if (wsUrl.trim().startsWith("wss://", ignoreCase = true)) "wss" else "ws"
    val port = if (uri.port > 0) ":${uri.port}" else ""
    val path = uri.rawPath?.takeIf { it.isNotBlank() } ?: "/ws"
    return "$scheme://$newHost$port$path"
}
