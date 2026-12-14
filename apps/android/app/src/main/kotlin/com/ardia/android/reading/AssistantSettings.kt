package com.ardia.android.reading

import android.content.Intent
import android.net.Uri
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.LinearProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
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
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.semantics.LiveRegionMode
import androidx.compose.ui.semantics.contentDescription
import androidx.compose.ui.semantics.liveRegion
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.semantics.stateDescription
import androidx.compose.ui.unit.dp
import com.ardia.android.chatgpt.ChatGPTAccount
import com.ardia.android.chatgpt.ChatGPTAccountState
import com.ardia.android.talk.TalkToMeHost
import com.ardia.android.theme.MaterialType
import com.ardia.android.ui.SettingsAvatarTile
import com.ardia.android.ui.SettingsButtonRow
import com.ardia.android.ui.SettingsGroup
import com.ardia.android.ui.SettingsGroupScope
import com.ardia.android.ui.SettingsHero
import com.ardia.android.ui.SettingsLayout
import com.ardia.android.ui.SettingsNavRow
import com.ardia.android.ui.SettingsPickerRow
import com.ardia.android.ui.SettingsToggleRow
import com.ardia.design.ArdiaSymbols
import com.ardia.talk.TalkToMe
import com.ardia.talk.TalkToMeVoice
import com.ardia.talk.TalkVoiceFolder
import java.util.Locale

object ChatGPTCopy {
    const val TITLE = "Browse for Me"
    const val PRIVACY = "Your search and the text of the pages it read go straight from this phone to OpenAI on your plan, never through a server of ours. Usage counts toward your ChatGPT limits."
    const val NEEDS_PLAN = "Needs ChatGPT Plus or Pro. Your search and the text of the pages it read go straight from this phone to OpenAI, never through a server of ours."
    const val CONNECT = "Continue with ChatGPT"
    const val WAITING = "Waiting for ChatGPT…"
    const val DISCONNECT_TITLE = "Disconnect ChatGPT?"
    const val DISCONNECT_MESSAGE = "Browse for Me goes back to answering with Gemini Nano on this phone, where it’s available."

    private val EFFORT_NAMES = mapOf("none" to "None", "minimal" to "Minimal", "low" to "Low", "medium" to "Medium", "high" to "High", "xhigh" to "Extra High")

    fun subtitle(connected: Boolean): String = if (connected) {
        "Answers come from your ChatGPT plan. When it can’t answer, Gemini Nano writes them on this phone if it has it."
    } else {
        "Answers are written on this phone by Gemini Nano where your phone has it. On other phones, Browse for Me needs your ChatGPT Plus or Pro plan."
    }

    fun rowValue(connected: Boolean): String = if (connected) "ChatGPT" else "On This Phone"

    fun effortName(effort: String): String = EFFORT_NAMES[effort] ?: effort.replaceFirstChar { it.titlecase(Locale.ROOT) }
}

object TalkToMeCopy {
    const val TITLE = "Talk to Me"
    private const val MEGABYTE = 1_000_000L

    fun size(bytes: Long): String = if (bytes >= MEGABYTE) String.format(Locale.ROOT, "%.1f MB", bytes / MEGABYTE.toDouble()) else "${maxOf(1L, Math.round(bytes / 1000.0))} KB"

    fun speed(speed: Double): String {
        val rounded = Math.round(speed * 100) / 100.0
        val shown = if (rounded == Math.floor(rounded)) rounded.toLong().toString() else rounded.toString()
        return "$shown×"
    }

    fun footer(on: Boolean, download: TalkToMeVoice.State): String {
        val parts = mutableListOf("When an answer is done, the bar at its end plays it out loud, or hold your phone to your ear to listen. Phonon, an on-device voice, speaks it on this phone, and nothing you hear leaves it.")
        if (!on && download !is TalkToMeVoice.State.Ready) {
            parts += if (download is TalkToMeVoice.State.Absent) "Turning it on downloads the voice (${size(download.bytes)})." else "Turning it on downloads the voice."
        }
        parts += "English only for now: answers in other languages aren’t read aloud."
        return parts.joinToString(" ")
    }
}

