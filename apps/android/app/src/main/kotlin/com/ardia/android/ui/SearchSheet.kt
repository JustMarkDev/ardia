package com.ardia.android.ui

import android.content.ClipboardManager
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.union
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.LazyRow
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.IconButton
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawWithContent
import androidx.compose.ui.draw.scale
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.graphicsLayer
import androidx.compose.ui.input.key.Key
import androidx.compose.ui.input.key.KeyEventType
import androidx.compose.ui.input.key.key
import androidx.compose.ui.input.key.onPreviewKeyEvent
import androidx.compose.ui.input.key.type
import androidx.compose.ui.layout.onGloballyPositioned
import androidx.compose.ui.layout.positionInRoot
import androidx.compose.ui.focus.FocusRequester
import androidx.compose.ui.focus.focusRequester
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.hapticfeedback.HapticFeedbackType
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalHapticFeedback
import androidx.compose.ui.platform.LocalSoftwareKeyboardController
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextRange
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.TextFieldValue
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.SearchSession
import com.ardia.android.reading.BrowseForMeRow
import com.ardia.android.theme.MaterialType
import com.ardia.browser.SystemTrust
import com.ardia.design.ArdiaIconButton
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.design.LocalReduceMotion
import com.ardia.design.Radius
import com.ardia.design.SemanticColors
import com.ardia.design.Spacing
import com.ardia.design.TextRole
import com.ardia.mobile.CancelToken
import com.ardia.mobile.RemoteSuggestions
import com.ardia.mobile.SearchScopeInfo
import com.ardia.mobile.InputKind
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SuggestOptions
import com.ardia.mobile.Suggestion
import com.ardia.mobile.ViewPinnedTile
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import okhttp3.Request
import java.util.concurrent.TimeUnit

internal data class SearchRows<T>(val query: String, val local: List<T>, val merged: List<T>? = null) {
    fun shown(text: String, incognito: Boolean): List<T> = when {
        query != text -> emptyList()
        incognito -> local
        else -> merged ?: local
    }
}

private val suggestClient by lazy { SystemTrust.client().callTimeout(3, TimeUnit.SECONDS).build() }

private suspend fun remoteSuggestions(browser: Browser, query: String): RemoteSuggestions {
    val empty = RemoteSuggestions(queries = emptyList(), sites = emptyList())
    if (query.isBlank() || !browser.store.flag(SettingKey.SEARCH_SUGGESTIONS)) return empty
    return withContext(Dispatchers.IO) {
        val url = browser.store.omnibox.remoteRequest(query) ?: return@withContext empty
        runCatching {
            suggestClient.newCall(Request.Builder().url(url).build()).execute().use { response ->
                browser.store.omnibox.remoteAnswered(url, response.code.toUShort())
                if (!response.isSuccessful) return@use empty
                browser.store.omnibox.parseRemote(response.body?.bytes() ?: ByteArray(0))
            }
        }.getOrDefault(empty)
    }
}

private const val REMOTE_SUGGESTION_PAUSE_MS = 160L

