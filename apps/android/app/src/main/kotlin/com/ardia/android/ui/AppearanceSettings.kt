package com.ardia.android.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.ColorScheme
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Slider
import androidx.compose.material3.SliderDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.theme.LocalAppDark
import com.ardia.android.theme.MaterialType
import com.ardia.android.theme.ThemeChoice
import com.ardia.android.theme.accentOf
import com.ardia.android.theme.classicScheme
import com.ardia.android.theme.lookOf
import com.ardia.android.theme.LocalSyncedLook
import com.ardia.android.theme.themeAt
import com.ardia.android.theme.schemeFor
import com.ardia.android.theme.usesWallpaper
import com.ardia.design.ArdiaSymbols
import com.ardia.design.LookRgb
import com.ardia.design.ProfileLook
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.StoredTheme
import com.ardia.mobile.ThemeEdit
import com.ardia.mobile.editTheme
import com.ardia.mobile.presetTheme
import com.ardia.mobile.readTheme
import com.ardia.mobile.startingTheme
import com.ardia.mobile.withPresetTheme
import kotlin.math.atan2
import kotlin.math.cos
import kotlin.math.hypot
import kotlin.math.roundToInt
import kotlin.math.sin
import com.ardia.design.Corners

internal const val CUSTOM_CHOICE = "custom"

internal val presetColors = ProfileLook.Preset.entries.map { it.key }

private const val MAX_THEME_STOPS = 3

private val interfaceStyles = listOf("material" to "Material 3", "classic" to "Classic")

private val barTints = listOf("bar" to "Whole Bar", "plus" to "New Tab Button", "none" to "None")

private val textures = listOf("grain" to "Grain", "sand" to "Sand", "denim" to "Denim", "tweed" to "Tweed")

private val themeModes = listOf("light" to "Light", "dark" to "Dark", "auto" to "Match System")

private val schemeNames = listOf("matchMac" to "Match My Mac", "system" to "System", "light" to "Light", "dark" to "Dark")

internal object AppearanceWords {
    const val interfaceStyle = "Interface style"
    const val color = "Color"
    const val dynamicColors = "Dynamic Colors"
    const val wallpaperFooter = "Uses your device wallpaper colors."
    const val customInClassic = "Custom themes are available in Classic."
    const val custom = "Custom"
    const val editTheme = "Edit Theme"
    const val matchMyMac = "Match My Mac"
    const val glass = "Glass"
    const val clarity = "Clarity"
    const val barMatch = "Match Bar to Page"
    const val barMatchFooter = "When off, the bar stays light or dark with the app."
    const val barTint = "Bar Tint"
    const val barTintFooter = "Uses the current Space’s color for the bar or the new tab button. The start page already uses that color."
    const val tintMenu = "Tint New Tab Menu"
    const val lightOrDark = "Light or dark"
    const val schemeFooterSync = "Match My Mac follows your Mac. System follows this device."
    const val schemeFooter = "System follows this device."
    const val followingMac = "Following your Mac's theme."
    const val stopMatching = "Stop matching to edit"
}

internal data class InterfaceStyleChange(val interfaceStyle: String? = null, val materialYou: Boolean? = null)

internal fun androidInterfaceStyleChange(material: Boolean, interfaceStyle: String, choice: String): InterfaceStyleChange? {
    if (choice == "material") return if (material) null else InterfaceStyleChange(materialYou = true)
    if (!material && interfaceStyle == "classic") return null
    return InterfaceStyleChange(interfaceStyle = if (interfaceStyle == "classic") null else "classic", materialYou = if (material) false else null)
}

internal enum class GlassClarityOffer { Adjustable, Reduced, Hidden }

internal fun glassClarityOffer(material: Boolean, interfaceStyle: String, reduceTransparency: Boolean): GlassClarityOffer = when {
    material || interfaceStyle != "glass" -> GlassClarityOffer.Hidden
    reduceTransparency -> GlassClarityOffer.Reduced
    else -> GlassClarityOffer.Adjustable
}

internal fun offeredScheme(choice: String, offersSync: Boolean): String = if (offersSync || choice != "matchMac") choice else "system"

private fun materialPresetFor(color: String?): String = color?.takeIf { it in presetColors } ?: "plum"

internal fun selectedSwatch(choice: ThemeChoice, look: ProfileLook, editedPresets: Set<String>): String? = when {
    choice.material -> materialPresetFor(choice.color)
    choice.color != null -> choice.color
    else -> look.preset?.key?.takeIf { it !in editedPresets }
}

