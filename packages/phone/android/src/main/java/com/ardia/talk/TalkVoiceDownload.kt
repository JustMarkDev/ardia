package com.ardia.talk

import java.io.Closeable
import java.io.File
import java.io.FilterInputStream
import java.io.IOException
import java.io.InputStream
import java.net.URI
import java.nio.channels.FileChannel
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.StandardOpenOption
import java.security.MessageDigest
import java.util.UUID
import java.util.concurrent.CancellationException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import java.util.zip.ZipEntry
import java.util.zip.ZipFile

class TalkVoiceDownload(
    private val store: File,
    private val scratch: File,
    private val transport: Transport,
    private val pin: TalkVoicePack.Pin = TalkVoicePack.PINNED,
    private val files: List<TalkVoiceFolder.Pinned> = TalkVoiceFolder.FILES,
    private val freeBytes: (File) -> Long = { it.usableSpace },
) {
    fun interface Transport {
        fun get(url: String): Response
    }

    class Response(val status: Int, val location: String?, val length: Long?, val body: InputStream) : Closeable {
        override fun close() = body.close()
    }

    sealed class Problem(message: String, cause: Throwable? = null) : Exception(message, cause) {
        class Offline(cause: IOException) : Problem("the network failed: ${cause.message ?: cause.javaClass.simpleName}", cause)
        class Status(val code: Int) : Problem("the server answered $code")
        class Redirects(reason: String) : Problem(reason)
        class WrongSize(val got: Long) : Problem("the download is $got bytes or more, not the pinned size")
        class WrongHash : Problem("the download isn't the pinned file")
        class Archive(reason: String, cause: Throwable? = null) : Problem("the voice archive is unusable: $reason", cause)
        class NoRoom(val needed: Long, val free: Long) : Problem("not enough free space: $needed bytes needed, $free free")
    }

    fun fetch(isCancelled: () -> Boolean = { false }, progress: (Double) -> Unit = {}): TalkVoiceFolder.Lease {
        checkCancelled(isCancelled)
        validatePinAndFiles()
        validateStoreLocation()
        val lock = lockFor(store)
        while (!lock.tryLock(LOCK_WAIT_MILLIS, TimeUnit.MILLISECONDS)) {
            checkCancelled(isCancelled)
        }
        try {
            checkCancelled(isCancelled)
            TalkVoiceFolder.use(store, files)?.let { existing ->
                try {
                    progress(1.0)
                } catch (failure: Throwable) {
                    runCatching { existing.close() }
                    throw failure
                }
                return existing
            }
            ensureScratchDirectory()
            reclaimArchives(scratch)
            val needed = checkedNeededBytes()
            val available = availableFreeBytes()
            if (available < needed) throw Problem.NoRoom(needed, available)
            val workDir = File(scratch, ARCHIVE_PREFIX + UUID.randomUUID())
            val workKey = workKeyOf(workDir)
            activeWork.add(workKey)
            try {
                Files.createDirectory(workDir.toPath())
                val scratchCanonical = scratch.canonicalFile
                val workCanonical = workDir.canonicalFile
                if (!isRealDirectory(workDir) || !isContained(scratchCanonical, workCanonical)) {
                    throw Problem.Archive("the download folder isn't usable")
                }
                val archive = File(workDir, ARCHIVE_NAME)
                download(archive, workCanonical, isCancelled, progress)
                return unpack(archive, workCanonical, isCancelled)
            } finally {
                runCatching { deleteNoFollow(workDir) }
                activeWork.remove(workKey)
            }
        } finally {
            lock.unlock()
        }
    }

    private fun validatePinAndFiles() {
        val initial = validateUri(pin.url, allowHttp = true)
        if (initial.scheme?.lowercase() != "https" && initial.scheme?.lowercase() != "http") {
            throw Problem.Redirects("the download address isn't usable")
        }
        if (pin.bytes <= 0 || pin.bytes > MAX_PACK_BYTES) throw Problem.WrongSize(pin.bytes)
        if (pin.sha256.length != 64 || !pin.sha256.all { it in '0'..'9' || it in 'a'..'f' }) {
            throw Problem.WrongHash()
        }
        runCatching { TalkVoiceFolder.validateFiles(files) }.onFailure {
            throw Problem.Archive(it.message ?: "the voice pins aren't valid", it)
        }
        checkedNeededBytes()
    }

    private fun checkedNeededBytes(): Long {
        var unpacked = 0L
        for (item in files) {
            if (item.bytes < 0 || item.bytes > MAX_PACK_BYTES || unpacked > MAX_PACK_BYTES - item.bytes) {
                throw Problem.Archive("the voice size pin isn't usable")
            }
            unpacked += item.bytes
        }
        return pin.bytes + unpacked + SPACE_MARGIN
    }

    private fun validateStoreLocation() {
        val storePath = store.toPath()
        if (Files.isSymbolicLink(storePath)) throw Problem.Archive("the voice store is a link")
        if (Files.exists(storePath, LinkOption.NOFOLLOW_LINKS) && !Files.isDirectory(storePath, LinkOption.NOFOLLOW_LINKS)) {
            throw Problem.Archive("the voice store isn't a folder")
        }
    }

    private fun ensureScratchDirectory() {
        val scratchPath = scratch.toPath()
        if (Files.isSymbolicLink(scratchPath)) throw Problem.Archive("the download folder is a link")
        if (Files.isDirectory(scratchPath, LinkOption.NOFOLLOW_LINKS)) return
        if (Files.exists(scratchPath, LinkOption.NOFOLLOW_LINKS)) throw Problem.Archive("the download folder can't be made")
        if (!scratch.mkdirs() && !isRealDirectory(scratch)) throw Problem.Archive("the download folder can't be made")
        if (!isRealDirectory(scratch)) throw Problem.Archive("the download folder is a link")
    }

    private fun availableFreeBytes(): Long {
        val scratchFree = freeBytes(scratch)
        return if (isRealDirectory(store)) minOf(scratchFree, freeBytes(store)) else scratchFree
    }

    private fun download(archive: File, workCanonical: File, isCancelled: () -> Boolean, progress: (Double) -> Unit) {
        val start = validateUri(pin.url, allowHttp = true)
        var url = start.toASCIIString()
        val plainAllowed = start.scheme?.lowercase() == "http"
        for (hop in 0..MAX_REDIRECTS) {
            checkCancelled(isCancelled)
            val response = try {
                transport.get(url)
            } catch (failure: IOException) {
                throw Problem.Offline(failure)
            }
            response.use {
                when (it.status) {
                    300, 301, 302, 303, 307, 308 -> url = redirected(url, it.location, plainAllowed)
                    200 -> return receive(it, archive, workCanonical, isCancelled, progress)
                    else -> throw Problem.Status(it.status)
                }
            }
        }
        throw Problem.Redirects("more than $MAX_REDIRECTS redirects")
    }

    private fun validateUri(raw: String, allowHttp: Boolean): URI {
        if (raw.isEmpty() || raw.length > MAX_URL || raw.any { it.code < 0x20 || it.code == 0x7f }) {
            throw Problem.Redirects("a redirect without a usable address")
        }
        val uri = runCatching { URI(raw) }.getOrNull() ?: throw Problem.Redirects("a redirect to an address that can't be read")
        val scheme = uri.scheme?.lowercase()
        if (scheme != "https" && !(allowHttp && scheme == "http")) throw Problem.Redirects("a redirect away from https")
        if (uri.rawUserInfo != null || uri.host.isNullOrEmpty() || (uri.port != -1 && uri.port !in 1..65535)) {
            throw Problem.Redirects("a redirect to an address with no host or with a login")
        }
        val ascii = uri.toASCIIString()
        if (ascii.length > MAX_URL) throw Problem.Redirects("a redirect to an address longer than $MAX_URL characters")
        return uri
    }

    private fun redirected(from: String, location: String?, plainAllowed: Boolean): String {
        if (location.isNullOrEmpty() || location.length > MAX_URL || location.any { it.code < 0x20 || it.code == 0x7f }) {
            throw Problem.Redirects("a redirect without a usable address")
        }
        val next = runCatching { URI(from).resolve(location) }.getOrNull() ?: throw Problem.Redirects("a redirect to an address that can't be read")
        return validateUri(next.toASCIIString(), plainAllowed).toASCIIString()
    }

    private fun receive(response: Response, archive: File, workCanonical: File, isCancelled: () -> Boolean, progress: (Double) -> Unit) {
        response.length?.let { if (it < -1L || (it >= 0L && it != pin.bytes)) throw Problem.WrongSize(it) }
        val archivePath = archive.toPath()
        if (Files.isSymbolicLink(archivePath) || !isContained(workCanonical, archive)) {
            throw Problem.Archive("the archive path isn't usable")
        }
        val digest = MessageDigest.getInstance("SHA-256")
        var total = 0L
        var reported = -1.0
        progress(0.0)
        FileChannel.open(
            archivePath,
            setOf(StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS),
        ).use { channel ->
            val buffer = ByteArray(BUFFER)
            while (true) {
                checkCancelled(isCancelled)
                val maxRead = minOf(buffer.size.toLong(), pin.bytes + 1 - total).toInt().coerceAtLeast(1)
                val read = try {
                    response.body.read(buffer, 0, maxRead)
                } catch (failure: IOException) {
                    throw Problem.Offline(failure)
                }
                if (read < 0) break
                total += read
                if (total > pin.bytes) throw Problem.WrongSize(total)
                digest.update(buffer, 0, read)
                writeFully(channel, buffer, read)
                val fraction = total.toDouble() / pin.bytes
                if (fraction - reported >= PROGRESS_STEP || total == pin.bytes) {
                    reported = fraction
                    progress(fraction)
                }
            }
            channel.force(true)
        }
        syncDirectory(workCanonical)
        if (total != pin.bytes) throw Problem.WrongSize(total)
        if (digest.digest().joinToString("") { "%02x".format(it) } != pin.sha256) throw Problem.WrongHash()
    }

    private fun unpack(archive: File, workCanonical: File, isCancelled: () -> Boolean): TalkVoiceFolder.Lease {
        checkCancelled(isCancelled)
        val archivePath = archive.toPath()
        if (Files.isSymbolicLink(archivePath) || !Files.isRegularFile(archivePath, LinkOption.NOFOLLOW_LINKS) || !isContained(workCanonical, archive)) {
            throw Problem.Archive("the archive isn't a regular file")
        }
        val zip = try {
            ZipFile(archive)
        } catch (failure: IOException) {
            throw Problem.Archive("it can't be opened", failure)
        }
        zip.use {
            val entries = entriesOf(it)
            return try {
                TalkVoiceFolder.install(store, files, freeBytes) { pinned ->
                    Cancellable(it.getInputStream(entries.getValue(pinned.path)), isCancelled)
                }
            } catch (failure: CancellationException) {
                throw failure
            } catch (failure: IllegalStateException) {
                throw Problem.Archive(failure.message ?: "an entry isn't the pinned file", failure)
            } catch (failure: IOException) {
                throw Problem.Archive(failure.message ?: "an entry can't be read", failure)
            }
        }
    }

    private fun entriesOf(zip: ZipFile): Map<String, ZipEntry> {
        val listed = try {
            zip.entries().toList()
        } catch (failure: RuntimeException) {
            throw Problem.Archive("its list of entries can't be read", failure)
        }
        if (listed.size != files.size) throw Problem.Archive("${listed.size} entries, not ${files.size}")
        val byName = listed.associateBy { it.name }
        if (byName.size != listed.size) throw Problem.Archive("an entry is listed twice")
        for (pinned in files) {
            val entry = byName[pinned.path] ?: throw Problem.Archive("an entry that isn't pinned, in place of ${pinned.path}")
            if (entry.isDirectory || entry.size != pinned.bytes) throw Problem.Archive("${pinned.path} isn't ${pinned.bytes} bytes")
            if (entry.method != ZipEntry.STORED && entry.method != ZipEntry.DEFLATED) throw Problem.Archive("${pinned.path} is packed in a way the phone doesn't read")
        }
        return byName
    }

    private class Cancellable(input: InputStream, private val isCancelled: () -> Boolean) : FilterInputStream(input) {
        override fun read(): Int {
            checkCancelled(isCancelled)
            return super.read()
        }

        override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
            checkCancelled(isCancelled)
            return super.read(buffer, offset, length)
        }
    }

    companion object {
        const val MAX_REDIRECTS = 5
        private const val MAX_URL = 4096
        private const val MAX_PACK_BYTES = 1L shl 30
        private const val BUFFER = 1 shl 16
        private const val PROGRESS_STEP = 0.005
        private const val SPACE_MARGIN = 32L shl 20
        private const val LOCK_WAIT_MILLIS = 50L
        private const val ARCHIVE_PREFIX = "voice-pack-"
        private const val ARCHIVE_NAME = "pack.zip"

        private val storeLocks = ConcurrentHashMap<String, ReentrantLock>()
        private val activeWork = ConcurrentHashMap.newKeySet<String>()

        private fun lockFor(store: File): ReentrantLock {
            val key = runCatching { store.canonicalFile.path }.getOrElse { store.absoluteFile.normalize().path }
            return storeLocks.computeIfAbsent(key) { ReentrantLock() }
        }

        private fun workKeyOf(dir: File): String =
            runCatching { dir.canonicalFile.path }.getOrElse { dir.absoluteFile.normalize().path }

        fun reclaimArchives(scratch: File) {
            if (!isRealDirectory(scratch)) return
            for (entry in scratch.listFiles().orEmpty()) {
                if (!entry.name.startsWith(ARCHIVE_PREFIX)) continue
                if (workKeyOf(entry) in activeWork) continue
                runCatching { deleteNoFollow(entry) }
            }
        }

        internal fun checkCancelled(isCancelled: () -> Boolean) {
            if (isCancelled()) throw CancellationException("the download was cancelled")
        }

        private fun syncDirectory(dir: File) {
            if (isRealDirectory(dir)) {
                FileChannel.open(dir.toPath(), StandardOpenOption.READ).use { it.force(true) }
            }
        }
    }
}
