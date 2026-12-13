package com.ardia.android.sync

import com.ardia.mobile.FolderEntry
import com.ardia.mobile.SyncFolderException
import com.ardia.sync.DriveAccessRequired
import com.ardia.sync.GoogleDriveClient
import com.ardia.sync.core.Base32
import com.ardia.sync.core.SyncKeys
import com.ardia.sync.core.SyncReadTimedOut
import com.ardia.sync.core.SyncStorageUnavailable
import java.io.IOException

internal class DriveSyncFolder(
    private val drive: GoogleDriveClient,
    private val keys: SyncKeys?,
    private val stillAllowed: () -> Boolean,
) : SyncTransport {
    private data class Markers(val present: Set<String>, val deleted: Set<String>)

    private var markers: Markers? = null
    private val scopes = HashMap<List<String>, Map<String, List<GoogleDriveClient.Entry>>>()

    @Volatile
    private var cancelled = false

    @Volatile
    private var lostAccess = false

    override val accessLost: Boolean get() = lostAccess

    override fun hasAccess(): Boolean = stillAllowed()

    @Synchronized
    override fun resume() {
        cancelled = false
        drive.resume()
        markers = null
        scopes.clear()
    }

    override fun cancelAll() {
        cancelled = true
        drive.cancel()
    }

    @Synchronized
    override fun list(path: String): List<FolderEntry> = guarded(path) { parts ->
        when (parts.size) {
            0 -> root()
            1 -> {
                if (parts[0] !in markers().present) throw SyncFolderException.Missing()
                val prefix = "${key(parts)}."
                drive.list(prefix, prefix = true)
                    .filter { it.size == 0L && it.name.endsWith(SCOPE_SUFFIX) }
                    .map { it.name.removePrefix(prefix).removeSuffix(SCOPE_SUFFIX) }
                    .filter(Base32::isTag)
                    .distinct()
                    .sorted()
                    .map { FolderEntry(it, true, 0uL, null, true) }
            }
            2 -> {
                val entries = scope(parts, refresh = true)
                if (entries.isEmpty()) throw SyncFolderException.Missing()
                entries.filterKeys { it != SCOPE_MARKER }
                    .toSortedMap()
                    .map { (name, copies) ->
                        val newest = copies.maxBy(GoogleDriveClient.Entry::modifiedAt)
                        FolderEntry(name, false, newest.size.toULong(), newest.modifiedAt, true)
                    }
            }
            else -> throw SyncFolderException.Missing()
        }
    }

    @Synchronized
    override fun read(path: String, maxBytes: ULong): ByteArray = guarded(path) { parts ->
        if (!isFile(parts)) throw SyncFolderException.Missing()
        val copies = (scopes[parts.take(2)]?.get(parts[2]) ?: drive.list(fileKey(parts), prefix = false)).sortedBy(GoogleDriveClient.Entry::id)
        if (copies.isEmpty()) throw SyncFolderException.Missing()
        val readable = copies.filter { it.size in 1L..GoogleDriveClient.MAX_MEDIA_BYTES.toLong() && it.size.toULong() <= maxBytes }
        if (readable.isEmpty()) throw SyncFolderException.TooLarge()
        var fallback: ByteArray? = null
        for (copy in readable) {
            if (cancelled) throw SyncFolderException.TimedOut()
            val sealed = drive.download(copy) ?: continue
            if (keys == null || readable.size == 1 || opens(sealed, parts)) return@guarded sealed
            if (fallback == null) fallback = sealed
        }
        fallback ?: throw SyncFolderException.Missing()
    }

    @Synchronized
    override fun write(path: String, bytes: ByteArray): Unit = guarded(path) { parts ->
        if (!isFile(parts)) throw SyncFolderException.Unexpected()
        if (parts[0] !in markers().present) throw SyncFolderException.Missing()
        if (bytes.size > GoogleDriveClient.MAX_MEDIA_BYTES) throw SyncFolderException.TooLarge()
        try {
            drive.create(fileKey(parts), bytes)
        } finally {
            scopes.remove(parts.take(2))
        }
    }

    @Synchronized
    override fun createDirectory(path: String): Unit = guarded(path) { parts ->
        when (parts.size) {
            1 -> {
                val chain = parts[0]
                val known = markers()
                if (chain in known.deleted) throw SyncFolderException.Unavailable()
                if (chain in known.present) throw SyncFolderException.Exists()
                try {
                    drive.create(rootMarker(chain, "chain"), byteArrayOf())
                } finally {
                    markers = null
                }
            }
            2 -> {
                if (parts[0] !in markers().present) throw SyncFolderException.Missing()
                if (!scope(parts)[SCOPE_MARKER].isNullOrEmpty()) throw SyncFolderException.Exists()
                try {
                    drive.create("${key(parts)}$SCOPE_SUFFIX", byteArrayOf())
                } finally {
                    scopes.remove(parts)
                }
            }
            else -> throw SyncFolderException.Exists()
        }
    }

    @Synchronized
    override fun remove(path: String): Unit = guarded(path) { parts ->
        if (!isFile(parts)) throw SyncFolderException.Missing()
        val copies = drive.list(fileKey(parts), prefix = false)
        if (copies.isEmpty()) throw SyncFolderException.Missing()
        try {
            copies.forEach(drive::delete)
        } finally {
            scopes.remove(parts.take(2))
        }
    }

    override fun startDownload(path: String) {}

    private fun root(): List<FolderEntry> {
        val known = markers()
        val chain = keys?.chainTag
        if (chain != null && chain !in known.present && chain !in known.deleted) throw SyncFolderException.TimedOut()
        return known.present.sorted().map { FolderEntry(it, true, 0uL, null, true) }
    }

    private fun opens(sealed: ByteArray, parts: List<String>): Boolean {
        val opener = keys ?: return true
        return try {
            opener.open(sealed, parts[1], parts[2].removeSuffix(FILE_SUFFIX))
            true
        } catch (error: SyncKeys.Failure) {
            false
        }
    }

    private fun markers(): Markers = markers ?: run {
        val found = drive.list(GoogleDriveClient.ROOT, prefix = true).filter { it.size == 0L }
        val deleted = found.filter { it.name.endsWith(".deleted") }.mapTo(HashSet()) { chainOf(it.name) }
        val present = found.asSequence().filter { it.name.endsWith(".chain") }.map { chainOf(it.name) }.filterNot { it in deleted }.toSet()
        Markers(present, deleted).also { markers = it }
    }

    private fun scope(parts: List<String>, refresh: Boolean = false): Map<String, List<GoogleDriveClient.Entry>> {
        if (!refresh) scopes[parts]?.let { return it }
        val prefix = "${key(parts)}."
        return drive.list(prefix, prefix = true)
            .filter { it.name.endsWith(FILE_SUFFIX) || (it.name == prefix + SCOPE_MARKER && it.size == 0L) }
            .groupBy { it.name.removePrefix(prefix) }
            .also { scopes[parts] = it }
    }

    private fun chainOf(name: String): String = name.removePrefix(GoogleDriveClient.ROOT).substringBefore('.')

    private fun rootMarker(chain: String, kind: String): String = "${GoogleDriveClient.ROOT}$chain.$kind"

    private fun key(parts: List<String>): String = GoogleDriveClient.PREFIX + parts.joinToString(".")

    private fun fileKey(parts: List<String>): String = "${key(parts.take(2))}.${parts[2]}"

    private fun <T> guarded(path: String, block: (List<String>) -> T): T {
        val parts = parts(path) ?: throw SyncFolderException.Missing()
        if (cancelled) throw SyncFolderException.TimedOut()
        drive.resume()
        try {
            return block(parts)
        } catch (error: SyncFolderException) {
            throw error
        } catch (error: DriveAccessRequired) {
            lostAccess = true
            throw SyncFolderException.Unavailable()
        } catch (error: SyncReadTimedOut) {
            throw SyncFolderException.TimedOut()
        } catch (error: SyncStorageUnavailable) {
            if (cancelled) throw SyncFolderException.TimedOut()
            throw SyncFolderException.Unavailable()
        } catch (error: IOException) {
            throw SyncFolderException.Unavailable()
        } catch (error: IllegalArgumentException) {
            throw SyncFolderException.Unexpected()
        } catch (error: IllegalStateException) {
            throw SyncFolderException.Unexpected()
        } catch (error: RuntimeException) {
            throw SyncFolderException.Unavailable()
        }
    }

    companion object {
        private const val SCOPE_MARKER = "scope"
        private const val SCOPE_SUFFIX = ".scope"
        private const val FILE_SUFFIX = ".nns"

        fun parts(path: String): List<String>? {
            if (path.isEmpty()) return emptyList()
            if (path.length > 1024) return null
            val parts = path.split('/')
            if (parts.size > 3) return null
            if (!parts.take(2).all(Base32::isTag)) return null
            return parts
        }

        fun isFile(parts: List<String>): Boolean =
            parts.size == 3 && parts[2].endsWith(FILE_SUFFIX) && Base32.isTag(parts[2].removeSuffix(FILE_SUFFIX))
    }
}
