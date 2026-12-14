package com.ardia.android.ui

import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsTopHeight
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.ardia.android.browse.Browser
import com.ardia.android.reading.PinchPageHost
import com.ardia.android.theme.LocalBarLook
import com.ardia.android.theme.MaterialType
import com.ardia.browser.Page
import com.ardia.browser.PageSecurity
import com.ardia.browser.PageState
import com.ardia.browser.ScrollDirection
import com.ardia.phone.PageFrame
import com.ardia.design.ArdiaSymbols
import com.ardia.design.LocalReduceMotion
import com.ardia.mobile.BarFoldInput
import com.ardia.mobile.BarFoldPolicy
import com.ardia.mobile.BarPresentation
import com.ardia.mobile.BarSurfaceState
import com.ardia.mobile.ScrollDirection as MobileScrollDirection
import com.ardia.mobile.ScrollOfferInput
import com.ardia.mobile.ScrollTrackerState
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.barPresentation
import com.ardia.mobile.displayUrl
import com.ardia.mobile.scrollTrackerInitial
import com.ardia.mobile.scrollTrackerMoveAnchor
import com.ardia.mobile.scrollTrackerOffer
import com.ardia.mobile.scrollTrackerReset
import com.ardia.mobile.scrollTrackerResized
import com.ardia.mobile.scrollTrackerSnapTo
import kotlinx.coroutines.delay
import kotlin.math.abs

@Composable
fun BrowsingSurface(browser: Browser, page: Page?, miniPlayer: MiniPlayerView) {
    val scheme = MaterialTheme.colorScheme
    val density = LocalDensity.current
    val snapshot by browser.snapshot.collectAsState()
    val selected by browser.selectedTab.collectAsState()
    val pictureRevision by browser.pictures.revision.collectAsState()
    val reduceMotion = LocalReduceMotion.current
    val pager = rememberTabSwipeController()
    val frozenSwipe by browser.frozenSwipe.collectAsState()
    val line = remember(snapshot, selected?.isPrivate, frozenSwipe) {
        selected?.let { browser.swipeLine(it.isPrivate) }.orEmpty()
    }
    val index = remember(line, selected?.id) {
        selected?.let { tab -> line.indexOfFirst { it.id == tab.id } } ?: -1
    }
    val left = if (index > 0) line[index - 1] else null
    val right = if (index >= 0 && index + 1 < line.size) line[index + 1] else null
    pager.currentTabId = selected?.id
    pager.left = left
    pager.right = right
    pager.reduceMotion = reduceMotion
    pager.onWarm = browser::warmTab
    LaunchedEffect(selected?.id) {
        pager.yieldToSelection(selected?.id)
    }
    val rubberLimit = with(density) { TabSwipePhysics.RUBBER_LIMIT_DP.dp.toPx() }
    LaunchedEffect(left?.id, left?.snapshotFile, pictureRevision) {
        left?.let { browser.pictures.load(it.id, it.snapshotFile) }
    }
    LaunchedEffect(right?.id, right?.snapshotFile, pictureRevision) {
        right?.let { browser.pictures.load(it.id, it.snapshotFile) }
    }
    LaunchedEffect(left?.id, right?.id) {
        delay(200)
        left?.let { browser.warmTab(it.id) }
        right?.let { browser.warmTab(it.id) }
    }
    LaunchedEffect(pager.settlingTab?.id, page?.id, selected?.id) {
        val target = pager.settlingTab ?: return@LaunchedEffect
        val currentSelectedId = selected?.id
        if (page != null && page.id == target.id) {
            awaitWebViewDrawn(page)
            pager.finishSettling()
        } else if (currentSelectedId != null && currentSelectedId != target.id) {
            pager.finishSettling()
        } else {
            delay(2500)
            pager.finishSettling()
        }
    }
    val settling = pager.settlingTab
    val offset = pager.offset.value
    val width = pager.width
    val activeDrag = settling == null && (pager.dragging || kotlin.math.abs(offset) > 0.5f)
    val outgoing = if (activeDrag) {
        TabSwipePhysics.outgoingPose(offset, width, left != null, right != null, rubberLimit, reduceMotion)
    } else {
        OutgoingPose(0f, 1f, 0f)
    }
    Box(
        Modifier
            .fillMaxSize()
            .background(scheme.surface)
            .onSizeChanged { pager.width = it.width.toFloat() },
    ) {
        Box(
            Modifier
                .fillMaxSize()
                .graphicsLayer {
                    translationX = outgoing.x
                    scaleX = outgoing.scale
                    scaleY = outgoing.scale
                },
        ) {
            PageLayer(browser, page)
            if (outgoing.dim > 0.005f) {
                Box(Modifier.fillMaxSize().background(Color.Black.copy(alpha = outgoing.dim)))
            }
        }
        if (settling != null) {
            TabSwipeCard(browser, settling, pictureRevision)
        } else if (activeDrag) {
            if (left != null && offset > 0f) {
                val pose = TabSwipePhysics.incomingPose(-1, offset, width, true, right != null, reduceMotion)
                if (pose.alpha > 0.005f) {
                    TabSwipeCard(
                        browser = browser,
                        tab = left,
                        pictureRevision = pictureRevision,
                        edgeShadowSide = -1,
                        edgeShadowAlpha = pose.shadow,
                        modifier = Modifier.graphicsLayer {
                            translationX = pose.x
                            alpha = pose.alpha
                        },
                    )
                }
            }
            if (right != null && offset < 0f) {
                val pose = TabSwipePhysics.incomingPose(1, offset, width, left != null, true, reduceMotion)
                if (pose.alpha > 0.005f) {
                    TabSwipeCard(
                        browser = browser,
                        tab = right,
                        pictureRevision = pictureRevision,
                        edgeShadowSide = 1,
                        edgeShadowAlpha = pose.shadow,
                        modifier = Modifier.graphicsLayer {
                            translationX = pose.x
                            alpha = pose.alpha
                        },
                    )
                }
            }
        }
        BrowsingBar(browser, page, miniPlayer, pager)
    }
}