internal fun stopMatchingMac(browser: Browser, look: ProfileLook, macTheme: StoredTheme?) {
    if (macTheme != null) browser.store.setText(SettingKey.CUSTOM_THEME, macTheme.json)
    browser.store.setText(SettingKey.COLOR, if (macTheme != null) CUSTOM_CHOICE else look.preset?.key ?: "plum")
}

internal fun editedChoice(color: String?, look: ProfileLook): String = color ?: look.preset?.key ?: CUSTOM_CHOICE

private fun swatchHex(look: ProfileLook): String = look.swatchColor.let { LookRgb(it.red.toDouble(), it.green.toDouble(), it.blue.toDouble()).hexString }

private fun paletteOf(theme: StoredTheme, dark: Boolean): List<Color> =
    ((if (dark) theme.darkPalette else null) ?: theme.palette).mapNotNull { LookRgb.parse(it)?.color }.let { if (it.size == 1) it + it else it }

private val rainbow = listOf(0.0, 0.17, 0.33, 0.5, 0.67, 0.83).map { LookRgb.fromHsl(it, 0.75, 0.6).color }

@Composable
internal fun AppearancePreviewCard(choice: ThemeChoice, interfaceStyle: String, clarity: Double) {
    val dark = LocalAppDark.current
    val synced = LocalSyncedLook.current
    val own = remember(choice, synced, dark) { choice.themeAt(dark, synced) }
    val look = remember(choice, own, synced) { lookOf(choice, own, synced) }
    val scheme = MaterialTheme.colorScheme
    val pageDark = dark
    val pageColor = if (pageDark) scheme.surfaceContainerLowest else scheme.surface
    val ink = if (pageDark) scheme.onSurface else scheme.onSurface
    val swatch = look.swatchColor
    val barDark = if (choice.barMatchesPage) pageDark else dark
    val isGlass = !choice.material && interfaceStyle == "glass"
    val barFill = when {
        choice.material -> scheme.surfaceContainerHigh
        isGlass -> androidx.compose.ui.graphics.lerp(
            if (barDark) Color.Black.copy(alpha = 0.45f) else Color.White.copy(alpha = 0.65f),
            swatch.copy(alpha = 0.35f),
            (1f - clarity.toFloat()).coerceIn(0f, 1f) * 0.5f,
        )
        else -> if (barDark) scheme.surfaceContainerHighest else scheme.surfaceContainerLow
    }
    val barInk = if (choice.material) scheme.onSurface else if (barDark) Color.White else Color.Black
    Column(
        Modifier
            .fillMaxWidth()
            .settingsMargins()
            .padding(top = 8.dp)
            .height(142.dp)
            .clip(Corners.field)
            .border(0.5.dp, scheme.outlineVariant.copy(alpha = 0.5f), Corners.field),
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .weight(1f)
                .background(pageColor)
                .padding(12.dp),
            verticalArrangement = Arrangement.spacedBy(7.dp),
        ) {
            Box(Modifier.fillMaxWidth(0.52f).height(9.dp).clip(CircleShape).background(ink.copy(alpha = 0.72f)))
            Box(Modifier.fillMaxWidth().height(0.5.dp).background(ink.copy(alpha = 0.14f)))
            Box(Modifier.fillMaxWidth(0.84f).height(6.dp).clip(CircleShape).background(ink.copy(alpha = 0.16f)))
            Box(Modifier.fillMaxWidth(0.9f).height(6.dp).clip(CircleShape).background(swatch.copy(alpha = 0.48f)))
            Box(Modifier.fillMaxWidth(0.65f).height(6.dp).clip(CircleShape).background(ink.copy(alpha = 0.16f)))
        }
        Row(
            Modifier
                .fillMaxWidth()
                .height(50.dp)
                .background(if (choice.material) scheme.surfaceContainer else swatch)
                .padding(horizontal = 10.dp, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(6.dp),
        ) {
            Box(
                Modifier.size(32.dp).clip(CircleShape).background(barFill),
                contentAlignment = Alignment.Center,
            ) {
                Symbol(ArdiaSymbols.chevronLeft, size = 14.dp, tint = barInk)
            }
            Row(
                Modifier
                    .weight(1f)
                    .height(32.dp)
                    .clip(CircleShape)
                    .background(barFill)
                    .padding(horizontal = 10.dp),
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(5.dp),
            ) {
                Symbol(ArdiaSymbols.lockFill, size = 11.dp, tint = barInk.copy(alpha = 0.8f))
                Text("ardia.dev", modifier = Modifier.weight(1f), style = MaterialType.bodySmall, color = barInk, maxLines = 1)
                Symbol(ArdiaSymbols.ellipsis, size = 12.dp, tint = barInk.copy(alpha = 0.8f))
            }
            Box(
                Modifier.size(32.dp).clip(CircleShape).background(barFill),
                contentAlignment = Alignment.Center,
            ) {
                Symbol(ArdiaSymbols.plus, size = 14.dp, tint = barInk)
            }
        }
    }
}

