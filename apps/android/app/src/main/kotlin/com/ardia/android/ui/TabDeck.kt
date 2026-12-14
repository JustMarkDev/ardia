package com.ardia.android.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.Spring
import androidx.compose.animation.core.spring
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.detectHorizontalDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.gestures.detectVerticalDragGestures
import androidx.compose.foundation.gestures.scrollBy
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.runtime.snapshotFlow
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.BlendMode
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.CompositingStrategy
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.input.pointer.util.VelocityTracker
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.onClick
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import com.ardia.android.browse.Browser
import com.ardia.android.browse.LibrarySection
import com.ardia.android.browse.parseTone
import com.ardia.android.theme.LocalAppDark
import com.ardia.android.theme.LocalMaterialDesign
import com.ardia.android.theme.LocalShownTheme
import com.ardia.android.theme.MaterialType
import com.ardia.android.theme.materialYouOn
import com.ardia.design.ArdiaSymbols
import com.ardia.design.LocalProfileLook
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.Tab
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt

data class DeckGeometry(
    val width: Float,
    val cardWidth: Float,
    val cardHeight: Float,
    val focusLeading: Float,
    val spacing: Float,
    val leftReach: Float,
    val cardTop: Float,
) {
    fun leading(relative: Float): Float =
        if (relative < 0f) focusLeading - leftReach * (1f - exp(relative * spacing / leftReach)) else focusLeading + spacing * relative

    fun visible(relative: Float, isLast: Boolean): Float =
        if (isLast) cardWidth else min(cardWidth, max(0f, leading(relative + 1f) - leading(relative)))

    companion object {
        private const val CARD_WIDTH = 306f / 440f
        private const val FOCUS_LEADING = 66f / 440f
        private const val STEP = 218f / 440f

        private fun reach(peek: Float, spacing: Float): Float {
            val clamped = max(peek, 8f)
            var value = clamped
            repeat(6) { value = clamped / (1f - exp(-spacing / value)) }
            return value
        }

        fun of(width: Float, height: Float, bandTop: Float, bandBottom: Float, screenAspect: Float): DeckGeometry {
            val band = max(bandBottom - bandTop, 120f)
            val cardWidth = min(width * CARD_WIDTH, band / screenAspect)
            val focusLeading = width * FOCUS_LEADING
            val spacing = min(cardWidth, width * STEP)
            val cardHeight = cardWidth * screenAspect
            return DeckGeometry(
                width = width,
                cardWidth = cardWidth,
                cardHeight = cardHeight,
                focusLeading = focusLeading,
                spacing = spacing,
                leftReach = reach(min(70f, focusLeading - 6f), spacing),
                cardTop = bandTop + band / 2f - cardHeight / 2f,
            )
        }
    }
}

data class TabGridGeometry(val columns: Int, val columnWidth: Float, val faceHeight: Float, val corner: Float) {
    val rowHeight: Float get() = HEADER + CELL_SPACING + faceHeight
    val closeInset: Float get() = max(corner, CLOSE_PLATE / 2f + CLOSE_INSET_LEAST) - HEADER / 2f

    fun rowStart(index: Int): Int = (index - index % columns).coerceAtLeast(0)