@Composable
fun browseForMeRowValue(reading: Reading): String {
    val account = reading.chatGPT ?: return ChatGPTCopy.rowValue(false)
    val state by account.state.collectAsState()
    return ChatGPTCopy.rowValue(state.isConnected)
}

@Composable
internal fun BrowseForMeSettingsPane(reading: Reading) {
    val account = reading.chatGPT
    val state = account?.state?.collectAsState()?.value
    val talk by reading.talk.collectAsState()
    val connected = state?.isConnected == true
    LaunchedEffect(account) { account?.refreshModels() }
    DisposableEffect(account) { onDispose { account?.clearProblem() } }
    SettingsHero(ChatGPTCopy.TITLE, ChatGPTCopy.subtitle(connected)) { SettingsAvatarTile(ArdiaSymbols.sparkles, SettingsLayout.heroTile) }
    if (account != null && state != null) ChatGPTGroup(reading, account, state)
    talk?.let { TalkToMeGroups(it) }
}

@Composable
private fun ChatGPTGroup(reading: Reading, account: ChatGPTAccount, state: ChatGPTAccountState) {
    val context = LocalContext.current
    val scheme = MaterialTheme.colorScheme
    var confirmsDisconnect by remember { mutableStateOf(false) }
    val connection = state.connection
    if (state.isConnected && connection != null) {
        val model = connection.model
        SettingsGroup(footer = ChatGPTCopy.PRIVACY) {
            item { SettingsNavRow("ChatGPT", value = state.accountLabel) }
            if (connection.models.size > 1 && model != null) {
                item { SettingsPickerRow("Model", connection.models.map { it.slug to it.displayName }, model.slug) { account.choose(it) } }
            } else if (model != null) {
                item { SettingsNavRow("Model", value = model.displayName) }
            }
            if (model != null && model.efforts.isNotEmpty()) {
                val automatic = model.defaultEffort?.let { "Automatic (${ChatGPTCopy.effortName(it)})" } ?: "Automatic"
                val options = listOf("" to automatic) + model.efforts.map { it to ChatGPTCopy.effortName(it) }
                item { SettingsPickerRow("Thinking", options, connection.effort.orEmpty()) { account.chooseEffort(it.ifEmpty { null }) } }
            }
            item {
                SettingsNavRow("Check Usage", opensOutside = true) {
                    runCatching { context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(ChatGPTAccount.USAGE_URL)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)) }
                }
            }
            item { SettingsButtonRow("Disconnect ChatGPT", destructive = true, busy = state.isDisconnecting) { confirmsDisconnect = true } }
        }
    } else {
        SettingsGroup(footer = ChatGPTCopy.NEEDS_PLAN) {
            item {
                SettingsButtonRow(if (state.isSigningIn) ChatGPTCopy.WAITING else ChatGPTCopy.CONNECT, busy = state.isSigningIn || state.isDisconnecting) {
                    context.findActivity()?.let { reading.connectChatGPT(it) }
                }
            }
        }
    }
    state.problem?.let {
        Text(it, modifier = Modifier.padding(horizontal = 32.dp).padding(bottom = 12.dp).semantics { liveRegion = LiveRegionMode.Polite }, style = MaterialType.bodySmall, color = scheme.error)
    }
    if (confirmsDisconnect) {
        AlertDialog(
            onDismissRequest = { confirmsDisconnect = false },
            title = { Text(ChatGPTCopy.DISCONNECT_TITLE) },
            text = { Text(ChatGPTCopy.DISCONNECT_MESSAGE) },
            confirmButton = {
                TextButton(onClick = {
                    confirmsDisconnect = false
                    reading.disconnectChatGPT()
                }) { Text("Disconnect", color = scheme.error) }
            },
            dismissButton = { TextButton(onClick = { confirmsDisconnect = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun TalkToMeGroups(host: TalkToMeHost) {
    val talk = host.talk
    val settings by talk.settings.collectAsState()
    var confirmsRemoval by remember { mutableStateOf(false) }
    LaunchedEffect(host) { talk.refresh() }
    val download = settings.download
    SettingsGroup(footer = TalkToMeCopy.footer(settings.on, download)) {
        item { SettingsToggleRow(TalkToMeCopy.TITLE, settings.on) { host.setOn(it) } }
        if (settings.on) downloadRows(talk, download)
    }
    if (settings.on && download is TalkToMeVoice.State.Ready) {
        SettingsGroup {
            item { SettingsPickerRow("Speed", TalkToMe.SPEEDS.map { it to TalkToMeCopy.speed(it) }, settings.speed) { talk.setSpeed(it) } }
        }
        SettingsGroup(header = "Voice", footer = "Tap a voice to hear it.") {
            TalkVoiceFolder.VOICES.forEach { name ->
                val value = when (name) {
                    settings.sampling -> "Playing"
                    settings.voice -> "Chosen"
                    else -> null
                }
                item { SettingsNavRow(name, detail = TalkToMe.ACCENTS[name], value = value) { talk.sample(name) } }
            }
        }
        SettingsGroup {
            item { SettingsNavRow("Voice Download", value = TalkToMeCopy.size(download.bytes)) }
            item { SettingsButtonRow("Remove Voice Download", destructive = true) { confirmsRemoval = true } }
        }
    }
    if (confirmsRemoval) {
        val scheme = MaterialTheme.colorScheme
        AlertDialog(
            onDismissRequest = { confirmsRemoval = false },
            title = { Text("Remove the Voice Download?") },
            text = { Text("Talk to Me turns off. You can download the voice again any time.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmsRemoval = false
                    talk.removeDownload()
                }) { Text("Remove", color = scheme.error) }
            },
            dismissButton = { TextButton(onClick = { confirmsRemoval = false }) { Text("Cancel") } },
        )
    }
}

private fun SettingsGroupScope.downloadRows(talk: TalkToMe, download: TalkToMeVoice.State) {
    when (download) {
        TalkToMeVoice.State.Checking -> custom {
            val scheme = MaterialTheme.colorScheme
            Row(
                Modifier.fillMaxWidth().heightIn(min = 56.dp).padding(horizontal = SettingsLayout.rowInset).semantics { contentDescription = "Checking for the voice" },
                verticalAlignment = Alignment.CenterVertically,
                horizontalArrangement = Arrangement.spacedBy(12.dp),
            ) {
                CircularProgressIndicator(Modifier.size(18.dp), color = scheme.onSurfaceVariant, strokeWidth = 2.dp)
                Text("Checking for the voice", style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
            }
        }
        is TalkToMeVoice.State.Absent -> item { SettingsButtonRow("Download Voice (${TalkToMeCopy.size(download.bytes)})") { talk.startDownload() } }
        is TalkToMeVoice.State.Downloading -> {
            custom {
                val scheme = MaterialTheme.colorScheme
                val percent = "${Math.round(download.fraction * 100)}%"
                Column(
                    Modifier.fillMaxWidth().padding(horizontal = SettingsLayout.rowInset, vertical = 12.dp).semantics { stateDescription = percent },
                    verticalArrangement = Arrangement.spacedBy(8.dp),
                ) {
                    Row(verticalAlignment = Alignment.CenterVertically) {
                        Text("Downloading Voice", modifier = Modifier.weight(1f), style = MaterialType.bodyLarge, color = scheme.onSurface)
                        Text(percent, style = MaterialType.bodyLarge, color = scheme.onSurfaceVariant)
                    }
                    Box(Modifier.fillMaxWidth().height(4.dp).clip(RoundedCornerShape(2.dp))) {
                        LinearProgressIndicator(progress = { download.fraction.toFloat().coerceIn(0f, 1f) }, modifier = Modifier.fillMaxWidth().height(4.dp))
                    }
                }
            }
            item { SettingsButtonRow("Cancel Download") { talk.cancelDownload() } }
        }
        is TalkToMeVoice.State.Failed -> {
            custom {
                val scheme = MaterialTheme.colorScheme
                Text(
                    download.message,
                    modifier = Modifier.fillMaxWidth().padding(horizontal = SettingsLayout.rowInset, vertical = 12.dp).semantics { liveRegion = LiveRegionMode.Polite },
                    style = MaterialType.bodyLarge,
                    color = scheme.error,
                )
            }
            item { SettingsButtonRow("Try Again") { talk.startDownload() } }
        }
        is TalkToMeVoice.State.Ready -> Unit
    }
}
