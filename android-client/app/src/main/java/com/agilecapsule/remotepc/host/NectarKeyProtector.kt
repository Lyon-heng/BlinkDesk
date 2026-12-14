// SPDX-License-Identifier: GPL-3.0-or-later
package com.agilecapsule.remotepc.host

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import app.nectarlink.core.KeyProtector
import app.nectarlink.core.NectarlinkException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * NectarLink core 的身份私钥保护器（移植自 NectarLink 的 KeystoreKeyProtector）。
 *
 * 用 Android Keystore 里不可导出的 AES-GCM 密钥加密设备身份：
 * 12 字节 IV + 密文（含 tag）。别名与 NectarLink 官方 App 分开，互不影响。
 */
internal class NectarKeyProtector : KeyProtector {

    override fun protect(plaintext: ByteArray): ByteArray = guard {
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.ENCRYPT_MODE, key())
        cipher.iv + cipher.doFinal(plaintext)
    }

    override fun unprotect(ciphertext: ByteArray): ByteArray = guard {
        require(ciphertext.size > IV_LENGTH) { "protected key is too short" }
        val cipher = Cipher.getInstance(TRANSFORMATION)
        cipher.init(Cipher.DECRYPT_MODE, key(), GCMParameterSpec(TAG_BITS, ciphertext, 0, IV_LENGTH))
        cipher.doFinal(ciphertext, IV_LENGTH, ciphertext.size - IV_LENGTH)
    }

    // 同一别名只允许生成一次：两次并发生成会让先加密的身份永远解不开。
    private fun key(): SecretKey = synchronized(NectarKeyProtector::class.java) {
        val store = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        (store.getKey(ALIAS, null) as? SecretKey)?.let { return@synchronized it }
        val generator = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE)
        generator.init(
            KeyGenParameterSpec.Builder(ALIAS, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build()
        )
        generator.generateKey()
    }

    /** Keystore 异常按 core 的错误类型抛出，避免直接崩溃。 */
    private inline fun guard(block: () -> ByteArray): ByteArray = try {
        block()
    } catch (e: Exception) {
        throw NectarlinkException.Internal("keystore: ${e.javaClass.simpleName}: ${e.message}")
    }

    private companion object {
        const val KEYSTORE = "AndroidKeyStore"
        const val ALIAS = "blinkdesk.nectar.identity.v1"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val IV_LENGTH = 12
        const val TAG_BITS = 128
    }
}
