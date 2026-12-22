package com.ardia.android.browse

import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.OpenRequest
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabGroup
import com.ardia.mobile.TabOrigin
import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class TabGroupLayoutTest {
    @get:Rule
    val folder = TemporaryFolder()

    private fun config(dir: File) = CoreConfig(
        dataDir = File(dir, "core").absolutePath,
        appGroupDir = File(dir, "group").apply { mkdirs() }.absolutePath,
        legacyExpoDb = null,
        workerThreads = 2u,
        checkIntegrity = true,
    )

    private fun open(url: String) =
        TabAction.Open(OpenRequest(url = url, title = null, origin = TabOrigin.TYPED, isPrivate = false, after = null, selecting = true, spaceId = null, received = null, pinnedKey = null))

    @Test
    fun groupsGatherAtTheFirstMemberAndCollapsedOnesHideUntilSearched() = runBlocking {
        val core = Core.open(config(folder.root))
        val tabs = core.tabs()
        val ids = listOf("https://github.com/a", "https://news.example/b", "https://gist.github.com/c", "https://news.example/d")
            .mapIndexed { index, url -> checkNotNull(tabs.apply(open(url), index.toLong()).opened).id }
        val open = tabs.snapshot().open
        val group = TabGroup(id = "g", name = "News", collapsed = false, isPrivate = false, tabIds = listOf(ids[3], ids[1]))
        val slots = TabGroupLayout.arranged(open, listOf(group))
        assertEquals(listOf(ids[0], ids[1], ids[3], ids[2]), slots.map { it.tab.id })
        assertEquals(listOf(false, true, false, false), slots.map { it.startsGroup })
        assertEquals(listOf(ids[0], ids[2], ids[1], ids[3]), TabGroupLayout.deck(open, listOf(group), "", atLastMember = true).map { it.tab.id })
        val order = StackOrder()
        assertEquals(ids, order.arrange(1, open, emptyList()).map { it.id })
        assertEquals(listOf(ids[0], ids[2], ids[1], ids[3]), order.arrange(1, open, listOf(group)).map { it.id })
        val left = open.filter { it.id != ids[3] }.reversed()
        val leftGroup = group.copy(tabIds = listOf(ids[1]))
        assertEquals(listOf(ids[0], ids[2], ids[1]), order.arrange(1, left, listOf(leftGroup)).map { it.id })
        assertEquals(listOf(ids[2], ids[1], ids[0]), order.arrange(2, left, listOf(leftGroup)).map { it.id })
        val collapsed = group.copy(collapsed = true)
        assertEquals(listOf(ids[0], ids[2]), TabGroupLayout.deck(open, listOf(collapsed), "").map { it.tab.id })
        assertEquals(listOf(ids[1], ids[3]), TabGroupLayout.deck(open, listOf(collapsed), "news").map { it.tab.id })
        assertEquals("Github", TabGroupLayout.suggestedName("www.github.com"))
        assertEquals("Bbc", TabGroupLayout.suggestedName("news.bbc.co.uk"))
    }

    @Test
    fun tidyGroupsBySiteThroughTheCoreWithoutClosingTabs() = runBlocking {
        val core = Core.open(config(folder.root))
        val tabs = core.tabs()
        val groups = core.tabGroups()
        val ids = listOf("https://github.com/a", "https://github.org/b", "https://www.github.com/c", "https://gist.github.com/d")
            .mapIndexed { index, url -> checkNotNull(tabs.apply(open(url), index.toLong()).opened).id }
        val before = TabGroupLayout.scoped(groups.list(), ids)
        val outcome = groups.tidy(ids, 10L)
        assertEquals(1u, outcome.created)
        val after = TabGroupLayout.scoped(groups.list(), ids)
        val tidied = TabGroupLayout.newlyGrouped(before, after)
        assertEquals(listOf(ids[0], ids[2]), tidied.keys.toList())
        assertEquals("Github", after.single().name)
        assertTrue(groups.removeTabs(listOf(ids[0], ids[2])))
        assertTrue(groups.list().isEmpty())
        assertEquals(4, tabs.snapshot().open.size)
    }

    @Test
    fun undoingTidyLeavesTabsMovedToAnotherGroupAfterwards() {
        val tidied = mapOf("a" to "tidy", "b" to "tidy", "c" to "tidy")
        val now = listOf(
            TabGroup(id = "tidy", name = "Github", collapsed = false, isPrivate = false, tabIds = listOf("b")),
            TabGroup(id = "mine", name = "Mine", collapsed = false, isPrivate = false, tabIds = listOf("a")),
        )
        assertEquals(listOf("b"), TabGroupLayout.stillTidied(now, tidied))
    }
}
