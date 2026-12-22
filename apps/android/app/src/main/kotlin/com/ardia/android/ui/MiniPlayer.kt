package com.ardia.android.ui

import androidx.compose.animation.AnimatedVisibility
import androidx.compose.animation.core.tween
import androidx.compose.animation.expandHorizontally
import androidx.compose.animation.fadeIn
import androidx.compose.animation.fadeOut
import androidx.compose.animation.shrinkHorizontally
import androidx.compose.animation.slideInVertically
import androidx.compose.animation.slideOutVertically
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBars
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.semantics.CustomAccessibilityAction
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.customActions
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import com.ardia.android.browse.Browser
import com.ardia.android.browse.Surface as BrowserSurface
import com.ardia.android.media.MiniPlayerRules
import com.ardia.android.media.MiniPlayerScene
import com.ardia.android.media.NowPlaying
import com.ardia.android.media.SkipControl
import com.ardia.android.media.holds
import com.ardia.android.theme.MaterialType
import com.ardia.browser.PageMediaSessionItem
import com.ardia.design.ArdiaSymbols
import com.ardia.design.Corners
import com.ardia.design.Radius
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.Tab

data class MiniPlayerView(val media: PageMediaSessionItem?, val shows: Boolean, val skipSeconds: Int)

private object MiniPlayerSize {
    val height = 56.dp
    val inset = 8.dp
    val art = 40.dp
    val artRadius = 10.dp
    val button = 44.dp
    val gap = 10.dp
    val maxWidth = 480.dp
    val titleRoom = 96.dp
    val besideWidth = 64.dp
    val besideGap = 8.dp
    val besideArt = 22.dp
    val besideArtRadius = 6.dp
    val besideRadius = 11.dp
    val besideButton = 30.dp
    val besideGlyph = 14.dp
    val glyph = 22.dp
    const val IN_MS = 180
    const val OUT_MS = 150
}

private object MiniPlayerWords {
    const val play = "Play"
    const val pause = "Pause"
    const val previous = "Previous"
    const val next = "Next"
    const val close = "Close Mini Player"
    const val openHint = "go to its tab"
    fun back(seconds: Int) = "Back $seconds seconds"
    fun forward(seconds: Int) = "Forward $seconds seconds"
    fun open(title: String) = "Now playing: $title"
}

@Composable
fun rememberMiniPlayer(browser: Browser, covered: Boolean): MiniPlayerView {
    val values by browser.store.settingValues.collectAsState()
    val confirmed by browser.nowPlaying.shelf.collectAsState()
    val pending by browser.nowPlaying.pending.collectAsState()
    val dismissed by browser.nowPlaying.dismissed.collectAsState()
    val snapshot by browser.snapshot.collectAsState()
    val incognito by browser.incognito.collectAsState()
    val enabled = (values[SettingKey.MINI_PLAYER] as? SettingValue.Bool)?.v1 ?: true
    val everySpace = (values[SettingKey.MINI_PLAYER_EVERY_SPACE] as? SettingValue.Bool)?.v1 ?: false
    val skipSeconds = (values[SettingKey.MEDIA_SKIP_SECONDS] as? SettingValue.Text)?.v1?.toIntOrNull() ?: 15
    val tabOf = { id: String -> snapshot.open.firstOrNull { it.id == id } ?: snapshot.privates.firstOrNull { it.id == id } }
    val shelf = NowPlaying.withPending(confirmed, pending)
    val media = if (!enabled) null else MiniPlayerRules.front(shelf.values) { one ->
        val tab = tabOf(one.pageId)
        one.isPrivate == incognito && tab != null && (everySpace || tab.isPrivate || snapshot.spaces.holds(tab.spaceId))
    }
    val scene = MiniPlayerScene(enabled, snapshot.selectedId, covered, incognito, media != null && tabOf(media.pageId) != null, dismissed)
    return MiniPlayerView(media, MiniPlayerRules.shows(media, scene), skipSeconds)
}

