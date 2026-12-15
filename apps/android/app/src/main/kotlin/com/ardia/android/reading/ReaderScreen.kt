package com.ardia.android.reading

import android.app.Activity
import android.content.Context
import android.content.ContextWrapper
import androidx.activity.compose.BackHandler
import androidx.compose.animation.core.animateFloatAsState
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.isSystemInDarkTheme
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.statusBars
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.text.selection.SelectionContainer
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilledTonalButton
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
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
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.heading
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.core.view.WindowCompat
import com.ardia.android.ui.Bar
import com.ardia.android.ui.BarIconButton
import com.ardia.android.ui.Symbol
import com.ardia.browser.ReadableContent
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.design.Radius
import com.ardia.design.ReaderPalette

class ReaderInk(val background: Color, val ink: Color, val secondary: Color) {
    companion object {
        val light = ReaderInk(ReaderPalette.lightPage, ReaderPalette.lightInk, ReaderPalette.lightSecondary)
        val sepia = ReaderInk(ReaderPalette.sepiaPage, ReaderPalette.sepiaInk, ReaderPalette.sepiaSecondary)
        val dark = ReaderInk(ReaderPalette.darkPage, ReaderPalette.darkInk, ReaderPalette.darkSecondary)

        fun of(theme: ReaderTheme): ReaderInk = when (theme) {
            ReaderTheme.Light -> light
            ReaderTheme.Sepia -> sepia
            ReaderTheme.Dark -> dark
        }
    }
}

private object ReaderLayout {
    val maxWidth = 680.dp
    val side = 24.dp
    val headerGap = 8.dp
    val leadRadius = Radius.tile
    const val LINE_HEIGHT = 1.52f
    const val TITLE_SCALE = 1.55f
    const val TITLE_LINE = 1.2f
    const val PARAGRAPH_GAP = 0.9f
    const val HEADER_GAP = 1.2f
    const val SIZE_MILLIS = 150
}

private object ReaderWords {
    const val close = "Close Reader"
    const val appearance = "Text Appearance"
    const val smaller = "Smaller Text"
    const val larger = "Larger Text"
    const val serif = "Serif"
    const val sans = "Sans Serif"
    const val loading = "Loading Article…"
    const val noArticle = "No Article Found"
    const val tryAgain = "Try Again"

    fun theme(theme: ReaderTheme) = when (theme) {
        ReaderTheme.Light -> "Light"
        ReaderTheme.Sepia -> "Sepia"
        ReaderTheme.Dark -> "Dark"
    }

    fun minutes(count: Int) = "$count min read"
}

@Composable
fun ReaderScreen(session: PageReader, reading: Reading) {
    val look by reading.choices.readerLook.collectAsState()
    val theme = look.shownTheme(isSystemInDarkTheme())
    val ink = ReaderInk.of(theme)
    val phase = session.phase
    BackHandler { reading.closeReader() }
    ReaderSystemBars(dark = theme == ReaderTheme.Dark)
    Column(Modifier.fillMaxSize().background(ink.background).windowInsetsPadding(WindowInsets.statusBars)) {
        Row(Modifier.fillMaxWidth().height(Bar.topAppBar).padding(horizontal = 4.dp), verticalAlignment = Alignment.CenterVertically) {
            BarIconButton(ArdiaSymbols.xmark, ReaderWords.close, reading::closeReader, tint = ink.ink)
            Spacer(Modifier.weight(1f))
            if (phase is PageReader.Phase.Ready) AppearanceMenu(reading, look, theme, ink)
        }
        Box(Modifier.fillMaxWidth().weight(1f), contentAlignment = Alignment.TopCenter) {
            when (phase) {
                PageReader.Phase.Reading -> Centered {
                    CircularProgressIndicator(Modifier.size(28.dp), color = ink.secondary, strokeWidth = 2.5.dp)
                    Text(ReaderWords.loading, style = TextStyle(fontSize = 17.sp), color = ink.secondary)
                }
                is PageReader.Phase.Failed -> Centered {
                    Symbol(ArdiaSymbols.docPlaintext, size = 40.dp, tint = ink.secondary)
                    Text(ReaderWords.noArticle, style = TextStyle(fontSize = 20.sp, fontWeight = FontWeight.SemiBold), color = ink.ink)
                    Text(phase.message, style = TextStyle(fontSize = 15.sp, lineHeight = 20.sp), color = ink.secondary)
                    FilledTonalButton(onClick = session::retry) { Text(ReaderWords.tryAgain) }
                }
                is PageReader.Phase.Ready -> Article(phase.content, session.title, look, ink)
            }
        }
    }
}

@Composable
private fun Centered(content: @Composable () -> Unit) {
    Column(
        Modifier.fillMaxSize().windowInsetsPadding(WindowInsets.navigationBars).padding(horizontal = 32.dp).semantics { liveRegion = LiveRegionMode.Polite },
        verticalArrangement = Arrangement.spacedBy(12.dp, Alignment.CenterVertically),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) { content() }
}

