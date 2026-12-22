package com.ardia.android.media

import com.ardia.android.telemetry.Counted
import com.ardia.android.telemetry.NativeTelemetry
import com.ardia.browser.DevelopmentWebViewEngine
import com.ardia.browser.PageMediaNowPlaying
import com.ardia.browser.PageMediaPublisher
import com.ardia.browser.PageMediaSessionHub
import com.ardia.browser.PageMediaSessionItem
import com.ardia.design.FaviconPixels
import com.ardia.design.HttpFaviconFetcher
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch

data class PendingPlayback(val playing: Boolean, val serial: Long)

class NowPlaying(
    private val engine: DevelopmentWebViewEngine,
    private val scope: CoroutineScope,
    private val openTab: (String) -> Unit,
) {
    private val reports = PageMediaNowPlaying()
    private val shelfState = MutableStateFlow<Map<String, PageMediaSessionItem>>(emptyMap())
    private val pendingState = MutableStateFlow<Map<String, PendingPlayback>>(emptyMap())
    private val dismissedState = MutableStateFlow<Map<String, Double>>(emptyMap())
    private val countedState = MutableStateFlow<Map<String, Double>>(emptyMap())
    private var serial = 0L
    private val artwork = HttpFaviconFetcher(httpsOnly = true)

    init {
        PageMediaSessionHub.artwork = { url -> artwork.fetch(url)?.let { FaviconPixels.decode(it, CARD_ARTWORK_SIDE) } }
    }

    val dismissed: StateFlow<Map<String, Double>> = dismissedState.asStateFlow()
    val shelf: StateFlow<Map<String, PageMediaSessionItem>> = shelfState.asStateFlow()
    val pending: StateFlow<Map<String, PendingPlayback>> = pendingState.asStateFlow()

    fun take(payload: Map<String, Any?>) {
        if (payload["name"] != PageMediaPublisher.EVENT) return
        val pageId = payload["pageId"] as? String ?: return
        reports.take(payload)
        settle(pageId, reports.of(pageId))
    }

    fun forget(pageId: String) {
        reports.forget(pageId)
        settle(pageId, null)
    }

    private fun settle(pageId: String, media: PageMediaSessionItem?) {
        shelfState.update { if (media == null) it - pageId else it + (pageId to media) }
        dropPending(pageId)
        dismissedState.update { MiniPlayerRules.sessionAfter(it, pageId, media) }
        countedState.update { MiniPlayerRules.sessionAfter(it, pageId, media) }
    }

    private fun dropPending(pageId: String, only: Long? = null) {
        pendingState.update { pending -> if (only == null || pending[pageId]?.serial == only) pending - pageId else pending }
    }

    fun togglePlayback(media: PageMediaSessionItem) {
        val playing = !media.playing
        val mine = ++serial
        pendingState.update { it + (media.pageId to PendingPlayback(playing, mine)) }
        scope.launch {
            delay(PENDING_CONFIRM_MS)
            dropPending(media.pageId, mine)
        }
        if (!command(media, if (playing) "play" else "pause")) dropPending(media.pageId, mine)
        count(media, Counted.MiniPlayerControlsUsed)
    }

    fun skip(media: PageMediaSessionItem, control: SkipControl) {
        when (control) {
            is SkipControl.Track -> command(media, if (control.forward) "next" else "previous")
            is SkipControl.Seconds -> command(media, "skip", control.seconds.toDouble())
        }
        count(media, Counted.MiniPlayerControlsUsed)
    }

    fun close(media: PageMediaSessionItem) {
        dismissedState.update { it + (media.pageId to media.startedAtWallMs) }
        count(media, Counted.MiniPlayerClosed)
    }

    fun returnToTab(media: PageMediaSessionItem) {
        count(media, Counted.MiniPlayerReturned)
        openTab(media.pageId)
    }

    fun noteShown(media: PageMediaSessionItem) {
        if (countedState.value[media.pageId] == media.startedAtWallMs) return
        countedState.update { it + (media.pageId to media.startedAtWallMs) }
        count(media, Counted.MiniPlayerShown)
    }

    private fun command(media: PageMediaSessionItem, name: String, seconds: Double? = null): Boolean =
        engine.mediaCommand(media.pageId, name, seconds, media.playback.takeIf { it > 0 && name != "play" && name != "pause" }, media.frame.ifEmpty { null })

    private fun count(media: PageMediaSessionItem, field: Counted) = NativeTelemetry.countPublic(field, media.isPrivate)

    companion object {
        const val PENDING_CONFIRM_MS = 2_000L
        private const val CARD_ARTWORK_SIDE = 512

        fun withPending(shelf: Map<String, PageMediaSessionItem>, pending: Map<String, PendingPlayback>): Map<String, PageMediaSessionItem> {
            if (pending.isEmpty()) return shelf
            return shelf.mapValues { (id, media) -> pending[id]?.playing?.takeIf { it != media.playing }?.let { media.copy(playing = it) } ?: media }
        }
    }
}
