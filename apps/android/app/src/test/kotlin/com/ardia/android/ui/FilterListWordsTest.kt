package com.ardia.android.ui

import com.ardia.blocking.BlockingCategory
import com.ardia.blocking.FilterListGroup
import com.ardia.blocking.FilterListInfo
import com.ardia.blocking.FilterListState
import com.ardia.blocking.FilterListsState
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class FilterListWordsTest {
    private val now = 10_000_000L
    private val relative: (Long, Long) -> String = { at, at2 -> "${(at2 - at) / 60_000} minutes ago" }

    private fun list(state: FilterListState = FilterListState.Ready, enabled: Boolean = true, updatedAt: Long? = now - 120_000, rules: Int = 1) = FilterListInfo(
        id = "easylist",
        title = "EasyList",
        group = FilterListGroup.ADS,
        category = BlockingCategory.ADS,
        sourceUrl = null,
        supportUrl = null,
        languages = emptyList(),
        isEnabled = enabled,
        isDefault = true,
        isCustom = false,
        ruleCount = rules,
        skippedCount = 0,
        updatedAt = updatedAt,
        state = state,
    )

    @Test
    fun aListRowReadsLikeThePhoneApp() {
        assertEquals(ListFacts("1 rule · Updated 2 minutes ago", false), FilterListWords.facts(list(), now, relative))
        assertEquals(ListFacts("Downloads when you turn it on", false), FilterListWords.facts(list(enabled = false, updatedAt = null), now, relative))
        assertEquals(ListFacts("Couldn’t update", true), FilterListWords.facts(list(FilterListState.Failed("no")), now, relative))
        assertEquals(ListFacts("Too large for Ardia to use", true), FilterListWords.facts(list(FilterListState.TooLarge), now, relative))
        assertEquals(ListFacts("1,200 rules · Waiting for a connection", false), FilterListWords.facts(list(FilterListState.Offline, rules = 1200), now, relative))
        assertEquals(ListFacts("1 rule · Updated just now", false), FilterListWords.facts(list(updatedAt = now - 10_000), now, relative))
    }

    @Test
    fun aListsStatusFollowsItsState() {
        assertEquals("On", FilterListWords.status(list()))
        assertEquals("Off", FilterListWords.status(list(enabled = false)))
        assertEquals("Couldn’t Update", FilterListWords.status(list(FilterListState.Failed("x"))))
        assertTrue(FilterListWords.isBusy(list(FilterListState.Compiling)))
        assertFalse(FilterListWords.isBusy(list()))
    }

    @Test
    fun theHeaderSaysWhenListsAreUpdatingOrOffline() {
        val state = FilterListsState(lastUpdated = now - 300_000)
        assertEquals("Updating…", FilterListWords.listsStatus(state, updating = true, now = now, relative = relative))
        assertEquals("Offline · Updated 5 minutes ago", FilterListWords.listsStatus(state.copy(isOffline = true), updating = false, now = now, relative = relative))
        assertEquals("Not updated yet", FilterListWords.listsStatus(FilterListsState(), updating = false, now = now, relative = relative))
    }

    @Test
    fun restoringDefaultsNamesTheListsItRemoves() {
        assertEquals("uBlock Origin’s default lists turn back on and the rest turn off.", FilterListWords.restoreMessage(0))
        assertEquals("uBlock Origin’s default lists turn back on, the rest turn off, and 1 list you added will be removed.", FilterListWords.restoreMessage(1))
        assertEquals("uBlock Origin’s default lists turn back on, the rest turn off, and 3 lists you added will be removed.", FilterListWords.restoreMessage(3))
    }

    @Test
    fun myFiltersSummariseTheirRules() {
        assertEquals("None", FilterListWords.myFiltersValue(0))
        assertEquals("2 rules", FilterListWords.myFiltersValue(2))
        assertEquals("No rules yet", FilterListWords.myFiltersSummary(0, 0, isTooLarge = false, hasChanges = false))
        assertEquals("3 rules · 1 skipped", FilterListWords.myFiltersSummary(3, 1, isTooLarge = false, hasChanges = false))
        assertEquals("Changes aren’t applied yet", FilterListWords.myFiltersSummary(3, 1, isTooLarge = false, hasChanges = true))
        assertEquals("Too large for Ardia to use", FilterListWords.myFiltersSummary(0, 0, isTooLarge = true, hasChanges = false))
    }
}
