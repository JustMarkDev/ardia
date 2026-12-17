package com.ardia.android.core

import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.NavigationCommit
import com.ardia.mobile.OpenRequest
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.Transition
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.asCoroutineDispatcher
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.setMain
import kotlinx.coroutines.withTimeout
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.atomic.AtomicInteger

@OptIn(ExperimentalCoroutinesApi::class)
class CoreStoreTabsTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val main = Executors.newSingleThreadExecutor().asCoroutineDispatcher()

    @Before
    fun useMain() {
        Dispatchers.setMain(main)
    }

    @After
    fun releaseMain() {
        Dispatchers.resetMain()
        main.close()
    }

    private fun config(dir: File) = CoreConfig(
        dataDir = File(dir, "core").absolutePath,
        appGroupDir = File(dir, "group").apply { mkdirs() }.absolutePath,
        legacyExpoDb = null,
        workerThreads = 2u,
        checkIntegrity = true,
    )

    private fun open(url: String, isPrivate: Boolean = false) =
        TabAction.Open(OpenRequest(url = url, title = null, origin = TabOrigin.TYPED, isPrivate = isPrivate, after = null, selecting = true, spaceId = null, received = null, pinnedKey = null))

    private fun commit(tabId: String, url: String, committedMs: Long) =
        NavigationCommit(tabId, 1uL, url, "Next", null, Transition.LINK, canGoBack = true, canGoForward = false, committedMs = committedMs)

    @Test
    fun aPublicCommitPublishesCurrentTabsWithoutAFullReadAndAPrivateCommitReadsThemAll() = runBlocking {
        val core = Core.open(config(folder.root))
        val tabs = core.tabs()
        val reads = AtomicInteger()
        val cache = TabsSnapshotCache({ tabs.revision() }, { reads.incrementAndGet(); tabs.snapshot() }, { action, nowMs -> tabs.apply(action, nowMs) })
        val scope = CoroutineScope(SupervisorJob())
        val store = CoreStore(core, scope, ExpoUpgradeReport(ExpoDatabase.NoExpoData, 0, 0), cache)
        val a = checkNotNull(store.apply(open("https://a.example/"))?.opened).id
        val p = checkNotNull(store.apply(open("https://private.example/", isPrivate = true))?.opened).id
        store.start()
        val before = reads.get()

        val publicCommit = tabs.commitNavigation(commit(a, "https://a.example/next", 3L))
        val published = withTimeout(10_000) { store.snapshot.first { it.revision == publicCommit.revision } }
        assertEquals(tabs.snapshot(), published)
        assertEquals(listOf(p), published.privates.map { it.id })
        assertEquals("https://a.example/next", published.open.single { it.id == a }.url)
        assertEquals(before, reads.get())

        val privateCommit = tabs.commitNavigation(commit(p, "https://private.example/next", 4L))
        val reread = withTimeout(10_000) { store.snapshot.first { it.revision == privateCommit.revision } }
        assertEquals(tabs.snapshot(), reread)
        assertEquals(before + 1, reads.get())

        core.shutdown()
        scope.cancel()
    }
}
