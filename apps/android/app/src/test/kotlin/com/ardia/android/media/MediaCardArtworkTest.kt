package com.ardia.android.media

import androidx.compose.ui.graphics.ImageBitmap
import com.ardia.android.testing.HttpsSite
import com.ardia.android.ui.PageImageCache
import com.ardia.browser.SystemTrust
import com.ardia.design.HttpFaviconFetcher
import java.io.File
import java.lang.reflect.Proxy
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.SocketAddress
import java.util.concurrent.atomic.AtomicInteger
import javax.net.SocketFactory
import kotlin.concurrent.thread
import kotlinx.coroutines.runBlocking
import okhttp3.Dns
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

class MediaCardArtworkTest {
    private val sources = listOf(File("src/main/kotlin"), File("../../../packages/phone/android/src/main/java"))
        .flatMap { root -> root.walkTopDown().filter { it.extension == "kt" } }
        .associate { it.name to it.readText() }

    @Test
    fun everyMediaSessionLoadsArtworkThroughArdia() {
        val sessions = sources.values.flatMap { text -> text.lines().filter { "MediaSession.Builder(" in it } }
        assertTrue(sessions.isNotEmpty())
        for (line in sessions) assertTrue(line, ".setBitmapLoader(CacheBitmapLoader(artwork))" in line)
        assertEquals(emptyList<String>(), sources.filterValues { "DataSourceBitmapLoader" in it || "SimpleBitmapLoader" in it }.keys.toList())
    }

    @Test
    fun theCardUsesTheCheckedFetcher() {
        assertTrue("PageMediaArtwork { url -> PageMediaSessionHub.artwork(url) }" in sources.getValue("PageMediaSessionService.kt"))
        val playing = sources.getValue("NowPlaying.kt")
        assertTrue("private val artwork = HttpFaviconFetcher(httpsOnly = true)" in playing)
        assertTrue("PageMediaSessionHub.artwork = { url -> artwork.fetch(url)" in playing)
    }

    @Test
    fun theMiniPlayerLoadsArtworkOverHttpsOnly() {
        assertTrue("PageImageCache { HttpFaviconFetcher(httpsOnly = true) }" in sources.getValue("Pieces.kt").substringAfter("class ArtworkCache(").substringBefore("\n}\n"))
        val player = sources.getValue("MiniPlayer.kt")
        assertTrue("FaviconCache.cachedArtwork(it, longestSide, isPrivate)" in player && "FaviconCache.loadArtwork(art, longestSide, isPrivate)" in player)
        assertFalse(Regex("""FaviconCache\.(?:load|cached)\(""").containsMatchIn(player))
    }

    @Test
    fun artworkNeverLeavesHttps() {
        val plainRequests = AtomicInteger()
        val plain = ServerSocket(0, 50, InetAddress.getLoopbackAddress())
        val secure = HttpsSite("art.example") { path ->
            when (path) {
                "/downgraded" -> "302 Found\r\nLocation: http://art.example/plain\r\nContent-Length: 0"
                "/moved" -> "302 Found\r\nLocation: https://art.example/image\r\nContent-Length: 0"
                else -> "200 OK\r\nContent-Length: 6\n\nsecure"
            }
        }
        thread(isDaemon = true) {
            while (!plain.isClosed) runCatching {
                plain.accept().use {
                    plainRequests.incrementAndGet()
                    val reader = it.getInputStream().bufferedReader()
                    while (reader.readLine().orEmpty().isNotEmpty()) Unit
                    it.getOutputStream().write("HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nplain".toByteArray())
                }
            }
        }
        val names = object : Dns {
            override fun lookup(hostname: String) = listOf(InetAddress.getByAddress(hostname, byteArrayOf(93, 184.toByte(), 216.toByte(), 34)))
        }
        val sockets = object : SocketFactory() {
            override fun createSocket(): Socket = object : Socket() {
                override fun connect(endpoint: SocketAddress, timeout: Int) =
                    super.connect(InetSocketAddress(InetAddress.getLoopbackAddress(), if ((endpoint as InetSocketAddress).port == 443) secure.port else plain.localPort), timeout)
            }
            override fun createSocket(host: String, port: Int): Socket = throw UnsupportedOperationException()
            override fun createSocket(host: String, port: Int, localHost: InetAddress, localPort: Int): Socket = throw UnsupportedOperationException()
            override fun createSocket(host: InetAddress, port: Int): Socket = throw UnsupportedOperationException()
            override fun createSocket(address: InetAddress, port: Int, localAddress: InetAddress, localPort: Int): Socket = throw UnsupportedOperationException()
        }
        val trust = SystemTrust { secure.authorities("system:0" to "person") }
        fun fetcher(httpsOnly: Boolean) = HttpFaviconFetcher(names = names, sockets = sockets, httpsOnly = httpsOnly, builder = trust::client)
        fun fetched(httpsOnly: Boolean, address: String): String? = runBlocking { fetcher(httpsOnly).fetch(address)?.decodeToString() }
        val image = Proxy.newProxyInstance(ImageBitmap::class.java.classLoader, arrayOf(ImageBitmap::class.java)) { _, _, _ -> null } as ImageBitmap
        val player = PageImageCache({ _, _ -> image }) { fetcher(httpsOnly = true) }
        plain.use {
            secure.use {
                assertEquals("secure", fetched(httpsOnly = true, "https://art.example/moved"))
                assertNull(fetched(httpsOnly = true, "https://art.example/downgraded"))
                assertNull(fetched(httpsOnly = true, "http://art.example/plain"))
                assertSame(image, runBlocking { player.load("https://art.example/moved", 96) })
                assertNull(runBlocking { player.load("https://art.example/downgraded", 96) })
                assertEquals(0, plainRequests.get())
                assertEquals("favicons keep following", "plain", fetched(httpsOnly = false, "https://art.example/downgraded"))
            }
        }
    }
}
