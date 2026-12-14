package com.ardia.talk

import java.io.File
import java.io.InputStream
import java.nio.channels.FileChannel
import java.nio.file.AtomicMoveNotSupportedException
import java.nio.file.Files
import java.nio.file.LinkOption
import java.nio.file.NoSuchFileException
import java.nio.file.Path
import java.nio.file.StandardCopyOption
import java.nio.file.StandardOpenOption
import java.nio.file.attribute.BasicFileAttributes
import java.nio.file.attribute.FileTime
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
import java.security.MessageDigest
import java.util.UUID

object TalkVoiceFolder {
    data class Pinned(val path: String, val bytes: Long, val sha256: String)

    const val MARKER = "voice.sha256"
    private const val READY_PREFIX = "voice-"
    private const val INCOMING_PREFIX = "incoming-"
    private const val LOCK = ".lock"
    private const val SPACE_MARGIN = 16L shl 20
    private const val MAX_FILE_BYTES = 1L shl 30
    private const val COPY_BUFFER = 1 shl 20
    private const val VERIFY_BUFFER = 1 shl 16

    val VOICES = listOf("Harper", "Juniper", "Miles", "Preston", "Maeve", "Hugh")

    val VOICE_SHA256 = mapOf(
        "Harper" to "007d6468bcc85bad68590a567d2bc6ab37b14730ba302eba2b0b6152c263ad77",
        "Juniper" to "0cde0e23b22e64f39a8f6fb00444c0cb979a6a268078d0a4830c15dfd11bb491",
        "Miles" to "ec7785c2747f7360797cfdfcf440aa06685dc9de7f7c781491ef46647d6be17f",
        "Preston" to "a29262436888526ed283292cdc86cd74c53bae7b522df495aeec25907cc9a014",
        "Maeve" to "5cf22b2ee74b2033180bb3fc14af79c58bbc02f0f0fa0db10f70172915c21599",
        "Hugh" to "ad1a4c6cdc5a1bed165b6aa6e28ce9d1deb1a9e1ab3d4d6b1aa3442292464d2b",
    )

    val FILES: List<Pinned> = listOf(
        Pinned("config.json", 4_634, "b5d0f88353638370d94035b7d73d7d6577c0554d78f8d7ecfd40490aae39ae85"),
        Pinned("tokenizer.json", 277_967, "691a00068fa7b989f2f3e5ae5daa2d1a5bb319f2d5360deafcfb19a8bb6e7936"),
        Pinned("model.q8.gguf", 64_512_352, "a7d9aad2cd6dc66473f24a08bc6d2939030ef4d751ef82349361fbef3272dbae"),
    ) + VOICES.map { Pinned("voices/$it.safetensors", 256_080, VOICE_SHA256.getValue(it)) }

    fun voiceName(name: String?): String? = VOICES.firstOrNull { it == name }

    fun key(files: List<Pinned> = FILES): String =
        hex(MessageDigest.getInstance("SHA-256").digest(files.joinToString("\n") { "${it.path}\t${it.bytes}\t${it.sha256}" }.toByteArray())).take(16)

    fun staged(store: File, files: List<Pinned> = FILES): File? {
        if (!isRealDirectory(store)) return null
        return exclusive(store) { leases -> stagedLocked(store, leases, files) }
    }

    private fun stagedLocked(store: File, leases: Leases, files: List<Pinned>): File? {
        validateFiles(files)
        reclaimStoreSymlinks(store, leases)
        val storeCanonical = runCatching { store.canonicalFile }.getOrNull() ?: return null
        val key = key(files)
        val candidates = store.listFiles()
            ?.filter { it.name.startsWith("$READY_PREFIX$key-") }
            ?.sortedBy { it.name }
            .orEmpty()
        for (candidate in candidates) {
            val staged = runCatching { isStaged(candidate, storeCanonical, key, files, leases) }.getOrElse { if (it is NoSuchFileException) false else throw it }
            if (staged) return candidate
            runCatching { retire(candidate, leases, store) }
        }
        return null
    }

