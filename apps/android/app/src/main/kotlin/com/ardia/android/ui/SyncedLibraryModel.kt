package com.ardia.android.ui

import android.content.Context
import com.ardia.android.ArdiaRustApp
import com.ardia.android.browse.Browser
import com.ardia.android.sync.AndroidSync
import com.ardia.android.sync.SyncState
import com.ardia.mobile.Bookmark
import com.ardia.mobile.BookmarkKind
import com.ardia.mobile.BookmarkRoot
import com.ardia.mobile.Bookmarks
import com.ardia.mobile.CoreException
import com.ardia.mobile.DeviceKind
import com.ardia.mobile.OpenRequest
import com.ardia.mobile.SyncView
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.TabSpaces
import com.ardia.mobile.UrlKind
import com.ardia.mobile.UrlSource
import com.ardia.mobile.ViewBookmark
import com.ardia.mobile.ViewPinnedSection
import com.ardia.mobile.ViewPinnedTile
import com.ardia.mobile.ViewProfile
import com.ardia.mobile.validateExternalUrl
import java.util.Calendar

val MOST_BOOKMARK_MATCHES = 200
const val COLLAPSED_DEVICE_TABS = 8
private const val MOST_SEARCH_CHARS = 256

private val whitespace = Regex("\\s+")
private val hostPattern = Regex("^[a-z]+://(?:www\\.)?([^/?#:]+)", RegexOption.IGNORE_CASE)

fun syncOf(context: Context): AndroidSync? = (context.applicationContext as? ArdiaRustApp)?.sync?.value

fun searchWords(query: String): List<String> = query.trim().lowercase().split(whitespace).filter { it.isNotEmpty() }

fun matchesWords(words: List<String>, vararg fields: String?): Boolean {
    if (words.isEmpty()) return true
    val haystack = fields.filterNotNull().joinToString(" ").lowercase()
    return words.all { haystack.contains(it) }
}

fun isWebUrl(url: String?): Boolean = url != null && (url.startsWith("https://", ignoreCase = true) || url.startsWith("http://", ignoreCase = true))

fun remoteTitle(title: String, url: String): String = title.trim().ifEmpty { hostPattern.find(url)?.groupValues?.get(1) ?: url }

fun syncedView(state: SyncState?): SyncView? = state?.takeIf { it.isEnabled }?.view

fun shownProfile(view: SyncView?, spaces: TabSpaces?): ViewProfile? {
    val profiles = view?.profiles.orEmpty()
    if (profiles.isEmpty()) return null
    return spaces?.current?.let { id -> profiles.firstOrNull { it.syncId == id } }
        ?: profiles.firstOrNull { it.isDefault }
        ?: profiles.first()
}

data class SyncedBookmarkGroup(val key: String, val title: String?, val items: List<ViewBookmark>)

fun syncedBookmarkGroups(roots: List<ViewBookmark>): List<SyncedBookmarkGroup> {
    val bar = roots.filter { it.root == BookmarkRoot.BAR }
    val other = roots.filter { it.root != BookmarkRoot.BAR }
    return buildList {
        if (bar.isNotEmpty()) add(SyncedBookmarkGroup("bar", "Bookmarks Bar", bar))
        if (other.isNotEmpty()) add(SyncedBookmarkGroup("other", "Other Bookmarks", other))
    }
}

fun findSyncedFolder(items: List<ViewBookmark>, key: String): ViewBookmark? {
    for (item in items) {
        if (item.key == key && item.url == null) return item
        val found = item.children?.let { findSyncedFolder(it, key) }
        if (found != null) return found
    }
    return null
}

fun syncedBookmarkMatches(roots: List<ViewBookmark>, query: String, limit: Int = MOST_BOOKMARK_MATCHES): List<ViewBookmark> {
    val words = searchWords(query)
    if (words.isEmpty()) return emptyList()
    val found = ArrayList<ViewBookmark>()
    fun visit(items: List<ViewBookmark>) {
        for (item in items) {
            if (found.size >= limit) return
            val url = item.url
            if (url != null && matchesWords(words, item.title, url)) found.add(item)
            item.children?.let(::visit)
        }
    }
    visit(roots)
    return found
}

