package com.ardia.android.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class PeekLayoutTest {
    @Test
    fun phoneCardFillsTheWindowInsideTheSystemBars() {
        val frame = PeekLayout.card(windowWidth = 412f, windowHeight = 915f, insetTop = 24f, insetBottom = 48f, insetStart = 0f, insetEnd = 0f)
        assertEquals(12f, frame.left, 0f)
        assertEquals(388f, frame.width, 0f)
        assertEquals(48f, frame.top, 0f)
        assertEquals(915f - 48f - 48f - 12f, frame.height, 0f)
    }

    @Test
    fun wideWindowsCapTheCardWidthAndCenterIt() {
        val frame = PeekLayout.card(windowWidth = 1280f, windowHeight = 800f, insetTop = 24f, insetBottom = 0f, insetStart = 0f, insetEnd = 0f)
        assertEquals(PeekLayout.MAX_WIDTH, frame.width, 0f)
        assertEquals((1280f - PeekLayout.MAX_WIDTH) / 2f, frame.left, 0.01f)
        assertEquals(56f, frame.top, 0f)
        assertEquals(800f - 56f - 32f, frame.height, 0f)
    }

    @Test
    fun cutoutsAndSideBarsShiftTheCardCenter() {
        val frame = PeekLayout.card(windowWidth = 700f, windowHeight = 400f, insetTop = 0f, insetBottom = 0f, insetStart = 48f, insetEnd = 0f)
        val room = 700f - 48f - 64f
        assertEquals(room, frame.width, 0f)
        assertEquals(48f + 32f, frame.left, 0f)
    }

    @Test
    fun tinyWindowsNeverProduceNegativeSizes() {
        val frame = PeekLayout.card(windowWidth = 10f, windowHeight = 10f, insetTop = 40f, insetBottom = 40f, insetStart = 0f, insetEnd = 0f)
        assertEquals(0f, frame.width, 0f)
        assertEquals(0f, frame.height, 0f)
    }

    @Test
    fun cardScalesUpWhileOpeningAndDownWithPredictiveBack() {
        assertEquals(PeekMotion.START_SCALE, PeekMotion.scale(0f, 0f, reduceMotion = false), 0.0001f)
        assertEquals(1f, PeekMotion.scale(1f, 0f, reduceMotion = false), 0.0001f)
        assertEquals(PeekMotion.BACK_SCALE, PeekMotion.scale(1f, 1f, reduceMotion = false), 0.0001f)
        assertEquals(1f, PeekMotion.scale(0f, 1f, reduceMotion = true), 0f)
        assertTrue(PeekMotion.ENTER_MILLIS in 200..250)
        assertTrue(PeekMotion.EXIT_MILLIS <= PeekMotion.ENTER_MILLIS)
    }

    @Test
    fun scrimFollowsTheCardAndFadesAsItIsPulledDown() {
        assertEquals(0f, PeekMotion.scrimAlpha(0f, 0f, 800f), 0f)
        assertEquals(PeekMotion.SCRIM_ALPHA, PeekMotion.scrimAlpha(1f, 0f, 800f), 0.0001f)
        assertEquals(PeekMotion.SCRIM_ALPHA / 2f, PeekMotion.scrimAlpha(1f, 400f, 800f), 0.0001f)
        assertEquals(0f, PeekMotion.scrimAlpha(1f, 2000f, 800f), 0f)
        assertEquals(PeekMotion.SCRIM_ALPHA, PeekMotion.scrimAlpha(1f, 50f, 0f), 0.0001f)
    }

    @Test
    fun onlyADownwardDragMovesTheCard() {
        assertEquals(0f, PeekMotion.dragOffset(0f, -30f), 0f)
        assertEquals(30f, PeekMotion.dragOffset(10f, 20f), 0f)
        assertEquals(0f, PeekMotion.dragOffset(10f, -40f), 0f)
    }

    @Test
    fun aLongPullOrAFastFlingDismissesAndAnUpwardFlingKeepsThePeek() {
        assertFalse(PeekMotion.dismissesDrag(0f, 5000f, 800f))
        assertFalse(PeekMotion.dismissesDrag(100f, 0f, 800f))
        assertTrue(PeekMotion.dismissesDrag(160f, 0f, 800f))
        assertTrue(PeekMotion.dismissesDrag(20f, PeekMotion.DISMISS_VELOCITY, 800f))
        assertFalse(PeekMotion.dismissesDrag(400f, -PeekMotion.DISMISS_VELOCITY, 800f))
        assertFalse(PeekMotion.dismissesDrag(100f, 0f, 0f))
    }
}
