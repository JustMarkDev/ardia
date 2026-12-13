package com.ardia.android.ui

import android.text.format.DateUtils
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TextFieldDefaults
import androidx.compose.runtime.Composable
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
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.filtering.AndroidBlocking
import com.ardia.blocking.FilterListAddress
import com.ardia.blocking.FilterListInfo
import com.ardia.blocking.FilterListState
import com.ardia.blocking.FilterListsState
import com.ardia.design.ArdiaSymbols
import com.ardia.mobile.TabOrigin
import kotlinx.coroutines.launch
import java.text.DateFormat
import java.text.NumberFormat
import java.util.Date

internal data class ListFacts(val text: String, val isWarning: Boolean)

internal object FilterListWords {
    const val title = "Filter Lists"
    const val updateNow = "Update Now"
    const val updatingLists = "Updating Lists…"
    const val checkedWeekly = "Checked weekly."
    const val addList = "Add a List…"
    const val addTitle = "Add a List"
    const val add = "Add"
    const val addressLabel = "List Address"
    const val addressPlaceholder = "https://example.com/filters.txt"
    const val addressFooter = "Adblock Plus or uBlock Origin format."
    const val myFilters = "My Filters"
    const val restore = "Restore Defaults…"
    const val restoreTitle = "Restore Default Filter Lists?"
    const val restoreAction = "Restore Defaults"
    const val useList = "Use This List"
    const val onByDefault = "On by default in uBlock Origin."
    const val couldNotUpdate = "This list couldn’t be updated."
    const val tryAgain = "Try Again"
    const val unsupported = "Some rules need features Ardia can’t run."
    const val source = "Source"
    const val visitWebsite = "Visit the List’s Website"
    const val remove = "Remove List…"
    const val removeTitle = "Remove This List?"
    const val removeMessage = "You can add it again later."
    const val removeAction = "Remove List"
    const val removed = "This list was removed."
    const val apply = "Apply"
    const val revert = "Revert"
    const val myFiltersPlaceholder = "||ads.example.com^\nexample.com##.newsletter-popup"
    const val myFiltersHelp = "||site.com^ blocks a site. site.com##.ad hides part of a page. Lines that start with ! are notes."
    const val filterSyntax = "Filter Syntax"
    const val filterSyntaxUrl = "https://github.com/gorhill/uBlock/wiki/Static-filter-syntax"
    const val cancel = "Cancel"

    private fun count(value: Int): String = NumberFormat.getIntegerInstance().format(value)

    private fun plural(value: Int, one: String, many: String): String = "${count(value)} ${if (value == 1) one else many}"

    fun rules(value: Int): String = plural(value, "rule", "rules")

    fun lists(value: Int): String = plural(value, "list", "lists")

    fun updated(at: Long?, now: Long, relative: (Long, Long) -> String): String = when {
        at == null -> "Not updated yet"
        now - at < 60_000 -> "Updated just now"
        else -> "Updated ${relative(at, now)}"
    }

    fun listsStatus(state: FilterListsState, updating: Boolean, now: Long, relative: (Long, Long) -> String): String = when {
        updating -> "Updating…"
        state.isOffline -> "Offline · ${updated(state.lastUpdated, now, relative)}"
        else -> updated(state.lastUpdated, now, relative)
    }

    fun facts(list: FilterListInfo, now: Long, relative: (Long, Long) -> String): ListFacts = when (list.state) {
        FilterListState.Downloading -> ListFacts("Downloading…", false)
        FilterListState.Compiling -> ListFacts("Compiling…", false)
        is FilterListState.Failed -> ListFacts("Couldn’t update", true)
        FilterListState.TooLarge -> ListFacts("Too large for Ardia to use", true)
        FilterListState.Offline -> ListFacts("${rules(list.ruleCount)} · Waiting for a connection", false)
        FilterListState.Ready ->
            if (!list.isEnabled && list.updatedAt == null) ListFacts("Downloads when you turn it on", false)
            else ListFacts("${rules(list.ruleCount)} · ${updated(list.updatedAt, now, relative)}", false)
    }

    fun status(list: FilterListInfo): String = when (list.state) {
        FilterListState.Downloading -> "Downloading…"
        FilterListState.Compiling -> "Compiling…"
        is FilterListState.Failed -> "Couldn’t Update"
        FilterListState.TooLarge -> "Too Large"
        FilterListState.Offline -> "Offline"
        FilterListState.Ready -> if (list.isEnabled) "On" else "Off"
    }

