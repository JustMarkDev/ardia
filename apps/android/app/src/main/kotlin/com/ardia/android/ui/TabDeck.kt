package com.ardia.android.ui

import androidx.compose.animation.core.Animatable
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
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
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.grid.rememberLazyGridState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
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
import androidx.compose.ui.semantics.onLongClick
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.zIndex
import com.ardia.android.browse.Browser
import com.ardia.android.browse.TabGroupLayout
import com.ardia.android.browse.TabGroupWords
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
import com.ardia.mobile.TabGroup
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.launch
import kotlin.math.abs
import kotlin.math.exp
import kotlin.math.floor
import kotlin.math.max
import kotlin.math.min
import kotlin.math.roundToInt
import com.ardia.design.Corners
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.awaitHorizontalTouchSlopOrCancellation
import androidx.compose.foundation.gestures.horizontalDrag
import androidx.compose.runtime.derivedStateOf
import androidx.compose.ui.input.pointer.positionChange
import com.ardia.android.browse.SearchOrigin
import com.ardia.design.LocalReduceMotion
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.coroutineScope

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

    fun mountedIndices(scroll: Float, count: Int): IntRange {
        val first = (floor(scroll).toInt() + 1 - DeckPhysics.MOUNT_REACH).coerceIn(0, count)
        var end = first
        while (end < count && DeckPhysics.mounted(end - scroll, leading(end - scroll), width)) end++
        return first until end
    }

    companion object {
        private const val CARD_WIDTH = 306f / 440f
        private const val STEP = 218f / 440f

        private fun reach(peek: Float, spacing: Float): Float {
            val clamped = max(peek, 8f)
            var value = clamped
            repeat(6) { value = clamped / (1f - exp(-spacing / value)) }
            return value
        }

        fun of(width: Float, height: Float, bandTop: Float, bandBottom: Float, statusHeight: Float, density: Float): DeckGeometry {
            val viewportAspect = (height - statusHeight).coerceAtLeast(1f) / width.coerceAtLeast(1f)
            val inset = min(24f * density, (bandBottom - bandTop).coerceAtLeast(0f) * 0.08f)
            val band = max(bandBottom - bandTop - 2f * inset, 120f)
            val cardWidth = min(width * CARD_WIDTH, band / viewportAspect)
            val focusLeading = (width - cardWidth) / 2f
            val spacing = min(cardWidth, width * STEP)
            val cardHeight = cardWidth * viewportAspect
            return DeckGeometry(
                width = width,
                cardWidth = cardWidth,
                cardHeight = cardHeight,
                focusLeading = focusLeading,
                spacing = spacing,
                leftReach = reach(min(70f, focusLeading - 6f), spacing),
                cardTop = bandTop + inset + band / 2f - cardHeight / 2f,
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
    val allGroups by browser.store.groups.collectAsState()
    var naming by remember { mutableStateOf<GroupNaming?>(null) }
    val all = remember(snapshot, incognito) { browser.visibleTabs(incognito) }
    val ordered = remember(all, grid) { if (grid) all.sortedBy { it.position } else all }
    val groups = remember(ordered, allGroups) { TabGroupLayout.scoped(allGroups, ordered.map { it.id }) }
    val slots = remember(ordered, groups, query) { TabGroupLayout.deck(ordered, groups, query) }
    val tabs = remember(slots) { slots.map { it.tab } }
    val groupNames = remember(slots) { slots.mapNotNull { slot -> slot.group?.let { slot.tab.id to it.name } }.toMap() }
    val onNewGroup: (Tab) -> Unit = { naming = GroupNaming.creating(it) }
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
            val geometry = DeckGeometry.of(width, height, bandTop, bandBottom, with(density) { status.toPx() }, density.density)
            if (tabs.isEmpty()) {
                DeckEmpty(
                    searching = query.isNotBlank(),
                    hasGroups = groups.isNotEmpty(),
                    incognito = incognito,
                    onArchive = browser::openArchive,
                    modifier = Modifier.align(Alignment.Center).padding(horizontal = 24.dp),
                )
            } else if (grid) {
                TabGrid(
                    browser = browser,
                    tabs = tabs,
                    g = remember(maxWidth, maxHeight) { TabGridGeometry.of(maxWidth.value, maxHeight.value) },
                    selectedId = snapshot.selectedId,
                    pictureRevision = pictureRevision,
                    incognito = incognito,
                    top = status + Bar.topAppBar + (TabGridGeometry.BELOW_HEADER - TabGridGeometry.TOP_FADE).dp,
                    bottom = navigation + Bar.inset + Bar.height + 16.dp,
                    groups = groups,
                    groupNames = groupNames,
                    onNewGroup = onNewGroup,
                )
            } else {
                DeckCards(browser, tabs, geometry, snapshot.selectedId, pictureRevision, groups, groupNames, onNewGroup)
            }
        }
        DeckTopBar(browser, incognito, groups, ordered.map { it.id }) { group -> naming = GroupNaming.Rename(group.id, group.name) }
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
    naming?.let { GroupNameDialog(browser, it) { naming = null } }
}

@Composable
private fun DeckCards(
    browser: Browser,
    tabs: List<Tab>,
    g: DeckGeometry,
    selectedId: String?,
    pictureRevision: Long,
    groups: List<TabGroup>,
    groupNames: Map<String, String>,
    onNewGroup: (Tab) -> Unit,
) {
    val haptics = LocalHapticFeedback.current
    val reduceMotion = LocalReduceMotion.current
    val count = tabs.size
    val last = (count - 1).coerceAtLeast(0).toFloat()
    val scroll = remember { Animatable(tabs.indexOfFirst { it.id == selectedId }.takeIf { it >= 0 }?.toFloat() ?: last) }
    val lifts = remember { mutableStateMapOf<String, Float>() }
    LaunchedEffect(count) {
        if (scroll.value > last) scroll.snapTo(last)
    }
    val mounted by remember(count, g) {
        derivedStateOf { g.mountedIndices(scroll.value, count) }
    }
    Box(Modifier.fillMaxSize().deckScroll(scroll, g, count, reduceMotion)) {
        mounted.forEach { index ->
            val tab = tabs[index]
            key(tab.id) {
                DeckCard(
                    browser = browser,
                    tab = tab,
                    g = g,
                    relative = { index - scroll.value },
                    isLast = index == count - 1,
                    z = index.toFloat(),
                    pictureRevision = pictureRevision,
                    groupName = groupNames[tab.id],
                    groups = groups,
                    onNewGroup = onNewGroup,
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

private fun Modifier.deckScroll(scroll: Animatable<Float, *>, g: DeckGeometry, count: Int, reduceMotion: Boolean): Modifier = pointerInput(count, g, reduceMotion) {
    coroutineScope {
        awaitEachGesture {
            val down = awaitFirstDown(requireUnconsumed = false)
            var dx = 0f
            val drag = awaitHorizontalTouchSlopOrCancellation(down.id) { change, over ->
                change.consume()
                dx = over
            } ?: return@awaitEachGesture
            val from = scroll.value
            val tracker = VelocityTracker()
            val targets = Channel<Float>(Channel.CONFLATED)
            val follower = launch { for (target in targets) scroll.snapTo(target) }
            tracker.addPosition(down.uptimeMillis, Offset.Zero)
            tracker.addPosition(drag.uptimeMillis, Offset(dx, 0f))
            targets.trySend(DeckPhysics.scrollDuringDrag(from, dx, g.spacing, count))
            val finished = horizontalDrag(drag.id) { change ->
                val step = change.positionChange().x
                change.consume()
                dx += step
                tracker.addPosition(change.uptimeMillis, Offset(dx, 0f))
                targets.trySend(DeckPhysics.scrollDuringDrag(from, dx, g.spacing, count))
            }
            targets.close()
            val velocity = if (finished) tracker.calculateVelocity().x else 0f
            launch {
                follower.join()
                val target = DeckPhysics.settleTarget(scroll.value, velocity, g.spacing, count).toFloat()
                val initial = if (reduceMotion) 0f else DeckPhysics.settleVelocity(velocity, g.spacing, target - scroll.value)
                scroll.animateTo(target, DeckPhysics.settleSpec(reduceMotion), initial)
            }
        }
    }
}

@Composable
private fun TabGrid(
    browser: Browser,
    tabs: List<Tab>,
    g: TabGridGeometry,
    selectedId: String?,
    pictureRevision: Long,
    incognito: Boolean,
    top: Dp,
    bottom: Dp,
    groups: List<TabGroup>,
    groupNames: Map<String, String>,
    onNewGroup: (Tab) -> Unit,
) {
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
            GridTile(browser, tab, g, tab.id == selectedId, pictureRevision, groupNames[tab.id], groups, onNewGroup, Modifier.animateItem()) {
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

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun GridTile(
    browser: Browser,
    tab: Tab,
    g: TabGridGeometry,
    selected: Boolean,
    pictureRevision: Long,
    groupName: String?,
    groups: List<TabGroup>,
    onNewGroup: (Tab) -> Unit,
    modifier: Modifier,
    onClose: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    var menu by remember(tab.id) { mutableStateOf(false) }
    val swipe = remember(tab.id) { Animatable(0f) }
    val reduceMotion = LocalReduceMotion.current
    var picture by remember(tab.id) { mutableStateOf<ImageBitmap?>(browser.pictures.cached(tab.id)) }
    LaunchedEffect(tab.snapshotFile, pictureRevision) {
        picture = browser.pictures.load(tab.id, tab.snapshotFile) ?: picture
    }
    val title = tab.title.ifBlank { shownHost(tab.url).ifBlank { "Untitled Tab" } }
    val tone = parseTone(tab.themeColor)?.let { Color(it) }
    val corner = Corners.of(g.corner.dp)
    Column(
        modifier
            .width(g.columnWidth.dp)
            .graphicsLayer {
                translationX = swipe.value
                alpha = TabGridGeometry.swipeFade(swipe.value / density, g.columnWidth)
            }
            .pointerInput(tab.id, g, reduceMotion) {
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
                                swipe.animateTo(0f, BrowserMotion.returnSpec(reduceMotion))
                            }
                        }
                    },
                    onDragCancel = { scope.launch { swipe.animateTo(0f, BrowserMotion.returnSpec(reduceMotion)) } },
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
                    .combinedClickable(
                        onClickLabel = "Open",
                        onLongClickLabel = TabGroupWords.groupMenu,
                        onLongClick = {
                            haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                            menu = true
                        },
                    ) { browser.showTab(tab.id) },
            ) {
                val shown = picture
                if (shown != null) {
                    Image(bitmap = shown, contentDescription = null, contentScale = ContentScale.Crop, alignment = Alignment.TopCenter, modifier = Modifier.fillMaxSize())
                } else {
                    TabFace(tab, title, tone)
                }
                groupName?.let { GroupBadge(it, Modifier.align(Alignment.BottomStart)) }
                TabGroupMenu(menu, { menu = false }, browser, tab, groups, onNewGroup)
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
    val corner = Corners.of(g.corner.dp)
    Column(modifier.width(g.columnWidth.dp), verticalArrangement = Arrangement.spacedBy(TabGridGeometry.CELL_SPACING.dp)) {
        Spacer(Modifier.height(TabGridGeometry.HEADER.dp))
        Box(
            Modifier
                .size(g.columnWidth.dp, g.faceHeight.dp)
                .clip(corner)
                .background(scheme.surfaceContainerHigh)
                .border(1.dp, scheme.outlineVariant.copy(alpha = 0.5f), corner)
                .searchAnchor(SearchOrigin.Deck)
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
    relative: () -> Float,
    isLast: Boolean,
    z: Float,
    pictureRevision: Long,
    groupName: String?,
    groups: List<TabGroup>,
    onNewGroup: (Tab) -> Unit,
    lift: Float,
    onLift: (Float) -> Unit,
    onOpen: () -> Unit,
    onClose: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val density = LocalDensity.current
    val scope = rememberCoroutineScope()
    val haptics = LocalHapticFeedback.current
    var menu by remember(tab.id) { mutableStateOf(false) }
    val edge = with(density) { 16.dp.toPx() }
    val visible = { relative().let { r -> min(g.visible(r, isLast), max(0f, g.width - g.leading(r) - edge)) } }
    val liftOffset = remember(tab.id) { Animatable(lift) }
    val reduceMotion = LocalReduceMotion.current
    var picture by remember(tab.id) { mutableStateOf<ImageBitmap?>(browser.pictures.cached(tab.id)) }
    LaunchedEffect(tab.snapshotFile, pictureRevision) {
        picture = browser.pictures.load(tab.id, tab.snapshotFile) ?: picture
    }
    val cardWidth = with(density) { g.cardWidth.toDp() }
    val cardHeight = with(density) { g.cardHeight.toDp() }
    val headerHeight = 20.dp
    val headerGap = 8.dp
    val fadeReach = with(density) { 160.dp.toPx() }
    val title = tab.title.ifBlank { shownHost(tab.url).ifBlank { "Untitled Tab" } }
    val tone = parseTone(tab.themeColor)?.let { Color(it) }
    Box(
        Modifier
            .offset { IntOffset(g.leading(relative()).roundToInt(), (g.cardTop + liftOffset.value).roundToInt() - (headerHeight + headerGap).roundToPx()) }
            .zIndex(z)
            .graphicsLayer { alpha = (1f + liftOffset.value / fadeReach).coerceIn(0f, 1f) },
    ) {
        Column {
            DeckHeader(tab = tab, title = title, visible = visible, width = cardWidth, height = headerHeight, onClose = onClose)
            Spacer(Modifier.height(headerGap))
            Box(
                Modifier
                    .size(cardWidth, cardHeight)
                    .graphicsLayer {
                        shadowElevation = 10.dp.toPx()
                        shape = Corners.field
                        clip = true
                    }
                    .background(tone ?: scheme.surfaceContainerLow)
                    .semantics {
                        contentDescription = "$title, ${shownHost(tab.url)}"
                        onClick(label = "Open") { onOpen(); true }
                        onLongClick(label = TabGroupWords.groupMenu) { menu = true; true }
                    }
                    .pointerInput(tab.id) {
                        detectTapGestures(
                            onTap = { onOpen() },
                            onLongPress = {
                                haptics.performHapticFeedback(HapticFeedbackType.LongPress)
                                menu = true
                            },
                        )
                    }
                    .pointerInput(tab.id, g, reduceMotion) {
                        val threshold = g.cardHeight * 0.22f
                        detectVerticalDragGestures(
                            onDragEnd = {
                                scope.launch {
                                    if (liftOffset.value < -threshold) {
                                        liftOffset.animateTo(-g.cardHeight * 1.3f, tween(180, easing = EmphasizedAccelerate))
                                        onClose()
                                    } else {
                                        liftOffset.animateTo(0f, BrowserMotion.returnSpec(reduceMotion))
                                        onLift(0f)
                                    }
                                }
                            },
                            onDragCancel = { scope.launch { liftOffset.animateTo(0f, BrowserMotion.returnSpec(reduceMotion)) } },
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
                groupName?.let { GroupBadge(it, Modifier.align(Alignment.BottomStart)) }
                TabGroupMenu(menu, { menu = false }, browser, tab, groups, onNewGroup)
            }
        }
    }
}

@Composable
private fun DeckHeader(tab: Tab, title: String, visible: () -> Float, width: Dp, height: Dp, onClose: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val density = LocalDensity.current
    val touch = with(density) { Bar.touchTarget.toPx() }
    val closeFrom = with(density) { (Bar.touchTarget + 24.dp).toPx() }
    val titleReach = with(density) { 60.dp.toPx() }
    val closeShown by remember(closeFrom) { derivedStateOf { visible() >= closeFrom } }
    Box(Modifier.width(width).height(height)) {
        Row(
            modifier = Modifier.layoutWidth { visible() }.height(height).padding(start = 4.dp),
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
                modifier = Modifier.weight(1f).graphicsLayer { alpha = ((visible() - touch) / titleReach).coerceIn(0f, 1f) },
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
                    .offset { IntOffset((visible() - touch).roundToInt(), ((height - Bar.touchTarget) / 2).roundToPx()) }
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
