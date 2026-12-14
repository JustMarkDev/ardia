package com.ardia.android.ui

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.animateDpAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.interaction.MutableInteractionSource
import androidx.compose.foundation.interaction.collectIsPressedAsState
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.RowScope
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.toggleable
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.ardia.android.theme.LocalAppDark
import com.ardia.design.ArdiaSymbols

@Immutable
internal data class SettingsInk(
    val background: Color,
    val cell: Color,
    val label: Color,
    val secondary: Color,
    val tertiary: Color,
    val separator: Color,
    val accent: Color,
    val barTint: Color,
    val barFill: Color,
    val barRim: Color,
    val barGlyph: Color,
    val pressed: Color,
    val switchOn: Color,
    val switchOff: Color,
    val destructive: Color,
    val warning: Color,
) {
    companion object {
        val light = SettingsInk(
            background = Color(0xFFF2F2F7),
            cell = Color(0xFFFFFFFF),
            label = Color(0xFF000000),
            secondary = Color(0x993C3C43),
            tertiary = Color(0x4D3C3C43),
            separator = Color(0x4A3C3C43),
            accent = Color(0xFF007AFF),
            barTint = Color(0xFF0088FF),
            barFill = Color(0xFFF3F3F8),
            barRim = Color(0x5C3C3C43),
            barGlyph = Color(0xFF000000),
            pressed = Color(0x0F000000),
            switchOn = Color(0xFF34C759),
            switchOff = Color(0x29787880),
            destructive = Color(0xFFFF3B30),
            warning = Color(0xFFC93400),
        )
        val dark = SettingsInk(
            background = Color(0xFF1C1C1E),
            cell = Color(0xFF2C2C2E),
            label = Color(0xFFFFFFFF),
            secondary = Color(0x99EBEBF5),
            tertiary = Color(0x4DEBEBF5),
            separator = Color(0x99545458),
            accent = Color(0xFF0A84FF),
            barTint = Color(0xFF0091FF),
            barFill = Color(0xFF3A3A3C),
            barRim = Color(0x99000000),
            barGlyph = Color(0xFFFFFFFF),
            pressed = Color(0x1AFFFFFF),
            switchOn = Color(0xFF30D158),
            switchOff = Color(0x52787880),
            destructive = Color(0xFFFF453A),
            warning = Color(0xFFFF9F0A),
        )
    }
}

internal val LocalSettingsInk = staticCompositionLocalOf { SettingsInk.light }

internal object SettingsTint {
    val neutral = Color(0xFF86888D)
    val sync = Color(0xFF458AFF)
    val blue = Color(0xFF458AFF)
    val nightShade = Color(0xFF5856D6)
    val green = Color(0xFF3EA82E)
    val orange = Color(0xFFFF901A)
    val purple = Color(0xFFB059EE)
    val bottomBar = Color(0xFF30B0C7)
    val swipe = Color(0xFF458AFF)
}

internal object SettingsType {
    val title = TextStyle(fontSize = 28.sp, lineHeight = 34.sp, fontWeight = FontWeight.Bold)
    val title3 = TextStyle(fontSize = 20.sp, lineHeight = 25.sp, fontWeight = FontWeight.SemiBold)
    val body = TextStyle(fontSize = 17.sp, lineHeight = 22.sp)
    val bodyStrong = body.copy(fontWeight = FontWeight.SemiBold)
    val subheadline = TextStyle(fontSize = 15.sp, lineHeight = 20.sp)
    val footnote = TextStyle(fontSize = 13.sp, lineHeight = 18.sp)
}

internal object SettingsLayout {
    val groupRadius = 22.dp
    val rowMinHeight = 50.dp
    val rowInset = 16.dp
    val labelGap = 16.dp
    val tile = 29.dp
    val heroTile = 56.dp
    val syncTile = 56.dp
    val barTop = 16.dp
    val barSide = 16.dp
    val barControl = 44.dp
    val barGlyph = 20.dp
    val titleWidth = 240.dp
    val firstGroupGap = 22.dp
    val groupGap = 24.dp
    val chevron = 14.dp
    val checkmark = 18.dp
    val swatch = 26.dp
    val swatchRing = 2.dp
    val swatchGap = 3.dp
}

@Composable
internal fun ProvideSettingsInk(content: @Composable () -> Unit) {
    CompositionLocalProvider(LocalSettingsInk provides if (LocalAppDark.current) SettingsInk.dark else SettingsInk.light, content = content)
}

