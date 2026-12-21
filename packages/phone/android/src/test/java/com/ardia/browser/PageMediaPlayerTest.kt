package com.ardia.browser

import android.os.Looper
import androidx.media3.common.Player
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.Shadows.shadowOf
import org.robolectric.annotation.Config

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [31])
class PageMediaPlayerTest {
    private val checked = PageMediaSessionHub.checked
    private val players = ArrayList<PageMediaPlayer>()

    @After
    fun reset() {
        for (player in players) player.release()
        PageMediaSessionHub.checked = checked
        PageMediaSessionHub.publish(null, 15)
    }

    private fun item(
        playing: Boolean = false,
        eligible: Boolean = true,
        positionMs: Long = 4_000,
        playback: Int = 1,
        pageId: String = "page",
    ) = PageMediaSessionItem(
        pageId, false, playing, true, "Track", "", null, 120_000, positionMs, 1f, System.currentTimeMillis().toDouble(), 1.0, false, false,
        playback = playback, frame = "frame123", resumeUntil = if (eligible) 600_000 else null,
    )

    private fun player(item: PageMediaSessionItem = item()): PageMediaPlayer {
        PageMediaSessionHub.publish(item, 15)
        return PageMediaPlayer(Looper.getMainLooper()).also { players += it }
    }

    @Test
    fun aPendingPlayKeepsTheRealMedia3PlayerPausedUntilConfirmation() {
        val player = player()
        var completed: ((Boolean) -> Unit)? = null
        PageMediaSessionHub.checked = { _, name, done ->
            if (name == "systemPlay") completed = done
            true
        }
        assertTrue(player.isCommandAvailable(Player.COMMAND_PLAY_PAUSE))
        player.play()
        assertFalse(player.playWhenReady)
        assertFalse(player.isPlaying)
        PageMediaSessionHub.publish(item(eligible = false), 15)
        assertFalse(player.playWhenReady)
        PageMediaSessionHub.publish(item(playing = true, eligible = false), 15)
        completed!!(true)
        shadowOf(Looper.getMainLooper()).idle()
        assertTrue(player.playWhenReady)
        assertTrue(player.isPlaying)
    }

    @Test
    fun aRefusedPlayRemovesTheCommandAndReleaseFinishesThePendingOperation() {
        val player = player()
        var finish: ((Boolean) -> Unit)? = null
        val commands = ArrayList<String>()
        PageMediaSessionHub.checked = { _, name, done ->
            commands += name
            if (name == "systemPlay") finish = done
            if (name == "cancelSystem") finish?.invoke(false)
            true
        }
        player.play()
        PageMediaSessionHub.publish(item(eligible = false), 15)
        finish!!(false)
        shadowOf(Looper.getMainLooper()).idle()
        assertFalse(player.isCommandAvailable(Player.COMMAND_PLAY_PAUSE))
        assertFalse(player.playWhenReady)
        player.release()
        players.remove(player)
        assertEquals(listOf("systemPlay", "cancelSystem"), commands)
    }

    @Test
    fun commandsOnlyInvalidationReachesControllersAndStopCannotMintAPause() {
        val player = player()
        assertTrue(player.isCommandAvailable(Player.COMMAND_PLAY_PAUSE))
        var changed = false
        player.addListener(object : Player.Listener {
            override fun onAvailableCommandsChanged(availableCommands: Player.Commands) {
                changed = true
            }
        })
        PageMediaSessionHub.publish(item(eligible = false), 15)
        shadowOf(Looper.getMainLooper()).idle()
        assertTrue(changed)
        val commands = ArrayList<String>()
        PageMediaSessionHub.checked = { _, name, completed -> commands += name; completed(false); true }
        player.stop()
        assertEquals(listOf("cancelSystem"), commands)
        assertFalse(player.playWhenReady)
    }

