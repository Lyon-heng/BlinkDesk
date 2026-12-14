package com.agilecapsule.remotepc.host

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.pm.PackageManager
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.projection.MediaProjection
import android.os.Build
import android.os.Process
import android.util.Log
import androidx.core.content.ContextCompat
import org.webrtc.DataChannel
import java.nio.ByteBuffer
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.math.abs

/**
 * Android 10+ 手机内部播放声音采集器（MediaProjection + AudioPlaybackCaptureConfiguration）。
 *
 * 将 48kHz Stereo PCM16 实时编码为 4:1 IMA-ADPCM（每 20ms 一包仅 970 字节，单 MTU 不分片、约 388kbps），
 * 经 WebRTC 无序零重传 DataChannel("audio") 推送给 PC 端 `pc-client/src/audio.rs` 解码播放。
 */
class HostAudioCapturer(
    private val context: Context
) {
    private val tag = "HostAudio"
    private val running = AtomicBoolean(false)
    private var worker: Thread? = null
    @Volatile
    private var audioRecord: AudioRecord? = null
    @Volatile
    private var dataChannel: DataChannel? = null

    fun attachChannel(dc: DataChannel) {
        dataChannel = dc
    }

    @SuppressLint("MissingPermission")
    fun start(projection: MediaProjection) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            Log.i(tag, "Android 10 以下不支持系统内录音频，跳过")
            return
        }
        if (ContextCompat.checkSelfPermission(context, Manifest.permission.RECORD_AUDIO)
            != PackageManager.PERMISSION_GRANTED
        ) {
            Log.i(tag, "未授予 RECORD_AUDIO 权限，暂不采集手机播放声音")
            return
        }
        if (!running.compareAndSet(false, true)) return

        val thread = Thread({
            Process.setThreadPriority(Process.THREAD_PRIORITY_AUDIO)
            var record: AudioRecord? = null
            try {
                val captureConfig = AudioPlaybackCaptureConfiguration.Builder(projection)
                    .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                    .addMatchingUsage(AudioAttributes.USAGE_GAME)
                    .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                    .build()

                val audioFormat = AudioFormat.Builder()
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                    .setSampleRate(SAMPLE_RATE)
                    .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
                    .build()

                val minBuf = AudioRecord.getMinBufferSize(
                    SAMPLE_RATE,
                    AudioFormat.CHANNEL_IN_STEREO,
                    AudioFormat.ENCODING_PCM_16BIT
                ).coerceAtLeast(FRAME_SAMPLES * 4)

                record = AudioRecord.Builder()
                    .setAudioFormat(audioFormat)
                    .setAudioPlaybackCaptureConfig(captureConfig)
                    .setBufferSizeInBytes(minBuf * 2)
                    .build()

                if (record.state != AudioRecord.STATE_INITIALIZED) {
                    Log.w(tag, "AudioRecord 初始化失败")
                    return@Thread
                }
                audioRecord = record
                record.startRecording()
                Log.i(tag, "手机播放声音内录已启动 (48kHz Stereo IMA-ADPCM)")

                val pcm = ShortArray(FRAME_SAMPLES * 2)
                val outBuf = ByteArray(10 + FRAME_SAMPLES)
                val lState = ImaState()
                val rState = ImaState()
                var silentStreak = 0

                while (running.get()) {
                    val readShorts = record.read(pcm, 0, pcm.size, AudioRecord.READ_BLOCKING)
                    if (readShorts <= 0) continue
                    val frames = readShorts / 2
                    if (frames <= 0) continue

                    // 静音检测：持续无声时不发空包，节省带宽并避免电脑端抖动缓冲漂移
                    var maxAmp = 0
                    var i = 0
                    while (i < readShorts) {
                        val a = abs(pcm[i].toInt())
                        if (a > maxAmp) maxAmp = a
                        i += 8
                    }
                    if (maxAmp < 8) {
                        silentStreak++
                        if (silentStreak > 12) continue
                    } else {
                        silentStreak = 0
                    }

                    val dc = dataChannel ?: continue
                    if (dc.state() != DataChannel.State.OPEN) continue
                    if (dc.bufferedAmount() > 32_768L) continue

                    val pktLen = encodeImaAdpcmStereo(pcm, frames, lState, rState, outBuf)
                    val bb = ByteBuffer.allocateDirect(pktLen)
                    bb.put(outBuf, 0, pktLen)
                    bb.flip()
                    runCatching { dc.send(DataChannel.Buffer(bb, true)) }
                }
            } catch (t: Throwable) {
                Log.w(tag, "音频内录线程结束: ${t.message}")
            } finally {
                runCatching { record?.stop() }
                runCatching { record?.release() }
                audioRecord = null
                running.set(false)
            }
        }, "BlinkDesk-HostAudio")
        worker = thread
        thread.start()
    }

    fun stop() {
        running.set(false)
        runCatching { audioRecord?.stop() }
        worker?.let { t ->
            runCatching { t.interrupt() }
            runCatching { t.join(300) }
        }
        worker = null
        audioRecord = null
        dataChannel = null
    }

    private class ImaState {
        var predictor: Int = 0
        var stepIndex: Int = 0
    }

    private fun encodeSample(sample: Int, st: ImaState): Int {
        var step = IMA_STEP_TABLE[st.stepIndex]
        var diff = sample - st.predictor
        var code = 0
        if (diff < 0) {
            code = 8
            diff = -diff
        }
        var delta = step shr 3
        if (diff >= step) {
            code = code or 4
            diff -= step
            delta += step
        }
        step = step shr 1
        if (diff >= step) {
            code = code or 2
            diff -= step
            delta += step
        }
        step = step shr 1
        if (diff >= step) {
            code = code or 1
            delta += step
        }
        st.predictor = if ((code and 8) != 0) {
            (st.predictor - delta).coerceIn(-32768, 32767)
        } else {
            (st.predictor + delta).coerceIn(-32768, 32767)
        }
        st.stepIndex = (st.stepIndex + IMA_INDEX_TABLE[code]).coerceIn(0, 88)
        return code
    }

    /**
     * 包头 10 字节（与 PC 端 `audio.rs` 逐字节一致）：
     * [0xA3, 0, L_pred(i16 LE), L_idx(u8), R_pred(i16 LE), R_idx(u8), frames(u16 LE)] + frames 字节。
     */
    private fun encodeImaAdpcmStereo(
        pcm: ShortArray,
        frames: Int,
        l: ImaState,
        r: ImaState,
        out: ByteArray
    ): Int {
        out[0] = AUDIO_MAGIC_IMA_ADPCM
        out[1] = 0
        out[2] = (l.predictor and 0xFF).toByte()
        out[3] = ((l.predictor shr 8) and 0xFF).toByte()
        out[4] = l.stepIndex.toByte()
        out[5] = (r.predictor and 0xFF).toByte()
        out[6] = ((r.predictor shr 8) and 0xFF).toByte()
        out[7] = r.stepIndex.toByte()
        out[8] = (frames and 0xFF).toByte()
        out[9] = ((frames shr 8) and 0xFF).toByte()

        var pos = 10
        for (f in 0 until frames) {
            val lc = encodeSample(pcm[f * 2].toInt(), l)
            val rc = encodeSample(pcm[f * 2 + 1].toInt(), r)
            out[pos++] = ((rc shl 4) or (lc and 0x0F)).toByte()
        }
        return pos
    }

    companion object {
        private const val SAMPLE_RATE = 48_000
        private const val FRAME_SAMPLES = 960 // 20ms @ 48kHz
        private const val AUDIO_MAGIC_IMA_ADPCM: Byte = 0xA3.toByte()

        private val IMA_INDEX_TABLE = intArrayOf(
            -1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8
        )

        private val IMA_STEP_TABLE = intArrayOf(
            7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55,
            60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307,
            337, 371, 408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411,
            1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358,
            5894, 6484, 7132, 7845, 8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500,
            20350, 22385, 24623, 27086, 29794, 32767
        )
    }
}
