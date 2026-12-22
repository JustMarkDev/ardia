package com.ardia.design

import android.graphics.Bitmap
import android.graphics.BitmapFactory
import com.ardia.browser.SystemTrust
import com.ardia.research.ResearchAddressPolicy
import com.ardia.research.ResearchDns
import com.ardia.research.ResearchFetch
import com.ardia.research.ResponseTooLarge
import java.io.ByteArrayOutputStream
import javax.net.SocketFactory
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.Cache
import okhttp3.Dns
import okhttp3.HttpUrl
import okhttp3.HttpUrl.Companion.toHttpUrlOrNull
import okhttp3.Interceptor
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.Response

enum class FaviconTone {
    Opaque,
    DarkOnClear,
    LightOnClear,
    Mixed,
    Blank,
    ;

    companion object {
        const val SAMPLE_SIDE = 16

        fun measure(argb: IntArray): FaviconTone {
            if (argb.isEmpty()) return Mixed
            var covered = 0
            var luminance = 0.0
            for (pixel in argb) {
                val alpha = ((pixel ushr 24) and 0xFF) / 255.0
                if (alpha <= 0.5) continue
                covered += 1
                val red = ((pixel shr 16) and 0xFF) / 255.0
                val green = ((pixel shr 8) and 0xFF) / 255.0
                val blue = (pixel and 0xFF) / 255.0
                luminance += 0.2126 * red + 0.7152 * green + 0.0722 * blue
            }
            val coverage = covered.toDouble() / argb.size
            if (coverage <= 0.04) return Blank
            if (coverage > 0.9) return Opaque
            val mean = luminance / covered
            if (mean < 0.28) return DarkOnClear
            if (mean > 0.86) return LightOnClear
            return Mixed
        }

        fun measure(bitmap: Bitmap): FaviconTone {
            val sample = Bitmap.createScaledBitmap(bitmap, SAMPLE_SIDE, SAMPLE_SIDE, true)
            val pixels = IntArray(SAMPLE_SIDE * SAMPLE_SIDE)
            sample.getPixels(pixels, 0, SAMPLE_SIDE, 0, 0, SAMPLE_SIDE, SAMPLE_SIDE)
            if (sample !== bitmap) sample.recycle()
            return measure(pixels)
        }
    }
}

sealed interface FaviconAnswer {
    class Found(val bytes: ByteArray) : FaviconAnswer

    data object Gone : FaviconAnswer

    data object Unreachable : FaviconAnswer
}