@Composable
fun PageLayer(browser: Browser, page: Page?) {
    val scheme = MaterialTheme.colorScheme
    val state = page?.state?.collectAsState()?.value ?: PageState()
    val tone = state.themeColor ?: state.backgroundColor
    Box(Modifier.fillMaxSize().background(scheme.surface)) {
        Column(Modifier.fillMaxSize()) {
            Box(Modifier.fillMaxWidth().windowInsetsTopHeight(WindowInsets.statusBars).background(tone?.let { Color(it) } ?: scheme.surface))
            Box(Modifier.fillMaxWidth().weight(1f)) {
                val settings by browser.store.settingValues.collectAsState()
                val swipe = swipeModeOf((settings[SettingKey.SWIPE_NAVIGATION] as? SettingValue.Text)?.v1)
                if (page != null) PinchPageHost(page, browser.reading, swipe, browser::showDeck)
            }
        }
    }
}

@Composable
fun PageHost(page: Page, swipeMode: String, onSwipedPastBack: () -> Unit) {
    val view by page.view.collectAsState()
    AndroidView(
        factory = { context -> PageFrame(context).apply { pullToRefresh = true } },
        update = { frame ->
            frame.page = page
            frame.swipeMode = swipeMode
            frame.onSwipedPastBack = onSwipedPastBack
            frame.show(view)
        },
        onRelease = { frame -> frame.release() },
        modifier = Modifier.fillMaxSize(),
    )
}

fun swipeModeOf(setting: String?): String = when (setting) {
    "anywhere" -> "anywhere"
    "disabled" -> "off"
    else -> "edges"
}

fun FrameLayout.adopt(view: View?) {
    if (view == null) {
        removeAllViews()
        return
    }
    if (view.parent === this && childCount == 1) return
    removeAllViews()
    (view.parent as? ViewGroup)?.removeView(view)
    addView(view, FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT))
}

fun barModel(browser: Browser, state: PageState, tabUrl: String, tabFavicon: String?, isPrivate: Boolean, tabCount: Int): PageBarModel {
    val url = state.url ?: tabUrl
    val display = runCatching { displayUrl(url) }.getOrNull()
    val host = display?.hostUnicode?.takeIf { it.isNotEmpty() }?.removePrefix("www.") ?: shownHost(url)
    return PageBarModel(
        host = host.ifEmpty { url },
        iconUrl = state.faviconUrl ?: tabFavicon,
        pageUrl = url,
        isPrivate = isPrivate,
        insecure = state.security == PageSecurity.Insecure || state.security == PageSecurity.Mixed,
        tabCount = tabCount,
        canGoBack = state.canGoBack,
        canGoForward = state.canGoForward,
        progress = state.progress,
        loading = state.isLoading,
    )
}

