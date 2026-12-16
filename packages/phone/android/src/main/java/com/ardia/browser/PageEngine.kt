package com.ardia.browser

import android.content.Context
import android.view.View
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharedFlow
import kotlinx.coroutines.flow.StateFlow

data class PageSetup(
    val url: String? = null,
    val title: String = "",
    val isPrivate: Boolean = false,
    val savedState: ByteArray? = null,
    val firstVisit: VisitKind = VisitKind.Restored,
) {
    override fun equals(other: Any?): Boolean = other is PageSetup && url == other.url && title == other.title &&
        isPrivate == other.isPrivate && savedState.contentEquals(other.savedState) && firstVisit == other.firstVisit

    override fun hashCode(): Int = listOf(url, title, isPrivate, savedState?.contentHashCode(), firstVisit).hashCode()

    companion object {
        fun fresh(url: String, kind: VisitKind, title: String = "", isPrivate: Boolean = false) =
            PageSetup(url = url, title = title, isPrivate = isPrivate, firstVisit = kind)
    }
}

interface Page : AutoCloseable {
    val id: String
    val isPrivate: Boolean
    val state: StateFlow<PageState>
    val view: StateFlow<View?>
    val request: StateFlow<PageRequest?>
    val find: StateFlow<FindResult?>
    val fullscreen: StateFlow<FullscreenVideo?>
    val events: SharedFlow<PageEvent>
    val scrollRevision: StateFlow<Long> get() = NO_SCROLL_REVISION

    fun load(url: String)

    fun reload()

    fun stop()

    fun goBack(): Boolean

    fun goForward(): Boolean

    fun visitDespiteCertificate(token: String): Boolean = false

    fun find(text: String)

    fun findNext()

    fun findPrevious()

    fun endFind()

    fun setPageZoom(zoom: Double)

    fun zoomIn()

    fun zoomOut()

    fun setDesktopSite(enabled: Boolean)

    fun setFooterClearance(dp: Float) = Unit

    fun download(url: String, fileName: String? = null)

    suspend fun readableContent(): ReadableContent

    suspend fun snapshot(maxWidth: Int = SNAPSHOT_WIDTH, windowCopy: Boolean = true): Capture?

    suspend fun sampleTone(topInset: Int, bottomInset: Int): PageTone?

    suspend fun awaitToneSettled(): Boolean = true

    suspend fun awaitToneRetryAfterTouch(startedAt: Long): Boolean = false

    fun saveState(): ByteArray?

    companion object {
        const val SNAPSHOT_WIDTH = 600
        private val NO_SCROLL_REVISION: StateFlow<Long> = MutableStateFlow(0L)
    }
}

interface PageEngine {
    val name: String
    val isDevelopmentOnly: Boolean
    val separatesPrivatePages: Boolean
    val livePageIds: List<String>
    var filter: PageFilter?
    var privateFilter: PageFilter?
    var isInspectable: Boolean
    var onPrivateBrowsingEnded: (() -> Unit)?

    fun open(id: String, setup: PageSetup): Page

    fun openPopup(id: String, popup: PopupRequest): Page

    fun existing(id: String): Page?

    fun close(id: String)

    fun discardBackgroundPages()

    fun refreshSitePreferences()

    fun attach(activity: Context)

    fun detach(activity: Context)

    fun warmUp()

    suspend fun clearWebsiteData(kinds: Set<WebsiteDataKind>)

    fun cookieHeader(url: String, isPrivate: Boolean): String? = null

    fun privateCookieHeader(url: String, session: String): String? = null

    fun isPrivateSessionLive(session: String): Boolean = false

    fun addPrivateSessionEndListener(listener: (String) -> Unit): AutoCloseable = AutoCloseable {}
}
