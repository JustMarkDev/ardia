package com.ardia.android.browse

import android.webkit.WebView
import com.ardia.browser.BrowserUrl
import com.ardia.browser.Page
import com.ardia.mobile.HiddenElements
import java.util.WeakHashMap
import kotlin.coroutines.resume
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.flatMapLatest
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import org.json.JSONObject

@OptIn(ExperimentalCoroutinesApi::class)
internal fun <P : Any, D : Any> zapDocuments(surface: Flow<Surface>, pages: Flow<P?>, documents: (P) -> Flow<D>): Flow<D?> =
    combine(surface, pages) { current, shown -> shown.takeIf { current == Surface.Browsing } }
        .distinctUntilChanged()
        .flatMapLatest { shown -> shown?.let(documents) ?: flowOf(null) }
        .distinctUntilChanged()

data class ZapState(
    val host: String,
    val selector: String? = null,
    val matches: Int = 0,
    val canWider: Boolean = false,
    val canNarrower: Boolean = false,
    val canUndo: Boolean = false,
    val hiddenThisSession: Int = 0,
)

class ElementZapController(private val browser: Browser, private val scope: CoroutineScope) {
    private val elements: HiddenElements by lazy { browser.store.core.hiddenElements() }
    private val stateFlow = MutableStateFlow<ZapState?>(null)
    val state: StateFlow<ZapState?> = stateFlow.asStateFlow()
    private val countsFlow = MutableStateFlow<Map<String, Int>>(emptyMap())
    val hiddenCounts: StateFlow<Map<String, Int>> = countsFlow.asStateFlow()

    private var session: ZapSession? = null
    private var page: Page? = null
    private var polling: Job? = null
    private var lastSerial = 0L

    fun watch() {
        scope.launch {
            zapDocuments(browser.surface, browser.shownPage) { shown ->
                shown.state.map { Triple(shown, it.url, it.loadCompletions) }
            }.collectLatest { document ->
                if (document == null) {
                    done()
                    return@collectLatest
                }
                val (shown, url, _) = document
                val zapping = page
                if (zapping != null && (shown !== zapping || hostOf(url) != session?.host)) done()
                applyStored(shown)
                if (page === shown) {
                    lastSerial = 0
                    evaluate(shown, ZapScripts.picker) {}
                }
            }
        }
    }

    fun hostOf(url: String?): String? = url?.takeIf(BrowserUrl::isWeb)?.let(BrowserUrl::host)?.let(NightShadeController::siteOf)

    suspend fun refreshCount(host: String?): Int {
        val site = host?.let(NightShadeController::siteOf) ?: return 0
        val count = runCatching { elements.list(site).size }.getOrDefault(0)
        countsFlow.value = countsFlow.value + (site to count)
        return count
    }

    fun start(target: Page) {
        val host = hostOf(target.state.value.url) ?: return
        if (browser.surface.value != Surface.Browsing || browser.shownPage.value !== target) return
        done()
        page = target
        session = ZapSession(host)
        lastSerial = 0
        stateFlow.value = ZapState(host)
        evaluate(target, ZapScripts.picker) {}
        polling = scope.launch {
            while (isActive && page === target) {
                delay(POLL_MILLIS)
                val raw = evaluateNow(target, ZapScripts.POLL) ?: continue
                picked(target, raw)
            }
        }
    }

    fun wider() = remark { it.wider() }

    fun narrower() = remark { it.narrower() }

    fun hide() {
        val current = session ?: return
        val target = page ?: return
        val selector = current.selector ?: return
        scope.launch {
            val added = runCatching { elements.add(current.host, selector) }.isSuccess
            if (!added) {
                browser.notice("Couldn't hide this item")
                return@launch
            }
            current.hid(selector)
            evaluate(target, ZapScripts.mark(null)) {}
            applyStored(target)
            publish(current, 0)
        }
    }

    fun undo() {
        val current = session ?: return
        val target = page ?: return
        val selector = current.undo() ?: return
        scope.launch {
            runCatching { elements.remove(current.host, selector) }
            applyStored(target)
            publish(current, 0)
        }
    }

    fun done() {
        polling?.cancel()
        polling = null
        page?.let { evaluate(it, ZapScripts.STOP) {} }
        page = null
        session = null
        stateFlow.value = null
    }

    fun showHidden(host: String?, target: Page?) {
        val site = host?.let(NightShadeController::siteOf) ?: return
        scope.launch {
            runCatching { elements.clearForHost(site) }
            countsFlow.value = countsFlow.value + (site to 0)
            target?.let { applyStored(it) }
        }
    }

    private suspend fun applyStored(target: Page) {
        val host = hostOf(target.state.value.url) ?: return
        val selectors = runCatching { elements.list(host).map { it.selector } }.getOrDefault(emptyList()).filter(ZapSelector::isClean)
        currentCoroutineContext().ensureActive()
        if (hostOf(target.state.value.url) != host) return
        countsFlow.value = countsFlow.value + (host to selectors.size)
        evaluate(target, ZapScripts.hide(selectors)) {}
    }

    private fun picked(target: Page, raw: String) {
        val current = session ?: return
        val json = runCatching { JSONObject(raw) }.getOrNull() ?: return
        val serial = json.optLong("serial")
        if (serial == lastSerial) return
        lastSerial = serial
        val chain = json.optJSONArray("chain") ?: return
        val nodes = (0 until chain.length()).mapNotNull { index ->
            val node = chain.optJSONObject(index) ?: return@mapNotNull null
            val classes = node.optJSONArray("classes")
            ZapNode(
                tag = node.optString("tag"),
                id = node.optString("id"),
                classes = if (classes == null) emptyList() else (0 until classes.length()).map(classes::optString),
                nth = node.optInt("nth", 1),
            )
        }
        current.pick(nodes)
        mark(target, current)
    }

    private fun remark(change: (ZapSession) -> String?) {
        val current = session ?: return
        val target = page ?: return
        change(current)
        mark(target, current)
    }

    private fun mark(target: Page, current: ZapSession) {
        evaluate(target, ZapScripts.mark(current.selector)) { result -> publish(current, result?.toIntOrNull() ?: 0) }
    }

    private fun publish(current: ZapSession, matches: Int) {
        if (session !== current) return
        stateFlow.value = ZapState(
            host = current.host,
            selector = current.selector,
            matches = matches,
            canWider = current.canWider,
            canNarrower = current.canNarrower,
            canUndo = current.canUndo,
            hiddenThisSession = current.hiddenCount,
        )
    }

    private fun evaluate(target: Page, script: String, then: (String?) -> Unit) {
        val web = target.view.value as? WebView ?: return then(null)
        web.evaluateJavascript(script) { then(it?.takeIf { value -> value != "null" }) }
    }

    private suspend fun evaluateNow(target: Page, script: String): String? = suspendCancellableCoroutine { continuation ->
        evaluate(target, script) { if (continuation.isActive) continuation.resume(it) }
    }

    companion object {
        private const val POLL_MILLIS = 200L
        private val controllers = WeakHashMap<Browser, ElementZapController>()

        fun of(browser: Browser): ElementZapController = synchronized(controllers) {
            controllers.getOrPut(browser) {
                ElementZapController(browser, CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)).also { it.watch() }
            }
        }
    }
}
