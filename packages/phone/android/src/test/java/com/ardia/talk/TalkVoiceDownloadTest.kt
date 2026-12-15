package com.ardia.talk

import com.ardia.browser.SharedHostileInputs
import java.io.BufferedReader
import java.io.ByteArrayInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.nio.file.Files
import java.security.MessageDigest
import java.time.LocalDateTime
import java.util.Collections
import java.util.concurrent.CancellationException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import java.util.concurrent.atomic.AtomicReference
import java.util.zip.CRC32
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream
import kotlin.concurrent.thread
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Test

class TalkVoiceDownloadTest {
    private val contents = linkedMapOf("config.json" to "{}", "model.q8.gguf" to "weights".repeat(400), "voices/Harper.safetensors" to "harper")
    private val pinned = contents.map { (path, text) -> TalkVoiceFolder.Pinned(path, text.length.toLong(), sha256(text.toByteArray())) }
    private val root: File = Files.createTempDirectory("talk-download").toFile()
    private val store = File(root, "store")
    private val scratch = File(root, "scratch")
    private val requested = mutableListOf<String>()

    @After
    fun cleanUp() {
        root.deleteRecursively()
    }

    private fun zip(entries: List<Pair<String, ByteArray>>, stored: Boolean = false): ByteArray {
        val bytes = ByteArrayOutputStream()
        ZipOutputStream(bytes).use { zip ->
            for ((name, data) in entries) {
                val entry = ZipEntry(name).apply { timeLocal = LocalDateTime.of(1980, 1, 1, 0, 0) }
                if (stored) {
                    entry.method = ZipEntry.STORED
                    entry.size = data.size.toLong()
                    entry.crc = CRC32().apply { update(data) }.value
                }
                zip.putNextEntry(entry)
                zip.write(data)
                zip.closeEntry()
            }
        }
        return bytes.toByteArray()
    }

    private val pack = zip(contents.map { (path, text) -> path to text.toByteArray() })

    private fun pinOf(bytes: ByteArray, url: String = "https://voices.example/pack.zip") = TalkVoicePack.Pin(url, bytes.size.toLong(), sha256(bytes))

    private fun download(pin: TalkVoicePack.Pin = pinOf(pack), free: Long = Long.MAX_VALUE, serve: (String) -> TalkVoiceDownload.Response): TalkVoiceDownload =
        TalkVoiceDownload(store, scratch, { url -> requested += url; serve(url) }, pin, pinned, { free })

    private fun ok(bytes: ByteArray, length: Long? = bytes.size.toLong(), body: InputStream = ByteArrayInputStream(bytes)) = TalkVoiceDownload.Response(200, null, length, body)

    private fun leftOver(): List<String> = listOf(store, scratch).flatMap { folder -> folder.walkTopDown().filter { it.isFile && !it.name.startsWith(".") }.map { it.relativeTo(root).path }.toList() }

    private fun fails(download: TalkVoiceDownload, isCancelled: () -> Boolean = { false }): Exception {
        try {
            download.fetch(isCancelled).close()
        } catch (failure: Exception) {
            return failure
        }
        fail("the download succeeded")
        error("unreachable")
    }

    @Test
    fun aRedirectedDownloadIsCheckedUnpackedAndStaged() {
        val fractions = mutableListOf<Double>()
        val lease = download { url ->
            if (url.endsWith("pack.zip")) TalkVoiceDownload.Response(302, "https://objects.example/abc?sig=1", null, ByteArrayInputStream(ByteArray(0))) else ok(pack)
        }.fetch(progress = { fractions += it })
        lease.use {
            assertTrue(it.copied)
            assertEquals(contents.getValue("model.q8.gguf"), File(it.folder, "model.q8.gguf").readText())
            assertEquals(it.folder, TalkVoiceFolder.staged(store, pinned))
        }
        assertEquals(listOf("https://voices.example/pack.zip", "https://objects.example/abc?sig=1"), requested)
        assertEquals(1.0, fractions.last(), 0.0)
        assertTrue("the archive is deleted", scratch.listFiles().orEmpty().isEmpty())
    }

