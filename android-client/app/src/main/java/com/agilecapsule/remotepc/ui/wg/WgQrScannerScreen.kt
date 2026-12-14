package com.agilecapsule.remotepc.ui.wg

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.PathEffect
import androidx.compose.ui.platform.LocalContext
import androidx.lifecycle.compose.LocalLifecycleOwner
import androidx.compose.ui.unit.dp
import androidx.core.content.ContextCompat
import com.agilecapsule.remotepc.ui.theme.Pc
import com.google.mlkit.vision.barcode.BarcodeScanning
import com.google.mlkit.vision.barcode.common.Barcode
import com.google.mlkit.vision.common.InputImage
import java.util.concurrent.Executors

/**
 * WireGuard 配置二维码扫码界面。
 *
 * 预览走 CameraX，码图识别走 ML Kit 离线条码模型（bundled，不依赖 GMS）。
 * 识别到首个有效二维码内容后回调 [onResult]，由上层走既有 conf 校验与加密落盘流程。
 *
 * @param onResult 识别到二维码原文（conf 文本）
 * @param onCancel 取消扫码返回上一页
 * @param title 顶部标题
 * @param hint 底部提示文案
 */
@Composable
fun WgQrScannerScreen(
    onResult: (String) -> Unit,
    onCancel: () -> Unit,
    title: String = "扫描 WireGuard 配置二维码",
    hint: String = "将配置二维码放入框内，自动识别"
) {
    val context = LocalContext.current
    val lifecycleOwner = LocalLifecycleOwner.current

    val hasCameraFeature = remember {
        context.packageManager.hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY)
    }
    var hasPermission by remember {
        mutableStateOf(
            ContextCompat.checkSelfPermission(context, Manifest.permission.CAMERA) ==
                PackageManager.PERMISSION_GRANTED
        )
    }
    val permissionLauncher = rememberLauncherForActivityResult(
        ActivityResultContracts.RequestPermission()
    ) { granted -> hasPermission = granted }

    LaunchedEffect(Unit) {
        if (!hasPermission && hasCameraFeature) {
            permissionLauncher.launch(Manifest.permission.CAMERA)
        }
    }

    val previewView = remember { PreviewView(context) }
    val analyzerExecutor = remember { Executors.newSingleThreadExecutor() }
    val scanner = remember {
        BarcodeScanning.getClient(
            com.google.mlkit.vision.barcode.BarcodeScannerOptions.Builder()
                .setBarcodeFormats(Barcode.FORMAT_QR_CODE)
                .build()
        )
    }
    // 去抖：识别成功后只回调一次，避免帧重复触发。
    val handled = remember { mutableStateOf(false) }

    DisposableEffect(scanner) {
        onDispose {
            scanner.close()
            analyzerExecutor.shutdown()
        }
    }

    LaunchedEffect(hasPermission, hasCameraFeature) {
        if (!hasPermission || !hasCameraFeature) return@LaunchedEffect
        val cameraProvider = ProcessCameraProvider.getInstance(context).get()
        val preview = Preview.Builder().build().also {
            it.setSurfaceProvider(previewView.surfaceProvider)
        }
        val analysis = ImageAnalysis.Builder()
            .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
            .build()
        analysis.setAnalyzer(analyzerExecutor) { imageProxy ->
            val mediaImage = imageProxy.image
            if (mediaImage == null) {
                imageProxy.close()
                return@setAnalyzer
            }
            val inputImage = InputImage.fromMediaImage(
                mediaImage,
                imageProxy.imageInfo.rotationDegrees
            )
            scanner.process(inputImage)
                .addOnSuccessListener { barcodes ->
                    if (handled.value) return@addOnSuccessListener
                    val content = barcodes.firstOrNull()?.rawValue
                    if (!content.isNullOrBlank()) {
                        handled.value = true
                        onResult(content)
                    }
                }
                .addOnCompleteListener { imageProxy.close() }
        }
        cameraProvider.unbindAll()
        cameraProvider.bindToLifecycle(
            lifecycleOwner,
            CameraSelector.DEFAULT_BACK_CAMERA,
            preview,
            analysis
        )
    }

    Box(Modifier.fillMaxSize().background(Color.Black)) {
        if (hasCameraFeature && hasPermission) {
            AndroidViewPreview(previewView, Modifier.fillMaxSize())
        } else {
            Column(
                modifier = Modifier
                    .fillMaxSize()
                    .padding(24.dp),
                horizontalAlignment = Alignment.CenterHorizontally,
                verticalArrangement = Arrangement.Center
            ) {
                Text(
                    if (!hasCameraFeature) "设备没有可用相机"
                    else "需要相机权限才能扫码导入配置",
                    style = MaterialTheme.typography.titleMedium,
                    color = Pc.text
                )
                Spacer(Modifier.height(12.dp))
                Text(
                    "可在系统设置中为本应用开启相机权限后重试",
                    style = MaterialTheme.typography.bodySmall,
                    color = Pc.text3
                )
                Spacer(Modifier.height(16.dp))
                Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                    TextButton(onClick = onCancel) { Text("取消") }
                    if (hasCameraFeature) {
                        TextButton(onClick = {
                            val intent = Intent(
                                Settings.ACTION_APPLICATION_DETAILS_SETTINGS,
                                Uri.fromParts("package", context.packageName, null)
                            )
                            context.startActivity(intent)
                        }) { Text("去设置") }
                    }
                }
            }
        }

        // 顶部栏
        Row(
            modifier = Modifier
                .align(Alignment.TopStart)
                .fillMaxWidth()
                .padding(horizontal = 8.dp, vertical = 10.dp),
            verticalAlignment = Alignment.CenterVertically
        ) {
            IconButton(onClick = onCancel) {
                Icon(
                    Icons.AutoMirrored.Filled.ArrowBack,
                    contentDescription = "返回",
                    tint = Color.White,
                    modifier = Modifier.size(22.dp)
                )
            }
            Text(
                title,
                style = MaterialTheme.typography.titleMedium,
                color = Color.White
            )
        }

        // 中心取景框（四角 + 虚线边框）
        Box(
            modifier = Modifier
                .align(Alignment.Center)
                .size(240.dp)
        ) {
            ScannerFrameOverlay(Modifier.fillMaxSize(), Pc.accent)
        }

        Text(
            hint,
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .padding(bottom = 56.dp),
            style = MaterialTheme.typography.bodySmall,
            color = Color.White.copy(alpha = 0.85f)
        )
    }
}

