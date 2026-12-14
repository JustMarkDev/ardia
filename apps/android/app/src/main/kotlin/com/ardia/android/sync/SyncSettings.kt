package com.ardia.android.sync

import android.app.Activity
import android.content.ActivityNotFoundException
import android.net.Uri
import android.text.format.DateUtils
import androidx.activity.compose.LocalActivity
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.IntentSenderRequest
import androidx.activity.result.contract.ActivityResultContracts
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.Button
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableLongStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberCoroutineScope
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.vector.ImageVector
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.unit.dp
import com.ardia.android.theme.MaterialType
import com.ardia.android.ui.MaterialSymbols
import com.ardia.design.ArdiaSymbols
import com.ardia.mobile.DeviceKind
import com.ardia.mobile.ViewDevice
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

fun syncStatusWords(state: SyncState, now: Long = System.currentTimeMillis()): String = when (val health = state.health) {
    SyncHealth.Off -> "Off"
    SyncHealth.Connecting -> "Connecting…"
    is SyncHealth.Ok -> when {
        state.cycling -> "Syncing…"
        health.syncedAtMs == null -> "On"
        now - health.syncedAtMs < DateUtils.MINUTE_IN_MILLIS -> "Synced just now"
        else -> "Synced ${DateUtils.getRelativeTimeSpanString(health.syncedAtMs, now, DateUtils.MINUTE_IN_MILLIS)}"
    }
    SyncHealth.Offline -> if (state.usesDrive) "Can’t reach Google Drive right now" else "Can’t reach the sync folder right now"
    SyncHealth.FolderProblem -> if (state.usesDrive) "Reconnect Google Drive" else "Choose the sync folder again"
    SyncHealth.NeedsReset -> "Needs to be set up again"
    SyncHealth.ChainMissing -> "Your Mac stopped syncing to this folder"
}

fun syncProblemTitle(state: SyncState): String = if (state.usesDrive) "Reconnect Google Drive" else "Choose Your Sync Folder Again"

private val SyncState.usesDrive: Boolean get() = pairing?.usesDrive == true

@Composable
fun SyncSettingsRow(sync: AndroidSync, onOpen: () -> Unit) {
    val state by sync.state.collectAsState()
    val now by rememberMinuteClock()
    SyncRow("Sync with your Mac", syncStatusWords(state, now), ArdiaSymbols.macbookAndIphone, onClick = onOpen)
}

@Composable
fun SyncSettingsPage(sync: AndroidSync) {
    val state by sync.state.collectAsState()
    val scope = rememberCoroutineScope()
    val picker = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocumentTree()) { uri: Uri? ->
        if (uri != null) scope.launch { sync.useFolder(uri) }
    }
    val activity = LocalActivity.current
    val signIn = rememberLauncherForActivityResult(ActivityResultContracts.StartIntentSenderForResult()) { result ->
        val host = activity
        if (result.resultCode == Activity.RESULT_OK && host != null) {
            scope.launch { sync.finishGoogleDrive(host, result.data) }
        } else {
            sync.googleDriveCancelled()
        }
    }
    val useDrive: (() -> Unit)? = if (sync.offersGoogleDrive && activity != null) {
        {
            scope.launch {
                val pending = sync.beginGoogleDrive(activity) ?: return@launch
                try {
                    signIn.launch(IntentSenderRequest.Builder(pending).build())
                } catch (error: ActivityNotFoundException) {
                    sync.googleDriveCancelled()
                }
            }
        }
    } else {
        null
    }
    LaunchedEffect(Unit) { sync.start() }
    val legacySyncProblem = state.legacySyncProblem
    if (state.pairing == null && legacySyncProblem != null) {
        Explain(legacySyncProblem)
    } else if (state.pairing == null) {
        SetupSteps(sync, state, choose = { picker.launch(null) }, useDrive = useDrive)
    } else {
        PairedPage(sync, state, choose = { picker.launch(null) }, useDrive = useDrive)
    }
}

