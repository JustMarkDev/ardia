package com.ardia.android.ui

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.print.PrintAttributes
import android.print.PrintManager
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import androidx.core.content.pm.ShortcutInfoCompat
import androidx.core.content.pm.ShortcutManagerCompat
import androidx.core.graphics.drawable.IconCompat
import java.util.UUID
import androidx.compose.runtime.Composable
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.LaunchedEffect
import com.ardia.android.browse.Browser
import com.ardia.android.browse.ElementZapController
import com.ardia.android.browse.NightShadeController
import com.ardia.android.browse.PageTranslation
import com.ardia.android.browse.SiteDarkChoice
import com.ardia.android.theme.LocalAppDark
import com.ardia.browser.BrowserUrl
import com.ardia.browser.Page
import com.ardia.mobile.UrlSource
import com.ardia.mobile.validateExternalUrl
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

object PageMenuWords {
    const val TRANSLATE = "Translate Page"
    const val TRANSLATE_ASK = "Translate with Google?"
    const val TRANSLATE_WHY = "Google will see this page’s address."
    const val TRANSLATE_CONFIRM = "Translate"
    const val CANCEL = "Cancel"
    const val ADAPTIVE_DARK = "Adaptive Dark"
    const val RESET_DEFAULT = "Reset to Default"
    const val HIDE_ITEMS = "Hide Distracting Items"
    const val SITE_SETTINGS = "Site Settings"
    const val ALL_SITE_SETTINGS = "All Site Settings"
    const val ADD_READING = "Add to Reading List"
    const val REMOVE_READING = "Remove from Reading List"
    const val SAVED_READING = "Saved to Reading List"
    const val REMOVED_READING = "Removed from Reading List"
    const val READING_FAILED = "Couldn't Update Reading List"
    const val HIDDEN_SHOWN = "Hidden Items Shown"
    const val HIDDEN_ITEMS = "Hidden Items"
    const val REVOKE = "Revoke"
    const val PRINT = "Print"
    const val ADD_TO_HOME_SCREEN = "Add to Home Screen"
    const val PRINT_UNAVAILABLE = "Couldn't Print Page"
    const val SHORTCUT_ADDED = "Added to Home Screen"
    const val SHORTCUT_UNAVAILABLE = "Couldn't Add to Home Screen"

    fun showHidden(count: Int): String = "Show Hidden Items ($count)"
}

private fun findWebView(view: View?): WebView? {
    if (view == null) return null
    if (view is WebView) return view
    if (view is ViewGroup) {
        for (i in 0 until view.childCount) {
            findWebView(view.getChildAt(i))?.let { return it }
        }
    }
    return null
}

fun printPage(context: Context, page: Page?, url: String, title: String): Boolean {
    if (page == null || !BrowserUrl.isWeb(url)) return false
    val web = findWebView(page.view.value) ?: return false
    val manager = context.getSystemService(Context.PRINT_SERVICE) as? PrintManager ?: return false
    val jobName = title.trim().ifEmpty { BrowserUrl.rawHost(url) ?: url }
    return runCatching {
        manager.print(jobName, web.createPrintDocumentAdapter(jobName), PrintAttributes.Builder().build()) != null
    }.getOrDefault(false)
}

fun pinPageToHomeScreen(context: Context, page: Page?, url: String, title: String): Boolean {
    if (!BrowserUrl.isWeb(url) || !ShortcutManagerCompat.isRequestPinShortcutSupported(context)) return false
    val label = title.trim().ifEmpty { BrowserUrl.rawHost(url) ?: url }.take(80)
    val icon = page?.state?.value?.favicon?.let(IconCompat::createWithBitmap)
        ?: IconCompat.createWithResource(context, context.applicationInfo.icon)
    val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url)).setPackage(context.packageName)
    val shortcut = ShortcutInfoCompat.Builder(context, "page-${UUID.randomUUID()}")
        .setShortLabel(label)
        .setLongLabel(label)
        .setIcon(icon)
        .setIntent(intent)
        .build()
    return runCatching { ShortcutManagerCompat.requestPinShortcut(context, shortcut, null) }.getOrDefault(false)
}

