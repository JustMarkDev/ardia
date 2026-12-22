package com.ardia.browser

import android.annotation.SuppressLint
import android.content.ActivityNotFoundException
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Rect
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.util.Log
import android.view.Choreographer
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.webkit.CookieManager
import android.webkit.MimeTypeMap
import android.webkit.URLUtil
import android.webkit.WebSettings
import android.webkit.WebView
import androidx.webkit.JavaScriptReplyProxy
import androidx.webkit.Navigation
import androidx.webkit.NavigationListener
import androidx.webkit.Page as NavigationPage
import androidx.webkit.ScriptHandler
import androidx.webkit.UserAgentMetadata
import androidx.webkit.WebSettingsCompat
import androidx.webkit.WebMessageCompat
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import java.util.concurrent.Executor
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicInteger
import kotlin.coroutines.resume
import kotlin.math.min
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.channels.BufferOverflow
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asSharedFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject

internal class WebViewPage(
    override val id: String,
    override val isPrivate: Boolean,
    internal val engine: DevelopmentWebViewEngine,
    setup: PageSetup,
    private var popup: PopupRequest?,
) : Page, DiscardablePage {
    private val mutableState = MutableStateFlow(PageState(url = setup.url, title = setup.title))
    private val mutableView = MutableStateFlow<View?>(null)
    private val mutableRequest = MutableStateFlow<PageRequest?>(null)
    private val mutableFind = MutableStateFlow<FindResult?>(null)
    internal val mutableFullscreen = MutableStateFlow<FullscreenVideo?>(null)
    private val mutableEvents = MutableSharedFlow<PageEvent>(extraBufferCapacity = 32, onBufferOverflow = BufferOverflow.DROP_OLDEST)

    override val state: StateFlow<PageState> = mutableState.asStateFlow()
    override val view: StateFlow<View?> = mutableView.asStateFlow()
    override val request: StateFlow<PageRequest?> = mutableRequest.asStateFlow()
    override val find: StateFlow<FindResult?> = mutableFind.asStateFlow()
    override val fullscreen: StateFlow<FullscreenVideo?> = mutableFullscreen.asStateFlow()
    override val events: SharedFlow<PageEvent> = mutableEvents.asSharedFlow()

    private var webView: WebView? = null
    internal val webViewOrNull: WebView? get() = webView
    private var savedBundle: Bundle? = setup.savedState?.let(PageStateBundles::read)
    private var firstVisit: VisitKind? = setup.firstVisit
    private var pendingUrl: String? = null
    private var desktopSite = savedBundle?.getBoolean(DESKTOP_SITE_KEY, false) ?: false
    private var desktopHost: String? = setup.url?.takeIf { savedBundle?.containsKey(DESKTOP_SITE_KEY) == true }?.let(BrowserUrl::host)
    private val processRecovery = PageProcessRecovery()
    private var released = false
    private var systemUserAgent = ""
    private var filterHandler: ScriptHandler? = null
    private var desktopViewportHandler: ScriptHandler? = null
    private var nightShadeHandler: ScriptHandler? = null
    private val scriptlets = PageScriptlets<Navigation>(register = { script -> webView?.let { registerScriptlets(it, script) } }, post = { engine.mainHandler.post(it) }, policyFor = ::scriptletsFor)
    private var nightShadeSource: String? = null
    private var nightShadeUrl: String? = null
    private var desktopRewritesShown = 0
    private var desktopStartShown = false
    private var desktopFinishedWidth: Double? = null
    private var desktopLoad = 0
    private var scrollAtDiscard: Int? = null
    private var restoringScroll: Int? = null
    private var installedStart: List<String>? = null
    private var installedEnd: List<String>? = null
    private var installedBundle: String? = null
    private val progressThrottle = ProgressThrottle()
    private val scrollTracker = ScrollDirectionTracker()
    private var scrollSource: String? = ROOT_SCROLLER
    private var isNavigatingHistory = false
    private var refusedCertificate: CertificateRefusal? = null
    private val mainHandler = Handler(Looper.getMainLooper())
    private val launchGate = PageLaunchGate()
    internal var filterReadyTimeoutMs: Long = PageFilter.DEFAULT_READY_TIMEOUT_MS
    internal var webViewFactory: ((android.content.Context) -> WebView)? = null
    private val blobs = PageBlobs({ mainHandler.post(it) })
    private var mediaDocument: PageMediaDocument<JavaScriptReplyProxy>? = null
    private fun isCurrentMediaFrame(reply: JavaScriptReplyProxy): Boolean = mediaDocument?.admits(reply) == true
    internal val media = PageMedia(id, isPrivate, mainHandler, engine::mediaHeard, engine::mediaEvent, engine::mediaKeepsPlaying, ::isCurrentMediaFrame) {
        sound.reset()
        engine.mediaDocumentStarted(id)
    }
    private val sound = PageSound<JavaScriptReplyProxy>(
        { frame, text -> if (isCurrentMediaFrame(frame)) frame.postMessage(text) },
        SystemClock::elapsedRealtime,
    ) { engine.soundChanged() }

    internal val isSounding: Boolean get() = sound.isSounding

    internal fun pauseSound() = sound.pause()

    internal fun forgetSilentSound() = sound.forgetSilentFrames()
    private val clearHistoryNavigationRunnable = Runnable {
        isNavigatingHistory = false
        webView?.let {
            scrollTracker.snapTo(it.scrollY.toDouble())
            scrollSource = ROOT_SCROLLER
        }
    }
    private var pendingVisit: VisitKind? = null
    private var unvisited: Pair<String, VisitKind>? = savedBundle?.let(::readUnvisited)
    private val coverNavigation = PageCoverNavigation<Navigation, NavigationPage>(SystemClock::uptimeMillis)
    internal val coverNavigationAborted = coverNavigation.aborted

    internal fun hasPendingCoverNavigation(web: WebView): Boolean =
        web === webView && coverNavigation.isPending

    @SuppressLint("RequiresFeature")
    private fun observeNavigation(web: WebView): Boolean {
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.NAVIGATION_LISTENER)) return false
        val mainInline = Executor { task ->
            if (Looper.myLooper() == Looper.getMainLooper()) task.run() else engine.mainHandler.post(task)
        }
        WebViewCompat.addNavigationListener(web, mainInline, object : NavigationListener {
            override fun onNavigationStarted(navigation: Navigation) {
                if (web !== webView) return
                if (!navigation.isSameDocument) update(PageState::nextNavigation)
                coverNavigation.navigationStarted(navigation, navigation.url, navigation.isSameDocument)
                if (engine.supportsDocumentStartScripts) {
                    scriptlets.navigationStarted(navigation, navigation.url, navigation.isSameDocument)
                }
            }

            override fun onNavigationRedirected(navigation: Navigation) {
                if (web !== webView) return
                coverNavigation.navigationRedirected(navigation, navigation.url)
                if (engine.supportsDocumentStartScripts) {
                    scriptlets.navigationRedirected(navigation, navigation.url)
                }
            }

            override fun onNavigationCompleted(navigation: Navigation) {
                if (web !== webView) return
                coverNavigation.navigationCompleted(navigation, navigation.didCommit(), navigation.didCommitErrorPage(), navigation.page)
                if (engine.supportsDocumentStartScripts) {
                    scriptlets.navigationCompleted(navigation, navigation.url, navigation.didCommit(), navigation.isSameDocument)
                }
            }

            override fun onPageLoadEvent(page: NavigationPage) {
                if (web === webView) coverNavigation.pageLoadEvent(page)
            }

            override fun onPageDeleted(page: NavigationPage) {
                if (web === webView) coverNavigation.pageDeleted(page)
            }
        })
        return true
    }
    private var lastCommitAt = Long.MIN_VALUE / 2
    internal var startedDocuments = 0L
        private set
    internal var visibleDocument = 0L
        private set
    private var lastCommittedUrl: String? = null
    internal val logins = com.ardia.logins.PageLogins(engine.appContext, isPrivate, committedUrl = { lastCommittedUrl }, tabId = id)
    private var failedUrl: String? = null
    private var titledUrl: String? = setup.url.takeIf { setup.title.isNotBlank() }
    private var findQuery = ""
    private var lastTouchX = 0f
    private val pageTouched = MutableStateFlow(false)
    private var touchReleasedAt = Long.MIN_VALUE
    private var lastScrolledAt = 0L
    private var bottomCheckPending = false
    private var footerClearanceDp = 0f
    private val mutableScrollRevision = MutableStateFlow(0L)
    override val scrollRevision: StateFlow<Long> = mutableScrollRevision
    private var toneCopies = 0
    private var lastTouchY = 0f
    internal val answeredSignIns = HashSet<String>()
    internal var lastToneRoute: CaptureRoute? = null
    internal var viewVersion = 0L
        private set
    private var viewMovedOnce: ((version: Long) -> Unit)? = null

    internal val viewIdentity: Int get() = webView?.let(System::identityHashCode) ?: 0

    internal fun whenViewMoves(moved: (version: Long) -> Unit) {
        viewMovedOnce = moved
    }

    private fun viewMoved() {
        viewVersion += 1
        val moved = viewMovedOnce ?: return
        viewMovedOnce = null
        moved(viewVersion)
    }
    private var reportsContent = false
    private var nextVisualStateRequest = 1L

    @Volatile
    internal var filterPageUrl: String? = setup.url

    @Volatile
    internal var sawInsecureContent = false
    private val blockedCount = AtomicInteger()
    private val blockedFlushPending = AtomicBoolean()
    private val reachedSchemes = java.util.concurrent.ConcurrentHashMap<String, Int>()

    override val isLive: Boolean get() = webView != null

    private fun sizeLikeShownPage(web: WebView) {
        val (width, height) = engine.pageSize ?: return
        if (web.parent != null || width <= 0 || height <= 0) return
        web.measure(View.MeasureSpec.makeMeasureSpec(width, View.MeasureSpec.EXACTLY), View.MeasureSpec.makeMeasureSpec(height, View.MeasureSpec.EXACTLY))
        web.layout(0, 0, width, height)
    }

    override fun makeLive() {
        if (webView != null || released) return
        if (!processRecovery.loadsWhenMadeLive(isShownNow())) return
        val web = webViewFactory?.invoke(engine.appContext) ?: engine.createWebView(isPrivate)
        try {
            configure(web)
            sizeLikeShownPage(web)
        } catch (error: Throwable) {
            runCatching { web.destroy() }
            throw error
        }
        webView = web
        engine.webViewReady(web)
        mutableView.value = web
        viewMoved()
        val zoom = engine.sitePreferences.pageZoom(mutableState.value.host, isPrivate) ?: 1.0
        web.settings.textZoom = (zoom * 100).roundToInt()
        update { it.copy(isLive = true, pageZoom = zoom, isDesktopSite = desktopSite) }
        processRecovery.reloadStarted()
        val popup = popup
        this.popup = null
        failedUrl = null
        if (popup != null) {
            savedBundle = null
            pendingUrl = null
            firstVisit = null
            pendingVisit = VisitKind.Link
            installScriptlets(web, popup.url ?: "")
            val transport = popup.transport.obj as? WebView.WebViewTransport
            transport?.webView = web
            popup.transport.sendToTarget()
            return
        }
        val url = mutableState.value.url
        val hasInitialLoad = pendingUrl != null || savedBundle != null || (url != null && BrowserUrl.scheme(url) != BrowserUrl.BROWSE_SCHEME)
        if (hasInitialLoad) {
            beginInitialLoad(web)
        } else {
            firstVisit = null
        }
    }

    private fun beginInitialLoad(web: WebView) {
        launchGate.begin(engine.filterFor(isPrivate), filterReadyTimeoutMs) {
            if (!released && webView === web) performInitialLoad(web)
        }
    }

    private fun performInitialLoad(web: WebView) {
        val saved = savedBundle
        savedBundle = null
        val url = mutableState.value.url
        val pending = pendingUrl
        pendingUrl = null
        failedUrl = null
        val initialVisit = firstVisit
        firstVisit = null
        when {
            pending != null -> {
                if (saved != null) restore(web, saved, url)
                navigate(web, pending, VisitKind.Typed)
            }
            saved != null && restore(web, saved, url) -> {
                restoringScroll = scrollAtDiscard
                Log.i(LOG_TAG, "recreate $id from saved state, scroll at discard ${scrollAtDiscard ?: "unknown"}")
            }
            url != null && BrowserUrl.scheme(url) != BrowserUrl.BROWSE_SCHEME -> navigate(web, url, initialVisit ?: VisitKind.Restored)
        }
    }

    override fun discard() {
        val web = webView ?: return
        if (!launchGate.isWaiting) {
            savedBundle = Bundle().also { saveInto(web, it) }
            scrollAtDiscard = web.scrollY
            Log.i(LOG_TAG, "discard $id at scroll ${web.scrollY} of ${(web.contentHeight * web.resources.displayMetrics.density).toInt()}")
        }
        tearDown(web)
    }

    internal fun release() {
        released = true
        launchGate.close()
        webView?.let(::tearDown)
        savedBundle = null
        popup = null
    }

    override fun close() = engine.close(id)

    override fun load(url: String) {
        processRecovery.personOpened()
        failedUrl = null
        update { it.copy(failure = null) }
        val web = webView
        if (web == null) {
            pendingUrl = url
            update { it.copy(url = url) }
            if (isShownNow()) makeLive()
            return
        }
        val filter = engine.filterFor(isPrivate)
        if (launchGate.isWaiting) {
            pendingUrl = url
            update { it.copy(url = url) }
            if (filter == null || filter.isReady) {
                launchGate.cancel()
                performInitialLoad(web)
            } else {
                beginInitialLoad(web)
            }
            return
        }
        if (filter != null && !filter.isReady && web.url == null) {
            pendingUrl = url
            update { it.copy(url = url) }
            beginInitialLoad(web)
            return
        }
        navigate(web, url, VisitKind.Typed)
    }

    override fun reload() {
        processRecovery.personReloaded()
        failedUrl = null
        update { it.copy(failure = null) }
        val web = webView
        if (web == null) {
            revivedForNavigation()
            return
        }
        if (launchGate.isWaiting) return
        val current = web.url
        if (current == null) {
            val url = mutableState.value.url ?: return
            val filter = engine.filterFor(isPrivate)
            if (filter != null && !filter.isReady) {
                pendingUrl = url
                beginInitialLoad(web)
            } else {
                navigate(web, url, VisitKind.Typed)
            }
            return
        }
        clearHistoryNavigationGuard()
        pendingVisit = null
        prepareAppNavigation(web, current)
        web.reload()
    }

    override fun stop() {
        launchGate.cancel()
        coverNavigation.stopped()
        webView?.stopLoading()
        finishStoppedNavigation()
    }

    internal fun navigationAborted(web: WebView, url: String) {
        val current = mutableState.value
        if (web === webView && current.isLoading && current.url == url && filterPageUrl == url && url != lastCommittedUrl) {
            finishStoppedNavigation()
        }
    }

    private fun finishStoppedNavigation() {
        val committedUrl = lastCommittedUrl
        if (committedUrl != null && committedUrl != mutableState.value.url) {
            filterPageUrl = committedUrl
            val zoom = engine.sitePreferences.pageZoom(BrowserUrl.host(committedUrl), isPrivate) ?: 1.0
            webView?.settings?.textZoom = (zoom * 100).roundToInt()
            viewMoved()
            update {
                it.copy(
                    url = committedUrl, isLoading = false, progress = 0f, pageZoom = zoom,
                    security = securityOf(committedUrl),
                )
            }
        } else {
            update { it.copy(isLoading = false, progress = 0f) }
        }
        if (committedUrl != null && ErrorPages.takesFromPage(failedUrl)) {
            webView?.let { web ->
                val generation = mutableState.value.navigationGeneration
                web.post {
                    if (web === webView && generation == mutableState.value.navigationGeneration && web.url == committedUrl) readPageLook(web)
                }
            }
        }
    }

    override fun goBack(): Boolean = goBy(-1)

    override fun goForward(): Boolean = goBy(1)

    override fun visitDespiteCertificate(token: String): Boolean {
        val shown = mutableState.value.failure?.certificateVisitToken
        val address = engine.certificateExceptions.approve(refusedCertificate, token, shown, isPrivate) ?: return false
        refusedCertificate = null
        load(address)
        return true
    }

    internal val awaitsProcessReload: Boolean get() = processRecovery.awaitsReload

    internal val revivesWhenShown: Boolean get() = processRecovery.revivesWhenShown(pendingUrl != null)

    private fun isShownNow(): Boolean = engine.isShown(id)

    private fun revivedForNavigation(): WebView? {
        processRecovery.reloadStarted()
        makeLive()
        return webView
    }

    private fun goBy(step: Int): Boolean {
        processRecovery.personReloaded()
        val web = webView ?: revivedForNavigation() ?: return false
        if (!web.canGoBackOrForward(step)) return false
        failedUrl = null
        isNavigatingHistory = true
        scheduleClearHistoryNavigation(HISTORY_NAVIGATION_GUARD_MILLIS)
        scrollTracker.snapTo(web.scrollY.toDouble())
        scrollSource = ROOT_SCROLLER
        update { it.copy(failure = null, scrollDirection = ScrollDirection.Up) }
        val list = web.copyBackForwardList()
        list.getItemAtIndex(list.currentIndex + step)?.url?.let { prepareAppNavigation(web, it) }
        pendingVisit = VisitKind.BackForward
        web.goBackOrForward(step)
        return true
    }

    override fun find(text: String) {
        val web = webView ?: return
        findQuery = text
        if (text.isEmpty()) {
            web.clearMatches()
            mutableFind.value = FindResult("", -1, 0, true)
            return
        }
        if (mutableFind.value?.query != text) web.clearMatches()
        mutableFind.value = FindResult(text, -1, 0, false)
        web.findAllAsync(text)
    }

    override fun findNext() {
        if (findQuery.isNotEmpty()) webView?.findNext(true)
    }

    override fun findPrevious() {
        if (findQuery.isNotEmpty()) webView?.findNext(false)
    }

    override fun endFind() {
        findQuery = ""
        webView?.clearMatches()
        mutableFind.value = null
    }

    override fun setPageZoom(zoom: Double) {
        val clamped = PageZoom.clamp(zoom)
        applyZoom(clamped)
        mutableState.value.host?.let { engine.sitePreferences.setPageZoom(it, isPrivate, if (clamped == 1.0) null else clamped) }
    }

    override fun zoomIn() {
        PageZoom.next(mutableState.value.pageZoom)?.let(::setPageZoom)
    }

    override fun zoomOut() {
        PageZoom.previous(mutableState.value.pageZoom)?.let(::setPageZoom)
    }

    override fun setDesktopSite(enabled: Boolean) {
        if (desktopSite == enabled) return
        desktopSite = enabled
        update { it.copy(isDesktopSite = enabled) }
        val web = webView ?: return
        applyUserAgent(web)
        val current = web.url?.takeIf(BrowserUrl::isWeb)
        if (current == null || failedUrl != null) {
            reload()
            return
        }
        traceDesktop("switched ${if (enabled) "on" else "off"}: loading $current again as a new navigation, so no saved page scale is restored")
        pendingVisit = null
        prepareAppNavigation(web, current)
        web.loadUrl(current)
    }

    override fun download(url: String, fileName: String?) {
        emitDownload(url, webView?.settings?.userAgentString, null, null, -1, fileName)
    }

    override suspend fun readableContent(): ReadableContent {
        val script = withContext(Dispatchers.IO) { engine.scripts.reader }
        val raw = withContext(Dispatchers.Main.immediate) {
            val web = webView ?: throw ReadableContentException(ReadableContentException.Reason.PageNotLoaded)
            evaluate(web, PageScripts.readerCall(script))
        }
        val json = PageScripts.decodeEvaluationResult(raw) ?: throw ReadableContentException(ReadableContentException.Reason.NotReadable)
        return withContext(Dispatchers.Default) {
            runCatching { ReadableContent.fromJson(json) }.getOrElse { throw ReadableContentException(ReadableContentException.Reason.NotReadable) }
        }
    }

    override suspend fun snapshot(maxWidth: Int, windowCopy: Boolean): Capture? = withContext(Dispatchers.Main.immediate) {
        val web = webView ?: return@withContext null
        if (mutableState.value.url == null) return@withContext null
        if (!ErrorPages.capturable(mutableState.value.failure)) return@withContext null
        if (web.parent == null && !web.isAttachedToWindow) {
            return@withContext engine.parked(web) {
                repeat(PARKED_FRAMES) { awaitPaintedFrame(web) }
                if (webView === web) drawSnapshot(web, maxWidth, windowCopy) else null
            }
        }
        drawSnapshot(web, maxWidth, windowCopy)
    }

    private suspend fun drawSnapshot(web: WebView, maxWidth: Int, windowCopy: Boolean): Capture? {
        if (!PageCapture.isDrawable(web)) return null
        return captureSnapshot(web, maxWidth, windowCopy)
    }

    private suspend fun captureSnapshot(web: WebView, maxWidth: Int, windowCopy: Boolean): Capture? = withContext(Dispatchers.Main.immediate) {
        repeat(DRAW_ATTEMPTS) { attempt ->
            if (webView !== web || !PageCapture.isDrawable(web)) return@withContext null
            val region = Rect(0, 0, web.width, web.height)
            val (width, height) = snapshotSize(region, maxWidth)
            val nativeScale = (windowCopy || attempt > 0) && PageCapture.isVisible(web) &&
                region.width().toLong() * region.height() <= MAX_VISIBLE_CAPTURE_PIXELS
            val drawn = if (nativeScale) {
                PageCapture.drawAtNativeScale(web, region, width, height)
            } else {
                PageCapture.drawView(web, region, width, height)
            }
            if (!isSuspect(web, drawn)) return@withContext Capture(drawn, CaptureRoute.ViewDraw)
            drawn.recycle()
            if (attempt < DRAW_ATTEMPTS - 1) awaitPaintedFrame(web)
        }
        if (!windowCopy || webView !== web || !PageCapture.windowCopyIsTrustworthy(web)) return@withContext null
        val region = Rect(0, 0, web.width, web.height)
        val (width, height) = snapshotSize(region, maxWidth)
        val version = viewVersion
        val copied = PageCapture.copyWindow(web, region, width, height) ?: return@withContext null
        if (webView !== web || viewVersion != version || isSuspect(web, copied)) {
            copied.recycle()
            return@withContext null
        }
        Capture(copied, CaptureRoute.WindowCopy)
    }

    private fun snapshotSize(region: Rect, maxWidth: Int): Pair<Int, Int> {
        val scale = min(1f, maxWidth.toFloat() / region.width())
        return (region.width() * scale).roundToInt().coerceAtLeast(1) to (region.height() * scale).roundToInt().coerceAtLeast(1)
    }

    override suspend fun sampleTone(topInset: Int, bottomInset: Int): PageTone? = withContext(Dispatchers.Main.immediate) {
        lastToneRoute = null
        val web = webView ?: return@withContext null
        if (!ErrorPages.capturable(mutableState.value.failure)) return@withContext null
        val route = toneRoute(web) ?: return@withContext null
        if (!PageCapture.isDrawable(web)) return@withContext null
        val width = web.width
        val height = web.height
        val band = (ToneSampler.BAND_HEIGHT_DP * web.resources.displayMetrics.density).roundToInt().coerceAtLeast(1)
        if (height <= topInset + bottomInset + band * 3) return@withContext null
        val top = Rect(0, topInset + 1, width, topInset + 1 + band)
        val bottomEdge = height - bottomInset - band - 2
        val bottom = Rect(0, bottomEdge, width, bottomEdge + band)
        val origin = IntArray(2).also(web::getLocationInWindow)
        val currentOrigin = IntArray(2)
        val scrollX = web.scrollX
        val scrollY = web.scrollY
        val scrolled = mutableScrollRevision.value
        val contentVersion = viewVersion
        val unchanged = {
            web.getLocationInWindow(currentOrigin)
            webView === web && viewVersion == contentVersion &&
                web.width == width && web.height == height && web.scrollX == scrollX && web.scrollY == scrollY &&
                mutableScrollRevision.value == scrolled && currentOrigin.contentEquals(origin) && currentToneRoute(web) == route
        }
        lastToneRoute = route
        val topPixels = sampleBand(web, top, route) ?: return@withContext null
        if (!unchanged()) return@withContext null
        val bottomPixels = sampleBand(web, bottom, route) ?: return@withContext null
        if (!unchanged()) return@withContext null
        val tone = PageTone(ToneSampler.dominant(topPixels), ToneSampler.dominant(bottomPixels), ToneSampler.shade(topPixels), ToneSampler.shade(bottomPixels))
        if (tone == PageTone()) null else tone
    }

    override suspend fun awaitToneSettled(): Boolean = withContext(Dispatchers.Main.immediate) {
        val web = webView ?: return@withContext false
        val asked = SystemClock.uptimeMillis()
        var stableSince = asked
        var frame = IntArray(4)
        val current = IntArray(4)
        while (SystemClock.uptimeMillis() - asked < ToneRoute.MOTION_WAIT_MILLIS) {
            if (webView !== web || !PageCapture.isDrawable(web)) return@withContext false
            web.getLocationInWindow(current)
            current[2] = web.width
            current[3] = web.height
            val now = SystemClock.uptimeMillis()
            if (!current.contentEquals(frame)) {
                frame = current.copyOf()
                stableSince = now
            }
            if (!pageTouched.value && now - lastScrolledAt >= ToneRoute.SCROLL_SETTLE_MILLIS && now - stableSince >= ToneRoute.SCROLL_SETTLE_MILLIS) return@withContext true
            delay(ToneRoute.MOTION_POLL_MILLIS)
        }
        false
    }

    override suspend fun awaitToneRetryAfterTouch(startedAt: Long): Boolean = withContext(Dispatchers.Main.immediate) {
        val web = webView ?: return@withContext false
        if (!PageCapture.isDrawable(web)) return@withContext false
        if (pageTouched.value) {
            pageTouched.first { !it }
        } else if (touchReleasedAt < startedAt) {
            return@withContext false
        }
        webView === web && PageCapture.isDrawable(web)
    }

    private fun currentToneRoute(web: WebView): CaptureRoute? =
        ToneRoute.of(PageCapture.windowCopyIsTrustworthy(web), pageTouched.value, SystemClock.uptimeMillis() - lastScrolledAt)

    private suspend fun toneRoute(web: WebView): CaptureRoute? {
        val asked = SystemClock.uptimeMillis()
        while (true) {
            if (webView !== web) return null
            currentToneRoute(web)?.let { return it }
            if (SystemClock.uptimeMillis() - asked >= ToneRoute.MOTION_WAIT_MILLIS) return null
            delay(ToneRoute.MOTION_POLL_MILLIS)
        }
    }

    private suspend fun sampleBand(web: WebView, region: Rect, route: CaptureRoute): IntArray? {
        val picture = when (route) {
            CaptureRoute.WindowCopy -> {
                val cookie = toneCopies++
                android.os.Trace.beginAsyncSection("ardia:tone window copy", cookie)
                try {
                    PageCapture.copyWindow(web, region, ToneSampler.SAMPLE_WIDTH, ToneSampler.SAMPLE_HEIGHT)
                } finally {
                    android.os.Trace.endAsyncSection("ardia:tone window copy", cookie)
                }
            }
            CaptureRoute.ViewDraw -> {
                android.os.Trace.beginSection("ardia:tone view draw")
                try {
                    PageCapture.drawView(web, region, ToneSampler.SAMPLE_WIDTH, ToneSampler.SAMPLE_HEIGHT)
                } finally {
                    android.os.Trace.endSection()
                }
            }
        } ?: return null
        return try {
            PageCapture.pixels(picture).takeUnless { CaptureCheck.isBlank(it, blackIsBlank = false) }
        } finally {
            picture.recycle()
        }
    }

    private fun isSuspect(web: WebView, picture: Bitmap): Boolean =
        PageCapture.isBlank(picture, blackIsBlank = true) ||
            (hasPendingCoverNavigation(web) && PageCapture.isEmptyNavigationFrame(picture)) ||
            (reportsContent && PageCapture.isNearlyUniform(picture))

    @SuppressLint("RequiresFeature")
    private suspend fun awaitPaintedFrame(web: WebView) {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.VISUAL_STATE_CALLBACK)) {
            withTimeoutOrNull(VISUAL_STATE_WAIT_MILLIS) {
                suspendCancellableCoroutine { continuation ->
                    WebViewCompat.postVisualStateCallback(web, nextVisualStateRequest++) { if (continuation.isActive) continuation.resume(Unit) }
                }
            }
        }
        withTimeoutOrNull(FRAME_WAIT_MILLIS) {
            suspendCancellableCoroutine { continuation ->
                val callback = Choreographer.FrameCallback { if (continuation.isActive) continuation.resume(Unit) }
                Choreographer.getInstance().postFrameCallback(callback)
                continuation.invokeOnCancellation { Choreographer.getInstance().removeFrameCallback(callback) }
            }
        }
    }

    override fun saveState(): ByteArray? {
        val bundle = if (launchGate.isWaiting) {
            savedBundle
        } else {
            webView?.let { web -> Bundle().also { saveInto(web, it) } } ?: savedBundle
        } ?: return null
        return PageStateBundles.write(bundle)
    }

    internal fun applySitePreferences() {
        val web = webView ?: return
        val host = mutableState.value.host
        installNightShade(web, nightShadeUrl ?: web.url)
        applyNightShade(web, engine.sitePreferences.nightShade(host, isPrivate))
        applyZoom(engine.sitePreferences.pageZoom(host, isPrivate) ?: 1.0)
    }

    @SuppressLint("SetJavaScriptEnabled", "ClickableViewAccessibility", "RequiresFeature")
    private fun configure(web: WebView) {
        with(web.settings) {
            systemUserAgent = userAgentString
            javaScriptEnabled = true
            domStorageEnabled = true
            setSupportMultipleWindows(true)
            javaScriptCanOpenWindowsAutomatically = false
            builtInZoomControls = true
            displayZoomControls = false
            useWideViewPort = true
            loadWithOverviewMode = true
            allowFileAccess = false
            allowContentAccess = false
            setGeolocationEnabled(true)
            mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
            mediaPlaybackRequiresUserGesture = true
            if (WebViewFeature.isFeatureSupported(WebViewFeature.ALGORITHMIC_DARKENING)) {
                WebSettingsCompat.setAlgorithmicDarkeningAllowed(this, false)
            }
            if (WebViewFeature.isFeatureSupported(WebViewFeature.HYPERLINK_CONTEXT_MENU_ITEMS)) {
                WebSettingsCompat.setHyperlinkContextMenuItems(this, WebSettingsCompat.HYPERLINK_CONTEXT_MENU_DISABLED)
            }
        }
        applyUserAgent(web)
        CookieManager.getInstance().setAcceptThirdPartyCookies(web, false)
        web.webViewClient = WebViewPageClient(this)
        web.webChromeClient = WebViewPageChromeClient(this)
        val listens = observeNavigation(web)
        coverNavigation.listening(listens)
        scriptlets.listening(listens)
        web.setDownloadListener { url, userAgent, contentDisposition, mimeType, contentLength ->
            if (web === webView) coverNavigation.legacyDownload(url)
            emitDownload(url, userAgent, contentDisposition, mimeType, contentLength)
        }
        web.setFindListener { ordinal, count, isDone ->
            if (findQuery.isNotEmpty()) mutableFind.value = FindResult(findQuery, if (count == 0) -1 else ordinal, count, isDone)
        }
        web.setOnTouchListener { _, event ->
            if (event.actionMasked == MotionEvent.ACTION_DOWN) {
                lastTouchX = event.x
                lastTouchY = event.y
                pageTouched.value = true
                scrollTracker.touched(event.rawY.toDouble())
                if (isNavigatingHistory) {
                    isNavigatingHistory = false
                    mainHandler.removeCallbacks(clearHistoryNavigationRunnable)
                    scrollTracker.snapTo(web.scrollY.toDouble())
                    scrollSource = ROOT_SCROLLER
                }
            }
            if (event.actionMasked == MotionEvent.ACTION_MOVE) scrollTracker.dragged(event.rawY.toDouble())
            if (event.actionMasked == MotionEvent.ACTION_UP || event.actionMasked == MotionEvent.ACTION_CANCEL) {
                if (pageTouched.value) {
                    touchReleasedAt = SystemClock.uptimeMillis()
                    pageTouched.value = false
                }
                scrollTracker.released()
            }
            false
        }
        web.setOnLongClickListener { longPressed(web) }
        web.setOnScrollChangeListener { _, _, scrollY, _, _ ->
            if (web === webView) viewMoved()
            scrolled(web, scrollY)
        }
        web.addOnLayoutChangeListener { view, left, top, right, bottom, oldLeft, oldTop, oldRight, oldBottom ->
            if (web === webView && (right - left != oldRight - oldLeft || bottom - top != oldBottom - oldTop)) viewMoved()
            engine.notePageSize(view, right - left, bottom - top)
            if (bottom - top != oldBottom - oldTop) scrollTracker.resized(SystemClock.uptimeMillis())
        }
        installNightShade(web, mutableState.value.url)
        val documents = if (engine.supportsDocumentStartScripts && engine.supportsMessageListener) {
            val generation = media.generation
            PageMediaDocument<JavaScriptReplyProxy>(
                clock = SystemClock::uptimeMillis,
                evaluate = { script -> web.evaluateJavascript(script, null) },
                post = { reply, text -> runCatching { reply.postMessage(text) } },
                later = { delay, resume -> mainHandler.postDelayed(resume, delay) },
                changed = media::documentChanged,
                retire = { reply ->
                    media.forget(reply)
                    sound.forget(reply)
                },
                receive = { reply, isMainFrame, data -> if (!media.heard(data, reply, generation, isMainFrame)) sound.heard(data, reply) },
            ).also { mediaDocument = it }
        } else null
        if (documents != null) {
            WebViewCompat.addDocumentStartJavaScript(web, TouchScrollers.script, setOf("*"))
            WebViewCompat.addDocumentStartJavaScript(web, PageBlobs.script, setOf("*"))
            PageMediaScript.load(engine.appContext.assets, engine.mediaKeepsPlaying())?.let { WebViewCompat.addDocumentStartJavaScript(web, it, setOf("*")) }
            PageVideoButton.load(engine.appContext.assets)?.let { WebViewCompat.addDocumentStartJavaScript(web, it, setOf("*")) }
            WebViewCompat.addDocumentStartJavaScript(web, PageSound.script, setOf("*"))
            WebViewCompat.addDocumentStartJavaScript(web, PageMediaDocument.script, setOf("*"))
            PageMediaParking.watch(web) {
                media.transferring()
                engine.mediaSettleSoon()
            }
        }
        if (engine.supportsMessageListener && com.ardia.logins.LoginStore.isolatedWorldsSupported()) installLogins(web)
        if (engine.supportsMessageListener) {
            WebViewCompat.addWebMessageListener(web, PageScripts.BRIDGE_NAME, setOf("*")) { _, message, origin, isMainFrame, reply ->
                val data = if (message.type == WebMessageCompat.TYPE_STRING) message.data else null
                when {
                    blobs.heard(data, origin.toString(), isMainFrame, reply) { reply.postMessage(it) } -> Unit
                    documents?.heard(reply, isMainFrame, data) == true -> Unit
                    data == "bottomControlsChanged" -> {
                        if (isMainFrame && web === webView && !bottomCheckPending) {
                            val generation = mutableState.value.navigationGeneration
                            bottomCheckPending = true
                            mainHandler.postDelayed({
                                bottomCheckPending = false
                                if (web === webView && mutableState.value.navigationGeneration == generation && ErrorPages.takesFromPage(failedUrl)) readPageLook(web)
                            }, 100L)
                        }
                    }
                    data == PageScripts.NIGHT_SHADE_MESSAGE -> {
                        val host = BrowserUrl.host(origin.toString())
                        val sites = engine.sitePreferences
                        reply.postMessage(PageScripts.nightShadeState(sites.nightShade(host, isPrivate), sites.nightShadeVerdict(host, isPrivate)))
                    }
                    data?.startsWith(PageScripts.NIGHT_SHADE_VERDICT_MESSAGE) == true -> {
                        if (isMainFrame) nightShadeMeasured(web, BrowserUrl.host(origin.toString()), PageScripts.nightShadeVerdict(data))
                    }
                    data?.startsWith(TouchScrollers.INNER_SCROLL_PREFIX) == true -> {
                        if (isMainFrame) TouchScrollers.parseInnerScroll(data)?.let { innerScrolled(web, it) }
                    }
                    else -> TouchScrollers.report(web, data, android.os.SystemClock.uptimeMillis())
                }
            }
        }
    }

    @SuppressLint("RequiresFeature")
    private fun installLogins(web: WebView) {
        val installed = com.ardia.logins.PageLoginScript.install(web, { web === webView }, { data, origin, isMainFrame, reply -> logins.heard(data, origin, isMainFrame, reply, web) }, logins::navigationEvent) { logins.committed(web) }
        logins.listensForCommits = installed?.navigationListener == true
    }

    @SuppressLint("RequiresFeature")
    private fun applyUserAgent(web: WebView) {
        val settings = web.settings
        settings.userAgentString = if (desktopSite) BrowserUserAgent.desktop(systemUserAgent) else BrowserUserAgent.mobile(systemUserAgent)
        if (engine.supportsDocumentStartScripts) {
            if (desktopSite && desktopViewportHandler == null) {
                desktopViewportHandler = WebViewCompat.addDocumentStartJavaScript(web, PageScripts.desktopViewport, setOf("*"))
            } else if (!desktopSite) {
                desktopViewportHandler?.remove()
                desktopViewportHandler = null
            }
        }
        if (!WebViewFeature.isFeatureSupported(WebViewFeature.USER_AGENT_METADATA)) return
        runCatching {
            val major = BrowserUserAgent.chromeMajor(systemUserAgent)
            val brands = listOf(
                UserAgentMetadata.BrandVersion.Builder().setBrand("Chromium").setMajorVersion(major).setFullVersion("$major.0.0.0").build(),
                UserAgentMetadata.BrandVersion.Builder().setBrand("Not)A;Brand").setMajorVersion("99").setFullVersion("99.0.0.0").build(),
            )
            val metadata = UserAgentMetadata.Builder(WebSettingsCompat.getUserAgentMetadata(settings))
                .setBrandVersionList(brands)
                .setMobile(!desktopSite)
                .setPlatform(if (desktopSite) "Linux" else "Android")
                .build()
            WebSettingsCompat.setUserAgentMetadata(settings, metadata)
        }
    }

    private fun navigate(web: WebView, url: String, kind: VisitKind) {
        clearHistoryNavigationGuard()
        pendingVisit = kind
        val host = BrowserUrl.host(url)
        DesktopSites.onEnter(host, desktopHost, desktopSite, host?.let { engine.sitePreferences.desktopSite(it, isPrivate) })?.let { wanted ->
            desktopSite = wanted
            update { it.copy(isDesktopSite = wanted) }
            applyUserAgent(web)
        }
        if (host != null) desktopHost = host
        prepareAppNavigation(web, url)
        web.loadUrl(url)
    }

    private fun restore(web: WebView, saved: Bundle, url: String?): Boolean {
        url?.let { prepareAppNavigation(web, it) }
        pendingVisit = VisitKind.Restored
        val restored = web.restoreState(saved)
        if (restored != null && restored.currentItem != null) return true
        pendingVisit = null
        coverNavigation.restoreFailed()
        return false
    }

    @SuppressLint("RequiresFeature")
    private fun saveInto(web: WebView, bundle: Bundle) {
        if (WebViewFeature.isFeatureSupported(WebViewFeature.SAVE_STATE)) {
            WebViewCompat.saveState(web, bundle, SAVED_STATE_LIMIT, true)
        } else {
            web.saveState(bundle)
        }
        bundle.putBoolean(DESKTOP_SITE_KEY, desktopSite)
        unvisited?.let { (url, kind) ->
            bundle.putString(UNVISITED_URL_KEY, url)
            bundle.putString(UNVISITED_KIND_KEY, kind.name)
        }
    }

    private fun readUnvisited(bundle: Bundle): Pair<String, VisitKind>? {
        val url = bundle.getString(UNVISITED_URL_KEY) ?: return null
        val kind = bundle.getString(UNVISITED_KIND_KEY)
            ?.let { name -> VisitKind.entries.firstOrNull { it.name == name } }
            ?.takeIf { it != VisitKind.Restored }
            ?: return null
        return url to kind
    }

    private fun tearDown(web: WebView) {
        launchGate.cancel()
        coverNavigation.reset()
        mediaDocument?.close()
        mediaDocument = null
        media.ended()
        mutableRequest.value?.dismiss()
        mutableRequest.value = null
        mutableFullscreen.value?.exit()
        mutableFullscreen.value = null
        findQuery = ""
        mutableFind.value = null
        filterHandler = null
        desktopViewportHandler = null
        nightShadeHandler = null
        scriptlets.forget()
        nightShadeSource = null
        nightShadeUrl = null
        blobs.reset()
        sound.reset()
        installedStart = null
        installedEnd = null
        installedBundle = null
        web.stopLoading()
        (web.parent as? ViewGroup)?.removeView(web)
        logins.forget()
        lastCommittedUrl = null
        engine.beforeDestroyWebView(web)
        web.destroy()
        webView = null
        touchReleasedAt = Long.MIN_VALUE
        pageTouched.value = false
        mutableView.value = null
        mainHandler.removeCallbacks(clearHistoryNavigationRunnable)
        isNavigatingHistory = false
        progressThrottle.reset()
        scrollTracker.reset()
        scrollSource = ROOT_SCROLLER
        update { it.nextNavigation().copy(isLive = false, isLoading = false, progress = 0f, hasBottomBar = false, bottomBarColor = null) }
    }

    private fun prepareAppNavigation(web: WebView, url: String) {
        update(PageState::nextNavigation)
        coverNavigation.prepareAppNavigation(web.url, url)
        prepareNavigation(web, url)
    }

    internal fun prepareNavigation(web: WebView, url: String) {
        filterPageUrl = url
        installNightShade(web, url)
        installFilterScripts(web, url)
        if (web === webView && engine.supportsDocumentStartScripts) scriptlets.navigate(url)
    }

    private fun scriptletsFor(url: String): String? = engine.filterFor(isPrivate)?.scriptletsAtDocumentStart(url)

    @SuppressLint("RequiresFeature")
    private fun registerScriptlets(web: WebView, script: String): () -> Unit {
        val handler = WebViewCompat.addDocumentStartJavaScript(web, script, setOf("*"))
        return { handler.remove() }
    }

    private fun installScriptlets(web: WebView, url: String) {
        if (web === webView && engine.supportsDocumentStartScripts) scriptlets.pageStarted(url)
    }

    internal fun refreshScriptlets() {
        if (webView != null && engine.supportsDocumentStartScripts) scriptlets.refresh()
    }

    internal fun scriptletsBeforeMainFrameRequest(web: WebView, url: String) {
        if (web !== webView || !engine.supportsDocumentStartScripts) return
        if (scriptlets.beforeRequest(url) { web === webView } == PageScriptlets.BeforeRequest.LATE) {
            Log.w(LOG_TAG, "main thread busy: this page started before its scriptlets caught up; later frames and navigations get the current state")
        }
    }

    @SuppressLint("RequiresFeature")
    private fun installNightShade(web: WebView, url: String?) {
        nightShadeUrl = url
        val host = url?.let(BrowserUrl::host)
        val sites = engine.sitePreferences
        val source = PageScripts.nightShadeAtStart(engine.scripts.nightShade, host, sites.nightShade(host, isPrivate), sites.nightShadeVerdict(host, isPrivate))
        if (source == nightShadeSource) return
        nightShadeSource = source
        if (!engine.supportsDocumentStartScripts) return
        nightShadeHandler?.remove()
        nightShadeHandler = WebViewCompat.addDocumentStartJavaScript(web, source, setOf("*"))
    }

    private fun nightShadeMeasured(web: WebView, host: String?, verdict: NightShadeVerdict?) {
        if (web !== webView || host == null || verdict == null) return
        val use = engine.sitePreferences.rememberNightShadeVerdict(host, isPrivate, verdict)
        if (use != null && !isPrivate) engine.onNightShadeVerdict?.invoke(use)
        if (host == nightShadeUrl?.let(BrowserUrl::host)) installNightShade(web, nightShadeUrl)
    }

    private fun countNightShadeReuse(host: String?) {
        if (isPrivate || host == null) return
        val sites = engine.sitePreferences
        if (sites.nightShade(host, false) == NightShadeMode.Disabled || sites.nightShadeVerdict(host, false) == null) return
        engine.onNightShadeVerdict?.invoke(NightShadeVerdictUse.Reused)
    }

    @SuppressLint("RequiresFeature")
    private fun installFilterScripts(web: WebView, url: String): Boolean {
        val filter = engine.filterFor(isPrivate)
        val start = filter?.scriptsAtDocumentStart(url).orEmpty()
        val end = filter?.scriptsAtDocumentEnd(url).orEmpty()
        if (start == installedStart && end == installedEnd) return false
        installedStart = start
        installedEnd = end
        filterHandler?.remove()
        filterHandler = null
        val bundle = PageScripts.filterBundle(start, end)
        installedBundle = bundle
        if (bundle != null && engine.supportsDocumentStartScripts) {
            filterHandler = WebViewCompat.addDocumentStartJavaScript(web, bundle, setOf("*"))
        }
        return true
    }

    internal fun pageStarted(web: WebView, url: String) {
        if (web !== webView) return
        startedDocuments += 1
        coverNavigation.legacyPageStarted(url)
        logins.navigated()
        logins.documentStarted()
        mediaDocument?.started()
        viewMoved()
        filterPageUrl = url
        reportsContent = false
        desktopLoad += 1
        desktopRewritesShown = 0
        desktopStartShown = false
        desktopFinishedWidth = null
        if (desktopSite) traceDesktop("start ${viewNumbers(web)}")
        installNightShade(web, url)
        val changed = installFilterScripts(web, url)
        installScriptlets(web, url)
        if (scriptlets.isInstalled && engine.filterFor(isPrivate)?.hasScriptlets(url) == true) engine.onScriptletPage?.invoke(isPrivate)
        if (!engine.supportsDocumentStartScripts) {
            nightShadeSource?.let { web.evaluateJavascript(it, null) }
            if (desktopSite) web.evaluateJavascript(PageScripts.desktopViewport, null)
            installedBundle?.let { web.evaluateJavascript(it, null) }
        } else if (changed) {
            installedBundle?.let { web.evaluateJavascript(it, null) }
        }
        val host = BrowserUrl.host(url)
        countNightShadeReuse(host)
        val lastDesktopHost = desktopHost
        if (host != null) desktopHost = host
        DesktopSites.onEnter(host, lastDesktopHost, desktopSite, host?.let { engine.sitePreferences.desktopSite(it, isPrivate) })?.let { wanted ->
            engine.mainHandler.post { if (web === webView && desktopHost == host) setDesktopSite(wanted) }
        }
        if (!engine.supportsMessageListener) applyNightShade(web, engine.sitePreferences.nightShade(host, isPrivate))
        if (isNavigatingHistory) {
            scheduleClearHistoryNavigation(HISTORY_LOADING_GUARD_MILLIS)
            scrollTracker.snapTo(web.scrollY.toDouble())
        } else {
            scrollTracker.reset()
        }
        scrollSource = ROOT_SCROLLER
        val zoom = engine.sitePreferences.pageZoom(host, isPrivate) ?: 1.0
        web.settings.textZoom = (zoom * 100).roundToInt()
        val keepsFailure = failedUrl != null && BrowserUrl.withoutFragment(failedUrl!!) == BrowserUrl.withoutFragment(url)
        if (!keepsFailure) failedUrl = null
        update {
            it.nextNavigation().copy(
                url = url,
                isLoading = true,
                failure = if (keepsFailure) it.failure else null,
                security = securityOf(url),
                canGoBack = web.canGoBack(),
                canGoForward = web.canGoForward(),
                faviconUrl = null,
                favicon = null,
                themeColor = null,
                backgroundColor = null,
                hasBottomBar = false,
                bottomBarColor = null,
                scrollDirection = ScrollDirection.Up,
                isScrolledToTop = true,
                blockedRequests = blockedCount.get(),
                pageZoom = zoom,
            )
        }
    }

    internal fun pageFinished(web: WebView, url: String) {
        if (web !== webView) return
        coverNavigation.legacyPageFinished(url, web.progress)
        processRecovery.loadFinished(SystemClock.elapsedRealtime())?.let { mutableEvents.tryEmit(PageEvent.ProcessEnded(it)) }
        progressThrottle.reset()
        answeredSignIns.clear()
        if (isNavigatingHistory) {
            scheduleClearHistoryNavigation(HISTORY_SETTLE_GUARD_MILLIS)
        }
        update {
            it.copy(
                url = web.url ?: url,
                isLoading = false,
                progress = 0f,
                canGoBack = web.canGoBack(),
                canGoForward = web.canGoForward(),
                security = securityOf(web.url ?: url),
            )
        }
        if (ErrorPages.takesFromPage(failedUrl)) {
            readPageLook(web, pageFinished = true)
            val generation = mutableState.value.navigationGeneration
            web.postDelayed({ if (web === webView && mutableState.value.navigationGeneration == generation && ErrorPages.takesFromPage(failedUrl)) readPageLook(web) }, 500L)
            web.postDelayed({ if (web === webView && mutableState.value.navigationGeneration == generation && ErrorPages.takesFromPage(failedUrl)) readPageLook(web) }, 1500L)
        }
        if (failedUrl == null) logins.finished(web)
        if (desktopSite) {
            val load = desktopLoad
            web.postDelayed({ if (load == desktopLoad) fitDesktopWidth(web, DESKTOP_FINISHED) }, FIT_WIDTH_DELAY_MILLIS)
            web.postDelayed({ if (load == desktopLoad) fitDesktopWidth(web, DESKTOP_LATER) }, FIT_WIDTH_LATER_MILLIS)
        }
        restoringScroll?.let { atDiscard ->
            restoringScroll = null
            web.postDelayed({ checkRestoredScroll(web, atDiscard) }, RESTORED_SCROLL_CHECK_MILLIS)
        }
    }

    internal fun pageCommitVisible(web: WebView) {
        if (web !== webView) return
        visibleDocument = startedDocuments
        logins.commitVisible(web)
        update { it.copy(visibleCommits = it.visibleCommits + 1) }
    }

    internal fun scaleChanged(web: WebView) {
        if (web === webView) viewMoved()
    }

    internal fun historyUpdated(web: WebView, url: String, isReload: Boolean) {
        if (web !== webView) return
        coverNavigation.legacyHistoryUpdated(url, isReload)
        mediaDocument?.committed()
        processRecovery.pageCommitted(PageHost.key(url))
        viewMoved()
        val previous = lastCommittedUrl
        lastCommittedUrl = url
        if (previous == null || BrowserUrl.withoutFragment(previous) != BrowserUrl.withoutFragment(url)) logins.navigated()
        val kind = pendingVisit
        pendingVisit = null
        val now = SystemClock.elapsedRealtime()
        val sinceLastCommit = now - lastCommitAt
        lastCommitAt = now
        update { it.copy(url = url, canGoBack = web.canGoBack(), canGoForward = web.canGoForward()) }
        if (ErrorPages.takesFromPage(failedUrl)) {
            val committed = url
            web.postDelayed({ if (web === webView && web.url == committed && ErrorPages.takesFromPage(failedUrl)) readPageLook(web) }, 300L)
            web.postDelayed({ if (web === webView && web.url == committed && ErrorPages.takesFromPage(failedUrl)) readPageLook(web) }, 1000L)
        }
        if (!ErrorPages.takesFromPage(failedUrl)) {
            val reloaded = previous != null && BrowserUrl.withoutFragment(previous) == BrowserUrl.withoutFragment(url)
            val held = unvisited
            unvisited = when {
                kind != null && kind != VisitKind.Restored -> url to kind
                reloaded -> held
                (isReload || kind == VisitKind.Restored) && held != null -> url to held.second
                kind == VisitKind.Restored -> null
                else -> url to VisitKind.Link
            }
            return
        }
        val moved = previous == null || BrowserUrl.withoutFragment(previous) != BrowserUrl.withoutFragment(url)
        val retried = unvisited?.takeIf {
            ((isReload || kind == VisitKind.Restored) && moved) || BrowserUrl.withoutFragment(it.first) == BrowserUrl.withoutFragment(url)
        }?.second
        unvisited = null
        if (isReload && retried == null) return
        val visit = when {
            kind != null && kind != VisitKind.Restored -> kind
            retried != null -> retried
            kind != null -> kind
            previous != null && BrowserUrl.withoutFragment(previous) == BrowserUrl.withoutFragment(url) -> null
            previous != null && sinceLastCommit < CLIENT_REDIRECT_WINDOW_MILLIS -> VisitKind.Redirect
            else -> VisitKind.Link
        }
        if (visit == null) return
        mutableEvents.tryEmit(PageEvent.Visited(url, cleanTitle(web.title, url), visit))
    }

    private fun rendererNavigationKind(hasGesture: Boolean): VisitKind = when {
        hasGesture -> VisitKind.Link
        SystemClock.elapsedRealtime() - lastCommitAt < CLIENT_REDIRECT_WINDOW_MILLIS -> VisitKind.Redirect
        else -> VisitKind.Link
    }

    internal fun cancelLegacyRedirectCover(web: WebView) {
        if (web === webView) coverNavigation.legacyRedirectCancelled()
    }

    internal fun startRendererNavigation(web: WebView, url: String, isRedirect: Boolean, hasGesture: Boolean) {
        if (isRedirect) coverNavigation.legacyRedirect(url)
        val kind = if (isRedirect) null else rendererNavigationKind(hasGesture)
        if (kind == VisitKind.Link) clearHistoryNavigationGuard()
        failedUrl = null
        if (mutableState.value.failure != null) update { it.copy(failure = null) }
        if (kind != null) pendingVisit = kind
        noteRequest(BrowserUrl.scheme(url), BrowserUrl.rawHost(url))
        prepareNavigation(web, url)
    }

    internal fun progressChanged(web: WebView, percent: Int) {
        if (web !== webView || !mutableState.value.isLoading) return
        val value = progressThrottle.offer(percent / 100.0, SystemClock.uptimeMillis()) ?: return
        update { it.copy(progress = value) }
    }

    internal fun titleReceived(web: WebView, title: String?) {
        if (web !== webView || !ErrorPages.takesFromPage(failedUrl)) return
        val clean = cleanTitle(title, web.url)
        if (clean.isEmpty()) return
        titledUrl = web.url
        if (clean == mutableState.value.title) return
        update { it.copy(title = clean) }
    }

    internal fun iconReceived(web: WebView, icon: Bitmap?) {
        if (web === webView && icon != null) update { it.copy(favicon = icon) }
    }

    internal fun certificateRefused(web: WebView, url: String, fingerprint: String?) {
        if (web !== webView) return
        val refusal = CertificateRefusal.of(url, fingerprint)
        refusedCertificate = refusal
        failed(web, url, NetworkFailure.NotPrivate, refusal?.token)
    }

    internal fun failed(web: WebView, url: String, reason: NetworkFailure, visitToken: String? = null) {
        if (web !== webView) return
        coverNavigation.legacyFailed(url)
        logins.navigated()
        processRecovery.loadFailed()
        val token = visitToken ?: keptVisitToken(url, reason)
        if (token == null) refusedCertificate = null
        failedUrl = url
        update {
            it.copy(
                failure = PageLoadFailure.Network(reason, token),
                title = ErrorPages.titleOnFailure(it.title, titledUrl, url),
                themeColor = null,
                backgroundColor = null,
                hasBottomBar = false,
                bottomBarColor = null,
            )
        }
    }

    private fun keptVisitToken(url: String, reason: NetworkFailure): String? {
        if (reason != NetworkFailure.NotPrivate) return null
        val refused = refusedCertificate?.address ?: return null
        if (BrowserUrl.withoutFragment(refused) != BrowserUrl.withoutFragment(url)) return null
        return mutableState.value.failure?.certificateVisitToken
    }

    private fun securityOf(url: String?): PageSecurity = engine.certificateExceptions.securityOf(url, sawInsecureContent, isPrivate)

    internal fun rendererGone(web: WebView, didCrash: Boolean) {
        if (web !== webView) {
            (web.parent as? ViewGroup)?.removeView(web)
            web.destroy()
            return
        }
        val wasWaiting = launchGate.isWaiting
        val shown = isShownNow()
        val history = if (wasWaiting) null else runCatching {
            if (web.copyBackForwardList().size == 0) null else Triple(Bundle().also { saveInto(web, it) }, web.canGoBack(), web.canGoForward())
        }.getOrNull()
        tearDown(web)
        if (released) return
        if (!wasWaiting) {
            savedBundle = history?.first
            scrollAtDiscard = null
        }
        update { it.copy(canGoBack = history?.second ?: false, canGoForward = history?.third ?: false) }
        Log.i(LOG_TAG, "renderer gone for $id, crashed $didCrash, shown $shown")
        mutableEvents.tryEmit(PageEvent.ProcessEnded(PageProcessOutcome.Gone))
        when (processRecovery.processEnded(shown, SystemClock.elapsedRealtime())) {
            PageProcessRecovery.Step.Reload -> engine.mainHandler.post { if (isShownNow()) makeLive() }
            PageProcessRecovery.Step.ShowFailure -> {
                update { it.copy(failure = PageLoadFailure.Crashed) }
                mutableEvents.tryEmit(PageEvent.ProcessEnded(PageProcessOutcome.Failed))
            }
            PageProcessRecovery.Step.Wait -> Unit
        }
    }

    internal fun noteInsecureContent() {
        engine.mainHandler.post {
            val current = mutableState.value
            val security = securityOf(current.url)
            if (security != current.security) update { it.copy(security = security) }
        }
    }

    internal fun startDocumentRequests() {
        sawInsecureContent = false
        reachedSchemes.clear()
        blockedCount.set(0)
        scheduleBlockedFlush()
    }

    internal fun noteRequest(scheme: String?, host: String?) {
        val key = host?.lowercase() ?: return
        val bit = when (scheme?.lowercase()) {
            "https" -> REACHED_SECURELY
            else -> REACHED_INSECURELY
        }
        reachedSchemes.merge(key, bit) { old, new -> old or new }
    }

    internal fun signInIsSecure(host: String): Boolean =
        BrowserUrl.isSecure(filterPageUrl) && reachedSchemes[host.lowercase()] == REACHED_SECURELY

    internal fun countBlocked() {
        blockedCount.incrementAndGet()
        scheduleBlockedFlush()
    }

    private fun scheduleBlockedFlush() {
        if (!blockedFlushPending.compareAndSet(false, true)) return
        engine.mainHandler.postDelayed({
            blockedFlushPending.set(false)
            val count = blockedCount.get()
            if (count != mutableState.value.blockedRequests) update { it.copy(blockedRequests = count) }
        }, BLOCKED_FLUSH_MILLIS)
    }

    internal fun ask(kind: PageRequest.Kind, host: String, completion: (PageRequest.Answer) -> Unit): PageRequest {
        lateinit var request: PageRequest
        request = PageRequest(kind, host) { answer ->
            mutableRequest.compareAndSet(request, null)
            onMain { completion(answer) }
        }
        mutableRequest.value?.dismiss()
        mutableRequest.value = request
        return request
    }

    internal fun withdraw(request: PageRequest?) {
        if (request != null && mutableRequest.value === request) request.dismiss()
    }

    internal fun askToOpenExternal(url: String, route: LinkRoute.External) {
        ask(PageRequest.Kind.OpenExternal(url, route.app), mutableState.value.host ?: "") { answer ->
            if (answer != PageRequest.Answer.Accepted) return@ask
            val launched = ExternalLauncher.intentFor(url)?.let(::launch) ?: false
            if (launched) return@ask
            val fallback = route.fallbackUrl
            if (fallback != null) load(fallback) else mutableEvents.tryEmit(PageEvent.ExternalAppMissing(url))
        }
    }

    internal fun opensInApp(url: String): Boolean {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.R) return false
        val target = BrowserUrl.host(url) ?: return false
        if (target == mutableState.value.host || !engine.sitePreferences.opensLinksInApps(target, isPrivate)) return false
        return launch(ExternalLauncher.appLinkIntent(url))
    }

    internal fun emit(event: PageEvent) {
        mutableEvents.tryEmit(event)
    }

    internal fun currentHost(): String = mutableState.value.host ?: ""

    private fun launch(intent: Intent): Boolean {
        val activity = engine.hostActivity()
        return try {
            if (activity != null) {
                activity.startActivity(intent)
            } else {
                engine.appContext.startActivity(intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            }
            true
        } catch (error: ActivityNotFoundException) {
            false
        } catch (error: SecurityException) {
            false
        }
    }

    private fun emitDownload(url: String, userAgent: String?, contentDisposition: String?, mimeType: String?, contentLength: Long, knownName: String? = null) {
        val isBlob = PageMadeDownloads.isBlob(url)
        val isData = DataUrls.isData(url)
        val pageMade = isBlob || isData
        val fallbackName = engine.appContext.getString(R.string.download_fallback_name)
        val linkName = if (!pageMade && mimeType == null && contentDisposition == null) DownloadRules.linkName(url, null, null) { null } else null
        val guessedName = (knownName?.takeIf { it.isNotBlank() } ?: if (isData) fallbackName else linkName ?: DownloadRules.servedName(contentDisposition) { URLUtil.guessFileName(url, contentDisposition, mimeType) })
            .replace('/', '-')
            .replace(':', '-')
            .trim()
            .trim('.')
            .ifEmpty { fallbackName }
        val announcedName = if (pageMade) blobs.announcedName(url) else null
        val fileName = if (pageMade) {
            DownloadRules.pageMadeName(announcedName, guessedName, mimeType, fallbackName) { MimeTypeMap.getSingleton().getExtensionFromMimeType(it) }
        } else {
            guessedName
        }
        mutableEvents.tryEmit(
            PageEvent.Download(
                PageDownload(
                    url = url,
                    fileName = fileName,
                    mimeType = mimeType?.ifBlank { null },
                    contentLength = contentLength,
                    userAgent = userAgent,
                    contentDisposition = announcedName?.let(PageMadeDownloads::dispositionFor) ?: contentDisposition,
                    source = if (isBlob) blobs.sourceFor(url) else null,
                    referer = mutableState.value.url?.takeIf(BrowserUrl::isWeb),
                    isPrivate = isPrivate,
                    privateSession = if (isPrivate) engine.currentPrivateSession() else null,
                ),
            ),
        )
    }

    private fun longPressed(web: WebView): Boolean {
        val hit = web.hitTestResult
        val extra = hit.extra ?: return false
        val x = lastTouchX
        val y = lastTouchY
        return when (hit.type) {
            WebView.HitTestResult.SRC_ANCHOR_TYPE -> {
                if (ExternalLinks.route(extra) != LinkRoute.Web) return false
                requestFocusNode(web) { data -> emit(PageEvent.LongPress(PressTarget.Link(extra, data.getString("title")?.trim()?.ifEmpty { null }), x, y)) }
                true
            }
            WebView.HitTestResult.IMAGE_TYPE -> {
                emit(PageEvent.LongPress(PressTarget.Image(extra, null), x, y))
                true
            }
            WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE -> {
                requestFocusNode(web) { data ->
                    val link = data.getString("url")?.takeIf { ExternalLinks.route(it) == LinkRoute.Web }
                    emit(PageEvent.LongPress(PressTarget.Image(data.getString("src") ?: extra, link), x, y))
                }
                true
            }
            else -> false
        }
    }

    private fun requestFocusNode(web: WebView, onResult: (Bundle) -> Unit) {
        val handler = Handler(Looper.getMainLooper()) { message ->
            if (web === webView) onResult(message.data)
            true
        }
        web.requestFocusNodeHref(handler.obtainMessage())
    }

    internal fun scrolled(web: WebView, scrollY: Int) {
        if (web !== webView) return
        mutableScrollRevision.value += 1
        lastScrolledAt = SystemClock.uptimeMillis()
        val atTop = scrollY <= 1
        if (scrollSource != ROOT_SCROLLER) {
            scrollSource = ROOT_SCROLLER
            scrollTracker.moveAnchor(scrollY.toDouble())
        }
        if (isNavigatingHistory) {
            scrollTracker.snapTo(scrollY.toDouble())
            val current = mutableState.value
            if (atTop != current.isScrolledToTop || current.scrollDirection != ScrollDirection.Up) {
                update { it.copy(isScrolledToTop = atTop, scrollDirection = ScrollDirection.Up) }
            }
            return
        }
        val direction = scrollTracker.offer(scrollY.toDouble(), !web.canScrollVertically(1), SystemClock.uptimeMillis())
        val current = mutableState.value
        if (atTop == current.isScrolledToTop && (direction == null || direction == current.scrollDirection)) return
        update { it.copy(isScrolledToTop = atTop, scrollDirection = direction ?: it.scrollDirection) }
    }

    internal fun innerScrolled(web: WebView, scroll: TouchScrollers.InnerScroll) {
        if (web !== webView) return
        mutableScrollRevision.value += 1
        lastScrolledAt = SystemClock.uptimeMillis()
        if (isNavigatingHistory) {
            scrollSource = null
            return
        }
        if (scrollSource != scroll.scroller) {
            scrollSource = scroll.scroller
            scrollTracker.moveAnchor(scroll.offset)
            return
        }
        val direction = scrollTracker.offer(scroll.offset, scroll.atEnd, SystemClock.uptimeMillis()) ?: return
        if (direction == mutableState.value.scrollDirection) return
        update { it.copy(scrollDirection = direction) }
    }

    private fun scheduleClearHistoryNavigation(delayMillis: Long) {
        mainHandler.removeCallbacks(clearHistoryNavigationRunnable)
        mainHandler.postDelayed(clearHistoryNavigationRunnable, delayMillis)
    }

    private fun clearHistoryNavigationGuard() {
        isNavigatingHistory = false
        mainHandler.removeCallbacks(clearHistoryNavigationRunnable)
    }

    override fun setFooterClearance(dp: Float) {
        if (footerClearanceDp == dp) return
        footerClearanceDp = dp
        if (ErrorPages.takesFromPage(failedUrl)) webView?.let { readPageLook(it) }
    }

    private fun readPageLook(web: WebView, pageFinished: Boolean = false) {
        val url = web.url ?: return
        if (!BrowserUrl.isWeb(url)) return
        val generation = mutableState.value.navigationGeneration
        web.evaluateJavascript("${engine.scripts.pageLook}($footerClearanceDp)") { raw ->
            if (web !== webView || web.url != url || mutableState.value.navigationGeneration != generation) return@evaluateJavascript
            if (!ErrorPages.takesFromPage(failedUrl)) return@evaluateJavascript
            val look = PageScripts.decodeEvaluationResult(raw)?.let { runCatching { JSONObject(it) }.getOrNull() } ?: return@evaluateJavascript
            fun text(key: String): String? = if (look.isNull(key)) null else look.optString(key).ifEmpty { null }
            val hasBottomBar = look.optBoolean("bottomBar", false)
            val bottomBarColor = PageColors.parseCss(text("bottomBarColor"))
            if (!pageFinished) {
                update { it.copy(hasBottomBar = hasBottomBar, bottomBarColor = bottomBarColor) }
                return@evaluateJavascript
            }
            val favicon = text("icon") ?: Uri.parse(url).buildUpon().encodedPath("/favicon.ico").encodedQuery(null).fragment(null).build().toString()
            val theme = PageColors.parseCss(text("theme"))
            val background = PageColors.parseCss(text("background"))
            reportsContent = look.optBoolean("content", false)
            update { it.copy(faviconUrl = favicon, themeColor = theme, backgroundColor = background, hasBottomBar = hasBottomBar, bottomBarColor = bottomBarColor) }
        }
    }

    private fun fitDesktopWidth(web: WebView, stage: String) {
        if (web !== webView || !desktopSite) return
        web.evaluateJavascript(DesktopFit.MEASURE_SCRIPT) { raw ->
            if (web !== webView || !desktopSite) return@evaluateJavascript
            val measured = PageScripts.decodeEvaluationResult(raw)?.let { runCatching { JSONObject(it) }.getOrNull() }
            val contentWidth = measured?.let { maxOf(it.optDouble("rootWidth", 0.0), it.optDouble("bodyWidth", 0.0)) }?.takeIf { it > 0.0 }
            if (measured != null) traceMeasured(web, stage, measured)
            val grownFrom = desktopFinishedWidth
            if (stage == DESKTOP_FINISHED) desktopFinishedWidth = contentWidth
            @Suppress("DEPRECATION")
            val decision = if (stage != DESKTOP_FINISHED && grownFrom != null && contentWidth != null && contentWidth <= grownFrom) {
                DesktopFit.Decision.Skip("the content did not grow after pageFinished")
            } else {
                DesktopFit.decide(web.width, contentWidth, web.scale)
            }
            if (decision is DesktopFit.Decision.Zoom) web.zoomBy(decision.factor)
            traceDesktop("fit at $stage: content ${contentWidth?.let { number(it, 0) } ?: "unknown"} css px, ${viewNumbers(web)} -> $decision")
        }
    }

    private fun traceMeasured(web: WebView, stage: String, measured: JSONObject) {
        if (engine.desktopTrace == null) return
        val trace = measured.optJSONObject("trace")
        val start = trace?.optJSONObject("start")
        if (start != null && !desktopStartShown) {
            desktopStartShown = true
            traceDesktop("document start: ${pageNumbers(start)} screen ${start.opt("screenWidth")}")
        }
        val rewrites = trace?.optJSONArray("rewrites")
        if (rewrites != null) {
            while (desktopRewritesShown < rewrites.length()) {
                val rewrite = rewrites.optJSONObject(desktopRewritesShown)
                desktopRewritesShown += 1
                traceDesktop("viewport tag rewritten: \"${rewrite?.optString("before")}\" -> \"${rewrite?.optString("after")}\"")
            }
        }
        if (trace == null) traceDesktop("$stage: the viewport script did not run in this document")
        val tags = measured.optJSONArray("tags")
        val tagText = if (tags == null || tags.length() == 0) "none" else (0 until tags.length()).joinToString(" | ") { "\"${tags.optString(it)}\"" }
        traceDesktop("$stage: ${pageNumbers(measured)} tag $tagText ${viewNumbers(web)}")
    }

    private fun pageNumbers(values: JSONObject): String {
        fun value(key: String, digits: Int): String = if (values.isNull(key)) "null" else number(values.optDouble(key), digits)
        return "scrollWidth ${value("rootWidth", 0)} innerWidth ${value("innerWidth", 0)} visualViewport.width ${value("viewportWidth", 1)} visualViewport.scale ${value("viewportScale", 4)}"
    }

    @Suppress("DEPRECATION")
    private fun viewNumbers(web: WebView): String {
        val density = web.resources.displayMetrics.density
        return "view ${web.width}px ${number(web.width / density.toDouble(), 1)}dp density ${number(density.toDouble(), 3)} getScale ${number(web.scale.toDouble(), 4)}"
    }

    private fun number(value: Double, digits: Int): String = if (value.isFinite()) String.format(java.util.Locale.US, "%.${digits}f", value) else "$value"

    private fun traceDesktop(line: String) {
        engine.desktopTrace?.invoke(id, "PAGELAB desktop $line")
    }

    private fun checkRestoredScroll(web: WebView, atDiscard: Int) {
        if (web !== webView) return
        val restored = web.scrollY
        val lost = restored <= 1 && atDiscard > web.height / 2
        Log.i(LOG_TAG, "restored $id at scroll $restored, scroll at discard $atDiscard${if (lost) ", putting it back" else ""}")
        if (lost) web.scrollTo(web.scrollX, atDiscard)
    }

    private fun applyZoom(zoom: Double) {
        webView?.settings?.textZoom = (zoom * 100).roundToInt()
        viewMoved()
        if (mutableState.value.pageZoom != zoom) update { it.copy(pageZoom = zoom) }
    }

    private fun applyNightShade(web: WebView, mode: NightShadeMode) {
        web.evaluateJavascript(PageScripts.nightShadeCall(mode), null)
    }

    private suspend fun evaluate(web: WebView, script: String): String? = suspendCancellableCoroutine { continuation ->
        web.evaluateJavascript(script) { continuation.resume(it) }
    }

    private fun onMain(block: () -> Unit) {
        if (Looper.myLooper() == Looper.getMainLooper()) block() else engine.mainHandler.post(block)
    }

    private inline fun update(transform: (PageState) -> PageState) = mutableState.update { previous ->
        val changed = transform(previous)
        val next = if (previous.url != changed.url && previous.navigationGeneration == changed.navigationGeneration) changed.nextNavigation() else changed
        if (previous.isLoading && !next.isLoading) next.copy(loadCompletions = previous.loadCompletions + 1) else next
    }

    companion object {
        private const val ROOT_SCROLLER = "root"
        private const val SAVED_STATE_LIMIT = 512 * 1024
        private const val LOG_TAG = "ArdiaPages"
        private const val DESKTOP_SITE_KEY = "ardia.desktopSite"
        private const val UNVISITED_URL_KEY = "ardia.unvisitedUrl"
        private const val UNVISITED_KIND_KEY = "ardia.unvisitedKind"
        private const val FIT_WIDTH_DELAY_MILLIS = 300L
        private const val FIT_WIDTH_LATER_MILLIS = 2_000L
        private const val DESKTOP_FINISHED = "pageFinished"
        private const val DESKTOP_LATER = "2 s later"
        private const val RESTORED_SCROLL_CHECK_MILLIS = 700L
        private const val PARKED_FRAMES = 3
        private const val CLIENT_REDIRECT_WINDOW_MILLIS = 1500L
        private const val HISTORY_NAVIGATION_GUARD_MILLIS = 1000L
        private const val HISTORY_LOADING_GUARD_MILLIS = 3000L
        private const val HISTORY_SETTLE_GUARD_MILLIS = 500L
        private const val BLOCKED_FLUSH_MILLIS = 250L
        private const val DRAW_ATTEMPTS = 2
        private const val MAX_VISIBLE_CAPTURE_PIXELS = 4_000_000L
        private const val VISUAL_STATE_WAIT_MILLIS = 300L
        private const val FRAME_WAIT_MILLIS = 100L
        private const val REACHED_SECURELY = 1
        private const val REACHED_INSECURELY = 2

        private val unpairedSurrogate = Regex("\\p{Cs}")

        fun cleanTitle(title: String?, url: String?): String {
            val trimmed = title?.replace(unpairedSurrogate, "\uFFFD")?.trim().orEmpty()
            if (trimmed.isEmpty() || url == null) return trimmed
            val withoutScheme = url.substringAfter("://")
            return if (trimmed == url || trimmed == withoutScheme || trimmed == withoutScheme.removeSuffix("/")) "" else trimmed
        }
    }
}
