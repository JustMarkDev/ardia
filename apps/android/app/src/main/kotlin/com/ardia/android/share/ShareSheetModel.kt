package com.ardia.android.share

import androidx.compose.runtime.Stable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import com.ardia.appmodel.SystemLink
import com.ardia.android.system.SystemDevice
import com.ardia.android.system.SystemSnapshot
import com.ardia.android.system.SystemTab
import com.ardia.android.system.IncomingLinks
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

data class SharedPage(val url: String?, val title: String, val text: String?) {
    val host: String? get() = url?.let { SystemTab("", it).host }

    val displayTitle: String
        get() = title.trim().ifEmpty { host ?: text.orEmpty() }

    companion object {
        private val link = Regex("(?i)\\bhttps?://[^\\s<>\"]+")
        private const val TRAILING = ".,;:!?'\""

        fun from(text: String?, subject: String?): SharedPage {
            val clean = text?.trim()?.ifEmpty { null }
            val url = clean?.let(::firstLink)
            var title = subject?.trim().orEmpty()
            if (title.isEmpty() && url != null && clean != url) title = clean
            if (title == url) title = ""
            return SharedPage(url, title, clean)
        }

        fun firstLink(text: String): String? {
            val found = link.find(text)?.value ?: return null
            var end = found.length
            while (end > 0) {
                val last = found[end - 1]
                val trim = when (last) {
                    ')' -> found.substring(0, end).count { it == ')' } > found.substring(0, end).count { it == '(' }
                    ']' -> found.substring(0, end).count { it == ']' } > found.substring(0, end).count { it == '[' }
                    '}' -> found.substring(0, end).count { it == '}' } > found.substring(0, end).count { it == '{' }
                    else -> last in TRAILING
                }
                if (!trim) break
                end--
            }
            return found.substring(0, end).takeIf { it.substringAfter("://").isNotEmpty() }
        }
    }
}

@Stable
class ShareSheetModel(
    val page: SharedPage,
    val snapshot: SystemSnapshot,
    private val scope: CoroutineScope,
    private val open: (SystemLink) -> Boolean,
    private val send: suspend (SharedPage, SystemDevice, String?) -> Boolean,
    private val finish: () -> Unit,
    val cancel: () -> Unit,
    private val syncOffered: Boolean = true,
) {
    sealed interface Phase {
        data object Ready : Phase

        data class Sending(val device: SystemDevice) : Phase

        data class Done(val message: Message, val succeeded: Boolean) : Phase
    }

    sealed interface Message {
        data class Sent(val deviceName: String) : Message

        data class CouldNotSend(val deviceName: String) : Message

        data object CouldNotOpen : Message
    }

    var phase: Phase by mutableStateOf(Phase.Ready)
        private set
    var completions by mutableIntStateOf(0)
        private set
    var failures by mutableIntStateOf(0)
        private set

    val hasContent: Boolean get() = page.url != null || page.text != null

    val opensPage: Boolean get() = page.url != null

    val shareSpaces = if (syncOffered && snapshot.isSyncEnabled && page.url != null) snapshot.shareSpaces else emptyList()
    var selectedSpaceId by mutableStateOf(snapshot.selectedSpaceId ?: shareSpaces.firstOrNull()?.id)
        private set

    val sendTargets: List<SystemDevice>
        get() = if (syncOffered && snapshot.isSyncEnabled && page.url != null) {
            shareSpaces.firstOrNull { it.id == selectedSpaceId }?.targets ?: snapshot.sendTargets
        } else emptyList()

    fun selectSpace(id: String) {
        if (phase == Phase.Ready && shareSpaces.any { it.id == id }) selectedSpaceId = id
    }

    val offersSyncHint: Boolean get() = syncOffered && page.url != null && !snapshot.isSyncEnabled

    val sendsOnlyToMacs: Boolean get() = sendTargets.all { it.isMac }

    fun openInArdia() {
        val link = page.url?.let { SystemLink.Open(it) } ?: page.text?.let(IncomingLinks::sharedSearch) ?: return
        if (open(link)) finish() else confirm(Message.CouldNotOpen, succeeded = false)
    }

    fun send(device: SystemDevice) {
        if (phase != Phase.Ready || page.url == null) return
        phase = Phase.Sending(device)
        scope.launch {
            val sent = runCatching { send(page, device, selectedSpaceId) }.getOrDefault(false)
            confirm(if (sent) Message.Sent(device.name) else Message.CouldNotSend(device.name), sent)
        }
    }

    private fun confirm(message: Message, succeeded: Boolean) {
        phase = Phase.Done(message, succeeded)
        if (succeeded) completions++ else failures++
        scope.launch {
            delay(CONFIRMATION_DELAY_MILLIS)
            finish()
        }
    }

    companion object {
        const val CONFIRMATION_DELAY_MILLIS = 1_400L
    }
}
