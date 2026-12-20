package com.ardia.android.ui

import androidx.compose.foundation.Canvas
import androidx.compose.foundation.ScrollState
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
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ExperimentalMaterial3ExpressiveApi
import androidx.compose.material3.IconButton
import androidx.compose.material3.ListItemDefaults
import androidx.compose.material3.ListItemShapes
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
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
import androidx.compose.ui.draw.scale
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.graphics.lerp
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
import com.ardia.design.BadgePalette
import com.ardia.design.BadgeTone
import com.ardia.design.Corners
import com.ardia.design.Radius
import com.ardia.design.SemanticColors
import com.ardia.design.Spacing

internal object SettingsLayout {
    val rowInset = 14.dp
    val rowMinHeight = 44.dp
    val icon = 20.dp
    val badge = 28.dp
    val badgeIcon = 16.dp
    val badgeRadius = 7.dp
    val avatar = 36.dp
    val heroTile = 52.dp
    val swatch = 24.dp
    val swatchRing = 2.dp
    val swatchGap = 2.5.dp
}

internal typealias SettingsBadgeTint = BadgeTone

internal typealias SettingsBadgeTints = BadgePalette

@Immutable
private data class SegmentPosition(val index: Int, val count: Int)

internal enum class SettingsPaneSide { Single, List, Detail }

internal val LocalSettingsPaneSide = compositionLocalOf { SettingsPaneSide.Single }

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

private fun customSegmentShape(position: SegmentPosition): Shape {
    val top = if (position.index == 0) Radius.field else Radius.control
    val bottom = if (position.index == position.count - 1) Radius.field else Radius.control
    return Corners.segment(top, bottom)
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
    bottomBar: (@Composable () -> Unit)? = null,
    scrollState: ScrollState = rememberScrollState(),
    content: @Composable ColumnScope.() -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val scrollBehavior = TopAppBarDefaults.pinnedScrollBehavior()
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
            TopAppBar(
                title = {
                    Text(
                        title,
                        style = MaterialType.titleMedium,
                        maxLines = 1,
                        overflow = TextOverflow.Ellipsis,
                    )
                },
                navigationIcon = navIcon,
                colors = topColors,
                expandedHeight = 50.dp,
                scrollBehavior = scrollBehavior,
            )
        },
        bottomBar = { bottomBar?.invoke() },
    ) { innerPadding ->
        val body = Modifier.fillMaxSize()
        val scrollable = if (bottomBar == null) {
            body.verticalScroll(scrollState).padding(innerPadding)
        } else {
            body.padding(innerPadding).verticalScroll(scrollState)
        }
        Column(
            scrollable.padding(bottom = 24.dp),
            content = content,
        )
    }
}

@Composable
private fun SettingsBarBackButton(onClick: () -> Unit) {
    IconButton(
        onClick = onClick,
        modifier = Modifier.size(40.dp).semantics { contentDescription = "Back" },
    ) {
        Symbol(ArdiaSymbols.chevronLeft, size = 20.dp)
    }
}

@Composable
private fun hairline(): Dp = with(LocalDensity.current) { 1f.toDp() }

@Composable
internal fun Modifier.settingsMargins(): Modifier {
    val side = LocalSettingsPaneSide.current
    return padding(
        start = if (side == SettingsPaneSide.Detail) Spacing.page / 2 else Spacing.page,
        end = if (side == SettingsPaneSide.List) Spacing.page / 2 else Spacing.page,
    )
}

