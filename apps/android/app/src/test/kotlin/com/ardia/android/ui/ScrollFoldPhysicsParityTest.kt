package com.ardia.android.ui

import com.ardia.mobile.ScrollDirection
import com.ardia.mobile.ScrollOfferInput
import com.ardia.mobile.ScrollOfferResult
import com.ardia.mobile.ScrollTrackerState
import com.ardia.mobile.scrollTrackerDrag
import com.ardia.mobile.scrollTrackerInitial
import com.ardia.mobile.scrollTrackerMoveAnchor
import com.ardia.mobile.scrollTrackerOffer
import com.ardia.mobile.scrollTrackerRelease
import com.ardia.mobile.scrollTrackerReset
import com.ardia.mobile.scrollTrackerResized
import com.ardia.mobile.scrollTrackerSnapTo
import com.ardia.mobile.scrollTrackerTouch
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import kotlin.random.Random

class ScrollFoldPhysicsParityTest {
    private val p = ScrollFoldPhysics

    private fun android(state: ScrollTrackerState, offset: Double, atEnd: Boolean, nowMs: Long): ScrollOfferResult =
        p.offer(state, ScrollOfferInput(offset, 0.0, 0.0, 0.0, atEnd, false, nowMs))

    private fun ios(state: ScrollTrackerState, offset: Double, content: Double, viewport: Double, velocity: Double): ScrollOfferResult =
        p.offer(state, ScrollOfferInput(offset, content, viewport, velocity, false, true, 0L))

    @Test
    fun ignoresNonFiniteInputs() {
        val s = p.initial(Double.NaN, -50L)
        assertEquals(ScrollFoldPhysics.DEFAULT_THRESHOLD, s.threshold, 0.0)
        assertEquals(0L, s.resizeSettleMs)
        listOf(
            ios(s, Double.NaN, 2000.0, 800.0, 0.0),
            ios(s, 100.0, Double.POSITIVE_INFINITY, 800.0, 0.0),
            ios(s, 100.0, 2000.0, Double.NEGATIVE_INFINITY, 0.0),
        ).forEach {
            assertNull(it.changed)
            assertEquals(s, it.state)
        }
        assertEquals(ScrollDirection.DOWN, ios(s, 30.0, 2000.0, 800.0, Double.NaN).changed)
    }

    @Test
    fun velocityProjectionFlipsDirectionEarly() {
        val r = ios(p.initial(24.0, 1_000L), 10.0, 2000.0, 800.0, 200.0)
        assertEquals(ScrollDirection.DOWN, r.changed)
        assertEquals(ScrollDirection.UP, ios(r.state, 8.0, 2000.0, 800.0, -300.0).changed)
    }

    @Test
    fun iosUnfoldsAtTopShortPageAndBottom() {
        val r = ios(p.initial(24.0, 1_000L), 200.0, 2000.0, 800.0, 0.0)
        assertEquals(ScrollDirection.DOWN, r.changed)
        val bottom = ios(r.state, 1199.0, 2000.0, 800.0, 0.0)
        assertEquals(ScrollDirection.UP, bottom.changed)
        val again = ios(ios(bottom.state, 1100.0, 2000.0, 800.0, 0.0).state, 1150.0, 2000.0, 800.0, 0.0)
        assertEquals(ScrollDirection.DOWN, again.changed)
        val short = ios(again.state, 50.0, 600.0, 800.0, 0.0)
        assertEquals(ScrollDirection.UP, short.changed)
        val down = ios(short.state, 100.0, 2000.0, 800.0, 0.0)
        assertEquals(ScrollDirection.DOWN, down.changed)
        assertEquals(ScrollDirection.UP, ios(down.state, 0.0, 2000.0, 800.0, 0.0).changed)
    }

    @Test
    fun androidBottomBounceDoesNotFlipDirection() {
        var r = android(p.initial(24.0, 1_000L), 600.0, false, 0L)
        assertEquals(ScrollDirection.DOWN, r.changed)
        r = android(r.state, 1_200.0, true, 0L)
        assertNull(r.changed)
        r = android(r.state, 1_150.0, true, 0L)
        assertNull(r.changed)
        assertEquals(ScrollDirection.DOWN, r.state.direction)
    }

    @Test
    fun resizeSettleSuppressesLayoutScrollUntilSettled() {
        val r = android(p.initial(24.0, 1_000L), 600.0, false, 0L)
        var next = android(p.resized(r.state, 1_000L), 560.0, false, 1_500L)
        assertNull(next.changed)
        assertEquals(ScrollDirection.DOWN, next.state.direction)
        next = android(next.state, 550.0, false, 2_000L)
        assertNull(next.changed)
        assertEquals(ScrollDirection.UP, android(next.state, 520.0, false, 2_016L).changed)
    }

    @Test
    fun touchAndDragOverrideResizeSuppression() {
        val r = android(p.initial(24.0, 1_000L), 1_200.0, false, 0L)
        val dragged = p.drag(p.resized(p.touch(r.state, 1_000.0), 1_000L), 1_040.0)
        val held = android(dragged, 1_190.0, false, 1_016L)
        assertNull(held.changed)
        val released = android(p.release(held.state), 1_156.0, false, 1_050L)
        assertNull(released.changed)
        assertEquals(ScrollDirection.DOWN, released.state.direction)
        assertEquals(ScrollDirection.UP, android(p.touch(released.state, 1_000.0), 1_120.0, false, 1_060L).changed)
    }

