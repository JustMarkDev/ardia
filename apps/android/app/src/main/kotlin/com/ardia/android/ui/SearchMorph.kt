package com.ardia.android.ui

import androidx.compose.animation.core.AnimationSpec
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onGloballyPositioned
import com.ardia.android.browse.SearchOrigin
import kotlin.math.max

class SearchAnchors {
    private val rects = HashMap<SearchOrigin, Rect>()

    fun note(origin: SearchOrigin, rect: Rect) {
        if (rect.width > 0f && rect.height > 0f) rects[origin] = rect
    }

    fun rect(origin: SearchOrigin): Rect? = rects[origin]

    fun forget(origin: SearchOrigin) {
        rects.remove(origin)
    }

    companion object {
        val app = SearchAnchors()
    }
}

val LocalSearchAnchors = staticCompositionLocalOf { SearchAnchors.app }

fun Modifier.searchAnchor(origin: SearchOrigin): Modifier = composed {
    val anchors = LocalSearchAnchors.current
    val placed = remember { PlacedRect() }
    this
        .onGloballyPositioned { coordinates ->
            val bounds = coordinates.rootRect()
            placed.rect = bounds
            anchors.note(origin, bounds)
        }
        .pointerInput(origin, anchors) {
            awaitEachGesture {
                awaitFirstDown(requireUnconsumed = false, pass = PointerEventPass.Initial)
                placed.rect?.let { anchors.note(origin, it) }
            }
        }
}

private class PlacedRect(var rect: Rect? = null)

object SearchMorph {
    const val SCRIM_ALPHA = 0.32f
    const val NO_ANCHOR_WIDTH_SHARE = 0.6f
    const val TUCK_DROP = 36f
    private const val FIELD_REVEAL_FROM = 0.6f

    fun openSpec(reduceMotion: Boolean): AnimationSpec<Float> =
        if (reduceMotion) BrowserMotion.fade.spec() else BrowserMotion.snap.spec(visibilityThreshold = 0.001f)

    fun leadFrame(anchor: Rect?, field: Rect): Rect {
        if (anchor != null && anchor.width > 0f && anchor.height > 0f) return anchor
        val width = field.width * NO_ANCHOR_WIDTH_SHARE
        val left = field.center.x - width / 2f
        val top = field.top + TUCK_DROP
        return Rect(left, top, left + width, top + field.height)
    }

    fun morphFrame(lead: Rect, field: Rect, progress: Float): Rect {
        val left = lead.left + (field.left - lead.left) * progress
        val top = lead.top + (field.top - lead.top) * progress
        val width = max(lead.width + (field.width - lead.width) * progress, 0f)
        val height = max(lead.height + (field.height - lead.height) * progress, 0f)
        return Rect(left, top, left + width, top + height)
    }

    fun scrimAlpha(dim: Float): Float = dim.coerceIn(0f, 1f) * SCRIM_ALPHA

    private fun smoothStep(value: Float): Float {
        val t = value.coerceIn(0f, 1f)
        return t * t * (3f - 2f * t)
    }

    fun fieldAlpha(anchored: Boolean, progress: Float): Float =
        if (!anchored) 1f else smoothStep((progress - FIELD_REVEAL_FROM) / (1f - FIELD_REVEAL_FROM))

    fun capsuleAlpha(progress: Float): Float =
        smoothStep(progress / FIELD_REVEAL_FROM) * (1f - fieldAlpha(anchored = true, progress))

    fun riseOffset(progress: Float, height: Float): Float = (1f - progress.coerceIn(0f, 1f)) * height / 3f
}
