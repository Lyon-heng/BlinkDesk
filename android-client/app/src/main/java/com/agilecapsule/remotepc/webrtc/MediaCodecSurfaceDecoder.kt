package com.agilecapsule.remotepc.webrtc

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.util.Log
import android.view.Surface
import java.nio.ByteBuffer

/**
 * MediaCodec 直出 Surface 解码器。
 *
 * 原来的路径是 libwebrtc VideoSink -> I420 -> 软件转 RGBA -> 上屏；这里改成
 * configure 时直接绑定 Surface，releaseOutputBuffer(index, true) 由 SurfaceFlinger
 * 合成，省掉中间那一趟 CPU 拷贝。解码仍是同一个 c2.qti.avc 硬解。
 *
 * 输入是 Annex-B（与 pc-agent 编码器输出格式一致），首个关键帧里带 SPS/PPS，
 * 解析出来做 csd-0，同时也原样喂给解码器（流内重复 SPS/PPS 是合法的）。
 */
class MediaCodecSurfaceDecoder(
    private var surface: Surface,
    private val fallbackW: Int,
    private val fallbackH: Int,
    private val onLog: (String) -> Unit = {},
    private val onSize: (Int, Int) -> Unit = { _, _ -> },
    /** 一帧真正交给 Surface 显示时回调，参数是喂进去的 pts（服务端发包时刻）。 */
    private val onRendered: (ptsUs: Long) -> Unit = {}
) {
    companion object {
        private const val TAG = "UdpVideoDec"
    }

    private var codec: MediaCodec? = null
    @Volatile private var pendingSurface: Surface? = null
    private var started = false
    private var width = fallbackW
    private var height = fallbackH
    private val info = MediaCodec.BufferInfo()

    val isStarted: Boolean get() = started

    /**
     * 只取输出、不喂输入。
     *
     * 解码线程在等下一帧（30fps 源就是 33ms）时，如果只有收到帧才 drain，
     * 已经解好的帧要在输出队列里干等一个帧间隔才上屏——这是端到端延迟的大头。
     */
    fun pump() {
        val c = codec ?: return
        if (!started) return
        pendingSurface?.let { ns ->
            pendingSurface = null
            runCatching { c.setOutputSurface(ns) }
                .onSuccess { onLog("输出 Surface 已切换") }
                .onFailure { onLog("切换输出 Surface 失败: ${it.message}") }
        }
        runCatching { drain(c) }
    }

    /**
     * 公网打洞要在 probe 里等好几秒，这期间 SurfaceView 可能被重组掉再建一个新的。
     * 解码器如果继续往已经销毁的 Surface 上输出，屏幕就是全黑。
     * 这里只记下目标，真正的切换放到解码线程的 pump() 里做，避免和 drain 并发。
     */
    fun requestOutputSurface(s: Surface) {
        surface = s          // 还没 start 的话，configure 直接用新 Surface
        pendingSurface = s   // 已经 start 的话，交给解码线程去 setOutputSurface
    }

    /** 喂一帧 Annex-B 数据。返回 false 表示这一帧没进去（输入缓冲被占满），应请求 IDR。 */
    fun queue(data: ByteArray, isKeyframe: Boolean, ptsUs: Long): Boolean {
        if (!started) {
            if (!isKeyframe) return false
            val csd = extractCsd(data)
            if (csd == null) {
                Log.w(TAG, "keyframe without SPS/PPS, skip")
                return false
            }
            if (!start(csd)) return false
        }
        val c = codec ?: return false
        drain(c)

        val inIdx = try {
            c.dequeueInputBuffer(3_000)
        } catch (e: Exception) {
            Log.w(TAG, "dequeueInputBuffer failed", e)
            -1
        }
        if (inIdx < 0) return false
        val buf: ByteBuffer? = try {
            c.getInputBuffer(inIdx)
        } catch (e: Exception) {
            null
        }
        if (buf == null) {
            c.queueInputBuffer(inIdx, 0, 0, ptsUs, 0)
            return false
        }
        buf.clear()
        if (buf.remaining() < data.size) {
            c.queueInputBuffer(inIdx, 0, 0, ptsUs, 0)
            return false
        }
        buf.put(data)
        c.queueInputBuffer(inIdx, 0, data.size, ptsUs, 0)
        drain(c)
        return true
    }

    private fun drain(c: MediaCodec) {
        while (true) {
            val outIdx = try {
                c.dequeueOutputBuffer(info, 0)
            } catch (e: Exception) {
                Log.w(TAG, "dequeueOutputBuffer failed", e)
                return
            }
            when {
                outIdx >= 0 -> {
                    // true = 立刻交给 Surface 渲染（不拷贝回 ByteBuffer）
                    c.releaseOutputBuffer(outIdx, true)
                    runCatching { onRendered(info.presentationTimeUs) }
                }
                outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                    val fmt = c.outputFormat
                    val w = fmt.getInteger(MediaFormat.KEY_WIDTH, width)
                    val h = fmt.getInteger(MediaFormat.KEY_HEIGHT, height)
                    if (w != width || h != height) {
                        width = w
                        height = h
                        onLog("解码输出 ${w}x$h")
                        onSize(w, h)
                    }
                }
                else -> return
            }
        }
    }

    private fun start(csd: ByteArray): Boolean {
        return try {
            val fmt = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, width, height)
            fmt.setByteBuffer("csd-0", ByteBuffer.wrap(csd))
            fmt.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 1024 * 1024)
            // 注意：不要碰 vendor.qti-ext-dec-low-latency / picture-order 这类私有键，
            // 实测在 c2.qti.avc.decoder 上会把输出堵到 1 秒级（fps 掉到 2）。
            val c = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
            c.configure(fmt, surface, null, 0)
            c.start()
            codec = c
            started = true
            pendingSurface = null
            onLog("MediaCodec 已启动 ${width}x$height（直出 Surface）")
            true
        } catch (e: Exception) {
            Log.w(TAG, "start failed", e)
            onLog("MediaCodec 启动失败: ${e.message}")
            false
        }
    }

    fun release() {
        started = false
        val c = codec ?: return
        codec = null
        runCatching { c.stop() }
        runCatching { c.release() }
    }

    /** 从 Annex-B 关键帧里取 SPS(7)+PPS(8)，拼成 csd-0（带 4 字节起始码）。 */
    private fun extractCsd(data: ByteArray): ByteArray? {
        val nals = splitAnnexB(data)
        val sps = nals.firstOrNull { it.isNotEmpty() && (it[0].toInt() and 0x1F) == 7 } ?: return null
        val pps = nals.firstOrNull { it.isNotEmpty() && (it[0].toInt() and 0x1F) == 8 } ?: return null
        val out = ByteArray(8 + sps.size + pps.size)
        out[3] = 1
        System.arraycopy(sps, 0, out, 4, sps.size)
        out[4 + sps.size + 3] = 1
        System.arraycopy(pps, 0, out, sps.size + 8, pps.size)
        return out
    }

    private fun splitAnnexB(data: ByteArray): List<ByteArray> {
        val out = ArrayList<ByteArray>()
        var nalStart = -1
        var i = 0
        while (i + 2 < data.size) {
            val fourByte = i + 3 < data.size &&
                data[i].toInt() == 0 && data[i + 1].toInt() == 0 &&
                data[i + 2].toInt() == 0 && data[i + 3].toInt() == 1
            val threeByte = !fourByte &&
                data[i].toInt() == 0 && data[i + 1].toInt() == 0 && data[i + 2].toInt() == 1
            if (fourByte || threeByte) {
                val codeLen = if (fourByte) 4 else 3
                if (nalStart in 0 until i) out.add(data.copyOfRange(nalStart, i))
                nalStart = i + codeLen
                i += codeLen
                continue
            }
            i++
        }
        if (nalStart in 0 until data.size) out.add(data.copyOfRange(nalStart, data.size))
        return out
    }
}
