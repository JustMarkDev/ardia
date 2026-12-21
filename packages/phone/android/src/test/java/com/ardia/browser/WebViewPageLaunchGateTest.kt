package com.ardia.browser

import android.content.Context
import android.graphics.Bitmap
import android.os.Bundle
import android.os.Looper
import android.webkit.WebBackForwardList
import android.webkit.WebHistoryItem
import android.webkit.WebView
import androidx.webkit.WebViewFeature
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements

@Implements(WebViewFeature::class)
class ShadowWebViewFeature {
    companion object {
        @JvmStatic
        @Implementation
        fun isFeatureSupported(feature: String): Boolean = false
    }
}

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34], shadows = [ShadowWebViewFeature::class])
class WebViewPageLaunchGateTest {
    private class FakeHistoryItem(private val address: String) : WebHistoryItem() {
        override fun getUrl(): String = address
        override fun getOriginalUrl(): String = address
        override fun getTitle(): String = address
        override fun getFavicon(): Bitmap? = null
        override fun clone(): FakeHistoryItem = FakeHistoryItem(address)
    }

    private class FakeBackForwardList(private val address: String) : WebBackForwardList() {
        private val item = FakeHistoryItem(address)
        override fun getCurrentItem(): WebHistoryItem = item
        override fun getCurrentIndex(): Int = 0
        override fun getItemAtIndex(index: Int): WebHistoryItem? = if (index == 0) item else null
        override fun getSize(): Int = 1
        override fun clone(): WebBackForwardList = FakeBackForwardList(address)
    }

    private class RecordingWebView(context: Context, private val restoredUrl: String = "https://restored.test/") : WebView(context) {
        val loadedUrls = mutableListOf<String>()
        val restoredBundles = mutableListOf<Bundle>()
        val scriptChecks = mutableListOf<Boolean>()
        var onBeforeLoad: (() -> Unit)? = null
        var currentUrl: String? = null

        override fun getUrl(): String? = currentUrl

        override fun loadUrl(url: String) {
            onBeforeLoad?.invoke()
            loadedUrls += url
            currentUrl = url
        }

        override fun restoreState(inState: Bundle): WebBackForwardList {
            onBeforeLoad?.invoke()
            restoredBundles += Bundle(inState)
            currentUrl = restoredUrl
            return FakeBackForwardList(restoredUrl)
        }

        override fun saveState(outState: Bundle): WebBackForwardList {
            outState.putString("saved-by", "recording")
            return FakeBackForwardList(currentUrl ?: restoredUrl)
        }
    }

    private class GatedPageFilter(initiallyReady: Boolean = false) : PageFilter {
        private val ready = CompletableDeferred<Unit>().also { if (initiallyReady) it.complete(Unit) }
        var awaitCalls = 0
        var activeScripts = emptyList<String>()

        override val isReady: Boolean get() = ready.isCompleted

        fun markReady(scripts: List<String> = listOf("window.__cosmetic = true;")) {
            activeScripts = scripts
            ready.complete(Unit)
        }

        override suspend fun awaitReady(timeoutMs: Long): Boolean {
            awaitCalls += 1
            if (ready.isCompleted) return true
            return withTimeoutOrNull(timeoutMs) {
                ready.await()
                true
            } ?: false
        }

        override fun blocks(requestUrl: String, pageUrl: String?, isMainFrame: Boolean, accept: String?): Boolean =
            ready.isCompleted && requestUrl.contains("/ads/cbr.js")

        override fun scriptsAtDocumentStart(pageUrl: String): List<String> = activeScripts

        override fun scriptsAtDocumentEnd(pageUrl: String): List<String> = emptyList()
    }

    private fun savedStateBytes(): ByteArray = PageStateBundles.write(Bundle().apply { putString("restored-key", "kept") })

    private fun idleMain() {
        shadowOf(Looper.getMainLooper()).idle()
    }

    @Test
    fun makeLiveHoldsInitialLoadUntilFilterIsReadyWithBlockingAndScriptsActive() {
        val context = RuntimeEnvironment.getApplication()
        val engine = DevelopmentWebViewEngine(context)
        val filter = GatedPageFilter(initiallyReady = false)
        var filterReadyAtLoad = false
        var adBlockedAtLoad = false
        var scriptsAtLoad = emptyList<String>()
        val views = mutableListOf<RecordingWebView>()
        engine.filter = filter
        val page = WebViewPage("tab-url", false, engine, PageSetup.fresh("https://site.test/", VisitKind.Restored), null)
        page.webViewFactory = { ctx ->
            RecordingWebView(ctx).also { view ->
                view.onBeforeLoad = {
                    filterReadyAtLoad = filter.isReady
                    adBlockedAtLoad = filter.blocks("https://site.test/ads/cbr.js", "https://site.test/", false)
                    scriptsAtLoad = filter.scriptsAtDocumentStart("https://site.test/")
                }
                views += view
            }
        }
        try {
            page.makeLive()
            idleMain()
            val web = views.single()
            assertEquals(1, filter.awaitCalls)
            assertEquals(emptyList<String>(), web.loadedUrls)
            assertEquals(emptyList<Bundle>(), web.restoredBundles)

            filter.markReady(listOf("/*hide*/"))
            idleMain()
            assertEquals(listOf("https://site.test/"), web.loadedUrls)
            assertTrue(filterReadyAtLoad)
            assertTrue(adBlockedAtLoad)
            assertEquals(listOf("/*hide*/"), scriptsAtLoad)
        } finally {
            page.release()
        }
    }

