package com.ardia.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.Animatable
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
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
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardActions
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.derivedStateOf
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.drawBehind
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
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
import com.ardia.design.ArdiaSymbols
import com.ardia.mobile.CancelToken
import com.ardia.design.LocalReduceMotion
import com.ardia.mobile.RemoteSuggestions
import com.ardia.mobile.SearchScopeInfo
import com.ardia.mobile.TabOrigin
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SuggestOptions
import com.ardia.mobile.Suggestion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import java.util.concurrent.TimeUnit
import com.ardia.design.Corners
import com.ardia.design.Radius
import androidx.compose.ui.graphics.Shape

private val suggestClient by lazy { OkHttpClient.Builder().callTimeout(3, TimeUnit.SECONDS).build() }

private suspend fun remoteSuggestions(browser: Browser, query: String): RemoteSuggestions {
    val empty = RemoteSuggestions(queries = emptyList(), sites = emptyList())
    if (query.isBlank() || !browser.store.flag(SettingKey.SEARCH_SUGGESTIONS)) return empty
    val url = browser.store.omnibox.remoteRequest(query) ?: return empty
    return withContext(Dispatchers.IO) {
        runCatching {
            suggestClient.newCall(Request.Builder().url(url).build()).execute().use { response ->
                if (!response.isSuccessful) return@use empty
                browser.store.omnibox.parseRemote(response.body?.bytes() ?: ByteArray(0))
            }
        }.getOrDefault(empty)
    }
}

