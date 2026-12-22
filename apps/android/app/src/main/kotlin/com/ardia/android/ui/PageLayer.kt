package com.ardia.android.ui

import android.os.SystemClock
import android.view.View
import android.view.ViewGroup
import android.webkit.WebView
import android.widget.FrameLayout
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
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
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.layout.windowInsetsTopHeight
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.SideEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.layout.Layout
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.onSizeChanged
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.unit.Constraints
import androidx.compose.ui.unit.dp
import androidx.compose.ui.viewinterop.AndroidView
import com.ardia.android.browse.Browser
import com.ardia.android.browse.Surface
import com.ardia.android.browse.selected
import com.ardia.android.browse.parseTone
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
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.barPresentation
import com.ardia.mobile.displayUrl
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.map
import kotlin.math.abs
import kotlin.math.roundToInt

@Composable
fun BrowsingSurface(browser: Browser, page: Page?, miniPlayer: MiniPlayerView, deckTransition: DeckTransitionController, trayColor: Color?) {
    val scheme = MaterialTheme.colorScheme
    val density = LocalDensity.current
    val snapshot by browser.snapshot.collectAsState()
    val selected = snapshot.selected()
    val pictureRevision by browser.pictures.revision.collectAsState()
    val reduceMotion = LocalReduceMotion.current
    val pager = rememberTabSwipeController()
    val frozenSwipe by browser.frozenSwipe.collectAsState()
    val settings by browser.store.settingValues.collectAsState()
    val grid = (settings[SettingKey.DECK_GRID] as? SettingValue.Bool)?.v1 == true
    val line = remember(snapshot, selected?.isPrivate, frozenSwipe, grid) {
        selected?.let { browser.swipeLine(it.isPrivate) }.orEmpty()
    }
    val index = remember(line, selected?.id) {
        selected?.let { tab -> line.indexOfFirst { it.id == tab.id } } ?: -1
    }
    val left = if (index > 0) line[index - 1] else null
    val right = if (index >= 0 && index + 1 < line.size) line[index + 1] else null
    val warm = remember(browser) { { id: String -> browser.warmTab(id) } }
    SideEffect {
        pager.currentTabId = selected?.id
        pager.left = left
        pager.right = right
        pager.reduceMotion = reduceMotion
        pager.onWarm = warm
    }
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
        if (currentSelectedId == null || currentSelectedId == target.id || page?.id == target.id) {
            awaitWebViewDrawn(browser.shownPage, target.id)
        }
        pager.finishSettling()
    }
    val settling = pager.settlingTab
    val hasLeft = left != null
    val hasRight = right != null
    val activeDrag by remember(pager) {
        derivedStateOf { pager.settlingTab == null && (pager.dragging || abs(pager.offset.value) > 0.5f) }
    }
    val dragSide by remember(pager) {
        derivedStateOf {
            val offset = pager.offset.value
            if (offset > 0f) -1 else if (offset < 0f) 1 else 0
        }
    }
    fun outgoing(): OutgoingPose = if (activeDrag) {
        TabSwipePhysics.outgoingPose(pager.offset.value, pager.width, hasLeft, hasRight, rubberLimit, reduceMotion)
    } else {
        OutgoingPose(0f, 1f, 0f)
    }
    fun incoming(cardSide: Int): IncomingPose =
        TabSwipePhysics.incomingPose(cardSide, pager.offset.value, pager.width, hasLeft, hasRight, reduceMotion)
    val dockedFlow = remember(page) {
        page?.state?.map { it.hasBottomBar }?.distinctUntilChanged()
    }
    val docked = dockedFlow?.collectAsState(initial = page?.state?.value?.hasBottomBar == true)?.value == true
    BrowsingScaffold(browser, page, miniPlayer, pager, docked = docked, trayColor = trayColor) {
        Box(
            Modifier
                .fillMaxSize()
                .graphicsLayer {
                    val pose = outgoing()
                    translationX = pose.x
                    scaleX = pose.scale
                    scaleY = pose.scale
                },
        ) {
            PageLayer(browser, page)
            val preview = deckTransition.active
            if (preview?.phase == DeckTransitionPhase.SettlingTab) {
                TabSwipeCard(
                    browser, preview.tab, pictureRevision,
                    modifier = Modifier.blockPreviewTouches().graphicsLayer { alpha = deckTransition.currentOverlayAlpha() },
                )
            }
            if (activeDrag) {
                Box(
                    Modifier.fillMaxSize().drawBehind {
                        val dim = outgoing().dim
                        if (dim > 0.005f) drawRect(Color.Black.copy(alpha = dim))
                    },
                )
            }
        }
        if (settling != null) {
            TabSwipeCard(browser, settling, pictureRevision, modifier = Modifier.blockPreviewTouches())
        } else if (activeDrag) {
            if (left != null && dragSide == -1) {
                TabSwipeCard(
                    browser = browser,
                    tab = left,
                    pictureRevision = pictureRevision,
                    edgeShadowSide = -1,
                    edgeShadowAlpha = { incoming(-1).shadow },
                    modifier = Modifier.graphicsLayer {
                        val pose = incoming(-1)
                        translationX = pose.x
                        alpha = if (pose.alpha > 0.005f) pose.alpha else 0f
                    },
                )
            }
            if (right != null && dragSide == 1) {
                TabSwipeCard(
                    browser = browser,
                    tab = right,
                    pictureRevision = pictureRevision,
                    edgeShadowSide = 1,
                    edgeShadowAlpha = { incoming(1).shadow },
                    modifier = Modifier.graphicsLayer {
                        val pose = incoming(1)
                        translationX = pose.x
                        alpha = if (pose.alpha > 0.005f) pose.alpha else 0f
                    },
                )
            }
        }
    }
}

