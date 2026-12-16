package com.ardia.android.ui

import android.content.Intent
import android.text.format.DateUtils
import androidx.activity.compose.BackHandler
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.widthIn
import androidx.compose.material3.NavigationRail
import androidx.compose.material3.NavigationRailItem
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyListScope
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.LibrarySection
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.mobile.ArchiveCursor
import com.ardia.mobile.Bookmark
import com.ardia.mobile.BookmarkKind
import com.ardia.mobile.DownloadRecord
import com.ardia.mobile.DownloadState
import com.ardia.mobile.HistoryScope
import com.ardia.mobile.Tab
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.Visit
import com.ardia.mobile.ViewBookmark
import com.ardia.mobile.ViewProfile
import com.ardia.mobile.VisitCursor
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import java.text.DateFormat
import java.util.Date
import java.util.TimeZone
import com.ardia.design.Corners
import com.ardia.design.Radius

private val sectionNames = mapOf(
    LibrarySection.History to "History",
    LibrarySection.Bookmarks to "Bookmarks",
    LibrarySection.ReadingList to "Reading List",
    LibrarySection.Downloads to "Downloads",
)

fun dayTitle(dayStartMs: Long, now: Long = System.currentTimeMillis()): String {
    val today = localDayStart(now)
    val day = localDayStart(dayStartMs)
    val daysAgo = Math.round((today - day) / DateUtils.DAY_IN_MILLIS.toDouble())
    return when {
        daysAgo <= 0L -> "Today"
        daysAgo == 1L -> "Yesterday"
        daysAgo < 7L -> java.text.SimpleDateFormat("EEEE", java.util.Locale.getDefault()).format(Date(day))
        else -> DateFormat.getDateInstance(DateFormat.LONG).format(Date(day))
    }
}

private fun clock(ms: Long): String = DateFormat.getTimeInstance(DateFormat.SHORT).format(Date(ms))

