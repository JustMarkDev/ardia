package com.ardia.browser

import android.annotation.SuppressLint
import android.app.Activity
import android.content.ComponentCallbacks2
import android.content.Context
import android.content.res.Configuration
import android.media.AudioManager
import android.media.AudioPlaybackConfiguration
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.webkit.CookieManager
import android.webkit.GeolocationPermissions
import android.webkit.WebView
import android.webkit.WebViewDatabase
import androidx.webkit.ProfileStore
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import androidx.webkit.WebViewStartUpConfig
import androidx.webkit.WebViewStartUpResult
import androidx.webkit.WebStorageCompat
import java.util.concurrent.Executors
import kotlin.coroutines.resume
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext

class DevelopmentWebViewEngine(
    context: Context,
    internal val sitePreferences: SitePreferences = SitePreferences.Defaults,
    liveLimit: Int = LIVE_LIMIT,
) : PageEngine {
    override val name: String = "System WebView (development only)"
    override val isDevelopmentOnly: Boolean = true

    internal val appContext: Context = context.applicationContext
    internal val mainHandler = Handler(Looper.getMainLooper())
    internal val scripts = PageScriptSources(appContext.assets)
    private val mediaKeeper = PageMediaKeeper()
    internal val roster = LivePageRoster<WebViewPage>(liveLimit) { mediaKeeper.kept(SystemClock.uptimeMillis()) }
    var onPageMedia: ((Map<String, Any?>) -> Unit)? = null
    private var hostActivity: Context? = null
    private var pageContext: PageThemeContext? = null
    private val spare: SpareWebView = SpareWebView(mainHandler) { pageNightBinding.forNewPage() }
    var onPageNightChange: ((Boolean) -> Unit)? = null
    private val pageNightBinding = PageNightBinding(
        resolve = ::currentPageContext,
        nightOf = { it.night },
        rebind = spare::rebind,
        redraw = { context ->
            val configuration = context.resources.configuration
            for (id in roster.liveIds) roster.page(id)?.webViewOrNull?.dispatchConfigurationChanged(configuration)
            spare.dispatchConfigurationChanged(configuration)
        },
        report = { night -> onPageNightChange?.invoke(night) },
    )
    var pageNight: Boolean? = null
        set(value) {
            field = value
            applyPageNight()
        }
    private val grantedPermissions = HashSet<String>()
    private val privateGrantedPermissions = HashSet<String>()
    private var privateProfileName: String? = null

    private class PrivateJar(val session: String, val cookies: CookieManager)

    @Volatile
    private var privateJar: PrivateJar? = null
    private val sessionEndListeners = java.util.concurrent.CopyOnWriteArrayList<(String) -> Unit>()
    internal val certificateExceptions = CertificateExceptions().also { exceptions -> sessionEndListeners += { exceptions.forgetPrivate() } }
    private var profilesPrepared = false
    internal var privateSession = 0
        private set

    @Volatile
    override var filter: PageFilter? = null

    @Volatile
    override var privateFilter: PageFilter? = null

    internal fun filterFor(isPrivate: Boolean): PageFilter? = if (isPrivate) privateFilter ?: filter else filter

    override var onPrivateBrowsingEnded: (() -> Unit)? = null

    var rememberedPermissions: RememberedSitePermissions? = null

    var desktopTrace: ((pageId: String, line: String) -> Unit)? = null

    var onNightShadeVerdict: ((NightShadeVerdictUse) -> Unit)? = null

    var onScriptletPage: ((Boolean) -> Unit)? = null

    override var isInspectable: Boolean = false
        set(value) {
            if (field == value) return
            field = value
            WebView.setWebContentsDebuggingEnabled(value)
        }

    internal var multiProfileSupported: Boolean? = null

    private val multiProfileFeature: Boolean by lazy { WebViewFeature.isFeatureSupported(WebViewFeature.MULTI_PROFILE) }

    override val separatesPrivatePages: Boolean get() = multiProfileSupported ?: multiProfileFeature

    internal var passkeysSupported: Boolean? = null

    private val passkeysFeature: Boolean by lazy { PagePasskeys.featureSupported() }

    private var passkeysNoted: Boolean? = null

    var captureUploads: UploadLocation = UploadLocation("${appContext.packageName}.browsing.captures", "/captures/")

    private val ownProviderAuthorities: Set<String> by lazy {
        val manager = appContext.packageManager
        val info = runCatching {
            if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.TIRAMISU) {
                manager.getPackageInfo(appContext.packageName, android.content.pm.PackageManager.PackageInfoFlags.of(android.content.pm.PackageManager.GET_PROVIDERS.toLong()))
            } else {
                @Suppress("DEPRECATION")
                manager.getPackageInfo(appContext.packageName, android.content.pm.PackageManager.GET_PROVIDERS)
            }
        }.getOrNull()
        val declared = info?.providers.orEmpty().flatMap { it.authority.orEmpty().split(';') }.map { it.trim() }.filter { it.isNotEmpty() }
        (declared + captureUploads.authority).toSet()
    }

    internal val supportsDocumentStartScripts: Boolean by lazy { WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT) }

    internal val supportsMessageListener: Boolean by lazy { WebViewFeature.isFeatureSupported(WebViewFeature.WEB_MESSAGE_LISTENER) }

    override val livePageIds: List<String> get() = roster.liveIds

    private val shownPage = ShownPage()
    private val audio: AudioManager? = appContext.getSystemService(AudioManager::class.java)
    private val soundIsPlaying: Boolean get() = audio?.activePlaybackConfigurations?.isNotEmpty() == true
    private val sound: PageSoundWatch = PageSoundWatch(mainHandler, { roster.allPages }, { soundIsPlaying }, { PageMediaSessionHub.serviceState().foreground }) {
        mediaAway.soundChanged()
        webViewLifecycle.holdsChanged()
    }

    var onSoundKeptPlaying by sound::onKeptPlaying

    private val soundRecheck: Runnable = Runnable { sound.soundChanged(); if (webViewLifecycle.needsRecheck) mainHandler.postDelayed(soundRecheck, WebViewLifecyclePause.SOUND_RECHECK_MILLIS) }
    private fun heldBySound(): Boolean = mediaKeepsPlaying() && (soundIsPlaying || sound.state == SoundHold.State.Lingering)
    private fun heldOutsideSound(): Boolean = WebViewTimerHolds.held || mediaKeeper.controlsHeld(SystemClock.uptimeMillis())
    private val webViewLifecycle: WebViewLifecyclePause<WebView> = WebViewLifecyclePause(
        live = { roster.allPages.mapNotNull { it.webViewOrNull } },
        pauseView = WebView::onPause,
        resumeView = WebView::onResume,
        pauseTimers = WebView::pauseTimers,
        resumeTimers = WebView::resumeTimers,
        timersHeld = { heldOutsideSound() || heldBySound() },
        keepsRunning = { (it as? PageMediaWebView)?.holdsWindowVisible == true },
        heldBySoundOnly = { !heldOutsideSound() && roster.allPages.none { (it.webViewOrNull as? PageMediaWebView)?.holdsWindowVisible == true } && heldBySound() },
        scheduleRecheck = { on -> mainHandler.removeCallbacks(soundRecheck); if (on) mainHandler.postDelayed(soundRecheck, WebViewLifecyclePause.SOUND_RECHECK_MILLIS) },
    )

    fun isShown(id: String): Boolean = shownPage.isShown(id)

    fun show(id: String?) {
        shownPage.show(id)?.let(::recoverIfWaiting)
    }

    fun enterFront() {
        shownPage.enterFront()?.let(::recoverIfWaiting)
    }

    fun leaveFront() {
        shownPage.leaveFront()
    }

    fun hostStarted() {
        webViewLifecycle.enterFront()
        sound.cameBack()
        mediaAway.cameBack()
        sound.soundChanged()
    }

    fun hostStopped() {
        spare.discard()
        mediaAway.left()
        holdPlayingVideo(SystemClock.uptimeMillis())
        webViewLifecycle.leaveFront()
        sound.left()
        if (!mediaKeepsPlaying()) sound.pause()
    }

    internal fun soundChanged() = sound.soundChanged()

    private val sessionCommands = PageMediaSessionCommands(roster::page)

    private fun recoverIfWaiting(id: String) {
        if (roster.page(id)?.revivesWhenShown == true) roster.activate(id)
    }

    init {
        WebViewTimerHolds.changed = { mainHandler.post { webViewLifecycle.holdsChanged() } }
        audio?.registerAudioPlaybackCallback(object : AudioManager.AudioPlaybackCallback() {
            override fun onPlaybackConfigChanged(configs: MutableList<AudioPlaybackConfiguration>?) {
                soundChanged()
            }
        }, mainHandler)
        Executors.newSingleThreadExecutor().also { executor ->
            executor.execute { runCatching { scripts.preload() } }
            executor.shutdown()
        }
        appContext.registerComponentCallbacks(object : ComponentCallbacks2 {
            @Suppress("DEPRECATION")
            override fun onTrimMemory(level: Int) {
                if (level >= ComponentCallbacks2.TRIM_MEMORY_RUNNING_LOW && level != ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN) {
                    mainHandler.post { discardBackgroundPages() }
                }
            }

            override fun onConfigurationChanged(newConfig: Configuration) {
                mainHandler.post { if (pageNight == null) applyPageNight() }
            }

            @Deprecated("Deprecated in Java")
            override fun onLowMemory() {
                mainHandler.post { discardBackgroundPages() }
            }
        })
    }

    override fun open(id: String, setup: PageSetup): Page = open(id, setup, primed = false)

    fun open(id: String, setup: PageSetup, primed: Boolean): Page {
        val existing = roster.page(id)
        if (existing == null && setup.isPrivate && !separatesPrivatePages) throw PrivatePagesUnavailableException()
        val page = existing ?: WebViewPage(id, setup.isPrivate, this, setup, popup = null).also { roster.register(it, id) }
        if (primed) roster.prime(id) else roster.activate(id)
        return page
    }

    override fun openPopup(id: String, popup: PopupRequest): Page {
        check(!popup.isClaimed) { "This popup already has a page" }
        if (popup.isPrivate && !separatesPrivatePages) throw PrivatePagesUnavailableException()
        popup.isClaimed = true
        roster.page(id)?.let { close(id) }
        val page = WebViewPage(id, popup.isPrivate, this, PageSetup(url = popup.url, isPrivate = popup.isPrivate), popup)
        roster.register(page, id)
        roster.activate(id)
        return page
    }

    override fun existing(id: String): Page? = roster.page(id)

    private val mediaParking = PageMediaParking({ hostActivity() }, { pageSize })

    private val mediaSettle: Runnable = Runnable { mediaSettler.settle() }

    private val mediaSettler: PageMediaSettler = PageMediaSettler(
        keeper = mediaKeeper,
        roster = roster,
        clock = SystemClock::uptimeMillis,
        scheduleAt = { at ->
            mainHandler.removeCallbacks(mediaSettle)
            if (at != null) mainHandler.postAtTime(mediaSettle, at)
        },
        parkAll = { now ->
            for (page in roster.allPages) settleParking(page, now)
            holdPlayingVideo(now)
        },
        refresh = { id -> roster.page(id)?.media?.refresh() },
    )

    internal fun mediaHeard(pageId: String, heard: PageMediaIntake.Heard<*>) {
        if (mediaKeeper.take(pageId, heard, SystemClock.uptimeMillis())) mediaSettleSoon()
    }

    internal fun mediaEvent(payload: Map<String, Any?>) {
        if (payload["state"] == PageMediaState.Playing.wire) roster.allPages.filter { it.id != payload["pageId"] }.forEach { it.media.invalidateControls() }
        onPageMedia?.invoke(payload)
        mediaAway.took(payload)
    }

    internal val mediaSettings = PageMediaSettingsStore(appContext)
    internal fun mediaKeepsPlaying(): Boolean = mediaSettings.current.keepsPlaying
    val inUse = PagesInUse { sound.soundingPages() }
    internal fun mediaDocumentStarted(pageId: String) = mediaAway.forgot(pageId).also { inUse.captureEnded(pageId) }

    private val mediaAwayCheck: Runnable = Runnable { mediaAway.fire() }

    internal val mediaAway: PageMediaBackground = PageMediaBackground(
        settings = { mediaSettings.current },
        targets = { roster.allPages.map { it.media } },
        clock = SystemClock::uptimeMillis,
        wallClock = { System.currentTimeMillis().toDouble() },
        scheduleAt = { at ->
            mainHandler.removeCallbacks(mediaAwayCheck)
            if (at != null) mainHandler.postAtTime(mediaAwayCheck, at)
        },
        service = { order -> PageMediaServiceControl.order(appContext, order) },
        serviceState = { PageMediaSessionHub.serviceState() },
        session = { item, skip ->
            PageMediaSessionHub.host = { id -> roster.page(id)?.state?.value?.url?.let(BrowserUrl::host) ?: "" }
            PageMediaSessionHub.pageTitle = { id -> roster.page(id)?.state?.value?.title ?: "" }
            PageMediaSessionHub.command = sessionCommands::command
            PageMediaSessionHub.checked = sessionCommands::checked
            PageMediaSessionHub.pauseAll = { sound.pause() }
            PageMediaSessionHub.foregroundAllowed = sound.state != SoundHold.State.Down
            PageMediaSessionHub.publish(item, skip)
        },
        sound = { sound.state },
        soundingPages = { sound.soundingPages() },
    )

    init {
        PageMediaSessionHub.serviceChanged = { mainHandler.post { mediaAway.serviceChanged() } }
    }

    fun setMediaSettings(next: PageMediaSettings) {
        val keepsPlayingChanged = mediaSettings.apply(next)
        mediaAway.settingsChanged(keepsPlayingChanged)
        holdPlayingVideo(SystemClock.uptimeMillis())
    }

    private fun holdPlayingVideo(now: Long) {
        val held = mediaKeeper.visibleHold(now, mediaSettings.current.keepsPlaying)
        for (page in roster.allPages) page.holdWindow(page.id == held)
        webViewLifecycle.keepsRunningChanged()
    }

    internal fun mediaSettleSoon() {
        mainHandler.removeCallbacks(mediaSettle)
        mainHandler.post(mediaSettle)
    }

    private fun settleParking(page: WebViewPage, now: Long) {
        val web = page.webViewOrNull ?: return
        if (mediaKeeper.parks(page.id, now)) mediaParking.park(web)
        else if (mediaParking.holds(web)) mediaParking.release(web)
    }

    fun parksMedia(view: android.view.View): Boolean = mediaParking.holds(view)

    fun mediaCommand(pageId: String, command: String, seconds: Double?, playback: Int? = null, frame: String? = null): Boolean {
        val page = roster.page(pageId) ?: return false
        val now = SystemClock.uptimeMillis()
        if (command == "play") {
            mediaKeeper.playAsked(pageId, now)
            settleParking(page, now)
        }
        val sent = page.media.command(command, seconds, playback, frame)
        if (!sent && command == "play") mediaKeeper.playRefused(pageId)
        mediaSettleSoon()
        return sent
    }

    override fun close(id: String) {
        mediaKeeper.forget(id)
        mediaAway.forgot(id)
        val page = roster.remove(id) ?: return
        page.release()
        if (page.isPrivate && roster.allPages.none { it.isPrivate }) endPrivateBrowsing()
    }

    override fun discardBackgroundPages() { spare.discard(); roster.discardAll(except = roster.mostRecent) }

    fun refreshScriptlets() {
        for (page in roster.allPages) page.refreshScriptlets()
    }

    override fun refreshSitePreferences() {
        for (id in roster.liveIds) roster.page(id)?.applySitePreferences()
    }

    override fun attach(activity: Context) {
        hostActivity = activity
        applyPageNight()
    }

    override fun detach(activity: Context) {
        mediaParking.leave(activity)
        if (hostActivity !== activity) return
        spare.discard()
        hostActivity = null
        applyPageNight()
    }

    val pageIsNight: Boolean get() = pageNight ?: PageThemeContext.systemNight()

    private fun currentPageContext(): PageThemeContext {
        val host = hostActivity ?: appContext
        val night = pageIsNight
        pageContext?.let { if (it.host === host && it.night == night) return it }
        return PageThemeContext(host, night).also { pageContext = it }
    }

    fun applyPageNight() = pageNightBinding.apply()

    @androidx.annotation.OptIn(WebViewCompat.ExperimentalAsyncStartUp::class)
    override fun warmUp() {
        val executor = Executors.newSingleThreadExecutor()
        runCatching {
            WebViewCompat.startUpWebView(
                appContext,
                WebViewStartUpConfig.Builder(executor).build(),
                object : WebViewCompat.WebViewStartUpCallback {
                    override fun onSuccess(result: WebViewStartUpResult) {
                        executor.shutdown()
                    }
                },
            )
        }.onFailure { executor.shutdown() }
    }

    override suspend fun clearWebsiteData(kinds: Set<WebsiteDataKind>) = withContext(Dispatchers.Main) {
        prepareProfiles()
        if (WebsiteDataKind.Cache in kinds) {
            val live = roster.liveIds.mapNotNull { roster.page(it) }.firstOrNull { !it.isPrivate }?.webViewOrNull
            val webView = live ?: WebView(appContext)
            webView.clearCache(true)
            if (live == null) webView.destroy()
        }
        if (WebsiteDataKind.CookiesAndSiteData in kinds) {
            suspendCancellableCoroutine { continuation ->
                CookieManager.getInstance().removeAllCookies { continuation.resume(Unit) }
            }
            CookieManager.getInstance().flush()
            SiteStorage.delete(withCache = WebsiteDataKind.Cache in kinds)
            GeolocationPermissions.getInstance().clearAll()
            @Suppress("DEPRECATION")
            WebViewDatabase.getInstance(appContext).clearHttpAuthUsernamePassword()
            grantedPermissions.clear()
        }
    }

    fun prepareNewWebView() { prepareProfiles(); spare.prepare() }

    @SuppressLint("RequiresFeature")
    internal fun createWebView(isPrivate: Boolean): WebView {
        if (isPrivate && !separatesPrivatePages) throw PrivatePagesUnavailableException()
        prepareProfiles()
        val webView = spare.acquire(isPrivate)
        if (isPrivate) WebViewCompat.setProfile(webView, privateProfile())
        val passkeys = PagePasskeys.allowForAnySite(webView.settings, passkeysSupported ?: passkeysFeature)
        if (passkeys != passkeysNoted) {
            passkeysNoted = passkeys
            PagePasskeys.noteEntitled(appContext, passkeys)
        }
        return webView
    }

    internal fun webViewReady(webView: WebView) = webViewLifecycle.viewReady(webView)
    internal fun beforeDestroyWebView(webView: WebView) = webViewLifecycle.beforeDestroy(webView)

    override fun cookieHeader(url: String, isPrivate: Boolean): String? {
        if (!BrowserUrl.isWeb(url)) return null
        if (isPrivate) return null
        return runCatching { CookieManager.getInstance().getCookie(url) }.getOrNull()
    }

    override fun privateCookieHeader(url: String, session: String): String? {
        if (!BrowserUrl.isWeb(url)) return null
        val jar = privateJar?.takeIf { it.session == session } ?: return null
        return runCatching { jar.cookies.getCookie(url) }.getOrNull()
    }

    override fun isPrivateSessionLive(session: String): Boolean = privateJar?.session == session

    override fun addPrivateSessionEndListener(listener: (String) -> Unit): AutoCloseable {
        sessionEndListeners += listener
        return AutoCloseable { sessionEndListeners -= listener }
    }

    internal fun currentPrivateSession(): String? = privateJar?.session

    internal fun acceptsUpload(uri: String): Boolean = UploadCheck.accepts(uri, ownProviderAuthorities, captureUploads)

    @SuppressLint("RequiresFeature")
    private fun prepareProfiles() {
        if (profilesPrepared) return
        profilesPrepared = true
        if (!multiProfileFeature) return
        runCatching {
            val store = ProfileStore.getInstance()
            for (stale in store.allProfileNames.filter { it.startsWith(PRIVATE_PROFILE_PREFIX) }) {
                runCatching { store.deleteProfile(stale) }
            }
        }
    }

    internal fun isOnline(): Boolean = appContext.reachesInternet()

    internal fun isGranted(origin: String, permission: SitePermission, isPrivate: Boolean): Boolean {
        val key = grantKey(origin, permission)
        if (isPrivate) return key in privateGrantedPermissions
        return key in grantedPermissions || rememberedPermissions?.allows(origin, permission) == true
    }

    internal fun grant(origin: String, host: String, permission: SitePermission, isPrivate: Boolean, session: Int) {
        val key = grantKey(origin, permission)
        if (isPrivate) {
            if (session == privateSession) privateGrantedPermissions += key
            return
        }
        grantedPermissions += key
        rememberedPermissions?.remember(origin, host, permission)
    }

    fun forgetGrants(origin: String, revoked: Set<SitePermission>): Int {
        val site = SiteOrigin.of(origin) ?: origin
        grantedPermissions.removeAll { key ->
            val permission = SitePermission.entries.firstOrNull { it.name == key.substringAfterLast('#') }
            key.substringBeforeLast('#') == site && permission != null && SiteOrigin.overlaps(permission, revoked)
        }
        if (SitePermission.Location in revoked) {
            GeolocationPermissions.getInstance().clear(site)
            GeolocationPermissions.getInstance().clear("$site/")
        }
        var reloaded = 0
        for (id in roster.liveIds) {
            val page = roster.page(id) ?: continue
            if (page.isPrivate) continue
            val url = page.state.value.url ?: continue
            if (SiteOrigin.of(url) != site) continue
            page.reload()
            reloaded++
        }
        return reloaded
    }

    private fun grantKey(origin: String, permission: SitePermission): String = "${SiteOrigin.of(origin) ?: origin}#${permission.name}"

    internal fun hostActivity(): Activity? = hostActivity as? Activity

    internal var pageSize: Pair<Int, Int>? = null
    private var parking: android.widget.FrameLayout? = null

    internal fun notePageSize(view: android.view.View, width: Int, height: Int) {
        if (width > 0 && height > 0 && view.parent !== parking) pageSize = width to height
    }

    internal suspend fun <T> parked(web: WebView, draw: suspend () -> T?): T? {
        val activity = hostActivity() ?: return null
        val decor = activity.window?.decorView as? android.view.ViewGroup ?: return null
        val (width, height) = pageSize ?: (decor.width to decor.height)
        if (width <= 0 || height <= 0 || parking != null) return null
        val holder = android.widget.FrameLayout(activity).apply {
            alpha = 0f
            isClickable = false
            isFocusable = false
            descendantFocusability = android.view.ViewGroup.FOCUS_BLOCK_DESCENDANTS
            importantForAccessibility = android.view.View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS
        }
        parking = holder
        decor.addView(holder, 0, android.widget.FrameLayout.LayoutParams(width, height))
        holder.addView(web, android.widget.FrameLayout.LayoutParams(width, height))
        return try {
            draw()
        } finally {
            if (web.parent === holder) holder.removeView(web)
            decor.removeView(holder)
            parking = null
        }
    }

    private fun privateProfile(): String {
        privateProfileName?.let { return it }
        val name = PRIVATE_PROFILE_PREFIX + java.util.UUID.randomUUID()
        privateJar = PrivateJar(java.util.UUID.randomUUID().toString(), ProfileStore.getInstance().getOrCreateProfile(name).cookieManager)
        privateProfileName = name
        return name
    }

    private fun endPrivateBrowsing() {
        privateGrantedPermissions.clear()
        privateSession += 1
        val name = privateProfileName
        privateProfileName = null
        val endedSession = privateJar?.session
        endedSession?.let { session -> sessionEndListeners.forEach { listener -> runCatching { listener(session) } } }
        privateJar = null
        onPrivateBrowsingEnded?.invoke()
        if (name == null || !multiProfileFeature) return
        clearPrivateProfile(name)
    }

    @SuppressLint("RequiresFeature")
    private fun clearPrivateProfile(name: String) {
        val profile = runCatching { ProfileStore.getInstance().getProfile(name) }.getOrNull() ?: return
        runCatching { profile.cookieManager.removeAllCookies { profile.cookieManager.flush() } }
        runCatching { profile.webStorage.deleteAllData() }
        runCatching { profile.geolocationPermissions.clearAll() }
        if (WebViewFeature.isFeatureSupported(WebViewFeature.DELETE_BROWSING_DATA)) {
            runCatching { WebStorageCompat.deleteBrowsingData(profile.webStorage) {} }
        }
    }

    companion object {
        const val LIVE_LIMIT = 6
        private const val PRIVATE_PROFILE_PREFIX = "ardia-private-"
    }
}
