package com.ardia.android.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.CornerBasedShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.ListItemShapes
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.MediumTopAppBar
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Scaffold
import androidx.compose.material3.SegmentedListItem
import androidx.compose.material3.ShapeDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.TopAppBar
import androidx.compose.material3.TopAppBarDefaults
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.Immutable
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.alpha
import androidx.compose.ui.draw.clip
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.input.nestedscroll.nestedScroll
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.ardia.android.theme.MaterialType
import com.ardia.design.ArdiaSymbols

internal object SettingsLayout {
    val rowInset = 16.dp
    val icon = 24.dp
    val badge = 40.dp
    val badgeIcon = 22.dp
    val avatar = 40.dp
    val heroTile = 56.dp
    val swatch = 26.dp
    val swatchRing = 2.dp
    val swatchGap = 3.dp
}

@Immutable
internal data class SettingsBadgeTint(val container: Color, val content: Color)

internal object SettingsBadgeTints {
    val sky = SettingsBadgeTint(Color(0xFF72D2FF), Color(0xFF003547))
    val blue = SettingsBadgeTint(Color(0xFFA8C7FA), Color(0xFF062E6F))
    val green = SettingsBadgeTint(Color(0xFF9DD89C), Color(0xFF0B3915))
    val amber = SettingsBadgeTint(Color(0xFFFFCA57), Color(0xFF422C00))
    val peach = SettingsBadgeTint(Color(0xFFFFBE88), Color(0xFF4D2600))
    val pink = SettingsBadgeTint(Color(0xFFFFAEDB), Color(0xFF5C113D))
    val teal = SettingsBadgeTint(Color(0xFF88D9E2), Color(0xFF00363D))
    val purple = SettingsBadgeTint(Color(0xFFD5B8FF), Color(0xFF381E72))
}

@Immutable
private data class SegmentPosition(val index: Int, val count: Int)

private val LocalSegmentPosition = compositionLocalOf { SegmentPosition(0, 1) }

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun settingsSegmentShapes(position: SegmentPosition): ListItemShapes {
    val defaultShape = ListItemDefaults.shapes()
    val overrideShape = ShapeDefaults.Large
    val base = defaultShape.shape
    return when {
        position.count <= 1 -> defaultShape.copy(shape = overrideShape)
        position.index == 0 && base is CornerBasedShape -> defaultShape.copy(
            shape = base.copy(topStart = overrideShape.topStart, topEnd = overrideShape.topEnd),
        )
        position.index == position.count - 1 && base is CornerBasedShape -> defaultShape.copy(
            shape = base.copy(bottomStart = overrideShape.bottomStart, bottomEnd = overrideShape.bottomEnd),
        )
        else -> defaultShape
    }
}

private fun customSegmentShape(position: SegmentPosition): RoundedCornerShape {
    val top = if (position.index == 0) 16.dp else 4.dp
    val bottom = if (position.index == position.count - 1) 16.dp else 4.dp
    return RoundedCornerShape(topStart = top, topEnd = top, bottomStart = bottom, bottomEnd = bottom)
}

internal class SettingsGroupScope {
    internal val items = mutableListOf<Pair<Boolean, @Composable () -> Unit>>()

    fun item(content: @Composable () -> Unit) {
        items.add(false to content)
    }

    fun custom(content: @Composable () -> Unit) {
        items.add(true to content)
    }
}

@OptIn(ExperimentalMaterial3Api::class, ExperimentalMaterial3ExpressiveApi::class)
@Composable
internal fun SettingsFrame(
    title: String,
    back: (() -> Unit)?,
    close: (() -> Unit)?,
    mediumAppBar: Boolean = false,
    content: @Composable ColumnScope.() -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val scrollBehavior = if (mediumAppBar) TopAppBarDefaults.exitUntilCollapsedScrollBehavior() else TopAppBarDefaults.pinnedScrollBehavior()
    val topColors = TopAppBarDefaults.topAppBarColors(
        containerColor = scheme.surfaceContainer,
        scrolledContainerColor = scheme.surfaceContainer,
    )
    val navIcon: @Composable () -> Unit = {
        val action = back ?: close
        if (action != null) SettingsBarBackButton(action)
    }
    Scaffold(
        modifier = Modifier.fillMaxSize().nestedScroll(scrollBehavior.nestedScrollConnection),
        containerColor = scheme.surfaceContainer,
        topBar = {
            if (mediumAppBar) {
                MediumTopAppBar(
                    title = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    navigationIcon = navIcon,
                    colors = topColors,
                    scrollBehavior = scrollBehavior,
                )
            } else {
                TopAppBar(
                    title = { Text(title, maxLines = 1, overflow = TextOverflow.Ellipsis) },
                    navigationIcon = navIcon,
                    colors = topColors,
                    scrollBehavior = scrollBehavior,
                )
            }
        },
    ) { innerPadding ->
        Column(
            Modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(innerPadding)
                .padding(bottom = 32.dp),
            content = content,
        )
    }
}

