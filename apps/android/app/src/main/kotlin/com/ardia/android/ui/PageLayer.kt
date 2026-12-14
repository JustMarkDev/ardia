package com.ardia.android.ui

import android.view.View
import android.view.ViewGroup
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
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.displayUrl
import kotlinx.coroutines.delay

@Composable
fun BrowsingSurface(browser: Browser, page: Page?, miniPlayer: MiniPlayerView) {
    val scheme = MaterialTheme.colorScheme
    val density = LocalDensity.current
    val snapshot by browser.snapshot.collectAsState()
    val selected by browser.selectedTab.collectAsState()
    val pictureRevision by browser.pictures.revision.collectAsState()
    val reduceMotion = LocalReduceMotion.current
    val pager = rememberTabSwipeController()
    val line = remember(snapshot, selected?.isPrivate) {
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

@Composable
fun BrowsingBar(browser: Browser, page: Page?, miniPlayer: MiniPlayerView, pager: TabSwipeController? = null) {
    val selected by browser.selectedTab.collectAsState()
    val tab = selected ?: return
    val snapshot by browser.snapshot.collectAsState()
    val settings by browser.store.settingValues.collectAsState()
    val finding by browser.finding.collectAsState()
    val state = page?.state?.collectAsState()?.value ?: PageState(url = tab.url, title = tab.title)
    val fullscreen = page?.fullscreen?.collectAsState()?.value
    if (fullscreen != null) return
    val line = if (tab.isPrivate) snapshot.privates else snapshot.open.filter { !it.isPrivate }
    val model = barModel(browser, state, tab.url, tab.faviconUrl, tab.isPrivate, line.size)
    val collapses = (settings[SettingKey.COLLAPSE_BOTTOM_BAR] as? SettingValue.Bool)?.v1 ?: true
    val scrolled = page?.scrollRevision?.collectAsState()?.value ?: 0L
    var expandedAt by remember(tab.id) { mutableStateOf(-1L) }
    val collapsed = collapses && !finding && state.scrollDirection == ScrollDirection.Down && !state.isScrolledToTop && expandedAt != scrolled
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
