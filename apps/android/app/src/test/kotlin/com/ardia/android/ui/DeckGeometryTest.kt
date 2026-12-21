package com.ardia.android.ui

import androidx.compose.runtime.mutableFloatStateOf
import com.ardia.android.theme.SeededSchemes
import com.ardia.android.theme.ThemeChoice
import com.ardia.android.theme.appliedDark
import com.ardia.android.theme.materialYouOn
import com.ardia.android.theme.usesWallpaper
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class DeckGeometryTest {
    private val phone = DeckGeometry.of(width = 1080f, height = 2400f, bandTop = 300f, bandBottom = 2100f, statusHeight = 90f, density = 3f)

    @Test
    fun theMountWindowMatchesEveryVisibleCardEvenBetweenSlotsAndPastTheEdges() {
        val wide = DeckGeometry.of(2076f, 2152f, 170f, 1920f, 120f, 2.4375f)
        val short = DeckGeometry.of(2400f, 1080f, 240f, 400f, 90f, 3f)
        for (deck in listOf(phone, wide, short)) {
            for (count in listOf(0, 1, 7, 16, 1000)) {
                for (scroll in listOf(-1.8f, -0.1f, 0f, 0.5f, 8.99f, 9f, 9.01f, 450.3f, count - 1f, count + 0.25f)) {
                    val expected = (0 until count).filter { DeckPhysics.mounted(it - scroll, deck.leading(it - scroll), deck.width) }
                    assertEquals(expected, deck.mountedIndices(scroll, count).toList())
                }
            }
        }
    }

    @Test
    fun backUsesTheScrolledCardAndSkipsFilteredOrOffscreenTabs() {
        val lift = mutableFloatStateOf(-12f)
        fun currentFrame() = requireNotNull(phone.backFrame(2, 12, 1.5f, lift))
        val frame = currentFrame()
        assertEquals(phone.leading(0.5f), frame.left, 0.01f)
        assertEquals(phone.cardTop - 12f, frame.top, 0.01f)
        lift.floatValue = -4f
        assertEquals(phone.cardTop - 4f, currentFrame().top, 0.01f)
        lift.floatValue = 0f
        assertEquals(phone.cardTop, currentFrame().top, 0.01f)
        assertEquals(null, phone.backFrame(-1, 12, 0f, null))
        assertEquals(null, phone.backFrame(11, 12, 0f, null))
        assertEquals(null, phone.backFrame(0, 12, 11f, null))
    }

    @Test
    fun unfoldedCardCentersTheWebViewportWithRoomForTheHeaderAndSearchBar() {
        val card = DeckGeometry.of(2076f, 2152f, 300f, 1870f, 120f, 2.4375f)
        assertEquals(2032f / 2076f, card.cardHeight / card.cardWidth, 0.001f)
        assertEquals(2076f, 2f * card.focusLeading + card.cardWidth, 0.01f)
        assertTrue(card.cardTop >= 319f)
        assertTrue(card.cardTop + card.cardHeight <= 1851f)
    }

    @Test
    fun focusedCardIsCenteredAndTheNextOneOverlapsIt() {
        assertEquals((1080f - phone.cardWidth) / 2f, phone.leading(0f), 0.01f)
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
    fun phoneCardsFitTheWebViewportAndLeaveSpaceAboveAndBelow() {
        assertEquals(2310f / 1080f, phone.cardHeight / phone.cardWidth, 0.001f)
        assertTrue(phone.cardTop >= 324f)
        assertTrue(phone.cardTop <= 360f)
        assertTrue(phone.cardTop + phone.cardHeight <= 2076.5f)
        assertTrue(phone.cardWidth <= 1080f * 326f / 440f + 0.01f)
    }

    @Test
    fun gridMatchesExposColumnsAndTileShape() {
        val portrait = TabGridGeometry.of(width = 411f, height = 914f)
        assertEquals(2, portrait.columns)
        assertEquals((411f - 48f - 24f) / 2f, portrait.columnWidth, 0.01f)
        assertEquals(914f / 411f, portrait.faceHeight / portrait.columnWidth, 0.001f)
        assertEquals(15f, portrait.corner, 0.01f)
        assertEquals(48f + portrait.faceHeight, portrait.rowHeight, 0.01f)
        assertEquals(-6f, portrait.closeInset, 0.01f)
        assertEquals(9f, TabGridGeometry.ROW_SPACING, 0.01f)
        assertEquals(5f, TabGridGeometry.TOP_PADDING, 0.01f)
        assertEquals(4, portrait.rowStart(5))
        assertEquals(5, TabGridGeometry.of(width = 914f, height = 411f).columns)
        assertEquals(1, TabGridGeometry.of(width = 300f, height = 640f).columns)
    }

    @Test
    fun gridSwipeClosesPastHalfOrOnAFlick() {
        assertFalse(TabGridGeometry.swipeCloses(0f, 900f, 160f))
        assertTrue(TabGridGeometry.swipeCloses(-80f, 0f, 160f))
        assertFalse(TabGridGeometry.swipeCloses(79f, 0f, 160f))
        assertTrue(TabGridGeometry.swipeCloses(20f, 500f, 160f))
        assertFalse(TabGridGeometry.swipeCloses(120f, -250f, 160f))
        assertEquals(1f, TabGridGeometry.swipeFade(0f, 160f), 0.001f)
        assertEquals(0.35f, TabGridGeometry.swipeFade(-400f, 160f), 0.001f)
    }

    @Test
    fun gridWaitsForClassicLikeExposAndroidRule() {
        val classic = SettingValue.Text("classic")
        assertTrue(materialYouOn(emptyMap()))
        assertTrue(materialYouOn(mapOf(SettingKey.INTERFACE_STYLE to SettingValue.Text("glass"))))
        assertFalse(materialYouOn(mapOf(SettingKey.INTERFACE_STYLE to classic)))
        assertFalse(materialYouOn(mapOf(SettingKey.INTERFACE_STYLE to classic, SettingKey.MATERIAL_YOU to SettingValue.Bool(false))))
        assertTrue(materialYouOn(mapOf(SettingKey.INTERFACE_STYLE to classic, SettingKey.MATERIAL_YOU to SettingValue.Bool(true))))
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
        assertTrue(ThemeChoice(null, null, "dark").appliedDark(synced = null, systemDark = false))
        assertFalse(ThemeChoice(null, null, "light").appliedDark(synced = null, systemDark = true))
        assertTrue(ThemeChoice(null, null, "matchMac").appliedDark(synced = null, systemDark = true))
        assertEquals("system", com.ardia.android.theme.appearanceOf(emptyMap()).scheme)
        assertEquals("system", offeredScheme("matchMac", offersSync = false))
        assertEquals("matchMac", offeredScheme("matchMac", offersSync = true))
    }
}