    @Test
    fun aCorrectedPausedPositionRaisesOneInternalDiscontinuityAndReachesListeners() {
        val player = player(item(playing = true, positionMs = 15_523L))
        val discontinuities = ArrayList<Pair<Int, Long>>()
        player.addListener(object : Player.Listener {
            override fun onPositionDiscontinuity(
                oldPosition: Player.PositionInfo,
                newPosition: Player.PositionInfo,
                reason: Int,
            ) {
                if (reason == Player.DISCONTINUITY_REASON_INTERNAL) {
                    discontinuities += reason to newPosition.positionMs
                }
            }
        })

        PageMediaSessionHub.publish(item(playing = false, positionMs = 15_523L), 15)
        shadowOf(Looper.getMainLooper()).idle()
        assertTrue(discontinuities.isEmpty())

        PageMediaSessionHub.publish(item(playing = false, positionMs = 15_446L), 15)
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(listOf(Player.DISCONTINUITY_REASON_INTERNAL to 15_446L), discontinuities)
        assertEquals(15_446L, player.currentPosition)

        PageMediaSessionHub.publish(item(playing = false, eligible = false, positionMs = 15_446L), 15)
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(1, discontinuities.size)

        PageMediaSessionHub.publish(item(playing = false, positionMs = 14_900L), 15)
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(
            listOf(
                Player.DISCONTINUITY_REASON_INTERNAL to 15_446L,
                Player.DISCONTINUITY_REASON_INTERNAL to 14_900L,
            ),
            discontinuities,
        )
        assertEquals(14_900L, player.currentPosition)

        PageMediaSessionHub.publish(item(playing = false, positionMs = 14_700L, playback = 2), 15)
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(Player.DISCONTINUITY_REASON_INTERNAL to 14_700L, discontinuities.last())
        assertEquals(3, discontinuities.size)
        assertEquals(14_700L, player.currentPosition)

        PageMediaSessionHub.publish(item(playing = false, positionMs = 14_600L, playback = 1, pageId = "other"), 15)
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(3, discontinuities.size)

        PageMediaSessionHub.publish(item(playing = true, positionMs = 14_800L, playback = 1, pageId = "other"), 15)
        shadowOf(Looper.getMainLooper()).idle()
        PageMediaSessionHub.publish(item(playing = true, positionMs = 15_300L, playback = 1, pageId = "other"), 15)
        shadowOf(Looper.getMainLooper()).idle()
        assertEquals(3, discontinuities.size)
    }

    @Test
    fun pausedPositionDiscontinuityFiresOnlyWhenSameMediaItemStaysPausedAtNewPosition() {
        val pausedAtEstimate = PageMediaPlayer.PublishedPosition("ardia-media-1", playing = false, positionMs = 15_523L)
        val pausedCorrected = PageMediaPlayer.PublishedPosition("ardia-media-1", playing = false, positionMs = 15_446L)
        val playing = PageMediaPlayer.PublishedPosition("ardia-media-1", playing = true, positionMs = 15_523L)

        assertEquals(15_446L, PageMediaPlayer.pausedPositionDiscontinuity(pausedAtEstimate, pausedCorrected))
        assertNull(PageMediaPlayer.pausedPositionDiscontinuity(pausedCorrected, pausedCorrected))
        assertNull(PageMediaPlayer.pausedPositionDiscontinuity(playing, playing.copy(positionMs = 16_000L)))
        assertNull(PageMediaPlayer.pausedPositionDiscontinuity(playing, pausedCorrected))
        assertNull(PageMediaPlayer.pausedPositionDiscontinuity(pausedCorrected, playing))
        assertNull(PageMediaPlayer.pausedPositionDiscontinuity(pausedAtEstimate, pausedCorrected.copy(mediaId = "ardia-media-2")))
        assertNull(PageMediaPlayer.pausedPositionDiscontinuity(null, pausedCorrected))
        assertNull(PageMediaPlayer.pausedPositionDiscontinuity(pausedCorrected, null))
    }
}