@Composable
fun SearchSheet(browser: Browser, session: SearchSession, progress: Animatable<Float, *>, onVoiceSearch: () -> Unit = {}) {
    val scheme = MaterialTheme.colorScheme
    val context = LocalContext.current
    val haptic = LocalHapticFeedback.current
    val incognito by browser.incognito.collectAsState()
    val snapshot by browser.snapshot.collectAsState()
    val selected by browser.selectedTab.collectAsState()
    val syncState = syncStateOf(rememberAndroidSync())
    val pinnedProfile = remember(syncState, snapshot.spaces) { shownProfile(syncedView(syncState), snapshot.spaces) }
    val pinnedTiles = remember(pinnedProfile) { pinnedProfile?.pinned?.tiles.orEmpty() }
    var clipboardText by remember(session.serial) { mutableStateOf<String?>(null) }
    var clipboardIsUrl by remember(session.serial) { mutableStateOf(false) }
    LaunchedEffect(session.serial) {
        val text = withContext(Dispatchers.IO) { readClipboardQuery(context) }
        val isUrl = if (text != null) {
            withContext(Dispatchers.Default) {
                runCatching { browser.store.omnibox.classify(text) is InputKind.Url }.getOrDefault(false)
            }
        } else false
        clipboardText = text
        clipboardIsUrl = isUrl
    }
    val keyboard = LocalSoftwareKeyboardController.current
    val reduceMotion = LocalReduceMotion.current
    val anchors = LocalSearchAnchors.current
    var typed by remember(session.serial) { mutableStateOf(session.text) }
    var completion by remember(session.serial) { mutableStateOf("") }
    var preventInline by remember(session.serial) { mutableStateOf(false) }
    var field by remember(session.serial) { mutableStateOf(TextFieldValue(session.text, TextRange(0, session.text.length))) }
    var results by remember(session.serial) { mutableStateOf<SearchRows<Suggestion>?>(null) }
    val rows = results?.shown(typed, incognito).orEmpty()
    var searchScope by remember(session.serial) { mutableStateOf<SearchScopeInfo?>(null) }
    var offered by remember(session.serial) { mutableStateOf<SearchScopeInfo?>(null) }
    var closing by remember(session.serial) { mutableStateOf(false) }
    val anchor = remember(session.serial) { anchors.rect(session.origin) }
    val anchored = anchor != null && !reduceMotion
    val fieldBounds = remember(session.serial) { mutableStateOf<Rect?>(null) }
    val stageOrigin = remember { mutableStateOf(Offset.Zero) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(session.serial, closing) {
        if (closing) {
            keyboard?.hide()
            progress.animateTo(0f, BrowserMotion.fade.spec())
            if (browser.search.value?.serial == session.serial) browser.cancelSearch()
        } else {
            focus.requestFocus()
            keyboard?.show()
            progress.animateTo(1f, SearchMorph.openSpec(reduceMotion))
        }
    }
    val dismiss: () -> Unit = { closing = true }
    BackHandler(onBack = dismiss)
    fun showCompletion(query: String, found: String) {
        applyCompletion(query, found, preventInline) { c ->
            completion = c
            field = TextFieldValue(query + c, TextRange(query.length, query.length + c.length))
        }
        offered = runCatching { browser.store.omnibox.offeredSearchScope(query, completion) }.getOrNull()
    }
    fun warm(query: String) {
        if (query.isBlank()) {
            results = null
            offered = null
            return
        }
        val local = runCatching { browser.store.omnibox.suggestWarm(query, options(browser, selected?.id, selected?.url, preventInline, noRemote)) }.getOrNull() ?: return
        results = SearchRows(query, local.items)
        showCompletion(query, local.completion)
    }
    fun enterScope(next: SearchScopeInfo) {
        searchScope = next
        offered = null
        typed = ""
        completion = ""
        results = null
        field = TextFieldValue("")
    }
    fun leaveScope() {
        searchScope = null
        warm(typed)
    }
    LaunchedEffect(session.serial, typed, incognito, preventInline, searchScope) {
        val query = typed
        if (searchScope != null) return@LaunchedEffect
        if (query.isBlank()) {
            results = null
            completion = ""
            offered = null
            return@LaunchedEffect
        }
        val token = CancelToken()
        try {
            if (results?.query != query) {
                val local = withContext(Dispatchers.Default) {
                    runCatching {
                        browser.store.omnibox.suggestWarm(query, options(browser, selected?.id, selected?.url, preventInline, noRemote))
                    }.getOrNull()
                } ?: browser.store.suggest(query, options(browser, selected?.id, selected?.url, preventInline, noRemote), token)
                results = SearchRows(query, local.items)
                showCompletion(query, local.completion)
            }
            if (!incognito) {
                delay(REMOTE_SUGGESTION_PAUSE_MS)
                val remote = remoteSuggestions(browser, query)
                if (remote.queries.isNotEmpty() || remote.sites.isNotEmpty()) {
                    val merged = browser.store.suggest(query, options(browser, selected?.id, selected?.url, preventInline, remote), token)
                    results?.takeIf { it.query == query }?.let { results = it.copy(merged = merged.items) }
                }
            }
        } catch (cancelled: CancellationException) {
            token.cancel()
            throw cancelled
        } catch (error: Exception) {
            token.cancel()
        }
    }
    val submit = { text: String ->
        val active = searchScope
        val url = if (active != null && text.isNotBlank()) browser.store.omnibox.scopedSearchUrl(active, text.trim()) else null
        if (url != null) browser.go(url, TabOrigin.SEARCH) else browser.submit(text)
    }
    Box(
        Modifier
            .fillMaxSize()
            .onGloballyPositioned { stageOrigin.value = it.positionInRoot() }
            .drawWithContent {
                val t = progress.value
                drawRect(scheme.scrim, alpha = SearchMorph.scrimAlpha(t))
                drawContent()
                if (anchored && t < 1f) {
                    val frame = SearchMorph.morphFrame(anchor, fieldBounds.value ?: anchor, t)
                    drawRoundRect(
                        color = scheme.surfaceContainerHigh,
                        topLeft = frame.topLeft - stageOrigin.value,
                        size = frame.size,
                        cornerRadius = CornerRadius(frame.height / 2f),
                        alpha = SearchMorph.capsuleAlpha(t),
                    )
                }
            }
            .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClick = dismiss),
    ) {
        Surface(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .graphicsLayer {
                    translationY = if (reduceMotion) 0f else SearchMorph.riseOffset(progress.value, size.height)
                    alpha = progress.value.coerceIn(0f, 1f)
                }
                .widthIn(max = 720.dp)
                .fillMaxWidth()
                .windowInsetsPadding(WindowInsets.statusBars)
                .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) { },
            shape = Corners.top(Radius.panel),
            color = scheme.surfaceContainerLow,
        ) {
            Column(Modifier.windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars))) {
                Box(Modifier.align(Alignment.CenterHorizontally).padding(top = 12.dp, bottom = 8.dp).size(32.dp, 4.dp).clip(CircleShape).background(scheme.onSurfaceVariant.copy(alpha = 0.4f)))
                if (incognito && typed.isBlank() && searchScope == null) {
                    Row(Modifier.padding(horizontal = 28.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                        IncognitoMark(48.dp, scheme.onSurfaceVariant, closed = true)
                        Text("You’re browsing Incognito", style = MaterialType.titleMedium, color = scheme.onSurfaceVariant)
                    }
                }
                val clip = clipboardText
                if (typed.isBlank() && searchScope == null && clip != null) {
                    PasteSuggestionRow(
                        text = clip,
                        isUrl = clipboardIsUrl,
                        onActivate = { submit(clip) },
                        modifier = Modifier.padding(start = Spacing.page, end = Spacing.page, bottom = Spacing.tight),
                    )
                }
                if (!incognito && typed.isBlank() && searchScope == null && pinnedProfile != null && pinnedTiles.isNotEmpty()) {
                    SearchPinsRow(
                        tiles = pinnedTiles,
                        onOpen = { tile ->
                            val tab = tile.tab
                            if (!openSynced(browser, tab.url, tab.title, pinnedProfile.syncId, tab.key)) {
                                browser.notice("This link can’t open here")
                            }
                        },
                        modifier = Modifier.padding(bottom = Spacing.tight),
                    )
                }
                if (typed.isNotBlank() && searchScope == null) {
                    BrowseForMeRow(
                        query = typed,
                        isPrivate = incognito,
                        onBrowse = { browser.browseForMe(typed) },
                        modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 6.dp),
                    )
                }
                LazyColumn(
                    modifier = Modifier.fillMaxWidth().weight(1f, fill = false).heightIn(max = 340.dp).padding(horizontal = Spacing.page),
                    verticalArrangement = Arrangement.spacedBy(Spacing.micro),
                ) {
                    itemsIndexed(rows, key = { _, row -> row.rowKey() }) { index, row ->
                        SuggestionRow(
                            row = row,
                            shape = segmentShape(index, rows.size),
                            onActivate = {
                                when (row) {
                                    is Suggestion.Page -> row.tabId?.let(browser::switchToTab) ?: browser.go(row.url, TabOrigin.TYPED)
                                    is Suggestion.Search -> browser.go(row.url, TabOrigin.SEARCH)
                                    is Suggestion.Calc -> browser.go(row.url, TabOrigin.SEARCH)
                                }
                            },
                            onRefine = { text ->
                                typed = text
                                completion = ""
                                field = TextFieldValue(text, TextRange(text.length))
                                warm(text)
                            },
                        )
                    }
                }
                offered?.takeIf { searchScope == null }?.let { offer ->
                    OfferedScopeChip(offer, onEnter = { enterScope(offer) }, modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 8.dp))
                }
                Row(
                    modifier = Modifier
                        .padding(horizontal = 16.dp, vertical = 8.dp)
                        .fillMaxWidth()
                        .height(Bar.field)
                        .onGloballyPositioned { fieldBounds.value = it.rootRect() }
                        .graphicsLayer { alpha = SearchMorph.fieldAlpha(anchored, progress.value) }
                        .clip(CircleShape)
                        .background(scheme.surfaceContainerHigh)
                        .padding(start = 4.dp, end = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(
                        onClick = {
                            if (!incognito) haptic.performHapticFeedback(HapticFeedbackType.TextHandleMove)
                            browser.toggleSearchIncognito()
                        },
                        modifier = Modifier.size(44.dp, Bar.touchTarget).semantics { contentDescription = if (incognito) "Incognito, On" else "Incognito, Off" },
                    ) {
                        IncognitoMark(Bar.icon, if (incognito) scheme.primary else scheme.onSurfaceVariant, closed = incognito)
                    }
                    searchScope?.let { SearchScopePill(it, onExit = ::leaveScope) }
                    Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                        if (field.text.isEmpty()) Text(SearchScopeRules.placeholder(searchScope), style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant, maxLines = 1)
                        BasicTextField(
                            value = field,
                            onValueChange = { next ->
                                if (next.text == field.text) {
                                    if (completion.isNotEmpty() && next.selection != field.selection) {
                                        typed = next.text
                                        completion = ""
                                    }
                                    field = next
                                    return@BasicTextField
                                }
                                if (searchScope == null) {
                                    val keyword = SearchScopeRules.keywordBeforeSpace(typed, next.text)
                                    val keywordScope = keyword?.let { runCatching { browser.store.omnibox.keywordSearchScope(it) }.getOrNull() }
                                    if (keywordScope != null) {
                                        enterScope(keywordScope)
                                        return@BasicTextField
                                    }
                                }
                                preventInline = next.text.length < typed.length + completion.length && next.text.length <= typed.length
                                typed = next.text
                                completion = ""
                                field = next
                            },
                            singleLine = true,
                            textStyle = MaterialType.bodyLarge.copy(color = scheme.onSurface),
                            cursorBrush = SolidColor(scheme.secondary),
                            keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, imeAction = ImeAction.Go, autoCorrectEnabled = false),
                            keyboardActions = KeyboardActions(onGo = { submit(field.text) }),
                            modifier = Modifier
                                .fillMaxWidth()
                                .focusRequester(focus)
                                .onPreviewKeyEvent { event ->
                                    if (event.type != KeyEventType.KeyDown) return@onPreviewKeyEvent false
                                    when {
                                        event.key == Key.Backspace && SearchScopeRules.exitsOnBackspace(field.text, searchScope != null) -> { leaveScope(); true }
                                        event.key == Key.Tab && searchScope == null && offered != null -> { offered?.let(::enterScope); true }
                                        else -> false
                                    }
                                }
                                .semantics { contentDescription = "Address" },
                        )
                    }
                    if (field.text.isNotEmpty() || searchScope != null) {
                        BarIconButton(ArdiaSymbols.xmarkCircleFill, "Clear Text", {
                            searchScope = null
                            offered = null
                            typed = ""
                            completion = ""
                            results = null
                            field = TextFieldValue("")
                        }, width = 44.dp)
                    } else {
                        BarIconButton(ArdiaSymbols.mic, "Voice Search", onVoiceSearch, width = 44.dp)
                    }
                }
            }
        }
    }
}

