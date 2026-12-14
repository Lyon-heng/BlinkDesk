package com.agilecapsule.remotepc.host

import android.util.Log
import app.nectarlink.core.mirrorConfigCodec

/**
 * NectarLink core（Rust，MPL-2.0）的接入点。
 *
 * core 以 cdylib 形式打包在 jniLibs/arm64-v8a/libnectarlink_ffi.so，
 * UniFFI 生成的 Kotlin 绑定位于 app.nectarlink.core 包，通过 JNA 调用。
 * 目前先做载入自检；投屏会话（MirrorStream）接入后由这里统一创建。
 */
internal object NectarCore {
    private const val TAG = "NectarCore"
    private var checked = false

    /** 载入动态库并做一次纯函数调用，返回可读的自检结果（只在首次调用时执行）。 */
    fun selfCheck(): String {
        if (checked) return "已载入"
        checked = true
        return runCatching {
            val config = mirrorConfigCodec("h264", 1080u, 2400u, 0u)
            "载入成功，mirror config ${config.size} 字节".also { report(it) }
        }.getOrElse {
            "载入失败: ${it.message}".also { msg -> report(msg) }
        }
    }

    /** release 构建会裁掉 Log，这里同时写 System.err，logcat 里仍能看到。 */
    private fun report(message: String) {
        Log.i(TAG, message)
        System.err.println("$TAG: $message")
    }
}
