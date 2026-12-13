package com.ardia.android.sync

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyPermanentlyInvalidatedException
import android.security.keystore.KeyProperties
import java.io.File
import java.security.GeneralSecurityException
import java.security.KeyStore
import java.security.UnrecoverableKeyException
import java.util.Arrays
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

sealed interface SyncKeyRead {
    class Found(val entropy: ByteArray) : SyncKeyRead
    data object Missing : SyncKeyRead
    data object Damaged : SyncKeyRead
    data object Unavailable : SyncKeyRead
}

class SyncKeyVault(private val directory: File, private val alias: String = ALIAS) {
    fun read(deviceId: String): SyncKeyRead {
        if (!SyncPairing.isDeviceId(deviceId)) return SyncKeyRead.Missing
        val box = DurableFile.read(file(deviceId), LARGEST_BOX) ?: return SyncKeyRead.Missing
        if (box.size <= HEADER_BYTES || box[0] != FORMAT) return SyncKeyRead.Damaged
        val key: SecretKey? = try {
            existingKey()
        } catch (gone: UnrecoverableKeyException) {
            return SyncKeyRead.Damaged
        } catch (error: GeneralSecurityException) {
            return SyncKeyRead.Unavailable
        } catch (error: java.io.IOException) {
            return SyncKeyRead.Unavailable
        }
        if (key == null) return SyncKeyRead.Damaged
        return try {
            val entropy = Cipher.getInstance(TRANSFORMATION).run {
                init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, box, 1, NONCE_BYTES))
                updateAAD(aad(deviceId))
                doFinal(box, HEADER_BYTES, box.size - HEADER_BYTES)
            }
            if (entropy.size != ENTROPY_BYTES) {
                Arrays.fill(entropy, 0)
                SyncKeyRead.Damaged
            } else {
                SyncKeyRead.Found(entropy)
            }
        } catch (invalidated: KeyPermanentlyInvalidatedException) {
            SyncKeyRead.Damaged
        } catch (tampered: AEADBadTagException) {
            SyncKeyRead.Damaged
        } catch (error: GeneralSecurityException) {
            SyncKeyRead.Unavailable
        } catch (error: RuntimeException) {
            SyncKeyRead.Unavailable
        }
    }

    fun write(deviceId: String, entropy: ByteArray): Boolean {
        if (!SyncPairing.isDeviceId(deviceId) || entropy.size != ENTROPY_BYTES) return false
        val box = try {
            Cipher.getInstance(TRANSFORMATION).run {
                init(Cipher.ENCRYPT_MODE, existingKey() ?: createKey())
                updateAAD(aad(deviceId))
                val body = doFinal(entropy)
                val nonce = iv
                if (nonce.size != NONCE_BYTES) return false
                byteArrayOf(FORMAT) + nonce + body
            }
        } catch (error: GeneralSecurityException) {
            return false
        } catch (error: java.io.IOException) {
            return false
        } catch (error: RuntimeException) {
            return false
        }
        if (!DurableFile.write(file(deviceId), box)) return false
        val proof = read(deviceId)
        val proven = proof is SyncKeyRead.Found && proof.entropy.contentEquals(entropy)
        if (proof is SyncKeyRead.Found) Arrays.fill(proof.entropy, 0)
        if (!proven) delete(deviceId)
        return proven
    }

    fun adoptExpo(deviceId: String, box: ByteArray): ExpoKeyAdoption {
        if (!SyncPairing.isDeviceId(deviceId) || box.size != EXPO_NONCE_BYTES + ENTROPY_BYTES + TAG_BITS / 8) return ExpoKeyAdoption.GONE
        val entropy = when (val opened = openExpo(deviceId, box)) {
            is SyncKeyRead.Found -> opened.entropy
            SyncKeyRead.Unavailable -> return ExpoKeyAdoption.UNAVAILABLE
            SyncKeyRead.Missing, SyncKeyRead.Damaged -> return ExpoKeyAdoption.GONE
        }
        try {
            return when (val held = read(deviceId)) {
                is SyncKeyRead.Found -> {
                    val same = held.entropy.contentEquals(entropy)
                    Arrays.fill(held.entropy, 0)
                    if (same) ExpoKeyAdoption.ADOPTED else ExpoKeyAdoption.CONFLICT
                }
                SyncKeyRead.Unavailable -> ExpoKeyAdoption.UNAVAILABLE
                SyncKeyRead.Missing, SyncKeyRead.Damaged ->
                    if (write(deviceId, entropy)) ExpoKeyAdoption.ADOPTED else ExpoKeyAdoption.UNAVAILABLE
            }
        } finally {
            Arrays.fill(entropy, 0)
        }
    }

    private fun openExpo(deviceId: String, box: ByteArray): SyncKeyRead {
        val key: SecretKey = try {
            existingKey() ?: return SyncKeyRead.Missing
        } catch (gone: UnrecoverableKeyException) {
            return SyncKeyRead.Damaged
        } catch (error: GeneralSecurityException) {
            return SyncKeyRead.Unavailable
        } catch (error: java.io.IOException) {
            return SyncKeyRead.Unavailable
        }
        return try {
            val entropy = Cipher.getInstance(TRANSFORMATION).run {
                init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, box, 0, EXPO_NONCE_BYTES))
                updateAAD(deviceId.toByteArray(Charsets.UTF_8))
                doFinal(box, EXPO_NONCE_BYTES, box.size - EXPO_NONCE_BYTES)
            }
            if (entropy.size != ENTROPY_BYTES) {
                Arrays.fill(entropy, 0)
                SyncKeyRead.Damaged
            } else {
                SyncKeyRead.Found(entropy)
            }
        } catch (invalidated: KeyPermanentlyInvalidatedException) {
            SyncKeyRead.Damaged
        } catch (tampered: AEADBadTagException) {
            SyncKeyRead.Damaged
        } catch (error: GeneralSecurityException) {
            SyncKeyRead.Unavailable
        } catch (error: RuntimeException) {
            SyncKeyRead.Unavailable
        }
    }

    fun delete(deviceId: String): Boolean = !SyncPairing.isDeviceId(deviceId) || DurableFile.remove(file(deviceId))

    fun isGone(deviceId: String): Boolean = read(deviceId).let {
        if (it is SyncKeyRead.Found) Arrays.fill(it.entropy, 0)
        it == SyncKeyRead.Missing || it == SyncKeyRead.Damaged
    }

    private fun file(deviceId: String) = File(directory, "key-$deviceId.sealed")

    private fun aad(deviceId: String) = "ardia-sync-key:v1:$deviceId".toByteArray(Charsets.UTF_8)

    private fun keyStore(): KeyStore = KeyStore.getInstance(PROVIDER).apply { load(null) }

    private fun existingKey(): SecretKey? = (keyStore().getEntry(alias, null) as? KeyStore.SecretKeyEntry)?.secretKey

    private fun createKey(): SecretKey = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER).run {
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
        const val ALIAS = "Ardia Sync Key"
        const val ENTROPY_BYTES = 32
        private const val PROVIDER = "AndroidKeyStore"
        private const val TRANSFORMATION = "AES/GCM/NoPadding"
        private const val FORMAT: Byte = 1
        private const val NONCE_BYTES = 12
        private const val EXPO_NONCE_BYTES = 12
        private const val HEADER_BYTES = 1 + NONCE_BYTES
        private const val TAG_BITS = 128
        private const val LARGEST_BOX = 4 * 1024
    }
}
