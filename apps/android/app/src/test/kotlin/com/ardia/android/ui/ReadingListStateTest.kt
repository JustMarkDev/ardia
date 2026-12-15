package com.ardia.android.ui

import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.CoreException
import com.ardia.mobile.ReadingItem
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Assert.fail
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class ReadingListStateTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val shelf = ReadingShelf(
        listOf(
            ReadingItem("https://a.example/old", "Old Unread Essay", addedMs = 100, readMs = null),
            ReadingItem("https://b.example/new", "Fresh Kotlin Notes", addedMs = 300, readMs = null),
            ReadingItem("https://c.example/done", "Finished Story", addedMs = 500, readMs = 600),
        ),
    )

    @Test
    fun unreadShowsOnlyUnreadNewestFirst() {
        assertEquals(listOf("https://b.example/new", "https://a.example/old"), shelf.shown(ReadingFilter.Unread, "").map { it.url })
        assertEquals(2, shelf.count(ReadingFilter.Unread))
        assertEquals(3, shelf.count(ReadingFilter.All))
    }

    @Test
    fun allListsUnreadBeforeRead() {
        assertEquals(listOf("https://b.example/new", "https://a.example/old", "https://c.example/done"), shelf.shown(ReadingFilter.All, "").map { it.url })
    }

    @Test
    fun searchMatchesEveryWordInTitleOrUrl() {
        assertEquals(listOf("https://b.example/new"), shelf.shown(ReadingFilter.All, " kotlin  NOTES ").map { it.url })
        assertEquals(listOf("https://c.example/done"), shelf.shown(ReadingFilter.All, "c.example").map { it.url })
        assertTrue(shelf.shown(ReadingFilter.Unread, "finished").isEmpty())
        assertTrue(shelf.shown(ReadingFilter.All, "kotlin missing").isEmpty())
    }

    @Test
    fun markingAndRemovingUpdateTheShelfInPlace() {
        val read = shelf.marked("https://a.example/old", read = true, now = 900)
        assertEquals(900L, read.items.first { it.url == "https://a.example/old" }.readMs)
        assertEquals(1, read.unreadCount)
        val again = read.marked("https://c.example/done", read = true, now = 1_000)
        assertEquals(600L, again.items.first { it.url == "https://c.example/done" }.readMs)
        val unread = again.marked("https://c.example/done", read = false, now = 1_100)
        assertNull(unread.items.first { it.url == "https://c.example/done" }.readMs)
        assertEquals(2, unread.without("https://b.example/new").items.size)
    }

    @Test
    fun theSharedCoreKeepsTheReadingList() = runBlocking {
        val core = Core.open(
            CoreConfig(
                dataDir = File(folder.root, "core").absolutePath,
                appGroupDir = File(folder.root, "group").apply { mkdirs() }.absolutePath,
                legacyExpoDb = null,
                workerThreads = 2u,
                checkIntegrity = true,
            ),
        )
        val list = core.readingList()
        assertNotNull(list.add("https://example.com/article", "An Article"))
        list.add("https://example.com/second", "Second")
        try {
            list.add("javascript:alert(1)", "Nope")
            fail("non-web links must not be saved")
        } catch (expected: CoreException) {
        }
        assertEquals(2, list.list(true, 50u).size)
        assertTrue(list.markRead("https://example.com/article", true))
        val unread = list.list(true, 50u)
        assertEquals(listOf("https://example.com/second"), unread.map { it.url })
        val all = ReadingShelf(list.list(false, 50u))
        assertEquals(1, all.unreadCount)
        assertEquals(1uL, list.remove(listOf("https://example.com/second")))
        assertFalse(list.list(false, 50u).any { it.url == "https://example.com/second" })
    }
}
