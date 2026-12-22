package com.ardia.talk

import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.attribute.FileTime
import java.security.MessageDigest
import java.util.Collections
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import org.json.JSONArray
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class TalkVoiceFolderTest {
    private val repo: File by lazy {
        var root: File? = File("").absoluteFile
        while (root != null && !File(root, "scripts/security/hostile-inputs.mjs").exists()) root = root.parentFile
        root ?: error("the repo root was not found")
    }

    @Test
    fun theVoicesAreThePinnedVoicesTsv() {
        val rows = File(System.getProperty("ardia.phonePackage"), "android/src/test/resources/com/ardia/talk/voices.tsv").readLines().filter { it.isNotBlank() }.map { it.split('\t') }
        assertEquals(rows.map { it[0] }, TalkVoiceFolder.VOICES)
        assertEquals(rows.associate { it[0] to it[1] }, TalkVoiceFolder.VOICE_SHA256)
    }

    private val contents = mapOf("config.json" to "{}", "model.q8.gguf" to "weights", "voices/Harper.safetensors" to "harper")
    private val pinned = contents.map { (path, text) -> TalkVoiceFolder.Pinned(path, text.length.toLong(), sha256(text)) }

    private fun lay(folder: File) {
        folder.deleteRecursively()
        contents.forEach { (path, text) -> File(folder, path).apply { parentFile!!.mkdirs() }.writeText(text) }
    }

    @Test
    fun onlyTheExactPinnedLayoutInsideTheAppsStoragePasses() {
        val root = Files.createTempDirectory("talk-root").toFile()
        val folder = File(root, "TalkToMe")
        lay(folder)
        assertNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        val outside = Files.createTempDirectory("talk-elsewhere").toFile()
        assertNotNull(TalkVoiceFolder.check(folder, listOf(outside), pinned))
        File(folder, "voices/Evil.safetensors").writeText("x")
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay(folder)
        File(folder, "default-voice.safetensors").writeText("x")
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay(folder)
        File(folder, "model.q8.gguf").writeText("weights!")
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay(folder)
        File(folder, "config.json").delete()
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay(folder)
        File(folder, "config.json").delete()
        Files.createSymbolicLink(File(folder, "config.json").toPath(), File(outside, "config.json").apply { writeText("{}") }.toPath())
        assertNotNull(TalkVoiceFolder.check(folder, listOf(root), pinned))
        lay(folder)
        assertNotNull(TalkVoiceFolder.check(File(folder, "../TalkToMe/../../"), listOf(root), pinned))
        assertNull(TalkVoiceFolder.check(File(root, "./TalkToMe"), listOf(root), pinned))
        root.deleteRecursively()
        outside.deleteRecursively()
    }

    @Test
    fun theStagedCopyHoldsTheBytesThatWereHashedAndALaterLoadReadsNothing() {
        val root = Files.createTempDirectory("talk-stage").toFile()
        val source = File(root, "source").apply { lay(this) }
        val link = File(root, "link").toPath()
        Files.createSymbolicLink(link, source.toPath())
        val store = File(root, "store")
        val staged = TalkVoiceFolder.installFrom(link.toFile(), listOf(root), store, pinned).use { it.folder }
        assertTrue(staged.canonicalPath.startsWith(store.canonicalPath + File.separator))
        File(source, "model.q8.gguf").writeText("weightz")
        Files.delete(link)
        Files.createSymbolicLink(link, File(root, "elsewhere").apply { mkdirs() }.toPath())
        assertEquals("weights", File(staged, "model.q8.gguf").readText())
        var opened = 0
        assertEquals(staged, TalkVoiceFolder.install(store, pinned) { opened++; error("a staged voice is never read again") }.use { it.folder })
        assertEquals(0, opened)
        assertEquals(staged, TalkVoiceFolder.installFrom(link.toFile(), listOf(root), store, pinned).use { it.folder })
        root.deleteRecursively()
    }

    @Test
    fun bytesThatDifferFromThePinsAreRefusedAndLeaveNothingStaged() {
        val root = Files.createTempDirectory("talk-refuse").toFile()
        val store = File(root, "store")
        for (served in listOf("weightz", "weights!", "weight")) {
            val failure = runCatching {
                TalkVoiceFolder.install(store, pinned) { pin -> (if (pin.path == "model.q8.gguf") served else contents.getValue(pin.path)).byteInputStream() }
            }
            assertTrue(served, failure.isFailure)
            assertNull(served, TalkVoiceFolder.staged(store, pinned))
            assertTrue(served, entries(store).isEmpty())
        }
        val source = File(root, "source").apply { lay(this) }
        File(source, "model.q8.gguf").writeText("weightz")
        assertTrue(runCatching { TalkVoiceFolder.installFrom(source, listOf(root), store, pinned) }.isFailure)
        assertNull(TalkVoiceFolder.staged(store, pinned))
        root.deleteRecursively()
    }

    @Test
    fun twoInstallsAtOnceShareOneCopyAndNeitherRemovesTheOther() {
        val root = Files.createTempDirectory("talk-race").toFile()
        val store = File(root, "store")
        val firstIsCopying = CountDownLatch(1)
        val letFirstFinish = CountDownLatch(1)
        var secondOpened = 0
        val results = arrayOfNulls<Result<File>>(2)
        val copied = arrayOfNulls<Boolean>(2)
        val first = Thread {
            results[0] = runCatching {
                TalkVoiceFolder.install(store, pinned) { pin ->
                    firstIsCopying.countDown()
                    assertTrue(letFirstFinish.await(30, TimeUnit.SECONDS))
                    contents.getValue(pin.path).byteInputStream()
                }.use { copied[0] = it.copied; it.folder }
            }
        }
        val second = Thread {
            results[1] = runCatching {
                TalkVoiceFolder.install(store, pinned) { pin -> secondOpened++; contents.getValue(pin.path).byteInputStream() }.use { copied[1] = it.copied; it.folder }
            }
        }
        first.start()
        assertTrue(firstIsCopying.await(30, TimeUnit.SECONDS))
        second.start()
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(30)
        while (second.state != Thread.State.BLOCKED && second.state != Thread.State.WAITING && System.nanoTime() < deadline) Thread.onSpinWait()
        assertTrue("the second install waits for the first", second.state == Thread.State.BLOCKED || second.state == Thread.State.WAITING)
        letFirstFinish.countDown()
        first.join(30_000)
        second.join(30_000)
        assertTrue(results[0]!!.isSuccess)
        assertTrue(results[1]!!.isSuccess)
        assertEquals(results[0]!!.getOrThrow(), results[1]!!.getOrThrow())
        assertEquals(0, secondOpened)
        assertEquals("the first copied, the second reused that copy after waiting", listOf(true, false), copied.toList())
        assertEquals(listOf(results[0]!!.getOrThrow().name), entries(store))
        assertEquals("weights", File(results[0]!!.getOrThrow(), "model.q8.gguf").readText())
        root.deleteRecursively()
    }

    @Test
    fun aLeasedCopyOutlivesANewerInstallAndGoesOnceReleased() {
        val root = Files.createTempDirectory("talk-lease").toFile()
        val store = File(root, "store")
        fun pins(weights: String) = contents.plus("model.q8.gguf" to weights).map { (path, text) -> TalkVoiceFolder.Pinned(path, text.length.toLong(), sha256(text)) }
        fun serve(weights: String): (TalkVoiceFolder.Pinned) -> java.io.InputStream = { pin -> (if (pin.path == "model.q8.gguf") weights else contents.getValue(pin.path)).byteInputStream() }
        val old = TalkVoiceFolder.install(store, pins("old"), open = serve("old"))
        TalkVoiceFolder.install(store, pins("newer"), open = serve("newer")).close()
        assertTrue("a copy still being loaded stays", File(old.folder, "model.q8.gguf").isFile)
        old.close()
        TalkVoiceFolder.install(store, pins("newest"), open = serve("newest")).close()
        assertFalse(old.folder.exists())
        assertEquals(1, entries(store).size)
        root.deleteRecursively()
    }

    @Test
    fun abandonedCopiesAreReclaimedAndTooLittleSpaceIsRefusedBeforeCopying() {
        val root = Files.createTempDirectory("talk-space").toFile()
        val store = File(root, "store")
        repeat(3) { File(store, "incoming-abandoned-$it/model.q8.gguf").apply { parentFile!!.mkdirs() }.writeBytes(ByteArray(4096)) }
        var opened = 0
        assertTrue(runCatching { TalkVoiceFolder.install(store, pinned, freeBytes = { 1024L }) { opened++; contents.getValue(it.path).byteInputStream() } }.isFailure)
        assertEquals(0, opened)
        assertTrue(entries(store).isEmpty())
        repeat(3) { File(store, "incoming-abandoned-$it/model.q8.gguf").apply { parentFile!!.mkdirs() }.writeBytes(ByteArray(4096)) }
        TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.close()
        assertEquals(1, entries(store).size)
        assertTrue(entries(store).single().startsWith("voice-"))
        root.deleteRecursively()
    }

    @Test
    fun abandonedCopiesAreReclaimedEvenWhenTheVoiceIsAlreadyStaged() {
        val root = Files.createTempDirectory("talk-staged-hit").toFile()
        val store = File(root, "store")
        TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.close()
        File(store, "incoming-abandoned/model.q8.gguf").apply { parentFile!!.mkdirs() }.writeBytes(ByteArray(4096))
        TalkVoiceFolder.use(store, pinned)!!.close()
        assertEquals(1, entries(store).size)
        File(store, "incoming-abandoned/model.q8.gguf").apply { parentFile!!.mkdirs() }.writeBytes(ByteArray(4096))
        var opened = 0
        TalkVoiceFolder.install(store, pinned) { opened++; contents.getValue(it.path).byteInputStream() }.close()
        assertEquals(0, opened)
        assertEquals(1, entries(store).size)
        assertTrue(entries(store).single().startsWith("voice-"))
        root.deleteRecursively()
    }

    @Test
    fun aStoreAnotherLaunchCreatedFirstIsAcceptedButAFileInItsPlaceIsNot() {
        val root = Files.createTempDirectory("talk-store-race").toFile()
        val store = File(root, "store")
        TalkVoiceFolder.makeStore(store) { racing -> racing.mkdirs(); false }
        assertTrue(store.isDirectory)
        val occupied = File(root, "occupied").apply { writeText("not a folder") }
        assertTrue(runCatching { TalkVoiceFolder.makeStore(occupied) { false } }.isFailure)
        root.deleteRecursively()
    }

    private fun gone(folder: File): Boolean {
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10)
        while (folder.exists() && System.nanoTime() < deadline) Thread.onSpinWait()
        return !folder.exists()
    }

    @Test
    fun aVoiceRemovedWhileItLoadsIsGoneAtOnceForReadersAndDeletedWhenTheLoadEnds() {
        val root = Files.createTempDirectory("talk-remove-leased").toFile()
        val store = File(root, "store")
        val loading = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }
        TalkVoiceFolder.remove(store)
        assertNull("a removed voice no longer counts as in", TalkVoiceFolder.staged(store, pinned))
        assertTrue("the load still reads its files", File(loading.folder, "model.q8.gguf").isFile)
        loading.close()
        assertTrue("the copy goes once the load lets go", gone(loading.folder))
        root.deleteRecursively()
    }

    @Test
    fun anOutdatedCopyStillLoadingIsDeletedWhenItsLoadEnds() {
        val root = Files.createTempDirectory("talk-outdated-leased").toFile()
        val store = File(root, "store")
        val loading = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }
        val newPins = pinned.map { if (it.path == "config.json") it.copy(sha256 = "0".repeat(64)) else it }
        TalkVoiceFolder.reclaim(store, newPins)
        assertTrue(loading.folder.isDirectory)
        loading.close()
        assertTrue(gone(loading.folder))
        root.deleteRecursively()
    }

    @Test
    fun installingTheSamePinsAgainWhileARemovedCopyStillLoadsMakesAFreshCopyAndTheOldOneGoes() {
        val root = Files.createTempDirectory("talk-reinstall").toFile()
        val store = File(root, "store")
        val loading = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }
        TalkVoiceFolder.remove(store)
        var opened = 0
        val again = TalkVoiceFolder.install(store, pinned) { opened++; contents.getValue(it.path).byteInputStream() }
        assertTrue("a removed voice is copied again, not brought back", opened > 0)
        assertFalse(loading.folder == again.folder)
        assertEquals(again.folder, TalkVoiceFolder.staged(store, pinned))
        assertTrue("the old load still reads its files", File(loading.folder, "model.q8.gguf").isFile)
        loading.close()
        again.close()
        assertTrue(gone(loading.folder))
        assertEquals(again.folder, TalkVoiceFolder.staged(store, pinned))
        assertEquals(listOf(again.folder.name), entries(store))
        root.deleteRecursively()
    }

    @Test
    fun theLastLoadEndingWhileRemoveDecidesStillDeletesTheCopy() {
        val root = Files.createTempDirectory("talk-remove-race").toFile()
        val store = File(root, "store")
        val loading = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }
        TalkVoiceFolder.beforeLeaseCheck = { loading.close() }
        try {
            TalkVoiceFolder.remove(store)
        } finally {
            TalkVoiceFolder.beforeLeaseCheck = {}
        }
        assertNull(TalkVoiceFolder.staged(store, pinned))
        assertTrue("nothing reads the copy any more, so it goes", gone(loading.folder))
        root.deleteRecursively()
    }

    @Test
    fun aVoiceRemovedWhileItLoadsStaysRemovedWhenTheAppDiesBeforeTheLoadEnds() {
        val root = Files.createTempDirectory("talk-remove-death").toFile()
        val store = File(root, "store")
        val loading = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }
        TalkVoiceFolder.remove(store)
        TalkVoiceFolder.resetLeasesForTests(store)
        assertTrue("the files outlived the app", File(loading.folder, "model.q8.gguf").isFile)
        assertNull("a new process sees no voice", TalkVoiceFolder.staged(store, pinned))
        assertNull(TalkVoiceFolder.use(store, pinned))
        TalkVoiceFolder.reclaim(store, pinned)
        assertFalse("the next check deletes what the dead process left", loading.folder.exists())
        loading.close()
        root.deleteRecursively()
    }

    @Test
    fun aRemovedCopyWithTwoLoadsGoesOnlyWhenBothEnd() {
        val root = Files.createTempDirectory("talk-two-leases").toFile()
        val store = File(root, "store")
        TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.close()
        val first = TalkVoiceFolder.use(store, pinned)!!
        val second = TalkVoiceFolder.use(store, pinned)!!
        TalkVoiceFolder.remove(store)
        assertNull(TalkVoiceFolder.staged(store, pinned))
        first.close()
        TalkVoiceFolder.reclaim(store, pinned)
        assertTrue("the second load still reads it", File(second.folder, "model.q8.gguf").isFile)
        second.close()
        assertTrue(gone(second.folder))
        root.deleteRecursively()
    }

    private fun installSettled(store: File): File =
        TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.use { it.folder }.also { TalkVoiceFolder.awaitCleanupsForTests() }

    private fun entries(store: File): List<String> = store.listFiles().orEmpty().map { it.name }.filter { !it.startsWith(".") }.sorted()

    @Test
    fun everySharedHostileValueIsRefusedAsAFolderAndAVoice() {
        val hostile = sharedHostileStrings()
        assertTrue("the shared list loaded", hostile.size > 50)
        val root = Files.createTempDirectory("talk-hostile").toFile()
        for ((id, value) in hostile) {
            assertNull(id, TalkVoiceFolder.voiceName(value))
            assertNotNull(id, TalkVoiceFolder.check(File(value), listOf(root)))
            assertNotNull(id, TalkVoiceFolder.check(File(root, value), listOf(root)))
            assertTrue(id, runCatching { TalkVoiceFolder.installFrom(File(root, value), listOf(root), File(root, "store")) }.isFailure)
            assertFalse(id, Phonon.plain(value).contains(0.toByte()))
            assertFalse(id, Phonon.names(Phonon.plain(value) + byteArrayOf(0, 0)).any { it.isEmpty() || it.contains('\u0000') })
        }
        assertEquals("Harper", TalkVoiceFolder.voiceName("Harper"))
        assertTrue(entries(File(root, "store")).isEmpty())
        root.deleteRecursively()
    }

    @Test
    fun stagedRejectsAndCleansUpTamperedOrCorruptedFilesWithMatchingSize() {
        val root = Files.createTempDirectory("talk-tamper").toFile()
        val store = File(root, "store")
        try {
            val installed = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.use { it.folder }
            assertEquals(installed, TalkVoiceFolder.staged(store, pinned))

            File(installed, "model.q8.gguf").writeText("weightz")
            assertNull(TalkVoiceFolder.staged(store, pinned))
            assertFalse(installed.exists())
            assertTrue(entries(store).isEmpty())

            val second = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.use { it.folder }
            File(second, "voices/Harper.safetensors").writeText("harpez")
            assertNull(TalkVoiceFolder.use(store, pinned))
            assertFalse(second.exists())
            assertTrue(entries(store).isEmpty())

            val third = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.use { it.folder }
            File(third, TalkVoiceFolder.MARKER).writeText("0".repeat(16))
            assertNull(TalkVoiceFolder.staged(store, pinned))
            assertFalse(third.exists())

            val leased = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }
            File(leased.folder, "model.q8.gguf").writeText("weightz")
            assertNull(TalkVoiceFolder.staged(store, pinned))
            assertTrue(leased.folder.exists())
            leased.close()
            assertTrue(gone(leased.folder))

            val recovered = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.use { it.folder }
            assertEquals(recovered, TalkVoiceFolder.staged(store, pinned))
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun symlinksInStoreReadyAndStagingAreRejectedWithoutTouchingTargets() {
        val root = Files.createTempDirectory("talk-symlink").toFile()
        val outside = File(root, "outside")
        val realStore = File(root, "real-store")
        val symlinkStore = File(root, "symlink-store")
        try {
            val outsideValid = File(outside, "valid-voice").apply { lay(this) }
            val key = TalkVoiceFolder.key(pinned)
            File(outsideValid, TalkVoiceFolder.MARKER).writeText(key)
            val outsideSecret = File(outside, "secret.txt").apply { writeText("keep-me") }
            val outsideVoices = File(outside, "voices").apply {
                mkdirs()
                File(this, "Harper.safetensors").writeText("harper")
            }

            val realReady = TalkVoiceFolder.install(realStore, pinned) { contents.getValue(it.path).byteInputStream() }.use { it.folder }
            Files.createSymbolicLink(symlinkStore.toPath(), realStore.toPath())
            assertNull(TalkVoiceFolder.staged(symlinkStore, pinned))
            assertNull(TalkVoiceFolder.use(symlinkStore, pinned))
            assertTrue(runCatching { TalkVoiceFolder.install(symlinkStore, pinned) { contents.getValue(it.path).byteInputStream() } }.isFailure)
            assertEquals(realReady, TalkVoiceFolder.staged(realStore, pinned))

            val store = File(root, "store").apply { mkdirs() }
            val readyLink = File(store, "voice-$key-evil").toPath()
            Files.createSymbolicLink(readyLink, outsideValid.toPath())
            assertNull(TalkVoiceFolder.staged(store, pinned))
            assertNull(TalkVoiceFolder.use(store, pinned))
            assertFalse(Files.isSymbolicLink(readyLink))
            assertTrue(File(outsideValid, "model.q8.gguf").isFile)

            val stagedWithLinkFile = installSettled(store)
            File(stagedWithLinkFile, "config.json").delete()
            Files.createSymbolicLink(File(stagedWithLinkFile, "config.json").toPath(), File(outsideValid, "config.json").toPath())
            assertNull(TalkVoiceFolder.staged(store, pinned))
            assertFalse(stagedWithLinkFile.exists())
            assertTrue(File(outsideValid, "config.json").isFile)

            val stagedWithLinkDir = installSettled(store)
            File(stagedWithLinkDir, "voices").deleteRecursively()
            Files.createSymbolicLink(File(stagedWithLinkDir, "voices").toPath(), outsideVoices.toPath())
            assertNull(TalkVoiceFolder.staged(store, pinned))
            assertFalse(stagedWithLinkDir.exists())
            assertTrue(File(outsideVoices, "Harper.safetensors").isFile)

            val stagedWithLinkMarker = installSettled(store)
            File(stagedWithLinkMarker, TalkVoiceFolder.MARKER).delete()
            Files.createSymbolicLink(File(stagedWithLinkMarker, TalkVoiceFolder.MARKER).toPath(), File(outsideValid, TalkVoiceFolder.MARKER).toPath())
            assertNull(TalkVoiceFolder.staged(store, pinned))
            assertFalse(stagedWithLinkMarker.exists())
            assertTrue(File(outsideValid, TalkVoiceFolder.MARKER).isFile)

            TalkVoiceFolder.remove(store)
            TalkVoiceFolder.awaitCleanupsForTests()
            val incomingLink = File(store, "incoming-evil").toPath()
            val strayLink = File(store, "stray-link").toPath()
            val lockLink = File(store, ".lock").toPath()
            Files.deleteIfExists(lockLink)
            Files.createSymbolicLink(incomingLink, outsideVoices.toPath())
            Files.createSymbolicLink(strayLink, outsideSecret.toPath())
            Files.createSymbolicLink(lockLink, outsideSecret.toPath())
            TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.close()
            assertFalse(Files.isSymbolicLink(incomingLink))
            assertFalse(Files.isSymbolicLink(strayLink))
            assertFalse(Files.isSymbolicLink(lockLink))
            assertEquals("keep-me", outsideSecret.readText())
            assertTrue(File(outsideVoices, "Harper.safetensors").isFile)

            val linkSource = File(root, "source-link-dir").apply { lay(this) }
            File(linkSource, "voices").deleteRecursively()
            Files.createSymbolicLink(File(linkSource, "voices").toPath(), outsideVoices.toPath())
            assertNotNull(TalkVoiceFolder.check(linkSource, listOf(root), pinned))
            val storeSymlinkSource = File(root, "store-symlink-source")
            assertTrue(runCatching { TalkVoiceFolder.installFrom(linkSource, listOf(root), storeSymlinkSource, pinned) }.isFailure)
            assertNull(TalkVoiceFolder.staged(storeSymlinkSource, pinned))

            assertTrue(runCatching { TalkVoiceFolder.install(store, listOf(TalkVoiceFolder.Pinned("../escape.bin", 1, sha256("x")))) { "x".byteInputStream() } }.isFailure)
            assertNotNull(TalkVoiceFolder.check(File(root, "source").apply { lay(this) }, listOf(root), listOf(TalkVoiceFolder.Pinned("../escape.bin", 1, sha256("x")))))
        } finally {
            root.deleteRecursively()
        }
    }

    @Test
    fun installFsyncsFilesMarkerAndDirectoriesBeforeAndAfterCommit() {
        val root = Files.createTempDirectory("talk-fsync").toFile()
        val store = File(root, "store")
        val events = Collections.synchronizedList(mutableListOf<Pair<File, Boolean>>())
        try {
            TalkVoiceFolder.onSync = { file ->
                val readyPresent = store.listFiles().orEmpty().any { it.name.startsWith("voice-") }
                events += file to readyPresent
            }
            val lease = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }
            TalkVoiceFolder.onSync = {}

            val markerIdx = events.indexOfFirst { it.first.name == TalkVoiceFolder.MARKER }
            val incomingIdx = events.indexOfFirst { it.first.name.startsWith("incoming-") }
            val voicesDirIdx = events.indexOfFirst { it.first.name == "voices" }
            val storeIdx = events.indexOfLast { it.first == store }
            assertTrue(events.any { it.first.name == "config.json" })
            assertTrue(events.any { it.first.name == "model.q8.gguf" })
            assertTrue(events.any { it.first.name == "Harper.safetensors" })
            assertTrue(voicesDirIdx in 0 until markerIdx)
            assertTrue(markerIdx in 0 until incomingIdx)
            assertTrue(incomingIdx in 0 until storeIdx)
            assertFalse("ready must not exist before incoming sync", events[incomingIdx].second)
            assertTrue("ready must exist before store sync", events[storeIdx].second)
            lease.close()

            val store2 = File(root, "store-fail-marker")
            TalkVoiceFolder.onSync = { file ->
                if (file.name == TalkVoiceFolder.MARKER) throw IOException("simulated crash on marker sync")
            }
            assertTrue(runCatching { TalkVoiceFolder.install(store2, pinned) { contents.getValue(it.path).byteInputStream() } }.isFailure)
            TalkVoiceFolder.onSync = {}
            assertTrue(entries(store2).isEmpty())
            assertNull(TalkVoiceFolder.staged(store2, pinned))

            val store3 = File(root, "store-fail-dir")
            TalkVoiceFolder.onSync = { file ->
                if (file == store3 && store3.listFiles().orEmpty().any { it.name.startsWith("voice-") }) {
                    throw IOException("simulated crash on store dir sync")
                }
            }
            assertTrue(runCatching { TalkVoiceFolder.install(store3, pinned) { contents.getValue(it.path).byteInputStream() } }.isFailure)
            TalkVoiceFolder.onSync = {}
            assertTrue(entries(store3).isEmpty())
            assertNull(TalkVoiceFolder.staged(store3, pinned))
        } finally {
            TalkVoiceFolder.onSync = {}
            root.deleteRecursively()
        }
    }

    @Test
    fun aStagedVoiceIsHashedOncePerProcessUntilAFileChanges() {
        val root = Files.createTempDirectory("talk-verify-once").toFile()
        val store = File(root, "store")
        val hashed = Collections.synchronizedList(mutableListOf<File>())
        try {
            TalkVoiceFolder.onVerify = { hashed += it }
            val installed = TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.use { it.folder }
            assertEquals(installed, TalkVoiceFolder.staged(store, pinned))
            TalkVoiceFolder.reclaim(store, pinned)
            TalkVoiceFolder.use(store, pinned)!!.close()
            assertEquals("the install already hashed what it copied", emptyList<File>(), hashed.toList())

            TalkVoiceFolder.resetLeasesForTests(store)
            assertEquals(installed, TalkVoiceFolder.staged(store, pinned))
            assertEquals(installed, TalkVoiceFolder.staged(store, pinned))
            TalkVoiceFolder.use(store, pinned)!!.close()
            assertEquals("a new process hashes the staged copy once", listOf(installed), hashed.toList())

            val model = File(installed, "model.q8.gguf")
            model.writeText("weights")
            Files.setLastModifiedTime(model.toPath(), FileTime.fromMillis(model.lastModified() + 5_000))
            assertEquals(installed, TalkVoiceFolder.staged(store, pinned))
            assertEquals("a changed file is hashed again", listOf(installed, installed), hashed.toList())

            model.writeText("weightz")
            Files.setLastModifiedTime(model.toPath(), FileTime.fromMillis(model.lastModified() + 10_000))
            assertNull(TalkVoiceFolder.staged(store, pinned))
            assertFalse(installed.exists())
        } finally {
            TalkVoiceFolder.onVerify = {}
            root.deleteRecursively()
        }
    }

    private fun sha256(text: String) = MessageDigest.getInstance("SHA-256").digest(text.toByteArray()).joinToString("") { "%02x".format(it) }

    private fun sharedHostileStrings(): List<Pair<String, String>> {
        val module = File(repo, "scripts/security/hostile-inputs.mjs")
        val output = Files.createTempFile("hostile", ".json").toFile()
        val process = ProcessBuilder(
            "node",
            "--input-type=module",
            "-e",
            "const m = await import(process.argv[1]); console.log(JSON.stringify(m.HOSTILE_STRINGS.map((v) => [v.id, v.value])))",
            module.toURI().toString(),
        ).redirectErrorStream(true).redirectOutput(output).start()
        val finished = process.waitFor(30, TimeUnit.SECONDS)
        if (!finished) process.destroyForcibly()
        assertTrue("node finished within 30 s", finished)
        val text = output.readText().also { output.delete() }
        assertEquals(text, 0, process.exitValue())
        val rows = JSONArray(text.trim())
        return (0 until rows.length()).map { rows.getJSONArray(it).let { row -> row.getString(0) to row.getString(1) } }
    }
}
