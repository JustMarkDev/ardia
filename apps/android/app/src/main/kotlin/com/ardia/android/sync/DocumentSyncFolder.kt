package com.ardia.android.sync

import android.content.ContentResolver
import android.database.ContentObserver
import android.database.Cursor
import android.net.Uri
import android.os.CancellationSignal
import android.os.OperationCanceledException
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.DocumentsContract.Document
import com.ardia.mobile.FolderEntry
import com.ardia.mobile.SyncFolderException
import java.io.FileNotFoundException
import java.io.FileOutputStream
import java.io.IOException
import java.io.InputStream
import java.util.UUID
import java.util.concurrent.Callable
import java.util.concurrent.CancellationException
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CountDownLatch
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.Future
import java.util.concurrent.TimeUnit
import java.util.concurrent.TimeoutException

class DocumentSyncFolder(
    private val resolver: ContentResolver,
    val place: SyncFolderPlace,
    private val timeoutMs: Long = DEFAULT_TIMEOUT_MS,
    private val now: () -> Long = System::currentTimeMillis,
) : SyncTransport {
    private val treeUri: Uri = Uri.parse(place.treeUri)
    private val treeRootId: String = DocumentsContract.getTreeDocumentId(treeUri)
    private val directories = HashMap<String, String>()
    private val listings = HashMap<String, Map<String, Item>>()
    private val running = ConcurrentHashMap<CancellationSignal, Future<*>>()

    @Volatile
    private var cancelled = false

    @Volatile
    private var lostAccess = false

    override val accessLost: Boolean get() = lostAccess

    override fun cancelAll() {
        cancelled = true
        for ((signal, future) in running) {
            signal.cancel()
            future.cancel(true)
        }
    }

    override fun resume() {
        cancelled = false
    }

    override fun hasAccess(): Boolean = hasPersistedAccess(resolver, place.treeUri)

    @Synchronized
    override fun list(path: String): List<FolderEntry> = guarded(path) {
        val id = directoryId(path) ?: throw FileNotFoundException(path)
        listing(path, id).values
            .asSequence()
            .take(MOST_ENTRIES)
            .map { FolderEntry(it.name, it.directory, it.size.toULong(), it.modifiedMs, !it.pending) }
            .toList()
    }

    @Synchronized
    override fun read(path: String, maxBytes: ULong): ByteArray = guarded(path) {
        if (path.isEmpty()) throw FileNotFoundException(path)
        val item = item(path)?.takeIf { !it.directory } ?: throw FileNotFoundException(path)
        if (item.pending) throw NotDownloaded()
        val limit = minOf(maxBytes, 2_147_483_646uL).toLong()
        if (item.size > limit) throw TooLarge()
        readLimited(item.id, limit)
    }

    @Synchronized
    override fun write(path: String, bytes: ByteArray): Unit = guarded(path) {
        if (path.isEmpty()) throw FileNotFoundException(path)
        val parentPath = parentOf(path)
        val wanted = nameOf(path)
        val parent = directoryId(parentPath) ?: throw FileNotFoundException(parentPath)
        val existing = children(parentPath, parent)[wanted]
        if (existing?.directory == true) throw AlreadyThere()
        val staging = create(parent, ".$wanted.${UUID.randomUUID().toString().replace("-", "").take(12)}$STAGING_SUFFIX", directory = false)
        listings.remove(parentPath)
        var placed: Item? = null
        try {
            if (staging.canRename) {
                writeDocument(staging.id, bytes)
                prove(staging.id, bytes)
                if (existing != null) deleteDocument(existing.id)
                placed = try {
                    rename(staging.id, wanted)
                } catch (failed: IOException) {
                    if (failed is Late || failed is Stopped) throw failed
                    null
                }
            }
        } finally {
            if (placed == null) runCatching { deleteDocument(staging.id) }
            listings.remove(parentPath)
        }
        val landed = placed
        if (landed == null) {
            writeInPlace(parent, parentPath, wanted, bytes)
            return@guarded
        }
        var proven = false
        try {
            if (landed.name != wanted) throw IOException("the folder renamed the file")
            prove(landed.id, bytes)
            proven = true
        } finally {
            if (!proven) {
                runCatching { deleteDocument(landed.id) }
                listings.remove(parentPath)
            }
        }
    }

    @Synchronized
    override fun createDirectory(path: String): Unit = guarded(path) {
        if (path.isEmpty()) throw AlreadyThere()
        val parentPath = parentOf(path)
        val wanted = nameOf(path)
        val parent = directoryId(parentPath) ?: throw FileNotFoundException(parentPath)
        if (children(parentPath, parent)[wanted] != null) throw AlreadyThere()
        val made = create(parent, wanted, directory = true)
        listings.remove(parentPath)
        if (made.name != wanted || !made.directory) {
            runCatching { deleteDocument(made.id) }
            if (children(parentPath, parent)[wanted] != null) throw AlreadyThere()
            throw IOException("the folder named the new folder differently")
        }
        directories[path] = made.id
    }

    @Synchronized
    override fun remove(path: String): Unit = guarded(path) {
        if (path.isEmpty()) throw Refused()
        val item = item(path) ?: throw FileNotFoundException(path)
        deleteDocument(item.id)
        forget(path)
    }

    override fun startDownload(path: String) {}

    private fun writeInPlace(parent: String, parentPath: String, wanted: String, bytes: ByteArray) {
        val target = children(parentPath, parent)[wanted] ?: create(parent, wanted, directory = false).also { listings.remove(parentPath) }
        if (target.name != wanted || target.directory) {
            runCatching { deleteDocument(target.id) }
            listings.remove(parentPath)
            throw IOException("the folder named the file differently")
        }
        writeDocument(target.id, bytes)
        prove(target.id, bytes)
        listings.remove(parentPath)
    }

    private fun prove(id: String, bytes: ByteArray) {
        for (wait in PROOF_WAITS_MS + listOf(-1L)) {
            val stored = try {
                readLimited(id, bytes.size.toLong())
            } catch (late: Late) {
                throw late
            } catch (unreadable: IOException) {
                null
            }
            if (stored != null && stored.contentEquals(bytes)) return
            if (wait < 0) break
            if (cancelled) throw Stopped()
            Thread.sleep(wait)
        }
        throw IOException("the folder couldn't read back what it was given")
    }

    private fun directoryId(path: String): String? {
        directories[path]?.let { return it }
        val id = if (path.isEmpty()) {
            if (place.subfolder == null) {
                rootIfPresent()
            } else {
                children(ROOT_KEY, treeRootId)[place.subfolder]?.takeIf { it.directory }?.id
            }
        } else {
            val parentPath = parentOf(path)
            val parent = directoryId(parentPath) ?: return null
            children(parentPath, parent)[nameOf(path)]?.takeIf { it.directory }?.id
        } ?: return null
        directories[path] = id
        return id
    }

    private fun rootIfPresent(): String? = try {
        timed { signal -> query(DocumentsContract.buildDocumentUriUsingTree(treeUri, treeRootId), signal) }
            ?.takeIf { it.directory }?.id
    } catch (missing: FileNotFoundException) {
        null
    }

    private fun item(path: String): Item? {
        val parentPath = parentOf(path)
        val parent = directoryId(parentPath) ?: return null
        return children(parentPath, parent)[nameOf(path)]
    }

    private fun children(path: String, id: String): Map<String, Item> = listings[path] ?: listing(path, id)

    private fun listing(path: String, id: String): Map<String, Item> {
        val listed = timed { signal ->
            val uri = DocumentsContract.buildChildDocumentsUriUsingTree(treeUri, id)
            val deadline = now() + timeoutMs
            var items: List<Item>? = null
            while (items == null) items = listOnce(uri, signal, deadline)
            items
        }
        val byName = LinkedHashMap<String, Item>()
        for (item in listed) {
            if (isStaging(item.name)) {
                if (item.modifiedMs != null && now() - item.modifiedMs > STALE_STAGING_MS) runCatching { deleteDocument(item.id) }
                continue
            }
            val known = byName[item.name]
            if (known == null || (known.pending && !item.pending)) byName[item.name] = item
        }
        listings[path] = byName
        return byName
    }

    private fun listOnce(uri: Uri, signal: CancellationSignal, deadline: Long): List<Item>? {
        val cursor = resolver.query(uri, PROJECTION, null, signal) ?: throw IOException("the folder gave no listing")
        cursor.use { listing ->
            listing.extras?.getString(DocumentsContract.EXTRA_ERROR)?.let { throw IOException(it) }
            if (listing.extras?.getBoolean(DocumentsContract.EXTRA_LOADING) == true) {
                if (now() >= deadline) throw OperationCanceledException()
                awaitChange(listing, deadline)
                return null
            }
            val items = ArrayList<Item>(minOf(listing.count, MOST_ENTRIES))
            while (listing.moveToNext() && items.size < MOST_ENTRIES) items += item(listing)
            return items
        }
    }

    private fun awaitChange(cursor: Cursor, deadline: Long) {
        val changed = CountDownLatch(1)
        val observer = object : ContentObserver(null) {
            override fun onChange(selfChange: Boolean) = changed.countDown()
        }
        cursor.registerContentObserver(observer)
        try {
            changed.await(maxOf(0L, minOf(deadline - now(), LOADING_POLL_MS)), TimeUnit.MILLISECONDS)
        } finally {
            cursor.unregisterContentObserver(observer)
        }
    }

    private fun create(parent: String, name: String, directory: Boolean): Item = timed { signal ->
        val mime = if (directory) Document.MIME_TYPE_DIR else SEALED_MIME
        val made = DocumentsContract.createDocument(resolver, document(parent), mime, name) ?: throw IOException("the folder refused a new item")
        query(made, signal) ?: throw IOException("the folder lost a new item")
    }

    private fun rename(id: String, name: String): Item = timed { signal ->
        val renamed = DocumentsContract.renameDocument(resolver, document(id), name) ?: document(id)
        query(renamed, signal) ?: throw IOException("the folder lost a renamed item")
    }

    private fun deleteDocument(id: String) {
        timed<Unit> { _ -> if (!DocumentsContract.deleteDocument(resolver, document(id))) throw IOException("the folder kept an item it was asked to remove") }
    }

    private fun readLimited(id: String, limit: Long): ByteArray = timed { signal ->
        val descriptor = resolver.openFileDescriptor(document(id), "r", signal) ?: throw FileNotFoundException(id)
        ParcelFileDescriptor.AutoCloseInputStream(descriptor).use { readUpTo(it, limit) }
    }

    private fun writeDocument(id: String, bytes: ByteArray) {
        timed<Unit> { signal ->
            val descriptor = resolver.openFileDescriptor(document(id), "wt", signal) ?: throw FileNotFoundException(id)
            descriptor.use {
                FileOutputStream(it.fileDescriptor).let { out ->
                    out.write(bytes)
                    out.flush()
                    runCatching { it.fileDescriptor.sync() }
                }
            }
        }
    }

    private fun query(uri: Uri, signal: CancellationSignal): Item? {
        val cursor = resolver.query(uri, PROJECTION, null, signal) ?: return null
        return cursor.use { if (it.moveToFirst()) item(it) else null }
    }

    private fun item(cursor: Cursor): Item {
        val flags = cursor.getInt(FLAGS)
        return Item(
            id = cursor.getString(ID),
            name = cursor.getString(NAME) ?: "",
            directory = cursor.getString(MIME) == Document.MIME_TYPE_DIR,
            size = if (cursor.isNull(SIZE)) 0L else maxOf(0L, cursor.getLong(SIZE)),
            modifiedMs = if (cursor.isNull(MODIFIED)) null else cursor.getLong(MODIFIED).takeIf { it > 0 },
            canRename = flags and Document.FLAG_SUPPORTS_RENAME != 0,
            pending = flags and (Document.FLAG_PARTIAL or Document.FLAG_VIRTUAL_DOCUMENT) != 0,
        )
    }

    private fun document(id: String): Uri = DocumentsContract.buildDocumentUriUsingTree(treeUri, id)

    private fun forget(path: String) {
        val prefix = "$path/"
        directories.keys.removeAll { it == path || it.startsWith(prefix) }
        listings.keys.removeAll { it == path || it.startsWith(prefix) }
        listings.remove(parentOf(path))
    }

    private fun forgetAll() {
        directories.clear()
        listings.clear()
    }

    private fun <T> guarded(path: String, block: () -> T): T {
        if (!isSafe(path)) throw SyncFolderException.Unexpected()
        try {
            return try {
                block()
            } catch (stale: FileNotFoundException) {
                forgetAll()
                block()
            }
        } catch (error: SyncFolderException) {
            throw error
        } catch (late: Late) {
            throw SyncFolderException.TimedOut()
        } catch (stopped: Stopped) {
            throw SyncFolderException.TimedOut()
        } catch (missing: FileNotFoundException) {
            forgetAll()
            throw SyncFolderException.Missing()
        } catch (exists: AlreadyThere) {
            throw SyncFolderException.Exists()
        } catch (large: TooLarge) {
            throw SyncFolderException.TooLarge()
        } catch (refused: Refused) {
            throw SyncFolderException.Unexpected()
        } catch (lost: AccessLost) {
            lostAccess = true
            throw SyncFolderException.Unavailable()
        } catch (failed: IOException) {
            throw SyncFolderException.Unavailable()
        } catch (failed: RuntimeException) {
            throw SyncFolderException.Unavailable()
        }
    }

    private fun <T> timed(block: (CancellationSignal) -> T): T {
        if (cancelled) throw Stopped()
        val signal = CancellationSignal()
        val future = workers.submit(Callable { block(signal) })
        running[signal] = future
        try {
            if (cancelled) {
                signal.cancel()
                future.cancel(true)
                throw Stopped()
            }
            return future.get(timeoutMs, TimeUnit.MILLISECONDS)
        } catch (late: TimeoutException) {
            signal.cancel()
            future.cancel(true)
            throw Late()
        } catch (stopped: CancellationException) {
            throw Stopped()
        } catch (interrupted: InterruptedException) {
            signal.cancel()
            future.cancel(true)
            Thread.currentThread().interrupt()
            throw Stopped()
        } catch (failed: ExecutionException) {
            throw when (val cause = failed.cause) {
                is OperationCanceledException -> if (cancelled) Stopped() else Late()
                is IOException -> cause
                is SecurityException -> AccessLost(cause)
                is IllegalArgumentException -> FileNotFoundException(cause.message)
                is UnsupportedOperationException -> IOException(cause)
                else -> IOException(cause)
            }
        } finally {
            running.remove(signal)
        }
    }

    private data class Item(
        val id: String,
        val name: String,
        val directory: Boolean,
        val size: Long,
        val modifiedMs: Long?,
        val canRename: Boolean,
        val pending: Boolean,
    )

    private class Late : IOException("the sync folder didn't answer in time")
    private class Stopped : IOException("the sync was stopped")
    private class AlreadyThere : IOException("that item is already in the sync folder")
    private class TooLarge : IOException("that file is larger than sync reads")
    private class NotDownloaded : IOException("that file isn't on this phone yet")
    private class Refused : IOException("that path can't be changed")
    private class AccessLost(cause: Throwable) : IOException("Ardia can't open the sync folder any more", cause)

    companion object {
        const val DEFAULT_TIMEOUT_MS = 20_000L
        const val STAGING_SUFFIX = ".ardia-partial"
        const val SEALED_MIME = "application/octet-stream"
        private const val STALE_STAGING_MS = 15L * 60_000
        private const val LOADING_POLL_MS = 1_000L
        private const val MOST_ENTRIES = 20_000
        private const val ROOT_KEY = "\u0000root"
        private val PROOF_WAITS_MS = listOf(100L, 250L, 500L, 1_000L, 2_000L)
        val folderNames = listOf("Ardia Sync", "Netnyahoo Sync")
        private const val TAG_ALPHABET = "abcdefghijklmnopqrstuvwxyz234567"

        private val PROJECTION = arrayOf(
            Document.COLUMN_DOCUMENT_ID,
            Document.COLUMN_DISPLAY_NAME,
            Document.COLUMN_MIME_TYPE,
            Document.COLUMN_SIZE,
            Document.COLUMN_LAST_MODIFIED,
            Document.COLUMN_FLAGS,
        )
        private const val ID = 0
        private const val NAME = 1
        private const val MIME = 2
        private const val SIZE = 3
        private const val MODIFIED = 4
        private const val FLAGS = 5

        private val workers = Executors.newCachedThreadPool { work -> Thread(work, "ardia-sync-folder").apply { isDaemon = true } }

        fun isSafe(path: String): Boolean {
            if (path.length > 1024 || path.startsWith("/") || path.contains('\u0000')) return false
            if (path.isEmpty()) return true
            return path.split('/').all { it.isNotEmpty() && it != "." && it != ".." }
        }

        fun isTag(name: String): Boolean = name.length == 26 && name.all { it in TAG_ALPHABET }

        fun isStaging(name: String): Boolean = name.startsWith(".") && name.endsWith(STAGING_SUFFIX)

        fun hasPersistedAccess(resolver: ContentResolver, treeUri: String): Boolean = try {
            val uri = Uri.parse(treeUri)
            resolver.persistedUriPermissions.any { it.uri == uri && it.isReadPermission && it.isWritePermission }
        } catch (error: RuntimeException) {
            false
        }

        fun locate(resolver: ContentResolver, treeUri: String, timeoutMs: Long = DEFAULT_TIMEOUT_MS): SyncFolderPlace? = try {
            val probe = DocumentSyncFolder(resolver, SyncFolderPlace(treeUri, null, ""), timeoutMs)
            val root = probe.list("")
            val rootName = probe.rootName() ?: "Sync folder"
            val subfolder = if (root.any { it.directory && isTag(it.name) }) {
                null
            } else {
                val present = folderNames.filter { wanted -> root.any { it.directory && it.name == wanted } }
                present.firstOrNull { name -> runCatching { probe.list(name).any { it.directory && isTag(it.name) } }.getOrDefault(false) }
                    ?: present.firstOrNull()
            }
            SyncFolderPlace(treeUri, subfolder, subfolder ?: rootName)
        } catch (error: SyncFolderException) {
            null
        } catch (error: RuntimeException) {
            null
        }

        private fun parentOf(path: String): String = path.substringBeforeLast('/', "")

        private fun nameOf(path: String): String = path.substringAfterLast('/')

        private fun readUpTo(input: InputStream, limit: Long): ByteArray {
            val out = java.io.ByteArrayOutputStream()
            val buffer = ByteArray(16 * 1024)
            var total = 0L
            while (true) {
                val count = input.read(buffer)
                if (count < 0) break
                total += count
                if (total > limit) throw TooLarge()
                out.write(buffer, 0, count)
            }
            return out.toByteArray()
        }
    }

    @Synchronized
    private fun rootName(): String? = try {
        timed { signal -> query(DocumentsContract.buildDocumentUriUsingTree(treeUri, treeRootId), signal) }?.name?.takeIf { it.isNotEmpty() }
    } catch (error: IOException) {
        null
    }
}
