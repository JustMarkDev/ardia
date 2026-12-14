package com.ardia.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedContent
import androidx.compose.animation.Crossfade
import androidx.compose.animation.core.FastOutSlowInEasing
import androidx.compose.animation.core.tween
import androidx.compose.animation.slideInHorizontally
import androidx.compose.animation.slideOutHorizontally
import androidx.compose.animation.togetherWith
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.State
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import com.ardia.android.ArdiaRustApp
import com.ardia.android.browse.Browser
import com.ardia.android.sync.AndroidSync
import com.ardia.android.sync.SyncHealth
import com.ardia.android.sync.syncProblemTitle
import com.ardia.android.sync.SyncSettingsPage
import com.ardia.android.sync.SyncState
import com.ardia.android.sync.syncStatusWords
import com.ardia.android.telemetry.Counted
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.android.telemetry.TelemetryWords
import com.ardia.android.telemetry.WhatsSentPane
import com.ardia.android.update.AppUpdates
import com.ardia.design.ArdiaSymbols
import kotlinx.coroutines.delay

internal enum class SettingsPane(val title: String) {
    Root("Settings"),
    Sync("Sync With Mac"),
    General("General"),
    Passwords(PasswordsWords.title),
    Tabs("Tabs"),
    Appearance("Appearance"),
    Theme("Theme"),
    Search("Search"),
    SearchEngine("Search Engine"),
    PictureInPicture("Picture in Picture"),
    SiteSettings("Site Settings"),
    FilterLists(FilterListWords.title),
    FilterList("Filter List"),
    MyFilters(FilterListWords.myFilters),
    Experimental("Experimental"),
    BrowseForMe("Browse for Me"),
    PinchToSummarize("Pinch to Summarize"),
    ClearData("Clear Browsing Data"),
    About("About Ardia"),
    WhatsSent(TelemetryWords.whatsSent),
    AppIcon(AppIconWords.title),
}

private data class ShownPane(val pane: SettingsPane, val depth: Int)

private class RootEntry(val pane: SettingsPane, val tint: Color, val vector: ImageVector?)

private const val PUSH_MS = 280

@Composable
fun SettingsScreen(browser: Browser) {
    val stack = remember { mutableStateListOf(SettingsPane.Root) }
    val sync = (LocalContext.current.applicationContext as? ArdiaRustApp)?.sync?.collectAsState()?.value
    val pop: () -> Unit = { if (stack.size > 1) stack.removeAt(stack.lastIndex) else browser.closeSettings() }
    val push: (SettingsPane) -> Unit = {
        stack.add(it)
        NativeTelemetry.countPublic(Counted.SettingsPanesOpened, browser.incognito.value)
    }
    val aboutPending by AppUpdates.aboutPending.collectAsState()
    LaunchedEffect(aboutPending) {
        if (aboutPending && AppUpdates.takeAboutRequest()) {
            stack.clear()
            stack.addAll(listOf(SettingsPane.Root, SettingsPane.General, SettingsPane.About))
        }
    }
    BackHandler { pop() }
    ProvideSettingsInk {
        AnimatedContent(
            targetState = ShownPane(stack.last(), stack.size),
            transitionSpec = {
                val forward = targetState.depth > initialState.depth
                val motion = tween<IntOffset>(PUSH_MS, easing = FastOutSlowInEasing)
                (slideInHorizontally(motion) { if (forward) it else -it / 3 } togetherWith slideOutHorizontally(motion) { if (forward) -it / 3 else it })
                    .apply { targetContentZIndex = if (forward) 1f else -1f }
            },
            label = "settingsPane",
        ) { shown ->
            val pane = shown.pane
            SettingsFrame(
                title = pane.title,
                back = if (pane == SettingsPane.Root) null else pop,
                done = if (pane == SettingsPane.Root) browser::closeSettings else null,
            ) {
                when (pane) {
                    SettingsPane.Root -> RootPane(sync, push)
                    SettingsPane.Sync -> sync?.let { Column(Modifier.fillMaxWidth()) { SyncSettingsPage(it) } }
                    SettingsPane.General -> GeneralPane(browser, push)
                    SettingsPane.Passwords -> PasswordsPane(syncOffered = sync != null, openSync = { push(SettingsPane.Sync) })
                    SettingsPane.Tabs -> TabsPane(browser)
                    SettingsPane.Appearance -> CompositionLocalProvider(LocalSettingsPush provides push) { AppearancePane(browser, sync, push) }
                    SettingsPane.Theme -> ThemeSettingsPane(browser, sync)
                    SettingsPane.Search -> SearchPane(browser, push)
                    SettingsPane.SearchEngine -> SearchEnginePane(browser)
                    SettingsPane.PictureInPicture -> PictureInPicturePane(browser)
                    SettingsPane.SiteSettings -> SiteSettingsPane(browser, push)
                    SettingsPane.FilterLists -> FilterListsPane(
                        browser.blocking,
                        openList = {
                            FilterListsNav.shownId = it
                            push(SettingsPane.FilterList)
                        },
                        openMyFilters = { push(SettingsPane.MyFilters) },
                    )
                    SettingsPane.FilterList -> FilterListPane(browser, FilterListsNav.shownId, done = pop)
                    SettingsPane.MyFilters -> MyFiltersPane(browser)
                    SettingsPane.Experimental -> ExperimentalPane(browser, push)
                    SettingsPane.BrowseForMe -> com.ardia.android.reading.BrowseForMeSettingsPane(browser.reading)
                    SettingsPane.PinchToSummarize -> PinchToSummarizePane(browser)
                    SettingsPane.ClearData -> ClearDataPane(browser, syncOffered = sync != null, done = pop)
                    SettingsPane.About -> AboutPane(browser, syncOffered = sync != null)
                    SettingsPane.WhatsSent -> WhatsSentPane()
                    SettingsPane.AppIcon -> AppIconPane(browser)
                }
            }
        }
    }
}

