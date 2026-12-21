package com.ardia.android.filtering

import com.ardia.browser.PageFilter
import com.ardia.browser.PageLaunchGate
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.withTimeoutOrNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class PageLaunchGateTest {
    private class GatedFilter(initiallyReady: Boolean = false) : PageFilter {
        private val ready = CompletableDeferred<Unit>().also { if (initiallyReady) it.complete(Unit) }
        var awaitCalls = 0

        override val isReady: Boolean get() = ready.isCompleted

        fun markReady() {
            ready.complete(Unit)
        }

        override suspend fun awaitReady(timeoutMs: Long): Boolean {
            awaitCalls += 1
            if (ready.isCompleted) return true
            return withTimeoutOrNull(timeoutMs) {
                ready.await()
                true
            } ?: false
        }

        override fun blocks(requestUrl: String, pageUrl: String?, isMainFrame: Boolean, accept: String?): Boolean = false

        override fun scriptsAtDocumentStart(pageUrl: String): List<String> = emptyList()

        override fun scriptsAtDocumentEnd(pageUrl: String): List<String> = emptyList()
    }

    @Test
    fun readyOrNullFilterProceedsSynchronouslyWithoutWaiting() = runTest {
        val gate = PageLaunchGate(StandardTestDispatcher(testScheduler))
        try {
            var proceeds = 0
            gate.begin(filter = null, timeoutMs = 1_000L) { proceeds += 1 }
            assertEquals(1, proceeds)
            assertFalse(gate.isWaiting)

            val readyFilter = GatedFilter(initiallyReady = true)
            gate.begin(filter = readyFilter, timeoutMs = 1_000L) { proceeds += 1 }
            assertEquals(2, proceeds)
            assertEquals(0, readyFilter.awaitCalls)
            assertFalse(gate.isWaiting)
        } finally {
            gate.close()
        }
    }

    @Test
    fun pendingFilterHoldsUntilReadyThenProceedsOnce() = runTest {
        val gate = PageLaunchGate(StandardTestDispatcher(testScheduler))
        val filter = GatedFilter(initiallyReady = false)
        try {
            var proceeds = 0
            gate.begin(filter = filter, timeoutMs = 5_000L) { proceeds += 1 }
            assertTrue(gate.isWaiting)
            runCurrent()
            assertEquals(1, filter.awaitCalls)
            assertEquals(0, proceeds)

            filter.markReady()
            runCurrent()
            assertFalse(gate.isWaiting)
            assertEquals(1, proceeds)
        } finally {
            gate.close()
        }
    }

    @Test
    fun stalledFilterProceedsAfterTimeoutCap() = runTest {
        val gate = PageLaunchGate(StandardTestDispatcher(testScheduler))
        val filter = GatedFilter(initiallyReady = false)
        try {
            var proceeds = 0
            gate.begin(filter = filter, timeoutMs = 1_000L) { proceeds += 1 }
            runCurrent()
            assertEquals(0, proceeds)

            advanceTimeBy(999L)
            runCurrent()
            assertEquals(0, proceeds)
            assertTrue(gate.isWaiting)

            advanceTimeBy(1L)
            runCurrent()
            assertEquals(1, proceeds)
            assertFalse(gate.isWaiting)
        } finally {
            gate.close()
        }
    }

    @Test
    fun cancelAndClosePreventProceedEvenAfterFilterBecomesReady() = runTest {
        val gate = PageLaunchGate(StandardTestDispatcher(testScheduler))
        val filter = GatedFilter(initiallyReady = false)
        try {
            var proceeds = 0
            gate.begin(filter = filter, timeoutMs = 5_000L) { proceeds += 1 }
            runCurrent()
            assertTrue(gate.isWaiting)

            gate.cancel()
            assertFalse(gate.isWaiting)
            filter.markReady()
            runCurrent()
            assertEquals(0, proceeds)
        } finally {
            gate.close()
        }
    }

    @Test
    fun newerBeginSupersedesEarlierWaiterAndRunsOnlyLatestCallback() = runTest {
        val gate = PageLaunchGate(StandardTestDispatcher(testScheduler))
        val filter = GatedFilter(initiallyReady = false)
        try {
            val fired = mutableListOf<String>()
            gate.begin(filter = filter, timeoutMs = 5_000L) { fired += "first" }
            runCurrent()
            gate.begin(filter = filter, timeoutMs = 5_000L) { fired += "second" }
            runCurrent()

            filter.markReady()
            runCurrent()
            assertFalse(gate.isWaiting)
            assertEquals(listOf("second"), fired)
        } finally {
            gate.close()
        }
    }
}