    private fun isStaged(folder: File, storeCanonical: File, key: String, files: List<Pinned>, leases: Leases): Boolean {
        val folderPath = folder.toPath()
        if (Files.isSymbolicLink(folderPath) || !Files.isDirectory(folderPath, LinkOption.NOFOLLOW_LINKS)) return false
        val folderCanonical = runCatching { folder.canonicalFile }.getOrNull() ?: return false
        if (!isContained(storeCanonical, folderCanonical)) return false
        val marker = File(folder, MARKER)
        val markerPath = marker.toPath()
        if (Files.isSymbolicLink(markerPath) || !Files.isRegularFile(markerPath, LinkOption.NOFOLLOW_LINKS)) return false
        if (!isContained(folderCanonical, marker)) return false
        val expectedBytes = key.toByteArray(Charsets.UTF_8)
        val markerText = readBoundedUtf8(markerPath, expectedBytes.size + 1) ?: return false
        if (markerText != key) return false
        if (layoutProblem(folder, folderCanonical, files, extra = setOf(MARKER)) != null) return false
        val identity = identityOf(folder, files)
        if (identity != null && leases.verifiedAs(folder.name) == identity) return true
        leases.forget(folder.name)
        onVerify(folder)
        if (!files.all { verifyFileSha256(folder, folderCanonical, it) }) return false
        afterVerify(folder)
        if (identity == null) return true
        if (identityOf(folder, files) != identity) return false
        leases.verified(folder.name, identity)
        return true
    }

    private fun identityOf(folder: File, files: List<Pinned>): String? =
        files.map { fileIdentity(folder, it) ?: return null }.joinToString("\n")

    private fun fileIdentity(folder: File, pinned: Pinned): String? = runCatching {
        val path = folder.toPath().resolve(pinned.path).also(onIdentity)
        val attributes = Files.readAttributes(path, BasicFileAttributes::class.java, LinkOption.NOFOLLOW_LINKS)
        if (!attributes.isRegularFile) return null
        val changed = Files.getAttribute(path, "unix:ctime", LinkOption.NOFOLLOW_LINKS) as? FileTime ?: return null
        val modified = attributes.lastModifiedTime().to(TimeUnit.NANOSECONDS)
        "${pinned.path}\t${attributes.size()}\t$modified\t${changed.to(TimeUnit.NANOSECONDS)}\t${attributes.fileKey()}"
    }.getOrElse { if (it is NoSuchFileException || it is UnsupportedOperationException || it is IllegalArgumentException) null else throw it }

    class Lease internal constructor(val folder: File, val copied: Boolean, private val release: () -> Unit) : AutoCloseable {
        private var closed = false

        override fun close() {
            synchronized(this) {
                if (closed) return
                closed = true
            }
            release()
        }
    }

    private class Leases {
        private val counts = mutableMapOf<String, Int>()

        fun take(name: String) {
            synchronized(counts) { counts[name] = (counts[name] ?: 0) + 1 }
        }

        fun give(name: String): Boolean =
            synchronized(counts) {
                val left = (counts[name] ?: 1) - 1
                if (left <= 0) counts.remove(name) else counts[name] = left
                left <= 0
            }

        fun held(name: String): Boolean = synchronized(counts) { name in counts }

        private val identities = mutableMapOf<String, String>()

        fun verifiedAs(name: String): String? = synchronized(identities) { identities[name] }

        fun verified(name: String, identity: String) {
            synchronized(identities) { identities[name] = identity }
        }

        fun forget(name: String) {
            synchronized(identities) { identities.remove(name) }
        }
    }

    @Volatile
    internal var beforeLeaseCheck: (File) -> Unit = {}

    @Volatile
    internal var onSync: (File) -> Unit = {}

    @Volatile internal var onVerify: (File) -> Unit = {}
    @Volatile internal var afterVerify: (File) -> Unit = {}
    @Volatile internal var onIdentity: (Path) -> Unit = {}

