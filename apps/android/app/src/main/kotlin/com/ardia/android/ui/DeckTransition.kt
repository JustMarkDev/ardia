package com.ardia.android.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.Stable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.parseTone
import com.ardia.android.theme.LocalBarLook
import com.ardia.browser.PageState
import com.ardia.design.Corners
import com.ardia.mobile.Tab
import kotlin.math.max
import kotlin.math.roundToInt

data class DeckRect(
    val left: Float,
    val top: Float,
    val width: Float,
    val height: Float,
)

data class DeckTransitionPose(
    val pageFrame: DeckRect,
    val cardFrame: DeckRect,
    val pageCornerDp: Float = 0f,
    val cardCornerDp: Float,
) {
    fun frame(progress: Float): DeckRect {
        val t = if (progress.isFinite()) progress else 0f
        return DeckRect(
            left = pageFrame.left + (cardFrame.left - pageFrame.left) * t,
            top = pageFrame.top + (cardFrame.top - pageFrame.top) * t,
            width = max(pageFrame.width + (cardFrame.width - pageFrame.width) * t, 0f),
            height = max(pageFrame.height + (cardFrame.height - pageFrame.height) * t, 0f),
        )
    }

    fun cornerDp(progress: Float): Float {
        val t = if (progress.isFinite()) progress else 0f
        return max(pageCornerDp + (cardCornerDp - pageCornerDp) * t, 0f)
    }

    fun chromeAlpha(progress: Float): Float =
        ((progress - CHROME_START) / (1f - CHROME_START)).coerceIn(0f, 1f)

    fun backdropAlpha(progress: Float): Float =
        (progress / BACKDROP_END).coerceIn(0f, 1f)

    fun shadowElevationDp(progress: Float, cardElevationDp: Float): Float =
        (cardElevationDp * progress.coerceIn(0f, 1f)).coerceAtLeast(0f)

    companion object {
        private const val CHROME_START = 0.35f
        private const val BACKDROP_END = 0.45f
    }
}

enum class DeckTransitionPhase {
    EnteringDeck,
    OpeningTab,
    SettlingTab,
}

data class ActiveDeckTransition(
    val serial: Long,
    val phase: DeckTransitionPhase,
    val tab: Tab,
    val pose: DeckTransitionPose,
    val cardElevationDp: Float,
    val initialProgress: Float,
)

@Stable
class DeckTransitionController {
    var active by mutableStateOf<ActiveDeckTransition?>(null)
        private set
    val progress = Animatable(0f)
    val overlayAlpha = Animatable(1f)
    private var serial by mutableLongStateOf(0L)
    private var syncedSerial by mutableLongStateOf(0L)

    val isActive: Boolean get() = active != null

    fun currentProgress(): Float {
        val current = active ?: return 0f
        return if (syncedSerial == current.serial) progress.value else current.initialProgress
    }

    fun currentOverlayAlpha(): Float {
        val current = active ?: return 0f
        return if (syncedSerial == current.serial) overlayAlpha.value else 1f
    }

    suspend fun syncTo(transition: ActiveDeckTransition) {
        progress.snapTo(transition.initialProgress)
        overlayAlpha.snapTo(1f)
        syncedSerial = transition.serial
    }

    val isEnteringDeck: Boolean get() = active?.phase == DeckTransitionPhase.EnteringDeck

    val isOpeningTab: Boolean get() = active?.phase == DeckTransitionPhase.OpeningTab

    val isSettlingTab: Boolean get() = active?.phase == DeckTransitionPhase.SettlingTab

    val keepDeckVisible: Boolean
        get() = active?.phase == DeckTransitionPhase.OpeningTab

    val hiddenTabId: String?
        get() = when (active?.phase) {
            DeckTransitionPhase.EnteringDeck, DeckTransitionPhase.OpeningTab -> active?.tab?.id
            DeckTransitionPhase.SettlingTab, null -> null
        }

    fun isHandling(tabId: String?): Boolean {
        val current = active ?: return false
        return tabId != null && current.tab.id == tabId &&
            (current.phase == DeckTransitionPhase.OpeningTab || current.phase == DeckTransitionPhase.SettlingTab)
    }

    fun prepareEnterDeck(
        tab: Tab,
        pageFrame: DeckRect,
        cardFrame: DeckRect,
        cardCornerDp: Float,
        cardElevationDp: Float,
    ) {
        val continuing = active?.let { it.tab.id == tab.id && it.phase == DeckTransitionPhase.OpeningTab } == true
        val start = if (continuing) progress.value.coerceIn(0f, 1f) else 0f
        serial += 1L
        active = ActiveDeckTransition(
            serial = serial,
            phase = DeckTransitionPhase.EnteringDeck,
            tab = tab,
            pose = DeckTransitionPose(
                pageFrame = pageFrame,
                cardFrame = cardFrame,
                pageCornerDp = 0f,
                cardCornerDp = cardCornerDp,
            ),
            cardElevationDp = cardElevationDp,
            initialProgress = start,
        )
    }

    fun startOpenTab(
        tab: Tab,
        pageFrame: DeckRect,
        cardFrame: DeckRect,
        cardCornerDp: Float,
        cardElevationDp: Float,
    ) {
        val continuing = active?.let { it.tab.id == tab.id && it.phase == DeckTransitionPhase.EnteringDeck } == true
        val start = if (continuing) progress.value.coerceIn(0f, 1f) else 1f
        serial += 1L
        active = ActiveDeckTransition(
            serial = serial,
            phase = DeckTransitionPhase.OpeningTab,
            tab = tab,
            pose = DeckTransitionPose(
                pageFrame = pageFrame,
                cardFrame = cardFrame,
                pageCornerDp = 0f,
                cardCornerDp = cardCornerDp,
            ),
            cardElevationDp = cardElevationDp,
            initialProgress = start,
        )
    }

