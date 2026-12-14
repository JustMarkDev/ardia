package com.ardia.android.ui

import android.app.role.RoleManager
import android.content.Context
import android.content.Intent
import android.os.Build
import android.text.format.DateUtils
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.material3.AlertDialog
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import com.ardia.android.BuildConfig
import com.ardia.android.browse.Browser
import com.ardia.android.filtering.AndroidBlocking
import com.ardia.android.filtering.BlockingOverview
import com.ardia.blocking.BlockingCategory
import com.ardia.android.reading.ModelReadiness
import com.ardia.android.reading.SummaryWriterChoice
import com.ardia.android.system.AppLinks
import com.ardia.android.theme.SeededSchemes
import com.ardia.android.theme.ThemeChoice
import com.ardia.android.theme.materialYouOn
import com.ardia.android.theme.usesWallpaper
import com.ardia.android.telemetry.Counted
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.android.telemetry.UsageSharingRows
import com.ardia.android.media.isSplit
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

private val colorNames = listOf("plum", "blue", "purple", "pink", "red", "orange", "yellow", "green", "neutral")

private val schemeChoices = listOf("system" to "System", "light" to "Light", "dark" to "Dark")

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

private fun browserRoles(context: Context): RoleManager? = context.getSystemService(RoleManager::class.java)?.takeIf { it.isRoleAvailable(RoleManager.ROLE_BROWSER) }

@Composable
internal fun GeneralPane(browser: Browser, open: (SettingsPane) -> Unit) {
    val context = LocalContext.current
    val roles = remember { browserRoles(context) }
    var isDefault by remember { mutableStateOf(roles?.isRoleHeld(RoleManager.ROLE_BROWSER) == true) }
    val askDefault = rememberLauncherForActivityResult(ActivityResultContracts.StartActivityForResult()) {
        isDefault = roles?.isRoleHeld(RoleManager.ROLE_BROWSER) == true
    }
    val clearsOnExit = settingFlag(browser, SettingKey.CLEAR_DATA_ON_EXIT, false)
    val settings by browser.store.settingValues.collectAsState()
    val explicitSettings by browser.store.explicitSettings.collectAsState()
    val appLinks = AppLinks.choice(settings, explicitSettings)
    if (roles != null && !isDefault) {
        SettingsGroup(header = "Default browser") {
            SettingsNavRow("Default browser", detail = "Make Ardia your default browser.") {
                askDefault.launch(roles.createRequestRoleIntent(RoleManager.ROLE_BROWSER))
            }
        }
    }
    SettingsGroup(header = "Links", footer = "Links to apps you have, like YouTube or Maps.") {
        SettingsPickerRow("Open app links in", appLinkChoices, appLinks) { browser.store.setText(SettingKey.APP_LINKS, it) }
    }
    SettingsGroup(header = "Privacy") {
        SettingsNavRow("Clear browsing data", detail = "History, cookies and cached files.", divider = true) { open(SettingsPane.ClearData) }
        SettingsToggleRow(
            "Clear data on exit",
            clearsOnExit,
            detail = "Closes all tabs and clears history, archived tabs, cookies and cached files when you leave Ardia.",
            divider = true,
        ) { browser.store.setFlag(SettingKey.CLEAR_DATA_ON_EXIT, it) }
        UsageSharingRows(browser) { open(SettingsPane.WhatsSent) }
    }
    SettingsGroup(header = "About") {
        SettingsNavRow("Set up Ardia again", detail = "Shows the welcome screens again.", chevron = false, divider = true) {
            browser.store.set(SettingKey.ONBOARDING_STEP, SettingValue.Unset)
            browser.store.setFlag(SettingKey.FINISHED_ONBOARDING, false)
            browser.closeSettings()
        }
        SettingsNavRow("About Ardia") { open(SettingsPane.About) }
    }
}

