package com.ardia.android.core

import com.ardia.android.theme.SyncedLook
import com.ardia.android.theme.appearanceOf
import com.ardia.android.theme.appliedDark
import com.ardia.android.theme.materialYouOn
import com.ardia.android.theme.ownThemeAt
import com.ardia.android.ui.InterfaceStyleChange
import com.ardia.android.ui.androidInterfaceStyleChange
import com.ardia.mobile.Bookmark
import com.ardia.mobile.BookmarkKind
import com.ardia.mobile.Core
import com.ardia.mobile.CoreConfig
import com.ardia.mobile.CoreEvent
import com.ardia.mobile.DownloadRecord
import com.ardia.mobile.DownloadState
import com.ardia.mobile.InputKind
import com.ardia.mobile.NavigationCommit
import com.ardia.mobile.OpenRequest
import com.ardia.mobile.RemoteSuggestions
import com.ardia.mobile.SearchConfig
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.SuggestOptions
import com.ardia.mobile.Suggestion
import com.ardia.mobile.TabAction
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.TabPatch
import com.ardia.mobile.ThemeEdit
import com.ardia.mobile.Transition
import com.ardia.mobile.editTheme
import com.ardia.mobile.startingTheme
import com.ardia.mobile.withPresetTheme
import kotlinx.coroutines.runBlocking
import kotlinx.coroutines.withTimeout
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Rule
import org.junit.Test
import org.junit.rules.TemporaryFolder
import java.io.File

class CoreFlowTest {
    @get:Rule
    val folder = TemporaryFolder()

    private val now get() = System.currentTimeMillis()

    private fun config(dir: File) = CoreConfig(
        dataDir = File(dir, "core").absolutePath,
        appGroupDir = File(dir, "group").apply { mkdirs() }.absolutePath,
        legacyExpoDb = null,
        workerThreads = 2u,
        checkIntegrity = true,
    )

    private fun open(url: String, isPrivate: Boolean = false, after: String? = null) = TabAction.Open(
        OpenRequest(url = url, title = null, origin = TabOrigin.TYPED, isPrivate = isPrivate, after = after, selecting = true, spaceId = null, received = null, pinnedKey = null),
    )

    private fun commit(tabId: String, navigation: ULong, url: String, title: String, transition: Transition = Transition.TYPED) =
        NavigationCommit(tabId, navigation, url, title, null, transition, canGoBack = navigation > 1u, canGoForward = false, committedMs = now)

    @Test
    fun openingNavigatingAndSuggesting() = runBlocking {
        val core = Core.open(config(folder.root))
        val tabs = core.tabs()
        val tab = checkNotNull(tabs.apply(open("https://example.com/"), now).opened)
        assertEquals(tab.id, tabs.snapshot().selectedId)
        val first = tabs.commitNavigation(commit(tab.id, 1u, "https://example.com/docs", "Example Docs"))
        assertNotNull(first.visitId)
        assertTrue(first.tabChanged)
        tabs.commitNavigation(commit(tab.id, 1u, "https://example.com/docs", "Example Documentation", Transition.OTHER))
        val days = core.history().days(null, "", 50u, 0)
        val visits = days.days.flatMap { it.visits }
        assertEquals(1, visits.size)
        assertEquals("Example Documentation", visits.single().title)
        assertEquals("https://example.com/docs", tabs.snapshot().open.single().url)

        val omnibox = core.omnibox()
        omnibox.configure(SearchConfig(engineId = "google", customEngines = emptyList(), websiteFirst = true, switchToOpenTab = true))
        assertTrue(omnibox.classify("example.com") is InputKind.Url)
        assertTrue(omnibox.classify("why is the sky blue") is InputKind.Search)
        assertTrue(omnibox.resolve("sky blue").contains("google."))
        val options = SuggestOptions(8u, now, null, null, false, RemoteSuggestions(emptyList(), emptyList()))
        val result = omnibox.suggest("exam", options, null)
        assertTrue(result.items.any { it is Suggestion.Page && it.url.startsWith("https://example.com") })
        val warm = checkNotNull(omnibox.suggestWarm("exam", options))
        assertEquals(result, warm)
        assertTrue(omnibox.engines().any { it.id == "duckduckgo" })
        omnibox.configure(SearchConfig(engineId = "duckduckgo", customEngines = emptyList(), websiteFirst = true, switchToOpenTab = true))
        assertTrue(omnibox.resolve("sky blue").contains("duckduckgo"))
        val asked = checkNotNull(omnibox.remoteRequest("sky"))
        omnibox.remoteAnswered(asked, 429u)
        assertNull(omnibox.remoteRequest("skye"))
    }

