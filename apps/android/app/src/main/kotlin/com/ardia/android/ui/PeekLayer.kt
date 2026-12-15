package com.ardia.android.ui

import androidx.activity.compose.PredictiveBackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.Orientation
import androidx.compose.foundation.gestures.draggable
import androidx.compose.foundation.gestures.rememberDraggableState
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.safeDrawing
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalLayoutDirection
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.paneTitle
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.LayoutDirection
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.ardia.android.browse.Browser
import com.ardia.android.browse.Peek
import com.ardia.android.theme.MaterialType
import com.ardia.browser.Page
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.design.LocalReduceMotion
import com.ardia.design.Motion
import com.ardia.phone.PageFrame
import kotlin.coroutines.cancellation.CancellationException
import kotlinx.coroutines.launch

object PeekWords {
    const val PEEK = "Peek"
    const val OPEN_AS_TAB = "Open as Tab"
    const val CLOSE = "Close Peek"
    const val PANE = "Link Peek"
}

@Composable
fun PeekLayer(browser: Browser, browsing: Boolean) {
    val peek by browser.peek.collectAsState()
    val reduceMotion = LocalReduceMotion.current
    var shown by remember { mutableStateOf<Peek?>(null) }
    val appear = remember { Animatable(0f) }
    val drag = remember { Animatable(0f) }
    var back by remember { mutableFloatStateOf(0f) }
    LaunchedEffect(peek) {
        val next = peek
        if (next != null) {
            if (shown?.id != next.id) {
                appear.snapTo(0f)
                drag.snapTo(0f)
                back = 0f
            }
            shown = next
            if (reduceMotion) appear.snapTo(1f) else appear.animateTo(1f, tween(PeekMotion.ENTER_MILLIS, easing = EmphasizedDecelerate))
            return@LaunchedEffect
        }
        val leaving = shown ?: return@LaunchedEffect
        val lingers = browsing && leaving.page.view.value != null
        if (lingers && !reduceMotion) appear.animateTo(0f, tween(PeekMotion.EXIT_MILLIS, easing = EmphasizedAccelerate))
        shown = null
        appear.snapTo(0f)
        drag.snapTo(0f)
        back = 0f
    }
    val current = shown ?: return
    val fullscreen = current.page.fullscreen.collectAsState().value
    PredictiveBackHandler(enabled = peek != null && fullscreen == null) { progress ->
        try {
            progress.collect { event -> back = event.progress }
            browser.closePeek()
        } catch (cancelled: CancellationException) {
            back = 0f
            throw cancelled
        }
    }
    val scheme = MaterialTheme.colorScheme
    val density = LocalDensity.current
    val direction = LocalLayoutDirection.current
    val insets = WindowInsets.safeDrawing
    val scope = rememberCoroutineScope()
    BoxWithConstraints(Modifier.fillMaxSize()) {
        val left = insets.getLeft(density, direction) / density.density
        val right = insets.getRight(density, direction) / density.density
        val frame = PeekLayout.card(
            windowWidth = maxWidth.value,
            windowHeight = maxHeight.value,
            insetTop = insets.getTop(density) / density.density,
            insetBottom = insets.getBottom(density) / density.density,
            insetStart = if (direction == LayoutDirection.Ltr) left else right,
            insetEnd = if (direction == LayoutDirection.Ltr) right else left,
        )
        val heightPx = with(density) { frame.height.dp.toPx() }
        val closing = peek == null
        Box(
            Modifier
                .fillMaxSize()
                .drawBehind { drawRect(scheme.scrim, alpha = PeekMotion.scrimAlpha(appear.value * (1f - back), drag.value, heightPx)) }
                .clickable(
                    interactionSource = remember { MutableInteractionSource() },
                    indication = null,
                    enabled = !closing,
                    onClickLabel = PeekWords.CLOSE,
                    onClick = browser::closePeek,
                ),
        )
        Surface(
            modifier = Modifier
                .offset(x = frame.left.dp, y = frame.top.dp)
                .size(frame.width.dp, frame.height.dp)
                .graphicsLayer {
                    val scale = PeekMotion.scale(appear.value, back, reduceMotion)
                    scaleX = scale
                    scaleY = scale
                    alpha = appear.value
                    translationY = drag.value
                }
                .semantics { paneTitle = PeekWords.PANE },
            shape = Corners.card,
            color = scheme.surface,
            shadowElevation = 8.dp,
        ) {
            Column(Modifier.fillMaxSize()) {
                PeekHeader(
                    peek = current,
                    enabled = !closing,
                    onDrag = { delta -> scope.launch { drag.snapTo(PeekMotion.dragOffset(drag.value, delta)) } },
                    onDragStopped = { velocity ->
                        val velocityDp = velocity / density.density
                        val offsetDp = drag.value / density.density
                        if (PeekMotion.dismissesDrag(offsetDp, velocityDp, frame.height)) browser.closePeek()
                        else scope.launch { drag.animateTo(0f, Motion.snappy.spec()) }
                    },
                    onClose = browser::closePeek,
                    onOpenAsTab = browser::openPeekAsTab,
                )
                PeekPage(current.page, Modifier.fillMaxWidth().weight(1f))
            }
        }
    }
}

