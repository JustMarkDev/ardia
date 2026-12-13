package com.ardia.android.system

import com.ardia.android.share.SharedPage
import com.ardia.appmodel.SystemLink
import org.junit.Assert.assertEquals
import org.junit.Test

class IncomingLinksTest {
    private val state = LinkState(syncOffered = true, syncEnabled = true, incognitoShown = false, isOpenTab = { it == "tab-1" })

    @Test
    fun webLinksFromOtherAppsOpenAsFromAnotherApp() {
        val source = IncomingLinks.sourceOf("https", signed = false, declared = "extension", fromShortcut = false)
        assertEquals(LinkSource.Web, source)
        assertEquals(LinkAction.OpenUrl("https://example.com", LinkSource.Web), IncomingLinks.actionFor(SystemLink.Open(" https://example.com "), source, state))
        assertEquals(true, source.fromAnotherApp)
    }

    @Test
    fun signedWebLinksFromTheShareSheetStayInArdia() {
        val source = IncomingLinks.sourceOf("https", signed = true, declared = "extension", fromShortcut = false)
        assertEquals(LinkSource.Extension, source)
        assertEquals(false, source.fromAnotherApp)
    }

    @Test
    fun unsignedArdiaLinksOnlyOpenTheSearchField() {
        val source = IncomingLinks.sourceOf("ardia", signed = false, declared = "shortcut", fromShortcut = false)
        assertEquals(LinkSource.System, source)
        assertEquals(LinkAction.Tray("weather"), IncomingLinks.actionFor(SystemLink.Search("weather"), source, state))
        assertEquals(LinkAction.Tray(""), IncomingLinks.actionFor(SystemLink.VoiceSearch, source, state))
        assertEquals(LinkAction.Tray("", incognito = false), IncomingLinks.actionFor(SystemLink.Incognito, source, state))
    }

    @Test
    fun signedArdiaLinksActRightAway() {
        val source = IncomingLinks.sourceOf("ardia", signed = true, declared = null, fromShortcut = false)
        assertEquals(LinkSource.Extension, source)
        assertEquals(LinkAction.SearchNow("weather"), IncomingLinks.actionFor(SystemLink.Search(" weather "), source, state))
        assertEquals(LinkAction.Voice, IncomingLinks.actionFor(SystemLink.VoiceSearch, source, state))
        assertEquals(LinkAction.Tray("", incognito = true), IncomingLinks.actionFor(SystemLink.Incognito, source, state))
        assertEquals(LinkAction.Tray(""), IncomingLinks.actionFor(SystemLink.Search(null), source, state))
    }

    @Test
    fun launcherShortcutsAreTrusted() {
        assertEquals(LinkSource.Shortcut, IncomingLinks.sourceOf("ardia", signed = false, declared = null, fromShortcut = true))
        assertEquals(LinkSource.Shortcut, IncomingLinks.sourceOf("ardia", signed = true, declared = "shortcut", fromShortcut = false))
    }

    @Test
    fun ardiaOpenLinksOnlyOpenWebPages() {
        val source = LinkSource.System
        assertEquals(LinkAction.None, IncomingLinks.actionFor(SystemLink.Open("javascript:alert(1)"), source, state))
        assertEquals(LinkAction.None, IncomingLinks.actionFor(SystemLink.Open("https://example.com/" + "a".repeat(IncomingLinks.LONGEST_LINK)), source, state))
    }

    @Test
    fun macTabsFollowTheSyncGate() {
        val source = LinkSource.System
        assertEquals(LinkAction.Spaces, IncomingLinks.actionFor(SystemLink.MacTabs, source, state))
        assertEquals(LinkAction.SyncSettings, IncomingLinks.actionFor(SystemLink.MacTabs, source, state.copy(syncEnabled = false)))
        assertEquals(LinkAction.None, IncomingLinks.actionFor(SystemLink.MacTabs, source, state.copy(syncOffered = false)))
    }

    @Test
    fun tabLinksNeverRevealTabsFromIncognitoUnlessArdiaSentThem() {
        assertEquals(LinkAction.ShowTab("tab-1"), IncomingLinks.actionFor(SystemLink.Tab("tab-1"), LinkSource.System, state))
        assertEquals(LinkAction.None, IncomingLinks.actionFor(SystemLink.Tab("tab-1"), LinkSource.System, state.copy(incognitoShown = true)))
        assertEquals(LinkAction.ShowTab("tab-1"), IncomingLinks.actionFor(SystemLink.Tab("tab-1"), LinkSource.Extension, state.copy(incognitoShown = true)))
        assertEquals(LinkAction.None, IncomingLinks.actionFor(SystemLink.Tab("tab-2"), LinkSource.Extension, state))
        assertEquals(LinkAction.None, IncomingLinks.actionFor(SystemLink.Tab("../tab"), LinkSource.Extension, state))
    }

    @Test
    fun longSearchesAreClampedWithoutSplittingCharacters() {
        val query = "a".repeat(2047) + "😀"
        val action = IncomingLinks.actionFor(SystemLink.Search(query), LinkSource.Extension, state) as LinkAction.SearchNow
        assertEquals("a".repeat(2047), action.query)
    }

    @Test
    fun appLinksStayInArdiaUntilThePersonChoosesApps() {
        assertEquals(AppLinks.IN_ARDIA, AppLinks.choice("app", explicit = false))
        assertEquals(AppLinks.IN_APP, AppLinks.choice("app", explicit = true))
        assertEquals(AppLinks.IN_ARDIA, AppLinks.choice("ardia", explicit = true))
        assertEquals(AppLinks.IN_ARDIA, AppLinks.choice(null, explicit = false))
    }

    @Test
    fun sharedLinksPreserveBalancedParentheses() {
        assertEquals(
            "https://en.wikipedia.org/wiki/Function_(mathematics)",
            SharedPage.firstLink("https://en.wikipedia.org/wiki/Function_(mathematics)"),
        )
        assertEquals(
            "https://example.com",
            SharedPage.firstLink("(https://example.com)"),
        )
        assertEquals(
            "https://en.wikipedia.org/wiki/Function_(mathematics)",
            SharedPage.firstLink("See (https://en.wikipedia.org/wiki/Function_(mathematics))."),
        )
    }
}
