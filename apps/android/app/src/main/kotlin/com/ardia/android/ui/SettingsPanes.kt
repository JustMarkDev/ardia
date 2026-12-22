package com.ardia.android.ui

import android.app.role.RoleManager
import android.content.Context
import android.content.Intent
import android.text.format.DateUtils
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.ardia.android.BuildConfig
import com.ardia.android.update.AppUpdates
import com.ardia.android.browse.Browser
import com.ardia.android.filtering.AndroidBlocking
import com.ardia.android.filtering.BlockingOverview
import com.ardia.android.reading.ModelReadiness
import com.ardia.android.reading.SummaryWriterChoice
import com.ardia.android.media.isSplit
import com.ardia.android.sync.AndroidSync
import com.ardia.android.system.AppLinks
import com.ardia.android.telemetry.Counted
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.android.telemetry.usageSharingRows
import com.ardia.android.theme.MaterialType
import com.ardia.android.theme.appearanceOf
import com.ardia.android.theme.materialYouOn
import com.ardia.blocking.BlockingCategory
import com.ardia.design.ArdiaLogoMark
import com.ardia.design.ArdiaSymbols
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.TabOrigin
import kotlinx.coroutines.launch
import java.text.NumberFormat
import java.util.Calendar

private val archiveChoices = listOf(
    "oneHour" to "After 1 hour",
    "fourHours" to "After 4 hours",
    "twelveHours" to "After 12 hours",
    "day" to "After 1 day",
    "threeDays" to "After 3 days",
    "week" to "After 7 days",
    "never" to "Never",
)

private val appLinkChoices = listOf(
    AppLinks.IN_ARDIA to "Ardia",
    AppLinks.IN_APP to "App",
)

private val swipeChoices = listOf(
    "screenEdges" to "Edges",
    "anywhere" to "Anywhere",
    "disabled" to "Off",
)

private val skipChoices = listOf("10", "15", "30").map { it to "$it seconds" }

private object PictureInPictureWords {
    const val keepsPlaying = "Keep playing in the background"
    const val keepsPlayingFooter = "Videos and music keep playing when you switch tabs or leave Ardia."
    const val miniPlayer = "Mini player"
    const val miniPlayerFooter = "Shows what’s playing on other tabs. Tap it to go back."
    const val everySpace = "Show in every space"
    const val everySpaceFooter = "Not only in the space that’s playing."
    const val automatic = "Automatic Picture in Picture"
    const val automaticFooter = "A video playing full screen floats when you leave Ardia."
    const val skipLength = "Skip length"
    const val skipLengthFooter = "How far the skip buttons move."
}

private object PinchWords {
    const val title = "Pinch to Summarize"
    const val subtitle = "Pinch in on a page, or choose Summarize Page in the page menu, for a short summary over the page you’re reading."
    const val onDevice = "On This Phone"
    const val onDeviceDetail = "Gemini Nano, on phones that have it"
    const val chatGPT = "ChatGPT"
    const val chatGPTDetail = "Your ChatGPT Plus or Pro plan"
    const val onDeviceFooter = "By default, the page’s text stays on this phone."
    const val chatGPTFooter = "Choosing ChatGPT sends the text Ardia extracts from each regular page you summarize straight from this phone to OpenAI on your plan, never through a server of ours. Incognito pages stay on this phone unless you tap Summarize with ChatGPT on the summary card. Usage counts toward your ChatGPT limits."
    const val offFooter = "Off until you turn it on. Ardia reads a page only when you pinch in or choose Summarize Page."
}

@Composable
private fun settingText(browser: Browser, key: SettingKey, fallback: String): String {
    val values by browser.store.settingValues.collectAsState()
    return (values[key] as? SettingValue.Text)?.v1 ?: fallback
}

@Composable
private fun settingFlag(browser: Browser, key: SettingKey, fallback: Boolean): Boolean {
    val values by browser.store.settingValues.collectAsState()
    return (values[key] as? SettingValue.Bool)?.v1 ?: fallback
}

