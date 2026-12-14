package com.agilecapsule.remotepc.webrtc

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.os.Build
import android.util.Log
import java.util.concurrent.atomic.AtomicBoolean

/**
 * 手机控手机音频接收播放器：
 * 接收被控手机经 WebRTC DataChannel("audio") 发来的 48kHz Stereo IMA-ADPCM (`0xA3`) 或 PCM16 (`0xA2`) 包，
 * 解码后经低延迟 [AudioTrack]（USAGE_MEDIA）播放到本机扬声器/耳机。
 */
class RemotePhoneAudioPlayer {
    private val tag = "RemotePhoneAudio"
    private val muted = AtomicBoolean(false)
    private val lock = Any()
    private var track: AudioTrack? = null
    private var pcmBuf = ShortArray(4096)

    fun setMuted(isMuted: Boolean) {
        muted.set(isMuted)
    }

    fun isMuted(): Boolean = muted.get()

    fun feedPacket(data: ByteArray) {
        if (data.size < 5) return
        if (muted.get()) return
        val magic = data[0].toInt() and 0xFF
        val sampleCount = when (magic) {
            AUDIO_MAGIC_IMA_ADPCM -> decodeImaAdpcmStereo(data)
            AUDIO_MAGIC_PCM16 -> decodePcm16Stereo(data)
            else -> 0
        }
        if (sampleCount <= 0) return
        synchronized(lock) {
            val audioTrack = ensureTrackLocked() ?: return
            runCatching {
                audioTrack.write(pcmBuf, 0, sampleCount, AudioTrack.WRITE_NON_BLOCKING)
            }
        }
    }

    fun release() {
        synchronized(lock) {
            val t = track
            track = null
            if (t != null) {
                runCatching { t.pause() }
                runCatching { t.flush() }
                runCatching { t.stop() }
                runCatching { t.release() }
            }
        }
    }

    private fun ensureTrackLocked(): AudioTrack? {
        track?.let { if (it.state == AudioTrack.STATE_INITIALIZED) return it }
        return runCatching {
            val minBuf = AudioTrack.getMinBufferSize(
                SAMPLE_RATE,
                AudioFormat.CHANNEL_OUT_STEREO,
                AudioFormat.ENCODING_PCM_16BIT
            ).coerceAtLeast(3840)
            val attrs = AudioAttributes.Builder()
                .setUsage(AudioAttributes.USAGE_MEDIA)
                .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
                .build()
            val fmt = AudioFormat.Builder()
                .setSampleRate(SAMPLE_RATE)
                .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                .setEncoding(AudioFormat.ENCODING_PCM_16BIT)
                .build()
            val builder = AudioTrack.Builder()
                .setAudioAttributes(attrs)
                .setAudioFormat(fmt)
                .setTransferMode(AudioTrack.MODE_STREAM)
                .setBufferSizeInBytes(minBuf * 2)
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                builder.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            }
            builder.build().also { t ->
                t.play()
                track = t
                Log.i(tag, "手机控手机低延迟 AudioTrack 已启动 (48kHz Stereo, buf=${minBuf * 2})")
            }
        }.onFailure {
            Log.w(tag, "初始化 AudioTrack 失败: ${it.message}")
        }.getOrNull()
    }

    private fun ensurePcmCapacity(needed: Int) {
        if (pcmBuf.size < needed) {
            pcmBuf = ShortArray(needed)
        }
    }

    private fun decodePcm16Stereo(data: ByteArray): Int {
        val samples = (data.size - 1) / 2
        if (samples <= 0) return 0
        ensurePcmCapacity(samples)
        var pos = 1
        for (i in 0 until samples) {
            val lo = data[pos].toInt() and 0xFF
            val hi = data[pos + 1].toInt()
            pcmBuf[i] = ((hi shl 8) or lo).toShort()
            pos += 2
        }
        return samples
    }

    private fun decodeImaAdpcmStereo(data: ByteArray): Int {
        if (data.size < 10) return 0
        var lPred = ((data[3].toInt() shl 8) or (data[2].toInt() and 0xFF)).toShort().toInt()
        var lIdx = (data[4].toInt() and 0xFF).coerceIn(0, 88)
        var rPred = ((data[6].toInt() shl 8) or (data[5].toInt() and 0xFF)).toShort().toInt()
        var rIdx = (data[7].toInt() and 0xFF).coerceIn(0, 88)
        val frames = ((data[9].toInt() and 0xFF) shl 8) or (data[8].toInt() and 0xFF)
        val avail = (data.size - 10).coerceAtMost(frames)
        if (avail <= 0) return 0
        ensurePcmCapacity(avail * 2)
        var outPos = 0
        for (i in 0 until avail) {
            val packed = data[10 + i].toInt() and 0xFF
            val ln = packed and 0x0F
            val rn = (packed ushr 4) and 0x0F

            val lStep = IMA_STEP_TABLE[lIdx]
            var lDiff = lStep ushr 3
            if ((ln and 1) != 0) lDiff += lStep ushr 2
            if ((ln and 2) != 0) lDiff += lStep ushr 1
            if ((ln and 4) != 0) lDiff += lStep
            lPred = (if ((ln and 8) != 0) lPred - lDiff else lPred + lDiff).coerceIn(-32768, 32767)
            lIdx = (lIdx + IMA_INDEX_TABLE[ln]).coerceIn(0, 88)

            val rStep = IMA_STEP_TABLE[rIdx]
            var rDiff = rStep ushr 3
            if ((rn and 1) != 0) rDiff += rStep ushr 2
            if ((rn and 2) != 0) rDiff += rStep ushr 1
            if ((rn and 4) != 0) rDiff += rStep
            rPred = (if ((rn and 8) != 0) rPred - rDiff else rPred + rDiff).coerceIn(-32768, 32767)
            rIdx = (rIdx + IMA_INDEX_TABLE[rn]).coerceIn(0, 88)

            pcmBuf[outPos++] = lPred.toShort()
            pcmBuf[outPos++] = rPred.toShort()
        }
        return outPos
    }

    companion object {
        private const val SAMPLE_RATE = 48_000
        private const val AUDIO_MAGIC_PCM16 = 0xA2
        private const val AUDIO_MAGIC_IMA_ADPCM = 0xA3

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