@Composable
fun BoxScope.MiniPlayerHost(browser: Browser, view: MiniPlayerView, surface: BrowserSurface) {
    val collapsed by browser.barCollapsed.collectAsState()
    val beside = surface == BrowserSurface.Browsing && collapsed
    val media = view.media
    LaunchedEffect(view.shows, media?.pageId, media?.startedAtWallMs) {
        if (view.shows && media != null) browser.nowPlaying.noteShown(media)
    }
    val shown = rememberShownMedia(browser, media)
    AnimatedVisibility(
        visible = view.shows && !beside && shown != null,
        modifier = Modifier
            .align(Alignment.BottomCenter)
            .windowInsetsPadding(WindowInsets.navigationBars)
            .padding(start = Bar.edge, end = Bar.edge, bottom = Bar.inset + Bar.height + MiniPlayerSize.gap)
            .widthIn(max = MiniPlayerSize.maxWidth)
            .fillMaxWidth(),
        enter = fadeIn(tween(MiniPlayerSize.IN_MS, easing = EmphasizedDecelerate)) + slideInVertically(tween(MiniPlayerSize.IN_MS, easing = EmphasizedDecelerate)) { it / 7 },
        exit = fadeOut(tween(MiniPlayerSize.OUT_MS, easing = EmphasizedAccelerate)) + slideOutVertically(tween(MiniPlayerSize.OUT_MS, easing = EmphasizedAccelerate)) { it / 7 },
        label = "miniPlayer",
    ) {
        shown?.let { MiniPlayerCard(browser, it, view.skipSeconds) }
    }
}

@Composable
private fun rememberShownMedia(browser: Browser, media: PageMediaSessionItem?): PageMediaSessionItem? {
    val incognito by browser.incognito.collectAsState()
    var kept by remember { mutableStateOf(media) }
    LaunchedEffect(media) { if (media != null) kept = media }
    return media ?: kept?.takeIf { it.isPrivate == incognito }
}

fun miniPlayerRoom(view: MiniPlayerView, surface: BrowserSurface, collapsed: Boolean): Dp =
    if (view.shows && !(surface == BrowserSurface.Browsing && collapsed)) MiniPlayerSize.height + MiniPlayerSize.gap else 0.dp

@Composable
fun ReportBarCollapsed(browser: Browser, collapsed: Boolean) {
    LaunchedEffect(collapsed) { browser.noteBarCollapsed(collapsed) }
    DisposableEffect(browser) { onDispose { browser.noteBarCollapsed(false) } }
}

@Composable
private fun MiniPlayerCard(browser: Browser, media: PageMediaSessionItem, skipSeconds: Int) {
    val scheme = MaterialTheme.colorScheme
    val tab = browser.tab(media.pageId)
    val host = tab?.url?.let(::shownHost).orEmpty()
    val lines = MiniPlayerRules.lines(media, tab?.title.orEmpty(), host)
    val skips = MiniPlayerRules.skips(media, skipSeconds)
    val fontScale = LocalDensity.current.fontScale.coerceIn(1f, 1.35f)
    Surface(
        modifier = Modifier.fillMaxWidth().height(MiniPlayerSize.height),
        shape = CircleShape,
        color = scheme.surfaceContainer,
        shadowElevation = 2.dp,
    ) {
        BoxWithConstraints {
            val lead = MiniPlayerSize.inset + MiniPlayerSize.art + 10.dp + MiniPlayerSize.titleRoom * fontScale + 4.dp + 6.dp
            val fits = { back: Boolean, forward: Boolean -> lead + MiniPlayerSize.button * (2 + (if (back) 1 else 0) + (if (forward) 1 else 0)) <= maxWidth }
            val showsBack = skips.back != null && fits(true, skips.forward != null)
            val showsForward = skips.forward != null && fits(showsBack, true)
            val hidden = listOfNotNull(skips.back?.takeIf { !showsBack }, skips.forward?.takeIf { !showsForward })
            Row(Modifier.fillMaxHeight().padding(start = MiniPlayerSize.inset, end = 6.dp), verticalAlignment = Alignment.CenterVertically) {
                Row(
                    modifier = Modifier
                        .weight(1f)
                        .fillMaxHeight()
                        .clickable(onClickLabel = MiniPlayerWords.openHint) { browser.nowPlaying.returnToTab(media) }
                        .semantics(mergeDescendants = true) {
                            contentDescription = MiniPlayerWords.open(lines.title)
                            if (hidden.isNotEmpty()) {
                                customActions = hidden.map { control ->
                                    CustomAccessibilityAction(skipLabel(control)) {
                                        browser.nowPlaying.skip(media, control)
                                        true
                                    }
                                }
                            }
                        },
                    verticalAlignment = Alignment.CenterVertically,
                ) {
                    Artwork(media, tab, MiniPlayerSize.art, Corners.leading(Radius.card, MiniPlayerSize.artRadius))
                    Column(Modifier.weight(1f).padding(start = 10.dp, end = 4.dp)) {
                        Text(lines.title, style = MaterialType.titleSmall, fontWeight = FontWeight.SemiBold, color = scheme.onSurface, maxLines = 1, overflow = TextOverflow.Ellipsis)
                        if (lines.detail.isNotEmpty()) Text(lines.detail, style = MaterialType.bodySmall, color = scheme.onSurfaceVariant, maxLines = 1, overflow = TextOverflow.Ellipsis)
                    }
                }
                if (showsBack) skips.back?.let { SkipButton(browser, media, it) }
                ControlButton(if (media.playing) ArdiaSymbols.pauseFill else ArdiaSymbols.playFill, if (media.playing) MiniPlayerWords.pause else MiniPlayerWords.play) { browser.nowPlaying.togglePlayback(media) }
                if (showsForward) skips.forward?.let { SkipButton(browser, media, it) }
                ControlButton(ArdiaSymbols.xmark, MiniPlayerWords.close, tint = scheme.onSurfaceVariant) { browser.nowPlaying.close(media) }
            }
        }
    }
}

