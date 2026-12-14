// SPDX-License-Identifier: GPL-3.0-or-later
package com.agilecapsule.remotepc.host

import android.content.Context
import android.hardware.display.DisplayManager
import android.hardware.display.VirtualDisplay
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.projection.MediaProjection
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.Display
import android.view.Surface
import android.view.WindowManager
import app.nectarlink.core.MirrorEndReason
import app.nectarlink.core.MirrorSendResult
import app.nectarlink.core.MirrorStream
import app.nectarlink.core.VideoPacketKind
import app.nectarlink.core.mirrorConfigCodec
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

/**
 * 把手机屏幕编码成 H.264 并写入 NectarLink 的 `MirrorStream`
 * （移植自 NectarLink 的 ScreenEncoder，仅保留 H.264 + 屏幕镜像）。
 *
 * MediaProjection 的 VirtualDisplay 直接画到硬件编码器的输入 Surface；
 * 每个编码输出包按 FRAME / KEYFRAME 写入 core，网络落后时 core 会要求
 * 关键帧，这里收到 NEED_KEYFRAME / DROPPED 就请求编码器产关键帧。
 */
internal class NectarScreenEncoder(
    context: Context,
    private val projection: MediaProjection,
    private val stream: MirrorStream,
    private val maxSize: Int,
    private val fps: Int,
    private val bitrate: Int,
    private val onEnded: () -> Unit,
) {
    private val context = context.applicationContext
    private val displays = context.getSystemService(DisplayManager::class.java)
    private val main = Handler(Looper.getMainLooper())

    @Volatile
    private var running = true

    @Volatile
    private var stoppedFor: MirrorEndReason? = null

    @Volatile
    private var keyframeWanted = false

    @Volatile
    private var resizeWanted = false

    /** 最近一次真正发出画面的时间：静止画面时靠它定时补关键帧，避免电脑端长期停在同一帧。 */
    @Volatile
    private var lastFrameAt = SystemClock.elapsedRealtime()

    @Volatile
    private var size: Size = screenSize()

    private data class Size(val width: Int, val height: Int, val dpi: Int)

    private data class Encoder(val codec: MediaCodec, val surface: Surface, val width: Int, val height: Int)

    private val rotation = object : DisplayManager.DisplayListener {
        override fun onDisplayChanged(displayId: Int) {
            if (displayId != Display.DEFAULT_DISPLAY) return
            val now = screenSize()
            if (now.width != size.width || now.height != size.height) resizeWanted = true
        }

        override fun onDisplayAdded(displayId: Int) {}
        override fun onDisplayRemoved(displayId: Int) {}
    }

    fun start() {
        displays.registerDisplayListener(rotation, main)
        Thread(::run, "nectar-screen-encoder").start()
    }

    fun stop(reason: MirrorEndReason = MirrorEndReason.STOPPED) {
        if (stoppedFor == null) stoppedFor = reason
        running = false
    }

    fun requestKeyframe() {
        keyframeWanted = true
    }

    private fun run() {
        var display: VirtualDisplay? = null
        var failed = false
        try {
            while (running) {
                size = screenSize()
                resizeWanted = false
                val active = createEncoder(size)
                try {
                    val current = display
                    if (current == null) {
                        display = projection.createVirtualDisplay(
                            "BlinkDesk", active.width, active.height, size.dpi,
                            DisplayManager.VIRTUAL_DISPLAY_FLAG_AUTO_MIRROR, active.surface, null, null,
                        )
                    } else {
                        current.resize(active.width, active.height, size.dpi)
                        current.surface = active.surface
                    }
                    val closed = stream.send(
                        VideoPacketKind.CONFIG,
                        0u,
                        mirrorConfigCodec("h264", active.width.toUInt(), active.height.toUInt(), 0u),
                    ) == MirrorSendResult.CLOSED || drain(active.codec)
                    if (closed) break
                } finally {
                    runCatching { display?.surface = null }
                    runCatching { active.codec.stop() }
                    runCatching { active.codec.release() }
                    active.surface.release()
                }
            }
        } catch (t: Throwable) {
            Log.w(TAG, "屏幕编码失败", t)
            failed = true
        } finally {
            running = false
            main.post { runCatching { displays.unregisterDisplayListener(rotation) } }
            runCatching { display?.release() }
            runCatching {
                stream.endBecause(if (failed) MirrorEndReason.CAPTURE_FAILED else stoppedFor ?: MirrorEndReason.STOPPED)
            }
            onEnded()
        }
    }

    /** 持续取编码输出；尺寸变化或流结束返回 true。 */
    private fun drain(codec: MediaCodec): Boolean {
        val info = MediaCodec.BufferInfo()
        var parameters = ByteArray(0)
        while (running && !resizeWanted) {
            if (keyframeWanted) {
                keyframeWanted = false
                codec.setParameters(Bundle().apply { putInt(MediaCodec.PARAMETER_KEY_REQUEST_SYNC_FRAME, 0) })
            }
            val index = codec.dequeueOutputBuffer(info, WAIT_US)
            if (index < 0) {
                // 画面长时间不动时编码器不再出帧（部分机型忽略 repeat-previous-frame），
                // 超过间隔就主动要一个关键帧，让电脑端保持新鲜。
                if (!keyframeWanted && SystemClock.elapsedRealtime() - lastFrameAt >= IDLE_KEYFRAME_MS) {
                    keyframeWanted = true
                }
                continue
            }
            val bytes = ByteArray(info.size)
            codec.getOutputBuffer(index)?.let { buffer ->
                buffer.position(info.offset)
                buffer.get(bytes)
            }
            codec.releaseOutputBuffer(index, false)
            if (info.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM != 0) return true
            if (info.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG != 0) {
                parameters = bytes
                continue
            }
            if (bytes.isEmpty()) continue
            val key = info.flags and MediaCodec.BUFFER_FLAG_KEY_FRAME != 0
            val result = stream.send(
                if (key) VideoPacketKind.KEYFRAME else VideoPacketKind.FRAME,
                info.presentationTimeUs.toULong(),
                if (key) parameters + bytes else bytes,
            )
            when (result) {
                MirrorSendResult.NEED_KEYFRAME, MirrorSendResult.DROPPED -> keyframeWanted = true
                MirrorSendResult.CLOSED -> return true
                MirrorSendResult.QUEUED -> {}
            }
            lastFrameAt = SystemClock.elapsedRealtime()
        }
        return !running
    }

    private fun createEncoder(size: Size): Encoder {
        val mime = MediaFormat.MIMETYPE_VIDEO_AVC
        val codec = MediaCodec.createEncoderByType(mime)
        val (width, height) = fitToEncoder(codec, mime, size.width, size.height)
        if (width != size.width || height != size.height) {
            Log.i(TAG, "${codec.name} 无法编码 ${size.width}x${size.height}，改用 ${width}x$height")
        }
        val format = MediaFormat.createVideoFormat(mime, width, height).apply {
            setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
            // 强制 Baseline：部分 OEM 编码器默认输出 High Profile，电脑端软解会出现撕裂。
            setInteger(MediaFormat.KEY_PROFILE, MediaCodecInfo.CodecProfileLevel.AVCProfileBaseline)
            setInteger(MediaFormat.KEY_BIT_RATE, bitrate)
            setInteger(MediaFormat.KEY_FRAME_RATE, fps)
            setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 10)
            setLong(MediaFormat.KEY_REPEAT_PREVIOUS_FRAME_AFTER, 100_000)
            setInteger(MediaFormat.KEY_PRIORITY, 0)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) setInteger(MediaFormat.KEY_MAX_B_FRAMES, 0)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) setInteger(MediaFormat.KEY_LATENCY, 1)
            setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709)
            setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED)
            setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO)
        }
        var surface: Surface? = null
        try {
            codec.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
            surface = codec.createInputSurface()
            codec.start()
            return Encoder(codec, surface, width, height)
        } catch (t: Throwable) {
            runCatching { surface?.release() }
            runCatching { codec.release() }
            throw t
        }
    }

    /** 编码器不支持的尺寸按同样比例缩到它能吃下的最大值（对齐到 16）。 */
    private fun fitToEncoder(codec: MediaCodec, mime: String, width: Int, height: Int): Pair<Int, Int> {
        val video = runCatching {
            codec.codecInfo.getCapabilitiesForType(mime).videoCapabilities
        }.getOrNull() ?: return width to height
        if (runCatching { video.isSizeSupported(width, height) }.getOrDefault(true)) return width to height
        val long = max(width, height)
        var side = (long - 1) / ALIGN * ALIGN
        while (side >= MIN_LONG) {
            val scale = side.toDouble() / long
            val w = aligned(width * scale, lcm(ALIGN, video.widthAlignment.coerceAtLeast(1)))
            val h = aligned(height * scale, lcm(ALIGN, video.heightAlignment.coerceAtLeast(1)))
            if (runCatching { video.isSizeSupported(w, h) }.getOrDefault(false)) return w to h
            side -= ALIGN
        }
        return width to height
    }

    private fun aligned(v: Double, align: Int): Int = ((v / align).roundToInt() * align).coerceAtLeast(align)

    private fun lcm(a: Int, b: Int): Int = a / gcd(a, b) * b

    private tailrec fun gcd(a: Int, b: Int): Int = if (b == 0) a else gcd(b, a % b)

    private fun screenSize(): Size {
        val (w, h, dpi) = computeScreenSize(context, maxSize)
        return Size(w, h, dpi)
    }

    companion object {
        private const val TAG = "NectarScreenEncoder"
        private const val WAIT_US = 50_000L
        private const val ALIGN = 16
        private const val MIN_LONG = 160
        /** 静止画面超过这个时间就补一个关键帧。 */
        private const val IDLE_KEYFRAME_MS = 2_000L

        /** 屏幕长边缩到 [maxSize] 以内，宽高取 16 的倍数。 */
        fun computeScreenSize(context: Context, maxSize: Int): Triple<Int, Int, Int> {
            val windows = context.getSystemService(WindowManager::class.java)
            val (w, h) = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                windows.maximumWindowMetrics.bounds.let { it.width() to it.height() }
            } else {
                val metrics = android.util.DisplayMetrics()
                @Suppress("DEPRECATION")
                windows.defaultDisplay.getRealMetrics(metrics)
                metrics.widthPixels to metrics.heightPixels
            }
            val scale = min(1.0, maxSize.toDouble() / max(w, h))
            fun fit(v: Int) = max(16, ((v * scale) / 16).toInt() * 16)
            return Triple(fit(w), fit(h), context.resources.displayMetrics.densityDpi)
        }
    }
}
