package com.ardia.android

import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.IntentSender
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.speech.RecognizerIntent
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.ui.Modifier
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.ardia.android.browse.Browser
import com.ardia.android.browse.PrivateScreen
import com.ardia.android.browse.SearchOrigin
import com.ardia.android.share.PhoneSpaces
import com.ardia.android.system.IncomingLinks
import com.ardia.android.system.LinkAction
import com.ardia.android.system.LinkState
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.appmodel.SystemLink
import com.ardia.android.ui.AppRoot
import com.ardia.android.ui.ElementZapLayer
import com.ardia.android.update.AppUpdates
import com.ardia.browser.PageMediaFloat
import com.ardia.browser.PageRequest
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.validateExternalUrl
import com.ardia.phone.HostTrips
import com.ardia.phone.InsetHold
import com.ardia.phone.NativePictureInPicture
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private val app get() = application as ArdiaRustApp
    private var browser: Browser? = null
    private var choosing: PageRequest? = null

    @Volatile
    private var away = false

    private val voice = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
        if (result.resultCode == RESULT_OK) {
            val words = result.data?.getStringArrayListExtra(RecognizerIntent.EXTRA_RESULTS)?.firstOrNull()
            if (!words.isNullOrBlank()) browser?.submit(words)
        }
    }

    private val chooseFiles = registerForActivityResult(ActivityResultContracts.OpenMultipleDocuments()) { uris ->
        val request = choosing ?: return@registerForActivityResult
        choosing = null
        request.answer(if (uris.isNullOrEmpty()) PageRequest.Answer.Dismissed else PageRequest.Answer.Files(uris))
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        enableEdgeToEdge()
        super.onCreate(savedInstanceState)
        preferHighRefreshRate()
        if (savedInstanceState == null) app.pendingIntent.value = intent
        NativePictureInPicture.created(this)
        AppUpdates.noteLaunchIntent(this, intent)
        setContent {
            Box(Modifier.fillMaxSize()) {
                AppRoot(app, ::chooseFor)
                ElementZapLayer(app)
            }
        }
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val handled = browser?.back() ?: false
                if (!handled) moveTaskToBack(true)
            }
        })
        lifecycleScope.launch {
            val ready = app.launch.filterIsInstance<Launch.Ready>().first()
            attach(ready.browser)
        }
    }

    private fun attach(ready: Browser) {
        browser = ready
        ready.attachActivity(this)
        if (lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) {
            ready.engine.hostStarted()
            ready.becameActive()
        }
        if (lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) ready.engine.enterFront()
        lifecycleScope.launch { PrivateScreen.shown(ready).collect { PrivateScreen.hideFromRecents(this@MainActivity, it) } }
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                launch { ready.externalLinks.collect(::openOutside) }
                app.settled.first { it }
                AppIcons.markTask(this@MainActivity)
                app.pendingIntent.collect { next ->
                    if (next != null) {
                        app.pendingIntent.value = null
                        handle(next)
                    }
                }
            }
        }
    }

    private fun chooseFor(request: PageRequest) {
        val kind = request.kind as? PageRequest.Kind.FileChooser ?: return
        choosing?.dismiss()
        choosing = request
        val types = kind.acceptTypes.filter { it.contains('/') }.ifEmpty { listOf("*/*") }
        try {
            chooseFiles.launch(types.toTypedArray())
        } catch (error: ActivityNotFoundException) {
            choosing = null
            request.dismiss()
        }
    }

    private fun openOutside(url: String) {
        val intent = runCatching { Intent.parseUri(url, Intent.URI_INTENT_SCHEME) }.getOrNull() ?: Intent(Intent.ACTION_VIEW, Uri.parse(url))
        intent.addCategory(Intent.CATEGORY_BROWSABLE)
        intent.component = null
        intent.selector = null
        try {
            startActivity(intent)
        } catch (error: ActivityNotFoundException) {
            browser?.notice("No app can open this link")
        }
    }

    @Suppress("OVERRIDE_DEPRECATION", "DEPRECATION")
    override fun startActivityForResult(intent: Intent, requestCode: Int, options: Bundle?) {
        HostTrips.forRequest(requestCode) { super.startActivityForResult(intent, requestCode, options) }
    }

    @Suppress("OVERRIDE_DEPRECATION", "DEPRECATION")
    override fun startIntentSenderForResult(intent: IntentSender, requestCode: Int, fillInIntent: Intent?, flagsMask: Int, flagsValues: Int, extraFlags: Int, options: Bundle?) {
        HostTrips.forRequest(requestCode) { super.startIntentSenderForResult(intent, requestCode, fillInIntent, flagsMask, flagsValues, extraFlags, options) }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        AppUpdates.noteLaunchIntent(this, intent)
        app.pendingIntent.value = intent
    }

    private fun handle(intent: Intent) {
        val ready = browser ?: return
        val signed = IncomingLinks.signed(this, intent)
        IncomingLinks.counted(intent, signed)?.let(NativeTelemetry::count)
        when (intent.action) {
            Intent.ACTION_PROCESS_TEXT -> {
                val query = intent.getCharSequenceExtra(Intent.EXTRA_PROCESS_TEXT)?.toString()?.trim().orEmpty()
                if (query.isNotEmpty()) {
                    dismissCovers(ready)
                    ready.newRegularTab()
                    ready.submit(query)
                }
            }
            Intent.ACTION_VIEW -> view(ready, intent, signed)
            Intent.ACTION_WEB_SEARCH -> {
                val query = intent.getStringExtra("query")?.takeIf { it.isNotBlank() } ?: return
                dismissCovers(ready)
                ready.setIncognito(false)
                ready.submit(query)
            }
        }
    }

    private fun view(ready: Browser, intent: Intent, signed: Boolean) {
        val text = intent.dataString ?: return
        if (!IncomingLinks.fits(text)) return
        val scheme = intent.data?.scheme?.lowercase() ?: return
        val fromShortcut = intent.component?.className == IncomingLinks.SHORTCUT_ACTIVITY
        val source = IncomingLinks.sourceOf(scheme, signed, intent.getStringExtra(IncomingLinks.SOURCE_EXTRA), fromShortcut)
        val link = when (scheme) {
            "http", "https" -> SystemLink.Open(text)
            SystemLink.SCHEME -> SystemLink.parse(text) ?: return
            else -> return
        }
        val state = LinkState(
            syncOffered = IncomingLinks.syncOffered(this),
            syncEnabled = app.sync.value?.state?.value?.isEnabled == true,
            incognitoShown = ready.incognito.value,
            isOpenTab = { id -> ready.tab(id)?.isPrivate == false },
        )
        val space = if (signed) intent.getStringExtra(IncomingLinks.SPACE_EXTRA) else null
        perform(ready, IncomingLinks.actionFor(link, source, state, space))
    }

    private fun dismissCovers(ready: Browser) {
        ready.closeSettings()
        ready.closeLibrary()
        ready.closeArchive()
    }

    private fun perform(ready: Browser, action: LinkAction) {
        when (action) {
            is LinkAction.OpenUrl -> {
                val checked = runCatching { validateExternalUrl(action.url, action.source.urlSource) }.getOrNull() ?: return
                dismissCovers(ready)
                ready.cancelSearch()
                if (action.spaceId != null && PhoneSpaces.open(ready, checked.url, action.spaceId)) {
                    ready.setIncognito(false)
                } else if (action.source.fromAnotherApp) {
                    ready.openFromApp(checked.url)
                } else {
                    ready.setIncognito(false)
                    ready.openTab(checked.url, TabOrigin.LINK, isPrivate = false)
                }
            }
            is LinkAction.SearchNow -> {
                dismissCovers(ready)
                ready.cancelSearch()
                ready.setIncognito(false)
                ready.submit(action.query)
            }
            is LinkAction.Tray -> {
                dismissCovers(ready)
                ready.showStart()
                if (ready.setIncognito(action.incognito)) ready.openSearch(SearchOrigin.Start, action.query)
            }
            LinkAction.Voice -> {
                dismissCovers(ready)
                ready.showStart()
                ready.newRegularTab()
                try {
                    voice.launch(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
                        putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                    })
                } catch (_: ActivityNotFoundException) {
                    ready.notice("Voice search is unavailable")
                }
            }
            is LinkAction.ShowTab -> {
                dismissCovers(ready)
                ready.switchToTab(action.id)
            }
            LinkAction.Spaces -> {
                dismissCovers(ready)
                ready.showSyncedSpaces()
            }
            LinkAction.SyncSettings -> {
                ready.closeLibrary()
                ready.closeArchive()
                ready.openSettings()
            }
            LinkAction.None -> Unit
        }
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        InsetHold.window.configurationChanged(newConfig)
        super.onConfigurationChanged(newConfig)
    }

    override fun onUserLeaveHint() {
        super.onUserLeaveHint()
        NativePictureInPicture.userLeaving()
    }

    override fun onPictureInPictureModeChanged(isInPictureInPictureMode: Boolean, newConfig: Configuration) {
        super.onPictureInPictureModeChanged(isInPictureInPictureMode, newConfig)
        val stage = when {
            lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED) -> PageMediaFloat.Stage.Resumed
            lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED) -> PageMediaFloat.Stage.Started
            else -> PageMediaFloat.Stage.Stopped
        }
        NativePictureInPicture.modeChanged(this, isInPictureInPictureMode, stage)
    }

    override fun onStart() {
        away = false
        super.onStart()
        browser?.engine?.hostStarted()
        browser?.becameActive()
    }

    override fun onResume() {
        super.onResume()
        preferHighRefreshRate()
        HostTrips.returned()
        NativePictureInPicture.resumed(this)
        AppUpdates.cameToFront(this)
        browser?.let {
            it.engine.enterFront()
            app.scope.launch(kotlinx.coroutines.Dispatchers.IO) { it.runAutoArchive() }
        }
    }

    override fun onPause() {
        AppUpdates.leftFront()
        browser?.let {
            if (!isInPictureInPictureMode) it.engine.leaveFront()
            it.persistShown()
        }
        super.onPause()
    }

    override fun onStop() {
        if (!isChangingConfigurations) NativePictureInPicture.stopped(isInPictureInPictureMode)
        browser?.let { ready ->
            if (!isInPictureInPictureMode) ready.engine.hostStopped()
            if (!isChangingConfigurations && !isInPictureInPictureMode && !HostTrips.awaitingResult) app.scope.launch { ready.clearOnLeaving() }
        }
        super.onStop()
        if (isChangingConfigurations) return
        away = true
        AppIcons.applyWanted(this) { away }
    }

    override fun onDestroy() {
        browser?.detachActivity(this)
        super.onDestroy()
    }

    private fun preferHighRefreshRate() {
        val activeDisplay = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) display else null
        val current = activeDisplay?.mode ?: return
        val best = activeDisplay.supportedModes
            .filter { it.physicalWidth == current.physicalWidth && it.physicalHeight == current.physicalHeight }
            .maxByOrNull { it.refreshRate }
            ?: return
        val params = window.attributes
        if (params.preferredDisplayModeId == best.modeId && params.preferredRefreshRate == best.refreshRate) return
        params.preferredDisplayModeId = best.modeId
        params.preferredRefreshRate = best.refreshRate
        window.attributes = params
    }
}
