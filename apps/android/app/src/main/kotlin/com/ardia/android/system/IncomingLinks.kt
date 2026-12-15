package com.ardia.android.system

import android.content.Context
import android.content.Intent
import com.ardia.android.MainActivity
import com.ardia.android.R
import com.ardia.android.telemetry.Counted
import com.ardia.appmodel.SystemLink
import com.ardia.browser.BrowserUrl
import com.ardia.mobile.UrlSource
import com.ardia.phone.LinkKey

enum class LinkSource(val trusted: Boolean, val fromAnotherApp: Boolean, val urlSource: UrlSource) {
    Web(trusted = false, fromAnotherApp = true, urlSource = UrlSource.DEFAULT_BROWSER),
    Intent(trusted = true, fromAnotherApp = true, urlSource = UrlSource.INTENT),
    System(trusted = false, fromAnotherApp = false, urlSource = UrlSource.DEEP_LINK_UNSIGNED),
    Extension(trusted = true, fromAnotherApp = false, urlSource = UrlSource.DEEP_LINK_SIGNED),
    Shortcut(trusted = true, fromAnotherApp = false, urlSource = UrlSource.DEEP_LINK_SIGNED),
}

data class LinkState(
    val syncOffered: Boolean,
    val syncEnabled: Boolean,
    val incognitoShown: Boolean,
    val isOpenTab: (String) -> Boolean,
)

sealed interface LinkAction {
    data class OpenUrl(val url: String, val source: LinkSource, val spaceId: String? = null) : LinkAction
    data class SearchNow(val query: String) : LinkAction
    data class Tray(val query: String, val incognito: Boolean = false) : LinkAction
    data object Voice : LinkAction
    data class ShowTab(val id: String) : LinkAction
    data object Spaces : LinkAction
    data object SyncSettings : LinkAction
    data object None : LinkAction
}

object IncomingLinks {
    const val SOURCE_EXTRA = "com.ardia.SOURCE"
    const val COUNT_EXTRA = "com.ardia.COUNT"
    const val SPACE_EXTRA = "com.ardia.SPACE"
    const val SHORTCUT_ACTIVITY = "com.ardia.browser.android.system.ShortcutActivity"
    const val LONGEST_LINK = 32 * 1024
    private const val LONGEST_QUERY = 2048
    private const val LONGEST_ID = 128
    private val cleanId = Regex("[A-Za-z0-9_-]+")

    fun fits(link: String): Boolean = link.length <= LONGEST_LINK && link.toByteArray(Charsets.UTF_8).size <= LONGEST_LINK

    fun clamp(text: String, limit: Int): String {
        if (text.length <= limit) return text
        val end = if (Character.isHighSurrogate(text[limit - 1])) limit - 1 else limit
        return text.substring(0, end)
    }

    fun isCleanId(id: String): Boolean = id.length <= LONGEST_ID && cleanId.matches(id)

    fun spaceFor(source: LinkSource, requested: String?): String? = requested?.takeIf { source.trusted && isCleanId(it) }

    fun sharedSearch(text: String): SystemLink.Search = SystemLink.Search(clamp(text, LONGEST_QUERY))

    fun signed(context: Context, intent: Intent): Boolean = LinkKey.matches(intent.getStringExtra(LinkKey.EXTRA), LinkKey.of(context))

    fun syncOffered(context: Context): Boolean = context.resources.getBoolean(R.bool.ardia_sync_offered)

    fun sourceOf(scheme: String, signed: Boolean, declared: String?, fromShortcut: Boolean): LinkSource = when {
        fromShortcut -> LinkSource.Shortcut
        scheme == SystemLink.SCHEME -> when {
            !signed -> LinkSource.System
            declared == "shortcut" -> LinkSource.Shortcut
            else -> LinkSource.Extension
        }
        signed && declared == "extension" -> LinkSource.Extension
        else -> LinkSource.Web
    }

    fun counted(intent: Intent, signed: Boolean): Counted? =
        if (signed) intent.getStringExtra(COUNT_EXTRA)?.let(Counted::ofWire)?.takeIf { it in tileCounts } else null

    private val tileCounts = setOf(Counted.SearchTileTaps, Counted.VoiceTileTaps, Counted.IncognitoTileTaps)

    fun actionFor(link: SystemLink, source: LinkSource, state: LinkState, spaceId: String? = null): LinkAction = when (link) {
        is SystemLink.Open -> {
            val url = link.url.trim()
            if (BrowserUrl.isWeb(url) && fits(url)) LinkAction.OpenUrl(url, source, spaceFor(source, spaceId)) else LinkAction.None
        }
        is SystemLink.Search -> {
            val query = link.query?.trim()?.let { clamp(it, LONGEST_QUERY) }?.trim().orEmpty()
            when {
                query.isEmpty() -> LinkAction.Tray("")
                source.trusted -> LinkAction.SearchNow(query)
                else -> LinkAction.Tray(query)
            }
        }
        SystemLink.VoiceSearch -> if (source.trusted) LinkAction.Voice else LinkAction.Tray("")
        SystemLink.Incognito -> LinkAction.Tray("", incognito = source.trusted)
        is SystemLink.Tab -> when {
            !isCleanId(link.id) -> LinkAction.None
            state.incognitoShown && !source.trusted -> LinkAction.None
            state.isOpenTab(link.id) -> LinkAction.ShowTab(link.id)
            else -> LinkAction.None
        }
        SystemLink.MacTabs -> when {
            !state.syncOffered -> LinkAction.None
            state.syncEnabled -> LinkAction.Spaces
            else -> LinkAction.SyncSettings
        }
    }

    fun intentFor(context: Context, link: SystemLink, counted: Counted? = null): Intent =
        Intent(Intent.ACTION_VIEW, android.net.Uri.parse(link.uri))
            .setClass(context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            .putExtra(LinkKey.EXTRA, LinkKey.of(context))
            .apply { counted?.let { putExtra(COUNT_EXTRA, it.wire) } }

    fun openIntentFor(context: Context, url: String): Intent =
        Intent(Intent.ACTION_VIEW, android.net.Uri.parse(url))
            .setClass(context, MainActivity::class.java)
            .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            .putExtra(SOURCE_EXTRA, "extension")
            .putExtra(LinkKey.EXTRA, LinkKey.of(context))
}
