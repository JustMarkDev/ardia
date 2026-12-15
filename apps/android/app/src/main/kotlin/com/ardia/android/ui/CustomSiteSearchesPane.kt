package com.ardia.android.ui

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.theme.MaterialType
import com.ardia.mobile.CoreException
import com.ardia.mobile.SiteSearchInfo
import com.ardia.mobile.SiteSearchSave

object SiteSearchWords {
    const val title = "Custom Site Searches"
    const val header = "Site searches"
    const val footer = "Type a keyword and a space in the search field to search that site. Use %s in the URL where your search goes."
    const val empty = "No custom site searches yet."
    const val add = "Add Site Search"
    const val edit = "Edit Site Search"
    const val name = "Name"
    const val keyword = "Keyword"
    const val url = "URL with %s"
    const val color = "Brand colour (optional)"
    const val save = "Save"
    const val cancel = "Cancel"
    const val delete = "Delete"
    const val failed = "Couldn’t save the site search. Try again."

    fun count(sites: Int): String = if (sites == 1) "1 site" else "$sites sites"
}

data class SiteSearchDraft(val id: String? = null, val name: String = "", val keyword: String = "", val url: String = "", val brandColor: String = "") {
    companion object {
        fun of(site: SiteSearchInfo) = SiteSearchDraft(site.id, site.name, site.keyword, site.url, site.brandColor.orEmpty())
    }
}

sealed interface SiteSearchOutcome {
    data class Saved(val site: SiteSearchInfo) : SiteSearchOutcome
    data class Refused(val message: String) : SiteSearchOutcome
}

fun siteSearchOutcome(save: () -> SiteSearchSave): SiteSearchOutcome = try {
    when (val result = save()) {
        is SiteSearchSave.Saved -> SiteSearchOutcome.Saved(result.search)
        is SiteSearchSave.Refused -> SiteSearchOutcome.Refused(result.message)
    }
} catch (error: CoreException) {
    SiteSearchOutcome.Refused(SiteSearchWords.failed)
}

@Composable
internal fun CustomSiteSearchesPane(browser: Browser) {
    var revision by remember { mutableStateOf(0) }
    val sites = remember(revision) { runCatching { browser.store.omnibox.siteSearches() }.getOrDefault(emptyList()) }
    var draft by remember { mutableStateOf<SiteSearchDraft?>(null) }
    if (sites.isEmpty()) {
        SettingsGroup(header = SiteSearchWords.header, footer = "${SiteSearchWords.empty} ${SiteSearchWords.footer}") {
            item { SettingsButtonRow(SiteSearchWords.add) { draft = SiteSearchDraft() } }
        }
    } else {
        SettingsGroup(header = SiteSearchWords.header, footer = SiteSearchWords.footer) {
            sites.forEach { site ->
                item { SettingsNavRow(site.name, detail = "${site.keyword} · ${site.host}") { draft = SiteSearchDraft.of(site) } }
            }
        }
        SettingsGroup {
            item { SettingsButtonRow(SiteSearchWords.add) { draft = SiteSearchDraft() } }
        }
    }
    draft?.let { shown ->
        SiteSearchEditor(
            browser = browser,
            draft = shown,
            onDone = {
                draft = null
                revision += 1
            },
        )
    }
}

@Composable
private fun SiteSearchEditor(browser: Browser, draft: SiteSearchDraft, onDone: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    var name by remember(draft) { mutableStateOf(draft.name) }
    var keyword by remember(draft) { mutableStateOf(draft.keyword) }
    var url by remember(draft) { mutableStateOf(draft.url) }
    var color by remember(draft) { mutableStateOf(draft.brandColor) }
    var problem by remember(draft) { mutableStateOf<String?>(null) }
    AlertDialog(
        onDismissRequest = onDone,
        title = { Text(if (draft.id == null) SiteSearchWords.add else SiteSearchWords.edit) },
        text = {
            Column(Modifier.fillMaxWidth(), verticalArrangement = Arrangement.spacedBy(8.dp)) {
                OutlinedTextField(value = name, onValueChange = { name = it }, label = { Text(SiteSearchWords.name) }, singleLine = true)
                OutlinedTextField(value = keyword, onValueChange = { keyword = it }, label = { Text(SiteSearchWords.keyword) }, singleLine = true)
                OutlinedTextField(
                    value = url,
                    onValueChange = { url = it },
                    label = { Text(SiteSearchWords.url) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(keyboardType = KeyboardType.Uri, autoCorrectEnabled = false),
                )
                OutlinedTextField(value = color, onValueChange = { color = it }, label = { Text(SiteSearchWords.color) }, singleLine = true)
                problem?.let {
                    Text(it, modifier = Modifier.semantics { liveRegion = LiveRegionMode.Polite }, style = MaterialType.bodySmall, color = scheme.error)
                }
            }
        },
        confirmButton = {
            TextButton(onClick = {
                val outcome = siteSearchOutcome { browser.store.omnibox.saveSiteSearch(draft.id, name, keyword, url, color) }
                when (outcome) {
                    is SiteSearchOutcome.Saved -> onDone()
                    is SiteSearchOutcome.Refused -> problem = outcome.message
                }
            }) { Text(SiteSearchWords.save) }
        },
        dismissButton = {
            Row {
                draft.id?.let { id ->
                    TextButton(onClick = {
                        runCatching { browser.store.omnibox.removeSiteSearch(id) }
                        onDone()
                    }) { Text(SiteSearchWords.delete, color = scheme.error) }
                }
                TextButton(onClick = onDone) { Text(SiteSearchWords.cancel) }
            }
        },
    )
}
