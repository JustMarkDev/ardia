package com.ardia.android.reading

import android.annotation.SuppressLint
import android.content.Context
import android.os.LocaleList
import android.view.View
import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import com.ardia.browser.BrowserUserAgent
import com.ardia.browser.PageFilter
import com.ardia.browser.PageScripts
import com.ardia.browser.ReadableContent
import com.ardia.research.ResearchAddressRefused
import com.ardia.research.ResearchFetch
import com.ardia.research.ResearchLink
import com.ardia.research.ResearchSearch
import java.io.ByteArrayInputStream
import java.io.IOException
import java.util.Locale
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import okhttp3.Request
import okhttp3.Response
import org.json.JSONObject

class ResearchUnreachable : IOException("unreachable")

class InertResearchWeb(context: Context, private val filter: PageFilter?, private val fetch: ResearchFetch = ResearchFetch()) : ResearchWeb {
    private val app = context.applicationContext
    private val refused = AtomicBoolean(false)
    private val live = mutableSetOf<WebView>()
    private val reader: String by lazy { app.assets.open(READER_ASSET).bufferedReader().use { it.readText() } }
    private val userAgent: String by lazy { BrowserUserAgent.mobile(WebSettings.getDefaultUserAgent(app)) }

    override fun takeRefusedPrivateAddress(): Boolean = refused.getAndSet(false)

    override suspend fun search(query: String): List<ResearchLink> {
        val request = Request.Builder()
            .url(ResearchSearch.resultsPage(query))
            .header("User-Agent", userAgent)
            .header("Accept-Language", acceptLanguage())
            .build()
        return guarded {
            fetch.exchange(request, SEARCH_TIMEOUT_MS) { response ->
                if (response.code != 200) return@exchange emptyList()
                ResearchSearch.links(boundedText(response).orEmpty())
            }
        }
    }

    override suspend fun read(link: ResearchLink): ReadableContent? = try {
        if (filter?.blocks(link.url, link.url, true) == true) {
            null
        } else {
            fetchPage(link.url)?.let { (finalUrl, html) -> extractInert(html, finalUrl) }
        }
    } catch (cancelled: CancellationException) {
        throw cancelled
    } catch (error: Exception) {
        null
    }

    override fun finish() {
        for (web in live.toList()) release(web)
    }

    private suspend fun fetchPage(url: String): Pair<String, String>? {
        val request = runCatching {
            Request.Builder().url(url).header("User-Agent", userAgent).header("Accept-Language", acceptLanguage()).header("Accept", "text/html,application/xhtml+xml").build()
        }.getOrNull() ?: return null
        return guarded {
            fetch.exchange(request, PAGE_TIMEOUT_MS) { response ->
                val type = response.header("Content-Type").orEmpty().lowercase(Locale.ROOT)
                if (!response.isSuccessful || !(type.contains("html") || type.isEmpty())) return@exchange null
                val finalUrl = response.request.url.toString()
                if (filter?.blocks(finalUrl, finalUrl, true) == true) return@exchange null
                boundedText(response)?.let { finalUrl to it }
            }
        }
    }

    private suspend fun extractInert(html: String, url: String): ReadableContent? = withContext(Dispatchers.Main.immediate) {
        val web = makeWebView()
        try {
            val loaded = CompletableDeferred<Boolean>()
            web.webViewClient = InertClient(loaded)
            web.loadDataWithBaseURL(null, "<!doctype html><title></title>", "text/html", "utf-8", null)
            if (withTimeoutOrNull(PAGE_TIMEOUT_MS) { loaded.await() } != true) return@withContext null
            val raw = CompletableDeferred<String?>()
            web.evaluateJavascript(inertReaderCall(html, url)) { raw.complete(it) }
            val json = PageScripts.decodeEvaluationResult(withTimeoutOrNull(EXTRACT_TIMEOUT_MS) { raw.await() }) ?: return@withContext null
            withContext(Dispatchers.Default) { runCatching { ReadableContent.fromJson(json) }.getOrNull() }
        } finally {
            release(web)
        }
    }

    private suspend fun <T> guarded(block: suspend () -> T): T = try {
        block()
    } catch (refusal: ResearchAddressRefused) {
        refused.set(true)
        throw ResearchUnreachable()
    } catch (failure: IOException) {
        throw ResearchUnreachable()
    }

    private fun inertReaderCall(html: String, url: String): String =
        "((document, location) => {\n" +
            "const base = document.createElement(\"base\"); base.href = location.href; document.head.prepend(base);\n" +
            "$reader\n})(new DOMParser().parseFromString(${JSONObject.quote(html)}, \"text/html\"), new URL(${JSONObject.quote(url)}))"

    @SuppressLint("SetJavaScriptEnabled")
    private fun makeWebView(): WebView {
        val web = WebView(app)
        web.importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        web.settings.apply {
            javaScriptEnabled = true
            domStorageEnabled = false
            blockNetworkLoads = true
            blockNetworkImage = true
            allowFileAccess = false
            allowContentAccess = false
            mediaPlaybackRequiresUserGesture = true
            javaScriptCanOpenWindowsAutomatically = false
            setSupportMultipleWindows(false)
            setGeolocationEnabled(false)
            userAgentString = userAgent
            cacheMode = WebSettings.LOAD_NO_CACHE
        }
        val metrics = app.resources.displayMetrics
        val width = (PAGE_WIDTH_DP * metrics.density).toInt()
        val height = (PAGE_HEIGHT_DP * metrics.density).toInt()
        web.measure(View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY))
        web.layout(0, 0, width, height)
        live += web
        return web
    }

    private fun release(web: WebView) {
        if (!live.remove(web)) return
        web.stopLoading()
        web.webViewClient = WebViewClient()
        web.destroy()
    }

    private class InertClient(private val loaded: CompletableDeferred<Boolean>) : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean = true

        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse = blocked()

        override fun onPageFinished(view: WebView, url: String) {
            loaded.complete(true)
        }
    }

    companion object {
        const val READER_ASSET = "ardia-browser/readable-content.js"
        private const val SEARCH_TIMEOUT_MS = 10_000L
        private const val PAGE_TIMEOUT_MS = 8_000L
        private const val EXTRACT_TIMEOUT_MS = 5_000L
        private const val MAXIMUM_PAGE_BYTES = 2L * 1024 * 1024
        private const val PAGE_WIDTH_DP = 390
        private const val PAGE_HEIGHT_DP = 844

        private fun blocked() = WebResourceResponse("text/plain", "utf-8", 403, "Blocked", emptyMap(), ByteArrayInputStream(ByteArray(0)))

        private fun acceptLanguage(): String = LocaleList.getDefault().let { list -> (0 until minOf(list.size(), 3)).joinToString(",") { list[it].toLanguageTag() } }

        fun boundedText(response: Response, limit: Long = MAXIMUM_PAGE_BYTES): String? = runCatching {
            val source = response.body?.source() ?: return@runCatching ""
            source.request(limit)
            source.buffer.readUtf8(minOf(source.buffer.size, limit))
        }.getOrNull()
    }
}
