package com.ardia.android.ui

import androidx.compose.ui.unit.dp
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class AdaptiveLayoutTest {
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
