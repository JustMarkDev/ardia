package com.ardia.android.ui

import androidx.compose.ui.graphics.ImageBitmap
import com.ardia.android.core.CoreStore
import com.ardia.android.core.ExpoDatabase
import com.ardia.android.core.ExpoUpgradeReport
import com.ardia.design.FaviconAnswer
import com.ardia.design.FaviconPixels
import com.ardia.design.HttpFaviconFetcher
import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.Transition
import com.ardia.mobile.VisitInput
import java.io.File
import java.io.IOException
import java.lang.reflect.Proxy
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketAddress
import java.net.UnknownHostException
import java.nio.file.Files
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.CountDownLatch
import java.util.concurrent.LinkedBlockingQueue
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger
import javax.net.SocketFactory
import kotlin.concurrent.thread
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import okhttp3.Cache
import okhttp3.Dns
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class PageImageFetchTest {
    private val icon = "icon bytes".toByteArray()
    private val web = LoopbackWeb()

    @After
    fun close() = web.close()

    private fun answer(url: String, cache: Cache? = null): FaviconAnswer =
        runBlocking { HttpFaviconFetcher(names = web.names, sockets = web.sockets, timeoutMillis = 3_000, cache = cache).answer(url) }

    @Test
    fun aPublicIconLoads() {
        web.serve("icons.example/a.png", icon)
        assertArrayEquals(icon, (answer("http://icons.example/a.png") as FaviconAnswer.Found).bytes)
    }

    @Test
    fun aPublicRedirectBetweenPublicHostsLoads() {
        web.redirect("icons.example/moved.png", "http://cdn.example/a.png")
        web.serve("cdn.example/a.png", icon)
        assertArrayEquals(icon, (answer("http://icons.example/moved.png") as FaviconAnswer.Found).bytes)
    }

    @Test
    fun localAddressesAreNeverRequestedInAnySpelling() {
        val hosts = listOf(
            "127.0.0.1", "127.1", "2130706433", "0x7f000001", "0177.0.0.1", "010.0.0.1", "0.0.0.0",
            "10.0.0.5", "172.16.0.1", "192.168.1.1", "100.64.0.1", "169.254.169.254",
            "[::]", "[::1]", "[fe80::1]", "[fd00::1]", "[fd00:ec2::254]",
            "[::ffff:127.0.0.1]", "[::ffff:192.168.1.1]", "[::ffff:a9fe:a9fe]", "[64:ff9b::a00:5]", "[2002:c0a8:101::]",
            "localhost", "router", "printer.local", "nas.lan", "metadata.google.internal",
        )
        for (host in hosts) for (scheme in listOf("http", "https")) {
            assertTrue("$scheme://$host", answer("$scheme://$host/favicon.ico") !is FaviconAnswer.Found)
        }
        assertEquals(emptyList<String>(), web.requested)
        assertEquals(0, web.connections.get())
    }

    @Test
    fun aRedirectToALocalAddressStopsBeforeTheSecondRequest() {
        val targets = listOf("http://192.168.1.1/a", "http://169.254.169.254/a", "http://[::1]/a", "http://[::ffff:10.0.0.5]/a", "http://localhost/a", "http://private.example/a", "file:///etc/hosts")
        for ((index, target) in targets.withIndex()) {
            web.redirect("icons.example/$index", target)
            assertTrue(target, answer("http://icons.example/$index") !is FaviconAnswer.Found)
        }
        assertEquals(targets.indices.map { "icons.example/$it" }, web.requested)
    }

    @Test
    fun aNameWithAnyLocalAnswerIsRefused() {
        for (host in listOf("private.example", "mixed.example", "mapped.example", "unique-local.example")) {
            assertEquals(host, FaviconAnswer.Unreachable, answer("http://$host/a.png"))
        }
        assertEquals(0, web.connections.get())
    }

    @Test
    fun aNameWhoseAnswerTurnsLocalIsCheckedOnEveryConnection() {
        web.serve("turning.example/a.png", icon)
        assertTrue(answer("http://turning.example/a.png") is FaviconAnswer.Found)
        assertEquals(FaviconAnswer.Unreachable, answer("http://turning.example/a.png"))
        assertEquals(1, web.connections.get())
    }

    @Test
    fun anOversizedImageIsDroppedWithAndWithoutADeclaredLength() {
        val limit = HttpFaviconFetcher.MAX_BYTES
        web.serve("icons.example/most", ByteArray(limit))
        web.serve("icons.example/declared", ByteArray(limit + 1))
        web.serve("icons.example/streamed", ByteArray(limit + 1), declaresLength = false)
        assertEquals(limit, (answer("http://icons.example/most") as FaviconAnswer.Found).bytes.size)
        assertEquals(FaviconAnswer.Gone, answer("http://icons.example/declared"))
        assertEquals(FaviconAnswer.Gone, answer("http://icons.example/streamed"))
    }

    @Test
    fun anOversizedImageIsCutOffBeforeTheCacheCanStoreTheRest() {
        val folder = Files.createTempDirectory("icons").toFile()
        try {
            Cache(folder, 64L shl 20).use { cache ->
                for (declaresLength in listOf(true, false)) {
                    web.serve("icons.example/huge", ByteArray(HUGE), declaresLength = declaresLength)
                    assertEquals(FaviconAnswer.Gone, answer("http://icons.example/huge", cache))
                    assertEquals("declared $declaresLength", 0, cache.writeSuccessCount())
                    assertFalse(cache.urls().hasNext())
                    assertTrue("declared $declaresLength", web.sent.poll(5, TimeUnit.SECONDS)!! < HUGE)
                }
            }
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun hugeDimensionsAreRefusedBeforeDecoding() {
        assertNotNull(FaviconPixels.sampleFor(FaviconPixels.MAXIMUM_SIDE, FaviconPixels.MAXIMUM_SIDE, 96))
        for ((width, height) in listOf(FaviconPixels.MAXIMUM_SIDE + 1 to 16, 16 to FaviconPixels.MAXIMUM_SIDE + 1, Int.MAX_VALUE to Int.MAX_VALUE, -1 to -1, 0 to 0)) {
            assertNull("$width x $height", FaviconPixels.sampleFor(width, height, 96))
        }
        for (side in listOf(8, 96, 97, 191, 192, 500, 4096)) {
            val sample = FaviconPixels.sampleFor(side, side, 96)!!
            assertTrue("$side", side / sample < 192)
        }
    }

    @Test
    fun aMissingIconIsToldApartFromAnUnreachableOne() {
        web.serve("icons.example/broken", icon, status = "503 Unavailable")
        assertEquals(FaviconAnswer.Gone, answer("http://icons.example/none"))
        assertEquals(FaviconAnswer.Unreachable, answer("http://icons.example/broken"))
        for (status in listOf(408, 425, 429, 500, 502, 503, 504)) {
            web.serve("icons.example/$status", icon, status = "$status Later")
            assertEquals("$status", FaviconAnswer.Unreachable, answer("http://icons.example/$status"))
        }
        assertEquals(FaviconAnswer.Unreachable, answer("http://unknown.example/a.png"))
    }

    @Test
    fun onlyAFetcherGivenACacheKeepsAnything() {
        val folder = Files.createTempDirectory("icons").toFile()
        try {
            Cache(folder, 1L shl 20).use { cache ->
                web.serve("icons.example/a.png", icon)
                answer("http://icons.example/a.png")
                assertEquals(0, cache.writeSuccessCount())
                repeat(2) { answer("http://icons.example/a.png", cache) }
                assertEquals(1, cache.writeSuccessCount())
                assertEquals(1, cache.hitCount())
                answer("http://icons.example/a.png")
                assertEquals(3, web.requested.size)
            }
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun onlyListedIconsAndWhatTheyRedirectToStayStored() {
        val redirects = listOf(
            "301 Moved Permanently",
            "301 Moved Permanently\r\nCache-Control: public, max-age=0, must-revalidate",
            "301 Moved Permanently\r\nCache-Control: no-store",
            "302 Found",
            "302 Found\r\nCache-Control: no-cache",
            "302 Found\r\nCache-Control: max-age=600",
            "307 Temporary Redirect",
        )
        for (status in redirects) {
            val folder = Files.createTempDirectory("icons").toFile()
            try {
                Cache(folder, 1L shl 20).use { cache ->
                    for (name in listOf("listed", "gone")) {
                        web.redirect("icons.example/$name.png", "//cdn.example/$name.png", status)
                        web.serve("cdn.example/$name.png", icon)
                        answer("http://icons.example/$name.png", cache)
                    }
                    val asked = web.requested.toList()
                    val fetcher = HttpFaviconFetcher(names = web.names, sockets = web.sockets, cache = cache)
                    runBlocking { fetcher.dropStored(setOf("http://ICONS.example/listed.png", "http://icons.example/never-stored.png", "not an address")) }
                    assertEquals(status, setOf("http://icons.example/listed.png", "http://cdn.example/listed.png"), cache.urls().asSequence().toSet())
                    assertEquals("the sweep asks no site", asked, web.requested)
                }
            } finally {
                folder.deleteRecursively()
            }
        }
    }

    @Test
    fun aRedirectWithALifetimeLoadsAgainWithoutAsking() {
        val folder = Files.createTempDirectory("icons").toFile()
        try {
            Cache(folder, 1L shl 20).use { cache ->
                web.redirect("icons.example/a.png", "//cdn.example/a.png", "302 Found\r\nCache-Control: max-age=600")
                web.serve("cdn.example/a.png", icon)
                repeat(2) { assertArrayEquals(icon, (answer("http://icons.example/a.png", cache) as FaviconAnswer.Found).bytes) }
                assertEquals(listOf("icons.example/a.png", "cdn.example/a.png"), web.requested.toList())
            }
        } finally {
            folder.deleteRecursively()
        }
    }

    @Test
    fun privateAndRegularImagesNeverShareACache() {
        val source = File("src/main/kotlin/com/ardia/android/ui/Pieces.kt").readText().substringAfter("object FaviconCache {").substringBefore("\n}\n")
        assertTrue("private val privately = PageImageCache { HttpFaviconFetcher() }" in source)
        assertTrue("if (isPrivate) privately else regular" in source)
        val ends = File("src/main/kotlin/com/ardia/android/browse/Browser.kt").readText().substringAfter("private fun clearPrivateSession() {").substringBefore("\n    }")
        assertTrue("FaviconCache.privateBrowsingEnded()" in ends)
    }

    @Test
    fun onlyKnownServicesUseAnUncheckedHttpClient() {
        val fixedServices = setOf("chatgpt/ChatGPTHttp.kt", "telemetry/NativeTelemetry.kt", "ui/SearchSheet.kt", "update/ReleaseFetch.kt")
        val root = File("src/main/kotlin/com/ardia/android")
        val clients = Regex("""\bSystemTrust\.(?:client|open)\(|\bOkHttpClient\b|\bopenConnection\(|\bopenStream\(|\bHttpURLConnection\b""")
        val users = root.walkTopDown().filter { it.extension == "kt" && clients.containsMatchIn(it.readText()) }.map { it.relativeTo(root).invariantSeparatorsPath }.toSet()
        assertEquals("page-chosen addresses go through ResearchFetch or HttpFaviconFetcher", fixedServices, users)
    }
}

class PageImageCacheTest {
    private val url = "http://icons.example/a.png"
    private val icon = "icon bytes".toByteArray()
    private val image = Proxy.newProxyInstance(ImageBitmap::class.java.classLoader, arrayOf(ImageBitmap::class.java)) { _, _, _ -> null } as ImageBitmap
    private val web = LoopbackWeb()
    private val decoded = AtomicInteger()
    private var whileDecoding = {}
    private val cache = PageImageCache({ _, _ -> image.also { decoded.incrementAndGet(); whileDecoding() } }) {
        HttpFaviconFetcher(names = web.names, sockets = web.sockets, timeoutMillis = 30_000)
    }

    @After
    fun close() = web.close()

    @Test
    fun aLoadDeliversItsImage() = runBlocking {
        web.serve("icons.example/a.png", icon)
        assertSame(image, cache.load(url, 96))
    }

    @Test
    fun endingIncognitoDuringARequestStopsIt() = runBlocking {
        web.serve("icons.example/a.png", icon)
        val answers = web.hold("icons.example/a.png")
        val loads = List(3) { async(Dispatchers.IO, CoroutineStart.UNDISPATCHED) { cache.load(url, 96) } }
        assertTrue(answers.arrived.await(5, TimeUnit.SECONDS))
        cache.forget()
        withTimeout(5_000) { for (load in loads) assertNull(load.await()) }
        answers.release.countDown()
        assertEquals(listOf("icons.example/a.png"), web.requested)
        assertEquals(0, decoded.get())
    }

    @Test
    fun endingIncognitoBeforeARedirectArrivesNeverFollowsIt() = runBlocking {
        web.redirect("icons.example/a.png", "http://cdn.example/a.png")
        web.serve("cdn.example/a.png", icon)
        val answers = web.hold("icons.example/a.png")
        val load = async(Dispatchers.IO) { cache.load(url, 96) }
        assertTrue(answers.arrived.await(5, TimeUnit.SECONDS))
        cache.forget()
        answers.release.countDown()
        withTimeout(5_000) { assertNull(load.await()) }
        assertEquals(listOf("icons.example/a.png"), web.requested)
        assertEquals(0, decoded.get())
    }

    @Test
    fun endingIncognitoWhileARedirectIsResolvedNeverConnects() = runBlocking {
        web.redirect("icons.example/a.png", "http://cdn.example/a.png")
        web.serve("cdn.example/a.png", icon)
        web.beforeLookup = { host -> if (host == "cdn.example") cache.forget() }
        withTimeout(5_000) { assertNull(cache.load(url, 96)) }
        assertEquals(listOf("icons.example/a.png"), web.requested)
        assertEquals(1, web.connections.get())
        assertEquals(0, decoded.get())
    }

    @Test
    fun anImageDecodedAsIncognitoEndsIsNotDelivered() = runBlocking {
        web.serve("icons.example/a.png", icon)
        whileDecoding = cache::forget
        assertNull(withTimeout(5_000) { cache.load(url, 96) })
        whileDecoding = {}
        assertSame(image, cache.load(url, 96))
    }

    @Test
    fun aDeletedVisitDropsItsStoredIcon() = runBlocking {
        val folder = Files.createTempDirectory("icons").toFile()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val core = Core.open(CoreConfig(dataDir = folder.resolve("core").apply { mkdirs() }.path, appGroupDir = null, legacyExpoDb = null, workerThreads = 2u, checkIntegrity = false))
        try {
            Cache(folder.resolve("favicons"), 1L shl 20).use { stored ->
                val store = CoreStore(core, scope, ExpoUpgradeReport(ExpoDatabase.NoExpoData, 0, 0))
                val icons = PageImageCache({ _, _ -> image }) { HttpFaviconFetcher(names = web.names, sockets = web.sockets, timeoutMillis = 30_000, cache = stored) }
                suspend fun keepsOnly(vararg hosts: String) = withTimeout(10_000) {
                    while (stored.urls().asSequence().toSet() != hosts.mapTo(HashSet()) { "http://$it/favicon.ico" }) delay(10)
                }
                val visits = listOf("icons.example", "cdn.example").associateWith { host ->
                    web.serve("$host/favicon.ico", icon)
                    assertSame(image, icons.load("http://$host/favicon.ico", 96))
                    store.history.recordVisit(VisitInput("http://$host/page", "", Transition.LINK, null, 1L, isPrivate = false))!!.id
                }
                store.start()
                val sweeps = AtomicInteger()
                scope.launch { icons.followDeletes(store.unlistedIconsRevision) { store.history.listedIcons(emptyList(), emptyList()).also { sweeps.incrementAndGet() } } }
                withTimeout(10_000) { while (sweeps.get() == 0) delay(10) }
                keepsOnly("icons.example", "cdn.example")
                store.history.deleteVisits(listOf(visits.getValue("icons.example")))
                keepsOnly("cdn.example")
                store.history.clear()
                keepsOnly()
            }
        } finally {
            scope.cancel()
            core.shutdown()
            folder.deleteRecursively()
        }
    }

    @Test
    fun anIconStillLoadingIsStoredOnlyWhenListed() = runBlocking {
        val folder = Files.createTempDirectory("icons").toFile()
        try {
            Cache(folder, 1L shl 20).use { stored ->
                val icons = PageImageCache({ _, _ -> image }) { HttpFaviconFetcher(names = web.names, sockets = web.sockets, timeoutMillis = 30_000, cache = stored) }
                val held = listOf("listed", "gone", "opened").associateWith { name ->
                    web.serve("icons.example/$name", icon)
                    web.hold("icons.example/$name")
                }
                fun loading(name: String) = async(Dispatchers.IO, CoroutineStart.UNDISPATCHED) { icons.load("http://icons.example/$name", 96) }
                    .also { assertTrue(held.getValue(name).arrived.await(5, TimeUnit.SECONDS)) }
                val listed = loading("listed")
                val gone = loading("gone")
                var opened: Deferred<ImageBitmap?>? = null
                withTimeout(5_000) {
                    icons.dropUnlisted {
                        opened = loading("opened")
                        setOf("http://icons.example/listed")
                    }
                }
                for (request in held.values) request.release.countDown()
                withTimeout(5_000) {
                    assertSame(image, listed.await())
                    assertNull(gone.await())
                    assertSame(image, opened?.await())
                }
                assertFalse("http://icons.example/gone" in stored.urls().asSequence())
                assertTrue("http://icons.example/listed" in stored.urls().asSequence())
                assertSame("a site visited again asks again", image, icons.load("http://icons.example/gone", 96))
            }
        } finally {
            folder.deleteRecursively()
        }
    }

    private val artwork = ArtworkCache {
        PageImageCache({ _, _ -> image.also { decoded.incrementAndGet() } }) { HttpFaviconFetcher(names = web.names, sockets = web.sockets, timeoutMillis = 30_000) }
    }

    @Test
    fun incognitoArtworkIsForgottenWithItsSessionAndNeverSharedWithRegularTabs() = runBlocking {
        val missing = "http://icons.example/none"
        fun asked() = web.requested.count { it == "icons.example/none" }
        repeat(2) { assertNull(artwork.load(missing, 96, isPrivate = true)) }
        assertEquals("Incognito remembers within its session", 1, asked())
        assertNull(artwork.load(missing, 96, isPrivate = false))
        assertEquals("a regular tab learns nothing from it", 2, asked())
        artwork.privateBrowsingEnded()
        assertNull(artwork.load(missing, 96, isPrivate = true))
        assertEquals("a new session starts empty", 3, asked())
        assertNull(artwork.load(missing, 96, isPrivate = false))
        assertEquals("regular tabs keep theirs", 3, asked())
    }

    @Test
    fun endingIncognitoStopsItsArtworkAndLeavesRegularArtworkLoading() = runBlocking {
        for (name in listOf("private.png", "regular.png")) web.serve("icons.example/$name", icon)
        val held = listOf("private.png", "regular.png").associateWith { web.hold("icons.example/$it") }
        val incognito = async(Dispatchers.IO, CoroutineStart.UNDISPATCHED) { artwork.load("http://icons.example/private.png", 96, isPrivate = true) }
        val regular = async(Dispatchers.IO, CoroutineStart.UNDISPATCHED) { artwork.load("http://icons.example/regular.png", 96, isPrivate = false) }
        for (request in held.values) assertTrue(request.arrived.await(5, TimeUnit.SECONDS))
        artwork.privateBrowsingEnded()
        withTimeout(5_000) { assertNull(incognito.await()) }
        for (request in held.values) request.release.countDown()
        withTimeout(5_000) { assertSame(image, regular.await()) }
        assertEquals(1, decoded.get())
    }

    @Test
    fun endingIncognitoReachesTheMiniPlayersArtwork() {
        val source = File("src/main/kotlin/com/ardia/android/ui/Pieces.kt").readText().substringAfter("object FaviconCache {").substringBefore("\n}\n")
        assertTrue("artwork.privateBrowsingEnded()" in source.substringAfter("fun privateBrowsingEnded()").substringBefore("suspend fun clear"))
    }

    @Test
    fun aTemporaryRefusalIsAskedAgainAndAMissingIconIsNot() = runBlocking {
        for (status in listOf("408 Request Timeout", "429 Too Many Requests", "503 Service Unavailable")) {
            web.serve("icons.example/a.png", icon, status = status)
            assertNull(status, cache.load(url, 96))
            web.serve("icons.example/a.png", icon)
            assertSame(status, image, cache.load(url, 96))
        }
        assertNull(cache.load("http://icons.example/none", 96))
        web.serve("icons.example/none", icon)
        assertNull(cache.load("http://icons.example/none", 48))
        assertEquals(1, web.requested.count { it == "icons.example/none" })
        cache.forget()
        assertSame(image, cache.load("http://icons.example/none", 96))
    }
}

private const val HUGE = 32 shl 20

private class LoopbackWeb : AutoCloseable {
    class Held {
        val arrived = CountDownLatch(1)
        val release = CountDownLatch(1)
    }

    private val held = ConcurrentHashMap<String, Held>()
    val sent = LinkedBlockingQueue<Int>()

    @Volatile
    var beforeLookup: (String) -> Unit = {}

    fun hold(address: String): Held = Held().also { held[address] = it }

    private val server = ServerSocket(0, 50, InetAddress.getLoopbackAddress())
    private val replies = ConcurrentHashMap<String, ByteArray>()
    private val turns = AtomicInteger()
    val requested = CopyOnWriteArrayList<String>()
    val connections = AtomicInteger()

    val names = object : Dns {
        override fun lookup(hostname: String): List<InetAddress> = when (hostname.also(beforeLookup)) {
            "icons.example", "cdn.example" -> listOf(public)
            "private.example" -> listOf(InetAddress.getByName("10.0.0.5"))
            "mixed.example" -> listOf(public, InetAddress.getByName("127.0.0.1"))
            "mapped.example" -> listOf(InetAddress.getByName("::ffff:192.168.1.1"))
            "unique-local.example" -> listOf(InetAddress.getByName("fd00::1"))
            "turning.example" -> listOf(if (turns.getAndIncrement() == 0) public else InetAddress.getByName("192.168.1.1"))
            else -> throw UnknownHostException(hostname)
        }
    }

    val sockets = object : SocketFactory() {
        override fun createSocket(): Socket = object : Socket() {
            override fun connect(endpoint: SocketAddress, timeout: Int) {
                connections.incrementAndGet()
                super.connect(InetSocketAddress(InetAddress.getLoopbackAddress(), server.localPort), timeout)
            }
        }

        override fun createSocket(host: String, port: Int): Socket = throw UnsupportedOperationException()
        override fun createSocket(host: String, port: Int, localHost: InetAddress, localPort: Int): Socket = throw UnsupportedOperationException()
        override fun createSocket(host: InetAddress, port: Int): Socket = throw UnsupportedOperationException()
        override fun createSocket(address: InetAddress, port: Int, localAddress: InetAddress, localPort: Int): Socket = throw UnsupportedOperationException()
    }

    init {
        thread(isDaemon = true) {
            while (!server.isClosed) {
                val socket = runCatching { server.accept() }.getOrNull() ?: break
                thread(isDaemon = true) { runCatching { answer(socket) } }
            }
        }
    }

    fun serve(address: String, body: ByteArray, status: String = "200 OK", declaresLength: Boolean = true) {
        val length = if (declaresLength) "Content-Length: ${body.size}\r\n" else ""
        replies[address] = "HTTP/1.1 $status\r\nCache-Control: max-age=600\r\n${length}Connection: close\r\n\r\n".toByteArray() + body
    }

    fun redirect(address: String, location: String, status: String = "302 Found") {
        replies[address] = "HTTP/1.1 $status\r\nLocation: $location\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray()
    }

    private fun answer(socket: Socket) = socket.use {
        val reader = it.getInputStream().bufferedReader()
        val path = reader.readLine().split(' ')[1]
        val headers = generateSequence { reader.readLine()?.takeIf(String::isNotEmpty) }.toList()
        val address = headers.first { line -> line.startsWith("Host:", ignoreCase = true) }.substringAfter(':').trim() + path
        requested += address
        held[address]?.run {
            arrived.countDown()
            release.await(20, TimeUnit.SECONDS)
        }
        val reply = replies[address] ?: "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".toByteArray()
        var written = 0
        try {
            while (written < reply.size) {
                val part = minOf(16_384, reply.size - written)
                it.getOutputStream().write(reply, written, part)
                written += part
            }
        } finally {
            sent += written
        }
    }

    override fun close() {
        try {
            server.close()
        } catch (_: IOException) {
        }
    }

    private companion object {
        val public: InetAddress = InetAddress.getByAddress(byteArrayOf(93, 184.toByte(), 216.toByte(), 34))
    }
}
