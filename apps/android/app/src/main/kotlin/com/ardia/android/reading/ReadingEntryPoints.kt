package com.ardia.android.reading

import androidx.activity.compose.BackHandler
import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.RadioButton
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.dp
import com.ardia.android.theme.MaterialType
import com.ardia.android.ui.MenuGroupScope
import com.ardia.android.ui.MenuRow
import com.ardia.android.ui.Symbol
import com.ardia.browser.BrowserUrl
import com.ardia.browser.Page
import com.ardia.design.ArdiaSymbols

@Composable
fun ReadingOverlays(reading: Reading, page: Page?, browsing: Boolean) {
    val summary by reading.summary.collectAsState()
    val reader by reading.reader.collectAsState()
    val research by reading.research.collectAsState()
    LaunchedEffect(page?.id, browsing) { reading.showing(if (browsing) page?.id else null) }
    Box(Modifier.fillMaxSize()) {
        val card = summary?.takeIf { browsing && it.pageId == page?.id && reader == null }
        BackHandler(enabled = card != null && research == null) { reading.closeSummary() }
        AnimatedVisibility(
            visible = card != null,
            modifier = Modifier.align(Alignment.BottomCenter),
            enter = slideInVertically(tween(220)) { it / 3 } + fadeIn(tween(150)),
            exit = slideOutVertically(tween(150)) { it / 3 } + fadeOut(tween(120)),
        ) {
            val last = remember { arrayOfNulls<PageSummary>(1) }
            if (card != null) last[0] = card
            last[0]?.let { SummaryCard(it, onClose = reading::closeSummary) }
        }
        reader?.let { open -> if (browsing && open.pageId == page?.id) ReaderScreen(open, reading) }
        research?.let { BrowseForMeScreen(it, reading) }
    }
}

data class ReadingMenuState(val readable: Boolean, val summariesOn: Boolean, val isLoading: Boolean)

@Composable
fun rememberReadingMenuState(reading: Reading, page: Page?): ReadingMenuState {
    val summariesOn by reading.choices.summariesOn.collectAsState()
    val state = page?.state?.collectAsState()?.value
    val readable = page != null && state != null && BrowserUrl.isWeb(state.url) && state.failure == null
    return ReadingMenuState(readable = readable, summariesOn = summariesOn, isLoading = state?.isLoading == true)
}

fun MenuGroupScope.readingMenuRows(reading: Reading, page: Page?, state: ReadingMenuState, dismiss: (() -> Unit) -> Unit) {
    item { MenuRow(ArdiaSymbols.docPlaintext, "Reader", enabled = state.readable) { dismiss { page?.let(reading::openReader) } } }
    if (state.summariesOn) {
        item {
            MenuRow(ArdiaSymbols.sparkles, "Summarize Page", enabled = state.readable && !state.isLoading) {
                dismiss { page?.let { reading.summarize(it, PageSummary.Trigger.Menu) } }
            }
        }
    }
}

