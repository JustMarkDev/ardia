package com.ardia.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.adaptive.ExperimentalMaterial3AdaptiveApi
import androidx.compose.material3.adaptive.currentWindowAdaptiveInfoV2
import androidx.compose.material3.adaptive.layout.calculatePaneScaffoldDirective
import androidx.compose.material3.adaptive.navigation.BackNavigationBehavior
import androidx.compose.material3.adaptive.navigation3.ListDetailSceneStrategy
import androidx.compose.material3.adaptive.navigation3.rememberListDetailSceneStrategy
import androidx.navigation3.runtime.NavEntry
import androidx.navigation3.ui.NavDisplay
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateListOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalWindowInfo
import androidx.compose.ui.unit.dp
import com.ardia.android.ArdiaRustApp
import com.ardia.android.browse.Browser
import com.ardia.android.sync.AndroidSync
import com.ardia.android.sync.SyncSettingsPage
import com.ardia.android.telemetry.Counted
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.android.telemetry.TelemetryWords
import com.ardia.android.telemetry.WhatsSentPane
import com.ardia.android.update.AppUpdates
import com.ardia.design.ArdiaSymbols
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.asStateFlow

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
    CustomSiteSearches(SiteSearchWords.title),
    AirTraffic("Air Traffic Control"),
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
    Licenses("Open Source Licenses"),
    WhatsSent(TelemetryWords.whatsSent),
    AppIcon(AppIconWords.title),
    Debug(DesignGalleryWords.debug),
    DesignSystem(DesignGalleryWords.title),
}

internal object SettingsNav {
    private val target = MutableStateFlow<SettingsPane?>(null)
    val pending = target.asStateFlow()

    fun request(pane: SettingsPane) {
        target.value = pane
    }

    fun take(): SettingsPane? {
        val next = target.value ?: return null
        target.value = null
        return next
    }
}

internal fun MutableList<SettingsPane>.selectCategory(category: SettingsPane): Boolean {
    if (size == 2 && last() == category) return false
    subList(1, size).clear()
    add(category)
    return true
}

@OptIn(ExperimentalMaterial3AdaptiveApi::class)
@Composable
fun SettingsScreen(browser: Browser) {
    val stack = rememberSaveable { mutableStateListOf(SettingsPane.Root) }
    var shownFilterListId by rememberSaveable { mutableStateOf(FilterListsNav.shownId) }
    LaunchedEffect(shownFilterListId) {
        if (shownFilterListId != null) FilterListsNav.shownId = shownFilterListId
    }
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
    val navPending by SettingsNav.pending.collectAsState()
    LaunchedEffect(navPending) {
        val next = SettingsNav.take() ?: return@LaunchedEffect
        stack.clear()
        stack.addAll(listOf(SettingsPane.Root, next))
    }
    val directive = calculatePaneScaffoldDirective(currentWindowAdaptiveInfoV2())
    val strategy = rememberListDetailSceneStrategy<SettingsPane>(
        directive = if (directive.maxHorizontalPartitions > 1) {
            directive.copy(
                horizontalPartitionSpacerSize = 0.dp,
                defaultPanePreferredWidth = LocalWindowInfo.current.containerDpSize.width * 0.43f,
            )
        } else directive,
        backNavigationBehavior = BackNavigationBehavior.PopLatest,
    )
    val split = strategy.directive.maxHorizontalPartitions > 1
    val visibleStack = stack.toList()
    val selectedCategory = if (split) visibleStack.getOrNull(1) else null
    val currentSplit by rememberUpdatedState(split)
    val currentSelectedCategory by rememberUpdatedState(selectedCategory)
    val currentSync by rememberUpdatedState(sync)
    val currentFilterListId by rememberUpdatedState(shownFilterListId)
    BackHandler(enabled = stack.size == 1) { browser.closeSettings() }
    NavDisplay(
        modifier = Modifier.background(MaterialTheme.colorScheme.surfaceContainer),
        backStack = visibleStack,
        onBack = pop,
        sceneStrategies = listOf(strategy),
        entryProvider = { destination ->
            val metadata = if (destination == SettingsPane.Root) {
                ListDetailSceneStrategy.listPane(detailPlaceholder = {
                    EmptyState(ArdiaSymbols.gear, "Select a setting")
                })
            } else {
                ListDetailSceneStrategy.detailPane()
            }
            val isTopLevelCategory = visibleStack.getOrNull(1) == destination
            NavEntry(destination, metadata = metadata) { pane ->
                val side = when {
                    !currentSplit -> SettingsPaneSide.Single
                    pane == SettingsPane.Root -> SettingsPaneSide.List
                    else -> SettingsPaneSide.Detail
                }
                val hideBack = pane == SettingsPane.Root || (currentSplit && isTopLevelCategory)
                CompositionLocalProvider(LocalSettingsPaneSide provides side) {
                    SettingsDestination(
                        pane,
                        browser,
                        currentSync,
                        pop,
                        push,
                        hideBack,
                        currentSelectedCategory,
                        currentFilterListId,
                        onOpenFilterList = {
                            shownFilterListId = it
                            FilterListsNav.shownId = it
                        },
                    ) { category ->
                        if (stack.selectCategory(category)) {
                            NativeTelemetry.countPublic(Counted.SettingsPanesOpened, browser.incognito.value)
                        }
                    }
                }
            }
        },
    )
}

