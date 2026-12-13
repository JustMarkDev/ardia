package com.ardia.android.browse

import android.content.Context
import android.graphics.Bitmap
import android.graphics.BitmapFactory
import android.util.LruCache
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.withContext
import java.io.File

class TabPictures(context: Context) {
    private val folder = File(context.filesDir, "pictures").apply { mkdirs() }
    private val memory = LruCache<String, ImageBitmap>(MEMORY_PICTURES)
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

    suspend fun save(id: String, bitmap: Bitmap): String? = withContext(Dispatchers.IO) {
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
        memory.put(id, bitmap.asImageBitmap())
        revisionState.value += 1
        name
    }

    fun forget(id: String) {
        memory.remove(id)
        File(folder, "$id.webp").delete()
        revisionState.value += 1
    }

    companion object {
        private const val MEMORY_PICTURES = 24
        private const val QUALITY = 80
    }
}