@Composable
private fun SetupSteps(sync: AndroidSync, state: SyncState, choose: () -> Unit, useDrive: (() -> Unit)?) {
    val context = LocalContext.current
    var phrase by remember { mutableStateOf("") }
    var scanning by remember { mutableStateOf(false) }
    val canScan = remember(context) { offersSyncCodeScan(context) }
    val check = remember(phrase) { if (phrase.isBlank()) null else sync.checkPhrase(phrase) }
    Explain(
        if (useDrive != null) {
            "Scan the code your Mac shows under Connect Another Device, or type its 24 words. Then choose where your Mac syncs: Google Drive or a folder."
        } else {
            "Scan the code your Mac shows under Connect Another Device, or type its 24 words. Then choose the folder your Mac syncs to."
        },
    )
    SyncGroup("1. Recovery phrase") {
        if (state.phraseAdded) {
            SyncRow("Recovery phrase added", "Ardia keeps it in this phone’s secure storage.", ArdiaSymbols.checkmarkShieldFill) {
                TextButton(onClick = { sync.forgetPhrase() }) { Text("Change") }
            }
        } else {
            if (canScan) {
                SyncRow("Scan the code on your Mac", "Settings › General › Sync › Connect Another Device", ArdiaSymbols.qrcodeViewfinder, onClick = { scanning = true })
            }
            Column(Modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
                OutlinedTextField(
                    value = phrase,
                    onValueChange = { phrase = it.take(1024) },
                    modifier = Modifier.fillMaxWidth(),
                    minLines = 3,
                    placeholder = { Text("Enter your 24-word recovery phrase") },
                    supportingText = { check?.let { Text(phraseWords(it.wordCount.toInt(), it.expectedWords.toInt(), it.unknownWordIndexes.map { index -> index.toInt() })) } },
                    isError = check != null && check.unknownWordIndexes.isNotEmpty(),
                    keyboardOptions = KeyboardOptions(
                        capitalization = KeyboardCapitalization.None,
                        autoCorrectEnabled = false,
                        keyboardType = KeyboardType.Password,
                        imeAction = ImeAction.Done,
                    ),
                )
                Box(Modifier.fillMaxWidth(), contentAlignment = Alignment.CenterEnd) {
                    Button(enabled = check?.isValid == true, onClick = { if (sync.usePhrase(phrase)) phrase = "" }) { Text("Use this phrase") }
                }
            }
        }
    }
    SyncGroup(if (useDrive != null) "2. Where your Mac syncs" else "2. Sync folder") {
        if (useDrive != null) {
            SyncRow(
                SyncLocation.Drive.NAME,
                "If your Mac syncs with Google Drive, choose the same Google account.",
                ArdiaSymbols.checkmarkIcloudFill,
                enabled = state.phraseAdded && !state.connecting,
                onClick = useDrive,
            )
        }
        SyncRow(
            "Choose the sync folder",
            "The folder your Mac syncs to, for example in Dropbox or on this phone.",
            ArdiaSymbols.folderFill,
            enabled = state.phraseAdded && !state.connecting,
            onClick = choose,
        ) {
            if (state.connecting) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
        }
    }
    Problem(state.problem)
    if (scanning) SyncCodeScanner(sync, onDone = { scanning = false })
}