internal fun offeredBrowserRole(context: Context): RoleManager? = context.getSystemService(RoleManager::class.java)?.takeIf {
    it.isRoleAvailable(RoleManager.ROLE_BROWSER) && !it.isRoleHeld(RoleManager.ROLE_BROWSER)
}

@Composable
internal fun GeneralPane(browser: Browser, open: (SettingsPane) -> Unit) {
    val context = LocalContext.current
    var offeredRole by remember(context) { mutableStateOf(offeredBrowserRole(context)) }
    val askDefault = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        offeredRole = offeredBrowserRole(context)
    }
    val clearsOnExit = settingFlag(browser, SettingKey.CLEAR_DATA_ON_EXIT, false)
    val settings by browser.store.settingValues.collectAsState()
    val explicitSettings by browser.store.explicitSettings.collectAsState()
    val appLinks = AppLinks.choice(settings, explicitSettings)
    offeredRole?.let { roles ->
        SettingsGroup {
            item {
                SettingsNavRow(
                    "Default Browser",
                    leading = { SettingsIconBadge(ArdiaSymbols.safariFill, SettingsBadgeTints.blue) },
                ) {
                    askDefault.launch(roles.createRequestRoleIntent(RoleManager.ROLE_BROWSER))
                }
            }
        }
    }
    SettingsGroup(header = "Links") {
        item {
            SettingsPickerRow(
                "Open App Links In",
                appLinkChoices,
                appLinks,
                leading = { SettingsIconBadge(ArdiaSymbols.arrowUpForwardAppFill, SettingsBadgeTints.blue) },
            ) { browser.store.setText(SettingKey.APP_LINKS, it) }
        }
    }
    SettingsGroup(header = "Privacy") {
        item {
            SettingsNavRow(
                "Clear Browsing Data",
                leading = { SettingsIconBadge(ArdiaSymbols.trash, SettingsBadgeTints.pink) },
            ) { open(SettingsPane.ClearData) }
        }
        item {
            SettingsToggleRow(
                "Clear Data on Exit",
                clearsOnExit,
                leading = { SettingsIconBadge(ArdiaSymbols.handRaisedFill, SettingsBadgeTints.pink) },
            ) { browser.setClearsDataOnExit(it) }
        }
        usageSharingRows(browser) { open(SettingsPane.WhatsSent) }
    }
    SettingsGroup(header = "About") {
        item {
            SettingsNavRow(
                "Set Up Ardia Again",
                leading = { SettingsIconBadge(ArdiaSymbols.handWaveFill, SettingsBadgeTints.blue) },
            ) {
                browser.store.set(SettingKey.ONBOARDING_STEP, SettingValue.Unset)
                browser.store.setFlag(SettingKey.FINISHED_ONBOARDING, false)
                browser.closeSettings()
            }
        }
        item {
            SettingsNavRow(
                "About Ardia",
                leading = { SettingsIconBadge(ArdiaSymbols.info, SettingsBadgeTints.blue) },
                dot = rememberUpdateDot(),
            ) { open(SettingsPane.About) }
        }
    }
}

@Composable
internal fun TabsPane(browser: Browser) {
    val context = LocalContext.current
    val interval = settingText(browser, SettingKey.AUTO_ARCHIVE_INTERVAL, "never")
    val values by browser.store.settingValues.collectAsState()
    val grid = (values[SettingKey.DECK_GRID] as? SettingValue.Bool)?.v1 == true
    val showGrid: (Boolean) -> Unit = { next ->
        if (next != grid) {
            browser.store.setFlag(SettingKey.DECK_GRID, next)
            browser.layoutChanged()
            if (next) NativeTelemetry.countPublic(Counted.DeckGridShown, browser.incognito.value)
        }
    }
    SettingsGroup(header = "Tab view", footer = "How your open tabs are laid out. Swipe up on the bottom bar to see them.") {
        item { SettingsCheckRow("Stack", !grid) { showGrid(false) } }
        item { SettingsCheckRow("Grid", grid) { showGrid(true) } }
    }
    SettingsGroup(header = "Clean up", footer = "Moves tabs you haven't used in this long to the Archive.") {
        item {
            SettingsPickerRow(
                "Archive inactive tabs",
                archiveChoices,
                interval,
                leading = { SettingsIconBadge(ArdiaSymbols.archiveboxFill, SettingsBadgeTints.amber) },
            ) {
                browser.store.setText(SettingKey.AUTO_ARCHIVE_INTERVAL, it)
                browser.runAutoArchive()
            }
        }
    }
    SettingsGroup(header = "Export") {
        item {
            SettingsNavRow(
                "Export Open Tabs",
                leading = { SettingsIconBadge(ArdiaSymbols.squareAndArrowUpFill, SettingsBadgeTints.blue) },
            ) { exportOpenTabs(context, browser) }
        }
    }
}

