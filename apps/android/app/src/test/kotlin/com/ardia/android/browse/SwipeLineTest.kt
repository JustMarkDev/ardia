package com.ardia.android.browse

import org.junit.Assert.assertEquals
import org.junit.Test

class SwipeLineTest {
    @Test
    fun liveOrderWhenNoSwipeIsRunning() {
        assertEquals(listOf("b", "c", "a"), SwipeLine.frozen(listOf("b", "c", "a"), null) { it })
    }

    @Test
    fun aRunOfSwipesKeepsItsLineDropsClosedTabsAndAppendsNewOnes() {
        assertEquals(listOf("a", "b", "c"), SwipeLine.frozen(listOf("b", "c", "a"), listOf("a", "gone", "b", "c")) { it })
        assertEquals(listOf("a", "b", "c", "d"), SwipeLine.frozen(listOf("b", "c", "a", "d"), listOf("a", "b", "c")) { it })
    }
}
