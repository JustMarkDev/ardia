package com.ardia.android.ui

import android.os.SystemClock
import android.webkit.WebView
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.ui.input.pointer.positionChange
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
import com.ardia.mobile.BarGestureKind
import com.ardia.mobile.PagerConfig
import com.ardia.mobile.PagerLanding
import com.ardia.mobile.Tab
import com.ardia.mobile.barGestureIntent
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.suspendCancellableCoroutine
import kotlinx.coroutines.withTimeoutOrNull
import kotlin.coroutines.resume
import kotlin.math.abs
import kotlin.math.ceil
import kotlin.math.floor
import kotlin.math.hypot
import kotlin.math.min
import kotlin.math.sign
import kotlin.math.truncate

data class OutgoingPose(val x: Float, val scale: Float, val dim: Float)

data class IncomingPose(val x: Float, val alpha: Float, val shadow: Float)

object PagerPhysics {
    val DEFAULT_CONFIG = PagerConfig(
        maximumVelocity = 4000.0,
        projection = 0.15,
        opposingTolerance = 240.0,
        rubberReach = 60.0,
        gap = 12.0,
        maximumSteps = 3,
    )

    fun rubberBand(distance: Double, rubberReach: Double): Double {
        if (!distance.isFinite() || !rubberReach.isFinite() || rubberReach <= 0.0) return 0.0
        val magnitude = rubberReach * (1.0 - 1.0 / (abs(distance) / rubberReach + 1.0))
        return if (distance < 0.0) -magnitude else magnitude
    }

    fun drag(base: Double, translation: Double, stride: Double, before: Int, after: Int, config: PagerConfig): Double {
        if (!base.isFinite() || !translation.isFinite() || !stride.isFinite() || stride <= 0.0) return 0.0
        val offset = base + translation
        val upper = before.coerceAtLeast(0).toDouble() * stride
        val lower = -after.coerceAtLeast(0).toDouble() * stride
        if (offset > upper) return upper + rubberBand(offset - upper, config.rubberReach)
        if (offset < lower) return lower + rubberBand(offset - lower, config.rubberReach)
        return offset
    }

    fun end(offset: Double, velocity: Double, stride: Double, before: Int, after: Int, config: PagerConfig): PagerLanding {
        val cleanBefore = before.coerceAtLeast(0)
        val cleanAfter = after.coerceAtLeast(0)
        if (!offset.isFinite() || !stride.isFinite() || stride <= 0.0) return PagerLanding(0, 0.0, cleanBefore, cleanAfter)
        val maxVelocity = if (config.maximumVelocity.isFinite() && config.maximumVelocity > 0.0) config.maximumVelocity else DEFAULT_CONFIG.maximumVelocity
        val projection = if (config.projection.isFinite()) config.projection.coerceAtLeast(0.0) else DEFAULT_CONFIG.projection
        val opposing = if (config.opposingTolerance.isFinite()) config.opposingTolerance.coerceAtLeast(0.0) else DEFAULT_CONFIG.opposingTolerance
        val maximumSteps = config.maximumSteps.coerceAtLeast(0)
        val speed = if (velocity.isFinite()) velocity.coerceIn(-maxVelocity, maxVelocity) else 0.0
        val position = -offset / stride
        var steps = saturatedInt(roundHalfAwayFromZero(-(offset + speed * projection) / stride))
        if (speed > opposing) {
            steps = min(steps, saturatedInt(floor(position)))
            if (position > 0.0) steps = steps.coerceAtLeast(0)
        }
        if (speed < -opposing) {
            steps = maxOf(steps, saturatedInt(ceil(position)))
            if (position < 0.0) steps = steps.coerceAtMost(0)
        }
        val clamped = steps.coerceIn(-maximumSteps, maximumSteps).coerceIn(-cleanBefore, cleanAfter)
        return PagerLanding(
            steps = clamped,
            rebasedOffset = offset + clamped.toDouble() * stride,
            before = saturatingAdd(cleanBefore, clamped),
            after = saturatingAdd(cleanAfter, -clamped),
        )
    }

    fun roundHalfAwayFromZero(value: Double): Double {
        val whole = truncate(value)
        return if (abs(value - whole) >= 0.5) whole + sign(value) else whole
    }

    private fun saturatedInt(value: Double): Int =
        if (value.isFinite()) value.coerceIn(Int.MIN_VALUE.toDouble(), Int.MAX_VALUE.toDouble()).toInt() else 0

    private fun saturatingAdd(a: Int, b: Int): Int = (a.toLong() + b.toLong()).coerceIn(Int.MIN_VALUE.toLong(), Int.MAX_VALUE.toLong()).toInt()
}

object TabSwipePhysics {
    const val RUBBER_LIMIT_DP = 60f
    const val PARALLAX = 0.3f
    const val RECEDED_SCALE = 0.92f
    const val RECEDED_DIM = 0.32f
    const val EDGE_SCALE = 0.03f
    const val COMMIT_FRACTION = 0.5f
    const val OPPOSING_VELOCITY_DP = 240f
    const val MAX_VELOCITY_DP = 4000f
    const val LANDED_WITHIN_DP = 4f

    fun resolvedOffset(raw: Float, hasLeft: Boolean, hasRight: Boolean, width: Float, rubberLimit: Float): Float {
        if (width <= 0f) return 0f
        val config = PagerPhysics.DEFAULT_CONFIG.copy(rubberReach = rubberLimit.toDouble(), maximumSteps = 1)
        val dragged = PagerPhysics.drag(
            base = 0.0,
            translation = raw.toDouble(),
            stride = width.toDouble(),
            before = if (hasLeft) 1 else 0,
            after = if (hasRight) 1 else 0,
            config = config,
        ).toFloat()
        return when {
            hasLeft && dragged > width -> width
            hasRight && dragged < -width -> -width
            else -> dragged
        }
    }