private fun exportOpenTabs(context: Context, browser: Browser) {
    val urls = browser.visibleTabs(privately = false).sortedBy { it.position }.map { it.url }.filter { it.startsWith("https://") || it.startsWith("http://") }
    if (urls.isEmpty()) {
        browser.notice("No Open Tabs")
        return
    }
    val send = Intent(Intent.ACTION_SEND)
        .setType("text/plain")
        .putExtra(Intent.EXTRA_SUBJECT, "Open Tabs from Ardia")
        .putExtra(Intent.EXTRA_TEXT, urls.joinToString("\n"))
    runCatching { context.startActivity(Intent.createChooser(send, "Open Tabs from Ardia")) }
}

@Composable
internal fun PictureInPicturePane(browser: Browser) {
    val keepsPlaying = settingFlag(browser, SettingKey.KEEPS_PLAYING, true)
    val miniPlayer = settingFlag(browser, SettingKey.MINI_PLAYER, true)
    val everySpace = settingFlag(browser, SettingKey.MINI_PLAYER_EVERY_SPACE, false)
    val automatic = settingFlag(browser, SettingKey.AUTO_PICTURE_IN_PICTURE, true)
    val skip = settingText(browser, SettingKey.MEDIA_SKIP_SECONDS, "15")
    val split = browser.snapshot.collectAsState().value.spaces.isSplit()
    SettingsGroup(footer = PictureInPictureWords.keepsPlayingFooter) {
        item {
            SettingsToggleRow(
                PictureInPictureWords.keepsPlaying,
                keepsPlaying,
                leading = { SettingsIconBadge(ArdiaSymbols.speakerWave2Fill, SettingsBadgeTints.pink) },
            ) { browser.store.setFlag(SettingKey.KEEPS_PLAYING, it) }
        }
    }
    SettingsGroup(footer = PictureInPictureWords.miniPlayerFooter) {
        item {
            SettingsToggleRow(
                PictureInPictureWords.miniPlayer,
                miniPlayer,
                leading = { SettingsIconBadge(ArdiaSymbols.playFill, SettingsBadgeTints.pink) },
            ) { browser.store.setFlag(SettingKey.MINI_PLAYER, it) }
        }
    }
    if (split && miniPlayer) {
        SettingsGroup(footer = PictureInPictureWords.everySpaceFooter) {
            item {
                SettingsToggleRow(
                    PictureInPictureWords.everySpace,
                    everySpace,
                    leading = { SettingsIconBadge(ArdiaSymbols.squareStack, SettingsBadgeTints.pink) },
                ) { browser.store.setFlag(SettingKey.MINI_PLAYER_EVERY_SPACE, it) }
            }
        }
    }
    SettingsGroup(footer = PictureInPictureWords.automaticFooter) {
        item {
            SettingsToggleRow(
                PictureInPictureWords.automatic,
                automatic,
                leading = { SettingsIconBadge(ArdiaSymbols.pipEnter, SettingsBadgeTints.pink) },
            ) { browser.store.setFlag(SettingKey.AUTO_PICTURE_IN_PICTURE, it) }
        }
    }
    SettingsGroup(footer = PictureInPictureWords.skipLengthFooter) {
        item {
            SettingsPickerRow(
                PictureInPictureWords.skipLength,
                skipChoices,
                skip,
                leading = { SettingsIconBadge(ArdiaSymbols.forwardFill, SettingsBadgeTints.pink) },
            ) { browser.store.setText(SettingKey.MEDIA_SKIP_SECONDS, it) }
        }
    }
}

