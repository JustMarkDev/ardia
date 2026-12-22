package com.ardia.browser

import android.graphics.Bitmap
import android.net.Uri
import androidx.media3.common.util.BitmapLoader
import androidx.media3.common.util.UnstableApi
import com.google.common.util.concurrent.ListenableFuture
import com.google.common.util.concurrent.SettableFuture
import java.io.IOException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

@UnstableApi
internal class PageMediaArtwork(private val load: suspend (String) -> Bitmap?) : BitmapLoader {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    override fun supportsMimeType(mimeType: String): Boolean = false

    override fun decodeBitmap(data: ByteArray): ListenableFuture<Bitmap> = refused()

    override fun loadBitmap(uri: Uri): ListenableFuture<Bitmap> {
        val loaded = SettableFuture.create<Bitmap>()
        val job = scope.launch {
            val bitmap = runCatching { load(uri.toString()) }.getOrNull()
            if (bitmap != null) loaded.set(bitmap)
        }
        job.invokeOnCompletion { loaded.setException(IOException("no artwork")) }
        loaded.addListener({ if (loaded.isCancelled) job.cancel() }, Runnable::run)
        return loaded
    }

    fun close() = scope.cancel()

    private fun refused(): ListenableFuture<Bitmap> = SettableFuture.create<Bitmap>().apply { setException(IOException("no artwork")) }
}