private val noRemote = RemoteSuggestions(emptyList(), emptyList())

private fun options(browser: Browser, tabId: String?, url: String?, preventInline: Boolean, remote: RemoteSuggestions) = SuggestOptions(
    limit = 8u,
    nowMs = System.currentTimeMillis(),
    currentTabId = tabId,
    currentUrl = url,
    preventInline = preventInline,
    remote = remote,
)

private inline fun applyCompletion(query: String, completion: String, prevented: Boolean, set: (String) -> Unit) {
    if (prevented || completion.isEmpty() || query.endsWith(' ')) set("") else set(completion)
}

fun Suggestion.rowKey(): String = when (this) {
    is Suggestion.Page -> key
    is Suggestion.Search -> key
    is Suggestion.Calc -> key
}

fun segmentShape(index: Int, count: Int): Shape {
    val top = if (index == 0) Radius.card else Radius.control
    val bottom = if (index == count - 1) Radius.card else Radius.control
    return Corners.segment(top, bottom)
}

@Composable
fun SuggestionRow(row: Suggestion, shape: Shape, onActivate: () -> Unit, onRefine: (String) -> Unit) {
    val colors = SemanticColors.current
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(colors.panel)
            .clickable(onClick = onActivate)
            .heightIn(min = Bar.touchTarget + Spacing.tight)
            .padding(start = Spacing.small, end = Spacing.hairline, top = Spacing.hairline, bottom = Spacing.hairline),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.small),
    ) {
        Box(Modifier.size(Spacing.section).clip(Corners.tile).background(colors.rest), contentAlignment = Alignment.Center) {
            when (row) {
                is Suggestion.Page -> Favicon(row.favicon, row.url, Spacing.large)
                is Suggestion.Calc -> Symbol(ArdiaSymbols.equalCircleFill, size = Bar.fieldIcon, tint = colors.accent)
                is Suggestion.Search -> Symbol(ArdiaSymbols.magnifyingglass, size = Bar.fieldIcon, tint = colors.icon)
            }
        }
        when (row) {
            is Suggestion.Page -> {
                val host = shownHost(row.url)
                val title = row.title.ifBlank { host }
                val detail = when {
                    row.tabId != null -> "Switch to Tab · $host"
                    host == title -> null
                    else -> host
                }
                SuggestionText(title, detail, Modifier.weight(1f))
                if (row.tabId == null) RefineSuggestion(host) { onRefine(row.url) }
            }
            is Suggestion.Search -> {
                Text(row.query, modifier = Modifier.weight(1f), style = TextRole.Body.style, color = colors.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
                RefineSuggestion(row.query) { onRefine(row.query) }
            }
            is Suggestion.Calc -> SuggestionText(row.value, row.expression, Modifier.weight(1f))
        }
    }
}