@Composable
private fun PeekHeader(
    peek: Peek,
    enabled: Boolean,
    onDrag: (Float) -> Unit,
    onDragStopped: (Float) -> Unit,
    onClose: () -> Unit,
    onOpenAsTab: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val state = peek.page.state.collectAsState().value
    val url = state.url ?: peek.url
    val host = shownHost(url).ifEmpty { url }
    val title = state.title.trim().ifEmpty { host }
    val dragState = rememberDraggableState(onDrag)
    Column(
        Modifier
            .fillMaxWidth()
            .draggable(dragState, Orientation.Vertical, enabled = enabled, onDragStopped = { velocity -> onDragStopped(velocity) }),
    ) {
        Box(Modifier.fillMaxWidth().padding(top = 6.dp), contentAlignment = Alignment.Center) {
            Box(
                Modifier
                    .width(32.dp)
                    .height(4.dp)
                    .clip(Corners.pill)
                    .background(scheme.onSurfaceVariant.copy(alpha = 0.4f)),
            )
        }
        Row(
            Modifier.fillMaxWidth().height(52.dp).padding(start = 4.dp, end = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            BarIconButton(ArdiaSymbols.xmark, PeekWords.CLOSE, onClose, enabled = enabled)
            if (peek.isPrivate) Symbol(ArdiaSymbols.eyes, size = 18.dp, tint = scheme.onSurfaceVariant)
            Column(Modifier.weight(1f).semantics(mergeDescendants = true) { contentDescription = "$title, $host" }) {
                Text(title, style = MaterialType.titleSmall, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
                if (title != host) Text(host, style = MaterialType.bodySmall, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
            }
            FilledTonalButton(onClick = onOpenAsTab, enabled = enabled) {
                Text(PeekWords.OPEN_AS_TAB, style = MaterialType.labelLarge, maxLines = 1)
            }
        }
        Box(Modifier.fillMaxWidth().height(2.dp)) {
            if (state.isLoading) LinearProgressIndicator(progress = { state.progress.coerceIn(0f, 1f) }, modifier = Modifier.fillMaxSize())
        }
    }
}

@Composable
private fun PeekPage(page: Page, modifier: Modifier) {
    val view by page.view.collectAsState()
    AndroidView(
        factory = { context -> PageFrame(context).apply { pullToRefresh = false } },
        update = { frame ->
            frame.page = page
            frame.swipeMode = PEEK_SWIPE_MODE
            frame.show(view)
        },
        onRelease = { frame -> frame.release() },
        modifier = modifier,
    )
}

private const val PEEK_SWIPE_MODE = "off"
