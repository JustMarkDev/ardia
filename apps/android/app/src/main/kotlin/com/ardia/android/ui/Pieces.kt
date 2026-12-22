package com.ardia.android.ui

import android.content.ComponentCallbacks2
import android.util.Log
import android.util.LruCache
import androidx.compose.foundation.Image
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.IconButtonDefaults
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.scale
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.ImageBitmap
import androidx.compose.ui.graphics.PathFillType
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.graphics.asImageBitmap
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.graphics.vector.addPathNodes
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import com.ardia.android.core.CoreStore
import com.ardia.browser.BrowserUrl
import com.ardia.browser.ImageTrim
import com.ardia.design.FaviconAnswer
import com.ardia.design.FaviconPixels
import com.ardia.design.HttpFaviconFetcher
import com.ardia.mobile.ListedIcons
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.CoroutineStart
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.cancel
import kotlinx.coroutines.cancelAndJoin
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.withContext
import okhttp3.Cache
import androidx.compose.ui.platform.LocalDensity
import java.io.File
import java.util.concurrent.ConcurrentHashMap
import com.ardia.design.Corners

object Bar {
    val height = 56.dp
    val field = 42.dp
    val inset = 6.dp
    val pad = 6.dp
    val edge = 16.dp
    val gap = 4.dp
    val pillHeight = 34.dp
    val pillMaxWidth = 240.dp
    val pillSideInset = 14.dp
    val pillIcon = 16.dp
    val touchTarget = 48.dp
    val icon = 24.dp
    val fieldIcon = 20.dp
    val topAppBar = 64.dp
}

private val incognitoEyesLidded: ImageVector by lazy {
    ImageVector.Builder(name = "ardia.eyes", defaultWidth = 24.dp, defaultHeight = 24.dp, viewportWidth = 24f, viewportHeight = 24f)
        .addPath(
            pathData = addPathNodes(
                "M2.8 12A4.2 6.2 0 1 1 11.2 12A4.2 6.2 0 1 1 2.8 12Z" +
                    "M3.8 14Q7 18.6 10.2 14Q7 16.7 3.8 14Z" +
                    "M12.8 12A4.2 6.2 0 1 1 21.2 12A4.2 6.2 0 1 1 12.8 12Z" +
                    "M13.8 14Q17 18.6 20.2 14Q17 16.7 13.8 14Z",
            ),
            pathFillType = PathFillType.EvenOdd,
            fill = SolidColor(Color.Black),
        )
        .build()
}

@Composable
fun Symbol(vector: ImageVector, modifier: Modifier = Modifier, size: Dp = Bar.icon, tint: Color = LocalContentColor.current, flipped: Boolean = false) {
    val resolved = if (vector.name == "eyes") incognitoEyesLidded else MaterialSymbols.resolve(vector)
    Icon(imageVector = resolved, contentDescription = null, tint = tint, modifier = modifier.size(size).let { if (flipped) it.scale(-1f, 1f) else it })
}

@Composable
fun BarIconButton(
    vector: ImageVector,
    label: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    tint: Color = MaterialTheme.colorScheme.onSurfaceVariant,
    size: Dp = Bar.icon,
    flipped: Boolean = false,
    width: Dp = Bar.touchTarget,
) {
    IconButton(
        onClick = onClick,
        enabled = enabled,
        modifier = modifier.size(width, Bar.touchTarget).semantics { contentDescription = label },
        colors = IconButtonDefaults.iconButtonColors(contentColor = tint, disabledContentColor = tint.copy(alpha = 0.38f)),
    ) {
        Symbol(vector, size = size, flipped = flipped)
    }
}