@Composable
private fun SettingsBarBackButton(onClick: () -> Unit) {
    IconButton(
        onClick = onClick,
        modifier = Modifier.semantics { contentDescription = "Back" },
    ) {
        Symbol(ArdiaSymbols.arrowRight, size = 24.dp, flipped = true)
    }
}

@Composable
private fun hairline(): Dp = with(LocalDensity.current) { 1f.toDp() }

@Composable
internal fun SettingsGroup(header: String? = null, footer: String? = null, content: SettingsGroupScope.() -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val items = SettingsGroupScope().apply(content).items
    if (items.isEmpty()) return
    Column(Modifier.fillMaxWidth().padding(top = 16.dp, start = 16.dp, end = 16.dp)) {
        if (header != null) {
            Text(
                header,
                modifier = Modifier.padding(start = 16.dp, end = 16.dp, bottom = 8.dp).semantics { heading() },
                style = MaterialType.titleSmall,
                color = scheme.primary,
            )
        }
        Column(Modifier.fillMaxWidth()) {
            items.forEachIndexed { index, (isCustom, row) ->
                val pos = SegmentPosition(index, items.size)
                CompositionLocalProvider(LocalSegmentPosition provides pos) {
                    if (isCustom) {
                        Box(
                            Modifier
                                .fillMaxWidth()
                                .padding(1.dp)
                                .clip(customSegmentShape(pos))
                                .background(scheme.surfaceBright),
                        ) {
                            row()
                        }
                    } else {
                        row()
                    }
                }
            }
        }
        if (footer != null) {
            Text(
                footer,
                modifier = Modifier.padding(start = 16.dp, end = 16.dp, top = 8.dp),
                style = MaterialType.bodyMedium,
                color = scheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
internal fun SettingsDivider(inset: Dp = SettingsLayout.rowInset) {
    HorizontalDivider(Modifier.padding(start = inset), thickness = hairline(), color = MaterialTheme.colorScheme.outlineVariant)
}

@Composable
internal fun SettingsIconBadge(tint: SettingsBadgeTint, content: @Composable (Color) -> Unit) {
    Box(
        Modifier.size(SettingsLayout.badge).clip(CircleShape).background(tint.container),
        contentAlignment = Alignment.Center,
    ) {
        content(tint.content)
    }
}

@Composable
internal fun SettingsIconBadge(vector: ImageVector, tint: SettingsBadgeTint) {
    SettingsIconBadge(tint) { ink -> Symbol(vector, size = SettingsLayout.badgeIcon, tint = ink) }
}

@Composable
internal fun SettingsAvatarTile(vector: ImageVector, side: Dp = SettingsLayout.avatar) {
    val scheme = MaterialTheme.colorScheme
    Box(Modifier.size(side).clip(CircleShape).background(scheme.secondaryContainer), contentAlignment = Alignment.Center) {
        Symbol(vector, size = side * 0.56f, tint = scheme.onSecondaryContainer)
    }
}

@Composable
internal fun HalfFilledCircle(size: Dp, color: Color = LocalContentColor.current) {
    Canvas(Modifier.size(size)) {
        val stroke = this.size.minDimension * 0.11f
        val inset = stroke / 2
        val diameter = this.size.minDimension - stroke
        drawCircle(color, radius = diameter / 2, style = Stroke(stroke))
        drawArc(color, startAngle = 90f, sweepAngle = 180f, useCenter = true, topLeft = Offset(inset, inset), size = Size(diameter, diameter))
    }
}

@OptIn(ExperimentalMaterial3ExpressiveApi::class)
@Composable
private fun SettingsSegmentedRow(
    title: String,
    onClick: (() -> Unit)?,
    modifier: Modifier = Modifier,
    supporting: String? = null,
    enabled: Boolean = true,
    selected: Boolean = false,
    titleColor: Color? = null,
    supportingColor: Color? = null,
    leading: (@Composable () -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    val interactive = enabled && onClick != null
    val dim = !enabled
    val alpha = if (dim) 0.38f else 1f
    val position = LocalSegmentPosition.current
    SegmentedListItem(
        modifier = modifier.padding(1.dp),
        onClick = onClick ?: {},
        enabled = interactive,
        selected = selected,
        shapes = settingsSegmentShapes(position),
        colors = ListItemDefaults.segmentedColors(
            containerColor = scheme.surfaceBright,
            disabledContainerColor = scheme.surfaceBright,
            disabledContentColor = if (dim) scheme.onSurface.copy(alpha = 0.38f) else scheme.onSurface,
            disabledSupportingContentColor = if (dim) scheme.onSurfaceVariant.copy(alpha = 0.38f) else scheme.onSurfaceVariant,
        ),
        contentPadding = PaddingValues(16.dp),
        content = {
            Text(title, style = MaterialType.bodyLarge, color = titleColor?.copy(alpha = alpha) ?: Color.Unspecified)
        },
        supportingContent = supporting?.let {
            {
                Text(it, style = MaterialType.bodyMedium, color = supportingColor?.copy(alpha = alpha) ?: Color.Unspecified)
            }
        },
        leadingContent = leading?.let {
            {
                Box(Modifier.alpha(alpha)) { it() }
            }
        },
        trailingContent = trailing,
    )
}

@Composable
internal fun SettingsNavRow(
    title: String,
    detail: String? = null,
    value: String? = null,
    valueActs: Boolean = false,
    valueWarning: Boolean = false,
    leading: (@Composable () -> Unit)? = null,
    opensOutside: Boolean = false,
    enabled: Boolean = true,
    dot: Boolean = false,
    onClick: (() -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    val supporting = value ?: detail
    val supportingColor = when {
        valueWarning -> scheme.error
        valueActs && value != null -> scheme.primary
        else -> null
    }
    SettingsSegmentedRow(
        title = title,
        onClick = onClick,
        supporting = supporting,
        enabled = enabled,
        supportingColor = supportingColor,
        leading = leading,
        trailing = if (dot || opensOutside) {
            {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                    if (dot) NoticeDot()
                    if (opensOutside) Symbol(ArdiaSymbols.arrowUpForward, size = 18.dp, tint = LocalContentColor.current)
                }
            }
        } else {
            null
        },
    )
}

const val UPDATE_DOT_WORDS = "update available"

@Composable
internal fun NoticeDot(modifier: Modifier = Modifier, described: Boolean = true, fill: Color = MaterialTheme.colorScheme.primary) {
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
    onChange: (Boolean) -> Unit,
) {
    SettingsSegmentedRow(
        title = title,
        onClick = { onChange(!on) },
        supporting = detail,
        enabled = enabled,
        leading = leading,
        trailing = { SettingsSwitch(on, enabled) },
    )
}

@Composable
internal fun SettingsSwitch(on: Boolean, enabled: Boolean) {
    Switch(checked = on, onCheckedChange = null, enabled = enabled)
}

@Composable
internal fun SettingsCheckRow(
    title: String,
    checked: Boolean,
    detail: String? = null,
    enabled: Boolean = true,
    onClick: () -> Unit,
) {
    SettingsSegmentedRow(
        title = title,
        onClick = onClick,
        supporting = detail,
        enabled = enabled,
        selected = checked,
        trailing = { RadioButton(selected = checked, onClick = null, enabled = enabled) },
    )
}

@Composable
internal fun <T> SettingsPickerRow(
    title: String,
    options: List<Pair<T, String>>,
    selected: T,
    leading: (@Composable () -> Unit)? = null,
    onSelect: (T) -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    var open by remember { mutableStateOf(false) }
    val chosen = options.firstOrNull { it.first == selected }?.second.orEmpty()
    SettingsSegmentedRow(
        title = title,
        onClick = { open = true },
        modifier = Modifier.semantics { stateDescription = chosen },
        supporting = chosen.ifEmpty { null },
        leading = leading,
    )
    if (open) {
        AlertDialog(
            onDismissRequest = { open = false },
            title = { Text(title, style = MaterialType.headlineSmall) },
            text = {
                Column(Modifier.fillMaxWidth().selectableGroup()) {
                    options.forEach { (id, name) ->
                        val isSelected = id == selected
                        Row(
                            Modifier
                                .fillMaxWidth()
                                .heightIn(min = 52.dp)
                                .clip(RoundedCornerShape(12.dp))
                                .selectable(selected = isSelected, role = Role.RadioButton) {
                                    open = false
                                    if (id != selected) onSelect(id)
                                }
                                .padding(horizontal = 4.dp),
                            verticalAlignment = Alignment.CenterVertically,
                            horizontalArrangement = Arrangement.spacedBy(12.dp),
                        ) {
                            RadioButton(selected = isSelected, onClick = null)
                            Text(name, style = MaterialType.bodyLarge, color = scheme.onSurface)
                        }
                    }
                }
            },
            confirmButton = {
                TextButton(onClick = { open = false }) { Text("Cancel") }
            },
        )
    }
}

@Composable
internal fun SettingsButtonRow(
    title: String,
    destructive: Boolean = false,
    enabled: Boolean = true,
    busy: Boolean = false,
    onClick: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val color = if (destructive) scheme.error else scheme.primary
    SettingsSegmentedRow(
        title = title,
        onClick = onClick,
        enabled = enabled && !busy,
        titleColor = if (enabled) color else null,
        trailing = if (busy) {
            { CircularProgressIndicator(Modifier.size(20.dp), color = scheme.primary, strokeWidth = 2.dp) }
        } else {
            null
        },
    )
}

@Composable
internal fun SettingsHero(title: String, subtitle: String, leading: @Composable () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 24.dp, vertical = 16.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        leading()
        Text(title, modifier = Modifier.semantics { heading() }, style = MaterialType.headlineSmall, color = scheme.onSurface, textAlign = TextAlign.Center)
        Text(subtitle, style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
    }
}

@Composable
internal fun ColorSwatch(color: Color, name: String, selected: Boolean, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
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
        Box(Modifier.size(SettingsLayout.swatch).clip(CircleShape).background(color).border(hairline(), scheme.outlineVariant, CircleShape))
    }
}
