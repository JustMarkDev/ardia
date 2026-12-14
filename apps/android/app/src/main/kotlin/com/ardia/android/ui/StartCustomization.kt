package com.ardia.android.ui

import android.content.Context
import android.content.SharedPreferences
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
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
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.LibrarySection
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.design.ColorSwatch
import com.ardia.design.Corners
import com.ardia.design.ProfileLook
import com.ardia.design.Radius
import com.ardia.design.Spacing
import com.ardia.mobile.BookmarkKind
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.ViewBookmark
import com.ardia.mobile.ViewProfile
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch

enum class HomeBehavior(val wire: String, val label: String) {
    StartPage("start", "Start Page"),
    NewTab("newTab", "New Tab"),
    ;

    companion object {
        fun of(wire: String?): HomeBehavior = entries.firstOrNull { it.wire == wire } ?: StartPage
    }
}

data class StartPreferences(
    val readingList: Boolean = true,
    val bookmarks: Boolean = true,
    val history: Boolean = true,
    val home: HomeBehavior = HomeBehavior.StartPage,
    val backdrop: String? = null,
) {
    val showsAnySection: Boolean get() = readingList || bookmarks || history

    val backdropPreset: ProfileLook.Preset? get() = backdrop?.let { key -> ProfileLook.Preset.entries.firstOrNull { it.key == key } }

    companion object {
        const val READING_LIST = "readingList"
        const val BOOKMARKS = "bookmarks"
        const val HISTORY = "history"
        const val HOME = "home"
        const val BACKDROP = "backdrop"

        fun read(preferences: SharedPreferences): StartPreferences = StartPreferences(
            readingList = preferences.getBoolean(READING_LIST, true),
            bookmarks = preferences.getBoolean(BOOKMARKS, true),
            history = preferences.getBoolean(HISTORY, true),
            home = HomeBehavior.of(preferences.getString(HOME, null)),
            backdrop = preferences.getString(BACKDROP, null)?.takeIf { key -> ProfileLook.Preset.entries.any { it.key == key } },
        )
    }
}

class StartPreferencesStore(private val preferences: SharedPreferences) {
    private val state = MutableStateFlow(StartPreferences.read(preferences))
    val current: StateFlow<StartPreferences> = state.asStateFlow()

    fun update(change: (StartPreferences) -> StartPreferences) {
        val next = change(state.value)
        if (next == state.value) return
        state.value = next
        preferences.edit()
            .putBoolean(StartPreferences.READING_LIST, next.readingList)
            .putBoolean(StartPreferences.BOOKMARKS, next.bookmarks)
            .putBoolean(StartPreferences.HISTORY, next.history)
            .putString(StartPreferences.HOME, next.home.wire)
            .putString(StartPreferences.BACKDROP, next.backdrop)
            .apply()
    }

    companion object {
        const val PREFERENCES = "ardia-start-preferences"

        @Volatile
        private var shared: StartPreferencesStore? = null

        fun of(context: Context): StartPreferencesStore = shared ?: synchronized(this) {
            shared ?: StartPreferencesStore((context.applicationContext ?: context).getSharedPreferences(PREFERENCES, Context.MODE_PRIVATE)).also { shared = it }
        }
    }
}

data class StartLink(val url: String, val title: String, val synced: Boolean = false)

object StartShelfItems {
    const val MOST_SHOWN = 8
    const val READING_LOADED = 8u
    const val HISTORY_LOADED = 32u

    fun links(candidates: List<StartLink>, most: Int = MOST_SHOWN): List<StartLink> =
        candidates.filter { it.url.isNotBlank() }.distinctBy { it.url }.take(most)

    fun syncedBookmarks(roots: List<ViewBookmark>): List<StartLink> =
        syncedBookmarkGroups(roots).flatMap { it.items }.mapNotNull { item ->
            item.url?.takeIf { isWebUrl(it) }?.let { StartLink(it, item.title, synced = true) }
        }
}

private object StartShelfLayout {
    val tileWidth = 148.dp
    val favicon = 20.dp
}

@Composable
fun rememberStartPreferences(): StartPreferencesStore {
    val context = LocalContext.current
    return remember(context) { StartPreferencesStore.of(context) }
}

@Composable
fun StartHomeEffect(browser: Browser, preferences: StartPreferences, active: Boolean) {
    LaunchedEffect(Unit) {
        if (active && preferences.home == HomeBehavior.NewTab) browser.newTab()
    }
}

