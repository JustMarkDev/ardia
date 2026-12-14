package com.ardia.android.ui

import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class TabSwipeTest {
    private val width = 1080f
    private val rubberLimit = 180f

    @Test
    fun resolvedOffsetClampsToWidthWithNeighbourAndRubberBandsAtEdge() {
        assertEquals(400f, TabSwipePhysics.resolvedOffset(400f, hasLeft = true, hasRight = false, width = width, rubberLimit = rubberLimit), 0.01f)
        assertEquals(width, TabSwipePhysics.resolvedOffset(1500f, hasLeft = true, hasRight = false, width = width, rubberLimit = rubberLimit), 0.01f)
        val banded = TabSwipePhysics.resolvedOffset(400f, hasLeft = false, hasRight = true, width = width, rubberLimit = rubberLimit)
        assertTrue(banded > 0f && banded < rubberLimit)
        val bandedNegative = TabSwipePhysics.resolvedOffset(-400f, hasLeft = true, hasRight = false, width = width, rubberLimit = rubberLimit)
        assertTrue(bandedNegative < 0f && bandedNegative > -rubberLimit)
    }

    @Test
    fun snapTargetCommitsOnDistanceOrFlickAndRejectsOpposingVelocity() {
        val commitAt = 300f
        val opposing = 720f
        assertEquals(1, TabSwipePhysics.snapTarget(350f, 0f, width, hasLeft = true, hasRight = true, commitAt = commitAt, opposingVelocity = opposing))
        assertEquals(-1, TabSwipePhysics.snapTarget(-350f, 0f, width, hasLeft = true, hasRight = true, commitAt = commitAt, opposingVelocity = opposing))
        assertEquals(1, TabSwipePhysics.snapTarget(120f, 2000f, width, hasLeft = true, hasRight = true, commitAt = commitAt, opposingVelocity = opposing))
        assertEquals(0, TabSwipePhysics.snapTarget(350f, -800f, width, hasLeft = true, hasRight = true, commitAt = commitAt, opposingVelocity = opposing))
        assertEquals(0, TabSwipePhysics.snapTarget(350f, 0f, width, hasLeft = false, hasRight = true, commitAt = commitAt, opposingVelocity = opposing))
    }

    @Test
    fun outgoingPoseRecedesWithParallaxAndDimsTowardNeighbour() {
        val mid = TabSwipePhysics.outgoingPose(-width / 2f, width, hasLeft = false, hasRight = true, rubberLimit = rubberLimit)
        assertEquals(-width / 2f * TabSwipePhysics.PARALLAX, mid.x, 0.01f)
        assertEquals(1f - (1f - TabSwipePhysics.RECEDED_SCALE) * 0.5f, mid.scale, 0.001f)
        assertEquals(TabSwipePhysics.RECEDED_DIM * 0.5f, mid.dim, 0.001f)

        val edge = TabSwipePhysics.outgoingPose(90f, width, hasLeft = false, hasRight = true, rubberLimit = rubberLimit)
        assertEquals(90f, edge.x, 0.01f)
        assertEquals(1f - TabSwipePhysics.EDGE_SCALE * 0.5f, edge.scale, 0.001f)
        assertEquals(0f, edge.dim, 0.001f)
    }

    @Test
    fun incomingPoseSlidesFromEdgeAndCrossfadesInReduceMotion() {
        val rightMid = TabSwipePhysics.incomingPose(1, -width / 2f, width, hasLeft = false, hasRight = true)
        assertEquals(width / 2f, rightMid.x, 0.01f)
        assertEquals(1f, rightMid.alpha, 0.001f)
        assertEquals(0.5f, rightMid.shadow, 0.001f)

        val hidden = TabSwipePhysics.incomingPose(-1, -width / 2f, width, hasLeft = true, hasRight = true)
        assertEquals(0f, hidden.alpha, 0.001f)

        val reduced = TabSwipePhysics.incomingPose(1, -width / 2f, width, hasLeft = false, hasRight = true, reduceMotion = true)
        assertEquals(0f, reduced.x, 0.01f)
        assertEquals(0.5f, reduced.alpha, 0.001f)
        assertEquals(0f, reduced.shadow, 0.001f)
    }
}
