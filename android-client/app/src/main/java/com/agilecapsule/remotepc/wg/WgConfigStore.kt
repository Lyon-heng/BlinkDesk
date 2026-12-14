package com.agilecapsule.remotepc.wg

import android.content.Context
import com.agilecapsule.remotepc.storage.AndroidKeyStoreEncryptor

/**
 * WireGuard 客户端配置本地存储。
 *
 * - 不内置任何个人私钥或预设节点地址；
 * - 用户在设置页粘贴/扫码导入的 conf 经 AndroidKeyStore AES-256-GCM 加密后落盘；
 * - 清除导入即清空本地存储配置。
 */
class WgConfigStore(private val context: Context) {

    private val prefs by lazy {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
    }
    private val encryptor by lazy { AndroidKeyStoreEncryptor("p2p_remote_pc_wg_key") }

    /** 当前生效的 conf 文本（仅从安全存储读取用户已导入的配置，未导入返回 null）。 */
    fun loadConfigIni(): String? = loadImported()

    fun hasImported(): Boolean = prefs.getString(KEY_IMPORTED, null) != null

    fun loadImported(): String? = runCatching {
        val enc = prefs.getString(KEY_IMPORTED, null) ?: return@runCatching null
        encryptor.decrypt(enc)
    }.getOrNull()

    fun saveImported(ini: String) {
        prefs.edit().putString(KEY_IMPORTED, encryptor.encrypt(ini.trim())).commit()
    }

    fun clearImported() {
        prefs.edit().remove(KEY_IMPORTED).commit()
    }

    companion object {
        private const val PREFS = "remote_pc_wg"
        private const val KEY_IMPORTED = "wg_conf_v1"
    }
}
