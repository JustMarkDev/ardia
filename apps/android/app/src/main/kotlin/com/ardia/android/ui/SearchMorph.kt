package com.ardia.android.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.AnimationSpec
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.pointer.PointerEventPass
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.layout
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.SearchOrigin
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSpring
import com.ardia.design.SwiftEasing
import kotlin.math.max
import kotlin.math.roundToInt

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
    const val DIM_MILLIS = 200
    const val NO_ANCHOR_WIDTH_SHARE = 0.6f
    const val TUCK_DROP = 36f
    const val FIELD_REVEAL_FROM = 0.85f

    val rise = ArdiaSpring(response = 0.39f, dampingFraction = 1f)

    fun dimSpec(): AnimationSpec<Float> = tween(DIM_MILLIS, easing = SwiftEasing.easeOut)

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

    fun fieldAlpha(anchored: Boolean, progress: Float): Float =
        if (!anchored) 1f else ((progress - FIELD_REVEAL_FROM) / (1f - FIELD_REVEAL_FROM)).coerceIn(0f, 1f)

    fun riseOffset(progress: Float, height: Float): Float = (1f - progress.coerceIn(0f, 1f)) * height / 3f
}

@Composable
fun SearchMorphGhost(lead: Rect, field: () -> Rect?, origin: () -> Offset, progress: Animatable<Float, *>, text: String) {
    val scheme = MaterialTheme.colorScheme
    Box(
        Modifier
            .layout { measurable, _ ->
                val target = field()
                val frame = if (target == null) lead else SearchMorph.morphFrame(lead, target, progress.value)
                val width = frame.width.roundToInt().coerceAtLeast(0)
                val height = frame.height.roundToInt().coerceAtLeast(0)
                val placeable = measurable.measure(Constraints.fixed(width, height))
                val at = origin()
                layout(0, 0) { placeable.place((frame.left - at.x).roundToInt(), (frame.top - at.y).roundToInt()) }
            }
            .graphicsLayer { alpha = 1f - SearchMorph.fieldAlpha(anchored = true, progress = progress.value) }
            .clip(CircleShape)
            .background(scheme.surfaceContainerHigh),
        contentAlignment = Alignment.CenterStart,
    ) {
        Row(Modifier.padding(horizontal = 16.dp), verticalAlignment = Alignment.CenterVertically) {
            Text(
                text.ifEmpty { "Search or type address" },
                style = MaterialType.bodyLarge,
                color = if (text.isEmpty()) scheme.onSurfaceVariant else scheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}