class ScrollFoldTracker(thresholdDp: Double = 24.0, resizeSettleMs: Long = 1_000L) {
    private var state: ScrollTrackerState = scrollTrackerInitial(thresholdDp, resizeSettleMs)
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
            state = scrollTrackerResized(state, nowMs)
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
        state = scrollTrackerOffer(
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
        state = scrollTrackerSnapTo(state, offsetDp)
        lastOffset = offsetDp
        lastTimeMs = Long.MIN_VALUE
    }

    fun moveAnchor(offsetDp: Double) {
        state = scrollTrackerMoveAnchor(state, offsetDp)
        lastOffset = offsetDp
        lastTimeMs = Long.MIN_VALUE
    }

    fun reset() {
        state = scrollTrackerReset(state)
        lastOffset = Double.NaN
        lastTimeMs = Long.MIN_VALUE
        lastViewportHeight = null
        awaitingPostNavigationScroll = true
    }
}

fun browsingBarPresentation(
    collapses: Boolean,
    scrollDirection: MobileScrollDirection,
    fullscreen: Boolean,
    finding: Boolean,
    failed: Boolean,
    pillTapped: Boolean,
    atTop: Boolean,
): BarPresentation = barPresentation(
    BarFoldInput(
        policy = if (collapses) BarFoldPolicy.ENABLED else BarFoldPolicy.DISABLED,
        scrollDirection = scrollDirection,
        surface = when {
            fullscreen -> BarSurfaceState.FULLSCREEN
            finding -> BarSurfaceState.FIND_OPEN
            failed -> BarSurfaceState.FAILED
            else -> BarSurfaceState.NORMAL
        },
        pillTapped = pillTapped,
        atTop = atTop,
    ),
)

@Composable
fun BrowsingBar(browser: Browser, page: Page?, miniPlayer: MiniPlayerView, pager: TabSwipeController? = null) {
    val selected by browser.selectedTab.collectAsState()
    val tab = selected ?: return
    val snapshot by browser.snapshot.collectAsState()
    val settings by browser.store.settingValues.collectAsState()
    val finding by browser.finding.collectAsState()
    val state = page?.state?.collectAsState()?.value ?: PageState(url = tab.url, title = tab.title)
    val fullscreen = page?.fullscreen?.collectAsState()?.value
    val webView = page?.view?.collectAsState()?.value as? WebView
    val density = LocalDensity.current.density
    val line = if (tab.isPrivate) snapshot.privates else snapshot.open.filter { !it.isPrivate }
    val model = barModel(browser, state, tab.url, tab.faviconUrl, tab.isPrivate, line.size)
    val collapses = (settings[SettingKey.COLLAPSE_BOTTOM_BAR] as? SettingValue.Bool)?.v1 ?: true
    val scrolled = page?.scrollRevision?.collectAsState()?.value ?: 0L
    var expandedAt by remember(tab.id) { mutableStateOf(-1L) }
    val scrollTracker = remember(tab.id) { ScrollFoldTracker() }
    var observedScroll by remember(tab.id) { mutableStateOf(scrolled) }
    val engineDirection = if (state.scrollDirection == ScrollDirection.Down) MobileScrollDirection.DOWN else MobileScrollDirection.UP
    var trackedDirection by remember(tab.id) { mutableStateOf(engineDirection) }
    var trackingRoot by remember(tab.id) { mutableStateOf(false) }
    LaunchedEffect(tab.id, state.navigationGeneration) {
        scrollTracker.reset()
        trackedDirection = MobileScrollDirection.UP
        trackingRoot = false
    }
    LaunchedEffect(tab.id, scrolled, webView) {
        val web = webView ?: return@LaunchedEffect
        val offsetDp = web.scrollY.toDouble() / density.toDouble()
        val viewportHeightDp = web.height.toDouble() / density.toDouble()
        val nowMs = SystemClock.uptimeMillis()
        if (scrolled == observedScroll) {
            scrollTracker.noteViewportHeight(viewportHeightDp, nowMs)
            scrollTracker.moveAnchor(offsetDp)
            return@LaunchedEffect
        }
        observedScroll = scrolled
        trackingRoot = true
        trackedDirection = scrollTracker.sample(
            offsetDp = offsetDp,
            atEnd = !web.canScrollVertically(1),
            engineDirection = engineDirection,
            nowMs = nowMs,
            viewportHeightDp = viewportHeightDp,
        )
    }
    val scrollDirection = if (trackingRoot) trackedDirection else engineDirection
    val presentation = browsingBarPresentation(
        collapses = collapses,
        scrollDirection = scrollDirection,
        fullscreen = fullscreen != null,
        finding = finding,
        failed = state.failure != null,
        pillTapped = expandedAt == scrolled,
        atTop = state.isScrolledToTop,
    )
    if (presentation == BarPresentation.HIDDEN && !finding) return
    val collapsed = presentation == BarPresentation.FOLDED
    ReportBarCollapsed(browser, collapsed)
    val recent = line.filter { it.id != tab.id }.sortedByDescending { it.lastActiveMs }.take(5).map { it.id to it.title.ifBlank { shownHost(it.url) } }
    MaterialTheme(colorScheme = LocalBarLook.current.scheme ?: MaterialTheme.colorScheme) {
        Box(Modifier.fillMaxSize()) {
            BarPlace {
                if (finding && page != null) {
                    FindBar(page, onClose = browser::endFind)
                } else {
                    FoldingPageBar(
                        collapsed = collapsed,
                        model = model,
                        bar = { modifier ->
                            PageBar(
                                model = model,
                                recentTabs = recent,
                                onTabs = browser::showDeck,
                                onPickTab = browser::showTab,
                                onNewTab = browser::newTab,
                                onCloseTab = { browser.closeTab(tab.id) },
                                onAddress = browser::editAddress,
                                onMenu = browser::openPageMenu,
                                onBack = { page?.goBack() },
                                onForward = { page?.goForward() },
                                onStep = browser::step,
                                onSwipeUp = browser::showDeck,
                                pager = pager,
                                modifier = modifier,
                            )
                        },
                        onExpand = { expandedAt = scrolled },
                        onMenu = browser::openPageMenu,
                        beside = { MiniPlayerBeside(browser, miniPlayer, visible = collapsed) },
                        onStep = browser::step,
                        pager = pager,
                    )
                }
            }
        }
    }
}

