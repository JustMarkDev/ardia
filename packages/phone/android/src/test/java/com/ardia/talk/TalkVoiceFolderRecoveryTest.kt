package com.ardia.talk

import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.security.MessageDigest
import java.util.Collections
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Assume.assumeFalse
import org.junit.Test

class TalkVoiceFolderRecoveryTest {
    private val contents = mapOf("config.json" to "{}", "model.q8.gguf" to "weights", "voices/Harper.safetensors" to "harper")
    private val pinned = contents.map { (path, text) -> TalkVoiceFolder.Pinned(path, text.length.toLong(), sha256(text)) }
    private val root: File = Files.createTempDirectory("talk-recovery").toFile()
    private val store = File(root, "store")

    @After
    fun cleanUp() {
        TalkVoiceFolder.onSync = {}
        TalkVoiceFolder.onVerify = {}
        TalkVoiceFolder.afterVerify = {}
        TalkVoiceFolder.onIdentity = {}
        TalkVoiceFolder.beforeLeaseCheck = {}
        root.deleteRecursively()
    }

    private fun install(): File =
        TalkVoiceFolder.install(store, pinned) { contents.getValue(it.path).byteInputStream() }.use { it.folder }.also { TalkVoiceFolder.awaitCleanupsForTests() }

    @Test
    fun aMalformedMarkerDirectoryIsRetiredAndTheNextValidCopyStillLoads() {
        val installed = install()
        TalkVoiceFolder.resetLeasesForTests(store)
        val malformed = File(store, "voice-${TalkVoiceFolder.key(pinned)}-0")
        contents.forEach { (path, text) -> File(malformed, path).apply { parentFile!!.mkdirs() }.writeText(text) }
        File(malformed, "${TalkVoiceFolder.MARKER}/nested").apply { parentFile!!.mkdirs() }.writeText("x")
        assertTrue(malformed.name < installed.name)

        assertEquals(installed, TalkVoiceFolder.staged(store, pinned))
        assertFalse("the malformed copy is retired", malformed.exists())
        TalkVoiceFolder.use(store, pinned)!!.use { assertEquals(installed, it.folder) }
    }

    @Test
    fun aSameSizeOverwriteThatRestoresTheModifiedTimeIsHashedAgain() {
        val installed = install()
        assertEquals(installed, TalkVoiceFolder.staged(store, pinned))
        val model = File(installed, "model.q8.gguf")
        val modified = Files.getLastModifiedTime(model.toPath())
        Thread.sleep(20)
        model.writeText("weightz")
        Files.setLastModifiedTime(model.toPath(), modified)
        assertNull(TalkVoiceFolder.staged(store, pinned))
        assertFalse(installed.exists())
    }

    @Test
    fun aCopiedFileChangedBeforeCommitFailsTheInstall() {
        val failure = runCatching {
            TalkVoiceFolder.install(store, pinned) { pin ->
                if (pin.path == "voices/Harper.safetensors") {
                    val incoming = store.listFiles().orEmpty().single { it.name.startsWith("incoming-") }
                    Thread.sleep(20)
                    File(incoming, "model.q8.gguf").writeText("weightz")
                }
                contents.getValue(pin.path).byteInputStream()
            }.close()
        }.exceptionOrNull()
        assertTrue("$failure", failure is IllegalStateException)
        assertNull(TalkVoiceFolder.staged(store, pinned))
        assertTrue(store.listFiles().orEmpty().none { it.name.startsWith("voice-") || it.name.startsWith("incoming-") })
    }

    @Test
    fun aReadFailureWhileHashingKeepsTheInstalledCopy() {
        val installed = install()
        TalkVoiceFolder.resetLeasesForTests(store)
        val model = File(installed, "model.q8.gguf")
        assertTrue(model.setReadable(false, false))
        try {
            assumeFalse("the runner can read any file", model.canRead())
            val failure = runCatching { TalkVoiceFolder.staged(store, pinned) }.exceptionOrNull()
            assertTrue("$failure", failure is IOException)
            assertTrue(runCatching { TalkVoiceFolder.use(store, pinned) }.exceptionOrNull() is IOException)
            assertTrue(runCatching { TalkVoiceFolder.reclaim(store, pinned) }.exceptionOrNull() is IOException)
            assertTrue("the valid copy survives a read failure", File(installed, TalkVoiceFolder.MARKER).isFile)
        } finally {
            model.setReadable(true, false)
        }
        assertEquals(installed, TalkVoiceFolder.staged(store, pinned))
        TalkVoiceFolder.use(store, pinned)!!.use { assertEquals(installed, it.folder) }
    }

