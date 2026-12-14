package com.agilecapsule.remotepc.storage

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import com.agilecapsule.remotepc.contract.AppSettings
import com.agilecapsule.remotepc.contract.SavedDeviceRecord
import kotlinx.serialization.encodeToString
import kotlinx.serialization.json.Json
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

interface TextEncryptor {
    fun encrypt(plainText: String): String
    fun decrypt(cipherTextB64: String): String
}

/**
 * Hardware-backed AES-256-GCM encryptor using AndroidKeyStore.
 */
class AndroidKeyStoreEncryptor(
    private val keyAlias: String = "p2p_remote_pc_vault_key"
) : TextEncryptor {

    private fun getOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(keyAlias, null) as? SecretKey)?.let { return it }

        val keyGen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        val spec = KeyGenParameterSpec.Builder(
            keyAlias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT
        )
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setKeySize(256)
            .build()
        keyGen.init(spec)
        return keyGen.generateKey()
    }

    override fun encrypt(plainText: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey())
        val iv = cipher.iv
        val encrypted = cipher.doFinal(plainText.toByteArray(Charsets.UTF_8))
        val combined = ByteArray(1 + iv.size + encrypted.size)
        combined[0] = iv.size.toByte()
        System.arraycopy(iv, 0, combined, 1, iv.size)
        System.arraycopy(encrypted, 0, combined, 1 + iv.size, encrypted.size)
        return Base64.encodeToString(combined, Base64.NO_WRAP)
    }

    override fun decrypt(cipherTextB64: String): String {
        val combined = Base64.decode(cipherTextB64, Base64.NO_WRAP)
        val ivLen = combined[0].toInt() and 0xFF
        val iv = combined.copyOfRange(1, 1 + ivLen)
        val encrypted = combined.copyOfRange(1 + ivLen, combined.size)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), GCMParameterSpec(128, iv))
        return String(cipher.doFinal(encrypted), Charsets.UTF_8)
    }
}

/**
 * Encrypted local vault for saved historical devices (including optional cached passwords)
 * and user preferences (bitrate, fps, IPv6 preference, custom TURN server).
 */
class SecureDeviceVault(
    private val context: Context,
    private val encryptor: TextEncryptor = AndroidKeyStoreEncryptor()
) {
    private val prefs by lazy {
        context.getSharedPreferences("remote_pc_secure_vault", Context.MODE_PRIVATE)
    }
    private val json = Json { ignoreUnknownKeys = true; encodeDefaults = true }

    fun loadSavedDevices(): List<SavedDeviceRecord> {
        val primary = decodeDevicesBlob(prefs.getString(KEY_DEVICES, null))
        if (primary != null) {
            return primary
        }
        return decodeDevicesBlob(prefs.getString(KEY_DEVICES_BACKUP, null)) ?: emptyList()
    }

    fun upsertSavedDevice(record: SavedDeviceRecord) {
        val normalized = record.normalized()
        val existingRaw = prefs.getString(KEY_DEVICES, null)
        val loaded = decodeDevicesBlob(existingRaw) ?: decodeDevicesBlob(prefs.getString(KEY_DEVICES_BACKUP, null))
        // Preserve previous raw blob into backup before modifying if decode ever failed
        if (loaded == null && !existingRaw.isNullOrBlank()) {
            prefs.edit().putString(KEY_DEVICES_CORRUPT_BACKUP, existingRaw).commit()
        }
        val current = (loaded ?: emptyList()).filterNot { it.deviceId == normalized.deviceId }.toMutableList()
        current.add(0, normalized)
        val bounded = current.take(20)
        val enc = encryptor.encrypt(json.encodeToString(bounded))
        prefs.edit()
            .putString(KEY_DEVICES, enc)
            .putString(KEY_DEVICES_BACKUP, enc)
            .commit()
    }

    fun removeSavedDevice(deviceId: String) {
        val updated = loadSavedDevices().filterNot { it.deviceId == deviceId }
        val enc = encryptor.encrypt(json.encodeToString(updated))
        prefs.edit()
            .putString(KEY_DEVICES, enc)
            .putString(KEY_DEVICES_BACKUP, enc)
            .commit()
    }

    fun loadSettings(): AppSettings {
        val enc = prefs.getString(KEY_SETTINGS, null) ?: return AppSettings()
        return runCatching {
            val plain = encryptor.decrypt(enc)
            json.decodeFromString<AppSettings>(plain)
        }.getOrDefault(AppSettings())
    }

    fun saveSettings(settings: AppSettings) {
        val enc = encryptor.encrypt(json.encodeToString(settings))
        prefs.edit().putString(KEY_SETTINGS, enc).commit()
    }

    private fun decodeDevicesBlob(enc: String?): List<SavedDeviceRecord>? {
        if (enc.isNullOrBlank()) return null
        return runCatching {
            val plain = encryptor.decrypt(enc)
            json.decodeFromString<List<SavedDeviceRecord>>(plain)
                .map { it.normalized() }
                .sortedByDescending { it.lastConnectedMs }
        }.getOrNull()
    }

    companion object {
        private const val KEY_DEVICES = "enc_devices_v1"
        private const val KEY_DEVICES_BACKUP = "enc_devices_backup_v1"
        private const val KEY_DEVICES_CORRUPT_BACKUP = "enc_devices_corrupt_backup_v1"
        private const val KEY_SETTINGS = "enc_settings_v1"
    }
}