@Composable
fun BrowseForMeRow(query: String, isPrivate: Boolean, onBrowse: () -> Unit, modifier: Modifier = Modifier) {
    val scheme = MaterialTheme.colorScheme
    val typed = query.trim()
    if (typed.isEmpty()) return
    Row(
        modifier
            .fillMaxWidth()
            .clip(RoundedCornerShape(20.dp))
            .background(scheme.secondaryContainer)
            .clickable(onClick = onBrowse)
            .heightIn(min = 56.dp)
            .padding(horizontal = 16.dp, vertical = 8.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Symbol(ArdiaSymbols.sparkles, tint = scheme.onSecondaryContainer)
        Column(Modifier.weight(1f)) {
            Text("Browse for Me", style = MaterialType.bodyLarge, color = scheme.onSecondaryContainer)
            Text(
                if (isPrivate) "Reads the web for “$typed” and stays on this phone" else "Reads the web for “$typed” and writes an answer",
                style = MaterialType.bodyMedium,
                color = scheme.onSecondaryContainer.copy(alpha = 0.8f),
                maxLines = 1,
                overflow = TextOverflow.Ellipsis,
            )
        }
    }
}

@Composable
fun ReadingSettings(reading: Reading) {
    val scheme = MaterialTheme.colorScheme
    val summariesOn by reading.choices.summariesOn.collectAsState()
    val writer by reading.choices.writer.collectAsState()
    val cloud by reading.cloud.collectAsState()
    val cloudConnected = cloud?.isConnected?.collectAsState()?.value == true
    var readiness by remember { mutableStateOf<ModelReadiness?>(null) }
    LaunchedEffect(reading) { readiness = reading.modelReadiness() }
    SettingsCard {
        SettingsLine(
            title = "Pinch to Summarize",
            detail = "Pinch in on a page, or use Summarize Page in the menu, for a short summary.",
            onClick = { reading.turnSummaries(!summariesOn) },
        ) { Switch(checked = summariesOn, onCheckedChange = reading::turnSummaries) }
    }
    Text("Write summaries with", modifier = Modifier.padding(start = 32.dp, top = 16.dp, bottom = 8.dp), style = MaterialType.titleSmall, color = scheme.primary)
    SettingsCard {
        SettingsLine(title = "This phone", detail = modelDetail(reading.model.name, readiness), enabled = summariesOn, onClick = { reading.chooseWriter(SummaryWriterChoice.OnDevice) }) {
            RadioButton(selected = writer == SummaryWriterChoice.OnDevice, onClick = { reading.chooseWriter(SummaryWriterChoice.OnDevice) }, enabled = summariesOn)
        }
        SettingsLine(
            title = "ChatGPT",
            detail = if (cloudConnected) "Uses your ChatGPT plan. Incognito pages still stay on this phone unless you ask." else "Connect ChatGPT to use your plan.",
            enabled = summariesOn && cloudConnected,
            onClick = { reading.chooseWriter(SummaryWriterChoice.ChatGPT) },
        ) {
            RadioButton(selected = writer == SummaryWriterChoice.ChatGPT, onClick = { reading.chooseWriter(SummaryWriterChoice.ChatGPT) }, enabled = summariesOn && cloudConnected)
        }
    }
    Text(
        "When no model can write, Ardia shows the page’s own key lines instead. Browse for Me reads pages without your cookies or logins.",
        modifier = Modifier.padding(horizontal = 32.dp, vertical = 12.dp),
        style = MaterialType.bodySmall,
        color = scheme.onSurfaceVariant,
    )
}

private fun modelDetail(name: String, readiness: ModelReadiness?): String = when (readiness) {
    null -> "Checking $name…"
    ModelReadiness.Ready -> "$name is ready. Nothing leaves the phone."
    is ModelReadiness.Missing -> if (readiness.isDownloading) "$name is downloading. Until then, you’ll see the page’s key lines." else "${readiness.reason}. You’ll see the page’s key lines instead."
}

@Composable
private fun SettingsCard(content: @Composable () -> Unit) {
    Column(
        Modifier
            .padding(horizontal = 16.dp, vertical = 4.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(20.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerLowest),
    ) { content() }
}

@Composable
private fun SettingsLine(title: String, detail: String?, enabled: Boolean = true, onClick: () -> Unit, trailing: @Composable () -> Unit) {
    val scheme = MaterialTheme.colorScheme
    val alpha = if (enabled) 1f else 0.38f
    Row(
        Modifier
            .fillMaxWidth()
            .clickable(enabled = enabled, onClick = onClick)
            .heightIn(min = if (detail != null) 72.dp else 56.dp)
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialType.bodyLarge, color = scheme.onSurface.copy(alpha = alpha))
            if (detail != null) Text(detail, style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant.copy(alpha = alpha))
        }
        trailing()
    }
}