internal fun PageState.trayBackground(): Int? = bottomBarColor ?: backgroundColor ?: themeColor

@Composable
private fun BrowsingScaffold(
    browser: Browser,
    page: Page?,
    miniPlayer: MiniPlayerView,
    pager: TabSwipeController,
    docked: Boolean,
    trayColor: Color?,
    content: @Composable () -> Unit,
) {
    val reduceMotion = LocalReduceMotion.current
    val trayScheme = LocalBarLook.current.scheme ?: MaterialTheme.colorScheme
    var lastTrayColor by remember { mutableStateOf(trayColor) }
    if (docked) lastTrayColor = trayColor
    val background = (if (docked) trayColor else lastTrayColor) ?: trayScheme.surface
    val density = LocalDensity.current
    val ime = WindowInsets.ime
    val navigation = WindowInsets.navigationBars
    val navigationBottom by remember(density, ime, navigation) {
        derivedStateOf { if (ime.getBottom(density) > 0) 0 else navigation.getBottom(density) }
    }
    val expandedHeight = Bar.height + Bar.inset * 2 + miniPlayerRoom(miniPlayer, Surface.Browsing, false)
    val clearance = expandedHeight.value + navigationBottom / density.density
    LaunchedEffect(page, clearance) { page?.setFooterClearance(clearance) }
    val dockProgress by animateFloatAsState(
        targetValue = if (docked) 1f else 0f,
        animationSpec = when {
            reduceMotion -> tween(0)
            docked -> tween(240, easing = Emphasized)
            else -> tween(420, easing = FastOutSlowInEasing)
        },
        label = "dockTray",
    )
    Layout(
        modifier = Modifier
            .fillMaxSize()
            .then(if (docked) Modifier.background(background) else Modifier)
            .windowInsetsPadding(ime)
            .onSizeChanged { pager.width = it.width.toFloat() },
        content = {
            Box(Modifier.fillMaxSize()) { content() }
            Box(
                Modifier
                    .fillMaxSize()
                    .graphicsLayer { alpha = dockProgress }
                    .background(background),
            )
            Box(Modifier.fillMaxWidth()) {
                BrowsingBar(browser, page, miniPlayer, pager, docked = docked, dockProgress = dockProgress)
            }
        },
    ) { children, constraints ->
        val bar = children[2].measure(constraints.copy(minHeight = 0))
        val barTop = constraints.maxHeight - bar.height
        val pageHeight = if (docked) {
            (constraints.maxHeight - (bar.height * dockProgress).roundToInt()).coerceAtLeast(0)
        } else {
            constraints.maxHeight
        }
        val viewport = children[0].measure(Constraints.fixed(constraints.maxWidth, pageHeight))
        val tray = children[1].measure(Constraints.fixed(constraints.maxWidth, bar.height))
        layout(constraints.maxWidth, constraints.maxHeight) {
            viewport.place(0, 0)
            if (dockProgress > 0.001f) tray.place(0, barTop)
            bar.place(0, barTop)
        }
    }
}

private fun Modifier.blockPreviewTouches() = pointerInput(Unit) {
    awaitPointerEventScope {
        while (true) awaitPointerEvent().changes.forEach { it.consume() }
    }
}