@Composable
internal fun InterfaceStyleGroup(browser: Browser, choice: ThemeChoice, interfaceStyle: String) {
    val selected = if (choice.material) "material" else "classic"
    SettingsGroup(header = AppearanceWords.interfaceStyle) {
        custom {
            Row(
                Modifier.fillMaxWidth().padding(start = 16.dp, end = 16.dp, top = 16.dp, bottom = 12.dp).selectableGroup().semantics { contentDescription = AppearanceWords.interfaceStyle },
                horizontalArrangement = Arrangement.spacedBy(10.dp),
            ) {
                interfaceStyles.forEach { (id, label) ->
                    InterfaceSpecimen(id, label, choice, selected == id, Modifier.weight(1f)) {
                        val next = androidInterfaceStyleChange(choice.material, interfaceStyle, id) ?: return@InterfaceSpecimen
                        next.interfaceStyle?.let { browser.store.setText(SettingKey.INTERFACE_STYLE, it) }
                        next.materialYou?.let { browser.store.setFlag(SettingKey.MATERIAL_YOU, it) }
                    }
                }
            }
        }
    }
}

@Composable
private fun InterfaceSpecimen(id: String, label: String, choice: ThemeChoice, selected: Boolean, modifier: Modifier, onClick: () -> Unit) {
    val uiScheme = MaterialTheme.colorScheme
    val context = LocalContext.current
    val dark = LocalAppDark.current
    val requested = choice.copy(material = id == "material")
    val synced = LocalSyncedLook.current
    val own = remember(requested, synced, dark) { requested.themeAt(dark, synced) }
    val look = remember(requested, own, synced) { lookOf(requested, own, synced) }
    val scheme = if (requested.material) schemeFor(context, requested, dark) else classicScheme(accentOf(own, look, dark), look, dark)
    val accent = if (requested.material) scheme.primary else look.swatchColor
    Column(
        modifier.selectable(selected, role = Role.RadioButton, onClick = onClick).semantics { contentDescription = label },
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(6.dp),
    ) {
        Box(
            Modifier
                .fillMaxWidth()
                .border(2.dp, if (selected) uiScheme.primary else Color.Transparent, Corners.field)
                .padding(3.dp),
        ) {
            StyleThumb(id = id, scheme = scheme, swatch = accent)
        }
        Text(
            label,
            style = if (selected) MaterialType.bodySmall.copy(fontWeight = FontWeight.SemiBold) else MaterialType.bodySmall,
            color = if (selected) uiScheme.onSurface else uiScheme.onSurfaceVariant,
            maxLines = 1,
        )
        Box(
            Modifier
                .size(20.dp)
                .clip(CircleShape)
                .then(
                    if (selected) Modifier.background(uiScheme.primary) else Modifier.border(1.5.dp, uiScheme.outlineVariant, CircleShape),
                ),
            contentAlignment = Alignment.Center,
        ) {
            if (selected) Symbol(ArdiaSymbols.checkmark, size = 12.dp, tint = uiScheme.onPrimary)
        }
    }
}