@Composable
internal fun TabsPane(browser: Browser) {
    val context = LocalContext.current
    val interval = settingText(browser, SettingKey.AUTO_ARCHIVE_INTERVAL, "day")
    val values by browser.store.settingValues.collectAsState()
    val material = materialYouOn(values)
    val chosen = (values[SettingKey.DECK_GRID] as? SettingValue.Bool)?.v1 == true
    val grid = chosen && !material
    val showGrid: (Boolean) -> Unit = { next ->
        if (next != chosen) {
            browser.store.setFlag(SettingKey.DECK_GRID, next)
            if (next) NativeTelemetry.countPublic(Counted.DeckGridShown, browser.incognito.value)
        }
    }
    SettingsGroup(header = "Tab view", footer = if (material) "Grid is available with Material You off." else "How your open tabs are laid out. Swipe up on the bottom bar to see them.") {
        SettingsCheckRow("Stack", !grid, enabled = !material, divider = true) { showGrid(false) }
        SettingsCheckRow("Grid", grid, enabled = !material) { showGrid(true) }
    }
    SettingsGroup(header = "Clean up", footer = "Moves tabs you haven't used in this long to the Archive.") {
        SettingsPickerRow("Archive inactive tabs", archiveChoices, interval) {
            browser.store.setText(SettingKey.AUTO_ARCHIVE_INTERVAL, it)
            browser.runAutoArchive()
        }
    }
    SettingsGroup(header = "Export") {
        SettingsNavRow("Export open tabs", detail = "Share a list of every open tab.", chevron = false) { exportOpenTabs(context, browser) }
    }
}

private fun exportOpenTabs(context: Context, browser: Browser) {
    val urls = browser.visibleTabs(privately = false).map { it.url }.filter { it.startsWith("https://") || it.startsWith("http://") }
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
        SettingsToggleRow(PictureInPictureWords.keepsPlaying, keepsPlaying) { browser.store.setFlag(SettingKey.KEEPS_PLAYING, it) }
    }
    SettingsGroup(footer = PictureInPictureWords.miniPlayerFooter) {
        SettingsToggleRow(PictureInPictureWords.miniPlayer, miniPlayer) { browser.store.setFlag(SettingKey.MINI_PLAYER, it) }
    }
    if (split && miniPlayer) {
        SettingsGroup(footer = PictureInPictureWords.everySpaceFooter) {
            SettingsToggleRow(PictureInPictureWords.everySpace, everySpace) { browser.store.setFlag(SettingKey.MINI_PLAYER_EVERY_SPACE, it) }
        }
    }
    SettingsGroup(footer = PictureInPictureWords.automaticFooter) {
        SettingsToggleRow(PictureInPictureWords.automatic, automatic) { browser.store.setFlag(SettingKey.AUTO_PICTURE_IN_PICTURE, it) }
    }
    SettingsGroup(footer = PictureInPictureWords.skipLengthFooter) {
        SettingsPickerRow(PictureInPictureWords.skipLength, skipChoices, skip) { browser.store.setText(SettingKey.MEDIA_SKIP_SECONDS, it) }
    }
}

@Composable
internal fun SearchPane(browser: Browser, open: (SettingsPane) -> Unit) {
    val engineId = settingText(browser, SettingKey.SEARCH_ENGINE, "google")
    val suggestions = settingFlag(browser, SettingKey.SEARCH_SUGGESTIONS, true)
    val engineName = remember(engineId) { browser.store.omnibox.currentEngine().name }
    SettingsGroup(header = "Search engine") {
        SettingsNavRow("Search engine", value = engineName, divider = true) { open(SettingsPane.SearchEngine) }
        SettingsToggleRow("Search suggestions", suggestions, detail = "Suggestions from your search engine as you type.") {
            browser.store.setFlag(SettingKey.SEARCH_SUGGESTIONS, it)
        }
    }
}