class HttpFaviconFetcher(
    private val userAgent: String = DEFAULT_USER_AGENT,
    names: Dns = Dns.SYSTEM,
    sockets: SocketFactory? = null,
    private val timeoutMillis: Long = TIMEOUT_MILLIS,
    private val cache: Cache? = null,
    private val httpsOnly: Boolean = false,
    builder: () -> OkHttpClient.Builder = { SystemTrust.client() },
) {
    private val publicWeb = ResearchFetch(ResearchDns(names), sockets, cache, MAX_BYTES.toLong()) { builder().addNetworkInterceptor(::keepingRedirects) }

    suspend fun fetch(url: String): ByteArray? = (answer(url) as? FaviconAnswer.Found)?.bytes

    suspend fun answer(url: String): FaviconAnswer {
        val icon = address(url) ?: return FaviconAnswer.Gone
        val request = runCatching { Request.Builder().url(icon).header("User-Agent", userAgent).header("Accept", "image/*").header("Accept-Encoding", "identity").build() }.getOrNull() ?: return FaviconAnswer.Gone
        return try {
            publicWeb.exchange(request, timeoutMillis, ::isPublicWeb, ::read)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (_: ResponseTooLarge) {
            FaviconAnswer.Gone
        } catch (_: Exception) {
            FaviconAnswer.Unreachable
        }
    }

    suspend fun dropStored(listed: Set<String>) = withContext(Dispatchers.IO) {
        val cache = cache ?: return@withContext
        val stored = cache.urls().asSequence().toSet()
        val kept = HashSet<String>()
        for (url in listed) {
            var hop = address(url)
            while (hop != null && kept.add(hop.toString())) hop = if (hop.toString() in stored) storedRedirect(cache, hop) else null
        }
        val urls = cache.urls()
        while (urls.hasNext()) if (urls.next() !in kept) urls.remove()
    }

    private fun storedRedirect(cache: Cache, from: HttpUrl): HttpUrl? = runCatching {
        cache.directory.resolve("${Cache.key(from)}.0").useLines { lines -> lines.firstOrNull { it.startsWith("Location:", ignoreCase = true) } }
    }.getOrNull()?.let { from.resolve(it.substringAfter(':').trim()) }

    private fun address(url: String): HttpUrl? = runCatching { url.toHttpUrlOrNull() }.getOrNull()

    private fun isPublicWeb(url: HttpUrl): Boolean =
        (url.scheme == "https" || (url.scheme == "http" && !httpsOnly)) && url.username.isEmpty() && url.password.isEmpty() && ResearchAddressPolicy.allowsHost(url.host)

    private fun read(response: Response): FaviconAnswer {
        if (response.code in 400..499 && response.code !in RETRYABLE) return FaviconAnswer.Gone
        if (!response.isSuccessful) return FaviconAnswer.Unreachable
        val body = response.body ?: return FaviconAnswer.Unreachable
        if (body.contentLength() > MAX_BYTES) return FaviconAnswer.Gone
        return body.byteStream().use { input ->
            val output = ByteArrayOutputStream()
            val buffer = ByteArray(8192)
            while (true) {
                val read = input.read(buffer)
                if (read < 0) break
                output.write(buffer, 0, read)
                if (output.size() > MAX_BYTES) return FaviconAnswer.Gone
            }
            FaviconAnswer.Found(output.toByteArray())
        }
    }

    private fun keepingRedirects(chain: Interceptor.Chain): Response {
        val response = chain.proceed(chain.request())
        val rules = response.cacheControl
        val dated = rules.maxAgeSeconds != -1 || rules.isPublic || rules.isPrivate || response.header("Expires") != null
        val storedAnyway = (response.code in PERMANENT || dated) && !rules.noStore
        return if (!response.isRedirect || storedAnyway) response else response.newBuilder().header("Cache-Control", "private, no-cache").build()
    }

    companion object {
        private val PERMANENT = setOf(301, 308)
        const val TIMEOUT_MILLIS = 8_000L
        const val MAX_BYTES = 1_048_576
        private val RETRYABLE = setOf(408, 425, 429)
        const val DEFAULT_USER_AGENT =
            "Mozilla/5.0 (Linux; Android 15; Pixel 9) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/146.0.0.0 Mobile Safari/537.36"
    }
}

object FaviconPixels {
    private const val MINIMUM_SIDE = 8
    const val MAXIMUM_SIDE = 4096

    fun sampleFor(width: Int, height: Int, preparedSide: Int): Int? {
        if (width < MINIMUM_SIDE || height <= 0 || preparedSide <= 0) return null
        val longest = maxOf(width, height)
        if (longest > MAXIMUM_SIDE) return null
        var sample = 1
        while (longest / (sample * 2) >= preparedSide) sample *= 2
        return sample
    }

    fun decode(bytes: ByteArray, preparedSide: Int): Bitmap? {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        val sample = sampleFor(bounds.outWidth, bounds.outHeight, preparedSide) ?: return null
        val decoded = BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample }) ?: return null
        val longest = maxOf(decoded.width, decoded.height)
        if (longest <= preparedSide) return decoded
        val scale = preparedSide.toFloat() / longest
        val scaled = Bitmap.createScaledBitmap(decoded, maxOf(1, (decoded.width * scale).toInt()), maxOf(1, (decoded.height * scale).toInt()), true)
        if (scaled !== decoded) decoded.recycle()
        return scaled
    }
}
