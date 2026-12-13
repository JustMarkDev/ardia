package com.ardia.android

import android.content.ActivityNotFoundException
import android.content.Intent
import android.content.IntentSender
import android.net.Uri
import android.os.Bundle
import android.speech.RecognizerIntent
import android.util.Patterns
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.ardia.android.browse.Browser
import com.ardia.android.ui.AppRoot
import com.ardia.phone.HostTrips
import com.ardia.browser.PageRequest
import com.ardia.mobile.UrlSource
import com.ardia.mobile.validateExternalUrl
import kotlinx.coroutines.flow.filterIsInstance
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch

class MainActivity : ComponentActivity() {
    private val app get() = application as ArdiaRustApp
    private var browser: Browser? = null
    private var pendingIntent: Intent? = null
    private var choosing: PageRequest? = null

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
        if (savedInstanceState == null) pendingIntent = intent
        setContent { AppRoot(app, ::chooseFor) }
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
        ready.engine.attach(this)
        if (lifecycle.currentState.isAtLeast(Lifecycle.State.STARTED)) ready.engine.hostStarted()
        if (lifecycle.currentState.isAtLeast(Lifecycle.State.RESUMED)) ready.engine.enterFront()
        pendingIntent?.let(::handle)
        pendingIntent = null
        lifecycleScope.launch {
            repeatOnLifecycle(Lifecycle.State.STARTED) {
                ready.externalLinks.collect(::openOutside)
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
        if (browser == null) pendingIntent = intent else handle(intent)
    }

    private fun handle(intent: Intent) {
        val ready = browser ?: return
        if (intent.component?.className == "com.ardia.browser.android.system.ShortcutActivity") {
            ready.showStart()
            when (intent.dataString) {
                "ardia://search" -> ready.newRegularTab()
                "ardia://incognito" -> ready.newIncognitoTab()
                "ardia://mac-tabs" -> ready.showSyncedSpaces()
                "ardia://voice" -> {
                    ready.newRegularTab()
                    try {
                        voice.launch(Intent(RecognizerIntent.ACTION_RECOGNIZE_SPEECH).apply {
                            putExtra(RecognizerIntent.EXTRA_LANGUAGE_MODEL, RecognizerIntent.LANGUAGE_MODEL_FREE_FORM)
                        })
                    } catch (_: ActivityNotFoundException) {
                        ready.notice("Voice search is unavailable")
                    }
                }
            }
            return
        }
        when (intent.action) {
            Intent.ACTION_PROCESS_TEXT -> {
                val query = intent.getCharSequenceExtra(Intent.EXTRA_PROCESS_TEXT)?.toString()?.trim().orEmpty()
                if (query.isNotEmpty()) {
                    ready.newRegularTab()
                    ready.submit(query)
                }
            }
            Intent.ACTION_VIEW -> {
                val text = intent.dataString ?: return
                val checked = runCatching { validateExternalUrl(text, UrlSource.DEFAULT_BROWSER) }.getOrNull() ?: return
                ready.openFromApp(checked.url)
            }
            Intent.ACTION_WEB_SEARCH -> {
                val query = intent.getStringExtra("query")?.takeIf { it.isNotBlank() } ?: return
                ready.setIncognito(false)
                ready.submit(query)
            }
            Intent.ACTION_SEND -> {
                val text = intent.getStringExtra(Intent.EXTRA_TEXT)?.trim()?.takeIf { it.isNotEmpty() } ?: return
                val link = Patterns.WEB_URL.matcher(text).takeIf { it.find() }?.group()
                val checked = link?.let { runCatching { validateExternalUrl(it, UrlSource.SHARE_EXTENSION) }.getOrNull() }
                if (checked != null) ready.openFromApp(checked.url) else {
                    ready.setIncognito(false)
                    ready.submit(text)
                }
            }
        }
    }

    override fun onStart() {
        super.onStart()
        browser?.engine?.hostStarted()
    }

    override fun onResume() {
        super.onResume()
        HostTrips.returned()
        browser?.let {
            it.engine.enterFront()
            it.runAutoArchive()
        }
    }

    override fun onPause() {
        browser?.let {
            it.engine.leaveFront()
            it.persistShown()
        }
        super.onPause()
    }

    override fun onStop() {
        browser?.let { ready ->
            ready.engine.hostStopped()
            if (!isChangingConfigurations && !HostTrips.awaitingResult) app.scope.launch { ready.clearOnLeaving() }
        }
        super.onStop()
    }

    override fun onDestroy() {
        browser?.engine?.detach(this)
        super.onDestroy()
    }
}
