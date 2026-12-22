package com.ardia.android.browse

import android.content.ComponentCallbacks2
import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import android.view.View
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import com.ardia.browser.ImageTrim
import com.ardia.browser.Page
import kotlin.math.sqrt
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

class TabPictures(context: Context) {
    private val folder = File(context.filesDir, "pictures").apply { mkdirs() }
    private val memory = object : LruCache<String, ImageBitmap>(MEMORY_BYTES) {
        override fun sizeOf(key: String, value: ImageBitmap) = value.width * value.height * BYTES_PER_PIXEL
    }
    private val images = ImageTrim(memory::evictAll)
    internal val imageGeneration: Long get() = images.generation

    fun trimImages(level: Int) = images.trim(level)

    private val publication = PicturePublication(images)
    val revision = publication.revision

    fun cached(id: String): ImageBitmap? = memory.get(id)

    suspend fun load(id: String, file: String?): ImageBitmap? {
        val observed = revision.value
        memory.get(id)?.let { return it }
        val name = file ?: return null
        val started = images.generation
        return withContext(Dispatchers.IO) {
            val path = File(folder, File(name).name)
            if (!path.isFile) return@withContext null
            val options = BitmapFactory.Options().apply {
                inPreferredConfig = Bitmap.Config.RGB_565
            }
            BitmapFactory.decodeFile(path.path, options)?.asImageBitmap()?.also { image ->
                publication.decoded(started, observed) { if (memory.get(id) == null) memory.put(id, image) }
            }
        }
    }

    private val ioScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val generations = ConcurrentHashMap<String, Long>()
    private val nextGeneration = AtomicLong(0L)

    suspend fun save(id: String, bitmap: Bitmap, started: Long): String? {
        val gen = nextGeneration.incrementAndGet()
        generations[id] = gen
        return publication.save(
            started,
            cache = { memory.put(id, bitmap.asImageBitmap()) },
            invalidate = { if (generations[id] == gen) memory.remove(id) },
        ) {
            write(id, bitmap, gen)
        }
    }

    private suspend fun write(id: String, bitmap: Bitmap, gen: Long): String? =
        withContext(Dispatchers.IO) {
            val name = "$id.webp"
            val target = File(folder, name)
            val staged = File(folder, "$name.partial")
            val written = runCatching {
                staged.outputStream().use { out -> bitmap.compress(Bitmap.CompressFormat.WEBP_LOSSY, QUALITY, out) }
            }.getOrDefault(false)
            if (!written || generations[id] != gen || !staged.renameTo(target)) {
                staged.delete()
                return@withContext null
            }
            name
        }

    suspend fun clear(): Boolean {
        generations.clear()
        publication.publish { trimImages(ComponentCallbacks2.TRIM_MEMORY_COMPLETE) }
        return withContext(Dispatchers.IO) { folder.listFiles().orEmpty().map(File::delete).all { it } }
    }

    fun forget(id: String) {
        val gen = nextGeneration.incrementAndGet()
        generations[id] = gen
        publication.publish { memory.remove(id) }
        ioScope.launch {
            if (generations[id] == gen) File(folder, "$id.webp").delete()
        }
    }

    companion object {
        private const val MEMORY_BYTES = 48 * 1024 * 1024
        private const val BYTES_PER_PIXEL = 4
        private const val DECK_PICTURES = 12
        private const val PIXELS_PER_PICTURE = MEMORY_BYTES / BYTES_PER_PIXEL / DECK_PICTURES
        private const val QUALITY = 80

        internal fun captureWidth(view: View?): Int {
            if (view == null || minOf(view.width, view.height) < 600f * view.resources.displayMetrics.density) return Page.SNAPSHOT_WIDTH
            val targetWidth = (view.width * 0.7f).toInt().coerceIn(Page.SNAPSHOT_WIDTH, 1600)
            val pixelsBeforeRounding = PIXELS_PER_PICTURE - targetWidth
            val budgetWidth = sqrt(pixelsBeforeRounding * view.width.toDouble() / view.height).toInt()
            return minOf(targetWidth, budgetWidth)
        }
    }
}