@Composable
internal fun SettingsFrame(title: String, back: (() -> Unit)?, done: (() -> Unit)?, content: @Composable ColumnScope.() -> Unit) {
    val ink = LocalSettingsInk.current
    Column(Modifier.fillMaxSize().background(ink.background)) {
        Box(
            Modifier
                .fillMaxWidth()
                .windowInsetsPadding(WindowInsets.statusBars)
                .padding(start = SettingsLayout.barSide, end = SettingsLayout.barSide, top = SettingsLayout.barTop)
                .height(SettingsLayout.barControl),
        ) {
            if (back != null) BackCircle(back, Modifier.align(Alignment.CenterStart))
            Text(
                title,
                modifier = Modifier.align(Alignment.Center).widthIn(max = SettingsLayout.titleWidth).semantics { heading() },
                style = SettingsType.bodyStrong,
                color = ink.label,
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
                textAlign = TextAlign.Center,
            )
            if (done != null) DoneButton(done, Modifier.align(Alignment.CenterEnd))
        }
        Column(
            Modifier
                .fillMaxWidth()
                .weight(1f)
                .verticalScroll(rememberScrollState())
                .windowInsetsPadding(WindowInsets.navigationBars)
                .padding(top = SettingsLayout.firstGroupGap, bottom = SettingsLayout.groupGap),
            verticalArrangement = Arrangement.spacedBy(SettingsLayout.groupGap),
            content = content,
        )
    }
}

@Composable
private fun BackCircle(onClick: () -> Unit, modifier: Modifier) {
    val ink = LocalSettingsInk.current
    Box(
        modifier
            .size(SettingsLayout.barControl)
            .shadow(6.dp, CircleShape, ambientColor = Color.Black.copy(alpha = 0.08f), spotColor = Color.Black.copy(alpha = 0.08f))
            .clip(CircleShape)
            .background(ink.barFill)
            .border(hairline(), ink.barRim, CircleShape)
            .clickable(role = Role.Button, onClickLabel = "Back", onClick = onClick)
            .semantics { contentDescription = "Back" },
        contentAlignment = Alignment.Center,
    ) {
        Symbol(ArdiaSymbols.chevronLeft, size = SettingsLayout.barGlyph, tint = ink.barGlyph)
    }
}

@Composable
private fun DoneButton(onClick: () -> Unit, modifier: Modifier) {
    val ink = LocalSettingsInk.current
    Box(
        modifier
            .heightIn(min = SettingsLayout.barControl)
            .clip(RoundedCornerShape(SettingsLayout.barControl / 2))
            .clickable(role = Role.Button, onClick = onClick)
            .padding(horizontal = SettingsLayout.barSide),
        contentAlignment = Alignment.Center,
    ) {
        Text("Done", style = SettingsType.bodyStrong, color = ink.barTint)
    }
}

@Composable
private fun hairline(): Dp = with(LocalDensity.current) { 1f.toDp() }

@Composable
internal fun SettingsGroup(header: String? = null, footer: String? = null, content: @Composable ColumnScope.() -> Unit) {
    val ink = LocalSettingsInk.current
    Column(Modifier.fillMaxWidth().padding(horizontal = 16.dp)) {
        if (header != null) {
            Text(
                header,
                modifier = Modifier.padding(start = SettingsLayout.rowInset, bottom = 8.dp).semantics { heading() },
                style = SettingsType.bodyStrong,
                color = ink.secondary,
            )
        }
        Column(Modifier.fillMaxWidth().clip(RoundedCornerShape(SettingsLayout.groupRadius)).background(ink.cell), content = content)
        if (footer != null) {
            Text(footer, modifier = Modifier.padding(start = SettingsLayout.rowInset, end = SettingsLayout.rowInset, top = 8.dp), style = SettingsType.footnote, color = ink.secondary)
        }
    }
}

@Composable
internal fun SettingsDivider(inset: Dp = SettingsLayout.rowInset) {
    Box(Modifier.padding(start = inset).fillMaxWidth().height(hairline()).background(LocalSettingsInk.current.separator))
}

@Composable
internal fun SettingsTile(tint: Color, side: Dp = SettingsLayout.tile, glyph: @Composable (Dp) -> Unit) {
    Box(Modifier.size(side).clip(RoundedCornerShape(side * 0.26f)).background(tint), contentAlignment = Alignment.Center) {
        glyph(side * 0.62f)
    }
}

@Composable
internal fun SymbolTile(vector: ImageVector, tint: Color, side: Dp = SettingsLayout.tile) {
    SettingsTile(tint, side) { glyph -> Symbol(vector, size = glyph, tint = Color.White) }
}