@Composable
internal fun SettingsGroup(
    header: String? = null,
    footer: String? = null,
    content: SettingsGroupScope.() -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val items = SettingsGroupScope().apply(content).items
    if (items.isEmpty()) return
    Column(Modifier.fillMaxWidth().settingsMargins().padding(top = 12.dp)) {
        if (header != null) {
            Text(
                header,
                modifier = Modifier.padding(start = 14.dp, end = 14.dp, bottom = 5.dp).semantics { heading() },
                style = MaterialType.labelMedium,
                color = scheme.onSurfaceVariant,
            )
        }
        Column(
            Modifier
                .fillMaxWidth()
                .clip(Corners.field)
                .background(scheme.surfaceBright),
        ) {
            items.forEachIndexed { index, (_, row) ->
                val pos = SegmentPosition(index, items.size)
                CompositionLocalProvider(LocalSegmentPosition provides pos) {
                    row()
                }
                if (index < items.lastIndex) {
                    androidx.compose.material3.HorizontalDivider(
                        modifier = Modifier.padding(start = 14.dp),
                        thickness = hairline(),
                        color = scheme.outlineVariant.copy(alpha = 0.45f),
                    )
                }
            }
        }
        if (footer != null) {
            Text(
                footer,
                modifier = Modifier.padding(start = 14.dp, end = 14.dp, top = 5.dp),
                style = MaterialType.bodySmall,
                color = scheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
internal fun SettingsIconBadge(tint: SettingsBadgeTint, tonal: Boolean = true, content: @Composable (Color) -> Unit) {
    val colors = SemanticColors.current
    val side = SettingsLayout.badge
    val shape = Corners.of(SettingsLayout.badgeRadius)
    val fill = if (tonal) tint.container.copy(alpha = 0.22f) else tint.container
    val ink = if (tonal) lerp(tint.container, colors.text, 0.28f) else tint.content
    Box(Modifier.size(side).clip(shape).background(fill), contentAlignment = Alignment.Center) {
        content(ink)
    }
}

@Composable
internal fun SettingsIconBadge(vector: ImageVector, tint: SettingsBadgeTint) {
    SettingsIconBadge(tint, tonal = true) { ink -> Symbol(vector, size = SettingsLayout.badgeIcon, tint = ink) }
}

@Composable
internal fun SettingsHeroTile(vector: ImageVector, tint: SettingsBadgeTint, side: Dp = SettingsLayout.heroTile) {
    val top = lerp(tint.container, Color.White, 0.14f)
    val bottom = lerp(tint.container, Color.Black, 0.14f)
    Box(
        Modifier
            .size(side)
            .clip(Corners.field)
            .background(androidx.compose.ui.graphics.Brush.verticalGradient(listOf(top, bottom))),
        contentAlignment = Alignment.Center,
    ) {
        Symbol(vector, size = side * 0.52f, tint = tint.content)
    }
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
    val alpha = if (!enabled) 0.38f else 1f
    Row(
        modifier = modifier
            .fillMaxWidth()
            .then(if (selected) Modifier.background(scheme.secondaryContainer.copy(alpha = 0.35f)) else Modifier)
            .then(
                if (onClick != null) {
                    Modifier.selectable(selected = selected, enabled = interactive, role = Role.Button, onClick = onClick)
                } else {
                    Modifier
                },
            )
            .heightIn(min = SettingsLayout.rowMinHeight)
            .padding(horizontal = SettingsLayout.rowInset, vertical = 9.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        leading?.let {
            Box(Modifier.alpha(alpha)) { it() }
        }
        Column(Modifier.weight(1f), verticalArrangement = Arrangement.spacedBy(1.dp)) {
            Text(
                title,
                style = MaterialType.bodyMedium,
                color = (titleColor ?: scheme.onSurface).copy(alpha = alpha),
            )
            if (supporting != null) {
                Text(
                    supporting,
                    style = MaterialType.bodySmall,
                    color = (supportingColor ?: scheme.onSurfaceVariant).copy(alpha = alpha),
                )
            }
        }
        trailing?.invoke()
    }
}

@Composable
internal fun SettingsNavRow(
    title: String,
    detail: String? = null,
    value: String? = null,
    valueActs: Boolean = false,
    leading: (@Composable () -> Unit)? = null,
    opensOutside: Boolean = false,
    enabled: Boolean = true,
    dot: Boolean = false,
    onClick: (() -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    val valueColor = if (valueActs) scheme.primary else scheme.onSurfaceVariant
    val showChevron = onClick != null && !opensOutside && !valueActs
    SettingsSegmentedRow(
        title = title,
        onClick = onClick,
        supporting = detail,
        enabled = enabled,
        leading = leading,
        trailing = if (value != null || dot || opensOutside || showChevron) {
            {
                Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(6.dp)) {
                    if (value != null) {
                        Text(value, style = MaterialType.bodySmall, color = valueColor, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                    if (dot) NoticeDot()
                    if (opensOutside) Symbol(ArdiaSymbols.arrowUpForward, size = 16.dp, tint = scheme.onSurfaceVariant)
                    if (showChevron) Symbol(ArdiaSymbols.chevronRight, size = 14.dp, tint = scheme.onSurfaceVariant.copy(alpha = 0.65f))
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
    Switch(
        checked = on,
        onCheckedChange = null,
        enabled = enabled,
        modifier = Modifier.scale(0.8f),
    )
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
        leading = leading,
        trailing = {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(4.dp)) {
                if (chosen.isNotEmpty()) {
                    Text(chosen, style = MaterialType.bodySmall, color = scheme.onSurfaceVariant, maxLines = 1)
                }
                Symbol(ArdiaSymbols.chevronUpChevronDown, size = 13.dp, tint = scheme.onSurfaceVariant.copy(alpha = 0.7f))
            }
        },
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
                                .clip(Corners.tile)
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
    leading: (@Composable () -> Unit)? = null,
    onClick: () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    val color = if (destructive) scheme.error else scheme.primary
    SettingsSegmentedRow(
        title = title,
        onClick = onClick,
        enabled = enabled && !busy,
        titleColor = if (enabled) color else null,
        leading = leading,
        trailing = if (busy) {
            { CircularProgressIndicator(Modifier.size(20.dp), color = scheme.primary, strokeWidth = 2.dp) }
        } else {
            null
        },
    )
}

@Composable
internal fun SettingsHero(
    title: String,
    subtitle: String? = null,
    action: (@Composable () -> Unit)? = null,
    leading: @Composable () -> Unit,
) {
    val scheme = MaterialTheme.colorScheme
    Column(
        Modifier.fillMaxWidth().padding(horizontal = 20.dp, vertical = 10.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(5.dp),
    ) {
        leading()
        Text(title, modifier = Modifier.semantics { heading() }, style = MaterialType.titleMedium, color = scheme.onSurface, textAlign = TextAlign.Center)
        if (!subtitle.isNullOrBlank()) {
            Text(subtitle, style = MaterialType.bodySmall, color = scheme.onSurfaceVariant, textAlign = TextAlign.Center)
        }
        action?.let {
            Box(Modifier.padding(top = 6.dp), contentAlignment = Alignment.Center) { it() }
        }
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
