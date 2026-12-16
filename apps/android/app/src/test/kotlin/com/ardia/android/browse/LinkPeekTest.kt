package com.ardia.android.browse

import com.ardia.browser.PressTarget
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test

class LinkPeekTest {
    @Test
    fun linksAndLinkedImagesOfferPeek() {
        assertEquals("https://example.com/a", LinkPeek.peekableLink(PressTarget.Link("https://example.com/a", "A"), inPeek = false))
        assertEquals("http://example.com/b", LinkPeek.peekableLink(PressTarget.Image("https://example.com/i.png", "http://example.com/b"), inPeek = false))
        assertEquals("HTTPS://Example.com", LinkPeek.peekableLink(PressTarget.Link("HTTPS://Example.com", null), inPeek = false))
    }

    @Test
    fun unlinkedImagesAndNonWebLinksDoNotOfferPeek() {
        assertNull(LinkPeek.peekableLink(PressTarget.Image("https://example.com/i.png", null), inPeek = false))
        assertNull(LinkPeek.peekableLink(PressTarget.Link("mailto:someone@example.com", null), inPeek = false))
        assertNull(LinkPeek.peekableLink(PressTarget.Link("javascript:void(0)", null), inPeek = false))
        assertNull(LinkPeek.peekableLink(PressTarget.Link("example.com/no-scheme", null), inPeek = false))
    }

    @Test
    fun aPeekNeverOffersAnotherPeek() {
        assertNull(LinkPeek.peekableLink(PressTarget.Link("https://example.com/a", "A"), inPeek = true))
        assertNull(LinkPeek.peekableLink(PressTarget.Image("https://example.com/i.png", "https://example.com/b"), inPeek = true))
    }

    @Test
    fun peeksOpenOnlyOverTheSelectedTabWhileBrowsing() {
        assertTrue(LinkPeek.opens("tab-1", "tab-1", browsing = true))
        assertFalse(LinkPeek.opens("tab-1", "tab-2", browsing = true))
        assertFalse(LinkPeek.opens("tab-1", "tab-1", browsing = false))
        assertFalse(LinkPeek.opens("${LinkPeek.ID_PREFIX}x", "${LinkPeek.ID_PREFIX}x", browsing = true))
    }

    @Test
    fun peekClosesWhenItsSourceTabIsClosedOrAnotherTabIsSelectedOrBrowsingEnds() {
        val tabs = setOf("tab-1", "tab-2")
        assertTrue(LinkPeek.keepsOpen("tab-1", "tab-1", tabs, browsing = true))
        assertFalse(LinkPeek.keepsOpen("tab-1", "tab-2", tabs, browsing = true))
        assertFalse(LinkPeek.keepsOpen("tab-1", "tab-1", setOf("tab-2"), browsing = true))
        assertFalse(LinkPeek.keepsOpen("tab-1", "tab-1", tabs, browsing = false))
        assertFalse(LinkPeek.keepsOpen("tab-1", null, tabs, browsing = true))
        assertTrue(LinkPeek.keepsOpenOnShow("tab-1", "tab-1"))
        assertFalse(LinkPeek.keepsOpenOnShow("tab-1", "tab-2"))
    }

    @Test
    fun promotedTabKeepsThePeekPrivacyAndSitsAfterItsSource() {
        val incognito = LinkPeek.promotion("https://example.com/a", "tab-1", isPrivate = true, pageUrl = "https://example.com/b", pageTitle = "  B  ")
        assertEquals(PeekPromotion("https://example.com/b", "B", isPrivate = true, after = "tab-1"), incognito)
        val normal = LinkPeek.promotion("https://example.com/a", "tab-2", isPrivate = false, pageUrl = null, pageTitle = "")
        assertEquals(PeekPromotion("https://example.com/a", null, isPrivate = false, after = "tab-2"), normal)
        assertEquals("https://example.com/a", LinkPeek.promotion("https://example.com/a", "t", false, " ", null).url)
    }

    @Test
    fun popupsFromAPeekOpenBesideItsSourceTab() {
        val peekId = "${LinkPeek.ID_PREFIX}1"
        assertTrue(LinkPeek.isPeekId(peekId))
        assertFalse(LinkPeek.isPeekId("tab-1"))
        assertEquals("tab-1", LinkPeek.popupParent(peekId, "tab-1"))
        assertEquals(peekId, LinkPeek.popupParent(peekId, null))
        assertEquals("tab-3", LinkPeek.popupParent("tab-3", "tab-1"))
    }

    @Test
    fun theDismissedPeekOutlivesItsExitAnimation() {
        assertTrue(LinkPeek.LINGER_MILLIS > com.ardia.android.ui.PeekMotion.EXIT_MILLIS)
    }
}
