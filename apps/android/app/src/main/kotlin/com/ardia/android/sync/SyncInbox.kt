package com.ardia.android.sync

import com.ardia.android.core.CoreStore
import com.ardia.mobile.HistoryRemoval
import com.ardia.mobile.LocalBrowsing
import com.ardia.mobile.LocalTabRecord
import com.ardia.mobile.LocalVisitRecord
import com.ardia.mobile.VisitCursor
import java.io.File
import java.security.MessageDigest
import org.json.JSONArray
import org.json.JSONException
import org.json.JSONObject

class SyncInboxLedger private constructor(private val file: File, handled: List<String>) {
    private val order = ArrayDeque<String>()
    private val members = HashSet<String>()

    init {
        remember(handled)
    }

    operator fun contains(id: String): Boolean = id in members

    fun remember(ids: Iterable<String>) {
        for (id in ids) if (id.isNotEmpty() && members.add(id)) order.addLast(id)
        while (order.size > MEMORY) members.remove(order.removeFirst())
    }

    fun save(): Boolean {
        val json = JSONObject().put("v", 1).put("handled", JSONArray(order.toList()))
        return DurableFile.write(file, json.toString().toByteArray(Charsets.UTF_8))
    }

    companion object {
        const val MEMORY = 2_000
        private const val LARGEST = 1024 * 1024

        fun load(file: File): SyncInboxLedger {
            val bytes = DurableFile.read(file, LARGEST) ?: return SyncInboxLedger(file, emptyList())
            val handled = try {
                val array = JSONObject(String(bytes, Charsets.UTF_8)).optJSONArray("handled")
                if (array == null) emptyList() else (0 until array.length()).mapNotNull { array.optString(it).takeIf(String::isNotEmpty) }
            } catch (error: JSONException) {
                emptyList()
            }
            return SyncInboxLedger(file, handled)
        }

        fun tab(key: String) = "tab:$key"

        fun removal(removal: HistoryRemoval): String {
            val digest = MessageDigest.getInstance("SHA-256").digest(removal.urls.sorted().joinToString("\n").toByteArray())
            val scope = removal.profileSyncId?.let { "space:$it" } ?: "everywhere"
            val hex = digest.joinToString("") { "%02x".format(it) }
            return "removal:$scope:${removal.includesUnassigned}:$hex"
        }
    }
}

object LocalBrowsingBuilder {
    const val TAB_LIMIT = 30
    const val VISIT_WINDOW_MS = 90L * 24 * 60 * 60 * 1000
    const val VISIT_LIMIT = 5_000
    private val PAGE = 1_000
    private val PAGE_LIMIT: UInt = 1_000u

    suspend fun build(store: CoreStore, deviceName: String, fetchedDue: List<String>, now: Long = System.currentTimeMillis()): LocalBrowsing {
        val tabs = store.currentTabsSnapshot().open
            .asSequence()
            .filter { !it.isPrivate && (it.url.startsWith("https://") || it.url.startsWith("http://")) }
            .sortedByDescending { it.lastActiveMs }
            .take(TAB_LIMIT)
            .map { LocalTabRecord(it.url, it.title, it.lastActiveMs, it.spaceId) }
            .toList()
        val visits = recentVisits(store, now - VISIT_WINDOW_MS)
        return LocalBrowsing(deviceName, tabs, visits, fetchedDue)
    }

    fun bare(deviceName: String): LocalBrowsing = LocalBrowsing(deviceName, null, null, emptyList())

    private suspend fun recentVisits(store: CoreStore, since: Long): List<LocalVisitRecord>? {
        val grouped = LinkedHashMap<Pair<String, String?>, Pair<String, MutableList<Long>>>()
        var cursor: VisitCursor? = null
        var seen = 0
        while (seen < VISIT_LIMIT) {
            val page = try {
                store.history.page(cursor, "", PAGE_LIMIT, null)
            } catch (error: Exception) {
                if (error is kotlinx.coroutines.CancellationException) throw error
                return null
            }
            for (visit in page) {
                if (visit.visitedMs < since) continue
                val key = visit.url to visit.spaceId
                grouped.getOrPut(key) { visit.title to ArrayList() }.second.add(visit.visitedMs)
            }
            seen += page.size
            val last = page.lastOrNull() ?: break
            if (page.size < PAGE || last.visitedMs < since) break
            cursor = VisitCursor(last.visitedMs, last.id)
        }
        return grouped.map { (key, value) -> LocalVisitRecord(key.first, value.first, value.second, key.second) }
    }
}
