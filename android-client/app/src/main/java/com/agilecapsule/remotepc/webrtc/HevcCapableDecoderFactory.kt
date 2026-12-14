package com.agilecapsule.remotepc.webrtc

import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.os.Build
import org.webrtc.DefaultVideoDecoderFactory
import org.webrtc.EglBase
import org.webrtc.VideoCodecInfo
import org.webrtc.VideoDecoder
import org.webrtc.VideoDecoderFactory

/**
 * Wraps WebRTC DefaultVideoDecoderFactory and safely exposes codecs that the bundled
 * native WebRTC binary actually depacketizes (H264 HW first). Note: webrtc-sdk 125
 * Android AAR omits C++ VideoRtpDepacketizerH265, so advertising H265 crashes natively
 * as soon as the first HEVC RTP frame arrives.
 */
class HevcCapableDecoderFactory(
    eglContext: EglBase.Context
) : VideoDecoderFactory {

    private val delegate = DefaultVideoDecoderFactory(eglContext)

    override fun createDecoder(videoCodecInfo: VideoCodecInfo): VideoDecoder? {
        return delegate.createDecoder(videoCodecInfo)
    }

    override fun getSupportedCodecs(): Array<VideoCodecInfo> {
        val base = delegate.supportedCodecs.filterNot {
            it.name.equals("H265", ignoreCase = true) || it.name.equals("HEVC", ignoreCase = true)
        }
        val h264 = base.filter { it.name.equals("H264", ignoreCase = true) }
        val others = base.filterNot { it.name.equals("H264", ignoreCase = true) }
        return (h264 + others).toTypedArray()
    }

    companion object {
        fun detectHardwareHevc(): Boolean {
            val list = MediaCodecList(MediaCodecList.REGULAR_CODECS)
            for (info in list.codecInfos) {
                if (info.isEncoder) continue
                if (!info.supportedTypes.any { it.equals("video/hevc", ignoreCase = true) }) continue
                if (isHardwareCodec(info)) {
                    return true
                }
            }
            return false
        }

        private fun isHardwareCodec(info: MediaCodecInfo): Boolean {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                return info.isHardwareAccelerated && !info.isSoftwareOnly
            }
            val lower = info.name.lowercase()
            return !lower.startsWith("omx.google.") && !lower.startsWith("c2.android.")
        }
    }
}
