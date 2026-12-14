package com.agilecapsule.remotepc.crypto

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ZeroKnowledgeAuthTest {
    @Test
    fun argon2idAndHmacProofRoundTrip() {
        val saltHex = "00112233445566778899aabbccddeeff"
        val key = ZeroKnowledgeAuth.deriveVerifyingKey("A7K9M2P4", saltHex, 65536, 3, 1)
        assertEquals(32, key.size)

        val nonce = "aabbccddeeff00112233445566778899"
        val proof = ZeroKnowledgeAuth.computeClientProofHex(key, nonce, "dev_123", "req_01")
        assertEquals(64, proof.length)

        // Verify host proof check using same key
        val mac = javax.crypto.Mac.getInstance("HmacSHA256")
        mac.init(javax.crypto.spec.SecretKeySpec(key, "HmacSHA256"))
        val hostProofHex = ZeroKnowledgeAuth.bytesToHex(
            mac.doFinal("HOST:$nonce:android_1".toByteArray(Charsets.UTF_8))
        )

        assertTrue(ZeroKnowledgeAuth.verifyHostProofHex(key, nonce, "android_1", hostProofHex))
        assertFalse(ZeroKnowledgeAuth.verifyHostProofHex(key, nonce, "android_2", hostProofHex))
    }
}
