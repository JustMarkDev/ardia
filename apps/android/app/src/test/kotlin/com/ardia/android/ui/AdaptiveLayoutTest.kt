package com.ardia.android.ui

import androidx.compose.ui.unit.dp
import java.io.File
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AdaptiveLayoutTest {
    @Test
    fun searchSuggestionsAndTabGridLeaveRoomForSearchFieldsAboveTheKeyboard() {
        val ui = File("src/main/kotlin/com/ardia/android/ui")
        val sheet = ui.resolve("SearchSheet.kt").readText()
        val suggestions = sheet.substringBefore("itemsIndexed(rows,", "").substringAfterLast("LazyColumn(", "")
        assertTrue("Suggestions must yield space to the field", ".weight(1f, fill = false)" in suggestions)

        val deck = ui.resolve("TabDeck.kt").readText()
        val declaration = "val imeAboveNavigation = WindowInsets.ime.exclude(WindowInsets.navigationBars)"
        assertTrue(declaration in deck)
        val bar = deck.substringAfter("BarPlace(", "").substringBefore("DeckBar(", "")
        val layer = bar.substringAfter("Modifier.graphicsLayer {", "").substringBefore("}")
        assertTrue("Translate the bar with the live IME", "translationY = -imeAboveNavigation.getBottom(" in layer)
        val outsideLayer = deck.replaceFirst(declaration, "").replaceFirst("Modifier.graphicsLayer {$layer}", "")
        val liveIme = Regex("""\b(WindowInsets\s*\.\s*ime|imeAboveNavigation)\b""")
        assertFalse("Read the live IME only in the bar layer", liveIme.containsMatchIn(outsideLayer))

        val padding = deck.substringAfter("contentPadding =", "").substringBefore("horizontalArrangement")
        assertTrue("Reserve the final keyboard height", "WindowInsets.imeAnimationTarget" in padding)
        assertTrue("WindowInsets.navigationBars" in padding && "Bar.height" in padding)
    }

    @Test
    fun libraryKeepsTabsInNarrowOrShortWindows() {
        assertFalse(useLibraryRail(839.dp, 900.dp))
        assertFalse(useLibraryRail(900.dp, 479.dp))
        assertTrue(useLibraryRail(840.dp, 480.dp))
        assertTrue(useLibraryRail(1200.dp, 800.dp))
    }

    @Test
    fun switchingCategoriesReplacesTheEntireDetailPath() {
        val stack = mutableListOf(SettingsPane.Root, SettingsPane.General, SettingsPane.About)
        stack.selectCategory(SettingsPane.Search)
        stack.selectCategory(SettingsPane.Search)
        assertEquals(listOf(SettingsPane.Root, SettingsPane.Search), stack)
    }

    @Test
    fun reselectingAParentReturnsToItsOverview() {
        val stack = mutableListOf(SettingsPane.Root, SettingsPane.Search, SettingsPane.SearchEngine)
        stack.selectCategory(SettingsPane.Search)
        assertEquals(listOf(SettingsPane.Root, SettingsPane.Search), stack)
    }
}
