package com.ardia.android.reading

import android.graphics.BitmapFactory
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import com.ardia.research.ResearchFetch
import java.util.Locale
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.Request
import okhttp3.Response

object ReaderImages {
    private const val TIMEOUT_MS = 10_000L
    private const val LARGEST_BYTES = 8L * 1024 * 1024
    private val WEB_IMAGE = Regex("^https?://", RegexOption.IGNORE_CASE)
    private val fetch: ResearchFetch by lazy { ResearchFetch() }

    fun isWebImage(url: String?): Boolean = url != null && WEB_IMAGE.containsMatchIn(url)

    suspend fun load(url: String, widestPixels: Int): ImageBitmap? {
        if (!isWebImage(url)) return null
        val fetched = try {
            fetchBytes(url)
        } catch (cancelled: CancellationException) {
            throw cancelled
        } catch (error: Exception) {
            null
        }
        val bytes = fetched ?: return null
        return withContext(Dispatchers.Default) { decode(bytes, widestPixels) }
    }

    private suspend fun fetchBytes(url: String): ByteArray? {
        val request = Request.Builder().url(url).header("Accept", "image/*").build()
        return fetch.exchange(request, TIMEOUT_MS) { response -> imageBytes(response) }
    }

    private fun imageBytes(response: Response): ByteArray? {
        val type = response.header("Content-Type").orEmpty().lowercase(Locale.ROOT)
        if (!response.isSuccessful || !type.startsWith("image/")) return null
        val source = response.body?.source() ?: return null
        if (source.request(LARGEST_BYTES + 1)) return null
        return source.buffer.readByteArray()
    }

    private fun decode(bytes: ByteArray, widestPixels: Int): ImageBitmap? = runCatching {
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        if (ReaderLook.leadAspect(bounds.outWidth, bounds.outHeight) == null) return@runCatching null
        var sample = 1
        while (bounds.outWidth / (sample * 2) >= widestPixels.coerceAtLeast(1)) sample *= 2
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, BitmapFactory.Options().apply { inSampleSize = sample })?.asImageBitmap()
    }.getOrNull()
}