private val rootGroups = listOf(
    listOf(
        RootEntry(SettingsPane.General, SettingsTint.neutral, ArdiaSymbols.gear),
        RootEntry(SettingsPane.Passwords, SettingsTint.green, ArdiaSymbols.lockFill),
        RootEntry(SettingsPane.Tabs, SettingsTint.orange, ArdiaSymbols.squareOnSquare),
    ),
    listOf(
        RootEntry(SettingsPane.Appearance, SettingsTint.nightShade, null),
        RootEntry(SettingsPane.Search, SettingsTint.blue, ArdiaSymbols.magnifyingglass),
        RootEntry(SettingsPane.PictureInPicture, SettingsTint.green, ArdiaSymbols.pipEnter),
    ),
    listOf(
        RootEntry(SettingsPane.SiteSettings, SettingsTint.bottomBar, ArdiaSymbols.globe),
        RootEntry(SettingsPane.Experimental, SettingsTint.purple, ArdiaSymbols.sparkles),
    ),
)

@Composable
private fun RootPane(sync: AndroidSync?, open: (SettingsPane) -> Unit) {
    val updateDot = rememberUpdateDot()
    if (sync != null) {
        SettingsGroup { SyncCard(sync) { open(SettingsPane.Sync) } }
    }
    rootGroups.forEach { group ->
        SettingsGroup {
            group.forEachIndexed { index, entry ->
                SettingsNavRow(
                    title = entry.pane.title,
                    leading = { RootTile(entry) },
                    divider = index < group.lastIndex,
                    dot = entry.pane == SettingsPane.General && updateDot,
                ) { open(entry.pane) }
            }
        }
    }
}

@Composable
private fun RootTile(entry: RootEntry) {
    val vector = entry.vector
    if (vector != null) {
        SymbolTile(vector, entry.tint)
    } else {
        SettingsTile(entry.tint) { glyph -> HalfFilledCircle(glyph * 0.85f, Color.White) }
    }
}

private data class SyncLine(val text: String, val isWarning: Boolean)

private fun syncLine(state: SyncState, now: Long): SyncLine = when (state.health) {
    SyncHealth.Off -> if (state.legacySyncProblem != null) SyncLine("Sync Paused", true) else SyncLine("Every tab, anywhere.", false)
    SyncHealth.FolderProblem -> SyncLine(syncProblemTitle(state), true)
    SyncHealth.NeedsReset -> SyncLine("Out of Sync", true)
    SyncHealth.ChainMissing -> SyncLine(syncStatusWords(state, now), true)
    else -> SyncLine(syncStatusWords(state, now), false)
}

@Composable
private fun rememberMinute(): State<Long> = produceState(System.currentTimeMillis()) {
    while (true) {
        delay(60_000L)
        value = System.currentTimeMillis()
    }
}

@Composable
private fun SyncCard(sync: AndroidSync, onClick: () -> Unit) {
    val ink = LocalSettingsInk.current
    val state by sync.state.collectAsState()
    val now by rememberMinute()
    val line = syncLine(state, now)
    val source = remember { MutableInteractionSource() }
    val pressed by source.collectIsPressedAsState()
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(source, null, role = Role.Button, onClick = onClick)
            .background(if (pressed) ink.pressed else Color.Transparent)
            .semantics(mergeDescendants = true) {}
            .padding(horizontal = 16.dp, vertical = 12.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Row(Modifier.weight(1f), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(10.dp)) {
            SymbolTile(ArdiaSymbols.macbookAndIphone, SettingsTint.sync, SettingsLayout.syncTile)
            Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(SettingsPane.Sync.title, style = SettingsType.title3, color = ink.label)
                Crossfade(line, animationSpec = tween(180), label = "syncLine") { shown ->
                    Text(shown.text, style = SettingsType.subheadline, color = if (shown.isWarning) ink.warning else ink.secondary, maxLines = 2)
                }
            }
        }
        Symbol(ArdiaSymbols.chevronRight, size = SettingsLayout.chevron, tint = ink.tertiary)
    }
}