@Composable
fun StartShelf(browser: Browser, preferences: StartPreferences, profile: ViewProfile?, plate: Color, ink: Color, modifier: Modifier = Modifier) {
    val syncedRoots = profile?.bookmarks.orEmpty()
    val syncedBookmarks = remember(profile?.syncId, syncedRoots) { StartShelfItems.syncedBookmarks(syncedRoots) }
    val reading = rememberShelfLinks(browser, preferences.readingList, LibrarySection.ReadingList)
    val bookmarks = rememberShelfLinks(browser, preferences.bookmarks, LibrarySection.Bookmarks, syncedBookmarks)
    val history = rememberShelfLinks(browser, preferences.history, LibrarySection.History)
    val sections = listOf(
        Triple("Reading List", LibrarySection.ReadingList, reading),
        Triple("Bookmarks", LibrarySection.Bookmarks, bookmarks),
        Triple("Recent History", LibrarySection.History, history),
    ).filter { it.third.isNotEmpty() }
    val scope = rememberCoroutineScope()
    if (sections.isEmpty()) return
    Column(modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(Spacing.page)) {
        sections.forEach { (title, section, links) ->
            ShelfSection(title, links, plate, ink, onSeeAll = { browser.openLibrary(section) }) { link ->
                if (!link.synced) {
                    browser.openTab(link.url, TabOrigin.LINK, isPrivate = false)
                } else if (!openSynced(browser, link.url, link.title, profile?.syncId)) {
                    browser.notice("This link can’t open here")
                }
                if (section == LibrarySection.ReadingList) scope.launch { ReadingListActions.setRead(browser.store, link.url, true) }
            }
        }
    }
}

@Composable
private fun rememberShelfLinks(browser: Browser, enabled: Boolean, section: LibrarySection, synced: List<StartLink> = emptyList()): List<StartLink> {
    val revision by when (section) {
        LibrarySection.ReadingList -> browser.store.readingRevision
        LibrarySection.Bookmarks -> browser.store.bookmarkRevision
        else -> browser.store.historyRevision
    }.collectAsState()
    var links by remember(section) { mutableStateOf(emptyList<StartLink>()) }
    LaunchedEffect(enabled, revision, synced) {
        if (!enabled) {
            links = emptyList()
            return@LaunchedEffect
        }
        val loaded = runCatching {
            when (section) {
                LibrarySection.ReadingList -> ReadingListActions.load(browser.store, unreadOnly = true, limit = StartShelfItems.READING_LOADED)
                    .orEmpty().map { StartLink(it.url, it.title) }
                LibrarySection.Bookmarks -> browser.store.bookmarks.children(null, null)
                    .filter { it.kind == BookmarkKind.BOOKMARK }.mapNotNull { item -> item.url?.let { StartLink(it, item.title) } }
                else -> browser.store.history.page(null, "", StartShelfItems.HISTORY_LOADED, null).map { StartLink(it.url, it.title) }
            }
        }.getOrDefault(emptyList())
        links = StartShelfItems.links(synced + loaded)
    }
    return if (enabled) links else emptyList()
}

@Composable
private fun ShelfSection(title: String, links: List<StartLink>, plate: Color, ink: Color, onSeeAll: () -> Unit, onOpen: (StartLink) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(Spacing.tight)) {
        Row(Modifier.fillMaxWidth().padding(horizontal = Spacing.large), verticalAlignment = Alignment.CenterVertically) {
            Text(title, modifier = Modifier.weight(1f), style = MaterialType.titleSmall, color = ink)
            Text(
                "See All",
                modifier = Modifier.clip(Corners.pill).clickable(role = Role.Button, onClick = onSeeAll).padding(horizontal = Spacing.tight, vertical = Spacing.hairline),
                style = MaterialType.labelLarge,
                color = ink.copy(alpha = SECONDARY_INK),
            )
        }
        Row(
            Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = Spacing.large),
            horizontalArrangement = Arrangement.spacedBy(Spacing.tight),
        ) {
            links.forEach { link -> ShelfTile(link, plate, ink) { onOpen(link) } }
        }
    }
}

