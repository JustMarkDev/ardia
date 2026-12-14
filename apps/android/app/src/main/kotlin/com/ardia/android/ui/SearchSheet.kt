package com.ardia.android.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.slideInVertically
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
import androidx.compose.foundation.shape.RoundedCornerShape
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
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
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
import com.ardia.mobile.RemoteSuggestions
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SuggestOptions
import com.ardia.mobile.Suggestion
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request
import java.util.concurrent.TimeUnit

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
    var typed by remember(session.serial) { mutableStateOf(session.text) }
    var completion by remember(session.serial) { mutableStateOf("") }
    var preventInline by remember(session.serial) { mutableStateOf(false) }
    var field by remember(session.serial) { mutableStateOf(TextFieldValue(session.text, TextRange(0, session.text.length))) }
    var rows by remember(session.serial) { mutableStateOf<List<Suggestion>>(emptyList()) }
    val focus = remember { FocusRequester() }
    LaunchedEffect(session.serial) {
        delay(60)
        focus.requestFocus()
        keyboard?.show()
    }
    LaunchedEffect(typed, incognito, preventInline) {
        val query = typed
        if (query.isBlank()) {
            rows = emptyList()
            completion = ""
            return@LaunchedEffect
        }
        delay(40)
        val token = CancelToken()
        try {
            val local = browser.store.omnibox.suggest(query, options(browser, selected?.id, selected?.url, preventInline, RemoteSuggestions(emptyList(), emptyList())), token)
            rows = local.items
            applyCompletion(query, local.completion, preventInline) { c ->
                completion = c
                field = TextFieldValue(query + c, TextRange(query.length, query.length + c.length))
            }
            if (!incognito) {
                val remote = remoteSuggestions(browser, query)
                if (remote.queries.isNotEmpty() || remote.sites.isNotEmpty()) {
                    val merged = browser.store.omnibox.suggest(query, options(browser, selected?.id, selected?.url, preventInline, remote), token)
                    rows = merged.items
                }
            }
        } catch (error: Exception) {
            token.cancel()
        }
    }
    val submit = { text: String -> browser.submit(text) }
    Box(
        Modifier
            .fillMaxSize()
            .background(scheme.scrim.copy(alpha = 0.32f))
            .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null, onClick = browser::cancelSearch),
    ) {
        AnimatedVisibility(
            visible = true,
            enter = slideInVertically(tween(250, easing = EmphasizedDecelerate)) { it / 3 } + fadeIn(tween(150)),
            modifier = Modifier.align(Alignment.BottomCenter),
        ) {
            Surface(
                modifier = Modifier
                    .fillMaxWidth()
                    .widthIn(max = 720.dp)
                    .clickable(interactionSource = remember { MutableInteractionSource() }, indication = null) { }
                    .windowInsetsPadding(WindowInsets.statusBars),
                shape = RoundedCornerShape(topStart = 28.dp, topEnd = 28.dp),
                color = scheme.surfaceContainerLow,
            ) {
                Column(Modifier.windowInsetsPadding(WindowInsets.ime.union(WindowInsets.navigationBars))) {
                    Box(Modifier.align(Alignment.CenterHorizontally).padding(top = 12.dp, bottom = 8.dp).size(32.dp, 4.dp).clip(CircleShape).background(scheme.onSurfaceVariant.copy(alpha = 0.4f)))
                    if (incognito && typed.isBlank()) {
                        Row(Modifier.padding(horizontal = 28.dp, vertical = 12.dp), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                            IncognitoMark(48.dp, scheme.onSurfaceVariant, closed = true)
                            Text("You’re browsing Incognito", style = MaterialType.titleMedium, color = scheme.onSurfaceVariant)
                        }
                    }
                    if (typed.isNotBlank()) {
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
                                        is Suggestion.Page -> row.tabId?.let(browser::switchToTab) ?: browser.go(row.url, com.ardia.mobile.TabOrigin.TYPED)
                                        is Suggestion.Search -> browser.go(row.url, com.ardia.mobile.TabOrigin.SEARCH)
                                        is Suggestion.Calc -> browser.go(row.url, com.ardia.mobile.TabOrigin.SEARCH)
                                    }
                                },
                                onRefine = { text ->
                                    typed = text
                                    completion = ""
                                    field = TextFieldValue(text, TextRange(text.length))
                                },
                            )
                        }
                    }
                    Row(
                        modifier = Modifier
                            .padding(horizontal = 16.dp, vertical = 8.dp)
                            .fillMaxWidth()
                            .height(Bar.field)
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
                        Box(Modifier.weight(1f), contentAlignment = Alignment.CenterStart) {
                            if (field.text.isEmpty()) Text("Search or type address", style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant, maxLines = 1)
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
                                modifier = Modifier.fillMaxWidth().focusRequester(focus).semantics { contentDescription = "Address" },
                            )
                        }
                        if (field.text.isNotEmpty()) {
                            BarIconButton(ArdiaSymbols.xmarkCircleFill, "Clear Text", {
                                typed = ""
                                completion = ""
                                field = TextFieldValue("")
                            }, width = 44.dp)
                        }
                    }
                }
            }
        }
    }
}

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

fun segmentShape(index: Int, count: Int): RoundedCornerShape {
    val top = if (index == 0) 20.dp else 4.dp
    val bottom = if (index == count - 1) 20.dp else 4.dp
    return RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom)
}

@Composable
fun SuggestionRow(row: Suggestion, shape: RoundedCornerShape, onActivate: () -> Unit, onRefine: (String) -> Unit) {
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
