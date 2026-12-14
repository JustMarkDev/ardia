package com.ardia.android.ui

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.SegmentedButton
import androidx.compose.material3.SegmentedButtonDefaults
import androidx.compose.material3.SingleChoiceSegmentedButtonRow
import androidx.compose.material3.Snackbar
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableDoubleStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.toArgb
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.ardia.android.theme.ArdiaRustTheme
import com.ardia.android.theme.LocalAppDark
import com.ardia.android.theme.LocalMaterialDesign
import com.ardia.android.theme.MaterialType
import com.ardia.android.theme.ThemeChoice
import com.ardia.browser.PageZoom
import com.ardia.design.ArdiaButton
import com.ardia.design.ArdiaButtonKind
import com.ardia.design.ArdiaIconButton
import com.ardia.design.ArdiaSymbols
import com.ardia.design.BadgePalette
import com.ardia.design.ColorMath
import com.ardia.design.Corners
import com.ardia.design.LocalArdiaDarkTheme
import com.ardia.design.NeutralScale
import com.ardia.design.Radius
import com.ardia.design.SemanticColors
import com.ardia.design.Spacing
import com.ardia.design.TextRole
import kotlinx.coroutines.delay

internal object DesignGalleryWords {
    const val title = "Design System"
    const val debug = "Debug"
    const val light = "Light"
    const val dark = "Dark"
    const val materialYou = "Material You"
    const val classic = "Classic"
}

private object GalleryLayout {
    val swatch = 32.dp
    val tile = 56.dp
    val sample = 48.dp
    val bar = 12.dp
    const val SPACING_SCALE = 4f
    const val LOADING_MS = 1600L
    const val TEXT_AA = 4.5
}

