package com.ardia.android.core

import com.ardia.android.browse.visibleTabs
import com.ardia.android.ui.DeckMenuWords
import com.ardia.android.ui.SearchScopeRules
import com.ardia.android.ui.SiteSearchOutcome
import com.ardia.android.ui.siteSearchOutcome
import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.NavigationCommit
import com.ardia.mobile.OpenRequest
import com.ardia.mobile.RemoteSuggestions
import com.ardia.mobile.SearchConfig
import com.ardia.mobile.SuggestOptions
import com.ardia.mobile.Suggestion
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.Transition
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class SearchDeckCoreTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val now get() = System.currentTimeMillis()

    private suspend fun core(): Core = Core.open(
        CoreConfig(
            dataDir = File(folder.root, "core").absolutePath,
            appGroupDir = File(folder.root, "group").apply { mkdirs() }.absolutePath,
            legacyExpoDb = null,
            workerThreads = 2u,
            checkIntegrity = true,
        ),
    )

    private fun open(url: String, isPrivate: Boolean = false) = TabAction.Open(
        OpenRequest(url = url, title = null, origin = TabOrigin.TYPED, isPrivate = isPrivate, after = null, selecting = true, spaceId = null, received = null, pinnedKey = null),
    )

    @Test
    fun warmSuggestionsMatchColdOnesOnceTheIndexIsBuilt() = runBlocking {
        val seeded = core()
        val tab = checkNotNull(seeded.tabs().apply(open("https://example.com/"), now).opened)
        seeded.tabs().commitNavigation(NavigationCommit(tab.id, 1u, "https://example.com/docs", "Example Docs", null, Transition.TYPED, canGoBack = false, canGoForward = false, committedMs = now))
        seeded.close()
        val core = core()
        val omnibox = core.omnibox()
        omnibox.configure(SearchConfig(engineId = "google", customEngines = emptyList(), websiteFirst = true, switchToOpenTab = true))
        val options = SuggestOptions(8u, now, null, null, false, RemoteSuggestions(emptyList(), emptyList()))
        val cold = omnibox.suggest("exam", options, null)
        val warm = checkNotNull(omnibox.suggestWarm("exam", options))
        assertEquals(cold, warm)
        assertTrue(warm.items.any { it is Suggestion.Page })
        core.close()
    }

    @Test
    fun customSiteSearchesSaveScopeAndRefuseClearly() = runBlocking {
        val core = core()
        val omnibox = core.omnibox()
        omnibox.configure(SearchConfig(engineId = "google", customEngines = emptyList(), websiteFirst = true, switchToOpenTab = true))
        val saved = siteSearchOutcome { omnibox.saveSiteSearch(null, "Ardia Docs", "ad", "https://docs.example.org/search?q=%s", "") }
        val site = (saved as SiteSearchOutcome.Saved).site
        assertEquals("ad", site.keyword)
        assertEquals(listOf(site), omnibox.siteSearches())
        val refused = siteSearchOutcome { omnibox.saveSiteSearch(null, "", "zz", "https://x.example.org/?q=%s", "") }
        assertTrue((refused as SiteSearchOutcome.Refused).message.isNotBlank())
        val duplicate = siteSearchOutcome { omnibox.saveSiteSearch(null, "Other", "ad", "https://y.example.org/?q=%s", "") }
        assertTrue(duplicate is SiteSearchOutcome.Refused)

        val keyword = checkNotNull(SearchScopeRules.keywordBeforeSpace("ad", "ad "))
        val scope = checkNotNull(omnibox.keywordSearchScope(keyword))
        assertEquals("Ardia Docs", scope.name)
        assertEquals("Search Ardia Docs", SearchScopeRules.placeholder(scope))
        val url = checkNotNull(omnibox.scopedSearchUrl(scope, "deck physics"))
        assertTrue(url, url.startsWith("https://docs.example.org/search?q=deck"))
        assertNotNull(omnibox.offeredSearchScope("ad", ""))

        val edited = siteSearchOutcome { omnibox.saveSiteSearch(site.id, "Ardia Docs", "adocs", site.url, "") }
        assertTrue(edited is SiteSearchOutcome.Saved)
        assertNull(omnibox.keywordSearchScope("ad"))
        assertTrue(omnibox.removeSiteSearch(site.id))
        assertTrue(omnibox.siteSearches().isEmpty())
    }

    @Test
    fun privateCardsFollowCoreDeckOrderAfterSelectingAnOlderTab() = runBlocking {
        val core = core()
        try {
            val tabs = core.tabs()
            tabs.apply(open("https://public.example/"), 1L)
            val first = checkNotNull(tabs.apply(open("https://a.example/", true), 2L).opened).id
            val second = checkNotNull(tabs.apply(open("https://b.example/", true), 3L).opened).id
            val third = checkNotNull(tabs.apply(open("https://c.example/", true), 4L).opened).id
            tabs.apply(TabAction.Select(first), 5L)
            val snapshot = tabs.snapshot()
            val expected = listOf(first, second, third)
            assertEquals(expected, snapshot.privates.map { it.id })
            assertEquals(expected, tabs.deckOrder().filter { it.isPrivate }.map { it.id })
            assertEquals(expected, snapshot.visibleTabs(true) { tabs.deckOrder() }.map { it.id })
            val customOrder = listOf(snapshot.open.single(), snapshot.privates[1], snapshot.privates[2], snapshot.privates[0])
            assertEquals(listOf(second, third, first), snapshot.visibleTabs(true) { customOrder }.map { it.id })
            assertEquals(expected, snapshot.visibleTabs(true) { error("unavailable") }.map { it.id })
        } finally {
            core.close()
        }
    }

    @Test
    fun duplicatesCloseInOneStepAndUndoReopensThem() = runBlocking {
        val core = core()
        val tabs = core.tabs()
        tabs.apply(open("https://example.com/a"), now)
        tabs.apply(open("https://example.com/b"), now)
        tabs.apply(open("https://example.com/a"), now)
        val duplicates = tabs.duplicateTabIds(emptyList())
        assertEquals(1, duplicates.size)
        assertEquals("Close Duplicate Tabs (1)", DeckMenuWords.closeDuplicates(duplicates.size))
        tabs.closeDuplicateTabs(emptyList(), now)
        assertEquals(2, tabs.snapshot().open.size)
        assertTrue(tabs.duplicateTabIds(emptyList()).isEmpty())
        val closed = tabs.recentlyClosed(25u)
        assertTrue(closed.any { it.id == duplicates.single() })
        val change = tabs.reopenClosedTab(duplicates.single(), now)
        assertTrue(change.reopenedIds.contains(duplicates.single()))
        assertEquals(3, tabs.snapshot().open.size)
    }
}