fun syncedBookmarkUrls(roots: List<ViewBookmark>): Set<String> {
    val urls = HashSet<String>()
    fun visit(items: List<ViewBookmark>) {
        for (item in items) {
            item.url?.let(urls::add)
            item.children?.let(::visit)
        }
    }
    visit(roots)
    return urls
}

suspend fun localBookmarkMatches(bookmarks: Bookmarks, query: String): List<Bookmark> {
    val words = searchWords(query)
    if (words.isEmpty()) return emptyList()
    val probe = words.maxBy { it.length }.take(MOST_SEARCH_CHARS)
    return bookmarks.search(probe, MOST_BOOKMARK_MATCHES.toUInt(), null)
        .filter { it.kind == BookmarkKind.BOOKMARK && it.url != null && matchesWords(words, it.title, it.url) }
}

sealed interface BookmarkFolderRef {
    val title: String

    data class Synced(val key: String, override val title: String) : BookmarkFolderRef
    data class Local(val bookmark: Bookmark) : BookmarkFolderRef {
        override val title: String get() = bookmark.title
    }
}

data class SyncedHistoryEntry(val url: String, val title: String, val visitedMs: Long)

fun syncedHistory(profile: ViewProfile?, query: String): List<SyncedHistoryEntry> {
    val history = profile?.history ?: return emptyList()
    val words = searchWords(query)
    val newest = HashMap<String, SyncedHistoryEntry>()
    for (item in history) {
        if (!matchesWords(words, item.title, item.url)) continue
        val entry = SyncedHistoryEntry(item.url, item.title, item.lastVisit.toLong())
        val known = newest[item.url]
        if (known == null || entry.visitedMs > known.visitedMs) newest[item.url] = entry
    }
    return newest.values.sortedByDescending { it.visitedMs }
}

fun localDayStart(ms: Long): Long = Calendar.getInstance().apply {
    timeInMillis = ms
    set(Calendar.HOUR_OF_DAY, 0)
    set(Calendar.MINUTE, 0)
    set(Calendar.SECOND, 0)
    set(Calendar.MILLISECOND, 0)
}.timeInMillis

enum class SpaceHeaderIcon { Star, Laptop, Desktop, Phone }

sealed interface SpaceRow {
    val key: String

    data class Tiles(override val key: String, val tiles: List<ViewPinnedTile>) : SpaceRow
    data class Link(override val key: String, val title: String, val url: String, val depth: Int, val icon: String?, val pinnedKey: String?) : SpaceRow
    data class Group(override val key: String, val title: String, val depth: Int, val isOpen: Boolean, val icon: String?, val color: String?) : SpaceRow
    data class Folder(override val key: String, val title: String, val depth: Int, val isOpen: Boolean) : SpaceRow
    data class Header(override val key: String, val title: String, val icon: SpaceHeaderIcon) : SpaceRow
    data class ShowAll(override val key: String, val deviceId: String, val count: Int) : SpaceRow
    data class Empty(override val key: String, val name: String) : SpaceRow
}

data class SpaceOpen(val open: Set<String> = emptySet(), val expanded: Set<String> = emptySet())

private fun pinnedRows(sections: List<ViewPinnedSection>, depth: Int, open: Set<String>, rows: MutableList<SpaceRow>) {
    for (section in sections) {
        when (section) {
            is ViewPinnedSection.Tab -> {
                val tab = section.v1
                rows.add(SpaceRow.Link("pinned:${tab.key}:$depth", remoteTitle(tab.title, tab.url), tab.url, depth, tab.icon, tab.key))
            }
            is ViewPinnedSection.Group -> {
                val group = section.v1
                val key = "group:${group.key}"
                val isOpen = key in open
                rows.add(SpaceRow.Group(key, group.name, depth, isOpen, group.icon, group.color))
                if (isOpen) pinnedRows(group.items, depth + 1, open, rows)
            }
        }
    }
}

private fun bookmarkRows(items: List<ViewBookmark>, depth: Int, open: Set<String>, rows: MutableList<SpaceRow>) {
    for (item in items) {
        val url = item.url
        if (url != null) {
            rows.add(SpaceRow.Link("bookmark:${item.key}", remoteTitle(item.title, url), url, depth, null, null))
            continue
        }
        val key = "folder:${item.key}"
        val isOpen = key in open
        rows.add(SpaceRow.Folder(key, item.title.ifBlank { "Untitled Folder" }, depth, isOpen))
        if (isOpen) bookmarkRows(item.children.orEmpty(), depth + 1, open, rows)
    }
}