@Composable
private fun ShelfTile(link: StartLink, plate: Color, ink: Color, onOpen: () -> Unit) {
    Column(
        Modifier
            .width(StartShelfLayout.tileWidth)
            .clip(Corners.tile)
            .background(plate)
            .clickable(role = Role.Button, onClick = onOpen)
            .padding(Spacing.small),
        verticalArrangement = Arrangement.spacedBy(Spacing.tight),
    ) {
        Favicon(null, link.url, StartShelfLayout.favicon)
        Text(link.title.ifBlank { shownHost(link.url) }, style = MaterialType.bodyMedium, color = ink, maxLines = 2, minLines = 2, overflow = TextOverflow.Ellipsis)
        Text(shownHost(link.url), style = MaterialType.labelSmall, color = ink.copy(alpha = SECONDARY_INK), maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@Composable
fun StartCustomizeButton(plate: Color, ink: Color, modifier: Modifier = Modifier, onClick: () -> Unit) {
    Row(
        modifier
            .clip(Corners.pill)
            .background(plate)
            .clickable(role = Role.Button, onClick = onClick)
            .semantics { contentDescription = "Customize Start Page" }
            .padding(horizontal = Spacing.small, vertical = Spacing.tight),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.hairline),
    ) {
        Symbol(ArdiaSymbols.paintpaletteFill, size = Bar.pillIcon, tint = ink)
        Text("Customize", style = MaterialType.labelLarge, color = ink)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun StartCustomizeSheet(store: StartPreferencesStore, onAirTraffic: () -> Unit, onDismiss: () -> Unit) {
    val preferences by store.current.collectAsState()
    val scheme = MaterialTheme.colorScheme
    ModalBottomSheet(onDismissRequest = onDismiss, shape = Corners.top(Radius.sheet)) {
        Column(
            Modifier.fillMaxWidth().verticalScroll(rememberScrollState()).windowInsetsPadding(WindowInsets.navigationBars).padding(bottom = Spacing.large),
        ) {
            Text("Customize Start Page", modifier = Modifier.padding(horizontal = Spacing.large, vertical = Spacing.tight), style = MaterialType.titleLarge, color = scheme.onSurface)
            SheetHeading("Sections")
            ToggleRow("Reading List", preferences.readingList) { on -> store.update { it.copy(readingList = on) } }
            ToggleRow("Bookmarks", preferences.bookmarks) { on -> store.update { it.copy(bookmarks = on) } }
            ToggleRow("Recent History", preferences.history) { on -> store.update { it.copy(history = on) } }
            SheetHeading("Home Opens")
            ChipRow(HomeBehavior.entries.map { it.label to (preferences.home == it) }) { index -> store.update { it.copy(home = HomeBehavior.entries[index]) } }
            SheetHeading("Backdrop")
            BackdropRow(preferences.backdropPreset) { preset -> store.update { it.copy(backdrop = preset?.key) } }
            SheetHeading("Links From Other Apps")
            Row(
                Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onAirTraffic).padding(horizontal = Spacing.large, vertical = Spacing.small),
                verticalAlignment = Alignment.CenterVertically,
            ) {
                Column(Modifier.weight(1f)) {
                    Text("Air Traffic Control", style = MaterialType.bodyLarge, color = scheme.onSurface)
                    Text("Route links to a Space or Incognito", style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant)
                }
                Symbol(ArdiaSymbols.chevronRight, tint = scheme.onSurfaceVariant)
            }
        }
    }
}

@Composable
private fun SheetHeading(title: String) {
    Text(
        title,
        modifier = Modifier.padding(start = Spacing.large, end = Spacing.large, top = Spacing.medium, bottom = Spacing.hairline),
        style = MaterialType.titleSmall,
        color = MaterialTheme.colorScheme.primary,
    )
}

@Composable
private fun ToggleRow(title: String, on: Boolean, onChange: (Boolean) -> Unit) {
    Row(
        Modifier.fillMaxWidth().clickable(role = Role.Switch) { onChange(!on) }.padding(horizontal = Spacing.large, vertical = Spacing.tight),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(title, modifier = Modifier.weight(1f), style = MaterialType.bodyLarge, color = MaterialTheme.colorScheme.onSurface)
        Switch(checked = on, onCheckedChange = onChange)
    }
}

@Composable
private fun ChipRow(options: List<Pair<String, Boolean>>, onPick: (Int) -> Unit) {
    Row(Modifier.fillMaxWidth().padding(horizontal = Spacing.large), horizontalArrangement = Arrangement.spacedBy(Spacing.tight)) {
        options.forEachIndexed { index, (label, selected) ->
            FilterChip(selected = selected, onClick = { onPick(index) }, label = { Text(label) }, shape = Corners.pill)
        }
    }
}

@Composable
private fun BackdropRow(selected: ProfileLook.Preset?, onPick: (ProfileLook.Preset?) -> Unit) {
    Column(verticalArrangement = Arrangement.spacedBy(Spacing.tight)) {
        ChipRow(listOf("Space Theme" to (selected == null), "Palette" to (selected != null))) { index ->
            onPick(if (index == 0) null else selected ?: ProfileLook.Preset.entries.first())
        }
        if (selected != null) {
            Row(
                Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()).padding(horizontal = Spacing.large, vertical = Spacing.hairline),
                horizontalArrangement = Arrangement.spacedBy(Spacing.small),
            ) {
                ProfileLook.Preset.entries.forEach { preset ->
                    val name = stringResource(preset.title)
                    ColorSwatch(
                        ProfileLook.of(preset).swatchColor,
                        isSelected = preset == selected,
                        modifier = Modifier.clip(Corners.pill).clickable(role = Role.RadioButton) { onPick(preset) }.semantics { contentDescription = name },
                    )
                }
            }
        }
    }
}

private const val SECONDARY_INK = 0.66f
