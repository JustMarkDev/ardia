package com.ardia.android.ui

import com.ardia.mobile.PagerConfig
import com.ardia.mobile.pagerDefaultConfig
import com.ardia.mobile.pagerDrag
import com.ardia.mobile.pagerEnd
import com.ardia.mobile.pagerRubberBand
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.random.Random

class PagerPhysicsParityTest {
    private val cfg = PagerPhysics.DEFAULT_CONFIG

    @Test
    fun defaultConfigMatchesRust() {
        assertEquals(pagerDefaultConfig(), PagerPhysics.DEFAULT_CONFIG)
    }

    @Test
    fun rubberBandMatchesRustGoldens() {
        val pos = PagerPhysics.rubberBand(60.0, 60.0)
        val neg = PagerPhysics.rubberBand(-60.0, 60.0)
        assertEquals(30.0, pos, 1e-9)
        assertEquals(-30.0, neg, 1e-9)
        val far = PagerPhysics.rubberBand(10_000.0, 60.0)
        assertTrue(far > pos && far < 60.0)
        assertEquals(0.0, PagerPhysics.rubberBand(Double.NaN, 60.0), 0.0)
        assertEquals(0.0, PagerPhysics.rubberBand(60.0, 0.0), 0.0)
    }

    @Test
    fun dragMatchesRustGoldens() {
        assertEquals(-150.0, PagerPhysics.drag(0.0, -150.0, 400.0, 1, 2, cfg), 1e-9)
        assertEquals(430.0, PagerPhysics.drag(400.0, 60.0, 400.0, 1, 2, cfg), 1e-9)
        assertEquals(-830.0, PagerPhysics.drag(-800.0, -60.0, 400.0, 1, 2, cfg), 1e-9)
        assertEquals(0.0, PagerPhysics.drag(Double.NaN, 10.0, 400.0, 1, 1, cfg), 0.0)
        assertEquals(0.0, PagerPhysics.drag(0.0, 10.0, 0.0, 1, 1, cfg), 0.0)
    }

    @Test
    fun endMatchesRustGoldens() {
        val opposing = PagerPhysics.end(-220.0, 300.0, 400.0, 3, 3, cfg)
        assertEquals(0, opposing.steps)
        assertEquals(-220.0, opposing.rebasedOffset, 1e-9)

        val fastFlick = PagerPhysics.end(-100.0, -10_000.0, 100.0, 5, 5, cfg)
        assertEquals(3, fastFlick.steps)
        assertEquals(8, fastFlick.before)
        assertEquals(2, fastFlick.after)
        assertEquals(200.0, fastFlick.rebasedOffset, 1e-9)

        val edgeClamped = PagerPhysics.end(-100.0, -10_000.0, 100.0, 5, 1, cfg)
        assertEquals(1, edgeClamped.steps)
        assertEquals(6, edgeClamped.before)
        assertEquals(0, edgeClamped.after)

        assertEquals(1, PagerPhysics.end(-250.0, Double.NaN, 400.0, 2, 2, cfg).steps)
    }

    @Test
    fun halfStrideRoundsAwayFromZeroLikeRust() {
        assertEquals(pagerEnd(-600.0, 0.0, 1200.0, 0, 3, cfg), PagerPhysics.end(-600.0, 0.0, 1200.0, 0, 3, cfg))
        assertEquals(1, PagerPhysics.end(-600.0, 0.0, 1200.0, 0, 3, cfg).steps)
        assertEquals(-1, PagerPhysics.end(600.0, 0.0, 1200.0, 3, 0, cfg).steps)
        assertEquals(1.0, PagerPhysics.roundHalfAwayFromZero(0.5), 0.0)
        assertEquals(-1.0, PagerPhysics.roundHalfAwayFromZero(-0.5), 0.0)
        assertEquals(3.0, PagerPhysics.roundHalfAwayFromZero(2.5), 0.0)
        assertEquals(0.0, PagerPhysics.roundHalfAwayFromZero(0.49999999999999994), 0.0)
    }

    @Test
    fun randomizedInputsMatchRustBitForBit() {
        val random = Random(9727)
        repeat(4_000) {
            val distance = number(random)
            val reach = number(random)
            assertEquals(pagerRubberBand(distance, reach).toRawBits(), PagerPhysics.rubberBand(distance, reach).toRawBits())

            val config = config(random)
            val base = number(random)
            val translation = number(random)
            val stride = number(random)
            val before = count(random)
            val after = count(random)
            assertEquals(
                pagerDrag(base, translation, stride, before, after, config).toRawBits(),
                PagerPhysics.drag(base, translation, stride, before, after, config).toRawBits(),
            )

            val velocity = number(random)
            assertEquals(
                pagerEnd(base, velocity, stride, before, after, config),
                PagerPhysics.end(base, velocity, stride, before, after, config),
            )
        }
    }

    @Test
    fun swipePhysicsStillAgreesWithRustBackedResults() {
        val random = Random(4242)
        repeat(2_000) {
            val width = random.nextDouble(1.0, 1600.0).toFloat()
            val rubber = random.nextDouble(1.0, 240.0).toFloat()
            val raw = random.nextDouble(-3.0 * width, 3.0 * width).toFloat()
            val hasLeft = random.nextBoolean()
            val hasRight = random.nextBoolean()
            val config = cfg.copy(rubberReach = rubber.toDouble(), maximumSteps = 1)
            val rust = pagerDrag(0.0, raw.toDouble(), width.toDouble(), if (hasLeft) 1 else 0, if (hasRight) 1 else 0, config).toFloat()
            val expected = when {
                hasLeft && rust > width -> width
                hasRight && rust < -width -> -width
                else -> rust
            }
            assertEquals(expected.toRawBits(), TabSwipePhysics.resolvedOffset(raw, hasLeft, hasRight, width, rubber).toRawBits())
        }
    }

    private fun number(random: Random): Double = when (random.nextInt(14)) {
        0 -> Double.NaN
        1 -> Double.POSITIVE_INFINITY
        2 -> Double.NEGATIVE_INFINITY
        3 -> 0.0
        4 -> -0.0
        5 -> random.nextDouble(-1e9, 1e9)
        6 -> (random.nextInt(-12, 13) * 100).toDouble()
        else -> random.nextDouble(-5_000.0, 5_000.0)
    }

    private fun count(random: Random): Int = when (random.nextInt(10)) {
        0 -> Int.MIN_VALUE
        1 -> Int.MAX_VALUE
        2 -> -random.nextInt(1, 5)
        else -> random.nextInt(0, 8)
    }

    private fun config(random: Random): PagerConfig = if (random.nextInt(3) == 0) {
        cfg
    } else {
        PagerConfig(
            maximumVelocity = number(random),
            projection = number(random) / 1000.0,
            opposingTolerance = number(random),
            rubberReach = number(random),
            gap = 12.0,
            maximumSteps = count(random),
        )
    }
}
