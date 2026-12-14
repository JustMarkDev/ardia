package com.ardia.android.ui

import android.os.SystemClock
import android.webkit.WebView
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsTopHeight
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.runtime.withFrameNanos
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.composed
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.parseTone
import com.ardia.browser.Page
import com.ardia.mobile.Tab
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.coroutines.resume
import kotlin.math.abs
import kotlin.math.min

data class OutgoingPose(val x: Float, val scale: Float, val dim: Float)

data class IncomingPose(val x: Float, val alpha: Float, val shadow: Float)

object TabSwipePhysics {
    const val RUBBER_LIMIT_DP = 60f
    const val PARALLAX = 0.3f
    const val RECEDED_SCALE = 0.92f
    const val RECEDED_DIM = 0.32f
    const val EDGE_SCALE = 0.03f
    const val PROJECTION_TIME = 0.12f
    const val COMMIT_FRACTION = 0.5f
    const val OPPOSING_VELOCITY_DP = 240f
    const val MAX_VELOCITY_DP = 4000f
    const val LANDED_WITHIN_DP = 4f

    fun rubberBand(distance: Float, limit: Float): Float {
        if (limit <= 0f) return 0f
        val magnitude = abs(distance)
        val banded = limit * (1f - 1f / (magnitude / limit + 1f))
        return if (distance < 0f) -banded else banded
    }

    fun resolvedOffset(raw: Float, hasLeft: Boolean, hasRight: Boolean, width: Float, rubberLimit: Float): Float = when {
        raw > 0f -> if (hasLeft) raw.coerceAtMost(width) else rubberBand(raw, rubberLimit)
        raw < 0f -> if (hasRight) raw.coerceAtLeast(-width) else rubberBand(raw, rubberLimit)
        else -> 0f
    }

    fun snapTarget(
        offset: Float,
        velocity: Float,
        width: Float,
        hasLeft: Boolean,
        hasRight: Boolean,
        commitAt: Float,
        opposingVelocity: Float,
    ): Int {
        if (width <= 0f) return 0
        val projected = offset + velocity * PROJECTION_TIME
        if (hasLeft && projected > commitAt && velocity > -opposingVelocity) return 1
        if (hasRight && projected < -commitAt && velocity < opposingVelocity) return -1
        return 0
    }

    fun pagerSide(offset: Float, hasLeft: Boolean, hasRight: Boolean): Int = when {
        offset > 0f && hasLeft -> -1
        offset < 0f && hasRight -> 1
        else -> 0
    }

    fun outgoingPose(
        offset: Float,
        width: Float,
        hasLeft: Boolean,
        hasRight: Boolean,
        rubberLimit: Float,
        reduceMotion: Boolean = false,
    ): OutgoingPose {
        if (width <= 0f || reduceMotion) return OutgoingPose(0f, 1f, 0f)
        if (pagerSide(offset, hasLeft, hasRight) == 0) {
            val pull = if (rubberLimit > 0f) min(abs(offset) / rubberLimit, 1f) else 0f
            return OutgoingPose(offset, 1f - EDGE_SCALE * pull, 0f)
        }
        val progress = min(abs(offset) / width, 1f)
        return OutgoingPose(
            x = offset * PARALLAX,
            scale = 1f - (1f - RECEDED_SCALE) * progress,
            dim = RECEDED_DIM * progress,
        )
    }

    fun incomingPose(
        cardSide: Int,
        offset: Float,
        width: Float,
        hasLeft: Boolean,
        hasRight: Boolean,
        reduceMotion: Boolean = false,
    ): IncomingPose {
        if (width <= 0f || pagerSide(offset, hasLeft, hasRight) != cardSide) {
            return IncomingPose(cardSide * width, 0f, 0f)
        }
        val progress = min(abs(offset) / width, 1f)
        if (reduceMotion) return IncomingPose(0f, progress, 0f)
        return IncomingPose(cardSide * width + offset, 1f, 1f - progress)
    }
}

@Stable
class TabSwipeController(private val scope: CoroutineScope) {
    val offset = Animatable(0f)
    var dragging by mutableStateOf(false)
        private set
    var settlingTab by mutableStateOf<Tab?>(null)
        private set
    var width by mutableFloatStateOf(0f)
    var currentTabId by mutableStateOf<String?>(null)
    var left by mutableStateOf<Tab?>(null)
    var right by mutableStateOf<Tab?>(null)
    var reduceMotion by mutableStateOf(false)
    var onWarm: ((String) -> Unit)? = null

    private var raw = 0f
    private var settleJob: Job? = null
    private var warmedSide = 0

    val isActive: Boolean
        get() = dragging || abs(offset.value) > 0.5f || settlingTab != null