@Composable
private fun AppearanceMenu(reading: Reading, look: ReaderLook, shown: ReaderTheme, ink: ReaderInk) {
    var open by remember { mutableStateOf(false) }
    Box {
        BarIconButton(ArdiaSymbols.textformatSize, ReaderWords.appearance, { open = true }, tint = ink.ink)
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            fun pick(action: () -> Unit): () -> Unit = {
                open = false
                action()
            }
            DropdownMenuItem(
                text = { Text(ReaderWords.smaller) },
                leadingIcon = { Symbol(ArdiaSymbols.textformatSizeSmaller, size = 20.dp) },
                enabled = !look.isSmallest,
                onClick = pick { reading.stepReader(larger = false) },
            )
            DropdownMenuItem(
                text = { Text(ReaderWords.larger) },
                leadingIcon = { Symbol(ArdiaSymbols.textformatSizeLarger, size = 20.dp) },
                enabled = !look.isLargest,
                onClick = pick { reading.stepReader(larger = true) },
            )
            HorizontalDivider()
            CheckedItem(ReaderWords.serif, look.serif, pick { reading.chooseReaderSerif(true) })
            CheckedItem(ReaderWords.sans, !look.serif, pick { reading.chooseReaderSerif(false) })
            HorizontalDivider()
            for (option in ReaderTheme.entries) CheckedItem(ReaderWords.theme(option), option == shown, pick { reading.chooseReaderTheme(option) })
        }
    }
}

@Composable
private fun CheckedItem(label: String, checked: Boolean, onClick: () -> Unit) {
    DropdownMenuItem(
        text = { Text(label) },
        trailingIcon = { if (checked) Symbol(ArdiaSymbols.checkmark, size = 18.dp) },
        onClick = onClick,
    )
}

@Composable
private fun Article(content: ReadableContent, fallbackTitle: String, look: ReaderLook, ink: ReaderInk) {
    val size by animateFloatAsState(look.bodySize, tween(ReaderLayout.SIZE_MILLIS), label = "readerSize")
    val family = if (look.serif) FontFamily.Serif else FontFamily.SansSerif
    val title = size * ReaderLayout.TITLE_SCALE
    val body = TextStyle(fontFamily = family, fontSize = size.sp, lineHeight = (size * ReaderLayout.LINE_HEIGHT).sp, letterSpacing = 0.sp)
    val secondary = TextStyle(fontSize = 15.sp, lineHeight = 20.sp)
    SelectionContainer {
        Column(
            Modifier
                .widthIn(max = ReaderLayout.maxWidth)
                .fillMaxWidth()
                .verticalScroll(rememberScrollState())
                .windowInsetsPadding(WindowInsets.navigationBars)
                .padding(horizontal = ReaderLayout.side)
                .padding(top = 8.dp, bottom = 48.dp),
        ) {
            Column(Modifier.padding(bottom = (size * ReaderLayout.HEADER_GAP).dp), verticalArrangement = Arrangement.spacedBy(ReaderLayout.headerGap)) {
                ReaderLook.source(content.siteName, content.byline)?.let { Text(it, style = secondary.copy(fontWeight = FontWeight.Medium), color = ink.secondary, maxLines = 2) }
                Text(
                    content.title.ifBlank { fallbackTitle },
                    modifier = Modifier.semantics { heading() },
                    style = TextStyle(fontFamily = family, fontWeight = FontWeight.Bold, fontSize = title.sp, lineHeight = (title * ReaderLayout.TITLE_LINE).sp),
                    color = ink.ink,
                )
                Text(ReaderWords.minutes(ReaderLook.readingMinutes(content.wordCount)), style = secondary, color = ink.secondary)
                content.leadImage?.takeIf(ReaderImages::isWebImage)?.let { LeadImage(it) }
            }
            for (paragraph in content.paragraphs) {
                Text(paragraph, modifier = Modifier.padding(bottom = (size * ReaderLayout.PARAGRAPH_GAP).dp), style = body, color = ink.ink)
            }
        }
    }
}

@Composable
private fun LeadImage(url: String) {
    val widest = with(LocalDensity.current) { minOf(LocalConfiguration.current.screenWidthDp.dp, ReaderLayout.maxWidth).roundToPx() }
    val image by produceState<ImageBitmap?>(null, url, widest) { value = ReaderImages.load(url, widest) }
    val loaded = image ?: return
    val aspect = ReaderLook.leadAspect(loaded.width, loaded.height) ?: return
    Image(
        bitmap = loaded,
        contentDescription = null,
        contentScale = ContentScale.Crop,
        modifier = Modifier.padding(top = 8.dp).fillMaxWidth().aspectRatio(aspect).clip(Corners.of(ReaderLayout.leadRadius)),
    )
}

@Composable
private fun ReaderSystemBars(dark: Boolean) {
    val view = LocalView.current
    DisposableEffect(view, dark) {
        val window = view.context.findActivity()?.window ?: return@DisposableEffect onDispose {}
        val controller = WindowCompat.getInsetsController(window, view)
        val statusWasLight = controller.isAppearanceLightStatusBars
        val navigationWasLight = controller.isAppearanceLightNavigationBars
        controller.isAppearanceLightStatusBars = !dark
        controller.isAppearanceLightNavigationBars = !dark
        onDispose {
            controller.isAppearanceLightStatusBars = statusWasLight
            controller.isAppearanceLightNavigationBars = navigationWasLight
        }
    }
}

internal tailrec fun Context.findActivity(): Activity? = when (this) {
    is Activity -> this
    is ContextWrapper -> baseContext.findActivity()
    else -> null
}