@Composable
private fun AndroidViewPreview(previewView: PreviewView, modifier: Modifier) {
    androidx.compose.ui.viewinterop.AndroidView(
        factory = { previewView },
        modifier = modifier
    )
}

@Composable
private fun ScannerFrameOverlay(modifier: Modifier, color: Color) {
    androidx.compose.foundation.Canvas(modifier = modifier) {
        val frameSize = size.minDimension
        val stroke = 4.dp.toPx()
        val corner = 28.dp.toPx()
        // 虚线内框
        drawRoundRect(
            color = color.copy(alpha = 0.35f),
            topLeft = Offset(stroke, stroke),
            size = Size(frameSize - stroke * 2, frameSize - stroke * 2),
            cornerRadius = CornerRadius(corner, corner),
            style = androidx.compose.ui.graphics.drawscope.Stroke(
                width = 1.5.dp.toPx(),
                pathEffect = PathEffect.dashPathEffect(floatArrayOf(12f, 10f))
            )
        )
        // 四个实线角
        val arm = 32.dp.toPx()
        val corners = listOf(
            Offset(0f, 0f) to Offset(1f, 1f),
            Offset(frameSize, 0f) to Offset(-1f, 1f),
            Offset(0f, frameSize) to Offset(1f, -1f),
            Offset(frameSize, frameSize) to Offset(-1f, -1f)
        )
        corners.forEach { (start, dir) ->
            // 水平边
            drawLine(
                color = color,
                start = start,
                end = Offset(start.x + dir.x * arm, start.y),
                strokeWidth = stroke
            )
            // 垂直边
            drawLine(
                color = color,
                start = start,
                end = Offset(start.x, start.y + dir.y * arm),
                strokeWidth = stroke
            )
        }
    }
}
