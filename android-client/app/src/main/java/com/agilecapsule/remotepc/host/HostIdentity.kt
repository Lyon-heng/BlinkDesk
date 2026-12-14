package com.agilecapsule.remotepc.host

import android.content.Context
import android.os.Build
import android.util.Base64
import com.agilecapsule.remotepc.crypto.ZeroKnowledgeAuth
import org.bouncycastle.crypto.generators.Ed25519KeyPairGenerator
import org.bouncycastle.crypto.params.Ed25519KeyGenerationParameters
import org.bouncycastle.crypto.params.Ed25519PrivateKeyParameters
import org.bouncycastle.crypto.params.Ed25519PublicKeyParameters
import java.security.MessageDigest
import java.security.SecureRandom
import javax.crypto.Mac
import javax.crypto.spec.SecretKeySpec

/**
 * 安卓被控端的长期身份材料。
 *
 * 字段来源（与 pc-core/src/auth.rs 逐字节对齐）：
 * - 设备标识 `device_id = "dev_" + hex(sha256(ed25519_pub)[0..16])`
 * - 身份指纹 `identity_fingerprint = hex(sha256(ed25519_pub))`
 * - `pwd_salt` 为 16 字节随机盐，配合用户看到的 8 位连接密码走 Argon2id(m=65536KiB,t=3,p=1)
 * - `pair_code` 为 6 位小写免歧义字符，服务端用于短码检索
 *
 * 这些材料持久化在应用私有 SharedPreferences 中：短码、密码、盐必须跨重启保持不变，
 * 电脑端才能在下次连接时继续用同一套凭证完成零知识校验。
 */
