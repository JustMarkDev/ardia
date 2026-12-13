package com.ardia.android.ui

import com.ardia.android.theme.SeededSchemes
import com.ardia.android.theme.ThemeChoice
import com.ardia.android.theme.isDark
import com.ardia.android.theme.usesWallpaper
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DeckGeometryTest {
    private val phone = DeckGeometry.of(width = 1080f, height = 2400f, bandTop = 300f, bandBottom = 2100f, screenAspect = 2400f / 1080f)

    @Test
    fun focusedCardSitsAtTheLeadingEdgeAndTheNextOneOverlapsIt() {
        assertEquals(1080f * 66f / 440f, phone.leading(0f), 0.01f)
        assertEquals(phone.focusLeading + phone.spacing, phone.leading(1f), 0.01f)
        assertEquals(phone.spacing, phone.visible(0f, isLast = false), 0.01f)
        assertEquals(phone.cardWidth, phone.visible(0f, isLast = true), 0.01f)
    }

    @Test
    fun earlierCardsPileUpOnTheLeftWithoutLeavingTheScreen() {
        val steps = (1..12).map { phone.leading(-it.toFloat()) }
        steps.zipWithNext().forEach { (nearer, farther) -> assertTrue(farther <= nearer) }
        assertTrue(steps[1] < steps[0])
        assertTrue(steps.last() > phone.focusLeading - phone.leftReach - 0.5f)
        assertTrue(phone.visible(-6f, isLast = false) < phone.visible(-1f, isLast = false))
    }

    @Test
    fun cardsKeepTheScreenShapeAndFitTheBand() {
        assertEquals(2400f / 1080f, phone.cardHeight / phone.cardWidth, 0.001f)
        assertTrue(phone.cardTop >= 300f)
        assertTrue(phone.cardTop + phone.cardHeight <= 2100f + 0.5f)
        assertTrue(phone.cardWidth <= 1080f * 306f / 440f + 0.01f)
    }

    @Test
    fun seededSchemesCarryEveryPresetAndTheFallback() {
        val names = listOf("ardia", "plum", "blue", "purple", "pink", "red", "orange", "yellow", "green", "neutral")
        assertEquals(names, SeededSchemes.all.keys.toList())
        SeededSchemes.all.values.forEach { scheme ->
            assertTrue(scheme.light.size >= 30)
            assertEquals(scheme.light.keys, scheme.dark.keys)
            assertTrue(scheme.light.getValue("surface") != scheme.dark.getValue("surface"))
        }
    }

    @Test
    fun wallpaperColorsFollowThePhonesRule() {
        assertTrue(ThemeChoice(color = null, wallpaperColors = null, scheme = "matchMac").usesWallpaper())
        assertFalse(ThemeChoice(color = "blue", wallpaperColors = null, scheme = "system").usesWallpaper())
        assertTrue(ThemeChoice(color = "blue", wallpaperColors = true, scheme = "system").usesWallpaper())
        assertFalse(ThemeChoice(color = null, wallpaperColors = false, scheme = "system").usesWallpaper())
        assertTrue(ThemeChoice(null, null, "dark").isDark(system = false))
        assertFalse(ThemeChoice(null, null, "light").isDark(system = true))
        assertTrue(ThemeChoice(null, null, "matchMac").isDark(system = true))
    }
}
