package com.ardia.browser

import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

internal class PageScriptlets<N : Any>(
    private val register: (String) -> (() -> Unit)?,
    private val post: (Runnable) -> Unit,
    private val policyFor: (String) -> String?,
    private val waitMillis: Long = WAIT_MILLIS,
) {
    enum class BeforeRequest { CURRENT, INSTALLED, LATE }

    private var remove: (() -> Unit)? = null
    private var url: String? = null
    private var committedUrl: String? = null
    private var activeNavigation: N? = null

    @Volatile
    private var listensForNavigation = false

    @Volatile
    private var installed: String? = null

    @Volatile
    private var generation = 0L

    val isInstalled: Boolean get() = installed != null

    fun listening(enabled: Boolean) {
        listensForNavigation = enabled
        if (!enabled) activeNavigation = null
    }

    fun navigate(url: String) {
        generation++
        show(url)
    }

    fun navigationStarted(navigation: N, url: String, isSameDocument: Boolean) {
        if (isSameDocument) return
        generation++
        activeNavigation = navigation
        show(url)
    }

    fun navigationRedirected(navigation: N, url: String) {
        if (navigation !== activeNavigation) return
        generation++
        show(url)
    }

    fun navigationCompleted(navigation: N, url: String, didCommit: Boolean, isSameDocument: Boolean) {
        if (isSameDocument) return
        if (didCommit) {
            committedUrl = url
            if (activeNavigation == null || navigation === activeNavigation) {
                activeNavigation = null
                generation++
                show(url)
            }
            return
        }
        if (navigation !== activeNavigation) return
        activeNavigation = null
        generation++
        val restored = committedUrl
        if (restored != null) {
            show(restored)
        } else {
            this.url = null
            install(null)
        }
    }

    fun pageStarted(url: String) {
        generation++
        if (!listensForNavigation) committedUrl = url
        if (!listensForNavigation || activeNavigation == null) show(url)
    }

    private fun show(url: String) {
        this.url = url
        install(policyFor(url))
    }

    fun refresh() {
        url?.let { install(policyFor(it)) }
    }

    private fun install(script: String?) {
        if (script == installed) return
        remove?.invoke()
        remove = null
        installed = null
        if (script == null) return
        remove = register(script) ?: return
        installed = script
    }

    fun beforeRequest(url: String, isCurrent: () -> Boolean): BeforeRequest {
        if (listensForNavigation) return BeforeRequest.CURRENT
        val asked = generation
        val current = policyFor(url) == installed
        val done = CountDownLatch(1)
        post(Runnable {
            try {
                if (asked == generation && isCurrent()) show(url)
            } finally {
                done.countDown()
            }
        })
        if (current) return BeforeRequest.CURRENT
        return if (done.await(waitMillis, TimeUnit.MILLISECONDS)) BeforeRequest.INSTALLED else BeforeRequest.LATE
    }

    fun forget() {
        remove = null
        url = null
        committedUrl = null
        activeNavigation = null
        listensForNavigation = false
        installed = null
        generation++
    }

    private companion object {
        const val WAIT_MILLIS = 500L
    }
}
