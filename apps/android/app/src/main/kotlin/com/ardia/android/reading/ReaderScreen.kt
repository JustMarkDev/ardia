package com.ardia.android.reading

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.ardia.android.theme.MaterialType
import com.ardia.android.ui.Bar
import com.ardia.android.ui.BarIconButton
import com.ardia.android.ui.shownHost
import com.ardia.design.ArdiaSymbols

@Composable
fun ReaderScreen(session: PageReader, reading: Reading) {
    val scheme = MaterialTheme.colorScheme
    val scale by reading.choices.readerScale.collectAsState()
    val phase = session.phase
    BackHandler { reading.closeReader() }
    Column(Modifier.fillMaxSize().background(scheme.surface).windowInsetsPadding(WindowInsets.statusBars)) {
        Row(Modifier.fillMaxWidth().height(Bar.topAppBar).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            BarIconButton(ArdiaSymbols.xmark, "Close Reader", reading::closeReader, tint = scheme.onSurface)
            Text(shownHost(session.url), modifier = Modifier.weight(1f), style = MaterialType.titleSmall, color = scheme.onSurfaceVariant, maxLines = 1)
            BarIconButton(ArdiaSymbols.textformatSizeSmaller, "Smaller Text", { reading.choices.stepReaderScale(larger = false) }, enabled = scale > ReadingChoices.READER_SCALE_SMALLEST)
            BarIconButton(ArdiaSymbols.textformatSizeLarger, "Larger Text", { reading.choices.stepReaderScale(larger = true) }, enabled = scale < ReadingChoices.READER_SCALE_LARGEST)
        }
        Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.TopCenter) {
            Column(
                Modifier
                    .widthIn(max = 680.dp)
                    .fillMaxWidth()
                    .verticalScroll(rememberScrollState())
                    .windowInsetsPadding(WindowInsets.navigationBars)
                    .padding(horizontal = 24.dp)
                    .padding(top = 8.dp, bottom = 48.dp),
                verticalArrangement = Arrangement.spacedBy(16.dp),
            ) {
                when (phase) {
                    PageReader.Phase.Reading -> Working("Getting the article…")
                    is PageReader.Phase.Failed -> {
                        Text(phase.message, style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
                        FilledTonalButton(onClick = session::retry) { Text("Try Again") }
                    }
                    is PageReader.Phase.Ready -> SelectionContainer {
                        Column(verticalArrangement = Arrangement.spacedBy(16.dp)) {
                            val content = phase.content
                            if (content.siteName.isNotBlank()) Text(content.siteName, style = MaterialType.labelLarge, color = scheme.primary)
                            Text(content.title.ifBlank { session.title }, modifier = Modifier.semantics { heading() }, style = MaterialType.headlineMedium.copy(fontSize = 28.sp * scale, lineHeight = 36.sp * scale), color = scheme.onSurface)
                            content.byline?.let { Text(it, style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant) }
                            val body = MaterialType.bodyLarge.copy(fontSize = 18.sp * scale, lineHeight = 29.sp * scale, letterSpacing = 0.sp)
                            for (paragraph in content.paragraphs) Text(paragraph, style = body, color = scheme.onSurface)
                        }
                    }
                }
            }
        }
    }
}
