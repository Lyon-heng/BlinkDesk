// SPDX-License-Identifier: GPL-3.0-or-later
package com.agilecapsule.remotepc.host

import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import android.os.PowerManager
import android.util.Log
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import androidx.core.content.ContextCompat
import androidx.core.content.IntentCompat
import app.nectarlink.core.MirrorEndReason
import app.nectarlink.core.MirrorStream
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

/**
 * NectarLink 被控投屏的前台服务。
 *
 * 电脑通过 core 请求投屏 → 手机在 [NectarMirrorConsentActivity] 里拿到
 * MediaProjection 授权 → 本服务进入 mediaProjection 前台态后建立
 * `mirrorOpen` 流，并由 [NectarScreenEncoder] 持续推 H.264。
 */
class NectarMirrorService : Service() {

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val main = Handler(Looper.getMainLooper())

    private var projection: MediaProjection? = null
    private var encoder: NectarScreenEncoder? = null
    private var stream: MirrorStream? = null
    private var pcId: String? = null
    private var wakeLock: PowerManager.WakeLock? = null

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onCreate() {
        super.onCreate()
        createChannel()
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopSharing(MirrorEndReason.STOPPED_HERE)
            return START_NOT_STICKY
        }
        val pc = intent?.getStringExtra(EXTRA_PC)
        val consent = intent?.let { IntentCompat.getParcelableExtra(it, EXTRA_CONSENT, Intent::class.java) }
        val resultCode = intent?.getIntExtra(EXTRA_RESULT, 0) ?: 0
        if (pc == null || consent == null || current != null) {
            stopSelf()
            return START_NOT_STICKY
        }

        // Android 14：先进入 mediaProjection 前台态，随后才能 getMediaProjection。
        startAsForeground()
        val manager = getSystemService(MediaProjectionManager::class.java)
        val granted = runCatching { manager.getMediaProjection(resultCode, consent) }.getOrNull()
        if (granted == null) {
            Log.w(TAG, "没拿到 MediaProjection")
            stopSelf()
            return START_NOT_STICKY
        }
        projection = granted
        pcId = pc
        current = this

        granted.registerCallback(object : MediaProjection.Callback() {
            override fun onStop() {
                main.post { stopSharing(MirrorEndReason.CAPTURE_ENDED) }
            }
        }, main)

        val maxSize = intent.getIntExtra(EXTRA_MAX_SIZE, 1024)
        val fps = intent.getIntExtra(EXTRA_FPS, 60)
        val bitrate = intent.getIntExtra(EXTRA_BITRATE, 10_000_000)
        if (intent.getBooleanExtra(EXTRA_STAY_AWAKE, false)) applyStayAwake(true)