fun spaceRows(profile: ViewProfile, state: SpaceOpen): List<SpaceRow> {
    val rows = ArrayList<SpaceRow>()
    if (profile.pinned.tiles.isNotEmpty()) rows.add(SpaceRow.Tiles("tiles", profile.pinned.tiles))
    pinnedRows(profile.pinned.sections, 0, state.open, rows)
    if (profile.bookmarks.isNotEmpty()) {
        rows.add(SpaceRow.Header("bookmarks-header", "Bookmarks", SpaceHeaderIcon.Star))
        bookmarkRows(profile.bookmarks, 0, state.open, rows)
    }
    val devices = profile.deviceTabs.filter { it.tabs.isNotEmpty() }
    for (device in devices) {
        val expanded = device.deviceId in state.expanded || device.tabs.size <= COLLAPSED_DEVICE_TABS + 1
        val icon = when {
            device.kind == DeviceKind.PHONE -> SpaceHeaderIcon.Phone
            device.deviceName.lowercase().contains("macbook") -> SpaceHeaderIcon.Laptop
            else -> SpaceHeaderIcon.Desktop
        }
        rows.add(SpaceRow.Header("device:${device.deviceId}", device.deviceName, icon))
        val shown = if (expanded) device.tabs else device.tabs.take(COLLAPSED_DEVICE_TABS)
        shown.forEachIndexed { index, tab ->
            rows.add(SpaceRow.Link("remote:${device.deviceId}:$index", remoteTitle(tab.title, tab.url), tab.url, 0, null, null))
        }
        if (!expanded) rows.add(SpaceRow.ShowAll("more:${device.deviceId}", device.deviceId, device.tabs.size))
    }
    val pinnedEmpty = profile.pinned.tiles.isEmpty() && profile.pinned.sections.isEmpty()
    if (pinnedEmpty && devices.isEmpty() && profile.bookmarks.isEmpty()) rows.add(SpaceRow.Empty("empty", profile.name))
    return rows
}

private val spaceColors = mapOf(
    "red" to "#FF3B30",
    "orange" to "#FF9500",
    "yellow" to "#FFCC00",
    "green" to "#34C759",
    "mint" to "#00C7BE",
    "teal" to "#30B0C7",
    "cyan" to "#32ADE6",
    "blue" to "#007AFF",
    "indigo" to "#5856D6",
    "purple" to "#AF52DE",
    "violet" to "#AF52DE",
    "pink" to "#FF2D55",
    "brown" to "#A2845E",
    "gray" to "#8E8E93",
    "grey" to "#8E8E93",
)

private val hexColor = Regex("^#[0-9a-f]{6}$")

fun spaceGroupColor(name: String?): String? {
    val key = name?.trim()?.lowercase()
    if (key.isNullOrEmpty()) return null
    if (key.startsWith("#")) return if (hexColor.matches(key)) key.uppercase() else null
    return spaceColors[key]
}

fun openSynced(browser: Browser, url: String, title: String, spaceId: String?, pinnedKey: String? = null, select: Boolean = true): Boolean {
    if (!isWebUrl(url)) return false
    val validated = try {
        validateExternalUrl(url, UrlSource.SYNC)
    } catch (error: CoreException) {
        return false
    }
    if (validated.kind != UrlKind.Web) return false
    val open = browser.snapshot.value.open
    val existing = pinnedKey?.let { key -> open.firstOrNull { it.pinnedKey == key } }
        ?: open.firstOrNull { it.url == validated.url && it.spaceId == spaceId }
    if (existing != null) {
        if (select) browser.switchToTab(existing.id)
        return true
    }
    val request = OpenRequest(
        url = validated.url,
        title = title.trim().ifEmpty { null },
        origin = TabOrigin.SYNC,
        isPrivate = false,
        after = browser.snapshot.value.selectedId,
        selecting = select,
        spaceId = spaceId,
        received = null,
        pinnedKey = pinnedKey,
    )
    val opened = browser.store.apply(TabAction.Open(request))?.opened ?: return false
    if (select) browser.switchToTab(opened.id)
    return true
}