@Composable
fun MiniPlayerBeside(browser: Browser, view: MiniPlayerView, visible: Boolean) {
    val shown = rememberShownMedia(browser, view.media)
    AnimatedVisibility(
        visible = visible && view.shows && shown != null,
        enter = expandHorizontally(tween(MiniPlayerSize.IN_MS, easing = EmphasizedDecelerate), expandFrom = Alignment.Start) + fadeIn(tween(MiniPlayerSize.IN_MS)),
        exit = shrinkHorizontally(tween(MiniPlayerSize.OUT_MS, easing = EmphasizedAccelerate), shrinkTowards = Alignment.Start) + fadeOut(tween(MiniPlayerSize.OUT_MS)),
        label = "miniPlayerBeside",
    ) {
        val media = shown ?: return@AnimatedVisibility
        val scheme = MaterialTheme.colorScheme
        val tab = browser.tab(media.pageId)
        val lines = MiniPlayerRules.lines(media, tab?.title.orEmpty(), tab?.url?.let(::shownHost).orEmpty())
        Row(verticalAlignment = Alignment.CenterVertically) {
            Box(Modifier.width(MiniPlayerSize.besideGap))
            Surface(
                modifier = Modifier.width(MiniPlayerSize.besideWidth).height(Bar.pillHeight),
                shape = CircleShape,
                color = scheme.surfaceContainer,
                shadowElevation = 2.dp,
            ) {
                Row(Modifier.fillMaxHeight().padding(start = (Bar.pillHeight - MiniPlayerSize.besideArt) / 2, end = 2.dp), verticalAlignment = Alignment.CenterVertically) {
                    Box(
                        Modifier
                            .fillMaxHeight()
                            .clickable(onClickLabel = MiniPlayerWords.openHint) { browser.nowPlaying.returnToTab(media) }
                            .semantics { contentDescription = MiniPlayerWords.open(lines.title) }
                            .padding(end = 4.dp),
                        contentAlignment = Alignment.Center,
                    ) {
                        Artwork(media, tab, MiniPlayerSize.besideArt, Corners.leading(MiniPlayerSize.besideRadius, MiniPlayerSize.besideArtRadius))
                    }
                    ControlButton(
                        if (media.playing) ArdiaSymbols.pauseFill else ArdiaSymbols.playFill,
                        if (media.playing) MiniPlayerWords.pause else MiniPlayerWords.play,
                        width = MiniPlayerSize.besideButton,
                        glyph = MiniPlayerSize.besideGlyph,
                    ) { browser.nowPlaying.togglePlayback(media) }
                }
            }
        }
    }
}

@Composable
private fun Artwork(media: PageMediaSessionItem, tab: Tab?, size: Dp, shape: Shape) {
    val scheme = MaterialTheme.colorScheme
    val art = MiniPlayerRules.artwork(media)
    val isPrivate = media.isPrivate || tab?.isPrivate != false
    val longestSide = with(LocalDensity.current) { size.roundToPx() * 2 }
    var image by remember(art, longestSide, isPrivate) { mutableStateOf<ImageBitmap?>(art?.let { FaviconCache.cachedArtwork(it, longestSide, isPrivate) }) }
    LaunchedEffect(art, longestSide, isPrivate) { if (art != null && image == null) image = FaviconCache.loadArtwork(art, longestSide, isPrivate) }
    Box(Modifier.size(size).clip(shape).background(scheme.onSurface.copy(alpha = 0.12f)), contentAlignment = Alignment.Center) {
        val shown = image
        if (shown != null) {
            Image(shown, contentDescription = null, contentScale = ContentScale.Crop, modifier = Modifier.size(size))
        } else {
            Favicon(tab?.faviconUrl, tab?.url, size * 0.55f, isPrivate = isPrivate)
        }
    }
}