@Composable
private fun PairedPage(sync: AndroidSync, state: SyncState, choose: () -> Unit, useDrive: (() -> Unit)?) {
    val scope = rememberCoroutineScope()
    val now by rememberMinuteClock()
    var confirmStop by remember { mutableStateOf(false) }
    var naming by remember { mutableStateOf(false) }
    val pairing = state.pairing ?: return
    SyncGroup {
        SyncRow("Status", syncStatusWords(state, now), ArdiaSymbols.clockArrowCirclepath) {
            if (state.cycling || state.connecting) {
                CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
            } else if (state.health is SyncHealth.Ok || state.health == SyncHealth.Offline) {
                TextButton(onClick = { scope.launch { sync.cycleNow() } }) { Text("Sync now") }
            }
        }
        if (state.pending > 0u) SyncRow("Waiting to send", "${state.pending} change${if (state.pending == 1uL) "" else "s"}")
    }
    healthAdvice(state.health, pairing.usesDrive)?.let { Explain(it) }
    if (pairing.usesDrive) {
        SyncGroup("Syncs through") {
            val reconnect = state.health == SyncHealth.FolderProblem
            SyncRow(
                SyncLocation.Drive.NAME,
                if (reconnect) "Reconnect your Google account" else "Signed in to your Mac’s Google account",
                ArdiaSymbols.checkmarkIcloudFill,
                enabled = !state.connecting && useDrive != null,
                onClick = useDrive,
            ) {
                if (state.connecting) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
            }
            SyncRow("Use a folder instead", null, ArdiaSymbols.folderFill, enabled = !state.connecting, onClick = choose)
        }
    } else {
        SyncGroup("Folder") {
            SyncRow(pairing.folderName.ifEmpty { "Sync folder" }, "Change folder", ArdiaSymbols.folderFill, enabled = !state.connecting, onClick = choose) {
                if (state.connecting) CircularProgressIndicator(Modifier.size(24.dp), strokeWidth = 2.dp)
            }
            if (useDrive != null) {
                SyncRow("Use Google Drive instead", null, ArdiaSymbols.checkmarkIcloudFill, enabled = !state.connecting, onClick = useDrive)
            }
        }
    }
    SyncGroup("This phone") {
        SyncRow(pairing.deviceName.ifEmpty { sync.deviceName }, "Name your Mac sees", ArdiaSymbols.iphone, onClick = { naming = true })
    }
    val devices = state.view?.devices.orEmpty().filter { !it.isCurrent }
    if (devices.isNotEmpty()) {
        SyncGroup("Devices") {
            devices.forEach { DeviceRow(it, now) }
        }
    }
    Problem(state.problem)
    Box(Modifier.fillMaxWidth().padding(24.dp), contentAlignment = Alignment.CenterEnd) {
        OutlinedButton(enabled = !state.stopping, onClick = { confirmStop = true }) { Text(if (state.stopping) "Stopping…" else "Stop syncing") }
    }
    if (confirmStop) {
        AlertDialog(
            onDismissRequest = { confirmStop = false },
            title = { Text("Stop syncing?") },
            text = { Text(if (pairing.usesDrive) "This phone leaves sync, forgets its recovery phrase and signs out of Google Drive. To sync again, you’ll need your recovery phrase. Tabs already here stay." else "This phone leaves sync and forgets its recovery phrase. To sync again, you’ll need your recovery phrase. Tabs already here stay.") },
            confirmButton = {
                TextButton(onClick = {
                    confirmStop = false
                    scope.launch { sync.stop() }
                }) { Text("Stop syncing") }
            },
            dismissButton = { TextButton(onClick = { confirmStop = false }) { Text("Cancel") } },
        )
    }
    if (naming) {
        var name by remember { mutableStateOf(pairing.deviceName) }
        AlertDialog(
            onDismissRequest = { naming = false },
            title = { Text("Phone name") },
            text = {
                OutlinedTextField(
                    value = name,
                    onValueChange = { name = it.take(SyncPairing.LONGEST_NAME) },
                    singleLine = true,
                    keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Words, imeAction = ImeAction.Done),
                )
            },
            confirmButton = {
                TextButton(enabled = SyncPairing.cleanDeviceName(name).isNotEmpty(), onClick = {
                    naming = false
                    sync.setDeviceName(name)
                }) { Text("Save") }
            },
            dismissButton = { TextButton(onClick = { naming = false }) { Text("Cancel") } },
        )
    }
}

@Composable
private fun DeviceRow(device: ViewDevice, now: Long) {
    val vector = if (device.kind == DeviceKind.MAC) ArdiaSymbols.macbook else ArdiaSymbols.iphone
    val seen = device.lastSeen?.let { "Seen ${DateUtils.getRelativeTimeSpanString(it, now, DateUtils.MINUTE_IN_MILLIS)}" }
    SyncRow(device.name.ifEmpty { if (device.kind == DeviceKind.MAC) "Mac" else "Phone" }, seen, vector)
}