    private val stores = mutableMapOf<String, Leases>()
    private val cleanups = ConcurrentHashMap.newKeySet<Thread>()
    private val durableStores = ConcurrentHashMap.newKeySet<String>()

    private fun storeKey(store: File): String = runCatching { store.canonicalFile.path }.getOrElse { store.absoluteFile.normalize().path }

    private fun leasesOf(store: File): Leases = synchronized(stores) {
        stores.getOrPut(storeKey(store)) { Leases() }
    }

    internal fun awaitCleanupsForTests() = cleanups.toTypedArray().forEach { it.join() }

    internal fun resetLeasesForTests(store: File) {
        awaitCleanupsForTests()
        synchronized(stores) { stores.remove(storeKey(store)) }
    }

    internal fun makeStore(store: File, makeDirectories: (File) -> Boolean = { it.mkdirs() }) {
        val path = store.toPath()
        if (Files.isSymbolicLink(path)) throw IllegalStateException("the voice store can't be a link")
        if (!Files.isDirectory(path, LinkOption.NOFOLLOW_LINKS)) {
            if (Files.exists(path, LinkOption.NOFOLLOW_LINKS)) throw IllegalStateException("the voice store can't be made")
            if (!makeDirectories(store) && !isRealDirectory(store)) throw IllegalStateException("the voice store can't be made")
            if (!isRealDirectory(store)) throw IllegalStateException("the voice store can't be a link")
        }
        val key = storeKey(store)
        if (key in durableStores) return
        store.canonicalFile.parentFile?.let { syncDirectory(it) }
        durableStores += key
    }

    private fun <T> exclusive(store: File, work: (Leases) -> T): T {
        makeStore(store)
        val leases = leasesOf(store)
        synchronized(leases) {
            val lockFile = File(store, LOCK)
            val lockPath = lockFile.toPath()
            if (Files.isSymbolicLink(lockPath)) Files.deleteIfExists(lockPath)
            if (Files.isDirectory(lockPath, LinkOption.NOFOLLOW_LINKS)) throw IllegalStateException("the voice lock isn't a file")
            FileChannel.open(
                lockPath,
                StandardOpenOption.CREATE,
                StandardOpenOption.READ,
                StandardOpenOption.WRITE,
                LinkOption.NOFOLLOW_LINKS,
            ).use { channel ->
                channel.lock().use { return work(leases) }
            }
        }
    }

    private fun lease(leases: Leases, folder: File, copied: Boolean = false): Lease {
        leases.take(folder.name)
        return Lease(folder, copied) {
            if (leases.give(folder.name)) {
                val store = folder.parentFile ?: return@Lease
                val cleanup = Thread({
                    runCatching { if (isRealDirectory(store)) exclusive(store) { deleteRetired(store, it) } }
                    cleanups -= Thread.currentThread()
                }, "talk-voice-cleanup")
                cleanups += cleanup
                cleanup.start()
            }
        }
    }

    private fun readyFolders(store: File): List<File> = store.listFiles()?.filter { it.name.startsWith(READY_PREFIX) }.orEmpty()

    private fun reclaimStoreSymlinks(store: File, leases: Leases) {
        var removed = false
        for (entry in store.listFiles().orEmpty()) {
            val path = entry.toPath()
            if (Files.isSymbolicLink(path) && !leases.held(entry.name)) {
                if (Files.deleteIfExists(path)) removed = true
            }
        }
        if (removed) syncDirectory(store)
    }

    private fun retire(folder: File, leases: Leases, store: File) {
        leases.forget(folder.name)
        val folderPath = folder.toPath()
        if (Files.isSymbolicLink(folderPath)) {
            if (!leases.held(folder.name) && Files.deleteIfExists(folderPath)) syncDirectory(store)
            return
        }
        if (Files.isDirectory(folderPath, LinkOption.NOFOLLOW_LINKS)) {
            val marker = File(folder, MARKER)
            val markerPath = marker.toPath()
            if (Files.isSymbolicLink(markerPath) || Files.exists(markerPath, LinkOption.NOFOLLOW_LINKS)) {
                deleteNoFollow(marker)
                if (Files.exists(markerPath, LinkOption.NOFOLLOW_LINKS)) throw IllegalStateException("the voice copy can't be retired")
                syncDirectory(folder)
            }
        }
        beforeLeaseCheck(folder)
        if (!leases.held(folder.name)) {
            deleteNoFollow(folder)
            syncDirectory(store)
        }
    }