    fun beginDrag() {
        settleJob?.cancel()
        settleJob = null
        warmedSide = 0
        if (settlingTab != null) {
            settlingTab = null
            raw = 0f
            scope.launch { offset.snapTo(0f) }
        } else {
            raw = offset.value
        }
        dragging = true
    }

    fun dragBy(delta: Float, rubberLimit: Float) {
        if (width <= 0f) return
        raw += delta
        val resolved = TabSwipePhysics.resolvedOffset(raw, left != null, right != null, width, rubberLimit)
        val side = TabSwipePhysics.pagerSide(resolved, left != null, right != null)
        if (side != 0 && side != warmedSide) {
            warmedSide = side
            val neighbour = if (side < 0) left else right
            neighbour?.let { onWarm?.invoke(it.id) }
        }
        scope.launch { offset.snapTo(resolved) }
    }

    fun endDrag(
        velocityX: Float,
        dragSpan: Float,
        opposingVelocity: Float,
        maxVelocity: Float,
        landedWithin: Float,
        onHaptic: () -> Unit,
        onStep: (Int) -> Unit,
    ) {
        dragging = false
        val span = width
        if (span <= 0f) {
            cancelDrag()
            return
        }
        val velocity = velocityX.coerceIn(-maxVelocity, maxVelocity)
        val commitAt = (if (dragSpan > 0f) dragSpan else span) * TabSwipePhysics.COMMIT_FRACTION
        val target = TabSwipePhysics.snapTarget(offset.value, velocity, span, left != null, right != null, commitAt, opposingVelocity)
        val chosen = when (target) {
            1 -> left
            -1 -> right
            else -> null
        }
        val sourceTabId = currentTabId
        settleJob?.cancel()
        settleJob = scope.launch {
            if (target != 0 && chosen != null) {
                onHaptic()
                onWarm?.invoke(chosen.id)
                if (reduceMotion) {
                    offset.animateTo(target * span, tween(150, easing = Emphasized))
                } else {
                    offset.animateTo(
                        targetValue = target * span,
                        animationSpec = spring(
                            dampingRatio = Spring.DampingRatioNoBouncy,
                            stiffness = Spring.StiffnessMedium,
                            visibilityThreshold = landedWithin,
                        ),
                        initialVelocity = velocity,
                    )
                }
                if (currentTabId != sourceTabId) {
                    offset.snapTo(0f)
                    return@launch
                }
                offset.snapTo(target * span)
                settlingTab = chosen
                onStep(if (target > 0) -1 else 1)
            } else {
                if (reduceMotion) {
                    offset.animateTo(0f, tween(150, easing = Emphasized))
                } else {
                    offset.animateTo(
                        targetValue = 0f,
                        animationSpec = spring(
                            dampingRatio = Spring.DampingRatioNoBouncy,
                            stiffness = Spring.StiffnessMedium,
                            visibilityThreshold = landedWithin,
                        ),
                        initialVelocity = velocity,
                    )
                }
                offset.snapTo(0f)
            }
        }
    }

    fun cancelDrag() {
        dragging = false
        settleJob?.cancel()
        settleJob = scope.launch {
            offset.animateTo(0f, spring(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessMedium))
        }
    }

    fun yieldToSelection(selectedId: String?) {
        currentTabId = selectedId
        if (settlingTab?.id == selectedId) return
        if (!dragging && settleJob?.isActive == true) {
            settleJob?.cancel()
            settleJob = null
            settlingTab = null
            raw = 0f
            scope.launch { offset.snapTo(0f) }
        }
    }

    fun finishSettling() {
        settlingTab = null
        raw = 0f
        if (!dragging) {
            settleJob?.cancel()
            settleJob = null
            scope.launch { offset.snapTo(0f) }
        }
    }
}

@Composable
fun rememberTabSwipeController(): TabSwipeController {
    val scope = rememberCoroutineScope()
    return remember(scope) { TabSwipeController(scope) }
}