@Composable
internal fun SearchPane(browser: Browser, open: (SettingsPane) -> Unit) {
    val engineId = settingText(browser, SettingKey.SEARCH_ENGINE, "google")
    val suggestions = settingFlag(browser, SettingKey.SEARCH_SUGGESTIONS, true)
    val engineName = remember(engineId) { browser.store.omnibox.currentEngine().name }
    val siteCount = remember { runCatching { browser.store.omnibox.siteSearches().size }.getOrDefault(0) }
    SettingsGroup(header = "Search engine") {
        item {
            SettingsNavRow(
                "Search engine",
                value = engineName,
                leading = { SettingsIconBadge(ArdiaSymbols.magnifyingglass, SettingsBadgeTints.sky) },
            ) { open(SettingsPane.SearchEngine) }
        }
        item {
            SettingsNavRow(
                SiteSearchWords.title,
                value = SiteSearchWords.count(siteCount),
                leading = { SettingsIconBadge(ArdiaSymbols.globe, SettingsBadgeTints.sky) },
            ) { open(SettingsPane.CustomSiteSearches) }
        }
        item {
            SettingsToggleRow(
                "Search Suggestions",
                suggestions,
                leading = { SettingsIconBadge(ArdiaSymbols.sparkles, SettingsBadgeTints.sky) },
            ) {
                browser.store.setFlag(SettingKey.SEARCH_SUGGESTIONS, it)
            }
        }
    }
}

@Composable
internal fun SearchEnginePane(browser: Browser) {
    val current = settingText(browser, SettingKey.SEARCH_ENGINE, "google")
    val engines = remember { browser.store.omnibox.engines().filter { !it.custom } }
    SettingsGroup {
        engines.forEach { engine ->
            item {
                SettingsCheckRow(engine.name, engine.id == current) {
                    browser.store.setText(SettingKey.SEARCH_ENGINE, engine.id)
                    browser.store.configureSearch()
                }
            }
        }
    }
}

private object BlockingWords {
    const val header = "Content blocking"
    const val ads = "Block Ads"
    const val trackers = "Block Trackers"
    const val cookieBanners = "Block Cookie Banners"
    const val turnOn = "Turn On Content Blocking"
    const val offFooter = "Content blocking is off, so ads, trackers and cookie banners load on every site."
    const val update = "Update Filter Lists"
    const val trustedHeader = "Trusted sites"
    const val trustedFooter = "Ads, trackers and cookie banners load on these sites."
    const val unblock = "Block Again"
    const val offline = "You’re offline. Filter lists update when you’re back online."
}

private fun listsFooter(overview: BlockingOverview, now: Long): String {
    val numbers = NumberFormat.getIntegerInstance()
    val lists = if (overview.listCount == 1) "1 filter list" else "${numbers.format(overview.listCount)} filter lists"
    val rules = if (overview.ruleCount == 1) "1 rule" else "${numbers.format(overview.ruleCount)} rules"
    val updated = when {
        overview.isUpdating -> "Updating…"
        overview.lastUpdated != null -> "Updated ${DateUtils.getRelativeTimeSpanString(overview.lastUpdated, now, DateUtils.MINUTE_IN_MILLIS)}."
        else -> null
    }
    val trouble = overview.problem ?: if (overview.isOffline) BlockingWords.offline else null
    return listOfNotNull("$lists, $rules.", updated, trouble).joinToString(" ")
}

