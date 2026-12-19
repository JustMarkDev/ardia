package com.ardia.android.ui

import com.ardia.mobile.BookmarkRoot
import com.ardia.mobile.DeviceKind
import com.ardia.mobile.ViewBookmark
import com.ardia.mobile.ViewDeviceTabs
import com.ardia.mobile.ViewPinned
import com.ardia.mobile.ViewPinnedGroup
import com.ardia.mobile.ViewPinnedSection
import com.ardia.mobile.ViewPinnedTab
import com.ardia.mobile.ViewPinnedTile
import com.ardia.mobile.ViewProfile
import com.ardia.mobile.ViewTab
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class SyncedSpaceRowsTest {
    private fun tab(key: String) = ViewPinnedTab(key = key, title = key, url = "https://$key.example/", icon = null)

    private fun bookmark(key: String, children: List<ViewBookmark>? = null) =
        ViewBookmark(key = key, title = key, url = if (children == null) "https://$key.example/" else null, added = 0.0, root = BookmarkRoot.BAR, children = children)

    private fun profile(
        pinned: ViewPinned = ViewPinned(tiles = emptyList(), sections = emptyList()),
        bookmarks: List<ViewBookmark> = emptyList(),
        devices: List<ViewDeviceTabs> = emptyList(),
    ) = ViewProfile(
        syncId = "home", name = "Home", color = null, icon = null, isDefault = true, theme = null, sendTargets = emptyList(),
        deviceTabs = devices, pinned = pinned, bookmarks = bookmarks, history = emptyList(), loginsOwner = "home",
    )

    private val tree = profile(
        pinned = ViewPinned(
            tiles = listOf(ViewPinnedTile(tab = tab("tile"), folder = null)),
            sections = listOf(
                ViewPinnedSection.Tab(tab("loose")),
                ViewPinnedSection.Group(
                    ViewPinnedGroup(
                        key = "g", name = "Projects", icon = null, color = "blue",
                        items = listOf(
                            ViewPinnedSection.Tab(tab("deep")),
                            ViewPinnedSection.Group(ViewPinnedGroup(key = "g2", name = "Old", icon = null, color = null, items = listOf(ViewPinnedSection.Tab(tab("deeper"))))),
                        ),
                    ),
                ),
            ),
        ),
        bookmarks = listOf(bookmark("bar"), bookmark("folder", listOf(bookmark("inner"), bookmark("sub", listOf(bookmark("leaf")))))),
    )

    private fun shape(rows: List<SpaceRow>): List<String> = rows.map { row ->
        when (row) {
            is SpaceRow.Tiles -> "tiles:${row.tiles.size}"
            is SpaceRow.Link -> "link:${row.title}@${row.depth}"
            is SpaceRow.Group -> "group:${row.title}@${row.depth}:${row.isOpen}"
            is SpaceRow.Folder -> "folder:${row.title}@${row.depth}:${row.isOpen}"
            is SpaceRow.Header -> "header:${row.title}"
            is SpaceRow.ShowAll -> "more:${row.count}"
            is SpaceRow.Empty -> "empty:${row.name}"
        }
    }

    @Test
    fun closedGroupsAndFoldersHideWhatIsInside() {
        assertEquals(
            listOf("tiles:1", "link:loose@0", "group:Projects@0:false", "header:Bookmarks", "link:bar@0", "folder:folder@0:false"),
            shape(spaceRows(tree, SpaceOpen())),
        )
    }

    @Test
    fun openGroupsAndFoldersNestEveryLevel() {
        val open = SpaceOpen(open = setOf("group:g", "group:g2", "folder:folder", "folder:sub"))
        assertEquals(
            listOf(
                "tiles:1", "link:loose@0", "group:Projects@0:true", "link:deep@1", "group:Old@1:true", "link:deeper@2",
                "header:Bookmarks", "link:bar@0", "folder:folder@0:true", "link:inner@1", "folder:sub@1:true", "link:leaf@2",
            ),
            shape(spaceRows(tree, open)),
        )
        val deep = spaceRows(tree, open).filterIsInstance<SpaceRow.Link>().first { it.title == "deeper" }
        assertEquals("https://deeper.example/", deep.url)
        assertEquals("deeper", deep.pinnedKey)
    }

    @Test
    fun aNestedFolderStaysClosedWhileItsParentIsClosed() {
        val rows = shape(spaceRows(tree, SpaceOpen(open = setOf("folder:sub", "group:g2"))))
        assertTrue(rows.none { it.startsWith("link:leaf") || it.startsWith("link:deeper") })
    }

    @Test
    fun macTabsCollapseUntilShowAll() {
        val tabs = (0 until COLLAPSED_DEVICE_TABS + 2).map { ViewTab(url = "https://t$it.example/", title = "t$it") }
        val devices = listOf(ViewDeviceTabs(deviceId = "mac", deviceName = "MacBook Pro", kind = DeviceKind.MAC, tabs = tabs, lastSeen = null))
        val collapsed = shape(spaceRows(profile(devices = devices), SpaceOpen()))
        assertEquals(listOf("header:MacBook Pro") + (0 until COLLAPSED_DEVICE_TABS).map { "link:t$it@0" } + "more:${tabs.size}", collapsed)
        val expanded = shape(spaceRows(profile(devices = devices), SpaceOpen(expanded = setOf("mac"))))
        assertEquals(tabs.size + 1, expanded.size)
    }

    @Test
    fun anEmptySpaceSaysSo() {
        assertEquals(listOf("empty:Home"), shape(spaceRows(profile(), SpaceOpen())))
    }

    @Test
    fun groupColorsAcceptNamesAndHexOnly() {
        assertEquals("#007AFF", spaceGroupColor("Blue"))
        assertEquals("#A1B2C3", spaceGroupColor("#a1b2c3"))
        assertEquals(null, spaceGroupColor("#abc"))
        assertEquals(null, spaceGroupColor("url(x)"))
    }
}
