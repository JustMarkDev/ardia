package com.ardia.android.ui

import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.tween
import androidx.compose.ui.Modifier
import androidx.compose.ui.layout.layout
import androidx.compose.ui.unit.Constraints
import com.ardia.design.ArdiaSpring
import com.ardia.design.SwiftEasing
import kotlin.math.max
import kotlin.math.min
import kotlin.math.pow
import kotlin.math.roundToInt

fun Modifier.layoutWidth(width: () -> Float): Modifier = layout { measurable, constraints ->
    val shown = width().roundToInt().coerceIn(0, constraints.maxWidth)
    val placeable = measurable.measure(Constraints(minWidth = shown, maxWidth = shown, minHeight = constraints.minHeight, maxHeight = constraints.maxHeight))
    layout(shown, placeable.height) { placeable.place(0, 0) }
}

object DeckPhysics {
    const val PROJECTION = 0.48f
    const val MAX_CARDS = 8f
    const val MOUNT_REACH = 9
    const val EDGE_EXPONENT = 0.7f
    const val EDGE_SHARE = 0.35f
    const val REDUCED_SETTLE_MILLIS = 150

    val settleSpring = ArdiaSpring(response = 0.26f, dampingFraction = 1f)

    fun rubberBand(scroll: Float, count: Int): Float {
        val upper = max(count - 1, 0).toFloat()
        return when {
            scroll < 0f -> -(-scroll).pow(EDGE_EXPONENT) * EDGE_SHARE
            scroll > upper -> upper + (scroll - upper).pow(EDGE_EXPONENT) * EDGE_SHARE
            else -> scroll
        }
    }

    fun scrollDuringDrag(start: Float, dx: Float, spacing: Float, count: Int): Float =
        rubberBand(start - dx / max(spacing, 1f), count)

    fun settleTarget(scroll: Float, velocity: Float, spacing: Float, count: Int): Int {
        if (count <= 0) return 0
        val travel = (velocity / max(spacing, 1f) * PROJECTION).coerceIn(-MAX_CARDS, MAX_CARDS)
        return min(max((scroll - travel).roundToInt(), 0), count - 1)
    }

    fun settleVelocity(velocity: Float, spacing: Float, remaining: Float): Float =
        BrowserMotion.landingVelocity(-velocity / max(spacing, 1f), remaining, settleSpring.stiffness)

    fun mounted(relative: Float, leading: Float, width: Float): Boolean = relative > -MOUNT_REACH && leading < width

    fun settleSpec(reduceMotion: Boolean): AnimationSpec<Float> =
        if (reduceMotion) tween(REDUCED_SETTLE_MILLIS, easing = SwiftEasing.easeOut) else settleSpring.spec(visibilityThreshold = 0.0005f)
}