@Composable
private fun ContentBlockingGroups(blocking: AndroidBlocking, openFilterLists: () -> Unit) {
    val overview by blocking.overview.collectAsState()
    val scope = rememberCoroutineScope()
    val now = remember(overview.lastUpdated, overview.isUpdating) { System.currentTimeMillis() }
    SettingsGroup(header = BlockingWords.header, footer = if (overview.isEnabled) listsFooter(overview, now) else BlockingWords.offFooter) {
        if (!overview.isEnabled) {
            item { SettingsButtonRow(BlockingWords.turnOn) { blocking.turnOn() } }
        } else {
            item {
                SettingsToggleRow(
                    BlockingWords.ads,
                    overview.blocksAds,
                    leading = { SettingsIconBadge(ArdiaSymbols.handRaisedFill, SettingsBadgeTints.teal) },
                ) { blocking.setCategory(BlockingCategory.ADS, it) }
            }
            item {
                SettingsToggleRow(
                    BlockingWords.trackers,
                    overview.blocksTrackers,
                    leading = { SettingsIconBadge(ArdiaSymbols.checkmarkShieldFill, SettingsBadgeTints.teal) },
                ) { blocking.setCategory(BlockingCategory.TRACKERS, it) }
            }
            item {
                SettingsToggleRow(
                    BlockingWords.cookieBanners,
                    overview.hidesCookieBanners,
                    leading = { SettingsIconBadge(ArdiaSymbols.eraserFill, SettingsBadgeTints.teal) },
                ) { blocking.setCategory(BlockingCategory.COOKIE_BANNERS, it) }
            }
            item { FilterListsRow(blocking, open = openFilterLists) }
            item { SettingsButtonRow(BlockingWords.update, busy = overview.isUpdating) { scope.launch { blocking.updateNow() } } }
        }
    }
    if (overview.isEnabled && overview.trustedSites.isNotEmpty()) {
        SettingsGroup(header = BlockingWords.trustedHeader, footer = BlockingWords.trustedFooter) {
            overview.trustedSites.forEach { host ->
                item {
                    SettingsNavRow(host, value = BlockingWords.unblock, valueActs = true) {
                        blocking.blockOnSiteAgain(host)
                    }
                }
            }
        }
    }
}

@Composable
internal fun SiteSettingsPane(browser: Browser, open: (SettingsPane) -> Unit) {
    val swipe = settingText(browser, SettingKey.SWIPE_NAVIGATION, "screenEdges")
    val collapses = settingFlag(browser, SettingKey.COLLAPSE_BOTTOM_BAR, true)
    ContentBlockingGroups(browser.blocking) { open(SettingsPane.FilterLists) }
    SettingsGroup(header = "Browsing") {
        item {
            SettingsPickerRow(
                "Swipe to Navigate",
                swipeChoices,
                swipe,
                leading = { SettingsIconBadge(ArdiaSymbols.handDrawFill, SettingsBadgeTints.blue) },
            ) { browser.store.setText(SettingKey.SWIPE_NAVIGATION, it) }
        }
        item {
            SettingsToggleRow(
                "Collapse Bottom Bar",
                collapses,
                leading = { SettingsIconBadge(ArdiaSymbols.platterFilledBottomAndArrowDownIphone, SettingsBadgeTints.teal) },
            ) { browser.store.setFlag(SettingKey.COLLAPSE_BOTTOM_BAR, it) }
        }
    }
    SitePermissionsGroup(browser.sitePermissions)
}

@Composable
internal fun ExperimentalPane(browser: Browser, open: (SettingsPane) -> Unit) {
    SettingsGroup {
        item {
            SettingsNavRow(
                "Browse for Me",
                value = com.ardia.android.reading.browseForMeRowValue(browser.reading),
                leading = { SettingsIconBadge(ArdiaSymbols.sparkles, SettingsBadgeTints.purple) },
            ) { open(SettingsPane.BrowseForMe) }
        }
        item {
            SettingsNavRow(
                PinchWords.title,
                value = pinchRowValue(browser),
                leading = { SettingsIconBadge(ArdiaSymbols.docPlaintext, SettingsBadgeTints.purple) },
            ) { open(SettingsPane.PinchToSummarize) }
        }
    }
}

@Composable
private fun pinchRowValue(browser: Browser): String {
    val reading = browser.reading
    val on by reading.choices.summariesOn.collectAsState()
    val writer by reading.choices.writer.collectAsState()
    val cloud by reading.cloud.collectAsState()
    val connected = cloud?.isConnected?.collectAsState()?.value == true
    return when {
        !on -> "Off"
        writer == SummaryWriterChoice.ChatGPT && cloud != null -> if (connected) PinchWords.chatGPT else "ChatGPT, Not Connected"
        else -> PinchWords.onDevice
    }
}

