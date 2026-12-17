package com.ardia.android.ui

import com.ardia.mobile.BarGestureKind
import com.ardia.mobile.BarPresentation
import com.ardia.mobile.ScrollDirection as MobileScrollDirection
import com.ardia.mobile.barGestureIntent
import org.junit.Assert.assertEquals
import org.junit.Test

class BarFoldUxTest {
    @Test
    fun pageClearanceTracksTheFoldInBothDirections() {
        val progress = listOf(0f, 0.25f, 0.5f, 0.75f, 1f, 0.5f, 0f)
        assertEquals(listOf(168, 152, 135, 119, 102, 135, 168), progress.map { foldingBarHeight(168, 102, it) })
        assertEquals(195, foldingBarHeight(288, 102, 0.5f))
    }


    private fun present(
        collapses: Boolean = true,
        direction: MobileScrollDirection = MobileScrollDirection.DOWN,
        fullscreen: Boolean = false,
        finding: Boolean = false,
        failed: Boolean = false,
        pillTapped: Boolean = false,
        atTop: Boolean = false,
    ): BarPresentation = browsingBarPresentation(collapses, direction, fullscreen, finding, failed, pillTapped, atTop)

    @Test
    fun barPresentationFoldsAndExpandsAcrossSurfaceStates() {
        assertEquals(BarPresentation.FOLDED, present())
        assertEquals(BarPresentation.EXPANDED, present(direction = MobileScrollDirection.UP))
        assertEquals(BarPresentation.EXPANDED, present(collapses = false))
        assertEquals(BarPresentation.EXPANDED, present(failed = true))
        assertEquals(BarPresentation.EXPANDED, present(pillTapped = true))
        assertEquals(BarPresentation.EXPANDED, present(atTop = true))
        assertEquals(BarPresentation.HIDDEN, present(fullscreen = true))
        assertEquals(BarPresentation.HIDDEN, present(finding = true))
    }

    @Test
    fun scrollFoldTrackerProjectsVelocityAndUnfoldsAtBottomAndReset() {
        val tracker = ScrollFoldTracker()
        assertEquals(MobileScrollDirection.UP, tracker.offer(offsetDp = 5.0, atEnd = false, nowMs = 100L))
        assertEquals(MobileScrollDirection.DOWN, tracker.offer(offsetDp = 15.0, atEnd = false, nowMs = 150L))
        assertEquals(MobileScrollDirection.UP, tracker.offer(offsetDp = 1200.0, atEnd = true, nowMs = 200L))
        assertEquals(MobileScrollDirection.DOWN, tracker.offer(offsetDp = 1240.0, atEnd = false, nowMs = 300L))
        tracker.reset()
        assertEquals(MobileScrollDirection.UP, tracker.direction)
    }

    @Test
    fun scrollFoldTrackerPreservesInnerScrollAndHistoryRestoration() {
        val tracker = ScrollFoldTracker()
        assertEquals(MobileScrollDirection.DOWN, tracker.sample(offsetDp = 100.0, atEnd = false, engineDirection = MobileScrollDirection.DOWN, nowMs = 100L))
        assertEquals(MobileScrollDirection.UP, tracker.sample(offsetDp = 100.0, atEnd = false, engineDirection = MobileScrollDirection.UP, nowMs = 200L))
        assertEquals(MobileScrollDirection.DOWN, tracker.sample(offsetDp = 100.0, atEnd = false, engineDirection = MobileScrollDirection.DOWN, nowMs = 300L))
        assertEquals(MobileScrollDirection.DOWN, tracker.sample(offsetDp = 110.0, atEnd = false, engineDirection = MobileScrollDirection.DOWN, nowMs = 400L))

        tracker.reset()
        assertEquals(MobileScrollDirection.UP, tracker.sample(offsetDp = 500.0, atEnd = false, engineDirection = MobileScrollDirection.UP, nowMs = 500L))
        assertEquals(MobileScrollDirection.DOWN, tracker.sample(offsetDp = 540.0, atEnd = false, engineDirection = MobileScrollDirection.DOWN, nowMs = 700L))

        assertEquals(MobileScrollDirection.UP, tracker.offer(offsetDp = 1200.0, atEnd = true, nowMs = 800L, viewportHeightDp = 800.0))
        assertEquals(MobileScrollDirection.UP, tracker.sample(offsetDp = 1200.0, atEnd = true, engineDirection = MobileScrollDirection.DOWN, nowMs = 850L, viewportHeightDp = 800.0))

        tracker.reset()
        assertEquals(MobileScrollDirection.UP, tracker.offer(offsetDp = 5.0, atEnd = false, nowMs = 1000L, viewportHeightDp = 800.0))
        assertEquals(MobileScrollDirection.UP, tracker.sample(offsetDp = 80.0, atEnd = false, engineDirection = MobileScrollDirection.DOWN, nowMs = 1100L, viewportHeightDp = 500.0))
        assertEquals(MobileScrollDirection.DOWN, tracker.sample(offsetDp = 120.0, atEnd = false, engineDirection = MobileScrollDirection.DOWN, nowMs = 2200L, viewportHeightDp = 500.0))
    }

    @Test
    fun barGestureIntentArbitratesPagerAndDeckPull() {
        assertEquals(BarGestureKind.PAGER, barGestureIntent(24.0, -6.0, pullEnabled = true, pagerEnabled = true))
        assertEquals(BarGestureKind.DECK_PULL, barGestureIntent(6.0, -24.0, pullEnabled = true, pagerEnabled = true))
        assertEquals(BarGestureKind.NONE, barGestureIntent(6.0, 24.0, pullEnabled = true, pagerEnabled = true))
        assertEquals(BarGestureKind.NONE, barGestureIntent(6.0, -24.0, pullEnabled = false, pagerEnabled = true))
    }
}
