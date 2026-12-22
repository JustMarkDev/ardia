package com.ardia.browser

class PagesInUse internal constructor(private val sounding: () -> List<PageMediaSoundingPage>) {
    private val capturing = HashSet<String>()

    val ids: Set<String> get() = capturing + sounding().map { it.pageId }

    internal fun captureGranted(pageId: String) {
        capturing += pageId
    }

    internal fun captureEnded(pageId: String) {
        capturing -= pageId
    }
}
