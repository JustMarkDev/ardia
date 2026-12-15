package com.ardia.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import com.ardia.android.browse.Browser
import com.ardia.android.core.CoreStore
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.design.Spacing
import com.ardia.mobile.ReadingItem
import com.ardia.mobile.TabOrigin
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.launch

enum class ReadingFilter(val label: String) { Unread("Unread"), All("All") }

data class ReadingShelf(val items: List<ReadingItem>) {
    val unreadCount: Int get() = items.count { it.readMs == null }

    fun count(filter: ReadingFilter): Int = if (filter == ReadingFilter.Unread) unreadCount else items.size

    fun shown(filter: ReadingFilter, query: String): List<ReadingItem> {
        val words = query.trim().lowercase().split(Regex("\\s+")).filter { it.isNotEmpty() }
        return items
            .filter { filter == ReadingFilter.All || it.readMs == null }
            .filter { item -> words.all { word -> item.title.lowercase().contains(word) || item.url.lowercase().contains(word) } }
            .sortedWith(compareBy<ReadingItem> { it.readMs != null }.thenByDescending { it.addedMs })
    }

    fun marked(url: String, read: Boolean, now: Long): ReadingShelf =
        ReadingShelf(items.map { if (it.url == url) it.copy(readMs = if (read) it.readMs ?: now else null) else it })

    fun without(url: String): ReadingShelf = ReadingShelf(items.filterNot { it.url == url })

    companion object {
        const val MOST_LOADED = 5_000u
        val empty = ReadingShelf(emptyList())
    }
}

object ReadingListActions {
    suspend fun load(store: CoreStore, unreadOnly: Boolean = false, limit: UInt = ReadingShelf.MOST_LOADED): List<ReadingItem>? =
        runCatching { store.readingList.list(unreadOnly, limit) }.getOrNull()

    suspend fun setRead(store: CoreStore, url: String, read: Boolean): Boolean {
        val changed = runCatching { store.readingList.markRead(url, read) }.getOrDefault(false)
        store.noteReadingListChanged()
        return changed
    }

    suspend fun remove(store: CoreStore, url: String): Boolean {
        val removed = runCatching { store.readingList.remove(listOf(url)) }.getOrDefault(0uL) > 0uL
        store.noteReadingListChanged()
        return removed
    }

    fun open(browser: Browser, scope: CoroutineScope, item: ReadingItem, select: Boolean = true) {
        if (select) browser.closeLibrary()
        browser.openTab(item.url, TabOrigin.LINK, isPrivate = false, select = select)
        if (!select) browser.notice("Opened in a new tab")
        if (item.readMs == null) scope.launch { setRead(browser.store, item.url, true) }
    }
}

@Composable
fun ReadingListPane(browser: Browser, query: String) {
    val context = LocalContext.current
    val scope = rememberCoroutineScope()
    val revision by browser.store.readingRevision.collectAsState()
    var filter by rememberSaveable { mutableStateOf(ReadingFilter.Unread) }
    var shelf by remember { mutableStateOf<ReadingShelf?>(null) }
    var failed by remember { mutableStateOf(false) }
    var attempt by remember { mutableStateOf(0) }
    var menu by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(revision, attempt) {
        val loaded = ReadingListActions.load(browser.store)
        failed = loaded == null
        if (loaded != null) shelf = ReadingShelf(loaded)
    }
    val current = shelf ?: ReadingShelf.empty
    val shown = remember(current, filter, query) { current.shown(filter, query) }
    val setRead = { item: ReadingItem, read: Boolean ->
        shelf = current.marked(item.url, read, System.currentTimeMillis())
        scope.launch { ReadingListActions.setRead(browser.store, item.url, read) }
    }
    val remove = { item: ReadingItem ->
        shelf = current.without(item.url)
        scope.launch {
            if (ReadingListActions.remove(browser.store, item.url)) browser.notice("Removed from Reading List")
        }
    }
    Column(Modifier.fillMaxSize()) {
        ReadingFilters(filter, current) { filter = it }
        if (failed && shelf != null) ReadingReloadFailed { attempt++ }
        Box(Modifier.weight(1f)) {
            when {
                failed && shelf == null -> EmptyState(
                    ArdiaSymbols.exclamationmarkTriangleFill,
                    "Couldn’t Load Reading List",
                    action = { FilledTonalButton(onClick = { attempt++ }) { Text("Try Again") } },
                )
                shelf == null -> Unit
                shown.isEmpty() -> ReadingEmpty(filter, query, current)
                else -> LazyColumn(Modifier.fillMaxSize(), contentPadding = WindowInsets.navigationBars.asPaddingValues()) {
                    items(shown, key = { it.url }) { item ->
                        ReadingRow(
                            item = item,
                            menuOpen = menu == item.url,
                            onMenu = { menu = if (it) item.url else null },
                            onOpen = { ReadingListActions.open(browser, scope, item) },
                            onOpenBehind = { ReadingListActions.open(browser, scope, item, select = false) },
                            onToggleRead = { setRead(item, item.readMs == null) },
                            onCopy = { copyLink(context, item.url) },
                            onRemove = { remove(item) },
                        )
                    }
                }
            }
        }
    }
}