    companion object {
        const val SIDE = 24f
        const val SPACING = 24f
        const val HEADER = 48f
        const val HEADER_SPACING = 6f
        const val TOP_FADE = 14f
        const val BELOW_HEADER = 8f
        const val CLOSE_PLATE = 24f
        const val CLOSE_GLYPH = 13.2f
        const val SELECTED_EDGE = 2.5f
        const val NEW_TAB_GLYPH = 28f
        private const val COLUMN_MIN = 150f
        private const val COLUMN_MAX = 260f
        private const val CLOSE_HIT_HEIGHT = 30f
        private const val CLOSE_INSET_LEAST = 6f
        private const val DISPLAY_CORNER = 39f
        private const val REACH = (HEADER - CLOSE_HIT_HEIGHT) / 2f
        val CELL_SPACING = max(0f, 8f - REACH)
        val ROW_SPACING = max(0f, 18f - REACH)
        val TOP_PADDING = max(0f, TOP_FADE - REACH)
        private const val FLICK = 500f
        private const val AGAINST = 250f
        private const val CLOSE_SHARE = 0.5f
        private const val FADE_TO = 0.35f

        fun of(width: Float, height: Float): TabGridGeometry {
            val available = width - SIDE * 2f
            val columns = max(1, ((available + SPACING) / (COLUMN_MIN + SPACING)).toInt())
            val columnWidth = min(COLUMN_MAX, max(0f, (available - SPACING * (columns - 1)) / columns))
            val faceHeight = columnWidth * height / max(width, 1f)
            val corner = min(max(DISPLAY_CORNER - SIDE, 0f), max(min(columnWidth, faceHeight) / 2f, 0f))
            return TabGridGeometry(columns, columnWidth, faceHeight, corner)
        }

        fun swipeCloses(dx: Float, vx: Float, width: Float): Boolean {
            if (dx == 0f) return false
            val along = if (dx > 0f) vx else -vx
            if (along >= FLICK) return true
            if (along <= -AGAINST) return false
            return abs(dx) >= width * CLOSE_SHARE
        }

        fun swipeFade(dx: Float, width: Float): Float = 1f - min(abs(dx) / max(width, 1f), 1f) * (1f - FADE_TO)
    }
}

@Composable
fun TabDeck(browser: Browser) {
    val scheme = MaterialTheme.colorScheme
    val incognito by browser.incognito.collectAsState()
    val snapshot by browser.snapshot.collectAsState()
    val values by browser.store.settingValues.collectAsState()
    val grid = (values[SettingKey.DECK_GRID] as? SettingValue.Bool)?.v1 == true && !materialYouOn(values)
    val pictureRevision by browser.pictures.revision.collectAsState()
    var query by remember(incognito) { mutableStateOf("") }
    val all = remember(snapshot, incognito) { browser.visibleTabs(incognito) }
    val tabs = remember(all, query) {
        val needle = query.trim().lowercase()
        if (needle.isEmpty()) all else all.filter { it.title.lowercase().contains(needle) || it.url.lowercase().contains(needle) }
    }
    val density = LocalDensity.current
    val status = WindowInsets.statusBars.asPaddingValues().calculateTopPadding()
    val navigation = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
    Box(Modifier.fillMaxSize().background(scheme.surface)) {
        if (!LocalMaterialDesign.current && !incognito) ClassicDeckBackdrop(LocalProfileLook.current, LocalAppDark.current, LocalShownTheme.current, Modifier.fillMaxSize())
        BoxWithConstraints(Modifier.fillMaxSize()) {
            val width = with(density) { maxWidth.toPx() }
            val height = with(density) { maxHeight.toPx() }
            val bandTop = with(density) { (status + Bar.topAppBar + 8.dp + 20.dp).toPx() }
            val bandBottom = height - with(density) { (navigation + Bar.inset + Bar.height + 16.dp).toPx() }
            val geometry = remember(width, height, bandTop, bandBottom) { DeckGeometry.of(width, height, bandTop, bandBottom, height / width) }
            if (tabs.isEmpty()) {
                DeckEmpty(
                    searching = query.isNotBlank(),
                    incognito = incognito,
                    onArchive = browser::openArchive,
                    modifier = Modifier.align(Alignment.Center).padding(horizontal = 24.dp),
                )
            } else if (grid) {
                TabGrid(
                    browser = browser,
                    tabs = remember(tabs) { tabs.sortedBy { it.position } },
                    g = remember(maxWidth, maxHeight) { TabGridGeometry.of(maxWidth.value, maxHeight.value) },
                    selectedId = snapshot.selectedId,
                    pictureRevision = pictureRevision,
                    incognito = incognito,
                    top = status + Bar.topAppBar + (TabGridGeometry.BELOW_HEADER - TabGridGeometry.TOP_FADE).dp,
                    bottom = navigation + Bar.inset + Bar.height + 16.dp,
                )
            } else {
                DeckCards(browser, tabs, geometry, snapshot.selectedId, pictureRevision)
            }
        }
        DeckTopBar(browser, incognito)
        BarPlace {
            DeckBar(
                incognito = incognito,
                query = query,
                onQuery = { query = it },
                privateCount = snapshot.privates.size,
                canReopen = snapshot.canReopen,
                onIncognito = browser::toggleDeckIncognito,
                onCloseIncognito = browser::closeIncognito,
                onNewTab = browser::newTab,
                onNewIncognitoTab = browser::newIncognitoTab,
                onReopen = browser::reopenLastClosed,
                onCloseAll = browser::closeAll,
            )
        }
    }
}

