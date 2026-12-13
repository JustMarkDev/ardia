package com.ardia.android.media

import com.ardia.browser.PageMediaSessionItem
import com.ardia.android.core.CoreStore
import com.ardia.browser.PageMediaSettings
import com.ardia.browser.PageMediaSettingsStore
import com.ardia.mobile.SettingKey
import com.ardia.mobile.SettingValue
import com.ardia.mobile.TabSpaces

sealed interface SkipControl {
    data class Track(val forward: Boolean) : SkipControl

    data class Seconds(val seconds: Int) : SkipControl
}

data class SkipControls(val back: SkipControl?, val forward: SkipControl?)

data class MiniPlayerLines(val title: String, val detail: String)

data class MiniPlayerScene(
    val enabled: Boolean,
    val selectedId: String?,
    val covered: Boolean,
    val incognito: Boolean,
    val tabExists: Boolean,
    val dismissed: Map<String, Double>,
)

fun TabSpaces.isSplit(): Boolean = current != null && current in known

fun TabSpaces.holds(spaceId: String?): Boolean {
    if (!isSplit()) return true
    val space = spaceId?.takeIf { it in known } ?: defaultId
    return space == current
}

object MiniPlayerRules {
    private const val LONGEST_TEXT = 200
    private val separator = Regex("[\\s\\-–—:|·•]")
    private val leadingSeparators = Regex("^[\\s\\-–—:|·•]+")
    private val trailingSeparators = Regex("[\\s\\-–—:|·•]+$")

    fun front(shelf: Collection<PageMediaSessionItem>, belongs: (PageMediaSessionItem) -> Boolean): PageMediaSessionItem? {
        var front: PageMediaSessionItem? = null
        for (media in shelf) {
            if (!belongs(media)) continue
            val current = front
            val later = current == null || media.startedAtWallMs > current.startedAtWallMs
            val livelier = current != null && media.startedAtWallMs == current.startedAtWallMs && media.playing && !current.playing
            if (later || livelier) front = media
        }
        return front
    }

    fun shows(media: PageMediaSessionItem?, scene: MiniPlayerScene): Boolean {
        if (media == null || !scene.enabled || scene.covered || !scene.tabExists) return false
        if (media.isPrivate != scene.incognito || scene.selectedId == media.pageId) return false
        return scene.dismissed[media.pageId] != media.startedAtWallMs
    }

    fun sessionAfter(sessions: Map<String, Double>, pageId: String, media: PageMediaSessionItem?): Map<String, Double> {
        val kept = sessions[pageId] ?: return sessions
        return if (media?.startedAtWallMs == kept) sessions else sessions - pageId
    }

    fun skips(media: PageMediaSessionItem, seconds: Int): SkipControls {
        val seeks = media.durationMs != null
        return SkipControls(
            back = if (media.canPrevious) SkipControl.Track(forward = false) else if (seeks) SkipControl.Seconds(-seconds) else null,
            forward = if (media.canNext) SkipControl.Track(forward = true) else if (seeks) SkipControl.Seconds(seconds) else null,
        )
    }

    fun artwork(media: PageMediaSessionItem): String? = media.artworkUrl?.takeIf { !media.isPrivate && it.startsWith("https://") }

    fun lines(media: PageMediaSessionItem, tabTitle: String, host: String): MiniPlayerLines {
        val artist = media.artist.take(LONGEST_TEXT).trim()
        val full = media.title.take(LONGEST_TEXT).trim().ifEmpty { tabTitle.trim() }.ifEmpty { host }
        val title = withoutArtist(full, artist)
        val detail = if (artist.isNotEmpty() && !title.equals(artist, ignoreCase = true)) artist else host
        return MiniPlayerLines(title, if (detail.equals(title, ignoreCase = true)) "" else detail)
    }

    private fun withoutArtist(title: String, artist: String): String {
        if (artist.isEmpty() || title.length <= artist.length) return title
        val afterHead = title.substring(artist.length)
        if (title.startsWith(artist, ignoreCase = true) && afterHead.isNotEmpty() && separator.matches(afterHead.take(1))) {
            val rest = afterHead.replace(leadingSeparators, "").trim()
            if (rest.isNotEmpty()) return rest
        }
        val beforeTail = title.substring(0, title.length - artist.length)
        if (title.endsWith(artist, ignoreCase = true) && beforeTail.isNotEmpty() && separator.matches(beforeTail.takeLast(1))) {
            val rest = beforeTail.replace(trailingSeparators, "").trim()
            if (rest.isNotEmpty()) return rest
        }
        return title
    }
}

private val skipChoices = setOf(10, 15, 30)

fun carryEngineMediaSettings(store: CoreStore, engine: PageMediaSettings) {
    val explicit = runCatching { store.settings.all().filter { it.isExplicit }.map { it.key }.toSet() }.getOrNull() ?: return
    if (SettingKey.KEEPS_PLAYING !in explicit && !engine.keepsPlaying) store.setFlag(SettingKey.KEEPS_PLAYING, false)
    if (SettingKey.AUTO_PICTURE_IN_PICTURE !in explicit && !engine.automaticPictureInPicture) store.setFlag(SettingKey.AUTO_PICTURE_IN_PICTURE, false)
    if (SettingKey.MEDIA_SKIP_SECONDS !in explicit && engine.skipSeconds != PageMediaSettingsStore.STANDARD_SKIP && engine.skipSeconds in skipChoices) {
        store.setText(SettingKey.MEDIA_SKIP_SECONDS, engine.skipSeconds.toString())
    }
}

fun mediaSettingsOf(values: Map<SettingKey, SettingValue>): PageMediaSettings = PageMediaSettings.of(
    keepsPlaying = (values[SettingKey.KEEPS_PLAYING] as? SettingValue.Bool)?.v1,
    skipSeconds = (values[SettingKey.MEDIA_SKIP_SECONDS] as? SettingValue.Text)?.v1?.toIntOrNull(),
    automaticPictureInPicture = (values[SettingKey.AUTO_PICTURE_IN_PICTURE] as? SettingValue.Bool)?.v1,
)