    fun retargetCard(tabId: String, cardFrame: DeckRect, cardCornerDp: Float) {
        val current = active ?: return
        if (current.phase != DeckTransitionPhase.EnteringDeck || current.tab.id != tabId) return
        if (current.pose.cardFrame == cardFrame && current.pose.cardCornerDp == cardCornerDp) return
        active = current.copy(
            pose = current.pose.copy(cardFrame = cardFrame, cardCornerDp = cardCornerDp),
        )
    }

    fun markExpanded(expectedSerial: Long) {
        val current = active ?: return
        if (current.serial != expectedSerial || current.phase != DeckTransitionPhase.OpeningTab) return
        active = current.copy(phase = DeckTransitionPhase.SettlingTab)
    }

    fun finish(expectedSerial: Long) {
        if (active?.serial == expectedSerial) active = null
    }

    fun cancel() {
        if (active != null) active = null
    }

    companion object {
        val MotionSpring = spring<Float>(
            dampingRatio = Spring.DampingRatioNoBouncy,
            stiffness = 750f,
            visibilityThreshold = 0.005f,
        )
        val SettleFade = tween<Float>(durationMillis = 50)
    }
}

@Composable
fun rememberDeckTransitionController(): DeckTransitionController = remember { DeckTransitionController() }

@Composable
fun DeckFlyingCard(
    browser: Browser,
    transition: ActiveDeckTransition,
    progress: Float,
    statusBarHeightPx: Float,
    pictureRevision: Long,
) {
    val scheme = MaterialTheme.colorScheme
    val density = LocalDensity.current
    val tab = transition.tab
    var picture by remember(tab.id) { mutableStateOf<ImageBitmap?>(browser.pictures.cached(tab.id)) }
    LaunchedEffect(tab.id, tab.snapshotFile, pictureRevision) {
        picture = browser.pictures.load(tab.id, tab.snapshotFile) ?: picture
    }
    val frame = transition.pose.frame(progress)
    val cornerDp = transition.pose.cornerDp(progress)
    val elevationDp = transition.pose.shadowElevationDp(progress, transition.cardElevationDp)
    val statusHeightPx = (statusBarHeightPx * (1f - progress.coerceIn(0f, 1f))).coerceAtLeast(0f)
    val title = tab.title.ifBlank { shownHost(tab.url).ifBlank { "Untitled Tab" } }
    val liveState = browser.pageOf(tab.id)?.state?.collectAsState()?.value
    val tone = (liveState?.let { it.themeColor ?: it.backgroundColor } ?: parseTone(tab.themeColor))?.let { Color(it) }
    val widthDp = with(density) { frame.width.toDp() }
    val heightDp = with(density) { frame.height.toDp() }
    val statusHeightDp = with(density) { statusHeightPx.toDp() }
    Box(
        Modifier
            .offset { IntOffset(frame.left.roundToInt(), frame.top.roundToInt()) }
            .size(widthDp, heightDp)
            .graphicsLayer {
                shadowElevation = elevationDp.dp.toPx()
                shape = Corners.of(cornerDp.dp)
                clip = cornerDp > 0.1f
            }
            .background(tone ?: scheme.surfaceContainerLow),
    ) {
        Column(Modifier.fillMaxSize()) {
            if (statusHeightPx > 0.5f) {
                Box(Modifier.fillMaxWidth().height(statusHeightDp).background(tone ?: scheme.surface))
            }
            Box(Modifier.fillMaxWidth().weight(1f)) {
                val shown = picture
                if (shown != null) {
                    Image(
                        bitmap = shown,
                        contentDescription = null,
                        contentScale = ContentScale.Crop,
                        alignment = Alignment.TopCenter,
                        modifier = Modifier.fillMaxSize(),
                    )
                } else {
                    TabFace(tab, title, tone)
                }
            }
        }
    }
}

@Composable
fun DeckTransitionPageBar(browser: Browser, tab: Tab, modifier: Modifier) {
    val snapshot by browser.snapshot.collectAsState()
    val page by browser.shownPage.collectAsState()
    val matchingPage = page?.takeIf { it.id == tab.id }
    val state = matchingPage?.state?.collectAsState()?.value ?: PageState(url = tab.url, title = tab.title)
    val line = if (tab.isPrivate) snapshot.privates else snapshot.open.filter { !it.isPrivate }
    val model = barModel(browser, state, tab.url, tab.faviconUrl, tab.isPrivate, line.size)
    MaterialTheme(colorScheme = LocalBarLook.current.scheme ?: MaterialTheme.colorScheme) {
        PageBar(
            model = model,
            recentTabs = emptyList(),
            onTabs = browser::showDeck,
            onPickTab = browser::showTab,
            onNewTab = browser::newTab,
            onCloseTab = { browser.closeTab(tab.id) },
            onAddress = browser::editAddress,
            onMenu = browser::openPageMenu,
            onBack = { matchingPage?.goBack() },
            onForward = { matchingPage?.goForward() },
            onStep = browser::step,
            onSwipeUp = browser::showDeck,
            modifier = modifier,
        )
    }
}
