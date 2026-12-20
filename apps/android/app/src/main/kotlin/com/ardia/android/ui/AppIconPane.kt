package com.ardia.android.ui

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.drawable.AdaptiveIconDrawable
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.selection.selectable
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.compositionLocalOf
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.produceState
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import com.ardia.android.AppIcons
import com.ardia.android.browse.Browser
import com.ardia.android.telemetry.Counted
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.android.theme.MaterialType
import com.ardia.design.BrandPalette
import com.ardia.design.Corners
import com.ardia.phone.AppIconAlias
import com.ardia.phone.AppIconChoices
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext

internal object AppIconWords {
    const val title = "App Icon"
    const val failed = "Couldn’t Change the App Icon"
    const val androidFooter = "The icon changes when you leave Ardia. If Ardia disappears from your home screen, add it again from the app list."
    const val paint = "Paint"
    const val minimal = "Minimal"
}

internal enum class AppIconStyle(val title: String) {
    Paint(AppIconWords.paint),
    Minimal(AppIconWords.minimal),
}

private const val PAINT_SUFFIX = "-flat"
private const val TILE = 60
private const val CORNER = 0.225f
private const val RING_STROKE = 2
private const val RING_GAP = 3
private const val PER_ROW = 4
private const val ROOMY_PER_ROW = 2
private const val ROOMY_FONT_SCALE = 1.5f
private const val SEGMENT_HEIGHT = 36
private const val SEGMENT_INSET = 2

private val minimalIcons = listOf(
    "default" to "Default",
    "midnight" to "Midnight",
    "daylight" to "Daylight",
    "plum" to "Plum",
    "ocean" to "Ocean",
    "mono" to "Mono",
    "noir" to "Noir",
)

private val allIcons = minimalIcons + minimalIcons.map { (id, name) -> "$id$PAINT_SUFFIX" to name }

internal fun styleOf(id: String): AppIconStyle = if (id.endsWith(PAINT_SUFFIX)) AppIconStyle.Paint else AppIconStyle.Minimal

internal fun activeAppIconStyle(current: String, picked: AppIconStyle?, styles: List<AppIconStyle>): AppIconStyle {
    val preferred = if (current == AppIconChoices.DEFAULT) AppIconStyle.Paint else styleOf(current)
    return picked?.takeIf { it in styles } ?: preferred.takeIf { it in styles } ?: styles.firstOrNull() ?: AppIconStyle.Paint
}

internal fun appIconName(id: String): String = allIcons.firstOrNull { it.first == id }?.second ?: minimalIcons.first().second

internal fun appIconSummary(id: String): String = if (styleOf(id) == AppIconStyle.Minimal) "${appIconName(id)}, ${AppIconWords.minimal}" else appIconName(id)

internal fun appIconSpokenName(id: String): String = if (styleOf(id) == AppIconStyle.Minimal) "${appIconName(id)}, ${AppIconWords.minimal.lowercase()}" else appIconName(id)

internal val LocalSettingsPush = compositionLocalOf<(SettingsPane) -> Unit> { {} }

private val iconChoices = Mutex()

private val iconSaves by lazy { CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate) }

private class IconChoices(val offered: List<AppIconAlias>, val current: String)

private suspend fun loadChoices(context: Context): IconChoices = withContext(Dispatchers.IO) {
    val found = AppIcons.aliases(context).distinctBy { it.id }
    val order = allIcons.map { it.first }
    IconChoices(order.mapNotNull { id -> found.firstOrNull { it.id == id } }, AppIcons.wanted(context))
}

@Composable
internal fun offeredAppIcon(): String? {
    val context = LocalContext.current
    val choices by produceState<IconChoices?>(null, context) { value = loadChoices(context) }
    return choices?.takeIf { icons -> icons.offered.any { it.id != "default" } }?.current
}

@Composable
internal fun AppIconGroup() {
    val push = LocalSettingsPush.current
    val current = offeredAppIcon() ?: return
    SettingsGroup {
        item { SettingsNavRow(AppIconWords.title, value = appIconSummary(current)) { push(SettingsPane.AppIcon) } }
    }
}

