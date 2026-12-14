package com.ardia.android.ui

import com.ardia.mobile.ScrollDirection as MobileScrollDirection
import com.ardia.mobile.ScrollOfferInput
import com.ardia.mobile.ScrollOfferResult
import com.ardia.mobile.ScrollTrackerState
import kotlin.math.abs

object ScrollFoldPhysics {
    const val DEFAULT_THRESHOLD = 24.0
    const val PROJECTION_SECONDS = 0.12

    fun initial(threshold: Double, resizeSettleMs: Long): ScrollTrackerState = ScrollTrackerState(
        direction = MobileScrollDirection.UP,
        anchor = 0.0,
        threshold = if (threshold.isFinite() && threshold > 0.0) threshold else DEFAULT_THRESHOLD,
        resizeSettleMs = resizeSettleMs.coerceAtLeast(0L),
        settlesUntilMs = Long.MIN_VALUE,
        fingerY = 0.0,
        dragDirection = null,
    )

    private fun thresholdOf(state: ScrollTrackerState): Double =
        if (state.threshold.isFinite() && state.threshold > 0.0) state.threshold else DEFAULT_THRESHOLD

    private fun turnTo(state: ScrollTrackerState, anchor: Double, next: MobileScrollDirection): ScrollOfferResult =
        ScrollOfferResult(state.copy(anchor = anchor, direction = next), if (next == state.direction) null else next)

    fun offer(state: ScrollTrackerState, input: ScrollOfferInput): ScrollOfferResult {
        if (!input.offset.isFinite() || !input.contentHeight.isFinite() || !input.viewportHeight.isFinite()) {
            return ScrollOfferResult(state, null)
        }
        val hasBounds = input.contentHeight > 0.0 || input.viewportHeight > 0.0
        val maxOffset = (input.contentHeight - input.viewportHeight).coerceAtLeast(0.0)
        if (input.offset <= 0.0 || (hasBounds && maxOffset <= 0.0)) {
            return turnTo(state, 0.0, MobileScrollDirection.UP)
        }
        val reachedEnd = input.atEnd || (hasBounds && input.offset >= maxOffset - 1.0)
        if (input.unfoldAtEnd && reachedEnd) {
            return turnTo(state, input.offset, MobileScrollDirection.UP)
        }
        val projected = if (input.velocity.isFinite()) input.velocity * PROJECTION_SECONDS else 0.0
        val delta = input.offset - state.anchor + projected
        val heading = if (delta > 0.0) MobileScrollDirection.DOWN else MobileScrollDirection.UP
        val movedByResize = input.nowMs < state.settlesUntilMs && state.dragDirection != heading
        val bouncedOffEnd = !input.unfoldAtEnd && reachedEnd && heading == MobileScrollDirection.UP
        if (movedByResize || bouncedOffEnd) {
            return ScrollOfferResult(state.copy(anchor = input.offset), null)
        }
        val threshold = thresholdOf(state)
        val turned = when (state.direction) {
            MobileScrollDirection.UP -> delta > threshold
            MobileScrollDirection.DOWN -> delta < -threshold
        }
        if (turned) return turnTo(state, input.offset, heading)
        val continuing = when (state.direction) {
            MobileScrollDirection.DOWN -> delta > 0.0
            MobileScrollDirection.UP -> delta < 0.0
        }
        return ScrollOfferResult(if (continuing) state.copy(anchor = input.offset) else state, null)
    }

    fun resized(state: ScrollTrackerState, nowMs: Long): ScrollTrackerState =
        state.copy(settlesUntilMs = saturatingAdd(nowMs, state.resizeSettleMs), dragDirection = null)

    fun touch(state: ScrollTrackerState, y: Double): ScrollTrackerState =
        state.copy(settlesUntilMs = Long.MIN_VALUE, fingerY = if (y.isFinite()) y else state.fingerY)

    fun drag(state: ScrollTrackerState, y: Double): ScrollTrackerState {
        if (!y.isFinite()) return state
        val travel = state.fingerY - y
        if (abs(travel) <= thresholdOf(state)) return state
        val direction = if (travel > 0.0) MobileScrollDirection.DOWN else MobileScrollDirection.UP
        return state.copy(dragDirection = direction, fingerY = y)
    }

    fun release(state: ScrollTrackerState): ScrollTrackerState = state.copy(dragDirection = null)

    fun reset(state: ScrollTrackerState): ScrollTrackerState = state.copy(direction = MobileScrollDirection.UP, anchor = 0.0)