@Composable
internal fun DesignSystemGallery(back: () -> Unit) {
    val appDark = LocalAppDark.current
    val appMaterial = LocalMaterialDesign.current
    var dark by rememberSaveable { mutableStateOf(appDark) }
    var material by rememberSaveable { mutableStateOf(appMaterial) }
    val choice = ThemeChoice(color = null, wallpaperColors = null, scheme = if (dark) "dark" else "light", material = material)
    ArdiaRustTheme(choice) {
        SettingsFrame(title = DesignGalleryWords.title, back = back, close = null) {
            GalleryModes(dark, material, onDark = { dark = it }, onMaterial = { material = it })
            GallerySection("Foundations")
            ColorsGroup()
            ContrastGroup()
            RadiiGroup()
            SpacingGroup()
            TypographyGroup()
            GallerySection("Components")
            ButtonsGroup()
            SwitchesGroup()
            RowsGroup()
            BadgesGroup()
            GallerySection("Patterns")
            SettingsPattern()
            PageMenuPattern()
            ToastPattern()
        }
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun GalleryModes(dark: Boolean, material: Boolean, onDark: (Boolean) -> Unit, onMaterial: (Boolean) -> Unit) {
    Column(Modifier.fillMaxWidth().padding(horizontal = Spacing.page, vertical = Spacing.tight), verticalArrangement = Arrangement.spacedBy(Spacing.tight)) {
        ModePicker(listOf(false to DesignGalleryWords.light, true to DesignGalleryWords.dark), dark, onDark)
        ModePicker(listOf(true to DesignGalleryWords.materialYou, false to DesignGalleryWords.classic), material, onMaterial)
    }
}

@OptIn(ExperimentalMaterial3Api::class)
@Composable
private fun ModePicker(options: List<Pair<Boolean, String>>, selected: Boolean, onSelect: (Boolean) -> Unit) {
    SingleChoiceSegmentedButtonRow(Modifier.fillMaxWidth()) {
        options.forEachIndexed { index, (value, label) ->
            SegmentedButton(
                selected = value == selected,
                onClick = { onSelect(value) },
                shape = SegmentedButtonDefaults.itemShape(index, options.size),
            ) { Text(label) }
        }
    }
}

@Composable
private fun GallerySection(title: String) {
    Text(
        title,
        modifier = Modifier.padding(start = Spacing.section, end = Spacing.section, top = Spacing.large).semantics { heading() },
        style = MaterialType.titleLarge,
        color = MaterialTheme.colorScheme.onSurface,
    )
}

@Composable
private fun GalleryCard(header: String, footer: String? = null, content: @Composable ColumnScope.() -> Unit) {
    SettingsGroup(header = header, footer = footer) {
        custom {
            Column(Modifier.fillMaxWidth().padding(Spacing.page), verticalArrangement = Arrangement.spacedBy(Spacing.small), content = content)
        }
    }
}

private fun Color.hex(): String = "#%08X".format(toArgb())

@Composable
private fun Swatch(color: Color, name: String, detail: String, modifier: Modifier = Modifier) {
    Row(modifier, verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Spacing.small)) {
        Box(Modifier.size(GalleryLayout.swatch).clip(Corners.tile).background(color).border(1.dp, MaterialTheme.colorScheme.outlineVariant, Corners.tile))
        Column {
            Text(name, style = MaterialType.labelLarge, color = MaterialTheme.colorScheme.onSurface)
            Text(detail, style = MaterialType.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun ColorsGroup() {
    val semantic = SemanticColors.current
    val dark = LocalArdiaDarkTheme.current
    GalleryCard("Colors", footer = "Twelve semantic roles lead. The neutral scale backs rest, hover and pressed fills.") {
        semantic.roles.chunked(2).forEach { pair ->
            Row(Modifier.fillMaxWidth()) {
                pair.forEach { (name, color) -> Swatch(color, name, color.hex(), Modifier.weight(1f)) }
            }
        }
        Text("Neutral scale", style = MaterialType.titleSmall, color = MaterialTheme.colorScheme.primary)
        NeutralScale.steps.chunked(2).forEach { pair ->
            Row(Modifier.fillMaxWidth()) {
                pair.forEach { (name, color) -> Swatch(color.resolve(dark), name, color.resolve(dark).hex(), Modifier.weight(1f)) }
                if (pair.size == 1) Box(Modifier.weight(1f))
            }
        }
    }
}

@Composable
private fun ContrastGroup() {
    val scheme = MaterialTheme.colorScheme
    val pairs = listOf(
        Triple("Primary text", scheme.onSurface, scheme.surfaceContainerHigh),
        Triple("Secondary text", scheme.onSurfaceVariant, scheme.surfaceContainerHigh),
        Triple("Field text", scheme.onSurface, scheme.surfaceContainerHighest),
        Triple("Primary action", scheme.onPrimary, scheme.primary),
        Triple("Secondary action", scheme.onSecondaryContainer, scheme.secondaryContainer),
        Triple("Destructive action", scheme.onError, scheme.error),
        Triple("Link", scheme.primary, scheme.surface),
    )
    GalleryCard("Contrast", footer = "WCAG ratio of each ink on its fill. AA body text needs 4.5:1.") {
        pairs.forEach { (name, ink, fill) ->
            val ratio = ColorMath.contrast(ink, fill)
            Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Spacing.small)) {
                Box(Modifier.width(GalleryLayout.tile * 2).height(GalleryLayout.sample).clip(Corners.tile).background(fill), contentAlignment = Alignment.Center) {
                    Text("Aa", style = MaterialType.titleMedium, color = ink)
                }
                Column(Modifier.weight(1f)) {
                    Text(name, style = MaterialType.labelLarge, color = scheme.onSurface)
                    Text(
                        "%.2f:1 %s".format(ratio, if (ratio >= GalleryLayout.TEXT_AA) "AA" else "below AA"),
                        style = MaterialType.bodySmall,
                        color = if (ratio >= GalleryLayout.TEXT_AA) scheme.onSurfaceVariant else scheme.error,
                    )
                }
            }
        }
    }
}

@Composable
private fun RadiiGroup() {
    val scheme = MaterialTheme.colorScheme
    GalleryCard("Radii", footer = "Five corner tiers. Sheets use ${Radius.sheet.value.toInt()} dp.") {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            Corners.tiers.zip(Radius.tiers).forEach { (shape, radius) ->
                Column(horizontalAlignment = Alignment.CenterHorizontally, verticalArrangement = Arrangement.spacedBy(Spacing.hairline)) {
                    Box(Modifier.size(GalleryLayout.tile).clip(shape.second).background(scheme.primaryContainer))
                    Text(shape.first, style = MaterialType.labelMedium, color = scheme.onSurface)
                    Text(dpLabel(radius.second), style = MaterialType.bodySmall, color = scheme.onSurfaceVariant)
                }
            }
        }
    }
}

private fun dpLabel(value: Dp): String = "${value.value.let { if (it % 1f == 0f) it.toInt().toString() else it.toString() }} dp"

@Composable
private fun SpacingGroup() {
    val scheme = MaterialTheme.colorScheme
    GalleryCard("Spacing") {
        Spacing.scale.forEach { step ->
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Spacing.small)) {
                Text(dpLabel(step), modifier = Modifier.width(GalleryLayout.tile), style = MaterialType.bodySmall, color = scheme.onSurfaceVariant)
                Box(Modifier.width(step * GalleryLayout.SPACING_SCALE).height(GalleryLayout.bar).clip(Corners.pill).background(scheme.primary))
            }
        }
    }
}

