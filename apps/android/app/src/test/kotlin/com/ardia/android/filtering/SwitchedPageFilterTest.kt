package com.ardia.android.filtering

import com.ardia.blocking.BlockingSettings
import com.ardia.blocking.BlockingStore
import com.ardia.blocking.ContentBlocker
import com.ardia.blocking.FetchResponse
import com.ardia.blocking.FilterEngine
import com.ardia.blocking.FilterListCatalog
import com.ardia.blocking.FilterListDownloader
import com.ardia.blocking.FilterLists
import java.io.File
import java.nio.file.Files
import java.util.concurrent.ConcurrentHashMap
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class SwitchedPageFilterTest {
    private class MemoryStore : BlockingStore {
        private val booleans = ConcurrentHashMap<String, Boolean>()
        private val strings = ConcurrentHashMap<String, String>()

        override fun boolean(key: String): Boolean? = booleans[key]

        override fun setBoolean(key: String, value: Boolean) {
            booleans[key] = value
        }

        override fun string(key: String): String? = strings[key]

        override fun setString(key: String, value: String) {
            strings[key] = value
        }
    }

    private class StaticDownloader(private val body: String) : FilterListDownloader {
        override suspend fun fetch(url: String, etag: String?, lastModified: String?, allowExpensive: Boolean): FetchResponse =
            FetchResponse(200, body.toByteArray(Charsets.UTF_8), etag = "\"v1\"")
    }

    private val catalog = FilterListCatalog(
        "test",
        listOf(
            FilterListCatalog.Entry(
                id = "test-ads",
                title = "Test Ads",
                group = "default",
                urls = listOf("https://lists.test/test-ads.txt"),
            ),
        ),
    )

    @Test
    fun disabledBlockingIsReadyImmediatelyWithoutWaiting() = runBlocking {
        val dir = Files.createTempDirectory("ardia-switched-filter-off").toFile()
        val store = MemoryStore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        try {
            val blocker = ContentBlocker(
                BlockingSettings(store),
                FilterLists(File(dir, "Filters"), store, StaticDownloader(""), catalog = catalog, scope = scope),
                scope,
            )
            assertFalse(blocker.isReady)
            val switched = SwitchedPageFilter(blocker.pageFilter(isPrivate = false)) { false }
            assertTrue(switched.isReady)
            val start = System.nanoTime()
            assertTrue(switched.awaitReady(timeoutMs = 5_000L))
            val elapsedMs = (System.nanoTime() - start) / 1_000_000L
            assertTrue(elapsedMs < 100L)
        } finally {
            scope.cancel()
            dir.deleteRecursively()
        }
    }

    @Test
    fun enabledBlockingMirrorsBlockerReadinessAndWaitsForPrepare() = runBlocking {
        val dir = Files.createTempDirectory("ardia-switched-filter-on").toFile()
        val store = MemoryStore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        try {
            val rules = "||ads.example.test/cbr.js^\n"
            val primeLists = FilterLists(File(dir, "Filters"), store, StaticDownloader(rules), catalog = catalog, scope = scope)
            ContentBlocker(BlockingSettings(store), primeLists, scope).refreshIfDue(1_000L)

            val gate = CompletableDeferred<Unit>()
            val relaunchedLists = FilterLists(File(dir, "Filters"), store, StaticDownloader(rules), catalog = catalog, scope = scope)
            val blocker = ContentBlocker(
                BlockingSettings(store),
                relaunchedLists,
                scope,
                engineBuilder = { sources ->
                    runBlocking { gate.await() }
                    FilterEngine.build(sources)
                },
            )
            val switched = SwitchedPageFilter(blocker.pageFilter(isPrivate = false)) { true }
            assertFalse(switched.isReady)

            val prepareJob = blocker.start()
            val waiter = async { switched.awaitReady(timeoutMs = 5_000L) }
            delay(40L)
            assertFalse(waiter.isCompleted)

            gate.complete(Unit)
            assertTrue(waiter.await())
            prepareJob.join()
            assertTrue(switched.isReady)
            assertTrue(switched.blocks("https://ads.example.test/cbr.js", "https://news.test/", false))
        } finally {
            scope.cancel()
            dir.deleteRecursively()
        }
    }
}
