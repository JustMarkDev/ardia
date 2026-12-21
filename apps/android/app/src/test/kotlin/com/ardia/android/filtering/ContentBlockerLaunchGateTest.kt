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

class ContentBlockerLaunchGateTest {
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
    fun awaitReadyWaitsUntilPrepareLoadsCompiledListsAndSyncsEngine() = runBlocking {
        val dir = Files.createTempDirectory("ardia-blocker-gate").toFile()
        val store = MemoryStore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        try {
            val rules = "||ads.example.test/cbr.js^\n"
            val primeLists = FilterLists(File(dir, "Filters"), store, StaticDownloader(rules), catalog = catalog, scope = scope)
            val primer = ContentBlocker(BlockingSettings(store), primeLists, scope)
            primer.refreshIfDue(1_000L)
            assertTrue(primer.blocks("https://ads.example.test/cbr.js", "https://news.test/", false))

            val gate = CompletableDeferred<Unit>()
            val relaunchedLists = FilterLists(File(dir, "Filters"), store, StaticDownloader(rules), catalog = catalog, scope = scope)
            val relaunched = ContentBlocker(
                BlockingSettings(store),
                relaunchedLists,
                scope,
                engineBuilder = { sources ->
                    runBlocking { gate.await() }
                    FilterEngine.build(sources)
                },
            )
            assertFalse(relaunched.isReady)
            assertFalse(relaunched.blocks("https://ads.example.test/cbr.js", "https://news.test/", false))

            val prepareJob = relaunched.start()
            val waiter = async { relaunched.awaitReady(timeoutMs = 5_000L) }
            delay(40L)
            assertFalse(waiter.isCompleted)
            assertFalse(relaunched.isReady)

            gate.complete(Unit)
            assertTrue(waiter.await())
            prepareJob.join()
            assertTrue(relaunched.isReady)
            assertTrue(relaunched.blocks("https://ads.example.test/cbr.js", "https://news.test/", false))
        } finally {
            scope.cancel()
            dir.deleteRecursively()
        }
    }

    @Test
    fun awaitReadyCapsWaitingAtTimeoutWhenPrepareStalls() = runBlocking {
        val dir = Files.createTempDirectory("ardia-blocker-timeout").toFile()
        val store = MemoryStore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        try {
            val blocker = ContentBlocker(
                BlockingSettings(store),
                FilterLists(File(dir, "Filters"), store, StaticDownloader(""), catalog = catalog, scope = scope),
                scope,
            )
            assertFalse(blocker.isReady)
            val start = System.nanoTime()
            val becameReady = blocker.awaitReady(timeoutMs = 50L)
            val elapsedMs = (System.nanoTime() - start) / 1_000_000L
            assertFalse(becameReady)
            assertTrue(elapsedMs >= 35L)
            assertTrue(elapsedMs < 500L)
            assertFalse(blocker.isReady)
        } finally {
            scope.cancel()
            dir.deleteRecursively()
        }
    }

    @Test
    fun awaitReadyCompletesEvenWhenPrepareFailsToCreateDirectory() = runBlocking {
        val blockerFile = File.createTempFile("ardia-blocker-not-dir", ".tmp")
        val store = MemoryStore()
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Default)
        try {
            val blocker = ContentBlocker(
                BlockingSettings(store),
                FilterLists(File(blockerFile, "Filters"), store, StaticDownloader(""), catalog = catalog, scope = scope),
                scope,
            )
            blocker.prepare()
            assertTrue(blocker.isReady)
            assertTrue(blocker.awaitReady(timeoutMs = 50L))
        } finally {
            scope.cancel()
            blockerFile.delete()
        }
    }
}