    @Test
    fun tabsSettingsAndPageStateSurviveReopening() = runBlocking {
        val first = Core.open(config(folder.root))
        val tabs = first.tabs()
        val a = checkNotNull(tabs.apply(open("https://a.example/"), now).opened)
        val b = checkNotNull(tabs.apply(open("https://b.example/", after = a.id), now).opened)
        tabs.apply(TabAction.Update(b.id, TabPatch(url = null, title = "Bee", faviconUrl = null, themeColor = "#336699", snapshotFile = "${b.id}.webp", pinnedKey = null)), now)
        tabs.apply(TabAction.Select(a.id), now)
        tabs.saveState(a.id, byteArrayOf(1, 2, 3, 4))
        first.settings().set(SettingKey.SEARCH_ENGINE, SettingValue.Text("duckduckgo"))
        first.settings().set(SettingKey.COLLAPSE_BOTTOM_BAR, SettingValue.Bool(false))
        first.settings().set(SettingKey.COLOR, SettingValue.Text("blue"))
        first.checkpoint()

        val second = Core.open(config(folder.root))
        val snapshot = second.tabs().snapshot()
        assertEquals(listOf(a.id, b.id), second.tabs().deckOrder().map { it.id })
        assertEquals(listOf(b.id, a.id), second.tabs().stackOrder().map { it.id })
        assertEquals(listOf(a.id, b.id), snapshot.open.sortedBy { it.position }.map { it.id })
        assertEquals(a.id, snapshot.selectedId)
        val restoredB = snapshot.open.first { it.id == b.id }
        assertEquals("Bee", restoredB.title)
        assertEquals("#336699", restoredB.themeColor)
        assertEquals("${b.id}.webp", restoredB.snapshotFile)
        assertEquals(listOf<Byte>(1, 2, 3, 4), second.tabs().loadState(a.id)?.toList())
        assertEquals(SettingValue.Text("duckduckgo"), second.settings().get(SettingKey.SEARCH_ENGINE))
        assertEquals(SettingValue.Bool(false), second.settings().get(SettingKey.COLLAPSE_BOTTOM_BAR))
        assertEquals(SettingValue.Text("blue"), second.settings().get(SettingKey.COLOR))
    }

    @Test
    fun interfaceStyleAndThemeChoicesFollowExpoAndSurviveReopening() = runBlocking {
        val appearance = listOf(SettingKey.MATERIAL_YOU, SettingKey.INTERFACE_STYLE)
        val first = Core.open(config(folder.root))
        val settings = first.settings()
        assertTrue(materialYouOn(appearance.associateWith { settings.get(it) }))
        settings.set(SettingKey.MATERIAL_YOU, SettingValue.Bool(false))
        assertTrue(materialYouOn(appearance.associateWith { settings.get(it) }))
        val classic = checkNotNull(androidInterfaceStyleChange(material = true, interfaceStyle = "glass", choice = "classic"))
        assertEquals(InterfaceStyleChange(interfaceStyle = "classic", materialYou = false), classic)
        settings.set(SettingKey.INTERFACE_STYLE, SettingValue.Text(checkNotNull(classic.interfaceStyle)))
        assertNull(androidInterfaceStyleChange(material = false, interfaceStyle = "classic", choice = "classic"))
        val edited = checkNotNull(editTheme(checkNotNull(startingTheme("#4691C3", false)).json, ThemeEdit.AddStop, false))
        settings.set(SettingKey.PRESET_THEMES, SettingValue.Text(checkNotNull(withPresetTheme(null, "blue", edited.json))))
        settings.set(SettingKey.COLOR, SettingValue.Text("blue"))
        first.checkpoint()

        val second = Core.open(config(folder.root)).settings()
        val values = (appearance + listOf(SettingKey.COLOR, SettingKey.PRESET_THEMES, SettingKey.CUSTOM_THEME)).associateWith { second.get(it) }
        val reopened = appearanceOf(values)
        assertEquals(false, reopened.material)
        assertEquals(3, reopened.ownThemeAt(appDark = false)?.stops?.size)
        assertEquals(InterfaceStyleChange(materialYou = true), androidInterfaceStyleChange(material = false, interfaceStyle = "classic", choice = "material"))
        second.set(SettingKey.MATERIAL_YOU, SettingValue.Bool(true))
        val material = appearanceOf(values + (SettingKey.MATERIAL_YOU to second.get(SettingKey.MATERIAL_YOU)))
        assertTrue(material.material)
        assertNull(material.ownThemeAt(appDark = false))
        val forcedDark = checkNotNull(editTheme(edited.json, ThemeEdit.Mode("dark"), false))
        val custom = reopened.copy(color = "custom", customTheme = forcedDark.json, scheme = "light")
        assertTrue(custom.appliedDark(synced = null, systemDark = false))
        val following = reopened.copy(color = null, scheme = "matchMac")
        assertTrue(following.appliedDark(SyncedLook(space = null, macAppearance = "dark"), systemDark = false))
        assertEquals(false, following.appliedDark(synced = null, systemDark = false))
    }