    @Test
    fun aMultipleChoicesAnswerWithAUsableLocationIsFollowedAndOtherAnswersAreNot() {
        download { url ->
            if (url.endsWith("pack.zip")) TalkVoiceDownload.Response(300, "/chosen.zip", null, ByteArrayInputStream(ByteArray(0))) else ok(pack)
        }.fetch().close()
        assertEquals(listOf("https://voices.example/pack.zip", "https://voices.example/chosen.zip"), requested)
        TalkVoiceFolder.remove(store)
        assertTrue(fails(download { TalkVoiceDownload.Response(300, null, null, ByteArrayInputStream(ByteArray(0))) }) is TalkVoiceDownload.Problem.Redirects)
        assertEquals(304, (fails(download { TalkVoiceDownload.Response(304, "/chosen.zip", null, ByteArrayInputStream(ByteArray(0))) }) as TalkVoiceDownload.Problem.Status).code)
    }

    @Test
    fun aProgressCallbackThatThrowsOnAStagedVoiceReleasesItsLease() {
        val folder = download { ok(pack) }.fetch().use { it.folder }
        val failure = runCatching { download { error("no request when the voice is staged") }.fetch(progress = { throw IllegalStateException("listener gone") }) }.exceptionOrNull()
        assertEquals("listener gone", failure?.message)
        TalkVoiceFolder.remove(store)
        val deadline = System.nanoTime() + TimeUnit.SECONDS.toNanos(10)
        while (folder.exists() && System.nanoTime() < deadline) Thread.onSpinWait()
        assertFalse("the released copy is deleted", folder.exists())
    }

    @Test
    fun aBodyOfTheWrongSizeIsRefusedAndLeavesNothing() {
        assertTrue(fails(download { ok(pack, length = pack.size + 1L) }) is TalkVoiceDownload.Problem.WrongSize)
        assertTrue(fails(download { ok(pack.copyOf(pack.size - 1), length = null) }) is TalkVoiceDownload.Problem.WrongSize)
        var served = 0
        val endless = object : InputStream() {
            override fun read(): Int = read(ByteArray(1), 0, 1)
            override fun read(buffer: ByteArray, offset: Int, length: Int): Int {
                if (served > pack.size * 2) throw AssertionError("read far past the pinned size")
                served += length
                return length
            }
        }
        assertTrue(fails(download { ok(pack, length = null, body = endless) }) is TalkVoiceDownload.Problem.WrongSize)
        assertEquals("it stops one byte past the pinned size", pack.size + 1, served)
        assertTrue(leftOver().isEmpty())
    }

    @Test
    fun aBodyWithTheWrongHashIsRefused() {
        val other = pack.copyOf().also { it[it.size / 2] = (it[it.size / 2] + 1).toByte() }
        assertTrue(fails(download { ok(other) }) is TalkVoiceDownload.Problem.WrongHash)
        assertTrue(leftOver().isEmpty())
    }

    @Test
    fun redirectsAwayFromHttpsOrBeyondTheLimitAreRefused() {
        for (location in listOf("http://objects.example/pack.zip", "ftp://objects.example/pack.zip", "https://user:pass@objects.example/pack.zip", "https:///nohost", "", "https://a.example/\u0000x")) {
            val failure = fails(download { url -> if (url == "https://voices.example/pack.zip") TalkVoiceDownload.Response(301, location, null, ByteArrayInputStream(ByteArray(0))) else ok(pack) })
            assertTrue(location, failure is TalkVoiceDownload.Problem.Redirects)
        }
        requested.clear()
        val failure = fails(download { url -> TalkVoiceDownload.Response(302, "$url/next", null, ByteArrayInputStream(ByteArray(0))) })
        assertTrue(failure is TalkVoiceDownload.Problem.Redirects)
        assertEquals(TalkVoiceDownload.MAX_REDIRECTS + 1, requested.size)
        assertTrue(leftOver().isEmpty())
    }

