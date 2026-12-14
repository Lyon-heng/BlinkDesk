package com.agilecapsule.remotepc.clipboard

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import java.security.MessageDigest

/**
 * Bidirectional Android clipboard synchronizer with SHA-256 hash deduplication
 * to prevent Phone <-> PC echo loops.
 */
class ClipboardSyncManager(
    context: Context,
    private val onLocalClipboardChanged: (text: String, sha256Hex: String) -> Unit
) {
    private val clipboard = context.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager

    @Volatile
    private var lastSyncedHash: String = ""

    private val listener = ClipboardManager.OnPrimaryClipChangedListener {
        val text = readPrimaryClipText() ?: return@OnPrimaryClipChangedListener
        if (text.isEmpty() || text.toByteArray(Charsets.UTF_8).size > MAX_BYTES) return@OnPrimaryClipChangedListener

        val hash = sha256Hex(text)
        if (hash == lastSyncedHash) return@OnPrimaryClipChangedListener

        lastSyncedHash = hash
        onLocalClipboardChanged(text, hash)
    }

    fun startListening() {
        clipboard.addPrimaryClipChangedListener(listener)
    }

    fun stopListening() {
        clipboard.removePrimaryClipChangedListener(listener)
    }

    fun pushCurrentClipboardNow() {
        val text = readPrimaryClipText() ?: return
        if (text.isEmpty() || text.toByteArray(Charsets.UTF_8).size > MAX_BYTES) return
        val hash = sha256Hex(text)
        if (hash != lastSyncedHash) {
            lastSyncedHash = hash
            onLocalClipboardChanged(text, hash)
        }
    }

    fun applyRemoteClipboard(text: String, remoteHash: String): Boolean {
        if (text.toByteArray(Charsets.UTF_8).size > MAX_BYTES) return false
        val computed = sha256Hex(text)
        if (computed == lastSyncedHash || (remoteHash.isNotEmpty() && remoteHash == lastSyncedHash)) {
            return false
        }
        lastSyncedHash = computed
        clipboard.setPrimaryClip(ClipData.newPlainText("RemotePC", text))
        return true
    }

    private fun readPrimaryClipText(): String? {
        val clip = clipboard.primaryClip ?: return null
        if (clip.itemCount <= 0) return null
        return clip.getItemAt(0).text?.toString()
    }

    companion object {
        private const val MAX_BYTES = 64 * 1024

        fun sha256Hex(text: String): String {
            val digest = MessageDigest.getInstance("SHA-256").digest(text.toByteArray(Charsets.UTF_8))
            return digest.joinToString("") { "%02x".format(it) }
        }
    }
}