@Composable
private fun SkipButton(browser: Browser, media: PageMediaSessionItem, control: SkipControl) {
    ControlButton(skipGlyph(control), skipLabel(control)) { browser.nowPlaying.skip(media, control) }
}

@Composable
private fun ControlButton(
    vector: ImageVector,
    label: String,
    width: Dp = MiniPlayerSize.button,
    glyph: Dp = MiniPlayerSize.glyph,
    tint: Color = MaterialTheme.colorScheme.onSurface,
    onClick: () -> Unit,
) {
    Box(
        Modifier
            .width(width)
            .fillMaxHeight()
            .clip(CircleShape)
            .clickable(onClick = onClick)
            .semantics { contentDescription = label },
        contentAlignment = Alignment.Center,
    ) {
        Symbol(vector, size = glyph, tint = tint)
    }
}

private fun skipLabel(control: SkipControl): String = when (control) {
    is SkipControl.Track -> if (control.forward) MiniPlayerWords.next else MiniPlayerWords.previous
    is SkipControl.Seconds -> if (control.seconds < 0) MiniPlayerWords.back(-control.seconds) else MiniPlayerWords.forward(control.seconds)
}

private fun skipGlyph(control: SkipControl): ImageVector = when (control) {
    is SkipControl.Track -> if (control.forward) ArdiaSymbols.forwardFill else ArdiaSymbols.backwardFill
    is SkipControl.Seconds -> SkipGlyphs.of(control.seconds)
}

private object SkipGlyphs {
    private val made = HashMap<Int, ImageVector>()

    fun of(seconds: Int): ImageVector = made.getOrPut(seconds) {
        val path = when (seconds) {
            -10 -> BACK_10
            -30 -> BACK_30
            10 -> FORWARD_10
            30 -> FORWARD_30
            else -> if (seconds < 0) BACK_15 else FORWARD_15
        }
        ImageVector.Builder(defaultWidth = 24.dp, defaultHeight = 24.dp, viewportWidth = 960f, viewportHeight = 960f)
            .addGroup(translationY = 960f)
            .addPath(addPathNodes(path), fill = SolidColor(Color.Black))
            .clearGroup()
            .build()
    }

