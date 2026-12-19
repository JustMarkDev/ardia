package com.ardia.android.browse

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import android.view.View
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import com.ardia.browser.Page
import kotlin.math.sqrt
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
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
    private val revisionState = MutableStateFlow(0L)
    val revision: StateFlow<Long> = revisionState.asStateFlow()

    fun cached(id: String): ImageBitmap? = memory.get(id)

    suspend fun load(id: String, file: String?): ImageBitmap? {
        memory.get(id)?.let { return it }
        val name = file ?: return null
        return withContext(Dispatchers.IO) {
            val path = File(folder, File(name).name)
            if (!path.isFile) return@withContext null
            BitmapFactory.decodeFile(path.path)?.asImageBitmap()?.also { memory.put(id, it) }
        }
    }

    private val ioScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val generations = ConcurrentHashMap<String, Long>()
    private val nextGeneration = AtomicLong(0L)

    suspend fun save(id: String, bitmap: Bitmap): String? {
        generations[id] = nextGeneration.incrementAndGet()
        memory.put(id, bitmap.asImageBitmap())
        revisionState.value += 1
        return withContext(Dispatchers.IO) {
            val name = "$id.webp"
            val target = File(folder, name)
            val staged = File(folder, "$name.partial")
            val written = runCatching {
                staged.outputStream().use { out -> bitmap.compress(Bitmap.CompressFormat.WEBP_LOSSY, QUALITY, out) }
            }.getOrDefault(false)
            if (!written || !staged.renameTo(target)) {
                staged.delete()
                return@withContext null
            }
            name
        }
    }

    fun forget(id: String) {
        val gen = nextGeneration.incrementAndGet()
        generations[id] = gen
        memory.remove(id)
        revisionState.value += 1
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
