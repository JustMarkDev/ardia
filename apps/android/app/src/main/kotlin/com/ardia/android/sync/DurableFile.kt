package com.ardia.android.sync

import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.MessageDigest
import java.util.UUID

internal object DurableFile {
    fun read(file: File, limit: Int): ByteArray? {
        if (!file.isFile) return null
        return try {
            FileInputStream(file).use { input ->
                val out = ByteArrayOutputStream()
                val buffer = ByteArray(8 * 1024)
                var total = 0
                while (true) {
                    val count = input.read(buffer)
                    if (count < 0) break
                    total += count
                    if (total > limit) return null
                    out.write(buffer, 0, count)
                }
                out.toByteArray()
            }
        } catch (error: IOException) {
            null
        }
    }

    fun write(file: File, bytes: ByteArray): Boolean {
        val directory = file.parentFile ?: return false
        if (!directory.isDirectory && !directory.mkdirs() && !directory.isDirectory) return false
        val staging = File(directory, ".${file.name}.${UUID.randomUUID()}.partial")
        return try {
            FileOutputStream(staging).use { out ->
                out.write(bytes)
                out.flush()
                out.fd.sync()
            }
            Files.move(staging.toPath(), file.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
            syncDirectory(directory)
            true
        } catch (error: Exception) {
            staging.delete()
            false
        }
    }

    fun digest(file: File): ByteArray? {
        if (!file.isFile) return null
        return try {
            val digest = MessageDigest.getInstance("SHA-256")
            FileInputStream(file).use { input ->
                val buffer = ByteArray(64 * 1024)
                while (true) {
                    val count = input.read(buffer)
                    if (count < 0) break
                    digest.update(buffer, 0, count)
                }
            }
            digest.digest()
        } catch (error: IOException) {
            null
        }
    }

    fun copy(from: File, to: File): Boolean {
        val expected = digest(from) ?: return false
        val directory = to.parentFile ?: return false
        if (!directory.isDirectory && !directory.mkdirs() && !directory.isDirectory) return false
        val staging = File(directory, ".${to.name}.${UUID.randomUUID()}.partial")
        return try {
            FileInputStream(from).use { input ->
                FileOutputStream(staging).use { out ->
                    input.copyTo(out, 64 * 1024)
                    out.flush()
                    out.fd.sync()
                }
            }
            if (!digest(staging).contentEquals(expected)) {
                staging.delete()
                return false
            }
            Files.move(staging.toPath(), to.toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
            syncDirectory(directory)
            digest(to).contentEquals(expected)
        } catch (error: Exception) {
            staging.delete()
            false
        }
    }

    fun remove(file: File): Boolean {
        if (!file.exists()) return true
        val removed = file.delete()
        file.parentFile?.let(::syncDirectory)
        return removed || !file.exists()
    }

    private fun syncDirectory(directory: File) {
        runCatching {
            java.nio.channels.FileChannel.open(directory.toPath(), java.nio.file.StandardOpenOption.READ).use { it.force(true) }
        }
    }
}
