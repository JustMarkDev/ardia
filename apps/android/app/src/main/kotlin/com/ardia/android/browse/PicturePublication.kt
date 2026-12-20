package com.ardia.android.browse

import com.ardia.browser.ImageTrim
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

internal class PicturePublication(private val images: ImageTrim) {
    private val changes = MutableStateFlow(0L)
    val revision = changes.asStateFlow()

    fun decoded(started: Long, observed: Long, put: () -> Unit) {
        images.retain(started) {
            if (observed == changes.value) put()
        }
    }

    fun publish(change: () -> Unit) = synchronized(images) {
        change()
        changes.value += 1
    }

    suspend fun save(started: Long, cache: () -> Unit, invalidate: () -> Unit, write: suspend () -> String?): String? {
        images.retain(started) { publish(cache) }
        val file = write() ?: return null
        if (started != images.generation) publish(invalidate)
        return file
    }
}
