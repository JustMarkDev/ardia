package com.ardia.android.ui

data class PeekFrame(val left: Float, val top: Float, val width: Float, val height: Float)

object PeekLayout {
    const val MAX_WIDTH = 720f
    const val WIDE_WINDOW = 600f
    const val COMPACT_SIDE = 12f
    const val COMPACT_TOP = 24f
    const val WIDE_MARGIN = 32f
    const val BOTTOM = 12f

    fun card(
        windowWidth: Float,
        windowHeight: Float,
        insetTop: Float,
        insetBottom: Float,
        insetStart: Float,
        insetEnd: Float,
    ): PeekFrame {
        val wide = windowWidth >= WIDE_WINDOW
        val side = if (wide) WIDE_MARGIN else COMPACT_SIDE
        val topGap = if (wide) WIDE_MARGIN else COMPACT_TOP
        val bottomGap = if (wide) WIDE_MARGIN else BOTTOM
        val room = (windowWidth - insetStart - insetEnd - side * 2).coerceAtLeast(0f)
        val width = room.coerceAtMost(MAX_WIDTH)
        val left = insetStart + side + (room - width) / 2f
        val top = insetTop + topGap
        val height = (windowHeight - top - insetBottom - bottomGap).coerceAtLeast(0f)
        return PeekFrame(left, top, width, height)
    }
}

object PeekMotion {
    const val ENTER_MILLIS = 220
    const val EXIT_MILLIS = 180
    const val START_SCALE = 0.92f
    const val BACK_SCALE = 0.9f
    const val SCRIM_ALPHA = 0.32f
    const val DISMISS_FRACTION = 0.2f
    const val DISMISS_VELOCITY = 1200f

    fun scale(appear: Float, back: Float, reduceMotion: Boolean): Float {
        if (reduceMotion) return 1f
        val opened = START_SCALE + (1f - START_SCALE) * appear.coerceIn(0f, 1f)
        val leaving = 1f - (1f - BACK_SCALE) * back.coerceIn(0f, 1f)
        return opened * leaving
    }

    fun scrimAlpha(appear: Float, drag: Float, cardHeight: Float): Float {
        val pulled = if (cardHeight > 0f) (drag / cardHeight).coerceIn(0f, 1f) else 0f
        return SCRIM_ALPHA * appear.coerceIn(0f, 1f) * (1f - pulled)
    }

    fun dragOffset(current: Float, delta: Float): Float = (current + delta).coerceAtLeast(0f)

    fun dismissesDrag(offset: Float, velocity: Float, cardHeight: Float): Boolean {
        if (offset <= 0f) return false
        if (velocity >= DISMISS_VELOCITY) return true
        if (velocity <= -DISMISS_VELOCITY) return false
        return cardHeight > 0f && offset >= cardHeight * DISMISS_FRACTION
    }
}
