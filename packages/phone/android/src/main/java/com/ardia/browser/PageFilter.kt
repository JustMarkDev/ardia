package com.ardia.browser

interface PageFilter {
    val isReady: Boolean get() = true

    suspend fun awaitReady(timeoutMs: Long = DEFAULT_READY_TIMEOUT_MS): Boolean = true

    fun blocks(requestUrl: String, pageUrl: String?, isMainFrame: Boolean, accept: String? = null): Boolean
    fun scriptsAtDocumentStart(pageUrl: String): List<String>
    fun scriptsAtDocumentEnd(pageUrl: String): List<String>

    fun scriptletsAtDocumentStart(pageUrl: String): String? = null

    fun hasScriptlets(pageUrl: String): Boolean = false

    companion object {
        const val DEFAULT_READY_TIMEOUT_MS = 1_000L
    }
}