@Composable
internal fun SearchEnginePane(browser: Browser) {
    val current = settingText(browser, SettingKey.SEARCH_ENGINE, "google")
    val engines = remember { browser.store.omnibox.engines().filter { !it.custom } }
    SettingsGroup {
        engines.forEachIndexed { index, engine ->
            SettingsCheckRow(engine.name, engine.id == current, divider = index < engines.lastIndex) {
                browser.store.setText(SettingKey.SEARCH_ENGINE, engine.id)
                browser.store.configureSearch()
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
            SettingsButtonRow(BlockingWords.turnOn) { blocking.turnOn() }
        } else {
            SettingsToggleRow(BlockingWords.ads, overview.blocksAds, divider = true) { blocking.setCategory(BlockingCategory.ADS, it) }
            SettingsToggleRow(BlockingWords.trackers, overview.blocksTrackers, divider = true) { blocking.setCategory(BlockingCategory.TRACKERS, it) }
            SettingsToggleRow(BlockingWords.cookieBanners, overview.hidesCookieBanners, divider = true) { blocking.setCategory(BlockingCategory.COOKIE_BANNERS, it) }
            FilterListsRow(blocking, divider = true, open = openFilterLists)
            SettingsButtonRow(BlockingWords.update, busy = overview.isUpdating) { scope.launch { blocking.updateNow() } }
        }
    }
    if (overview.isEnabled && overview.trustedSites.isNotEmpty()) {
        SettingsGroup(header = BlockingWords.trustedHeader, footer = BlockingWords.trustedFooter) {
            overview.trustedSites.forEachIndexed { index, host ->
                SettingsNavRow(host, value = BlockingWords.unblock, chevron = false, divider = index < overview.trustedSites.lastIndex) {
                    blocking.blockOnSiteAgain(host)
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
        SettingsPickerRow(
            "Swipe to Navigate",
            swipeChoices,
            swipe,
            leading = { SymbolTile(ArdiaSymbols.handDrawFill, SettingsTint.swipe) },
            divider = true,
        ) { browser.store.setText(SettingKey.SWIPE_NAVIGATION, it) }
        SettingsToggleRow(
            "Collapse Bottom Bar",
            collapses,
            leading = { SymbolTile(ArdiaSymbols.platterFilledBottomAndArrowDownIphone, SettingsTint.bottomBar) },
        ) { browser.store.setFlag(SettingKey.COLLAPSE_BOTTOM_BAR, it) }
    }
    SitePermissionsGroup(browser.sitePermissions)
}

@Composable
internal fun ExperimentalPane(browser: Browser, open: (SettingsPane) -> Unit) {
    SettingsGroup {
        SettingsNavRow("Browse for Me", value = com.ardia.android.reading.browseForMeRowValue(browser.reading), divider = true) { open(SettingsPane.BrowseForMe) }
        SettingsNavRow(PinchWords.title, value = pinchRowValue(browser)) { open(SettingsPane.PinchToSummarize) }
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
    SettingsHero(PinchWords.title, PinchWords.subtitle) { SymbolTile(ArdiaSymbols.sparkles, SettingsTint.nightShade, SettingsLayout.heroTile) }
    SettingsGroup(footer = if (on) null else PinchWords.offFooter) {
        SettingsToggleRow(PinchWords.title, on) { reading.turnSummaries(it) }
    }
    if (on) {
        val footer = when {
            cloud == null -> listOfNotNull(PinchWords.onDeviceFooter, readinessNote(reading.model.name, readiness)).joinToString(" ")
            choosesChatGPT -> PinchWords.chatGPTFooter
            else -> "${PinchWords.onDeviceFooter} ${PinchWords.chatGPTFooter}"
        }
        SettingsGroup(footer = footer) {
            SettingsCheckRow(PinchWords.onDevice, !choosesChatGPT, detail = PinchWords.onDeviceDetail, divider = cloud != null) {
                reading.chooseWriter(SummaryWriterChoice.OnDevice)
            }
            if (cloud != null) {
                SettingsCheckRow(PinchWords.chatGPT, choosesChatGPT, detail = PinchWords.chatGPTDetail, enabled = connected) {
                    reading.chooseWriter(SummaryWriterChoice.ChatGPT)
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
internal fun AppearancePane(browser: Browser) {
    val values by browser.store.settingValues.collectAsState()
    val choice = ThemeChoice(
        color = (values[SettingKey.COLOR] as? SettingValue.Text)?.v1,
        wallpaperColors = (values[SettingKey.DYNAMIC_COLORS] as? SettingValue.Bool)?.v1,
        scheme = (values[SettingKey.SCHEME_CHOICE] as? SettingValue.Text)?.v1 ?: "matchMac",
    )
    val wallpaper = choice.usesWallpaper()
    val offersWallpaper = Build.VERSION.SDK_INT >= Build.VERSION_CODES.S
    SettingsGroup(header = "Color", footer = if (wallpaper) "Uses your device wallpaper colors." else null) {
        if (offersWallpaper) {
            SettingsToggleRow("Dynamic Colors", wallpaper, divider = !wallpaper) { on ->
                browser.store.setFlag(SettingKey.DYNAMIC_COLORS, on)
                if (!on && choice.color !in colorNames) browser.store.setText(SettingKey.COLOR, "plum")
            }
        }
        if (!wallpaper) {
            Row(Modifier.fillMaxWidth().padding(horizontal = 11.dp, vertical = 10.dp), verticalAlignment = Alignment.CenterVertically) {
                colorNames.forEach { name ->
                    Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                        ColorSwatch(Color(SeededSchemes.all[name]?.seed ?: 0xFF888888), name.replaceFirstChar { it.uppercase() }, choice.color == name) {
                            browser.store.setText(SettingKey.COLOR, name)
                            browser.store.setFlag(SettingKey.DYNAMIC_COLORS, false)
                        }
                    }
                }
            }
        }
    }
    val scheme = if (choice.scheme == "matchMac") "system" else choice.scheme
    SettingsGroup(header = "Light or dark", footer = "System follows this device.") {
        schemeChoices.forEachIndexed { index, (id, title) ->
            SettingsCheckRow(title, scheme == id, divider = index < schemeChoices.lastIndex) { browser.store.setText(SettingKey.SCHEME_CHOICE, id) }
        }
    }
    AppIconGroup()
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
    val ink = LocalSettingsInk.current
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
        SettingsPickerRow("Time Range", ClearRange.entries.map { it to it.title }, range) { range = it }
    }
    SettingsGroup(header = "Clear", footer = clearFooter(choice, range, syncOffered)) {
        SettingsToggleRow("History", history, divider = true) { history = it }
        SettingsToggleRow("Cache", cache, divider = true) { cache = it }
        SettingsToggleRow("Cookies and Site Data", cookies, divider = range == ClearRange.AllTime) { cookies = it }
        if (range == ClearRange.AllTime) SettingsToggleRow("Archived Tabs", archive) { archive = it }
    }
    SettingsGroup {
        SettingsButtonRow("Clear Data…", destructive = true, enabled = !choice.isEmpty, busy = clearing) { confirming = true }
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
                        browser.clearBrowsingData(from, choice.history, choice.cookies, choice.cache)
                        if (choice.archive) browser.clearArchive()
                        clearing = false
                        browser.notice("Cleared Browsing Data")
                        done()
                    }
                }) { Text("Clear Data", color = ink.destructive) }
            },
            dismissButton = { TextButton(onClick = { confirming = false }) { Text("Cancel") } },
        )
    }
}

private val aboutLinks = listOf(
    Triple("ardia.dev", "https://ardia.dev", ArdiaSymbols.globe),
    Triple("Release Notes", "https://ardia.dev/release-notes", ArdiaSymbols.sparkles),
    Triple("Source Code", "https://github.com/ardia-browser/ardia", ArdiaSymbols.chevronLeftForwardslashChevronRight),
)

@Composable
internal fun AboutPane(browser: Browser, syncOffered: Boolean) {
    val ink = LocalSettingsInk.current
    Column(Modifier.fillMaxWidth().padding(top = 8.dp), horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(12.dp)) {
        ArdiaLogoMark(Modifier.size(88.dp))
        Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text("Ardia", modifier = Modifier.semantics { heading() }, style = SettingsType.title, color = ink.label)
            Text("Version ${BuildConfig.VERSION_NAME} (${BuildConfig.VERSION_CODE})", style = SettingsType.subheadline, color = ink.secondary)
        }
    }
    SettingsGroup(footer = if (syncOffered) "No accounts. Your data stays on your devices and in the sync folder you choose." else "No accounts. Your data stays on this phone.") {
        aboutLinks.forEachIndexed { index, (title, url, vector) ->
            SettingsNavRow(
                title,
                leading = { Symbol(vector, size = 22.dp, tint = ink.accent) },
                opensOutside = true,
                divider = index < aboutLinks.lastIndex,
            ) {
                browser.closeSettings()
                browser.openTab(url, TabOrigin.LINK, isPrivate = false)
            }
        }
    }
}