    fun snapTarget(
        offset: Float,
        velocity: Float,
        width: Float,
        hasLeft: Boolean,
        hasRight: Boolean,
        commitAt: Float,
        opposingVelocity: Float,
        maxVelocity: Float = Float.MAX_VALUE,
    ): Int {
        if (width <= 0f) return 0
        val stride = if (commitAt > 0f) (commitAt * 2f).toDouble() else width.toDouble()
        val defaults = PagerPhysics.DEFAULT_CONFIG
        val config = defaults.copy(
            maximumVelocity = if (maxVelocity.isFinite() && maxVelocity > 0f) maxVelocity.toDouble() else defaults.maximumVelocity,
            opposingTolerance = opposingVelocity.toDouble(),
            maximumSteps = 1,
        )
        val landing = PagerPhysics.end(
            offset = offset.toDouble(),
            velocity = velocity.toDouble(),
            stride = stride,
            before = if (hasLeft) 1 else 0,
            after = if (hasRight) 1 else 0,
            config = config,
        )
        return -landing.steps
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
        val target = TabSwipePhysics.snapTarget(offset.value, velocity, span, left != null, right != null, commitAt, opposingVelocity, maxVelocity)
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

fun Modifier.tabSwipeGesture(
    pager: TabSwipeController,
    onStep: (Int) -> Unit,
    onSwipeUp: (() -> Unit)? = null,
): Modifier = composed {
    val density = LocalDensity.current
    val haptics = LocalHapticFeedback.current
    val currentStep by rememberUpdatedState(onStep)
    val currentSwipeUp by rememberUpdatedState(onSwipeUp)
    var dragSpan by remember { mutableFloatStateOf(0f) }
    val rubberLimit = with(density) { TabSwipePhysics.RUBBER_LIMIT_DP.dp.toPx() }
    val opposingVelocity = with(density) { TabSwipePhysics.OPPOSING_VELOCITY_DP.dp.toPx() }
    val maxVelocity = with(density) { TabSwipePhysics.MAX_VELOCITY_DP.dp.toPx() }
    val landedWithin = with(density) { TabSwipePhysics.LANDED_WITHIN_DP.dp.toPx() }
    val upAt = with(density) { 36.dp.toPx() }
    this
        .onSizeChanged { dragSpan = it.width.toFloat() }
        .pointerInput(pager) {
            val tracker = VelocityTracker()
            val slop = viewConfiguration.touchSlop
            awaitEachGesture {
                val down = awaitFirstDown(requireUnconsumed = false)
                var totalX = 0f
                var totalY = 0f
                var intent = BarGestureKind.NONE
                var active = true
                while (active) {
                    val event = awaitPointerEvent()
                    val change = event.changes.firstOrNull { it.id == down.id }
                    if (change == null) {
                        if (intent == BarGestureKind.PAGER) pager.cancelDrag()
                        break
                    }
                    if (change.isConsumed) {
                        if (intent == BarGestureKind.PAGER) pager.cancelDrag()
                        break
                    }
                    if (!change.pressed) {
                        when (intent) {
                            BarGestureKind.PAGER -> {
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
                            }
                            BarGestureKind.DECK_PULL -> {
                                if (-totalY > upAt) currentSwipeUp?.invoke()
                            }
                            BarGestureKind.NONE -> {}
                        }
                        break
                    }
                    val delta = change.positionChange()
                    totalX += delta.x
                    totalY += delta.y
                    if (intent == BarGestureKind.NONE) {
                        if (hypot(totalX, totalY) > slop) {
                            intent = barGestureIntent(
                                dx = totalX.toDouble(),
                                dy = totalY.toDouble(),
                                pullEnabled = currentSwipeUp != null,
                                pagerEnabled = true,
                            )
                            when (intent) {
                                BarGestureKind.PAGER -> {
                                    tracker.resetTracking()
                                    pager.beginDrag()
                                    change.consume()
                                    tracker.addPosition(change.uptimeMillis, change.position)
                                    pager.dragBy(totalX, rubberLimit)
                                }
                                BarGestureKind.DECK_PULL -> change.consume()
                                BarGestureKind.NONE -> active = false
                            }
                        }
                    } else if (intent == BarGestureKind.PAGER) {
                        change.consume()
                        tracker.addPosition(change.uptimeMillis, change.position)
                        pager.dragBy(delta.x, rubberLimit)
                    } else if (intent == BarGestureKind.DECK_PULL) {
                        change.consume()
                    }
                }
            }
        }
}

@Composable
fun TabSwipeCard(
    browser: Browser,
    tab: Tab,
    pictureRevision: Long,
    modifier: Modifier = Modifier,
    edgeShadowSide: Int = 0,
    edgeShadowAlpha: () -> Float = { 0f },
) {
    val scheme = MaterialTheme.colorScheme
    var picture by remember(tab.id) { mutableStateOf<ImageBitmap?>(browser.pictures.cached(tab.id)) }
    LaunchedEffect(tab.id, tab.snapshotFile, pictureRevision) {
        picture = browser.pictures.load(tab.id, tab.snapshotFile) ?: picture
    }
    val title = tab.title.ifBlank { shownHost(tab.url).ifBlank { "Untitled Tab" } }
    val tone = parseTone(tab.themeColor)?.let { Color(it) }
    Box(modifier.fillMaxSize()) {
        if (edgeShadowSide != 0) {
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
                        alpha = edgeShadowAlpha().let { if (it > 0.005f) it else 0f }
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
