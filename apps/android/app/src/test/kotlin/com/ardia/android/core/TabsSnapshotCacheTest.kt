package com.ardia.android.core

import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.CoreEvent
import com.ardia.mobile.EventStream
import com.ardia.mobile.NavigationCommit
import com.ardia.mobile.OpenRequest
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.TabPatch
import com.ardia.mobile.TabSpaces
import com.ardia.mobile.TabsSnapshot
import com.ardia.mobile.Transition
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class TabsSnapshotCacheTest {
    @get:Rule
    val folder = TemporaryFolder()

    private fun config(dir: File) = CoreConfig(
        dataDir = File(dir, "core").absolutePath,
        appGroupDir = File(dir, "group").apply { mkdirs() }.absolutePath,
        legacyExpoDb = null,
        workerThreads = 2u,
        checkIntegrity = true,
    )

    private fun open(url: String, isPrivate: Boolean = false, selecting: Boolean = true, origin: TabOrigin = TabOrigin.TYPED) =
        TabAction.Open(OpenRequest(url = url, title = null, origin = origin, isPrivate = isPrivate, after = null, selecting = selecting, spaceId = null, received = null, pinnedKey = null))

    @Test
    fun deltasMatchSnapshotAcrossTabMutations() = runBlocking {
        val tabs = Core.open(config(folder.root)).tabs()
        var snapshotReads = 0
        val cache = TabsSnapshotCache({ tabs.revision() }, { snapshotReads += 1; tabs.snapshot() }, { action, nowMs -> tabs.apply(action, nowMs) })

        assertEquals(tabs.snapshot(), cache.current())
        assertEquals(1, snapshotReads)

        val (firstChange, first) = cache.apply(open("https://a.example/"), 1L)
        val a = checkNotNull(firstChange.opened).id
        assertEquals(tabs.snapshot(), first)
        assertEquals(tabs.snapshot(), cache.cached)

        val b = checkNotNull(cache.apply(open("https://b.example/"), 2L).first.opened).id
        val c = checkNotNull(cache.apply(open("https://c.example/"), 3L).first.opened).id
        assertEquals(tabs.snapshot(), cache.cached)

        assertEquals(a, cache.apply(TabAction.Select(a), 4L).second.selectedId)
        assertEquals(tabs.snapshot(), cache.cached)

        cache.apply(TabAction.Update(a, TabPatch(url = "https://a.example/updated", title = "Updated A", faviconUrl = null, themeColor = null, snapshotFile = null, pinnedKey = null)), 5L)
        assertEquals(tabs.snapshot(), cache.cached)
        assertEquals("Updated A", cache.current().open.first { it.id == a }.title)

        cache.apply(TabAction.Move(c, a), 6L)
        assertEquals(tabs.snapshot(), cache.cached)
        assertEquals(listOf(c, a, b), cache.current().open.map { it.id })

        val (_, afterClose) = cache.apply(TabAction.Close(b), 7L)
        assertEquals(tabs.snapshot(), afterClose)
        assertEquals(1uL, afterClose.archivedCount)
        assertTrue(afterClose.canReopen)

        val (_, afterReopen) = cache.apply(TabAction.ReopenLastClosed, 8L)
        assertEquals(tabs.snapshot(), afterReopen)
        assertEquals(0uL, afterReopen.archivedCount)
        assertFalse(afterReopen.canReopen)
        assertEquals(1, snapshotReads)

        val (privateChange, withPrivate) = cache.apply(open("https://private.example/", isPrivate = true), 9L)
        val privateId = checkNotNull(privateChange.opened).id
        assertEquals(tabs.snapshot(), withPrivate)
        assertEquals(2, snapshotReads)
        assertEquals(tabs.snapshot(), cache.current())
        assertEquals(3, snapshotReads)

        val (_, withoutPrivate) = cache.apply(TabAction.Close(privateId), 10L)
        assertEquals(tabs.snapshot(), withoutPrivate)
        assertTrue(withoutPrivate.privates.isEmpty())
    }

    @Test
    fun reopeningAcrossSpacesPatchesTheCachedSpace() = runBlocking {
        val tabs = Core.open(config(folder.root)).tabs()
        val cache = TabsSnapshotCache(tabs)
        fun spaces(current: String) = TabSpaces(current = current, defaultId = "home", known = listOf("home", "work"))
        tabs.setSpaces(spaces("home"))
        val home = checkNotNull(cache.apply(open("https://home.example/"), 1L).first.opened).id
        cache.apply(TabAction.Close(home), 2L)
        tabs.setSpaces(spaces("work"))
        assertEquals(spaces("work"), cache.current().spaces)

        val (_, reopened) = cache.apply(TabAction.ReopenLastClosed, 3L)
        assertEquals(spaces("home"), reopened.spaces)
        assertEquals(tabs.snapshot(), reopened)
        assertEquals(tabs.snapshot(), cache.current())
        assertEquals(home, cache.current().selectedId)
    }

    @Test
    fun revisionGapAndConcurrentInvalidationFallBackCleanly() = runBlocking {
        val tabs = Core.open(config(folder.root)).tabs()
        var invalidateDuringSnapshot = false
        lateinit var cache: TabsSnapshotCache
        cache = TabsSnapshotCache(
            { tabs.revision() },
            { tabs.snapshot().also { if (invalidateDuringSnapshot) { invalidateDuringSnapshot = false; cache.invalidate() } } },
            { action, nowMs -> tabs.apply(action, nowMs) },
        )

        cache.current()
        val a = checkNotNull(cache.apply(open("https://a.example/"), 1L).first.opened).id
        val stale = checkNotNull(cache.cached)

        tabs.apply(open("https://sync-1.example/", selecting = false, origin = TabOrigin.SYNC), 2L)
        val secondOutOfBand = open("https://sync-2.example/", selecting = false, origin = TabOrigin.SYNC)
        val skipped = tabs.apply(secondOutOfBand, 3L)
        assertNull(TabsSnapshotCache.applyDelta(skipped, secondOutOfBand, stale))

        val (_, recovered) = cache.apply(TabAction.Select(a), 4L)
        assertEquals(tabs.snapshot(), recovered)
        assertEquals(3, recovered.open.size)

        tabs.apply(open("https://sync-3.example/", selecting = false, origin = TabOrigin.SYNC), 5L)
        assertEquals(tabs.snapshot(), cache.current())
        assertEquals(tabs.snapshot(), cache.cached)

        cache.invalidate()
        invalidateDuringSnapshot = true
        assertEquals(tabs.snapshot(), cache.current())
        assertNull(cache.cached)
    }

    @Test
    fun aCommitChangePatchesTheCacheWithoutAFullRead() = runBlocking {
        val core = Core.open(config(folder.root))
        val tabs = core.tabs()
        val events = core.events()
        var snapshotReads = 0
        val cache = TabsSnapshotCache({ tabs.revision() }, { snapshotReads += 1; tabs.snapshot() }, { action, nowMs -> tabs.apply(action, nowMs) })
        cache.current()
        val a = checkNotNull(cache.apply(open("https://a.example/"), 1L).first.opened).id
        val reads = snapshotReads
        val outcome = tabs.commitNavigation(commit(a, "https://a.example/next", 2L))
        val change = checkNotNull(events.tabsChanged(outcome.revision).change)
        val patched = checkNotNull(cache.patch(change))
        assertEquals(tabs.snapshot(), patched)
        assertEquals(tabs.snapshot(), cache.current())
        assertEquals(reads, snapshotReads)

        assertNull(cache.patch(change))
        assertEquals(patched, cache.cached)
        assertNull(cache.patch(change.copy(revision = change.revision + 2uL)))
        assertNull(cache.cached)
        assertEquals(tabs.snapshot(), cache.current())
        assertEquals(reads + 1, snapshotReads)
        core.shutdown()
    }

    @Test
    fun aPublicCommitPatchesACacheHoldingAPrivateTabAndAPrivateCommitForcesAFullRead() = runBlocking {
        val core = Core.open(config(folder.root))
        val tabs = core.tabs()
        val events = core.events()
        var snapshotReads = 0
        val cache = TabsSnapshotCache({ tabs.revision() }, { snapshotReads += 1; tabs.snapshot() }, { action, nowMs -> tabs.apply(action, nowMs) })
        val a = checkNotNull(cache.apply(open("https://a.example/"), 1L).first.opened).id
        val p = checkNotNull(cache.apply(open("https://private.example/", isPrivate = true), 2L).first.opened).id
        assertEquals(listOf(p), checkNotNull(cache.cached).privates.map { it.id })
        val reads = snapshotReads

        val publicCommit = tabs.commitNavigation(commit(a, "https://a.example/next", 3L))
        val patched = checkNotNull(cache.patch(checkNotNull(events.tabsChanged(publicCommit.revision).change)))
        assertEquals(tabs.snapshot(), patched)
        assertEquals(listOf(p), patched.privates.map { it.id })
        assertEquals(reads, snapshotReads)

        val privateCommit = tabs.commitNavigation(commit(p, "https://private.example/next", 4L))
        assertNull(events.tabsChanged(privateCommit.revision).change)
        assertEquals(tabs.snapshot(), cache.current())
        assertEquals(reads + 1, snapshotReads)
        core.shutdown()
    }

    @Test
    fun aNewerChangelessEventAheadOfAnOlderCommitStillEndsAtAFullRead() = runBlocking {
        val core = Core.open(config(folder.root))
        val tabs = core.tabs()
        val events = core.events()
        var snapshotReads = 0
        val cache = TabsSnapshotCache({ tabs.revision() }, { snapshotReads += 1; tabs.snapshot() }, { action, nowMs -> tabs.apply(action, nowMs) })
        val a = checkNotNull(cache.apply(open("https://a.example/"), 1L).first.opened).id
        val primed = checkNotNull(cache.cached)

        val older = events.tabsChanged(tabs.commitNavigation(commit(a, "https://a.example/next", 2L)).revision)
        val newer = events.tabsChanged(tabs.apply(open("https://sync.example/", selecting = false, origin = TabOrigin.SYNC), 3L).revision)
        assertEquals(primed.revision + 2uL, newer.revision)
        assertNull(newer.change)
        assertEquals(primed, cache.cached)
        val reads = snapshotReads

        fun deliver(event: CoreEvent.TabsChanged): TabsSnapshot = event.change?.let(cache::patch) ?: cache.current()
        deliver(newer)
        val settled = deliver(older)
        assertEquals(tabs.snapshot(), settled)
        assertEquals(tabs.snapshot(), cache.current())
        assertEquals(reads + 1, snapshotReads)
        core.shutdown()
    }

    private fun commit(tabId: String, url: String, committedMs: Long) =
        NavigationCommit(tabId, 1uL, url, "Next", null, Transition.LINK, canGoBack = true, canGoForward = false, committedMs = committedMs)

    private suspend fun EventStream.tabsChanged(revision: ULong): CoreEvent.TabsChanged {
        while (true) {
            val event = checkNotNull(withTimeout(10_000) { next() })
            if (event is CoreEvent.TabsChanged && event.revision == revision) return event
        }
    }
}
