package com.ardia.android.browse

import com.ardia.mobile.Tab

private const val RECENTLY_CLOSED_SHOWN = 25u

fun Browser.recentlyClosedTabs(): List<Tab> =
    runCatching { store.tabs.recentlyClosed(RECENTLY_CLOSED_SHOWN) }.getOrDefault(emptyList()).filterNot { it.isPrivate }

fun Browser.reopenClosedTab(id: String) {
    val change = runCatching { store.tabs.reopenClosedTab(id, System.currentTimeMillis()) }.getOrNull() ?: return
    store.refreshTabs()
    showTab(change.reopenedIds.lastOrNull() ?: id)
}

fun Browser.duplicateTabIds(): List<String> = runCatching { store.tabs.duplicateTabIds() }.getOrDefault(emptyList())

fun Browser.closeDuplicateTabs(): List<String> {
    val ids = duplicateTabIds()
    if (ids.isEmpty()) return ids
    runCatching { store.tabs.closeDuplicateTabs(System.currentTimeMillis()) }.getOrNull() ?: return emptyList()
    store.refreshTabs()
    ids.forEach(::forgetPage)
    return ids
}

fun Browser.restoreClosedTabs(ids: List<String>) {
    val now = System.currentTimeMillis()
    ids.forEach { id -> runCatching { store.tabs.reopenClosedTab(id, now) } }
    store.refreshTabs()
}