@Composable
fun LibraryScreen(browser: Browser, section: LibrarySection) {
    val scheme = MaterialTheme.colorScheme
    var searching by remember(section) { mutableStateOf(false) }
    var query by remember(section) { mutableStateOf("") }
    var folders by remember { mutableStateOf(listOf<BookmarkFolderRef>()) }
    var confirmDeleteAll by remember { mutableStateOf(false) }
    BackHandler {
        when {
            searching -> {
                searching = false
                query = ""
            }
            folders.isNotEmpty() && section == LibrarySection.Bookmarks -> folders = folders.dropLast(1)
            else -> browser.closeLibrary()
        }
    }
    val pick: (LibrarySection) -> Unit = { next ->
        searching = false
        query = ""
        folders = emptyList()
        confirmDeleteAll = false
        browser.openLibrary(next)
    }
    LibraryLayout(section, pick) { rail ->
        if (searching) {
            val focus = remember { FocusRequester() }
            LaunchedEffect(Unit) { focus.requestFocus() }
            Row(Modifier.fillMaxWidth().height(Bar.topAppBar).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                BarIconButton(ArdiaSymbols.arrowRight, "Close Search", { searching = false; query = "" }, flipped = true, tint = scheme.onSurface)
                Box(Modifier.weight(1f).padding(horizontal = 8.dp), contentAlignment = Alignment.CenterStart) {
                    if (query.isEmpty()) Text("Search ${sectionNames.getValue(section)}", style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
                    BasicTextField(query, { query = it }, singleLine = true, textStyle = MaterialType.bodyLarge.copy(color = scheme.onSurface), cursorBrush = SolidColor(scheme.primary), modifier = Modifier.fillMaxWidth().focusRequester(focus))
                }
                if (query.isNotEmpty()) BarIconButton(ArdiaSymbols.xmark, "Clear Text", { query = "" })
            }
        } else {
            val title = if (section == LibrarySection.Bookmarks && folders.isNotEmpty()) folders.last().title.ifBlank { "Untitled Folder" } else sectionNames.getValue(section)
            Row(Modifier.fillMaxWidth().height(Bar.topAppBar).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                BarIconButton(ArdiaSymbols.arrowRight, if (folders.isNotEmpty()) "Back" else "Close Library", {
                    if (section == LibrarySection.Bookmarks && folders.isNotEmpty()) folders = folders.dropLast(1) else browser.closeLibrary()
                }, flipped = true, tint = scheme.onSurface)
                Text(title, modifier = Modifier.weight(1f).padding(horizontal = 8.dp), style = MaterialType.titleLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (section != LibrarySection.Downloads) BarIconButton(ArdiaSymbols.magnifyingglass, "Search", { searching = true })
                if (section == LibrarySection.Downloads) {
                    Box {
                        var menu by remember { mutableStateOf(false) }
                        BarIconButton(ArdiaSymbols.ellipsis, "More", { menu = true })
                        ExpressiveMenu(expanded = menu, onDismissRequest = { menu = false }) {
                            menuItem(text = { Text("Delete All", color = scheme.error) }, leadingIcon = { Symbol(ArdiaSymbols.trash, tint = scheme.error) }, onClick = { menu = false; confirmDeleteAll = true })
                        }
                    }
                }
            }
        }
        if (!rail) LibraryTabs(section, pick)
        Box(Modifier.weight(1f)) {
            when (section) {
                LibrarySection.History -> HistoryList(browser, query)
                LibrarySection.Bookmarks -> BookmarkList(browser, query, folders.lastOrNull()) { folders = folders + it }
                LibrarySection.ReadingList -> ReadingListPane(browser, query)
                LibrarySection.Downloads -> DownloadList(browser, confirmDeleteAll) { confirmDeleteAll = false }
            }
        }
    }
}

@Composable
private fun LibraryLayout(
    section: LibrarySection,
    pick: (LibrarySection) -> Unit,
    content: @Composable ColumnScope.(Boolean) -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    BoxWithConstraints(Modifier.fillMaxSize().background(scheme.surface).windowInsetsPadding(WindowInsets.statusBars)) {
        val rail = useLibraryRail(maxWidth, maxHeight)
        Row(Modifier.fillMaxSize()) {
            if (rail) LibraryRail(section, pick)
            Box(Modifier.weight(1f), contentAlignment = Alignment.TopCenter) {
                Column(Modifier.widthIn(max = 840.dp).fillMaxSize()) { content(rail) }
            }
        }
    }
}

internal fun useLibraryRail(width: Dp, height: Dp) =
    width >= 840.dp && height >= 480.dp

@Composable
private fun LibraryRail(section: LibrarySection, pick: (LibrarySection) -> Unit) {
    NavigationRail {
        LibrarySection.entries.forEach { item ->
            val icon = when (item) {
                LibrarySection.History -> ArdiaSymbols.clockArrowCirclepath
                LibrarySection.Bookmarks -> ArdiaSymbols.star
                LibrarySection.ReadingList -> ArdiaSymbols.eyeglasses
                LibrarySection.Downloads -> ArdiaSymbols.arrowDownCircleFill
            }
            NavigationRailItem(
                selected = section == item,
                onClick = { pick(item) },
                icon = { Symbol(icon) },
                label = { Text(sectionNames.getValue(item)) },
            )
        }
    }
}

@Composable
private fun LibraryTabs(section: LibrarySection, onPick: (LibrarySection) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Column {
        Row(Modifier.fillMaxWidth().height(48.dp)) {
            LibrarySection.entries.forEach { item ->
                val active = item == section
                Box(
                    Modifier.weight(1f).fillMaxSize().combinedClickableCompat(onClick = { onPick(item) }),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(sectionNames.getValue(item), style = MaterialType.titleSmall, color = if (active) scheme.primary else scheme.onSurfaceVariant)
                    if (active) Box(Modifier.align(Alignment.BottomCenter).width(48.dp).height(3.dp).clip(Corners.top(Radius.control)).background(scheme.primary))
                }
            }
        }
        HorizontalDivider(color = scheme.outlineVariant)
    }
}

@Composable
fun SectionHeader(title: String) {
    Text(
        title,
        modifier = Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 20.dp, bottom = 8.dp),
        style = MaterialType.titleSmall,
        color = MaterialTheme.colorScheme.primary,
    )
}

@Composable
fun EmptyState(vector: ImageVector, title: String, message: String? = null, action: (@Composable () -> Unit)? = null) {
    val scheme = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically)) {
        Symbol(vector, size = 40.dp, tint = scheme.onSurfaceVariant)
        Text(title, style = MaterialType.titleMedium, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
        if (message != null) Text(message, style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
        action?.invoke()
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun ListItemRow(
    leading: @Composable () -> Unit,
    headline: String,
    supporting: String? = null,
    trailing: String? = null,
    onClick: () -> Unit,
    onLongClick: (() -> Unit)? = null,
    trailingContent: (@Composable () -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier
            .fillMaxWidth()
            .combinedClickable(onClick = onClick, onLongClick = onLongClick)
            .heightIn(min = if (supporting != null) 72.dp else 56.dp)
            .padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Box(Modifier.size(40.dp), contentAlignment = Alignment.Center) { leading() }
        Column(Modifier.weight(1f)) {
            Text(headline, style = MaterialType.bodyLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
            if (supporting != null) Text(supporting, style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (trailing != null) Text(trailing, style = MaterialType.labelSmall, color = scheme.onSurfaceVariant)
        trailingContent?.invoke()
    }
}

sealed interface HistoryEntry {
    val key: String
    val url: String
    val title: String
    val atMs: Long

    data class Local(val visit: Visit) : HistoryEntry {
        override val key: String get() = "visit-${visit.id}"
        override val url: String get() = visit.url
        override val title: String get() = visit.title
        override val atMs: Long get() = visit.visitedMs
    }

    data class Synced(val entry: SyncedHistoryEntry) : HistoryEntry {
        override val key: String get() = "synced-${entry.url}"
        override val url: String get() = entry.url
        override val title: String get() = entry.title
        override val atMs: Long get() = entry.visitedMs
    }
}

data class MergedHistoryDay(val dayStartMs: Long, val entries: List<HistoryEntry>)

fun mergeHistoryDays(local: List<Visit>, synced: List<SyncedHistoryEntry>, complete: Boolean): List<MergedHistoryDay> {
    val floor = when {
        complete -> Long.MIN_VALUE
        else -> local.minOfOrNull { it.visitedMs } ?: Long.MAX_VALUE
    }
    val byDay = LinkedHashMap<Long, MutableList<HistoryEntry>>()
    val localUrls = HashMap<Long, MutableSet<String>>()
    for (visit in local) {
        val day = localDayStart(visit.visitedMs)
        byDay.getOrPut(day) { ArrayList() }.add(HistoryEntry.Local(visit))
        localUrls.getOrPut(day) { HashSet() }.add(visit.url)
    }
    for (entry in synced) {
        if (entry.visitedMs < floor) continue
        val day = localDayStart(entry.visitedMs)
        if (localUrls[day]?.contains(entry.url) == true) continue
        byDay.getOrPut(day) { ArrayList() }.add(HistoryEntry.Synced(entry))
    }
    return byDay.entries
        .sortedByDescending { it.key }
        .map { (day, entries) -> MergedHistoryDay(day, entries.sortedByDescending { it.atMs }) }
}

@Composable
private fun rememberLibraryProfile(browser: Browser): ViewProfile? {
    val state = syncStateOf(rememberAndroidSync())
    val snapshot by browser.snapshot.collectAsState()
    return shownProfile(syncedView(state), snapshot.spaces)
}

private fun openSyncedLink(browser: Browser, profile: ViewProfile?, url: String, title: String, select: Boolean = true) {
    val opened = openSynced(browser, url, title, profile?.syncId, select = select)
    when {
        !opened -> browser.notice("This link can’t open here")
        select -> browser.closeLibrary()
        else -> browser.notice("Opened in a new tab")
    }
}

@Composable
private fun LoadFailedRow(message: String, onRetry: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Symbol(ArdiaSymbols.exclamationmarkTriangleFill, size = 18.dp, tint = scheme.onSurfaceVariant)
        Text(message, modifier = Modifier.weight(1f), style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant)
        TextButton(onClick = onRetry) { Text("Try Again") }
    }
}

@Composable
private fun HistoryList(browser: Browser, query: String) {
    val context = LocalContext.current
    val scheme = MaterialTheme.colorScheme
    val revision by browser.store.historyRevision.collectAsState()
    val profile = rememberLibraryProfile(browser)
    var visits by remember(query, revision) { mutableStateOf(listOf<Visit>()) }
    var next by remember(query, revision) { mutableStateOf<VisitCursor?>(null) }
    var done by remember(query, revision) { mutableStateOf(false) }
    var loading by remember(query, revision) { mutableStateOf(false) }
    var failed by remember(query, revision) { mutableStateOf(false) }
    var menu by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    val offset = TimeZone.getDefault().getOffset(System.currentTimeMillis()) / 1000
    suspend fun more() {
        if (loading || done || failed) return
        loading = true
        val page = runCatching { browser.store.history.days(next, query.trim(), 200u, offset) }
        loading = false
        page.onSuccess { result ->
            visits = visits + result.days.flatMap { it.visits }
            next = result.next
            done = result.next == null
        }.onFailure { failed = true }
    }
    val retry: () -> Unit = {
        failed = false
        scope.launch { more() }
    }
    val synced = remember(profile, query) { syncedHistory(profile, query) }
    val days = remember(visits, synced, done) { mergeHistoryDays(visits, synced, done) }
    val list = rememberLazyListState()
    LaunchedEffect(query, revision) {
        if (query.isNotEmpty()) delay(150)
        more()
    }
    LaunchedEffect(query) {
        if (list.firstVisibleItemIndex > 0) list.scrollToItem(0)
    }
    LaunchedEffect(list, query, revision) {
        snapshotFlow { list.layoutInfo.visibleItemsInfo.lastOrNull()?.index to list.layoutInfo.totalItemsCount }
            .collect { (last, total) -> if (last != null && last >= total - 10) more() }
    }
    if (days.isEmpty()) {
        when {
            failed -> EmptyState(ArdiaSymbols.exclamationmarkTriangleFill, "Couldn’t Load History", action = { FilledTonalButton(onClick = retry) { Text("Try Again") } })
            done -> EmptyState(ArdiaSymbols.clockArrowCirclepath, if (query.isBlank()) "No History" else "No Results", if (query.isBlank()) "Pages you visit show up here." else "Nothing matches “${query.trim()}”.")
        }
        return
    }
    LazyColumn(state = list, modifier = Modifier.fillMaxSize(), contentPadding = WindowInsets.navigationBars.asPaddingValues()) {
        days.forEach { day ->
            item(key = "day-${day.dayStartMs}") { SectionHeader(dayTitle(day.dayStartMs)) }
            items(day.entries, key = { it.key }) { entry ->
                val isSynced = entry is HistoryEntry.Synced
                Box {
                    ListItemRow(
                        leading = { Favicon(null, entry.url, 24.dp) },
                        headline = entry.title.ifBlank { entry.url },
                        supporting = if (isSynced) listOfNotNull(shownHost(entry.url), profile?.name).joinToString(" · ") else shownHost(entry.url),
                        trailing = clock(entry.atMs),
                        onClick = {
                            if (isSynced) openSyncedLink(browser, profile, entry.url, entry.title) else {
                                browser.closeLibrary()
                                browser.openTab(entry.url, TabOrigin.TYPED, isPrivate = false)
                            }
                        },
                        onLongClick = { menu = entry.key },
                    )
                    ExpressiveMenu(expanded = menu == entry.key, onDismissRequest = { menu = null }) {
                        menuItem(text = { Text("Open in New Tab") }, leadingIcon = { Symbol(ArdiaSymbols.plus) }, onClick = {
                            menu = null
                            if (isSynced) openSyncedLink(browser, profile, entry.url, entry.title, select = false) else {
                                browser.openTab(entry.url, TabOrigin.TYPED, isPrivate = false, select = false)
                                browser.notice("Opened in a new tab")
                            }
                        })
                        menuItem(text = { Text("Copy Link") }, leadingIcon = { Symbol(ArdiaSymbols.docOnDoc) }, onClick = {
                            menu = null
                            copyLink(context, entry.url)
                        })
                        if (entry is HistoryEntry.Local) {
                            menuItem(text = { Text("Delete", color = scheme.error) }, leadingIcon = { Symbol(ArdiaSymbols.trash, tint = scheme.error) }, onClick = {
                                menu = null
                                scope.launch { runCatching { browser.store.history.deleteVisits(listOf(entry.visit.id)) } }
                            })
                            menuItem(text = { Text("Delete All Visits to This Site", color = scheme.error) }, leadingIcon = { Symbol(ArdiaSymbols.trash, tint = scheme.error) }, onClick = {
                                menu = null
                                scope.launch { runCatching { browser.store.history.deleteUrls(listOf(entry.url), HistoryScope.Everywhere) } }
                            })
                        }
                    }
                }
            }
        }
        if (failed) item(key = "history-failed") { LoadFailedRow("Couldn’t load more history.", retry) }
    }
}

private sealed interface BookmarkRow {
    val key: String

    data class Header(override val key: String, val title: String) : BookmarkRow
    data class SyncedItem(val item: ViewBookmark) : BookmarkRow {
        override val key: String get() = "synced-${item.key}"
    }
    data class LocalItem(val item: Bookmark) : BookmarkRow {
        override val key: String get() = "local-${item.id}"
    }
}

private fun localOrder(items: List<Bookmark>): List<Bookmark> = items.sortedWith(compareBy({ it.kind != BookmarkKind.FOLDER }, { it.position }))

@Composable
private fun BookmarkList(browser: Browser, query: String, folder: BookmarkFolderRef?, onFolder: (BookmarkFolderRef) -> Unit) {
    val context = LocalContext.current
    val revision by browser.store.bookmarkRevision.collectAsState()
    val profile = rememberLibraryProfile(browser)
    val syncedRoots = profile?.bookmarks.orEmpty()
    val localFolder = (folder as? BookmarkFolderRef.Local)?.bookmark
    val needsLocal = folder !is BookmarkFolderRef.Synced
    var attempt by remember { mutableStateOf(0) }
    var local by remember(query, localFolder?.id, revision) { mutableStateOf<List<Bookmark>?>(null) }
    var failed by remember(query, localFolder?.id, revision) { mutableStateOf(false) }
    LaunchedEffect(query, localFolder?.id, revision, attempt, needsLocal) {
        if (!needsLocal) return@LaunchedEffect
        if (query.isNotBlank()) delay(150)
        runCatching {
            if (query.isBlank()) browser.store.bookmarks.children(localFolder?.spaceId, localFolder?.id) else localBookmarkMatches(browser.store.bookmarks, query)
        }.onSuccess {
            local = it
            failed = false
        }.onFailure { failed = true }
    }
    val retry: () -> Unit = { failed = false; attempt++ }
    val rows = remember(query, folder, syncedRoots, local) {
        val syncedUrls = syncedBookmarkUrls(syncedRoots)
        fun withoutSynced(items: List<Bookmark>) = items.filter { it.kind == BookmarkKind.FOLDER || it.url?.let(syncedUrls::contains) != true }
        buildList<BookmarkRow> {
            when {
                query.isNotBlank() -> {
                    syncedBookmarkMatches(syncedRoots, query).forEach { add(BookmarkRow.SyncedItem(it)) }
                    withoutSynced(local.orEmpty()).forEach { add(BookmarkRow.LocalItem(it)) }
                }
                folder is BookmarkFolderRef.Synced -> findSyncedFolder(syncedRoots, folder.key)?.children.orEmpty().forEach { add(BookmarkRow.SyncedItem(it)) }
                folder is BookmarkFolderRef.Local -> localOrder(local.orEmpty()).forEach { add(BookmarkRow.LocalItem(it)) }
                else -> {
                    val groups = syncedBookmarkGroups(syncedRoots)
                    groups.forEach { group ->
                        group.title?.let { add(BookmarkRow.Header("header-${group.key}", it)) }
                        group.items.forEach { add(BookmarkRow.SyncedItem(it)) }
                    }
                    val phone = localOrder(withoutSynced(local.orEmpty()))
                    if (groups.isNotEmpty() && phone.isNotEmpty()) add(BookmarkRow.Header("header-local", "On This Phone"))
                    phone.forEach { add(BookmarkRow.LocalItem(it)) }
                }
            }
        }
    }
    val loadFailed = failed && needsLocal
    val waiting = needsLocal && local == null && !failed
    if (rows.isEmpty()) {
        when {
            waiting -> Unit
            loadFailed -> EmptyState(ArdiaSymbols.exclamationmarkTriangleFill, "Couldn’t Load Bookmarks", action = { FilledTonalButton(onClick = retry) { Text("Try Again") } })
            else -> EmptyState(ArdiaSymbols.star, if (query.isNotBlank()) "No Results" else if (folder != null) "Empty Folder" else "No Bookmarks", if (query.isBlank() && folder == null) "Pages you bookmark show up here." else null)
        }
        return
    }
    LazyColumn(Modifier.fillMaxSize(), contentPadding = WindowInsets.navigationBars.asPaddingValues()) {
        items(rows, key = { it.key }) { row ->
            when (row) {
                is BookmarkRow.Header -> SectionHeader(row.title)
                is BookmarkRow.SyncedItem -> {
                    val item = row.item
                    val url = item.url
                    if (url == null) {
                        val title = item.title.ifBlank { "Untitled Folder" }
                        ListItemRow(
                            leading = { Symbol(ArdiaSymbols.folderFill, tint = MaterialTheme.colorScheme.onSurfaceVariant) },
                            headline = title,
                            onClick = { onFolder(BookmarkFolderRef.Synced(item.key, title)) },
                        )
                    } else {
                        ListItemRow(
                            leading = { Favicon(null, url, 24.dp) },
                            headline = remoteTitle(item.title, url),
                            supporting = shownHost(url),
                            onClick = { openSyncedLink(browser, profile, url, item.title) },
                            onLongClick = {
                                copyLink(context, url)
                                browser.notice("Link Copied")
                            },
                        )
                    }
                }
                is BookmarkRow.LocalItem -> {
                    val item = row.item
                    val url = item.url
                    if (item.kind == BookmarkKind.FOLDER) {
                        ListItemRow(
                            leading = { Symbol(ArdiaSymbols.folderFill, tint = MaterialTheme.colorScheme.onSurfaceVariant) },
                            headline = item.title.ifBlank { "Untitled Folder" },
                            onClick = { onFolder(BookmarkFolderRef.Local(item)) },
                        )
                    } else if (url != null) {
                        ListItemRow(
                            leading = { Favicon(null, url, 24.dp) },
                            headline = item.title.ifBlank { url },
                            supporting = shownHost(url),
                            onClick = {
                                browser.closeLibrary()
                                browser.openTab(url, TabOrigin.TYPED, isPrivate = false)
                            },
                            onLongClick = {
                                copyLink(context, url)
                                browser.notice("Link Copied")
                            },
                        )
                    }
                }
            }
        }
        if (loadFailed) item(key = "bookmarks-failed") { LoadFailedRow("Couldn’t load bookmarks on this phone.", retry) }
    }
}

@Composable
private fun DownloadList(browser: Browser, confirmDeleteAll: Boolean, onConfirmed: () -> Unit) {
    val context = LocalContext.current
    val scheme = MaterialTheme.colorScheme
    val revision by browser.store.downloadRevision.collectAsState()
    val running by browser.downloads.active.collectAsState()
    var records by remember(revision) { mutableStateOf<List<DownloadRecord>?>(null) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(revision) {
        records = runCatching { browser.store.downloads.list(500u) }.getOrDefault(emptyList())
    }
    if (confirmDeleteAll) {
        AlertDialog(
            onDismissRequest = onConfirmed,
            title = { Text("Delete All Downloads?") },
            text = { Text("They’re removed from this list. Files stay in your Downloads folder.") },
            confirmButton = {
                TextButton(onClick = {
                    onConfirmed()
                    val ids = records.orEmpty().map { it.id }
                    scope.launch { runCatching { browser.store.downloads.remove(ids) } }
                }) { Text("Delete All", color = scheme.error) }
            },
            dismissButton = { TextButton(onClick = onConfirmed) { Text("Cancel") } },
        )
    }
    val finished = records.orEmpty().filter { it.state != DownloadState.RUNNING }
    if (records != null && finished.isEmpty() && running.isEmpty()) {
        EmptyState(ArdiaSymbols.arrowDownCircleFill, "No Downloads", "Files you download show up here.")
        return
    }
    LazyColumn(Modifier.fillMaxSize()) {
        if (running.isNotEmpty()) {
            item(key = "running") { SectionHeader("In Progress") }
            items(running, key = { "running-${it.id}" }) { progress ->
                Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 8.dp)) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text(progress.fileName, modifier = Modifier.weight(1f), style = MaterialType.bodyLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        BarIconButton(ArdiaSymbols.xmark, "Cancel Download", { browser.downloads.cancel(progress.id) })
                    }
                    val fraction = progress.fraction
                    if (fraction != null) LinearProgressIndicator(progress = { fraction }, modifier = Modifier.fillMaxWidth()) else LinearProgressIndicator(modifier = Modifier.fillMaxWidth())
                }
            }
        }
        val failed = finished.filter { it.state == DownloadState.FAILED || it.state == DownloadState.CANCELLED }
        val done = finished.filter { it.state == DownloadState.FINISHED }
        if (failed.isNotEmpty()) {
            item(key = "failed") { SectionHeader("Failed Downloads") }
            items(failed, key = { it.id }) { record ->
                ListItemRow(
                    leading = { Symbol(ArdiaSymbols.exclamationmarkTriangleFill, tint = scheme.error) },
                    headline = record.fileName,
                    supporting = shownHost(record.sourceUrl),
                    onClick = { },
                    onLongClick = { scope.launch { runCatching { browser.store.downloads.remove(listOf(record.id)) } } },
                    trailingContent = {
                        FilledTonalButton(onClick = {
                            browser.openTab(record.sourceUrl, TabOrigin.TYPED, isPrivate = false, select = false)
                            scope.launch { runCatching { browser.store.downloads.remove(listOf(record.id)) } }
                        }) { Text("Retry") }
                    },
                )
            }
        }
        if (done.isNotEmpty()) {
            item(key = "done") { SectionHeader("Downloaded Files") }
            items(done, key = { it.id }) { record ->
                ListItemRow(
                    leading = { Symbol(ArdiaSymbols.docText, tint = scheme.onSurfaceVariant) },
                    headline = record.fileName,
                    supporting = listOfNotNull(shownHost(record.sourceUrl), record.receivedBytes.takeIf { it > 0 }?.let { android.text.format.Formatter.formatShortFileSize(context, it) }).joinToString(" · "),
                    trailing = record.finishedMs?.let { DateUtils.getRelativeTimeSpanString(it).toString() },
                    onClick = {
                        val uri = browser.downloads.locate(record.fileName)
                        if (uri == null) browser.notice("This file isn’t in Downloads anymore") else {
                            val open = Intent(Intent.ACTION_VIEW).setDataAndType(uri, record.mimeType ?: context.contentResolver.getType(uri)).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
                            runCatching { context.startActivity(open) }.onFailure { browser.notice("No app can open this file") }
                        }
                    },
                    onLongClick = { scope.launch { runCatching { browser.store.downloads.remove(listOf(record.id)) } } },
                )
            }
        }
    }
}

@Composable
fun ArchiveScreen(browser: Browser) {
    val scheme = MaterialTheme.colorScheme
    val snapshot by browser.snapshot.collectAsState()
    var query by remember { mutableStateOf("") }
    var searching by remember { mutableStateOf(false) }
    var confirmClear by remember { mutableStateOf(false) }
    val tabs = remember(snapshot.revision, query) { mutableStateListOf<Tab>() }
    var cursor by remember(snapshot.revision, query) { mutableStateOf<ArchiveCursor?>(null) }
    var done by remember(snapshot.revision, query) { mutableStateOf(false) }
    var loading by remember(snapshot.revision, query) { mutableStateOf(false) }
    suspend fun more() {
        if (done || loading) return
        loading = true
        val page = runCatching { browser.store.tabs.archivePage(cursor, query.trim(), null, 100u) }.getOrDefault(emptyList())
        loading = false
        tabs.addAll(page)
        cursor = page.lastOrNull()?.let { ArchiveCursor(it.archivedAtMs ?: 0L, it.id) }
        done = page.size < 100
    }
    LaunchedEffect(snapshot.revision, query) {
        if (query.isNotEmpty()) delay(150)
        more()
    }
    BackHandler { if (searching) { searching = false; query = "" } else browser.closeArchive() }
    Column(Modifier.fillMaxSize().background(scheme.surface).windowInsetsPadding(WindowInsets.statusBars)) {
        Row(Modifier.fillMaxWidth().height(Bar.topAppBar).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            BarIconButton(ArdiaSymbols.arrowRight, "Close Archive", { if (searching) { searching = false; query = "" } else browser.closeArchive() }, flipped = true, tint = scheme.onSurface)
            if (searching) {
                Box(Modifier.weight(1f).padding(horizontal = 8.dp), contentAlignment = Alignment.CenterStart) {
                    if (query.isEmpty()) Text("Search Archive", style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
                    BasicTextField(query, { query = it }, singleLine = true, textStyle = MaterialType.bodyLarge.copy(color = scheme.onSurface), cursorBrush = SolidColor(scheme.primary), modifier = Modifier.fillMaxWidth())
                }
            } else {
                Text("Archive", modifier = Modifier.weight(1f).padding(horizontal = 8.dp), style = MaterialType.titleLarge, color = scheme.onSurface)
                BarIconButton(ArdiaSymbols.magnifyingglass, "Search", { searching = true })
                Box {
                    var menu by remember { mutableStateOf(false) }
                    BarIconButton(ArdiaSymbols.ellipsis, "More", { menu = true })
                    ExpressiveMenu(expanded = menu, onDismissRequest = { menu = false }) {
                        menuItem(text = { Text("Clear Archive", color = scheme.error) }, leadingIcon = { Symbol(ArdiaSymbols.trash, tint = scheme.error) }, onClick = { menu = false; confirmClear = true })
                    }
                }
            }
        }
        if (confirmClear) {
            AlertDialog(
                onDismissRequest = { confirmClear = false },
                title = { Text("Clear Archive?") },
                text = { Text("Every archived tab is deleted.") },
                confirmButton = { TextButton(onClick = { confirmClear = false; browser.clearArchive() }) { Text("Clear", color = scheme.error) } },
                dismissButton = { TextButton(onClick = { confirmClear = false }) { Text("Cancel") } },
            )
        }
        if (tabs.isEmpty() && !loading) {
            EmptyState(ArdiaSymbols.archivebox, if (query.isBlank()) "Archive Is Empty" else "No Results", if (query.isBlank()) "Tabs you haven’t used for a while move here." else null)
            return@Column
        }
        val list = rememberLazyListState()
        LaunchedEffect(list) {
            snapshotFlow { list.layoutInfo.visibleItemsInfo.lastOrNull()?.index to list.layoutInfo.totalItemsCount }
                .collect { (last, total) -> if (last != null && last >= total - 10) more() }
        }
        LazyColumn(state = list, modifier = Modifier.fillMaxSize()) {
            archiveRows(tabs, browser)
        }
    }
}

private fun LazyListScope.archiveRows(tabs: List<Tab>, browser: Browser) {
    var lastDay: Long? = null
    tabs.forEach { tab ->
        val at = tab.archivedAtMs ?: tab.lastActiveMs
        val day = localDayStart(at)
        if (day != lastDay) {
            lastDay = day
            item(key = "archive-day-$day") { SectionHeader(dayTitle(day)) }
        }
        item(key = "archive-${tab.id}") {
            ListItemRow(
                leading = { Favicon(tab.faviconUrl, tab.url, 24.dp) },
                headline = tab.title.ifBlank { tab.url },
                supporting = shownHost(tab.url),
                onClick = { browser.restoreArchived(tab.id) },
                onLongClick = { browser.deleteArchived(listOf(tab.id)) },
            )
        }
    }
}