    private fun retireAllBut(store: File, leases: Leases, keep: File?) {
        val cleanUp: (() -> Unit) -> Unit = if (keep == null) { step -> step() } else { step -> runCatching(step) }
        cleanUp { reclaimStoreSymlinks(store, leases) }
        cleanUp { reclaimAbandoned(store) }
        for (folder in readyFolders(store)) if (folder != keep) cleanUp { retire(folder, leases, store) }
    }

    private fun deleteRetired(store: File, leases: Leases) {
        var removed = false
        for (folder in readyFolders(store)) {
            val folderPath = folder.toPath()
            if (Files.isSymbolicLink(folderPath)) {
                if (!leases.held(folder.name) && Files.deleteIfExists(folderPath)) removed = true
                continue
            }
            if (!Files.exists(File(folder, MARKER).toPath(), LinkOption.NOFOLLOW_LINKS) && !leases.held(folder.name)) {
                deleteNoFollow(folder)
                removed = true
            }
        }
        if (removed) syncDirectory(store)
    }

    private fun reclaimAbandoned(store: File) {
        var removed = false
        for (entry in store.listFiles().orEmpty()) {
            if (entry.name.startsWith(INCOMING_PREFIX)) {
                deleteNoFollow(entry)
                removed = true
            }
        }
        if (removed) syncDirectory(store)
    }

    fun use(store: File, files: List<Pinned> = FILES): Lease? =
        if (!isRealDirectory(store)) null else exclusive(store) { leases ->
            reclaimAbandoned(store)
            stagedLocked(store, leases, files)?.let { lease(leases, it) }
        }

    fun reclaim(store: File, files: List<Pinned> = FILES): File? {
        if (!isRealDirectory(store)) return null
        return exclusive(store) { leases ->
            validateFiles(files)
            stagedLocked(store, leases, files).also { retireAllBut(store, leases, it) }
        }
    }

    fun remove(store: File) {
        if (!isRealDirectory(store)) return
        exclusive(store) { leases -> retireAllBut(store, leases, keep = null) }
    }

    fun install(
        store: File,
        files: List<Pinned> = FILES,
        freeBytes: (File) -> Long = { it.usableSpace },
        open: (Pinned) -> InputStream,
    ): Lease = exclusive(store) { leases ->
        validateFiles(files)
        stagedLocked(store, leases, files)?.let { current ->
            retireAllBut(store, leases, keep = current)
            return@exclusive lease(leases, current)
        }
        retireAllBut(store, leases, keep = null)
        val key = key(files)
        val needed = checkedNeededBytes(files, SPACE_MARGIN)
        val free = freeBytes(store)
        if (free < needed) throw IllegalStateException("not enough free space for the voice: $needed bytes needed, $free free")
        val incoming = File(store, INCOMING_PREFIX + UUID.randomUUID())
        val ready = File(store, "$READY_PREFIX$key-${UUID.randomUUID()}")
        Files.createDirectory(incoming.toPath())
        var moved = false
        try {
            val storeCanonical = store.canonicalFile
            val incomingCanonical = incoming.canonicalFile
            if (!isRealDirectory(incoming) || !isContained(storeCanonical, incomingCanonical)) {
                throw IllegalStateException("the staging folder isn't usable")
            }
            val dirsToSync = linkedSetOf<File>()
            val copied = files.map { copyChecked(it, incoming, incomingCanonical, dirsToSync, open) }
            for (dir in dirsToSync.toList().asReversed()) syncDirectory(dir)
            writeMarkerSynced(File(incoming, MARKER), key)
            layoutProblem(incoming, incomingCanonical, files, extra = setOf(MARKER))?.let { throw IllegalStateException(it) }
            val verified = if (copied.all { it != null }) copied.joinToString("\n") else null
            if (verified != null && identityOf(incoming, files) != verified) throw IllegalStateException("a voice file changed after it was checked")
            syncDirectory(incoming)
            moveIntoPlace(incoming, ready)
            moved = true
            if (verified != null && runCatching { identityOf(ready, files) }.getOrNull() == verified) leases.verified(ready.name, verified)
            syncDirectory(store)
        } catch (failure: Throwable) {
            if (moved) runCatching { deleteNoFollow(ready) }
            throw failure
        } finally {
            if (Files.isSymbolicLink(incoming.toPath()) || Files.exists(incoming.toPath(), LinkOption.NOFOLLOW_LINKS)) {
                runCatching { deleteNoFollow(incoming) }
                runCatching { syncDirectory(store) }
            }
        }
        lease(leases, ready, copied = true)
    }