@Composable
internal fun AppIconPane(browser: Browser) {
    val context = LocalContext.current
    var choices by remember { mutableStateOf<IconChoices?>(null) }
    var picked by remember { mutableStateOf<AppIconStyle?>(null) }
    LaunchedEffect(Unit) { choices = loadChoices(context) }
    val shown = choices ?: return
    val styles = AppIconStyle.entries.filter { style -> shown.offered.any { styleOf(it.id) == style } }
    val activeStyle = activeAppIconStyle(shown.current, picked, styles)
    val perRow = if (LocalDensity.current.fontScale >= ROOMY_FONT_SCALE) ROOMY_PER_ROW else PER_ROW
    val choose: (String) -> Unit = { id ->
        if (id != shown.current) {
            picked = activeStyle
            choices = IconChoices(shown.offered, id)
            val opened = NativeTelemetry.window()
            iconSaves.launch {
                val chosen = iconChoices.withLock { withContext(Dispatchers.IO) { AppIcons.want(context, id) } }
                if (chosen) {
                    NativeTelemetry.countIn(Counted.AppIconsChanged, opened)
                } else {
                    NativeTelemetry.countIn(Counted.AppIconChangesFailed, opened)
                    browser.notice(AppIconWords.failed)
                    choices = loadChoices(context)
                }
            }
        }
    }
    SettingsGroup(footer = AppIconWords.androidFooter) {
        custom {
            Column(Modifier.fillMaxWidth()) {
                if (styles.size > 1) StyleSwitch(styles, activeStyle) { picked = it }
                Column(Modifier.fillMaxWidth().padding(vertical = 12.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                    shown.offered.filter { styleOf(it.id) == activeStyle }.chunked(perRow).forEach { row ->
                        Row(Modifier.fillMaxWidth().padding(horizontal = 8.dp)) {
                            row.forEach { alias ->
                                Box(Modifier.weight(1f), contentAlignment = Alignment.TopCenter) {
                                    IconChoice(alias, alias.id == shown.current) { choose(alias.id) }
                                }
                            }
                            repeat(perRow - row.size) { Box(Modifier.weight(1f)) }
                        }
                    }
                }
            }
        }
    }
}

@Composable
private fun StyleSwitch(styles: List<AppIconStyle>, active: AppIconStyle, onShow: (AppIconStyle) -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val track = Corners.pill
    val thumb = Corners.pill
    Row(
        Modifier
            .fillMaxWidth()
            .padding(start = SettingsLayout.rowInset, end = SettingsLayout.rowInset, top = 12.dp)
            .clip(track)
            .background(scheme.surfaceContainerHighest)
            .padding(SEGMENT_INSET.dp),
    ) {
        styles.forEach { style ->
            val selected = style == active
            Box(
                Modifier
                    .weight(1f)
                    .heightIn(min = (SEGMENT_HEIGHT - SEGMENT_INSET * 2).dp)
                    .clip(thumb)
                    .background(if (selected) scheme.primary else Color.Transparent)
                    .selectable(selected, role = Role.Tab) { onShow(style) },
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    style.title,
                    style = if (selected) MaterialType.labelLarge.copy(fontWeight = FontWeight.SemiBold) else MaterialType.labelLarge,
                    color = if (selected) scheme.onPrimary else scheme.onSurfaceVariant,
                    maxLines = 1,
                )
            }
        }
    }
}

@Composable
private fun IconChoice(alias: AppIconAlias, selected: Boolean, onClick: () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val ringInset = RING_GAP + RING_STROKE
    val corner = TILE * CORNER
    Column(
        Modifier
            .heightIn(min = 56.dp)
            .clip(Corners.tile)
            .selectable(selected, role = Role.RadioButton, onClick = onClick)
            .semantics { contentDescription = appIconSpokenName(alias.id) }
            .padding(vertical = 4.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Box(
            Modifier
                .size((TILE + ringInset * 2).dp)
                .then(if (selected) Modifier.border(RING_STROKE.dp, scheme.primary, Corners.of((corner + ringInset).dp)) else Modifier),
            contentAlignment = Alignment.Center,
        ) {
            IconPicture(alias.iconResource)
        }
        Text(
            appIconName(alias.id),
            modifier = Modifier.padding(horizontal = 4.dp),
            style = if (selected) MaterialType.bodySmall.copy(fontWeight = FontWeight.SemiBold) else MaterialType.bodySmall,
            color = scheme.onSurface,
            textAlign = TextAlign.Center,
            maxLines = 2,
        )
    }
}

@Composable
private fun IconPicture(resource: Int) {
    val context = LocalContext.current
    val side = with(LocalDensity.current) { TILE.dp.roundToPx() }
    val picture by produceState<ImageBitmap?>(null, resource, side) { value = withContext(Dispatchers.IO) { drawIcon(context, resource, side) } }
    Box(Modifier.size(TILE.dp).clip(Corners.of((TILE * CORNER).dp)).background(BrandPalette.iconCream)) {
        picture?.let { Image(it, contentDescription = null, modifier = Modifier.size(TILE.dp)) }
    }
}

private fun drawIcon(context: Context, resource: Int, side: Int): ImageBitmap? {
    val drawable = runCatching { context.getDrawable(if (resource != 0) resource else context.applicationInfo.icon) }.getOrNull() ?: return null
    val bitmap = Bitmap.createBitmap(side, side, Bitmap.Config.ARGB_8888)
    val canvas = Canvas(bitmap)
    if (drawable is AdaptiveIconDrawable) {
        val bleed = side * 18 / 72
        listOfNotNull(drawable.background, drawable.foreground).forEach { layer ->
            layer.setBounds(-bleed, -bleed, side + bleed, side + bleed)
            layer.draw(canvas)
        }
    } else {
        drawable.setBounds(0, 0, side, side)
        drawable.draw(canvas)
    }
    return bitmap.asImageBitmap()
}
