package com.ardia.android.browse

import com.ardia.android.ui.DownloadWords
import com.ardia.browser.DownloadCall
import com.ardia.browser.DownloadFailure
import com.ardia.browser.DownloadRefused
import com.ardia.browser.DownloadResponse
import com.ardia.browser.DownloadSource
import com.ardia.browser.PageDownload
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.Locale

class DownloadConfirmationTest {
    private fun download(url: String, name: String = "file.pdf", bytes: Long = 0L, isPrivate: Boolean = false, referer: String? = null) =
        PageDownload(url, name, "application/pdf", bytes, null, null, referer, isPrivate)

    @Test
    fun downloadsWaitInOrderUntilEachIsAnswered() {
        val queue = PendingDownloads()
        assertNull(queue.head.value)
        val first = download("https://a.example/one.pdf")
        val second = download("https://b.example/two.zip")
        assertTrue(queue.offer(first))
        assertTrue(queue.offer(second))
        assertEquals(first, queue.head.value)
        assertEquals(first, queue.take())
        assertEquals(second, queue.head.value)
        assertEquals(second, queue.take())
        assertNull(queue.head.value)
        assertNull(queue.take())
    }

    @Test
    fun aStaleAnswerLeavesTheNextDownloadWaiting() {
        val queue = PendingDownloads()
        val first = download("https://a.example/one.pdf")
        val second = download("https://b.example/two.zip")
        val third = download("https://c.example/three.zip")
        queue.offer(first)
        queue.offer(second)
        queue.offer(third)
        assertEquals(first, queue.takeIfHead(first))
        assertNull(queue.takeIfHead(first))
        assertEquals(second, queue.head.value)
        assertEquals(2, queue.size)
        assertEquals(second, queue.takeIfHead(second))
        assertNull(queue.takeIfHead(second))
        assertEquals(third, queue.head.value)
        assertEquals(1, queue.size)
    }

    @Test
    fun anEqualButDifferentRequestIsNotTheShownOne() {
        val queue = PendingDownloads()
        val shown = download("https://a.example/one.pdf")
        queue.offer(shown)
        assertNull(queue.takeIfHead(shown.copy()))
        assertEquals(shown, queue.head.value)
        assertEquals(1, queue.size)
    }

    @Test
    fun repeatedAndExcessRequestsAreDropped() {
        val queue = PendingDownloads(most = 2)
        assertTrue(queue.offer(download("https://a.example/one.pdf")))
        assertFalse(queue.offer(download("https://a.example/one.pdf", name = "again.pdf")))
        assertTrue(queue.offer(download("https://a.example/one.pdf", isPrivate = true)))
        assertFalse(queue.offer(download("https://c.example/three.pdf")))
        assertEquals(2, queue.size)
    }

    @Test
    fun leavingIncognitoForgetsItsWaitingDownloads() {
        val queue = PendingDownloads()
        queue.offer(download("https://private.example/a", isPrivate = true))
        queue.offer(download("https://public.example/b"))
        queue.dropWhere { it.isPrivate }
        assertEquals("https://public.example/b", queue.head.value?.url)
        assertEquals(1, queue.size)
    }

    private class CountingSource : DownloadSource {
        var released = 0

        override fun open(call: DownloadCall): DownloadResponse = throw DownloadRefused(DownloadFailure.Server)

        override fun release() {
            released += 1
        }
    }

    private fun held(url: String, source: DownloadSource, isPrivate: Boolean = false) = download(url, isPrivate = isPrivate).copy(source = source)

    @Test
    fun decliningTheShownDownloadReleasesItsSourceOnce() {
        val queue = PendingDownloads()
        val source = CountingSource()
        val shown = held("blob:https://a.example/1", source)
        val next = CountingSource()
        queue.offer(shown)
        queue.offer(held("blob:https://a.example/2", next))
        assertTrue(queue.decline(shown))
        assertFalse(queue.decline(shown))
        assertEquals(1, source.released)
        assertEquals(0, next.released)
        assertEquals("blob:https://a.example/2", queue.head.value?.url)
    }

    @Test
    fun aStaleDeclineReleasesNothing() {
        val queue = PendingDownloads()
        val first = CountingSource()
        val second = CountingSource()
        val shown = held("blob:https://a.example/1", first)
        val behind = held("blob:https://a.example/2", second)
        queue.offer(shown)
        queue.offer(behind)
        assertFalse(queue.decline(behind))
        assertFalse(queue.decline(shown.copy()))
        assertEquals(0, first.released)
        assertEquals(0, second.released)
        assertEquals(2, queue.size)
    }

