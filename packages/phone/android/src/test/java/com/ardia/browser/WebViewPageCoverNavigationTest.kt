package com.ardia.browser

import android.content.Context
import android.graphics.Bitmap
import android.os.Looper
import android.webkit.WebBackForwardList
import android.webkit.WebHistoryItem
import android.webkit.WebView
import java.util.concurrent.TimeUnit
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [34])
class WebViewPageCoverNavigationTest {
    private lateinit var context: Context
    private lateinit var engine: DevelopmentWebViewEngine
    private lateinit var page: WebViewPage
    private lateinit var webView: FakeCoverWebView

    private class RememberedZoom : SitePreferences by SitePreferences.Defaults {
        private val zooms = mutableMapOf<String, Double>()

        override fun pageZoom(host: String?, isPrivate: Boolean): Double? = zooms[host]

        override fun setPageZoom(host: String, isPrivate: Boolean, zoom: Double?) {
            if (zoom == null) zooms.remove(host) else zooms[host] = zoom
        }
    }

    private class FakeHistoryItem(private val urlValue: String) : WebHistoryItem() {
        override fun getUrl(): String = urlValue
        override fun getOriginalUrl(): String = urlValue
        override fun getTitle(): String = urlValue
        override fun getFavicon(): Bitmap? = null
        override fun clone(): FakeHistoryItem = FakeHistoryItem(urlValue)
    }

    private class FakeBackForwardList(private val urls: List<String>, private val index: Int) : WebBackForwardList() {
        override fun getCurrentItem(): WebHistoryItem = FakeHistoryItem(urls[index])
        override fun getCurrentIndex(): Int = index
        override fun getItemAtIndex(i: Int): WebHistoryItem? = urls.getOrNull(i)?.let(::FakeHistoryItem)
        override fun getSize(): Int = urls.size
        override fun clone(): WebBackForwardList = FakeBackForwardList(urls, index)
    }

    private class FakeCoverWebView(context: Context) : WebView(context) {
        var fakeUrl: String? = "https://example.com/b"
        var fakeProgress = 100
        var historyUrls = listOf("https://example.com/a", "https://example.com/b")
        var historyIndex = 1

        override fun getUrl(): String? = fakeUrl

        override fun getProgress(): Int = fakeProgress

        override fun canGoBackOrForward(steps: Int): Boolean = (historyIndex + steps) in historyUrls.indices

        override fun canGoBack(): Boolean = historyIndex > 0

        override fun copyBackForwardList(): WebBackForwardList = FakeBackForwardList(historyUrls, historyIndex)

        override fun goBackOrForward(steps: Int) = Unit

        override fun loadUrl(url: String) = Unit

        override fun stopLoading() = Unit
    }

    @Before
    fun setUp() {
        context = RuntimeEnvironment.getApplication()
        engine = DevelopmentWebViewEngine(context, sitePreferences = RememberedZoom())
        page = WebViewPage(
            id = "tab-cover",
            isPrivate = false,
            engine = engine,
            setup = PageSetup.fresh("https://example.com/b", VisitKind.Typed),
            popup = null,
        )
        webView = FakeCoverWebView(context)
        val field = WebViewPage::class.java.getDeclaredField("webView")
        field.isAccessible = true
        field.set(page, webView)
    }

    @After
    fun tearDown() {
        page.discard()
    }

    @Test
    fun sameDocumentHistoryStepClearsProvisionalCoverNavigation() {
        assertTrue(page.goBack())
        assertTrue(page.hasPendingCoverNavigation(webView))

        page.historyUpdated(webView, "https://example.com/a", isReload = false)
        assertFalse(page.hasPendingCoverNavigation(webView))
        assertFalse(page.coverNavigationAborted.value)
    }

    @Test
    fun legacyRedirectFinishesAtDestinationAndCancelsWhenIntercepted() {
        page.load("https://example.com/start")
        assertTrue(page.hasPendingCoverNavigation(webView))

        page.startRendererNavigation(webView, "https://example.com/final", isRedirect = true, hasGesture = false)
        page.pageStarted(webView, "https://example.com/final")
        page.pageFinished(webView, "https://example.com/final")
        shadowOf(Looper.getMainLooper()).idleFor(300, TimeUnit.MILLISECONDS)
        assertFalse(page.hasPendingCoverNavigation(webView))
        assertFalse(page.coverNavigationAborted.value)

        page.load("https://example.com/app-link")
        assertTrue(page.hasPendingCoverNavigation(webView))
        page.cancelLegacyRedirectCover(webView)
        assertFalse(page.hasPendingCoverNavigation(webView))
        assertTrue(page.coverNavigationAborted.value)
    }

    @Test
    fun stopAbortsPendingCoverNavigationImmediately() {
        page.load("https://example.com/slow")
        assertTrue(page.hasPendingCoverNavigation(webView))

        page.stop()
        assertFalse(page.hasPendingCoverNavigation(webView))
        assertTrue(page.coverNavigationAborted.value)
    }

    @Test
    fun stopRestoresTheCommittedPageForZoom() {
        val committed = requireNotNull(webView.url)
        val pending = "https://other.example/slow"
        page.historyUpdated(webView, committed, isReload = false)
        page.setPageZoom(1.5)
        page.load(pending)
        page.pageStarted(webView, pending)
        val provisional = page.state.value

        page.stop()

        val restored = page.state.value
        assertTrue(restored.navigationGeneration > provisional.navigationGeneration)
        assertTrue(restored.matchesNavigation(committed, restored.navigationGeneration))
        assertFalse(restored.matchesNavigation(pending, provisional.navigationGeneration))
        assertEquals(1.5, restored.pageZoom, 0.0)
        page.setPageZoom(1.25)
        assertEquals(1.25, engine.sitePreferences.pageZoom("example.com", false) ?: 1.0, 0.0)
    }

    @Test
    fun stoppedNavigationZoomRestorationAdvancesTheViewVersion() {
        val committed = requireNotNull(webView.url)
        val pending = "https://other.example/slow"
        page.historyUpdated(webView, committed, isReload = false)
        page.setPageZoom(1.5)
        page.load(pending)
        page.pageStarted(webView, pending)
        assertEquals(100, webView.settings.textZoom)
        val provisionalVersion = page.viewVersion

        page.stop()

        assertEquals(150, webView.settings.textZoom)
        assertEquals(provisionalVersion + 1, page.viewVersion)
    }
}
