package com.ardia.android.ui

import android.graphics.BitmapFactory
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
import com.ardia.browser.BrowserUrl
import com.ardia.browser.ImageTrim
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Deferred
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import okhttp3.OkHttpClient
import okhttp3.Request
import androidx.compose.ui.platform.LocalDensity
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.TimeUnit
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

object FaviconCache {
    private val memory = LruCache<String, ImageBitmap>(128)
    private val images = ImageTrim(memory::evictAll)

    fun trimImages(level: Int) = images.trim(level)

    private val missing = HashSet<String>()
    private val inFlight = ConcurrentHashMap<String, Deferred<ImageBitmap?>>()
    private val ioScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    @Volatile
    private var diskCacheDir: java.io.File? = null
    @Volatile
    private var httpCache: okhttp3.Cache? = null
    private val client by lazy {
        OkHttpClient.Builder()
            .callTimeout(8, TimeUnit.SECONDS)
            .apply {
                diskCacheDir?.let { dir ->
                    val disk = okhttp3.Cache(dir, 8L * 1024 * 1024)
                    httpCache = disk
                    cache(disk)
                }
            }
            .build()
    }
    private val privateClient by lazy {
        OkHttpClient.Builder()
            .callTimeout(8, TimeUnit.SECONDS)
            .build()
    }

    fun install(context: android.content.Context) {
        diskCacheDir = java.io.File(context.cacheDir, "favicons")
    }

    suspend fun clear() {
        trimImages(android.content.ComponentCallbacks2.TRIM_MEMORY_UI_HIDDEN)
        synchronized(missing) { missing.clear() }
        kotlinx.coroutines.withContext(Dispatchers.IO) {
            val active = httpCache
            if (active != null) {
                runCatching { active.evictAll() }
            } else {
                runCatching { diskCacheDir?.listFiles()?.forEach { it.deleteRecursively() } }
            }
        }
    }

    private fun keyOf(url: String, longestSide: Int): String = if (longestSide > 0) "$url#$longestSide" else url

    fun cached(url: String, longestSide: Int = 0): ImageBitmap? = memory.get(keyOf(url, longestSide)) ?: memory.get(url)

    suspend fun load(url: String, longestSide: Int = 0, isPrivate: Boolean = false): ImageBitmap? {
        val key = keyOf(url, longestSide)
        cached(url, longestSide)?.let { return it }
        if (!isPrivate && synchronized(missing) { key in missing }) return null
        val started = images.generation
        val flightKey = if (isPrivate) "private:$key" else key
        val http = if (isPrivate) privateClient else client
        val deferred = inFlight.computeIfAbsent(flightKey) {
            ioScope.async {
                try {
                    var permanentlyMissing = false
                    val loaded = runCatching {
                        http.newCall(Request.Builder().url(url).build()).execute().use { response ->
                            if (!response.isSuccessful) {
                                if (response.code in 400..499) permanentlyMissing = true
                                return@use null
                            }
                            val bytes = response.body?.bytes() ?: return@use null
                            if (bytes.size > MOST_BYTES) return@use null
                            BitmapFactory.decodeByteArray(bytes, 0, bytes.size, sampledFor(bytes, longestSide))?.asImageBitmap()
                        }
                    }.getOrNull()
                    if (loaded != null) {
                        images.retain(started) { memory.put(key, loaded) }
                    } else if (permanentlyMissing && !isPrivate) {
                        synchronized(missing) { missing.add(key) }
                    }
                    loaded
                } finally {
                    inFlight.remove(flightKey)
                }
            }
        }
        return deferred.await()
    }

    private fun sampledFor(bytes: ByteArray, longestSide: Int): BitmapFactory.Options? {
        if (longestSide <= 0) return null
        val bounds = BitmapFactory.Options().apply { inJustDecodeBounds = true }
        BitmapFactory.decodeByteArray(bytes, 0, bytes.size, bounds)
        var sample = 1
        while (maxOf(bounds.outWidth, bounds.outHeight) / (sample * 2) >= longestSide) sample *= 2
        return BitmapFactory.Options().apply { inSampleSize = sample }
    }

    private const val MOST_BYTES = 512 * 1024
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
    var image by remember(source, longestSide) { mutableStateOf(source?.let { FaviconCache.cached(it, longestSide) }) }
    LaunchedEffect(source, longestSide, isPrivate) {
        if (image == null && source != null) image = FaviconCache.load(source, longestSide, isPrivate = isPrivate)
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
