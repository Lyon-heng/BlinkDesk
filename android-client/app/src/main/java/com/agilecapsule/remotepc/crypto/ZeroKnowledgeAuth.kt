package com.agilecapsule.remotepc.crypto

import org.bouncycastle.crypto.generators.Argon2BytesGenerator
import org.bouncycastle.crypto.params.Argon2Parameters
import java.security.MessageDigest
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

object ZeroKnowledgeAuth {
    /**
     * Derives the 32-byte K_pwd using Argon2id matching pc-core/src/auth.rs byte-for-byte.
     */
    fun deriveVerifyingKey(
        password: String,
        saltHex: String,
        memoryKiB: Int = 65536,
        iterations: Int = 3,
        parallelism: Int = 1
    ): ByteArray {
        val salt = hexToBytes(saltHex)
        val params = Argon2Parameters.Builder(Argon2Parameters.ARGON2_id)
            .withVersion(Argon2Parameters.ARGON2_VERSION_13)
            .withSalt(salt)
            .withMemoryAsKB(memoryKiB)
            .withIterations(iterations)
            .withParallelism(parallelism)
            .build()

        val gen = Argon2BytesGenerator()
        gen.init(params)
        val out = ByteArray(32)
        val pwdBytes = password.toByteArray(Charsets.UTF_8)
        gen.generateBytes(pwdBytes, out)
        pwdBytes.fill(0)
        return out
    }

    fun computeClientProofHex(
        verifyingKey: ByteArray,
        nonceHex: String,
        deviceId: String,
        sessionReqId: String
    ): String {
        val payload = "$nonceHex:$deviceId:$sessionReqId".toByteArray(Charsets.UTF_8)
        return bytesToHex(hmacSha256(verifyingKey, payload))
    }

    fun verifyHostProofHex(
        verifyingKey: ByteArray,
        nonceHex: String,
        clientId: String,
        hostProofHex: String
    ): Boolean {
        val payload = "HOST:$nonceHex:$clientId".toByteArray(Charsets.UTF_8)
        val expected = hmacSha256(verifyingKey, payload)
        val provided = runCatching { hexToBytes(hostProofHex) }.getOrNull() ?: return false
        return MessageDigest.isEqual(expected, provided)
    }

    /**
     * Derives a 6-digit Short Authentication String (SAS) bound to the PC identity fingerprint
     * and signaling session ID to allow human MITM verification.
     */
    fun computeSasCode(identityFingerprint: String, sessionId: String): String {
        if (identityFingerprint.isBlank() || sessionId.isBlank()) return ""
        val digest = MessageDigest.getInstance("SHA-256")
            .digest("$identityFingerprint:$sessionId".toByteArray(Charsets.UTF_8))
        val value = ((digest[0].toInt() and 0xFF) shl 16) or
            ((digest[1].toInt() and 0xFF) shl 8) or
            (digest[2].toInt() and 0xFF)
        return "%06d".format(value % 1_000_000)
    }

    private fun hmacSha256(key: ByteArray, data: ByteArray): ByteArray {
        val mac = Mac.getInstance("HmacSHA256")
        mac.init(SecretKeySpec(key, "HmacSHA256"))
        return mac.doFinal(data)
    }

    fun hexToBytes(hex: String): ByteArray {
        val clean = hex.trim()
        require(clean.length % 2 == 0) { "Invalid hex length" }
        return ByteArray(clean.length / 2) { idx ->
            clean.substring(idx * 2, idx * 2 + 2).toInt(16).toByte()
        }
    }

    fun bytesToHex(bytes: ByteArray): String =
        bytes.joinToString("") { "%02x".format(it) }
}
