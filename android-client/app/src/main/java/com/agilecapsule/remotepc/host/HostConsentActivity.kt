package com.agilecapsule.remotepc.host

import android.app.Activity
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.os.Bundle
import android.util.Log
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts

/**
 * 透明按需录屏授权页：
 * 当电脑或其他手机主动向本机发起远控而本机尚未开启录屏服务时自动弹出，
 * 用户只需在系统对话框点一次「立即开始 / 允许」，即自动启动 HostService 并秒接来电。
 */
class HostConsentActivity : ComponentActivity() {

    private val tag = "HostConsent"
    private var launched = false

    private val projectionLauncher = registerForActivityResult(
        ActivityResultContracts.StartActivityForResult()
    ) { result ->
        val data = result.data
        if (result.resultCode == Activity.RESULT_OK && data != null) {
            Log.i(tag, "用户已同意按需投屏授权，启动 HostService")
            HostService.start(applicationContext, data, "")
        } else {
            Log.i(tag, "用户取消了按需投屏授权")
            HostStandbyManager.rejectPendingSession("USER_REJECTED", "对方取消了屏幕共享授权")
            Toast.makeText(applicationContext, "已取消远程投屏授权", Toast.LENGTH_SHORT).show()
        }
        finish()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        HostStandbyManager.cancelConsentNotification(applicationContext)
        launchProjectionIfNeeded(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        HostStandbyManager.cancelConsentNotification(applicationContext)
        launchProjectionIfNeeded(intent)
    }

    private fun launchProjectionIfNeeded(src: Intent?) {
        if (launched) return
        launched = true
        val clientName = src?.getStringExtra(EXTRA_CLIENT_NAME).orEmpty().ifBlank { "远端设备" }
        Toast.makeText(applicationContext, "$clientName 请求控制本机，请点允许", Toast.LENGTH_SHORT).show()

        val mgr = runCatching { getSystemService(MediaProjectionManager::class.java) }.getOrNull()
        val captureIntent = runCatching { mgr?.createScreenCaptureIntent() }.getOrNull()
        if (captureIntent == null) {
            HostStandbyManager.rejectPendingSession("PROJECTION_UNAVAILABLE", "系统不支持录屏授权")
            finish()
            return
        }
        runCatching {
            projectionLauncher.launch(captureIntent)
        }.onFailure { err ->
            Log.e(tag, "拉起系统录屏授权失败", err)
            HostStandbyManager.rejectPendingSession("PROJECTION_LAUNCH_FAILED", "无法拉起录屏授权弹窗")
            finish()
        }
    }

    companion object {
        const val EXTRA_CLIENT_NAME = "extra_client_name"
    }
}