@Composable
private fun DeckCards(browser: Browser, tabs: List<Tab>, g: DeckGeometry, selectedId: String?, pictureRevision: Long) {
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    val last = (tabs.size - 1).coerceAtLeast(0).toFloat()
    val start = tabs.indexOfFirst { it.id == selectedId }.takeIf { it >= 0 }?.toFloat() ?: last
    val scroll = remember { Animatable(start) }
    val lifts = remember { mutableStateMapOf<String, Float>() }
    LaunchedEffect(tabs.size) {
        if (scroll.value > last) scroll.snapTo(last)
    }
    Box(
        Modifier
            .fillMaxSize()
            .pointerInput(tabs.size, g) {
                val tracker = VelocityTracker()
                detectHorizontalDragGestures(
                    onDragStart = { tracker.resetTracking() },
                    onDragEnd = {
                        val velocity = tracker.calculateVelocity().x
                        val target = (scroll.value - velocity / g.spacing * 0.25f).roundToInt().toFloat().coerceIn(0f, last)
                        scope.launch { scroll.animateTo(target, spring(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessLow), -velocity / g.spacing) }
                    },
                    onDragCancel = { scope.launch { scroll.animateTo(scroll.value.roundToInt().toFloat().coerceIn(0f, last)) } },
                    onHorizontalDrag = { change, amount ->
                        tracker.addPosition(change.uptimeMillis, change.position)
                        change.consume()
                        val next = scroll.value - amount / g.spacing
                        val bounded = when {
                            next < 0f -> next * 0.35f
                            next > last -> last + (next - last) * 0.35f
                            else -> next
                        }
                        scope.launch { scroll.snapTo(bounded) }
                    },
                )
            },
    ) {
        tabs.forEachIndexed { index, tab ->
            key(tab.id) {
                val relative = index - scroll.value
                if (relative > -8f && g.leading(relative) < g.width) {
                    DeckCard(
                        browser = browser,
                        tab = tab,
                        g = g,
                        relative = relative,
                        isLast = index == tabs.size - 1,
                        z = index.toFloat(),
                        pictureRevision = pictureRevision,
                        lift = lifts[tab.id] ?: 0f,
                        onLift = { lifts[tab.id] = it },
                        onOpen = { browser.showTab(tab.id) },
                        onClose = {
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            lifts.remove(tab.id)
                            browser.closeTab(tab.id)
                        },
                    )
                }
            }
        }
    }
}

