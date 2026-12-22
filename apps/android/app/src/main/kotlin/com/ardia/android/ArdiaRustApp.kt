package com.ardia.android

import android.app.Application
import android.content.ComponentCallbacks2
import android.content.Intent
import android.content.res.Configuration
import android.os.Build
import android.provider.Settings
import android.util.Log
import android.view.Choreographer
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewStartUpConfig
import com.ardia.android.browse.Browser
import com.ardia.android.browse.DownloadCenter
import com.ardia.android.browse.TabPictures
import com.ardia.android.core.CoreStore
import com.ardia.android.sync.AndroidSync
import com.ardia.android.sync.SyncOwner
import com.ardia.android.sync.SyncProcessWatch
import com.ardia.android.system.AppLinkPreferences
import com.ardia.android.system.SystemEntryPoints
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.android.ui.FaviconCache
import com.ardia.android.update.AppUpdates
import com.ardia.browser.DevelopmentWebViewEngine
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withContext
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.coroutines.resume

sealed interface Launch {
    data object Opening : Launch
    data class Ready(val browser: Browser) : Launch
    data class Failed(val reason: String) : Launch
}

private const val FIRST_FRAME_WAIT_MS = 500L

class ArdiaRustApp : Application(), SyncOwner {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val launchState = MutableStateFlow<Launch>(Launch.Opening)
    val launch: StateFlow<Launch> = launchState.asStateFlow()
    private val syncState = MutableStateFlow<AndroidSync?>(null)
    val sync: StateFlow<AndroidSync?> = syncState.asStateFlow()
    private val settledState = MutableStateFlow(false)
    val settled: StateFlow<Boolean> = settledState.asStateFlow()
    internal val pendingIntent = MutableStateFlow<Intent?>(null)

    override suspend fun awaitSync(): AndroidSync? {
        settled.first { it }
        return syncState.value
    }

    override fun onCreate() {
        super.onCreate()
        com.ardia.logins.NativeLogins.install(this)
        FaviconCache.install(this)
        com.ardia.browser.SystemTrust.watch(this)
        warmUpWebViewEarly()
        open()
    }

    private fun warmUpWebViewEarly() {
        runCatching {
            val config = WebViewStartUpConfig.Builder(java.util.concurrent.Executors.newSingleThreadExecutor()).build()
            WebViewCompat.startUpWebView(this, config, WebViewCompat.WebViewStartUpCallback {})
        }
    }

    fun open() {
        settledState.value = false
        launchState.value = Launch.Opening
        scope.launch {
            val browser = try {
                val (store, pictures) = withContext(Dispatchers.IO) {
                    val opened = CoreStore.open(this@ArdiaRustApp, scope)
                    opened.start()
                    opened to TabPictures(this@ArdiaRustApp)
                }
                val engine = DevelopmentWebViewEngine(this@ArdiaRustApp, AppLinkPreferences(store))
                val downloads = DownloadCenter(this@ArdiaRustApp, store, { engine }, scope)
                val browser = Browser(this@ArdiaRustApp, store, engine, downloads, pictures, scope)
                browser.blocking.startPreparing()
                engine.warmUp()
                browser.clearLeftFromLastSession()
                browser.start()
                browser
            } catch (error: Throwable) {
                Log.e("ArdiaRust", "core failed to open", error)
                launchState.value = Launch.Failed(error.message ?: error.javaClass.simpleName)
                settledState.value = true
                return@launch
            }
            launchState.value = Launch.Ready(browser)
            try {
                awaitFirstFrames()
                settle(browser)
            } catch (error: Throwable) {
                Log.e("ArdiaRust", "post-launch setup failed", error)
            } finally {
                settledState.value = true
            }
        }
    }

    private suspend fun awaitFirstFrames() {
        withTimeoutOrNull(FIRST_FRAME_WAIT_MS) {
            val choreographer = Choreographer.getInstance()
            repeat(2) {
                suspendCancellableCoroutine { cont ->
                    val callback = Choreographer.FrameCallback { if (cont.isActive) cont.resume(Unit) }
                    choreographer.postFrameCallback(callback)
                    cont.invokeOnCancellation { choreographer.removeFrameCallback(callback) }
                }
            }
        }
    }

    private suspend fun settle(browser: Browser) {
        val store = browser.store
        NativeTelemetry.start(this, store, scope)
        browser.blocking.startBackgroundWork()
        browser.reading.warmUp(this)
        if (store.expoUpgrade.expoDataLeftBehind) {
            browser.notice("Ardia couldn’t import your previous browser data. The original files are still on this phone.")
        }
        val deviceName = withContext(Dispatchers.IO) {
            Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME)
        } ?: Build.MODEL
        val sync = AndroidSync(this, store, scope, deviceName)
        syncState.value = sync
        SyncProcessWatch(sync).attach()
        SystemEntryPoints.watch(this, store, sync, scope)
        scope.launch(Dispatchers.Default) { dropUnlistedIcons(browser, sync) }
        scope.launch {
            sync.received.collect { notices -> browser.notice(if (notices.size == 1) "Tab from ${notices[0].device}" else "${notices.size} tabs from your devices") }
        }
        scope.launch { store.maintain() }
        browser.runAutoArchive()
        browser.engine.prepareNewWebView()
        AppUpdates.start(this, scope, browser::openSettings)
    }

    private suspend fun dropUnlistedIcons(browser: Browser, sync: AndroidSync) {
        combine(sync.loaded, sync.state) { loaded, state -> loaded || state.view != null }.first { it }
        FaviconCache.followDeletes(browser.store) {
            val profiles = sync.state.value.view?.profiles.orEmpty()
            val shownHere = profiles.flatMap { it.history }.map { it.url } + browser.sitePermissions.grants.value.map { it.origin }
            browser.store.history.listedIcons(profiles, shownHere)
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        SystemEntryPoints.configurationChanged(this, newConfig.uiMode, scope)
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        trimMemory(level)
    }

    @Deprecated("Deprecated in Android")
    override fun onLowMemory() {
        super.onLowMemory()
        trimMemory(ComponentCallbacks2.TRIM_MEMORY_COMPLETE)
    }

    private fun trimMemory(level: Int) {
        FaviconCache.trimImages(level)
        val ready = launchState.value as? Launch.Ready ?: return
        ready.browser.pictures.trimImages(level)
        scope.launch(Dispatchers.IO) { ready.browser.store.core.trimMemory() }
        if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND) ready.browser.engine.discardBackgroundPages()
    }
}