class HostIdentity private constructor(
    /** Ed25519 的 32 字节私钥种子；同时作为「局域网免密口令」的 HMAC 密钥。 */
    val seed: ByteArray,
    /** Ed25519 公钥（32 字节，原始编码）。 */
    val publicKey: ByteArray,
    /** 6 位短码（小写字母/数字，去掉 0/o/1/i/l 等易混字符）。 */
    val pairCode: String,
    /** 8 位连接密码，PC 端输入它完成 Argon2id 校验。 */
    val password: String,
    /** 16 字节 Argon2id 盐。 */
    val pwdSalt: ByteArray
) {
    /** dev_<hex(sha256(pub)[0..16])>，与 PC 被控端规则一致。 */
    val deviceId: String = "dev_" + hex(sha256(publicKey).copyOf(16))

    /** 完整身份指纹（64 位 hex），供 verifyHostProof / SAS 展示。 */
    val identityFingerprint: String = hex(sha256(publicKey))

    /** 注册时上报的 Ed25519 公钥（标准 Base64，含 padding）。 */
    val publicKeyB64: String = Base64.encodeToString(publicKey, Base64.NO_WRAP)

    /** 32 位 hex（16 字节盐），注册报文里的 pwd_salt_hex。 */
    val pwdSaltHex: String = hex(pwdSalt)

    /** 上报给电脑端的设备名。 */
    val deviceName: String = buildString {
        val maker = Build.MANUFACTURER.trim()
        val model = Build.MODEL.trim()
        if (model.isNotEmpty() && (maker.isEmpty() || model.startsWith(maker, ignoreCase = true))) {
            append(model)
        } else {
            if (maker.isNotEmpty()) append(maker.replaceFirstChar { it.uppercaseChar() })
            if (model.isNotEmpty()) {
                if (isNotEmpty()) append(' ')
                append(model)
            }
        }
    }.ifBlank { "Android" }

    /** os 字段：android-<release>。 */
    val os: String = "android-${Build.VERSION.RELEASE}"

    /**
     * 局域网免密口令：
     * hex(HMAC-SHA256(key = Ed25519 私钥种子, msg = "p2p-remote-lan-passwordless-v1"))。
     * 与 pc-core 的 lan_passwordless_secret 完全一致。
     */
    fun lanPasswordlessSecret(): String =
        hex(hmacSha256(seed, "p2p-remote-lan-passwordless-v1".toByteArray(Charsets.UTF_8)))

    /**
     * 校验客户端送来的 ZK 证明，返回命中的 32 字节校验密钥；失败返回 null。
     *
     * client_proof = HMAC-SHA256(key, "<nonce_hex>:<device_id>:<session_req_id>")
     * 先按「连接密码」派生密钥尝试，再按「局域网免密口令」派生密钥尝试。
     */
    fun verifyClientProof(
        nonceHex: String,
        sessionReqId: String,
        clientProofHex: String
    ): ByteArray? {
        val provided = runCatching { ZeroKnowledgeAuth.hexToBytes(clientProofHex) }.getOrNull()
            ?: return null
        if (provided.size != 32) return null
        val reqId = sessionReqId.ifBlank { "" }
        val msg = "$nonceHex:$deviceId:$reqId".toByteArray(Charsets.UTF_8)

        val pwdKey = runCatching {
            ZeroKnowledgeAuth.deriveVerifyingKey(password, pwdSaltHex)
        }.getOrNull() ?: return null
        if (MessageDigest.isEqual(hmacSha256(pwdKey, msg), provided)) return pwdKey

        val lanKey = runCatching {
            ZeroKnowledgeAuth.deriveVerifyingKey(lanPasswordlessSecret(), pwdSaltHex)
        }.getOrNull() ?: return null
        if (MessageDigest.isEqual(hmacSha256(lanKey, msg), provided)) return lanKey
        return null
    }

    /** 鉴权通过后回给服务端的 host_proof_hex = HMAC-SHA256(key, "HOST:<nonce>:<client_id>")。 */
    fun computeHostProofHex(matchedKey: ByteArray, nonceHex: String, clientId: String): String =
        hex(hmacSha256(matchedKey, "HOST:$nonceHex:$clientId".toByteArray(Charsets.UTF_8)))

    companion object {
        private const val PREFS = "remotepc_host_identity"
        private const val KEY_SEED = "ed25519_seed_b64"
        private const val KEY_PAIR_CODE = "pair_code"
        private const val KEY_PASSWORD = "password"
        private const val KEY_SALT = "pwd_salt_hex"

        /** 短码字母表：与 Rust PAIR_CODE_ALPHABET 完全一致。 */
        private const val PAIR_CODE_ALPHABET = "23456789abcdefghjkmnpqrstuvwxyz"

        /** 密码字母表：与 Rust SAFE_ALPHABET 一致（去掉 0/O/1/I 易混字符）。 */
        private const val PASSWORD_ALPHABET = "23456789ABCDEFGHJKLMNPQRSTUVWXYZ"

        @Volatile
        private var cached: HostIdentity? = null

        /** 进程内单例；首次调用时生成/读取持久化身份。 */
        fun load(context: Context): HostIdentity {
            cached?.let { return it }
            synchronized(this) {
                cached?.let { return it }
                val prefs = context.applicationContext
                    .getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                val seed = prefs.getString(KEY_SEED, null)
                    ?.let { runCatching { Base64.decode(it, Base64.NO_WRAP) }.getOrNull() }
                    ?.takeIf { it.size == 32 }
                val (finalSeed, publicKey) = if (seed != null) {
                    seed to ed25519PublicFromSeed(seed)
                } else {
                    generateEd25519()
                }
                var pairCode = prefs.getString(KEY_PAIR_CODE, "").orEmpty()
                var password = prefs.getString(KEY_PASSWORD, "").orEmpty()
                var saltHex = prefs.getString(KEY_SALT, "").orEmpty()
                val editor = prefs.edit()
                if (seed == null) {
                    editor.putString(KEY_SEED, Base64.encodeToString(finalSeed, Base64.NO_WRAP))
                }
                if (pairCode.length != 6) {
                    pairCode = randomCode(PAIR_CODE_ALPHABET, 6)
                    editor.putString(KEY_PAIR_CODE, pairCode)
                }
                if (password.isBlank()) {
                    password = randomCode(PASSWORD_ALPHABET, 8)
                    editor.putString(KEY_PASSWORD, password)
                }
                if (saltHex.length != 32) {
                    val salt = ByteArray(16).also { SecureRandom().nextBytes(it) }
                    saltHex = hex(salt)
                    editor.putString(KEY_SALT, saltHex)
                }
                editor.apply()

                val identity = HostIdentity(
                    seed = finalSeed,
                    publicKey = publicKey,
                    pairCode = pairCode,
                    password = password,
                    pwdSalt = ZeroKnowledgeAuth.hexToBytes(saltHex)
                )
                cached = identity
                return identity
            }
        }

        private fun generateEd25519(): Pair<ByteArray, ByteArray> {
            val generator = Ed25519KeyPairGenerator()
            generator.init(Ed25519KeyGenerationParameters(SecureRandom()))
            val keyPair = generator.generateKeyPair()
            val priv = keyPair.private as Ed25519PrivateKeyParameters
            val pub = keyPair.public as Ed25519PublicKeyParameters
            return priv.encoded to pub.encoded
        }

        private fun ed25519PublicFromSeed(seed: ByteArray): ByteArray =
            Ed25519PrivateKeyParameters(seed, 0).generatePublicKey().encoded

        private fun randomCode(alphabet: String, length: Int): String {
            val random = SecureRandom()
            val sb = StringBuilder(length)
            repeat(length) { sb.append(alphabet[random.nextInt(alphabet.length)]) }
            return sb.toString()
        }

        internal fun hex(bytes: ByteArray): String =
            bytes.joinToString("") { "%02x".format(it) }

        internal fun hmacSha256(key: ByteArray, data: ByteArray): ByteArray {
            val mac = Mac.getInstance("HmacSHA256")
            mac.init(SecretKeySpec(key, "HmacSHA256"))
            return mac.doFinal(data)
        }

        internal fun sha256(bytes: ByteArray): ByteArray =
            MessageDigest.getInstance("SHA-256").digest(bytes)
    }
}

/** 注册报文需要的设备画像（分辨率 / 密度 / 局域网 IP 列表）。 */
data class HostDeviceProfile(
    val resolution: String,
    val scaleFactor: Float,
    val lanIps: List<String>
)