@Composable
internal fun PinchToSummarizePane(browser: Browser) {
    val reading = browser.reading
    val on by reading.choices.summariesOn.collectAsState()
    val writer by reading.choices.writer.collectAsState()
    val cloud by reading.cloud.collectAsState()
    val connected = cloud?.isConnected?.collectAsState()?.value == true
    var readiness by remember { mutableStateOf<ModelReadiness?>(null) }
    LaunchedEffect(reading) { readiness = reading.modelReadiness() }
    val choosesChatGPT = cloud != null && writer == SummaryWriterChoice.ChatGPT
    SettingsHero(PinchWords.title, PinchWords.subtitle) { SettingsAvatarTile(ArdiaSymbols.sparkles, SettingsLayout.heroTile) }
    SettingsGroup(footer = if (on) null else PinchWords.offFooter) {
        item { SettingsToggleRow(PinchWords.title, on) { reading.turnSummaries(it) } }
    }
    if (on) {
        val footer = when {
            cloud == null -> listOfNotNull(PinchWords.onDeviceFooter, readinessNote(reading.model.name, readiness)).joinToString(" ")
            choosesChatGPT -> PinchWords.chatGPTFooter
            else -> "${PinchWords.onDeviceFooter} ${PinchWords.chatGPTFooter}"
        }
        SettingsGroup(footer = footer) {
            item {
                SettingsCheckRow(PinchWords.onDevice, !choosesChatGPT, detail = PinchWords.onDeviceDetail) {
                    reading.chooseWriter(SummaryWriterChoice.OnDevice)
                }
            }
            if (cloud != null) {
                item {
                    SettingsCheckRow(PinchWords.chatGPT, choosesChatGPT, detail = PinchWords.chatGPTDetail, enabled = connected) {
                        reading.chooseWriter(SummaryWriterChoice.ChatGPT)
                    }
                }
            }
        }
    }
}

private fun readinessNote(name: String, readiness: ModelReadiness?): String? = when (readiness) {
    is ModelReadiness.Missing -> if (readiness.isDownloading) "$name is downloading. Until then, you’ll see the page’s key lines." else "${readiness.reason}. You’ll see the page’s key lines instead."
    else -> null
}

@Composable
internal fun AppearancePane(browser: Browser, sync: AndroidSync?, open: (SettingsPane) -> Unit) {
    val values by browser.store.settingValues.collectAsState()
    val choice = remember(values) { appearanceOf(values) }
    val interfaceStyle = (values[SettingKey.INTERFACE_STYLE] as? SettingValue.Text)?.v1 ?: "glass"
    val clarity = (values[SettingKey.GLASS_CLARITY] as? SettingValue.Number)?.v1 ?: 0.5
    val glass = glassClarityOffer(choice.material, interfaceStyle, reduceTransparency = false)
    val syncEnabled = syncStateOf(sync)?.isEnabled == true
    AppearancePreviewCard(choice, interfaceStyle, clarity)
    ColorGroup(browser, choice, syncEnabled, open)
    SchemeGroup(browser, choice, offersSync = syncEnabled)
    InterfaceStyleGroup(browser, choice, interfaceStyle)
    if (glass != GlassClarityOffer.Hidden) GlassGroup(browser, clarity, reduced = glass == GlassClarityOffer.Reduced)
    if (!choice.material) BarGroups(browser, choice)
    AppIconGroup()
}

@Composable
internal fun ThemeSettingsPane(browser: Browser, sync: AndroidSync?) {
    val values by browser.store.settingValues.collectAsState()
    ThemePane(browser, remember(values) { appearanceOf(values) }, syncEnabled = syncStateOf(sync)?.isEnabled == true)
}

private enum class ClearRange(val title: String, val phrase: String) {
    LastHour("Last Hour", "from the last hour"),
    Today("Today", "from today"),
    TodayAndYesterday("Today and Yesterday", "from today and yesterday"),
    AllTime("All Time", "from all time"),
}