    @Test
    fun archiveRestoreCloseAndReopen() = runBlocking {
        val core = Core.open(config(folder.root))
        val tabs = core.tabs()
        val a = checkNotNull(tabs.apply(open("https://a.example/"), now).opened)
        val b = checkNotNull(tabs.apply(open("https://b.example/"), now).opened)
        tabs.apply(TabAction.Archive(listOf(a.id), true), now)
        assertEquals(1uL, tabs.snapshot().archivedCount)
        val archived = tabs.archivePage(null, "", null, 100u)
        assertEquals(listOf(a.id), archived.map { it.id })
        tabs.apply(TabAction.RestoreArchived(a.id), now)
        assertTrue(tabs.snapshot().open.any { it.id == a.id })
        assertEquals(0uL, tabs.snapshot().archivedCount)
        tabs.apply(TabAction.Close(b.id), now)
        assertTrue(tabs.snapshot().canReopen)
        val reopened = tabs.apply(TabAction.ReopenLastClosed, now)
        assertTrue(reopened.reopenedIds.isNotEmpty())
        assertEquals(2, tabs.snapshot().open.size)
        tabs.apply(TabAction.CloseAll, now)
        assertTrue(tabs.snapshot().open.isEmpty())
        assertNull(tabs.snapshot().selectedId)
    }

    @Test
    fun privateTabsKeepNoHistory() = runBlocking {
        val core = Core.open(config(folder.root))
        val tabs = core.tabs()
        val hidden = checkNotNull(tabs.apply(open("https://secret.example/", isPrivate = true), now).opened)
        assertTrue(hidden.isPrivate)
        assertEquals(listOf(hidden.id), tabs.snapshot().privates.map { it.id })
        val outcome = tabs.commitNavigation(commit(hidden.id, 1u, "https://secret.example/inbox", "Inbox"))
        assertNull(outcome.visitId)
        assertTrue(core.history().days(null, "", 50u, 0).days.isEmpty())
        tabs.apply(TabAction.CloseAllPrivate, now)
        assertTrue(tabs.snapshot().privates.isEmpty())
    }

    @Test
    fun bookmarksDownloadsAndEvents() = runBlocking {
        val core = Core.open(config(folder.root))
        val events = core.events()
        val added = core.bookmarks().add("https://read.example/later", "Read Later", null)
        assertEquals(1u, added.report?.waiting)
        assertEquals(0u, added.report?.delivered)
        core.bookmarks().replaceSpace(
            null,
            listOf(
                Bookmark("f1", null, null, BookmarkKind.FOLDER, "Reading", null, 0.0, now),
                Bookmark("b1", "f1", null, BookmarkKind.BOOKMARK, "Read Later", "https://read.example/later", 0.0, now),
            ),
        )
        assertEquals(listOf("f1"), core.bookmarks().children(null, null).map { it.id })
        assertEquals(listOf("https://read.example/later"), core.bookmarks().children(null, "f1").map { it.url })
        val found = core.bookmarks().search("Read", 20u, null)
        assertEquals(listOf("https://read.example/later"), found.filter { it.kind == BookmarkKind.BOOKMARK }.map { it.url })

        val record = DownloadRecord(
            id = "d1", sourceUrl = "https://files.example/a.pdf", fileName = "a.pdf", mimeType = "application/pdf",
            expectedBytes = 10, receivedBytes = 10, state = DownloadState.FINISHED, failure = null, startedMs = now, finishedMs = now,
        )
        core.downloads().put(record)
        assertEquals(listOf("a.pdf"), core.downloads().list(10u).map { it.fileName })
        core.downloads().remove(listOf("d1"))
        assertTrue(core.downloads().list(10u).isEmpty())

        core.tabs().apply(open("https://events.example/"), now)
        val seen = mutableListOf<CoreEvent>()
        withTimeout(5_000) {
            while (seen.none { it is CoreEvent.TabsChanged }) seen += events.next() ?: break
        }
        assertTrue(seen.any { it is CoreEvent.BookmarksChanged })
        assertTrue(seen.any { it is CoreEvent.TabsChanged })
    }
}
