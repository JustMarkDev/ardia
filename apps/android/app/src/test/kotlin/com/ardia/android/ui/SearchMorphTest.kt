package com.ardia.android.ui

import androidx.compose.ui.geometry.Rect
import com.ardia.android.browse.SearchOrigin
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class SearchMorphTest {
    private val field = Rect(48f, 1400f, 1032f, 1520f)
    private val pill = Rect(200f, 2200f, 880f, 2296f)

    @Test
    fun morphStartsOnTheAnchorAndLandsOnTheField() {
        val lead = SearchMorph.leadFrame(pill, field)
        assertEquals(pill, lead)
        assertEquals(pill, SearchMorph.morphFrame(lead, field, 0f))
        assertEquals(field, SearchMorph.morphFrame(lead, field, 1f))
        val half = SearchMorph.morphFrame(lead, field, 0.5f)
        assertEquals((pill.left + field.left) / 2f, half.left, 0.01f)
        assertEquals((pill.top + field.top) / 2f, half.top, 0.01f)
        assertEquals((pill.width + field.width) / 2f, half.width, 0.01f)
        assertEquals((pill.height + field.height) / 2f, half.height, 0.01f)
    }

    @Test
    fun withoutAnAnchorTheFieldRisesFromATuckedNarrowFrame() {
        val lead = SearchMorph.leadFrame(null, field)
        assertEquals(field.width * 0.6f, lead.width, 0.01f)
        assertEquals(field.center.x, lead.center.x, 0.01f)
        assertEquals(field.top + 36f, lead.top, 0.01f)
        assertEquals(lead, SearchMorph.leadFrame(Rect(10f, 10f, 10f, 40f), field))
    }

    @Test
    fun morphNeverProducesNegativeSizes() {
        val frame = SearchMorph.morphFrame(Rect(0f, 0f, 10f, 10f), Rect(0f, 0f, 0f, 0f), 1.5f)
        assertEquals(0f, frame.width, 0f)
        assertEquals(0f, frame.height, 0f)
    }

    @Test
    fun scrimEasesToThirtyTwoPercentOverTwoHundredMilliseconds() {
        assertEquals(0f, SearchMorph.scrimAlpha(0f), 0f)
        assertEquals(0.16f, SearchMorph.scrimAlpha(0.5f), 0.0001f)
        assertEquals(0.32f, SearchMorph.scrimAlpha(1f), 0.0001f)
        assertEquals(0.32f, SearchMorph.scrimAlpha(1.2f), 0.0001f)
        assertEquals(200, SearchMorph.DIM_MILLIS)
    }

    @Test
    fun theRealFieldTakesOverAtTheEndOfTheMorph() {
        assertEquals(1f, SearchMorph.fieldAlpha(anchored = false, progress = 0f), 0f)
        assertEquals(0f, SearchMorph.fieldAlpha(anchored = true, progress = 0.5f), 0f)
        assertEquals(1f, SearchMorph.fieldAlpha(anchored = true, progress = 1f), 0.0001f)
        assertEquals(0.5f, SearchMorph.fieldAlpha(anchored = true, progress = 0.925f), 0.001f)
    }

    @Test
    fun unanchoredSheetRisesAThirdOfItsHeight() {
        assertEquals(300f, SearchMorph.riseOffset(0f, 900f), 0.01f)
        assertEquals(0f, SearchMorph.riseOffset(1f, 900f), 0.01f)
    }

    @Test
    fun anchorsKeepTheLatestPositiveRectPerOrigin() {
        val anchors = SearchAnchors()
        assertNull(anchors.rect(SearchOrigin.Page))
        anchors.note(SearchOrigin.Page, pill)
        anchors.note(SearchOrigin.Page, Rect(0f, 0f, 0f, 10f))
        assertEquals(pill, anchors.rect(SearchOrigin.Page))
        assertNull(anchors.rect(SearchOrigin.Deck))
        anchors.forget(SearchOrigin.Page)
        assertNull(anchors.rect(SearchOrigin.Page))
    }

    @Test
    fun keywordAndSpaceEntersAScopeOnlyForASingleWord() {
        assertEquals("yt", SearchScopeRules.keywordBeforeSpace("yt", "yt "))
        assertNull(SearchScopeRules.keywordBeforeSpace("", " "))
        assertNull(SearchScopeRules.keywordBeforeSpace("yt foo", "yt foo "))
        assertNull(SearchScopeRules.keywordBeforeSpace("yt", "ytx"))
        assertNull(SearchScopeRules.keywordBeforeSpace("yt", "yt  "))
        assertEquals(true, SearchScopeRules.exitsOnBackspace("", scoped = true))
        assertEquals(false, SearchScopeRules.exitsOnBackspace("a", scoped = true))
        assertEquals(false, SearchScopeRules.exitsOnBackspace("", scoped = false))
    }
}