@Composable
fun FindBar(page: Page, onClose: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val result by page.find.collectAsState()
    var text by remember { mutableStateOf(result?.query ?: "") }
    val focus = remember { FocusRequester() }
    LaunchedEffect(Unit) { focus.requestFocus() }
    BarSurface {
        BarIconButton(ArdiaSymbols.arrowRight, "Done", onClose, flipped = true, tint = scheme.onSurface)
        Row(
            modifier = Modifier
                .weight(1f)
                .height(Bar.field)
                .clip(CircleShape)
                .background(scheme.surfaceContainerHigh)
                .padding(start = 16.dp, end = 12.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
        ) {
            Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                if (text.isEmpty()) Text("Find on Page", style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
                BasicTextField(
                    value = text,
                    onValueChange = {
                        text = it
                        page.find(it)
                    },
                    singleLine = true,
                    textStyle = MaterialType.bodyLarge.copy(color = scheme.onSurface),
                    cursorBrush = SolidColor(scheme.secondary),
                    keyboardOptions = KeyboardOptions(imeAction = ImeAction.Search),
                    keyboardActions = KeyboardActions(onSearch = { page.findNext() }),
                    modifier = Modifier.fillMaxWidth().focusRequester(focus),
                )
            }
            val found = result
            if (found != null && text.isNotEmpty()) {
                Text(
                    if (found.total == 0) "0/0" else "${found.activeIndex + 1}/${found.total}",
                    style = MaterialType.labelLarge,
                    color = scheme.onSurfaceVariant,
                )
            }
        }
        Row(Modifier.fillMaxHeight(), verticalAlignment = Alignment.CenterVertically) {
            BarIconButton(ArdiaSymbols.chevronUp, "Previous", { page.findPrevious() }, enabled = (result?.total ?: 0) > 0, width = 40.dp)
            BarIconButton(ArdiaSymbols.chevronDown, "Next", { page.findNext() }, enabled = (result?.total ?: 0) > 0, width = 40.dp)
        }
    }
}