    fun installFrom(source: File, allowedRoots: List<File>, store: File, files: List<Pinned> = FILES): Lease {
        validateFiles(files)
        use(store, files)?.let { return it }
        val root = checkedSource(source, allowedRoots, files).getOrElse { throw IllegalStateException(it.message) }
        return install(store, files) { pinned ->
            if (!noSymlinkSegments(root, pinned.path)) throw IllegalStateException("the voice folder holds a link: ${pinned.path}")
            val resolved = root.toPath().resolve(pinned.path)
            if (!isContained(root, resolved.toFile())) throw IllegalStateException("the voice folder escapes storage: ${pinned.path}")
            if (!Files.isRegularFile(resolved, LinkOption.NOFOLLOW_LINKS)) throw IllegalStateException("the voice folder is missing ${pinned.path}")
            Files.newInputStream(resolved, LinkOption.NOFOLLOW_LINKS)
        }
    }

    fun check(folder: File?, allowedRoots: List<File>, files: List<Pinned> = FILES): String? =
        checkedSource(folder, allowedRoots, files).exceptionOrNull()?.message

    private fun checkedSource(folder: File?, allowedRoots: List<File>, files: List<Pinned>): Result<File> {
        fun refuse(reason: String) = Result.failure<File>(IllegalStateException(reason))
        runCatching { validateFiles(files) }.onFailure { return refuse(it.message ?: "the voice pins aren't valid") }
        if (folder == null || folder.path.isEmpty() || folder.path.length > 1024 || folder.path.any { it.code < 0x20 || it.code == 0x7f }) return refuse("no voice folder")
        val roots = allowedRoots.mapNotNull { root -> runCatching { root.canonicalFile }.getOrNull() }
        val canonical = runCatching { folder.canonicalFile }.getOrNull() ?: return refuse("the voice folder can't be read")
        if (roots.none { root -> isContained(root, canonical) }) return refuse("the voice folder is outside the app's own storage")
        if (!isRealDirectory(canonical)) return refuse("the voice folder is missing")
        layoutProblem(canonical, canonical, files, extra = emptySet())?.let { return refuse(it) }
        return Result.success(canonical)
    }