@Composable
private fun TypographyGroup() {
    val scheme = MaterialTheme.colorScheme
    val material = listOf(
        "Display small" to MaterialType.displaySmall,
        "Headline small" to MaterialType.headlineSmall,
        "Title large" to MaterialType.titleLarge,
        "Title medium" to MaterialType.titleMedium,
        "Body large" to MaterialType.bodyLarge,
        "Body medium" to MaterialType.bodyMedium,
        "Label large" to MaterialType.labelLarge,
        "Label small" to MaterialType.labelSmall,
    )
    GalleryCard("Typography", footer = "Text roles match the desktop scale. Material roles drive the Android app.") {
        TextRole.entries.forEach { role -> TypeSample(role.name, role.style) }
        Text("Material", style = MaterialType.titleSmall, color = scheme.primary)
        material.forEach { (name, style) -> TypeSample(name, style) }
    }
}

@Composable
private fun TypeSample(name: String, style: TextStyle) {
    Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        Text(name, modifier = Modifier.weight(1f), style = style, color = MaterialTheme.colorScheme.onSurface, maxLines = 1)
        Text("${style.fontSize.value.toInt()} sp", style = MaterialType.bodySmall, color = MaterialTheme.colorScheme.onSurfaceVariant)
    }
}

@Composable
private fun ButtonsGroup() {
    var busy by rememberSaveable { mutableStateOf(false) }
    LaunchedEffect(busy) {
        if (busy) {
            delay(GalleryLayout.LOADING_MS)
            busy = false
        }
    }
    GalleryCard("Buttons", footer = "Loading keeps the button's size and name, reports busy and ignores taps.") {
        ButtonStates("Primary") { enabled, loading -> ArdiaButton("Continue", {}, Modifier.weight(1f), ArdiaButtonKind.Primary, enabled, loading) }
        ButtonStates("Secondary") { enabled, loading -> ArdiaButton("Cancel", {}, Modifier.weight(1f), ArdiaButtonKind.Secondary, enabled, loading) }
        ButtonStates("Icon") { enabled, loading ->
            Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                Row(horizontalArrangement = Arrangement.spacedBy(Spacing.hairline)) {
                    ArdiaIconButton(ArdiaSymbols.arrowClockwise, "Reload", {}, enabled = enabled, loading = loading)
                    ArdiaIconButton(ArdiaSymbols.squareAndArrowUp, "Share", {}, filled = true, enabled = enabled, loading = loading)
                }
            }
        }
        ArdiaButton("Try Loading", { busy = true }, Modifier.fillMaxWidth(), loading = busy)
    }
}

@Composable
private fun ButtonStates(name: String, button: @Composable androidx.compose.foundation.layout.RowScope.(Boolean, Boolean) -> Unit) {
    Text(name, style = MaterialType.titleSmall, color = MaterialTheme.colorScheme.primary)
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Spacing.tight)) {
        listOf("Enabled", "Disabled", "Loading").forEach { label -> Text(label, modifier = Modifier.weight(1f), style = MaterialType.labelSmall, color = MaterialTheme.colorScheme.onSurfaceVariant) }
    }
    Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(Spacing.tight), verticalAlignment = Alignment.CenterVertically) {
        button(true, false)
        button(false, false)
        button(true, true)
    }
}

@Composable
private fun SwitchesGroup() {
    var on by rememberSaveable { mutableStateOf(true) }
    var off by rememberSaveable { mutableStateOf(false) }
    GalleryCard("Switches") {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween, verticalAlignment = Alignment.CenterVertically) {
            Switch(checked = on, onCheckedChange = { on = it })
            Switch(checked = off, onCheckedChange = { off = it })
            Switch(checked = true, onCheckedChange = null, enabled = false)
            Switch(checked = false, onCheckedChange = null, enabled = false)
        }
    }
}