    @Test
    fun makeLiveHoldsRestoreStateUntilFilterIsReady() {
        val context = RuntimeEnvironment.getApplication()
        val engine = DevelopmentWebViewEngine(context)
        val filter = GatedPageFilter(initiallyReady = false)
        val views = mutableListOf<RecordingWebView>()
        engine.filter = filter

        val page = WebViewPage(
            "tab-restore",
            false,
            engine,
            PageSetup(url = "https://restored.test/", savedState = savedStateBytes(), firstVisit = VisitKind.Restored),
            null,
        )
        page.webViewFactory = { ctx -> RecordingWebView(ctx).also { views += it } }
        try {
            page.makeLive()
            idleMain()
            val web = views.single()
            assertEquals(emptyList<Bundle>(), web.restoredBundles)
            assertEquals(emptyList<String>(), web.loadedUrls)

            filter.markReady()
            idleMain()
            assertEquals(1, web.restoredBundles.size)
            assertEquals("kept", web.restoredBundles.single().getString("restored-key"))
        } finally {
            page.release()
        }
    }

    @Test
    fun makeLiveProceedsAfterTimeoutCapWhenFilterStalls() {
        val context = RuntimeEnvironment.getApplication()
        val engine = DevelopmentWebViewEngine(context)
        val filter = GatedPageFilter(initiallyReady = false)
        val views = mutableListOf<RecordingWebView>()
        engine.filter = filter

        val page = WebViewPage("tab-timeout", false, engine, PageSetup.fresh("https://capped.test/", VisitKind.Restored), null)
        page.filterReadyTimeoutMs = 50L
        page.webViewFactory = { ctx -> RecordingWebView(ctx).also { views += it } }
        try {
            page.makeLive()
            idleMain()
            val web = views.single()
            assertEquals(emptyList<String>(), web.loadedUrls)

            shadowOf(Looper.getMainLooper()).idleFor(60, TimeUnit.MILLISECONDS)
            assertEquals(listOf("https://capped.test/"), web.loadedUrls)
        } finally {
            page.release()
        }
    }

    @Test
    fun closingOrReleasingWhileWaitingNeverLoadsOrRestores() {
        val context = RuntimeEnvironment.getApplication()
        val engine = DevelopmentWebViewEngine(context)
        val filter = GatedPageFilter(initiallyReady = false)
        val views = mutableListOf<RecordingWebView>()
        engine.filter = filter

        val page = WebViewPage(
            "tab-closed",
            false,
            engine,
            PageSetup(url = "https://closed.test/", savedState = savedStateBytes(), firstVisit = VisitKind.Restored),
            null,
        )
        page.webViewFactory = { ctx -> RecordingWebView(ctx).also { views += it } }
        page.makeLive()
        idleMain()
        val web = views.single()
        assertEquals(emptyList<String>(), web.loadedUrls)
        assertEquals(emptyList<Bundle>(), web.restoredBundles)

        page.release()
        filter.markReady()
        idleMain()
        assertEquals(emptyList<String>(), web.loadedUrls)
        assertEquals(emptyList<Bundle>(), web.restoredBundles)
    }

    @Test
    fun discardingWhileWaitingPreservesSavedStateForLaterRestore() {
        val context = RuntimeEnvironment.getApplication()
        val engine = DevelopmentWebViewEngine(context)
        val filter = GatedPageFilter(initiallyReady = false)
        val views = mutableListOf<RecordingWebView>()
        engine.filter = filter

        val page = WebViewPage(
            "tab-discard",
            false,
            engine,
            PageSetup(url = "https://discard.test/", savedState = savedStateBytes(), firstVisit = VisitKind.Restored),
            null,
        )
        page.webViewFactory = { ctx -> RecordingWebView(ctx).also { views += it } }
        try {
            page.makeLive()
            idleMain()
            val firstView = views.single()
            val preservedBeforeDiscard = page.saveState()
            assertNotNull(preservedBeforeDiscard)
            assertEquals("kept", PageStateBundles.read(preservedBeforeDiscard!!)?.getString("restored-key"))

            page.discard()
            filter.markReady()
            idleMain()
            assertEquals(emptyList<Bundle>(), firstView.restoredBundles)
            assertEquals(emptyList<String>(), firstView.loadedUrls)

            page.makeLive()
            val secondView = views[1]
            assertEquals(1, secondView.restoredBundles.size)
            assertEquals("kept", secondView.restoredBundles.single().getString("restored-key"))
        } finally {
            page.release()
        }
    }

