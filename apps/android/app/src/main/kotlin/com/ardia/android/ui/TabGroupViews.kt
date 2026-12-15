package com.ardia.android.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.rememberModalBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.TabGroupLayout
import com.ardia.android.browse.TabGroupWords
import com.ardia.android.browse.addToTabGroup
import com.ardia.android.browse.createTabGroup
import com.ardia.android.browse.removeFromTabGroups
import com.ardia.android.browse.renameTabGroup
import com.ardia.android.browse.setTabGroupCollapsed
import com.ardia.android.browse.ungroupTabGroup
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.design.Radius
import com.ardia.mobile.Tab
import com.ardia.mobile.TabGroup

sealed interface GroupNaming {
    val initial: String

    data class Create(val tabId: String, override val initial: String) : GroupNaming

    data class Rename(val groupId: String, override val initial: String) : GroupNaming

    companion object {
        fun creating(tab: Tab): GroupNaming = Create(tab.id, TabGroupLayout.suggestedName(shownHost(tab.url)))
    }
}

@Composable
internal fun GroupNameDialog(browser: Browser, naming: GroupNaming, onDismiss: () -> Unit) {
    var name by remember(naming) { mutableStateOf(naming.initial) }
    var failed by remember(naming) { mutableStateOf(false) }
    val creating = naming is GroupNaming.Create
    val confirm = {
        val trimmed = name.trim()
        val done = when (naming) {
            is GroupNaming.Create -> browser.createTabGroup(trimmed.ifEmpty { naming.initial }, listOf(naming.tabId))
            is GroupNaming.Rename -> {
                if (trimmed.isNotEmpty()) browser.renameTabGroup(naming.groupId, trimmed)
                true
            }
        }
        failed = !done
        if (done) onDismiss()
    }
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = Corners.panel,
        title = { Text(if (creating) TabGroupWords.newGroup else TabGroupWords.renameTitle, style = MaterialType.titleLarge) },
        text = {
            OutlinedTextField(
                value = name,
                onValueChange = { name = it; failed = false },
                modifier = Modifier.fillMaxWidth(),
                singleLine = true,
                shape = Corners.field,
                label = { Text(TabGroupWords.name) },
                isError = failed,
                supportingText = if (failed) {
                    { Text(TabGroupWords.createFailed) }
                } else {
                    null
                },
            )
        },
        confirmButton = {
            TextButton(onClick = confirm, enabled = creating || name.isNotBlank()) {
                Text(if (creating) TabGroupWords.create else TabGroupWords.save)
            }
        },
        dismissButton = { TextButton(onClick = onDismiss) { Text(TabGroupWords.cancel) } },
    )
}

@Composable
internal fun TabGroupMenu(expanded: Boolean, onDismiss: () -> Unit, browser: Browser, tab: Tab, groups: List<TabGroup>, onNewGroup: (Tab) -> Unit) {
    val current = groups.firstOrNull { tab.id in it.tabIds }
    DropdownMenu(expanded = expanded, onDismissRequest = onDismiss, shape = Corners.field) {
        DropdownMenuItem(text = { Text(TabGroupWords.newGroupMenu) }, leadingIcon = { Symbol(ArdiaSymbols.plus) }, onClick = { onDismiss(); onNewGroup(tab) })
        groups.filter { it.id != current?.id }.forEach { group ->
            DropdownMenuItem(
                text = { Text(TabGroupWords.addTo(group.name), maxLines = 1, overflow = TextOverflow.Ellipsis) },
                leadingIcon = { Symbol(ArdiaSymbols.squareStack) },
                onClick = { onDismiss(); browser.addToTabGroup(group.id, listOf(tab.id)) },
            )
        }
        if (current != null) {
            HorizontalDivider()
            DropdownMenuItem(text = { Text(TabGroupWords.removeFromGroup) }, leadingIcon = { Symbol(ArdiaSymbols.minus) }, onClick = { onDismiss(); browser.removeFromTabGroups(listOf(tab.id)) })
        }
    }
}

@Composable
internal fun GroupBadge(name: String, modifier: Modifier = Modifier) {
    val scheme = MaterialTheme.colorScheme
    Row(
        modifier
            .padding(10.dp)
            .clip(Corners.pill)
            .background(scheme.surfaceContainerHighest.copy(alpha = 0.92f))
            .padding(horizontal = 8.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Symbol(ArdiaSymbols.squareStack, size = 12.dp, tint = scheme.onSurfaceVariant)
        Text(name, style = MaterialType.labelSmall, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
internal fun TabGroupsSheet(browser: Browser, groups: List<TabGroup>, onRename: (TabGroup) -> Unit, onDismiss: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val sheet = rememberModalBottomSheetState(skipPartiallyExpanded = true)
    ModalBottomSheet(onDismissRequest = onDismiss, sheetState = sheet, shape = Corners.top(Radius.panel), containerColor = scheme.surfaceContainerLow) {
        Text(
            TabGroupWords.tabGroups,
            modifier = Modifier.padding(start = 24.dp, end = 24.dp, bottom = 12.dp),
            style = MaterialType.titleMedium,
            color = scheme.onSurface,
        )
        LazyColumn(
            modifier = Modifier.fillMaxWidth().heightIn(max = 480.dp).padding(horizontal = 16.dp),
            verticalArrangement = Arrangement.spacedBy(2.dp),
        ) {
            items(groups.size, key = { groups[it].id }) { index ->
                TabGroupRow(browser, groups[index], segmentShape(index, groups.size), onRename)
            }
        }
        Box(Modifier.height(24.dp))
    }
}

@Composable
private fun TabGroupRow(browser: Browser, group: TabGroup, shape: Shape, onRename: (TabGroup) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Column(
        Modifier
            .fillMaxWidth()
            .clip(shape)
            .background(scheme.surfaceContainer)
            .padding(start = 16.dp, end = 8.dp, top = 8.dp, bottom = 4.dp),
    ) {
        Row(
            Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clip(Corners.field)
                .clickable(onClickLabel = if (group.collapsed) TabGroupWords.expand else TabGroupWords.collapse) {
                    browser.setTabGroupCollapsed(group.id, !group.collapsed)
                }
                .semantics {
                    contentDescription = "${group.name}, ${TabGroupWords.tabCount(group.tabIds.size)}"
                    stateDescription = if (group.collapsed) "Collapsed" else "Expanded"
                },
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            Symbol(if (group.collapsed) ArdiaSymbols.chevronRight else ArdiaSymbols.chevronDown, tint = scheme.onSurfaceVariant)
            Column(Modifier.weight(1f)) {
                Text(group.name, style = MaterialType.bodyLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
                Text(TabGroupWords.tabCount(group.tabIds.size), style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, maxLines = 1)
            }
        }
        Row(horizontalArrangement = Arrangement.spacedBy(4.dp)) {
            TextButton(onClick = { browser.setTabGroupCollapsed(group.id, !group.collapsed) }) {
                Text(if (group.collapsed) TabGroupWords.expand else TabGroupWords.collapse, style = MaterialType.labelLarge, color = scheme.primary)
            }
            TextButton(onClick = { onRename(group) }) {
                Text(TabGroupWords.rename, style = MaterialType.labelLarge, color = scheme.primary)
            }
            TextButton(onClick = { browser.ungroupTabGroup(group.id) }) {
                Text(TabGroupWords.ungroup, style = MaterialType.labelLarge, color = scheme.primary)
            }
        }
    }
}