@Composable
private fun StyleThumb(id: String, scheme: ColorScheme, swatch: Color) {
    val barFill = when (id) {
        "material" -> scheme.surfaceContainerHighest
        "glass" -> androidx.compose.ui.graphics.lerp(swatch, Color.Black, 0.35f)
        else -> scheme.surfaceContainerHigh
    }
    val pageSurface = MaterialTheme.colorScheme.surfaceContainerLowest
    val pageInk = MaterialTheme.colorScheme.onSurface
    Column(
        Modifier
            .fillMaxWidth()
            .height(68.dp)
            .clip(Corners.control)
            .border(0.5.dp, MaterialTheme.colorScheme.outlineVariant.copy(alpha = 0.5f), Corners.control),
    ) {
        Column(
            Modifier
                .fillMaxWidth()
                .weight(1f)
                .background(pageSurface)
                .padding(7.dp),
            verticalArrangement = Arrangement.spacedBy(4.dp),
        ) {
            Box(Modifier.fillMaxWidth(0.58f).height(4.dp).clip(CircleShape).background(pageInk.copy(alpha = 0.7f)))
            Box(Modifier.fillMaxWidth(0.82f).height(4.dp).clip(CircleShape).background(swatch.copy(alpha = 0.55f)))
            Box(Modifier.fillMaxWidth(0.65f).height(4.dp).clip(CircleShape).background(pageInk.copy(alpha = 0.25f)))
        }
        Box(
            Modifier
                .fillMaxWidth()
                .height(22.dp)
                .background(if (id == "material") scheme.surfaceContainer else swatch)
                .padding(horizontal = 5.dp, vertical = 4.dp),
        ) {
            Box(Modifier.fillMaxWidth().height(14.dp).clip(CircleShape).background(barFill))
        }
    }
}

@Composable
internal fun ColorGroup(browser: Browser, choice: ThemeChoice, syncEnabled: Boolean, open: (SettingsPane) -> Unit) {
    val dark = LocalAppDark.current
    val wallpaper = choice.material && choice.usesWallpaper()
    val customAvailable = !choice.material
    val synced = LocalSyncedLook.current
    val own = remember(choice, synced, dark) { choice.themeAt(dark, synced) }
    val look = remember(choice, own, synced) { lookOf(choice, own, synced) }
    val edited = remember(choice.presetThemes, dark) { presetColors.associateWith { presetTheme(choice.presetThemes, it, dark) }.filterValues { it != null }.mapValues { it.value!! } }
    val saved = remember(choice.customTheme, dark) { choice.customTheme?.let { readTheme(it, dark) } }
    val selected = selectedSwatch(choice, look, edited.keys)
    val editedPreset = choice.color?.takeIf { !choice.material && it in edited }
    val footer = when {
        wallpaper -> AppearanceWords.wallpaperFooter
        choice.material -> AppearanceWords.customInClassic
        else -> null
    }
    SettingsGroup(header = AppearanceWords.color, footer = footer) {
        if (choice.material) {
            item { SettingsToggleRow(AppearanceWords.dynamicColors, wallpaper) { browser.store.setFlag(SettingKey.DYNAMIC_COLORS, it) } }
        }
        if (!wallpaper) {
            val items = presetColors + if (customAvailable) listOf(CUSTOM_CHOICE) else emptyList()
            val rows = if (choice.material) listOf(items) else items.chunked(5)
            custom {
                Column(Modifier.fillMaxWidth().padding(horizontal = 11.dp, vertical = 10.dp).selectableGroup()) {
                    rows.forEach { row ->
                        Row(Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
                            row.forEach { key ->
                                Box(Modifier.weight(1f), contentAlignment = Alignment.Center) {
                                    SwatchFor(browser, choice, key, selected == key, if (choice.material) null else edited[key], saved, look, own, dark)
                                }
                            }
                        }
                    }
                }
            }
            if (customAvailable) {
                item { SettingsNavRow(AppearanceWords.editTheme) { open(SettingsPane.Theme) } }
            }
            if (editedPreset != null) {
                val name = ProfileLook.Preset.fromKey(editedPreset)?.key?.replaceFirstChar { it.uppercase() } ?: editedPreset
                item {
                    SettingsNavRow("Reset to $name") {
                        withPresetTheme(choice.presetThemes, editedPreset, null)?.let { browser.store.setText(SettingKey.PRESET_THEMES, it) }
                    }
                }
            }
        }
        if (syncEnabled) {
            item {
                SettingsToggleRow(AppearanceWords.matchMyMac, choice.color == null) { on ->
                    if (on) browser.store.set(SettingKey.COLOR, SettingValue.Unset) else stopMatchingMac(browser, look, own)
                }
            }
        }
    }
}