@Composable
internal fun HalfFilledCircle(size: Dp, color: Color) {
    Canvas(Modifier.size(size)) {
        val stroke = this.size.minDimension * 0.11f
        val inset = stroke / 2
        val diameter = this.size.minDimension - stroke
        drawCircle(color, radius = diameter / 2, style = Stroke(stroke))
        drawArc(color, startAngle = 90f, sweepAngle = 180f, useCenter = true, topLeft = Offset(inset, inset), size = Size(diameter, diameter))
    }
}

@Composable
private fun pressedFill(source: MutableInteractionSource): Color {
    val pressed by source.collectIsPressedAsState()
    return if (pressed) LocalSettingsInk.current.pressed else Color.Transparent
}

@Composable
private fun RowLabel(title: String, detail: String?, enabled: Boolean, titleColor: Color? = null, leading: (@Composable () -> Unit)?) {
    val ink = LocalSettingsInk.current
    val alpha = if (enabled) 1f else 0.38f
    Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(SettingsLayout.labelGap)) {
        leading?.invoke()
        Column(verticalArrangement = Arrangement.spacedBy(2.dp)) {
            Text(title, style = SettingsType.body, color = (titleColor ?: ink.label).copy(alpha = alpha))
            if (detail != null) Text(detail, style = SettingsType.footnote, color = ink.secondary.copy(alpha = ink.secondary.alpha * alpha))
        }
    }
}

@Composable
private fun RowFrame(modifier: Modifier, source: MutableInteractionSource, divider: Boolean, content: @Composable RowScope.() -> Unit) {
    Column {
        Row(
            modifier
                .background(pressedFill(source))
                .fillMaxWidth()
                .heightIn(min = SettingsLayout.rowMinHeight)
                .padding(horizontal = SettingsLayout.rowInset, vertical = 8.dp),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(8.dp),
            content = content,
        )
        if (divider) SettingsDivider()
    }
}

@Composable
internal fun SettingsNavRow(
    title: String,
    detail: String? = null,
    value: String? = null,
    leading: (@Composable () -> Unit)? = null,
    chevron: Boolean = true,
    opensOutside: Boolean = false,
    divider: Boolean = false,
    enabled: Boolean = true,
    dot: Boolean = false,
    onClick: (() -> Unit)? = null,
) {
    val ink = LocalSettingsInk.current
    val source = remember { MutableInteractionSource() }
    val row = if (onClick == null) Modifier else Modifier.clickable(source, null, enabled = enabled, role = Role.Button, onClick = onClick)
    RowFrame(row, source, divider) {
        Box(Modifier.weight(1f)) { RowLabel(title, detail, enabled, leading = leading) }
        if (dot) NoticeDot()
        if (value != null) {
            Text(value, modifier = Modifier.widthIn(max = 200.dp), style = SettingsType.body, color = ink.secondary, maxLines = 1, overflow = TextOverflow.Ellipsis, textAlign = TextAlign.End)
        }
        when {
            opensOutside -> Symbol(ArdiaSymbols.arrowUpForward, size = 13.dp, tint = ink.tertiary)
            chevron -> Symbol(ArdiaSymbols.chevronRight, size = SettingsLayout.chevron, tint = ink.tertiary)
        }
    }
}

const val UPDATE_DOT_WORDS = "update available"

@Composable
internal fun NoticeDot(modifier: Modifier = Modifier, described: Boolean = true, fill: Color = LocalSettingsInk.current.accent) {
    val dot = modifier.size(7.dp).clip(CircleShape).background(fill)
    Box(if (described) dot.semantics { contentDescription = UPDATE_DOT_WORDS } else dot)
}

@Composable
internal fun SettingsToggleRow(
    title: String,
    on: Boolean,
    detail: String? = null,
    leading: (@Composable () -> Unit)? = null,
    enabled: Boolean = true,
    divider: Boolean = false,
    onChange: (Boolean) -> Unit,
) {
    val source = remember { MutableInteractionSource() }
    RowFrame(Modifier.toggleable(on, source, null, enabled = enabled, role = Role.Switch, onValueChange = onChange), source, divider) {
        Box(Modifier.weight(1f)) { RowLabel(title, detail, enabled, leading = leading) }
        SettingsSwitch(on, enabled)
    }
}

@Composable
internal fun SettingsSwitch(on: Boolean, enabled: Boolean) {
    val ink = LocalSettingsInk.current
    val track by animateColorAsState(if (on) ink.switchOn else ink.switchOff, tween(SWITCH_MS), label = "switchTrack")
    val knob by animateDpAsState(if (on) 22.dp else 2.dp, tween(SWITCH_MS), label = "switchKnob")
    Box(
        Modifier
            .size(width = 51.dp, height = 31.dp)
            .clip(CircleShape)
            .background(track.copy(alpha = track.alpha * if (enabled) 1f else 0.5f)),
    ) {
        Box(
            Modifier
                .offset(x = knob, y = 2.dp)
                .size(27.dp)
                .shadow(2.dp, CircleShape)
                .clip(CircleShape)
                .background(Color.White),
        )
    }
}

