package com.ardia.android.ui

import com.ardia.android.testing.MemorySharedPreferences
import com.ardia.design.ProfileLook
import com.ardia.mobile.BookmarkRoot
import com.ardia.mobile.ViewBookmark
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class StartPreferencesTest {
    private val preferences = MemorySharedPreferences()

    @Test
    fun aFreshInstallShowsEverySectionOnTheSpaceTheme() {
        val shown = StartPreferencesStore(preferences).current.value
        assertEquals(StartPreferences(), shown)
        assertTrue(shown.readingList && shown.bookmarks && shown.history)
        assertEquals(HomeBehavior.StartPage, shown.home)
        assertNull(shown.backdropPreset)
        assertTrue(shown.showsAnySection)
    }

    @Test
    fun choicesPersistAcrossLaunches() {
        val store = StartPreferencesStore(preferences)
        store.update { it.copy(bookmarks = false, home = HomeBehavior.NewTab, backdrop = ProfileLook.Preset.Green.key) }
        val reopened = StartPreferencesStore(preferences).current.value
        assertFalse(reopened.bookmarks)
        assertTrue(reopened.readingList)
        assertEquals(HomeBehavior.NewTab, reopened.home)
        assertEquals(ProfileLook.Preset.Green, reopened.backdropPreset)
        store.update { it.copy(backdrop = null) }
        assertNull(StartPreferencesStore(preferences).current.value.backdrop)
    }

    @Test
    fun unchangedChoicesDoNotWrite() {
        val store = StartPreferencesStore(preferences)
        store.update { it }
        assertEquals(0, preferences.writes)
        store.update { it.copy(history = false) }
        store.update { it.copy(history = false) }
        assertEquals(1, preferences.writes)
    }

    @Test
    fun turningEverySectionOffLeavesTheSereneStart() {
        val store = StartPreferencesStore(preferences)
        store.update { it.copy(readingList = false, bookmarks = false, history = false) }
        assertFalse(store.current.value.showsAnySection)
    }

    @Test
    fun unknownStoredValuesFallBackSafely() {
        preferences.edit().putString(StartPreferences.HOME, "teleport").putString(StartPreferences.BACKDROP, "plaid").apply()
        val shown = StartPreferences.read(preferences)
        assertEquals(HomeBehavior.StartPage, shown.home)
        assertNull(shown.backdrop)
    }

    @Test
    fun shelfLinksAreDistinctNonBlankAndCapped() {
        val links = (1..12).map { StartLink("https://example.com/${it % 10}", "Page $it") } + StartLink("", "Blank")
        val shown = StartShelfItems.links(links)
        assertEquals(StartShelfItems.MOST_SHOWN, shown.size)
        assertEquals(shown.map { it.url }.distinct(), shown.map { it.url })
        assertEquals("Page 1", shown.first().title)
        assertTrue(shown.none { it.url.isBlank() })
        assertEquals(2, StartShelfItems.links(links, most = 2).size)
    }

    @Test
    fun syncedBookmarksLeadTheShelfAheadOfLocalDuplicates() {
        fun mark(key: String, url: String?, root: BookmarkRoot) = ViewBookmark(key = key, title = key, url = url, added = 0.0, root = root, children = null)
        val roots = listOf(
            mark("other", "https://other.example/", BookmarkRoot.OTHER),
            mark("folder", null, BookmarkRoot.BAR),
            mark("script", "javascript:alert(1)", BookmarkRoot.BAR),
            mark("bar", "https://bar.example/", BookmarkRoot.BAR),
        )
        val synced = StartShelfItems.syncedBookmarks(roots)
        assertEquals(listOf("https://bar.example/", "https://other.example/"), synced.map { it.url })
        assertTrue(synced.all { it.synced })
        val local = listOf(StartLink("https://bar.example/", "Local Bar"), StartLink("https://phone.example/", "Phone"))
        val shown = StartShelfItems.links(synced + local)
        assertEquals(listOf("https://bar.example/", "https://other.example/", "https://phone.example/"), shown.map { it.url })
        assertTrue(shown.first().synced)
        assertFalse(shown.last().synced)
    }
}