@Composable
private fun SwatchFor(browser: Browser, choice: ThemeChoice, key: String, selected: Boolean, edits: StoredTheme?, saved: StoredTheme?, look: ProfileLook, own: StoredTheme?, dark: Boolean) {
    if (key == CUSTOM_CHOICE) {
        val colors = saved?.let { paletteOf(it, dark) } ?: rainbow
        val ring = saved?.accent?.let { LookRgb.parse(it)?.color } ?: MaterialTheme.colorScheme.outline
        ThemeSwatch(Brush.linearGradient(colors), ring, AppearanceWords.custom, selected) {
            if (choice.color == CUSTOM_CHOICE && choice.customTheme != null) return@ThemeSwatch
            val start = choice.customTheme ?: own?.json ?: startingTheme(swatchHex(look), dark)?.json
            start?.let { browser.store.setText(SettingKey.CUSTOM_THEME, it) }
            browser.store.setText(SettingKey.COLOR, CUSTOM_CHOICE)
        }
        return
    }
    val preset = ProfileLook.Preset.fromKey(key) ?: return
    val swatch = ProfileLook.of(preset).swatchColor
    val name = key.replaceFirstChar { it.uppercase() }
    val brush = edits?.let { Brush.linearGradient(paletteOf(it, dark)) } ?: Brush.linearGradient(listOf(swatch, swatch))
    val ring = edits?.accent?.let { LookRgb.parse(it)?.color } ?: swatch
    ThemeSwatch(brush, ring, if (edits != null) "$name, edited" else name, selected) {
        browser.store.setText(SettingKey.COLOR, key)
        if (choice.material) browser.store.setFlag(SettingKey.DYNAMIC_COLORS, false)
    }
}

@Composable
private fun ThemeSwatch(fill: Brush, ring: Color, name: String, selected: Boolean, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val outer = SettingsLayout.swatch + (SettingsLayout.swatchRing + SettingsLayout.swatchGap) * 2
    Box(
        Modifier
            .size(maxOf(outer, 44.dp))
            .selectable(selected, role = Role.RadioButton, onClick = onClick)
            .semantics { contentDescription = name },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(outer).then(if (selected) Modifier.border(SettingsLayout.swatchRing, ring, CircleShape) else Modifier), contentAlignment = Alignment.Center) {
            Box(Modifier.size(SettingsLayout.swatch).clip(CircleShape).background(fill).border(1.dp, scheme.outlineVariant, CircleShape))
        }
    }
}

@Composable
internal fun GlassGroup(browser: Browser, clarity: Double, reduced: Boolean) {
    SettingsGroup(header = AppearanceWords.glass) {
        custom {
            var shown by remember(clarity) { mutableStateOf(clarity.toFloat()) }
            ThemeSliderRow(AppearanceWords.clarity, shown, glassClarityText(shown), enabled = !reduced, ends = "Frosted" to "Clear", onChange = { shown = it }) {
                browser.store.setNumber(SettingKey.GLASS_CLARITY, shown.toDouble())
            }
        }
    }
}

internal fun glassClarityText(clarity: Float): String {
    val percent = (clarity * 100).roundToInt()
    return when {
        percent <= 0 -> "Frosted"
        percent >= 100 -> "Clear"
        percent == 50 -> "Standard"
        else -> "$percent%"
    }
}

@Composable
internal fun BarGroups(browser: Browser, choice: ThemeChoice) {
    SettingsGroup(footer = AppearanceWords.barMatchFooter) {
        item { SettingsToggleRow(AppearanceWords.barMatch, choice.barMatchesPage) { browser.store.setFlag(SettingKey.BAR_MATCHES_PAGE, it) } }
    }
    SettingsGroup(footer = AppearanceWords.barTintFooter) {
        item { SettingsPickerRow(AppearanceWords.barTint, barTints, choice.barTint) { browser.store.setText(SettingKey.BAR_TINT, it) } }
        item { SettingsToggleRow(AppearanceWords.tintMenu, choice.tintsNewTabMenu) { browser.store.setFlag(SettingKey.TINT_NEW_TAB_MENU, it) } }
    }
}

@Composable
internal fun SchemeGroup(browser: Browser, choice: ThemeChoice, offersSync: Boolean) {
    val scheme = offeredScheme(choice.scheme, offersSync)
    val shown = if (offersSync) schemeNames else schemeNames.filter { it.first != "matchMac" }
    SettingsGroup(footer = if (offersSync) AppearanceWords.schemeFooterSync else AppearanceWords.schemeFooter) {
        item {
            SettingsPickerRow(
                AppearanceWords.lightOrDark,
                shown,
                scheme,
                leading = { SettingsIconBadge(ArdiaSymbols.circleLefthalfFilled, SettingsBadgeTints.peach) },
            ) { browser.store.setText(SettingKey.SCHEME_CHOICE, it) }
        }
    }
}