private fun ClearRange.since(now: Long): Long? {
    val midnight = Calendar.getInstance().apply {
        timeInMillis = now
        set(Calendar.HOUR_OF_DAY, 0)
        set(Calendar.MINUTE, 0)
        set(Calendar.SECOND, 0)
        set(Calendar.MILLISECOND, 0)
    }
    return when (this) {
        ClearRange.LastHour -> now - 3_600_000L
        ClearRange.Today -> midnight.timeInMillis
        ClearRange.TodayAndYesterday -> midnight.apply { add(Calendar.DAY_OF_YEAR, -1) }.timeInMillis
        ClearRange.AllTime -> null
    }
}

private data class ClearChoice(val history: Boolean, val cache: Boolean, val cookies: Boolean, val archive: Boolean) {
    val isEmpty: Boolean get() = !history && !cache && !cookies && !archive
}

private fun joinList(items: List<String>): String = when (items.size) {
    0, 1 -> items.joinToString("")
    2 -> "${items[0]} and ${items[1]}"
    else -> "${items.dropLast(1).joinToString(", ")}, and ${items.last()}"
}

private fun clearNames(choice: ClearChoice): List<String> = buildList {
    if (choice.history) add("History")
    if (choice.cache) add("Cache")
    if (choice.cookies) add("Cookies")
    if (choice.archive) add("Archived Tabs")
}

private fun websiteDataIgnoresRange(choice: ClearChoice, range: ClearRange) = range != ClearRange.AllTime && (choice.cache || choice.cookies)

private fun clearTitle(choice: ClearChoice, range: ClearRange): String {
    if (!websiteDataIgnoresRange(choice, range)) return "Clear ${joinList(clearNames(choice))} ${range.phrase}?"
    val websiteData = buildList {
        if (choice.cache) add("Cache")
        if (choice.cookies) add("Cookies")
    }
    val allTime = "${joinList(websiteData)} from all time"
    return if (choice.history) "Clear History ${range.phrase}, and $allTime?" else "Clear $allTime?"
}

private fun clearMessage(choice: ClearChoice) =
    if (choice.cookies) "You’ll be signed out of websites. Open tabs stay open." else "Open tabs stay open, and you stay signed in to websites."

private fun clearFooter(choice: ClearChoice, range: ClearRange, syncOffered: Boolean): String {
    if (choice.isEmpty) return "Choose what to clear."
    val lines = mutableListOf<String>()
    if (choice.history) lines += if (syncOffered) "History clears from this phone. Your Mac’s history stays on your Mac." else "History clears from this phone."
    lines += if (choice.cookies) "Clearing cookies signs you out of websites." else "You’ll stay signed in to websites."
    if (websiteDataIgnoresRange(choice, range)) {
        val names = listOfNotNull(if (choice.cache) "the cache" else null, if (choice.cookies) "cookies and site data" else null)
        lines += "This phone can only clear ${joinList(names)} entirely, so ${if (names.size > 1) "they clear" else "it clears"} from all time."
    }
    return lines.joinToString(" ")
}

@Composable
internal fun ClearDataPane(browser: Browser, syncOffered: Boolean, done: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val scope = rememberCoroutineScope()
    var range by remember { mutableStateOf(ClearRange.Today) }
    var history by remember { mutableStateOf(true) }
    var cache by remember { mutableStateOf(true) }
    var cookies by remember { mutableStateOf(false) }
    var archive by remember { mutableStateOf(false) }
    var clearing by remember { mutableStateOf(false) }
    var confirming by remember { mutableStateOf(false) }
    val choice = ClearChoice(history, cache, cookies, archive && range == ClearRange.AllTime)
    SettingsGroup {
        item { SettingsPickerRow("Time Range", ClearRange.entries.map { it to it.title }, range) { range = it } }
    }
    SettingsGroup(header = "Clear", footer = clearFooter(choice, range, syncOffered)) {
        item { SettingsToggleRow("History", history) { history = it } }
        item { SettingsToggleRow("Cache", cache) { cache = it } }
        item { SettingsToggleRow("Cookies and Site Data", cookies) { cookies = it } }
        if (range == ClearRange.AllTime) item { SettingsToggleRow("Archived Tabs", archive) { archive = it } }
    }
    SettingsGroup {
        item { SettingsButtonRow("Clear Data…", destructive = true, enabled = !choice.isEmpty, busy = clearing) { confirming = true } }
    }
    if (confirming) {
        AlertDialog(
            onDismissRequest = { confirming = false },
            title = { Text(clearTitle(choice, range)) },
            text = { Text(clearMessage(choice)) },
            confirmButton = {
                TextButton(onClick = {
                    confirming = false
                    clearing = true
                    val from = range.since(System.currentTimeMillis())
                    scope.launch {
                        val cleared = browser.clearBrowsingData(from, choice.history, choice.cookies, choice.cache)
                        if (choice.archive) browser.clearArchive()
                        clearing = false
                        browser.notice(if (cleared) "Cleared Browsing Data" else "Some browsing data couldn’t be cleared")
                        done()
                    }
                }) { Text("Clear Data", color = scheme.error) }
            },
            dismissButton = { TextButton(onClick = { confirming = false }) { Text("Cancel") } },
        )
    }
}

