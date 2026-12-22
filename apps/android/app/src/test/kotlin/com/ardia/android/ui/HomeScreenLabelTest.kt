package com.ardia.android.ui

import com.ardia.browser.SharedHostileInputs
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class HomeScreenLabelTest {
    private val page = "https://shop.example/item?id=7"
    private val turnsText = ((0x202a..0x202e) + (0x2066..0x2069) + listOf(0x2028, 0x2029)).toSet()

    private fun assertClean(id: String, label: String) {
        assertFalse("$id $label", label.codePoints().anyMatch { Character.isISOControl(it) || it in turnsText })
        assertFalse("$id $label", SharedHostileInputs.hasLoneSurrogate(label))
        assertEquals("$id $label", label.trim(), label)
        assertTrue("$id $label", label.isNotEmpty() && label.codePointCount(0, label.length) <= HomeScreenLabel.LONGEST)
    }

    @Test
    fun everySharedHostileTitleReachesTheLauncherClean() {
        val strings = SharedHostileInputs.strings()
        assertTrue("the shared list loaded", strings.size > 50)
        for ((id, value) in strings) {
            assertClean(id, HomeScreenLabel.of(value, page))
            assertClean(id, HomeScreenLabel.of("Shop$value$value Item$value", page))
        }
    }

    @Test
    fun aTitleWithNothingToShowFallsBackToTheHost() {
        assertEquals("shop.example", HomeScreenLabel.of("", page))
        assertEquals("shop.example", HomeScreenLabel.of("\u202e\n\u200b", page))
        assertEquals("shop.example", HomeScreenLabel.of("\u200f", page))
        assertEquals("Shop", HomeScreenLabel.of("  Shop ", page))
    }

    @Test
    fun halfAnEmojiIsReplacedAndAWholeOneIsKept() {
        assertEquals("a\uFFFDb 😀", HomeScreenLabel.of("a\ud83db 😀", page))
    }

    @Test
    fun aLongTitleIsCutBetweenCharacters() {
        assertEquals("😀".repeat(79) + "…", HomeScreenLabel.of("😀".repeat(81), page))
        assertEquals("😀".repeat(80), HomeScreenLabel.of("😀".repeat(80), page))
    }
}