private const val SWITCH_MS = 150

@Composable
internal fun SettingsCheckRow(title: String, checked: Boolean, detail: String? = null, enabled: Boolean = true, divider: Boolean = false, onClick: () -> Unit) {
    val ink = LocalSettingsInk.current
    val source = remember { MutableInteractionSource() }
    RowFrame(Modifier.selectable(checked, source, null, enabled = enabled, role = Role.RadioButton, onClick = onClick), source, divider) {
        Box(Modifier.weight(1f)) { RowLabel(title, detail, enabled, leading = null) }
        if (checked) Symbol(ArdiaSymbols.checkmark, size = SettingsLayout.checkmark, tint = ink.accent)
    }
}

@Composable
internal fun <T> SettingsPickerRow(
    title: String,
    options: List<Pair<T, String>>,
    selected: T,
    leading: (@Composable () -> Unit)? = null,
    divider: Boolean = false,
    onSelect: (T) -> Unit,
) {
    val ink = LocalSettingsInk.current
    val source = remember { MutableInteractionSource() }
    var open by remember { mutableStateOf(false) }
    val chosen = options.firstOrNull { it.first == selected }?.second.orEmpty()
    RowFrame(
        Modifier
            .clickable(source, null, role = Role.DropdownList) { open = true }
            .semantics { stateDescription = chosen },
        source,
        divider,
    ) {
        Box(Modifier.weight(1f)) { RowLabel(title, null, true, leading = leading) }
        Box {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                Text(chosen, style = SettingsType.body, color = ink.secondary, maxLines = 1)
                Symbol(ArdiaSymbols.chevronUpChevronDown, size = 13.dp, tint = ink.secondary)
            }
            DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
                options.forEach { (id, name) ->
                    DropdownMenuItem(
                        text = { Text(name, style = SettingsType.body) },
                        leadingIcon = { Box(Modifier.size(SettingsLayout.checkmark)) { if (id == selected) Symbol(ArdiaSymbols.checkmark, size = SettingsLayout.checkmark, tint = ink.accent) } },
                        onClick = {
                            open = false
                            if (id != selected) onSelect(id)
                        },
                    )
                }
            }
        }
    }
}

@Composable
internal fun SettingsButtonRow(title: String, destructive: Boolean = false, enabled: Boolean = true, busy: Boolean = false, divider: Boolean = false, onClick: () -> Unit) {
    val ink = LocalSettingsInk.current
    val source = remember { MutableInteractionSource() }
    val color = if (destructive) ink.destructive else ink.accent
    RowFrame(Modifier.clickable(source, null, enabled = enabled && !busy, role = Role.Button, onClick = onClick), source, divider) {
        Text(title, modifier = Modifier.weight(1f), style = SettingsType.body, color = color.copy(alpha = if (enabled) 1f else 0.38f))
        if (busy) CircularProgressIndicator(Modifier.size(18.dp), color = ink.secondary, strokeWidth = 2.dp)
    }
}

@Composable
internal fun SettingsHero(title: String, subtitle: String, leading: @Composable () -> Unit) {
    val ink = LocalSettingsInk.current
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        leading()
        Text(title, modifier = Modifier.semantics { heading() }, style = SettingsType.title3.copy(fontWeight = FontWeight.Bold), color = ink.label, textAlign = TextAlign.Center)
        Text(subtitle, style = SettingsType.subheadline, color = ink.secondary, textAlign = TextAlign.Center)
    }
}

@Composable
internal fun ColorSwatch(color: Color, name: String, selected: Boolean, onClick: () -> Unit) {
    val ink = LocalSettingsInk.current
    val outer = SettingsLayout.swatch + (SettingsLayout.swatchRing + SettingsLayout.swatchGap) * 2
    Box(
        Modifier
            .size(outer)
            .clip(CircleShape)
            .selectable(selected, role = Role.RadioButton, onClick = onClick)
            .semantics { contentDescription = name }
            .then(if (selected) Modifier.border(SettingsLayout.swatchRing, color, CircleShape) else Modifier),
        contentAlignment = Alignment.Center,
    ) {
        Box(Modifier.size(SettingsLayout.swatch).clip(CircleShape).background(color).border(hairline(), ink.separator, CircleShape))
    }
}