    fun isBusy(list: FilterListInfo): Boolean = list.state == FilterListState.Downloading || list.state == FilterListState.Compiling

    fun restoreMessage(customLists: Int): String {
        if (customLists <= 0) return "uBlock Origin’s default lists turn back on and the rest turn off."
        return "uBlock Origin’s default lists turn back on, the rest turn off, and ${plural(customLists, "list", "lists")} you added will be removed."
    }

    fun myFiltersValue(ruleCount: Int): String = if (ruleCount == 0) "None" else rules(ruleCount)

    fun myFiltersSummary(ruleCount: Int, skippedCount: Int, isTooLarge: Boolean, hasChanges: Boolean): String = when {
        hasChanges -> "Changes aren’t applied yet"
        isTooLarge -> "Too large for Ardia to use"
        ruleCount == 0 && skippedCount == 0 -> "No rules yet"
        skippedCount > 0 -> "${rules(ruleCount)} · ${count(skippedCount)} skipped"
        else -> rules(ruleCount)
    }
}

internal object FilterListsNav {
    var shownId by mutableStateOf<String?>(null)
    var applying by mutableStateOf(false)
    var myFiltersDraft by mutableStateOf<String?>(null)
}

private val relativeTime: (Long, Long) -> String = { at, now -> DateUtils.getRelativeTimeSpanString(at, now, DateUtils.MINUTE_IN_MILLIS).toString() }

private fun openLink(browser: Browser, url: String) {
    browser.closeSettings()
    browser.openTab(url, TabOrigin.LINK, isPrivate = false)
}

@Composable
internal fun FilterListsRow(blocking: AndroidBlocking, divider: Boolean = false, open: () -> Unit) {
    val state by blocking.lists.state.collectAsState()
    SettingsNavRow(FilterListWords.title, value = NumberFormat.getIntegerInstance().format(state.enabledLists.size), divider = divider, onClick = open)
}

@Composable
internal fun FilterListsPane(blocking: AndroidBlocking, openList: (String) -> Unit, openMyFilters: () -> Unit) {
    val state by blocking.lists.state.collectAsState()
    val scope = rememberCoroutineScope()
    var refreshing by remember { mutableStateOf(false) }
    var adding by remember { mutableStateOf(false) }
    var restoring by remember { mutableStateOf(false) }
    val updating = refreshing || state.isUpdating
    val now = remember(state) { System.currentTimeMillis() }
    SettingsHero(FilterListWords.title, "${FilterListWords.lists(state.enabledLists.size)} · ${FilterListWords.rules(state.enabledRuleCount)}") {
        SymbolTile(ArdiaSymbols.shieldLefthalfFilled, SettingsTint.blue, side = SettingsLayout.heroTile)
    }
    val ink = LocalSettingsInk.current
    Text(
        FilterListWords.listsStatus(state, updating, now, relativeTime),
        modifier = Modifier.fillMaxWidth().padding(horizontal = 24.dp),
        style = SettingsType.footnote,
        color = if (state.isOffline) ink.destructive else ink.secondary,
        textAlign = androidx.compose.ui.text.style.TextAlign.Center,
    )
    SettingsGroup(footer = FilterListWords.checkedWeekly) {
        SettingsButtonRow(if (updating) FilterListWords.updatingLists else FilterListWords.updateNow, enabled = !updating, busy = updating) {
            refreshing = true
            scope.launch {
                try {
                    blocking.updateNow()
                } finally {
                    refreshing = false
                }
            }
        }
    }
    state.lists.groupBy { it.group }.forEach { (group, items) ->
        SettingsGroup(header = group.title) {
            items.forEachIndexed { index, list ->
                FilterListRow(list, now, divider = index < items.lastIndex, open = { openList(list.id) }) { on -> blocking.lists.setEnabled(list.id, on) }
            }
        }
    }
    SettingsGroup {
        SettingsButtonRow(FilterListWords.addList, divider = true) { adding = true }
        SettingsNavRow(FilterListWords.myFilters, value = FilterListWords.myFiltersValue(state.myFiltersResult.ruleCount), onClick = openMyFilters)
    }
    SettingsGroup {
        SettingsButtonRow(FilterListWords.restore, destructive = true) { restoring = true }
    }
    if (adding) AddFilterListDialog(blocking) { adding = false }
    if (restoring) {
        ConfirmDialog(FilterListWords.restoreTitle, FilterListWords.restoreMessage(state.customListCount), FilterListWords.restoreAction, close = { restoring = false }) {
            scope.launch { blocking.lists.resetToDefaults() }
        }
    }
}