@Composable
private fun SuggestionText(title: String, detail: String?, modifier: Modifier) {
    val colors = SemanticColors.current
    Column(modifier, verticalArrangement = Arrangement.spacedBy(Spacing.micro)) {
        Text(title, style = TextRole.Label.style, color = colors.text, maxLines = 1, overflow = TextOverflow.Ellipsis)
        if (detail != null) {
            Text(detail, style = TextRole.Caption.style, color = colors.supporting, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
    }
}

@Composable
private fun RefineSuggestion(label: String, onRefine: () -> Unit) {
    CompositionLocalProvider(LocalContentColor provides SemanticColors.current.icon) {
        ArdiaIconButton(
            icon = MaterialSymbols.resolve(ArdiaSymbols.arrowUpForward),
            contentDescription = "Use $label",
            onClick = onRefine,
            modifier = Modifier.scale(-1f, 1f),
        )
    }
}

private const val MAX_PASTE_LENGTH = 2048

private fun readClipboardQuery(context: android.content.Context): String? {
    val manager = context.getSystemService(ClipboardManager::class.java) ?: return null
    val clip = runCatching { manager.primaryClip }.getOrNull() ?: return null
    if (clip.itemCount <= 0) return null
    val text = runCatching { clip.getItemAt(0).coerceToText(context)?.toString() }.getOrNull()?.trim() ?: return null
    if (text.isEmpty() || text.length > MAX_PASTE_LENGTH) return null
    return text.replace('\n', ' ').replace('\r', ' ')
}

@Composable
private fun PasteSuggestionRow(text: String, isUrl: Boolean, onActivate: () -> Unit, modifier: Modifier = Modifier) {
    val colors = SemanticColors.current
    val title = if (isUrl) "Paste and Go" else "Paste and Search"
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(Corners.card)
            .background(colors.panel)
            .clickable(onClick = onActivate)
            .heightIn(min = Bar.touchTarget + Spacing.tight)
            .padding(horizontal = Spacing.small, vertical = Spacing.hairline),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.small),
    ) {
        Box(Modifier.size(Spacing.section).clip(Corners.tile).background(colors.rest), contentAlignment = Alignment.Center) {
            Symbol(ArdiaSymbols.docOnDoc, size = Bar.fieldIcon, tint = colors.accent)
        }
        SuggestionText(title, text, Modifier.weight(1f))
    }
}

@Composable
private fun SearchPinsRow(tiles: List<ViewPinnedTile>, onOpen: (ViewPinnedTile) -> Unit, modifier: Modifier = Modifier) {
    val colors = SemanticColors.current
    LazyRow(
        modifier = modifier.fillMaxWidth(),
        contentPadding = PaddingValues(horizontal = Spacing.page),
        horizontalArrangement = Arrangement.spacedBy(Spacing.tight),
    ) {
        items(tiles, key = { it.tab.key }) { tile ->
            val tab = tile.tab
            val label = remoteTitle(tab.title, tab.url)
            Row(
                modifier = Modifier
                    .clip(Corners.pill)
                    .background(colors.panel)
                    .clickable { onOpen(tile) }
                    .heightIn(min = Spacing.section + Spacing.hairline)
                    .padding(horizontal = Spacing.small, vertical = Spacing.hairline),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(Spacing.tight),
            ) {
                Favicon(tab.icon, tab.url, Spacing.page)
                Text(label, style = TextRole.Label.style, color = colors.text, maxLines = 1, overflow = TextOverflow.Ellipsis, modifier = Modifier.widthIn(max = 128.dp))
            }
        }
    }
}