    @Test
    fun newerLoadWhileWaitingSupersedesHeldInitialLoad() {
        val context = RuntimeEnvironment.getApplication()
        val engine = DevelopmentWebViewEngine(context)
        val filter = GatedPageFilter(initiallyReady = false)
        val views = mutableListOf<RecordingWebView>()
        engine.filter = filter

        val page = WebViewPage(
            "tab-supersede",
            false,
            engine,
            PageSetup(url = "https://first.test/", savedState = savedStateBytes(), firstVisit = VisitKind.Restored),
            null,
        )
        page.webViewFactory = { ctx -> RecordingWebView(ctx).also { views += it } }
        try {
            page.makeLive()
            idleMain()
            val web = views.single()
            page.load("https://second.test/")
            idleMain()
            assertEquals(emptyList<String>(), web.loadedUrls)
            assertEquals(emptyList<Bundle>(), web.restoredBundles)

            filter.markReady()
            idleMain()
            assertEquals(1, web.restoredBundles.size)
            assertEquals("kept", web.restoredBundles.single().getString("restored-key"))
            assertEquals(listOf("https://second.test/"), web.loadedUrls)
        } finally {
            page.release()
        }
    }

    @Test
    fun loadWhileWaitingAfterFilterBecameReadyRestoresAndNavigatesDirectly() {
        val context = RuntimeEnvironment.getApplication()
        val engine = DevelopmentWebViewEngine(context)
        val filter = GatedPageFilter(initiallyReady = false)
        val views = mutableListOf<RecordingWebView>()
        engine.filter = filter

        val page = WebViewPage(
            "tab-ready-race",
            false,
            engine,
            PageSetup(url = "https://first.test/", savedState = savedStateBytes(), firstVisit = VisitKind.Restored),
            null,
        )
        page.webViewFactory = { ctx -> RecordingWebView(ctx).also { views += it } }
        try {
            page.makeLive()
            idleMain()
            val web = views.single()
            assertEquals(emptyList<String>(), web.loadedUrls)

            Thread { filter.markReady() }.apply {
                start()
                join()
            }
            page.load("https://second.test/")
            idleMain()
            assertEquals(1, web.restoredBundles.size)
            assertEquals("kept", web.restoredBundles.single().getString("restored-key"))
            assertEquals(listOf("https://second.test/"), web.loadedUrls)
        } finally {
            page.release()
        }
    }

    @Test
    fun rendererGoneWhileWaitingPreservesSavedStateForNextMakeLive() {
        val context = RuntimeEnvironment.getApplication()
        val engine = DevelopmentWebViewEngine(context)
        val filter = GatedPageFilter(initiallyReady = false)
        val views = mutableListOf<RecordingWebView>()
        engine.filter = filter

        val page = WebViewPage(
            "tab-renderer-gone",
            false,
            engine,
            PageSetup(url = "https://crash.test/", savedState = savedStateBytes(), firstVisit = VisitKind.Restored),
            null,
        )
        page.webViewFactory = { ctx -> RecordingWebView(ctx).also { views += it } }
        try {
            page.makeLive()
            idleMain()
            val firstView = views.single()
            page.rendererGone(firstView, didCrash = true)

            filter.markReady()
            idleMain()
            assertEquals(emptyList<Bundle>(), firstView.restoredBundles)
            assertEquals(emptyList<String>(), firstView.loadedUrls)

            val preserved = page.saveState()
            assertNotNull(preserved)
            assertEquals("kept", PageStateBundles.read(preserved!!)?.getString("restored-key"))
        } finally {
            page.release()
        }
    }

    @Test
    fun readyFilterLoadsSynchronouslyWithoutSuspending() {
        val context = RuntimeEnvironment.getApplication()
        val engine = DevelopmentWebViewEngine(context)
        val filter = GatedPageFilter(initiallyReady = true)
        val views = mutableListOf<RecordingWebView>()
        engine.filter = filter

        val page = WebViewPage("tab-sync", false, engine, PageSetup.fresh("https://sync.test/", VisitKind.Typed), null)
        page.webViewFactory = { ctx -> RecordingWebView(ctx).also { views += it } }
        try {
            page.makeLive()
            val web = views.single()
            assertEquals(0, filter.awaitCalls)
            assertEquals(listOf("https://sync.test/"), web.loadedUrls)
            assertFalse(web.loadedUrls.isEmpty())
        } finally {
            page.release()
        }
    }
}
