package com.ardia.browser

import android.content.ComponentCallbacks2

class ImageTrim(private val evict: () -> Unit) {
    @Volatile
    var generation = 0L
        private set

    @Synchronized
    fun retain(started: Long, put: () -> Unit) {
        if (started == generation) put()
    }

    @Synchronized
    fun trim(level: Int) {
        if (!clearsOn(level)) return
        generation++
        evict()
    }

    companion object {
        @Suppress("DEPRECATION")
        fun clearsOn(level: Int): Boolean =
            level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW ||
                level == ComponentCallbacks2.TRIM_MEMORY_RUNNING_CRITICAL ||
                level >= ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN
    }
}