private fun healthAdvice(health: SyncHealth, drive: Boolean): String? = when (health) {
    SyncHealth.FolderProblem -> if (drive) "Ardia can’t open Google Drive. Tap Google Drive below and choose your Mac’s Google account." else "Ardia can’t open the sync folder. Choose it again below."
    SyncHealth.NeedsReset -> "This phone’s sync data can’t be read. Stop syncing, then connect again with your recovery phrase."
    SyncHealth.ChainMissing -> if (drive) "Your Mac’s sync data is gone from Google Drive. Turn sync back on on your Mac, or choose where it syncs now." else "Your Mac’s sync data is gone from this folder. Turn sync back on on your Mac, or choose the folder it uses now."
    SyncHealth.Offline -> "Ardia will try again in a minute."
    else -> null
}

private fun phraseWords(count: Int, expected: Int, unknown: List<Int>): String = when {
    unknown.isNotEmpty() -> "Check word ${unknown.first() + 1}"
    count < expected -> "$count of $expected words"
    count > expected -> "$count words; the code has $expected"
    else -> "$expected words"
}

@Composable
private fun rememberMinuteClock() = remember { mutableLongStateOf(System.currentTimeMillis()) }.also { clock ->
    LaunchedEffect(Unit) {
        while (true) {
            delay(30_000)
            clock.longValue = System.currentTimeMillis()
        }
    }
}

@Composable
private fun Explain(text: String) {
    Text(text, modifier = Modifier.padding(horizontal = 32.dp, vertical = 8.dp), style = MaterialType.bodyMedium, color = MaterialTheme.colorScheme.onSurfaceVariant)
}

@Composable
private fun Problem(text: String?) {
    if (text == null) return
    Text(text, modifier = Modifier.padding(horizontal = 32.dp, vertical = 8.dp), style = MaterialType.bodyMedium, color = MaterialTheme.colorScheme.error)
}

@Composable
private fun SyncGroup(title: String? = null, content: @Composable () -> Unit) {
    if (title != null) {
        Text(title, modifier = Modifier.padding(start = 32.dp, top = 16.dp, bottom = 8.dp), style = MaterialType.titleSmall, color = MaterialTheme.colorScheme.primary)
    }
    Column(
        Modifier
            .padding(horizontal = 16.dp, vertical = 4.dp)
            .fillMaxWidth()
            .clip(RoundedCornerShape(20.dp))
            .background(MaterialTheme.colorScheme.surfaceContainerLowest),
    ) { content() }
}

@Composable
private fun SyncRow(
    title: String,
    detail: String? = null,
    vector: ImageVector? = null,
    enabled: Boolean = true,
    onClick: (() -> Unit)? = null,
    trailing: (@Composable () -> Unit)? = null,
) {
    val scheme = MaterialTheme.colorScheme
    val alpha = if (enabled) 1f else 0.38f
    Row(
        Modifier
            .fillMaxWidth()
            .then(if (onClick != null) Modifier.clickable(enabled = enabled, onClick = onClick) else Modifier)
            .heightIn(min = if (detail != null) 72.dp else 56.dp)
            .padding(horizontal = 16.dp, vertical = 10.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        if (vector != null) {
            Box(Modifier.size(40.dp).clip(CircleShape).background(scheme.secondaryContainer), contentAlignment = Alignment.Center) {
                androidx.compose.material3.Icon(MaterialSymbols.resolve(vector), contentDescription = null, modifier = Modifier.size(22.dp), tint = scheme.onSecondaryContainer.copy(alpha = alpha))
            }
        }
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialType.bodyLarge, color = scheme.onSurface.copy(alpha = alpha))
            if (detail != null) Text(detail, style = MaterialType.bodyMedium, color = scheme.onSurfaceVariant.copy(alpha = alpha))
        }
        trailing?.invoke()
    }
}
