package com.ardia.android.ui

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.asPaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.FilterChip
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextOverflow
import com.ardia.android.browse.AirTrafficRule
import com.ardia.android.browse.AirTrafficRules
import com.ardia.android.browse.AirTrafficStore
import com.ardia.android.browse.Browser
import com.ardia.android.browse.LinkConditionKind
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.design.Spacing
import com.ardia.mobile.Space

object AirTrafficWords {
    const val INCOGNITO = "Incognito"
    const val MISSING_SPACE = "a Space that’s gone"

    fun condition(rule: AirTrafficRule): String {
        val kind = LinkConditionKind.of(rule.condition)
        val text = LinkConditionKind.textOf(rule.condition)
        return when (kind) {
            LinkConditionKind.Any -> "Any link"
            LinkConditionKind.Site -> "Links on $text"
            LinkConditionKind.Pattern -> "Links matching $text"
            LinkConditionKind.Contains -> "Links containing “$text”"
            LinkConditionKind.Equals -> "Exactly $text"
        }
    }

    fun target(rule: AirTrafficRule, spaceNames: Map<String, String>): String = when {
        rule.incognito -> "Opens in $INCOGNITO"
        rule.spaceId != null -> "Opens in ${spaceNames[rule.spaceId] ?: MISSING_SPACE}"
        else -> "Opens normally"
    }

    fun placeholder(kind: LinkConditionKind): String = when (kind) {
        LinkConditionKind.Any -> ""
        LinkConditionKind.Site -> "example.com"
        LinkConditionKind.Pattern -> "*://*.example.com/*"
        LinkConditionKind.Contains -> "docs"
        LinkConditionKind.Equals -> "https://example.com/page"
    }
}

data class RuleDraft(
    val id: String?,
    val kind: LinkConditionKind,
    val text: String,
    val spaceId: String?,
    val incognito: Boolean,
    val enabled: Boolean = true,
) {
    fun rule(): AirTrafficRule = AirTrafficRule(id.orEmpty(), enabled, kind.condition(text), spaceId.takeUnless { incognito }, incognito)

    fun problem(): String? = AirTrafficRules.problem(rule())

    companion object {
        fun blank(): RuleDraft = RuleDraft(null, LinkConditionKind.Site, "", spaceId = null, incognito = true)

        fun of(rule: AirTrafficRule): RuleDraft =
            RuleDraft(rule.id, LinkConditionKind.of(rule.condition), LinkConditionKind.textOf(rule.condition), rule.spaceId, rule.incognito, rule.enabled)
    }
}

@Composable
fun AirTrafficPane(browser: Browser, onClose: () -> Unit) {
    val store = browser.airTraffic
    val rules by store.rules.collectAsState()
    val spaces by browser.store.spaces.collectAsState()
    val spaceNames = remember(spaces) { spaces.associate { it.id to it.name.ifBlank { "Untitled Space" } } }
    var draft by remember { mutableStateOf<RuleDraft?>(null) }
    BackHandler { if (draft != null) draft = null else onClose() }
    val scheme = MaterialTheme.colorScheme
    Column(Modifier.fillMaxSize().background(scheme.surface).windowInsetsPadding(WindowInsets.statusBars)) {
        Row(Modifier.fillMaxWidth().height(Bar.topAppBar).padding(horizontal = Spacing.hairline), verticalAlignment = Alignment.CenterVertically) {
            BarIconButton(ArdiaSymbols.arrowRight, "Back", onClose, flipped = true, tint = scheme.onSurface)
            Text("Air Traffic Control", Modifier.weight(1f).padding(horizontal = Spacing.tight), style = MaterialType.titleLarge, color = scheme.onSurface, maxLines = 1)
            if (!store.isFull) BarIconButton(ArdiaSymbols.plus, "Add Rule", { draft = RuleDraft.blank() })
        }
        Text(
            "Links you open from other apps follow the first rule that matches.",
            modifier = Modifier.padding(horizontal = Spacing.page, vertical = Spacing.tight),
            style = MaterialType.bodyMedium,
            color = scheme.onSurfaceVariant,
        )
        Box(Modifier.weight(1f)) {
            if (rules.isEmpty()) {
                EmptyState(ArdiaSymbols.paperplaneFill, "No Rules Yet", "Send links from chosen sites to a Space or Incognito.") {
                    FilledTonalButton(onClick = { draft = RuleDraft.blank() }) { Text("Add Rule") }
                }
            } else {
                LazyColumn(Modifier.fillMaxSize(), contentPadding = WindowInsets.navigationBars.asPaddingValues()) {
                    items(rules, key = { it.id }) { rule ->
                        RuleRow(rule, spaceNames, onEdit = { draft = RuleDraft.of(rule) }, onToggle = { store.setEnabled(rule.id, it) })
                    }
                }
            }
        }
    }
    draft?.let { current ->
        RuleEditor(
            draft = current,
            spaces = spaces,
            onChange = { draft = it },
            onSave = { if (save(store, current)) draft = null },
            onDelete = current.id?.let { id -> { store.delete(id); draft = null } },
            onDismiss = { draft = null },
        )
    }
}

