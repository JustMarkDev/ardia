package com.ardia.browser

import java.util.concurrent.ConcurrentLinkedQueue
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PageScriptletsTest {
    private class HeldMainThread {
        val queue = ConcurrentLinkedQueue<Runnable>()

        fun post(task: Runnable) {
            queue += task
        }

        fun runAll() {
            while (true) queue.poll()?.run() ?: return
        }
    }

    private class Page {
        val main = HeldMainThread()
        val registered = ArrayList<String>()

        @Volatile
        var blocking = true

        @Volatile
        var duringPolicy: (() -> Unit)? = null

        var webView = 1
        val trusted = java.util.concurrent.CopyOnWriteArraySet(listOf("trusted"))
        val scriptlets: PageScriptlets<Any> = PageScriptlets(
            register = { script ->
                registered += script
                ({ registered -= script })
            },
            post = main::post,
            policyFor = { url ->
                duringPolicy?.let { hook ->
                    duringPolicy = null
                    hook()
                }
                if (blocking && trusted.none { url.contains(it) }) "scriptlets" else null
            },
            waitMillis = 100,
        )
    }

    private val requests = Executors.newSingleThreadExecutor()

    private fun request(page: Page, url: String, fromWebView: Int = page.webView): PageScriptlets.BeforeRequest =
        requests.submit<PageScriptlets.BeforeRequest> { page.scriptlets.beforeRequest(url) { page.webView == fromWebView } }.get(5, TimeUnit.SECONDS)

    @Test
    fun aRequestWaitingOnTheMainThreadNeverInstallsAPolicyThatChangedWhileItWaited() {
        val page = Page()
        page.scriptlets.navigate("https://trusted.example/")
        assertEquals(PageScriptlets.BeforeRequest.LATE, request(page, "https://posted.example/"))
        page.blocking = false
        page.scriptlets.refresh()
        page.main.runAll()
        assertEquals(emptyList<String>(), page.registered)
        assertFalse(page.scriptlets.isInstalled)
    }

    @Test
    fun aHeldMainThreadLetsTheRequestGoOnInTimeAndTheLateInstallBringsTheCurrentPolicy() {
        val page = Page()
        page.scriptlets.navigate("https://trusted.example/")
        val started = System.nanoTime()
        assertEquals(PageScriptlets.BeforeRequest.LATE, request(page, "https://posted.example/"))
        assertTrue("the request waited at most its bound", System.nanoTime() - started < TimeUnit.SECONDS.toNanos(2))
        assertFalse(page.scriptlets.isInstalled)
        page.main.runAll()
        assertEquals(listOf("scriptlets"), page.registered)
    }

    @Test
    fun aLateInstallIsDroppedAfterANewerNavigationOrATeardown() {
        val navigated = Page()
        navigated.scriptlets.navigate("https://trusted.example/")
        assertEquals(PageScriptlets.BeforeRequest.LATE, request(navigated, "https://posted.example/"))
        navigated.scriptlets.navigate("https://trusted.example/next")
        navigated.main.runAll()
        assertEquals(emptyList<String>(), navigated.registered)

        val closed = Page()
        closed.scriptlets.navigate("https://trusted.example/")
        assertEquals(PageScriptlets.BeforeRequest.LATE, request(closed, "https://posted.example/"))
        closed.scriptlets.forget()
        closed.main.runAll()
        assertEquals(emptyList<String>(), closed.registered)
    }

    @Test
    fun aNavigationPreparedWhileTheRequestWorksOutItsPolicyKeepsItsOwnRegistration() {
        val page = Page()
        page.scriptlets.navigate("https://first.example/")
        assertEquals(listOf("scriptlets"), page.registered)
        page.duringPolicy = { page.scriptlets.navigate("https://trusted.example/") }
        request(page, "https://posted.example/")
        page.main.runAll()
        assertEquals(emptyList<String>(), page.registered)
    }

    @Test
    fun aPageStartWhileAnOlderRequestWorksOutItsPolicyIsNotUndoneByThatRequest() {
        val page = Page()
        page.scriptlets.navigate("https://first.example/")
        assertEquals(listOf("scriptlets"), page.registered)
        page.duringPolicy = { page.scriptlets.pageStarted("https://trusted.example/") }
        request(page, "https://posted.example/")
        page.main.runAll()
        assertEquals(emptyList<String>(), page.registered)
        page.scriptlets.refresh()
        assertEquals(emptyList<String>(), page.registered)
    }

    @Test
    fun aTeardownWhileTheRequestWorksOutItsPolicyRegistersNothingOnTheNextWebView() {
        val page = Page()
        page.scriptlets.navigate("https://trusted.example/")
        page.duringPolicy = {
            page.scriptlets.forget()
            page.webView = 2
        }
        request(page, "https://posted.example/", fromWebView = 1)
        page.main.runAll()
        assertEquals(emptyList<String>(), page.registered)
    }

    @Test
    fun aRequestFromAWebViewThePageNoLongerHasIsIgnored() {
        val page = Page()
        page.scriptlets.navigate("https://trusted.example/")
        page.webView = 2
        assertEquals(PageScriptlets.BeforeRequest.LATE, request(page, "https://posted.example/", fromWebView = 1))
        page.main.runAll()
        assertEquals(emptyList<String>(), page.registered)
    }

    @Test
    fun aRefreshAfterARequestPathInstallKeepsThePolicyOfTheRequestedAddress() {
        val page = Page()
        page.scriptlets.navigate("https://trusted.example/")
        assertEquals(PageScriptlets.BeforeRequest.LATE, request(page, "https://posted.example/"))
        page.main.runAll()
        assertEquals(listOf("scriptlets"), page.registered)
        page.scriptlets.refresh()
        assertEquals(listOf("scriptlets"), page.registered)

        val current = Page()
        current.scriptlets.navigate("https://first.example/")
        assertEquals(PageScriptlets.BeforeRequest.CURRENT, request(current, "https://posted.example/"))
        current.main.runAll()
        current.trusted += "posted"
        current.scriptlets.refresh()
        assertEquals(emptyList<String>(), current.registered)
    }

    @Test
    fun aFreeMainThreadInstallsBeforeTheRequestGoesOn() {
        val page = Page()
        page.scriptlets.navigate("https://trusted.example/")
        val pump = Executors.newSingleThreadScheduledExecutor()
        val running = pump.scheduleWithFixedDelay({ page.main.runAll() }, 0, 5, TimeUnit.MILLISECONDS)
        try {
            assertEquals(PageScriptlets.BeforeRequest.INSTALLED, request(page, "https://posted.example/"))
            assertEquals(listOf("scriptlets"), page.registered)
            assertEquals(PageScriptlets.BeforeRequest.CURRENT, request(page, "https://posted.example/"))
        } finally {
            running.cancel(false)
            pump.shutdownNow()
        }
    }

    @Test
    fun navigationListenerRegistersForPostAndRedirectsWithoutWaitingOnTheRequestThread() {
        val page = Page()
        page.scriptlets.listening(true)
        val initial = Any()
        page.scriptlets.navigationStarted(initial, "https://trusted.example/", isSameDocument = false)
        page.scriptlets.navigationCompleted(initial, "https://trusted.example/", didCommit = true, isSameDocument = false)
        assertEquals(emptyList<String>(), page.registered)

        val post = Any()
        page.scriptlets.navigationStarted(post, "https://posted.example/", isSameDocument = false)
        assertEquals(listOf("scriptlets"), page.registered)
        assertEquals(PageScriptlets.BeforeRequest.CURRENT, request(page, "https://posted.example/"))
        assertTrue(page.main.queue.isEmpty())

        page.scriptlets.navigationRedirected(post, "https://trusted.example/done")
        assertEquals(emptyList<String>(), page.registered)
        page.scriptlets.navigationRedirected(post, "https://ads.example/landing")
        assertEquals(listOf("scriptlets"), page.registered)
        page.scriptlets.navigationCompleted(post, "https://ads.example/landing", didCommit = true, isSameDocument = false)
        assertEquals(listOf("scriptlets"), page.registered)
    }

    @Test
    fun aSupersededNavigationCannotOverwriteANewerNavigationsScriptlets() {
        val page = Page()
        page.scriptlets.listening(true)
        val older = Any()
        val newer = Any()
        page.scriptlets.navigationStarted(older, "https://posted.example/", isSameDocument = false)
        assertEquals(listOf("scriptlets"), page.registered)

        page.scriptlets.navigationStarted(newer, "https://trusted.example/", isSameDocument = false)
        assertEquals(emptyList<String>(), page.registered)

        assertEquals(PageScriptlets.BeforeRequest.CURRENT, request(page, "https://posted.example/"))
        assertTrue(page.main.queue.isEmpty())
        page.scriptlets.navigationRedirected(older, "https://ads.example/")
        page.scriptlets.navigationCompleted(older, "https://ads.example/", didCommit = false, isSameDocument = false)
        page.scriptlets.pageStarted("https://posted.example/")
        assertEquals(emptyList<String>(), page.registered)

        page.scriptlets.navigationCompleted(newer, "https://trusted.example/", didCommit = true, isSameDocument = false)
        assertEquals(emptyList<String>(), page.registered)
    }

    @Test
    fun anAbortedNavigationRestoresTheCommittedPagesScriptlets() {
        val page = Page()
        page.scriptlets.listening(true)
        val firstAbort = Any()
        page.scriptlets.navigationStarted(firstAbort, "https://ads.example/file.zip", isSameDocument = false)
        assertEquals(listOf("scriptlets"), page.registered)
        page.scriptlets.navigationCompleted(firstAbort, "https://ads.example/file.zip", didCommit = false, isSameDocument = false)
        assertEquals(emptyList<String>(), page.registered)

        val trusted = Any()
        page.scriptlets.navigationStarted(trusted, "https://trusted.example/", isSameDocument = false)
        page.scriptlets.navigationCompleted(trusted, "https://trusted.example/", didCommit = true, isSameDocument = false)
        assertEquals(emptyList<String>(), page.registered)

        val download = Any()
        page.scriptlets.navigationStarted(download, "https://ads.example/report.pdf", isSameDocument = false)
        assertEquals(listOf("scriptlets"), page.registered)
        page.scriptlets.navigationCompleted(download, "https://ads.example/report.pdf", didCommit = false, isSameDocument = false)
        assertEquals(emptyList<String>(), page.registered)

        val ads = Any()
        page.scriptlets.navigationStarted(ads, "https://ads.example/article", isSameDocument = false)
        page.scriptlets.navigationCompleted(ads, "https://ads.example/article", didCommit = true, isSameDocument = false)
        assertEquals(listOf("scriptlets"), page.registered)

        val abortedTrusted = Any()
        page.scriptlets.navigationStarted(abortedTrusted, "https://trusted.example/report.pdf", isSameDocument = false)
        assertEquals(emptyList<String>(), page.registered)
        page.scriptlets.navigationCompleted(abortedTrusted, "https://trusted.example/report.pdf", didCommit = false, isSameDocument = false)
        assertEquals(listOf("scriptlets"), page.registered)
    }

    @Test
    fun provisionalPageStartedDoesNotOverwriteCommittedUrlWhenListening() {
        val page = Page()
        page.scriptlets.listening(true)
        val initial = Any()
        page.scriptlets.navigationStarted(initial, "https://ads.example/article", isSameDocument = false)
        page.scriptlets.navigationCompleted(initial, "https://ads.example/article", didCommit = true, isSameDocument = false)
        assertEquals(listOf("scriptlets"), page.registered)

        val exempt = Any()
        page.scriptlets.navigationStarted(exempt, "https://trusted.example/start", isSameDocument = false)
        page.scriptlets.pageStarted("https://trusted.example/start")
        val replacement = Any()
        page.scriptlets.navigationStarted(replacement, "https://ads.example/download.pdf", isSameDocument = false)
        page.scriptlets.navigationCompleted(exempt, "https://trusted.example/start", didCommit = false, isSameDocument = false)
        page.scriptlets.navigationCompleted(replacement, "https://ads.example/download.pdf", didCommit = false, isSameDocument = false)
        assertEquals(listOf("scriptlets"), page.registered)
    }

    @Test
    fun sameDocumentNavigationAndRedirectPreparationKeepTrackingTheActiveNavigation() {
        val page = Page()
        page.scriptlets.listening(true)
        val initial = Any()
        page.scriptlets.navigationStarted(initial, "https://ads.example/", isSameDocument = false)
        page.scriptlets.navigationCompleted(initial, "https://ads.example/", didCommit = true, isSameDocument = false)

        val nav = Any()
        page.scriptlets.navigationStarted(nav, "https://trusted.example/start", isSameDocument = false)
        assertEquals(emptyList<String>(), page.registered)

        val hash = Any()
        page.scriptlets.navigationStarted(hash, "https://ads.example/#section", isSameDocument = true)
        page.scriptlets.navigationCompleted(hash, "https://ads.example/#section", didCommit = true, isSameDocument = true)
        assertEquals(emptyList<String>(), page.registered)

        page.scriptlets.navigate("https://trusted.example/hop1")
        page.scriptlets.navigationRedirected(nav, "https://trusted.example/hop1")
        page.scriptlets.navigationRedirected(nav, "https://ads.example/final")
        assertEquals(listOf("scriptlets"), page.registered)
    }
}
