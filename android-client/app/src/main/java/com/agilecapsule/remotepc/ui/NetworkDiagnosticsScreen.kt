package com.agilecapsule.remotepc.ui

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.agilecapsule.remotepc.net.CheckStatus
import com.agilecapsule.remotepc.net.DiagnosticItem
import com.agilecapsule.remotepc.net.NetworkDiagnostics
import com.agilecapsule.remotepc.ui.theme.LiquidGlassBackdrop
import com.agilecapsule.remotepc.ui.theme.Pc
import com.agilecapsule.remotepc.ui.theme.LiquidGlassBackdrop
import com.agilecapsule.remotepc.ui.theme.PcCard
import com.agilecapsule.remotepc.ui.theme.LiquidGlassBackdrop
import com.agilecapsule.remotepc.ui.theme.PcGhostButton
import com.agilecapsule.remotepc.ui.theme.LiquidGlassBackdrop
import com.agilecapsule.remotepc.ui.theme.PcGlassCard
import com.agilecapsule.remotepc.ui.theme.LiquidGlassBackdrop
import com.agilecapsule.remotepc.ui.theme.PcPrimaryButton
import com.agilecapsule.remotepc.ui.theme.LiquidGlassBackdrop
import com.agilecapsule.remotepc.ui.theme.PcSectionLabel
import kotlinx.coroutines.launch

/**
 * 网络体检页：一次性给出「能不能连、为什么慢、要不要开中继」的结论。
 */