@Composable
private fun RowsGroup() {
    var toggled by rememberSaveable { mutableStateOf(true) }
    var checked by rememberSaveable { mutableStateOf(0) }
    SettingsGroup(header = "Rows") {
        item { SettingsNavRow("Navigation", detail = "Opens a page") {} }
        item { SettingsNavRow("With value", value = "On", valueActs = true) {} }
        item { SettingsToggleRow("Toggle", on = toggled) { toggled = it } }
        item { SettingsCheckRow("First choice", checked = checked == 0) { checked = 0 } }
        item { SettingsCheckRow("Second choice", checked = checked == 1) { checked = 1 } }
        item { SettingsNavRow("Disabled", detail = "Unavailable", enabled = false) {} }
        item { SettingsButtonRow("Busy action", busy = true) {} }
        item { SettingsButtonRow("Destructive action", destructive = true) {} }
    }
}

@Composable
private fun BadgesGroup() {
    val symbols = listOf(
        ArdiaSymbols.magnifyingglass,
        ArdiaSymbols.gear,
        ArdiaSymbols.lockFill,
        ArdiaSymbols.squareOnSquare,
        ArdiaSymbols.starFill,
        ArdiaSymbols.pipEnter,
        ArdiaSymbols.globe,
        ArdiaSymbols.sparkles,
    )
    GalleryCard("Badges") {
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            BadgePalette.all.zip(symbols).take(4).forEach { (tone, symbol) -> SettingsIconBadge(symbol, tone.second) }
        }
        Row(Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.SpaceBetween) {
            BadgePalette.all.zip(symbols).drop(4).forEach { (tone, symbol) -> SettingsIconBadge(symbol, tone.second) }
        }
        Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(Spacing.tight)) {
            NoticeDot()
            Text("Notice dot", style = MaterialType.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

@Composable
private fun SettingsPattern() {
    var sync by rememberSaveable { mutableStateOf(true) }
    SettingsGroup(header = "Settings rows") {
        item { SettingsNavRow("General", leading = { SettingsIconBadge(ArdiaSymbols.gear, BadgePalette.blue) }, dot = true) {} }
        item { SettingsNavRow("Passwords", leading = { SettingsIconBadge(ArdiaSymbols.lockFill, BadgePalette.green) }) {} }
        item { SettingsToggleRow("Sync Tabs", on = sync, leading = { SettingsIconBadge(ArdiaSymbols.squareOnSquare, BadgePalette.amber) }) { sync = it } }
    }
}

@Composable
private fun PageMenuPattern() {
    var zoom by remember { mutableDoubleStateOf(1.0) }
    var desktop by rememberSaveable { mutableStateOf(false) }
    SettingsGroup(header = "Page Menu controls") {
        custom {
            Column(Modifier.fillMaxWidth().padding(vertical = Spacing.tight)) {
                Row(Modifier.fillMaxWidth().padding(horizontal = Spacing.page, vertical = Spacing.hairline), horizontalArrangement = Arrangement.spacedBy(Spacing.tight)) {
                    TonalAction(ArdiaSymbols.docOnDoc, "Copy Link", Modifier.weight(1f)) {}
                    TonalAction(ArdiaSymbols.squareAndArrowUp, "Share", Modifier.weight(1f)) {}
                    TonalAction(ArdiaSymbols.textMagnifyingglass, "Find", Modifier.weight(1f)) {}
                }
                MenuGroup {
                    item { ZoomRow(zoom, onOut = { zoom = PageZoom.previous(zoom) ?: zoom }, onIn = { zoom = PageZoom.next(zoom) ?: zoom }, onReset = { zoom = 1.0 }) }
                    item { MenuSwitchRow(ArdiaSymbols.laptopcomputer, "Desktop Site", desktop) { desktop = it } }
                    item { MenuRow(ArdiaSymbols.plus, "New Tab") {} }
                }
            }
        }
    }
}

@Composable
private fun ToastPattern() {
    GalleryCard("Toast") {
        Snackbar { Text("Copied URL") }
        Snackbar(action = { TextButton(onClick = {}) { Text("Undo") } }) { Text("Closed 3 Tabs") }
    }
}
