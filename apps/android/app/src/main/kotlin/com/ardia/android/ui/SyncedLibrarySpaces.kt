package com.ardia.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.background
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.pager.HorizontalPager
import androidx.compose.foundation.pager.rememberPagerState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateMapOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.rotate
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.selected
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.ardia.android.ArdiaRustApp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.parseTone
import com.ardia.android.sync.AndroidSync
import com.ardia.android.sync.SyncHealth
import com.ardia.android.sync.SyncState
import com.ardia.android.sync.syncStatusWords
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.mobile.ViewPinnedTile
import com.ardia.mobile.ViewProfile
import kotlinx.coroutines.launch

private val spaceOpenMemory = mutableStateMapOf<String, SpaceOpen>()

private val tileMinWidth = 76.dp
private val tileFaceHeight = 56.dp
private val spaceIndent = 20.dp

@Composable
fun rememberAndroidSync(): AndroidSync? {
    val app = LocalContext.current.applicationContext as? ArdiaRustApp ?: return null
    val sync by app.sync.collectAsState()
    return sync
}

@Composable
fun syncStateOf(sync: AndroidSync?): SyncState? {
    if (sync == null) return null
    val state by sync.state.collectAsState()
    return state
}

fun spaceTone(profile: ViewProfile?): Color? {
    val raw = profile?.color ?: return null
    val hex = spaceGroupColor(raw) ?: raw
    return parseTone(hex)?.let { Color(it) }
}

private fun syncBanner(state: SyncState?): Pair<String, Boolean>? {
    state ?: return null
    return when (state.health) {
        SyncHealth.Offline -> syncStatusWords(state) to false
        SyncHealth.FolderProblem, SyncHealth.NeedsReset, SyncHealth.ChainMissing -> syncStatusWords(state) to true
        else -> null
    }
}

private fun headerSymbol(icon: SpaceHeaderIcon): ImageVector = when (icon) {
    SpaceHeaderIcon.Star -> ArdiaSymbols.star
    SpaceHeaderIcon.Laptop -> ArdiaSymbols.macbook
    SpaceHeaderIcon.Desktop -> ArdiaSymbols.laptopcomputer
    SpaceHeaderIcon.Phone -> ArdiaSymbols.iphone
}

private fun namedSymbol(name: String?): ImageVector? = name?.takeIf { it.isNotBlank() }?.let(ArdiaSymbols::named)

@OptIn(ExperimentalFoundationApi::class)
@Composable
fun SyncedSpacesScreen(browser: Browser, onClose: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val sync = rememberAndroidSync()
    val state = syncStateOf(sync)
    val snapshot by browser.snapshot.collectAsState()
    val view = syncedView(state)
    val profiles = view?.profiles.orEmpty()
    val shown = shownProfile(view, snapshot.spaces)
    val scope = rememberCoroutineScope()
    val pager = rememberPagerState(initialPage = profiles.indexOfFirst { it.syncId == shown?.syncId }.coerceAtLeast(0)) { profiles.size }
    val profile = profiles.getOrNull(pager.currentPage) ?: profiles.firstOrNull()
    val openSettings = {
        onClose()
        browser.openSettings()
    }
    BackHandler { onClose() }
    val tone = spaceTone(profile)
    Box(Modifier.fillMaxSize().background(scheme.surface)) {
        if (tone != null) Box(Modifier.fillMaxSize().background(Brush.verticalGradient(listOf(tone.copy(alpha = 0.22f), scheme.surface))))
        Column(Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.statusBars)) {
            Row(Modifier.fillMaxWidth().height(Bar.topAppBar).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
                BarIconButton(ArdiaSymbols.arrowRight, "Close Spaces", onClose, flipped = true, tint = scheme.onSurface)
                Text(profile?.name ?: "Spaces", modifier = Modifier.weight(1f).padding(horizontal = 8.dp).semantics { heading() }, style = MaterialType.titleLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
                BarIconButton(ArdiaSymbols.archivebox, "Archive", { browser.openArchive() })
            }
            syncBanner(state)?.let { (text, needsAction) ->
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = 16.dp, vertical = 4.dp).clip(RoundedCornerShape(16.dp)).background(scheme.surfaceContainerHigh).padding(12.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Symbol(if (needsAction) ArdiaSymbols.exclamationmarkTriangleFill else ArdiaSymbols.globe, size = 18.dp, tint = scheme.onSurfaceVariant)
                    Text(text, modifier = Modifier.weight(1f), style = MaterialType.bodyMedium, color = scheme.onSurface)
                    if (needsAction) OutlinedButton(onClick = openSettings) { Text("Fix") }
                }
            }
            if (profile == null) {
                SpacesUnavailable(isOff = state?.isEnabled != true, onSync = openSettings)
                return@Column
            }
            HorizontalPager(state = pager, modifier = Modifier.weight(1f), key = { profiles[it].syncId }, beyondViewportPageCount = 0) { index ->
                val page = profiles[index]
                SpacePage(
                    browser = browser,
                    sync = sync,
                    profile = page,
                    bottomInset = profiles.size <= 1,
                    onOpened = onClose,
                )
            }
            if (profiles.size > 1) {
                SpaceSwitcher(profiles, profile.syncId) { id ->
                    val to = profiles.indexOfFirst { it.syncId == id }
                    if (to >= 0 && to != pager.currentPage) scope.launch { pager.animateScrollToPage(to) }
                }
            }
        }
    }
}