@Composable
fun NetworkDiagnosticsScreen(
    signalingUrl: String,
    onBack: () -> Unit
) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val items = remember { mutableStateListOf<DiagnosticItem>() }
    var running by remember { mutableStateOf(false) }
    var verdict by remember { mutableStateOf<Pair<String, String>?>(null) }
    var failure by remember { mutableStateOf<String?>(null) }

    fun runAll() {
        if (running) return
        scope.launch {
            running = true
            failure = null
            verdict = null
            items.clear()
            try {
                val diag = NetworkDiagnostics(context.applicationContext, signalingUrl)
                items.add(diag.checkTransport())
                items.add(diag.checkLocalAddress())
                val probe = diag.probePublicV4()
                diag.v4Items(probe).forEach { items.add(it) }
                items.add(diag.checkIpv6())
                items.add(diag.checkSignaling())
                verdict = diag.verdictOf(items.toList())
            } catch (e: Throwable) {
                failure = e.javaClass.simpleName + ": " + (e.message ?: "无描述")
            } finally {
                running = false
            }
        }
    }

    LaunchedEffect(Unit) { runAll() }

    Box(modifier = Modifier.fillMaxSize()) {
        LiquidGlassBackdrop(modifier = Modifier.fillMaxSize())
        Column(
            modifier = Modifier
                .fillMaxSize()
                .navigationBarsPadding()
                .imePadding()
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
                    .widthIn(max = 640.dp)
                    .align(Alignment.CenterHorizontally)
                    .padding(horizontal = 12.dp, vertical = 6.dp),
                verticalAlignment = Alignment.CenterVertically
            ) {
                IconButton(onClick = onBack, modifier = Modifier.size(44.dp)) {
                    Icon(
                        Icons.AutoMirrored.Filled.ArrowBack,
                        contentDescription = "返回",
                        tint = Pc.text2,
                        modifier = Modifier.size(20.dp)
                    )
                }
                Spacer(Modifier.size(4.dp))
                Column {
                    Text("网络体检", style = MaterialTheme.typography.titleLarge.copy(fontWeight = FontWeight.Bold), color = Pc.text)
                    Text(
                        "公网可达性 · NAT 类型 · IPv6 · 端到端时延",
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
                .fillMaxWidth(),
            contentAlignment = Alignment.TopCenter
        ) {
            Column(
                modifier = Modifier
                    .widthIn(max = 640.dp)
                    .fillMaxHeight()
                    .verticalScroll(rememberScrollState())
                    .padding(horizontal = 16.dp)
            ) {
            Spacer(Modifier.height(14.dp))

            PcGlassCard(modifier = Modifier.fillMaxWidth()) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    if (running) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(12.dp),
                            strokeWidth = 2.dp,
                            color = Pc.accent
                        )
                    } else {
                        Box(
                            modifier = Modifier
                                .size(10.dp)
                                .background(
                                    if (verdict == null) Pc.text3 else Pc.accent,
                                    CircleShape
                                )
                        )
                    }
                    Spacer(Modifier.size(10.dp))
                    Text(
                        text = when {
                            verdict != null -> verdict!!.first
                            running -> "正在检测…"
                            else -> "尚未检测"
                        },
                        style = MaterialTheme.typography.headlineMedium,
                        color = Pc.text,
                        fontWeight = FontWeight.SemiBold
                    )
                }
                if (verdict != null) {
                    Spacer(Modifier.height(8.dp))
                    Text(
                        verdict!!.second,
                        style = MaterialTheme.typography.bodyLarge,
                        color = Pc.text2
                    )
                } else if (running) {
                    Spacer(Modifier.height(8.dp))
                    Text(
                        "正在向公开 STUN 服务器发起探测，约需 5–10 秒",
                        style = MaterialTheme.typography.bodySmall,
                        color = Pc.text3
                    )
                }
            }

            if (failure != null) {
                Spacer(Modifier.height(12.dp))
                PcCard {
                    Text(
                        "检测中断：$failure",
                        style = MaterialTheme.typography.bodySmall,
                        color = Pc.danger
                    )
                }
            }

            Spacer(Modifier.height(18.dp))
            PcSectionLabel("检测明细", trailing = if (items.isEmpty()) null else "${items.size} 项")
            Spacer(Modifier.height(8.dp))
            PcCard(padding = 0.dp) {
                if (items.isEmpty() && !running) {
                    Text(
                        "点击下方「重新检测」开始",
                        style = MaterialTheme.typography.bodySmall,
                        color = Pc.text3,
                        modifier = Modifier.padding(14.dp)
                    )
                }
                items.forEachIndexed { index, item ->
                    if (index > 0) DividerLine()
                    DiagnosticRow(item)
                }
                if (running && items.isNotEmpty()) {
                    DividerLine()
                    Row(
                        modifier = Modifier
                            .fillMaxWidth()
                            .padding(horizontal = 14.dp, vertical = 12.dp),
                        verticalAlignment = Alignment.CenterVertically
                    ) {
                        CircularProgressIndicator(
                            modifier = Modifier.size(12.dp),
                            strokeWidth = 2.dp,
                            color = Pc.accent
                        )
                        Spacer(Modifier.size(10.dp))
                        Text(
                            "继续探测中…",
                            style = MaterialTheme.typography.bodySmall,
                            color = Pc.text3
                        )
                    }
                }
            }

            Spacer(Modifier.height(18.dp))
            Row(
                modifier = Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.spacedBy(10.dp)
            ) {
                PcPrimaryButton(
                    text = "重新检测",
                    modifier = Modifier.weight(1f),
                    loading = running,
                    onClick = { runAll() }
                )
                PcGhostButton(
                    text = "复制报告",
                    modifier = Modifier.weight(1f),
                    enabled = items.isNotEmpty() && !running
                ) {
                    val report = NetworkDiagnostics.buildReport(items.toList(), verdict)
                    val clip = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
                    clip.setPrimaryClip(ClipData.newPlainText("网络体检报告", report))
                    Toast.makeText(context, "报告已复制到剪贴板", Toast.LENGTH_SHORT).show()
                }
            }

            Spacer(Modifier.height(14.dp))
            Text(
                "仅做 UDP/TCP 探测，不经过中继、不上传任何本机数据。IPv6 判定依赖运营商是否下发前缀。",
                style = MaterialTheme.typography.bodySmall,
                color = Pc.text3
            )
            Spacer(Modifier.height(28.dp))
            }
        }
        }
    }
}

@Composable
private fun DiagnosticRow(item: DiagnosticItem) {
    val color = statusColor(item.status)
    Column(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 14.dp, vertical = 12.dp)
    ) {
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(
                modifier = Modifier
                    .size(7.dp)
                    .background(color, CircleShape)
            )
            Spacer(Modifier.size(9.dp))
            Text(
                item.title,
                style = MaterialTheme.typography.titleMedium,
                color = Pc.text,
                fontWeight = FontWeight.Medium
            )
        }
        Spacer(Modifier.height(5.dp))
        Text(
            item.value,
            style = MaterialTheme.typography.bodyLarge.copy(fontFamily = Pc.mono),
            color = color
        )
        if (item.note.isNotBlank()) {
            Spacer(Modifier.height(3.dp))
            Text(
                item.note,
                style = MaterialTheme.typography.bodySmall,
                color = Pc.text3
            )
        }
    }
}

@Composable
private fun statusColor(status: CheckStatus): Color = when (status) {
    CheckStatus.PASS -> Pc.green
    CheckStatus.WARN -> Pc.warn
    CheckStatus.FAIL -> Pc.danger
    else -> Pc.text3
}

@Composable
private fun DividerLine() {
    Box(
        modifier = Modifier
            .fillMaxWidth()
            .padding(horizontal = 14.dp)
            .height(1.dp)
            .background(Pc.line)
    )
}