    private const val BACK_10 = "M360-500h-30q-13 0-21.5-8.5T300-530q0-13 8.5-21.5T330-560h60q13 0 21.5 8.5T420-530v180q0 13-8.5 21.5T390-320q-13 0-21.5-8.5T360-350v-150Zm140 180q-17 0-28.5-11.5T460-360v-160q0-17 11.5-28.5T500-560h80q17 0 28.5 11.5T620-520v160q0 17-11.5 28.5T580-320h-80Zm20-60h40v-120h-40v120ZM480-80q-75 0-140.5-28.5t-114-77q-48.5-48.5-77-114T120-440q0-17 11.5-28.5T160-480q17 0 28.5 11.5T200-440q0 117 81.5 198.5T480-160q117 0 198.5-81.5T760-440q0-117-81.5-198.5T480-720h-6l34 34q12 12 11.5 28T508-630q-12 12-28.5 12.5T451-629L348-732q-12-12-12-28t12-28l103-103q12-12 28.5-11.5T508-890q11 12 11.5 28T508-834l-34 34h6q75 0 140.5 28.5t114 77q48.5 48.5 77 114T840-440q0 75-28.5 140.5t-77 114q-48.5 48.5-114 77T480-80Z"
    private const val BACK_15 = "M480-80q-75 0-140.5-28.5t-114-77q-48.5-48.5-77-114T120-440q0-17 11.5-28.5T160-480q17 0 28.5 11.5T200-440q0 117 81.5 198.5T480-160q117 0 198.5-81.5T760-440q0-117-81.5-198.5T480-720h-6l34 34q12 12 11.5 28T508-630q-12 12-28.5 12.5T451-629L348-732q-12-12-12-28t12-28l103-103q12-12 28.5-11.5T508-890q11 12 11.5 28T508-834l-34 34h6q75 0 140.5 28.5t114 77q48.5 48.5 77 114T840-440q0 75-28.5 140.5t-77 114q-48.5 48.5-114 77T480-80Z"
    private const val BACK_30 = "M420-320h-90q-13 0-21.5-8.5T300-350q0-13 8.5-21.5T330-380h70v-40h-40q-8 0-14-6t-6-14q0-8 6-14t14-6h40v-40h-70q-13 0-21.5-8.5T300-530q0-13 8.5-21.5T330-560h90q17 0 28.5 11.5T460-520v160q0 17-11.5 28.5T420-320Zm120 0q-17 0-28.5-11.5T500-360v-160q0-17 11.5-28.5T540-560h80q17 0 28.5 11.5T660-520v160q0 17-11.5 28.5T620-320h-80Zm20-60h40v-120h-40v120ZM480-80q-75 0-140.5-28.5t-114-77q-48.5-48.5-77-114T120-440q0-17 11.5-28.5T160-480q17 0 28.5 11.5T200-440q0 117 81.5 198.5T480-160q117 0 198.5-81.5T760-440q0-117-81.5-198.5T480-720h-6l34 34q12 12 11.5 28T508-630q-12 12-28.5 12.5T451-629L348-732q-12-12-12-28t12-28l103-103q12-12 28.5-11.5T508-890q11 12 11.5 28T508-834l-34 34h6q75 0 140.5 28.5t114 77q48.5 48.5 77 114T840-440q0 75-28.5 140.5t-77 114q-48.5 48.5-114 77T480-80Z"
    private const val FORWARD_10 = "M480-80q-75 0-140.5-28.5t-114-77q-48.5-48.5-77-114T120-440q0-75 28.5-140.5t77-114q48.5-48.5 114-77T480-800h6l-34-34q-12-12-11.5-28t11.5-28q12-12 28.5-12.5T509-891l103 103q12 12 12 28t-12 28L509-629q-12 12-28.5 11.5T452-630q-11-12-11.5-28t11.5-28l34-34h-6q-117 0-198.5 81.5T200-440q0 117 81.5 198.5T480-160q117 0 198.5-81.5T760-440q0-17 11.5-28.5T800-480q17 0 28.5 11.5T840-440q0 75-28.5 140.5t-77 114q-48.5 48.5-114 77T480-80ZM360-500h-30q-13 0-21.5-8.5T300-530q0-13 8.5-21.5T330-560h60q13 0 21.5 8.5T420-530v180q0 13-8.5 21.5T390-320q-13 0-21.5-8.5T360-350v-150Zm140 180q-17 0-28.5-11.5T460-360v-160q0-17 11.5-28.5T500-560h80q17 0 28.5 11.5T620-520v160q0 17-11.5 28.5T580-320h-80Zm20-60h40v-120h-40v120Z"
    private const val FORWARD_15 = "M480-80q-75 0-140.5-28.5t-114-77q-48.5-48.5-77-114T120-440q0-75 28.5-140.5t77-114q48.5-48.5 114-77T480-800h6l-34-34q-11-11-11-27.5t11-28.5q12-12 28.5-12.5T509-891l103 103q11 11 11 28t-11 28L509-629q-12 12-28.5 11.5T452-630q-11-12-11-28.5t11-27.5l34-34h-6q-117 0-198.5 81.5T200-440q0 117 81.5 198.5T480-160q106 0 185-69t93-174q2-16 14-26.5t28-10.5q16 0 28 10t10 25q-14 139-116 232T480-80Z"
    private const val FORWARD_30 = "M480-80q-75 0-140.5-28.5t-114-77q-48.5-48.5-77-114T120-440q0-75 28.5-140.5t77-114q48.5-48.5 114-77T480-800h6l-34-34q-12-12-11.5-28t11.5-28q12-12 28.5-12.5T509-891l103 103q12 12 12 28t-12 28L509-629q-12 12-28.5 11.5T452-630q-11-12-11.5-28t11.5-28l34-34h-6q-117 0-198.5 81.5T200-440q0 117 81.5 198.5T480-160q117 0 198.5-81.5T760-440q0-17 11.5-28.5T800-480q17 0 28.5 11.5T840-440q0 75-28.5 140.5t-77 114q-48.5 48.5-114 77T480-80Zm-60-240h-90q-13 0-21.5-8.5T300-350q0-13 8.5-21.5T330-380h70v-40h-40q-8 0-14-6t-6-14q0-8 6-14t14-6h40v-40h-70q-13 0-21.5-8.5T300-530q0-13 8.5-21.5T330-560h90q17 0 28.5 11.5T460-520v160q0 17-11.5 28.5T420-320Zm120 0q-17 0-28.5-11.5T500-360v-160q0-17 11.5-28.5T540-560h80q17 0 28.5 11.5T660-520v160q0 17-11.5 28.5T620-320h-80Zm20-60h40v-120h-40v120Z"
}
