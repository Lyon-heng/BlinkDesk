// SPDX-License-Identifier: GPL-3.0-or-later
package com.agilecapsule.remotepc.host

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.media.projection.MediaProjectionManager
import android.os.Bundle
import android.util.Log
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts

/**
 * 电脑请求投屏时申请系统录屏授权（MediaProjection 必须由可见 Activity 发起）。
 *
 * 授权通过后把 resultData 交给 [NectarMirrorService] 建立 NectarLink 投屏流；
 * 用户拒绝时通知 core，避免电脑端一直等待。
 */
class NectarMirrorConsentActivity : ComponentActivity() {

    private data class Request(
        val pcId: String,
        val maxSize: Int,
        val fps: Int,
        val bitrate: Int,
        val stayAwake: Boolean,
    )

    private val launcher = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        val request = pending
        pending = null
        if (request == null) {
            finish()
            return@registerForActivityResult
        }
        val data = result.data
        if (result.resultCode == Activity.RESULT_OK && data != null) {
            NectarMirrorService.start(
                context = applicationContext,
                pcId = request.pcId,
                resultCode = result.resultCode,
                data = data,
                maxSize = request.maxSize,
                fps = request.fps,
                bitrate = request.bitrate,
                stayAwake = request.stayAwake,
            )
        } else {
            Log.i(TAG, "用户拒绝录屏授权")
            NectarRuntime.endMirror(request.pcId, "declined")
        }
        finish()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val request = pending
        if (request == null) {
            finish()
            return
        }
        if (NectarMirrorService.isRunning) {
            pending = null
            finish()
            return
        }
        val manager = runCatching { getSystemService(MediaProjectionManager::class.java) }.getOrNull()
        val intent = runCatching { manager?.createScreenCaptureIntent() }.getOrNull()
        if (intent == null) {
            pending = null
            NectarRuntime.endMirror(request.pcId, "no projection manager")
            finish()
            return
        }
        launcher.launch(intent)
    }

    companion object {
        private const val TAG = "NectarConsent"

        @Volatile
        private var pending: Request? = null

        fun request(
            context: Context,
            pcId: String,
            maxSize: Int,
            fps: Int,
            bitrate: Int,
            audio: Boolean,
            stayAwake: Boolean,
        ) {
            pending = Request(pcId, maxSize, fps, bitrate, stayAwake)
            runCatching {
                context.startActivity(
                    Intent(context, NectarMirrorConsentActivity::class.java)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                )
            }.onFailure {
                Log.w(TAG, "无法打开录屏授权页", it)
                pending = null
            }
        }
    }
}
