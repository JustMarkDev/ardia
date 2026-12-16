package com.ardia.mobile

import com.ardia.mobile.kit.asFlow
import java.io.File
import java.nio.file.Files
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.async
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

class CoreBindingsTest {
    private fun <T> withCore(body: suspend CoroutineScope.(Core) -> T): T = runBlocking {
        val directory = Files.createTempDirectory("ardia-core-tests").toFile()
        try {
            val core = Core.open(CoreConfig(File(directory, "Core").path, null, null, 2u, true))
            body(core)
        } finally {
            directory.deleteRecursively()
        }
    }

    @Test
    fun freeFunctionsReachRust() {
        assertTrue(coreVersion().isNotEmpty())
        val shown = displayUrl("https://example.com/path")
        assertEquals("example.com", shown.host)
        assertTrue(shown.isSecure)
        assertThrows(CoreException::class.java) {
            validateExternalUrl("javascript:alert(1)", UrlSource.TYPED)
        }
    }

    @Test
    fun openingATabSelectsItAndAnnouncesTheChange() = withCore { core ->
        val events = core.events()
        val change = core.tabs().apply(
            TabAction.Open(OpenRequest("https://example.com/", null, TabOrigin.TYPED, false, null, true, null, null, null)),
            System.currentTimeMillis(),
        )
        val opened = change.opened
        assertNotNull(opened)
        assertEquals(opened!!.id, change.selectedId)
        assertEquals(listOf("https://example.com/"), core.tabs().snapshot().open.map { it.url })
        assertEquals(CoreEvent.TabsChanged(change.revision, null), withTimeout(10_000) { events.next() })
        core.shutdown()
        assertNull(withTimeout(10_000) { events.next() })
    }

    @Test
    fun aCancelledTokenStopsAHistorySearch() = withCore { core ->
        val token = CancelToken()
        token.cancel()
        try {
            core.history().page(null, "", 10u, token)
            throw AssertionError("the search ran despite the cancelled token")
        } catch (expected: CoreException.Cancelled) {
            assertTrue(token.isCancelled())
        }
        core.shutdown()
    }

    @Test
    fun cancellingTheEventFlowClosesTheStream() = withCore { core ->
        val events = core.events()
        val listener = async(start = CoroutineStart.UNDISPATCHED) { events.asFlow().collect {} }
        assertFalse(events.isClosed())
        listener.cancel()
        listener.join()
        assertTrue(events.isClosed())
        core.shutdown()
    }
}
