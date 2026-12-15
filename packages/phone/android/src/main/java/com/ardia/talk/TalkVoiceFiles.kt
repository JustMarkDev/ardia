package com.ardia.talk

import java.io.File
import java.nio.ByteBuffer
import java.nio.channels.FileChannel
import java.nio.file.Files
import java.nio.file.LinkOption

internal fun writeFully(channel: FileChannel, bytes: ByteArray, length: Int) {
    val buffer = ByteBuffer.wrap(bytes, 0, length)
    while (buffer.hasRemaining()) channel.write(buffer)
}

internal fun isRealDirectory(dir: File): Boolean {
    val path = dir.toPath()
    return !Files.isSymbolicLink(path) && Files.isDirectory(path, LinkOption.NOFOLLOW_LINKS)
}

internal fun isContained(baseCanonical: File, target: File): Boolean {
    val targetCanonical = runCatching { target.canonicalFile }.getOrNull() ?: return false
    val basePath = baseCanonical.path
    val prefix = if (basePath.endsWith(File.separator)) basePath else basePath + File.separator
    return targetCanonical.path.startsWith(prefix)
}

internal fun deleteNoFollow(target: File) {
    val path = target.toPath()
    if (Files.isSymbolicLink(path)) {
        Files.deleteIfExists(path)
        return
    }
    if (!Files.exists(path, LinkOption.NOFOLLOW_LINKS)) return
    if (Files.isDirectory(path, LinkOption.NOFOLLOW_LINKS)) {
        Files.list(path).use { children ->
            children.forEach { child -> deleteNoFollow(child.toFile()) }
        }
    }
    Files.deleteIfExists(path)
}