object TranslationConsent {
    private const val PREFERENCES = "ardia-page-translation"
    private const val CONFIRMED = "confirmed"

    fun confirmed(context: Context): Boolean =
        context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).getBoolean(CONFIRMED, false)

    fun confirm(context: Context) {
        context.getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE).edit().putBoolean(CONFIRMED, true).apply()
    }

    fun asks(context: Context, isPrivate: Boolean): Boolean = PageTranslation.asks(isPrivate, confirmed(context))

    fun translate(context: Context, page: Page?, url: String, isPrivate: Boolean): Boolean {
        val target = PageTranslation.url(url, PageTranslation.systemLanguage()) ?: return false
        if (!isPrivate) confirm(context)
        page?.load(target) ?: return false
        return true
    }

    fun offered(url: String): Boolean = BrowserUrl.isWeb(url) && !PageTranslation.isTranslated(url)
}

@Stable
class AdaptiveDarkFacts(private val controller: NightShadeController, private val host: String?, private val isPrivate: Boolean, private val dark: Boolean, private val refresh: () -> Unit) {
    val offered: Boolean get() = host != null
    val on: Boolean get() = controller.isOn(host, isPrivate, dark)
    val overridden: Boolean get() = controller.choice(host, isPrivate) != SiteDarkChoice.Default

    fun set(on: Boolean) {
        controller.setSite(on, host, isPrivate)
        refresh()
    }

    fun reset() {
        controller.resetSite(host, isPrivate)
        refresh()
    }
}

@Composable
fun rememberAdaptiveDark(browser: Browser, url: String, isPrivate: Boolean): AdaptiveDarkFacts {
    val controller = remember(browser) { NightShadeController.of(browser.store) }
    val revision by controller.revision.collectAsState()
    val dark = LocalAppDark.current
    val host = url.takeIf(BrowserUrl::isWeb)?.let(BrowserUrl::host)?.let(NightShadeController::siteOf)
    return remember(controller, revision, host, isPrivate, dark) {
        AdaptiveDarkFacts(controller, host, isPrivate, dark) { browser.engine.refreshSitePreferences() }
    }
}

@Stable
class ReadingListFacts(private val browser: Browser, private val scope: CoroutineScope, val url: String, private val title: String, val offered: Boolean) {
    var saved: Boolean? by mutableStateOf(null)
        private set

    private val list by lazy { browser.store.core.readingList() }

    suspend fun load() {
        if (!offered) return
        val key = normalized(url) ?: return
        saved = runCatching { list.list(false, LIST_LIMIT).any { normalized(it.url) == key } }.getOrNull()
    }

    fun toggle(feedback: (String) -> Unit) {
        val wasSaved = saved ?: return
        scope.launch {
            val done = runCatching {
                if (wasSaved) list.remove(listOf(url)) else list.add(url, title)
            }.isSuccess
            if (done) {
                saved = !wasSaved
                browser.store.noteReadingListChanged()
            }
            feedback(
                when {
                    !done -> PageMenuWords.READING_FAILED
                    wasSaved -> PageMenuWords.REMOVED_READING
                    else -> PageMenuWords.SAVED_READING
                },
            )
        }
    }

    companion object {
        private const val LIST_LIMIT = 5_000u

        fun normalized(url: String): String? = runCatching { validateExternalUrl(url, UrlSource.PAGE).url }.getOrNull()
    }
}

@Composable
fun rememberReadingList(browser: Browser, url: String, title: String, isPrivate: Boolean): ReadingListFacts {
    val scope = rememberCoroutineScope()
    val facts = remember(browser, url, isPrivate) { ReadingListFacts(browser, scope, url, title, !isPrivate && BrowserUrl.isWeb(url)) }
    LaunchedEffect(facts) { facts.load() }
    return facts
}

@Composable
fun rememberHiddenCount(browser: Browser, url: String): Pair<String?, Int> {
    val zap = remember(browser) { ElementZapController.of(browser) }
    val counts by zap.hiddenCounts.collectAsState()
    val host = zap.hostOf(url)
    LaunchedEffect(host) { zap.refreshCount(host) }
    return host to (host?.let { counts[it] } ?: 0)
}
