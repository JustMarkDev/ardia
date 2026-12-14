package com.ardia.android

import android.app.Application
import android.content.ComponentCallbacks2
import android.content.res.Configuration
import android.os.Build
import android.provider.Settings
import android.util.Log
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
import com.ardia.android.update.AppUpdates
import com.ardia.browser.DevelopmentWebViewEngine
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

sealed interface Launch {
    data object Opening : Launch
    data class Ready(val browser: Browser) : Launch
    data class Failed(val reason: String) : Launch
}

class ArdiaRustApp : Application(), SyncOwner {
    val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate)
    private val launchState = MutableStateFlow<Launch>(Launch.Opening)
    val launch: StateFlow<Launch> = launchState.asStateFlow()
    private val syncState = MutableStateFlow<AndroidSync?>(null)
    val sync: StateFlow<AndroidSync?> = syncState.asStateFlow()

    override suspend fun awaitSync(): AndroidSync? {
        launch.first { it !is Launch.Opening }
        return syncState.value
    }

    override fun onCreate() {
        super.onCreate()
        com.ardia.logins.NativeLogins.install(this)
        open()
    }

    fun open() {
        launchState.value = Launch.Opening
        scope.launch {
            launchState.value = try {
                val store = CoreStore.open(this@ArdiaRustApp, scope)
                store.start()
                val engine = DevelopmentWebViewEngine(this@ArdiaRustApp, AppLinkPreferences(store))
                val downloads = DownloadCenter(this@ArdiaRustApp, store, { engine }, scope)
                val browser = Browser(this@ArdiaRustApp, store, engine, downloads, TabPictures(this@ArdiaRustApp), scope)
                engine.warmUp()
                browser.start()
                NativeTelemetry.start(this@ArdiaRustApp, store, scope)
                if (store.expoUpgrade.expoDataLeftBehind) {
                    browser.notice("Ardia couldn’t import your previous browser data. The original files are still on this phone.")
                }
                val deviceName = Settings.Global.getString(contentResolver, Settings.Global.DEVICE_NAME) ?: Build.MODEL
                val sync = AndroidSync(this@ArdiaRustApp, store, scope, deviceName)
                syncState.value = sync
                SyncProcessWatch(sync).attach()
                SystemEntryPoints.watch(this@ArdiaRustApp, store, sync, scope)
                scope.launch {
                    sync.received.collect { notices -> browser.notice(if (notices.size == 1) "Tab from ${notices[0].device}" else "${notices.size} tabs from your devices") }
                }
                scope.launch { store.maintain() }
                AppUpdates.start(this@ArdiaRustApp, scope, browser::openSettings)
                Launch.Ready(browser)
            } catch (error: Throwable) {
                Log.e("ArdiaRust", "core failed to open", error)
                Launch.Failed(error.message ?: error.javaClass.simpleName)
            }
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        SystemEntryPoints.configurationChanged(this, newConfig.uiMode, scope)
    }

    override fun onTrimMemory(level: Int) {
        super.onTrimMemory(level)
        val ready = launchState.value as? Launch.Ready ?: return
        ready.browser.store.core.trimMemory()
        if (level >= ComponentCallbacks2.TRIM_MEMORY_BACKGROUND) ready.browser.engine.discardBackgroundPages()
    }
}