@Composable
private fun FilterListRow(list: FilterListInfo, now: Long, divider: Boolean, open: () -> Unit, toggle: (Boolean) -> Unit) {
    val ink = LocalSettingsInk.current
    val facts = FilterListWords.facts(list, now, relativeTime)
    val switchSource = remember { MutableInteractionSource() }
    Column {
        Row(
            Modifier.fillMaxWidth().heightIn(min = SettingsLayout.rowMinHeight).padding(horizontal = SettingsLayout.rowInset, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Column(Modifier.weight(1f).clickable(role = Role.Button, onClick = open), verticalArrangement = Arrangement.spacedBy(2.dp)) {
                Text(list.title, style = SettingsType.body, color = ink.label, maxLines = 2)
                Text(facts.text, style = SettingsType.footnote, color = if (facts.isWarning) ink.warning else ink.secondary)
            }
            if (FilterListWords.isBusy(list)) CircularProgressIndicator(Modifier.size(18.dp), color = ink.secondary, strokeWidth = 2.dp)
            Box(Modifier.toggleable(list.isEnabled, switchSource, null, role = Role.Switch, onValueChange = toggle)) { SettingsSwitch(list.isEnabled, enabled = true) }
        }
        if (divider) SettingsDivider()
    }
}

@Composable
internal fun FilterListPane(browser: Browser, id: String?, done: () -> Unit) {
    val blocking = browser.blocking
    val state by blocking.lists.state.collectAsState()
    val list = id?.let(state::list)
    val scope = rememberCoroutineScope()
    var removing by remember { mutableStateOf(false) }
    if (list == null) {
        SettingsGroup { SettingsNavRow(FilterListWords.removed, chevron = false) }
        return
    }
    SettingsGroup(footer = if (list.isDefault) FilterListWords.onByDefault else null) {
        SettingsToggleRow(FilterListWords.useList, list.isEnabled) { blocking.lists.setEnabled(list.id, it) }
    }
    val failure = list.state as? FilterListState.Failed
    if (failure != null) {
        SettingsGroup {
            SettingsNavRow(
                failure.message.ifBlank { FilterListWords.couldNotUpdate },
                leading = { Symbol(ArdiaSymbols.exclamationmarkTriangleFill, size = 22.dp, tint = LocalSettingsInk.current.destructive) },
                chevron = false,
                divider = true,
            )
            SettingsButtonRow(FilterListWords.tryAgain, enabled = !state.isUpdating) { scope.launch { blocking.updateNow() } }
        }
    }
    SettingsGroup(footer = if (list.skippedCount > 0) FilterListWords.unsupported else null) {
        val numbers = NumberFormat.getIntegerInstance()
        SettingsNavRow("Status", value = FilterListWords.status(list), chevron = false, divider = true)
        SettingsNavRow(
            "Last Updated",
            value = list.updatedAt?.let { DateFormat.getDateTimeInstance(DateFormat.MEDIUM, DateFormat.SHORT).format(Date(it)) } ?: "Never",
            chevron = false,
            divider = true,
        )
        SettingsNavRow("Rules", value = numbers.format(list.ruleCount), chevron = false, divider = true)
        SettingsNavRow("Skipped", value = numbers.format(list.skippedCount), chevron = false)
    }
    val sourceUrl = list.sourceUrl
    val supportUrl = list.supportUrl
    if (sourceUrl != null || supportUrl != null) {
        SettingsGroup(header = FilterListWords.source) {
            if (sourceUrl != null) SettingsNavRow(sourceUrl, chevron = false, opensOutside = true, divider = supportUrl != null) { openLink(browser, sourceUrl) }
            if (supportUrl != null) SettingsNavRow(FilterListWords.visitWebsite, chevron = false, opensOutside = true) { openLink(browser, supportUrl) }
        }
    }
    if (list.isCustom) {
        SettingsGroup { SettingsButtonRow(FilterListWords.remove, destructive = true) { removing = true } }
    }
    if (removing) {
        ConfirmDialog(FilterListWords.removeTitle, FilterListWords.removeMessage, FilterListWords.removeAction, close = { removing = false }) {
            blocking.lists.removeList(list.id)
            done()
        }
    }
}

@Composable
private fun AddFilterListDialog(blocking: AndroidBlocking, close: () -> Unit) {
    val scope = rememberCoroutineScope()
    var address by remember { mutableStateOf("") }
    var failure by remember { mutableStateOf<String?>(null) }
    var adding by remember { mutableStateOf(false) }
    val check = FilterListAddress.validate(address)
    val url = check.url
    val ink = LocalSettingsInk.current
    val footer = failure ?: (check as? FilterListAddress.Validation.Invalid)?.message?.takeIf { address.isNotEmpty() } ?: FilterListWords.addressFooter
    val add = {
        if (url != null && !adding) {
            adding = true
            scope.launch {
                val refusal = blocking.lists.addList(url)
                adding = false
                if (refusal == null) close() else failure = refusal
            }
        }
    }
    AlertDialog(
        onDismissRequest = { if (!adding) close() },
        title = { Text(FilterListWords.addTitle) },
        text = {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(
                    value = address,
                    onValueChange = {
                        address = it
                        failure = null
                    },
                    label = { Text(FilterListWords.addressLabel) },
                    placeholder = { Text(FilterListWords.addressPlaceholder) },
                    singleLine = true,
                    enabled = !adding,
                    keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Uri),
                )
                Text(footer, style = SettingsType.footnote, color = if (failure != null) ink.destructive else ink.secondary)
            }
        },
        confirmButton = {
            if (adding) {
                CircularProgressIndicator(Modifier.size(24.dp), color = ink.secondary, strokeWidth = 2.dp)
            } else {
                TextButton(onClick = add, enabled = url != null) { Text(FilterListWords.add) }
            }
        },
        dismissButton = { TextButton(onClick = close, enabled = !adding) { Text(FilterListWords.cancel) } },
    )
}