@Composable
private fun ThemeSliderRow(
    title: String,
    value: Float,
    valueText: String,
    enabled: Boolean = true,
    ends: Pair<String, String>? = null,
    onChange: (Float) -> Unit,
    onSettle: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    Column(Modifier.fillMaxWidth().padding(horizontal = SettingsLayout.rowInset, vertical = 8.dp).alpha(if (enabled) 1f else 0.38f)) {
        Row(Modifier.fillMaxWidth()) {
            Text(title, Modifier.weight(1f), style = MaterialType.bodyLarge, color = scheme.onSurface)
            Text(valueText, style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
        }
        Slider(
            value = value,
            onValueChange = onChange,
            onValueChangeFinished = onSettle,
            enabled = enabled,
            modifier = Modifier.semantics { contentDescription = title; stateDescription = valueText },
            colors = SliderDefaults.colors(thumbColor = scheme.primary, activeTrackColor = scheme.primary),
        )
        if (ends != null) {
            Row(Modifier.fillMaxWidth()) {
                Text(ends.first, Modifier.weight(1f), style = MaterialType.bodySmall, color = scheme.onSurfaceVariant)
                Text(ends.second, style = MaterialType.bodySmall, color = scheme.onSurfaceVariant)
            }
        }
    }
}

private fun percentage(value: Double) = "${(value * 100).roundToInt()}%"

@Composable
internal fun ThemePane(browser: Browser, choice: ThemeChoice, syncEnabled: Boolean) {
    val scheme = MaterialTheme.colorScheme
    val dark = LocalAppDark.current
    val synced = LocalSyncedLook.current
    val own = remember(choice, synced, dark) { choice.themeAt(dark, synced) }
    val look = remember(choice, own, synced) { lookOf(choice, own, synced) }
    val locked = syncEnabled && choice.color == null
    val target = if (locked) null else editedChoice(choice.color, look)
    val starting = remember(look, dark) { startingTheme(swatchHex(look), dark) }
    val stored = own ?: starting ?: return
    var draft by remember(stored.json, dark) { mutableStateOf<StoredTheme?>(null) }
    val theme = draft ?: stored
    var selected by remember { mutableIntStateOf(0) }
    val index = selected.coerceIn(0, (theme.stops.size - 1).coerceAtLeast(0))
    val commit: (StoredTheme) -> Unit = { next ->
        draft = next
        if (target == CUSTOM_CHOICE) {
            browser.store.setText(SettingKey.CUSTOM_THEME, next.json)
        } else if (target != null) {
            withPresetTheme(choice.presetThemes, target, next.json)?.let { browser.store.setText(SettingKey.PRESET_THEMES, it) }
        }
        if (target != null && choice.color != target) browser.store.setText(SettingKey.COLOR, target)
    }
    val live: (ThemeEdit) -> Unit = { edit -> if (!locked) editTheme(theme.json, edit, dark)?.let { draft = it } }
    val settle: (ThemeEdit) -> Unit = { edit -> if (!locked) editTheme(theme.json, edit, dark)?.let(commit) }
    val settleDraft: () -> Unit = { draft?.let(commit) }
    SettingsGroup(header = "Preview", footer = if (locked) AppearanceWords.followingMac else null) {
        custom { ThemePreview(theme) }
    }
    if (locked) {
        SettingsGroup {
            item {
                SettingsButtonRow(AppearanceWords.stopMatching) {
                    if (own != null && choice.customTheme != null) browser.store.setText(SettingKey.COLOR, CUSTOM_CHOICE) else stopMatchingMac(browser, look, own)
                }
            }
        }
    }
    Column(Modifier.alpha(if (locked) 0.38f else 1f)) {
        val editsDark = theme.editsDark
        SettingsGroup(header = "Colors", footer = editsDark?.let { "Separate light and dark looks. Editing keeps the ${if (it) "dark" else "light"} one." }) {
            custom {
                Column(Modifier.fillMaxWidth().padding(horizontal = SettingsLayout.rowInset, vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    ColorPad(theme, index, enabled = !locked, onSelect = { selected = it }, onMove = { x, y -> live(ThemeEdit.StopAt(index.toUInt(), x, y)) }, onSettle = settleDraft)
                    Text("Brightness", style = MaterialType.bodyLarge, color = scheme.onSurface)
                    LightnessBar(theme, index, enabled = !locked, onChange = { live(ThemeEdit.StopLightness(index.toUInt(), it)) }, onSettle = settleDraft)
                    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        Text("${theme.stops.size} of $MAX_THEME_STOPS colors", Modifier.weight(1f), style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
                        Stepper(ArdiaSymbols.minus, "Remove Color", !locked && theme.stops.size > 1) {
                            settle(ThemeEdit.RemoveStop(index.toUInt()))
                            selected = (index - 1).coerceAtLeast(0)
                        }
                        Stepper(ArdiaSymbols.plus, "Add Color", !locked && theme.stops.size < MAX_THEME_STOPS) {
                            settle(ThemeEdit.AddStop)
                            selected = theme.stops.size
                        }
                    }
                }
            }
            custom {
                Row(
                    Modifier.fillMaxWidth().padding(horizontal = SettingsLayout.rowInset, vertical = 8.dp),
                    verticalAlignment = Alignment.CenterVertically,
                    horizontalArrangement = Arrangement.spacedBy(12.dp),
                ) {
                    Text("Direction", Modifier.weight(1f), style = MaterialType.bodyLarge, color = scheme.onSurface)
                    Text("${theme.angle.roundToInt()}°", style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
                    DirectionDial(theme.angle, enabled = !locked, onTurn = { live(ThemeEdit.Angle(it)) }, onSettle = settleDraft)
                }
            }
        }
        SettingsGroup(header = "Effects") {
            custom {
                var intensity by remember(theme.intensity) { mutableStateOf(theme.intensity.toFloat()) }
                ThemeSliderRow("Intensity", intensity, percentage(intensity.toDouble()), !locked, onChange = { intensity = it; live(ThemeEdit.Intensity(it.toDouble())) }, onSettle = settleDraft)
            }
            custom {
                var blur by remember(theme.translucency) { mutableStateOf(theme.translucency.toFloat()) }
                ThemeSliderRow("Pass-Through Blur", blur, percentage(blur.toDouble()), !locked, onChange = { blur = it; live(ThemeEdit.Translucency(it.toDouble())) }, onSettle = settleDraft)
            }
            custom {
                var grain by remember(theme.grain) { mutableStateOf(theme.grain.toFloat()) }
                ThemeSliderRow("Noise", grain, percentage(grain.toDouble()), !locked, onChange = { grain = it; live(ThemeEdit.Grain(it.toDouble())) }, onSettle = settleDraft)
            }
            item { SettingsPickerRow("Texture", textures, theme.texture) { settle(ThemeEdit.Texture(it)) } }
        }
        SettingsGroup(header = "Appearance", footer = if (theme.keptReadable) "Kept ${if (dark) "dark" else "light"} so text stays readable." else null) {
            item { SettingsPickerRow("Mode", themeModes, theme.mode) { settle(ThemeEdit.Mode(it)) } }
        }
    }
}

@Composable
private fun ThemePreview(theme: StoredTheme) {
    ThemeDrawingBackdrop(theme, Modifier.fillMaxWidth().padding(12.dp).height(120.dp).clip(Corners.tile))
}

@Composable
private fun ColorPad(theme: StoredTheme, index: Int, enabled: Boolean, onSelect: (Int) -> Unit, onMove: (Double, Double) -> Unit, onSettle: () -> Unit) {
    val stops = theme.stops
    val lightness = stops.getOrNull(index)?.lightness ?: 0.5
    val hues = remember(lightness) { (0..12).map { LookRgb.fromHsl((it % 12) / 12.0, 1.0, lightness).color } }
    val grey = LookRgb.fromHsl(0.0, 0.0, lightness).color
    val currentStops by rememberUpdatedState(stops)
    val currentIndex by rememberUpdatedState(index)
    BoxWithConstraints(Modifier.fillMaxWidth().aspectRatio(1f).semantics { contentDescription = "Color Pad" }) {
        val side = with(LocalDensity.current) { maxWidth.toPx() }
        fun unit(offset: Offset) = (offset.x / side).toDouble().coerceIn(0.0, 1.0) to (offset.y / side).toDouble().coerceIn(0.0, 1.0)
        fun nearest(offset: Offset): Int {
            val (x, y) = unit(offset)
            return currentStops.indices.minByOrNull { hypot(currentStops[it].x - x, currentStops[it].y - y) } ?: 0
        }
        Canvas(
            Modifier
                .matchParentSize()
                .then(
                    if (!enabled) Modifier else Modifier
                        .pointerInput(Unit) { detectTapGestures { onSelect(nearest(it)) } }
                        .pointerInput(Unit) {
                            detectDragGestures(
                                onDragStart = { onSelect(nearest(it)) },
                                onDragEnd = onSettle,
                                onDragCancel = onSettle,
                            ) { change, _ ->
                                change.consume()
                                val (x, y) = unit(change.position)
                                if (currentStops.isNotEmpty()) onMove(x, y)
                            }
                        },
                ),
        ) {
            val radius = size.minDimension / 2
            drawCircle(Brush.sweepGradient(hues, center), radius)
            drawCircle(Brush.radialGradient(listOf(grey, grey.copy(alpha = 0f)), center, radius), radius)
            stops.forEachIndexed { at, stop ->
                val point = Offset((stop.x * size.width).toFloat(), (stop.y * size.height).toFloat())
                val fill = LookRgb.parse(stop.hex)?.color ?: Color.Gray
                drawCircle(Color.White, if (at == index) 15.dp.toPx() else 12.dp.toPx(), point)
                drawCircle(fill, if (at == index) 12.dp.toPx() else 10.dp.toPx(), point)
                if (at == index) drawCircle(Color.Black.copy(alpha = 0.25f), 15.dp.toPx(), point, style = Stroke(1.dp.toPx()))
            }
        }
    }
}

@Composable
private fun LightnessBar(theme: StoredTheme, index: Int, enabled: Boolean, onChange: (Double) -> Unit, onSettle: () -> Unit) {
    val stop = theme.stops.getOrNull(index) ?: return
    val hsl = LookRgb.parse(stop.hex)?.hsl ?: return
    val steps = (0..6).map { LookRgb.fromHsl(hsl.hue, hsl.saturation, it / 6.0).color }
    var shown by remember(stop.lightness) { mutableStateOf(stop.lightness.toFloat()) }
    Box(Modifier.fillMaxWidth().height(36.dp), contentAlignment = Alignment.Center) {
        Box(Modifier.fillMaxWidth().height(24.dp).clip(Corners.tile).background(Brush.horizontalGradient(steps)))
        Slider(
            value = shown,
            onValueChange = {
                shown = it
                onChange(it.toDouble())
            },
            onValueChangeFinished = onSettle,
            enabled = enabled,
            modifier = Modifier.fillMaxWidth().semantics { contentDescription = "Brightness"; stateDescription = percentage(shown.toDouble()) },
            colors = SliderDefaults.colors(
                thumbColor = Color.White,
                activeTrackColor = Color.Transparent,
                inactiveTrackColor = Color.Transparent,
                disabledActiveTrackColor = Color.Transparent,
                disabledInactiveTrackColor = Color.Transparent,
            ),
        )
    }
}

@Composable
private fun DirectionDial(angle: Double, enabled: Boolean, onTurn: (Double) -> Unit, onSettle: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Canvas(
        Modifier
            .size(44.dp)
            .semantics { contentDescription = "Direction"; stateDescription = "${angle.roundToInt()}°" }
            .then(
                if (!enabled) Modifier else Modifier.pointerInput(Unit) {
                    detectDragGestures(onDragEnd = onSettle, onDragCancel = onSettle) { change, _ ->
                        change.consume()
                        val dx = change.position.x - size.width / 2f
                        val dy = change.position.y - size.height / 2f
                        val degrees = (Math.toDegrees(atan2(dx.toDouble(), -dy.toDouble())) + 360) % 360
                        onTurn(degrees.roundToInt().toDouble())
                    }
                },
            ),
    ) {
        val radius = size.minDimension / 2 - 1.dp.toPx()
        drawCircle(scheme.outlineVariant, radius, style = Stroke(1.5.dp.toPx()))
        val radians = Math.toRadians(angle)
        val tip = Offset(center.x + (sin(radians) * radius * 0.7).toFloat(), center.y - (cos(radians) * radius * 0.7).toFloat())
        drawLine(scheme.primary, center, tip, 2.dp.toPx())
        drawCircle(scheme.primary, 3.dp.toPx(), tip)
    }
}

@Composable
private fun Stepper(vector: androidx.compose.ui.graphics.vector.ImageVector, label: String, enabled: Boolean, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Box(
        Modifier
            .size(44.dp)
            .clip(CircleShape)
            .selectable(false, enabled = enabled, role = Role.Button, onClick = onClick)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(30.dp).clip(CircleShape).background(scheme.outlineVariant), contentAlignment = Alignment.Center) {
            Symbol(vector, size = 14.dp, tint = if (enabled) scheme.primary else scheme.onSurfaceVariant)
        }
    }
}