    fun snapTo(state: ScrollTrackerState, offset: Double): ScrollTrackerState =
        state.copy(direction = MobileScrollDirection.UP, anchor = if (offset.isFinite()) offset else state.anchor)

    fun moveAnchor(state: ScrollTrackerState, offset: Double): ScrollTrackerState =
        if (offset.isFinite()) state.copy(anchor = offset) else state

    private fun saturatingAdd(a: Long, b: Long): Long {
        val sum = a + b
        return when {
            b > 0L && sum < a -> Long.MAX_VALUE
            b < 0L && sum > a -> Long.MIN_VALUE
            else -> sum
        }
    }
}

class ScrollFoldTracker(thresholdDp: Double = 24.0, resizeSettleMs: Long = 1_000L) {
    private var state: ScrollTrackerState = ScrollFoldPhysics.initial(thresholdDp, resizeSettleMs)
    private var lastOffset = Double.NaN
    private var lastTimeMs = Long.MIN_VALUE
    private var lastViewportHeight: Double? = null
    private var awaitingPostNavigationScroll = false

    val direction: MobileScrollDirection
        get() = state.direction

    fun noteViewportHeight(viewportHeightDp: Double, nowMs: Long) {
        if (viewportHeightDp <= 0.0) return
        val prev = lastViewportHeight
        if (prev != null && abs(viewportHeightDp - prev) > 0.5) {
            state = ScrollFoldPhysics.resized(state, nowMs)
        }
        lastViewportHeight = viewportHeightDp
    }

    fun offer(
        offsetDp: Double,
        atEnd: Boolean,
        nowMs: Long,
        contentHeightDp: Double = 0.0,
        viewportHeightDp: Double = 0.0,
    ): MobileScrollDirection {
        noteViewportHeight(viewportHeightDp, nowMs)
        val velocity = if (lastOffset.isFinite() && lastTimeMs != Long.MIN_VALUE) {
            val dtMs = nowMs - lastTimeMs
            if (dtMs in 1..250) (offsetDp - lastOffset) * 1000.0 / dtMs.toDouble() else 0.0
        } else {
            0.0
        }
        lastOffset = offsetDp
        lastTimeMs = nowMs
        state = ScrollFoldPhysics.offer(
            state,
            ScrollOfferInput(
                offset = offsetDp,
                contentHeight = contentHeightDp,
                viewportHeight = if (contentHeightDp > 0.0) viewportHeightDp else 0.0,
                velocity = velocity,
                atEnd = atEnd,
                unfoldAtEnd = true,
                nowMs = nowMs,
            ),
        ).state
        return state.direction
    }

    fun sample(
        offsetDp: Double,
        atEnd: Boolean,
        engineDirection: MobileScrollDirection,
        nowMs: Long,
        viewportHeightDp: Double = 0.0,
    ): MobileScrollDirection {
        noteViewportHeight(viewportHeightDp, nowMs)
        if (awaitingPostNavigationScroll && offsetDp > state.threshold && engineDirection == MobileScrollDirection.UP) {
            snapTo(offsetDp)
            return MobileScrollDirection.UP
        }
        if (lastOffset.isFinite() && abs(offsetDp - lastOffset) < 0.01) {
            if (atEnd || engineDirection == MobileScrollDirection.UP) {
                snapTo(offsetDp)
                return MobileScrollDirection.UP
            }
            state = state.copy(direction = MobileScrollDirection.DOWN, anchor = offsetDp)
            lastOffset = offsetDp
            lastTimeMs = Long.MIN_VALUE
            return MobileScrollDirection.DOWN
        }
        awaitingPostNavigationScroll = false
        return offer(offsetDp = offsetDp, atEnd = atEnd, nowMs = nowMs)
    }

    fun snapTo(offsetDp: Double) {
        state = ScrollFoldPhysics.snapTo(state, offsetDp)
        lastOffset = offsetDp
        lastTimeMs = Long.MIN_VALUE
    }

    fun moveAnchor(offsetDp: Double) {
        state = ScrollFoldPhysics.moveAnchor(state, offsetDp)
        lastOffset = offsetDp
        lastTimeMs = Long.MIN_VALUE
    }

    fun reset() {
        state = ScrollFoldPhysics.reset(state)
        lastOffset = Double.NaN
        lastTimeMs = Long.MIN_VALUE
        lastViewportHeight = null
        awaitingPostNavigationScroll = true
    }
}