    @Test
    fun aConfirmedDownloadKeepsItsSourceForTheDownloaderToRelease() {
        val queue = PendingDownloads()
        val source = CountingSource()
        val shown = held("blob:https://a.example/1", source)
        queue.offer(shown)
        assertEquals(shown, queue.takeIfHead(shown))
        assertEquals(0, source.released)
    }

    @Test
    fun leavingIncognitoReleasesTheSourcesOfItsWaitingDownloads() {
        val queue = PendingDownloads()
        val privately = CountingSource()
        val publicly = CountingSource()
        queue.offer(held("blob:https://private.example/a", privately, isPrivate = true))
        queue.offer(held("blob:https://public.example/b", publicly))
        queue.dropWhere { it.isPrivate }
        assertEquals(1, privately.released)
        assertEquals(0, publicly.released)
        assertEquals(1, queue.size)
    }

    @Test
    fun refusedOffersReleaseTheirOwnSourceAndNotTheAcceptedOnes() {
        val queue = PendingDownloads(most = 2)
        val accepted = CountingSource()
        val repeated = CountingSource()
        val excess = CountingSource()
        assertTrue(queue.offer(held("blob:https://a.example/1", accepted)))
        assertFalse(queue.offer(held("blob:https://a.example/1", repeated)))
        assertTrue(queue.offer(held("blob:https://a.example/2", CountingSource())))
        assertFalse(queue.offer(held("blob:https://a.example/3", excess)))
        assertEquals(0, accepted.released)
        assertEquals(1, repeated.released)
        assertEquals(1, excess.released)
    }

    @Test
    fun fileNamesAreSanitizedForThePrompt() {
        assertEquals("report.pdf", DownloadWords.fileName("report.pdf"))
        assertEquals("passwd", DownloadWords.fileName("../../etc/passwd"))
        assertEquals("evil.exe", DownloadWords.fileName("C:\\temp\\evil.exe"))
        assertEquals("invoicefdp.exe", DownloadWords.fileName("invoice\u202Efdp.exe"))
        assertEquals("tab name.txt", DownloadWords.fileName("tab\tname.txt"))
        assertEquals(".env", DownloadWords.fileName(".env"))
        assertEquals(DownloadWords.FALLBACK_NAME, DownloadWords.fileName("   "))
        assertEquals(DownloadWords.FALLBACK_NAME, DownloadWords.fileName(null))
        val long = DownloadWords.fileName("a".repeat(300) + ".tar.gz")
        assertEquals(DownloadWords.LONGEST_NAME, long.length)
        assertTrue(long.endsWith("….gz"))
    }

    @Test
    fun theSourceHostIsShownPlainly() {
        assertEquals("example.com", DownloadWords.host("https://www.example.com/files/a.zip"))
        assertEquals("cdn.example.org", DownloadWords.host("blob:https://cdn.example.org/1234-5678"))
        assertEquals("site.example", DownloadWords.host("data:application/pdf;base64,AAAA", "https://site.example/page"))
        assertEquals(DownloadWords.UNKNOWN_HOST, DownloadWords.host("data:text/plain,hi"))
        assertEquals(DownloadWords.UNKNOWN_HOST, DownloadWords.host("javascript:alert(1)"))
    }

    @Test
    fun sizesReadNaturally() {
        val us = Locale.US
        assertNull(DownloadWords.size(0, us))
        assertNull(DownloadWords.size(-1, us))
        assertEquals("1 byte", DownloadWords.size(1, us))
        assertEquals("999 bytes", DownloadWords.size(999, us))
        assertEquals("1.0 kB", DownloadWords.size(1_000, us))
        assertEquals("340 kB", DownloadWords.size(340_000, us))
        assertEquals("1.0 MB", DownloadWords.size(999_999, us))
        assertEquals("2.5 MB", DownloadWords.size(2_500_000, us))
        assertEquals("4.2 GB", DownloadWords.size(4_200_000_000, us))
        assertEquals("1,5 MB", DownloadWords.size(1_500_000, Locale.GERMANY))
    }

    @Test
    fun theSummaryCombinesNameHostAndSize() {
        val summary = DownloadWords.summary(download("https://files.example/x/../Report%20Q3.pdf", name = "Report Q3.pdf", bytes = 2_500_000), Locale.US)
        assertEquals("Report Q3.pdf", summary.fileName)
        assertEquals("From files.example · 2.5 MB", summary.detail)
        assertEquals("From files.example", DownloadWords.summary(download("https://files.example/a"), Locale.US).detail)
    }
}
