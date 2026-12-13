package com.ardia.android.chatgpt

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import java.io.File
import java.io.IOException
import java.security.GeneralSecurityException
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

class ChatGPTSecrets(private val directory: File, private val alias: String = ALIAS) {
    fun load(name: String): ByteArray? {
        if (!isName(name)) return null
        val box = runCatching { AtomicFile(file(name)).readFully() }.getOrNull() ?: return null
        if (box.size <= HEADER_BYTES || box.size > LARGEST_BOX || box[0] != FORMAT) return null
        val key = runCatching { existingKey() }.getOrNull() ?: return null
        return try {
            Cipher.getInstance(TRANSFORMATION).run {
                init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, box, 1, NONCE_BYTES))
                updateAAD(name.toByteArray())
                doFinal(box, HEADER_BYTES, box.size - HEADER_BYTES)
            }
        } catch (error: GeneralSecurityException) {
            null
        } catch (error: RuntimeException) {
            null
        }
    }

    fun save(data: ByteArray, name: String): Boolean {
        if (!isName(name) || data.size > LARGEST_BOX - HEADER_BYTES - TAG_BITS / 8) return false
        val box = try {
            Cipher.getInstance(TRANSFORMATION).run {
                init(Cipher.ENCRYPT_MODE, existingKey() ?: createKey())
                updateAAD(name.toByteArray())
                val body = doFinal(data)
                val nonce = iv
                if (nonce.size != NONCE_BYTES) return false
                byteArrayOf(FORMAT) + nonce + body
            }
        } catch (error: GeneralSecurityException) {
            return false
        } catch (error: IOException) {
            return false
        } catch (error: RuntimeException) {
            return false
        }
        if (!directory.isDirectory && !directory.mkdirs()) return false
        val target = AtomicFile(file(name))
        val stream = runCatching { target.startWrite() }.getOrNull() ?: return false
        return try {
            stream.write(box)
            target.finishWrite(stream)
            true
        } catch (error: IOException) {
            target.failWrite(stream)
            false
        }
    }

    fun delete(name: String) {
        if (isName(name)) AtomicFile(file(name)).delete()
    }

    private fun file(name: String) = File(directory, "$name.box")

    private fun existingKey(): SecretKey? {
        val store = KeyStore.getInstance(KEYSTORE).apply { load(null) }
        return store.getKey(alias, null) as? SecretKey
    }

    private fun createKey(): SecretKey = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE).run {
        init(
            KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                .setKeySize(256)
                .setRandomizedEncryptionRequired(true)
                .build(),
        )
        generateKey()
    }

    companion object {
        const val ALIAS = "Ardia Rust ChatGPT Key"
        private const val KEYSTORE = "AndroidKeyStore"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val FORMAT: Byte = 1
        private const val NONCE_BYTES = 12
        private const val TAG_BITS = 128
        private const val HEADER_BYTES = 1 + NONCE_BYTES
        private const val LARGEST_BOX = 512 * 1024

        fun isName(name: String): Boolean = name.length in 1..64 && name.all { it in 'a'..'z' || it in 'A'..'Z' || it in '0'..'9' || it == '-' }
    }
}
