package com.asterxsk.hush

import android.content.Context
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import org.json.JSONObject
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class HushSecureStore(context: Context) {
    private val prefs = context.getSharedPreferences("hush_secrets", Context.MODE_PRIVATE)
    private val keyAlias = "hush_api_keys_v1"

    private fun getOrCreateKey(): SecretKey {
        val ks = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
        (ks.getKey(keyAlias, null) as? SecretKey)?.let { return it }
        val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore")
        gen.init(
            KeyGenParameterSpec.Builder(
                keyAlias,
                KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
            )
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .build(),
        )
        return gen.generateKey()
    }

    private fun encrypt(plain: String): String {
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey())
        val iv = cipher.iv
        val ciphertext = cipher.doFinal(plain.toByteArray(Charsets.UTF_8))
        val combined = ByteArray(1 + iv.size + ciphertext.size)
        combined[0] = iv.size.toByte()
        System.arraycopy(iv, 0, combined, 1, iv.size)
        System.arraycopy(ciphertext, 0, combined, 1 + iv.size, ciphertext.size)
        return Base64.encodeToString(combined, Base64.NO_WRAP)
    }

    private fun decrypt(encoded: String): String? = runCatching {
        val combined = Base64.decode(encoded, Base64.NO_WRAP)
        val ivLen = combined[0].toInt() and 0xFF
        val iv = combined.copyOfRange(1, 1 + ivLen)
        val ciphertext = combined.copyOfRange(1 + ivLen, combined.size)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, getOrCreateKey(), GCMParameterSpec(128, iv))
        String(cipher.doFinal(ciphertext), Charsets.UTF_8)
    }.getOrNull()

    fun setKey(provider: String, value: String) {
        val trimmed = value.trim()
        if (trimmed.isEmpty()) {
            deleteKey(provider)
            return
        }
        val stored = runCatching { "ks:" + encrypt(trimmed) }.getOrElse { trimmed }
        prefs.edit().putString("key_$provider", stored).apply()
    }

    fun getKey(provider: String): String? {
        val raw = prefs.getString("key_$provider", null) ?: return null
        val decoded = if (raw.startsWith("ks:")) {
            decrypt(raw.removePrefix("ks:"))
        } else {
            raw
        }
        return decoded?.trim()?.takeIf { it.isNotEmpty() }
    }

    fun deleteKey(provider: String) {
        prefs.edit().remove("key_$provider").apply()
    }

    fun hasKey(provider: String): Boolean = getKey(provider) != null

    fun maskedKey(provider: String): String? {
        val secret = getKey(provider) ?: return null
        return maskApiKey(secret)
    }

    fun allKeysJson(): String {
        val obj = JSONObject()
        for (p in PROVIDERS) {
            getKey(p)?.let { obj.put(p, it) }
        }
        return obj.toString()
    }

    companion object {
        val PROVIDERS = listOf("groq", "cerebras", "gemini", "grok")

        fun maskApiKey(secret: String): String {
            val s = secret.trim()
            if (s.length <= 8) return "••••••••"
            return "${s.take(4)}••••${s.takeLast(4)}"
        }
    }
}