@Composable
internal fun MyFiltersPane(browser: Browser) {
    val blocking = browser.blocking
    val state by blocking.lists.state.collectAsState()
    val applying = FilterListsNav.applying
    val saved = state.myFilters
    val text = FilterListsNav.myFiltersDraft ?: saved
    val changed = FilterListsNav.myFiltersDraft != null && FilterListsNav.myFiltersDraft != saved
    val ink = LocalSettingsInk.current
    Column(Modifier.padding(horizontal = 16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        OutlinedTextField(
            value = text,
            onValueChange = { FilterListsNav.myFiltersDraft = it },
            modifier = Modifier.fillMaxWidth().heightIn(min = 240.dp).clip(RoundedCornerShape(SettingsLayout.groupRadius)).background(ink.cell),
            placeholder = { Text(FilterListWords.myFiltersPlaceholder, fontFamily = FontFamily.Monospace) },
            textStyle = SettingsType.subheadline.copy(fontFamily = FontFamily.Monospace, color = ink.label),
            keyboardOptions = KeyboardOptions(autoCorrectEnabled = false, keyboardType = KeyboardType.Ascii),
            enabled = !applying,
            colors = TextFieldDefaults.colors(focusedContainerColor = Color.Transparent, unfocusedContainerColor = Color.Transparent, disabledContainerColor = Color.Transparent),
        )
        Text(
            FilterListWords.myFiltersSummary(state.myFiltersResult.ruleCount, state.myFiltersResult.skippedCount, state.myFiltersResult.isTooLarge, changed),
            style = SettingsType.footnote,
            color = if (changed) ink.accent else ink.secondary,
        )
        Text(FilterListWords.myFiltersHelp, style = SettingsType.footnote, color = ink.secondary)
    }
    SettingsGroup {
        SettingsButtonRow(FilterListWords.apply, enabled = changed, busy = applying, divider = true) {
            FilterListsNav.applying = true
            blocking.applyMyFilters(text) { applied ->
                if (applied && FilterListsNav.myFiltersDraft == text) FilterListsNav.myFiltersDraft = null
                FilterListsNav.applying = false
            }
        }
        SettingsButtonRow(FilterListWords.revert, enabled = changed && !applying) { FilterListsNav.myFiltersDraft = null }
    }
    SettingsGroup {
        SettingsNavRow(FilterListWords.filterSyntax, chevron = false, opensOutside = true) { openLink(browser, FilterListWords.filterSyntaxUrl) }
    }
}

@Composable
private fun ConfirmDialog(title: String, message: String, action: String, close: () -> Unit, run: () -> Unit) {
    val ink = LocalSettingsInk.current
    AlertDialog(
        onDismissRequest = close,
        title = { Text(title) },
        text = { Text(message) },
        confirmButton = {
            TextButton(onClick = {
                close()
                run()
            }) { Text(action, color = ink.destructive) }
        },
        dismissButton = { TextButton(onClick = close) { Text(FilterListWords.cancel) } },
    )
}