private val aboutLinks = listOf(
    Triple("ardia.dev", "https://ardia.dev", ArdiaSymbols.globe to SettingsBadgeTints.teal),
    Triple("Release Notes", "https://ardia.dev/release-notes", ArdiaSymbols.sparkles to SettingsBadgeTints.purple),
    Triple("Source Code", "https://github.com/ardia-browser/ardia", ArdiaSymbols.chevronLeftForwardslashChevronRight to SettingsBadgeTints.blue),
)

@Composable
internal fun AboutPane(browser: Browser, syncOffered: Boolean, open: (SettingsPane) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(top = 12.dp, bottom = 8.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        ArdiaLogoMark(Modifier.size(88.dp))
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text("Ardia", modifier = Modifier.semantics { heading() }, style = MaterialType.headlineMedium, color = scheme.onSurface)
            Text("Version ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})", style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant)
        }
    }
    if (AppUpdates.offered) AppUpdateGroup()
    SettingsGroup(footer = if (syncOffered) "No accounts. Your data stays on your devices and in the sync folder you choose." else "No accounts. Your data stays on this phone.") {
        aboutLinks.forEach { (title, url, badge) ->
            val (vector, tint) = badge
            item {
                SettingsNavRow(
                    title,
                    leading = { SettingsIconBadge(vector, tint) },
                    opensOutside = true,
                ) {
                    browser.closeSettings()
                    browser.openTab(url, TabOrigin.LINK, isPrivate = false)
                }
            }
        }
        item {
            SettingsNavRow(
                SettingsPane.Licenses.title,
                leading = { SettingsIconBadge(ArdiaSymbols.docText, SettingsBadgeTints.amber) },
            ) { open(SettingsPane.Licenses) }
        }
    }
}

private val openSourceLibraries = listOf(
    Triple("AndroidX & Jetpack Compose", "Apache-2.0", "https://developer.android.com/jetpack"),
    Triple("Kotlin & Coroutines", "Apache-2.0", "https://kotlinlang.org"),
    Triple("Rust Standard Library", "MIT / Apache-2.0", "https://www.rust-lang.org"),
    Triple("UniFFI", "MPL-2.0", "https://mozilla.github.io/uniffi-rs"),
    Triple("SQLite", "Public Domain", "https://www.sqlite.org"),
    Triple("OkHttp", "Apache-2.0", "https://square.github.io/okhttp"),
    Triple("RE2J", "BSD-3-Clause", "https://github.com/google/re2j"),
    Triple("Chromium / Android WebView", "BSD-3-Clause", "https://www.chromium.org"),
)

@Composable
internal fun LicensesPane(browser: Browser) {
    SettingsGroup(footer = "Ardia is built with these open source projects. Tap any entry to view its project page.") {
        openSourceLibraries.forEach { (name, license, url) ->
            item {
                SettingsNavRow(name, value = license, opensOutside = true) {
                    browser.closeSettings()
                    browser.openTab(url, TabOrigin.LINK, isPrivate = false)
                }
            }
        }
    }
}