    private fun layoutProblem(folder: File, folderCanonical: File, files: List<Pinned>, extra: Set<String>): String? {
        val expected = files.associateBy { it.path }
        val directories = directorySetOf(expected.keys)
        val found = mutableSetOf<String>()
        val walk = ArrayDeque(listOf(folder to ""))
        while (walk.isNotEmpty()) {
            val (dir, prefix) = walk.removeFirst()
            val entries = dir.listFiles() ?: return "the voice folder can't be listed"
            if (entries.size > files.size + directories.size + extra.size) return "the voice folder holds more than the voice"
            for (entry in entries) {
                val relative = prefix + entry.name
                val path = entry.toPath()
                if (Files.isSymbolicLink(path)) return "the voice folder holds a link: $relative"
                if (!isContained(folderCanonical, entry)) return "the voice folder escapes its root: $relative"
                when {
                    Files.isDirectory(path, LinkOption.NOFOLLOW_LINKS) && relative in directories -> walk.addLast(entry to "$relative/")
                    Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS) && (relative in expected || relative in extra) -> found += relative
                    else -> return "the voice folder holds something it shouldn't: $relative"
                }
            }
        }
        for (pinned in files) {
            if (pinned.path !in found) return "the voice folder is missing ${pinned.path}"
            val filePath = folder.toPath().resolve(pinned.path)
            if (Files.isSymbolicLink(filePath) || !Files.isRegularFile(filePath, LinkOption.NOFOLLOW_LINKS)) {
                return "the voice folder holds a link: ${pinned.path}"
            }
            val size = Files.size(filePath)
            if (size != pinned.bytes) return "${pinned.path} is $size bytes, not ${pinned.bytes}"
        }
        return null
    }

    private fun verifyFileSha256(folder: File, folderCanonical: File, pinned: Pinned): Boolean {
        if (!noSymlinkSegments(folder, pinned.path)) return false
        val file = File(folder, pinned.path)
        val path = file.toPath()
        if (Files.isSymbolicLink(path) || !Files.isRegularFile(path, LinkOption.NOFOLLOW_LINKS)) return false
        if (!isContained(folderCanonical, file)) return false
        val digest = MessageDigest.getInstance("SHA-256")
        var size = 0L
        Files.newInputStream(path, LinkOption.NOFOLLOW_LINKS).use { input ->
            val buffer = ByteArray(VERIFY_BUFFER)
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                size += read
                if (size > pinned.bytes) return false
                digest.update(buffer, 0, read)
            }
        }
        return size == pinned.bytes && hex(digest.digest()) == pinned.sha256
    }

    private fun copyChecked(
        pinned: Pinned,
        incoming: File,
        incomingCanonical: File,
        dirsToSync: MutableSet<File>,
        open: (Pinned) -> InputStream,
    ): String? {
        val segments = pinned.path.split('/')
        var dir = incoming
        for (segment in segments.dropLast(1)) {
            dir = File(dir, segment)
            val dirPath = dir.toPath()
            if (Files.isSymbolicLink(dirPath)) throw IllegalStateException("the staging folder holds a link")
            if (!Files.exists(dirPath, LinkOption.NOFOLLOW_LINKS)) {
                Files.createDirectory(dirPath)
            } else if (!Files.isDirectory(dirPath, LinkOption.NOFOLLOW_LINKS)) {
                throw IllegalStateException("the staging folder isn't a directory")
            }
            if (!isContained(incomingCanonical, dir)) throw IllegalStateException("the staging path escapes the voice folder")
            dirsToSync += dir
        }
        val target = File(dir, segments.last())
        val targetPath = target.toPath()
        if (Files.isSymbolicLink(targetPath) || Files.exists(targetPath, LinkOption.NOFOLLOW_LINKS)) {
            throw IllegalStateException("the voice entry already exists")
        }
        val digest = MessageDigest.getInstance("SHA-256")
        var size = 0L
        open(pinned).use { input ->
            FileChannel.open(
                targetPath,
                setOf(StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS),
            ).use { channel ->
                val buffer = ByteArray(COPY_BUFFER)
                while (true) {
                    val read = input.read(buffer)
                    if (read < 0) break
                    size += read
                    if (size > pinned.bytes) throw IllegalStateException("${pinned.path} is longer than the pinned file")
                    digest.update(buffer, 0, read)
                    writeFully(channel, buffer, read)
                }
                syncFile(target, channel)
            }
        }
        val identity = runCatching { fileIdentity(incoming, pinned) }.getOrNull()
        if (Files.isSymbolicLink(targetPath) || !isContained(incomingCanonical, target)) {
            throw IllegalStateException("the voice file escapes the folder")
        }
        if (size != pinned.bytes) throw IllegalStateException("${pinned.path} is $size bytes, not ${pinned.bytes}")
        if (hex(digest.digest()) != pinned.sha256) throw IllegalStateException("${pinned.path} isn't the pinned file")
        return identity
    }

    private fun writeMarkerSynced(marker: File, key: String) {
        val data = key.toByteArray(Charsets.UTF_8)
        FileChannel.open(
            marker.toPath(),
            setOf(StandardOpenOption.CREATE_NEW, StandardOpenOption.WRITE, LinkOption.NOFOLLOW_LINKS),
        ).use { channel ->
            writeFully(channel, data, data.size)
            syncFile(marker, channel)
        }
    }

    private fun moveIntoPlace(incoming: File, ready: File) {
        try {
            Files.move(incoming.toPath(), ready.toPath(), StandardCopyOption.ATOMIC_MOVE)
        } catch (_: AtomicMoveNotSupportedException) {
            if (!incoming.renameTo(ready)) throw IllegalStateException("the voice can't be moved into place")
        } catch (failure: Exception) {
            throw IllegalStateException("the voice can't be moved into place", failure)
        }
    }

    private fun syncFile(file: File, channel: FileChannel) {
        channel.force(true)
        onSync(file)
    }

    private fun syncDirectory(dir: File) {
        if (!isRealDirectory(dir)) throw IllegalStateException("cannot sync non-directory ${dir.name}")
        FileChannel.open(dir.toPath(), StandardOpenOption.READ).use { it.force(true) }
        onSync(dir)
    }

    private fun readBoundedUtf8(path: Path, maxBytes: Int): String? =
        Files.newInputStream(path, LinkOption.NOFOLLOW_LINKS).use { input ->
            val buffer = ByteArray(maxBytes)
            var total = 0
            while (total < maxBytes) {
                val read = input.read(buffer, total, maxBytes - total)
                if (read < 0) break
                total += read
            }
            if (total == maxBytes && input.read() >= 0) return null
            String(buffer, 0, total, Charsets.UTF_8)
        }

    internal fun validateFiles(files: List<Pinned>) {
        val seen = HashSet<String>(files.size)
        for (pinned in files) {
            if (!isSafeRelativePath(pinned.path)) throw IllegalStateException("unsafe voice file path: ${pinned.path}")
            if (!seen.add(pinned.path)) throw IllegalStateException("duplicate voice file path: ${pinned.path}")
            if (pinned.bytes !in 0..MAX_FILE_BYTES) throw IllegalStateException("unusable voice file size: ${pinned.path}")
        }
    }

    private fun checkedNeededBytes(files: List<Pinned>, margin: Long): Long {
        var total = margin
        for (pinned in files) {
            if (pinned.bytes < 0 || pinned.bytes > Long.MAX_VALUE - total) {
                throw IllegalStateException("voice size exceeds storage bounds")
            }
            total += pinned.bytes
        }
        return total
    }

    private fun isSafeRelativePath(path: String): Boolean {
        if (path.isEmpty() || path.length > 512 || path == MARKER) return false
        if (path.any { it.code < 0x20 || it.code == 0x7f || it == '\\' }) return false
        if (path.startsWith('/') || path.endsWith('/')) return false
        return path.split('/').none { it.isEmpty() || it == "." || it == ".." }
    }

    private fun directorySetOf(paths: Set<String>): Set<String> {
        val directories = mutableSetOf<String>()
        for (path in paths) {
            var slash = path.indexOf('/')
            while (slash >= 0) {
                directories += path.substring(0, slash)
                slash = path.indexOf('/', slash + 1)
            }
        }
        return directories
    }

    private fun noSymlinkSegments(base: File, relativePath: String): Boolean {
        var current = base.toPath()
        for (segment in relativePath.split('/')) {
            current = current.resolve(segment)
            if (Files.isSymbolicLink(current)) return false
        }
        return true
    }

    private fun hex(bytes: ByteArray): String = bytes.joinToString("") { "%02x".format(it) }
}