fun Modifier.tabSwipeGesture(pager: TabSwipeController, onStep: (Int) -> Unit): Modifier = composed {
    val density = LocalDensity.current
    val haptics = LocalHapticFeedback.current
    val currentStep by rememberUpdatedState(onStep)
    var dragSpan by remember { mutableFloatStateOf(0f) }
    val rubberLimit = with(density) { TabSwipePhysics.RUBBER_LIMIT_DP.dp.toPx() }
    val opposingVelocity = with(density) { TabSwipePhysics.OPPOSING_VELOCITY_DP.dp.toPx() }
    val maxVelocity = with(density) { TabSwipePhysics.MAX_VELOCITY_DP.dp.toPx() }
    val landedWithin = with(density) { TabSwipePhysics.LANDED_WITHIN_DP.dp.toPx() }
    this
        .onSizeChanged { dragSpan = it.width.toFloat() }
        .pointerInput(pager) {
            val tracker = VelocityTracker()
            detectHorizontalDragGestures(
                onDragStart = {
                    tracker.resetTracking()
                    pager.beginDrag()
                },
                onHorizontalDrag = { change, amount ->
                    change.consume()
                    tracker.addPosition(change.uptimeMillis, change.position)
                    pager.dragBy(amount, rubberLimit)
                },
                onDragEnd = {
                    val velocity = tracker.calculateVelocity().x
                    pager.endDrag(
                        velocityX = velocity,
                        dragSpan = dragSpan,
                        opposingVelocity = opposingVelocity,
                        maxVelocity = maxVelocity,
                        landedWithin = landedWithin,
                        onHaptic = { haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove) },
                        onStep = currentStep,
                    )
                },
                onDragCancel = { pager.cancelDrag() },
            )
        }
}

@Composable
fun TabSwipeCard(
    browser: Browser,
    tab: Tab,
    pictureRevision: Long,
    modifier: Modifier = Modifier,
    edgeShadowSide: Int = 0,
    edgeShadowAlpha: Float = 0f,
) {
    val scheme = MaterialTheme.colorScheme
    var picture by remember(tab.id) { mutableStateOf<ImageBitmap?>(browser.pictures.cached(tab.id)) }
    LaunchedEffect(tab.id, tab.snapshotFile, pictureRevision) {
        picture = browser.pictures.load(tab.id, tab.snapshotFile) ?: picture
    }
    val title = tab.title.ifBlank { shownHost(tab.url).ifBlank { "Untitled Tab" } }
    val tone = parseTone(tab.themeColor)?.let { Color(it) }
    Box(modifier.fillMaxSize()) {
        if (edgeShadowSide != 0 && edgeShadowAlpha > 0.005f) {
            val colors = if (edgeShadowSide > 0) {
                listOf(Color.Transparent, Color.Black.copy(alpha = 0.08f), Color.Black.copy(alpha = 0.24f))
            } else {
                listOf(Color.Black.copy(alpha = 0.24f), Color.Black.copy(alpha = 0.08f), Color.Transparent)
            }
            Box(
                Modifier
                    .align(if (edgeShadowSide > 0) Alignment.CenterStart else Alignment.CenterEnd)
                    .fillMaxHeight()
                    .width(18.dp)
                    .graphicsLayer {
                        translationX = if (edgeShadowSide > 0) -size.width else size.width
                        alpha = edgeShadowAlpha
                    }
                    .background(Brush.horizontalGradient(colors)),
            )
        }
        Column(Modifier.fillMaxSize().background(scheme.surface)) {
            Box(Modifier.fillMaxWidth().windowInsetsTopHeight(WindowInsets.statusBars).background(tone ?: scheme.surface))
            Box(Modifier.fillMaxWidth().weight(1f)) {
                val shown = picture
                if (shown != null) {
                    Image(bitmap = shown, contentDescription = null, contentScale = ContentScale.Crop, alignment = Alignment.TopCenter, modifier = Modifier.fillMaxSize())
                } else {
                    TabFace(tab, title, tone)
                }
            }
        }
    }
}

suspend fun awaitWebViewDrawn(page: Page) {
    withTimeoutOrNull(2500L) {
        while (true) {
            val web = page.view.value as? WebView
            if (web == null || !web.isAttachedToWindow || web.width == 0 || web.height == 0) {
                withFrameNanos {}
                continue
            }
            val state = page.state.value
            if (web.contentHeight == 0 && state.isLoading && state.failure == null) {
                delay(32)
                continue
            }
            val visualReady = withTimeoutOrNull(600L) {
                suspendCancellableCoroutine<Boolean> { cont ->
                    val requestId = SystemClock.uptimeMillis()
                    web.postVisualStateCallback(
                        requestId,
                        object : WebView.VisualStateCallback() {
                            override fun onComplete(id: Long) {
                                if (cont.isActive) cont.resume(true)
                            }
                        },
                    )
                }
            } ?: false
            if (!visualReady) return@withTimeoutOrNull
            if (web.contentHeight == 0 && page.state.value.isLoading && page.state.value.failure == null) {
                delay(32)
                continue
            }
            withTimeoutOrNull(150L) {
                suspendCancellableCoroutine<Unit> { cont ->
                    val observer = web.viewTreeObserver
                    if (observer.isAlive) {
                        observer.registerFrameCommitCallback {
                            if (cont.isActive) cont.resume(Unit)
                        }
                        web.invalidate()
                    } else if (cont.isActive) {
                        cont.resume(Unit)
                    }
                }
            }
            return@withTimeoutOrNull
        }
    }
}