    @Test
    fun aRedirectWhoseResolvedAddressIsTooLongIsRefused() {
        val path = "/" + "p".repeat(4090)
        val failure = fails(download { url -> if (url == "https://voices.example/pack.zip") TalkVoiceDownload.Response(302, path, null, ByteArrayInputStream(ByteArray(0))) else ok(pack) })
        assertTrue("$failure", failure is TalkVoiceDownload.Problem.Redirects)
        assertEquals(1, requested.size)
    }

    @Test
    fun aLabAddressOnPlainHttpMayRedirectOnPlainHttp() {
        val pin = pinOf(pack, "http://127.0.0.1:8765/pack.zip")
        download(pin) { url -> if (url.endsWith("pack.zip")) TalkVoiceDownload.Response(302, "/served.zip", null, ByteArrayInputStream(ByteArray(0))) else ok(pack) }.fetch().close()
        assertEquals("http://127.0.0.1:8765/served.zip", requested.last())
    }

    @Test
    fun aBadStatusAndANetworkFailureAreToldApart() {
        assertEquals(404, (fails(download { TalkVoiceDownload.Response(404, null, null, ByteArrayInputStream(ByteArray(0))) }) as TalkVoiceDownload.Problem.Status).code)
        assertTrue(fails(download { throw IOException("offline") }) is TalkVoiceDownload.Problem.Offline)
        val dropping = object : InputStream() {
            override fun read(): Int = throw IOException("reset")
            override fun read(buffer: ByteArray, offset: Int, length: Int): Int = throw IOException("reset")
        }
        assertTrue(fails(download { ok(pack, body = dropping) }) is TalkVoiceDownload.Problem.Offline)
        assertTrue(leftOver().isEmpty())
    }

    @Test
    fun tooLittleRoomFailsBeforeAnythingIsRequested() {
        val failure = fails(download(free = 1024) { ok(pack) })
        assertTrue(failure is TalkVoiceDownload.Problem.NoRoom)
        assertTrue(requested.isEmpty())
    }

    @Test
    fun aCancelledDownloadStopsAndLeavesNothing() {
        var reads = 0
        val slow = object : InputStream() {
            private val source = ByteArrayInputStream(pack)
            override fun read(): Int = source.read()
            override fun read(buffer: ByteArray, offset: Int, length: Int): Int = source.read(buffer, offset, minOf(length, 64)).also { reads++ }
        }
        val failure = fails(download { ok(pack, body = slow) }, isCancelled = { reads >= 3 })
        assertTrue(failure is CancellationException)
        assertTrue(leftOver().isEmpty())
    }

    @Test
    fun anArchiveThatIsntExactlyThePinnedEntriesIsRefused() {
        val good = contents.map { (path, text) -> path to text.toByteArray() }
        val hostile = listOf(
            "an extra entry" to good + ("extra.txt" to "x".toByteArray()),
            "a missing entry" to good.drop(1),
            "an entry out of the folder" to listOf("../config.json" to good[0].second) + good.drop(1),
            "an absolute entry" to listOf("/config.json" to good[0].second) + good.drop(1),
            "a folder in place of a file" to listOf("config.json/" to ByteArray(0)) + good.drop(1),
            "an entry of the wrong size" to listOf("config.json" to "{ }".toByteArray()) + good.drop(1),
            "an entry with other bytes" to listOf("config.json" to "[]".toByteArray()) + good.drop(1),
            "not a zip" to null,
        )
        for ((reason, entries) in hostile) {
            val bytes = entries?.let { zip(it) } ?: "not a zip at all".toByteArray()
            val failure = fails(download(pinOf(bytes)) { ok(bytes) })
            assertTrue("$reason: $failure", failure is TalkVoiceDownload.Problem.Archive)
            assertTrue(reason, leftOver().isEmpty())
            assertEquals(reason, null, TalkVoiceFolder.staged(store, pinned))
        }
    }

