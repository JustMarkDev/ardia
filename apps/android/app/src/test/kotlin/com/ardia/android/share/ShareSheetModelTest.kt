package com.ardia.android.share

import com.ardia.android.system.IncomingLinks
import com.ardia.android.system.LinkAction
import com.ardia.android.system.LinkSource
import com.ardia.android.system.LinkState
import com.ardia.android.system.SystemDevice
import com.ardia.android.system.SystemPhoneSpace
import com.ardia.android.system.SystemShareSpace
import com.ardia.android.system.SystemSnapshot
import com.ardia.appmodel.SystemLink
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.UnconfinedTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

@OptIn(ExperimentalCoroutinesApi::class)
class ShareSheetModelTest {
    private val studio = SystemDevice("mac-1", "Studio", SystemDevice.MAC)
    private val laptop = SystemDevice("mac-2", "Laptop", SystemDevice.MAC)
    private val pixel = SystemDevice("phone-1", "Pixel", SystemDevice.PHONE)
    private val snapshot = SystemSnapshot(
        isSyncEnabled = true,
        sendTargets = listOf(studio),
        selectedSpaceId = "work",
        shareSpaces = listOf(
            SystemShareSpace("work", "Work", listOf(studio)),
            SystemShareSpace("home", "Home", listOf(laptop, pixel)),
            SystemShareSpace("phones", "Phones", listOf(pixel)),
        ),
        phoneSpaces = listOf(SystemPhoneSpace("work", "Work"), SystemPhoneSpace("home", "Home")),
    )

    private class Calls {
        val opened = ArrayList<Pair<String, String>>()
        val sent = ArrayList<Triple<String?, String, String?>>()
        var finished = 0
    }

    private fun model(
        page: SharedPage,
        snap: SystemSnapshot = snapshot,
        scope: TestScope = TestScope(UnconfinedTestDispatcher()),
        calls: Calls = Calls(),
        opens: Boolean = true,
    ) = ShareSheetModel(
        initialPage = page,
        snapshot = snap,
        scope = scope,
        open = { true },
        send = { shared, device, space ->
            calls.sent.add(Triple(shared.url, device.id, space))
            true
        },
        finish = { calls.finished++ },
        cancel = {},
        openInSpace = { url, space ->
            calls.opened.add(url to space)
            opens
        },
    )

    @Test
    fun allLinksFindsEveryDistinctWebLinkWithoutTrailingPunctuation() {
        val text = "Read https://a.example/one, then (https://b.example/two). Again https://a.example/one! ftp://x.example http://c.example/q?x=1"
        assertEquals(listOf("https://a.example/one", "https://b.example/two", "http://c.example/q?x=1"), SharedPage.allLinks(text))
        assertEquals(emptyList<String>(), SharedPage.allLinks(null))
        assertEquals(emptyList<String>(), SharedPage.allLinks("no links here"))
        val many = (1..30).joinToString(" ") { "https://site$it.example/" }
        assertEquals(SharedPage.MOST_LINKS, SharedPage.allLinks(many).size)
        assertEquals("https://a.example/one", SharedPage.firstLink(text))
    }

    @Test
    fun aSingleLinkShowsNoPicker() {
        assertEquals(emptyList<String>(), model(SharedPage.from("https://only.example/", null)).links)
    }

    @Test
    fun choosingALinkChangesWhatOpensAndSends() {
        val calls = Calls()
        val share = model(SharedPage.from("Compare https://a.example/ and https://b.example/", null), calls = calls)
        assertEquals(listOf("https://a.example/", "https://b.example/"), share.links)
        assertEquals("https://a.example/", share.page.url)
        share.chooseLink("https://b.example/")
        assertEquals("https://b.example/", share.page.url)
        assertEquals("b.example", share.page.displayTitle)
        share.chooseLink("https://evil.example/")
        assertEquals("https://b.example/", share.page.url)
        share.send(studio)
        assertEquals(Triple("https://b.example/", "mac-1", "work"), calls.sent.single())
    }

    @Test
    fun addToPhoneSpaceOpensTheChosenSpaceAndFinishes() {
        val calls = Calls()
        val share = model(SharedPage.from("https://a.example/", "A"), calls = calls)
        assertEquals(listOf("work", "home"), share.phoneSpaces.map { it.id })
        share.addToPhoneSpace("nowhere")
        assertTrue(calls.opened.isEmpty())
        share.addToPhoneSpace("home")
        assertEquals("https://a.example/" to "home", calls.opened.single())
        assertEquals(1, calls.finished)
    }

