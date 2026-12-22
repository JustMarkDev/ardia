package com.ardia.android.media

import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class MediaCardArtworkTest {
    private val sources = listOf(File("src/main/kotlin"), File("../../../packages/phone/android/src/main/java"))
        .flatMap { root -> root.walkTopDown().filter { it.extension == "kt" } }
        .associate { it.name to it.readText() }

    @Test
    fun everyMediaSessionLoadsArtworkThroughArdia() {
        val sessions = sources.values.flatMap { text -> text.lines().filter { "MediaSession.Builder(" in it } }
        assertTrue(sessions.isNotEmpty())
        for (line in sessions) assertTrue(line, ".setBitmapLoader(CacheBitmapLoader(artwork))" in line)
        assertEquals(emptyList<String>(), sources.filterValues { "DataSourceBitmapLoader" in it || "SimpleBitmapLoader" in it }.keys.toList())
    }

    @Test
    fun theCardUsesTheCheckedFetcher() {
        assertTrue("PageMediaArtwork { url -> PageMediaSessionHub.artwork(url) }" in sources.getValue("PageMediaSessionService.kt"))
        val playing = sources.getValue("NowPlaying.kt")
        assertTrue("private val artwork = HttpFaviconFetcher()" in playing)
        assertTrue("PageMediaSessionHub.artwork = { url -> artwork.fetch(url)" in playing)
    }
}