class PageImageCache(
    private val decode: (ByteArray, Int) -> ImageBitmap? = { bytes, side -> FaviconPixels.decode(bytes, side)?.asImageBitmap() },
    private val newFetcher: () -> HttpFaviconFetcher,
) {
    private class Session(newFetcher: () -> HttpFaviconFetcher) {
        val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
        val fetcher by lazy(newFetcher)
        val missing: MutableSet<String> = ConcurrentHashMap.newKeySet()
        val inFlight = ConcurrentHashMap<String, Deferred<ImageBitmap?>>()
    }

    private val memory = LruCache<String, ImageBitmap>(128)
    private val images = ImageTrim(memory::evictAll)

    @Volatile
    private var session = Session(newFetcher)

    fun trimImages(level: Int) = images.trim(level)

    fun forget() {
        val ended = session
        session = Session(newFetcher)
        ended.scope.cancel()
        trimImages(ComponentCallbacks2.TRIM_MEMORY_COMPLETE)
    }

    suspend fun followDeletes(deletes: Flow<Long>, listed: suspend () -> ListedIcons) = deletes.collect {
        try {
            dropUnlisted { listed().run { sites.mapNotNullTo(icons.toHashSet(), ::fallbackFavicon) } }
        } catch (error: Exception) {
            currentCoroutineContext().ensureActive()
            Log.w("ArdiaIcons", "unlisted icons stay stored: ${error.javaClass.simpleName}")
        }
    }

    suspend fun dropUnlisted(listed: suspend () -> Set<String>) {
        val owner = session
        val running = HashMap(owner.inFlight)
        val kept = listed()
        for ((key, load) in running) if (key.substringBeforeLast('#') !in kept) load.cancelAndJoin()
        owner.fetcher.dropStored(kept)
    }

    private fun keyOf(url: String, longestSide: Int): String = "$url#$longestSide"

    fun cached(url: String, longestSide: Int): ImageBitmap? = memory.get(keyOf(url, longestSide))

    suspend fun load(url: String, longestSide: Int): ImageBitmap? {
        val key = keyOf(url, longestSide)
        cached(url, longestSide)?.let { return it }
        val started = images.generation
        val owner = session
        if (url in owner.missing) return null
        val deferred = owner.inFlight.computeIfAbsent(key) {
            owner.scope.async(start = CoroutineStart.LAZY) { fetch(owner, url, longestSide, started) }
        }
        deferred.invokeOnCompletion { owner.inFlight.remove(key, deferred) }
        val image = try {
            deferred.await()
        } catch (ended: CancellationException) {
            currentCoroutineContext().ensureActive()
            null
        }
        return image.takeIf { owner === session }
    }

    private suspend fun fetch(owner: Session, url: String, longestSide: Int, started: Long): ImageBitmap? {
        val answer = owner.fetcher.answer(url)
        currentCoroutineContext().ensureActive()
        return when (answer) {
            is FaviconAnswer.Found -> runCatching { decode(answer.bytes, longestSide) }.getOrNull()
                ?.also { image -> images.retain(started) { memory.put(keyOf(url, longestSide), image) } }
            FaviconAnswer.Gone -> {
                owner.missing.add(url)
                null
            }
            FaviconAnswer.Unreachable -> null
        }
    }
}

class ArtworkCache(newCache: () -> PageImageCache = { PageImageCache { HttpFaviconFetcher(httpsOnly = true) } }) {
    private val regular = newCache()
    private val privately = newCache()

    private fun imagesFor(isPrivate: Boolean): PageImageCache = if (isPrivate) privately else regular

    fun trimImages(level: Int) {
        regular.trimImages(level)
        privately.trimImages(level)
    }

    fun forget() {
        regular.forget()
        privately.forget()
    }

    fun privateBrowsingEnded() = privately.forget()

    fun cached(url: String, longestSide: Int, isPrivate: Boolean): ImageBitmap? = imagesFor(isPrivate).cached(url, longestSide)

    suspend fun load(url: String, longestSide: Int, isPrivate: Boolean): ImageBitmap? = imagesFor(isPrivate).load(url, longestSide)
}

object FaviconCache {
    @Volatile
    private var diskCacheDir: File? = null
    private var httpCache: Cache? = null
    private val regular = PageImageCache { HttpFaviconFetcher(cache = disk()) }
    private val privately = PageImageCache { HttpFaviconFetcher() }
    private val artwork = ArtworkCache()