        scope.launch {
            val opened = runCatching { NectarRuntime.node?.mirrorOpen(pc) }
                .onFailure { Log.w(TAG, "mirrorOpen 异常", it) }
                .getOrNull()
            if (opened == null) {
                val why = if (NectarRuntime.node == null) "node 为空" else "mirrorOpen 返回空"
                Log.w(TAG, "无法建立投屏流: $why")
                main.post { stopSharing() }
                return@launch
            }
            stream = opened
            main.post {
                if (!isRunningSession()) {
                    runCatching { opened.end() }
                    return@post
                }
                encoder = NectarScreenEncoder(
                    context = this@NectarMirrorService,
                    projection = granted,
                    stream = opened,
                    maxSize = maxSize,
                    fps = fps,
                    bitrate = bitrate,
                    onEnded = { main.post { stopSharing() } },
                ).also { it.start() }
            }
        }
        return START_NOT_STICKY
    }

    override fun onDestroy() {
        stopSharing(MirrorEndReason.STOPPED)
        runCatching { scope.cancel() }
        releaseWakeLock()
        projection = null
        stream = null
        if (current === this) current = null
        ServiceCompat.stopForeground(this, ServiceCompat.STOP_FOREGROUND_REMOVE)
        super.onDestroy()
    }

    private fun isRunningSession(): Boolean = current === this && projection != null

    private fun stopSharing(reason: MirrorEndReason = MirrorEndReason.STOPPED_HERE) {
        val running = encoder
        encoder = null
        if (running != null) {
            running.stop(reason)
        } else {
            val s = stream
            stream = null
            if (s != null) scope.launch { runCatching { s.end() } }
            stopSelf()
        }
    }

    private fun startAsForeground() {
        val notification = buildNotification()
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun buildNotification() = NotificationCompat.Builder(this, CHANNEL_ID)
        .setSmallIcon(android.R.drawable.ic_menu_camera)
        .setContentTitle("手机屏幕正在共享")
        .setContentText("电脑正在查看/控制本机屏幕")
        .setOngoing(true)
        .setPriority(NotificationCompat.PRIORITY_LOW)
        .setContentIntent(
            PendingIntent.getActivity(
                this,
                0,
                Intent(this, com.agilecapsule.remotepc.MainActivity::class.java),
                PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
            )
        )
        .addAction(0, "停止共享", stopPendingIntent())
        .build()

    private fun stopPendingIntent(): PendingIntent = PendingIntent.getService(
        this,
        1,
        Intent(this, NectarMirrorService::class.java).setAction(ACTION_STOP),
        PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
    )

    private fun createChannel() {
        val manager = getSystemService(NotificationManager::class.java) ?: return
        val channel = NotificationChannel(CHANNEL_ID, "投屏共享", NotificationManager.IMPORTANCE_LOW)
        channel.description = "电脑查看手机屏幕时的常驻通知"
        manager.createNotificationChannel(channel)
    }

    private fun applyStayAwake(on: Boolean) {
        if (on) {
            if (wakeLock?.isHeld == true) return
            val power = getSystemService(PowerManager::class.java) ?: return
            wakeLock = power.newWakeLock(PowerManager.SCREEN_BRIGHT_WAKE_LOCK, "BlinkDesk:nectar-mirror").apply {
                setReferenceCounted(false)
                runCatching { acquire(4 * 60 * 60 * 1000L) }
            }
        } else {
            releaseWakeLock()
        }
    }

    private fun releaseWakeLock() {
        runCatching { wakeLock?.takeIf { it.isHeld }?.release() }
        wakeLock = null
    }

    companion object {
        private const val TAG = "NectarMirror"
        private const val CHANNEL_ID = "nectar_mirror"
        private const val NOTIFICATION_ID = 4211

        private const val ACTION_STOP = "com.agilecapsule.remotepc.action.NECTAR_MIRROR_STOP"
        private const val EXTRA_PC = "pc"
        private const val EXTRA_CONSENT = "consent"
        private const val EXTRA_RESULT = "result"
        private const val EXTRA_MAX_SIZE = "max_size"
        private const val EXTRA_FPS = "fps"
        private const val EXTRA_BITRATE = "bitrate"
        private const val EXTRA_STAY_AWAKE = "stay_awake"

        @Volatile
        private var current: NectarMirrorService? = null

        val isRunning: Boolean get() = current != null

        /** 由录屏授权结果启动本次投屏。 */
        fun start(
            context: Context,
            pcId: String,
            resultCode: Int,
            data: Intent,
            maxSize: Int,
            fps: Int,
            bitrate: Int,
            stayAwake: Boolean,
        ) {
            val intent = Intent(context, NectarMirrorService::class.java)
                .putExtra(EXTRA_PC, pcId)
                .putExtra(EXTRA_CONSENT, data)
                .putExtra(EXTRA_RESULT, resultCode)
                .putExtra(EXTRA_MAX_SIZE, maxSize)
                .putExtra(EXTRA_FPS, fps)
                .putExtra(EXTRA_BITRATE, bitrate)
                .putExtra(EXTRA_STAY_AWAKE, stayAwake)
            runCatching { ContextCompat.startForegroundService(context, intent) }
                .onFailure { Log.w(TAG, "无法启动投屏服务", it) }
        }

        fun stop(context: Context) {
            current?.stopSharing(MirrorEndReason.STOPPED_BY_VIEWER)
        }

        fun requestKeyframe() {
            current?.encoder?.requestKeyframe()
        }

        fun setStayAwake(context: Context, on: Boolean) {
            current?.applyStayAwake(on)
        }
    }
}
