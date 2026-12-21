package com.ardia.android.core

import com.ardia.mobile.Tab
import com.ardia.mobile.TabAction
import com.ardia.mobile.Tabs
import com.ardia.mobile.TabsChange
import com.ardia.mobile.TabsSnapshot

internal class TabsSnapshotCache internal constructor(
    private val readRevision: () -> ULong,
    private val readSnapshot: () -> TabsSnapshot,
    private val applyAction: (TabAction, Long) -> TabsChange,
) {
    constructor(tabs: Tabs) : this(
        readRevision = { tabs.revision() },
        readSnapshot = { tabs.snapshot() },
        applyAction = { action, nowMs -> tabs.apply(action, nowMs) },
    )

    private val lock = Any()
    private var cachedTabs: TabsSnapshot? = null
    private var cacheGeneration: Long = 0L

    internal val cached: TabsSnapshot?
        get() = synchronized(lock) { cachedTabs }

    fun current(): TabsSnapshot {
        val (snapshot, generation) = synchronized(lock) { cachedTabs to cacheGeneration }
        if (snapshot != null && snapshot.privates.isEmpty() && snapshot.revision == readRevision()) return snapshot
        val fresh = readSnapshot()
        synchronized(lock) {
            if (cacheGeneration == generation) cachedTabs = fresh
        }
        return fresh
    }

    fun apply(action: TabAction, nowMs: Long = System.currentTimeMillis()): Pair<TabsChange, TabsSnapshot> {
        val change = applyAction(action, nowMs)
        val patched = synchronized(lock) {
            cacheGeneration += 1L
            val existing = cachedTabs
            val next = if (existing != null) applyDelta(change, action, existing) else null
            cachedTabs = next
            next
        }
        return change to (patched ?: current())
    }

    fun patch(change: TabsChange): TabsSnapshot? = synchronized(lock) {
        val existing = cachedTabs ?: return null
        if (existing.revision >= change.revision) return null
        cacheGeneration += 1L
        val next = applyDelta(change, existing)
        cachedTabs = next
        next
    }

    fun invalidate() {
        synchronized(lock) {
            cacheGeneration += 1L
            cachedTabs = null
        }
    }

    companion object {
        internal fun applyDelta(change: TabsChange, action: TabAction, cached: TabsSnapshot): TabsSnapshot? =
            if (deltaCoversAction(action, change, cached)) applyDelta(change, cached) else null

        internal fun applyDelta(change: TabsChange, cached: TabsSnapshot): TabsSnapshot? {
            val mutated = change.upserted.isNotEmpty() || change.removedIds.isNotEmpty() ||
                change.endedPageIds.isNotEmpty() || change.clearArchived || change.opened != null ||
                change.spaces != null
            val expectedRevision = if (!mutated) cached.revision else if (cached.revision == ULong.MAX_VALUE) ULong.MAX_VALUE else cached.revision + 1uL
            if (change.revision != expectedRevision) return null
            val open = cached.open.toMutableList()
            val privates = cached.privates.toMutableList()
            if (change.removedIds.isNotEmpty() || change.endedPageIds.isNotEmpty()) {
                val removed = HashSet<String>(change.removedIds.size + change.endedPageIds.size)
                removed.addAll(change.removedIds)
                removed.addAll(change.endedPageIds)
                open.removeAll { it.id in removed }
                privates.removeAll { it.id in removed }
            }
            for (tab in change.upserted) {
                if (tab.archivedAtMs != null) open.removeAll { it.id == tab.id } else upsert(tab, open)
            }
            return TabsSnapshot(
                revision = change.revision,
                open = open,
                privates = privates,
                selectedId = change.selectedId,
                archivedCount = change.archivedCount,
                canReopen = change.canReopen,
                spaces = change.spaces ?: cached.spaces,
            )
        }

        private fun deltaCoversAction(action: TabAction, change: TabsChange, cached: TabsSnapshot): Boolean {
            val privateIds = cached.privates.mapTo(HashSet()) { it.id }
            val selectedId = cached.selectedId
            val selectedWasPrivate = selectedId != null && selectedId in privateIds
            return when (action) {
                is TabAction.Open ->
                    !action.request.isPrivate && change.opened?.isPrivate != true && !(action.request.selecting && selectedWasPrivate)
                is TabAction.Select -> {
                    val target = action.id
                    !selectedWasPrivate && (target == null || target !in privateIds)
                }
                is TabAction.Update -> action.id !in privateIds
                is TabAction.Move -> action.id !in privateIds
                is TabAction.ReopenLastClosed, is TabAction.RestoreArchived -> !selectedWasPrivate
                is TabAction.Close, is TabAction.Archive, is TabAction.ClosePrivate, is TabAction.CloseAllPrivate,
                is TabAction.CloseAll, is TabAction.ForgetAll, is TabAction.DeleteArchived, is TabAction.ClearArchive,
                is TabAction.MoveToSpace, is TabAction.MoveTabsToSpace, is TabAction.RunAutoArchive -> true
            }
        }

        private fun upsert(tab: Tab, list: MutableList<Tab>) {
            val existing = list.indexOfFirst { it.id == tab.id }
            if (existing >= 0) {
                if (list[existing].position == tab.position) {
                    list[existing] = tab
                    return
                }
                list.removeAt(existing)
            }
            val index = list.indexOfFirst { it.position > tab.position }
            if (index >= 0) list.add(index, tab) else list.add(tab)
        }
    }
}