    @Synchronized
    private fun disk(): Cache? = httpCache ?: diskCacheDir?.let { Cache(it, 8L * 1024 * 1024) }?.also { httpCache = it }

    private fun imagesFor(isPrivate: Boolean): PageImageCache = if (isPrivate) privately else regular

    fun install(context: android.content.Context) {
        diskCacheDir = File(context.cacheDir, "favicons")
    }

    fun trimImages(level: Int) {
        regular.trimImages(level)
        privately.trimImages(level)
        artwork.trimImages(level)
    }

    fun privateBrowsingEnded() {
        privately.forget()
        artwork.privateBrowsingEnded()
    }

    suspend fun clear(): Boolean {
        regular.forget()
        privately.forget()
        artwork.forget()
        return withContext(Dispatchers.IO) { runCatching { disk()?.evictAll() }.isSuccess }
    }

    suspend fun followDeletes(store: CoreStore, listed: suspend () -> ListedIcons) = regular.followDeletes(store.unlistedIconsRevision, listed)

    fun cached(url: String, longestSide: Int, isPrivate: Boolean): ImageBitmap? = imagesFor(isPrivate).cached(url, longestSide)

    suspend fun load(url: String, longestSide: Int, isPrivate: Boolean): ImageBitmap? = imagesFor(isPrivate).load(url, longestSide)

    fun cachedArtwork(url: String, longestSide: Int, isPrivate: Boolean): ImageBitmap? = artwork.cached(url, longestSide, isPrivate)

    suspend fun loadArtwork(url: String, longestSide: Int, isPrivate: Boolean): ImageBitmap? = artwork.load(url, longestSide, isPrivate)
}

fun fallbackFavicon(pageUrl: String?): String? {
    val host = pageUrl?.let(BrowserUrl::host) ?: return null
    val scheme = pageUrl.substringBefore(':', "https")
    if (scheme != "https" && scheme != "http") return null
    return "$scheme://$host/favicon.ico"
}

@Composable
fun Favicon(iconUrl: String?, pageUrl: String?, size: Dp = 16.dp, live: ImageBitmap? = null, isPrivate: Boolean = false) {
    val source = iconUrl ?: fallbackFavicon(pageUrl)
    val longestSide = with(LocalDensity.current) { size.roundToPx() * 2 }
    var image by remember(source, longestSide, isPrivate) { mutableStateOf(source?.let { FaviconCache.cached(it, longestSide, isPrivate) }) }
    LaunchedEffect(source, longestSide, isPrivate) {
        if (image == null && source != null) image = FaviconCache.load(source, longestSide, isPrivate)
    }
    val shown = live ?: image
    if (shown != null) {
        Image(bitmap = shown, contentDescription = null, modifier = Modifier.size(size).clip(Corners.of(size / 5)))
    } else {
        Monogram(pageUrl, size)
    }
}

@Composable
fun Monogram(pageUrl: String?, size: Dp) {
    val host = pageUrl?.let(BrowserUrl::host)?.removePrefix("www.")
    val letter = host?.firstOrNull { it.isLetterOrDigit() }?.uppercaseChar()
    Box(
        modifier = Modifier.size(size).clip(CircleShape).background(MaterialTheme.colorScheme.surfaceContainerHighest),
        contentAlignment = Alignment.Center,
    ) {
        if (letter != null) {
            Text(letter.toString(), color = MaterialTheme.colorScheme.onSurfaceVariant, fontSize = (size.value * 0.6f).sp, fontWeight = FontWeight.SemiBold)
        } else {
            Symbol(com.ardia.design.ArdiaSymbols.globe, size = size * 0.8f, tint = MaterialTheme.colorScheme.onSurfaceVariant)
        }
    }
}

fun shownHost(url: String?): String {
    if (url.isNullOrBlank()) return ""
    val host = BrowserUrl.host(url) ?: return url
    return host.removePrefix("www.")
}