    @Test
    fun addToPhoneSpaceReportsWhenArdiaCannotOpen() {
        val scope = TestScope(UnconfinedTestDispatcher())
        val calls = Calls()
        val share = model(SharedPage.from("https://a.example/", "A"), scope = scope, calls = calls, opens = false)
        share.addToPhoneSpace("home")
        assertEquals(ShareSheetModel.Phase.Done(ShareSheetModel.Message.CouldNotOpen, false), share.phase)
        scope.advanceUntilIdle()
        assertEquals(1, calls.finished)
    }

    @Test
    fun phoneSpacesNeedSyncAWebPageAndMoreThanOneSpace() {
        assertEquals(emptyList<SystemPhoneSpace>(), model(SharedPage.from("just words", null)).phoneSpaces)
        assertEquals(emptyList<SystemPhoneSpace>(), model(SharedPage.from("https://a.example/", null), snapshot.copy(isSyncEnabled = false)).phoneSpaces)
        assertEquals(emptyList<SystemPhoneSpace>(), model(SharedPage.from("https://a.example/", null), snapshot.copy(phoneSpaces = listOf(SystemPhoneSpace("work", "Work")))).phoneSpaces)
    }

    @Test
    fun macSpaceSelectionPicksTargetsAcrossMacs() {
        val calls = Calls()
        val share = model(SharedPage.from("https://a.example/", null), calls = calls)
        assertEquals("work", share.selectedSpaceId)
        assertEquals("Work", share.selectedSpaceName)
        assertEquals(listOf("work", "home"), share.macSpaces.map { it.id })
        assertEquals(listOf(studio), share.sendTargets)
        share.selectSpace("home")
        assertEquals(listOf(laptop, pixel), share.sendTargets)
        share.selectSpace("missing")
        assertEquals("home", share.selectedSpaceId)
        share.send(laptop)
        assertEquals(Triple("https://a.example/", "mac-2", "home"), calls.sent.single())
    }

    @Test
    fun aStaleSelectedSpaceFallsBackToTheFirstSpace() {
        val share = model(SharedPage.from("https://a.example/", null), snapshot.copy(selectedSpaceId = "gone"))
        assertEquals("work", share.selectedSpaceId)
        assertNull(model(SharedPage.from("https://a.example/", null), snapshot.copy(selectedSpaceId = null, shareSpaces = emptyList())).selectedSpaceId)
    }

    @Test
    fun phoneSpaceTargetsResolveAgainstKnownSpaces() {
        val known = listOf("work" to "Work", "home" to "Home")
        assertEquals(PhoneSpaceTarget.Shown, PhoneSpaceTarget.resolve("work", known, "work", "home"))
        assertEquals(PhoneSpaceTarget.Shown, PhoneSpaceTarget.resolve("home", known, null, "home"))
        assertEquals(PhoneSpaceTarget.Other("home", "Home"), PhoneSpaceTarget.resolve("home", known, "work", "work"))
        assertEquals(PhoneSpaceTarget.Unknown, PhoneSpaceTarget.resolve("gone", known, "work", "work"))
        assertEquals("Added to Home", PhoneSpaces.addedTo("Home"))
        assertEquals("Added to Space", PhoneSpaces.addedTo(" "))
    }

    @Test
    fun onlyTrustedLinksCarryACleanSpace() {
        val state = LinkState(syncOffered = true, syncEnabled = true, incognitoShown = false, isOpenTab = { false })
        assertEquals(
            LinkAction.OpenUrl("https://a.example/", LinkSource.Extension, "home"),
            IncomingLinks.actionFor(SystemLink.Open("https://a.example/"), LinkSource.Extension, state, "home"),
        )
        assertEquals(
            LinkAction.OpenUrl("https://a.example/", LinkSource.Web, null),
            IncomingLinks.actionFor(SystemLink.Open("https://a.example/"), LinkSource.Web, state, "home"),
        )
        assertNull(IncomingLinks.spaceFor(LinkSource.Extension, "bad id/"))
        assertNull(IncomingLinks.spaceFor(LinkSource.Extension, "x".repeat(129)))
        assertEquals("ok-1_A", IncomingLinks.spaceFor(LinkSource.Shortcut, "ok-1_A"))
    }

    @Test
    fun snapshotsKeepPhoneSpacesThroughJson() {
        val restored = SystemSnapshot.fromJson(snapshot.toJson())
        assertEquals(snapshot.phoneSpaces, restored?.phoneSpaces)
        val older = SystemSnapshot.fromJson("{\"version\":1,\"isSyncEnabled\":true}")
        assertEquals(emptyList<SystemPhoneSpace>(), older?.phoneSpaces)
    }

    @Test
    fun linksAreShownWithoutSchemeAndClamped() {
        assertEquals("example.com/a", ShareLinks.shown("https://www.example.com/a/"))
        assertEquals(80, ShareLinks.shown("https://example.com/" + "x".repeat(200)).length)
    }
}
