package com.ardia.android.browse

import com.ardia.mobile.Tab
import com.ardia.mobile.TabGroup

data class GroupSlot(val tab: Tab, val group: TabGroup?) {
    val startsGroup: Boolean get() = group?.tabIds?.firstOrNull() == tab.id
}

class StackOrder {
    private var visit: Any? = null
    private var shown = emptyList<String>()

    fun arrange(visit: Any, tabs: List<Tab>, groups: List<TabGroup>): List<Tab> {
        if (visit != this.visit) shown = tabs.map { it.id }
        this.visit = visit
        val arranged = TabGroupLayout.stacked(SwipeLine.frozen(tabs, shown) { it.id }, groups).map { it.tab }
        shown = arranged.map { it.id }
        return arranged
    }
}

object TabGroupLayout {
    fun scoped(groups: List<TabGroup>, tabIds: List<String>): List<TabGroup> = groups.mapNotNull { group ->
        val members = group.tabIds.toSet()
        val shown = tabIds.filter { it in members }
        if (shown.isEmpty()) null else group.copy(tabIds = shown)
    }

    fun arranged(tabs: List<Tab>, groups: List<TabGroup>): List<GroupSlot> {
        val byId = tabs.associateBy { it.id }
        val scoped = scoped(groups, tabs.map { it.id })
        val groupOf = HashMap<String, TabGroup>()
        scoped.forEach { group -> group.tabIds.forEach { id -> groupOf.putIfAbsent(id, group) } }
        val placed = HashSet<String>()
        val slots = ArrayList<GroupSlot>(tabs.size)
        for (tab in tabs) {
            val group = groupOf[tab.id]
            if (group == null) {
                slots.add(GroupSlot(tab, null))
                continue
            }
            if (!placed.add(group.id)) continue
            group.tabIds.mapNotNullTo(slots) { id -> byId[id]?.let { GroupSlot(it, group) } }
        }
        return slots
    }

    fun stacked(tabs: List<Tab>, groups: List<TabGroup>): List<GroupSlot> =
        arranged(tabs.asReversed(), groups).asReversed()
            .map { it.copy(group = it.group?.let { group -> group.copy(tabIds = group.tabIds.reversed()) }) }

    fun deck(tabs: List<Tab>, groups: List<TabGroup>, query: String, atLastMember: Boolean = false): List<GroupSlot> {
        val slots = if (atLastMember) stacked(tabs, groups) else arranged(tabs, groups)
        val needle = query.trim().lowercase()
        return slots.filter { slot ->
            if (needle.isEmpty()) {
                slot.group?.collapsed != true
            } else {
                slot.tab.title.lowercase().contains(needle) || slot.tab.url.lowercase().contains(needle) ||
                    slot.group?.name?.lowercase()?.contains(needle) == true
            }
        }
    }

    fun newlyGrouped(before: List<TabGroup>, after: List<TabGroup>): Map<String, String> {
        val was = before.flatMapTo(HashSet()) { it.tabIds }
        val grouped = LinkedHashMap<String, String>()
        after.forEach { group -> group.tabIds.filter { it !in was }.forEach { grouped.putIfAbsent(it, group.id) } }
        return grouped
    }

    fun stillTidied(groups: List<TabGroup>, tidied: Map<String, String>): List<String> {
        val groupOf = HashMap<String, String>()
        groups.forEach { group -> group.tabIds.forEach { groupOf.putIfAbsent(it, group.id) } }
        return tidied.filter { (tabId, groupId) -> groupOf[tabId] == groupId }.keys.toList()
    }

    fun suggestedName(host: String): String {
        val parts = host.split('.').filter { it.isNotEmpty() }
        val label = when (parts.size) {
            0 -> ""
            1 -> parts[0]
            else -> {
                val second = parts[parts.size - 2]
                if (parts.size > 2 && second.length <= 3 && parts.last().length <= 2) parts[parts.size - 3] else second
            }
        }
        return if (label.isEmpty()) TabGroupWords.newGroup else label.replaceFirstChar { it.uppercase() }
    }
}

object TabGroupWords {
    const val tidyTabs = "Tidy Tabs"
    const val tabGroups = "Tab Groups"
    const val newGroup = "New Group"
    const val newGroupMenu = "New Group…"
    const val removeFromGroup = "Remove from Group"
    const val renameTitle = "Rename Group"
    const val rename = "Rename"
    const val ungroup = "Ungroup"
    const val collapse = "Collapse"
    const val expand = "Expand"
    const val name = "Name"
    const val create = "Create"
    const val save = "Save"
    const val cancel = "Cancel"
    const val nothingToTidy = "Nothing to tidy"
    const val tidyFailed = "Couldn’t tidy tabs"
    const val createFailed = "Couldn’t create the group"
    const val groupMenu = "Group"

    fun addTo(name: String): String = "Add to $name"

    fun grouped(count: Int): String = if (count == 1) "Grouped 1 tab" else "Grouped $count tabs"

    fun tabCount(count: Int): String = if (count == 1) "1 tab" else "$count tabs"
}

fun Browser.createTabGroup(name: String, tabIds: List<String>): Boolean =
    store.changeGroups { it.create(name, tabIds, System.currentTimeMillis()); true }

fun Browser.renameTabGroup(id: String, name: String): Boolean = store.changeGroups { it.rename(id, name) }

fun Browser.setTabGroupCollapsed(id: String, collapsed: Boolean): Boolean = store.changeGroups { it.setCollapsed(id, collapsed) }

fun Browser.addToTabGroup(id: String, tabIds: List<String>): Boolean = store.changeGroups { it.addTabs(id, tabIds) }

fun Browser.removeFromTabGroups(tabIds: List<String>): Boolean = store.changeGroups { it.removeTabs(tabIds) }

fun Browser.ungroupTabGroup(id: String): Boolean = store.changeGroups { it.ungroup(id) }

fun Browser.expandGroupOf(tabId: String?) {
    val id = tabId ?: return
    val group = store.groups.value.firstOrNull { it.collapsed && id in it.tabIds } ?: return
    setTabGroupCollapsed(group.id, false)
}

fun Browser.tidyTabs(tabIds: List<String>): Map<String, String>? {
    val before = TabGroupLayout.scoped(store.groups.value, tabIds)
    val outcome = store.attemptGroups { it.tidy(tabIds, System.currentTimeMillis()) } ?: return null
    if (outcome.groupIds.isEmpty()) return emptyMap()
    return TabGroupLayout.newlyGrouped(before, TabGroupLayout.scoped(store.groups.value, tabIds))
}

fun Browser.undoTidy(tidied: Map<String, String>) {
    val still = TabGroupLayout.stillTidied(store.groups.value, tidied)
    if (still.isNotEmpty()) removeFromTabGroups(still)
}