@Composable
private fun SettingsDestination(
    pane: SettingsPane,
    browser: Browser,
    sync: AndroidSync?,
    pop: () -> Unit,
    push: (SettingsPane) -> Unit,
    hideBack: Boolean,
    selectedCategory: SettingsPane?,
    shownFilterListId: String?,
    onOpenFilterList: (String) -> Unit,
    select: (SettingsPane) -> Unit,
) {
    if (pane == SettingsPane.Root) {
        SettingsHome(browser, sync, selectedCategory, select)
        return
    }
    if (pane == SettingsPane.DesignSystem) {
        DesignSystemGallery(back = pop)
        return
    }
    if (pane == SettingsPane.AirTraffic) {
        AirTrafficPane(browser, onClose = pop)
        return
    }
    SettingsFrame(
        title = pane.title,
        back = if (hideBack) null else pop,
        close = null,
    ) {
        when (pane) {
            SettingsPane.Sync -> sync?.let { Column(Modifier.fillMaxWidth()) { SyncSettingsPage(it) } }
            SettingsPane.General -> GeneralPane(browser, push)
            SettingsPane.Passwords -> PasswordsPane(syncOffered = sync != null, openSync = { push(SettingsPane.Sync) })
            SettingsPane.Tabs -> TabsPane(browser)
            SettingsPane.Appearance -> CompositionLocalProvider(LocalSettingsPush provides push) { AppearancePane(browser, sync, push) }
            SettingsPane.Theme -> ThemeSettingsPane(browser, sync)
            SettingsPane.Search -> SearchPane(browser, push)
            SettingsPane.SearchEngine -> SearchEnginePane(browser)
            SettingsPane.CustomSiteSearches -> CustomSiteSearchesPane(browser)
            SettingsPane.PictureInPicture -> PictureInPicturePane(browser)
            SettingsPane.SiteSettings -> SiteSettingsPane(browser, push)
            SettingsPane.FilterLists -> FilterListsPane(
                browser.blocking,
                openList = {
                    onOpenFilterList(it)
                    push(SettingsPane.FilterList)
                },
                openMyFilters = { push(SettingsPane.MyFilters) },
            )
            SettingsPane.FilterList -> FilterListPane(browser, shownFilterListId ?: FilterListsNav.shownId, done = pop)
            SettingsPane.MyFilters -> MyFiltersPane(browser)
            SettingsPane.Experimental -> ExperimentalPane(browser, push)
            SettingsPane.BrowseForMe -> com.ardia.android.reading.BrowseForMeSettingsPane(browser.reading)
            SettingsPane.PinchToSummarize -> PinchToSummarizePane(browser)
            SettingsPane.ClearData -> ClearDataPane(browser, syncOffered = sync != null, done = pop)
            SettingsPane.About -> AboutPane(browser, syncOffered = sync != null, open = push)
            SettingsPane.Licenses -> LicensesPane(browser)
            SettingsPane.WhatsSent -> WhatsSentPane()
            SettingsPane.AppIcon -> AppIconPane(browser)
            SettingsPane.Debug -> DebugPane(push)
            SettingsPane.Root, SettingsPane.DesignSystem, SettingsPane.AirTraffic -> Unit
        }
    }
}

@Composable
private fun DebugPane(open: (SettingsPane) -> Unit) {
    SettingsGroup(header = "Design") {
        item { SettingsNavRow(SettingsPane.DesignSystem.title, detail = "Foundations, components and patterns") { open(SettingsPane.DesignSystem) } }
    }
}