private fun save(store: AirTrafficStore, draft: RuleDraft): Boolean {
    if (draft.problem() != null) return false
    val rule = draft.rule()
    return if (draft.id == null) store.add(rule.condition, rule.spaceId, rule.incognito) != null else store.update(rule)
}

@Composable
private fun RuleRow(rule: AirTrafficRule, spaceNames: Map<String, String>, onEdit: () -> Unit, onToggle: (Boolean) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Row(
        Modifier.fillMaxWidth().clickable(role = Role.Button, onClick = onEdit).padding(horizontal = Spacing.page, vertical = Spacing.small),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(Spacing.page),
    ) {
        Symbol(if (rule.incognito) ArdiaSymbols.eyes else ArdiaSymbols.squareOnSquare, tint = scheme.onSurfaceVariant)
        Column(Modifier.weight(1f)) {
            Text(AirTrafficWords.condition(rule), style = MaterialType.bodyLarge, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
            Text(AirTrafficWords.target(rule, spaceNames), style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
        }
        Switch(checked = rule.enabled, onCheckedChange = onToggle)
    }
}

@Composable
private fun RuleEditor(
    draft: RuleDraft,
    spaces: List<Space>,
    onChange: (RuleDraft) -> Unit,
    onSave: () -> Unit,
    onDelete: (() -> Unit)?,
    onDismiss: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val problem = remember(draft) { draft.problem() }
    val textProblem = problem?.takeIf { it != AirTrafficRules.TARGET_MISSING && draft.text.isNotEmpty() }
    AlertDialog(
        onDismissRequest = onDismiss,
        shape = Corners.panel,
        title = { Text(if (draft.id == null) "New Rule" else "Edit Rule", style = MaterialType.titleLarge) },
        text = {
            Column(Modifier.verticalScroll(rememberScrollState()), verticalArrangement = Arrangement.spacedBy(Spacing.small)) {
                Text("When a link matches", style = MaterialType.titleSmall, color = scheme.primary)
                ChoiceChips(LinkConditionKind.entries.map { it.label to (it == draft.kind) }) { index ->
                    onChange(draft.copy(kind = LinkConditionKind.entries[index]))
                }
                if (draft.kind.needsText) {
                    OutlinedTextField(
                        value = draft.text,
                        onValueChange = { onChange(draft.copy(text = it)) },
                        modifier = Modifier.fillMaxWidth(),
                        singleLine = true,
                        shape = Corners.field,
                        placeholder = { Text(AirTrafficWords.placeholder(draft.kind)) },
                        isError = textProblem != null,
                        supportingText = textProblem?.let { words -> { Text(words) } },
                    )
                }
                Text("Open it in", style = MaterialType.titleSmall, color = scheme.primary)
                val targets = listOf(AirTrafficWords.INCOGNITO to draft.incognito) + spaces.map { it.name.ifBlank { "Untitled Space" } to (!draft.incognito && draft.spaceId == it.id) }
                ChoiceChips(targets) { index ->
                    onChange(if (index == 0) draft.copy(incognito = true, spaceId = null) else draft.copy(incognito = false, spaceId = spaces[index - 1].id))
                }
                if (spaces.isEmpty()) Text("Turn on Sync to route links into your Spaces.", style = MaterialType.bodySmall, color = scheme.onSurfaceVariant)
            }
        },
        confirmButton = { TextButton(onClick = onSave, enabled = problem == null) { Text("Save") } },
        dismissButton = {
            Row {
                if (onDelete != null) TextButton(onClick = onDelete) { Text("Delete", color = scheme.error) }
                TextButton(onClick = onDismiss) { Text("Cancel") }
            }
        },
    )
}

@Composable
private fun ChoiceChips(options: List<Pair<String, Boolean>>, onPick: (Int) -> Unit) {
    Row(Modifier.fillMaxWidth().horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(Spacing.tight)) {
        options.forEachIndexed { index, (label, selected) ->
            FilterChip(selected = selected, onClick = { onPick(index) }, label = { Text(label, maxLines = 1) }, shape = Corners.pill)
        }
    }
}
