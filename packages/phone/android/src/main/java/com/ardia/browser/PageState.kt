package com.ardia.browser

import android.graphics.Bitmap
import android.view.View

enum class PageSecurity {
    None,
    Secure,
    Mixed,
    Insecure,
    ;

    companion object {
        fun of(url: String?, sawInsecureContent: Boolean): PageSecurity = when (url?.let(BrowserUrl::scheme)) {
            "https" -> if (sawInsecureContent) Mixed else Secure
            "http" -> Insecure
            else -> None
        }
    }
}

data class PageState(
    val url: String? = null,
    val title: String = "",
    val progress: Float = 0f,
    val isLoading: Boolean = false,
    val canGoBack: Boolean = false,
    val canGoForward: Boolean = false,
    val faviconUrl: String? = null,
    val favicon: Bitmap? = null,
    val themeColor: Int? = null,
    val backgroundColor: Int? = null,
    val hasBottomBar: Boolean = false,
    val bottomBarColor: Int? = null,
    val security: PageSecurity = PageSecurity.None,
    val failure: PageLoadFailure? = null,
    val pageZoom: Double = 1.0,
    val isDesktopSite: Boolean = false,
    val scrollDirection: ScrollDirection = ScrollDirection.Up,
    val isScrolledToTop: Boolean = true,
    val blockedRequests: Int = 0,
    val isLive: Boolean = false,
    val loadCompletions: Long = 0,
    val visibleCommits: Long = 0,
    val navigationGeneration: Long = 0,
) {
    val host: String? get() = url?.let(BrowserUrl::host)

    fun nextNavigation(): PageState = copy(navigationGeneration = navigationGeneration + 1)

    fun matchesNavigation(expectedUrl: String?, expectedGeneration: Long?): Boolean =
        (expectedUrl == null || expectedUrl == url) && (expectedGeneration == null || expectedGeneration == navigationGeneration)
}

data class FindResult(val query: String, val activeIndex: Int, val total: Int, val isDone: Boolean) {
    val hasMatches: Boolean get() = total > 0
}

data class VideoClock(
    val position: Double,
    val duration: Double?,
    val playing: Boolean,
    val rate: Double = 1.0,
    val inPlayer: Boolean = false,
    val popOut: Boolean = false,
    val title: String = "",
    val aspect: Double = 0.0,
)

interface FullscreenPlayback {
    fun clock(): VideoClock?

    fun seek(seconds: Double): Boolean

    fun skip(seconds: Double): Boolean

    fun play(): Boolean = false

    fun pause(): Boolean = false

    fun setRate(rate: Double): Boolean = false
}

class FullscreenVideo internal constructor(val view: View, val playback: FullscreenPlayback? = null, private val onExit: () -> Unit) {
    private var watcher: ((Boolean) -> Unit)? = null

    var held = false
        internal set(value) {
            field = value
            watcher?.invoke(value)
        }

    fun watchHeld(watch: ((Boolean) -> Unit)?) {
        watcher = watch
        watch?.invoke(held)
    }

    fun exit() = onExit()
}

enum class NightShadeMode(val raw: String) {
    Disabled("disabled"),
    Automatic("automatic"),
    Always("always"),
}

enum class NightShadeVerdict(val raw: String) {
    Light("light"),
    Dark("dark"),
    ;

    companion object {
        fun of(raw: String?): NightShadeVerdict? = entries.firstOrNull { it.raw == raw }
    }
}

enum class NightShadeVerdictUse {
    Reused,
    Learned,
    Corrected,
}

class PrivatePagesUnavailableException : IllegalStateException("Private pages need separate website data, which this WebView cannot give")

enum class WebsiteDataKind {
    Cache,
    CookiesAndSiteData,
}

object PageZoom {
    val levels: List<Double> = listOf(0.5, 0.75, 0.85, 1.0, 1.15, 1.25, 1.5, 1.75, 2.0, 2.5, 3.0)

    fun clamp(zoom: Double): Double = zoom.coerceIn(levels.first(), levels.last())

    fun next(current: Double): Double? = levels.firstOrNull { it > current + 0.001 }

    fun previous(current: Double): Double? = levels.lastOrNull { it < current - 0.001 }
}
