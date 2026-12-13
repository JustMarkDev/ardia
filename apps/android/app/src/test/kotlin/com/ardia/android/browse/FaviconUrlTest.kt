package com.ardia.android.browse

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class FaviconUrlTest {
    @Test
    fun webIconsAreKept() {
        assertEquals("https://example.org/favicon.ico", storableFaviconUrl("https://example.org/favicon.ico"))
        assertEquals("HTTP://example.org/a.png", storableFaviconUrl("HTTP://example.org/a.png"))
        assertEquals("http://a", storableFaviconUrl("http://a"))
    }

    @Test
    fun iconsTheCoreRefusesAreDropped() {
        listOf(
            null,
            "data:,",
            "data:image/png;base64,AAAA",
            "blob:https://example.org/1",
            "about:blank",
            "javascript:alert(1)",
            "http://",
            "http://é.example/a.ico",
            "https://example.org/a\u0000.ico",
            "https://example.org/\u202Eoci.a",
            "https://example.org/" + "a".repeat(32 * 1024),
        ).forEach { assertNull(it, storableFaviconUrl(it)) }
    }
}