@Composable
fun PageLayer(browser: Browser, page: Page?) {
    val selected by browser.selectedTab.collectAsState()
    val scheme = MaterialTheme.colorScheme
    val state = page?.state?.collectAsState()?.value ?: PageState()
    val tone = state.themeColor ?: state.backgroundColor ?: parseTone(selected?.themeColor)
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

class ScrollMemo(start: Long) {
    var seen: Long = start
    var observed: Long = start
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
fun BrowsingBar(
    browser: Browser,
    page: Page?,
    miniPlayer: MiniPlayerView,
    pager: TabSwipeController? = null,
    docked: Boolean = false,
    dockProgress: Float = if (docked) 1f else 0f,
) {
    val snapshot by browser.snapshot.collectAsState()
    val tab = snapshot.selected() ?: return
    val settings by browser.store.settingValues.collectAsState()
    val finding by browser.finding.collectAsState()
    val state = page?.state?.collectAsState()?.value ?: PageState(url = tab.url, title = tab.title)
    val fullscreen = page?.fullscreen?.collectAsState()?.value
    val webView = page?.view?.collectAsState()?.value as? WebView
    val density by rememberUpdatedState(LocalDensity.current.density)
    val line = remember(snapshot, tab.id) { if (tab.isPrivate) snapshot.privates else snapshot.open.filter { !it.isPrivate } }
    val model = remember(
        state.url,
        tab.url,
        state.title,
        state.favicon,
        state.faviconUrl,
        tab.faviconUrl,
        state.isLoading,
        state.progress,
        state.canGoBack,
        state.canGoForward,
        state.security,
        tab.isPrivate,
        line.size,
    ) {
        barModel(browser, state, tab.url, tab.faviconUrl, tab.isPrivate, line.size)
    }
    val collapses = (settings[SettingKey.COLLAPSE_BOTTOM_BAR] as? SettingValue.Bool)?.v1 ?: true
    val scrollTracker = remember(tab.id) { ScrollFoldTracker() }
    val scrollMemo = remember(tab.id) { ScrollMemo(page?.scrollRevision?.value ?: 0L) }
    var pillTapped by remember(tab.id) { mutableStateOf(false) }
    val engineDirection = if (state.scrollDirection == ScrollDirection.Down) MobileScrollDirection.DOWN else MobileScrollDirection.UP
    val currentEngineDirection by rememberUpdatedState(engineDirection)
    var trackedDirection by remember(tab.id) { mutableStateOf(engineDirection) }
    var trackingRoot by remember(tab.id) { mutableStateOf(false) }
    LaunchedEffect(tab.id, state.navigationGeneration) {
        scrollTracker.reset()
        trackedDirection = MobileScrollDirection.UP
        trackingRoot = false
    }
    LaunchedEffect(tab.id, page, webView) {
        val revisions = page?.scrollRevision ?: return@LaunchedEffect
        revisions.collect { revision ->
            if (revision != scrollMemo.seen) {
                scrollMemo.seen = revision
                if (pillTapped) pillTapped = false
            }
            val web = webView ?: return@collect
            val offsetDp = web.scrollY.toDouble() / density.toDouble()
            val viewportHeightDp = web.height.toDouble() / density.toDouble()
            val nowMs = SystemClock.uptimeMillis()
            if (revision == scrollMemo.observed) {
                scrollTracker.noteViewportHeight(viewportHeightDp, nowMs)
                scrollTracker.moveAnchor(offsetDp)
                return@collect
            }
            scrollMemo.observed = revision
            if (!trackingRoot) trackingRoot = true
            val next = scrollTracker.sample(
                offsetDp = offsetDp,
                atEnd = !web.canScrollVertically(1),
                engineDirection = currentEngineDirection,
                nowMs = nowMs,
                viewportHeightDp = viewportHeightDp,
            )
            if (next != trackedDirection) trackedDirection = next
        }
    }
    val scrollDirection = if (trackingRoot) trackedDirection else engineDirection
    val presentation = remember(collapses, scrollDirection, fullscreen != null, finding, state.failure != null, pillTapped, state.isScrolledToTop) {
        browsingBarPresentation(
            collapses = collapses,
            scrollDirection = scrollDirection,
            fullscreen = fullscreen != null,
            finding = finding,
            failed = state.failure != null,
            pillTapped = pillTapped,
            atTop = state.isScrolledToTop,
        )
    }
    if (presentation == BarPresentation.HIDDEN && !finding) return
    val collapsed = presentation == BarPresentation.FOLDED
    ReportBarCollapsed(browser, collapsed)
    val recent = remember(snapshot, tab.id) {
        line.filter { it.id != tab.id }.sortedByDescending { it.lastActiveMs }.take(5).map { it.id to it.title.ifBlank { shownHost(it.url) } }
    }
    MaterialTheme(colorScheme = LocalBarLook.current.scheme ?: MaterialTheme.colorScheme) {
        val topPadding = Bar.inset * dockProgress
        val playerRoom = if (docked) miniPlayerRoom(miniPlayer, Surface.Browsing, false) else 0.dp
        Box(
            Modifier.fillMaxWidth()
                .padding(top = if (finding) topPadding + playerRoom else topPadding),
        ) {
            BarPlace {
                if (finding && page != null) {
                    FindBar(page, onClose = browser::endFind)
                } else {
                    FoldingPageBar(
                        playerRoom = playerRoom,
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
                        onExpand = { pillTapped = true },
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
