package com.ardia.android.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import kotlin.math.pow

class DeckPhysicsTest {
    private val spacing = 500f

    @Test
    fun scrollInsideTheDeckFollowsTheFingerExactly() {
        assertEquals(2f, DeckPhysics.rubberBand(2f, count = 5), 0f)
        assertEquals(1.5f, DeckPhysics.scrollDuringDrag(start = 2f, dx = 250f, spacing = spacing, count = 5), 0.0001f)
    }

    @Test
    fun edgesResistWithTheIosPowerCurve() {
        val past = 1.6f
        assertEquals(-(past.pow(0.7f)) * 0.35f, DeckPhysics.rubberBand(-past, count = 5), 0.0001f)
        assertEquals(4f + past.pow(0.7f) * 0.35f, DeckPhysics.rubberBand(4f + past, count = 5), 0.0001f)
        val near = -DeckPhysics.rubberBand(-0.1f, count = 5)
        val far = -DeckPhysics.rubberBand(-4f, count = 5)
        assertTrue(near > 0.1f * 0.35f)
        assertTrue(far < 4f * 0.35f)
        assertEquals(0f, DeckPhysics.rubberBand(0.3f, count = 1) - 0.3f.pow(0.7f) * 0.35f, 0.0001f)
    }

    @Test
    fun flingsProjectWithTheIosFactorAndClamp() {
        assertEquals(2, DeckPhysics.settleTarget(scroll = 2.2f, velocity = 0f, spacing = spacing, count = 10))
        assertEquals(1, DeckPhysics.settleTarget(scroll = 2f, velocity = 1000f, spacing = spacing, count = 10))
        assertEquals(3, DeckPhysics.settleTarget(scroll = 2f, velocity = -1000f, spacing = spacing, count = 10))
        assertEquals(0, DeckPhysics.settleTarget(scroll = 5f, velocity = 1_000_000f, spacing = spacing, count = 20) - 0)
        assertEquals(9, DeckPhysics.settleTarget(scroll = 5f, velocity = -1_000_000f, spacing = spacing, count = 10))
        assertEquals(0, DeckPhysics.settleTarget(scroll = 0f, velocity = 0f, spacing = spacing, count = 0))
        assertEquals(0.48f, DeckPhysics.PROJECTION, 0f)
    }

    @Test
    fun hardFlingsTravelAtMostEightCards() {
        assertEquals(12, DeckPhysics.settleTarget(scroll = 20f, velocity = 1_000_000f, spacing = spacing, count = 40))
    }

    @Test
    fun settleHandsOffTheFingerVelocityInCardsPerSecond() {
        assertEquals(-2f, DeckPhysics.settleVelocity(1000f, spacing), 0f)
        assertEquals(1f, DeckPhysics.settleSpring.dampingRatio, 0f)
    }

    @Test
    fun onlyNearbyCardsMount() {
        assertTrue(DeckPhysics.mounted(relative = -8.5f, leading = 10f, width = 1080f))
        assertTrue(!DeckPhysics.mounted(relative = -9f, leading = 10f, width = 1080f))
        assertTrue(!DeckPhysics.mounted(relative = 3f, leading = 1200f, width = 1080f))
    }
}