    @Test
    fun theSharedHostileStringsAsEntryNamesAreRefused() {
        val good = contents.map { (path, text) -> path to text.toByteArray() }
        val hostile = SharedHostileInputs.strings()
        assertTrue(hostile.isNotEmpty())
        for ((id, value) in hostile) {
            if (value.isEmpty() || SharedHostileInputs.hasLoneSurrogate(value)) continue
            val bytes = runCatching { zip(listOf(value to good[0].second) + good.drop(1)) }.getOrNull() ?: continue
            val failure = fails(download(pinOf(bytes)) { ok(bytes) })
            assertTrue("$id: $failure", failure is TalkVoiceDownload.Problem.Archive)
            assertTrue(id, leftOver().isEmpty())
        }
    }

    @Test
    fun aStoredArchiveIsReadAsWellAsADeflatedOne() {
        val stored = zip(contents.map { (path, text) -> path to text.toByteArray() }, stored = true)
        download(pinOf(stored)) { ok(stored) }.fetch().use { assertNotNull(TalkVoiceFolder.staged(store, pinned)) }
        assertFalse(scratch.listFiles().orEmpty().any { it.name.endsWith(".zip") })
    }

    @Test
    fun talkVoiceHttpRejectsUnsafeUrlsAndStreamsRealHttpWithRedirectAndStatusErrors() {
        for (bad in listOf("", "file:///etc/passwd", "ftp://voices.example/pack.zip", "https://user:pass@voices.example/pack.zip", "https:///nohost", "https://voices.example/\n", "http://voices.example:99999/pack.zip")) {
            assertTrue(bad, runCatching { TalkVoiceHttp.get(bad) }.isFailure)
        }
        val socket = ServerSocket(0, 50, InetAddress.getByName("127.0.0.1"))
        val server = thread(isDaemon = true) {
            while (!socket.isClosed) {
                val client = runCatching { socket.accept() }.getOrNull() ?: break
                thread(isDaemon = true) {
                    client.use { conn ->
                        val reader = BufferedReader(InputStreamReader(conn.getInputStream(), Charsets.ISO_8859_1))
                        val requestLine = reader.readLine() ?: return@use
                        while (reader.readLine()?.isNotEmpty() == true) Unit
                        val path = requestLine.split(' ').getOrNull(1).orEmpty()
                        val out = conn.getOutputStream()
                        when (path) {
                            "/start.zip" -> {
                                out.write("HTTP/1.1 302 Found\r\nLocation: /final.zip\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray(Charsets.ISO_8859_1))
                            }
                            "/final.zip" -> {
                                out.write("HTTP/1.1 200 OK\r\nContent-Length: ${pack.size}\r\nConnection: close\r\n\r\n".toByteArray(Charsets.ISO_8859_1))
                                out.write(pack)
                            }
                            else -> {
                                out.write("HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray(Charsets.ISO_8859_1))
                            }
                        }
                        out.flush()
                    }
                }
            }
        }
        try {
            val base = "http://127.0.0.1:${socket.localPort}"
            TalkVoiceDownload(store, scratch, TalkVoiceHttp, pinOf(pack, "$base/start.zip"), pinned) { Long.MAX_VALUE }
                .fetch()
                .use { assertEquals(it.folder, TalkVoiceFolder.staged(store, pinned)) }

            val store2 = File(root, "store-404")
            val failure = fails(TalkVoiceDownload(store2, scratch, TalkVoiceHttp, pinOf(pack, "$base/missing.zip"), pinned) { Long.MAX_VALUE })
            assertTrue(failure is TalkVoiceDownload.Problem.Status)
            assertEquals(404, (failure as TalkVoiceDownload.Problem.Status).code)
            assertTrue(scratch.listFiles().orEmpty().isEmpty())
        } finally {
            runCatching { socket.close() }
            server.join(5_000)
        }
    }

    @Test
    fun symlinksInScratchOrStoreAndUnsafePinsAreRefusedWithoutTouchingTargets() {
        val outside = File(root, "outside").apply { mkdirs() }
        val canary = File(outside, "canary.txt").apply { writeText("keep") }
        val symlinkScratch = File(root, "symlink-scratch").also { Files.createSymbolicLink(it.toPath(), outside.toPath()) }
        val scratchFailure = fails(TalkVoiceDownload(store, symlinkScratch, { requested += it; ok(pack) }, pinOf(pack), pinned) { Long.MAX_VALUE })
        assertTrue(scratchFailure is TalkVoiceDownload.Problem.Archive)
        assertTrue(requested.isEmpty())
        assertEquals("keep", canary.readText())

        val symlinkStore = File(root, "symlink-store").also { Files.createSymbolicLink(it.toPath(), outside.toPath()) }
        val storeFailure = fails(TalkVoiceDownload(symlinkStore, scratch, { requested += it; ok(pack) }, pinOf(pack), pinned) { Long.MAX_VALUE })
        assertTrue(storeFailure is TalkVoiceDownload.Problem.Archive)
        assertTrue(requested.isEmpty())
        assertEquals("keep", canary.readText())

        scratch.mkdirs()
        val abandonedLink = File(scratch, "voice-pack-link").toPath()
        Files.createSymbolicLink(abandonedLink, outside.toPath())
        TalkVoiceDownload.reclaimArchives(scratch)
        assertFalse(Files.isSymbolicLink(abandonedLink))
        assertEquals("keep", canary.readText())

        val badScheme = fails(download(pinOf(pack, "file:///tmp/pack.zip")) { ok(pack) })
        assertTrue(badScheme is TalkVoiceDownload.Problem.Redirects)
        assertTrue(requested.isEmpty())

        val badPathPin = fails(TalkVoiceDownload(store, scratch, { requested += it; ok(pack) }, pinOf(pack), listOf(TalkVoiceFolder.Pinned("../evil.json", 2, sha256("{}".toByteArray())))) { Long.MAX_VALUE })
        assertTrue(badPathPin is TalkVoiceDownload.Problem.Archive)
        assertTrue(requested.isEmpty())
    }

    @Test
    fun cleanRecoveryAfterAbortedCorruptedAndTamperedDownloads() {
        assertTrue(fails(download {
            ok(pack, body = object : InputStream() {
                override fun read(): Int = throw IOException("reset")
                override fun read(buffer: ByteArray, offset: Int, length: Int): Int = throw IOException("reset")
            })
        }) is TalkVoiceDownload.Problem.Offline)
        assertTrue(leftOver().isEmpty())
        assertTrue(scratch.listFiles().orEmpty().isEmpty())

        var cancelUnpack = false
        val slowEntry = object : InputStream() {
            private val source = ByteArrayInputStream(pack)
            override fun read(): Int = source.read()
            override fun read(buffer: ByteArray, offset: Int, length: Int): Int = source.read(buffer, offset, length)
        }
        assertTrue(fails(download {
            cancelUnpack = true
            ok(pack, body = slowEntry)
        }, isCancelled = { cancelUnpack && store.listFiles().orEmpty().any { it.name.startsWith("incoming-") } }) is CancellationException)
        assertTrue(leftOver().isEmpty())
        assertTrue(scratch.listFiles().orEmpty().isEmpty())
        assertNull(TalkVoiceFolder.staged(store, pinned))

        val corrupt = pack.copyOf().also { it[it.size / 2] = (it[it.size / 2].toInt() xor 1).toByte() }
        assertTrue(fails(download { ok(corrupt) }) is TalkVoiceDownload.Problem.WrongHash)
        assertTrue(leftOver().isEmpty())
        assertTrue(scratch.listFiles().orEmpty().isEmpty())

        val firstFolder = download { ok(pack) }.fetch().use { it.folder }
        assertEquals(firstFolder, TalkVoiceFolder.staged(store, pinned))

        File(firstFolder, "model.q8.gguf").writeBytes("x".repeat(contents.getValue("model.q8.gguf").length).toByteArray())
        assertNull(TalkVoiceFolder.staged(store, pinned))
        assertFalse(firstFolder.exists())

        val recoveredFolder = download { ok(pack) }.fetch().use { it.folder }
        assertEquals(recoveredFolder, TalkVoiceFolder.staged(store, pinned))
    }

    @Test
    fun concurrentFetchesShareOneDownloadRecoverFromFailureAndIgnoreReclaim() {
        val requests = AtomicInteger(0)
        val firstDownloading = CountDownLatch(1)
        val letFirstFinish = CountDownLatch(1)
        val results = arrayOfNulls<Result<Pair<File, Boolean>>>(2)
        val first = thread {
            results[0] = runCatching {
                TalkVoiceDownload(store, scratch, {
                    requests.incrementAndGet()
                    firstDownloading.countDown()
                    assertTrue(letFirstFinish.await(30, TimeUnit.SECONDS))
                    ok(pack)
                }, pinOf(pack), pinned) { Long.MAX_VALUE }.fetch().use { it.folder to it.copied }
            }
        }
        assertTrue(firstDownloading.await(30, TimeUnit.SECONDS))
        TalkVoiceDownload.reclaimArchives(scratch)
        assertEquals("active temp directory is protected from reclaim", 1, scratch.listFiles().orEmpty().size)

        val second = thread {
            results[1] = runCatching {
                TalkVoiceDownload(store, scratch, {
                    requests.incrementAndGet()
                    ok(pack)
                }, pinOf(pack), pinned) { Long.MAX_VALUE }.fetch().use { it.folder to it.copied }
            }
        }
        val cancelledResult = AtomicReference<Result<TalkVoiceFolder.Lease>>()
        val cancelledWaiter = thread {
            cancelledResult.set(runCatching {
                TalkVoiceDownload(store, scratch, {
                    requests.incrementAndGet()
                    ok(pack)
                }, pinOf(pack), pinned) { Long.MAX_VALUE }.fetch(isCancelled = { true })
            })
        }
        cancelledWaiter.join(30_000)
        assertTrue(cancelledResult.get().exceptionOrNull() is CancellationException)

        letFirstFinish.countDown()
        first.join(30_000)
        second.join(30_000)
        val r0 = results[0]!!.getOrThrow()
        val r1 = results[1]!!.getOrThrow()
        assertEquals(r0.first, r1.first)
        assertTrue(r0.second)
        assertFalse(r1.second)
        assertEquals(1, requests.get())
        assertTrue(scratch.listFiles().orEmpty().isEmpty())

        val store2 = File(root, "store-concurrent-recovery")
        val failLatch = CountDownLatch(1)
        val releaseFail = CountDownLatch(1)
        val recoveryResults = arrayOfNulls<Result<Boolean>>(2)
        val failing = thread {
            recoveryResults[0] = runCatching {
                TalkVoiceDownload(store2, scratch, {
                    failLatch.countDown()
                    assertTrue(releaseFail.await(30, TimeUnit.SECONDS))
                    throw IOException("offline")
                }, pinOf(pack), pinned) { Long.MAX_VALUE }.fetch().use { it.copied }
            }
        }
        assertTrue(failLatch.await(30, TimeUnit.SECONDS))
        val recovering = thread {
            recoveryResults[1] = runCatching {
                TalkVoiceDownload(store2, scratch, { ok(pack) }, pinOf(pack), pinned) { Long.MAX_VALUE }.fetch().use { it.copied }
            }
        }
        releaseFail.countDown()
        failing.join(30_000)
        recovering.join(30_000)
        assertTrue(recoveryResults[0]!!.exceptionOrNull() is TalkVoiceDownload.Problem.Offline)
        assertEquals(true, recoveryResults[1]!!.getOrThrow())
        assertNotNull(TalkVoiceFolder.staged(store2, pinned))
        assertTrue(scratch.listFiles().orEmpty().isEmpty())
    }

    private fun sha256(bytes: ByteArray) = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
}