@Composable
fun SearchSheet(browser: Browser, session: SearchSession) {
    val scheme = MaterialTheme.colorScheme
    val incognito by browser.incognito.collectAsState()
    val selected by browser.selectedTab.collectAsState()
    val keyboard = LocalSoftwareKeyboardController.current
    val reduceMotion = LocalReduceMotion.current
    val anchors = LocalSearchAnchors.current
    val scope = rememberCoroutineScope()
    var typed by remember(session.serial) { mutableStateOf(session.text) }
    var completion by remember(session.serial) { mutableStateOf("") }
    var preventInline by remember(session.serial) { mutableStateOf(false) }
    var field by remember(session.serial) { mutableStateOf(TextFieldValue(session.text, TextRange(0, session.text.length))) }
    var rows by remember(session.serial) { mutableStateOf<List<Suggestion>>(emptyList()) }
    var warmedFor by remember(session.serial) { mutableStateOf<String?>(null) }
    var searchScope by remember(session.serial) { mutableStateOf<SearchScopeInfo?>(null) }
    var offered by remember(session.serial) { mutableStateOf<SearchScopeInfo?>(null) }
    var closing by remember(session.serial) { mutableStateOf(false) }
    val anchor = remember(session.serial) { anchors.rect(session.origin) }
    val anchored = anchor != null && !reduceMotion
    val dim = remember(session.serial) { Animatable(0f) }
    val rise = remember(session.serial) { Animatable(0f) }
    val morph = remember(session.serial) { Animatable(if (anchored) 0f else 1f) }
    val morphDone by remember(session.serial) { derivedStateOf { morph.value >= 1f } }
    val fieldBounds = remember(session.serial) { mutableStateOf<Rect?>(null) }
    val stageOrigin = remember { mutableStateOf(Offset.Zero) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(session.serial) {
        launch { dim.animateTo(1f, SearchMorph.dimSpec()) }
        launch { rise.animateTo(1f, if (reduceMotion) SearchMorph.dimSpec() else SearchMorph.rise.spec()) }
        if (anchored) launch { morph.animateTo(1f, SearchMorph.rise.spec()) }
        delay(60)
        focus.requestFocus()
        keyboard?.show()
    }
    val dismiss: () -> Unit = {
        if (!closing) {
            closing = true
            keyboard?.hide()
            scope.launch {
                launch { rise.animateTo(0f, SearchMorph.dimSpec()) }
                dim.animateTo(0f, SearchMorph.dimSpec())
                if (browser.search.value?.serial == session.serial) browser.cancelSearch()
            }
        }
    }
    BackHandler(enabled = !closing, onBack = dismiss)
    fun showCompletion(query: String, found: String) {
        applyCompletion(query, found, preventInline) { c ->
            completion = c
            field = TextFieldValue(query + c, TextRange(query.length, query.length + c.length))
        }
        offered = runCatching { browser.store.omnibox.offeredSearchScope(query, completion) }.getOrNull()
    }
    fun warm(query: String) {
        if (query.isBlank()) {
            rows = emptyList()
            offered = null
            warmedFor = query
            return
        }
        val local = runCatching { browser.store.omnibox.suggestWarm(query, options(browser, selected?.id, selected?.url, preventInline, noRemote)) }.getOrNull() ?: return
        warmedFor = query
        rows = local.items
        showCompletion(query, local.completion)
    }
    fun enterScope(next: SearchScopeInfo) {
        searchScope = next
        offered = null
        typed = ""
        completion = ""
        rows = emptyList()
        field = TextFieldValue("")
    }
    fun leaveScope() {
        searchScope = null
        warm(typed)
    }
    LaunchedEffect(typed, incognito, preventInline, searchScope) {
        val query = typed
        if (searchScope != null) return@LaunchedEffect
        if (query.isBlank()) {
            rows = emptyList()
            completion = ""
            offered = null
            return@LaunchedEffect
        }
        delay(40)
        val token = CancelToken()
        try {
            if (warmedFor != query) {
                val local = browser.store.suggest(query, options(browser, selected?.id, selected?.url, preventInline, noRemote), token)
                warmedFor = query
                rows = local.items
                showCompletion(query, local.completion)
            }
            if (!incognito) {
                val remote = remoteSuggestions(browser, query)
                if (remote.queries.isNotEmpty() || remote.sites.isNotEmpty()) {
                    rows = browser.store.suggest(query, options(browser, selected?.id, selected?.url, preventInline, remote), token).items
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
            .drawBehind { drawRect(scheme.scrim, alpha = SearchMorph.scrimAlpha(dim.value)) }
            .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClick = dismiss),
    ) {
        Surface(
            modifier = Modifier
                .align(Alignment.BottomCenter)
                .graphicsLayer {
                    translationY = if (reduceMotion) 0f else SearchMorph.riseOffset(rise.value, size.height)
                    alpha = rise.value.coerceIn(0f, 1f)
                }
                .fillMaxWidth()
                .widthIn(max = 720.dp)
                .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) { }
                .windowInsetsPadding(WindowInsets.statusBars),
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
                if (typed.isNotBlank() && searchScope == null) {
                    BrowseForMeRow(
                        query = typed,
                        isPrivate = incognito,
                        onBrowse = { browser.browseForMe(typed) },
                        modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 6.dp),
                    )
                }
                LazyColumn(
                    modifier = Modifier.fillMaxWidth().heightIn(max = 340.dp).padding(horizontal = 16.dp),
                    verticalArrangement = Arrangement.spacedBy(2.dp),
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
                        .graphicsLayer { alpha = SearchMorph.fieldAlpha(anchored, morph.value) }
                        .clip(CircleShape)
                        .background(scheme.surfaceContainerHigh)
                        .padding(start = 4.dp, end = 4.dp),
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    IconButton(
                        onClick = browser::toggleSearchIncognito,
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
                                if (searchScope == null) warm(next.text)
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
                            rows = emptyList()
                            field = TextFieldValue("")
                        }, width = 44.dp)
                    }
                }
            }
        }
        if (anchor != null && anchored && !morphDone && !closing) {
            SearchMorphGhost(anchor, field = { fieldBounds.value }, origin = { stageOrigin.value }, progress = morph, text = field.text)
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
    val scheme = MaterialTheme.colorScheme
    Row(
        modifier = Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(scheme.surfaceContainer)
            .clickable(onClick = onActivate)
            .heightIn(min = 56.dp)
            .padding(start = 16.dp, end = 4.dp, top = 8.dp, bottom = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        when (row) {
            is Suggestion.Page -> {
                Favicon(row.favicon, row.url, 24.dp)
                Column(Modifier.weight(1f)) {
                    Text(row.title.ifBlank { shownHost(row.url) }, style = MaterialType.bodyLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    Text(if (row.tabId != null) "Switch to Tab · ${shownHost(row.url)}" else shownHost(row.url), style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                }
                if (row.tabId == null) BarIconButton(ArdiaSymbols.arrowUpForward, "Use ${shownHost(row.url)}", { onRefine(row.url) }, flipped = true)
            }
            is Suggestion.Search -> {
                Symbol(ArdiaSymbols.magnifyingglass, tint = scheme.onSurfaceVariant)
                Text(row.query, modifier = Modifier.weight(1f), style = MaterialType.bodyLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
                BarIconButton(ArdiaSymbols.arrowUpForward, "Use ${row.query}", { onRefine(row.query) }, flipped = true)
            }
            is Suggestion.Calc -> {
                Symbol(ArdiaSymbols.equalCircleFill, tint = scheme.primary)
                Column(Modifier.weight(1f)) {
                    Text(row.value, style = MaterialType.bodyLarge, color = scheme.onSurface, maxLines = 1)
                    Text(row.expression, style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, maxLines = 1)
                }
            }
        }
    }
}