@Composable
private fun TabGrid(browser: Browser, tabs: List<Tab>, g: TabGridGeometry, selectedId: String?, pictureRevision: Long, incognito: Boolean, top: Dp, bottom: Dp) {
    val haptics = LocalHapticFeedback.current
    val density = LocalDensity.current
    val focus = tabs.indexOfFirst { it.id == selectedId }.takeIf { it >= 0 } ?: tabs.lastIndex
    val state = rememberLazyGridState(initialFirstVisibleItemIndex = g.rowStart(focus))
    LaunchedEffect(state) {
        val viewport = snapshotFlow { state.layoutInfo.viewportSize.height }.first { it > 0 }
        val placed = state.layoutInfo.visibleItemsInfo.firstOrNull { it.index == focus } ?: return@LaunchedEffect
        state.scrollBy(placed.offset.y - (viewport - with(density) { g.rowHeight.dp.toPx() }) / 2f)
    }
    val fade = with(density) { TabGridGeometry.TOP_FADE.dp.toPx() }
    LazyVerticalGrid(
        columns = GridCells.Fixed(g.columns),
        state = state,
        modifier = Modifier
            .fillMaxSize()
            .padding(top = top)
            .graphicsLayer { compositingStrategy = CompositingStrategy.Offscreen }
            .drawWithContent {
                drawContent()
                drawRect(Brush.verticalGradient(0f to Color.Transparent, fade / size.height to Color.Black), blendMode = BlendMode.DstIn)
            },
        contentPadding = PaddingValues(start = TabGridGeometry.SIDE.dp, end = TabGridGeometry.SIDE.dp, top = TabGridGeometry.TOP_PADDING.dp, bottom = bottom),
        horizontalArrangement = Arrangement.spacedBy(TabGridGeometry.SPACING.dp),
        verticalArrangement = Arrangement.spacedBy(TabGridGeometry.ROW_SPACING.dp),
    ) {
        items(tabs, key = { it.id }) { tab ->
            GridTile(browser, tab, g, tab.id == selectedId, pictureRevision, Modifier.animateItem()) {
                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                browser.closeTab(tab.id)
            }
        }
        item(key = GRID_NEW_TAB) {
            GridNewTab(g, incognito, Modifier.animateItem()) {
                haptics.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                if (incognito) browser.newIncognitoTab() else browser.newTab()
            }
        }
    }
}

private const val GRID_NEW_TAB = "grid-new-tab"