    @Test
    fun reclaimReturnsTheCopyThatSurvivesIt() {
        val installed = install()
        assertEquals(installed, TalkVoiceFolder.reclaim(store, pinned))
        TalkVoiceFolder.resetLeasesForTests(store)
        File(installed, "model.q8.gguf").writeText("weightz")
        assertNull(TalkVoiceFolder.reclaim(store, pinned))
        assertFalse(installed.exists())
    }

    @Test
    fun reclaimStillReturnsTheValidCopyWhenAnObsoleteCopyCannotBeRetired() {
        val installed = install()
        val obsolete = File(store, "voice-0000000000000000-0")
        File(obsolete, TalkVoiceFolder.MARKER).apply { parentFile!!.mkdirs() }.writeText("stale")
        val refused = Collections.synchronizedList(mutableListOf<String>())
        TalkVoiceFolder.beforeLeaseCheck = { folder ->
            if (folder.name == obsolete.name) {
                refused += folder.name
                throw IOException("simulated retire failure")
            }
        }
        assertEquals(installed, TalkVoiceFolder.reclaim(store, pinned))
        assertEquals(listOf(obsolete.name), refused.toList())
        TalkVoiceFolder.beforeLeaseCheck = {}
        assertEquals(installed, TalkVoiceFolder.reclaim(store, pinned))
        assertFalse(obsolete.exists())
    }

    @Test
    fun aMetadataReadFailureAfterHashingKeepsTheInstalledCopy() {
        val installed = install()
        TalkVoiceFolder.resetLeasesForTests(store)
        val voices = File(installed, "voices")
        try {
            voices.setExecutable(false)
            assumeFalse("the runner can read any folder", File(voices, "Harper.safetensors").exists())
            voices.setExecutable(true)
            TalkVoiceFolder.afterVerify = { voices.setExecutable(false) }
            assertThrows(IOException::class.java) { TalkVoiceFolder.staged(store, pinned) }
        } finally {
            voices.setExecutable(true)
        }
        TalkVoiceFolder.afterVerify = {}
        assertTrue(File(installed, TalkVoiceFolder.MARKER).isFile)
        assertEquals(installed, TalkVoiceFolder.staged(store, pinned))
    }

    @Test
    fun aSecurityFailureReadingMetadataAfterHashingKeepsTheInstalledCopy() {
        val installed = install()
        TalkVoiceFolder.resetLeasesForTests(store)
        var hashed = false
        TalkVoiceFolder.afterVerify = { hashed = true }
        TalkVoiceFolder.onIdentity = { if (hashed) throw SecurityException("denied") }
        assertThrows(SecurityException::class.java) { TalkVoiceFolder.staged(store, pinned) }
        TalkVoiceFolder.afterVerify = {}
        TalkVoiceFolder.onIdentity = {}
        assertTrue(File(installed, TalkVoiceFolder.MARKER).isFile)
        assertEquals(installed, TalkVoiceFolder.staged(store, pinned))
    }

    @Test
    fun theStoresParentIsSyncedBeforeTheStoreIsUsedAndAgainAfterAFailedSync() {
        val parent = root.canonicalFile
        val synced = Collections.synchronizedList(mutableListOf<File>())
        TalkVoiceFolder.onSync = { dir -> if (dir == parent) throw IOException("simulated parent sync failure") }
        assertTrue(runCatching { TalkVoiceFolder.makeStore(store) }.isFailure)
        assertTrue(store.isDirectory)
        TalkVoiceFolder.onSync = { synced += it }
        TalkVoiceFolder.makeStore(store)
        assertEquals(listOf(parent), synced.toList())
        TalkVoiceFolder.makeStore(store)
        assertEquals("one sync per process once it succeeds", listOf(parent), synced.toList())
    }

    private fun sha256(text: String) = MessageDigest.getInstance("SHA-256").digest(text.toByteArray()).joinToString("") { "%02x".format(it) }
}
