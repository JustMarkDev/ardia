package com.ardia.browser

import android.net.Uri
import android.os.Looper
import androidx.media3.common.MediaItem
import androidx.media3.common.MediaMetadata
import androidx.media3.common.PlaybackParameters
import androidx.media3.common.Player
import androidx.media3.common.SimpleBasePlayer
import com.google.common.util.concurrent.Futures
import com.google.common.util.concurrent.SettableFuture
import com.google.common.util.concurrent.ListenableFuture

class PageMediaPlayer(looper: Looper) : SimpleBasePlayer(looper) {
    internal data class PublishedPosition(val mediaId: String, val playing: Boolean, val positionMs: Long)

    private val changed: () -> Unit = { invalidateState() }
    private var pending: SettableFuture<Boolean>? = null
    private var displayed: PageMediaShown? = null
    private var lastPublished: PublishedPosition? = null

    init {
        PageMediaSessionHub.watch(changed)
    }

    override fun getState(): State {
        val view = PageMediaSessionHub.view(System.currentTimeMillis().toDouble())
        displayed = view?.let { PageMediaSessionHub.shown() }
        val mediaId = PageMediaSessionHub.mediaId
        val current = view?.let { PublishedPosition(mediaId, it.playing, it.positionMs) }
        val discontinuity = pausedPositionDiscontinuity(lastPublished, current)
        lastPublished = current
        return buildState(view, mediaId, discontinuity)
    }

    private fun buildState(view: PageMediaSessionView?, mediaId: String, discontinuityPositionMs: Long?): State {
        if (view == null) {
            return State.Builder().setAvailableCommands(commandsOf(PageMediaPlayerCommands.of(null))).setPlaybackState(Player.STATE_IDLE).build()
        }
        val metadata = MediaMetadata.Builder()
            .setTitle(view.title)
            .setArtist(view.artist)
            .setArtworkUri(view.artworkUrl?.let(Uri::parse))
            .build()
        val item = MediaItemData.Builder(mediaId).setMediaItem(MediaItem.Builder().setMediaId(mediaId).build()).setMediaMetadata(metadata)
        view.durationMs?.let { item.setDurationUs(it * 1000) }
        return State.Builder()
            .setAvailableCommands(commandsOf(PageMediaPlayerCommands.of(view)))
            .setPlaylist(listOf(item.build()))
            .setCurrentMediaItemIndex(0)
            .setPlaybackState(Player.STATE_READY)
            .setPlayWhenReady(view.playing, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST)
            .setPlaybackParameters(PlaybackParameters(view.speed))
            .setContentPositionMs(if (view.moving) PositionSupplier.getExtrapolating(view.positionMs, view.speed) else PositionSupplier.getConstant(view.positionMs))
            .setSeekBackIncrementMs(view.skipMs)
            .setSeekForwardIncrementMs(view.skipMs)
            .apply {
                if (discontinuityPositionMs != null) {
                    setPositionDiscontinuity(Player.DISCONTINUITY_REASON_INTERNAL, discontinuityPositionMs)
                }
            }
            .build()
    }

    private fun commandsOf(commands: Set<Int>): Player.Commands = Player.Commands.Builder().addAll(*commands.toIntArray()).build()

    override fun getPlaceholderState(suggestedPlaceholderState: State): State {
        val view = PageMediaSessionHub.view(System.currentTimeMillis().toDouble())
        displayed = view?.let { PageMediaSessionHub.shown() }
        return buildState(view, PageMediaSessionHub.mediaId, null).buildUpon().setPlayWhenReady(false, Player.PLAY_WHEN_READY_CHANGE_REASON_USER_REQUEST).build()
    }

    override fun handleSetPlayWhenReady(playWhenReady: Boolean): ListenableFuture<*> {
        if (!playWhenReady) {
            pauseEverywhere()
            return Futures.immediateVoidFuture()
        }
        val shown = displayed ?: return Futures.immediateVoidFuture()
        if (shown != PageMediaSessionHub.shown() || PageMediaSessionHub.item?.resumeUntil == null) return Futures.immediateVoidFuture()
        val future = SettableFuture.create<Boolean>()
        pending?.set(false)
        pending = future
        PageMediaSessionHub.checked(shown, "systemPlay") { accepted ->
            if (pending === future) pending = null
            future.set(accepted)
            invalidateState()
        }
        return future
    }

    override fun handleStop(): ListenableFuture<*> {
        PageMediaSessionHub.stopEverywhere(displayed)
        return Futures.immediateVoidFuture()
    }

    override fun handleSeek(mediaItemIndex: Int, positionMs: Long, seekCommand: Int): ListenableFuture<*> {
        val skip = PageMediaSessionHub.skipSeconds.toDouble()
        when (seekCommand) {
            Player.COMMAND_SEEK_BACK -> sendShown("skip", -skip)
            Player.COMMAND_SEEK_FORWARD -> sendShown("skip", skip)
            Player.COMMAND_SEEK_TO_NEXT, Player.COMMAND_SEEK_TO_NEXT_MEDIA_ITEM -> sendShown("next")
            Player.COMMAND_SEEK_TO_PREVIOUS, Player.COMMAND_SEEK_TO_PREVIOUS_MEDIA_ITEM -> sendShown("previous")
        }
        return Futures.immediateVoidFuture()
    }

    private fun pauseEverywhere() = PageMediaSessionHub.pauseEverywhere(displayed)

    private fun sendShown(name: String, seconds: Double? = null) {
        val shown = displayed ?: return
        PageMediaSessionHub.sendFor(shown, name, seconds)
    }

    override fun handleRelease(): ListenableFuture<*> {
        displayed?.let { PageMediaSessionHub.checked(it, "cancelSystem") { } }
        pending?.set(false)
        pending = null
        lastPublished = null
        PageMediaSessionHub.unwatch(changed)
        return Futures.immediateVoidFuture()
    }

    companion object {
        internal fun pausedPositionDiscontinuity(previous: PublishedPosition?, current: PublishedPosition?): Long? {
            if (previous == null || current == null) return null
            if (previous.mediaId != current.mediaId || previous.playing || current.playing) return null
            return current.positionMs.takeIf { it != previous.positionMs }
        }
    }
}