@Composable
private fun SpacesUnavailable(isOff: Boolean, onSync: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().padding(32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(16.dp, Alignment.CenterVertically)) {
        Symbol(ArdiaSymbols.macbookAndIphone, size = 48.dp, tint = scheme.onSurfaceVariant)
        Text("Your Mac’s Spaces", style = MaterialType.titleLarge, color = scheme.onSurface, textAlign = TextAlign.Center)
        Text(if (isOff) "Every tab, anywhere." else "Waiting for your Mac.", style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
        FilledTonalButton(onClick = onSync) { Text("Sync") }
    }
}

@Composable
private fun SpaceSwitcher(profiles: List<ViewProfile>, selected: String, onChoose: (String) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Box(Modifier.fillMaxWidth().windowInsetsPadding(WindowInsets.navigationBars).padding(vertical = 8.dp), contentAlignment = Alignment.Center) {
        Row(
            Modifier.clip(CircleShape).background(scheme.surfaceContainerHigh).padding(horizontal = 4.dp).height(48.dp),
            verticalAlignment = Alignment.CenterVertically,
        ) {
            profiles.forEach { item ->
                val isSelected = item.syncId == selected
                Box(
                    Modifier
                        .size(width = 48.dp, height = 40.dp)
                        .clip(CircleShape)
                        .background(if (isSelected) scheme.secondaryContainer else Color.Transparent)
                        .combinedClickableCompat(onClick = { onChoose(item.syncId) })
                        .semantics {
                            contentDescription = item.name
                            this.selected = isSelected
                        },
                    contentAlignment = Alignment.Center,
                ) {
                    Symbol(namedSymbol(item.icon) ?: ArdiaSymbols.squareStack, size = 20.dp, tint = if (isSelected) scheme.onSecondaryContainer else scheme.onSurfaceVariant)
                }
            }
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun SpacePage(browser: Browser, sync: AndroidSync?, profile: ViewProfile, bottomInset: Boolean, onOpened: () -> Unit) {
    val context = LocalContext.current
    val remembered = spaceOpenMemory[profile.syncId] ?: SpaceOpen()
    val rows = remember(profile, remembered) { spaceRows(profile, remembered) }
    var refreshing by remember { mutableStateOf(false) }
    var menu by remember { mutableStateOf<String?>(null) }
    val scope = rememberCoroutineScope()
    LaunchedEffect(profile.syncId) { menu = null }
    fun toggle(key: String) {
        val now = spaceOpenMemory[profile.syncId] ?: SpaceOpen()
        spaceOpenMemory[profile.syncId] = now.copy(open = if (key in now.open) now.open - key else now.open + key)
    }
    fun showAll(deviceId: String) {
        val now = spaceOpenMemory[profile.syncId] ?: SpaceOpen()
        spaceOpenMemory[profile.syncId] = now.copy(expanded = now.expanded + deviceId)
    }
    fun open(url: String, title: String, pinnedKey: String?) {
        if (openSynced(browser, url, title, profile.syncId, pinnedKey)) onOpened() else browser.notice("This link can’t open here")
    }
    val actions = LinkActions(
        open = ::open,
        openInBackground = { url, title, pinnedKey ->
            if (openSynced(browser, url, title, profile.syncId, pinnedKey, select = false)) browser.notice("Opened in a new tab") else browser.notice("This link can’t open here")
        },
        copy = { url ->
            copyLink(context, url)
            browser.notice("Link Copied")
        },
        share = { url, title -> runCatching { shareLink(context, url, title) } },
    )
    PullToRefreshBox(
        isRefreshing = refreshing,
        onRefresh = {
            val current = sync ?: return@PullToRefreshBox
            refreshing = true
            scope.launch {
                runCatching { current.cycleNow() }
                refreshing = false
            }
        },
        modifier = Modifier.fillMaxSize(),
    ) {
        LazyColumn(
            Modifier.fillMaxSize(),
            contentPadding = if (bottomInset) WindowInsets.navigationBars.asPaddingValues() else PaddingValues(bottom = 16.dp),
        ) {
            items(rows, key = { it.key }) { row ->
                when (row) {
                    is SpaceRow.Tiles -> PinnedTiles(row.tiles, menu, { menu = it }, actions)
                    is SpaceRow.Link -> LinkRow(row, menu, { menu = it }, actions)
                    is SpaceRow.Group -> DisclosureRow(row.title, row.depth, row.isOpen, namedSymbol(row.icon) ?: ArdiaSymbols.folderFill, spaceGroupColor(row.color)?.let(::parseTone)?.let { Color(it) }) { toggle(row.key) }
                    is SpaceRow.Folder -> DisclosureRow(row.title, row.depth, row.isOpen, ArdiaSymbols.folderFill, null) { toggle(row.key) }
                    is SpaceRow.Header -> SpaceHeader(row)
                    is SpaceRow.ShowAll -> TextButton(onClick = { showAll(row.deviceId) }, modifier = Modifier.padding(horizontal = 8.dp).heightIn(min = 48.dp)) {
                        Text("Show All ${row.count}", style = MaterialType.labelLarge)
                    }
                    is SpaceRow.Empty -> SpaceEmpty(row.name)
                }
            }
        }
    }
}

private class LinkActions(
    val open: (url: String, title: String, pinnedKey: String?) -> Unit,
    val openInBackground: (url: String, title: String, pinnedKey: String?) -> Unit,
    val copy: (url: String) -> Unit,
    val share: (url: String, title: String) -> Unit,
)

@Composable
private fun LinkMenu(expanded: Boolean, url: String, title: String, pinnedKey: String?, actions: LinkActions, onDismiss: () -> Unit) {
    DropdownMenu(expanded = expanded, onDismissRequest = onDismiss, shape = RoundedCornerShape(16.dp)) {
        DropdownMenuItem(text = { Text("Open") }, leadingIcon = { Symbol(ArdiaSymbols.arrowUpForward) }, onClick = { onDismiss(); actions.open(url, title, pinnedKey) })
        DropdownMenuItem(text = { Text("Open in New Tab") }, leadingIcon = { Symbol(ArdiaSymbols.plus) }, onClick = { onDismiss(); actions.openInBackground(url, title, pinnedKey) })
        if (isWebUrl(url)) {
            DropdownMenuItem(text = { Text("Copy Link") }, leadingIcon = { Symbol(ArdiaSymbols.docOnDoc) }, onClick = { onDismiss(); actions.copy(url) })
            DropdownMenuItem(text = { Text("Share") }, leadingIcon = { Symbol(ArdiaSymbols.squareAndArrowUp) }, onClick = { onDismiss(); actions.share(url, title) })
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun LinkRow(row: SpaceRow.Link, menu: String?, onMenu: (String?) -> Unit, actions: LinkActions) {
    val scheme = MaterialTheme.colorScheme
    Box {
        Row(
            Modifier
                .fillMaxWidth()
                .combinedClickable(onClick = { actions.open(row.url, row.title, row.pinnedKey) }, onLongClick = { onMenu(row.key) })
                .heightIn(min = 48.dp)
                .padding(start = 16.dp + spaceIndent * row.depth, end = 16.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Box(Modifier.size(Bar.icon), contentAlignment = Alignment.Center) {
                val symbol = namedSymbol(row.icon)
                if (symbol != null) Symbol(symbol, size = 20.dp, tint = scheme.onSurfaceVariant) else Favicon(null, row.url, 22.dp)
            }
            Text(row.title, modifier = Modifier.weight(1f), style = MaterialType.bodyLarge.copy(fontWeight = FontWeight.Medium), color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        LinkMenu(menu == row.key, row.url, row.title, row.pinnedKey, actions) { onMenu(null) }
    }
}

@Composable
private fun DisclosureRow(title: String, depth: Int, isOpen: Boolean, symbol: ImageVector, color: Color?, onToggle: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val turn by animateFloatAsState(if (isOpen) 90f else 0f, tween(150), label = "disclosure")
    Row(
        Modifier
            .fillMaxWidth()
            .combinedClickableCompat(onClick = onToggle)
            .heightIn(min = 48.dp)
            .padding(start = 16.dp + spaceIndent * depth, end = 16.dp)
            .semantics { stateDescription = if (isOpen) "Expanded" else "Collapsed" },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Box(Modifier.size(Bar.icon), contentAlignment = Alignment.Center) { Symbol(symbol, size = 20.dp, tint = color ?: scheme.onSurfaceVariant) }
        Text(title, modifier = Modifier.weight(1f), style = MaterialType.bodyLarge.copy(fontWeight = FontWeight.Medium), color = scheme.onSurface, maxLines = 2, overflow = TextOverflow.Ellipsis)
        Symbol(ArdiaSymbols.chevronRight, modifier = Modifier.rotate(turn), size = 14.dp, tint = scheme.onSurfaceVariant)
    }
}

@Composable
private fun SpaceHeader(row: SpaceRow.Header) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 20.dp, bottom = 6.dp).semantics(mergeDescendants = true) { heading() },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        Symbol(headerSymbol(row.icon), size = 16.dp, tint = scheme.primary)
        Text(row.title, style = MaterialType.titleSmall, color = scheme.primary, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
private fun SpaceEmpty(name: String) {
    val scheme = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(top = 96.dp, start = 32.dp, end = 32.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Symbol(ArdiaSymbols.squareStack, size = 40.dp, tint = scheme.onSurfaceVariant)
        Text("Nothing Here Yet", style = MaterialType.titleMedium, color = scheme.onSurface, textAlign = TextAlign.Center)
        Text("Pinned and open tabs from $name show up here.", style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
    }
}

@Composable
private fun PinnedTiles(tiles: List<ViewPinnedTile>, menu: String?, onMenu: (String?) -> Unit, actions: LinkActions) {
    BoxWithConstraints(Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 4.dp, bottom = 8.dp)) {
        val gap = 8.dp
        val columns = maxOf(1, ((maxWidth + gap) / (tileMinWidth + gap)).toInt())
        Column(verticalArrangement = Arrangement.spacedBy(gap)) {
            tiles.chunked(columns).forEach { line ->
                Row(horizontalArrangement = Arrangement.spacedBy(gap)) {
                    line.forEach { tile -> PinnedTile(tile, Modifier.weight(1f), menu, onMenu, actions) }
                    repeat(columns - line.size) { Spacer(Modifier.weight(1f)) }
                }
            }
        }
    }
}

@OptIn(ExperimentalFoundationApi::class)
@Composable
private fun PinnedTile(tile: ViewPinnedTile, modifier: Modifier, menu: String?, onMenu: (String?) -> Unit, actions: LinkActions) {
    val scheme = MaterialTheme.colorScheme
    val tab = tile.tab
    val folder = tile.folder?.takeIf { it.isNotEmpty() }
    val key = "tile:${tab.key}"
    val title = remoteTitle(tab.title, tab.url)
    Box(modifier) {
        Column(
            Modifier
                .fillMaxWidth()
                .clip(RoundedCornerShape(16.dp))
                .combinedClickable(
                    onClick = { if (folder != null) onMenu(key) else actions.open(tab.url, title, tab.key) },
                    onLongClick = { onMenu(key) },
                )
                .semantics(mergeDescendants = true) { contentDescription = if (folder != null) "$title, folder, ${folder.size} tabs" else title },
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Box(Modifier.fillMaxWidth().height(tileFaceHeight).clip(RoundedCornerShape(16.dp)).background(scheme.surfaceContainerHigh), contentAlignment = Alignment.Center) {
                if (folder != null) Symbol(ArdiaSymbols.folderFill, size = 24.dp, tint = scheme.onSurfaceVariant) else TileIcon(tab.icon, tab.url, 24.dp)
            }
            Text(title, style = MaterialType.labelSmall, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        if (folder != null) {
            DropdownMenu(expanded = menu == key, onDismissRequest = { onMenu(null) }, shape = RoundedCornerShape(16.dp)) {
                folder.forEach { inner ->
                    val innerTitle = remoteTitle(inner.title, inner.url)
                    DropdownMenuItem(
                        text = { Text(innerTitle, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                        leadingIcon = { TileIcon(inner.icon, inner.url, 20.dp) },
                        onClick = {
                            onMenu(null)
                            actions.open(inner.url, innerTitle, inner.key)
                        },
                    )
                }
            }
        } else {
            LinkMenu(menu == key, tab.url, title, tab.key, actions) { onMenu(null) }
        }
    }
}

@Composable
private fun TileIcon(icon: String?, url: String, size: Dp) {
    val symbol = namedSymbol(icon)
    if (symbol != null) Symbol(symbol, size = size, tint = MaterialTheme.colorScheme.onSurfaceVariant)
    else Favicon(icon?.takeIf { isWebUrl(it) }, url, size)
}