    @Test
    fun resetSnapToAndMoveAnchorBehaveDeterministically() {
        val r = android(p.initial(24.0, 1_000L), 600.0, false, 0L)
        val snapped = p.snapTo(r.state, 1_000.0)
        assertEquals(ScrollDirection.UP, snapped.direction)
        assertNull(android(snapped, 1_000.0, false, 0L).changed)
        val down = android(android(snapped, 1_000.0, false, 0L).state, 1_030.0, false, 0L)
        assertEquals(ScrollDirection.DOWN, down.changed)
        val moved = p.moveAnchor(down.state, 4_000.0)
        assertNull(android(moved, 4_080.0, false, 0L).changed)
        assertEquals(ScrollDirection.UP, android(android(moved, 4_080.0, false, 0L).state, 4_040.0, false, 0L).changed)
        val reset = p.reset(moved)
        assertEquals(ScrollDirection.UP, reset.direction)
        assertEquals(0.0, reset.anchor, 0.0)
    }

    @Test
    fun randomizedSequencesMatchRustBitForBit() {
        val random = Random(9727)
        repeat(300) {
            val threshold = number(random)
            val settle = listOf(Long.MIN_VALUE, -5L, 0L, 1_000L, Long.MAX_VALUE, random.nextLong(0L, 5_000L)).random(random)
            var rust = scrollTrackerInitial(threshold, settle)
            var kotlin = p.initial(threshold, settle)
            assertEquals(rust, kotlin)
            var now = random.nextLong(-1_000L, 1_000_000L)
            repeat(200) {
                now += random.nextLong(0L, 40L)
                when (random.nextInt(12)) {
                    0 -> {
                        rust = scrollTrackerResized(rust, now)
                        kotlin = p.resized(kotlin, now)
                    }
                    1 -> {
                        val y = number(random)
                        rust = scrollTrackerTouch(rust, y)
                        kotlin = p.touch(kotlin, y)
                    }
                    2 -> {
                        val y = number(random)
                        rust = scrollTrackerDrag(rust, y)
                        kotlin = p.drag(kotlin, y)
                    }
                    3 -> {
                        rust = scrollTrackerRelease(rust)
                        kotlin = p.release(kotlin)
                    }
                    4 -> {
                        rust = scrollTrackerReset(rust)
                        kotlin = p.reset(kotlin)
                    }
                    5 -> {
                        val offset = number(random)
                        rust = scrollTrackerSnapTo(rust, offset)
                        kotlin = p.snapTo(kotlin, offset)
                    }
                    6 -> {
                        val offset = number(random)
                        rust = scrollTrackerMoveAnchor(rust, offset)
                        kotlin = p.moveAnchor(kotlin, offset)
                    }
                    else -> {
                        val input = ScrollOfferInput(
                            offset = number(random),
                            contentHeight = if (random.nextBoolean()) 0.0 else number(random),
                            viewportHeight = if (random.nextBoolean()) 0.0 else number(random),
                            velocity = number(random),
                            atEnd = random.nextInt(5) == 0,
                            unfoldAtEnd = random.nextBoolean(),
                            nowMs = if (random.nextInt(50) == 0) Long.MAX_VALUE else now,
                        )
                        val expected = scrollTrackerOffer(rust, input)
                        val actual = p.offer(kotlin, input)
                        assertEquals(expected, actual)
                        rust = expected.state
                        kotlin = actual.state
                    }
                }
                assertEquals(rust, kotlin)
            }
        }
    }

    @Test
    fun trackerFollowsTheSameDirectionsAsTheRustBackedTracker() {
        val tracker = ScrollFoldTracker()
        var rust = scrollTrackerInitial(24.0, 1_000L)
        val random = Random(120)
        var offset = 0.0
        var now = 0L
        var last = Double.NaN
        var lastTime = Long.MIN_VALUE
        repeat(2_000) {
            now += random.nextLong(4L, 18L)
            offset = (offset + random.nextDouble(-60.0, 90.0)).coerceAtLeast(0.0)
            val atEnd = random.nextInt(40) == 0
            val velocity = if (last.isFinite() && lastTime != Long.MIN_VALUE && now - lastTime in 1..250) (offset - last) * 1000.0 / (now - lastTime).toDouble() else 0.0
            last = offset
            lastTime = now
            rust = scrollTrackerOffer(rust, ScrollOfferInput(offset, 0.0, 0.0, velocity, atEnd, true, now)).state
            assertEquals(rust.direction, tracker.offer(offsetDp = offset, atEnd = atEnd, nowMs = now))
        }
    }

    private fun number(random: Random): Double = when (random.nextInt(16)) {
        0 -> Double.NaN
        1 -> Double.POSITIVE_INFINITY
        2 -> Double.NEGATIVE_INFINITY
        3 -> 0.0
        4 -> -0.0
        5 -> random.nextDouble(-1e12, 1e12)
        6 -> 24.0
        else -> random.nextDouble(-200.0, 3_000.0)
    }
}