@Composable
private fun GridTile(browser: Browser, tab: Tab, g: TabGridGeometry, selected: Boolean, pictureRevision: Long, modifier: Modifier, onClose: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val scope = rememberCoroutineScope()
    val swipe = remember(tab.id) { Animatable(0f) }
    var picture by remember(tab.id) { mutableStateOf<ImageBitmap?>(browser.pictures.cached(tab.id)) }
    LaunchedEffect(tab.snapshotFile, pictureRevision) {
        picture = browser.pictures.load(tab.id, tab.snapshotFile) ?: picture
    }
    val title = tab.title.ifBlank { shownHost(tab.url).ifBlank { "Untitled Tab" } }
    val tone = parseTone(tab.themeColor)?.let { Color(it) }
    val corner = RoundedCornerShape(g.corner.dp)
    Column(
        modifier
            .width(g.columnWidth.dp)
            .graphicsLayer {
                translationX = swipe.value
                alpha = TabGridGeometry.swipeFade(swipe.value / density, g.columnWidth)
            }
            .pointerInput(tab.id, g) {
                val tracker = VelocityTracker()
                var travelled = 0f
                detectHorizontalDragGestures(
                    onDragStart = {
                        tracker.resetTracking()
                        travelled = swipe.value
                    },
                    onDragEnd = {
                        val velocity = tracker.calculateVelocity().x
                        scope.launch {
                            if (TabGridGeometry.swipeCloses(swipe.value / density, velocity / density, g.columnWidth)) {
                                val away = (if (swipe.value > 0f) 1f else -1f) * (g.columnWidth.dp.toPx() * 2f + abs(swipe.value))
                                swipe.animateTo(away, tween(180, easing = EmphasizedAccelerate))
                                onClose()
                            } else {
                                swipe.animateTo(0f, spring(dampingRatio = Spring.DampingRatioNoBouncy, stiffness = Spring.StiffnessMediumLow))
                            }
                        }
                    },
                    onDragCancel = { scope.launch { swipe.animateTo(0f) } },
                    onHorizontalDrag = { change, amount ->
                        change.consume()
                        travelled += amount
                        tracker.addPosition(change.uptimeMillis, Offset(travelled, 0f))
                        scope.launch { swipe.snapTo(travelled) }
                    },
                )
            },
        verticalArrangement = Arrangement.spacedBy(TabGridGeometry.CELL_SPACING.dp),
    ) {
        Row(
            Modifier.fillMaxWidth().height(TabGridGeometry.HEADER.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(TabGridGeometry.HEADER_SPACING.dp),
        ) {
            if (tab.isPrivate) {
                Box(Modifier.size(16.dp).clip(CircleShape).background(scheme.surfaceContainerHighest), contentAlignment = Alignment.Center) {
                    Symbol(ArdiaSymbols.eyes, size = 12.dp, tint = scheme.onSurface)
                }
            } else {
                Favicon(tab.faviconUrl, tab.url, 16.dp)
            }
            Text(title, modifier = Modifier.weight(1f), style = MaterialType.labelLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Box {
            Box(
                Modifier
                    .size(g.columnWidth.dp, g.faceHeight.dp)
                    .graphicsLayer {
                        shadowElevation = 6.dp.toPx()
                        shape = corner
                        clip = true
                    }
                    .background(tone ?: scheme.surfaceContainerLow)
                    .semantics {
                        contentDescription = "$title, ${shownHost(tab.url)}"
                        this.selected = selected
                    }
                    .clickable(onClickLabel = "Open") { browser.showTab(tab.id) },
            ) {
                val shown = picture
                if (shown != null) {
                    Image(bitmap = shown, contentDescription = null, contentScale = ContentScale.Crop, alignment = Alignment.TopCenter, modifier = Modifier.fillMaxSize())
                } else {
                    TabFace(tab, title, tone)
                }
                Box(
                    Modifier
                        .fillMaxSize()
                        .border(if (selected) TabGridGeometry.SELECTED_EDGE.dp else 1.dp, if (selected) scheme.primary else scheme.outlineVariant.copy(alpha = 0.5f), corner),
                )
            }
            Box(
                Modifier
                    .align(Alignment.TopEnd)
                    .offset(x = (-g.closeInset).dp, y = g.closeInset.dp)
                    .size(TabGridGeometry.HEADER.dp)
                    .clip(CircleShape)
                    .clickable(onClick = onClose)
                    .semantics { contentDescription = "Close Tab" },
                contentAlignment = Alignment.Center,
            ) {
                Box(Modifier.size(TabGridGeometry.CLOSE_PLATE.dp).clip(CircleShape).background(scheme.surfaceContainerHighest.copy(alpha = 0.92f)), contentAlignment = Alignment.Center) {
                    Symbol(ArdiaSymbols.xmark, size = TabGridGeometry.CLOSE_GLYPH.dp, tint = scheme.onSurfaceVariant)
                }
            }
        }
    }
}

@Composable
private fun GridNewTab(g: TabGridGeometry, incognito: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val corner = RoundedCornerShape(g.corner.dp)
    Column(modifier.width(g.columnWidth.dp), verticalArrangement = Arrangement.spacedBy(TabGridGeometry.CELL_SPACING.dp)) {
        Spacer(Modifier.height(TabGridGeometry.HEADER.dp))
        Box(
            Modifier
                .size(g.columnWidth.dp, g.faceHeight.dp)
                .clip(corner)
                .background(scheme.surfaceContainerHigh)
                .border(1.dp, scheme.outlineVariant.copy(alpha = 0.5f), corner)
                .clickable(onClick = onClick)
                .semantics { contentDescription = if (incognito) "New Incognito Tab" else "New Tab" },
            contentAlignment = Alignment.Center,
        ) {
            Symbol(ArdiaSymbols.plus, size = TabGridGeometry.NEW_TAB_GLYPH.dp, tint = scheme.onSurface)
        }
    }
}

@Composable
private fun DeckCard(
    browser: Browser,
    tab: Tab,
    g: DeckGeometry,
    relative: Float,
    isLast: Boolean,
    z: Float,
    pictureRevision: Long,
    lift: Float,
    onLift: (Float) -> Unit,
    onOpen: () -> Unit,
    onClose: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val left = g.leading(relative)
    val visible = min(g.visible(relative, isLast), max(0f, g.width - left - with(density) { 16.dp.toPx() }))
    val liftOffset = remember(tab.id) { Animatable(lift) }
    var picture by remember(tab.id) { mutableStateOf<ImageBitmap?>(browser.pictures.cached(tab.id)) }
    LaunchedEffect(tab.snapshotFile, pictureRevision) {
        picture = browser.pictures.load(tab.id, tab.snapshotFile) ?: picture
    }
    val cardWidth = with(density) { g.cardWidth.toDp() }
    val cardHeight = with(density) { g.cardHeight.toDp() }
    val headerHeight = 20.dp
    val headerGap = 8.dp
    val fade = (1f + liftOffset.value / with(density) { 160.dp.toPx() }).coerceIn(0f, 1f)
    val title = tab.title.ifBlank { shownHost(tab.url).ifBlank { "Untitled Tab" } }
    val tone = parseTone(tab.themeColor)?.let { Color(it) }
    Box(
        Modifier
            .offset { IntOffset(left.roundToInt(), (g.cardTop + liftOffset.value).roundToInt() - with(density) { (headerHeight + headerGap).roundToPx() }) }
            .zIndex(z)
            .graphicsLayer { alpha = fade },
    ) {
        Column {
            DeckHeader(
                tab = tab,
                title = title,
                visible = with(density) { visible.toDp() },
                width = cardWidth,
                height = headerHeight,
                onClose = onClose,
            )
            Spacer(Modifier.height(headerGap))
            Box(
                Modifier
                    .size(cardWidth, cardHeight)
                    .graphicsLayer {
                        shadowElevation = with(density) { 10.dp.toPx() }
                        shape = RoundedCornerShape(16.dp)
                        clip = true
                    }
                    .background(tone ?: scheme.surfaceContainerLow)
                    .semantics {
                        contentDescription = "$title, ${shownHost(tab.url)}"
                        onClick(label = "Open") { onOpen(); true }
                    }
                    .pointerInput(tab.id) { detectTapGestures(onTap = { onOpen() }) }
                    .pointerInput(tab.id) {
                        val threshold = g.cardHeight * 0.22f
                        detectVerticalDragGestures(
                            onDragEnd = {
                                scope.launch {
                                    if (liftOffset.value < -threshold) {
                                        liftOffset.animateTo(-g.cardHeight * 1.3f, tween(180, easing = EmphasizedAccelerate))
                                        onClose()
                                    } else {
                                        liftOffset.animateTo(0f, spring(dampingRatio = Spring.DampingRatioNoBouncy))
                                        onLift(0f)
                                    }
                                }
                            },
                            onDragCancel = { scope.launch { liftOffset.animateTo(0f) } },
                            onVerticalDrag = { change, amount ->
                                change.consume()
                                val next = liftOffset.value + amount
                                scope.launch { liftOffset.snapTo(if (next > 0f) next * 0.25f else next) }
                            },
                        )
                    },
            ) {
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

@Composable
private fun DeckHeader(tab: Tab, title: String, visible: Dp, width: Dp, height: Dp, onClose: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val closeShown = visible >= Bar.touchTarget + 24.dp
    val titleAlpha = ((visible - Bar.touchTarget).value / 60f).coerceIn(0f, 1f)
    Box(Modifier.width(width).height(height)) {
        Row(
            modifier = Modifier.width(visible).height(height).padding(start = 4.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(10.dp),
        ) {
            if (tab.isPrivate) {
                Box(Modifier.size(16.dp).clip(CircleShape).background(scheme.surfaceContainerHighest), contentAlignment = Alignment.Center) {
                    IncognitoMark(12.dp, scheme.onSurface, closed = true)
                }
            } else {
                Favicon(tab.faviconUrl, tab.url, 16.dp)
            }
            Text(
                title,
                modifier = Modifier.weight(1f).graphicsLayer { alpha = titleAlpha },
                style = MaterialType.labelLarge,
                color = scheme.onSurface,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
            Spacer(Modifier.width(Bar.touchTarget - 14.dp))
        }
        if (closeShown) {
            Box(
                Modifier
                    .offset(x = visible - Bar.touchTarget, y = (height - Bar.touchTarget) / 2)
                    .size(Bar.touchTarget)
                    .clip(CircleShape)
                    .pointerInput(tab.id) { detectTapGestures(onTap = { onClose() }) }
                    .semantics { contentDescription = "Close Tab" },
                contentAlignment = Alignment.Center,
            ) {
                Symbol(ArdiaSymbols.xmark, size = 18.dp, tint = scheme.onSurfaceVariant)
            }
        }
    }
}

@Composable
fun TabFace(tab: Tab, title: String, tone: Color?) {
    val scheme = MaterialTheme.colorScheme
    Box(
        Modifier
            .fillMaxSize()
            .background(Brush.verticalGradient(listOf(tone ?: scheme.surfaceContainerHigh, scheme.surfaceContainerLow))),
        contentAlignment = Alignment.Center,
    ) {
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp), modifier = Modifier.padding(16.dp)) {
            Favicon(tab.faviconUrl, tab.url, 40.dp)
            Text(title, style = MaterialType.titleSmall, color = scheme.onSurface, maxLines = 3, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.Center)
            Text(shownHost(tab.url), style = MaterialType.bodySmall, color = scheme.onSurfaceVariant, maxLines = 1)
        }
    }
}

@Composable
private fun DeckTopBar(browser: Browser, incognito: Boolean) {
    val scheme = MaterialTheme.colorScheme
    var menu by remember { mutableStateOf(false) }
    Row(
        Modifier
            .fillMaxWidth()
            .windowInsetsPadding(WindowInsets.statusBars)
            .height(Bar.topAppBar)
            .padding(horizontal = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(
            if (incognito) "Incognito" else "Tabs",
            modifier = Modifier.weight(1f).padding(horizontal = 12.dp),
            style = MaterialType.titleMedium,
            color = scheme.onSurface,
            maxLines = 1,
        )
        Box {
            BarIconButton(ArdiaSymbols.ellipsis, "More", { menu = true }, modifier = Modifier.graphicsLayer { rotationZ = 90f })
            DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, shape = RoundedCornerShape(16.dp)) {
                DropdownMenuItem(text = { Text("Archive") }, leadingIcon = { Symbol(ArdiaSymbols.archivebox) }, onClick = { menu = false; browser.openArchive() })
                HorizontalDivider()
                DropdownMenuItem(text = { Text("History") }, leadingIcon = { Symbol(ArdiaSymbols.clockArrowCirclepath) }, onClick = { menu = false; browser.openLibrary(LibrarySection.History) })
                DropdownMenuItem(text = { Text("Bookmarks") }, leadingIcon = { Symbol(ArdiaSymbols.folderFill) }, onClick = { menu = false; browser.openLibrary(LibrarySection.Bookmarks) })
                DropdownMenuItem(text = { Text("Downloads") }, leadingIcon = { Symbol(ArdiaSymbols.arrowDownCircleFill) }, onClick = { menu = false; browser.openLibrary(LibrarySection.Downloads) })
                HorizontalDivider()
                DropdownMenuItem(text = { Text("Settings") }, leadingIcon = { Symbol(ArdiaSymbols.gearshape) }, onClick = { menu = false; browser.openSettings() })
            }
        }
    }
}

@Composable
private fun DeckEmpty(searching: Boolean, incognito: Boolean, onArchive: () -> Unit, modifier: Modifier = Modifier) {
    val scheme = MaterialTheme.colorScheme
    Column(modifier, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(if (searching) "No Results" else if (incognito) "No Incognito Tabs" else "No Open Tabs", style = MaterialType.titleLarge, color = scheme.onSurface, textAlign = TextAlign.Center)
        if (!searching) {
            Text("Tabs you open appear here. Inactive tabs move to the Archive.", style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
            if (!incognito) TextButton(onClick = onArchive) { Text("Open Archive", style = MaterialType.labelLarge, color = scheme.primary) }
        }
    }
}