@Composable
private fun ReadingFilters(filter: ReadingFilter, shelf: ReadingShelf, onPick: (ReadingFilter) -> Unit) {
    Row(
        Modifier.fillMaxWidth().padding(horizontal = Spacing.page, vertical = Spacing.tight),
        horizontalArrangement = Arrangement.spacedBy(Spacing.tight),
    ) {
        ReadingFilter.entries.forEach { option ->
            FilterChip(
                selected = filter == option,
                onClick = { onPick(option) },
                label = { Text("${option.label} · ${shelf.count(option)}") },
                shape = Corners.pill,
                leadingIcon = if (filter == option) ({ Symbol(ArdiaSymbols.checkmark, size = Bar.pillIcon) }) else null,
            )
        }
    }
}

@Composable
private fun ReadingReloadFailed(onRetry: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().padding(horizontal = Spacing.page, vertical = Spacing.tight),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.small),
    ) {
        Symbol(ArdiaSymbols.exclamationmarkTriangleFill, size = Bar.pillIcon, tint = scheme.onSurfaceVariant)
        Text("Couldn’t refresh your Reading List.", modifier = Modifier.weight(1f), style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant)
        TextButton(onClick = onRetry) { Text("Try Again") }
    }
}

@Composable
private fun ReadingEmpty(filter: ReadingFilter, query: String, shelf: ReadingShelf) {
    when {
        query.isNotBlank() -> EmptyState(ArdiaSymbols.magnifyingglass, "No Results", "Nothing in your Reading List matches “${query.trim()}”.")
        filter == ReadingFilter.Unread && shelf.items.isNotEmpty() -> EmptyState(ArdiaSymbols.checkmarkCircleFill, "All Caught Up", "You’ve read everything you saved.")
        else -> EmptyState(ArdiaSymbols.eyeglasses, "Your Reading List Is Empty", "Save pages to read later from a page’s menu.")
    }
}

@Composable
private fun ReadingRow(
    item: ReadingItem,
    menuOpen: Boolean,
    onMenu: (Boolean) -> Unit,
    onOpen: () -> Unit,
    onOpenBehind: () -> Unit,
    onToggleRead: () -> Unit,
    onCopy: () -> Unit,
    onRemove: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val unread = item.readMs == null
    Box {
        ListItemRow(
            leading = { Favicon(null, item.url, Spacing.large) },
            headline = item.title.ifBlank { item.url },
            supporting = listOfNotNull(shownHost(item.url), if (unread) null else "Read").joinToString(" · "),
            trailing = dayTitle(item.addedMs),
            onClick = onOpen,
            onLongClick = { onMenu(true) },
            trailingContent = {
                BarIconButton(
                    if (unread) ArdiaSymbols.checkmarkCircleFill else ArdiaSymbols.arrowUturnBackward,
                    if (unread) "Mark as Read" else "Mark as Unread",
                    onToggleRead,
                    tint = if (unread) scheme.primary else scheme.onSurfaceVariant,
                )
            },
        )
        DropdownMenu(expanded = menuOpen, onDismissRequest = { onMenu(false) }, shape = Corners.field) {
            DropdownMenuItem(text = { Text("Open in New Tab") }, leadingIcon = { Symbol(ArdiaSymbols.plus) }, onClick = { onMenu(false); onOpenBehind() })
            DropdownMenuItem(
                text = { Text(if (unread) "Mark as Read" else "Mark as Unread") },
                leadingIcon = { Symbol(if (unread) ArdiaSymbols.checkmark else ArdiaSymbols.arrowUturnBackward) },
                onClick = { onMenu(false); onToggleRead() },
            )
            DropdownMenuItem(text = { Text("Copy Link") }, leadingIcon = { Symbol(ArdiaSymbols.docOnDoc) }, onClick = { onMenu(false); onCopy() })
            DropdownMenuItem(
                text = { Text("Remove", color = scheme.error) },
                leadingIcon = { Symbol(ArdiaSymbols.trash, tint = scheme.error) },
                onClick = { onMenu(false); onRemove() },
            )
        }
    }
}
