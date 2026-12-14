package com.ardia.android.core

import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.OpenRequest
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.TabPatch
import kotlinx.coroutines.runBlocking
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
}
