package com.ardia.android.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Snackbar
import androidx.compose.material3.SnackbarDuration
import androidx.compose.material3.SnackbarHost
import androidx.compose.material3.SnackbarHostState
import androidx.compose.material3.SnackbarResult
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.LibrarySection
import com.ardia.android.browse.TabGroupWords
import com.ardia.android.browse.tidyTabs
import com.ardia.android.browse.undoTidy
import com.ardia.android.browse.closeDuplicateTabs
import com.ardia.android.browse.duplicateTabIds
import com.ardia.android.browse.recentlyClosedTabs
import com.ardia.android.browse.reopenClosedTab
import com.ardia.android.browse.restoreClosedTabs
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.design.Radius
import com.ardia.mobile.Tab
import com.ardia.mobile.TabGroup
import kotlinx.coroutines.launch

object DeckMenuWords {
    const val recentlyClosed = "Recently Closed Tabs"
    const val nothingClosed = "Tabs you close appear here."
    const val undo = "Undo"

    fun closeDuplicates(count: Int): String = "Close Duplicate Tabs ($count)"

    fun closedDuplicates(count: Int): String = if (count == 1) "Closed 1 duplicate tab" else "Closed $count duplicate tabs"
}

@Composable
internal fun DeckTopBar(browser: Browser, incognito: Boolean, groups: List<TabGroup>, tabIds: List<String>, onRenameGroup: (TabGroup) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val scope = rememberCoroutineScope()
    val undo = remember { SnackbarHostState() }
    val snapshot by browser.snapshot.collectAsState()
    var menu by remember { mutableStateOf(false) }
    var closedSheet by remember { mutableStateOf(false) }
    var groupsSheet by remember { mutableStateOf(false) }
    LaunchedEffect(groups.isEmpty()) { if (groups.isEmpty()) groupsSheet = false }
    val duplicates = remember(snapshot, menu) { if (menu && !incognito) browser.duplicateTabIds().size else 0 }
    val navigation = WindowInsets.navigationBars.asPaddingValues().calculateBottomPadding()
    Box(Modifier.fillMaxSize()) {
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
                DropdownMenu(expanded = menu, onDismissRequest = { menu = false }, shape = Corners.field) {
                    if (tabIds.size > 1) {
                        DropdownMenuItem(text = { Text(TabGroupWords.tidyTabs) }, leadingIcon = { Symbol(ArdiaSymbols.sparkles) }, onClick = {
                            menu = false
                            val grouped = browser.tidyTabs(tabIds)
                            scope.launch {
                                undo.currentSnackbarData?.dismiss()
                                if (grouped == null) {
                                    undo.showSnackbar(TabGroupWords.tidyFailed)
                                } else if (grouped.isEmpty()) {
                                    undo.showSnackbar(TabGroupWords.nothingToTidy)
                                } else {
                                    val result = undo.showSnackbar(TabGroupWords.grouped(grouped.size), DeckMenuWords.undo, duration = SnackbarDuration.Long)
                                    if (result == SnackbarResult.ActionPerformed) browser.undoTidy(grouped)
                                }
                            }
                        })
                    }
                    if (groups.isNotEmpty()) {
                        DropdownMenuItem(text = { Text(TabGroupWords.tabGroups) }, leadingIcon = { Symbol(ArdiaSymbols.squareStack) }, onClick = { menu = false; groupsSheet = true })
                    }
                    if (tabIds.size > 1 || groups.isNotEmpty()) HorizontalDivider()
                    if (!incognito) {
                        DropdownMenuItem(text = { Text(DeckMenuWords.recentlyClosed) }, leadingIcon = { Symbol(ArdiaSymbols.arrowUturnBackward) }, onClick = { menu = false; closedSheet = true })
                        if (duplicates > 0) {
                            DropdownMenuItem(text = { Text(DeckMenuWords.closeDuplicates(duplicates)) }, leadingIcon = { Symbol(ArdiaSymbols.squareOnSquare) }, onClick = {
                                menu = false
                                val closed = browser.closeDuplicateTabs()
                                if (closed.isNotEmpty()) {
                                    scope.launch {
                                        undo.currentSnackbarData?.dismiss()
                                        val result = undo.showSnackbar(DeckMenuWords.closedDuplicates(closed.size), DeckMenuWords.undo, duration = SnackbarDuration.Long)
                                        if (result == SnackbarResult.ActionPerformed) browser.restoreClosedTabs(closed)
                                    }
                                }
                            })
                        }
                        HorizontalDivider()
                    }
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
        SnackbarHost(
            hostState = undo,
            modifier = Modifier.align(Alignment.BottomCenter).padding(start = 16.dp, end = 16.dp, bottom = navigation + Bar.inset + Bar.height + 12.dp),
        ) { Snackbar(it) }
    }
    if (closedSheet) {
        RecentlyClosedSheet(browser, onDismiss = { closedSheet = false })
    }
    if (groupsSheet && groups.isNotEmpty()) {
        TabGroupsSheet(browser, groups, onRename = { groupsSheet = false; onRenameGroup(it) }, onDismiss = { groupsSheet = false })
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun RecentlyClosedSheet(browser: Browser, onDismiss: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    val scope = rememberCoroutineScope()
    val closed = remember { browser.recentlyClosedTabs() }
    val reopen: (Tab) -> Unit = { tab ->
        scope.launch { sheet.hide() }.invokeOnCompletion {
            onDismiss()
            browser.reopenClosedTab(tab.id)
        }
    }
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheet, shape = Corners.top(Radius.panel), containerColor = scheme.surfaceContainerLow) {
        Text(
            DeckMenuWords.recentlyClosed,
            modifier = Modifier.padding(start = 24.dp, end = 24.dp, bottom = 12.dp),
            style = MaterialType.titleMedium,
            color = scheme.onSurface,
        )
        if (closed.isEmpty()) {
            Text(
                DeckMenuWords.nothingClosed,
                modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 32.dp),
                style = MaterialType.bodyMedium,
                color = scheme.onSurfaceVariant,
                textAlign = TextAlign.Center,
            )
        } else {
            LazyColumn(
                modifier = Modifier.fillMaxWidth().heightIn(max = 480.dp).padding(horizontal = 16.dp),
                verticalArrangement = Arrangement.spacedBy(2.dp),
            ) {
                items(closed.size, key = { closed[it].id }) { index ->
                    ClosedTabRow(closed[index], segmentShape(index, closed.size)) { reopen(closed[index]) }
                }
            }
        }
        Box(Modifier.height(24.dp))
    }
}

@Composable
private fun ClosedTabRow(tab: Tab, shape: Shape, onReopen: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val title = tab.title.ifBlank { shownHost(tab.url).ifBlank { "Untitled Tab" } }
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(scheme.surfaceContainer)
            .clickable(onClickLabel = "Reopen", onClick = onReopen)
            .heightIn(min = 56.dp)
            .padding(horizontal = 16.dp, vertical = 8.dp)
            .semantics { contentDescription = "$title, ${shownHost(tab.url)}" },
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Favicon(tab.faviconUrl, tab.url, 24.dp)
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialType.bodyLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(shownHost(tab.url), style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Symbol(ArdiaSymbols.arrowUturnBackward, tint = scheme.onSurfaceVariant)
    }
}

@Composable
internal fun DeckEmpty(searching: Boolean, hasGroups: Boolean, incognito: Boolean, onArchive: () -> Unit, modifier: Modifier = Modifier) {
    val scheme = MaterialTheme.colorScheme
    Column(modifier, horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(if (searching) "No Results" else if (hasGroups) "All Groups Collapsed" else if (incognito) "No Incognito Tabs" else "No Open Tabs", style = MaterialType.titleLarge, color = scheme.onSurface, textAlign = TextAlign.Center)
        if (!searching && hasGroups) {
            Text("Open Tab Groups to expand a group.", style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
        } else if (!searching) {
            Text("Tabs you open appear here. Inactive tabs move to the Archive.", style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
            if (!incognito) TextButton(onClick = onArchive) { Text("Open Archive", style = MaterialType.labelLarge, color = scheme.primary) }
        }
    }
}
